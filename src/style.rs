//! Colours, fonts and widget styles, the same as the settings app's (apps/settings/src/style.rs, taken from
//! config/quickshell/Theme.qml). What lies over the video takes an `opacity`, so it can fade.

use std::path::Path;

use iced::widget::{button, container, scrollable, slider};
use iced::{Background, Border, Color, Theme, border};

pub const BG: Color = rgb(0x1c1917);
pub const BG_DEEP: Color = rgb(0x16130f);
pub const BG_HOVER: Color = rgb(0x231f1d);
pub const BG_ACTIVE: Color = rgb(0x332e2b);
pub const BORDER: Color = rgb(0x3a3633);
pub const FG: Color = rgb(0xfafaf9);
pub const FG_MUTED: Color = rgb(0xd6d3d1);
pub const MUTED: Color = rgb(0xa8a29e);
const INK: Color = rgb(0x0c0a09);
const RED: Color = rgb(0xff4d5e);
const GREEN: Color = rgb(0x2ee59d);
const YELLOW: Color = rgb(0xffc531);
const ORANGE: Color = rgb(0xff7a1a);

/// Text font: GNOME's interface font (adwaita-sans-fonts), as in the settings app.
pub const FONT: iced::Font = iced::Font::with_name("Adwaita Sans");

const fn rgb(hex: u32) -> Color {
    Color::from_rgb(
        ((hex >> 16) & 0xff) as f32 / 255.0,
        ((hex >> 8) & 0xff) as f32 / 255.0,
        (hex & 0xff) as f32 / 255.0,
    )
}

fn parse_hex(hex: &str) -> Option<Color> {
    let digits = hex.trim().strip_prefix('#')?;
    if digits.len() != 6 {
        return None;
    }
    u32::from_str_radix(digits, 16).ok().map(rgb)
}

/// The shell's accent colour by `accent-primary` name, as the settings app reads it.
fn accent(name: &str, auto_hex: &str) -> Color {
    match name {
        "blue" => rgb(0x4c9aff),
        "green" => GREEN,
        "red" => RED,
        "yellow" => YELLOW,
        "purple" => rgb(0xb57bff),
        "pink" => rgb(0xff6fb5),
        "teal" => rgb(0x2ee6d6),
        "slate" => rgb(0x94a3b8),
        "auto" => parse_hex(auto_hex).unwrap_or(ORANGE),
        _ => ORANGE,
    }
}

/// The accent from the shell's settings store.
pub fn accent_from(store: &Path) -> Color {
    let read = |file: &str| std::fs::read_to_string(store.join(file)).unwrap_or_default();
    accent(read("accent-primary").trim(), &read("accent-auto-hex"))
}

pub fn theme(accent: Color) -> Theme {
    Theme::custom(
        "Dots",
        iced::theme::Palette {
            background: BG,
            text: FG,
            primary: accent,
            success: GREEN,
            warning: YELLOW,
            danger: RED,
        },
    )
}

pub fn faded(color: Color, opacity: f32) -> Color {
    color.scale_alpha(opacity)
}

fn filled(color: Color) -> container::Style {
    container::Style {
        background: Some(Background::Color(color)),
        text_color: Some(FG),
        ..container::Style::default()
    }
}

/// Around the video.
pub fn screen(_: &Theme) -> container::Style {
    filled(Color::BLACK)
}

/// Behind music, and the empty window.
pub fn page(_: &Theme) -> container::Style {
    filled(BG)
}

/// The bar with the controls: over a video it lets the picture through a little.
pub fn bar(opacity: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| filled(faded(BG_DEEP, 0.86 * opacity))
}

/// Tooltips, menus and messages.
pub fn card(opacity: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        border: Border {
            color: faded(BORDER, opacity),
            width: 1.0,
            radius: border::radius(8.0),
        },
        text_color: Some(faded(FG, opacity)),
        ..filled(faded(BG, 0.94 * opacity))
    }
}

/// Where the cover goes when there is none.
pub fn no_cover(_: &Theme) -> container::Style {
    container::Style {
        border: border::rounded(12),
        text_color: Some(MUTED),
        ..filled(BG_HOVER)
    }
}

/// A button of the bar. `is_on` ones carry the accent; the focused one has a ring.
pub fn control(is_on: bool, is_focused: bool, opacity: f32) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let is_hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let color = if is_on { theme.palette().primary } else { FG };
        button::Style {
            background: is_hovered.then_some(Background::Color(faded(BG_ACTIVE, opacity))),
            text_color: faded(color, opacity),
            border: Border {
                color: faded(FG, if is_focused { opacity } else { 0.0 }),
                width: 2.0,
                radius: border::radius(8.0),
            },
            ..button::Style::default()
        }
    }
}

/// A line of a menu or of the list of songs.
pub fn line(is_on: bool, is_focused: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let is_hovered = is_focused || matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: is_hovered.then_some(Background::Color(BG_ACTIVE)),
            text_color: if is_on { theme.palette().primary } else { FG_MUTED },
            border: border::rounded(6),
            ..button::Style::default()
        }
    }
}

/// The one button of the empty window.
pub fn main_button(is_focused: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let accent = theme.palette().primary;
        let is_hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(faded(accent, if is_hovered { 0.85 } else { 1.0 }))),
            text_color: INK,
            border: Border {
                color: if is_focused { FG } else { accent },
                width: 2.0,
                radius: border::radius(8.0),
            },
            ..button::Style::default()
        }
    }
}

/// The position and volume bars.
pub fn rail(is_focused: bool, opacity: f32) -> impl Fn(&Theme, slider::Status) -> slider::Style {
    move |theme, status| {
        let accent = theme.palette().primary;
        let is_used = is_focused || !matches!(status, slider::Status::Active);
        slider::Style {
            rail: slider::Rail {
                backgrounds: (
                    Background::Color(faded(accent, opacity)),
                    Background::Color(faded(FG, 0.25 * opacity)),
                ),
                width: 4.0,
                border: border::rounded(2),
            },
            handle: slider::Handle {
                shape: slider::HandleShape::Circle {
                    radius: if is_used { 8.0 } else { 6.0 },
                },
                background: Background::Color(faded(if is_focused { FG } else { accent }, opacity)),
                border_width: if is_focused { 3.0 } else { 0.0 },
                border_color: faded(accent, opacity),
            },
        }
    }
}

/// The thin bar beside a long list.
pub fn scroller(theme: &Theme, status: scrollable::Status) -> scrollable::Style {
    let mut style = scrollable::default(theme, status);
    style.vertical_rail.background = None;
    style.vertical_rail.scroller.background = Background::Color(BORDER);
    style
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_read_the_accent_of_the_shell() {
        assert_eq!(accent("blue", ""), rgb(0x4c9aff));
        assert_eq!(accent("auto", "#102030\n"), rgb(0x102030));
        assert_eq!(accent("auto", "nonsense"), ORANGE);
        assert_eq!(accent("", ""), ORANGE);
    }
}
