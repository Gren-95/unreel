//! How large the window opens.

use std::process::Command;

use serde_json::Value;

/// A window takes at most this part of the screen.
const LARGEST: f32 = 0.9;
/// Room for the controls.
const SMALLEST_WIDTH: f32 = 480.0;
pub const MIN_SIZE: (f32, f32) = (320.0, 200.0);
pub const MUSIC_SIZE: (f32, f32) = (460.0, 620.0);
pub const EMPTY_SIZE: (f32, f32) = (640.0, 400.0);
/// Taken when Hyprland does not say how large the screen is.
const USUAL_SCREEN: Screen = Screen {
    width: 1280.0,
    height: 800.0,
    scale: 1.0,
};

/// The screen in window units, and how many dots one of those is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Screen {
    width: f32,
    height: f32,
    scale: f32,
}

/// The screen in use, as `hyprctl -j monitors` tells it.
fn focused(monitors: &Value) -> Option<Screen> {
    let monitor = monitors
        .as_array()?
        .iter()
        .find(|monitor| monitor["focused"].as_bool() == Some(true))?;
    let number = |name: &str| monitor[name].as_f64().filter(|number| *number > 0.0);
    let (width, height, scale) = (number("width")?, number("height")?, number("scale")?);
    let is_turned = monitor["transform"].as_i64().unwrap_or(0) % 2 == 1;
    let (width, height) = if is_turned { (height, width) } else { (width, height) };
    Some(Screen {
        width: (width / scale) as f32,
        height: (height / scale) as f32,
        scale: scale as f32,
    })
}

pub fn screen() -> Screen {
    Command::new("hyprctl")
        .args(["-j", "monitors"])
        .output()
        .ok()
        .and_then(|output| serde_json::from_slice(&output.stdout).ok())
        .and_then(|monitors| focused(&monitors))
        .unwrap_or(USUAL_SCREEN)
}

/// The size for a video of so many dots: its own, unless that is too large for the screen or too small for the controls.
pub fn video_size(video: (u32, u32), screen: Screen) -> (f32, f32) {
    let width = video.0.max(1) as f32 / screen.scale;
    let height = video.1.max(1) as f32 / screen.scale;
    let grown = (SMALLEST_WIDTH / width).max(1.0);
    let fitting = (screen.width * LARGEST / width).min(screen.height * LARGEST / height);
    let scale = grown.min(fitting);
    ((width * scale).round(), (height * scale).round())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SCREEN: Screen = Screen {
        width: 1920.0,
        height: 1200.0,
        scale: 1.0,
    };

    #[test]
    fn should_open_a_video_at_its_own_size_up_to_most_of_the_screen() {
        assert_eq!(video_size((1280, 720), SCREEN), (1280.0, 720.0));
        assert_eq!(video_size((3840, 2160), SCREEN), (1728.0, 972.0));
        assert_eq!(video_size((1080, 1920), SCREEN), (608.0, 1080.0));
        assert_eq!(video_size((160, 120), SCREEN), (480.0, 360.0));
        assert_eq!(
            video_size((1920, 1080), Screen { scale: 2.0, ..SCREEN }),
            (960.0, 540.0)
        );
    }

    #[test]
    fn should_read_the_screen_in_use() {
        let monitors = json!([
            { "width": 800, "height": 600, "scale": 1.0, "focused": false },
            { "width": 3840, "height": 2160, "scale": 2.0, "transform": 1, "focused": true },
        ]);
        let expected = Screen {
            width: 1080.0,
            height: 1920.0,
            scale: 2.0,
        };
        assert_eq!(focused(&monitors), Some(expected));
        assert_eq!(focused(&json!([])), None);
        assert_eq!(
            focused(&json!([{ "focused": true, "width": 0, "height": 1, "scale": 1 }])),
            None
        );
    }
}
