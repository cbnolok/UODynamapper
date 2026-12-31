// ============================================================================
// particle_effects.wesl — the triangles of the Enhanced client's particle effects (render/effects/pass.rs).
//
// An effect stands at its anchor as upright art does: right along the screen, up along the world's height. Its pixels
// are tested against the frame's depth here, as they take an order of their own (`effect_view_z`), and write none.
// They are blended on 8-bit values, on a layer that holds a copy of the frame.
// ============================================================================
import bevy_pbr::render::mesh_view_bindings::view;
import package::shaders::world::common_bindings::SceneFrame;
import package::shaders::world::pixel_art_filters::pixel_art_atlas_texel;
import package::shaders::world::projection::camera_relative_world_to_clip;
import package::shaders::world::srgb::{decode_srgb, encode_srgb};
import package::shaders::world::art::art_bindings::BILLBOARD_RIGHT_XZ;
import package::shaders::world::uo_coords::UO_Z_TO_WORLD_SCALE;
import package::shaders::world::art::depth::{MOBILE_GROUND_TIE_Z, STATIC_FLAG_CAVE_OUTSIDE, cave_lifted_view_z,
    cave_outside_tone, mobile_fragment_view_z, sight_plane_hit, sprite_priority_view_z, upright_depth_anchor,
    view_z_depth};
import package::shaders::world::effects::particle_combine::{EFFECT_ROLE_NONE, EFFECT_STAGE_COUNT, EffectState,
    combine_effect, effect_covers, effect_output, effect_stage_role};

// The depth of the frame's opaque things; of a multisampled one the first sample is read.
@if(!EFFECT_DEPTH_MSAA)
@group(1) @binding(0) var effect_depth: texture_depth_2d;
@if(EFFECT_DEPTH_MSAA)
@group(1) @binding(0) var effect_depth: texture_depth_multisampled_2d;
@group(1) @binding(1) var<storage, read> scene_frame: SceneFrame;
@group(1) @binding(2) var<storage, read> effect_states: array<EffectState>;
@group(1) @binding(3) var effect_sampler: sampler;
// The texture arrays, in the order of TEXTURE_CLASSES in lib/ec-effects/effect-player/src/textures.rs.
@group(1) @binding(4) var effect_bc7_128: texture_2d_array<f32>;
@group(1) @binding(5) var effect_bc7_256: texture_2d_array<f32>;
@group(1) @binding(6) var effect_bc7_512: texture_2d_array<f32>;
@group(1) @binding(7) var effect_bc3_256: texture_2d_array<f32>;
@group(1) @binding(8) var effect_bc1_128: texture_2d_array<f32>;
@group(1) @binding(9) var effect_rgba8_128: texture_2d_array<f32>;
// The Classic client's pictures: EffectFrame::pictures in render/effects/frame.rs.
@group(1) @binding(10) var<storage, read> effect_pictures: array<u32>;

const EFFECT_CLASS_COUNT: u32 = 6u;
// The side of a layer of each array.
const EFFECT_CLASS_SIZES: array<u32, EFFECT_CLASS_COUNT> =
    array<u32, EFFECT_CLASS_COUNT>(128u, 256u, 512u, 256u, 128u, 128u);

// A texture and its addressing: TextureWord in textures.rs, which describes the fields. A class past the arrays is
// white.
const TEXTURE_CLASS_MASK: u32 = 7u;
const TEXTURE_LAYER_SHIFT: u32 = 3u;
const TEXTURE_LAYER_MASK: u32 = 255u;
const TEXTURE_CLAMP_S_BIT: u32 = 1u << 11u;
const TEXTURE_CLAMP_T_BIT: u32 = 1u << 12u;
const TEXTURE_REPEATS_S_SHIFT: u32 = 13u;
const TEXTURE_REPEATS_T_SHIFT: u32 = 16u;
const TEXTURE_REPEATS_MASK: u32 = 7u;
const TEXTURE_LAST_LEVEL_SHIFT: u32 = 19u;
const TEXTURE_LAST_LEVEL_MASK: u32 = 15u;
// The class of a word that names no array but a Classic picture, by the index in `effect_pictures` that it starts at.
const TEXTURE_CLASS_PICTURE: u32 = 6u;
const TEXTURE_PICTURE_START_SHIFT: u32 = 3u;

// The first word of a picture: its width in the lower half, its height in the upper one.
const PICTURE_WIDTH_MASK: u32 = 0xffffu;
const PICTURE_HEIGHT_SHIFT: u32 = 16u;

