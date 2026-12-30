//! One GStreamer pipeline (playbin3) that plays one file after another.
//!
//! GStreamer reports on its bus, which a thread of its own reads. `ops` is held while a call or a bus message changes
//! what the pipeline does, so the two never mix. The decoder threads never take it: they only touch `state`, and
//! `state` is never held while the pipeline is told something, as that can wait for those threads.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use gstreamer as gst;
use gstreamer::glib;
use gstreamer::prelude::*;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::command::Direction;
use crate::events::{self, Event, PlayError, PlayState, Tags};
use crate::frames::FrameSource;

/// How often the bus thread looks whether it should end.
const BUS_WAIT: gst::ClockTime = gst::ClockTime::from_mseconds(100);
pub const MIN_SPEED: f64 = 0.25;
pub const MAX_SPEED: f64 = 4.0;

/// Where picture and sound go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sinks {
    Window,
    /// No picture: background music.
    AudioOnly,
    /// As `Window`, without a sound.
    Test,
}

#[derive(Debug, Default)]
struct State {
    wanted: PlayState,
    path: PathBuf,
    subtitle: Option<PathBuf>,
    /// Set until the file shows its first frame at the place it should start.
    opening: Option<Opening>,
    speed: f64,
    has_video: bool,
    /// The place being jumped to, and the one asked for since.
    target: Option<Duration>,
    next_target: Option<Duration>,
    last_position: Duration,
    queued: Option<PathBuf>,
    /// The queued file has been handed over but is not heard yet; its path and tags wait here.
    switching: Option<(PathBuf, Tags)>,
    tags: Tags,
    missing: Option<String>,
    is_software_only: bool,
}

#[derive(Debug, Clone, Copy)]
struct Opening {
    start: Duration,
    has_jumped: bool,
}

#[derive(Debug)]
struct Inner {
    playbin: gst::Pipeline,
    events: UnboundedSender<Event>,
    ops: Mutex<()>,
    state: Mutex<State>,
    frames: FrameSource,
    is_closing: AtomicBool,
}

#[derive(Debug)]
pub struct Pipeline {
    inner: Arc<Inner>,
    bus_thread: Option<JoinHandle<()>>,
}

fn unreadable(error: impl std::fmt::Display) -> PlayError {
    PlayError::Unreadable(error.to_string())
}

fn clock(time: Duration) -> gst::ClockTime {
    gst::ClockTime::try_from(time).unwrap_or(gst::ClockTime::MAX)
}

impl Pipeline {
    pub fn new(sinks: Sinks) -> Result<(Self, UnboundedReceiver<Event>), PlayError> {
        gst::init().map_err(unreadable)?;
        let playbin = gst::ElementFactory::make("playbin3")
            .build()
            .map_err(unreadable)?
            .downcast::<gst::Pipeline>()
            .map_err(|_| PlayError::Unreadable("playbin3 is not a pipeline".to_owned()))?;
        let (events, receiver) = unbounded_channel();
        let frames = FrameSource::default();
        if sinks == Sinks::AudioOnly {
            playbin.set_property_from_str("flags", "audio+soft-volume");
        } else {
            playbin.set_property_from_str("flags", "video+audio+text+soft-volume+deinterlace");
            let frame_events = events.clone();
            let sink = frames.sink(move || drop(frame_events.send(Event::Frame)));
            playbin.set_property("video-sink", sink.map_err(unreadable)?);
        }
        if sinks == Sinks::Test || cfg!(feature = "silent") {
            let sink = gst::ElementFactory::make("fakesink").property("sync", true).build();
            playbin.set_property("audio-sink", sink.map_err(unreadable)?);
        }
        // Keeps the pitch when the speed changes.
        let tempo = gst::ElementFactory::make("scaletempo").build().map_err(unreadable)?;
        playbin.set_property("audio-filter", tempo);

        let state = State {
            speed: 1.0,
            ..State::default()
        };
        let inner = Arc::new(Inner {
            playbin,
            events,
            ops: Mutex::default(),
            state: Mutex::new(state),
            frames,
            is_closing: AtomicBool::new(false),
        });
        let weak = Arc::downgrade(&inner);
        inner.playbin.connect("about-to-finish", false, move |_| {
            if let Some(inner) = weak.upgrade() {
                inner.hand_over_queued();
            }
            None
        });
        let bus = inner.playbin.bus().expect("a pipeline has a bus");
        let reader = Arc::clone(&inner);
        let bus_thread = std::thread::spawn(move || {
            while !reader.is_closing.load(Ordering::Acquire) {
                if let Some(message) = bus.timed_pop(BUS_WAIT) {
                    reader.on_message(&message);
                }
            }
        });
        let pipeline = Self {
            inner,
            bus_thread: Some(bus_thread),
        };
        Ok((pipeline, receiver))
    }

