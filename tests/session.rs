//! The session with real files: what happens at ends, errors and between files. Sound goes nowhere.

mod clips;
mod player;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use clips::Scratch;
use dots_player::command::Command;
use dots_player::events::{Event, PlayState};
use dots_player::pipeline::{Pipeline, Sinks};
use dots_player::playlist::{Playlist, Repeat};
use dots_player::session::{Effect, Session};
use dots_player::start::Start;
use dots_player::store::{Mode, Store};
use player::{LIMIT, assert_near};
use tokio::sync::mpsc::UnboundedReceiver;

struct Run {
    session: Session,
    events: UnboundedReceiver<Event>,
    effects: Vec<Effect>,
}

fn store(dir: &Scratch) -> Store {
    Store::open(dir.0.join("state"))
}

impl Run {
    fn in_mode(dir: &Scratch, files: &[&Path], mode: Mode) -> Self {
        let (pipeline, events) = Pipeline::new(Sinks::Test).unwrap();
        let playlist = Playlist::new(files.iter().map(|path| path.to_path_buf()).collect());
        Self {
            session: Session::new(pipeline, playlist, store(dir), mode),
            events,
            effects: Vec::new(),
        }
    }

    fn started(dir: &Scratch, files: &[&Path], start: Start) -> Self {
        let (pipeline, events) = Pipeline::new(Sinks::Test).unwrap();
        let playlist = Playlist::new(files.iter().map(|path| path.to_path_buf()).collect());
        Self {
            session: Session::start(pipeline, playlist, store(dir), Mode::Window, start),
            events,
            effects: Vec::new(),
        }
    }

    fn new(dir: &Scratch, files: &[&Path]) -> Self {
        Self::in_mode(dir, files, Mode::Window)
    }

    fn apply(&mut self, command: Command) -> Vec<Effect> {
        self.session.apply(command)
    }

