//! Gives burnt texels their colour back. Where the painted light was too strong, one, two or all three channels of a
//! texel are cut off at white, which bleaches its colour. The light such a channel lost is guessed, so a repaired
//! channel may be brighter than white:
//!
//! - One burnt channel follows from the other two: a table of the body ([`ChannelRatios`]) says what the third
//!   usually is, moved by how far the sound texels nearby depart from that table.
//! - Two take the colour ratios of the texels nearby, at the brightness of the channel that is left.
//! - Three, pure white, take the ratios nearby at the least brightness that burns all three. Only bodies with `fill`
//!   get this: on others the white is a marking.
//!
//! "Nearby" spreads over the skin and hardly crosses an edge of colour or brightness ([`Region`]).

use super::colour::{light_of_ln, ln_light, mean, CodeLight, Rgb, Texel, ALPHA_CHANNEL, MAX_CODE, RGB_CHANNELS};
use super::grid::{blur, blur_rows, widened};
use super::{burnt_channels, has_burnt_channel, is_burnt, premultiplied, CreatureFrame};

/// How far sound colour counts, as a part of the body's height.
const REACH: f32 = 0.025;
/// Texels farther from a burnt one than this many reaches are left out: they hardly count.
const REGION_REACHES: f32 = 4.0;
/// Texels added to that distance, for bodies of a few texels.
const REGION_MARGIN: usize = 2;
/// The most a repaired channel rises above white, as a logarithm: 2.2 times as bright.
const MAX_LN_ABOVE_WHITE: f32 = 0.8;

/// Blur, in texels, of the colours that are compared for edges: single texels are noise.
const EDGE_BLUR: f32 = 0.7;
/// Step of brightness between two texels that cuts their tie to a third, as a logarithm.
const EDGE_BRIGHTNESS: f32 = 0.12;
/// The same for a step of the colour ratios.
const EDGE_RATIO: f32 = 0.10;
/// What is left of a tie across the strongest edge, so that every burnt texel reaches some sound one.
const TIE_FLOOR: f32 = 1e-5;
/// Pulls a burnt texel without sound ones nearby towards nothing.
const HOLD: f32 = 2e-4;
/// The share of sound colour arriving at a texel from which on it is trusted fully.
const FULL_TRUST: f32 = 0.1;

/// Most steps of the solver that spreads the colours.
const SPREAD_STEPS: usize = 400;
/// The solver stops when its squared error fell to this part of the first.
const SPREAD_TOLERANCE: f64 = 1e-9;
/// Added to the diagonal of its system, so that no texel divides by zero.
const DIAGONAL_FLOOR: f32 = 1e-9;
/// Keeps divisions by a vanishing share or sum finite.
const TINY: f32 = 1e-9;
const TINY_SUM: f64 = 1e-30;
/// Texels whose products are added up in `f32` before the sum goes on in `f64`.
const SUM_BLOCK: usize = 256;

/// Values that spread together: a colour and the share of sound texels in it.
const PLANES: usize = RGB_CHANNELS + 1;
type Planes = [f32; PLANES];
const SHARE_PLANE: usize = RGB_CHANNELS;
const SIDES: usize = 4;

/// The table of channel ratios: this many steps of the logarithm of the ratio of two channels, from the lowest on.
const RATIO_BINS: usize = 121;
const LOWEST_RATIO: f32 = -3.0;
const RATIO_STEP: f32 = 0.05;
/// Blur of the table, in steps.
const RATIO_BLUR: f32 = 2.0;
/// Texels a step needs to count; the others are read between their neighbours.
const MIN_BIN_TEXELS: f32 = 3.0;
/// The brightest channel of the texels that fill the table is at least this code: darker ones aren't like burnt skin.
const MIN_TABLE_CODE: u8 = 110;

/// For each channel, what it usually is beside the other two on the lit skin of a body.
pub(super) struct ChannelRatios {
    /// By the logarithm of the ratio of the next channel to the one after: the logarithm of the channel over the mean
    /// of theirs.
    usual: [[f32; RATIO_BINS]; RGB_CHANNELS],
}

