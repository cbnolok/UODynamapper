// ============================================================================
// art::bindings — Uniform struct definitions, GPU resource bindings, and
//                compile-time constants shared by all art shader modules.
// ============================================================================

import package::shaders::world::common_bindings::{SceneUniform, SceneFrame, GlobalLightingUniforms, LandEffectsUniform};
import package::shaders::world::uo_coords::UO_Z_TO_WORLD_SCALE;

struct SpriteInstance {
    world_x: f32,
    world_z: f32,
    world_y: f32,
    // The page's layer in its atlas (art/atlas_pages.wesl), with the static's animation (art/item_frames.wesl).
    layer: u32,
    // Six small fields (static_batches.rs `SpriteInstanceBits`), read through the sprite_* functions below.
    packed: u32,
    base_world_y: f32,
    uv_min: vec2<f32>,
    uv_max: vec2<f32>,
    local_min: vec2<f32>,
    local_max: vec2<f32>,
    tile_x: f32,
    tile_y: f32,
    priority_z_units: f32,
    // Tiledata flags: bit 0 = is_wet (animated water UV distortion).
    // Bit 1 = static/map surface blend; bits 2..9 = NW,N,NE,W,E,SW,S,SE neighbors.
    // Bit 10 = the KR client grunges the static (STATIC_FLAG_CLIENT_GRUNGE, client_grunge.wesl).
    // Bit 27 = the grunged static is architecture (STATIC_FLAG_CLIENT_GRUNGE_FADES, CLIENT_GRUNGE_PLANTS_KEEP_FULL).
    is_wet_flags: u32,
    texture_stretch: f32,
    material_item_id: u32,
    // The KR client's static shadow (client_shadow.wesl): the caster's height in UO z units above the ground or
    // surface below it.
    client_shadow_height: f32,
    // The record of the art's statistics in art_stats (art/art_stats.wesl), or ART_STATS_NONE.
    art_stats: u32,
    // The KR client's base point on the ground, world x and z, for the client grunge (client_grunge.wesl).
    client_grunge_anchor: vec2<f32>,
    // The static local lights at the quad's corners (unit quad corner (x, z) at index x + 2 z), RGBA8 packed for
    // unpack4x8unorm; the vertex shader picks its corner's and the rasterizer interpolates them.
    local_light_corners: array<u32, 4>,
    color_rgba: vec4<f32>,
}

// The frame an animated item shows (item_frames.rs `ItemFrame`; keep in sync): what it replaces of its statics'
// instances (art/item_frames.wesl).
struct ItemFrame {
    layer: u32,
    art_stats: u32,
    material_item_id: u32,
    texture_stretch: f32,
    uv_min: vec2<f32>,
    uv_max: vec2<f32>,
    local_min: vec2<f32>,
    local_max: vec2<f32>,
}

// SpriteInstance.packed: each field at its shift, in its width of bits, one after another from bit 0
// (static_batches.rs SPRITE_PACKED_*; keep in sync).
const SPRITE_PACKED_HUE_ID_SHIFT: u32 = 0u;
const SPRITE_PACKED_HUE_ID_BITS: u32 = 16u;
const SPRITE_PACKED_SORT_BIAS_ORDINAL_SHIFT: u32 = 16u;
const SPRITE_PACKED_SORT_BIAS_ORDINAL_BITS: u32 = 4u;
const SPRITE_PACKED_DEPTH_CLASS_SHIFT: u32 = 20u;
const SPRITE_PACKED_DEPTH_CLASS_BITS: u32 = 3u;
const SPRITE_PACKED_FLAT_QUAD_SHIFT: u32 = 23u;
const SPRITE_PACKED_FLAT_QUAD_BITS: u32 = 2u;
const SPRITE_PACKED_HUE_FLAGS_SHIFT: u32 = 25u;
const SPRITE_PACKED_HUE_FLAGS_BITS: u32 = 2u;
const SPRITE_PACKED_CLIENT_SHADOW_FLAGS_SHIFT: u32 = 27u;
const SPRITE_PACKED_CLIENT_SHADOW_FLAGS_BITS: u32 = 2u;

// The static's hue, 0 for none.
fn sprite_hue_id(inst: SpriteInstance) -> u32 {
    return extractBits(inst.packed, SPRITE_PACKED_HUE_ID_SHIFT, SPRITE_PACKED_HUE_ID_BITS);
}

// The draw order's tie level (art/depth.wesl): 1..8 for an upright sprite, 0 for a flat quad.
fn sprite_sort_bias_ordinal(inst: SpriteInstance) -> u32 {
    return extractBits(inst.packed, SPRITE_PACKED_SORT_BIAS_ORDINAL_SHIFT, SPRITE_PACKED_SORT_BIAS_ORDINAL_BITS);
}

// The static's DEPTH_CLASS_*.
fn sprite_depth_class(inst: SpriteInstance) -> u32 {
    return extractBits(inst.packed, SPRITE_PACKED_DEPTH_CLASS_SHIFT, SPRITE_PACKED_DEPTH_CLASS_BITS);
}

