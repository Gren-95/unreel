//! What the pipeline reports, and how GStreamer's messages turn into it.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use gstreamer as gst;
use gstreamer::glib;

use crate::tracks::Tracks;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlayState {
    Playing,
    Paused,
    #[default]
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Tags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    /// The cover, as the picture file in the media file.
    pub art: Option<Arc<Vec<u8>>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayError {
    Missing,
    /// The format there is no decoder for.
    NoDecoder(String),
    Unreadable(String),
}

impl fmt::Display for PlayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlayError::Missing => f.write_str("file not found"),
            PlayError::NoDecoder(format) => write!(f, "no decoder for {format}"),
            PlayError::Unreadable(why) => f.write_str(why),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The file is open and its first frame is there.
    Ready {
        has_video: bool,
        length: Option<Duration>,
    },
    /// The length became known, or known better, while playing.
    Length(Duration),
    /// A new frame can be taken.
    Frame,
    Tags(Tags),
    Tracks(Tracks),
    /// Part of the file (its sound or its picture) has a format there is no decoder for; the rest plays.
    PartMissing(String),
    /// The queued file has started by itself.
    Advanced,
    End,
    Failed(PlayError),
}

impl Tags {
    /// Takes over what `list` has.
    pub fn merge(&mut self, list: &gst::TagListRef) {
        let text = |value: &str| Some(value.trim().to_owned()).filter(|value| !value.is_empty());
        if let Some(title) = list.get::<gst::tags::Title>() {
            self.title = text(title.get());
        }
        if let Some(artist) = list.get::<gst::tags::Artist>() {
            self.artist = text(artist.get());
        }
        if let Some(album) = list.get::<gst::tags::Album>() {
            self.album = text(album.get());
        }
        if let Some(art) = cover(list) {
            self.art = Some(art);
        }
    }
}

/// The front cover, else the first picture.
fn cover(list: &gst::TagListRef) -> Option<Arc<Vec<u8>>> {
    let images: Vec<gst::Sample> = list.iter_tag::<gst::tags::Image>().map(|image| image.get()).collect();
    let is_front = |sample: &&gst::Sample| {
        sample
            .info()
            .and_then(|info| info.value("image-type").ok())
            .and_then(|kind| glib::EnumValue::from_value(kind))
            .is_some_and(|(_, kind)| kind.nick() == "front-cover")
    };
    let sample = images.iter().find(is_front).or_else(|| images.first())?;
    Some(Arc::new(sample.buffer()?.map_readable().ok()?.to_vec()))
}

/// The fonts a video file brings for its subtitles.
pub fn fonts(list: &gst::TagListRef) -> Vec<(String, Vec<u8>)> {
    let font = |attachment: gst::Sample| {
        let kind = attachment.caps()?.structure(0)?.name().to_string();
        let name = attachment.info()?.get::<String>("filename").ok()?;
        let is_font = kind.contains("font") || name.ends_with(".ttf") || name.ends_with(".otf");
        let bytes = attachment.buffer()?.map_readable().ok()?.to_vec();
        is_font.then_some((name, bytes))
    };
    list.iter_tag::<gst::tags::Attachment>()
        .filter_map(|attachment| font(attachment.get()))
        .collect()
}

/// Why a file failed. `missing` is the format GStreamer said it has no decoder for, if it did.
pub fn play_error(error: &glib::Error, missing: Option<String>) -> PlayError {
    if let Some(format) = missing {
        return PlayError::NoDecoder(format);
    }
    if error.matches(gst::ResourceError::NotFound) {
        return PlayError::Missing;
    }
    PlayError::Unreadable(error.message().to_owned())
}

/// The format named by a "missing-plugin" message.
pub fn missing_format(message: &gst::message::Element) -> Option<String> {
    let structure = message.structure()?;
    (structure.name() == "missing-plugin").then(|| {
        structure
            .get::<String>("name")
            .unwrap_or_else(|_| "an unknown format".to_owned())
    })
}
