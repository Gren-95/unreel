//! What the pipeline is doing, and what it does when GStreamer reports something.
//!
//! GStreamer reports on its bus, which a thread of its own reads. `ops` is held while a call or a bus message changes
//! what the pipeline does, so the two never mix. The decoder threads never take it: they only touch `state`, and
//! `state` is never held while the pipeline is told something, as that can wait for those threads.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::glib;
use gstreamer::prelude::*;
use tokio::sync::mpsc::UnboundedSender;

use crate::events::{self, Event, PlayError, PlayState, Tags};
use crate::frames::FrameSource;
use crate::languages::Languages;
use crate::pipeline::Sinks;
use crate::playbin::Playbin;
use crate::spectrum::{Levels, Spectrum};
use crate::subtitles::Subtitles;
use crate::tracks::{SubtitleChoice, Tracks};

const STUCK_AFTER: Duration = Duration::from_secs(3);

fn clock(time: Duration) -> gst::ClockTime {
    gst::ClockTime::try_from(time).unwrap_or(gst::ClockTime::MAX)
}

#[derive(Debug, Default)]
pub struct State {
    pub wanted: PlayState,
    pub path: PathBuf,
    /// The subtitle files beside the video.
    pub subtitle_files: Vec<PathBuf>,
    /// The streams GStreamer was last told to play.
    pub playing_streams: Vec<String>,
    /// Another track was picked; when it is there, the last seconds play again from it.
    pub is_changing_track: bool,
    pub collection: Option<gst::StreamCollection>,
    pub tracks: Tracks,
    pub sound_choice: Option<usize>,
    pub subtitle_choice: SubtitleChoice,
    /// Set until the file shows its first frame at the place it should start.
    pub opening: Option<Opening>,
    pub speed: f64,
    pub languages: Languages,
    pub has_video: bool,
    /// The place being jumped to, and the one asked for since.
    pub target: Option<Duration>,
    pub next_target: Option<Duration>,
    pub last_position: Duration,
    pub has_ended: bool,
    /// Since when the pipeline owes a picture, and whether it was opened again because that took too long.
    pub waiting_since: Option<Instant>,
    pub has_reopened: bool,
    pub queued: Option<PathBuf>,
    /// The queued file has been handed over but is not heard yet; its path and tags wait here.
    pub switching: Option<(PathBuf, Tags)>,
    pub tags: Tags,
    pub missing: Option<String>,
    pub is_software_only: bool,
}

