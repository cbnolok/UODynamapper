//! Calms the repaired colours over time. Each frame guesses the colour of its burnt texels alone, so the guess flickers
//! while the creature moves. Here the colour ratios of texels with two or three burnt channels are averaged with those
//! of the same skin in the frames just before and after; each frame keeps its own brightness.
//!
//! Where the skin of one frame lies in another is found by a search from coarse to fine ([`find_flow`]) that compares
//! the outline, the pattern of the brightness and the colour of the sound channels.

use color_eyre::eyre;

use super::colour::{light_of_ln, ln_light, mean, CodeLight, Rgb, Texel, ALPHA_CHANNEL, MAX_CODE, RGB_CHANNELS};
use super::grid::{blur, blur_and_shrink};
use super::{burnt_channels, is_burnt, CreatureFrame};
use crate::package_progress::check_cancelled;

/// Frames looked at on each side.
const FRAME_SPAN: isize = 2;
/// The least burnt channels of a texel whose colour is averaged: the guess for a single one is steady.
const MIN_BURNT_CHANNELS: u8 = 2;
/// Coverage above which the other frame's skin counts: its edge texels hold mixed colours.
const MIN_COVERAGE: f32 = 0.97;
/// Difference in brightness, as a logarithm, by which another frame's texel loses most of its weight: another part of
/// the body moved there.
const BRIGHTNESS_TOLERANCE: f32 = 0.30;
/// The same for a difference in coverage.
const COVERAGE_TOLERANCE: f32 = 0.30;

/// What the search compares: coverage, brightness pattern, red over green, green over blue.
const FEATURES: usize = 4;
/// The features, and after them how much is known of each, 0 to 1.
type FeatureTexel = [f32; 2 * FEATURES];
/// Weight of each feature in the search.
const FEATURE_WEIGHTS: [f32; FEATURES] = [1.0, 0.1225, 2.25, 2.25];
/// The first colour feature. Colour differences are cut off at this size, or one wrong colour outweighs the rest.
const FIRST_COLOUR_FEATURE: usize = 2;
const MAX_COLOUR_DIFFERENCE: f32 = 0.5;
/// Blur, in texels, of the brightness that the pattern is measured against.
const PATTERN_BLUR: f32 = 3.0;
/// Added to the local contrast the pattern is divided by, so that noise on even skin stays small.
const PATTERN_FLOOR: f32 = 0.1;
/// Light below which colour ratios lose their weight: a code of near black says little about colour.
const DARK_LIGHT: f32 = 0.03;
/// Keeps divisions by a vanishing knowledge finite.
const MIN_KNOWN: f32 = 1e-3;
const TINY: f32 = 1e-6;

/// One size of the picture in the search.
struct SearchLevel {
    /// Texels of the frame per texel, in each direction.
    shrink: usize,
    rounds: usize,
    /// Blur, in texels of the level, of the window that decides on a texel's step.
    window: f32,
}

/// From coarse to fine. The search stops at half size: the last level would cost more than all others, and the calmed
/// colours hardly change with it.
const SEARCH_LEVELS: [SearchLevel; 3] = [
    SearchLevel { shrink: 8, rounds: 6, window: 1.5 },
    SearchLevel { shrink: 4, rounds: 6, window: 1.8 },
    SearchLevel { shrink: 2, rounds: 6, window: 2.2 },
];
/// Blur of a level before it is made smaller, in its own texels.
const SHRINK_BLUR: f32 = 0.5;
/// The flow is blurred this many times less than the window.
const FLOW_BLUR_DIVISOR: f32 = 2.5;
/// The farthest a texel moves in one round, in texels of the level.
const MAX_STEP: f32 = 1.0;
/// Resistance against moving where the picture is plain, as a part of the contrast that [`CONTRAST_RANK`] finds.
const STIFFNESS: f32 = 0.02;
/// The contrast that a texel of the body is measured against: this part of the others have less.
const CONTRAST_RANK: f32 = 0.8;
/// Coverage above which a texel counts for that.
const BODY_COVERAGE: f32 = 0.3;
const STIFFNESS_FLOOR: f32 = 1e-9;

/// Empty texels around the frames of a clip on their common canvas, room for the blurs.
const CANVAS_MARGIN: i32 = 10;

