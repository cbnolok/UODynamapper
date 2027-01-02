//! Evens the light painted into a body's frames, and darkens bright bodies.
//!
//! The frames are renders of a body lit from above and a little from the left. What the same skin looks like elsewhere
//! on the body tells the light apart from the markings: the skin is split into patches of one colour
//! ([`Surface::patch`]), and a table of the body ([`UsualBrightness`]) says how bright a patch of its colour usually
//! is. Every texel is then scaled to that brightness: the light above it goes, a part of the shade below it stays. The
//! scale is read from blurred light, so scales, fur and other fine patterns keep their contrast.

use super::colour::{lightness, ln_light, luminance, Rgb, ALPHA_CHANNEL, MAX_CODE, RGB_CHANNELS};
use super::grid::{blur, blur_rows, smooth, Ties};
use super::{premultiplied, CreatureFrame, SOLID_ALPHA};

/// Blur, in texels, of the light a texel's brightness and colour are read from.
const SURFACE_BLUR: f32 = 1.2;

// The light of the renders.
/// How much brighter a surface facing the light's side is, as a logarithm.
const LIGHT_FROM_LEFT: f32 = 0.25;
/// The same for one facing up.
const LIGHT_FROM_ABOVE: f32 = 0.45;
/// Blurs of the silhouette, as parts of the body's height, that stand for its roundness: limbs and trunk.
const ROUNDNESS_BLURS: [f32; 2] = [0.05, 0.12];
/// Slope of the blurred silhouette's edge to that of a round body, times the blur.
const ROUNDNESS_SCALE: f32 = 1.25;
/// Texels around the silhouette, so that its border has a slope.
const SILHOUETTE_MARGIN: usize = 1;

// The patches.
/// How far a patch levels its brightness, as a part of the body's height.
const PATCH_REACH: f32 = 0.15;
/// Steps of the solver per texel of the body's height: enough to cross the reach.
const PATCH_STEPS_PER_TEXEL: f32 = 0.5;
/// Step of brightness, as a logarithm, that cuts the tie between two texels to a third.
const PATCH_BRIGHTNESS_EDGE: f32 = 0.16;
/// The same for a step of the colour shares.
const PATCH_COLOUR_EDGE: f32 = 0.035;
/// What is left of a tie across the strongest edge.
const PATCH_TIE_FLOOR: f32 = 0.0005;
/// Added to the sum of the channels before a colour's shares are taken: near black they mean nothing.
const SHARE_FLOOR: f32 = 0.02;

// The table of usual brightness: by the shares of red and green, and by the brightness of the patch.
const SHARE_BINS: usize = 51;
const SHARE_STEP: f32 = 0.02;
const BRIGHTNESS_BINS: usize = 80;
const BRIGHTNESS_STEP: f32 = 0.1;
const LOWEST_BRIGHTNESS: f32 = -6.0;
/// Shares this near count as the same paint.
const SAME_PAINT_SHARE: f32 = 0.03;
/// Patches of one paint whose brightness is this near, as a logarithm, differ by the light and not by a marking.
const SAME_PAINT_BRIGHTNESS: f32 = 0.45;
/// Weight of a patch's own brightness in an empty bin, per texel of the table.
const EMPTY_BIN_WEIGHT: f32 = 1e-6;

// The evening.
/// Times the table is asked what the usual brightness of the last answer is: it then settles on the paint's own.
const LOOK_UPS: usize = 3;
/// The part of the way to the usual brightness that a patch goes.
const EVENING_STRENGTH: f32 = 0.9;
/// The farthest it goes, as a logarithm.
const MAX_EVENING: f32 = 0.8;
/// Paint without a colour counts as white from the first of these usual brightnesses on, and fully from the second:
/// 0.35 and 0.6 of the light of white.
const WHITE_PAINT: [f32; 2] = [-1.05, -0.51];
/// Between these distances of the largest from the smallest colour share a paint stops being white.
const WHITE_SPREAD: [f32; 2] = [0.15, 0.25];
/// The brightness of white paint: 0.9 of white. Its patches are light grey on the mean, for most are in some shade.
const WHITE_BRIGHTNESS: f32 = -0.105;
/// What is left of the shade within a patch: full shade hides the pattern once the patch is even.
const SHADE_LEFT: f32 = 0.4;
/// Brightest channel from which on evened light bends towards white instead of being cut off.
const KNEE: f32 = 0.75;