    /// Opens a file and plays it from `start`; `pause` right after keeps it still.
    pub fn open(&self, path: &Path, subtitle: Option<&Path>, start: Duration) {
        let _ops = self.inner.ops();
        self.inner.state().wanted = PlayState::Playing;
        self.inner.state().is_software_only = false;
        self.inner.open(path, subtitle, start);
    }

    /// The file to go on with, without a gap, when this one ends.
    pub fn queue_next(&self, path: Option<PathBuf>) {
        self.inner.state().queued = path;
    }

    pub fn play(&self) {
        self.inner.want(PlayState::Playing);
    }

    pub fn pause(&self) {
        self.inner.want(PlayState::Paused);
    }

    /// Goes back to the start and stays there.
    pub fn stop(&self) {
        self.inner.want(PlayState::Stopped);
        self.seek(Duration::ZERO);
    }

    pub fn state(&self) -> PlayState {
        self.inner.state().wanted
    }

    pub fn seek(&self, position: Duration) {
        let _ops = self.inner.ops();
        self.inner.seek(position);
    }

    /// Whether the picture is still on its way to the place last asked for.
    pub fn is_seeking(&self) -> bool {
        let state = self.inner.state();
        state.target.is_some() || state.opening.is_some()
    }

    /// One frame on or back; meant for a paused video.
    pub fn step(&self, direction: Direction) {
        let frame_time = self.inner.frames.frame_time();
        let position = self.position();
        self.seek(match direction {
            Direction::Forward => position + frame_time,
            Direction::Back => position.saturating_sub(frame_time),
        });
    }

    pub fn set_speed(&self, speed: f64) {
        let _ops = self.inner.ops();
        self.inner.state().speed = speed.clamp(MIN_SPEED, MAX_SPEED);
        let position = self.inner.position();
        self.inner.seek(position);
    }

    pub fn speed(&self) -> f64 {
        self.inner.state().speed
    }

    /// 1.0 is 100%. On a cubic scale, so 50% sounds about half as loud.
    pub fn set_volume(&self, volume: f64) {
        self.inner.playbin.set_property("volume", volume.max(0.0).powi(3));
    }

    pub fn set_muted(&self, is_muted: bool) {
        self.inner.playbin.set_property("mute", is_muted);
    }

    pub fn position(&self) -> Duration {
        self.inner.position()
    }

    pub fn length(&self) -> Option<Duration> {
        self.inner.length()
    }

    pub fn frames(&self) -> FrameSource {
        self.inner.frames.clone()
    }
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        self.inner.is_closing.store(true, Ordering::Release);
        {
            let _ops = self.inner.ops();
            let _ = self.inner.playbin.set_state(gst::State::Null);
        }
        if let Some(thread) = self.bus_thread.take() {
            let _ = thread.join();
        }
        set_hardware_decoders(true);
    }
}

impl Inner {
    fn ops(&self) -> MutexGuard<'_, ()> {
        self.ops.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn send(&self, event: Event) {
        // The receiver is only gone while the player closes.
        let _ = self.events.send(event);
    }

