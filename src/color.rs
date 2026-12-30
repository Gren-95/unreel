//! Turning a decoded picture's numbers into the screen's colours. video.wgsl does the same steps on the graphics chip,
//! with the numbers of `Conversion`; screenshots use the functions here.

/// The brightness of white paper in HDR video, which becomes the screen's white (ITU-R BT.2408).
pub const WHITE_NITS: f32 = 203.0;
/// How bright HDR video is taken to get when the file does not say.
pub const DEFAULT_PEAK_NITS: f32 = 1000.0;
const PQ_MAX_NITS: f32 = 10_000.0;
const HLG_NITS: f32 = 1000.0;

/// How brightness and the two colour numbers were made from red, green and blue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Matrix {
    Bt601,
    #[default]
    Bt709,
    Bt2020,
}

/// How the numbers stand for light.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Transfer {
    #[default]
    Sdr,
    Pq,
    Hlg,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorSpec {
    pub matrix: Matrix,
    pub is_full_range: bool,
    pub transfer: Transfer,
    /// Its red, green and blue are those of BT.2020, stronger than the screen's.
    pub is_wide: bool,
    pub peak_nits: f32,
}

impl Default for ColorSpec {
    fn default() -> Self {
        Self {
            matrix: Matrix::Bt709,
            is_full_range: false,
            transfer: Transfer::Sdr,
            is_wide: false,
            peak_nits: DEFAULT_PEAK_NITS,
        }
    }
}

/// What to do after the matrix; the numbers are those video.wgsl compares with.
pub const PLAIN: u32 = 0;
pub const FROM_PQ: u32 = 1;
pub const FROM_HLG: u32 = 2;
pub const FROM_WIDE: u32 = 3;

/// A `ColorSpec` as the numbers to calculate with. Rows of four, as the shader takes them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Conversion {
    /// Each of red, green, blue from (brightness, colour 1, colour 2, 1), all as parts of the largest number.
    pub matrix: [[f32; 4]; 3],
    /// From BT.2020's red, green and blue to the screen's.
    pub gamut: [[f32; 4]; 3],
    pub steps: u32,
    /// The brightest light of the video, and of the screen as a part of it, on the PQ scale.
    pub peak: f32,
    pub screen: f32,
}

const WIDE_TO_SCREEN: [[f32; 4]; 3] = [
    [1.660_491, -0.587_641, -0.072_85, 0.0],
    [-0.124_55, 1.132_9, -0.008_349, 0.0],
    [-0.018_151, -0.100_579, 1.118_73, 0.0],
];
const UNCHANGED: [[f32; 4]; 3] = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];

impl Conversion {
    /// `bits` per number: 8 or 10.
    pub fn new(spec: &ColorSpec, bits: u32) -> Self {
        let (red, blue): (f32, f32) = match spec.matrix {
            Matrix::Bt601 => (0.299, 0.114),
            Matrix::Bt709 => (0.2126, 0.0722),
            Matrix::Bt2020 => (0.2627, 0.0593),
        };
        let green = 1.0 - red - blue;
        let largest = ((1_u32 << bits) - 1) as f32;
        let step = (1_u32 << (bits - 8)) as f32;
        let (black, luma, chroma) = if spec.is_full_range {
            (0.0, 1.0, 1.0)
        } else {
            (
                16.0 * step / largest,
                largest / (219.0 * step),
                largest / (224.0 * step),
            )
        };
        let middle = 128.0 * step / largest;
        let row = |from_blue: f32, from_red: f32| {
            let (u, v) = (from_blue * chroma, from_red * chroma);
            [luma, u, v, -black * luma - middle * (u + v)]
        };
        let matrix = [
            row(0.0, 2.0 * (1.0 - red)),
            row(-2.0 * (1.0 - blue) * blue / green, -2.0 * (1.0 - red) * red / green),
            row(2.0 * (1.0 - blue), 0.0),
        ];
        let steps = match spec.transfer {
            Transfer::Pq => FROM_PQ,
            Transfer::Hlg => FROM_HLG,
            Transfer::Sdr if spec.is_wide => FROM_WIDE,
            Transfer::Sdr => PLAIN,
        };
        let peak_nits = match spec.transfer {
            Transfer::Hlg => HLG_NITS,
            _ => spec.peak_nits.clamp(WHITE_NITS, PQ_MAX_NITS),
        };
        let peak = pq_from_nits(peak_nits);
        Self {
            matrix,
            gamut: if spec.is_wide { WIDE_TO_SCREEN } else { UNCHANGED },
            steps,
            peak,
            screen: pq_from_nits(WHITE_NITS) / peak,
        }
    }
}

