// ============================================================================
// art::mobile_inner_edges — Lines and contrast at the strong edges inside a mobile's body, where the Classic
// frames' pixel art draws a dark line (an arm across the torso, between the legs, along a wing or a plate) and the
// Enhanced frames' rendered art has only a change of colour. The frames hold no depth or normals, so the edges are
// the discontinuities of the colour. Each off at 0 in the frame's filter (`MobileFrameFilter`,
// render/mobiles/sharpening.rs, from runtime_specs/mobiles/Sharpening.kdl). Both find their edges alike:
// - they read a 5x5 window of the luma at a step of the frame's texel scale (on a SPAN 2x frame two texels, so the
//   effect is as wide on screen as at 1x), smoothed by a binomial 3x3 so that the texel-sized mottle of the rendered
//   skin, fur and scales makes no edge and a form's does. An edge is the smoothed luma's Sobel gradient, beside a step
//   of the texels' own luma (their spread over the 3x3 about it at least half the threshold), and only where the step
//   across it goes on just before and just after the texel along it, so that a fleck makes none; it ramps in from
//   half the frame's `inner_threshold` and is whole at the threshold, or wherever it goes on whole on both sides (a
//   light hysteresis, which keeps a long edge from breaking into dashes). No texel within the window of the
//   transparent or partly transparent rim takes either, so the silhouette, which the outline draws, is not drawn
//   twice. The taps are summed as they are read, and the outer ones read only where the 3x3 leaves an edge possible,
//   which most texels do not.
// - the lines darken the foot of an edge's dark side, the texel where its luma starts to rise towards the light side,
//   to a darker shade of its own colour, so the hue stays.
// - the contrast pushes the texels on both sides of an edge apart, the dark side darker and the light side lighter:
//   by the smoothed luma's curvature across the edge (the centre's less the mean of its two neighbours along the
//   gradient), softly limited so that a hard edge is not clipped.
// Both take the colours on their sRGB-encoded values, as the clients' 8-bit art.
// ============================================================================

import package::shaders::world::art::art_bindings::MobileFrameFilter;
import package::shaders::world::srgb::{encode_srgb, decode_srgb};
import package::shaders::world::art::mobile_edges::mobile_edge_is_fringe;

// The Sobel weights: the row (or column) through the centre counts twice its two neighbours, over their sum.
const MOBILE_INNER_SOBEL_CENTRE_WEIGHT: f32 = 2.0;
const MOBILE_INNER_SOBEL_NORM: f32 = 0.25;
// Rec. 601 luma on the encoded values: the edges, and which side of an edge is the darker.
const MOBILE_INNER_LUMA = vec3<f32>(0.299, 0.587, 0.114);
// The share of its colour a texel of the line keeps at strength 1.
const MOBILE_INNER_LINE_SHADE: f32 = 0.45;
// The edges' hysteresis: the share of the threshold at which an edge beside a whole one is whole, and below which no
// texel takes a line or contrast.
const MOBILE_INNER_LOW_SHARE: f32 = 0.5;
// The gradient's direction is an axis's when its component along it is over this many times the other
// (1 / tan 22.5°), else a diagonal's: the nearest of the eight neighbours.
const MOBILE_INNER_OCTANT_SLOPE: f32 = 2.4142135;
// A texel is the foot of an edge's dark side when its rise to the lighter neighbour is at least this times its fall
// to the darker one. The foot of a hard step rises just twice what it falls once smoothed, so the ratio is a little
// under 2 (1.5 adds short marks on the daemon's mottled skin and hooves).
const MOBILE_INNER_FOOT_RATIO: f32 = 1.9;
// The contrast at strength 1: the push on each side of an edge is this times the centre's smoothed luma less the
// mean of its two smoothed neighbours along the gradient, softly limited to `MOBILE_INNER_CONTRAST_LIMIT` so that a
// hard edge is not clipped to black and white. The smoothing leaves a hard step of height h a curvature of h / 8 on
// each side.
const MOBILE_INNER_CONTRAST_GAIN: f32 = 12.0;
const MOBILE_INNER_CONTRAST_LIMIT: f32 = 0.3;
const MOBILE_INNER_PAIR_MEAN: f32 = 0.5;

// An interior edge through a fragment: its weight (0 none, 1 whole) and its direction towards the lighter side, the
// nearest of the eight neighbours' to the smoothed luma's gradient.
struct MobileInnerEdge {
    weight: f32,
    across: vec2<i32>,
}

// Whether the frame's interior lines or contrast are drawn: off, the fragment skips their work.
fn mobile_inner_edges_on(frame_filter: MobileFrameFilter) -> bool {
    return frame_filter.inner_lines > 0.0 || frame_filter.inner_contrast > 0.0;
}

fn mobile_inner_luma(encoded: vec3<f32>) -> f32 {
    return dot(encoded, MOBILE_INNER_LUMA);
}