    fn open(&self, path: &Path, subtitle: Option<&Path>, start: Duration) {
        // Also empties the bus of what the file before still had to say.
        let _ = self.playbin.set_state(gst::State::Null);
        let is_software_only = {
            let mut state = self.state();
            *state = State {
                wanted: state.wanted,
                speed: state.speed,
                is_software_only: state.is_software_only,
                path: path.to_owned(),
                subtitle: subtitle.map(Path::to_owned),
                opening: Some(Opening {
                    start,
                    has_jumped: false,
                }),
                last_position: start,
                ..State::default()
            };
            state.is_software_only
        };
        if !path.is_file() {
            self.state().opening = None;
            return self.send(Event::Failed(PlayError::Missing));
        }
        set_hardware_decoders(!is_software_only);
        let uri = |path: &Path| {
            std::path::absolute(path)
                .ok()
                .and_then(|path| glib::filename_to_uri(path, None).ok())
        };
        self.playbin.set_property("uri", uri(path));
        self.playbin.set_property("suburi", subtitle.and_then(uri));
        // A failure is also reported on the bus.
        let _ = self.playbin.set_state(gst::State::Paused);
    }

    fn want(&self, wanted: PlayState) {
        let _ops = self.ops();
        let is_open = {
            let mut state = self.state();
            state.wanted = wanted;
            state.opening.is_none() && !state.path.as_os_str().is_empty()
        };
        if is_open {
            self.apply_wanted();
        }
    }

    fn apply_wanted(&self) {
        let wanted = match self.state().wanted {
            PlayState::Playing => gst::State::Playing,
            PlayState::Paused | PlayState::Stopped => gst::State::Paused,
        };
        let _ = self.playbin.set_state(wanted);
    }

    /// Jumps to `position`. While a jump is still under way only the newest request waits, so holding a key or dragging
    /// the bar never piles up work.
    fn seek(&self, position: Duration) {
        let position = self.length().map_or(position, |length| position.min(length));
        {
            let mut state = self.state();
            if let Some(opening) = &mut state.opening
                && !opening.has_jumped
            {
                opening.start = position;
                return;
            }
            if state.target.is_some() {
                state.next_target = Some(position);
                return;
            }
            state.target = Some(position);
        }
        self.jump(position);
    }

    fn jump(&self, position: Duration) {
        let speed = self.state().speed;
        let jumped = self.playbin.seek(
            speed,
            gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE,
            gst::SeekType::Set,
            clock(position),
            gst::SeekType::None,
            gst::ClockTime::NONE,
        );
        if jumped.is_err() {
            let mut state = self.state();
            state.target = None;
            state.next_target = None;
        }
    }

    fn position(&self) -> Duration {
        let mut state = self.state();
        if let Some(opening) = state.opening {
            return opening.start;
        }
        if let Some(target) = state.next_target.or(state.target) {
            return target;
        }
        if let Some(position) = self.playbin.query_position::<gst::ClockTime>() {
            state.last_position = position.into();
        }
        state.last_position
    }

    fn length(&self) -> Option<Duration> {
        self.playbin
            .query_duration::<gst::ClockTime>()
            .filter(|length| !length.is_zero())
            .map(Duration::from)
    }

    /// Called from a decoder thread shortly before the file ends.
    fn hand_over_queued(&self) {
        let mut state = self.state();
        let Some(path) = state.queued.take() else { return };
        let uri = std::path::absolute(&path)
            .ok()
            .and_then(|path| glib::filename_to_uri(path, None).ok());
        let Some(uri) = uri else { return };
        state.switching = Some((path, Tags::default()));
        drop(state);
        self.playbin.set_property("uri", uri);
    }

