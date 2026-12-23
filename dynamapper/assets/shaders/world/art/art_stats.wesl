// ============================================================================
// art::art_stats — The art sprites' statistics and levels, measured on the GPU as their pages upload (art.rs
//                  ART_STATS_BUFFER and ART_LEVELS_BUFFER, uot-gpu-compute sprite_stats.wgsl) over the texels the
//                  alpha test keeps: their mean colour, their bounding box and the share of it they cover, whether
//                  the sprite has no other texels but empty ones, and the sprite's levels, its copies shrunk by
//                  2^ART_FIRST_LEVEL to 2^ART_LAST_LEVEL. With them, the packed grey masks of the Classic sprites,
//                  and the grey of each of those sprites' level texels.
// ============================================================================

import package::shaders::world::art::art_bindings::{art_stats_records, art_levels};
import package::shaders::world::srgb::decode_srgb;

// `SpriteInstance::art_stats` of an instance without statistics (art.rs ART_STATS_NONE): a mobile, a cell's radar dot.
const ART_STATS_NONE: u32 = 0xffffffffu;
// The vectors of a record (sprite_stats.rs SPRITE_STATS_RECORD_BYTES).
const ART_STATS_RECORD_VECTORS: u32 = 2u;
// The first and last of a sprite's levels (sprite_stats.rs SPRITE_FIRST_LEVEL, SPRITE_LAST_LEVEL): level k is the
// sprite shrunk by 2^k, each texel its block's opaque texels' mean.
const ART_FIRST_LEVEL: u32 = 2u;
const ART_LAST_LEVEL: u32 = 5u;
const ART_SIZE_MASK: u32 = 0xffffu;
const ART_HEIGHT_SHIFT: u32 = 16u;
// A grey mask's word holds the bits of 2^GREY_MASK_WORD_SHIFT texels of a row (udd-assets tex_art_cc.rs
// GREY_MASK_WORD_TEXELS).
const GREY_MASK_WORD_SHIFT: u32 = 5u;

struct ArtStats {
    // The opaque texels' mean colour, alpha-weighted: their premultiplied sum over their alpha, linear.
    mean: vec3<f32>,
    // The share of the box the opaque texels cover: 0 while the sprite is not measured, and for one without any.
    coverage: f32,
    // Their bounding box, in the sprite's 0..1 coordinates (u right, v down).
    box_min: vec2<f32>,
    box_max: vec2<f32>,
    // Where the sprite's levels start in `art_levels`, and its size in texels.
    levels: u32,
    size: vec2<u32>,
}

// The statistics of the record `record` (sprite_stats.wgsl's layout).
fn art_stats(record: u32) -> ArtStats {
    let packed = art_stats_records[record * ART_STATS_RECORD_VECTORS];
    let placement = art_stats_records[record * ART_STATS_RECORD_VECTORS + 1u];
    let red_green = unpack2x16float(packed.x);
    let blue_coverage = unpack2x16float(packed.y);
    return ArtStats(vec3<f32>(red_green, blue_coverage.x), blue_coverage.y, unpack2x16unorm(packed.z),
        unpack2x16unorm(packed.w), placement.x,
        vec2<u32>(placement.y & ART_SIZE_MASK, placement.y >> ART_HEIGHT_SHIFT));
}

// Whether the sprite of the record `record` is a cutout: its every texel passes the alpha test or has alpha 0. False
// while the sprite is not measured.
fn art_stats_cutout(record: u32) -> bool {
    return art_stats_records[record * ART_STATS_RECORD_VECTORS + 1u].z != 0u;
}

// A radar dot's card, as (min, max), in the upright card `local_min`..`local_max` of its art: the art's opaque box
// shrunk about its centre to the area its opaque texels cover, or with `whole_box` the box itself. An art not yet
// measured has an empty card.
fn art_stats_dot_card(stats: ArtStats, local_min: vec2<f32>, local_max: vec2<f32>, whole_box: bool) -> vec4<f32> {
    let centre = 0.5 * (stats.box_min + stats.box_max);
    let shrink = select(sqrt(stats.coverage), 1.0, whole_box && stats.coverage > 0.0);
    let half_size = 0.5 * shrink * (stats.box_max - stats.box_min);
    let box_min = centre - half_size;
    let box_max = centre + half_size;
    // The sprite's v runs down, the card's y up.
    return vec4<f32>(mix(local_min.x, local_max.x, box_min.x), mix(local_max.y, local_min.y, box_max.y),
        mix(local_min.x, local_max.x, box_max.x), mix(local_max.y, local_min.y, box_min.y));
}

