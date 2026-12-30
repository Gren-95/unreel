//! What the player does: carries out commands, goes from file to file, and keeps the place and volume.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::command::Command;
use crate::events::{Event, PlayError, PlayState, Tags};
use crate::library;
use crate::pipeline::{MAX_SPEED, MIN_SPEED, Pipeline};
use crate::playlist::{Playlist, Repeat};
use crate::start::Start;
use crate::store::{Mode, Store};
use crate::timetext::time_text;
use crate::tracks::{Track, Tracks};

/// 130%, as mpv allows.
pub const MAX_VOLUME: f64 = 1.3;
const SAVE_EVERY: Duration = Duration::from_secs(30);

/// What the window has to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    Close,
    Fullscreen(bool),
    Raise,
    /// A few words to show for a moment.
    Message(String),
    Screenshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub state: PlayState,
    pub path: Option<PathBuf>,
    pub tags: Tags,
    pub position: Duration,
    pub length: Option<Duration>,
    pub volume: f64,
    pub muted: bool,
    pub speed: f64,
    pub has_video: bool,
    pub has_next: bool,
    pub has_previous: bool,
    pub shuffled: bool,
    pub repeat: Repeat,
    pub tracks: Tracks,
    pub is_fullscreen: bool,
    /// Why nothing plays, when nothing in the list does.
    pub failure: Option<String>,
}

pub struct Session {
    pipeline: Pipeline,
    playlist: Playlist,
    store: Store,
    mode: Mode,
    volume: f64,
    is_volume_changed: bool,
    is_muted: bool,
    is_fullscreen: bool,
    /// The current file has shown something, so its position means something.
    is_ready: bool,
    length: Option<Duration>,
    /// Files in a row that did not play.
    failures: usize,
    failure: Option<String>,
    subtitle_delay: f64,
    /// The subtitle to come back to after hiding.
    hidden_subtitle: Option<usize>,
    last_save: Instant,
    /// What the command line asked for; what is meant for the first file is taken out of it.
    start: Start,
}

fn message(text: impl Into<String>) -> Vec<Effect> {
    vec![Effect::Message(text.into())]
}

/// The name of a file as people know it.
pub fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn failure_text(path: &Path, error: &PlayError) -> String {
    let name = file_name(path);
    match error {
        PlayError::Missing => format!("Could not find {name}."),
        PlayError::NoDecoder(format) => format!("This file needs a format that is not installed: {format}."),
        PlayError::Unreadable(_) => format!("Could not play {name}. The file may be damaged."),
    }
}

impl Session {
    /// Starts playing the first file of the list, if there is one.
    pub fn new(pipeline: Pipeline, playlist: Playlist, store: Store, mode: Mode) -> Self {
        Self::start(pipeline, playlist, store, mode, Start::default())
    }

    /// As `new`, the way the command line asks. A volume from there is not kept for the next time.
    pub fn start(pipeline: Pipeline, mut playlist: Playlist, store: Store, mode: Mode, start: Start) -> Self {
        let volume = start.volume.unwrap_or_else(|| store.volume(mode));
        pipeline.set_volume(volume);
        pipeline.set_muted(start.is_muted);
        pipeline.set_languages(start.languages.clone());
        playlist.repeat = start.repeat;
        let (speed, is_paused) = (start.speed, start.is_paused);
        let mut session = Self {
            pipeline,
            playlist,
            store,
            mode,
            volume,
            is_volume_changed: false,
            is_muted: start.is_muted,
            is_fullscreen: start.is_fullscreen,
            is_ready: false,
            length: None,
            failures: 0,
            failure: None,
            subtitle_delay: 0.0,
            hidden_subtitle: None,
            last_save: Instant::now(),
            start,
        };
        session.open_current(true);
        if let Some(speed) = speed {
            session.set_speed(speed);
        }
        if is_paused {
            session.pipeline.pause();
        }
        session
    }

    pub fn pipeline(&self) -> &Pipeline {
        &self.pipeline
    }

    /// The files in play order, and which is current.
    pub fn items(&self) -> &[PathBuf] {
        self.playlist.items()
    }

    pub fn current_index(&self) -> usize {
        self.playlist.position()
    }