    fn on_message(&self, message: &gst::Message) {
        use gst::MessageView;
        let _ops = self.ops();
        if self.state().path.as_os_str().is_empty() {
            return;
        }
        match message.view() {
            MessageView::AsyncDone(_) => self.on_settled(),
            MessageView::StreamsSelected(selected) => {
                let has_video = selected
                    .streams()
                    .any(|stream| stream.stream_type().contains(gst::StreamType::VIDEO));
                self.state().has_video = has_video;
            }
            MessageView::StreamStart(_) => self.on_stream_start(),
            MessageView::Tag(tag) => self.on_tags(&tag.tags()),
            MessageView::Element(element) => {
                if let Some(format) = events::missing_format(element) {
                    self.state().missing = Some(format);
                }
            }
            MessageView::ClockLost(_) => {
                let _ = self.playbin.set_state(gst::State::Paused);
                self.apply_wanted();
            }
            MessageView::Eos(_) => self.send(Event::End),
            MessageView::Error(error) => self.on_error(error),
            _ => {}
        }
    }

    /// The pipeline has a frame ready: after opening, or after a jump.
    fn on_settled(&self) {
        let speed_is_changed = |state: &State| (state.speed - 1.0).abs() > f64::EPSILON;
        let mut state = self.state();
        if let Some(mut opening) = state.opening {
            if !opening.has_jumped && (!opening.start.is_zero() || speed_is_changed(&state)) {
                opening.has_jumped = true;
                state.opening = Some(opening);
                drop(state);
                return self.jump(opening.start);
            }
            state.opening = None;
            let (has_video, missing) = (state.has_video, state.missing.take());
            drop(state);
            if let Some(format) = missing {
                self.send(Event::PartMissing(format));
            }
            self.send(Event::Ready {
                has_video,
                length: self.length(),
            });
            return self.apply_wanted();
        }
        state.target = state.next_target.take();
        let target = state.target;
        drop(state);
        if let Some(target) = target {
            self.jump(target);
        }
    }

    fn on_stream_start(&self) {
        let mut state = self.state();
        let Some((path, tags)) = state.switching.take() else {
            return;
        };
        state.path = path;
        state.subtitle = None;
        state.tags = tags.clone();
        state.last_position = Duration::ZERO;
        drop(state);
        self.send(Event::Advanced);
        self.send(Event::Tags(tags));
    }

    fn on_tags(&self, list: &gst::TagListRef) {
        let mut state = self.state();
        // In a video, the tags of a stream name that stream ("Commentary"), not the film.
        if state.has_video && list.scope() == gst::TagScope::Stream {
            return;
        }
        if let Some((_, tags)) = &mut state.switching {
            return tags.merge(list);
        }
        let before = state.tags.clone();
        state.tags.merge(list);
        if state.tags != before {
            let tags = state.tags.clone();
            drop(state);
            self.send(Event::Tags(tags));
        }
    }

    fn on_error(&self, error: &gst::message::Error) {
        let is_hardware = error.src().is_some_and(|source| source.name().starts_with("va"));
        let position = self.position();
        let mut state = self.state();
        if is_hardware && !state.is_software_only {
            state.is_software_only = true;
            let (path, subtitle) = (state.path.clone(), state.subtitle.clone());
            drop(state);
            return self.open(&path, subtitle.as_deref(), position);
        }
        let was_switching = state.switching.take().is_some();
        let missing = state.missing.take();
        state.opening = None;
        state.target = None;
        state.next_target = None;
        state.path = PathBuf::new();
        drop(state);
        let _ = self.playbin.set_state(gst::State::Null);
        if was_switching {
            self.send(Event::Advanced);
        }
        self.send(Event::Failed(events::play_error(&error.error(), missing)));
    }
}

/// Lets GStreamer pick the graphics chip's decoders, or keeps it to software.
fn set_hardware_decoders(is_allowed: bool) {
    use std::sync::OnceLock;
    static RANKS: OnceLock<Vec<(gst::PluginFeature, gst::Rank)>> = OnceLock::new();
    let ranks = RANKS.get_or_init(|| {
        gst::Registry::get()
            .features_by_plugin("va")
            .into_iter()
            .filter(|feature| feature.name().ends_with("dec"))
            .map(|feature| {
                let rank = feature.rank();
                (feature, rank)
            })
            .collect()
    });
    for (feature, rank) in ranks {
        feature.set_rank(if is_allowed { *rank } else { gst::Rank::NONE });
    }
}