impl State {
    fn is_speed_changed(&self) -> bool {
        (self.speed - 1.0).abs() > f64::EPSILON
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Opening {
    pub start: Duration,
    pub has_jumped: bool,
}

#[derive(Debug)]
pub struct Inner {
    pub me: Weak<Inner>,
    pub sinks: Sinks,
    pub playbin: Mutex<Playbin>,
    pub events: UnboundedSender<Event>,
    pub ops: Mutex<()>,
    pub state: Mutex<State>,
    pub frames: FrameSource,
    pub subtitles: Subtitles,
    pub levels: Levels,
    pub is_closing: AtomicBool,
}

impl Inner {
    pub fn ops(&self) -> MutexGuard<'_, ()> {
        self.ops.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn send(&self, event: Event) {
        // The receiver is only gone while the player closes.
        let _ = self.events.send(event);
    }

    /// Opens a file from the beginning of the user's choices: no track picked yet, hardware decoding allowed.
    pub fn open(&self, path: &Path, subtitle_files: &[PathBuf], start: Duration) {
        {
            let mut state = self.state();
            *state = State {
                wanted: PlayState::Playing,
                speed: state.speed,
                languages: state.languages.clone(),
                path: path.to_owned(),
                subtitle_files: subtitle_files.to_vec(),
                waiting_since: state.waiting_since,
                ..State::default()
            };
        }
        self.subtitles.clear();
        self.start(start);
    }

    /// Opens the file of the state (again), at `start`.
    pub fn start(&self, start: Duration) {
        // Also empties the bus of what the file before still had to say.
        let _ = self.playbin().set_state(gst::State::Null);
        let is_unfinished = self.state().waiting_since.is_some();
        if is_unfinished && let Err(error) = self.renew_playbin() {
            return self.fail(error);
        }
        let (path, is_software_only) = {
            let mut state = self.state();
            state.opening = Some(Opening {
                start,
                has_jumped: false,
            });
            state.last_position = start;
            state.has_ended = false;
            state.waiting_since = Some(Instant::now());
            state.target = None;
            state.next_target = None;
            state.missing = None;
            state.playing_streams.clear();
            if let Some((next, _)) = state.switching.take() {
                state.queued = Some(next);
            }
            (state.path.clone(), state.is_software_only)
        };
        if !path.is_file() {
            return self.fail(PlayError::Missing);
        }
        set_hardware_decoders(!is_software_only);
        self.playbin().set_property("uri", uri(&path));
        // A failure is also reported on the bus.
        let _ = self.playbin().set_state(gst::State::Paused);
    }

    fn fail(&self, error: PlayError) {
        {
            let mut state = self.state();
            state.opening = None;
            state.path = PathBuf::new();
        }
        self.send(Event::Failed(error));
    }

    pub fn want(&self, wanted: PlayState) {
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
        let _ = self.playbin().set_state(wanted);
    }

    /// Jumps to `position`. While a jump is still under way only the newest request waits, so holding a key or dragging
    /// the bar never piles up work.
    pub fn seek(&self, position: Duration) {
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

    pub fn jump(&self, position: Duration) {
        // Once the next song is handed over, a jump would land in that one.
        if self.state().switching.is_some() {
            return self.start(position);
        }
        let speed = {
            let mut state = self.state();
            state.waiting_since = Some(Instant::now());
            state.has_ended = false;
            state.speed
        };
        let jumped = self.playbin().seek(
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

    pub fn position(&self) -> Duration {
        let mut state = self.state();
        if let Some(opening) = state.opening {
            return opening.start;
        }
        if let Some(target) = state.next_target.or(state.target) {
            return target;
        }
        if let Some(position) = self.playbin().query_position::<gst::ClockTime>() {
            state.last_position = position.into();
        }
        state.last_position
    }

    pub fn length(&self) -> Option<Duration> {
        self.playbin()
            .query_duration::<gst::ClockTime>()
            .filter(|length| !length.is_zero())
            .map(Duration::from)
    }

    /// Called from a decoder thread shortly before the file ends.
    pub fn hand_over_queued(&self) {
        let mut state = self.state();
        // GStreamer would play the next song at normal speed.
        if state.is_speed_changed() {
            return;
        }
        let Some(path) = state.queued.take() else { return };
        let uri = std::path::absolute(&path)
            .ok()
            .and_then(|path| glib::filename_to_uri(path, None).ok());
        let Some(uri) = uri else { return };
        state.switching = Some((path, Tags::default()));
        drop(state);
        self.playbin().set_property("uri", uri);
    }

    pub fn on_message(&self, from: &gst::Pipeline, message: &gst::Message) {
        use gst::MessageView;
        let _ops = self.ops();
        if self.state().path.as_os_str().is_empty() || *from != self.playbin() {
            return;
        }
        match message.view() {
            MessageView::AsyncDone(_) => self.on_settled(),
            MessageView::StreamCollection(message) => self.on_collection(message.stream_collection()),
            MessageView::StreamsSelected(selected) => self.on_streams_selected(selected),
            MessageView::StreamStart(_) => self.on_stream_start(),
            MessageView::Tag(tag) => self.on_tags(&tag.tags()),
            MessageView::Element(element) => {
                if let Some((time, spectrum)) = Spectrum::read(element) {
                    return self.levels.push(time, spectrum);
                }
                if let Some(format) = events::missing_format(element) {
                    self.state().missing = Some(format);
                }
            }
            MessageView::DurationChanged(_) if self.state().switching.is_none() => {
                if let Some(length) = self.length() {
                    self.send(Event::Length(length));
                }
            }
            MessageView::ClockLost(_) => {
                let _ = self.playbin().set_state(gst::State::Paused);
                self.apply_wanted();
            }
            MessageView::Eos(_) => {
                {
                    let mut state = self.state();
                    state.waiting_since = None;
                    state.target = None;
                    state.next_target = None;
                    state.has_ended = true;
                }
                self.send(Event::End);
            }
            MessageView::Error(error) => self.on_error(error),
            _ => {}
        }
    }

    /// The pipeline has a frame ready: after opening, or after a jump.
    fn on_settled(&self) {
        let mut state = self.state();
        state.waiting_since = None;
        if let Some(mut opening) = state.opening {
            if !opening.has_jumped && (!opening.start.is_zero() || state.is_speed_changed()) {
                opening.has_jumped = true;
                state.opening = Some(opening);
                drop(state);
                return self.jump(opening.start);
            }
            state.opening = None;
            let (has_video, missing) = (state.has_video, state.missing.take());
            drop(state);
            self.refresh_tracks();
            if let Some(meter) = self.meter() {
                meter.set_property("post-messages", !has_video);
            }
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

    /// GStreamer now and then never gets a picture out of a very small file, as its streams end while it still sorts
    /// them. Opening the file again helps.
    pub fn reopen_if_stuck(&self) {
        let _ops = self.ops();
        {
            let mut state = self.state();
            let is_stuck = state.waiting_since.is_some_and(|since| since.elapsed() > STUCK_AFTER);
            if !is_stuck || state.has_reopened || state.path.as_os_str().is_empty() {
                return;
            }
            state.has_reopened = true;
        }
        self.start(self.position());
    }

    fn on_stream_start(&self) {
        let mut state = self.state();
        let Some((path, tags)) = state.switching.take() else {
            return;
        };
        state.path = path;
        state.tags = tags.clone();
        state.last_position = Duration::ZERO;
        drop(state);
        self.send(Event::Advanced);
        self.send(Event::Tags(tags));
    }

    fn on_tags(&self, list: &gst::TagListRef) {
        for (name, font) in events::fonts(list) {
            self.subtitles.add_font(&name, &font);
        }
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
            drop(state);
            return self.start(position);
        }
        // It is the next song that does not play: this one goes on, and the next is opened by itself after it.
        if state.switching.take().is_some() {
            drop(state);
            return self.start(position);
        }
        let missing = state.missing.take();
        state.opening = None;
        state.target = None;
        state.next_target = None;
        state.path = PathBuf::new();
        drop(state);
        let _ = self.playbin().set_state(gst::State::Null);
        self.send(Event::Failed(events::play_error(&error.error(), missing)));
    }
}

/// Lets GStreamer pick the graphics chip's decoders, or keeps it to software.
pub fn set_hardware_decoders(is_allowed: bool) {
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

fn uri(path: &Path) -> Option<glib::GString> {
    glib::filename_to_uri(std::path::absolute(path).ok()?, None).ok()
}