// The darkening.
/// Exponent on the OKLab lightness of the brightest bodies.
const DARKENING: f32 = 0.28;
/// Bodies up to this mean lightness keep theirs.
const DARKENING_FROM: f32 = 0.35;
/// Bodies from this mean lightness on are darkened fully.
const DARKENING_FULL: f32 = 0.50;
/// Lightness is the cube root of light, so a factor on it counts three times on light.
const LIGHTNESS_ROOT: f32 = 3.0;
/// Alpha of the texels the mean lightness is taken from, and how many texels inside the outline they lie: the edge is
/// mixed with the background.
const INSIDE_ALPHA: u8 = 250;
const INSIDE_DEPTH: usize = 2;
/// Keeps the power of a black texel finite.
const MIN_LIGHTNESS: f32 = 1e-4;

/// Keeps divisions by a vanishing coverage finite.
const TINY: f32 = 1e-9;

/// A frame taken apart for the evening. Brightness is a logarithm throughout.
pub(super) struct Surface {
    /// The light on a round body of this outline, less its mean.
    round_light: Vec<f32>,
    /// The brightness without that light.
    brightness: Vec<f32>,
    /// The shares of red and green in the colour.
    shares: Vec<[f32; 2]>,
    /// The brightness of the patch of skin around each texel.
    patch: Vec<f32>,
}

impl Surface {
    /// Takes the repaired light of a frame apart, of a body of this height in texels.
    pub(super) fn new(frame: &CreatureFrame, light: &[Rgb], height: f32) -> Self {
        let texels = frame.texels();
        let covered = |i: usize| texels[i][ALPHA_CHANNEL] > 0;
        let blurred: Vec<Rgb> = blur(&premultiplied(frame, light), frame.width, SURFACE_BLUR)
            .iter()
            .map(|&[red, green, blue, alpha]| [red, green, blue].map(|value| value / alpha.max(TINY)))
            .collect();
        let round_light = round_light(frame, height);
        let brightness: Vec<f32> = (0..texels.len())
            .map(|i| if covered(i) { ln_light(luminance(&blurred[i])) - round_light[i] } else { 0.0 })
            .collect();
        let all_shares: Vec<Rgb> = blurred
            .iter()
            .map(|light| {
                let sum = light[0] + light[1] + light[2] + SHARE_FLOOR;
                light.map(|value| value / sum)
            })
            .collect();

        let tie = |i: usize, other: usize| {
            if !covered(i) || !covered(other) {
                return 0.0;
            }
            let colour_step: f32 =
                (0..RGB_CHANNELS).map(|channel| (all_shares[i][channel] - all_shares[other][channel]).powi(2)).sum();
            let brightness_step = (brightness[i] - brightness[other]) / PATCH_BRIGHTNESS_EDGE;
            let edge = brightness_step.powi(2) + colour_step / PATCH_COLOUR_EDGE.powi(2);
            PATCH_TIE_FLOOR + (1.0 - PATCH_TIE_FLOOR) * (-edge).exp()
        };
        let width = frame.width;
        let ties = Ties {
            right: (0..texels.len()).map(|i| if (i + 1) % width != 0 { tie(i, i + 1) } else { 0.0 }).collect(),
            down: (0..texels.len()).map(|i| if i + width < texels.len() { tie(i, i + width) } else { 0.0 }).collect(),
        };
        let hold_scale = 1.0 / (MAX_CODE * (PATCH_REACH * height).powi(2));
        let hold: Vec<f32> = texels.iter().map(|texel| f32::from(texel[ALPHA_CHANNEL]) * hold_scale).collect();
        let patch = smooth(&brightness, &hold, &ties, width, (PATCH_STEPS_PER_TEXEL * height) as usize);
        let shares = all_shares.iter().map(|&[red, green, _]| [red, green]).collect();
        Self { round_light, brightness, shares, patch }
    }