/// The texels of some frames in each step of the table of [`ChannelRatios`]: their number and the sum of their values.
pub(super) struct RatioSums([[[f64; 2]; RATIO_BINS]; RGB_CHANNELS]);

impl RatioSums {
    pub(super) fn empty() -> Self {
        Self([[[0.0; 2]; RATIO_BINS]; RGB_CHANNELS])
    }

    pub(super) fn of(frame: &CreatureFrame) -> Self {
        let codes = CodeLight::get();
        let mut sums = Self::empty();
        for texel in frame.texels() {
            let brightest = texel[0].max(texel[1]).max(texel[2]);
            if texel[ALPHA_CHANNEL] < u8::MAX || brightest < MIN_TABLE_CODE || is_burnt(brightest) {
                continue;
            }
            let ln = codes.ln(texel);
            for channel in 0..RGB_CHANNELS {
                let (ratio, middle) = others(&ln, channel);
                let bin = ratio_position(ratio).round() as usize;
                let [count, sum] = &mut sums.0[channel][bin];
                *count += 1.0;
                *sum += f64::from(ln[channel] - middle);
            }
        }
        sums
    }

    pub(super) fn add(&mut self, more: &Self) {
        let sums = self.0.as_flattened_mut().as_flattened_mut();
        for (sum, more) in sums.iter_mut().zip(more.0.as_flattened().as_flattened()) {
            *sum += more;
        }
    }
}

impl ChannelRatios {
    pub(super) fn from_sums(sums: &RatioSums) -> Self {
        Self { usual: std::array::from_fn(|channel| usual_curve(&sums.0[channel])) }
    }

    /// What each channel usually is beside the other two of `ln`, as logarithms.
    fn beside(&self, ln: &Rgb) -> Rgb {
        std::array::from_fn(|channel| {
            let (ratio, middle) = others(ln, channel);
            let position = ratio_position(ratio);
            let bin = (position as usize).min(RATIO_BINS - 2);
            let (low, high) = (self.usual[channel][bin], self.usual[channel][bin + 1]);
            middle + low + (position - bin as f32) * (high - low)
        })
    }
}

/// The ratio and the mean of the two channels after `channel`, as logarithms.
fn others(ln: &Rgb, channel: usize) -> (f32, f32) {
    let (next, last) = (ln[(channel + 1) % RGB_CHANNELS], ln[(channel + 2) % RGB_CHANNELS]);
    (next - last, (next + last) / 2.0)
}

/// Where a ratio lies in the table, in steps.
fn ratio_position(ratio: f32) -> f32 {
    ((ratio - LOWEST_RATIO) / RATIO_STEP).clamp(0.0, (RATIO_BINS - 1) as f32)
}

/// The mean of each step after a blur; steps with too few texels are read between the nearest good ones.
fn usual_curve(sums: &[[f64; 2]; RATIO_BINS]) -> [f32; RATIO_BINS] {
    let sums = sums.map(|[count, sum]| [count as f32, sum as f32]);
    let known: Vec<(usize, f32)> = blur_rows(&sums, RATIO_BINS, RATIO_BLUR)
        .iter()
        .enumerate()
        .filter(|(_, [count, _])| *count > MIN_BIN_TEXELS)
        .map(|(bin, [count, sum])| (bin, sum / count))
        .collect();
    std::array::from_fn(|bin| {
        let after = known.partition_point(|&(known_bin, _)| known_bin < bin);
        let before = after.checked_sub(1).map(|i| known[i]);
        match (before, known.get(after).copied()) {
            (Some((from, low)), Some((to, high))) => low + (high - low) * (bin - from) as f32 / (to - from) as f32,
            (Some((_, value)), None) | (None, Some((_, value))) => value,
            (None, None) => 0.0,
        }
    })
}

/// What the repair of a body's frames goes by.
pub(super) struct Repair {
    /// Height of the body, in texels.
    pub height: f32,
    pub ratios: ChannelRatios,
    /// Pure white takes the colour nearby too.
    pub fill: bool,
}