/// Averages the repaired colours of a clip's frames. `light` holds the repaired light of each frame, `looping` says
/// that the first frame follows the last.
pub(super) fn steady_colours(
    frames: &[&mut CreatureFrame],
    light: &mut [Vec<Rgb>],
    looping: bool,
    is_cancelled: &dyn Fn() -> bool,
) -> eyre::Result<()> {
    let burnt: Vec<Vec<u8>> = frames.iter().map(|frame| burnt_channels(frame)).collect();
    let needed: Vec<bool> =
        burnt.iter().map(|counts| counts.iter().any(|&count| count >= MIN_BURNT_CHANNELS)).collect();
    let used = |i: usize| needed[i] || frames_beside(i, frames.len(), looping).any(|other| needed[other]);
    let canvas = Canvas::around(frames);
    let views: Vec<Option<FrameView>> =
        (0..frames.len()).map(|i| used(i).then(|| FrameView::new(frames[i], &light[i], &canvas))).collect();
    for i in (0..frames.len()).filter(|&i| needed[i]) {
        check_cancelled(is_cancelled)?;
        let beside = frames_beside(i, frames.len(), looping).filter_map(|other| views[other].as_ref());
        if let Some(view) = &views[i] {
            average_ratios(frames[i], view, beside, &burnt[i], &mut light[i]);
        }
    }
    Ok(())
}

/// The frames up to [`FRAME_SPAN`] before and after frame `i` of a clip of `count`.
fn frames_beside(i: usize, count: usize, looping: bool) -> impl Iterator<Item = usize> {
    let (i, count) = (i as isize, count as isize);
    (-FRAME_SPAN..=FRAME_SPAN)
        .filter(|&offset| offset != 0)
        .map(move |offset| i + offset)
        .filter(move |other| looping || (0..count).contains(other))
        .map(move |other| other.rem_euclid(count))
        .filter(move |&other| other != i)
        .map(|other| other as usize)
}

/// Averages the colour ratios of the burnt texels of one frame with those of the frames beside it. They are read from
/// the views, which hold the colours before any averaging.
fn average_ratios<'a>(
    frame: &CreatureFrame,
    view: &FrameView,
    beside: impl Iterator<Item = &'a FrameView>,
    burnt: &[u8],
    light: &mut [Rgb],
) {
    let places: Vec<usize> = (0..burnt.len()).filter(|&i| burnt[i] >= MIN_BURNT_CHANNELS).collect();
    let mut sums: Vec<Rgb> = places.iter().map(|&i| ratios(&view.skin[i].ln)).collect();
    let mut weights = vec![1.0; places.len()];
    for other in beside {
        let flow = find_flow(&view.levels, &other.levels);
        for ((&i, sum), weight_sum) in places.iter().zip(&mut sums).zip(&mut weights) {
            let (x, y) = (i % frame.width + view.left, i / frame.width + view.top);
            let [step_x, step_y] = flow.at_double_size(x, y);
            let there = other.skin_at(x as f32 + step_x, y as f32 + step_y);
            if there.coverage <= MIN_COVERAGE {
                continue;
            }
            let own = &view.skin[i];
            let weight = (-2.0 * ((own.brightness - there.brightness) / BRIGHTNESS_TOLERANCE).powi(2)
                - 2.0 * ((own.coverage - there.coverage) / COVERAGE_TOLERANCE).powi(2))
            .exp();
            for (sum, ratio) in sum.iter_mut().zip(ratios(&there.ln)) {
                *sum += weight * ratio;
            }
            *weight_sum += weight;
        }
    }
    for ((&i, sum), weight) in places.iter().zip(&sums).zip(&weights) {
        let ln = &view.skin[i].ln;
        for channel in (0..RGB_CHANNELS).filter(|&channel| is_burnt(frame.texels()[i][channel])) {
            light[i][channel] = light_of_ln((mean(ln) + sum[channel] / weight).max(0.0));
        }
    }
}

/// Each channel over their mean, as logarithms.
fn ratios(ln: &Rgb) -> Rgb {
    let middle = mean(ln);
    ln.map(|value| value - middle)
}

/// The common picture of a clip's frames, laid over each other at their anchors. Its sides are multiples of the
/// coarsest level's texel.
struct Canvas {
    width: usize,
    height: usize,
    /// The anchor of every frame on the canvas.
    anchor: (i32, i32),
}