// The tie level of an effect: over the statics of its priority z in its cell (levels 1 to 8), under the next z.
const EFFECT_TIE_LEVEL: f32 = 8.5;
// How far over the z of the ground an effect that lies on it has its priority z, as a mobile does: over the land, the
// floors and the flat items there, under what stands there.
const EFFECT_GROUND_PRIORITY_Z_OFFSET: f32 = 1.0;
// How many rows of cells lie between the corner of a cell, where the client anchors its effect, and the plane in which
// upright art stands there, and how many the client's line of sight crosses for each world unit that it falls.
const EFFECT_PLANE_ROWS: f32 = 2.0;
const EFFECT_ROWS_PER_WORLD_Y: f32 = 2.0;
// Over how many rows an effect that sinks into the ground fades (`effect_ground_cover`).
const EFFECT_SINK_ROWS: f32 = 3.0;
// EffectCopy flag: a roof or an upper floor lies over the mobile the effect plays on. Its other flags are the statics'
// (art/depth.wesl). Keep in sync with EFFECT_COPY_HAS_CEILING in render/effects/frame.rs.
const EFFECT_COPY_HAS_CEILING: u32 = 1u;

// How many layers of an effect's light lie over each other, about, where it is bright (`cave_outside_cover`): the
// orange sprites of a flame add up to its yellow core.
const CAVE_OUTSIDE_LIGHT_LAYERS: f32 = 2.5;

// Keep in sync with EffectVertex in lib/ec-effects/effect-player/src/flatten.rs.
struct EffectVertex {
    // Right along the plane of upright art and up in world units, from the anchor, and how many rows nearer than it.
    @location(0) position: vec3<f32>,
    // Index in `effect_states`.
    @location(1) state: u32,
    // The texture coordinates of the stages 0 and 1, then 2 and 3.
    @location(2) uv01: vec4<f32>,
    @location(3) uv23: vec4<f32>,
    @location(4) color: vec4<f32>,
}

// Where a copy of an effect stands. Keep in sync with EffectCopy in render/effects/frame.rs.
struct EffectCopy {
    @location(5) anchor: vec3<f32>,
    @location(6) flags: u32,
    // The point upright art there is ordered at, its priority z, and the world height of the ground there.
    @location(7) place: vec4<f32>,
    // The world height and the z of the ceiling over it.
    @location(8) ceiling: vec2<f32>,
    // The map's z span (art/depth.wesl `cave_lifted_view_z`).
    @location(9) cave_lift_z: f32,
}

// What orders the pixels of a copy (`effect_view_z`).
struct EffectOrder {
    // The view z of upright art at the copy's place.
    card_view_z: f32,
    ground_world_y: f32,
    cave_lift_z: f32,
    ceiling: vec2<f32>,
    flags: u32,
}

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_position: vec3<f32>,
    @location(1) uv01: vec4<f32>,
    @location(2) uv23: vec4<f32>,
    @location(3) color: vec4<f32>,
    @location(4) @interpolate(flat) state: u32,
    @location(5) @interpolate(flat) flags: u32,
    // card_view_z, ground_world_y and cave_lift_z of EffectOrder.
    @location(6) @interpolate(flat) order: vec3<f32>,
    @location(7) @interpolate(flat) ceiling: vec2<f32>,
    @location(8) rows_nearer: f32,
}

// The view z of upright art whose `place` is an EffectCopy's, over the statics of its cell and priority z.
fn effect_card_view_z(place: vec4<f32>) -> f32 {
    let depth_anchor = upright_depth_anchor(place.xy, view.world_from_view[2].xyz);
    return sprite_priority_view_z(depth_anchor, place.z, EFFECT_TIE_LEVEL);
}

// The view z of an effect's pixel at `world_position`. An effect spreads over the ground around its item and rises past
// ceilings as a mobile's body does, so the mobiles' rule orders it: below the ground's height it lies on the ground
// that its line of sight meets there, just above it as a mobile's feet do; over a ceiling it lies under what covers
// that ceiling.
fn effect_view_z(world_position: vec3<f32>, order: EffectOrder) -> f32 {
    let ground = sight_plane_hit(world_position, order.ground_world_y + MOBILE_GROUND_TIE_Z * UO_Z_TO_WORLD_SCALE);
    let priority_z = order.ground_world_y / UO_Z_TO_WORLD_SCALE + EFFECT_GROUND_PRIORITY_Z_OFFSET;
    let view_z = mobile_fragment_view_z(world_position, order.card_view_z,
        vec4<f32>(ground.x, priority_z, ground.z, ground.w), (order.flags & EFFECT_COPY_HAS_CEILING) != 0u,
        order.ceiling.x, order.ceiling.y);
    return cave_lifted_view_z(view_z, order.flags, order.cave_lift_z);
}