const PQ_M1: f32 = 0.159_301_76;
const PQ_M2: f32 = 78.843_75;
const PQ_C1: f32 = 0.835_937_5;
const PQ_C2: f32 = 18.851_563;
const PQ_C3: f32 = 18.6875;

/// Light as a number on the PQ scale (SMPTE ST 2084).
pub fn pq_from_nits(nits: f32) -> f32 {
    let light = (nits / PQ_MAX_NITS).max(0.0).powf(PQ_M1);
    ((PQ_C1 + PQ_C2 * light) / (1.0 + PQ_C3 * light)).powf(PQ_M2)
}

fn nits_from_pq(value: f32) -> f32 {
    let root = value.max(0.0).powf(1.0 / PQ_M2);
    let light = (root - PQ_C1).max(0.0) / (PQ_C2 - PQ_C3 * root);
    PQ_MAX_NITS * light.powf(1.0 / PQ_M1)
}

/// HLG's number as light of the scene, 0 to 1 (ITU-R BT.2100).
fn scene_from_hlg(value: f32) -> f32 {
    if value <= 0.5 {
        value * value / 3.0
    } else {
        (((value - 0.559_910_7) / 0.178_832_77).exp() + 0.284_668_92) / 12.0
    }
}

/// Bends the brightest light down to what the screen has and leaves the dark parts alone (ITU-R BT.2390).
fn fit_to_screen(nits: f32, conversion: &Conversion) -> f32 {
    let value = (pq_from_nits(nits) / conversion.peak).min(1.0);
    let knee = 1.5 * conversion.screen - 0.5;
    let bent = if value < knee || conversion.screen >= 1.0 {
        value
    } else {
        let t = (value - knee) / (1.0 - knee);
        let (t2, t3) = (t * t, t * t * t);
        (2.0 * t3 - 3.0 * t2 + 1.0) * knee
            + (t3 - 2.0 * t2 + t) * (1.0 - knee)
            + (3.0 * t2 - 2.0 * t3) * conversion.screen
    };
    nits_from_pq(bent * conversion.peak)
}

fn apply(rows: &[[f32; 4]; 3], color: [f32; 3]) -> [f32; 3] {
    rows.map(|row| row[0] * color[0] + row[1] * color[1] + row[2] * color[2] + row[3])
}

fn srgb_from_light(light: f32) -> f32 {
    if light <= 0.003_130_8 {
        light * 12.92
    } else {
        1.055 * light.powf(1.0 / 2.4) - 0.055
    }
}

