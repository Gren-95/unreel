//! The buttons of the player: which there are, what each does, and going through them with Tab.

use crate::command::Command;
use crate::events::PlayState;
use crate::keys::SEEK_SHORT;
use crate::playlist::Repeat;
use crate::session::Status;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Seek,
    Mute,
    Volume,
    Previous,
    Back,
    Play,
    Forward,
    Next,
    Shuffle,
    Repeat,
    Subtitles,
    Sound,
    Speed,
    Fullscreen,
    /// Of the empty window.
    Open,
}

/// Where in the row under the position bar a control lies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Left,
    Middle,
    Right,
}

/// The lists that open over the controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Menu {
    Subtitles,
    Sound,
    Speed,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Command(Command),
    Menu(Menu),
    OpenFiles,
}

pub const SPEEDS: [f64; 8] = [0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 3.0];
/// From this width all controls fit beside the ones in the middle.
const WIDE: f32 = 560.0;
/// From this one, those for a list of songs; narrower, only the most used.
const MEDIUM: f32 = 470.0;

/// The controls to show in a window of `width`, in the order they are laid out in.
pub fn controls(status: &Status, width: f32) -> Vec<Control> {
    if status.path.is_none() {
        return vec![Control::Open];
    }
    let is_list = status.has_next || status.has_previous;
    let is_wide = width >= WIDE;
    let is_medium = width >= MEDIUM;
    let all = [
        (Control::Seek, true),
        (Control::Mute, true),
        (Control::Volume, is_wide),
        (Control::Previous, is_list && is_medium),
        (Control::Back, true),
        (Control::Play, true),
        (Control::Forward, true),
        (Control::Next, is_list && is_medium),
        (Control::Shuffle, is_list && is_medium && !status.has_video),
        (Control::Repeat, is_medium && !status.has_video),
        (Control::Subtitles, !status.tracks.subtitles.is_empty()),
        (Control::Sound, status.tracks.audio.len() > 1),
        (Control::Speed, is_wide || (is_medium && !status.has_video)),
        (Control::Fullscreen, status.has_video),
    ];
    all.into_iter()
        .filter_map(|(control, is_shown)| is_shown.then_some(control))
        .collect()
}

pub fn place(control: Control) -> Place {
    match control {
        Control::Mute | Control::Volume => Place::Left,
        Control::Previous | Control::Back | Control::Play | Control::Forward | Control::Next => Place::Middle,
        _ => Place::Right,
    }
}

/// The control after (or before) `current`; around the ends.
pub fn step(shown: &[Control], current: Option<Control>, is_back: bool) -> Option<Control> {
    let count = shown.len();
    let index = current.and_then(|control| shown.iter().position(|other| *other == control));
    let next = match (index, is_back) {
        (None, false) => 0,
        (None, true) => count.checked_sub(1)?,
        (Some(index), false) => (index + 1) % count,
        (Some(index), true) => (index + count - 1) % count,
    };
    shown.get(next).copied()
}

/// What pressing a control does; the bars do nothing.
pub fn press(control: Control, status: &Status) -> Option<Action> {
    let command = match control {
        Control::Seek | Control::Volume => return None,
        Control::Subtitles => return Some(Action::Menu(Menu::Subtitles)),
        Control::Sound => return Some(Action::Menu(Menu::Sound)),
        Control::Speed => return Some(Action::Menu(Menu::Speed)),
        Control::Open => return Some(Action::OpenFiles),
        Control::Previous => Command::Previous,
        Control::Back => Command::SeekBy(-SEEK_SHORT),
        Control::Play => Command::PlayPause,
        Control::Forward => Command::SeekBy(SEEK_SHORT),
        Control::Next => Command::Next,
        Control::Mute => Command::ToggleMute,
        Control::Shuffle => Command::SetShuffle(!status.shuffled),
        Control::Repeat => Command::SetRepeat(match status.repeat {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::One,
            Repeat::One => Repeat::Off,
        }),
        Control::Fullscreen => Command::ToggleFullscreen,
    };
    Some(Action::Command(command))
}

/// The words of a control's tooltip, with its key.
pub fn tip(control: Control, status: &Status) -> &'static str {
    match control {
        Control::Seek => "Position (Left, Right)",
        Control::Previous => "Previous (<)",
        Control::Play if status.state == PlayState::Playing => "Pause (Space)",
        Control::Play => "Play (Space)",
        Control::Back => "Back 5 seconds (Left)",
        Control::Forward => "Forward 5 seconds (Right)",
        Control::Next => "Next (>)",
        Control::Mute if status.muted => "Sound on (M)",
        Control::Mute => "Sound off (M)",
        Control::Volume => "Volume (9, 0)",
        Control::Shuffle if status.shuffled => "Play in order",
        Control::Shuffle => "Shuffle",
        Control::Repeat => match status.repeat {
            Repeat::Off => "Repeat the list",
            Repeat::All => "Repeat this one",
            Repeat::One => "Do not repeat",
        },
        Control::Subtitles => "Subtitles (J)",
        Control::Sound => "Sound track (#)",
        Control::Speed => "Speed ([, ])",
        Control::Fullscreen if status.is_fullscreen => "Leave fullscreen (F)",
        Control::Fullscreen => "Fullscreen (F)",
        Control::Open => "Open files",
    }
}

/// One line of a menu.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub label: String,
    pub is_on: bool,
    pub command: Command,
}