    /// What the solid texels of the frame add to the table.
    pub(super) fn samples(&self, frame: &CreatureFrame) -> Vec<PatchSample> {
        (0..self.patch.len())
            .filter(|&i| frame.texels()[i][ALPHA_CHANNEL] >= SOLID_ALPHA)
            .map(|i| {
                let [red, green] = self.shares[i].map(|share| nearest_bin(share / SHARE_STEP, SHARE_BINS));
                let position = (self.patch[i] - LOWEST_BRIGHTNESS) / BRIGHTNESS_STEP;
                let bin = paint_bins(red, green) + nearest_bin(position, BRIGHTNESS_BINS);
                PatchSample { bin: bin as u32, brightness: self.patch[i] }
            })
            .collect()
    }
}

fn nearest_bin(position: f32, count: usize) -> usize {
    (position.round().max(0.0) as usize).min(count - 1)
}

/// The first brightness bin of a paint, given by the bins of its red and green shares.
fn paint_bins(red: usize, green: usize) -> usize {
    (red * SHARE_BINS + green) * BRIGHTNESS_BINS
}

/// The light from the left and from above on a body as round as its blurred silhouette, as a logarithm less its mean.
fn round_light(frame: &CreatureFrame, height: f32) -> Vec<f32> {
    let texels = frame.texels();
    let width = frame.width + 2 * SILHOUETTE_MARGIN;
    let with_margin = |i: usize| (i / frame.width + SILHOUETTE_MARGIN) * width + i % frame.width + SILHOUETTE_MARGIN;
    let mut silhouette = vec![[0f32]; width * (frame.height + 2 * SILHOUETTE_MARGIN)];
    for (i, texel) in texels.iter().enumerate() {
        if texel[ALPHA_CHANNEL] >= SOLID_ALPHA {
            silhouette[with_margin(i)] = [1.0];
        }
    }
    // How far the surface leans to the left and up.
    let mut lean = vec![[0f32; 2]; texels.len()];
    for part in ROUNDNESS_BLURS {
        let sigma = part * height;
        let blurred = blur(&silhouette, width, sigma);
        let scale = sigma * ROUNDNESS_SCALE / 2.0;
        for (i, [left, up]) in lean.iter_mut().enumerate() {
            let at = with_margin(i);
            *left += (blurred[at + 1][0] - blurred[at - 1][0]) * scale;
            *up += (blurred[at + width][0] - blurred[at - width][0]) * scale;
        }
    }
    let mut light: Vec<f32> = lean
        .iter()
        .map(|[left, up]| {
            let length = (left * left + up * up).sqrt().max(1.0);
            (LIGHT_FROM_LEFT * left + LIGHT_FROM_ABOVE * up) / length
        })
        .collect();
    let (mut sum, mut count) = (0f64, 0u32);
    for (light, texel) in light.iter().zip(texels) {
        if texel[ALPHA_CHANNEL] >= SOLID_ALPHA {
            sum += f64::from(*light);
            count += 1;
        }
    }
    let mean = (sum / f64::from(count.max(1))) as f32;
    light.iter_mut().for_each(|light| *light -= mean);
    light
}

/// One solid texel for the table: the bin of its paint and brightness, and the brightness of its patch.
pub(super) struct PatchSample {
    bin: u32,
    brightness: f32,
}

/// The samples of a body's frames, added up by bin: their number and the sum of their brightness.
pub(super) struct BrightnessSums {
    bins: Vec<[f64; 2]>,
}

impl BrightnessSums {
    pub(super) fn new() -> Self {
        Self { bins: vec![[0.0; 2]; SHARE_BINS * SHARE_BINS * BRIGHTNESS_BINS] }
    }