impl Canvas {
    fn around(frames: &[&mut CreatureFrame]) -> Self {
        let most = |reach: fn(&CreatureFrame) -> i32| frames.iter().map(|frame| reach(frame)).max().unwrap_or(0);
        let left = most(|frame| frame.anchor.0) + CANVAS_MARGIN;
        let top = most(|frame| frame.anchor.1) + CANVAS_MARGIN;
        let right = most(|frame| frame.width as i32 - frame.anchor.0) + CANVAS_MARGIN;
        let bottom = most(|frame| frame.height as i32 - frame.anchor.1) + CANVAS_MARGIN;
        let side = |length: i32| (length as usize).next_multiple_of(SEARCH_LEVELS[0].shrink);
        Self { width: side(left + right), height: side(top + bottom), anchor: (left, top) }
    }
}

/// What the average reads of a texel.
#[derive(Clone, Copy)]
struct Skin {
    /// The logarithm of the brightest channel the client stored, 0 for white.
    brightness: f32,
    coverage: f32,
    /// The repaired light, as logarithms.
    ln: Rgb,
}

/// One frame of a clip as its neighbours see it.
struct FrameView {
    /// Where the frame's first texel is on the canvas.
    left: usize,
    top: usize,
    width: usize,
    height: usize,
    skin: Vec<Skin>,
    levels: Vec<Level>,
}

impl FrameView {
    fn new(frame: &CreatureFrame, light: &[Rgb], canvas: &Canvas) -> Self {
        let left = (canvas.anchor.0 - frame.anchor.0) as usize;
        let top = (canvas.anchor.1 - frame.anchor.1) as usize;
        let codes = CodeLight::get();
        let skin = frame
            .texels()
            .iter()
            .zip(light)
            .map(|(&[red, green, blue, alpha], light)| Skin {
                brightness: codes.ln_of_code(red.max(green).max(blue)).min(0.0),
                coverage: f32::from(alpha) / MAX_CODE,
                ln: light.map(ln_light),
            })
            .collect();
        Self { left, top, width: frame.width, height: frame.height, skin, levels: levels(frame, left, top, canvas) }
    }

    /// The skin at a point of the canvas, between its four nearest texels. Nothing covers what is outside the frame.
    fn skin_at(&self, x: f32, y: f32) -> Skin {
        let (x, y) = (x - self.left as f32, y - self.top as f32);
        let (column, row) = (x.floor(), y.floor());
        let (right, down) = (x - column, y - row);
        let black = CodeLight::get().ln_of_code(0);
        let nothing = Skin { brightness: black, coverage: 0.0, ln: [black; RGB_CHANNELS] };
        let mut mixed = Skin { brightness: 0.0, coverage: 0.0, ln: [0.0; RGB_CHANNELS] };
        for (column, row, share) in [
            (column, row, (1.0 - right) * (1.0 - down)),
            (column + 1.0, row, right * (1.0 - down)),
            (column, row + 1.0, (1.0 - right) * down),
            (column + 1.0, row + 1.0, right * down),
        ] {
            let inside = column >= 0.0 && row >= 0.0 && column < self.width as f32 && row < self.height as f32;
            let skin = if inside { &self.skin[row as usize * self.width + column as usize] } else { &nothing };
            mixed.brightness += share * skin.brightness;
            mixed.coverage += share * skin.coverage;
            for (mixed, value) in mixed.ln.iter_mut().zip(&skin.ln) {
                *mixed += share * value;
            }
        }
        mixed
    }
}

/// A frame's features at the size of one [`SearchLevel`].
struct Level {
    width: usize,
    height: usize,
    features: Vec<FeatureTexel>,
}

/// The features of a frame on the canvas at every size of the search.
fn levels(frame: &CreatureFrame, left: usize, top: usize, canvas: &Canvas) -> Vec<Level> {
    let features = canvas_features(frame, left, top, canvas);
    SEARCH_LEVELS
        .iter()
        .map(|&SearchLevel { shrink, .. }| {
            let mut small = blur_and_shrink(&features, canvas.width, shrink, SHRINK_BLUR * shrink as f32);
            for texel in &mut small {
                for feature in 0..FEATURES {
                    texel[feature] /= texel[FEATURES + feature].max(MIN_KNOWN);
                }
            }
            Level { width: canvas.width / shrink, height: canvas.height / shrink, features: small }
        })
        .collect()
}

