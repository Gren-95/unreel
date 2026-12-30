//! The bar with the controls, and the menus that open over it.

use std::time::Duration;

use iced::widget::{Column, Row, button, column, container, row, scrollable, slider, space, stack, text, tooltip};
use iced::{Alignment, Element, Fill, Length};
use unreel_icons::{bytes as ico, themed_icon};

use crate::actions::{self, Action, Choice, Control, Menu, Place};
use crate::app::Message;
use crate::command::Command;
use crate::events::PlayState;
use crate::keys::SEEK_SHORT;
use crate::playlist::Repeat;
use crate::session::{MAX_VOLUME, Status};
use crate::style;
use crate::timetext::time_text;

const ICON: f32 = 18.0;
/// Of the round arrows, which have a number inside.
const SKIP_ICON: f32 = 24.0;
const MENU_WIDTH: f32 = 260.0;
const MENU_HEIGHT: f32 = 280.0;
/// Of the bar, for what lies above it.
pub const BAR_HEIGHT: f32 = 74.0;

/// How the bar is drawn right now.
#[derive(Debug, Clone, Copy)]
pub struct Look {
    pub width: f32,
    pub opacity: f32,
    pub focus: Option<Control>,
}

fn icon(control: Control, status: &Status) -> &'static [u8] {
    match control {
        Control::Previous => ico::SKIP_BACK,
        Control::Play if status.state == PlayState::Playing => ico::PAUSE,
        Control::Play => ico::PLAY,
        Control::Next => ico::SKIP_FORWARD,
        Control::Back => ico::ROTATE_CCW,
        Control::Forward => ico::ROTATE_CW,
        Control::Mute if status.muted || status.volume <= 0.0 => ico::VOLUME_X,
        Control::Mute if status.volume < 0.5 => ico::VOLUME_1,
        Control::Mute => ico::VOLUME_2,
        Control::Shuffle => ico::SHUFFLE,
        Control::Repeat if status.repeat == Repeat::One => ico::REPEAT_1,
        Control::Repeat => ico::REPEAT,
        Control::Subtitles => ico::CAPTIONS,
        Control::Sound => ico::AUDIO_LINES,
        Control::Fullscreen if status.is_fullscreen => ico::MINIMIZE,
        Control::Fullscreen => ico::MAXIMIZE,
        Control::Seek | Control::Volume | Control::Speed | Control::Open => ico::FOLDER_OPEN,
    }
}

fn is_on(control: Control, status: &Status) -> bool {
    match control {
        Control::Shuffle => status.shuffled,
        Control::Repeat => status.repeat != Repeat::Off,
        Control::Subtitles => status.tracks.subtitle.is_some(),
        Control::Speed => (status.speed - 1.0).abs() > 0.005,
        _ => false,
    }
}

fn tipped<'a>(content: Element<'a, Message>, control: Control, status: &Status, look: Look) -> Element<'a, Message> {
    let words = container(text(actions::tip(control, status)).size(12))
        .padding([4, 8])
        .style(style::card(look.opacity));
    tooltip(content, words, tooltip::Position::Top).gap(6).into()
}

fn control_button<'a>(control: Control, status: &Status, look: Look) -> Element<'a, Message> {
    let face: Element<'a, Message> = match control {
        Control::Speed => text(format!("{}x", status.speed)).size(14).into(),
        Control::Back | Control::Forward => stack![
            themed_icon(icon(control, status), SKIP_ICON),
            container(text(SEEK_SHORT.to_string()).size(10)).center(SKIP_ICON),
        ]
        .into(),
        _ => themed_icon(icon(control, status), ICON),
    };
    let message = actions::press(control, status).map(Message::Act);
    let button = button(container(face).center_y(SKIP_ICON))
        .padding([4, 9])
        .style(style::control(
            is_on(control, status),
            look.focus == Some(control),
            look.opacity,
        ))
        .on_press_maybe(message);
    tipped(button.into(), control, status, look)
}

fn position_bar<'a>(status: &Status, look: Look) -> Element<'a, Message> {
    let length = status.length.unwrap_or_default();
    let position = status.position.min(length);
    let bar = slider(0.0..=length.as_secs_f64().max(0.1), position.as_secs_f64(), |seconds| {
        let position = Duration::try_from_secs_f64(seconds).unwrap_or_default();
        Message::Act(Action::Command(Command::SeekTo(position)))
    })
    .step(0.1)
    .style(style::rail(look.focus == Some(Control::Seek), look.opacity));
    let times = match status.length {
        Some(length) => format!("{} / {}", time_text(position), time_text(length)),
        None => time_text(status.position),
    };
    row![bar, text(times).size(13)]
        .spacing(12)
        .align_y(Alignment::Center)
        .into()
}

fn volume_bar<'a>(status: &Status, look: Look) -> Element<'a, Message> {
    let bar = slider(0.0..=MAX_VOLUME, status.volume, |volume| {
        Message::Act(Action::Command(Command::SetVolume(volume)))
    })
    .step(0.01)
    .width(96)
    .style(style::rail(look.focus == Some(Control::Volume), look.opacity));
    tipped(bar.into(), Control::Volume, status, look)
}

/// The bar: playing in the middle, the volume on the left and the choices on the right.
pub fn bar<'a>(status: &Status, look: Look) -> Element<'a, Message> {
    let shown = actions::controls(status, look.width);
    let draw = |control: Control| match control {
        Control::Volume => volume_bar(status, look),
        _ => control_button(control, status, look),
    };
    let group = |place: Place| {
        let controls = shown.iter().copied();
        let here = controls.filter(|control| *control != Control::Seek && actions::place(*control) == place);
        Row::with_children(here.map(draw)).spacing(2).align_y(Alignment::Center)
    };
    // Both sides take the same room, so the middle stays in the middle.
    let content = column![
        position_bar(status, look),
        row![
            container(group(Place::Left)).width(Fill),
            group(Place::Middle),
            container(group(Place::Right)).align_right(Fill),
        ]
        .align_y(Alignment::Center),
    ]
    .spacing(6);
    container(content)
        .padding([10, 14])
        .width(Fill)
        .height(Length::Fixed(BAR_HEIGHT))
        .style(style::bar(look.opacity))
        .into()
}

/// The open menu; `focus` is the line the arrow keys are on.
pub fn menu<'a>(menu: Menu, status: &Status, focus: usize) -> Element<'a, Message> {
    let line = |(index, choice): (usize, Choice)| -> Element<'a, Message> {
        let mark: Element<'a, Message> = if choice.is_on {
            themed_icon(ico::CHECK, 14.0)
        } else {
            space::horizontal().width(14).into()
        };
        button(
            row![mark, text(choice.label).size(14)]
                .spacing(8)
                .align_y(Alignment::Center),
        )
        .width(Fill)
        .padding([6, 10])
        .style(style::line(choice.is_on, index == focus))
        .on_press(Message::Choose(choice.command))
        .into()
    };
    let lines = actions::choices(menu, status).into_iter().enumerate().map(line);
    container(scrollable(Column::with_children(lines)).style(style::scroller))
        .padding(6)
        .max_height(MENU_HEIGHT)
        .width(MENU_WIDTH)
        .style(style::card(1.0))
        .into()
}
