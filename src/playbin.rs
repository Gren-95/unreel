//! Builds GStreamer's `playbin3`, and builds another when a file got stuck in it.

use std::sync::{Arc, PoisonError, Weak};

use gstreamer as gst;
use gstreamer::glib;
use gstreamer::prelude::*;
use tokio::sync::mpsc::UnboundedSender;

use crate::engine::Inner;
use crate::events::{Event, PlayError};
use crate::frames::FrameSource;
use crate::pipeline::Sinks;
use crate::{spectrum, textpads};

#[derive(Debug, Clone)]
pub struct Playbin {
    pub pipeline: gst::Pipeline,
    /// Measures the sound for the bars on the music page.
    pub meter: Option<gst::Element>,
}

pub fn unreadable(error: impl std::fmt::Display) -> PlayError {
    PlayError::Unreadable(error.to_string())
}

impl Playbin {
    pub fn new(sinks: Sinks, frames: &FrameSource, events: &UnboundedSender<Event>) -> Result<Self, PlayError> {
        let pipeline = gst::ElementFactory::make("playbin3")
            .build()
            .map_err(unreadable)?
            .downcast::<gst::Pipeline>()
            .map_err(|_| PlayError::Unreadable("playbin3 is not a pipeline".to_owned()))?;
        if sinks == Sinks::AudioOnly {
            pipeline.set_property_from_str("flags", "audio+soft-volume");
        } else {
            pipeline.set_property_from_str("flags", "video+audio+soft-volume+deinterlace");
            let events = events.clone();
            let sink = frames.sink(move || drop(events.send(Event::Frame)));
            pipeline.set_property("video-sink", sink.map_err(unreadable)?);
        }
        if sinks == Sinks::Test || cfg!(feature = "silent") {
            let sink = gst::ElementFactory::make("fakesink").property("sync", true).build();
            pipeline.set_property("audio-sink", sink.map_err(unreadable)?);
        }
        let (filter, meter) = sound_filter(sinks != Sinks::AudioOnly).map_err(unreadable)?;
        pipeline.set_property("audio-filter", filter);
        Ok(Self { pipeline, meter })
    }

    /// Lets the player answer what GStreamer asks while it opens files.
    pub fn connect(&self, inner: &Arc<Inner>) {
        let weak = Arc::downgrade(inner);
        self.pipeline.connect("about-to-finish", false, move |_| {
            if let Some(inner) = weak.upgrade() {
                inner.hand_over_queued();
            }
            None
        });
        let weak = Arc::downgrade(inner);
        let subtitles = inner.subtitles.clone();
        self.pipeline.connect_deep_element_added(move |_, _, element| {
            if element
                .factory()
                .is_some_and(|factory| factory.name() == "uridecodebin3")
            {
                ask_for_streams(element, weak.clone());
            }
            textpads::watch(element, &subtitles);
        });
    }
}

impl Inner {
    fn current(&self) -> Playbin {
        self.playbin.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn playbin(&self) -> gst::Pipeline {
        self.current().pipeline
    }

    pub fn meter(&self) -> Option<gst::Element> {
        self.current().meter
    }

    /// Goes on with a new playbin. One in which a file got stuck keeps connections that were half made, and GStreamer
    /// ends the whole program when it finds them while it opens the next file.
    pub fn renew_playbin(&self) -> Result<(), PlayError> {
        let Some(inner) = self.me.upgrade() else { return Ok(()) };
        let old = self.playbin();
        let new = Playbin::new(self.sinks, &self.frames, &self.events)?;
        for name in ["volume", "mute"] {
            new.pipeline.set_property_from_value(name, &old.property_value(name));
        }
        new.connect(&inner);
        *self.playbin.lock().unwrap_or_else(PoisonError::into_inner) = new;
        Ok(())
    }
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