/// How much is known of each channel of a texel: nothing of a burnt one, and less of one at the edge.
fn knowledge(texel: &Texel) -> Rgb {
    let coverage = f32::from(texel[ALPHA_CHANNEL]) / MAX_CODE;
    std::array::from_fn(|channel| if is_burnt(texel[channel]) { 0.0 } else { coverage })
}

/// The brightness of a texel's sound channels, as a logarithm, and how much is known of it.
fn sound_brightness(texel: &Texel) -> (f32, f32) {
    let known = knowledge(texel);
    let total = known[0] + known[1] + known[2];
    let ln = CodeLight::get().ln(texel);
    let brightness = (ln[0] * known[0] + ln[1] * known[1] + ln[2] * known[2]) / total.max(TINY);
    (brightness, total.min(1.0))
}

/// The features of a frame on the canvas, each multiplied by how much is known of it.
fn canvas_features(frame: &CreatureFrame, left: usize, top: usize, canvas: &Canvas) -> Vec<FeatureTexel> {
    let codes = CodeLight::get();
    let on_canvas = |i: usize| (top + i / frame.width) * canvas.width + left + i % frame.width;
    let brightness: Vec<(f32, f32)> = frame.texels().iter().map(sound_brightness).collect();

    // The pattern is the brightness less its surroundings, over the contrast of the surroundings.
    let mut weighted = vec![[0f32; 2]; canvas.width * canvas.height];
    for (i, &(value, known)) in brightness.iter().enumerate() {
        weighted[on_canvas(i)] = [value * known, known];
    }
    let around = blur(&weighted, canvas.width, PATTERN_BLUR);
    let pattern: Vec<f32> = brightness
        .iter()
        .enumerate()
        .map(|(i, &(value, known))| {
            let [sum, share] = around[on_canvas(i)];
            (value - sum / share.max(MIN_KNOWN)) * known
        })
        .collect();
    let mut squares = vec![[0f32]; canvas.width * canvas.height];
    for (i, value) in pattern.iter().enumerate() {
        squares[on_canvas(i)] = [value * value];
    }
    let squares = blur(&squares, canvas.width, PATTERN_BLUR);

    // An empty texel is known to have no coverage, and nothing else is known of it.
    let mut empty = [0.0; 2 * FEATURES];
    empty[FEATURES] = 1.0;
    let mut features = vec![empty; canvas.width * canvas.height];
    for (i, texel) in frame.texels().iter().enumerate() {
        let at = on_canvas(i);
        let contrast = (squares[at][0] / around[at][1].max(MIN_KNOWN)).sqrt();
        let ln = codes.ln(texel);
        let values = [
            f32::from(texel[ALPHA_CHANNEL]) / MAX_CODE,
            pattern[i] / (contrast + PATTERN_FLOOR),
            ln[0] - ln[1],
            ln[1] - ln[2],
        ];
        let (value, known) = brightness[i];
        let lit = (value.exp() / DARK_LIGHT).min(1.0);
        let [red, green, blue] = knowledge(texel);
        let known = [1.0, known, red * green * lit, green * blue * lit];
        for feature in 0..FEATURES {
            features[at][feature] = values[feature] * known[feature];
            features[at][FEATURES + feature] = known[feature];
        }
    }
    features
}

/// Where the skin of one frame lies in another: the step, in texels of the level, from each texel of the one to the
/// same skin in the other.
struct Flow {
    width: usize,
    height: usize,
    steps: Vec<[f32; 2]>,
}

impl Flow {
    /// The step at a texel of the picture twice this size.
    fn at_double_size(&self, x: usize, y: usize) -> [f32; 2] {
        let (left, right, to_right) = half_size_position(x, self.width);
        let (above, below, down) = half_size_position(y, self.height);
        std::array::from_fn(|axis| {
            let step = |x: usize, y: usize| self.steps[y * self.width + x][axis];
            let upper = step(left, above) * (1.0 - to_right) + step(right, above) * to_right;
            let lower = step(left, below) * (1.0 - to_right) + step(right, below) * to_right;
            2.0 * (upper * (1.0 - down) + lower * down)
        })
    }

    fn doubled(&self) -> Self {
        let (width, height) = (2 * self.width, 2 * self.height);
        let steps = (0..width * height).map(|i| self.at_double_size(i % width, i / width)).collect();
        Self { width, height, steps }
    }
}

