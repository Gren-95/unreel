//! The media interface (MPRIS) on the session bus: what media keys, the day panel, the lock screen and the idle hold
//! use. It runs on a thread of its own; commands come out of it, and the status goes in.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use gstreamer::glib;
use mpris_server::zbus::{
    self,
    fdo::{self, RequestNameReply},
};
use mpris_server::{
    LoopStatus, Metadata, PlaybackRate, PlaybackStatus, PlayerInterface, Property, RootInterface, Server, Signal, Time,
    TrackId, Volume,
};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::art::Art;
use crate::command::Command;
use crate::events::PlayState;
use crate::pipeline::{MAX_SPEED, MIN_SPEED};
use crate::playlist::Repeat;
use crate::session::Status;

/// What makes the background music the only one of its kind.
pub const MUSIC_NAME: &str = "dots_player.music";
/// How long the bus may take to answer before the player goes on without it.
const PATIENCE: Duration = Duration::from_secs(2);
/// A position this far from where playing on would have got to is a jump.
const JUMP: Duration = Duration::from_millis(700);

/// The name of a window's player; each has its own.
pub fn window_name(pid: u32) -> String {
    format!("dots_player.instance{pid}")
}

#[derive(Debug)]
pub enum MprisError {
    /// Another player has the name.
    Taken,
    NoBus(String),
}

impl std::fmt::Display for MprisError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MprisError::Taken => f.write_str("already playing"),
            MprisError::NoBus(error) => write!(f, "no media keys: {error}"),
        }
    }
}

/// What is told about the player.
#[derive(Debug, Clone, PartialEq)]
struct Told {
    playback: PlaybackStatus,
    repeat: LoopStatus,
    rate: PlaybackRate,
    is_shuffled: bool,
    metadata: Metadata,
    volume: Volume,
    can_go_next: bool,
    can_go_previous: bool,
    has_file: bool,
    is_fullscreen: bool,
}

/// The position when it was last heard of.
#[derive(Debug, Clone, Copy)]
struct Clock {
    position: Duration,
    at: Instant,
    /// How fast it goes on; 0 while paused.
    rate: f64,
    length: Option<Duration>,
}

impl Clock {
    fn now(&self) -> Duration {
        let position = self.position + self.at.elapsed().mul_f64(self.rate);
        self.length.map_or(position, |length| position.min(length))
    }
}

#[derive(Debug, Clone)]
struct State {
    told: Told,
    clock: Clock,
    track: TrackId,
}

#[derive(Debug)]
struct Interface {
    state: Arc<Mutex<State>>,
    commands: UnboundedSender<Command>,
}

enum Change {
    Properties(Vec<Property>),
    Seeked(Duration),
}

/// The player on the bus, until it is dropped.
#[derive(Debug)]
pub struct Handle {
    state: Arc<Mutex<State>>,
    changes: Option<UnboundedSender<Change>>,
    thread: Option<JoinHandle<()>>,
    art: Art,
    path: Option<PathBuf>,
    tracks: u64,
}

impl std::fmt::Debug for Change {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Change::Properties(properties) => write!(f, "{properties:?}"),
            Change::Seeked(position) => write!(f, "{position:?}"),
        }
    }
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

fn time(duration: Duration) -> Time {
    Time::from_micros(i64::try_from(duration.as_micros()).unwrap_or(i64::MAX))
}

fn track_id(number: u64) -> TrackId {
    TrackId::try_from(format!("/org/dots/player/track/{number}")).expect("a valid path")
}

fn runtime_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from)
}

/// Puts the player on the bus as `org.mpris.MediaPlayer2.<name>`.
pub fn serve(name: &str, commands: UnboundedSender<Command>) -> Result<Handle, MprisError> {
    let track = track_id(0);
    let told = Told {
        playback: PlaybackStatus::Stopped,
        repeat: LoopStatus::None,
        rate: 1.0,
        is_shuffled: false,
        metadata: Metadata::builder().trackid(track.clone()).build(),
        volume: 1.0,
        can_go_next: false,
        can_go_previous: false,
        has_file: false,
        is_fullscreen: false,
    };
    let clock = Clock {
        position: Duration::ZERO,
        at: Instant::now(),
        rate: 0.0,
        length: None,
    };
    let state = Arc::new(Mutex::new(State { told, clock, track }));
    let interface = Interface {
        state: state.clone(),
        commands,
    };
    let (changes, received) = unbounded_channel();
    let (started, is_started) = mpsc::channel();
    let name = name.to_owned();
    let thread = std::thread::Builder::new()
        .name("media-keys".to_owned())
        .spawn(move || run(&name, interface, received, &started))
        .map_err(|error| MprisError::NoBus(error.to_string()))?;
    match is_started.recv_timeout(PATIENCE) {
        Ok(result) => result?,
        Err(_) => return Err(MprisError::NoBus("the session bus does not answer".to_owned())),
    }
    Ok(Handle {
        state,
        changes: Some(changes),
        thread: Some(thread),
        art: Art::new(&runtime_dir()),
        path: None,
        tracks: 0,
    })
}

