//! The sound and subtitle tracks of a file, and which to start with.

use std::path::{Path, PathBuf};

use gstreamer as gst;

use crate::languages::{Languages, is_same};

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
    /// Of the files beside the video.
    File(usize),
}

/// The first track in the most wanted language there is.
pub fn preferred<T: AsRef<str>>(tracks: &[Track], wanted: &[T]) -> Option<usize> {
    let is_in = |track: &Track, wanted: &str| {
        track
            .language
            .as_deref()
            .is_some_and(|language| is_same(language, wanted))
    };
    wanted
        .iter()
        .find_map(|wanted| tracks.iter().position(|track| is_in(track, wanted.as_ref())))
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

/// Subtitles that are pictures (Blu-ray, DVD) cannot be drawn yet, so they are neither offered nor kept.
pub fn is_picture(caps: &gst::CapsRef) -> bool {
    caps.structure(0)
        .is_some_and(|structure| structure.name().starts_with("subpicture"))
}

fn is_text(stream: &gst::Stream) -> bool {
    !stream.caps().is_some_and(|caps| is_picture(&caps))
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
    /// `files` are the subtitle files beside the video at `path`.
    pub fn read(collection: &gst::StreamCollection, path: &Path, files: &[PathBuf]) -> Self {
        let mut subtitles: Vec<Track> = of_kind(collection, gst::StreamType::TEXT)
            .filter(is_text)
            .enumerate()
            .map(track)
            .collect();
        subtitles.extend(files.iter().map(|file| Track {
            id: String::new(),
            label: file_label(file),
            language: file_language(path, file),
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

    /// Turns on what the user picked, else the wanted language. Of the subtitles, a file beside the video comes first,
    /// unless it is in another language.
    pub fn choose(&mut self, sound: Option<usize>, subtitle: SubtitleChoice, files: usize, languages: &Languages) {
        let first = (!self.audio.is_empty()).then_some(0);
        self.sound = sound
            .filter(|index| *index < self.audio.len())
            .or_else(|| preferred(&self.audio, &languages.sound))
            .or(first);
        self.subtitle = match subtitle {
            SubtitleChoice::Off => None,
            SubtitleChoice::Track(index) => Some(index).filter(|index| *index < self.subtitles.len()),
            SubtitleChoice::File(index) => (index < files).then(|| self.embedded(files) + index),
            SubtitleChoice::Automatic => self.automatic_subtitle(files, languages),
        };
    }

    fn automatic_subtitle(&self, files: usize, languages: &Languages) -> Option<usize> {
        let (embedded, beside) = self.subtitles.split_at(self.embedded(files));
        let in_file = |index: usize| embedded.len() + index;
        let wanted = &languages.subtitles;
        let unnamed = || beside.iter().position(|track| track.language.is_none()).map(in_file);
        let named_first = languages
            .are_subtitles_asked
            .then(|| preferred(embedded, wanted))
            .flatten();
        preferred(beside, wanted)
            .map(in_file)
            .or(named_first)
            .or_else(unnamed)
            .or_else(|| preferred(embedded, wanted))
            .or_else(|| (!beside.is_empty()).then(|| in_file(0)))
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

/// `en` of `Film.en.srt` and `Film.en.forced.srt`, for `Film.mkv`.
fn file_language(video: &Path, file: &Path) -> Option<String> {
    let after = video.file_stem()?.to_string_lossy().chars().count() + 1;
    let name = file.file_stem()?.to_string_lossy();
    let rest: String = name.chars().skip(after).collect();
    let code = rest.split('.').next()?;
    let base = code.split(['-', '_']).next()?;
    let is_code = matches!(base.len(), 2 | 3) && base.chars().all(|letter| letter.is_ascii_alphabetic());
    is_code.then(|| code.to_owned())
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
    fn should_read_the_language_of_a_subtitle_file() {
        let read = |file: &str| file_language(Path::new("/a/My.Film.mkv"), Path::new(file));
        assert_eq!(read("/a/My.Film.en.srt").as_deref(), Some("en"));
        assert_eq!(read("/a/my.film.pt-BR.forced.srt").as_deref(), Some("pt-BR"));
        assert_eq!(read("/a/My.Film.srt"), None);
        assert_eq!(read("/a/My.Film.forced.srt"), None);
    }

    #[test]
    fn should_pick_a_subtitle_by_language_and_place() {
        let shown = |embedded: &[Option<&str>], beside: &[Option<&str>]| {
            let all = embedded.iter().chain(beside).map(|language| track(*language));
            let mut tracks = Tracks {
                subtitles: all.collect(),
                ..Tracks::default()
            };
            tracks.choose(None, SubtitleChoice::Automatic, beside.len(), &Languages::default());
            tracks.subtitle
        };
        assert_eq!(shown(&[Some("en")], &[Some("de"), Some("en")]), Some(2));
        assert_eq!(shown(&[Some("en")], &[Some("de"), None]), Some(2));
        assert_eq!(shown(&[Some("de"), Some("en")], &[Some("de")]), Some(1));
        assert_eq!(shown(&[Some("de")], &[Some("et")]), Some(1));
        assert_eq!(shown(&[Some("de")], &[]), None);
    }

    #[test]
    fn should_follow_the_languages_asked_for() {
        let languages = Languages {
            sound: vec!["fi".to_owned(), "et".to_owned()],
            subtitles: vec!["et".to_owned()],
            are_subtitles_asked: true,
        };
        let mut tracks = Tracks {
            audio: vec![track(Some("en")), track(Some("est"))],
            subtitles: vec![track(Some("en")), track(Some("et")), track(None)],
            ..Tracks::default()
        };
        tracks.choose(None, SubtitleChoice::Automatic, 1, &languages);
        assert_eq!((tracks.sound, tracks.subtitle), (Some(1), Some(1)));
        tracks.choose(None, SubtitleChoice::File(0), 1, &languages);
        assert_eq!(tracks.subtitle, Some(2));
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
