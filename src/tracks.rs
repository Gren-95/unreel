//! The sound and subtitle tracks of a file, and which to start with.

use std::path::{Path, PathBuf};

use gstreamer as gst;

const AUDIO_LANGUAGES: &[&str] = &["en", "eng"];
const SUBTITLE_LANGUAGES: &[&str] = &["en", "eng"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    /// GStreamer's name for the stream; empty for a subtitle file.
    pub id: String,
    pub label: String,
    pub language: Option<String>,
}

/// The tracks of a file and which are on.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Tracks {
    pub audio: Vec<Track>,
    /// The subtitles in the file, then the subtitle files beside it.
    pub subtitles: Vec<Track>,
    pub sound: Option<usize>,
    pub subtitle: Option<usize>,
}

/// Which subtitle the user wants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SubtitleChoice {
    #[default]
    Automatic,
    Off,
    Track(usize),
}

/// The first track in a wanted language; `en-US` counts as `en`.
pub fn preferred(tracks: &[Track], wanted: &[&str]) -> Option<usize> {
    tracks.iter().position(|track| {
        let language = track.language.as_deref().unwrap_or_default().to_lowercase();
        let base = language.split(['-', '_']).next().unwrap_or_default();
        wanted.contains(&base)
    })
}

fn label(title: Option<&str>, language: Option<&str>, index: usize) -> String {
    match (title, language.map(str::to_uppercase)) {
        (Some(title), Some(language)) => format!("{title} ({language})"),
        (Some(title), None) => title.to_owned(),
        (None, Some(language)) => language,
        (None, None) => format!("Track {}", index + 1),
    }
}

/// The streams of one kind, in the file's order.
fn of_kind(collection: &gst::StreamCollection, kind: gst::StreamType) -> impl Iterator<Item = gst::Stream> {
    collection
        .iter()
        .filter(move |stream| stream.stream_type().contains(kind))
        .collect::<Vec<_>>()
        .into_iter()
}

fn id_of(stream: &gst::Stream) -> String {
    stream.stream_id().map(|id| id.to_string()).unwrap_or_default()
}

/// Subtitles that are pictures (Blu-ray, DVD) cannot be drawn yet, so they are not offered.
fn is_text(stream: &gst::Stream) -> bool {
    stream
        .caps()
        .and_then(|caps| {
            caps.structure(0)
                .map(|structure| !structure.name().starts_with("subpicture"))
        })
        .unwrap_or(true)
}

fn track((index, stream): (usize, gst::Stream)) -> Track {
    let tags = stream.tags();
    let text = |value: String| Some(value).filter(|value| !value.is_empty() && value != "und");
    let language = tags.as_ref().and_then(|tags| {
        tags.get::<gst::tags::LanguageCode>()
            .and_then(|code| text(code.get().to_owned()))
    });
    let title = tags.as_ref().and_then(|tags| {
        tags.get::<gst::tags::Title>()
            .and_then(|title| text(title.get().to_owned()))
    });
    Track {
        id: id_of(&stream),
        label: label(title.as_deref(), language.as_deref(), index),
        language,
    }
}

impl Tracks {
    /// `files` are the subtitle files beside the video.
    pub fn read(collection: &gst::StreamCollection, files: &[PathBuf]) -> Self {
        let mut subtitles: Vec<Track> = of_kind(collection, gst::StreamType::TEXT)
            .filter(is_text)
            .enumerate()
            .map(track)
            .collect();
        subtitles.extend(files.iter().map(|file| Track {
            id: String::new(),
            label: file_label(file),
            language: None,
        }));
        Self {
            audio: of_kind(collection, gst::StreamType::AUDIO)
                .enumerate()
                .map(track)
                .collect(),
            subtitles,
            sound: None,
            subtitle: None,
        }
    }

    /// How many of the subtitles are in the file itself.
    pub fn embedded(&self, files: usize) -> usize {
        self.subtitles.len().saturating_sub(files)
    }

    /// Turns on what the user picked, else the wanted language; a subtitle file beside the video comes first.
    pub fn choose(&mut self, sound: Option<usize>, subtitle: SubtitleChoice, files: usize) {
        let first = (!self.audio.is_empty()).then_some(0);
        self.sound = sound
            .filter(|index| *index < self.audio.len())
            .or_else(|| preferred(&self.audio, AUDIO_LANGUAGES))
            .or(first);
        self.subtitle = match subtitle {
            SubtitleChoice::Off => None,
            SubtitleChoice::Track(index) => Some(index).filter(|index| *index < self.subtitles.len()),
            SubtitleChoice::Automatic if files > 0 => Some(self.embedded(files)),
            SubtitleChoice::Automatic => preferred(&self.subtitles, SUBTITLE_LANGUAGES),
        };
    }

    /// The names of the streams to play: the first picture, and the sound that is on. Subtitles are read beside them.
    pub fn stream_ids(&self, collection: &gst::StreamCollection) -> Vec<String> {
        let picture = of_kind(collection, gst::StreamType::VIDEO)
            .next()
            .map(|stream| id_of(&stream));
        let sound = self.sound.map(|index| self.audio[index].id.clone());
        picture.into_iter().chain(sound).collect()
    }
}

fn file_label(file: &Path) -> String {
    file.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(language: Option<&str>) -> Track {
        Track {
            id: String::new(),
            label: String::new(),
            language: language.map(str::to_owned),
        }
    }

    #[test]
    fn should_prefer_a_wanted_language() {
        let list = [track(Some("de")), track(None), track(Some("eng")), track(Some("en"))];
        assert_eq!(preferred(&list, &["en", "eng"]), Some(2));
        assert_eq!(preferred(&[track(Some("EN-us"))], &["en", "eng"]), Some(0));
    }

    #[test]
    fn should_prefer_nothing_when_no_language_fits() {
        assert_eq!(preferred(&[track(Some("de")), track(None)], &["en", "eng"]), None);
        assert_eq!(preferred(&[], &["en"]), None);
    }

    #[test]
    fn should_label_a_track_by_what_is_known() {
        assert_eq!(label(Some("Commentary"), Some("en"), 0), "Commentary (EN)");
        assert_eq!(label(None, Some("en"), 0), "EN");
        assert_eq!(label(Some("Stereo"), None, 0), "Stereo");
        assert_eq!(label(None, None, 1), "Track 2");
    }
}