/// The screen colour (sRGB, 0 to 1) of a dot, given as parts of the largest number.
pub fn to_rgb(yuv: [f32; 3], conversion: &Conversion) -> [f32; 3] {
    let color = apply(&conversion.matrix, yuv).map(|value| value.clamp(0.0, 1.0));
    let nits = match conversion.steps {
        FROM_PQ => color.map(nits_from_pq),
        FROM_HLG => {
            let scene = color.map(scene_from_hlg);
            let brightness = 0.2627 * scene[0] + 0.678 * scene[1] + 0.0593 * scene[2];
            scene.map(|value| HLG_NITS * brightness.powf(0.2) * value)
        }
        FROM_WIDE => {
            let light = apply(&conversion.gamut, color.map(|value| value.powf(2.4)));
            return light.map(|value| value.clamp(0.0, 1.0).powf(1.0 / 2.4));
        }
        _ => return color,
    };
    let brightest = nits[0].max(nits[1]).max(nits[2]);
    if brightest <= 0.0 {
        return [0.0; 3];
    }
    let scale = fit_to_screen(brightest, conversion) / brightest / WHITE_NITS;
    apply(&conversion.gamut, nits.map(|value| value * scale)).map(|light| srgb_from_light(light.clamp(0.0, 1.0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(matrix: Matrix) -> ColorSpec {
        ColorSpec {
            matrix,
            ..ColorSpec::default()
        }
    }

    fn assert_color(actual: [f32; 3], expected: [f32; 3]) {
        let is_near = actual.iter().zip(expected).all(|(a, b)| (a - b).abs() < 0.012);
        assert!(is_near, "{actual:?} is not {expected:?}");
    }

    /// 8-bit numbers through an 8-bit conversion.
    fn rgb8(yuv: [u8; 3], spec: &ColorSpec) -> [f32; 3] {
        to_rgb(yuv.map(|value| f32::from(value) / 255.0), &Conversion::new(spec, 8))
    }

    #[test]
    fn should_stretch_the_limited_range() {
        let spec = spec(Matrix::Bt709);
        assert_color(rgb8([16, 128, 128], &spec), [0.0; 3]);
        assert_color(rgb8([235, 128, 128], &spec), [1.0; 3]);
        let ten_bits = Conversion::new(&spec, 10);
        assert_color(
            to_rgb([940.0, 512.0, 512.0].map(|value| value / 1023.0), &ten_bits),
            [1.0; 3],
        );
        assert_color(
            to_rgb([64.0, 512.0, 512.0].map(|value| value / 1023.0), &ten_bits),
            [0.0; 3],
        );
    }

    #[test]
    fn should_leave_the_full_range() {
        let spec = ColorSpec {
            is_full_range: true,
            ..ColorSpec::default()
        };
        assert_color(rgb8([0, 128, 128], &spec), [0.0; 3]);
        assert_color(rgb8([255, 128, 128], &spec), [1.0; 3]);
    }

    #[test]
    fn should_give_the_same_red_from_both_matrices() {
        // Red written with each matrix, as ffmpeg does.
        assert_color(rgb8([63, 102, 240], &spec(Matrix::Bt709)), [1.0, 0.0, 0.0]);
        assert_color(rgb8([81, 90, 240], &spec(Matrix::Bt601)), [1.0, 0.0, 0.0]);
    }

    fn hdr(transfer: Transfer) -> ColorSpec {
        ColorSpec {
            matrix: Matrix::Bt2020,
            is_wide: true,
            transfer,
            is_full_range: true,
            peak_nits: 1000.0,
        }
    }

    fn grey(value: f32, spec: &ColorSpec) -> f32 {
        let color = to_rgb([value, 512.0 / 1023.0, 512.0 / 1023.0], &Conversion::new(spec, 10));
        assert!(
            (color[0] - color[1]).abs() < 0.01 && (color[1] - color[2]).abs() < 0.01,
            "{color:?} is not grey"
        );
        color[1]
    }

    #[test]
    fn should_bring_hdr_brightness_down_to_the_screen() {
        let spec = hdr(Transfer::Pq);
        let white = grey(pq_from_nits(203.0), &spec);
        assert!((0.75..1.0).contains(&white), "{white}");
        let brightest = grey(pq_from_nits(1000.0), &spec);
        assert!((0.98..=1.0).contains(&brightest), "{brightest}");
        assert!(grey(0.0, &spec) < 0.01);
    }

    #[test]
    fn should_never_get_darker_as_the_picture_gets_brighter() {
        for spec in [hdr(Transfer::Pq), hdr(Transfer::Hlg)] {
            let values: Vec<f32> = (0..=100).map(|step| grey(step as f32 / 100.0, &spec)).collect();
            assert!(values.is_sorted(), "{values:?}");
            assert!(values[100] > 0.98 && values[50] > 0.2, "{values:?}");
        }
    }

    #[test]
    fn should_keep_everything_on_the_screen() {
        for transfer in [Transfer::Sdr, Transfer::Pq, Transfer::Hlg] {
            let conversion = Conversion::new(&hdr(transfer), 10);
            for corner in [[1.0, 0.0, 1.0], [0.5, 1.0, 0.0], [1.0; 3], [0.0; 3]] {
                let color = to_rgb(corner, &conversion);
                assert!(color.iter().all(|value| (0.0..=1.0).contains(value)), "{color:?}");
            }
        }
    }
}
