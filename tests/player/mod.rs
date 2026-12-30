//! A pipeline and its events, for the tests.
#![allow(dead_code)] // each test file uses its own part

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use dots_player::events::{Event, PlayError};
use dots_player::pipeline::{Pipeline, Sinks};
use tokio::sync::mpsc::UnboundedReceiver;

pub const LIMIT: Duration = Duration::from_secs(10);

pub struct Player {
    pub pipeline: Pipeline,
    pub events: UnboundedReceiver<Event>,
}

impl Player {
    pub fn open(path: &Path) -> Self {
        Self::open_with(path, &[], Duration::ZERO)
    }

    pub fn open_with(path: &Path, subtitles: &[PathBuf], start: Duration) -> Self {
        let (pipeline, events) = Pipeline::new(Sinks::Test).unwrap();
        pipeline.open(path, subtitles, start);
        Self { pipeline, events }
    }

    pub fn open_at(path: &Path, start: Duration) -> Self {
        Self::open_with(path, &[], start)
    }

    /// Events up to and including the first that `wanted` accepts.
    pub fn until(&mut self, wanted: impl Fn(&Event) -> bool) -> Vec<Event> {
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

    pub fn ready(&mut self) -> (bool, Option<Duration>) {
        match self.until(|event| matches!(event, Event::Ready { .. })).pop() {
            Some(Event::Ready { has_video, length }) => (has_video, length),
            _ => unreachable!(),
        }
    }

    pub fn failure(&mut self) -> PlayError {
        match self.until(|event| matches!(event, Event::Failed(_))).pop() {
            Some(Event::Failed(error)) => error,
            _ => unreachable!(),
        }
    }

    pub fn settle(&self) {
        let start = Instant::now();
        while self.pipeline.is_seeking() && start.elapsed() < LIMIT {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

pub fn assert_near(actual: Duration, expected: f64, slack: f64) {
    assert!(
        (actual.as_secs_f64() - expected).abs() <= slack,
        "{actual:?} is not {expected} ± {slack}"
    );
}