type Started = mpsc::Sender<Result<(), MprisError>>;

async fn serve_on_bus(name: &str, interface: Interface) -> Result<Server<Interface>, MprisError> {
    let no_bus = |error: zbus::Error| MprisError::NoBus(error.to_string());
    let server = Server::new(name, interface).await.map_err(|error| match error {
        zbus::Error::NameTaken => MprisError::Taken,
        error => no_bus(error),
    })?;
    // zbus lets a later player take the name away. Asked for again without that, it stays with this one; when another
    // was quicker, it is that one's.
    let bus = fdo::DBusProxy::new(server.connection()).await.map_err(no_bus)?;
    let name = server.bus_name().clone();
    let reply = bus
        .request_name(name, fdo::RequestNameFlags::DO_NOT_QUEUE)
        .await
        .map_err(|error| no_bus(error.into()))?;
    match reply {
        RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner => Ok(server),
        RequestNameReply::Exists | RequestNameReply::InQueue => Err(MprisError::Taken),
    }
}

fn run(name: &str, interface: Interface, mut changes: UnboundedReceiver<Change>, started: &Started) {
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => {
            let _ = started.send(Err(MprisError::NoBus(error.to_string())));
            return;
        }
    };
    runtime.block_on(async {
        let server = match serve_on_bus(name, interface).await {
            Ok(server) => server,
            Err(error) => {
                let _ = started.send(Err(error));
                return;
            }
        };
        let _ = started.send(Ok(()));
        while let Some(change) = changes.recv().await {
            let sent = match change {
                Change::Properties(properties) => server.properties_changed(properties).await,
                Change::Seeked(position) => {
                    let position = time(position);
                    server.emit(Signal::Seeked { position }).await
                }
            };
            if let Err(error) = sent {
                eprintln!("dots-player: media interface: {error}");
            }
        }
        // A new player may take the name right after this one is gone.
        let _ = server.release_bus_name().await;
    });
}

impl Handle {
    /// Tells the bus what changed since the last time; cheap when nothing did.
    pub fn update(&mut self, status: &Status) {
        let is_new_file = status.path != self.path;
        if is_new_file {
            self.path.clone_from(&status.path);
            self.tracks += 1;
        }
        let track = track_id(self.tracks);
        let told = self.told(status, &track);
        let is_playing = told.playback == PlaybackStatus::Playing;
        let clock = Clock {
            position: status.position,
            at: Instant::now(),
            rate: if is_playing { status.speed } else { 0.0 },
            length: status.length,
        };
        let (changed, has_jumped) = {
            let mut state = lock(&self.state);
            let has_jumped = !is_new_file && state.clock.now().abs_diff(status.position) > JUMP;
            let changed = changed(&state.told, &told);
            *state = State { told, clock, track };
            (changed, has_jumped)
        };
        let Some(changes) = &self.changes else { return };
        if !changed.is_empty() {
            let _ = changes.send(Change::Properties(changed));
        }
        if has_jumped {
            let _ = changes.send(Change::Seeked(status.position));
        }
    }

    fn told(&mut self, status: &Status, track: &TrackId) -> Told {
        Told {
            playback: match status.state {
                PlayState::Playing => PlaybackStatus::Playing,
                PlayState::Paused => PlaybackStatus::Paused,
                PlayState::Stopped => PlaybackStatus::Stopped,
            },
            repeat: match status.repeat {
                Repeat::Off => LoopStatus::None,
                Repeat::One => LoopStatus::Track,
                Repeat::All => LoopStatus::Playlist,
            },
            rate: status.speed,
            is_shuffled: status.shuffled,
            metadata: self.metadata(status, track),
            volume: status.volume,
            can_go_next: status.has_next,
            can_go_previous: status.has_previous,
            has_file: status.path.is_some(),
            is_fullscreen: status.is_fullscreen,
        }
    }

