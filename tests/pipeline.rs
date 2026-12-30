//! The pipeline with real files. Sound goes nowhere.

mod clips;

use std::path::Path;
use std::time::{Duration, Instant};

use clips::Scratch;
use dots_player::command::Direction;
use dots_player::events::{Event, PlayError};
use dots_player::pipeline::{Pipeline, Sinks};
use tokio::sync::mpsc::UnboundedReceiver;

const LIMIT: Duration = Duration::from_secs(10);

struct Player {
    pipeline: Pipeline,
    events: UnboundedReceiver<Event>,
}

impl Player {
    fn open(path: &Path) -> Self {
        Self::open_at(path, Duration::ZERO)
    }

    fn open_at(path: &Path, start: Duration) -> Self {
        let (pipeline, events) = Pipeline::new(Sinks::Test).unwrap();
        pipeline.open(path, None, start);
        Self { pipeline, events }
    }

    /// Events up to and including the first that `wanted` accepts.
    fn until(&mut self, wanted: impl Fn(&Event) -> bool) -> Vec<Event> {
        let start = Instant::now();
        let mut seen = Vec::new();
        while start.elapsed() < LIMIT {
            match self.events.try_recv() {
                Ok(event) => {
                    let is_last = wanted(&event);
                    seen.push(event);
                    if is_last {
                        return seen;
                    }
                }
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        panic!("not within {LIMIT:?}; got {seen:?}");
    }

    fn ready(&mut self) -> (bool, Option<Duration>) {
        match self.until(|event| matches!(event, Event::Ready { .. })).pop() {
            Some(Event::Ready { has_video, length }) => (has_video, length),
            _ => unreachable!(),
        }
    }

    fn failure(&mut self) -> PlayError {
        match self.until(|event| matches!(event, Event::Failed(_))).pop() {
            Some(Event::Failed(error)) => error,
            _ => unreachable!(),
        }
    }

    fn settle(&self) {
        let start = Instant::now();
        while self.pipeline.is_seeking() && start.elapsed() < LIMIT {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn assert_near(actual: Duration, expected: f64, slack: f64) {
    assert!(
        (actual.as_secs_f64() - expected).abs() <= slack,
        "{actual:?} is not {expected} ± {slack}"
    );
}

#[test]
fn should_play_a_video_to_its_end() {
    let dir = Scratch::new("play");
    let mut player = Player::open(&clips::video(&dir.0, "a.mkv", 2));
    let (has_video, length) = player.ready();
    assert!(has_video);
    assert_near(length.unwrap(), 2.0, 0.1);
    // The first frame was announced before; taking it makes the next one announced too.
    assert!(player.pipeline.frames().take().is_some());
    let seen = player.until(|event| matches!(event, Event::End));
    assert!(seen.iter().any(|event| matches!(event, Event::Frame)));
}

#[test]
fn should_play_sound_only_and_read_its_tags() {
    let dir = Scratch::new("sound");
    let mut player = Player::open(&clips::audio(&dir.0, "a.flac", 1));
    let seen = player.until(|event| matches!(event, Event::End));
    assert!(
        seen.iter()
            .any(|event| matches!(event, Event::Ready { has_video: false, .. }))
    );
    let title = seen.iter().rev().find_map(|event| match event {
        Event::Tags(tags) => Some((tags.title.clone(), tags.artist.clone(), tags.album.clone())),
        _ => None,
    });
    let text = |text: &str| Some(text.to_owned());
    assert_eq!(title, Some((text("Song"), text("Someone"), text("Record"))));
}

#[test]
fn should_start_at_a_given_position() {
    let dir = Scratch::new("start");
    let mut player = Player::open_at(&clips::video(&dir.0, "a.mkv", 3), Duration::from_millis(1500));
    player.pipeline.pause();
    player.ready();
    assert_near(player.pipeline.position(), 1.5, 0.1);
}

#[test]
fn should_land_on_the_last_of_many_seeks() {
    let dir = Scratch::new("seek");
    let mut player = Player::open(&clips::video(&dir.0, "a.mkv", 4));
    player.pipeline.pause();
    player.ready();
    player.pipeline.seek(Duration::from_secs(1));
    player.settle();
    assert_near(player.pipeline.position(), 1.0, 0.1);
    for step in 0..20 {
        player.pipeline.seek(Duration::from_millis(3000 - step * 50));
    }
    player.settle();
    assert_near(player.pipeline.position(), 2.05, 0.1);
}

#[test]
fn should_end_when_seeking_past_the_end() {
    let dir = Scratch::new("past");
    let mut player = Player::open(&clips::video(&dir.0, "a.mkv", 3));
    player.ready();
    player.pipeline.seek(Duration::from_secs(60));
    let start = Instant::now();
    player.until(|event| matches!(event, Event::End));
    assert!(start.elapsed() < Duration::from_secs(1));
}

#[test]
fn should_step_one_frame_at_a_time() {
    let dir = Scratch::new("step");
    let mut player = Player::open_at(&clips::video(&dir.0, "a.mkv", 2), Duration::from_secs(1));
    player.pipeline.pause();
    player.ready();
    let frame = 1.0 / f64::from(clips::FPS);
    let before = player.pipeline.position().as_secs_f64();
    player.pipeline.step(Direction::Forward);
    player.settle();
    assert_near(player.pipeline.position(), before + frame, 0.02);
    player.pipeline.step(Direction::Back);
    player.settle();
    assert_near(player.pipeline.position(), before, 0.02);
}

#[test]
fn should_say_why_a_file_does_not_play() {
    let dir = Scratch::new("bad");
    assert!(matches!(
        Player::open(&dir.0.join("gone.mkv")).failure(),
        PlayError::Missing
    ));
    assert!(matches!(
        Player::open(&clips::corrupt(&dir.0)).failure(),
        PlayError::Unreadable(_)
    ));
    std::fs::write(dir.0.join("empty.mp4"), "").unwrap();
    assert!(matches!(
        Player::open(&dir.0.join("empty.mp4")).failure(),
        PlayError::Unreadable(_)
    ));
}

#[test]
fn should_play_on_after_a_file_that_failed() {
    let dir = Scratch::new("after");
    let good = clips::video(&dir.0, "a.mkv", 1);
    let mut player = Player::open(&clips::corrupt(&dir.0));
    player.failure();
    player.pipeline.open(&good, None, Duration::ZERO);
    player.until(|event| matches!(event, Event::End));
}

#[test]
fn should_open_names_with_special_characters() {
    let dir = Scratch::new("ä 50% #1?");
    let mut player = Player::open(&clips::video(&dir.0, "ä 50% #1?.mkv", 1));
    assert!(player.ready().0);
}

#[test]
fn should_play_a_video_without_a_frame_rate() {
    let dir = Scratch::new("rate");
    let path = clips::make(
        "videotestsrc num-buffers=25 ! video/x-raw,width=160,height=120,framerate=25/1 ! vp8enc deadline=1 ! \
         capssetter caps=video/x-vp8,framerate=0/1 ! matroskamux ! filesink name=out",
        &dir.0.join("a.mkv"),
    );
    let mut player = Player::open(&path);
    assert!(player.ready().0);
    player.until(|event| matches!(event, Event::End));
}

#[test]
fn should_go_from_one_track_to_the_next_without_a_stop() {
    let dir = Scratch::new("gapless");
    let (first, second) = (clips::audio(&dir.0, "a.flac", 2), clips::audio(&dir.0, "b.flac", 2));
    let mut player = Player::open(&first);
    player.pipeline.queue_next(Some(second));
    let start = Instant::now();
    let seen = player.until(|event| matches!(event, Event::End));
    let count = |wanted: fn(&Event) -> bool| seen.iter().filter(|event| wanted(event)).count();
    assert_eq!(count(|event| matches!(event, Event::Advanced)), 1);
    assert_eq!(count(|event| matches!(event, Event::End)), 1);
    assert_near(start.elapsed(), 4.0, 0.5);
}

#[test]
fn should_play_at_double_speed() {
    let dir = Scratch::new("speed");
    let mut player = Player::open(&clips::video(&dir.0, "a.mkv", 4));
    player.pipeline.set_speed(2.0);
    player.ready();
    let start = Instant::now();
    player.until(|event| matches!(event, Event::End));
    assert_near(start.elapsed(), 2.0, 0.4);
}

#[test]
fn should_close_quickly_while_playing() {
    let dir = Scratch::new("drop");
    let mut player = Player::open(&clips::video(&dir.0, "a.mkv", 2));
    player.ready();
    let start = Instant::now();
    drop(player);
    assert!(start.elapsed() < Duration::from_secs(1));
}
