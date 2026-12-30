//! Where decoded frames wait for the window: only the newest is kept.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;

use crate::frame::Rotation;

const DEFAULT_FRAME_TIME: Duration = Duration::from_millis(40);

/// The picture formats the shader reads: 8 and 10 bits, brightness and colour in two planes.
const SINK: &str = "videoconvert n-threads=4 ! appsink name=frames max-buffers=2 drop=true enable-last-sample=false \
                    caps=\"video/x-raw,format=(string){NV12,P010_10LE}\"";

/// A decoded picture as it comes out of the pipeline.
#[derive(Debug, Clone)]
pub struct Shot {
    pub sample: gst::Sample,
    pub rotation: Rotation,
}

#[derive(Debug, Default)]
struct Slot {
    shot: Mutex<Option<Shot>>,
    frame_time: Mutex<Option<Duration>>,
    is_waiting: AtomicBool,
}

/// A handle on the newest frame.
#[derive(Debug, Clone, Default)]
pub struct FrameSource(Arc<Slot>);

impl FrameSource {
    /// The newest frame, once.
    pub fn take(&self) -> Option<Shot> {
        self.0.is_waiting.store(false, Ordering::Release);
        self.0.shot.lock().unwrap_or_else(PoisonError::into_inner).take()
    }

    /// How long one frame shows.
    pub fn frame_time(&self) -> Duration {
        let known = *self.0.frame_time.lock().unwrap_or_else(PoisonError::into_inner);
        known.unwrap_or(DEFAULT_FRAME_TIME)
    }

    /// Puts a frame in; true when the reader has taken the one before, so it needs to hear about this one.
    fn put(&self, shot: Shot) -> bool {
        let frame_time = shot.sample.caps().and_then(frame_time);
        *self.0.frame_time.lock().unwrap_or_else(PoisonError::into_inner) = frame_time;
        *self.0.shot.lock().unwrap_or_else(PoisonError::into_inner) = Some(shot);
        !self.0.is_waiting.swap(true, Ordering::AcqRel)
    }

    /// The end of the pipeline that fills this. `notify` is called when there is a frame to take.
    pub fn sink(&self, notify: impl Fn() + Send + Sync + 'static) -> Result<gst::Element, gst::glib::Error> {
        let bin = gst::parse::bin_from_description(SINK, true)?;
        let sink = bin
            .by_name("frames")
            .and_then(|element| element.downcast::<gst_app::AppSink>().ok())
            .expect("the appsink named in SINK");
        let notify = Arc::new(notify);
        let arrived =
            move |source: &FrameSource, sink: &gst_app::AppSink, sample: Result<gst::Sample, gst::glib::BoolError>| {
                let sample = sample.map_err(|_| gst::FlowError::Eos)?;
                let rotation = rotation(sink);
                if source.put(Shot { sample, rotation }) {
                    notify();
                }
                Ok(gst::FlowSuccess::Ok)
            };
        let (first, playing) = (self.clone(), self.clone());
        let first_arrived = arrived.clone();
        sink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_preroll(move |sink| first_arrived(&first, sink, sink.pull_preroll()))
                .new_sample(move |sink| arrived(&playing, sink, sink.pull_sample()))
                .build(),
        );
        Ok(bin.upcast())
    }
}

/// What the tags that came before the picture say about its direction.
fn rotation(sink: &gst_app::AppSink) -> Rotation {
    let Some(pad) = sink.static_pad("sink") else {
        return Rotation::None;
    };
    (0..)
        .map_while(|index| pad.sticky_event::<gst::event::Tag>(index))
        .filter_map(|event| {
            let tag = event.tag().get::<gst::tags::ImageOrientation>()?;
            Some(Rotation::from_tag(tag.get()))
        })
        .last()
        .unwrap_or_default()
}

fn frame_time(caps: &gst::CapsRef) -> Option<Duration> {
    let fps = gst_video::VideoInfo::from_caps(caps).ok()?.fps();
    (fps.numer() > 0 && fps.denom() > 0)
        .then(|| Duration::from_secs_f64(f64::from(fps.denom()) / f64::from(fps.numer())))
}