    fn metadata(&mut self, status: &Status, track: &TrackId) -> Metadata {
        let mut metadata = Metadata::builder().trackid(track.clone()).build();
        let Some(path) = &status.path else {
            return metadata;
        };
        let tags = &status.tags;
        let name = |path: &Path| path.file_stem().map(|stem| stem.to_string_lossy().into_owned());
        metadata.set_title(tags.title.clone().or_else(|| name(path)));
        metadata.set_artist(tags.artist.clone().map(|artist| [artist]));
        metadata.set_album(tags.album.clone());
        metadata.set_length(status.length.map(time));
        metadata.set_url(glib::filename_to_uri(path, None).ok());
        metadata.set_art_url(self.art.url(path, tags.art.as_ref()));
        metadata
    }
}

/// The properties that are different now.
fn changed(old: &Told, new: &Told) -> Vec<Property> {
    let mut all = Vec::new();
    let mut add = |is_changed: bool, property: Property| {
        if is_changed {
            all.push(property);
        }
    };
    add(old.playback != new.playback, Property::PlaybackStatus(new.playback));
    add(old.repeat != new.repeat, Property::LoopStatus(new.repeat));
    add(old.rate != new.rate, Property::Rate(new.rate));
    add(old.is_shuffled != new.is_shuffled, Property::Shuffle(new.is_shuffled));
    add(old.metadata != new.metadata, Property::Metadata(new.metadata.clone()));
    add(old.volume != new.volume, Property::Volume(new.volume));
    add(old.can_go_next != new.can_go_next, Property::CanGoNext(new.can_go_next));
    add(
        old.can_go_previous != new.can_go_previous,
        Property::CanGoPrevious(new.can_go_previous),
    );
    if old.has_file != new.has_file {
        all.extend([
            Property::CanPlay(new.has_file),
            Property::CanPause(new.has_file),
            Property::CanSeek(new.has_file),
        ]);
    }
    if old.is_fullscreen != new.is_fullscreen {
        all.push(Property::Fullscreen(new.is_fullscreen));
    }
    all
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.changes = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Interface {
    fn ask(&self, command: Command) {
        // The receiver is only gone while the player closes.
        let _ = self.commands.send(command);
    }

    fn told<T>(&self, read: impl FnOnce(&Told) -> T) -> fdo::Result<T> {
        Ok(read(&lock(&self.state).told))
    }
}

impl RootInterface for Interface {
    async fn raise(&self) -> fdo::Result<()> {
        self.ask(Command::Raise);
        Ok(())
    }

    async fn quit(&self) -> fdo::Result<()> {
        self.ask(Command::Quit);
        Ok(())
    }

    async fn can_quit(&self) -> fdo::Result<bool> {
        Ok(true)
    }

    async fn fullscreen(&self) -> fdo::Result<bool> {
        self.told(|told| told.is_fullscreen)
    }

    async fn set_fullscreen(&self, is_on: bool) -> zbus::Result<()> {
        if self.told(|told| told.is_fullscreen)? != is_on {
            self.ask(Command::ToggleFullscreen);
        }
        Ok(())
    }

    async fn can_set_fullscreen(&self) -> fdo::Result<bool> {
        Ok(true)
    }

    async fn can_raise(&self) -> fdo::Result<bool> {
        Ok(true)
    }

    async fn has_track_list(&self) -> fdo::Result<bool> {
        Ok(false)
    }

    async fn identity(&self) -> fdo::Result<String> {
        Ok("Player".to_owned())
    }

    async fn desktop_entry(&self) -> fdo::Result<String> {
        Ok("dots-player".to_owned())
    }

    async fn supported_uri_schemes(&self) -> fdo::Result<Vec<String>> {
        Ok(vec!["file".to_owned()])
    }

    async fn supported_mime_types(&self) -> fdo::Result<Vec<String>> {
        Ok([
            "video/mp4",
            "video/x-matroska",
            "video/webm",
            "audio/mpeg",
            "audio/flac",
            "audio/ogg",
        ]
        .map(str::to_owned)
        .to_vec())
    }
}

impl PlayerInterface for Interface {
    async fn next(&self) -> fdo::Result<()> {
        self.ask(Command::Next);
        Ok(())
    }

    async fn previous(&self) -> fdo::Result<()> {
        self.ask(Command::Previous);
        Ok(())
    }

    async fn pause(&self) -> fdo::Result<()> {
        self.ask(Command::Pause);
        Ok(())
    }

    async fn play_pause(&self) -> fdo::Result<()> {
        self.ask(Command::PlayPause);
        Ok(())
    }

    async fn stop(&self) -> fdo::Result<()> {
        self.ask(Command::Stop);
        Ok(())
    }

    async fn play(&self) -> fdo::Result<()> {
        self.ask(Command::Play);
        Ok(())
    }

    async fn seek(&self, offset: Time) -> fdo::Result<()> {
        self.ask(Command::SeekBy(offset.as_micros() as f64 / 1e6));
        Ok(())
    }

    /// Ignored for another file than the current one and outside of it, as the interface asks.
    async fn set_position(&self, track: TrackId, position: Time) -> fdo::Result<()> {
        let is_meant = {
            let state = lock(&self.state);
            let length = state.clock.length.map_or(Time::MAX, time);
            state.track == track && (Time::ZERO..=length).contains(&position)
        };
        if is_meant {
            let micros = u64::try_from(position.as_micros()).unwrap_or_default();
            self.ask(Command::SeekTo(Duration::from_micros(micros)));
        }
        Ok(())
    }

    async fn open_uri(&self, uri: String) -> fdo::Result<()> {
        let is_local = uri.starts_with("file://");
        let path = glib::filename_from_uri(&uri).ok().filter(|_| is_local);
        let Some((path, _)) = path else {
            return Err(fdo::Error::NotSupported("only files on this computer".to_owned()));
        };
        self.ask(Command::Open(vec![path]));
        Ok(())
    }

    async fn playback_status(&self) -> fdo::Result<PlaybackStatus> {
        self.told(|told| told.playback)
    }

    async fn loop_status(&self) -> fdo::Result<LoopStatus> {
        self.told(|told| told.repeat)
    }

    async fn set_loop_status(&self, repeat: LoopStatus) -> zbus::Result<()> {
        self.ask(Command::SetRepeat(match repeat {
            LoopStatus::None => Repeat::Off,
            LoopStatus::Track => Repeat::One,
            LoopStatus::Playlist => Repeat::All,
        }));
        Ok(())
    }

    async fn rate(&self) -> fdo::Result<PlaybackRate> {
        self.told(|told| told.rate)
    }

    /// A rate of 0 means pause, as the interface asks.
    async fn set_rate(&self, rate: PlaybackRate) -> zbus::Result<()> {
        self.ask(if rate == 0.0 {
            Command::Pause
        } else {
            Command::SetSpeed(rate)
        });
        Ok(())
    }

    async fn shuffle(&self) -> fdo::Result<bool> {
        self.told(|told| told.is_shuffled)
    }

    async fn set_shuffle(&self, is_on: bool) -> zbus::Result<()> {
        self.ask(Command::SetShuffle(is_on));
        Ok(())
    }

    async fn metadata(&self) -> fdo::Result<Metadata> {
        self.told(|told| told.metadata.clone())
    }

    async fn volume(&self) -> fdo::Result<Volume> {
        self.told(|told| told.volume)
    }

    async fn set_volume(&self, volume: Volume) -> zbus::Result<()> {
        self.ask(Command::SetVolume(volume));
        Ok(())
    }

    async fn position(&self) -> fdo::Result<Time> {
        Ok(time(lock(&self.state).clock.now()))
    }

    async fn minimum_rate(&self) -> fdo::Result<PlaybackRate> {
        Ok(MIN_SPEED)
    }

    async fn maximum_rate(&self) -> fdo::Result<PlaybackRate> {
        Ok(MAX_SPEED)
    }

    async fn can_go_next(&self) -> fdo::Result<bool> {
        self.told(|told| told.can_go_next)
    }

    async fn can_go_previous(&self) -> fdo::Result<bool> {
        self.told(|told| told.can_go_previous)
    }

    async fn can_play(&self) -> fdo::Result<bool> {
        self.told(|told| told.has_file)
    }

    async fn can_pause(&self) -> fdo::Result<bool> {
        self.told(|told| told.has_file)
    }

    async fn can_seek(&self) -> fdo::Result<bool> {
        self.told(|told| told.has_file)
    }

    async fn can_control(&self) -> fdo::Result<bool> {
        Ok(true)
    }
}
