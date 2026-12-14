// ============================================================================
// art::art_stats — The art sprites' statistics and levels, measured on the GPU as their pages upload (art.rs
//                  ART_STATS_BUFFER and ART_LEVELS_BUFFER, uot-gpu-compute sprite_stats.wgsl) over the texels the
//                  alpha test keeps: their mean colour, their bounding box and the share of it they cover, whether
//                  the sprite has no other texels but empty ones, and the sprite's levels, its copies shrunk by
//                  2^ART_FIRST_LEVEL to 2^ART_LAST_LEVEL.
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

// The colour of level `level` of the sprite of `stats` at `texel` (the sprite's texels from its top left), linear:
// its block's opaque texels' mean, or the sprite's where the block has none; past ART_LAST_LEVEL, the sprite's mean.
fn art_level_color(stats: ArtStats, level: u32, texel: vec2<f32>) -> vec3<f32> {
    if (level > ART_LAST_LEVEL) {
        return stats.mean;
    }
    var start = stats.levels;
    for (var before = ART_FIRST_LEVEL; before < level; before++) {
        let before_size = art_level_size(stats.size, before);
        start += before_size.x * before_size.y;
    }
    let size = art_level_size(stats.size, level);
    let at = min(vec2<u32>(max(texel, vec2<f32>(0.0))) >> vec2<u32>(level), size - 1u);
    let packed = unpack4x8unorm(art_levels[start + at.y * size.x + at.x]);
    return select(stats.mean, decode_srgb(packed.rgb), packed.a > 0.0);
}

// The colour of the sprite of `stats` at `texel` at the level of detail `lod`, from ART_FIRST_LEVEL to one past
// ART_LAST_LEVEL (the mean): the nearest texels of the levels on either side, mixed by its fraction.
fn art_levels_color(stats: ArtStats, texel: vec2<f32>, lod: f32) -> vec3<f32> {
    let level = u32(lod);
    let fraction = lod - f32(level);
    let color = art_level_color(stats, level, texel);
    if (fraction <= 0.0) {
        return color;
    }
    return mix(color, art_level_color(stats, level + 1u, texel), fraction);
}