/// The two texels of a row (or column) of `length` around texel `i` of the one twice as long, and how far it lies from
/// the first to the second.
fn half_size_position(i: usize, length: usize) -> (usize, usize, f32) {
    let position = ((i as f32 + 0.5) / 2.0 - 0.5).clamp(0.0, (length - 1) as f32);
    let first = position as usize;
    (first, (first + 1).min(length - 1), position - first as f32)
}

/// The flow from the frame of the levels `from` to that of `to`, at the finest level of the search.
///
/// Each round looks at the other frame through the flow so far and moves every texel by the step that lessens the
/// difference of the features most, summed over a window around it (Lucas and Kanade's method).
fn find_flow(from: &[Level], to: &[Level]) -> Flow {
    let (width, height) = (from[0].width, from[0].height);
    let mut flow = Flow { width, height, steps: vec![[0.0; 2]; width * height] };
    for (settings, (from, to)) in SEARCH_LEVELS.iter().zip(from.iter().zip(to)) {
        if flow.width != from.width {
            flow = flow.doubled();
        }
        // The steps are blurred over the body alone.
        let on_body: Vec<[f32; 1]> = from.features.iter().map(|texel| [texel[0] + MIN_KNOWN]).collect();
        let around = blur(&on_body, from.width, settings.window / FLOW_BLUR_DIVISOR);
        for _ in 0..settings.rounds {
            let seen = seen_through(to, &flow);
            let sums = blur(&slopes(from, &seen), from.width, settings.window);
            let stiffness = stiffness(from, &sums);
            let moved: Vec<[f32; 2]> = (0..flow.steps.len())
                .map(|i| {
                    let [step_x, step_y] = best_step(&sums[i], stiffness);
                    let [x, y] = flow.steps[i];
                    [(x + step_x) * on_body[i][0], (y + step_y) * on_body[i][0]]
                })
                .collect();
            let blurred = blur(&moved, from.width, settings.window / FLOW_BLUR_DIVISOR);
            for ((step, [x, y]), [share]) in flow.steps.iter_mut().zip(blurred).zip(&around) {
                *step = [x / share.max(TINY), y / share.max(TINY)];
            }
        }
    }
    flow
}

/// A level read at the end of every step of a flow, between its four nearest texels; nothing is known outside it.
fn seen_through(level: &Level, flow: &Flow) -> Vec<FeatureTexel> {
    let (last_x, last_y) = (level.width - 1, level.height - 1);
    flow.steps
        .iter()
        .enumerate()
        .map(|(i, step)| {
            let x = (i % level.width) as f32 + step[0];
            let y = (i / level.width) as f32 + step[1];
            if !(x >= 0.0 && y >= 0.0 && x <= last_x as f32 && y <= last_y as f32) {
                return [0.0; 2 * FEATURES];
            }
            let (left, top) = (x as usize, y as usize);
            let (right, bottom) = ((left + 1).min(last_x), (top + 1).min(last_y));
            let (to_right, down) = (x - left as f32, y - top as f32);
            let texel = |x: usize, y: usize| &level.features[y * level.width + x];
            let corners = [texel(left, top), texel(right, top), texel(left, bottom), texel(right, bottom)];
            let shares = [
                (1.0 - to_right) * (1.0 - down),
                to_right * (1.0 - down),
                (1.0 - to_right) * down,
                to_right * down,
            ];
            std::array::from_fn(|value| {
                shares[0] * corners[0][value]
                    + shares[1] * corners[1][value]
                    + shares[2] * corners[2][value]
                    + shares[3] * corners[3][value]
            })
        })
        .collect()
}

/// Sums over the features of a texel that decide on its step: the slopes across and down multiplied with each other
/// (xx, xy, yy), and with the difference between the frames (x, y).
type SlopeSums = [f32; 5];

