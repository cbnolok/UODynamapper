import package::shaders::world::texture_data::texture_data_rgb;
import package::shaders::world::ec_item_surface::ec_item_surface_record;

const STATIC_HUE_FLAG_APPLY: u32 = 1u;
const STATIC_HUE_FLAG_EC_SPRITE: u32 = 2u;
const HUE_STRIP_WIDTH: f32 = 256.0;
const HUE_ATLAS_HEIGHT: u32 = 1024u;

fn hue_strip_origin(hue_id: u32) -> vec2<u32> {
    if (hue_id < HUE_ATLAS_HEIGHT) {
        return vec2<u32>(0u, hue_id);
    }

    let adjusted = hue_id - HUE_ATLAS_HEIGHT;
    let column = 1u + (adjusted / HUE_ATLAS_HEIGHT);
    let row = adjusted % HUE_ATLAS_HEIGHT;
    return vec2<u32>(column * u32(HUE_STRIP_WIDTH), row);
}

// Whether the texture has the strip of `hue_id`; a colour whose hue it lacks stays as it is.
fn hue_strip_exists(hue_id: u32, hues: texture_2d<f32>) -> bool {
    let dims = textureDimensions(hues);
    let origin = hue_strip_origin(hue_id);
    return origin.x + u32(HUE_STRIP_WIDTH) <= dims.x && origin.y < dims.y;
}

// The colour a hue gives a texel of the linear `red`. The hue's strip is read at the encoded red, as the clients' (the
// Classic client picks one of the hue's 32 colours by the 5 bits of red its art stores, the Enhanced one's
// UOSprite.psh reads red despite its "luminance" comment): red is 8 times the stored bits, the strip holds the colours
// 8 texels apart and ramps between them, so a filtered or compressed red falls on the ramp.
fn hue_strip_color(red: f32, hue_id: u32, hues: texture_2d<f32>, hues_sampler: sampler) -> vec4<f32> {
    let origin = hue_strip_origin(hue_id);
    let sample_pos = vec2<f32>(f32(origin.x) + texture_data_rgb(vec3<f32>(red)).r * (HUE_STRIP_WIDTH - 1.0) + 0.5,
        f32(origin.y) + 0.5);
    return textureSampleLevel(hues, hues_sampler, sample_pos / vec2<f32>(textureDimensions(hues)), 0.0);
}

// The `grey` of a colour its hue takes whole, by the colour's own red (apply_static_hue).
const HUE_WHOLE: vec2<f32> = vec2<f32>(-1.0, 1.0);
// The grey share from which nothing but grey is left in a colour: half a step under 1 in the 16 bits an art level's has
// (sprite_stats.wgsl).
const HUE_FULL_SHARE: f32 = 1.0 - 0.5 / 65535.0;

// A static's hue on `color`. `grey` is what the hue takes: HUE_WHOLE, or for a Classic item whose hue leaves all but
// its grey texels their colour, the grey in it (art/grey_filter.wesl), the grey texels' mean red times their share of
// the colour, then that share. Those texels, taken off the colour, come back as the hue's colour for their mean, by
// their share; what the others brought stays. So a border of dyed cloth and undyed trim averages the two colours it
// has when it is near, instead of dyeing their mean.
fn apply_static_hue(
    color: vec4<f32>,
    hue_id: u32,
    hue_flags: u32,
    hue_enabled: u32,
    grey: vec2<f32>,
    hues: texture_2d<f32>,
    hues_sampler: sampler,
) -> vec4<f32> {
    if (hue_enabled == 0u || hue_id == 0u || (hue_flags & STATIC_HUE_FLAG_APPLY) == 0u || grey.y <= 0.0
        || !hue_strip_exists(hue_id, hues)) {
        return color;
    }
    let red = select(grey.x / grey.y, color.r, grey.x < 0.0);
    let hue = hue_strip_color(red, hue_id, hues, hues_sampler);
    let kept = select(max(color.rgb - grey.x, vec3<f32>(0.0)), vec3<f32>(0.0), grey.y >= HUE_FULL_SHARE);
    return vec4<f32>(kept + grey.y * hue.rgb, color.a * mix(1.0, hue.a, grey.y));
}

fn ec_sprite_mask_load(atlas: texture_2d_array<f32>, lookup: texture_2d<u32>,
                       header: vec4<u32>, pixel: vec2<i32>) -> f32 {
    let extent = vec2<u32>(header.w & 65535u, header.w >> 16u);
    let local = vec2<u32>(clamp(pixel, vec2<i32>(0), vec2<i32>(extent) - vec2<i32>(1)));
    let block = local / 256u;
    let source = ec_item_surface_record(lookup, header.x + block.y * header.z + block.x);
    return textureLoad(atlas, vec2<i32>(source.yz + local % 256u), i32(source.x), 0).a;
}

fn ec_sprite_mask(atlas: texture_2d_array<f32>, lookup: texture_2d<u32>,
                  header: vec4<u32>, uv: vec2<f32>, linear: bool) -> f32 {
    let extent = vec2<f32>(f32(header.w & 65535u), f32(header.w >> 16u));
    let pixel = clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0)) * extent;
    if (!linear) { return ec_sprite_mask_load(atlas, lookup, header, vec2<i32>(floor(pixel))); }
    // Explicit bounded taps preserve native alpha across packed-block seams,
    // including masks/crops larger than one auxiliary layer.
    let first = vec2<i32>(floor(pixel - vec2<f32>(0.5)));
    let weight = fract(pixel - vec2<f32>(0.5));
    let north = mix(ec_sprite_mask_load(atlas, lookup, header, first),
        ec_sprite_mask_load(atlas, lookup, header, first + vec2<i32>(1, 0)), weight.x);
    let south = mix(ec_sprite_mask_load(atlas, lookup, header, first + vec2<i32>(0, 1)),
        ec_sprite_mask_load(atlas, lookup, header, first + vec2<i32>(1)), weight.x);
    return mix(north, south, weight.y);
}

fn apply_ec_sprite_hue(color: vec4<f32>, hue_id: u32, header: vec4<u32>, uv: vec2<f32>,
    hues: texture_2d<f32>, hues_sampler: sampler, atlas: texture_2d_array<f32>,
    lookup: texture_2d<u32>, linear: bool) -> vec4<f32> {
    var coverage = 1.0;
    if ((header.y & 512u) != 0u) {
        if (header.x == 0u) { return color; } // Declared source unavailable: retain authored art.
        coverage = ec_sprite_mask(atlas, lookup, header, uv, linear);
    }
    if (coverage == 0.0 || !hue_strip_exists(hue_id, hues)) {
        return color;
    }
    let hue = hue_strip_color(color.r, hue_id, hues, hues_sampler);
    return mix(color, vec4<f32>(hue.rgb, color.a * hue.a), coverage);
}
