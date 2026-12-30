//! Keys, the same as mpv's.

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};

use crate::command::{Command, Direction};

pub const SEEK_SHORT: f64 = 5.0;
const SEEK_LONG: f64 = 60.0;
const VOLUME_STEP: f64 = 0.02;
const SPEED_STEP: f64 = 0.1;
const DELAY_STEP: f64 = 0.1;

/// What a key does. `key` is the key as typed, with Shift applied (iced's `modified_key`), so `<` and `#` work on any
/// keyboard layout.
pub fn command(key: &Key, modifiers: Modifiers) -> Option<Command> {
    if modifiers.intersects(Modifiers::CTRL | Modifiers::ALT | Modifiers::LOGO) {
        return None;
    }
    match key {
        Key::Named(named) => named_command(*named),
        Key::Character(text) if text == "Z" => Some(Command::SubtitleDelayBy(DELAY_STEP)),
        Key::Character(text) => text_command(&text.to_lowercase()),
        Key::Unidentified => None,
    }
}

fn named_command(key: Named) -> Option<Command> {
    Some(match key {
        Named::Space => Command::PlayPause,
        Named::ArrowLeft => Command::SeekBy(-SEEK_SHORT),
        Named::ArrowRight => Command::SeekBy(SEEK_SHORT),
        Named::ArrowDown => Command::SeekBy(-SEEK_LONG),
        Named::ArrowUp => Command::SeekBy(SEEK_LONG),
        Named::Backspace => Command::SetSpeed(1.0),
        Named::Escape => Command::LeaveFullscreen,
        _ => return None,
    })
}

fn text_command(key: &str) -> Option<Command> {
    Some(match key {
        "p" | " " => Command::PlayPause,
        "9" => Command::VolumeBy(-VOLUME_STEP),
        "0" => Command::VolumeBy(VOLUME_STEP),
        "m" => Command::ToggleMute,
        "[" => Command::SpeedBy(-SPEED_STEP),
        "]" => Command::SpeedBy(SPEED_STEP),
        "," => Command::StepFrame(Direction::Back),
        "." => Command::StepFrame(Direction::Forward),
        "j" => Command::NextSubtitle,
        "v" => Command::ToggleSubtitles,
        "#" => Command::NextAudio,
        "z" => Command::SubtitleDelayBy(-DELAY_STEP),
        "<" => Command::Previous,
        ">" => Command::Next,
        "f" => Command::ToggleFullscreen,
        "s" => Command::Screenshot,
        "q" => Command::Quit,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::keyboard::Modifiers;

    fn text(key: &str) -> Key {
        Key::Character(key.into())
    }

    #[test]
    fn should_answer_mpvs_keys() {
        let named = |name| Key::Named(name);
        let table = [
            (named(Named::Space), Command::PlayPause),
            (text("p"), Command::PlayPause),
            (named(Named::ArrowLeft), Command::SeekBy(-5.0)),
            (named(Named::ArrowRight), Command::SeekBy(5.0)),
            (named(Named::ArrowDown), Command::SeekBy(-60.0)),
            (named(Named::ArrowUp), Command::SeekBy(60.0)),
            (text("9"), Command::VolumeBy(-0.02)),
            (text("0"), Command::VolumeBy(0.02)),
            (text("m"), Command::ToggleMute),
            (text("["), Command::SpeedBy(-0.1)),
            (text("]"), Command::SpeedBy(0.1)),
            (named(Named::Backspace), Command::SetSpeed(1.0)),
            (text(","), Command::StepFrame(Direction::Back)),
            (text("."), Command::StepFrame(Direction::Forward)),
            (text("j"), Command::NextSubtitle),
            (text("v"), Command::ToggleSubtitles),
            (text("#"), Command::NextAudio),
            (text("z"), Command::SubtitleDelayBy(-0.1)),
            (text("Z"), Command::SubtitleDelayBy(0.1)),
            (text("<"), Command::Previous),
            (text(">"), Command::Next),
            (text("f"), Command::ToggleFullscreen),
            (named(Named::Escape), Command::LeaveFullscreen),
            (text("s"), Command::Screenshot),
            (text("q"), Command::Quit),
        ];
        for (key, expected) in table {
            assert_eq!(command(&key, Modifiers::empty()), Some(expected), "{key:?}");
        }
    }

    #[test]
    fn should_answer_letters_with_caps_lock_on() {
        assert_eq!(command(&text("F"), Modifiers::empty()), Some(Command::ToggleFullscreen));
    }

    #[test]
    fn should_leave_shortcuts_with_modifiers_alone() {
        for modifiers in [Modifiers::CTRL, Modifiers::ALT, Modifiers::LOGO] {
            assert_eq!(command(&text("q"), modifiers), None);
        }
        assert_eq!(
            command(&text("Z"), Modifiers::SHIFT),
            Some(Command::SubtitleDelayBy(0.1))
        );
        assert_eq!(command(&text("x"), Modifiers::empty()), None);
    }
}