    pub fn status(&self) -> Status {
        let has_file = self.playlist.current().is_some();
        Status {
            state: if has_file {
                self.pipeline.state()
            } else {
                PlayState::Stopped
            },
            path: self.playlist.current().map(Path::to_owned),
            tags: self.pipeline.tags(),
            position: if has_file {
                self.pipeline.position()
            } else {
                Duration::ZERO
            },
            length: self.length,
            volume: self.volume,
            muted: self.is_muted,
            speed: self.pipeline.speed(),
            has_video: self.is_ready && self.pipeline.has_video(),
            has_next: self.playlist.has_next(),
            has_previous: self.playlist.has_previous(),
            shuffled: self.playlist.shuffled(),
            repeat: self.playlist.repeat,
            tracks: self.pipeline.tracks(),
            is_fullscreen: self.is_fullscreen,
            failure: self.failure.clone(),
        }
    }

    /// Opens the current file; `resumes` where it was left.
    fn open_current(&mut self, resumes: bool) {
        self.is_ready = false;
        self.length = None;
        self.failure = None;
        self.subtitle_delay = 0.0;
        self.hidden_subtitle = None;
        self.pipeline.set_subtitle_delay(0.0);
        let Some(path) = self.playlist.current() else { return };
        let resumes = resumes && !self.start.is_fresh;
        let place = self.start.position.take();
        let place = place.or_else(|| self.store.resume(path).filter(|_| resumes));
        let mut subtitles = library::subtitles_for(path);
        let asked = self.start.subtitles.take();
        let has_asked = asked.is_some();
        subtitles.splice(0..0, asked);
        self.pipeline.open(path, &subtitles, place.unwrap_or_default());
        if has_asked {
            self.pipeline.select_subtitle_file(0);
        } else if self.start.has_no_subtitles {
            self.pipeline.select_subtitle(None);
        }
        self.queue_next();
    }

    /// Music goes on without a gap. A video is opened when it is its turn, as it may have a place to go on from.
    fn queue_next(&self) {
        let is_music = |path: &&Path| library::is_audio(path);
        let next = self
            .playlist
            .current()
            .filter(is_music)
            .and_then(|_| self.playlist.peek_next())
            .filter(is_music)
            .filter(|path| path.is_file());
        self.pipeline.queue_next(next.map(Path::to_owned));
    }

    /// Keeps the place in the current video and the volume.
    fn save(&mut self) {
        self.last_save = Instant::now();
        let mut results = Vec::new();
        if let (true, Some(length), Some(path)) = (self.is_ready, self.length, self.playlist.current()) {
            results.push(self.store.remember(path, self.pipeline.position(), length));
        }
        if std::mem::take(&mut self.is_volume_changed) {
            results.push(self.store.set_volume(self.mode, self.volume));
        }
        for error in results.into_iter().filter_map(Result::err) {
            eprintln!("dots-player: could not save the place or volume: {error}");
        }
    }

    pub fn tick(&mut self, now: Instant) {
        if now.saturating_duration_since(self.last_save) >= SAVE_EVERY {
            self.save();
            self.last_save = now;
        }
    }

    /// Leaves the current file for the one `go` picks; nothing happens when it picks none.
    fn go(&mut self, go: impl FnOnce(&mut Playlist) -> bool) -> bool {
        self.save();
        let has_moved = go(&mut self.playlist);
        if has_moved {
            self.failures = 0;
            self.open_current(true);
        }
        has_moved
    }