/// The [`SlopeSums`] of every texel, from the slopes of both frames' features.
fn slopes(from: &Level, seen: &[FeatureTexel]) -> Vec<SlopeSums> {
    let (width, height) = (from.width, from.height);
    let mut sums = Vec::with_capacity(seen.len());
    for i in 0..seen.len() {
        let (x, y) = (i % width, i / width);
        let (left, right) = (i - usize::from(x > 0), i + usize::from(x + 1 < width));
        let (above, below) = (if y > 0 { i - width } else { i }, if y + 1 < height { i + width } else { i });
        // The mean of both frames' slopes, over two texels or, at the border, one.
        let scale_x = 0.5 / (right - left) as f32;
        let scale_y = 0.5 / ((below - above) / width) as f32;
        let both = |at: usize, feature: usize| from.features[at][feature] + seen[at][feature];
        let (own, other) = (&from.features[i], &seen[i]);
        let mut sum = [0.0; 5];
        for feature in 0..FEATURES {
            let weight = own[FEATURES + feature] * other[FEATURES + feature] * FEATURE_WEIGHTS[feature];
            let slope_x = (both(right, feature) - both(left, feature)) * scale_x;
            let slope_y = (both(below, feature) - both(above, feature)) * scale_y;
            let mut difference = own[feature] - other[feature];
            if feature >= FIRST_COLOUR_FEATURE {
                difference = difference.clamp(-MAX_COLOUR_DIFFERENCE, MAX_COLOUR_DIFFERENCE);
            }
            sum[0] += weight * slope_x * slope_x;
            sum[1] += weight * slope_x * slope_y;
            sum[2] += weight * slope_y * slope_y;
            sum[3] += weight * slope_x * difference;
            sum[4] += weight * slope_y * difference;
        }
        sums.push(sum);
    }
    sums
}

/// What is added to the contrast of every texel, from the contrast that [`CONTRAST_RANK`] of the body stays below.
fn stiffness(from: &Level, sums: &[SlopeSums]) -> f32 {
    let mut contrasts: Vec<f32> = from
        .features
        .iter()
        .zip(sums)
        .filter(|(texel, _)| texel[0] > BODY_COVERAGE)
        .map(|(_, [xx, _, yy, ..])| xx + yy)
        .collect();
    if contrasts.is_empty() {
        return STIFFNESS_FLOOR;
    }
    let rank = (CONTRAST_RANK * (contrasts.len() - 1) as f32).round() as usize;
    let (_, contrast, _) = contrasts.select_nth_unstable_by(rank, f32::total_cmp);
    STIFFNESS * *contrast + STIFFNESS_FLOOR
}

/// The step that lessens the difference between the frames most.
fn best_step(&[xx, xy, yy, x, y]: &SlopeSums, stiffness: f32) -> [f32; 2] {
    let (xx, yy) = (xx + stiffness, yy + stiffness);
    let determinant = xx * yy - xy * xy;
    [(yy * x - xy * y) / determinant, (xx * y - xy * x) / determinant].map(|step| step.clamp(-MAX_STEP, MAX_STEP))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{round_frame, scaly_skin};
    use super::*;

    /// The same picture, moved on the canvas by another anchor, is found where it went.
    #[test]
    fn a_shifted_copy_gives_its_shift() {
        const SHIFT: (i32, i32) = (5, -3);
        /// Texels the flow may be off by.
        const TOLERANCE: f32 = 0.25;
        let mut frame = round_frame(scaly_skin(0.0));
        let mut shifted = frame.clone();
        shifted.anchor = (frame.anchor.0 - SHIFT.0, frame.anchor.1 - SHIFT.1);
        let (width, height) = (frame.width, frame.height);
        let light = vec![[1.0; RGB_CHANNELS]; width * height];
        let canvas = Canvas::around(&[&mut frame, &mut shifted]);
        let views = [&frame, &shifted].map(|frame| FrameView::new(frame, &light, &canvas));
        let flow = find_flow(&views[0].levels, &views[1].levels);
        for (x, y) in [(0, 0), (-10, 5), (12, -8), (3, 15)] {
            let x = (canvas.anchor.0 + x) as usize;
            let y = (canvas.anchor.1 + y) as usize;
            let [step_x, step_y] = flow.at_double_size(x, y);
            assert!(
                (step_x - SHIFT.0 as f32).abs() < TOLERANCE && (step_y - SHIFT.1 as f32).abs() < TOLERANCE,
                "{step_x} {step_y}"
            );
        }
    }

    #[test]
    fn only_a_looping_clip_goes_around_its_end() {
        let beside = |i, count, looping| frames_beside(i, count, looping).collect::<Vec<_>>();
        assert_eq!(beside(0, 6, false), [1, 2]);
        assert_eq!(beside(0, 6, true), [4, 5, 1, 2]);
        assert_eq!(beside(5, 6, false), [3, 4]);
        assert_eq!(beside(3, 6, false), [1, 2, 4, 5]);
        assert_eq!(beside(0, 1, true), Vec::<usize>::new());
    }
}