    /// Adds the samples of a frame that counts this much.
    pub(super) fn add(&mut self, samples: &[PatchSample], weight: f64) {
        for sample in samples {
            let [count, sum] = &mut self.bins[sample.bin as usize];
            *count += weight;
            *sum += weight * f64::from(sample.brightness);
        }
    }
}

/// How bright the patches of each paint usually are, by paint and by the brightness of a patch: the mean over the
/// patches of nearly that paint and brightness.
pub(super) struct UsualBrightness {
    bins: Vec<f32>,
}

/// Values of a paint in the table: the count and the sum of each brightness bin.
const PAINT_VALUES: usize = 2 * BRIGHTNESS_BINS;

impl UsualBrightness {
    pub(super) fn from_sums(sums: &BrightnessSums) -> Self {
        let samples: f64 = sums.bins.iter().map(|[count, _]| count).sum();
        let bins: Vec<[f32; 2]> = sums.bins.iter().map(|&[count, sum]| [count as f32, sum as f32]).collect();
        // Blurred over the two shares, each paint with all its bins as one texel, and then over the brightness.
        let paints = blur(bins.as_flattened().as_chunks::<PAINT_VALUES>().0, SHARE_BINS, SAME_PAINT_SHARE / SHARE_STEP);
        let bins = blur_rows(
            paints.as_flattened().as_chunks::<2>().0,
            BRIGHTNESS_BINS,
            SAME_PAINT_BRIGHTNESS / BRIGHTNESS_STEP,
        );
        let own_weight = EMPTY_BIN_WEIGHT * samples.max(1.0) as f32;
        let mean = |(bin, [count, sum]): (usize, &[f32; 2])| {
            let own = LOWEST_BRIGHTNESS + BRIGHTNESS_STEP * (bin % BRIGHTNESS_BINS) as f32;
            (sum + own_weight * own) / (count + own_weight)
        };
        Self { bins: bins.iter().enumerate().map(mean).collect() }
    }

    /// The usual brightness of a patch with these shares of red and green and this brightness.
    fn of_patch(&self, shares: &[f32; 2], patch: f32) -> f32 {
        let [(red, to_red), (green, to_green)] = shares.map(|share| between_bins(share / SHARE_STEP, SHARE_BINS));
        let paints = [
            (paint_bins(red, green), (1.0 - to_red) * (1.0 - to_green)),
            (paint_bins(red, green + 1), (1.0 - to_red) * to_green),
            (paint_bins(red + 1, green), to_red * (1.0 - to_green)),
            (paint_bins(red + 1, green + 1), to_red * to_green),
        ];
        let mut usual = patch;
        for _ in 0..LOOK_UPS {
            let (bin, to_next) = between_bins((usual - LOWEST_BRIGHTNESS) / BRIGHTNESS_STEP, BRIGHTNESS_BINS);
            usual = paints
                .iter()
                .map(|&(first, weight)| {
                    let (low, high) = (self.bins[first + bin], self.bins[first + bin + 1]);
                    weight * (low + to_next * (high - low))
                })
                .sum();
        }
        usual
    }
}

/// The usual brightness of a paint with these shares of red and green, moved towards white if the paint is white.
fn white_kept(&[red, green]: &[f32; 2], usual: f32) -> f32 {
    let blue = 1.0 - red - green;
    let spread = red.max(green).max(blue) - red.min(green).min(blue);
    let within = |value: f32, [from, to]: [f32; 2]| ((value - from) / (to - from)).clamp(0.0, 1.0);
    let white = within(usual, WHITE_PAINT) * (1.0 - within(spread, WHITE_SPREAD));
    usual + white * (WHITE_BRIGHTNESS - usual).max(0.0)
}

/// The bin before a position in a table, and how far the position is from it to the next.
fn between_bins(position: f32, count: usize) -> (usize, f32) {
    let position = position.clamp(0.0, (count - 1) as f32);
    let bin = (position as usize).min(count - 2);
    (bin, position - bin as f32)
}

