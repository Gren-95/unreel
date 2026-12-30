//! Files dropped on the window. winit does not tell about them on Wayland, so this listens beside it, on the same
//! connection with a queue of its own.
//!
//! Hyprland gives drops only to the first data device of a program. iced's clipboard would make that one, which is why
//! Cargo.toml builds iced without its clipboard; the player has no text to copy.

use std::fs::File;
use std::io::{PipeReader, PipeWriter, Read};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::PathBuf;
use std::thread::JoinHandle;
use std::time::Duration;

use gstreamer::glib;
use iced::window::raw_window_handle::RawDisplayHandle;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use wayland_client::backend::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_data_device::{self, WlDataDevice};
use wayland_client::protocol::wl_data_device_manager::{DndAction, WlDataDeviceManager};
use wayland_client::protocol::wl_data_offer::{self, WlDataOffer};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::{self, WlSeat};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, event_created_child};

const FILE_LIST: &str = "text/uri-list";
/// The version with actions, which every compositor of today has.
const VERSION: u32 = 3;
/// How long the program the files come from may take to name them, and how much it may say.
const PATIENCE: Duration = Duration::from_secs(2);
const LONGEST_LIST: usize = 4 << 20;

/// Listens until it is dropped. That has to happen before the window's connection closes.
#[derive(Debug)]
pub struct Listener {
    stop: Option<PipeWriter>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Listener {
    fn drop(&mut self) {
        // Closing the pipe wakes the thread.
        self.stop = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Starts to listen for drops on the windows of `display`; `None` when it is not a Wayland one.
pub fn listen(display: RawDisplayHandle) -> Option<(Listener, UnboundedReceiver<Vec<PathBuf>>)> {
    let RawDisplayHandle::Wayland(display) = display else {
        return None;
    };
    // SAFETY: the handle is of a living window, and the `Listener` ends the use before the connection closes.
    let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
    let (sender, receiver) = unbounded_channel();
    let (stopped, stop) = std::io::pipe().ok()?;
    let thread = std::thread::Builder::new()
        .name("file-drop".to_owned())
        .spawn(move || {
            if let Err(error) = run(&Connection::from_backend(backend), &stopped, sender) {
                eprintln!("unreel: files cannot be dropped on the window: {error}");
            }
        })
        .ok()?;
    let listener = Listener {
        stop: Some(stop),
        thread: Some(thread),
    };
    Some((listener, receiver))
}

type Failure = Box<dyn std::error::Error>;

fn run(connection: &Connection, stopped: &PipeReader, sender: UnboundedSender<Vec<PathBuf>>) -> Result<(), Failure> {
    let (globals, mut queue) = registry_queue_init::<Drops>(connection)?;
    let handle = queue.handle();
    let manager: WlDataDeviceManager = globals.bind(&handle, VERSION..=VERSION, ())?;
    let seat: WlSeat = globals.bind(&handle, 1..=1, ())?;
    let device = manager.get_data_device(&seat, &handle, ());
    let mut drops = Drops {
        offer: None,
        dropped: None,
    };
    while wait(&mut queue, &mut drops, stopped)? {
        if let Some(offer) = drops.dropped.take() {
            let paths = offer.receive(connection)?;
            if !paths.is_empty() && sender.send(paths).is_err() {
                break;
            }
        }
    }
    device.release();
    connection.flush()?;
    Ok(())
}

/// Handles what has arrived, waiting for something first; false when the player closes.
fn wait(queue: &mut EventQueue<Drops>, drops: &mut Drops, stopped: &PipeReader) -> Result<bool, Failure> {
    queue.flush()?;
    if queue.dispatch_pending(drops)? > 0 {
        return Ok(true);
    }
    let Some(reading) = queue.prepare_read() else {
        return Ok(true);
    };
    let mut fds = [
        PollFd::from_borrowed_fd(reading.connection_fd(), PollFlags::IN),
        PollFd::from_borrowed_fd(stopped.as_fd(), PollFlags::IN),
    ];
    match poll(&mut fds, None) {
        Err(rustix::io::Errno::INTR) => return Ok(true),
        result => result?,
    };
    let [has_events, has_stopped] = fds.map(|fd| !fd.revents().is_empty());
    if has_stopped {
        return Ok(false);
    }
    if has_events {
        reading.read()?;
        queue.dispatch_pending(drops)?;
    }
    Ok(true)
}

/// Something dragged over the window.
#[derive(Debug)]
struct Offer {
    offer: WlDataOffer,
    has_files: bool,
    /// It is known to be a copy. Hyprland calls it a move whenever the other program allows one, whatever is asked for.
    is_copy: bool,
}

impl Offer {
    /// The files of what was dropped.
    fn receive(self, connection: &Connection) -> Result<Vec<PathBuf>, Failure> {
        let mut list = Vec::new();
        if self.has_files {
            let (reader, writer) = std::io::pipe()?;
            self.offer.receive(FILE_LIST.to_owned(), writer.as_fd());
            connection.flush()?;
            drop(writer);
            list = read_list(reader);
            // After a move, this would tell the other program to delete its files.
            if self.is_copy {
                self.offer.finish();
            }
        }
        self.offer.destroy();
        connection.flush()?;
        Ok(paths(&list))
    }
}

/// Reads until the other side is done; a program that never is does not hold the player up.
fn read_list(reader: PipeReader) -> Vec<u8> {
    let mut file = File::from(OwnedFd::from(reader));
    let mut list = Vec::new();
    let mut part = [0; 8192];
    while list.len() < LONGEST_LIST && has_data(file.as_fd()) {
        match file.read(&mut part) {
            Ok(0) | Err(_) => break,
            Ok(count) => list.extend_from_slice(&part[..count]),
        }
    }
    list
}

fn has_data(fd: BorrowedFd<'_>) -> bool {
    let limit = Timespec {
        tv_sec: PATIENCE.as_secs() as i64,
        tv_nsec: 0,
    };
    poll(&mut [PollFd::from_borrowed_fd(fd, PollFlags::IN)], Some(&limit)).is_ok_and(|count| count > 0)
}

/// The local files of a `text/uri-list`.
fn paths(list: &[u8]) -> Vec<PathBuf> {
    list.split(|byte| *byte == b'\n')
        .map(<[u8]>::trim_ascii)
        .filter(|line| !line.is_empty() && !line.starts_with(b"#"))
        .filter_map(|line| std::str::from_utf8(line).ok())
        .filter_map(|uri| glib::filename_from_uri(uri).ok())
        .map(|(path, _)| path)
        .collect()
}

struct Drops {
    offer: Option<Offer>,
    dropped: Option<Offer>,
}

impl Drops {
    fn forget(&mut self) {
        if let Some(old) = self.offer.take() {
            old.offer.destroy();
        }
    }
}

impl Dispatch<WlDataDevice, ()> for Drops {
    fn event(
        state: &mut Self,
        _: &WlDataDevice,
        event: wl_data_device::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_device::Event::DataOffer { id } => {
                state.forget();
                state.offer = Some(Offer {
                    offer: id,
                    has_files: false,
                    is_copy: false,
                });
            }
            wl_data_device::Event::Enter { serial, .. } => {
                if let Some(Offer { offer, has_files, .. }) = &state.offer {
                    let action = if *has_files { DndAction::Copy } else { DndAction::None };
                    offer.accept(serial, has_files.then(|| FILE_LIST.to_owned()));
                    offer.set_actions(action, action);
                }
            }
            wl_data_device::Event::Drop => state.dropped = state.offer.take(),
            // What was copied somewhere is of no use here.
            wl_data_device::Event::Leave | wl_data_device::Event::Selection { .. } => state.forget(),
            _ => {}
        }
    }

    event_created_child!(Drops, WlDataDevice, [wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ())]);
}

impl Dispatch<WlDataOffer, ()> for Drops {
    fn event(
        state: &mut Self,
        offer: &WlDataOffer,
        event: wl_data_offer::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let id: ObjectId = offer.id();
        let current = [&mut state.offer, &mut state.dropped]
            .into_iter()
            .flatten()
            .find(|current| current.offer.id() == id);
        let Some(current) = current else { return };
        match event {
            wl_data_offer::Event::Offer { mime_type } => current.has_files |= mime_type == FILE_LIST,
            wl_data_offer::Event::Action { dnd_action } => {
                current.is_copy = dnd_action.into_result().is_ok_and(|action| action == DndAction::Copy);
            }
            _ => {}
        }
    }
}

/// These say nothing that matters here.
macro_rules! ignore {
    ($($proxy:ty, $event:ty, $data:ty;)*) => {$(
        impl Dispatch<$proxy, $data> for Drops {
            fn event(_: &mut Self, _: &$proxy, _: $event, _: &$data, _: &Connection, _: &QueueHandle<Self>) {}
        }
    )*};
}
ignore! {
    WlRegistry, wl_registry::Event, GlobalListContents;
    WlSeat, wl_seat::Event, ();
    WlDataDeviceManager, <WlDataDeviceManager as Proxy>::Event, ();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn should_read_the_files_of_a_list() {
        let list = "# from a file manager\r\nfile:///a%20b/%C3%B5.mkv\r\nhttps://example.org/c.mkv\r\nfile:///d.mp3";
        assert_eq!(
            paths(list.as_bytes()),
            [PathBuf::from("/a b/õ.mkv"), PathBuf::from("/d.mp3")]
        );
        assert!(paths(b"\n\xff\n").is_empty());
    }

    #[test]
    fn should_read_all_that_was_sent() {
        let (reader, mut writer) = std::io::pipe().unwrap();
        let sent = vec![b'x'; 100_000];
        let copy = sent.clone();
        let sending = std::thread::spawn(move || writer.write_all(&copy).unwrap());
        assert_eq!(read_list(reader), sent);
        sending.join().unwrap();
    }
}