impl Repair {
    /// The linear light of a frame, its burnt channels repaired, so without an upper end.
    pub(super) fn light_of(&self, frame: &CreatureFrame) -> Vec<Rgb> {
        let codes = CodeLight::get();
        let mut light: Vec<Rgb> = frame.texels().iter().map(|texel| codes.light(texel)).collect();
        let burnt = burnt_channels(frame);
        if burnt.iter().all(|&count| count == 0) {
            return light;
        }
        let region = Region::around(frame, &light, &burnt, self.height);
        for (&i, ln) in region.at.iter().zip(self.repaired_ln(frame, &region, &burnt)) {
            if (1..=self.most_burnt()).contains(&usize::from(burnt[i])) {
                for channel in burnt_of(&frame.texels()[i]) {
                    light[i][channel] = light_of_ln(ln[channel]);
                }
            }
        }
        light
    }

    /// The most burnt channels of a texel that is repaired.
    fn most_burnt(&self) -> usize {
        if self.fill { RGB_CHANNELS } else { RGB_CHANNELS - 1 }
    }

    /// The repaired colours of a region, as logarithms: first the texels with one burnt channel, then those with two,
    /// then pure white, each step leaning on the ones before.
    fn repaired_ln(&self, frame: &CreatureFrame, region: &Region, burnt: &[u8]) -> Vec<Rgb> {
        let codes = CodeLight::get();
        let texel = |k: usize| &frame.texels()[region.at[k]];
        let mut colours: Vec<Rgb> = (0..region.at.len()).map(|k| codes.ln(texel(k))).collect();
        let mut trust: Vec<f32> =
            (0..region.at.len()).map(|k| if has_burnt_channel(texel(k)) { 0.0 } else { 1.0 }).collect();
        let pull_scale = 1.0 / (REACH * self.height).powi(2);
        for step in 1..=self.most_burnt() {
            let now: Vec<usize> = (0..region.at.len()).filter(|&k| usize::from(burnt[region.at[k]]) == step).collect();
            if now.is_empty() {
                continue;
            }
            let known: Vec<Rgb> = match step {
                1 => colours.iter().map(|ln| departure(ln, &self.ratios.beside(ln))).collect(),
                _ => colours.clone(),
            };
            let pull: Vec<f32> = trust
                .iter()
                .enumerate()
                .map(|(k, trust)| trust * f32::from(texel(k)[ALPHA_CHANNEL]) / MAX_CODE * pull_scale)
                .collect();
            let spread = region.spread(&known, &pull);
            for k in now {
                let share = spread[k][SHARE_PLANE];
                let nearby: Rgb = std::array::from_fn(|channel| spread[k][channel] / share.max(TINY));
                let arrived = (share / FULL_TRUST).min(1.0);
                let (guess, trusted) = match step {
                    1 => (moved(&self.ratios.beside(&colours[k]), &nearby, arrived), 1.0),
                    2 => (at_sound_channel(&nearby, &colours[k], texel(k)), arrived),
                    _ => (at_white(&nearby), arrived),
                };
                for channel in burnt_of(texel(k)) {
                    let guess = guess[channel].clamp(0.0, MAX_LN_ABOVE_WHITE);
                    colours[k][channel] += trusted * (guess - colours[k][channel]);
                }
                trust[k] = trusted;
            }
        }
        colours
    }
}

/// The burnt channels of a texel.
fn burnt_of(texel: &Texel) -> impl Iterator<Item = usize> {
    (0..RGB_CHANNELS).filter(|&channel| is_burnt(texel[channel]))
}

/// How far a colour departs from the usual one.
fn departure(ln: &Rgb, usual: &Rgb) -> Rgb {
    std::array::from_fn(|channel| ln[channel] - usual[channel])
}

/// `usual` moved by `share` of a departure.
fn moved(usual: &Rgb, departure: &Rgb, share: f32) -> Rgb {
    std::array::from_fn(|channel| usual[channel] + share * departure[channel])
}

