//! One GStreamer pipeline (playbin3) that plays one file after another.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::thread::JoinHandle;
use std::time::Duration;

use gstreamer as gst;
use gstreamer::glib;
use gstreamer::prelude::*;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use crate::command::Direction;
use crate::engine::{Inner, State, set_hardware_decoders};
use crate::events::{Event, PlayError, PlayState, Tags};
use crate::frames::FrameSource;
use crate::languages::Languages;
use crate::spectrum::{self, Levels, Spectrum};
use crate::subtitles::Subtitles;
use crate::textpads;
use crate::tracks::Tracks;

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

#[derive(Debug)]
pub struct Pipeline {
    inner: Arc<Inner>,
    bus_thread: Option<JoinHandle<()>>,
}

fn unreadable(error: impl std::fmt::Display) -> PlayError {
    PlayError::Unreadable(error.to_string())
}

/// Lets the player answer which of a file's streams to play.
fn ask_for_streams(decoder: &gst::Element, inner: Weak<Inner>) {
    decoder.connect("select-stream", false, move |values| {
        let is_wanted = || {
            let collection = values.get(1)?.get::<gst::StreamCollection>().ok()?;
            let stream = values.get(2)?.get::<gst::Stream>().ok()?;
            Some(inner.upgrade()?.wants_stream(&collection, &stream))
        };
        // -1 leaves it to GStreamer.
        Some(is_wanted().map_or(-1, i32::from).to_value())
    });
}

/// Keeps the pitch when the speed changes and, with `is_metered`, measures the sound.
fn sound_filter(is_metered: bool) -> Result<(gst::Element, Option<gst::Element>), glib::Error> {
    if !is_metered {
        return Ok((gst::parse::bin_from_description("scaletempo", true)?.upcast(), None));
    }
    let bin = gst::parse::bin_from_description("scaletempo ! audioconvert ! spectrum name=meter", true)?;
    let meter = bin.by_name("meter");
    if let Some(meter) = &meter {
        meter.set_property("bands", spectrum::BANDS);
        meter.set_property("interval", spectrum::INTERVAL.as_nanos() as u64);
        meter.set_property("threshold", spectrum::SILENCE as i32);
        // Only for music, once it is known what plays.
        meter.set_property("post-messages", false);
    }
    Ok((bin.upcast(), meter))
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
        let subtitles = Subtitles::default();
        if sinks == Sinks::AudioOnly {
            playbin.set_property_from_str("flags", "audio+soft-volume");
        } else {
            playbin.set_property_from_str("flags", "video+audio+soft-volume+deinterlace");
            let frame_events = events.clone();
            let sink = frames.sink(move || drop(frame_events.send(Event::Frame)));
            playbin.set_property("video-sink", sink.map_err(unreadable)?);
        }
        if sinks == Sinks::Test || cfg!(feature = "silent") {
            let sink = gst::ElementFactory::make("fakesink").property("sync", true).build();
            playbin.set_property("audio-sink", sink.map_err(unreadable)?);
        }
        let (filter, meter) = sound_filter(sinks != Sinks::AudioOnly).map_err(unreadable)?;
        playbin.set_property("audio-filter", filter);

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
            subtitles: subtitles.clone(),
            meter,
            levels: Levels::default(),
            is_closing: AtomicBool::new(false),
        });
        let weak = Arc::downgrade(&inner);
        inner.playbin.connect("about-to-finish", false, move |_| {
            if let Some(inner) = weak.upgrade() {
                inner.hand_over_queued();
            }
            None
        });
        let weak = Arc::downgrade(&inner);
        inner.playbin.connect_deep_element_added(move |_, _, element| {
            if element
                .factory()
                .is_some_and(|factory| factory.name() == "uridecodebin3")
            {
                ask_for_streams(element, weak.clone());
            }
            textpads::watch(element, &subtitles);
        });
        let bus = inner.playbin.bus().expect("a pipeline has a bus");
        let reader = Arc::clone(&inner);
        let bus_thread = std::thread::spawn(move || {
            while !reader.is_closing.load(Ordering::Acquire) {
                if let Some(message) = bus.timed_pop(BUS_WAIT) {
                    reader.on_message(&message);
                }
                reader.reopen_if_stuck();
            }
        });
        let pipeline = Self {
            inner,
            bus_thread: Some(bus_thread),
        };
        Ok((pipeline, receiver))
    }

    /// Opens a file and plays it from `start`; `pause` right after keeps it still. Of the subtitle files beside it the
    /// first is shown.
    pub fn open(&self, path: &Path, subtitle_files: &[PathBuf], start: Duration) {
        let _ops = self.inner.ops();
        self.inner.open(path, subtitle_files, start);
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

    /// For the files opened from now on.
    pub fn set_languages(&self, languages: Languages) {
        self.inner.state().languages = languages;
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

    /// How loud each pitch is of what is heard now; only of music, and only while it plays.
    pub fn heard(&self) -> Option<Spectrum> {
        if self.state() != PlayState::Playing || self.is_seeking() {
            return None;
        }
        let now = self.inner.playbin.current_running_time()?;
        self.inner.levels.at(now.into())
    }

    /// The file that plays; none after a failure.
    pub fn path(&self) -> Option<PathBuf> {
        Some(self.inner.state().path.clone()).filter(|path| !path.as_os_str().is_empty())
    }

    /// Whether the file has not shown anything yet.
    pub fn is_opening(&self) -> bool {
        self.inner.state().opening.is_some()
    }

    /// Whether playing has come to the end and is still there.
    pub fn has_ended(&self) -> bool {
        self.inner.state().has_ended
    }

    pub fn tags(&self) -> Tags {
        self.inner.state().tags.clone()
    }

    pub fn tracks(&self) -> Tracks {
        self.inner.state().tracks.clone()
    }

    pub fn has_video(&self) -> bool {
        self.inner.state().has_video
    }

    /// Shows one of the subtitle files the current file was opened with.
    pub fn select_subtitle_file(&self, index: usize) {
        let _ops = self.inner.ops();
        self.inner.select_subtitle_file(index);
    }

    pub fn select_audio(&self, index: usize) {
        let _ops = self.inner.ops();
        self.inner.select_audio(index);
    }

    /// An index of `Tracks::subtitles`; `None` shows none.
    pub fn select_subtitle(&self, index: Option<usize>) {
        let _ops = self.inner.ops();
        self.inner.select_subtitle(index);
    }

    /// Seconds the subtitles come later (or, negative, earlier).
    pub fn set_subtitle_delay(&self, seconds: f64) {
        self.inner.subtitles.set_delay(seconds);
    }

    pub fn position(&self) -> Duration {
        self.inner.position()
    }

    pub fn length(&self) -> Option<Duration> {
        self.inner.length()
    }

    /// The subtitles to draw over the frames.
    pub fn subtitles(&self) -> Subtitles {
        self.inner.subtitles.clone()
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
