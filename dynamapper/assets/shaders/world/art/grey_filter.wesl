// ============================================================================
// art::grey_filter — The filters of a sprite's colour that also tell the grey in it, for the hue of a sprite with a
//                    grey mask (art/art_stats.wesl), which recolours its grey texels alone (art/hue.wesl).
//
// A pixel averages the texels its filter reads, grey and coloured. The grey in it is the sum of the grey ones by the
// same weights: a pair, their red (a grey's every channel), then their share of the pixel's colour. The filters take
// the taps of those they stand for (client_filter.wesl, pixel_art_filters.wesl), and their colour is the same.
// ============================================================================

import package::shaders::world::art::art_stats::{ArtGreyMask, art_grey_mask_texel};
import package::shaders::world::client_filter::{client_bilinear_tap, client_mip_box_tap, client_premultiplied,
    client_sprite_mip_box, client_straight, client_tap_texel, CLIENT_FILTER_BOX_TAPS, CLIENT_TAP_TEXELS};
import package::shaders::world::pixel_art_filters::{pixel_art_box_tap_uv, PIXEL_ART_BOX_TAPS_PER_AXIS};

// A sprite with a grey mask: the atlas layer it lies in, its first texel there, and the mask, which has its size.
struct GreySprite {
    layer: i32,
    origin: vec2<i32>,
    mask: ArtGreyMask,
}

// A colour and the grey in it.
struct GreyedColor {
    color: vec4<f32>,
    grey: vec2<f32>,
}

// The premultiplied `sum` with the sprite's texel `texel`, from its top left, by `weight`.
fn greyed_add(sum: GreyedColor, atlas: texture_2d_array<f32>, sprite: GreySprite, texel: vec2<i32>, weight: f32)
    -> GreyedColor {
    let color = client_premultiplied(textureLoad(atlas, sprite.origin + texel, sprite.layer, 0)) * weight;
    return GreyedColor(sum.color + color, sum.grey + art_grey_mask_texel(sprite.mask, texel) * color.ra);
}

// The premultiplied `sum` as straight alpha (client_straight), its grey by its share of the colour.
fn greyed_straight(sum: GreyedColor) -> GreyedColor {
    let grey = select(sum.grey / sum.color.a, vec2<f32>(0.0), sum.color.a <= 0.0);
    return GreyedColor(client_straight(sum.color), grey);
}

// The box of nearest texels (art/atlas_pages.wesl art_page_pixel_art_box).
fn greyed_pixel_art_box(atlas: texture_2d_array<f32>, sprite: GreySprite, uv: vec2<f32>, uv_min: vec2<f32>,
    uv_max: vec2<f32>, uv_dx: vec2<f32>, uv_dy: vec2<f32>, atlas_size: vec2<f32>) -> GreyedColor {
    let weight = 1.0 / f32(PIXEL_ART_BOX_TAPS_PER_AXIS * PIXEL_ART_BOX_TAPS_PER_AXIS);
    var sum = GreyedColor();
    for (var y = 0u; y < PIXEL_ART_BOX_TAPS_PER_AXIS; y++) {
        for (var x = 0u; x < PIXEL_ART_BOX_TAPS_PER_AXIS; x++) {
            let tap_uv = pixel_art_box_tap_uv(x, y, uv, uv_min, uv_max, uv_dx, uv_dy, atlas_size);
            sum = greyed_add(sum, atlas, sprite, vec2<i32>(tap_uv * atlas_size) - sprite.origin, weight);
        }
    }
    return greyed_straight(sum);
}

// The client's filter (client_filter.wesl client_filtered_rect): one bilinear tap, or the emulated mip box's. `px` and
// its screen derivatives are in texels from the sprite's top left. The texels are summed one at a time by their
// weights, not blended a tap at a time: that keeps the fewest values live, in the art shader's peak of registers.
fn greyed_client_filtered(atlas: texture_2d_array<f32>, sprite: GreySprite, px: vec2<f32>, dx_texels: vec2<f32>,
    dy_texels: vec2<f32>, client_view_scale: f32) -> GreyedColor {
    let box = client_sprite_mip_box(dx_texels, dy_texels, client_view_scale);
    let extent = vec2<i32>(sprite.mask.size);
    let taps = select(1u, CLIENT_FILTER_BOX_TAPS, box.enabled);
    var sum = GreyedColor();
    for (var at = 0u; at < taps; at++) {
        let tap = client_bilinear_tap(select(px, client_mip_box_tap(px, box, at), box.enabled), extent, false);
        for (var index = 0u; index < CLIENT_TAP_TEXELS; index++) {
            let texel = client_tap_texel(tap, index);
            sum = greyed_add(sum, atlas, sprite, texel.texel, texel.weight / f32(taps));
        }
    }
    return greyed_straight(sum);
}
