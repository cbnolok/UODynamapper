//! Colour conversions of the creature light: 8-bit sRGB codes to linear light and back, and how bright a colour looks.

use std::sync::LazyLock;

pub(super) const RGB_CHANNELS: usize = 3;
pub(super) const ALPHA_CHANNEL: usize = 3;
const CODE_COUNT: usize = 256;
pub(super) const MAX_CODE: f32 = 255.0;

/// Added to linear light before its logarithm is taken, so that black has one.
pub(super) const LOG_FLOOR: f32 = 0.004;

// The sRGB curve: linear near black, a power above.
const SRGB_LINEAR_END_CODE: f64 = 0.04045;
const SRGB_LINEAR_END_LIGHT: f32 = 0.003_130_8;
const SRGB_LINEAR_SLOPE: f32 = 12.92;
const SRGB_OFFSET: f32 = 0.055;
const SRGB_GAMMA: f32 = 2.4;

/// Share of each channel in the luminance (Rec. 709).
const LUMINANCE_SHARES: Rgb = [0.2126, 0.7152, 0.0722];

/// Linear RGB to the cone responses of OKLab.
const OKLAB_CONES: [Rgb; RGB_CHANNELS] = [
    [0.412_221_47, 0.536_332_54, 0.051_445_993],
    [0.211_903_5, 0.680_699_5, 0.107_396_96],
    [0.088_302_46, 0.281_718_84, 0.629_978_7],
];
/// The cube roots of the cone responses to OKLab lightness.
const OKLAB_LIGHTNESS: Rgb = [0.210_454_26, 0.793_617_8, -0.004_072_047];

/// Red, green and blue as linear light, or as its logarithms.
pub(super) type Rgb = [f32; RGB_CHANNELS];
/// A texel as the frames store it: straight alpha RGBA8888.
pub(super) type Texel = [u8; RGB_CHANNELS + 1];

/// The linear light of every 8-bit code, and its logarithm.
pub(super) struct CodeLight {
    light: [f32; CODE_COUNT],
    ln: [f32; CODE_COUNT],
}

impl CodeLight {
    pub(super) fn get() -> &'static Self {
        static TABLES: LazyLock<CodeLight> = LazyLock::new(|| {
            let light = std::array::from_fn(decode);
            CodeLight { light, ln: light.map(ln_light) }
        });
        &TABLES
    }

    pub(super) fn light(&self, texel: &Texel) -> Rgb {
        std::array::from_fn(|channel| self.light[usize::from(texel[channel])])
    }

    pub(super) fn ln(&self, texel: &Texel) -> Rgb {
        std::array::from_fn(|channel| self.ln[usize::from(texel[channel])])
    }

    pub(super) fn ln_of_code(&self, code: u8) -> f32 {
        self.ln[usize::from(code)]
    }
}

fn decode(code: usize) -> f32 {
    let code = code as f64 / f64::from(MAX_CODE);
    let light = if code <= SRGB_LINEAR_END_CODE {
        code / f64::from(SRGB_LINEAR_SLOPE)
    } else {
        ((code + f64::from(SRGB_OFFSET)) / (1.0 + f64::from(SRGB_OFFSET))).powf(f64::from(SRGB_GAMMA))
    };
    light as f32
}

/// The 8-bit code of linear light; light outside 0 to 1 takes the nearest end.
pub(super) fn encode(light: f32) -> u8 {
    let light = light.clamp(0.0, 1.0);
    let code = if light <= SRGB_LINEAR_END_LIGHT {
        light * SRGB_LINEAR_SLOPE
    } else {
        (1.0 + SRGB_OFFSET) * light.powf(1.0 / SRGB_GAMMA) - SRGB_OFFSET
    };
    (code * MAX_CODE).round() as u8
}

pub(super) fn ln_light(light: f32) -> f32 {
    (light + LOG_FLOOR).ln()
}

/// The inverse of [`ln_light`].
pub(super) fn light_of_ln(ln: f32) -> f32 {
    (ln.exp() - LOG_FLOOR).max(0.0)
}

pub(super) fn mean(colour: &Rgb) -> f32 {
    (colour[0] + colour[1] + colour[2]) / RGB_CHANNELS as f32
}

pub(super) fn luminance(light: &Rgb) -> f32 {
    weighted_sum(light, &LUMINANCE_SHARES)
}

/// OKLab lightness of linear light: 0 for black, 1 for white, in steps that look equal.
pub(super) fn lightness(light: &Rgb) -> f32 {
    let cones = OKLAB_CONES.map(|shares| weighted_sum(light, &shares).max(0.0).cbrt());
    weighted_sum(&cones, &OKLAB_LIGHTNESS)
}

fn weighted_sum(values: &Rgb, weights: &Rgb) -> f32 {
    values[0] * weights[0] + values[1] * weights[1] + values[2] * weights[2]
}