// The line's window: `MOBILE_INNER_LINE_SIDE` taps a side, `MOBILE_INNER_LINE_REACH` steps from the centre to an edge,
// row by row from the north-west. A step is the frame's texel scale, so a 2x frame (SPAN) reads the texels of its
// 1x grid and draws its line as wide as a 1x frame's. Its near taps are the 3x3 about the centre.
const MOBILE_INNER_LINE_SIDE: u32 = 5u;
const MOBILE_INNER_LINE_TAPS: u32 = 25u;
const MOBILE_INNER_LINE_REACH: i32 = 2;
// The smoothing's binomial weights on each axis, 1 2 1 over their sum.
const MOBILE_INNER_SMOOTH_EDGE_WEIGHT: f32 = 0.25;
const MOBILE_INNER_SMOOTH_CENTRE_WEIGHT: f32 = 0.5;

// The line window's taps as they are read, one by one: their lumas smoothed by the binomial 3x3 about each of the
// centre's 3x3, row by row (`top`, `middle`, `bottom`, each west to east), so that no array is indexed by a
// computed tap; the near taps' lowest and highest luma; and whether any tap was on the rim.
struct MobileInnerLineSum {
    top: vec3<f32>,
    middle: vec3<f32>,
    bottom: vec3<f32>,
    near_low: f32,
    near_high: f32,
    rim: bool,
}

// The offset, in steps, of the line window's tap `tap` from its centre.
fn mobile_inner_line_offset(tap: u32) -> vec2<i32> {
    return vec2<i32>(i32(tap % MOBILE_INNER_LINE_SIDE) - MOBILE_INNER_LINE_REACH,
        i32(tap / MOBILE_INNER_LINE_SIDE) - MOBILE_INNER_LINE_REACH);
}

// Whether the tap `offset` steps from the centre is one of the near taps.
fn mobile_inner_line_is_near(offset: vec2<i32>) -> bool {
    return all(abs(offset) <= vec2<i32>(1));
}

// The texels of the line window's step: the frame's texel scale (0, an instance not filled, as 1).
fn mobile_inner_line_step(frame_filter: MobileFrameFilter) -> u32 {
    return max(frame_filter.texel_scale, 1u);
}

// A line window with no tap read yet.
fn mobile_inner_line_start() -> MobileInnerLineSum {
    return MobileInnerLineSum(vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0), 1.0, 0.0, false);
}

// The binomial weights of a tap `offset` steps from the centre on one axis in the smoothed lumas at -1, 0 and 1.
fn mobile_inner_smooth_weights(offset: i32) -> vec3<f32> {
    let apart = vec3<i32>(offset + 1, offset, offset - 1);
    return select(vec3<f32>(0.0), select(vec3<f32>(MOBILE_INNER_SMOOTH_EDGE_WEIGHT),
        vec3<f32>(MOBILE_INNER_SMOOTH_CENTRE_WEIGHT), apart == vec3<i32>(0)), abs(apart) <= vec3<i32>(1));
}

// `sum` with the tap `tap` (straight, linear, before the sharpening) `offset` steps from the centre read in.
fn mobile_inner_line_add(sum_in: MobileInnerLineSum, offset: vec2<i32>, tap: vec4<f32>) -> MobileInnerLineSum {
    var sum = sum_in;
    if (mobile_edge_is_fringe(tap.a)) {
        sum.rim = true;
        return sum;
    }
    let luma = mobile_inner_luma(encode_srgb(tap.rgb));
    let across = mobile_inner_smooth_weights(offset.x) * luma;
    let down = mobile_inner_smooth_weights(offset.y);
    sum.top += down.x * across;
    sum.middle += down.y * across;
    sum.bottom += down.z * across;
    if (mobile_inner_line_is_near(offset)) {
        sum.near_low = min(sum.near_low, luma);
        sum.near_high = max(sum.near_high, luma);
    }
    return sum;
}

// Whether the near taps read into `sum` rule an edge out before the others are read: one on the rim, or their lumas
// spread less than the low share of the threshold. An edge lies beside a step of the texels' own luma, not of the
// smoothed one alone, so that a hard step is lined on its foot and not on the texel past it too, and its contrast
// stays on the texels either side of it.
fn mobile_inner_line_ruled_out(sum: MobileInnerLineSum, frame_filter: MobileFrameFilter) -> bool {
    return sum.rim || sum.near_high - sum.near_low < frame_filter.inner_threshold * MOBILE_INNER_LOW_SHARE;
}

// The smoothed luma `across` (each axis -1, 0 or 1) from the centre.
fn mobile_inner_smooth_at(sum: MobileInnerLineSum, across: vec2<i32>) -> f32 {
    let row = select(select(sum.middle, sum.top, across.y < 0), sum.bottom, across.y > 0);
    return row[across.x + 1];
}

