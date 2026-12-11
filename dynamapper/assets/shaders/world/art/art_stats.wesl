// ============================================================================
// art::art_stats — The art sprites' statistics, measured on the GPU as their pages upload (art.rs ART_STATS_BUFFER,
//                  uot-gpu-compute sprite_stats.wgsl) over the texels the alpha test keeps: their mean colour, their
//                  bounding box and the share of it they cover.
// ============================================================================

import package::shaders::world::art::art_bindings::art_stats_records;

// `SpriteInstance::art_stats` of an instance without statistics (art.rs ART_STATS_NONE): a mobile, a cell's radar dot.
const ART_STATS_NONE: u32 = 0xffffffffu;

struct ArtStats {
    // The opaque texels' mean colour, alpha-weighted: their premultiplied sum over their alpha, linear.
    mean: vec3<f32>,
    // The share of the box the opaque texels cover: 0 while the sprite is not measured, and for one without any.
    coverage: f32,
    // Their bounding box, in the sprite's 0..1 coordinates (u right, v down).
    box_min: vec2<f32>,
    box_max: vec2<f32>,
}

// The statistics of the record `record` (sprite_stats.wgsl's layout).
fn art_stats(record: u32) -> ArtStats {
    let packed = art_stats_records[record];
    let red_green = unpack2x16float(packed.x);
    let blue_coverage = unpack2x16float(packed.y);
    return ArtStats(vec3<f32>(red_green, blue_coverage.x), blue_coverage.y, unpack2x16unorm(packed.z),
        unpack2x16unorm(packed.w));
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
