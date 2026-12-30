//! What is seen while music plays: the cover, what it is, and the list.

use std::path::{Path, PathBuf};

use iced::widget::{Column, button, column, container, image, row, scrollable, space, text};
use iced::{Alignment, Element, Fill, Length};
use unreel_icons::{bytes as ico, themed_icon};

use crate::actions::Action;
use crate::app::Message;
use crate::command::Command;
use crate::session::Status;
use crate::style;
use crate::visualizer::Visualizer;

/// The list, for scrolling it to the song that plays.
pub const LIST: &str = "songs";
const ROW: f32 = 32.0;
/// Rows drawn beside those in sight, so a quick scroll does not show a gap.
const SPARE_ROWS: usize = 8;

pub const PADDING: f32 = 16.0;
/// A page lower than this has no room for the bars.
const LOWEST_WITH_BARS: f32 = 300.0;

/// How high the bars of the visualizer are on a page of `height`; 0 for none.
fn bars_height(height: f32) -> f32 {
    if height < LOWEST_WITH_BARS {
        0.0
    } else {
        (height * 0.18).min(180.0)
    }
}

/// The part of the list that is in sight.
#[derive(Debug, Clone, Copy, Default)]
pub struct Scrolled {
    pub offset: f32,
    pub height: f32,
}

/// The rows to draw of a list of `count`; a list of thousands stays quick this way.
fn rows_in_sight(scrolled: Scrolled, count: usize) -> std::ops::Range<usize> {
    let height = if scrolled.height > 0.0 { scrolled.height } else { 1000.0 };
    let first = ((scrolled.offset.max(0.0) / ROW) as usize).saturating_sub(SPARE_ROWS);
    let last = ((scrolled.offset.max(0.0) + height) / ROW).ceil() as usize + SPARE_ROWS;
    first.min(count)..last.min(count)
}

/// Where the list has to be scrolled to so the row at `index` is seen; `None` when it is already.
pub fn scroll_to(index: usize, scrolled: Scrolled) -> Option<f32> {
    let top = index as f32 * ROW;
    let is_seen = top >= scrolled.offset && top + ROW <= scrolled.offset + scrolled.height;
    (!is_seen && scrolled.height > 0.0).then(|| (top - scrolled.height / 2.0 + ROW / 2.0).max(0.0))
}

/// The name of a song in the list: its file's, without the ending.
fn name(path: &Path) -> String {
    path.file_stem()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn list<'a>(items: &[PathBuf], current: usize, scrolled: Scrolled) -> Element<'a, Message> {
    let rows = rows_in_sight(scrolled, items.len());
    let line = |index: usize| {
        button(text(name(&items[index])).size(14).wrapping(text::Wrapping::None))
            .width(Fill)
            .height(ROW)
            .padding([6, 10])
            .clip(true)
            .style(style::line(index == current, false))
            .on_press(Message::Act(Action::Command(Command::Select(index))))
            .into()
    };
    let gap = |rows: usize| space::vertical().height(Length::Fixed(rows as f32 * ROW));
    let content = Column::new()
        .push(gap(rows.start))
        .extend(rows.clone().map(line))
        .push(gap(items.len() - rows.end));
    scrollable(content)
        .id(LIST)
        .on_scroll(|viewport| {
            Message::Scrolled(Scrolled {
                offset: viewport.absolute_offset().y,
                height: viewport.bounds().height,
            })
        })
        .style(style::scroller)
        .width(Fill)
        .height(Fill)
        .into()
}

fn cover<'a>(art: Option<&image::Handle>, size: f32) -> Element<'a, Message> {
    match art {
        Some(art) => image(art.clone())
            .width(size)
            .height(size)
            .content_fit(iced::ContentFit::Contain)
            .border_radius(12)
            .into(),
        None => container(themed_icon(ico::EIGHTH_NOTES, size / 3.0))
            .center(size)
            .style(style::no_cover)
            .into(),
    }
}

/// The page above the controls.
pub fn view<'a>(
    status: &Status,
    art: Option<&image::Handle>,
    (items, current): (&[PathBuf], usize),
    scrolled: Scrolled,
    visualizer: &'a Visualizer,
    (width, height): (f32, f32),
) -> Element<'a, Message> {
    let tags = &status.tags;
    let title = tags
        .title
        .clone()
        .or_else(|| status.path.as_deref().map(name))
        .unwrap_or_default();
    let words = [&tags.artist, &tags.album].into_iter().flatten().cloned();
    let about = words.collect::<Vec<_>>().join(" · ");
    let title = text(title).size(20).wrapping(text::Wrapping::WordOrGlyph);
    let about = text(about)
        .size(14)
        .color(style::MUTED)
        .wrapping(text::Wrapping::WordOrGlyph);
    let has_list = items.len() > 1;
    let bars_height = bars_height(height);
    let bars = (bars_height > 0.0).then(|| visualizer.view(bars_height));
    if !has_list {
        let size = (width - 48.0).min(height - bars_height - 126.0).clamp(48.0, 420.0);
        let words = column![title, about].spacing(4).align_x(Alignment::Center);
        let content = column![cover(art, size), words].spacing(16).align_x(Alignment::Center);
        let content = container(content).center(Fill).clip(true);
        return column![content, bars].spacing(16).padding(PADDING).into();
    }
    let size = (width * 0.3).clamp(48.0, 160.0).min((height * 0.45).max(48.0));
    let head = row![cover(art, size), column![title, about].spacing(4).width(Fill)]
        .spacing(16)
        .align_y(Alignment::Center);
    column![head, bars, list(items, current, scrolled)]
        .spacing(16)
        .padding(PADDING)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_draw_only_the_rows_in_sight() {
        let at = |offset, count| rows_in_sight(Scrolled { offset, height: 320.0 }, count);
        assert_eq!(at(0.0, 5000), 0..18);
        assert_eq!(at(3200.0, 5000), 92..118);
        assert_eq!(at(3200.0, 100), 92..100);
        assert_eq!(at(99_999.0, 3), 3..3);
        assert_eq!(rows_in_sight(Scrolled::default(), 2), 0..2);
    }

    #[test]
    fn should_scroll_only_to_what_is_out_of_sight() {
        let list = Scrolled {
            offset: 320.0,
            height: 320.0,
        };
        assert_eq!((scroll_to(10, list), scroll_to(19, list)), (None, None));
        assert_eq!(scroll_to(40, list), Some(1136.0));
        assert_eq!(scroll_to(0, list), Some(0.0));
        assert_eq!(scroll_to(40, Scrolled::default()), None);
    }
}
