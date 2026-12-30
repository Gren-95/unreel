//! One decoded picture, ready to be drawn or saved.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use gstreamer as gst;
use gstreamer_video as gst_video;
use gstreamer_video::prelude::*;

use crate::color::{self, ColorSpec, Conversion, Matrix, Transfer};
use crate::frames::Shot;

/// How to turn a picture to see it upright, as phones ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Rotation {
    #[default]
    None,
    Right,
    Half,
    Left,
}

impl Rotation {
    /// From GStreamer's `image-orientation` tag. Mirrored pictures are only turned.
    pub fn from_tag(tag: &str) -> Self {
        match tag.rsplit('-').next() {
            Some("90") => Rotation::Right,
            Some("180") => Rotation::Half,
            Some("270") => Rotation::Left,
            _ => Rotation::None,
        }
    }

    /// Where a place on the upright picture is in the picture as it was stored: for each of across and down, what to
    /// multiply across and down with, and what to add.
    pub fn rows(self) -> [[f32; 3]; 2] {
        match self {
            Rotation::None => [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            Rotation::Right => [[0.0, 1.0, 0.0], [-1.0, 0.0, 1.0]],
            Rotation::Half => [[-1.0, 0.0, 1.0], [0.0, -1.0, 1.0]],
            Rotation::Left => [[0.0, -1.0, 1.0], [1.0, 0.0, 0.0]],
        }
    }
}

pub struct Frame {
    id: u64,
    picture: gst_video::VideoFrame<gst_video::video_frame::Readable>,
    rotation: Rotation,
    conversion: Conversion,
    time: Duration,
}

impl std::fmt::Debug for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Frame({}x{} at {:?})", self.width(), self.height(), self.time)
    }
}

/// The matrix of a picture that does not say: high definition uses BT.709.
fn guess_matrix(height: u32) -> Matrix {
    if height >= 720 { Matrix::Bt709 } else { Matrix::Bt601 }
}

fn color_spec(info: &gst_video::VideoInfo, caps: &gst::CapsRef) -> ColorSpec {
    use gst_video::{VideoColorMatrix, VideoColorPrimaries, VideoColorRange, VideoTransferFunction};
    let colorimetry = info.colorimetry();
    ColorSpec {
        matrix: match colorimetry.matrix() {
            VideoColorMatrix::Bt709 => Matrix::Bt709,
            VideoColorMatrix::Bt2020 => Matrix::Bt2020,
            VideoColorMatrix::Bt601 | VideoColorMatrix::Fcc | VideoColorMatrix::Smpte240m => Matrix::Bt601,
            _ => guess_matrix(info.height()),
        },
        is_full_range: colorimetry.range() == VideoColorRange::Range0_255,
        transfer: match colorimetry.transfer() {
            VideoTransferFunction::Smpte2084 => Transfer::Pq,
            VideoTransferFunction::AribStdB67 => Transfer::Hlg,
            _ => Transfer::Sdr,
        },
        is_wide: colorimetry.primaries() == VideoColorPrimaries::Bt2020,
        peak_nits: peak_nits(caps).unwrap_or(color::DEFAULT_PEAK_NITS),
    }
}

/// The brightest light in the video, or of the screen it was made on.
fn peak_nits(caps: &gst::CapsRef) -> Option<f32> {
    let content = gst_video::VideoContentLightLevel::from_caps(caps)
        .ok()
        .map(|light| f32::from(light.max_content_light_level()));
    // In ten-thousandths of a nit.
    let screen = gst_video::VideoMasteringDisplayInfo::from_caps(caps)
        .ok()
        .map(|info| info.max_display_mastering_luminance() as f32 / 10_000.0);
    [content, screen].into_iter().flatten().find(|nits| *nits >= 1.0)
}

impl Frame {
    pub fn new(shot: Shot) -> Option<Self> {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        let caps = shot.sample.caps()?;
        let info = gst_video::VideoInfo::from_caps(caps).ok()?;
        let buffer = shot.sample.buffer_owned()?;
        let segment = shot.sample.segment()?.downcast_ref::<gst::ClockTime>()?;
        let time = segment.to_stream_time(buffer.pts()?).map(Duration::from);
        let conversion = Conversion::new(&color_spec(&info, caps), info.comp_depth(0));
        Some(Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            picture: gst_video::VideoFrame::from_buffer_readable(buffer, &info).ok()?,
            rotation: shot.rotation,
            conversion,
            time: time.unwrap_or_default(),
        })
    }

    /// Different for every frame.
    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn time(&self) -> Duration {
        self.time
    }

    pub fn width(&self) -> u32 {
        self.picture.width()
    }

    pub fn height(&self) -> u32 {
        self.picture.height()
    }

    /// 8 or 10. Ten bits are stored in two bytes, at the top.
    pub fn bits(&self) -> u32 {
        self.picture.info().comp_depth(0)
    }

    pub fn rotation(&self) -> Rotation {
        self.rotation
    }

    pub fn conversion(&self) -> &Conversion {
        &self.conversion
    }

    /// Brightness (0) or colour (1) of the picture, and the bytes from one row to the next.
    pub fn plane(&self, plane: u32) -> (&[u8], u32) {
        let stride = u32::try_from(self.picture.plane_stride()[plane as usize]).unwrap_or_default();
        (self.picture.plane_data(plane).unwrap_or_default(), stride)
    }

    /// Width and height as seen: upright, with square dots.
    pub fn display_size(&self) -> (u32, u32) {
        let par = self.picture.info().par();
        let wide = f64::from(self.width()) * f64::from(par.numer().max(1)) / f64::from(par.denom().max(1));
        let (width, height) = (wide.round() as u32, self.height());
        match self.rotation {
            Rotation::None | Rotation::Half => (width, height),
            Rotation::Right | Rotation::Left => (height, width),
        }
    }

    /// One number of a plane as a part of the largest; `channel` is 0, or 1 for the second of the colour plane.
    fn number(&self, plane: u32, x: u32, y: u32, channel: usize) -> f32 {
        let (data, stride) = self.plane(plane);
        let index = x as usize * (plane as usize + 1) + channel;
        let row = y as usize * stride as usize;
        if self.bits() == 8 {
            data.get(row + index).map_or(0.0, |value| f32::from(*value) / 255.0)
        } else {
            let at = row + index * 2;
            let value = data
                .get(at..at + 2)
                .map_or(0, |bytes| u16::from_le_bytes([bytes[0], bytes[1]]));
            f32::from(value >> 6) / 1023.0
        }
    }

    /// The screen colour at a place on the upright picture, both 0 to 1.
    pub fn color_at(&self, across: f32, down: f32) -> [f32; 3] {
        let [x, y] = self.rotation.rows().map(|row| row[0] * across + row[1] * down + row[2]);
        let dot = |size: u32, place: f32| ((place * size as f32) as u32).min(size.saturating_sub(1));
        let (column, line) = (dot(self.width(), x), dot(self.height(), y));
        let yuv = [
            self.number(0, column, line, 0),
            self.number(1, column / 2, line / 2, 0),
            self.number(1, column / 2, line / 2, 1),
        ];
        color::to_rgb(yuv, &self.conversion)
    }
}