/// What the evening of a body's frames goes by.
pub(super) struct Evening {
    /// Height of the body, in texels.
    pub height: f32,
    pub usual: UsualBrightness,
}

impl Evening {
    /// The evened light of a frame, every channel within 0 to 1. One factor for all three channels keeps a texel's
    /// colour. Transparent texels are black.
    pub(super) fn evened(&self, frame: &CreatureFrame, light: &[Rgb]) -> Vec<Rgb> {
        let surface = Surface::new(frame, light, self.height);
        light
            .iter()
            .zip(frame.texels())
            .enumerate()
            .map(|(i, (light, texel))| {
                if texel[ALPHA_CHANNEL] == 0 {
                    return [0.0; RGB_CHANNELS];
                }
                let patch = surface.patch[i];
                let usual = self.usual.of_patch(&surface.shares[i], patch);
                let way = white_kept(&surface.shares[i], usual) - patch;
                let goal = patch + EVENING_STRENGTH * way.clamp(-MAX_EVENING, MAX_EVENING);
                let above = surface.brightness[i] - goal;
                let taken = if above < 0.0 { (1.0 - SHADE_LEFT) * above } else { above };
                let factor = (-taken - surface.round_light[i]).exp();
                below_white(light.map(|value| value * factor))
            })
            .collect()
    }
}

/// Bends light whose brightest channel is above the [`KNEE`] so that it nears white and never reaches it.
fn below_white(light: Rgb) -> Rgb {
    let brightest = light[0].max(light[1]).max(light[2]);
    if brightest <= KNEE {
        return light;
    }
    let bent = KNEE + (1.0 - KNEE) * (1.0 - (-(brightest - KNEE) / (1.0 - KNEE)).exp());
    light.map(|value| value * bent / brightest)
}

/// The sum of the OKLab lightness of the texels well inside a frame, and their number.
pub(super) fn lightness_inside(frame: &CreatureFrame, light: &[Rgb]) -> (f64, u32) {
    inside(frame)
        .iter()
        .zip(light)
        .filter(|(inside, _)| **inside)
        .fold((0.0, 0), |(sum, count), (_, light)| (sum + f64::from(lightness(light)), count + 1))
}

/// The texels at least [`INSIDE_DEPTH`] steps across or down away from the edge.
fn inside(frame: &CreatureFrame) -> Vec<bool> {
    let (width, height) = (frame.width, frame.height);
    let mut inside: Vec<bool> = frame.texels().iter().map(|texel| texel[ALPHA_CHANNEL] >= INSIDE_ALPHA).collect();
    for _ in 0..INSIDE_DEPTH {
        let before = inside.clone();
        for (i, inside) in inside.iter_mut().enumerate() {
            let (x, y) = (i % width, i / width);
            let on_border = x == 0 || y == 0 || x + 1 == width || y + 1 == height;
            *inside = before[i]
                && !on_border
                && before[i - 1]
                && before[i + 1]
                && before[i - width]
                && before[i + width];
        }
    }
    inside
}

/// The exponent that darkens a body of this mean lightness: 0 for a dark body, which stays as it is.
pub(super) fn darkening_of(mean_lightness: f32) -> f32 {
    DARKENING * ((mean_lightness - DARKENING_FROM) / (DARKENING_FULL - DARKENING_FROM)).clamp(0.0, 1.0)
}

/// The luminance of evened light after its lightness was raised to the power of 1 + `exponent`.
pub(super) fn darkened_luminance(evened: &Rgb, exponent: f32) -> f32 {
    luminance(evened) * lightness(evened).clamp(MIN_LIGHTNESS, 1.0).powf(LIGHTNESS_ROOT * exponent)
}

/// A colour at another luminance. The brightness moves as [`ln_light`] sees it, so the darkest texels, whose codes say
/// little about their light, move less.
pub(super) fn at_luminance(light: &Rgb, goal: f32) -> Rgb {
    let factor = (ln_light(goal) - ln_light(luminance(light))).exp();
    light.map(|value| value * factor)
}
