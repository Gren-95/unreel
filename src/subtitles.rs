//! The subtitles that show at a moment, as a picture to lay over the video.

use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

pub use crate::ass::Overlay;
use crate::ass::{Renderer, Track};
use crate::captions;

/// How a stream in the video file writes its subtitles.
#[derive(Debug, Clone, Copy)]
pub enum Format<'a> {
    /// Text with a few HTML-like tags.
    Plain,
    /// ASS or SSA, with the head of the script.
    Styled(&'a [u8]),
}

/// One subtitle as it comes with the video.
#[derive(Debug, Clone, Copy)]
pub struct Line<'a> {
    pub start: Duration,
    pub length: Duration,
    pub text: &'a [u8],
}

#[derive(Default)]
enum Shown {
    #[default]
    Nothing,
    Stream(String),
    File(Track),
}

#[derive(Default)]
struct Stage {
    /// Made when the first subtitle comes; `Err` when libass is missing.
    renderer: Option<Result<Renderer, String>>,
    shown: Shown,
    streams: HashMap<String, Track>,
    /// Plain lines already added: a jump back brings them again.
    known: HashSet<(String, Duration, Vec<u8>)>,
    delay: f64,
}

/// The subtitles of the open file. Decoder threads put lines in, the window asks for pictures.
#[derive(Clone, Default)]
pub struct Subtitles(Arc<Mutex<Stage>>);

impl std::fmt::Debug for Subtitles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Subtitles")
    }
}

impl Stage {
    fn renderer(&mut self) -> Result<&mut Renderer, String> {
        self.renderer
            .get_or_insert_with(|| Renderer::new().inspect_err(|error| eprintln!("dots-player: {error}")))
            .as_mut()
            .map_err(|error| error.clone())
    }
}

impl Subtitles {
    fn stage(&self) -> MutexGuard<'_, Stage> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Forgets the subtitles of the file before. The delay goes too: it was for that file.
    pub fn clear(&self) {
        *self.stage() = Stage::default();
    }

    pub fn show_nothing(&self) {
        self.stage().shown = Shown::Nothing;
    }

    /// Shows the lines of a stream in the video file; those that came before are kept.
    pub fn show_stream(&self, id: &str) {
        self.stage().shown = Shown::Stream(id.to_owned());
    }

    pub fn show_file(&self, path: &Path) -> Result<(), String> {
        let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
        let text = captions::decode(&bytes);
        let is_styled = path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("ass") || extension.eq_ignore_ascii_case("ssa"));
        let mut stage = self.stage();
        stage.shown = Shown::Nothing;
        let renderer = stage.renderer()?;
        let track = if is_styled {
            renderer.read(&text)
        } else {
            renderer.begin(captions::HEADER.as_bytes()).map(|mut track| {
                for (index, cue) in captions::cues(&text).iter().enumerate() {
                    track.add(&plain_line(index, &cue.text), cue.start, cue.end - cue.start);
                }
                track
            })
        };
        if let Some(track) = track {
            stage.shown = Shown::File(track);
        }
        Ok(())
    }

    /// Seconds the subtitles come later (or, negative, earlier).
    pub fn set_delay(&self, seconds: f64) {
        self.stage().delay = seconds;
    }

    /// A font that came inside the video file.
    pub fn add_font(&self, name: &str, font: &[u8]) {
        if let (Ok(name), Ok(renderer)) = (CString::new(name), self.stage().renderer()) {
            renderer.add_font(&name, font);
        }
    }

    /// Takes a line of a stream in the video file, whether that stream shows or not.
    pub fn feed(&self, stream: &str, format: Format, line: &Line) {
        let mut stage = self.stage();
        if !stage.streams.contains_key(stream) {
            let header = match format {
                Format::Plain => captions::HEADER.as_bytes(),
                Format::Styled(header) => header,
            };
            let Some(track) = stage.renderer().ok().and_then(|renderer| renderer.begin(header)) else {
                return;
            };
            stage.streams.insert(stream.to_owned(), track);
        }
        let text = match format {
            Format::Styled(_) => line.text.to_vec(),
            Format::Plain => {
                let is_new = stage.known.insert((stream.to_owned(), line.start, line.text.to_vec()));
                if !is_new {
                    return;
                }
                plain_line(stage.known.len(), &captions::decode(line.text))
            }
        };
        if let Some(track) = stage.streams.get_mut(stream) {
            track.add(&text, line.start, line.length);
        }
    }

    /// The subtitles at `time`, for a picture of `size`.
    pub fn overlay(&self, time: Duration, size: (u32, u32)) -> Option<Overlay> {
        let mut stage = self.stage();
        let time = Duration::try_from_secs_f64(time.as_secs_f64() - stage.delay).ok()?;
        let Stage {
            renderer: Some(Ok(renderer)),
            shown,
            streams,
            ..
        } = &mut *stage
        else {
            return None;
        };
        let track = match shown {
            Shown::Nothing => return None,
            Shown::Stream(id) => streams.get_mut(id)?,
            Shown::File(track) => track,
        };
        renderer.draw(track, time, size)
    }
}