/// The colour ratios of `nearby` at the brightness of the one channel of `ln` that isn't burnt.
fn at_sound_channel(nearby: &Rgb, ln: &Rgb, texel: &Texel) -> Rgb {
    let level = (0..RGB_CHANNELS)
        .find(|&channel| !is_burnt(texel[channel]))
        .map_or(0.0, |sound| ln[sound] - nearby[sound]);
    nearby.map(|value| value + level)
}

/// The colour ratios of `nearby`, no farther apart than the repair goes above white, at the least brightness that
/// burns all three channels.
fn at_white(nearby: &Rgb) -> Rgb {
    let lowest = |colour: &Rgb| colour[0].min(colour[1]).min(colour[2]);
    let highest = nearby[0].max(nearby[1]).max(nearby[2]);
    let shrink = (MAX_LN_ABOVE_WHITE / (highest - lowest(nearby)).max(TINY)).min(1.0);
    let middle = mean(nearby);
    let ratios = nearby.map(|value| (value - middle) * shrink);
    let level = middle.max(-lowest(&ratios));
    ratios.map(|ratio| ratio + level)
}

/// The texels of a frame that take part in its repair, those near a burnt one, and how closely each is tied to its
/// neighbours: fully on even skin, hardly across an edge.
struct Region {
    /// Where each texel is in the frame.
    at: Vec<usize>,
    links: Vec<Links>,
}

/// The neighbours of a texel on the right, below, on the left and above, as positions in [`Region::at`], and its ties
/// to them. A texel without one names itself, with a tie of 0.
#[derive(Clone)]
struct Links {
    near: [u32; SIDES],
    ties: [f32; SIDES],
}

impl Region {
    fn around(frame: &CreatureFrame, light: &[Rgb], burnt: &[u8], height: f32) -> Self {
        let texels = frame.texels();
        let margin = (REGION_REACHES * REACH * height).ceil() as usize + REGION_MARGIN;
        let marked: Vec<bool> = burnt.iter().map(|&count| count > 0).collect();
        let wanted = widened(&marked, frame.width, margin);
        let at: Vec<usize> =
            (0..texels.len()).filter(|&i| wanted[i] && texels[i][ALPHA_CHANNEL] > 0).collect();
        let mut place = vec![None; texels.len()];
        for (k, &i) in at.iter().enumerate() {
            place[i] = Some(k);
        }

        let blurred = blur(&premultiplied(frame, light), frame.width, EDGE_BLUR);
        let colours: Vec<Rgb> = at
            .iter()
            .map(|&i| {
                let [red, green, blue, alpha] = blurred[i];
                [red, green, blue].map(|value| ln_light(value / alpha.max(TINY)))
            })
            .collect();

        let mut links: Vec<Links> =
            (0..at.len() as u32).map(|k| Links { near: [k; SIDES], ties: [0.0; SIDES] }).collect();
        for (k, &i) in at.iter().enumerate() {
            let on_right = if (i + 1) % frame.width != 0 { place[i + 1] } else { None };
            let below = place.get(i + frame.width).copied().flatten();
            for (side, other) in [on_right, below].into_iter().enumerate() {
                let Some(other) = other else { continue };
                let tie = tie(&colours[k], &colours[other], &texels[i], &texels[at[other]]);
                let opposite = side + SIDES / 2;
                links[k].near[side] = other as u32;
                links[k].ties[side] = tie;
                links[other].near[opposite] = k as u32;
                links[other].ties[opposite] = tie;
            }
        }
        Self { at, links }
    }