// The size of level `level` of a sprite of `size`.
fn art_level_size(size: vec2<u32>, level: u32) -> vec2<u32> {
    return (size + (1u << level) - 1u) >> vec2<u32>(level);
}

// Where level `level` of a sprite of `size` starts among its levels' texels; one past ART_LAST_LEVEL, their number.
fn art_level_start(size: vec2<u32>, level: u32) -> u32 {
    var start = 0u;
    for (var before = ART_FIRST_LEVEL; before < level; before++) {
        let before_size = art_level_size(size, before);
        start += before_size.x * before_size.y;
    }
    return start;
}

// A sprite's levels at a point.
struct ArtLevelColor {
    // The mean colour of the opaque texels there, linear.
    color: vec3<f32>,
    // For a sprite with a grey mask, the grey in that mean (art/grey_filter.wesl); 0 for one without.
    grey: vec2<f32>,
}

// Level `level` of the sprite of `stats` at `texel` (the sprite's texels from its top left): its block's opaque texels,
// or the whole sprite's where the block has none and past ART_LAST_LEVEL. `with_grey`, for a sprite with a grey mask,
// reads their grey too: a word a level texel, after the levels in their order, and the whole sprite's after those
// (sprite_stats.wgsl).
fn art_level_color(stats: ArtStats, level: u32, texel: vec2<f32>, with_grey: bool) -> ArtLevelColor {
    var color = stats.mean;
    var whole_sprite = true;
    var at = 0u;
    if (level <= ART_LAST_LEVEL) {
        let size = art_level_size(stats.size, level);
        let block = min(vec2<u32>(max(texel, vec2<f32>(0.0))) >> vec2<u32>(level), size - 1u);
        at = art_level_start(stats.size, level) + block.y * size.x + block.x;
        let packed = unpack4x8unorm(art_levels[stats.levels + at]);
        if (packed.a > 0.0) {
            color = decode_srgb(packed.rgb);
            whole_sprite = false;
        }
    }
    if (!with_grey) {
        return ArtLevelColor(color, vec2<f32>(0.0));
    }
    let level_texels = art_level_start(stats.size, ART_LAST_LEVEL + 1u);
    let grey = art_levels[stats.levels + level_texels + select(at, level_texels, whole_sprite)];
    return ArtLevelColor(color, unpack2x16unorm(grey));
}

// The sprite of `stats` at `texel` at the level of detail `lod`, from ART_FIRST_LEVEL to one past ART_LAST_LEVEL (the
// whole sprite's): the nearest texels of the levels on either side (art_level_color), mixed by its fraction.
fn art_levels_color(stats: ArtStats, texel: vec2<f32>, lod: f32, with_grey: bool) -> ArtLevelColor {
    let level = u32(lod);
    let fraction = lod - f32(level);
    let near = art_level_color(stats, level, texel, with_grey);
    if (fraction <= 0.0) {
        return near;
    }
    let far = art_level_color(stats, level + 1u, texel, with_grey);
    return ArtLevelColor(mix(near.color, far.color, fraction), mix(near.grey, far.grey, fraction));
}

// A Classic sprite's grey mask, the texels its hue recolours (udd-assets tex_art_cc.rs grey_mask_entry_path): where it
// starts in `art_levels`, 0 for a sprite without one, which its hue recolours whole, and the sprite's size in texels.
struct ArtGreyMask {
    start: u32,
    size: vec2<u32>,
}

// The grey mask of the sprite of the record `record`.
fn art_grey_mask(record: u32) -> ArtGreyMask {
    let placement = art_stats_records[record * ART_STATS_RECORD_VECTORS + 1u];
    return ArtGreyMask(placement.w, vec2<u32>(placement.y & ART_SIZE_MASK, placement.y >> ART_HEIGHT_SHIFT));
}

// 1 where `mask`, that of a sprite with one, has `texel` (of the sprite's, from its top left) grey, 0 elsewhere.
fn art_grey_mask_texel(mask: ArtGreyMask, texel: vec2<i32>) -> f32 {
    let at = vec2<u32>(texel);
    let row_words = art_level_size(mask.size, GREY_MASK_WORD_SHIFT).x;
    let word = art_levels[mask.start + at.y * row_words + (at.x >> GREY_MASK_WORD_SHIFT)];
    return f32(extractBits(word, at.x % (1u << GREY_MASK_WORD_SHIFT), 1u));
}