/// A line as libass takes it: number, layer, style, name, three margins, effect, text.
fn plain_line(number: usize, text: &str) -> Vec<u8> {
    format!("{number},0,Default,,0,0,0,,{}", captions::to_ass(text)).into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const SIZE: (u32, u32) = (1280, 720);
    const SRT: &str = "1\n00:00:01,000 --> 00:00:02,000\nHELLO WORLD\n";

    fn at(subtitles: &Subtitles, millis: u64) -> Option<Overlay> {
        subtitles.overlay(Duration::from_millis(millis), SIZE)
    }

    fn file(name: &str, content: &[u8]) -> PathBuf {
        let path = std::env::temp_dir().join(format!("dots-player-{}-{name}", std::process::id()));
        std::fs::write(&path, content).unwrap();
        path
    }

    fn showing(name: &str, content: &[u8]) -> Subtitles {
        let subtitles = Subtitles::default();
        let path = file(name, content);
        subtitles.show_file(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        subtitles
    }

    #[test]
    fn should_draw_a_line_low_in_the_middle_while_it_lasts() {
        let subtitles = showing("draw.srt", SRT.as_bytes());
        assert_eq!(at(&subtitles, 900), None);
        let overlay = at(&subtitles, 1500).unwrap();
        assert_eq!(at(&subtitles, 2100), None);
        let middle = overlay.x + overlay.width as i32 / 2;
        assert!((630..650).contains(&middle), "{middle}");
        assert!(overlay.y > 560 && overlay.y + overlay.height as i32 <= 720);
        // The near-white of the text and the near-black of its outline (blue, green, red, opaque).
        let has = |pixel: [u8; 4]| overlay.pixels.as_chunks::<4>().0.contains(&pixel);
        assert!(has([0xf9, 0xfa, 0xfa, 0xff]) && has([0x09, 0x0a, 0x0c, 0xff]));
    }

    #[test]
    fn should_shift_by_the_delay() {
        let subtitles = showing("delay.srt", SRT.as_bytes());
        subtitles.set_delay(0.8);
        assert_eq!(at(&subtitles, 1500), None);
        assert!(at(&subtitles, 2500).is_some());
        subtitles.set_delay(-0.8);
        assert!(at(&subtitles, 500).is_some());
        assert_eq!(at(&subtitles, 1500), None);
    }

    #[test]
    fn should_show_nothing_when_off() {
        let subtitles = showing("off.srt", SRT.as_bytes());
        subtitles.show_nothing();
        assert_eq!(at(&subtitles, 1500), None);
    }

    #[test]
    fn should_keep_the_look_of_styled_files() {
        let script = "[Script Info]\nPlayResX: 1280\nPlayResY: 720\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, \
             PrimaryColour, OutlineColour, BorderStyle, Outline, Shadow, Alignment\n\
             Style: Top,Noto Sans,60,&H000000FF,&H00000000,1,0,0,8\n[Events]\n\
             Format: Layer, Start, End, Style, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Top,RED\n";
        let overlay = at(&showing("styled.ass", script.as_bytes()), 1500).unwrap();
        assert!(overlay.y < 100);
        assert!(overlay.pixels.as_chunks::<4>().0.contains(&[0, 0, 0xff, 0xff]));
    }

    #[test]
    fn should_draw_text_that_comes_with_the_video() {
        let subtitles = Subtitles::default();
        let line = Line {
            start: Duration::from_secs(1),
            length: Duration::from_secs(1),
            text: b"<b>HI</b>",
        };
        subtitles.show_stream("text/1");
        subtitles.feed("text/1", Format::Plain, &line);
        let once = at(&subtitles, 1500).unwrap();
        // The same line comes again after a jump back.
        subtitles.feed("text/1", Format::Plain, &line);
        assert_eq!(at(&subtitles, 1500).unwrap(), once);
        subtitles.show_stream("text/2");
        assert_eq!(at(&subtitles, 1500), None);
    }

    #[test]
    fn should_draw_styled_lines_that_come_with_the_video() {
        let header = "[Script Info]\nPlayResY: 720\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour\n\
             Style: Default,Noto Sans,60,&H0000FF00\n[Events]\n\
             Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
        let subtitles = Subtitles::default();
        subtitles.show_stream("ass");
        let line = Line {
            start: Duration::from_secs(1),
            length: Duration::from_secs(1),
            text: b"0,0,Default,,0,0,0,,GREEN",
        };
        subtitles.feed("ass", Format::Styled(header.as_bytes()), &line);
        let overlay = at(&subtitles, 1500).unwrap();
        assert!(overlay.pixels.as_chunks::<4>().0.contains(&[0, 0xff, 0, 0xff]));
    }

    #[test]
    fn should_survive_noise() {
        let noise: Vec<u8> = (0..5000_u32)
            .map(|n| (n.wrapping_mul(2_654_435_761) >> 11) as u8)
            .collect();
        for name in ["noise.srt", "noise.ass", "noise.vtt"] {
            assert_eq!(at(&showing(name, &noise), 1500), None);
        }
        assert_eq!(at(&showing("empty.srt", b""), 1500), None);
        assert!(Subtitles::default().show_file(Path::new("/nowhere/a.srt")).is_err());
    }
}
