//! Media files for the tests, made on the spot with GStreamer's test sources.
#![allow(dead_code)] // each test file uses its own part

use std::path::{Path, PathBuf};

use gstreamer as gst;
use gstreamer::prelude::*;

/// A temporary folder of its own, removed at the end.
pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("dots-player-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs a pipeline description that ends in `filesink name=out` until it is done.
pub fn make(description: &str, path: &Path) -> PathBuf {
    gst::init().unwrap();
    let pipeline = gst::parse::launch(description)
        .unwrap()
        .downcast::<gst::Pipeline>()
        .unwrap();
    pipeline
        .by_name("out")
        .unwrap()
        .set_property("location", path.to_str().unwrap());
    pipeline.set_state(gst::State::Playing).unwrap();
    let message = pipeline.bus().unwrap().timed_pop_filtered(
        gst::ClockTime::from_seconds(20),
        &[gst::MessageType::Eos, gst::MessageType::Error],
    );
    pipeline.set_state(gst::State::Null).unwrap();
    match message.as_ref().map(|message| message.view()) {
        Some(gst::MessageView::Eos(_)) => path.to_owned(),
        other => panic!("making {}: {other:?}", path.display()),
    }
}

pub const FPS: u32 = 25;

/// Picture and sound, VP8 and Vorbis in Matroska.
pub fn video(dir: &Path, name: &str, secs: u32) -> PathBuf {
    let frames = secs * FPS;
    make(
        &format!(
            "videotestsrc num-buffers={frames} ! video/x-raw,width=160,height=120,framerate={FPS}/1 ! \
             vp8enc deadline=1 keyframe-max-dist=10 ! queue ! matroskamux name=mux ! filesink name=out \
             audiotestsrc num-buffers={frames} samplesperbuffer=1920 ! audio/x-raw,rate=48000 ! audioconvert ! \
             vorbisenc ! queue ! mux."
        ),
        &dir.join(name),
    )
}

/// Sound only, FLAC.
pub fn audio(dir: &Path, name: &str, secs: u32) -> PathBuf {
    make(
        &format!(
            "audiotestsrc num-buffers={} samplesperbuffer=1920 ! audio/x-raw,rate=48000,channels=2 ! audioconvert ! \
             taginject tags=\"title=Song,artist=Someone,album=Record\" ! flacenc ! filesink name=out",
            secs * FPS
        ),
        &dir.join(name),
    )
}

/// A video file whose contents are noise.
pub fn corrupt(dir: &Path) -> PathBuf {
    let path = dir.join("corrupt.mkv");
    let noise: Vec<u8> = (0..20_000_u32)
        .map(|n| (n.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    std::fs::write(&path, noise).unwrap();
    path
}