    pub fn apply(&mut self, command: Command) -> Vec<Effect> {
        match command {
            Command::PlayPause if self.pipeline.state() == PlayState::Playing && self.failure.is_none() => {
                self.pipeline.pause();
            }
            Command::PlayPause | Command::Play => self.play(),
            Command::Pause => self.pipeline.pause(),
            Command::Stop => return self.stop(),
            Command::Next => {
                self.go(Playlist::next);
            }
            Command::Previous => {
                if !self.go(Playlist::previous) {
                    self.pipeline.seek(Duration::ZERO);
                }
            }
            Command::Select(index) => {
                self.go(|list| list.select(index));
            }
            Command::Open(paths) => return self.open(&paths),
            Command::SeekBy(seconds) => return self.seek_by(seconds),
            Command::SeekTo(position) => self.pipeline.seek(position),
            Command::StepFrame(direction) => {
                self.pipeline.pause();
                self.pipeline.step(direction);
            }
            Command::SetVolume(volume) => return self.set_volume(volume),
            Command::VolumeBy(change) => return self.set_volume(self.volume + change),
            Command::ToggleMute => {
                self.is_muted = !self.is_muted;
                self.pipeline.set_muted(self.is_muted);
                return message(if self.is_muted { "Sound off" } else { "Sound on" });
            }
            Command::SetSpeed(speed) => return self.set_speed(speed),
            Command::SpeedBy(change) => return self.set_speed(self.pipeline.speed() + change),
            Command::SetShuffle(is_on) => {
                self.playlist.set_shuffle(is_on, seed());
                self.queue_next();
            }
            Command::SetRepeat(repeat) => {
                self.playlist.repeat = repeat;
                self.queue_next();
            }
            Command::NextAudio | Command::SelectAudio(_) => return self.change_audio(&command),
            Command::NextSubtitle
            | Command::ToggleSubtitles
            | Command::SelectSubtitle(_)
            | Command::SubtitleDelayBy(_) => return self.change_subtitles(&command),
            Command::ToggleFullscreen => return self.set_fullscreen(!self.is_fullscreen),
            Command::LeaveFullscreen if self.is_fullscreen => return self.set_fullscreen(false),
            Command::LeaveFullscreen => {}
            Command::Screenshot => return vec![Effect::Screenshot],
            Command::Raise => return vec![Effect::Raise],
            Command::Quit => {
                self.save();
                return vec![Effect::Close];
            }
        }
        Vec::new()
    }

    fn play(&mut self) {
        if self.failure.is_some() {
            self.failures = 0;
            self.open_current(true);
        } else if self.pipeline.has_ended() {
            self.pipeline.seek(Duration::ZERO);
        }
        self.pipeline.play();
    }

    fn stop(&mut self) -> Vec<Effect> {
        if self.mode == Mode::Background {
            return self.apply(Command::Quit);
        }
        self.pipeline.stop();
        Vec::new()
    }

    fn open(&mut self, paths: &[PathBuf]) -> Vec<Effect> {
        let files = library::expand(paths);
        if files.is_empty() {
            return message("There is nothing to play in there.");
        }
        let (repeat, is_shuffled) = (self.playlist.repeat, self.playlist.shuffled());
        self.go(|list| {
            *list = Playlist::new(files);
            list.repeat = repeat;
            if is_shuffled {
                list.set_shuffle(true, seed());
            }
            true
        });
        Vec::new()
    }

    fn seek_by(&mut self, seconds: f64) -> Vec<Effect> {
        if !self.is_ready {
            return Vec::new();
        }
        let position = self.pipeline.position().as_secs_f64() + seconds;
        let position = Duration::try_from_secs_f64(position.max(0.0)).unwrap_or_default();
        let position = self.length.map_or(position, |length| position.min(length));
        self.pipeline.seek(position);
        message(match self.length {
            Some(length) => format!("{} / {}", time_text(position), time_text(length)),
            None => time_text(position),
        })
    }

    fn set_volume(&mut self, volume: f64) -> Vec<Effect> {
        // Whole percents, so many small steps do not drift.
        self.volume = (volume * 100.0).round().max(0.0) / 100.0;
        self.volume = self.volume.min(MAX_VOLUME);
        self.is_volume_changed = true;
        self.pipeline.set_volume(self.volume);
        message(format!("Volume {:.0}%", self.volume * 100.0))
    }

    fn set_speed(&mut self, speed: f64) -> Vec<Effect> {
        // Anything can come over the media interface.
        let speed = if speed.is_nan() { MIN_SPEED } else { speed };
        let speed = ((speed * 100.0).round() / 100.0).clamp(MIN_SPEED, MAX_SPEED);
        self.pipeline.set_speed(speed);
        message(format!("Speed {speed}x"))
    }

    fn set_fullscreen(&mut self, is_on: bool) -> Vec<Effect> {
        self.is_fullscreen = is_on;
        vec![Effect::Fullscreen(is_on)]
    }