// Flat-quad flag: 1 = lay flat in the XZ plane (CC surface-like water statics),
// 2 = axis-aligned EC surface, 3 = authored EC camera quad, 0 = billboard.
// Branched on in main.wesl vertex.
fn sprite_flat_quad(inst: SpriteInstance) -> u32 {
    return extractBits(inst.packed, SPRITE_PACKED_FLAT_QUAD_SHIFT, SPRITE_PACKED_FLAT_QUAD_BITS);
}

// STATIC_HUE_FLAG_* bits (hue.wesl).
fn sprite_hue_flags(inst: SpriteInstance) -> u32 {
    return extractBits(inst.packed, SPRITE_PACKED_HUE_FLAGS_SHIFT, SPRITE_PACKED_HUE_FLAGS_BITS);
}

// The KR client's static shadow: CLIENT_SHADOW_FLAG_* bits (client_shadow.wesl).
fn sprite_client_shadow_flags(inst: SpriteInstance) -> u32 {
    return extractBits(inst.packed, SPRITE_PACKED_CLIENT_SHADOW_FLAGS_SHIFT, SPRITE_PACKED_CLIENT_SHADOW_FLAGS_BITS);
}

// A mobile frame's crossfade (`FrameCrossfade`, render/mobiles/in_between.rs), in the 0..1 coordinates of an atlas
// page. While the frames blend, the card holds both and the sprite's uv_min..uv_max span it in the first frame's
// coordinates; the next frame lies next_uv_offset from them, on page next_layer (another page than the sprite's in a
// RIFE sequence that spans pages). Each frame shows inside its own rectangle (art/mobile_frames.wesl). A weight of 0
// draws the sprite's frame alone.
struct FrameCrossfade {
    frame_uv_min: vec2<f32>,
    frame_uv_max: vec2<f32>,
    next_uv_min: vec2<f32>,
    next_uv_max: vec2<f32>,
    next_uv_offset: vec2<f32>,
    next_weight: f32,
    next_layer: u32,
}

// The roof or upper floor drawn over a mobile (`MobileCeiling`, render/mobiles/ceiling.rs; art/depth.wesl
// mobile_fragment_view_z): its z, when `present` is not 0. With the clip on (art/mobile_ground.wesl
// mobile_ceiling_clips), `dim` is not 0: the first of its `dim` x `dim` cells about the mobile (`first_cell`) and the
// word of `mobile_ground_words` where their bits start, along x then y, 1 where the ceiling is drawn (`cells`).
struct MobileCeiling {
    z: f32,
    present: u32,
    first_cell: vec2<i32>,
    dim: u32,
    cells: u32,
    _pad: vec2<u32>,
}

// The ground around a mobile (`MobileGroundHeader`, render/mobiles/ground.rs; art/mobile_ground.wesl): the first of
// its `dim` x `dim` cells (`first_cell`), as many as its frames reach, the z its rises are counted from, its flags
// (read, and whether its floors' art reaches past their cells), and the words of `mobile_ground_words` where its cells'
// codes start, along x then y: 4 bits a cell, 8 a word, the rise of the land at the cell's top corner and of the
// Background floors on it (`cells`); 8 bits a cell, 4 a word, how far under the mobile's z the lowest priority z of
// the statics standing on it lies (`standing`).
struct MobileGroundHeader {
    first_cell: vec2<i32>,
    base_z: f32,
    flags: u32,
    dim: u32,
    cells: u32,
    standing: u32,
    _pad: u32,
}

// A mobile frame's filter (`MobileFrameFilter`, render/mobiles/sharpening.rs; runtime_specs/mobiles/Sharpening.kdl):
// its body's CAS strength before the style's `effects.mobile_sharpening` (art/mobile_sharpen.wesl), the share of it
// the rim takes, the edge treatments (art/mobile_edges.wesl) and the interior lines and contrast at the strong colour
// edges inside the body (art/mobile_inner_edges.wesl), each off at 0. With an outline the card is
// `padding_texels` larger than the frame on each side, and the taps outside the frame read transparent; the outline
// reaches as far past the silhouette (1, or 2 on an upscaled frame by the outline width setting).
struct MobileFrameFilter {
    sharpening: f32,
    fringe_sharpening: f32,
    alpha_contrast: f32,
    alpha_midpoint: f32,
    contour: f32,
    // sRGB-encoded, for unpack4x8unorm.
    contour_color: u32,
    outline: f32,
    padding_texels: u32,
    inner_lines: f32,
    inner_contrast: f32,
    inner_threshold: f32,
    // The texels of the frame to an art pixel: 1, or the upscale's factor on an upscaled frame.
    texel_scale: u32,
}

// A mobile frame's instance (`MobileSpriteInstance`, render/mobiles/draw.rs): a sprite, its crossfade, the ceiling
// over it, the ground around it and its filter.
struct MobileSpriteInstance {
    sprite: SpriteInstance,
    crossfade: FrameCrossfade,
    ceiling: MobileCeiling,
    ground: MobileGroundHeader,
    frame_filter: MobileFrameFilter,
}