    /// Spreads the colours of the texels that `pull` at the result over the others, with the share of them that
    /// arrives: the solution of `(pull + hold + ties) spread = pull * (colour, 1)`, by conjugate gradient on the four
    /// planes at once.
    fn spread(&self, colours: &[Rgb], pull: &[f32]) -> Vec<Planes> {
        let count = colours.len();
        let diagonal: Vec<f32> = pull
            .iter()
            .zip(&self.links)
            .map(|(&pull, links)| {
                let hold = if pull > 0.0 { 0.0 } else { HOLD };
                links.ties.iter().sum::<f32>() + pull + hold + DIAGONAL_FLOOR
            })
            .collect();
        let inverse: Vec<f32> = diagonal.iter().map(|value| 1.0 / value).collect();
        let mut spread = vec![[0.0; PLANES]; count];
        let mut residual: Vec<Planes> = colours
            .iter()
            .zip(pull)
            .map(|(&[red, green, blue], pull)| [red, green, blue, 1.0].map(|value| value * pull))
            .collect();
        let mut direction: Vec<Planes> =
            residual.iter().zip(&inverse).map(|(r, inverse)| r.map(|value| value * inverse)).collect();
        let mut product = vec![[0.0; PLANES]; count];
        let mut error = sums_of(count, |k| each_plane(|plane| residual[k][plane] * direction[k][plane]));
        let target = error.map(|error| error * SPREAD_TOLERANCE);
        for _ in 0..SPREAD_STEPS {
            let along = sums_of(count, |k| {
                let Links { near, ties } = &self.links[k];
                let own = direction[k];
                let [right, below, left, above] = near.map(|other| direction[other as usize]);
                product[k] = each_plane(|plane| {
                    diagonal[k] * own[plane]
                        - ties[0] * right[plane]
                        - ties[1] * below[plane]
                        - ties[2] * left[plane]
                        - ties[3] * above[plane]
                });
                each_plane(|plane| own[plane] * product[k][plane])
            });
            let length = each_plane(|plane| (error[plane] / along[plane].max(TINY_SUM)) as f32);
            let new_error = sums_of(count, |k| {
                spread[k] = each_plane(|plane| spread[k][plane] + length[plane] * direction[k][plane]);
                residual[k] = each_plane(|plane| residual[k][plane] - length[plane] * product[k][plane]);
                each_plane(|plane| residual[k][plane] * residual[k][plane] * inverse[k])
            });
            let keep = each_plane(|plane| (new_error[plane] / error[plane].max(TINY_SUM)) as f32);
            for ((direction, residual), inverse) in direction.iter_mut().zip(&residual).zip(&inverse) {
                *direction = each_plane(|plane| residual[plane] * inverse + keep[plane] * direction[plane]);
            }
            error = new_error;
            if (0..PLANES).all(|plane| error[plane] <= target[plane]) {
                break;
            }
        }
        spread
    }
}

fn each_plane(value: impl Fn(usize) -> f32) -> Planes {
    std::array::from_fn(value)
}

/// Adds up a value of every texel, in their order: in `f32` within a block and in `f64` over the blocks.
fn sums_of(count: usize, mut value: impl FnMut(usize) -> Planes) -> [f64; PLANES] {
    let mut sums = [0.0; PLANES];
    for start in (0..count).step_by(SUM_BLOCK) {
        let mut block = [0.0; PLANES];
        for k in start..(start + SUM_BLOCK).min(count) {
            let value = value(k);
            block = each_plane(|plane| block[plane] + value[plane]);
        }
        for (sum, block) in sums.iter_mut().zip(block) {
            *sum += f64::from(block);
        }
    }
    sums
}

/// The tie of two neighbours, 0 to 1, from their blurred colours. Burnt channels say nothing about the ratios.
fn tie(colour: &Rgb, other: &Rgb, texel: &Texel, other_texel: &Texel) -> f32 {
    let step: Rgb = std::array::from_fn(|channel| other[channel] - colour[channel]);
    let largest = step[0].abs().max(step[1].abs()).max(step[2].abs());
    let (mut highest, mut lowest) = (f32::MIN, f32::MAX);
    for channel in (0..RGB_CHANNELS).filter(|&channel| !is_burnt(texel[channel]) && !is_burnt(other_texel[channel])) {
        highest = highest.max(step[channel]);
        lowest = lowest.min(step[channel]);
    }
    let ratio_step = (highest - lowest).max(0.0);
    let edge = (largest / EDGE_BRIGHTNESS).powi(2) + (ratio_step / EDGE_RATIO).powi(2);
    TIE_FLOOR + (1.0 - TIE_FLOOR) * (-edge).exp()
}
