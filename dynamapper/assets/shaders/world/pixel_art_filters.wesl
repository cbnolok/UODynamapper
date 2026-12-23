// Pixel-art seam filters for fractional-scale rendering.
//
// These helpers keep texel interiors nearest-like while letting the hardware
// bilinear sampler anti-alias only the seam region. They suit a linear sampler only (land); a nearest atlas takes
// `pixel_art_atlas_nearest_uv` instead.

fn pixel_art_uv_iq(uv: vec2<f32>, texture_size: vec2<f32>) -> vec2<f32> {
    let size = max(texture_size, vec2<f32>(1.0));
    let pixel = uv * size;
    let seam = floor(pixel + vec2<f32>(0.5));
    let width = max(fwidth(pixel), vec2<f32>(0.000001));
    let snapped = seam + clamp((pixel - seam) / width, vec2<f32>(-0.5), vec2<f32>(0.5));
    return snapped / size;
}

// Explicit gradients keep the seam footprint valid inside material-dependent
// branches. Compute the screen derivatives before entering those branches.
fn pixel_art_uv_iq_grad(uv: vec2<f32>, texture_size: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(pixel_art_axis_iq_grad(uv.x, texture_size.x, dx.x, dy.x),
        pixel_art_axis_iq_grad(uv.y, texture_size.y, dx.y, dy.y));
}

// One axis of pixel_art_uv_iq_grad. The axes are made one after the other, not as pairs, so that one's parts are not
// live beside the other's at the UOD-Painterly land shader's peak of registers.
fn pixel_art_axis_iq_grad(uv: f32, texture_size: f32, dx: f32, dy: f32) -> f32 {
    let size = max(texture_size, 1.0);
    let pixel = uv * size;
    let seam = floor(pixel + 0.5);
    let width = max(abs(dx * size) + abs(dy * size), 0.000001);
    let snapped = seam + clamp((pixel - seam) / width, -0.5, 0.5);
    return snapped / size;
}

// The sub-texel steps a nearest tap rounds the texel position to before it takes the texel: the 8 bits of sub-texel
// precision Direct3D requires of texture sampling.
const NEAREST_SUBTEXEL_STEPS: f32 = 256.0;

// The centre of the atlas texel `uv` lies in, kept inside the sprite's rectangle `uv_min`..`uv_max`, for the atlases
// that sample nearest: the art pages and the mobile frames (Bevy's default sampler, `ImagePlugin::default_nearest` in
// app.rs). A seam filter would only move the point inside that texel, and float rounding put it in the neighbouring
// one along texel edges. The texel position is rounded to 1/NEAREST_SUBTEXEL_STEPS of a texel first, as the sampler
// does, so a screen pixel centred on a texel edge (at fractional zooms) takes the same texel, the right or lower one,
// in the draw and in the 1x1 pick pass (art/picking.wesl) whatever the rounding of its interpolated uv; the tap at the
// texel's centre leaves the sampler nothing to round.
fn pixel_art_atlas_nearest_uv(
    uv: vec2<f32>,
    uv_min: vec2<f32>,
    uv_max: vec2<f32>,
    atlas_size: vec2<f32>,
) -> vec2<f32> {
    let first = round(uv_min * atlas_size);
    let last = max(round(uv_max * atlas_size) - vec2<f32>(1.0), first);
    return (clamp(pixel_art_atlas_texel(uv, atlas_size), first, last) + vec2<f32>(0.5)) / atlas_size;
}

// The atlas texel `uv` lies in, its position rounded as pixel_art_atlas_nearest_uv rounds it, before that keeps it
// inside the sprite's rectangle.
fn pixel_art_atlas_texel(uv: vec2<f32>, atlas_size: vec2<f32>) -> vec2<f32> {
    return floor(round(uv * atlas_size * NEAREST_SUBTEXEL_STEPS) / NEAREST_SUBTEXEL_STEPS);
}

// Once a screen pixel spans this many texels of an art or more, along the longer of its screen axes, the nearest texel
// alone speckles: a texel between darker ones (a thatched roof's straw) comes and goes as the view moves. There the
// art's colour is the mean of a box of nearest texels over the pixel (art/atlas_pages.wesl art_page_pixel_art_box),
// as the client's filter takes a box of bilinear taps on a sprite from the same footprint
// (CLIENT_FILTER_MIN_SPRITE_BOX_FOOTPRINT_TEXELS, client_filter.wesl). Classic art spans two texels a pixel at zoom 2,
// the Enhanced art (1.5 times the texels a tile) about zoom 1.33.
const PIXEL_ART_BOX_MIN_FOOTPRINT_TEXELS: f32 = 2.0;
// The nearest texels the box takes along each screen axis: PIXEL_ART_BOX_TAPS_PER_AXIS squared taps in all. Two left
// the Enhanced art, which spans about three texels a pixel short of zoom 4, crawling where the view moves.
const PIXEL_ART_BOX_TAPS_PER_AXIS: u32 = 3u;

// Whether a pixel whose texel position moves by `dx_texels` and `dy_texels` per screen pixel takes the box.
fn pixel_art_box_applies(dx_texels: vec2<f32>, dy_texels: vec2<f32>) -> bool {
    return max(length(dx_texels), length(dy_texels)) >= PIXEL_ART_BOX_MIN_FOOTPRINT_TEXELS;
}

// The box's tap `tap` along one screen axis, as a share of the pixel's footprint along it from the pixel's centre: the
// centres of the footprint's PIXEL_ART_BOX_TAPS_PER_AXIS equal parts. Three taps lie at the centre and a third of the
// footprint either side; two would lie a quarter either side, where the client's box puts its taps
// (CLIENT_FILTER_BOX_TAP_OFFSET, client_filter.wesl).
fn pixel_art_box_tap_offset(tap: u32) -> f32 {
    return (f32(tap) + 0.5) / f32(PIXEL_ART_BOX_TAPS_PER_AXIS) - 0.5;
}

// The box's tap `x`, `y` for a pixel at `uv`: the centre of the atlas texel it reads, inside the sprite's rectangle
// `uv_min`..`uv_max` (pixel_art_atlas_nearest_uv).
fn pixel_art_box_tap_uv(x: u32, y: u32, uv: vec2<f32>, uv_min: vec2<f32>, uv_max: vec2<f32>, uv_dx: vec2<f32>,
    uv_dy: vec2<f32>, atlas_size: vec2<f32>) -> vec2<f32> {
    return pixel_art_atlas_nearest_uv(uv + pixel_art_box_tap_offset(x) * uv_dx + pixel_art_box_tap_offset(y) * uv_dy,
        uv_min, uv_max, atlas_size);
}