struct SpriteParams {
    render_mode: u32,
    alpha_cutoff: f32,
    pass_mode: u32,
    hue_enabled: u32,
    map_width_tiles: f32,
    map_height_tiles: f32,
    _pad_sp: vec2<u32>,
}

@group(3) @binding(100) var art_atlas_sampler: sampler;
@group(3) @binding(101) var art_atlas: texture_2d_array<f32>;
@if(!MOBILE_FRAMES)
@group(3) @binding(102) var<storage, read> instances: array<SpriteInstance>;
// The mobiles' pipelines read their instances with the crossfades (`MOBILE_FRAMES_SHADER_DEF`, statics_draw.rs).
@if(MOBILE_FRAMES)
@group(3) @binding(102) var<storage, read> mobile_instances: array<MobileSpriteInstance>;
@group(3) @binding(103) var<uniform> sprite_params: SpriteParams;
// The Enhanced pages' atlas, beside the Classic pages' `art_atlas` (art/atlas_pages.wesl).
@group(3) @binding(104) var art_atlas_enhanced: texture_2d_array<f32>;
@group(3) @binding(105) var<uniform> scene: SceneUniform;
@group(3) @binding(106) var<uniform> effects: LandEffectsUniform;
@group(3) @binding(107) var<uniform> global_light: GlobalLightingUniforms;
@group(3) @binding(108) var hue_sampler: sampler;
@group(3) @binding(109) var hue_texture: texture_2d<f32>;
@group(3) @binding(110) var visual_grunge_texture: texture_2d<f32>;
@group(3) @binding(111) var item_surface_atlas: texture_2d_array<f32>;
@group(3) @binding(112) var item_surface_lookup: texture_2d<u32>;
@group(3) @binding(113) var item_surface_sampler: sampler;
@group(3) @binding(114) var client_grunge_texture: texture_2d<f32>;
@group(3) @binding(115) var client_grunge_sampler: sampler;
// The codes of the cells of the mobiles' grounds and the bits of the cells of their ceilings, each mobile's from
// where its `MobileGroundHeader` and its `MobileCeiling` say (render/mobiles/draw.rs `sys_draw_mobiles`).
@if(MOBILE_FRAMES)
@group(3) @binding(116) var<storage, read> mobile_ground_words: array<u32>;
// The frames the statics' animated items show, a record each (item_frames.rs ITEM_FRAMES_BUFFER).
@if(!MOBILE_FRAMES)
@group(3) @binding(116) var<storage, read> item_frames: array<ItemFrame>;
// The art sprites' statistics, a record each (art/art_stats.wesl, art.rs ART_STATS_BUFFER).
@group(3) @binding(117) var<storage, read> art_stats_records: array<vec4<u32>>;
// The art sprites' levels, where their records say (art/art_stats.wesl, art.rs ART_LEVELS_BUFFER).
@group(3) @binding(118) var<storage, read> art_levels: array<u32>;
// The scene's values of the frame, one buffer for the land, art and ground materials (mesh_material.rs
// SCENE_FRAME_BUFFER).
@group(3) @binding(119) var<storage, read> scene_frame: SceneFrame;
// UOD-Painterly's grunge field, the land's (postprocess/grunge.wesl, mesh_material.rs GRUNGE_FIELD_IMAGE): repeating,
// bilinear.
@group(3) @binding(120) var grunge_field_texture: texture_2d<f32>;
@group(3) @binding(121) var grunge_field_sampler: sampler;

// Constants
const INV_SQRT_2: f32 = 0.70710678118;
const BILLBOARD_RIGHT_XZ: vec2<f32> = vec2<f32>(INV_SQRT_2, -INV_SQRT_2);
// In-plane ground direction perpendicular to BILLBOARD_RIGHT_XZ, pointing down-screen
// (increasing camera depth). Together with BILLBOARD_RIGHT_XZ it forms the diagonal basis that
// lays a CC surface-like water static flat as an on-screen diamond matching the projected
// terrain cell, undoing the isometric diamond baked into the sprite's pixels (see main.wesl).
const FLAT_QUAD_FORWARD_XZ: vec2<f32> = vec2<f32>(INV_SQRT_2, INV_SQRT_2);
const HEIGHT_SCALE: f32 = UO_Z_TO_WORLD_SCALE;
const DEPTH_CLASS_REGULAR: u32 = 0u;
const DEPTH_CLASS_BACKGROUND: u32 = 1u;
const DEPTH_CLASS_FOLIAGE: u32 = 2u;
const DEPTH_CLASS_ROOF: u32 = 3u;
const DEPTH_CLASS_SURFACE_LIKE_FLOOR: u32 = 4u;
const PASS_MODE_OPAQUE: u32 = 0u;
const PASS_MODE_TRANSPARENT: u32 = 1u;
const PASS_MODE_SHADOW: u32 = 2u;
// The KR client's static shadow into the shadow buffer S, the main target's alpha (client_shadow.wesl).
const PASS_MODE_CLIENT_SHADOW: u32 = 3u;