// The interior edge through the centre of the line window read into `sum`, by the frame's threshold: a weight of 0
// where there is none.
fn mobile_inner_edge(sum: MobileInnerLineSum, frame_filter: MobileFrameFilter) -> MobileInnerEdge {
    let none = MobileInnerEdge(0.0, vec2<i32>(0));
    if (mobile_inner_line_ruled_out(sum, frame_filter)) {
        return none;
    }
    let a = sum.top.x;
    let b = sum.top.y;
    let c = sum.top.z;
    let d = sum.middle.x;
    let k = sum.middle.z;
    let g = sum.bottom.x;
    let h = sum.bottom.y;
    let i = sum.bottom.z;
    let gradient = vec2<f32>(c - a + MOBILE_INNER_SOBEL_CENTRE_WEIGHT * (k - d) + i - g,
        g - a + MOBILE_INNER_SOBEL_CENTRE_WEIGHT * (h - b) + i - c) * MOBILE_INNER_SOBEL_NORM;
    let strength = length(gradient);
    let threshold = frame_filter.inner_threshold;
    let low = threshold * MOBILE_INNER_LOW_SHARE;
    if (strength < low) {
        return none;
    }
    // Towards the lighter side: the nearest of the eight neighbours' directions to the gradient's.
    var across = vec2<i32>(sign(gradient));
    let size = abs(gradient);
    if (size.x > size.y * MOBILE_INNER_OCTANT_SLOPE) {
        across.y = 0;
    } else if (size.y > size.x * MOBILE_INNER_OCTANT_SLOPE) {
        across.x = 0;
    }
    // The step across the edge just before and just after the texel along it, towards the lighter side: the rows
    // (columns) beside the texel for an edge along an axis, the half-diagonals beside it for a diagonal one. Both
    // must carry the edge on, so that a fleck makes none.
    var steps: vec2<f32>;
    if (across.y == 0) {
        steps = vec2<f32>(c - a, i - g) * f32(across.x);
    } else if (across.x == 0) {
        steps = vec2<f32>(g - a, i - c) * f32(across.y);
    } else if (across.x == across.y) {
        steps = vec2<f32>(k - b, h - d) * f32(across.x);
    } else {
        steps = vec2<f32>(k - h, b - d) * f32(across.x);
    }
    let support = min(steps.x, steps.y);
    if (support < low) {
        return none;
    }
    // Whole where the edge runs on whole on both sides, else ramping in from the low share of the threshold.
    let weight = select(clamp((strength - low) / (threshold - low), 0.0, 1.0), 1.0, support >= threshold);
    return MobileInnerEdge(weight, across);
}

// The interior line of the edge `edge` through the centre of the line window read into `sum`: its weight, 0 where
// there is none, 1 whole.
fn mobile_inner_line(sum: MobileInnerLineSum, edge: MobileInnerEdge) -> f32 {
    if (edge.weight <= 0.0) {
        return 0.0;
    }
    // The line keeps to the foot of the dark side, where the luma starts to rise, so that it stays a step wide and
    // on the same side of the edge from texel to texel.
    let e = sum.middle.y;
    let rise = mobile_inner_smooth_at(sum, edge.across) - e;
    let fall = e - mobile_inner_smooth_at(sum, -edge.across);
    return select(edge.weight, 0.0, rise < MOBILE_INNER_FOOT_RATIO * fall);
}

// `color` (straight, linear: after the sharpening) with the contrast of the edge `edge` through the centre of the
// line window read into `sum`, by the frame's filter: pushed darker on the edge's dark side, lighter on its light
// side, by the curvature of the smoothed luma across it. The alpha stays.
fn mobile_inner_contrast(color: vec4<f32>, sum: MobileInnerLineSum, edge: MobileInnerEdge,
    frame_filter: MobileFrameFilter) -> vec4<f32> {
    if (edge.weight <= 0.0) {
        return color;
    }
    let mean = (mobile_inner_smooth_at(sum, edge.across) + mobile_inner_smooth_at(sum, -edge.across))
        * MOBILE_INNER_PAIR_MEAN;
    let push = frame_filter.inner_contrast * MOBILE_INNER_CONTRAST_GAIN * edge.weight * (sum.middle.y - mean);
    let encoded = encode_srgb(color.rgb) + vec3<f32>(push / (1.0 + abs(push) / MOBILE_INNER_CONTRAST_LIMIT));
    return vec4<f32>(decode_srgb(clamp(encoded, vec3<f32>(0.0), vec3<f32>(1.0))), color.a);
}

// `color` (straight, linear: after the sharpening) darkened by the interior line of weight `weight` through it, by
// the frame's filter: its own colour scaled, so the hue stays and no neighbour's colour comes in. The alpha stays.
fn mobile_inner_line_shade(color: vec4<f32>, weight: f32, frame_filter: MobileFrameFilter) -> vec4<f32> {
    let shade = 1.0 - frame_filter.inner_lines * weight * (1.0 - MOBILE_INNER_LINE_SHADE);
    return vec4<f32>(decode_srgb(encode_srgb(color.rgb) * shade), color.a);
}
