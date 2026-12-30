//! The bars that move with the music.

use std::time::{Duration, Instant};

use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::Tree;
use iced::advanced::{Renderer as _, Widget, mouse, renderer};
use iced::{Color, Element, Fill, Length, Rectangle, Renderer, Size, Theme};

use crate::spectrum::{SILENCE, Spectrum};

const BAR: f32 = 5.0;
const GAP: f32 = 3.0;
/// Decibels between an empty bar and a full one.
const RANGE: f32 = 42.0;
/// The bars fit themselves to the loudest sound of late, but silence and noise stay small.
const LEAST_LOUD: f32 = -45.0;
const FORGET_PER_SECOND: f32 = 3.0;
/// How much of the way up a bar goes in a second, and how fast it falls; as cava, quick up and soft down.
const RISE: f32 = 28.0;
const FALL: f32 = 7.0;
/// Lower than this a bar counts as down.
const DOWN: f32 = 0.004;

#[derive(Debug)]
pub struct Visualizer {
    /// From 0 to 1.
    heights: Vec<f32>,
    loudest: f32,
    updated: Instant,
}

/// How many bars fit in `width`.
fn count_in(width: f32) -> usize {
    ((width + GAP) / (BAR + GAP)).max(0.0) as usize
}

impl Visualizer {
    pub fn new(now: Instant) -> Self {
        Self {
            heights: Vec::new(),
            loudest: LEAST_LOUD,
            updated: now,
        }
    }

    /// Moves the bars towards `heard`, or down when nothing is.
    pub fn update(&mut self, heard: Option<&Spectrum>, width: f32, now: Instant) {
        let passed = (now - self.updated).min(Duration::from_millis(100)).as_secs_f32();
        self.updated = now;
        let count = count_in(width);
        self.heights.resize(count, 0.0);
        let loudness = heard.map_or_else(|| vec![SILENCE; count], |spectrum| spectrum.bars(count));
        let peak = loudness.iter().copied().fold(SILENCE, f32::max);
        self.loudest = (self.loudest - FORGET_PER_SECOND * passed).max(peak).max(LEAST_LOUD);
        for (height, loudness) in self.heights.iter_mut().zip(loudness) {
            let wanted = (1.0 + (loudness - self.loudest) / RANGE).clamp(0.0, 1.0);
            let speed = if wanted > *height { RISE } else { FALL };
            *height += (wanted - *height) * (1.0 - (-speed * passed).exp());
            if wanted == 0.0 && *height < DOWN {
                *height = 0.0;
            }
        }
    }

    /// Whether every bar is down, so nothing has to be drawn again.
    pub fn is_still(&self) -> bool {
        self.heights.iter().all(|height| *height == 0.0)
    }

    pub fn view(&self, height: f32) -> Bars<'_> {
        Bars {
            heights: &self.heights,
            height,
        }
    }
}

pub struct Bars<'a> {
    heights: &'a [f32],
    height: f32,
}

impl<Message> Widget<Message, Theme, Renderer> for Bars<'_> {
    fn size(&self) -> Size<Length> {
        Size::new(Fill, Length::Fixed(self.height))
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::atomic(limits, Fill, self.height)
    }

    fn draw(
        &self,
        _: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let color: Color = theme.palette().primary;
        let used = self.heights.len() as f32 * (BAR + GAP) - GAP;
        let left = bounds.x + ((bounds.width - used) / 2.0).max(0.0);
        for (index, height) in self.heights.iter().enumerate() {
            // Down is a dot, so the row is seen while it is quiet.
            let height = (height * bounds.height).max(2.0);
            let bar = Rectangle {
                x: left + index as f32 * (BAR + GAP),
                y: bounds.y + bounds.height - height,
                width: BAR,
                height,
            };
            let quad = renderer::Quad {
                bounds: bar,
                border: iced::border::rounded(1.5),
                ..renderer::Quad::default()
            };
            renderer.fill_quad(quad, color);
        }
    }
}

impl<'a, Message: 'a> From<Bars<'a>> for Element<'a, Message> {
    fn from(bars: Bars<'a>) -> Self {
        Element::new(bars)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: f32 = 400.0;

    fn sound(loudness: f32) -> Spectrum {
        Spectrum {
            hz_per_band: 21.5,
            bands: vec![loudness; 1024],
        }
    }

    /// After a second of `heard`, drawn 50 times.
    fn after_a_second(visualizer: &mut Visualizer, heard: Option<&Spectrum>) -> f32 {
        for _ in 0..50 {
            let now = visualizer.updated + Duration::from_millis(20);
            visualizer.update(heard, WIDTH, now);
        }
        visualizer.heights.iter().copied().fold(0.0, f32::max)
    }

    #[test]
    fn should_fill_the_width() {
        assert_eq!((count_in(0.0), count_in(5.0), count_in(13.0)), (0, 1, 2));
        assert_eq!(count_in(-9.0), 0);
    }

    #[test]
    fn should_fit_quiet_and_loud_music_but_not_silence() {
        for loudness in [-30.0, -50.0] {
            let mut visualizer = Visualizer::new(Instant::now());
            let height = after_a_second(&mut visualizer, Some(&sound(loudness)));
            assert!(height > 0.9, "{loudness}: {height}");
        }
        let mut visualizer = Visualizer::new(Instant::now());
        after_a_second(&mut visualizer, Some(&sound(SILENCE)));
        assert!(visualizer.is_still());
    }

    #[test]
    fn should_come_down_when_the_music_stops() {
        let mut visualizer = Visualizer::new(Instant::now());
        after_a_second(&mut visualizer, Some(&sound(-20.0)));
        assert!(!visualizer.is_still());
        after_a_second(&mut visualizer, None);
        assert!(visualizer.is_still());
    }
}