    fn change_audio(&mut self, command: &Command) -> Vec<Effect> {
        let tracks = self.pipeline.tracks();
        let index = match command {
            Command::SelectAudio(index) => *index,
            _ if tracks.audio.len() < 2 => return message("There is no other sound track."),
            _ => tracks.sound.map_or(0, |sound| (sound + 1) % tracks.audio.len()),
        };
        let Some(track) = tracks.audio.get(index) else {
            return Vec::new();
        };
        self.pipeline.select_audio(index);
        message(format!("Sound: {}", track.label))
    }

    fn change_subtitles(&mut self, command: &Command) -> Vec<Effect> {
        let tracks = self.pipeline.tracks();
        if let Command::SubtitleDelayBy(seconds) = command {
            self.subtitle_delay = ((self.subtitle_delay + seconds) * 10.0).round() / 10.0;
            self.pipeline.set_subtitle_delay(self.subtitle_delay);
            return message(format!("Subtitles {:+.1} s", self.subtitle_delay));
        }
        if tracks.subtitles.is_empty() {
            return message("There are no subtitles.");
        }
        let exists = |index: &usize| *index < tracks.subtitles.len();
        let chosen = match (command, tracks.subtitle) {
            (Command::SelectSubtitle(index), _) => index.filter(exists),
            (Command::ToggleSubtitles, Some(shown)) => {
                self.hidden_subtitle = Some(shown);
                None
            }
            (Command::ToggleSubtitles, None) => Some(self.hidden_subtitle.unwrap_or(0)),
            (_, shown) => Some(shown.map_or(0, |shown| shown + 1)).filter(exists),
        };
        self.pipeline.select_subtitle(chosen);
        let label = |track: &Track| format!("Subtitles: {}", track.label);
        message(chosen.map_or("Subtitles off".to_owned(), |index| label(&tracks.subtitles[index])))
    }

    /// Events can be about the file before, if one was opened since; what the pipeline says now decides.
    pub fn on_event(&mut self, event: Event) -> Vec<Effect> {
        match event {
            Event::Ready { length, .. } if !self.pipeline.is_opening() => {
                self.is_ready = true;
                self.length = length;
                self.failures = 0;
            }
            Event::Length(length) if !self.pipeline.is_opening() => self.length = Some(length),
            Event::PartMissing(format) => {
                return message(format!(
                    "A part of this file needs a format that is not installed: {format}."
                ));
            }
            Event::Advanced => self.on_advanced(),
            Event::End if self.pipeline.has_ended() && self.pipeline.state() == PlayState::Playing => {
                return self.on_end();
            }
            Event::Failed(error) if self.pipeline.path().is_none() => return self.on_failure(&error),
            _ => {}
        }
        Vec::new()
    }

    /// The next song began by itself.
    fn on_advanced(&mut self) {
        let playing = self.pipeline.path();
        let is_playing = |path: &Path| playing.as_deref().is_none_or(|playing| playing == path);
        if self.playlist.repeat != Repeat::One && self.playlist.peek_next().is_some_and(is_playing) {
            self.playlist.next();
        } else if let Some(index) = self.playlist.items().iter().position(|path| is_playing(path)) {
            // The order changed after the song was handed over.
            self.playlist.select(index);
        }
        self.length = self.pipeline.length();
        self.queue_next();
    }

    fn on_end(&mut self) -> Vec<Effect> {
        if let Some(path) = self.playlist.current()
            && let Err(error) = self.store.forget(path)
        {
            eprintln!("dots-player: could not forget the place: {error}");
        }
        if self.playlist.repeat == Repeat::One || self.playlist.next() {
            self.open_current(self.playlist.repeat != Repeat::One);
            return Vec::new();
        }
        // The place was just forgotten; saving would keep the very end.
        self.is_ready = false;
        self.apply(Command::Quit)
    }

    fn on_failure(&mut self, error: &PlayError) -> Vec<Effect> {
        let Some(path) = self.playlist.current() else {
            return Vec::new();
        };
        eprintln!("dots-player: {}: {error}", path.display());
        let text = failure_text(path, error);
        self.is_ready = false;
        self.failures += 1;
        if self.failures < self.playlist.items().len() && self.playlist.next() {
            self.open_current(true);
        } else {
            self.pipeline.stop();
            self.failure = Some(text.clone());
            if self.mode == Mode::Background {
                return vec![Effect::Message(text), Effect::Close];
            }
        }
        message(text)
    }
}

/// Another order each time.
fn seed() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(1, |time| time.as_nanos() as u64)
}