pub fn choices(menu: Menu, status: &Status) -> Vec<Choice> {
    let tracks = &status.tracks;
    match menu {
        Menu::Subtitles => {
            let off = Choice {
                label: "Off".to_owned(),
                is_on: tracks.subtitle.is_none(),
                command: Command::SelectSubtitle(None),
            };
            let tracks = tracks.subtitles.iter().enumerate().map(|(index, track)| Choice {
                label: track.label.clone(),
                is_on: tracks.subtitle == Some(index),
                command: Command::SelectSubtitle(Some(index)),
            });
            std::iter::once(off).chain(tracks).collect()
        }
        Menu::Sound => tracks
            .audio
            .iter()
            .enumerate()
            .map(|(index, track)| Choice {
                label: track.label.clone(),
                is_on: tracks.sound == Some(index),
                command: Command::SelectAudio(index),
            })
            .collect(),
        Menu::Speed => SPEEDS
            .iter()
            .map(|speed| Choice {
                label: format!("{speed}x"),
                is_on: (status.speed - speed).abs() < 0.005,
                command: Command::SetSpeed(*speed),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::Tags;
    use crate::tracks::{Track, Tracks};
    use std::path::PathBuf;
    use std::time::Duration;

    fn status() -> Status {
        Status {
            state: PlayState::Playing,
            path: Some(PathBuf::from("a.mkv")),
            tags: Tags::default(),
            position: Duration::ZERO,
            length: None,
            volume: 1.0,
            muted: false,
            speed: 1.0,
            has_video: true,
            has_next: false,
            has_previous: false,
            shuffled: false,
            repeat: Repeat::Off,
            tracks: Tracks::default(),
            is_fullscreen: false,
            failure: None,
        }
    }

    fn track(label: &str) -> Track {
        Track {
            id: String::new(),
            label: label.to_owned(),
            language: None,
        }
    }

    #[test]
    fn should_leave_out_what_has_nothing_to_choose() {
        let mut status = status();
        let alone = controls(&status, 900.0);
        for absent in [Control::Next, Control::Subtitles, Control::Sound, Control::Shuffle] {
            assert!(!alone.contains(&absent), "{absent:?}");
        }
        status.has_next = true;
        status.tracks.subtitles = vec![track("English")];
        status.tracks.audio = vec![track("English"), track("Eesti")];
        let more = controls(&status, 900.0);
        for present in [Control::Next, Control::Subtitles, Control::Sound, Control::Fullscreen] {
            assert!(more.contains(&present), "{present:?}");
        }
        let narrow = controls(&status, 300.0);
        assert!(narrow.contains(&Control::Play) && !narrow.contains(&Control::Volume));
        status.path = None;
        assert_eq!(controls(&status, 900.0), [Control::Open]);
    }

    #[test]
    fn should_have_the_skips_on_each_side_of_play() {
        let mut status = status();
        status.has_next = true;
        let middle = |width| {
            let mut shown = controls(&status, width);
            shown.retain(|control| place(*control) == Place::Middle);
            shown
        };
        let skips = [Control::Back, Control::Play, Control::Forward];
        assert_eq!(middle(300.0), skips);
        let wide = middle(900.0);
        assert_eq!(wide[1..4], skips);
        assert_eq!((wide[0], wide[4]), (Control::Previous, Control::Next));
        let by = |control| press(control, &status);
        assert_eq!(by(Control::Back), Some(Action::Command(Command::SeekBy(-5.0))));
        assert_eq!(by(Control::Forward), Some(Action::Command(Command::SeekBy(5.0))));
    }

    #[test]
    fn should_have_all_for_a_list_of_songs_in_the_music_window() {
        let mut status = status();
        status.has_video = false;
        status.has_next = true;
        let shown = controls(&status, crate::placing::MUSIC_SIZE.0);
        for control in [
            Control::Previous,
            Control::Next,
            Control::Shuffle,
            Control::Repeat,
            Control::Speed,
        ] {
            assert!(shown.contains(&control), "{control:?}");
        }
    }

    #[test]
    fn should_go_around_with_tab() {
        let shown = [Control::Seek, Control::Play, Control::Mute];
        assert_eq!(step(&shown, None, false), Some(Control::Seek));
        assert_eq!(step(&shown, None, true), Some(Control::Mute));
        assert_eq!(step(&shown, Some(Control::Mute), false), Some(Control::Seek));
        assert_eq!(step(&shown, Some(Control::Seek), true), Some(Control::Mute));
        assert_eq!(step(&shown, Some(Control::Speed), false), Some(Control::Seek));
        assert_eq!(step(&[], None, true), None);
    }

    #[test]
    fn should_mark_the_choice_that_is_on() {
        let mut status = status();
        status.tracks.subtitles = vec![track("English"), track("Eesti")];
        status.tracks.subtitle = Some(1);
        let on = |menu| {
            let choices = choices(menu, &status);
            choices
                .iter()
                .filter(|choice| choice.is_on)
                .map(|choice| choice.label.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(on(Menu::Subtitles), ["Eesti"]);
        assert_eq!(on(Menu::Speed), ["1x"]);
    }

    #[test]
    fn should_go_from_no_repeat_to_all_to_one() {
        let mut status = status();
        for expected in [Repeat::All, Repeat::One, Repeat::Off] {
            let Some(Action::Command(Command::SetRepeat(next))) = press(Control::Repeat, &status) else {
                panic!("not a repeat");
            };
            assert_eq!(next, expected);
            status.repeat = next;
        }
    }
}