// How many rows a point at `world_y` in the plane of the effect, `rows_nearer` than its anchor, lies behind the ground
// that covers it in the client's camera; none or fewer over the height of the ground. What the client has behind that
// plane, as half of the drops around a fountain, counts as in it.
fn effect_rows_sunk(world_y: f32, rows_nearer: f32, ground_world_y: f32) -> f32 {
    return EFFECT_ROWS_PER_WORLD_Y * (ground_world_y - world_y) - max(rows_nearer - EFFECT_PLANE_ROWS, 0.0);
}

// How much of an effect's pixel is seen, `rows_sunk` behind the ground. The client's ground hides all of it: the drops
// that run down a waterfall from its crest are longer than the cliff is high. As that cut is a hard edge across the
// fall, they fade out instead.
fn effect_ground_cover(rows_sunk: f32) -> f32 {
    return 1.0 - saturate(rows_sunk / EFFECT_SINK_ROWS);
}

@vertex
fn vertex(vertex: EffectVertex, copy: EffectCopy) -> VertexOutput {
    let offset = vec3<f32>(BILLBOARD_RIGHT_XZ.x * vertex.position.x, vertex.position.y,
        BILLBOARD_RIGHT_XZ.y * vertex.position.x);
    var out: VertexOutput;
    out.clip_position = camera_relative_world_to_clip(copy.anchor, offset);
    out.world_position = copy.anchor + offset;
    out.uv01 = vertex.uv01;
    out.uv23 = vertex.uv23;
    out.color = vertex.color;
    out.state = vertex.state;
    out.flags = copy.flags;
    out.order = vec3<f32>(effect_card_view_z(copy.place), copy.place.w, copy.cave_lift_z);
    out.ceiling = copy.ceiling;
    out.rows_nearer = vertex.position.z;
    return out;
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    // Taken from the neighbouring pixels, so before any pixel is left out.
    let dx01 = dpdx(in.uv01);
    let dy01 = dpdy(in.uv01);
    let dx23 = dpdx(in.uv23);
    let dy23 = dpdy(in.uv23);

    let order = EffectOrder(in.order.x, in.order.y, in.order.z, in.ceiling, in.flags);
    let rows_sunk = effect_rows_sunk(in.world_position.y, in.rows_nearer, order.ground_world_y);
    let ground_cover = effect_ground_cover(rows_sunk);
    let depth = view_z_depth(effect_view_z(in.world_position, order), scene_frame.perspective_depth);
    // Reversed z: what lies nearer has the larger depth.
    if (ground_cover == 0.0 || depth < textureLoad(effect_depth, vec2<i32>(in.clip_position.xy), 0)) {
        discard;
    }

    let state = effect_states[in.state];
    let texels = array<vec4<f32>, EFFECT_STAGE_COUNT>(
        effect_stage_texel(state, 0u, in.uv01.xy, dx01.xy, dy01.xy),
        effect_stage_texel(state, 1u, in.uv01.zw, dx01.zw, dy01.zw),
        effect_stage_texel(state, 2u, in.uv23.xy, dx23.xy, dy23.xy),
        effect_stage_texel(state, 3u, in.uv23.zw, dx23.zw, dy23.zw),
    );
    let color = combine_effect(state.flags, texels, in.color);
    if (!effect_covers(state.flags, color.a)) {
        discard;
    }
    var out = effect_output(state.flags, color);
    // What EffectBlend::Multiply puts out is no colour but a factor of the frame, which has the tone already.
    @if(EFFECT_MULTIPLY) {
        out = mix(vec4<f32>(1.0), out, ground_cover);
    }
    @if(!EFFECT_MULTIPLY) {
        out *= ground_cover;
        if ((in.flags & STATIC_FLAG_CAVE_OUTSIDE) != 0u) {
            return cave_outside_cover(out);
        }
    }
    return out;
}

// What a pixel outside the player's cave puts out in place of `out`, for EffectBlend::Over. The cave tone is one of the
// finished picture, and the ground under the effect has it already. What covers the ground takes the tone too. Light,
// which only adds to the ground, would pile up past the tone's white, layer over layer: here it covers the ground by
// as much as it is bright, in the colour that CAVE_OUTSIDE_LIGHT_LAYERS of it add up to.
fn cave_outside_cover(out: vec4<f32>) -> vec4<f32> {
    let cover = max(out.a, max(out.r, max(out.g, out.b)));
    if (cover == 0.0) {
        return vec4<f32>(0.0);
    }
    let layers = mix(CAVE_OUTSIDE_LIGHT_LAYERS, 1.0, out.a / cover);
    let color = min(out.rgb / cover * layers, vec3<f32>(1.0));
    return vec4<f32>(encode_srgb(cave_outside_tone(decode_srgb(color))) * cover, cover);
}

