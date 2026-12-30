//! Everything the player can be told to do. Keys, buttons and the media interface (MPRIS) all come down to these.

use std::path::PathBuf;
use std::time::Duration;

use crate::playlist::Repeat;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Back,
    Forward,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    PlayPause,
    Play,
    Pause,
    Stop,
    Next,
    Previous,
    /// Seconds, negative for back.
    SeekBy(f64),
    SeekTo(Duration),
    StepFrame(Direction),
    /// 1.0 is 100%.
    SetVolume(f64),
    VolumeBy(f64),
    ToggleMute,
    SetSpeed(f64),
    SpeedBy(f64),
    NextSubtitle,
    ToggleSubtitles,
    SelectSubtitle(Option<usize>),
    /// Seconds later, negative for earlier.
    SubtitleDelayBy(f64),
    NextAudio,
    SelectAudio(usize),
    SetShuffle(bool),
    SetRepeat(Repeat),
    /// A file of the playlist, by its place in play order.
    Select(usize),
    Open(Vec<PathBuf>),
    ToggleFullscreen,
    LeaveFullscreen,
    Screenshot,
    Raise,
    Quit,
}
