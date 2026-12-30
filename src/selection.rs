//! Which sound and subtitle track plays.

use std::path::PathBuf;

use gstreamer as gst;
use gstreamer::prelude::*;

use crate::engine::Inner;
use crate::events::Event;
use crate::tracks::{SubtitleChoice, Tracks};

/// What to show of `Tracks::subtitles`.
enum Shown {
    Nothing,
    Stream(String),
    File(PathBuf),
}

impl Inner {
    /// Asked by GStreamer for each stream it finds, from its own thread: whether to play it. Deciding here, and not
    /// once the first choice of GStreamer is on its way, saves a switch while the file opens.
    pub fn wants_stream(&self, collection: &gst::StreamCollection, stream: &gst::Stream) -> bool {
        let state = self.state();
        let mut tracks = Tracks::read(collection, &state.path, &state.subtitle_files);
        tracks.choose(
            state.sound_choice,
            state.subtitle_choice,
            state.subtitle_files.len(),
            &state.languages,
        );
        let id = stream.stream_id().unwrap_or_default();
        tracks.stream_ids(collection).iter().any(|wanted| *wanted == *id)
    }

    /// GStreamer has found the streams of the file.
    pub fn on_collection(&self, collection: gst::StreamCollection) {
        {
            let mut state = self.state();
            let mut tracks = Tracks::read(&collection, &state.path, &state.subtitle_files);
            tracks.choose(
                state.sound_choice,
                state.subtitle_choice,
                state.subtitle_files.len(),
                &state.languages,
            );
            // What `wants_stream` said yes to.
            state.playing_streams = tracks.stream_ids(&collection);
            state.tracks = tracks;
            state.collection = Some(collection);
        }
        self.apply_choices();
    }

    /// Reads the tracks again: their languages can come later than the tracks.
    pub fn refresh_tracks(&self) {
        let is_changed = {
            let mut state = self.state();
            let Some(collection) = state.collection.clone() else {
                return;
            };
            let mut tracks = Tracks::read(&collection, &state.path, &state.subtitle_files);
            tracks.choose(
                state.sound_choice,
                state.subtitle_choice,
                state.subtitle_files.len(),
                &state.languages,
            );
            let is_changed = tracks != state.tracks;
            state.tracks = tracks;
            is_changed
        };
        if is_changed {
            self.apply_choices();
        }
    }

    pub fn select_subtitle_file(&self, index: usize) {
        self.state().subtitle_choice = SubtitleChoice::File(index);
        self.apply_choices();
    }

    pub fn select_audio(&self, index: usize) {
        self.state().sound_choice = Some(index);
        self.apply_choices();
    }

    pub fn select_subtitle(&self, index: Option<usize>) {
        self.state().subtitle_choice = index.map_or(SubtitleChoice::Off, SubtitleChoice::Track);
        self.apply_choices();
    }

    /// Tells GStreamer which streams to play, and the window which tracks are on.
    fn apply_choices(&self) {
        let (tracks, shown, ids) = {
            let mut state = self.state();
            let Some(collection) = state.collection.clone() else {
                return;
            };
            let (sound, subtitle, files) = (state.sound_choice, state.subtitle_choice, state.subtitle_files.len());
            let languages = state.languages.clone();
            state.tracks.choose(sound, subtitle, files, &languages);
            let tracks = state.tracks.clone();
            let shown = match tracks.subtitle {
                None => Shown::Nothing,
                Some(index) => match index.checked_sub(tracks.embedded(files)) {
                    Some(file) => Shown::File(state.subtitle_files[file].clone()),
                    None => Shown::Stream(tracks.subtitles[index].id.clone()),
                },
            };
            let mut ids = tracks.stream_ids(&collection);
            if ids == state.playing_streams {
                ids.clear();
            } else {
                // While the file opens nothing has played yet that would have to play again.
                state.is_changing_track = !state.playing_streams.is_empty() && state.opening.is_none();
                state.playing_streams = ids.clone();
            }
            (tracks, shown, ids)
        };
        match shown {
            Shown::Nothing => self.subtitles.show_nothing(),
            Shown::Stream(id) => self.subtitles.show_stream(&id),
            Shown::File(path) => {
                if let Err(error) = self.subtitles.show_file(&path) {
                    eprintln!("dots-player: {}: {error}", path.display());
                }
            }
        }
        if !ids.is_empty() {
            let ids = ids.iter().map(String::as_str);
            self.playbin.send_event(gst::event::SelectStreams::new(ids));
        }
        self.send(Event::Tracks(tracks));
    }

    pub fn on_streams_selected(&self, message: &gst::message::StreamsSelected) {
        let has_video = message
            .streams()
            .any(|stream| stream.stream_type().contains(gst::StreamType::VIDEO));
        let is_changed = {
            let mut state = self.state();
            state.has_video = has_video;
            std::mem::take(&mut state.is_changing_track)
        };
        if is_changed {
            // What was read ahead is of the track before.
            self.seek(self.position());
        }
    }
}