    /// Hands events over until `wanted`; false when that does not happen in `limit`.
    fn reaches(&mut self, limit: Duration, wanted: impl Fn(&Self) -> bool) -> bool {
        let start = Instant::now();
        while start.elapsed() < limit {
            while let Ok(event) = self.events.try_recv() {
                self.effects.extend(self.session.on_event(event));
                if wanted(self) {
                    return true;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        wanted(self)
    }

    fn until(&mut self, what: &str, wanted: impl Fn(&Self) -> bool) {
        assert!(
            self.reaches(LIMIT, wanted),
            "{what} did not happen: {:?} {:?}",
            self.session.status(),
            self.effects
        );
    }

    fn ready(&mut self) {
        self.until("ready", |run| run.session.status().length.is_some());
    }

    fn plays(&mut self, path: &Path) {
        self.until("playing the file", |run| {
            let status = run.session.status();
            status.path.as_deref() == Some(path) && status.length.is_some()
        });
    }

    fn has_closed(&self) -> bool {
        self.effects.contains(&Effect::Close)
    }

    fn has_said(&self, text: &str) -> bool {
        self.effects
            .iter()
            .any(|effect| matches!(effect, Effect::Message(message) if message.contains(text)))
    }
}

#[test]
fn should_keep_volume_and_speed_within_limits() {
    let dir = Scratch::new("limits");
    let mut run = Run::new(&dir, &[]);
    for (step, expected) in [(0.2, 1.3), (-0.2, 0.0)] {
        for _ in 0..10 {
            run.apply(Command::VolumeBy(step));
        }
        assert!((run.session.status().volume - expected).abs() < 1e-9);
    }
    run.apply(Command::SetVolume(7.0));
    assert!((run.session.status().volume - 1.3).abs() < 1e-9);
    for (speed, expected) in [(100.0, 4.0), (0.0, 0.25), (f64::NAN, 0.25)] {
        run.apply(Command::SetSpeed(speed));
        assert!((run.session.status().speed - expected).abs() < 1e-9);
    }
    assert_eq!(
        run.apply(Command::SetSpeed(1.5)),
        [Effect::Message("Speed 1.5x".to_owned())]
    );
    assert_eq!(
        run.apply(Command::SetVolume(0.5)),
        [Effect::Message("Volume 50%".to_owned())]
    );
}

#[test]
fn should_close_at_the_end_of_the_last_file() {
    let dir = Scratch::new("end");
    let (a, b) = (clips::video(&dir.0, "a.mkv", 1), clips::video(&dir.0, "b.mkv", 1));
    let mut run = Run::new(&dir, &[&a, &b]);
    run.plays(&a);
    assert!(run.session.status().has_next && !run.session.status().has_previous);
    run.plays(&b);
    assert!(!run.has_closed());
    run.until("closing", Run::has_closed);
}

#[test]
fn should_go_from_song_to_song_and_repeat() {
    let dir = Scratch::new("songs");
    let (a, b) = (clips::audio(&dir.0, "a.flac", 1), clips::audio(&dir.0, "b.flac", 1));
    let mut run = Run::new(&dir, &[&a, &b]);
    run.apply(Command::SetRepeat(Repeat::All));
    run.plays(&a);
    run.plays(&b);
    assert!(!run.session.status().has_video);
    assert_eq!(run.session.status().tags.title.as_deref(), Some("Song"));
    run.plays(&a);
    run.apply(Command::SetRepeat(Repeat::Off));
    run.until("closing", Run::has_closed);
}

#[test]
fn should_say_and_skip_files_that_do_not_play() {
    let dir = Scratch::new("skip");
    let (corrupt, good) = (clips::corrupt(&dir.0), clips::video(&dir.0, "good.mkv", 1));
    let gone = dir.0.join("gone.mkv");
    let mut run = Run::new(&dir, &[&corrupt, &gone, &good]);
    run.plays(&good);
    assert!(
        run.has_said("Could not play corrupt.mkv. The file may be damaged."),
        "{:?}",
        run.effects
    );
    assert!(run.has_said("Could not find gone.mkv."), "{:?}", run.effects);
    assert_eq!(run.session.status().failure, None);
}

#[test]
fn should_skip_a_song_deleted_while_the_one_before_plays() {
    let dir = Scratch::new("deleted");
    let songs = ["a.flac", "b.flac", "c.flac"].map(|name| clips::audio(&dir.0, name, 1));
    let mut run = Run::new(&dir, &[&songs[0], &songs[1], &songs[2]]);
    std::fs::remove_file(&songs[1]).unwrap();
    run.plays(&songs[2]);
    assert!(run.has_said("Could not find b.flac."), "{:?}", run.effects);
}

#[test]
fn should_stop_and_stay_open_when_nothing_plays() {
    let dir = Scratch::new("nothing");
    let corrupt = clips::corrupt(&dir.0);
    let gone = dir.0.join("gone.mkv");
    let mut run = Run::new(&dir, &[&corrupt, &gone]);
    run.apply(Command::SetRepeat(Repeat::All));
    run.until("both messages", |run| {
        run.has_said("corrupt.mkv") && run.has_said("gone.mkv")
    });
    assert!(!run.reaches(Duration::from_millis(700), Run::has_closed));
    let messages = run
        .effects
        .iter()
        .filter(|effect| matches!(effect, Effect::Message(_)))
        .count();
    assert_eq!(messages, 2, "{:?}", run.effects);
    let status = run.session.status();
    assert_eq!((status.state, status.failure.is_some()), (PlayState::Stopped, true));
}

#[test]
fn should_go_on_where_a_video_was_left() {
    let dir = Scratch::new("resume");
    let video = clips::video(&dir.0, "a.mkv", 20);
    let mut run = Run::new(&dir, &[&video]);
    run.apply(Command::Pause);
    run.ready();
    run.apply(Command::SeekTo(Duration::from_secs(12)));
    run.apply(Command::SetVolume(0.4));
    assert_eq!(run.apply(Command::Quit), [Effect::Close]);
    assert_near(store(&dir).resume(&video).unwrap(), 12.0, 0.1);

    let mut again = Run::new(&dir, &[&video]);
    again.apply(Command::Pause);
    // Quitting before anything is shown keeps the place too.
    again.apply(Command::Quit);
    assert_near(store(&dir).resume(&video).unwrap(), 12.0, 0.1);
    again.ready();
    let status = again.session.status();
    assert_near(status.position, 12.0, 0.1);
    assert!((status.volume - 0.4).abs() < 1e-9);
}

#[test]
fn should_save_the_place_every_half_minute() {
    let dir = Scratch::new("tick");
    let video = clips::video(&dir.0, "a.mkv", 20);
    let mut run = Run::new(&dir, &[&video]);
    run.apply(Command::Pause);
    run.ready();
    run.apply(Command::SeekTo(Duration::from_secs(12)));
    let now = Instant::now();
    run.session.tick(now + Duration::from_secs(5));
    assert_eq!(store(&dir).resume(&video), None);
    run.session.tick(now + Duration::from_secs(31));
    assert_near(store(&dir).resume(&video).unwrap(), 12.0, 0.1);
}

#[test]
fn should_stop_at_the_start_and_play_from_there() {
    let dir = Scratch::new("stop");
    let video = clips::video(&dir.0, "a.mkv", 8);
    let mut run = Run::new(&dir, &[&video]);
    run.ready();
    run.apply(Command::SeekTo(Duration::from_secs(5)));
    assert_eq!(run.apply(Command::Stop), []);
    let status = run.session.status();
    assert_eq!((status.state, status.position), (PlayState::Stopped, Duration::ZERO));
    assert!(!run.reaches(Duration::from_millis(300), Run::has_closed));
    assert_near(run.session.status().position, 0.0, 0.05);
    run.apply(Command::PlayPause);
    assert_eq!(run.session.status().state, PlayState::Playing);
}

#[test]
fn should_quit_background_music_when_stopped() {
    let dir = Scratch::new("background");
    let song = clips::audio(&dir.0, "a.flac", 1);
    let mut run = Run::in_mode(&dir, &[&song], Mode::Background);
    assert_eq!(run.apply(Command::Stop), [Effect::Close]);
}

#[test]
fn should_play_dropped_files_instead() {
    let dir = Scratch::new("drop");
    let (a, b) = (clips::video(&dir.0, "a.mkv", 5), clips::video(&dir.0, "b.mkv", 5));
    let mut run = Run::new(&dir, &[&a]);
    run.ready();
    let text = dir.0.join("notes.txt");
    std::fs::write(&text, "no media").unwrap();
    let empty = dir.0.join("empty");
    std::fs::create_dir(&empty).unwrap();
    assert_eq!(
        run.apply(Command::Open(vec![empty])),
        [Effect::Message("There is nothing to play in there.".to_owned())]
    );
    assert_eq!(run.session.status().path.as_ref(), Some(&a));
    run.apply(Command::Open(vec![b.clone()]));
    run.plays(&b);
    assert_eq!(run.session.items(), [b]);
}

#[test]
fn should_walk_through_subtitles_and_off() {
    let dir = Scratch::new("tracks");
    let video = clips::video(&dir.0, "a.mkv", 5);
    for name in ["a.en.srt", "a.et.srt"] {
        std::fs::write(dir.0.join(name), "1\n00:00:00,000 --> 00:00:04,000\nHello\n").unwrap();
    }
    let mut run = Run::new(&dir, &[&video]);
    run.apply(Command::Pause);
    run.ready();
    let shown = |run: &Run| run.session.status().tracks.subtitle;
    assert_eq!(shown(&run), Some(0));
    run.apply(Command::NextSubtitle);
    assert_eq!(shown(&run), Some(1));
    run.apply(Command::ToggleSubtitles);
    assert_eq!(shown(&run), None);
    run.apply(Command::ToggleSubtitles);
    assert_eq!(shown(&run), Some(1));
    assert_eq!(
        run.apply(Command::NextSubtitle),
        [Effect::Message("Subtitles off".to_owned())]
    );
    assert_eq!(
        run.apply(Command::NextAudio),
        [Effect::Message("There is no other sound track.".to_owned())]
    );
}

#[test]
fn should_do_nothing_harmful_when_empty() {
    let dir = Scratch::new("empty");
    let mut run = Run::new(&dir, &[]);
    for command in [
        Command::PlayPause,
        Command::Next,
        Command::Previous,
        Command::SeekBy(5.0),
        Command::Stop,
        Command::NextSubtitle,
        Command::Select(3),
        Command::StepFrame(dots_player::command::Direction::Back),
    ] {
        run.apply(command);
    }
    assert_eq!(run.session.status().path, None::<PathBuf>);
    assert_eq!(run.apply(Command::ToggleFullscreen), [Effect::Fullscreen(true)]);
    assert_eq!(run.apply(Command::LeaveFullscreen), [Effect::Fullscreen(false)]);
    assert_eq!(run.apply(Command::LeaveFullscreen), []);
}

#[test]
fn should_keep_the_speed_from_song_to_song() {
    let dir = Scratch::new("songspeed");
    let songs = ["a.flac", "b.flac"].map(|name| clips::audio(&dir.0, name, 4));
    let mut run = Run::new(&dir, &[&songs[0], &songs[1]]);
    run.apply(Command::SetSpeed(2.0));
    run.plays(&songs[1]);
    let start = Instant::now();
    run.until("closing", Run::has_closed);
    assert_near(start.elapsed(), 2.0, 0.6);
}

#[test]
fn should_change_the_speed_just_before_the_next_song() {
    let dir = Scratch::new("latespeed");
    let songs = ["a.flac", "b.flac"].map(|name| clips::audio(&dir.0, name, 4));
    let mut run = Run::new(&dir, &[&songs[0], &songs[1]]);
    run.plays(&songs[0]);
    run.reaches(Duration::from_millis(3300), |_| false);
    run.apply(Command::SetSpeed(2.0));
    run.plays(&songs[1]);
    let start = Instant::now();
    run.until("closing", Run::has_closed);
    assert_near(start.elapsed(), 2.0, 0.6);
}

#[test]
fn should_jump_back_in_the_same_song_near_its_end() {
    let dir = Scratch::new("songback");
    let songs = ["a.flac", "b.flac"].map(|name| clips::audio(&dir.0, name, 4));
    let mut run = Run::new(&dir, &[&songs[0], &songs[1]]);
    run.plays(&songs[0]);
    run.reaches(Duration::from_millis(3300), |_| false);
    run.apply(Command::SeekTo(Duration::from_secs(1)));
    run.reaches(Duration::from_millis(700), |_| false);
    let status = run.session.status();
    assert_eq!(status.path.as_ref(), Some(&songs[0]));
    assert_near(status.position, 1.7, 0.4);
    run.plays(&songs[1]);
}

#[test]
fn should_play_a_song_to_its_end_when_the_next_one_is_broken() {
    let dir = Scratch::new("brokennext");
    let song = clips::audio(&dir.0, "a.flac", 4);
    let broken = dir.0.join("b.mp3");
    std::fs::rename(clips::corrupt(&dir.0), &broken).unwrap();
    let mut run = Run::new(&dir, &[&song, &broken]);
    run.plays(&song);
    let start = Instant::now();
    run.until("the message", |run| run.has_said("Could not play b.mp3"));
    assert!(start.elapsed() > Duration::from_millis(3500), "{:?}", start.elapsed());
}

#[test]
// GStreamer estimates it from the size of the file.
fn should_learn_a_length_that_comes_late() {
    let dir = Scratch::new("latelength");
    let song = clips::make(
        "audiotestsrc num-buffers=1300 ! audio/x-raw,rate=44100,channels=1 ! audioconvert ! lamemp3enc ! filesink name=out",
        &dir.0.join("a.mp3"),
    );
    let mut run = Run::new(&dir, &[&song]);
    assert!(
        run.reaches(Duration::from_secs(3), |run| {
            let length = run.session.status().length;
            length.is_some_and(|length| (length.as_secs_f64() - 30.2).abs() < 2.5)
        }),
        "{:?}",
        run.session.status().length
    );
}

#[test]
fn should_start_as_the_command_line_asks() {
    let dir = Scratch::new("startas");
    let film = clips::video(&dir.0, "film.mkv", 20);
    store(&dir).set_volume(Mode::Window, 0.8).unwrap();
    let start = Start {
        position: Some(Duration::from_secs(12)),
        volume: Some(0.3),
        speed: Some(1.5),
        is_paused: true,
        is_muted: true,
        repeat: Repeat::All,
        ..Start::default()
    };
    let mut run = Run::started(&dir, &[&film], start);
    run.ready();
    let status = run.session.status();
    assert_near(status.position, 12.0, 0.1);
    assert_eq!((status.volume, status.speed, status.muted), (0.3, 1.5, true));
    assert_eq!((status.state, status.repeat), (PlayState::Paused, Repeat::All));
    run.apply(Command::Quit);
    assert_eq!(store(&dir).volume(Mode::Window), 0.8, "only for this time");
}

#[test]
fn should_begin_afresh_when_asked() {
    let dir = Scratch::new("afresh");
    let film = clips::video(&dir.0, "film.mkv", 20);
    let kept = store(&dir).remember(&film, Duration::from_secs(9), Duration::from_secs(20));
    kept.unwrap();
    let start = |is_fresh| Start {
        is_fresh,
        is_paused: true,
        ..Start::default()
    };
    for (is_fresh, expected) in [(true, 0.0), (false, 9.0)] {
        let mut run = Run::started(&dir, &[&film], start(is_fresh));
        run.ready();
        assert_near(run.session.status().position, expected, 0.1);
    }
}

#[test]
fn should_show_the_subtitles_that_were_asked_for() {
    let dir = Scratch::new("asksubs");
    let film = clips::video(&dir.0, "film.mkv", 5);
    let file = |name: &str| {
        let path = dir.0.join(name);
        std::fs::write(&path, "1\n00:00:00,000 --> 00:00:04,000\nx\n").unwrap();
        path
    };
    file("film.en.srt");
    file("film.et.srt");
    let shown = |start: Start| {
        let mut run = Run::started(&dir, &[&film], start);
        run.ready();
        let tracks = run.session.status().tracks;
        tracks.subtitle.map(|index| tracks.subtitles[index].label.clone())
    };
    let asked = Start {
        subtitles: Some(file("other.srt")),
        ..Start::default()
    };
    assert_eq!(shown(asked).as_deref(), Some("other.srt"));
    let none = Start {
        has_no_subtitles: true,
        ..Start::default()
    };
    assert_eq!(shown(none), None);
    let mut estonian = Start::default();
    estonian.languages.subtitles = vec!["et".to_owned()];
    assert_eq!(shown(estonian).as_deref(), Some("film.et.srt"));
    assert_eq!(shown(Start::default()).as_deref(), Some("film.en.srt"));
}