/// Frames for the tests of other modules too.
#[cfg(test)]
pub mod testing {
    use super::*;
    use crate::frames::FrameSource;

    /// The first frame that comes out of the sink for a source.
    pub fn frame(source: &str) -> Frame {
        gst::init().unwrap();
        let frames = FrameSource::default();
        let sink = frames.sink(|| {}).unwrap();
        let pipeline = gst::Pipeline::new();
        let source = gst::parse::bin_from_description(&format!("{source} ! identity"), true).unwrap();
        pipeline.add_many([source.upcast_ref(), &sink]).unwrap();
        source.link(&sink).unwrap();
        pipeline.set_state(gst::State::Paused).unwrap();
        pipeline.state(gst::ClockTime::from_seconds(5)).0.unwrap();
        let shot = frames.take().unwrap();
        pipeline.set_state(gst::State::Null).unwrap();
        Frame::new(shot).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::testing::frame;
    use super::*;

    fn assert_color(frame: &Frame, x: f32, y: f32, expected: [f32; 3]) {
        let actual = frame.color_at(x, y);
        let is_near = actual.iter().zip(expected).all(|(a, b)| (a - b).abs() < 0.03);
        assert!(is_near, "{actual:?} at {x},{y} is not {expected:?}");
    }

    #[test]
    fn should_read_the_right_dots_of_an_odd_width() {
        // 162 wide: the rows are padded.
        let frame = frame("videotestsrc pattern=red ! video/x-raw,format=I420,width=162,height=90");
        assert_eq!((frame.width(), frame.height(), frame.bits()), (162, 90, 8));
        for (x, y) in [(0.01, 0.01), (0.5, 0.5), (0.99, 0.99)] {
            assert_color(&frame, x, y, [1.0, 0.0, 0.0]);
        }
    }

    #[test]
    fn should_keep_ten_bits() {
        let frame =
            frame("videotestsrc pattern=blue ! video/x-raw,format=I420_10LE,width=160,height=90,colorimetry=bt709");
        assert_eq!(frame.bits(), 10);
        assert_color(&frame, 0.5, 0.5, [0.0, 0.0, 1.0]);
    }

    /// Red on the left half, black on the right.
    const HALVES: &str = "videotestsrc pattern=red ! video/x-raw,format=I420,width=80,height=80 ! \
                          videobox right=-80 ! video/x-raw,width=160 ! taginject tags=image-orientation=";

    #[test]
    fn should_turn_a_picture_upright() {
        let red = [1.0, 0.0, 0.0];
        let black = [0.0; 3];
        // Turned right, the left side is the top.
        let right = frame(&format!("{HALVES}rotate-90"));
        assert_eq!((right.rotation(), right.display_size()), (Rotation::Right, (80, 160)));
        assert_color(&right, 0.5, 0.1, red);
        assert_color(&right, 0.5, 0.9, black);
        let left = frame(&format!("{HALVES}rotate-270"));
        assert_eq!(left.display_size(), (80, 160));
        assert_color(&left, 0.5, 0.1, black);
        assert_color(&left, 0.5, 0.9, red);
        let half = frame(&format!("{HALVES}rotate-180"));
        assert_eq!(half.display_size(), (160, 80));
        assert_color(&half, 0.1, 0.5, black);
        assert_color(&half, 0.9, 0.5, red);
    }

    #[test]
    fn should_widen_dots_that_are_not_square() {
        let frame = frame("videotestsrc ! video/x-raw,width=720,height=576,pixel-aspect-ratio=16/11");
        assert_eq!(frame.display_size(), (1047, 576));
    }

    #[test]
    fn should_guess_the_colours_of_an_untagged_picture_by_its_size() {
        assert_eq!(guess_matrix(576), Matrix::Bt601);
        assert_eq!(guess_matrix(720), Matrix::Bt709);
    }
}
