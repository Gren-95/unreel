//! How the player starts, as the command line asks.

use std::path::PathBuf;
use std::time::Duration;

use crate::languages::Languages;
use crate::playlist::Repeat;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Start {
    /// Of the first file; otherwise it goes on where it was left.
    pub position: Option<Duration>,
    /// Files start at their beginning, wherever they were left.
    pub is_fresh: bool,
    /// 1.0 is 100%.
    pub volume: Option<f64>,
    pub is_muted: bool,
    pub speed: Option<f64>,
    pub is_paused: bool,
    pub is_fullscreen: bool,
    pub repeat: Repeat,
    /// A subtitle file for the first file.
    pub subtitles: Option<PathBuf>,
    pub has_no_subtitles: bool,
    pub languages: Languages,
}