// The texel of a stage at `uv`, whose derivatives across the screen are `dx` and `dy`.
fn effect_stage_texel(state: EffectState, stage: u32, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> vec4<f32> {
    if (effect_stage_role(state.flags, stage) == EFFECT_ROLE_NONE) {
        return vec4<f32>(1.0);
    }
    return effect_texel(state.stages[stage], uv, dx, dy);
}

// The texture `word` at `uv`, filtered across texels and mip levels.
fn effect_texel(word: u32, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> vec4<f32> {
    let class_index = word & TEXTURE_CLASS_MASK;
    if (class_index == TEXTURE_CLASS_PICTURE) {
        return effect_picture_texel(word >> TEXTURE_PICTURE_START_SHIFT, uv);
    }
    if (class_index >= EFFECT_CLASS_COUNT) {
        return vec4<f32>(1.0);
    }
    let layer = (word >> TEXTURE_LAYER_SHIFT) & TEXTURE_LAYER_MASK;
    let repeats_log2 = (vec2<u32>(word) >> vec2<u32>(TEXTURE_REPEATS_S_SHIFT, TEXTURE_REPEATS_T_SHIFT))
        & vec2<u32>(TEXTURE_REPEATS_MASK);
    let repeats = vec2<f32>(vec2<u32>(1u) << repeats_log2);
    let texels = vec2<f32>(vec2<u32>(EFFECT_CLASS_SIZES[class_index]) >> repeats_log2);

    // The level whose texels are as large as a pixel; none is larger than the texture's own.
    let texels_per_pixel = max(length(dx * texels), length(dy * texels));
    let last_level = f32((word >> TEXTURE_LAST_LEVEL_SHIFT) & TEXTURE_LAST_LEVEL_MASK);
    let level = min(log2(max(texels_per_pixel, 1.0)), last_level);

    let clamped = (vec2<u32>(word) & vec2<u32>(TEXTURE_CLAMP_S_BIT, TEXTURE_CLAMP_T_BIT)) != vec2<u32>(0u);
    if (!any(clamped)) {
        return effect_layer_texel(class_index, layer, uv / repeats, level);
    }
    // The layer wraps, so a coordinate is clamped to the middle of the edge texels, which differ from level to level.
    let finer = floor(level);
    let coarser = ceil(level);
    return mix(
        effect_layer_texel(class_index, layer, clamped_to_edge(uv, clamped, texels, finer) / repeats, finer),
        effect_layer_texel(class_index, layer, clamped_to_edge(uv, clamped, texels, coarser) / repeats, coarser),
        fract(level));
}

// The texel that `uv` lies in of the Classic picture that starts at `start`: it is drawn as the Classic art is, each
// texel a sharp square.
fn effect_picture_texel(start: u32, uv: vec2<f32>) -> vec4<f32> {
    let size_word = effect_pictures[start];
    let size = vec2<u32>(size_word & PICTURE_WIDTH_MASK, size_word >> PICTURE_HEIGHT_SHIFT);
    let position = pixel_art_atlas_texel(uv, vec2<f32>(size));
    let texel = vec2<u32>(clamp(position, vec2<f32>(0.0), vec2<f32>(size - vec2<u32>(1u))));
    return unpack4x8unorm(effect_pictures[start + 1u + texel.y * size.x + texel.x]);
}

// `uv` clamped, along the axes that `clamped` names, to the middle of the edge texels of the mip level `level` of a
// texture of `texels` in level 0.
fn clamped_to_edge(uv: vec2<f32>, clamped: vec2<bool>, texels: vec2<f32>, level: f32) -> vec2<f32> {
    let half_texel = 0.5 * exp2(level) / texels;
    return select(uv, clamp(uv, half_texel, 1.0 - half_texel), clamped);
}

// A layer of the array `class_index` at `uv` of the layer, which wraps.
fn effect_layer_texel(class_index: u32, layer: u32, uv: vec2<f32>, level: f32) -> vec4<f32> {
    switch (class_index) {
        case 0u: { return textureSampleLevel(effect_bc7_128, effect_sampler, uv, layer, level); }
        case 1u: { return textureSampleLevel(effect_bc7_256, effect_sampler, uv, layer, level); }
        case 2u: { return textureSampleLevel(effect_bc7_512, effect_sampler, uv, layer, level); }
        case 3u: { return textureSampleLevel(effect_bc3_256, effect_sampler, uv, layer, level); }
        case 4u: { return textureSampleLevel(effect_bc1_128, effect_sampler, uv, layer, level); }
        default: { return textureSampleLevel(effect_rgba8_128, effect_sampler, uv, layer, level); }
    }
}
