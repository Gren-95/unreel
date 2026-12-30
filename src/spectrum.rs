//! How loud each pitch of the music is, at the time it is heard.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gstreamer as gst;
use gstreamer::prelude::*;

/// What GStreamer splits the sound into: 21 to 23 Hz each, fine enough for bass.
pub const BANDS: u32 = 1024;
pub const INTERVAL: Duration = Duration::from_millis(20);
/// Decibels; what is quieter counts as this.
pub const SILENCE: f32 = -90.0;
const LOWEST_HZ: f32 = 45.0;
const HIGHEST_HZ: f32 = 14_000.0;
/// Music has less in each higher octave; this much is added back, so the right side moves too.
const DECIBELS_PER_OCTAVE: f32 = 3.5;
/// Decibels above silence from which all of it is added.
const FULL_BOOST_ABOVE: f32 = 30.0;
/// Measurements that can wait to be heard: five seconds.
const MOST_WAITING: usize = 250;

#[derive(Debug, Clone, PartialEq)]
pub struct Spectrum {
    pub hz_per_band: f32,
    /// In decibels, from low to high.
    pub bands: Vec<f32>,
}

impl Spectrum {
    /// Reads GStreamer's message, and when in the pipeline's time the sound is heard.
    pub fn read(message: &gst::message::Element) -> Option<(Duration, Self)> {
        let structure = message.structure().filter(|structure| structure.name() == "spectrum")?;
        let time = structure.get::<gst::ClockTime>("running-time").ok()?;
        let magnitude = structure.get::<gst::List>("magnitude").ok()?;
        let bands: Vec<f32> = magnitude.iter().filter_map(|value| value.get().ok()).collect();
        let element = message.src()?.downcast_ref::<gst::Element>()?;
        let caps = element.static_pad("sink")?.current_caps()?;
        let rate = caps.structure(0)?.get::<i32>("rate").ok()?;
        let hz_per_band = rate as f32 / 2.0 / bands.len().max(1) as f32;
        Some((time.into(), Self { hz_per_band, bands }))
    }

    /// `count` loudnesses in decibels from bass to treble, each the same step in pitch.
    pub fn bars(&self, count: usize) -> Vec<f32> {
        let octaves = (HIGHEST_HZ / LOWEST_HZ).log2();
        let octave_of = |bar: f32| bar / count.max(1) as f32 * octaves;
        let band_at = |octave: f32| LOWEST_HZ * octave.exp2() / self.hz_per_band;
        (0..count)
            .map(|bar| {
                let (from, to) = (octave_of(bar as f32), octave_of(bar as f32 + 1.0));
                let loudness = self.loudest_between(band_at(from), band_at(to));
                // Silence has nothing to add back to.
                let share = ((loudness - SILENCE) / FULL_BOOST_ABOVE).clamp(0.0, 1.0);
                loudness + share * from * DECIBELS_PER_OCTAVE
            })
            .collect()
    }

    fn loudest_between(&self, from: f32, to: f32) -> f32 {
        let at = |index: usize| self.bands.get(index).copied().unwrap_or(SILENCE);
        if to - from < 1.0 {
            // Several bass bars share a band; going over smoothly avoids stairs.
            let (whole, part) = (from as usize, from.fract());
            return at(whole) * (1.0 - part) + at(whole + 1) * part;
        }
        (from as usize..to.ceil() as usize).map(at).fold(SILENCE, f32::max)
    }
}

/// The sound is measured before it is heard; it waits here until then.
#[derive(Debug, Clone, Default)]
pub struct Levels(Arc<Mutex<VecDeque<(Duration, Spectrum)>>>);

impl Levels {
    pub fn push(&self, time: Duration, spectrum: Spectrum) {
        let mut waiting = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        // The time starts over with a jump or another file.
        if waiting.back().is_some_and(|(last, _)| *last > time) {
            waiting.clear();
        }
        if waiting.len() >= MOST_WAITING {
            waiting.pop_front();
        }
        waiting.push_back((time, spectrum));
    }

    /// What is heard at `now`.
    pub fn at(&self, now: Duration) -> Option<Spectrum> {
        let mut waiting = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        while waiting.get(1).is_some_and(|(time, _)| *time <= now) {
            waiting.pop_front();
        }
        let (_, spectrum) = waiting.front().filter(|(time, _)| *time <= now)?;
        Some(spectrum.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32) -> Spectrum {
        let mut bands = vec![SILENCE; BANDS as usize];
        bands[(hz / 23.4) as usize] = -10.0;
        Spectrum {
            hz_per_band: 23.4,
            bands,
        }
    }

    fn highest(bars: &[f32]) -> usize {
        (0..bars.len()).max_by(|a, b| bars[*a].total_cmp(&bars[*b])).unwrap()
    }

    #[test]
    fn should_put_low_tones_left_and_high_ones_right() {
        let place = |hz| highest(&tone(hz).bars(60));
        assert!(place(60.0) < 6, "{}", place(60.0));
        assert!((25..=36).contains(&place(800.0)), "{}", place(800.0));
        assert!(place(12_000.0) > 54, "{}", place(12_000.0));
    }

    #[test]
    fn should_have_as_many_bars_as_asked() {
        for count in [0, 1, 7, 400] {
            assert_eq!(tone(440.0).bars(count).len(), count);
        }
        let nothing = Spectrum {
            hz_per_band: 21.5,
            bands: Vec::new(),
        };
        assert_eq!(nothing.bars(5).len(), 5);
    }

    #[test]
    fn should_show_a_sound_when_it_is_heard() {
        let ms = Duration::from_millis;
        let levels = Levels::default();
        levels.push(ms(100), tone(100.0));
        levels.push(ms(120), tone(1000.0));
        assert_eq!(levels.at(ms(90)), None);
        assert_eq!(levels.at(ms(110)), Some(tone(100.0)));
        assert_eq!(levels.at(ms(300)), Some(tone(1000.0)));
        levels.push(ms(0), tone(5000.0));
        assert_eq!(levels.at(ms(10)), Some(tone(5000.0)), "after a jump");
    }
}
