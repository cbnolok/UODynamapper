// ============================================================================
// Bevy PBR WGSL — Terrain entry point (Three modes: 0 Classic, 1 Enhanced, 2 KR-like)
//
//  - Mode 0: "2D Classic"   — faithful brightness model, vertex/Gouraud.
//  - Mode 1: "2D Enhanced"  — per-fragment, subtle improvements.
//  - Mode 2: "KR-like"      — painterly: warm key, cool ambient/fill, vibrant grading.
//
// This file contains ONLY the @vertex and @fragment entry points.
// All helpers live in the co-located module files and are pulled in via import.
//  https://wgmath.rs/docs/user_guides/wgcore/shaders_composition/
// ============================================================================

import bevy_pbr::render::{
  forward_io::Vertex,
  mesh_functions,
  mesh_view_bindings::{globals, view},
};

// ---- Land shader modules (package asset-path imports for on-demand loading) ----
import package::shaders::world::common_bindings::{
  SceneUniform, LandEffectsUniform, GlobalLightingUniforms
};
import package::shaders::world::land::land_bindings::{
  TileUniform, AtlasParams, LandLightingUniforms,
  tex_small_sampler, tex_small, tex_big, tile_meta_atlas,
  land_page_atlas, land_page_lookup,
  visual_grunge_texture, grunge_field_texture, grunge_field_sampler,
  ATLAS, scene, scene_frame, effects, global_light, land_light, land_cell_covered,
  TERRAIN_SHADING_CLIENT_PER_VERTEX, TERRAIN_FLAG_BUMP_ENVIRONMENT,
  LAND_SHADING_MODE, LAND_TEXTURE_FILTER, LAND_CC_TRANSITIONS, LAND_EC_TRANSITIONS, LAND_LINEAR_FILTERING, LAND_BLUR,
  LAND_NORMAL_MAPS, LAND_SHARPENING, LAND_GRUNGE, LAND_CHEAP_PATH
};
import package::shaders::world::land::atlas::{atlas_read_meta, atlas_read_height, atlas_read_z, atlas_read_z_near,
  atlas_read_terrain_flags, chunk_edge_blend_factor, atlas_block_texel, atlas_block_tile_texel, atlas_read_block_height,
  atlas_read_block_z, atlas_texel_terrain_flags, land_pass_cell};
import package::shaders::world::art::depth::{cell_priority_view_z, view_z_depth, cave_lift, cave_outside_tone,
  LAND_PRIORITY_Z_OFFSET};
import package::shaders::world::land::noise::{hash, fbm_billow, domain_warp};
import package::shaders::world::land::normals::{get_geometric_normal_local, get_bicubic_normal, get_bent_normal, client_vertex_terrain_shade};
import package::shaders::world::land::bump::{land_derived_bump_tilt, land_bump_light_ratio};
import package::shaders::postprocess::color_grading::{grade_color_vibrant};
import package::shaders::postprocess::global_lighting::{apply_global_lighting_rgb};
import package::shaders::postprocess::grunge::{apply_kr_shadow_aware_land_grunge, apply_texture_visual_grunge,
  apply_visual_grunge_value, grunge_value, visual_grunge_uv};
import package::shaders::postprocess::kr_color_wash::apply_kr_color_wash;
import package::shaders::postprocess::tonemapping::{tonemap_with_curve};
import package::shaders::world::land::sampling::{
  LandGradients, ec_tile_gradients, ec_world_uv,
  ec_material_has_liquid_normal,
  sample_ec_bump_environment,
  sample_tile_albedo,
  sample_tile_albedo_filtered,
  sample_tile_albedo_grad,
  sample_ec_material_albedo,
  apply_sharpening, blurred_albedo,
  classic_land_art_is_present,
  sample_classic_land_art,
  LAND_SOURCE_NODRAW,
};
import package::shaders::world::client_filter::TEXTURE_FILTER_CLIENT_BILINEAR;
import package::shaders::world::land::shading::{
  shade_mode0_classic_vertex,
  shade_mode1_enhanced_fragment,
  shade_mode2_kr_fragment,
  static_light_decal,
};
import package::shaders::world::effects::surface_effects::{apply_water_animation, water_flat_wrapped_lambert};
import package::shaders::world::ec_liquid::{sample_ec_liquid, ec_liquid_world_uv, ec_liquid_footprint,
  ec_liquid_level_gradient};
import package::shaders::world::ec_liquid_camera::ec_liquid_camera_reflection_uv;
import package::shaders::world::texture_data::texture_color_rgb;
import package::shaders::world::srgb::{encode_srgb, decode_srgb};
import package::shaders::world::uo_coords::UO_Z_TO_WORLD_SCALE;
import package::shaders::world::land::coverage::{EcTerrainStack, EcTerrainCache, EcTerrainLayer, ec_coverage_params, ec_terrain_cache, ec_cache_layer, ec_stack_layer, ec_cache_grime_mask, ec_terrain_stack_uncached, ec_terrain_single_cache, ec_single_layer, ec_layer_tile, EC_STACK_MAX_ZOOM};
import package::shaders::world::land::liquid_bank::{ec_liquid_bank, ec_bank_vertex};
import package::shaders::world::land::cc_transitions::{blend_cc_terrain_transitions, cc_transition_dry_material};
import package::shaders::world::projection::{camera_relative_world_to_clip, world_view_direction,
  SCREEN_SNAP_SUBPIXELS};

import package::shaders::world::land::transitions::{
  ec_transition_neighbor_weight, ec_transition_diagonal_weight,
  ec_transition_materials_compatible, ec_transition_boundary_weight, terrain_never_blends, TERRAIN_FLAG_NEVER_BLENDS,
  ec_transition_boundary_weight_from_mask,
};

// ============================================================================
// Vertex shader
//  - Displaces the flat grid by per-tile height from the atlas.
//  - Computes the normal (geometric or bicubic), optionally bent.
//  - For Classic mode (0) pre-bakes the Lambert term into uv_b.x (Gouraud).
// ============================================================================

const TERRAIN_FLAG_REVIEWED_LIQUID: u32 = 0x4u;
// The land of the player's cave's mouth (tile_atlas.rs TERRAIN_SHADER_FLAG_PLAYER_CAVE): drawn whole, not darkened.
const TERRAIN_FLAG_PLAYER_CAVE: u32 = 0x1u;
// The quad side, in cells, of the full-detail land mesh, the only one whose depth the vertex stage bounds (`vertex`).
const LAND_FULL_DETAIL_QUAD_CELLS: i32 = 1;
// How far inside the map's east and south edges, in cells, a fragment on them is taken (`shade_fragment`): the cell
// past the edge holds nothing, so it was black, and a row nearer than the edge cell's water static, so it was drawn
// over it.
const LAND_MAP_EDGE_INSET_CELLS: f32 = 1.0 / 256.0;
// How a fragment of a coarser land mesh finds the full-detail surface along its line of sight
// (`land_full_detail_point`): it stays where it lies within the tolerance of the surface, in z. Else it steps onto the
// plane of the full-detail triangle under it, up to this many times, while its line of sight closes on that plane by at
// least this fraction of its rise; a step that lands on that triangle lands on the surface. Failing that, it reaches
// for the surface's other side up to this many times, first by its miss and at least the first reach, in z, each reach
// that many times farther, then walks the stretch between down from its top over up to this many edges of the
// full-detail triangles, stepping over an edge it lies on by this many cells. A slope rising toward the camera nearly
// as fast as the line of sight, the seabed's under the statics' sea, 10 z a cell against 11, closes too slowly for the
// steps and needs ten times its miss. The line of sight crosses at most 3 edges a cell, a column, a row and a
// diagonal; a reach of 16 z, 1.5 cells, fewer than 6.
const LAND_FULL_DETAIL_POINT_TOLERANCE_Z: f32 = 0.125;
const LAND_FULL_DETAIL_POINT_PLANE_STEPS: u32 = 2u;
const LAND_FULL_DETAIL_POINT_MIN_CLOSING: f32 = 0.25;
const LAND_FULL_DETAIL_POINT_FIRST_REACH_Z: f32 = 1.0;
const LAND_FULL_DETAIL_POINT_REACH_GROWTH: f32 = 4.0;
const LAND_FULL_DETAIL_POINT_REACHES: u32 = 3u;
const LAND_FULL_DETAIL_POINT_WALK_EDGES: u32 = 12u;
const LAND_FULL_DETAIL_POINT_WALK_EDGE_CELLS: f32 = 1.0 / 1024.0;
// How near the edge of its full-detail triangle on the screen, in pixels, a coarser mesh's fragment checks the edge
// as the full-detail mesh draws it, its corners rounded to the subpixels of projection.wesl SCREEN_SNAP_SUBPIXELS, half
// a subpixel each way at most, as the statics' are (`land_full_detail_pixel_point`); and how far past the edge, in
// cells, it then moves into the triangle across.
const LAND_FULL_DETAIL_SNAP_TIE_PIXELS: f32 = 1.0 / 32.0;
const LAND_FULL_DETAIL_SNAP_TIE_CROSS_CELLS: f32 = 1.0 / 256.0;
// How far, in cells, the full-detail triangles around a land vertex reach each way: the cell on each side of it
// (`land_depth_bound_view_z`).
const LAND_TRIANGLES_CELL_REACH: i32 = 1;
// How much farther a liquid bank may bring their fragments: it moves a vertex on reviewed liquid by at most a quarter
// cell in x and z (liquid_bank.wesl ec_bank_vertex), into the next cell at most.
const LAND_BANK_CELL_REACH: i32 = 1;
// How much nearer, in view z, the land vertex's depth bound lies than the nearest depth it bounds
// (`land_depth_bound_view_z`). It covers three roundings, each well under 1e-2:
// - A fragment's world position rounding past its triangle's far edge, into a cell the vertex does not bound. There
//   the vertex's weight is about 1e-3 (the position's units in the last place near x 7000), on a gap of at most 3 view
//   z (a row and the 10-bit z's whole span).
// - The vertex and fragment stages computing the same cell's view z apart.
// - The depth itself.
const LAND_DEPTH_BOUND_VIEW_Z_MARGIN: f32 = 1.0 / 32.0;
// How opaque the black opening of the player's cave's mouth is (`cave_mouth_opening`), drawn by the cave mouth veil
// (terrain/cave_mouth_veil.rs) over what lies behind it, the cave's floor or the land outside.
const CAVE_MOUTH_OPENING_OPACITY: f32 = 0.65;
// The veil's darkness key (`cave_mouth_veil_opacity`), over the linear luminance of the land's own texture: black up to
// the first, the opening's opacity; rock from the second, opaque. The Classic texmaps of the cave exit frames
// (0x1D3-0x1DA, 0x7EC-0x7F1, 0x834-0x839, 0x8C1-0x8C6) paint their opening at most 0.0044 (black, or the darkest
// 5-bit grey) and their rock from 0.02, almost no texel between; the Enhanced and Kingdom Reborn frames, and the black
// land, are all black.
const CAVE_MOUTH_KEY_BLACK_LUMINANCE: f32 = 0.006;
const CAVE_MOUTH_KEY_ROCK_LUMINANCE: f32 = 0.02;
const CAVE_MOUTH_KEY_LUMA_WEIGHTS: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);
// The linear luminance of the land's texture at the fragment, as `shade_land` last sampled it, before any lighting:
// the cave mouth veil's darkness key.
var<private> land_albedo_luminance: f32 = 0.0;
// The world units a screen pixel spans on the level water the fragment shows (ec_liquid.wesl ec_liquid_footprint), as
// `land_color` measured it before any branch, for the water's detail.
var<private> land_liquid_footprint: f32 = 0.0;
// SceneUniform::cave_mouth_veil of the veil's backdrop (terrain/cave_mouth_veil.rs BACKDROP_SHADER_MODE), which draws
// the opening black behind all else, so that where nothing lies behind the opening it shows black, not the clear colour.
const CAVE_MOUTH_BACKDROP_MODE: f32 = 2.0;
// The far plane's depth (reversed z): the backdrop lies behind all else.
const CAVE_MOUTH_BACKDROP_DEPTH: f32 = 0.0;
// The near plane's depth (reversed z): the depth bound of the land meshes coarser than full detail (`vertex`).
const LAND_NEAREST_DEPTH: f32 = 1.0;
// The vertex normal where no stage reads it (`vertex`, land_reads_surface_normal).
const LAND_UNREAD_SURFACE_NORMAL: vec3<f32> = vec3<f32>(0.0, 1.0, 0.0);
// How far into the opening, in tiles, its black fades in from nothing at its border with the land around it, so that
// the opening has no straight edge.
const CAVE_MOUTH_FEATHER_TILES: f32 = 0.5;
// The opening's black, like a tunnel's: this opaque toward the cave's interior, below the z-view's land cut
// (SceneUniform::land_max_z), and this opaque toward the outside, above it, over CAVE_MOUTH_TUNNEL_Z_SPAN z either side
// of the cut. CAVE_MOUTH_OPENING_OPACITY is the black at the cut.
const CAVE_MOUTH_TUNNEL_INSIDE_OPACITY: f32 = 0.35;
const CAVE_MOUTH_TUNNEL_OUTSIDE_OPACITY: f32 = 0.9;
const CAVE_MOUTH_TUNNEL_Z_SPAN: f32 = 12.0;
// A land cut at or above this z, over any world z (uocf world_z WORLD_Z_MAX), is no cut (LAND_NO_Z_LIMIT). The z view
// drops a cut over all of the map's land (z_view.rs `sys_update_z_view_limit`), so on a map within the client files'
// z a cut from 128 up is none, as it is to the land.
const CAVE_MOUTH_UNCUT_Z: f32 = 512.0;
const EC_TERRAIN_TRANSITION_BASE_WEIGHT: f32 = 0.35;
// compose_land's passes: the lead (taken whole) and the second, before the EC coverage layers above the lead's.
const LAND_LEAD_PASS: u32 = 0u;
const LAND_SECOND_PASS: u32 = 1u;
const LAND_FIXED_PASS_COUNT: u32 = 2u;
// What compose_land's passes keep of the stack and of its liquid's bank, packed in one value (`land_passes`): kept
// apart, its parts were live through the whole pass loop, beside the land pixel shader's peak of registers
// (docs/agent_notes/shader_compile_progress.md, "The land pipeline's registers, again"). From the low bits: the stack's
// first layer drawn, the liquid's layer, the bank's cell from the fragment's, x and y, each LAND_PASSES_BANK_REACH above
// its value, and the number of passes, on top so that the loop can compare it in place (`land_passes_has`). A stack
// holds EC_CACHE_MAX_LAYERS layers at most, so an index or a count fits LAND_PASSES_INDEX_BITS.
const LAND_PASSES_INDEX_BITS: u32 = 5u;
const LAND_PASSES_LIQUID_SHIFT: u32 = LAND_PASSES_INDEX_BITS;
const LAND_PASSES_BANK_SHIFT: u32 = LAND_PASSES_LIQUID_SHIFT + LAND_PASSES_INDEX_BITS;
const LAND_PASSES_BANK_BITS: u32 = 3u;
const LAND_PASSES_COUNT_SHIFT: u32 = LAND_PASSES_BANK_SHIFT + 2u * LAND_PASSES_BANK_BITS;
// ec_liquid_bank looks for a bank in the 4 x 4 cells around the fragment's: two cells away at most.
const LAND_PASSES_BANK_REACH: i32 = 2;
// The liquid's layer in a stack without liquid: no layer has this index.
const LAND_NO_LAYER: u32 = (1u << LAND_PASSES_INDEX_BITS) - 1u;

// A pass's grime mask rides on its tile's terrain flags, above them, rather than as one more value live through the
// pass's texture taps: the eight neighbours the cache marked (ec_transition_boundary_weight_from_mask), or
// LAND_GRIME_UNCACHED for a pass the cache says nothing of, which reads its neighbours.
const LAND_PASS_GRIME_SHIFT: u32 = 16u;
const LAND_GRIME_UNCACHED: u32 = 256u;

fn land_passes(first: u32, pass_count: u32, liquid_layer: u32, bank_offset: vec2<i32>) -> u32 {
  let bank = vec2<u32>(bank_offset + vec2<i32>(LAND_PASSES_BANK_REACH));
  return first | (pass_count << LAND_PASSES_COUNT_SHIFT) | (liquid_layer << LAND_PASSES_LIQUID_SHIFT)
    | ((bank.x | (bank.y << LAND_PASSES_BANK_BITS)) << LAND_PASSES_BANK_SHIFT);
}

fn land_passes_first(passes: u32) -> u32 {
  return extractBits(passes, 0u, LAND_PASSES_INDEX_BITS);
}

// Whether pass `index` is one of them: their number, the top bits, is above it whatever the bits below. Unpacked, the
// number was one more value live through the passes.
fn land_passes_has(passes: u32, index: u32) -> bool {
  return passes >= (index + 1u) << LAND_PASSES_COUNT_SHIFT;
}

fn land_passes_liquid_layer(passes: u32) -> u32 {
  return extractBits(passes, LAND_PASSES_LIQUID_SHIFT, LAND_PASSES_INDEX_BITS);
}

fn land_passes_bank_offset(passes: u32) -> vec2<i32> {
  return vec2<i32>(
    i32(extractBits(passes, LAND_PASSES_BANK_SHIFT, LAND_PASSES_BANK_BITS)),
    i32(extractBits(passes, LAND_PASSES_BANK_SHIFT + LAND_PASSES_BANK_BITS, LAND_PASSES_BANK_BITS)),
  ) - vec2<i32>(LAND_PASSES_BANK_REACH);
}

// The neighbours blend_ec_terrain_transitions blends in, in its order: the four edge neighbours (west, east, north,
// south), then the four diagonal ones (northwest, northeast, southwest, southeast).
const EC_TERRAIN_TRANSITION_NEIGHBOR_COUNT: u32 = 8u;
const EC_TERRAIN_TRANSITION_EDGE_NEIGHBOR_COUNT: u32 = 4u;
const EC_TERRAIN_TRANSITION_NEIGHBOR_OFFSETS: array<vec2<i32>, 8> = array<vec2<i32>, 8>(
  vec2<i32>(-1, 0), vec2<i32>(1, 0), vec2<i32>(0, -1), vec2<i32>(0, 1),
  vec2<i32>(-1, -1), vec2<i32>(1, -1), vec2<i32>(-1, 1), vec2<i32>(1, 1),
);
// The cells of the KR material micro-contrast's grain along a world tile's edge (apply_kr_material_micro_contrast).
const KR_MATERIAL_GRAIN_CELLS_PER_TILE: f32 = 2.7;

fn land_cell_is_flat(world_tile: vec2<i32>, tile_height: f32) -> bool {
  let epsilon = 0.0001;
  return abs(atlas_read_height(world_tile.x + 1, world_tile.y) - tile_height) <= epsilon
    && abs(atlas_read_height(world_tile.x, world_tile.y + 1) - tile_height) <= epsilon
    && abs(atlas_read_height(world_tile.x + 1, world_tile.y + 1) - tile_height) <= epsilon;
}

fn apply_kr_liquid_material_response(color: vec3<f32>,
                                     base_albedo: vec3<f32>,
                                     world_pos: vec3<f32>,
                                     Nw: vec3<f32>,
                                     V: vec3<f32>,
                                     L: vec3<f32>,
                                     tile: TileUniform,
                                     specular_strength: f32,
                                     enable_water: u32) -> vec3<f32> {
  let is_liquid = tile.is_wet == 1u || (tile.terrain_flags & TERRAIN_FLAG_REVIEWED_LIQUID) != 0u;
  if (specular_strength <= 0.0001) {
    return color;
  }

  let N = normalize(Nw);
  let view_dir = normalize(V);
  let light_dir = normalize(L);
  let H = normalize(view_dir + light_dir);
  let view_glance = pow(max(1.0 - dot(N, view_dir), 0.0), 2.0);
  let sun_glint = pow(max(dot(N, H), 0.0), 22.0);
  let phase_time = select(0.0, globals.time * 1.35, enable_water == 1u);
  let ripple = 0.72 + 0.28 * sin(dot(world_pos.xz, vec2<f32>(1.7, 2.3)) + phase_time);

  let luma = dot(base_albedo, vec3<f32>(0.2126, 0.7152, 0.0722));
  let max_channel = max(base_albedo.r, max(base_albedo.g, base_albedo.b));
  let min_channel = min(base_albedo.r, min(base_albedo.g, base_albedo.b));
  let chroma = max_channel - min_channel;
  let warm_liquid = clamp(base_albedo.r - max(base_albedo.g, base_albedo.b), 0.0, 1.0);
  let lava_like = select(0.0, smoothstep(0.04, 0.22, warm_liquid) * smoothstep(0.18, 0.55, chroma), is_liquid);
  let swamp_like = select(0.0, smoothstep(0.02, 0.16, base_albedo.g - max(base_albedo.r, base_albedo.b)) * (1.0 - smoothstep(0.32, 0.58, luma)), is_liquid);
  let water_like = select(0.0, clamp(1.0 - max(lava_like, swamp_like), 0.0, 1.0), is_liquid);
  let ice_snow_like = (1.0 - select(0.0, 1.0, is_liquid)) * smoothstep(0.52, 0.84, luma) * (1.0 - smoothstep(0.20, 0.46, chroma)) * smoothstep(-0.06, 0.14, base_albedo.b - base_albedo.r);
  let strength = clamp(specular_strength, 0.0, 0.25);

  let water_response = (sun_glint * 0.52 + view_glance * 0.20) * ripple * water_like;
  let lava_response = (0.18 + sun_glint * 0.24 + view_glance * 0.08) * lava_like;
  let swamp_response = (sun_glint * 0.22 + view_glance * 0.08) * ripple * swamp_like;
  let ice_response = (sun_glint * 0.20 + view_glance * 0.30) * ice_snow_like;

  var out_color = color;
  out_color += vec3<f32>(0.70, 0.92, 1.04) * water_response * strength;
  out_color += vec3<f32>(1.16, 0.42, 0.16) * lava_response * strength;
  out_color += vec3<f32>(0.38, 0.56, 0.44) * swamp_response * strength * 0.55;
  out_color += vec3<f32>(0.82, 0.96, 1.08) * ice_response * strength * 0.75;
  return out_color;
}

fn ec_transition_neighbor_color(
  current_tile: TileUniform,
  neighbor_tile: TileUniform,
  world_xz: vec2<f32>,
  weight: f32,
  world_gradients: LandGradients,
) -> vec4<f32> {
  // A neighbour that does not blend weighs 0 and adds nothing (black, rather than the tile's own colour, which would
  // then stay live through the neighbour loop).
  // Black land's texture blends into no neighbour.
  if (neighbor_tile.texture_size != 2u || terrain_never_blends(neighbor_tile)) {
    return vec4<f32>(0.0);
  }

  if (!ec_transition_materials_compatible(current_tile, neighbor_tile)) {
    return vec4<f32>(0.0);
  }

  if (neighbor_tile.texture_payload == current_tile.texture_payload) {
    return vec4<f32>(0.0);
  }

  if (neighbor_tile.texture_extent.x == 0u || neighbor_tile.texture_extent.y == 0u) {
    return vec4<f32>(0.0);
  }

  return vec4<f32>(sample_ec_material_albedo(world_xz, neighbor_tile, world_gradients, 0.0), weight);
}

fn apply_kr_transition_grime(
  color: vec3<f32>,
  current_tile: TileUniform,
  world_tile: vec2<i32>,
  uv_in_tile: vec2<f32>,
  world_xz: vec2<f32>,
  strength: f32,
  grime_mask: u32,
) -> vec3<f32> {
  var boundary: f32;
  if (grime_mask < LAND_GRIME_UNCACHED) {
    boundary = ec_transition_boundary_weight_from_mask(current_tile, uv_in_tile, grime_mask);
  } else {
    boundary = ec_transition_boundary_weight(current_tile, world_tile, uv_in_tile);
  }
  let grime_strength = clamp(strength, 0.0, 1.0);
  if (boundary <= 0.0001 || grime_strength <= 0.0001) {
    return color;
  }

  let breakup = 0.78 + 0.22 * hash(floor(world_xz * 2.0));
  let amount = boundary * grime_strength * breakup;
  return mix(color, color * vec3<f32>(0.74, 0.70, 0.60), amount * 0.32);
}

fn apply_kr_material_micro_contrast(
  color: vec3<f32>,
  tile: TileUniform,
  world_xz: vec2<f32>,
  strength: f32,
) -> vec3<f32> {
  let material_strength = clamp(strength, 0.0, 1.5);
  let is_liquid = tile.is_wet == 1u || (tile.terrain_flags & TERRAIN_FLAG_REVIEWED_LIQUID) != 0u;
  if (material_strength <= 0.0001 || is_liquid) {
    return color;
  }

  let luma = dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
  let max_channel = max(color.r, max(color.g, color.b));
  let min_channel = min(color.r, min(color.g, color.b));
  let chroma = max_channel - min_channel;
  let green_bias = clamp(color.g - max(color.r, color.b), 0.0, 1.0);
  let cool_bright = smoothstep(0.58, 0.90, luma) * smoothstep(0.00, 0.16, color.b - color.r);
  let foliage_like = smoothstep(0.03, 0.18, green_bias) * smoothstep(0.10, 0.42, chroma);
  let stone_like = (1.0 - foliage_like) * (1.0 - cool_bright) * (1.0 - smoothstep(0.46, 0.82, chroma));
  let material_mask = clamp(cool_bright * 0.75 + foliage_like * 0.55 + stone_like * 0.42, 0.0, 1.0);
  if (material_mask <= 0.0001) {
    return color;
  }

  // The grain cell's hash from the world position alone: the tile's texture payload, its former salt, is the texmap
  // array's cache layer for Classic land under an EC-layout source, so the grain moved with residency (2026-11-16).
  let grain = hash(floor(world_xz * KR_MATERIAL_GRAIN_CELLS_PER_TILE));
  let contrast = 1.0 + material_strength * material_mask * (0.045 + (grain - 0.5) * 0.025);
  let saturated = vec3<f32>(luma) + (color - vec3<f32>(luma)) * (1.0 + material_strength * material_mask * 0.06);
  let shaped = vec3<f32>(luma) + (saturated - vec3<f32>(luma)) * contrast;
  return max(shaped, vec3<f32>(0.0));
}

// The KR relief's two shadows at a tile of height center_height, from its four neighbours' heights read once: x, the
// contact shadow, where a neighbour stands above the tile and covers it; y, the cliff bank's, where a steep step lies
// beside it, on a slope or its unlit side.
fn kr_relief_shadows(world_tile: vec2<i32>, center_height: f32, Nw: vec3<f32>, L: vec3<f32>, strength: f32) -> vec2<f32> {
  let relief_strength = clamp(strength, 0.0, 1.5);
  if (relief_strength <= 0.0001) {
    return vec2<f32>(0.0);
  }

  // The 3 x 3 tiles around world_tile walk the page table once (atlas_block_texel).
  let origin = world_tile - vec2<i32>(1);
  let block_texel = atlas_block_texel(origin, vec2<u32>(2u));
  let west = atlas_read_block_height(block_texel, origin, vec2<i32>(0, 1));
  let east = atlas_read_block_height(block_texel, origin, vec2<i32>(2, 1));
  let north = atlas_read_block_height(block_texel, origin, vec2<i32>(1, 0));
  let south = atlas_read_block_height(block_texel, origin, vec2<i32>(1, 2));
  let max_height = max(max(west, east), max(north, south));
  let cover_height = max_height - center_height;
  let contact = smoothstep(0.04, 0.55, max(cover_height, 0.0)) * relief_strength;

  let min_height = min(min(west, east), min(north, south));
  let height_range = max(max_height - min_height, 0.0);
  let height_step = max(max_height - center_height, center_height - min_height);
  let steep_height = smoothstep(0.18, 0.95, height_range) * smoothstep(0.08, 0.62, height_step);
  let slope_steepness = smoothstep(0.12, 0.55, 1.0 - normalize(Nw).y);
  let unlit_side = 1.0 - smoothstep(0.18, 0.72, max(dot(normalize(Nw), normalize(L)), 0.0));
  let bank = steep_height * (0.35 + 0.65 * max(slope_steepness, unlit_side)) * relief_strength;
  return vec2<f32>(contact, bank);
}

fn blend_ec_terrain_transitions(
  base_color: vec3<f32>,
  current_tile: TileUniform,
  world_point: vec2<f32>,
  uv_in_tile: vec2<f32>,
  world_gradients: LandGradients,
) -> vec3<f32> {
  // Black land draws alone, no neighbour's texture blended into it.
  if (current_tile.texture_size != 2u || terrain_never_blends(current_tile)) {
    return base_color;
  }

  var accum = base_color * EC_TERRAIN_TRANSITION_BASE_WEIGHT;
  var total_weight = EC_TERRAIN_TRANSITION_BASE_WEIGHT;

  // One call site in a loop, not eight: NIR/ACO inline a function at every call site, and the eight inlined
  // neighbour material samples made the land pixel shader about 26,000 instructions (and 7 s of a cold RADV compile)
  // larger. Keep the loop; don't unroll it or sample a neighbour from a second call site
  // (docs/agent_notes/shader_compile_progress.md, "The land pipeline: shade_land inlined ten times").
  for (var index = 0u; index < EC_TERRAIN_TRANSITION_NEIGHBOR_COUNT; index++) {
    let offset = EC_TERRAIN_TRANSITION_NEIGHBOR_OFFSETS[index];
    var weight: f32;
    if (index < EC_TERRAIN_TRANSITION_EDGE_NEIGHBOR_COUNT) {
      weight = ec_transition_neighbor_weight(offset, uv_in_tile);
    } else {
      weight = ec_transition_diagonal_weight(offset, uv_in_tile);
    }
    // A neighbour without weight adds nothing, so its tile is not read. The cell is taken under that condition too: the
    // compilers move what every turn of a loop computes before the loop, where it would be live through the sample.
    var neighbor = vec4<f32>(0.0);
    if (weight > 0.0) {
      let neighbor_cell = land_pass_cell(world_point) + offset;
      neighbor = ec_transition_neighbor_color(
        current_tile,
        atlas_read_meta(neighbor_cell.x, neighbor_cell.y),
        world_point,
        weight,
        world_gradients,
      );
    }
    accum += neighbor.rgb * neighbor.a;
    total_weight += neighbor.a;
  }

  return accum / max(total_weight, 0.0001);
}

// The land's vertex output: the fields of Bevy's VertexOutput (forward_io) the land reads, and its depth cell.
struct LandVertexOutput {
  @builtin(position) position: vec4<f32>,
  // Centroid: under MSAA a pixel on a triangle's edge is shaded once for the samples the triangle covers, and at the
  // pixel's centre that point can lie outside the triangle, in the next cell. The fragment takes its cell, its height
  // and its depth from this position (`shade_fragment`), so a land triangle shaded there drew the next cell's colour at
  // the next cell's depth over its own samples: where the next cell is a row nearer, that depth beat the water static
  // of the triangle's own cell along the cell's edge, a line of the seabed along the water tiles.
  // At the centroid the point lies inside the covered samples. Without MSAA it is the pixel's centre.
  @location(0) @interpolate(perspective, centroid) world_position: vec4<f32>,
  @location(1) world_normal: vec3<f32>,
  @location(2) uv: vec2<f32>,
  @location(3) uv_b: vec2<f32>,
  @location(6) @interpolate(flat) instance_index: u32,
  // The cell whose (x, y) corner the vertex is and its average z (land_cell_average_z). Flat, from each triangle's
  // first vertex: the quad's (x, y) corner (setup_base_mesh.rs), so a fragment of that cell reads its average z here
  // instead of the atlas (`shade_fragment`).
  @location(7) @interpolate(flat) depth_cell: vec3<i32>,
}

@vertex
fn vertex(in: Vertex, @builtin(vertex_index) vertex_index: u32) -> LandVertexOutput {
  var out: LandVertexOutput;

  let shading_mode: u32 = LAND_SHADING_MODE;
  let normal_mode:  u32 = effects.normal_mode;
  let enable_bent:  u32 = land_light.enable_bent;

  // Apply mesh local_to_world ON THE FLAT GRID FIRST to get actual world tile coords.
  // We need the world-space XZ before adding height so atlas_read_height works correctly.
  let world_from_local = mesh_functions::get_world_from_local(in.instance_index);
  var flat_local_pos = in.position;
  flat_local_pos.y = 0.0;
  var flat_world_pos = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(flat_local_pos, 1.0));
  // A chunk may cross the map's east or south edge. Its vertices past the edge are taken back to it: a quad across the
  // edge ends there, and the quads past it have no area.
  let past_edge = max(flat_world_pos.xz - vec2<f32>(ATLAS.map_cells), vec2<f32>(0.0));
  flat_world_pos -= vec4<f32>(past_edge.x, 0.0, past_edge.y, 0.0);

  let wx = i32(round(flat_world_pos.x));
  let wz = i32(round(flat_world_pos.z));
  let bank_vertex = ec_bank_vertex(vec2<i32>(wx, wz), atlas_read_meta(wx, wz));

  var final_world_pos = flat_world_pos;
  // Keep the visible mountain face's authored crust contact fixed. Relax only
  // inset corners where the rising bank faces away from the camera.
  let relax_corner = smoothstep(0.0, 0.1, dot(bank_vertex.xz, view.world_from_view[2].xz));
  final_world_pos += vec4<f32>(bank_vertex.x * relax_corner, bank_vertex.y, bank_vertex.z * relax_corner, 0.0);

  out.world_position = final_world_pos;
  let local_world_pos = world_from_local * vec4<f32>(flat_local_pos, 0.0) - vec4<f32>(past_edge.x, 0.0, past_edge.y, 0.0);
  out.position = camera_relative_world_to_clip(world_from_local[3].xyz,
      local_world_pos.xyz + vec3<f32>(bank_vertex.x * relax_corner, bank_vertex.y, bank_vertex.z * relax_corner));
  // The depth is the draw order's (art/depth.wesl), the cell's in the fragment (`shade_fragment`). A corner of the
  // player's cave's mouth land is lifted toward the camera with the cave's statics (art/depth.wesl cave_lifted_view_z),
  // so the rock over the opening covers the cave floor behind it as it does without the cut. The lift, in view z, rides
  // in world_position.w, which nothing else reads, and the rasteriser blends it across the triangle.
  var land_view_z_lift = 0.0;
  // The cells around the vertex and its own cell's corners walk the page table once (atlas_block_texel).
  let corner_origin = vec2<i32>(wx - 1, wz - 1);
  let corner_block_texel = atlas_block_texel(corner_origin, vec2<u32>(2u));
  let corner_flags = atlas_texel_terrain_flags(atlas_block_tile_texel(corner_block_texel, corner_origin, vec2<i32>(1, 1)))
    | atlas_texel_terrain_flags(atlas_block_tile_texel(corner_block_texel, corner_origin, vec2<i32>(0, 1)))
    | atlas_texel_terrain_flags(atlas_block_tile_texel(corner_block_texel, corner_origin, vec2<i32>(1, 0)))
    | atlas_texel_terrain_flags(atlas_block_tile_texel(corner_block_texel, corner_origin, vec2<i32>(0, 0)));
  if ((corner_flags & TERRAIN_FLAG_PLAYER_CAVE) != 0u) {
    land_view_z_lift = cave_lift(scene.cave_lift_z);
  }
  out.world_position.w = land_view_z_lift;
  out.depth_cell = vec3<i32>(wx, wz, land_block_cell_average_z(corner_block_texel, corner_origin, vec2<i32>(1, 1)));
  // The clip z carries a bound of that depth instead of the vertex's own: never farther than any fragment of the
  // triangles around the vertex writes, so the fragment entry may declare its depth no nearer (`fragment`) and the
  // GPU rejects the land behind the opaque statics, drawn before it, unshaded. The coarser meshes of the far zooms,
  // whose triangles span too many cells to read, take the near plane: their land is always shaded, as before. A
  // vertex past the near plane keeps its own clip z and is clipped as before. The mesh's quad side, in cells, rides
  // in its UV_1's x (setup_base_mesh.rs `grid_mesh`).
  var bound_depth = LAND_NEAREST_DEPTH;
  if (i32(round(in.uv_b.x)) == LAND_FULL_DETAIL_QUAD_CELLS) {
    bound_depth = view_z_depth(land_depth_bound_view_z(vec2<i32>(wx, wz)) + LAND_DEPTH_BOUND_VIEW_Z_MARGIN,
      scene_frame.perspective_depth);
  }
  out.position.z = select(bound_depth * out.position.w, out.position.z, out.position.z > out.position.w);
  // Terrain albedo uses world coordinates; use the otherwise unused UV varying
  // for the original vertex-generated liquid reflection coordinates.
  out.uv = ec_liquid_camera_reflection_uv(final_world_pos.xyz, scene.ec_reflection_camera_distance, scene_frame.render_zoom);
  out.instance_index = in.instance_index;

  // The normal is Classic's vertex Lambert's (below) and the fragment's surface normal's base. Where the fragment
  // reads none (land_reads_surface_normal), it is left up, unread: its height reads are skipped.
  var Nw = LAND_UNREAD_SURFACE_NORMAL;
  if (shading_mode == 0u || land_reads_surface_normal()) {
    // Base geometric normal (fast central-difference)
    let geometric_normal_local = get_geometric_normal_local(out.world_position.xyz);
    Nw = mesh_functions::mesh_normal_local_to_world(geometric_normal_local, in.instance_index);

    // Optional smooth/bicubic normal with edge blend to avoid inter-chunk seams
    if (normal_mode == 1u) {
      let smooth_local = get_bicubic_normal(out.world_position.xyz);
      let smooth_world = mesh_functions::mesh_normal_local_to_world(smooth_local, in.instance_index);
      let blend_edge = chunk_edge_blend_factor(out.world_position.x, out.world_position.z);
      Nw = normalize(mix(smooth_world, Nw, blend_edge));
    }

    // Optional bent normal (same occlusion-proxy logic reused in fragment path)
    if (enable_bent == 1u) {
      Nw = get_bent_normal(out.world_position.xyz, Nw);
    }
  }

  out.world_normal = Nw;

  // Classic vertex path: pre-compute Lambert in uv_b.x using the final Nw. The mesh's quad side rides on in uv_b.y, to
  // the fragment (`shade_fragment`).
  out.uv_b = vec2<f32>(0.0, in.uv_b.x);
  if (shading_mode == 0u) {
    out.uv_b.x = max(dot(normalize(Nw), scene.light_direction), 0.0);
  }

  return out;
}

// ============================================================================
// Fragment shader
// ============================================================================

// Whether shade_land reads the surface normal (land_surface_normal). Classic lighting uses the vertex Lambert, and the
// clients' per-vertex grey (TERRAIN_SHADING_CLIENT_PER_VERTEX, Enhanced's and KR-like's) its own corner normals, not a
// fragment normal; the normal maps' bump reads it under the per-vertex grey. Only KR-profile shadow weathering
// consumes it when those controls are combined.
fn land_reads_surface_normal() -> bool {
  let shadow_grunge = LAND_GRUNGE && effects.post_process_profile == 2u
    && clamp(effects.grunge_strength, 0.0, 1.0) > 0.0001;
  let client_light = LAND_SHADING_MODE == 0u
    || (land_light.terrain_shading_model == TERRAIN_SHADING_CLIENT_PER_VERTEX && !LAND_NORMAL_MAPS);
  return shadow_grunge || !client_light;
}

// Geometry is shared by every material in the ownership stack. Keep its
// height reconstruction outside the per-layer shading calls.
fn land_surface_normal(in: LandVertexOutput) -> vec3<f32> {
  if (!land_reads_surface_normal()) {
    return in.world_normal;
  }
  var normal_mode = effects.normal_mode;
  var enable_bent = land_light.enable_bent;
  if (scene_frame.render_zoom > 10.0) { normal_mode = 0u; } // geometric normals only (skip bicubic 4×4 kernel)
  if (scene_frame.render_zoom > 20.0) { enable_bent = 0u; } // skip bent normals (4 extra height reads)
  var Nw = normalize(in.world_normal);
  if (normal_mode == 1u) {
    let smooth_local = get_bicubic_normal(in.world_position.xyz);
    let smooth_world = mesh_functions::mesh_normal_local_to_world(smooth_local, in.instance_index);
    let blend_edge = chunk_edge_blend_factor(in.world_position.x, in.world_position.z);
    Nw = normalize(mix(smooth_world, Nw, blend_edge));
  }
  if (enable_bent == 1u) {
    Nw = get_bent_normal(in.world_position.xyz, Nw);
  }
  return Nw;
}

// The clients' per-vertex terrain grey, computed once per fragment for every
// material layer. 1 when the per-pixel model shades the land. Classic's is the vertex Lambert the vertex stage leaves
// in uv_b.x, taken here rather than in shade_land so that one value is live through the passes instead of two.
fn land_client_shade(in: LandVertexOutput) -> f32 {
  if (LAND_SHADING_MODE == 0u) {
    return in.uv_b.x;
  }
  if (land_light.terrain_shading_model != TERRAIN_SHADING_CLIENT_PER_VERTEX) {
    return 1.0;
  }
  return client_vertex_terrain_shade(in.world_position.xyz, scene.light_direction);
}

// Whether the zoom-adaptive cheap path skips this pixel's expensive shading (shade_land): a checkerboard of pixels, or
// all but one pixel of every 2x2 quad. Decided once per fragment, so that the pixel position is not live through the
// passes.
fn land_cheap_path(in: LandVertexOutput) -> bool {
  let adaptive = clamp(scene.adaptive_zoom_simplification, 0.0, 1.0);
  var use_cheap_path = false;
  if (LAND_CHEAP_PATH && adaptive > 0.001) {
    let px = i32(in.position.x);
    let py = i32(in.position.y);
    var skip_expensive = false;

    if (adaptive < 0.5) {
      // 50% checkerboard keep-rate.
      skip_expensive = ((px + py) & 1) != 0;
    } else {
      // ~25% keep-rate: only one pixel every 2×2 quad keeps full shading.
      skip_expensive = ((px & 1) != 0) || ((py & 1) != 0);
    }

    if (skip_expensive) {
      use_cheap_path = true;
    }
  }
  return use_cheap_path;
}

// The uv a tile's texture is sampled at, from the fragment's uv in its tile (`uv_in_tile`, water-distorted on wet
// tiles).
// For Enhanced Client (EC) land textures (texture_size == 2), the texture is
// NOT mapped one-to-one per tile.  EC textures tile across multiple world tiles
// using world-space coordinates divided by a stretch factor derived from the
// texture's pixel width (stretch = texture_extent.x / CC_TILE_PX = 44 px).
// Classic Client textures (size 0/1) still use the per-tile uv_in_tile.
// Water-distorted uv_in_tile is intentionally preserved for CC/wet tiles;
// EC wet tiles use distorted world UVs so the wave effect is consistent.
fn land_sample_uv(in: LandVertexOutput, uv_in_tile: vec2<f32>, tile: TileUniform) -> vec2<f32> {
  var sample_uv = uv_in_tile;
  if (tile.texture_size == 2u) {
    // Compute world-space tiling UV.  We use the (possibly water-distorted)
    // uv_in_tile offset so water animation stays coherent with EC textures too.
    let world_xz = vec2<f32>(floor(in.world_position.x), floor(in.world_position.z)) + uv_in_tile;
    sample_uv = ec_world_uv(world_xz, tile);
  }
  return sample_uv;
}

// The screen gradients of land_sample_uv: the continuous world footprint, divided by an EC material's stretch.
fn land_uv_gradients(tile: TileUniform, world_gradients: LandGradients, cc_transitions: bool) -> LandGradients {
  var uv_gradients: LandGradients;
  if (tile.texture_size == 2u) { uv_gradients = ec_tile_gradients(world_gradients, tile); }
  if (cc_transitions) { uv_gradients = world_gradients; }
  // The client filter sizes its emulated mips from the footprint of every texture; a per-tile uv is the
  // fractional world position, so its derivatives are the world's.
  if (LAND_TEXTURE_FILTER == TEXTURE_FILTER_CLIENT_BILINEAR && tile.texture_size != 2u) {
    uv_gradients = world_gradients;
  }
  return uv_gradients;
}

// The share of the sun's direct light, its diffuse and specular strengths, the land of `cell` keeps: under a floor or
// roof the statics draw over it (land_cell_covered) all but the style's covered_sun_cut, else all of it
// (statics/static_cover.rs). The clients' per-vertex terrain keeps it all: its grey is all sun, with no ambient under
// it to stay, and the Enhanced and KR-like art beside it takes no sun.
fn land_sun_share(cell: vec2<i32>) -> f32 {
  if (effects.covered_sun_cut <= 0.0 || land_light.terrain_shading_model == TERRAIN_SHADING_CLIENT_PER_VERTEX) {
    return 1.0;
  }
  return select(1.0, 1.0 - effects.covered_sun_cut, land_cell_covered(cell));
}

// kr_grunge, decal_light: the fragment's grunge value in the KR profile (grunge_value) and its static lights' light
// (static_light_decal), made by compose_land once for all passes.
// overlay: a pass over the lead (compose_land), a transition's fringe: its texture takes no blur, sharpening or bump,
// whose cost each pass paid again for a fringe that is mostly blended away (UOD-Painterly's frame 0.5 ms less at
// 1900 x 1000, 1.5 ms fullscreen; docs/agent_notes/gpu_frame_profile.md, "Lighter overlays").
fn shade_land(in: LandVertexOutput, tile: TileUniform, ordered_coverage: bool, world_gradients: LandGradients, surface_normal: vec3<f32>, client_shade: f32, use_cheap_path: bool, overlay: bool,
    kr_grunge: f32, decal_light: vec3<f32>) -> vec3<f32> {
  let shading_mode   = LAND_SHADING_MODE;
  let visual_profile = effects.post_process_profile;

  // ---- Zoom-based shader LOD: disable expensive features when zoomed out ----
  // zoom > 10 : disable blur + sharpening + bicubic normals (saves ~30 tex reads)
  // zoom > 20 : disable bent normals (saves ~4 tex reads)
  let zoom = scene_frame.render_zoom;
  var enable_gloom   = global_light.enable_gloom;
  var enable_blur    = LAND_BLUR;
  var disable_sharpen = false;

  if (zoom > 10.0 || overlay) {
    enable_blur = false;   // skip the blur
    disable_sharpen = true; // skip sharpening (4 extra taps)
  }
  // Water animation: disable at high zoom where individual tiles are sub-pixel.
  var enable_water = effects.enable_water_animation;
  if (zoom > 10.0) {
    enable_water = 0u;
  }

  let ambient_strength  = global_light.ambient_strength;
  let diffuse_strength  = land_light.diffuse_strength;
  let specular_strength = land_light.specular_strength;
  let rim_strength      = land_light.rim_strength;

  let fill_strength     = land_light.fill_strength;
  let sharpness_factor  = land_light.sharpness_factor;
  let sharpness_mix     = land_light.sharpness_mix;

  let blur_strength     = effects.blur_strength;
  let blur_radius       = effects.blur_radius;


  // Local UV (fractional position within the current tile, in [0,1))
  var uv_in_tile = vec2<f32>(fract(in.world_position.x), fract(in.world_position.z));
  let use_classic_flat_wet_land_art = tile.texture_size == 4u
    && tile.is_wet == 1u
    && classic_land_art_is_present(tile.texture_payload)
    && land_cell_is_flat(land_pass_cell(in.world_position.xz), tile.tile_height);

  // ---- Animated water ----
  // Apply sin/cos UV distortion to tiles with the IsWet tiledata flag.
  // The distortion breathes the sampled UV region slightly larger than 1.0,
  // creating a gentle wavy appearance (faithful port of ClassicUO's formula).
  // Skipped at high zoom where individual tiles are sub-pixel (already gated above).
  let reviewed_liquid = (tile.terrain_flags & TERRAIN_FLAG_REVIEWED_LIQUID) != 0u;
  let use_ec_liquid = tile.texture_size == 2u && (tile.is_wet == 1u || reviewed_liquid);
  let ec_liquid_normal = tile.texture_size == 2u && reviewed_liquid && ec_material_has_liquid_normal(tile);
  if (enable_water == 1u && (tile.is_wet == 1u || reviewed_liquid) && !ec_liquid_normal) {
    uv_in_tile = apply_water_animation(uv_in_tile, vec2<f32>(0.5, 0.5));
  }

  // ---- EC world-space UV ----
  // The tile's sample uv and its gradients (land_sample_uv, land_uv_gradients) are made at each use: kept in
  // variables, they were live through every base colour sample, the land pixel shader's peak of registers
  // (docs/agent_notes/shader_compile_progress.md, "The land pipeline at 8 waves").
  let cc_transitions = cc_transition_dry_material(tile) && LAND_CC_TRANSITIONS;


  // ---- Zoom-adaptive cheap path ----
  // Skips expensive reconstruction/blur/sharpen/lighting for a fraction of
  // pixels at high zoom-out, saving GPU time.
  // IMPORTANT: this branch happens BEFORE expensive ops, so skipped pixels
  // are truly cheaper to compute. Which pixels skip is `use_cheap_path` (land_cheap_path).
  let adaptive = clamp(scene.adaptive_zoom_simplification, 0.0, 1.0);

  // ---- Base albedo ----
  var base_albedo = vec3<f32>(0.0);
  if (use_ec_liquid) {
    base_albedo = sample_ec_liquid(land_page_atlas, land_page_lookup, tex_small_sampler,
      tile.texture_payload, in.world_position.xz, ec_liquid_world_uv(in.world_position.xz), in.uv, globals.time,
      enable_water == 1u, LAND_LINEAR_FILTERING, land_liquid_footprint).rgb;
    let energy = ambient_strength + diffuse_strength * land_sun_share(land_pass_cell(in.world_position.xz)) * water_flat_wrapped_lambert(scene.light_direction);
    base_albedo = texture_color_rgb(clamp(base_albedo * energy, vec3<f32>(0.0), vec3<f32>(1.0)));
  } else if (use_cheap_path && !cc_transitions) {
    // Quantize UV to a coarser grid and use direct nearest sample.
    // For EC tiles sample_uv is already world-space; we quantize in the same space.
    // We still run full lighting/fog/shadows below to keep visual consistency.
    let cells = mix(2.0, 4.0, smoothstep(0.0, 1.0, adaptive));
    if (tile.texture_size == 2u) {
      base_albedo = sample_ec_material_albedo(in.world_position.xz, tile, world_gradients, cells);
    } else {
      let uv_q = (floor(land_sample_uv(in, uv_in_tile, tile) * cells) + vec2<f32>(0.5)) / cells;
      base_albedo = sample_tile_albedo(uv_q, tile, land_uv_gradients(tile, world_gradients, cc_transitions));
    }
  } else {
    if (tile.texture_size == 2u) {
      // At the world position itself: the water animation moves no tile that comes here, the EC liquids having their own
      // branch. Its cell plus `uv_in_tile` is the same point, but two more values live through every tap.
      base_albedo = sample_ec_material_albedo(in.world_position.xz, tile, world_gradients, 0.0);
      if (!ordered_coverage && LAND_EC_TRANSITIONS) {
        base_albedo = blend_ec_terrain_transitions(
          base_albedo,
          tile,
          in.world_position.xz,
          uv_in_tile,
          world_gradients,
        );
      }
    } else if (cc_transitions) {
      let uv_gradients = land_uv_gradients(tile, world_gradients, cc_transitions);
      base_albedo = sample_tile_albedo_grad(land_sample_uv(in, uv_in_tile, tile), tile, uv_gradients.dx,
        uv_gradients.dy);
      base_albedo = blend_cc_terrain_transitions(base_albedo, tile, land_pass_cell(in.world_position.xz), uv_in_tile, uv_gradients);
    } else {
      base_albedo = sample_tile_albedo_filtered(land_sample_uv(in, uv_in_tile, tile), tile,
        land_uv_gradients(tile, world_gradients, cc_transitions));
    }
    if (enable_blur && blur_strength > 0.001 && blur_radius > 0.0) {
      base_albedo = blurred_albedo(base_albedo, floor(in.world_position.xz) + uv_in_tile, tile, blur_radius,
        clamp(blur_strength, 0.0, 1.0), in.world_position.xz, world_gradients);
    }
    if (!disable_sharpen && LAND_SHARPENING && effects.sharpening_amount > 0.0) {
      base_albedo = apply_sharpening(base_albedo, land_sample_uv(in, uv_in_tile, tile), tile, effects.sharpening_amount,
        in.world_position.xz, land_uv_gradients(tile, world_gradients, cc_transitions));
    }
  }

  // The normal Classic terrain path samples square texmaps.mul textures. On a
  // flat wet cell, sample the corresponding art.mul land diamond instead so
  // shoreline statics and the terrain underneath share their authored source
  // albedo. This override intentionally happens after terrain blur/sharpening:
  // static art is not filtered by those controls, and preserving the exact art
  // pixels is what removes the material seam. Sloped wet cells retain texmaps.
  if (use_classic_flat_wet_land_art) {
    base_albedo = sample_classic_land_art(uv_in_tile, tile.texture_payload);
  }
  land_albedo_luminance = dot(base_albedo, CAVE_MOUTH_KEY_LUMA_WEIGHTS);

  // TODO Phase 10G — post-lighting extra-pass effects (not yet implemented):
  // FoamHighlight, WaterfallSupport, LavaBubbleSupport, RefractionDistortionLike.
  // These require either additive compositing after tone-mapping (to avoid highlight
  // crush) or a screen-space texture copy before the transparent pass (refraction).
  // Both cases need a custom Bevy render-graph node beyond the current single-pass
  // ExtendedMaterial setup.  The speculative_role field in TileMetaItemTextureRef and
  // the ec_tex_aux slots are already in place to drive them.

  // ---- Normals ----
  // We already computed in the vertex shader and passed in.world_normal.
  // For non-classic modes we can still override with bicubic if desired.
  var Nw = surface_normal;

  // Light & view vectors
  let L = scene.light_direction; // normalized by CPU
  let V = world_view_direction(in.world_position.xyz);

  // ---- Bump ----
  // The bump derived from the texture (land/bump.wesl), for every land material: the client's bump layer (snow) has
  // no normal map, its item 3 moves the environment map added after the shading (`sample_ec_bump_environment`).
  // Liquids keep a flat surface: their light must match the water statics along their edges, the Enhanced liquid
  // perturbs its own colour, and a water texture's luminance draws waves, not relief. Classic shading and the
  // clients' per-vertex model scale their vertex light by `bump_light`; the per-pixel models light Nw directly.
  // An overlay (a transition's fringe over the lead) keeps the surface normal too, as it skips the blur.
  var bump_light = 1.0;
  if (LAND_NORMAL_MAPS && !overlay && !use_ec_liquid && tile.is_wet == 0u && !reviewed_liquid) {
    let bump_strength = clamp(effects.land_normal_map_strength, 0.0, 1.0);
    Nw = normalize(Nw + bump_strength * land_derived_bump_tilt(in.world_position.xz, tile, world_gradients));
    if (shading_mode == 0u || land_light.terrain_shading_model == TERRAIN_SHADING_CLIENT_PER_VERTEX) {
      bump_light = land_bump_light_ratio(surface_normal, Nw, L, shading_mode != 0u);
    }
  }

  // Transition grime has its own toggle and strength, so it does not depend on Grunge.
  if (visual_profile == 2u && effects.enable_kr_transition_grime == 1u && !use_classic_flat_wet_land_art && !use_ec_liquid) {
    base_albedo = apply_kr_transition_grime(
      base_albedo,
      tile,
      land_pass_cell(in.world_position.xz),
      uv_in_tile,
      in.world_position.xz,
      effects.kr_transition_grime_strength,
      tile.terrain_flags >> LAND_PASS_GRIME_SHIFT,
    );
  }
  if (LAND_GRUNGE) {
    if (visual_profile != 2u) {
      let visual_grunge = textureSample(visual_grunge_texture, tex_small_sampler,
        visual_grunge_uv(in.world_position.xz, visual_profile)).rgb;
      base_albedo = apply_texture_visual_grunge(base_albedo, in.world_position.xz, effects.grunge_strength,
        visual_profile, visual_grunge, grunge_field_texture, grunge_field_sampler);
    } else if (use_classic_flat_wet_land_art || use_ec_liquid) {
      // Flat CC terrain water and flat CC art water are one material with two
      // geometry owners. Do not inject terrain-normal shadow deposits on only
      // one side of their boundary.
      base_albedo = apply_visual_grunge_value(base_albedo, effects.grunge_strength, visual_profile, kr_grunge);
    } else {
      let raw_ndotl = max(dot(normalize(Nw), normalize(L)), 0.0);
      let slope_shadow = clamp(1.0 - dot(normalize(Nw), vec3<f32>(0.0, 1.0, 0.0)), 0.0, 1.0);
      let grunge_shadow = clamp((1.0 - raw_ndotl) * 0.82 + slope_shadow * 0.28, 0.0, 1.0);
      base_albedo = apply_kr_shadow_aware_land_grunge(base_albedo, effects.grunge_strength, grunge_shadow, kr_grunge);
    }
  }
  if (visual_profile == 2u) {
    base_albedo = apply_kr_material_micro_contrast(
      base_albedo,
      tile,
      in.world_position.xz,
      effects.kr_land_material_contrast_strength,
    );
  }

  // ---- Shade ----
  // The sun under cover is taken here, where the shading uses it, so the strengths stay uniform through the texturing
  // above: scaled at the top, they cost every style a step of registers on RADV (Classic's land 64 VGPRs instead of 56).
  let sun_share = land_sun_share(land_pass_cell(in.world_position.xz));
  let sun_diffuse = diffuse_strength * sun_share;
  let sun_specular = specular_strength * sun_share;
  var hdr_rgb = vec3<f32>(0.0);
  var kr_color_wash_shadow = 0.0;
  if (use_ec_liquid) {
    // Original encoded stage lighting was applied before conversion above.
    hdr_rgb = base_albedo;
  } else if (use_classic_flat_wet_land_art) {
    // The adjoining authored flat-water statics use this same level-liquid
    // response in every visual profile. KR/Enhanced styling is added later by
    // the shared grunge, wash, global-light, grading, tonemap, and fullscreen fog
    // stages; terrain relief and seabed normals must not shade the water plane.
    let flat_water_lambert = water_flat_wrapped_lambert(scene.light_direction);
    hdr_rgb = shade_mode0_classic_vertex(base_albedo, flat_water_lambert, ambient_strength, sun_diffuse);
  } else if (shading_mode == 0u) {
    // Wet ownership is per cell, while the terrain grid vertices are shared. Resolve the
    // level-water Lambert from the owning fragment tile so it exactly matches canonical
    // water-fill statics without interpolating wet/dry lighting across the cell diagonal.
    let classic_lambert = select(
      client_shade,
      water_flat_wrapped_lambert(scene.light_direction),
      tile.is_wet == 1u || reviewed_liquid,
    );
    hdr_rgb = shade_mode0_classic_vertex(base_albedo, classic_lambert * bump_light, ambient_strength, sun_diffuse);
  } else if (land_light.terrain_shading_model == TERRAIN_SHADING_CLIENT_PER_VERTEX) {
    // The KR and Enhanced clients' terrain: the material times the per-vertex
    // half-Lambert grey, with no ambient, fill, rim, specular or relief terms.
    // The grey is all sun light, so Sun Strength scales it; at 1, the presets', it is the client's.
    hdr_rgb = base_albedo * client_shade * sun_diffuse * bump_light;
  } else if (shading_mode == 1u) {
    hdr_rgb = shade_mode1_enhanced_fragment(
      base_albedo, in.world_position.xyz, Nw, V, L,
      ambient_strength, sun_diffuse, sharpness_factor, sharpness_mix,
      fill_strength, rim_strength, sun_specular, enable_gloom
    );
  } else { // 2 = KR-like
    hdr_rgb = shade_mode2_kr_fragment(
      base_albedo, in.world_position.xyz, Nw, V, L,
      ambient_strength, sun_diffuse, sharpness_factor, sharpness_mix,
      fill_strength, rim_strength, sun_specular, enable_gloom
    );
    let relief_shadows = kr_relief_shadows(land_pass_cell(in.world_position.xz), tile.tile_height, Nw, L, effects.kr_land_relief_shadow_strength);
    let contact_shadow = relief_shadows.x;
    let bank_shadow = relief_shadows.y;
    hdr_rgb *= 1.0 - contact_shadow * 0.10 - bank_shadow * 0.08;
    let ndotl_shadow = 1.0 - smoothstep(0.18, 0.76, max(dot(normalize(Nw), normalize(L)), 0.0));
    let slope_shadow = clamp(1.0 - normalize(Nw).y, 0.0, 1.0);
    kr_color_wash_shadow = clamp(ndotl_shadow * 0.58 + slope_shadow * 0.22 + contact_shadow * 0.32 + bank_shadow * 0.42, 0.0, 1.0);
    hdr_rgb = apply_kr_liquid_material_response(
      hdr_rgb,
      base_albedo,
      in.world_position.xyz,
      Nw,
      V,
      L,
      tile,
      sun_specular,
      enable_water,
    );
  }

  // Light decals follow the land source, not the shading mode: Classic land
  // takes them in every style, flat wet Classic land art included (Classic's
  // accepted output). The Enhanced liquid material has no land-light buffer.
  if (!use_ec_liquid) {
    hdr_rgb += base_albedo * decal_light;
  }
  // The bump layer's stage 5, ADD(item 4, CURRENT), over the lit material: the client adds the encoded colours and
  // saturates at 1, so the sum is taken encoded, and a colour already above 1 (lights, HDR) keeps its value. Only the
  // materials with that layer (snow) take it: their tile carries TERRAIN_FLAG_BUMP_ENVIRONMENT, set on the CPU from
  // the material's layers (land_bindings.wesl), so every other material reads no lookup slot for it.
  if (tile.texture_size == 2u && !use_ec_liquid && (tile.terrain_flags & TERRAIN_FLAG_BUMP_ENVIRONMENT) != 0u) {
    let environment = sample_ec_bump_environment(tile.texture_payload, in.world_position.xz, in.uv);
    if (any(environment > vec3<f32>(0.0))) {
      hdr_rgb = max(hdr_rgb, decode_srgb(min(encode_srgb(hdr_rgb) + environment, vec3<f32>(1.0))));
    }
  }
  hdr_rgb = apply_kr_color_wash(
    hdr_rgb,
    in.world_position.xz,
    kr_color_wash_shadow,
    0.0,
    effects.enable_kr_color_wash,
    effects.kr_color_wash_strength,
    effects.kr_color_wash_scale,
    visual_profile,
  );

  return hdr_rgb;
}

fn finish_land(hdr_rgb: vec3<f32>) -> vec4<f32> {
  let enable_tonemap = global_light.enable_tonemap;
  let enable_grading = global_light.enable_grading;
  let exposure = global_light.exposure;
  let visual_profile = effects.post_process_profile;
  // Fog is applied once to the fully composed frame by effects/fog_pass.wesl.

  // ============================================================================
  // Grading (vibrant, neutral contrast) + Tonemap (Reinhard + exposure)
  // ============================================================================
  var post = hdr_rgb;
  if (enable_grading == 1u) {
    post = grade_color_vibrant(post, global_light, true);
  }
  var final_rgb = post;
  if (enable_tonemap == 1u) {
    final_rgb = tonemap_with_curve(max(post, vec3<f32>(0.0)), exposure, visual_profile, global_light.tone_curve);
  }

  final_rgb = max(final_rgb, vec3<f32>(0.0));
  return vec4<f32>(final_rgb, 1.0); // tile textures assumed opaque for terrain
}

// Each call of compose_land supplies a literal selector: the cached call has no live fallback arrays, and reads the
// cache's layers or, beyond EC_STACK_MAX_ZOOM, the fragment's one layer; the uncached call reads the original
// reconstruction, decoded as the cache's layers are. Keep their layer ordering, bank selection and shading in one
// routine.
fn ec_composition_layer(cache: EcTerrainCache, stack: ptr<function, EcTerrainStack>, cached: bool, index: u32) -> EcTerrainLayer {
  if (cached) {
    if (scene_frame.render_zoom > EC_STACK_MAX_ZOOM) { return ec_single_layer(cache); }
    return ec_cache_layer(cache, index);
  }
  return ec_stack_layer((*stack).layers[index], cache);
}

fn ec_composition_grime_mask(cache: EcTerrainCache, material: vec4<u32>, cached: bool) -> u32 {
  if (cached && scene_frame.render_zoom <= EC_STACK_MAX_ZOOM) { return ec_cache_grime_mask(cache, material); }
  return LAND_GRIME_UNCACHED;
}

// The land's colour at the fragment: the passes of `shade_land` over it, in order, each laid over the ones before it.
// The lead pass is taken whole; a second one, when its alpha is above 0, mixes over it; then the EC coverage layers
// above the lead's, each by its coverage. `composed` says whether the EC coverage stack (`cache`, or `stack` when
// not `cached`, where `cache` holds its count and where the fragment reads it) covers the fragment. Without it the
// lead is the fragment's own tile and the second its liquid's dry bank, while neighbour smoothing is off.
// shade_land has this one call site, in a loop over the passes, and compose_land its two calls (cached and
// uncached), so the shader holds two copies of it: NIR/ACO inline a function at every call site, and with ten copies
// of shade_land the land pixel shader was 286,000 instructions with 7,500 SGPRs spilled and took RADV about 32 s to
// compile cold (about 9 s with two). One call with `cached` a runtime value would halve the compile again but made
// frames 1 to 21 % slower, so it was rejected. Don't add call sites of shade_land or compose_land
// (docs/agent_notes/shader_compile_progress.md, "The land pipeline: shade_land inlined ten times").
fn compose_land(in: LandVertexOutput, tile: TileUniform, world_gradients: LandGradients, surface_normal: vec3<f32>, client_shade: f32,
    use_cheap_path: bool,
    cache: EcTerrainCache, stack: ptr<function, EcTerrainStack>, cached: bool, composed: bool, ec_transitions: bool) -> vec3<f32> {
  let count = select(0u, cache.count, composed);
  var first = 0u;
  // The stack's liquid, by its layer: a stack holds each material once.
  var liquid_layer = LAND_NO_LAYER;
  var bank_weight = 0.0;
  // The bank's cell from the fragment's. Read only where the bank weighs.
  var bank_offset = vec2<i32>(0);
  // Whether the lead pass draws the bank's neighbouring tile at bank_offset, under the second pass's layer 0.
  var lead_from_bank = false;
  if (composed) {
    // Opaque later passes cover all earlier shading. This keeps homogeneous
    // terrain at one material sample while retaining the complete layer order.
    for (var index = 1u; index < count; index++) {
      if (ec_composition_layer(cache, stack, cached, index).alpha == 1.0) { first = index; }
    }
    var liquid_material = 0xffffffffu;
    var liquid_coverage = 1.0;
    for (var index = first; index < count; index++) {
      let layer = ec_composition_layer(cache, stack, cached, index);
      if ((index == first || layer.alpha > 0.0) && ((layer.material.w >> 16u) & 7u) == 2u) {
        liquid_layer = index;
        liquid_material = layer.material.x;
        liquid_coverage = layer.alpha;
      }
    }
    if (liquid_layer != LAND_NO_LAYER) {
      let bank = ec_liquid_bank(in.world_position.xyz, tile, liquid_material, liquid_coverage);
      bank_weight = bank.weight;
      bank_offset = bank.offset;
    }
    if (bank_weight > 0.0) {
      // Reveal the existing solid pass stack, including its authored blends.
      // A single neighboring texture would introduce hard material patches.
      first = 0u;
      for (var index = 1u; index < count; index++) {
        let layer = ec_composition_layer(cache, stack, cached, index);
        let alpha = layer.alpha * select(1.0, 1.0 - bank_weight, index == liquid_layer);
        if (alpha == 1.0) { first = index; }
      }
    }
    if (first == 0u && bank_weight > 0.0 && liquid_layer == 0u) {
      // An all-liquid chunk can meet a bank across its edge without having
      // a local solid base pass. Only that case needs the neighboring material.
      lead_from_bank = true;
    }
  } else if (!ec_transitions && tile.texture_size == 2u && (tile.is_wet == 1u || (tile.terrain_flags & 4u) != 0u)) {
    // Disabling neighbor smoothing must not put level lava back onto raised
    // mountain quads. Keep the height/shore guard, using one dry bank material.
    let bank = ec_liquid_bank(in.world_position.xyz, tile, ec_coverage_params(tile.texture_payload).x, 1.0);
    bank_weight = bank.weight;
    bank_offset = bank.offset;
  }
  // The KR profile's grunge value (UOD-Painterly's presets: the visual grunge texture and two reads of the baked,
  // periodic grunge field texture at the world position), the same for every pass.
  var kr_grunge = 0.0;
  if (LAND_GRUNGE && effects.post_process_profile == 2u) {
    let visual_grunge = textureSample(visual_grunge_texture, tex_small_sampler,
      visual_grunge_uv(in.world_position.xz, 2u)).rgb;
    kr_grunge = grunge_value(in.world_position.xz, 2u, visual_grunge, grunge_field_texture, grunge_field_sampler);
  }
  // The static lights' light is the fragment's too: each pass but an EC liquid's made it again, a loop over the lights.
  // Made here and not in land_color, it is not live through the uncached reconstruction, Classic's peak of registers.
  let decal_light = static_light_decal(in.world_position.xyz);
  // The passes: the lead, the second, then the layers first + 1 to count - 1.
  let passes = land_passes(first, LAND_FIXED_PASS_COUNT + select(0u, count - first - 1u, count > first + 1u),
    liquid_layer, bank_offset);
  var hdr_rgb: vec3<f32>;
  // Every pass, the lead included, goes through the one shade_land call below: taking a pass out of the loop (the
  // lead alone made it four copies, 139,000 instructions, about 14 s cold) adds a whole inlined copy (see above).
  // Each pass reads its tile inside the loop, from its source: an EC coverage layer (lead, second or later), the
  // bank's cell (the composed lead, the uncomposed second) or the fragment's own tile (the uncomposed lead). A tile
  // made before the loop stays live through the whole inlined shade_land: the lead's and the second's, with the stale
  // results of the early returns in the functions the loop inlines (which therefore return once: atlas_read_meta,
  // sample_tile_albedo), held the land pixel shader at 256 VGPRs and 4 waves; it fitted 168 and 6, and with the
  // fragment's own tile read in the loop too and the other per-fragment values kept out of it, it fitted 128 and 8
  // (docs/agent_notes/shader_compile_progress.md, "The land pipeline's registers" and "The land pipeline at 8 waves";
  // today's figures are in "The land pipeline's registers, again").
  for (var pass_index = LAND_LEAD_PASS; land_passes_has(passes, pass_index); pass_index++) {
    var from_layer = composed;
    var from_bank = false;
    var layer_index = land_passes_first(passes) + pass_index - 1u;
    var ordered_coverage = true;
    var alpha = 1.0;
    if (pass_index == LAND_LEAD_PASS) {
      from_layer = composed && !lead_from_bank;
      from_bank = lead_from_bank;
      layer_index = land_passes_first(passes);
      ordered_coverage = composed;
    } else if (pass_index == LAND_SECOND_PASS) {
      // Composed, over a lead from the bank, above 0 while the bank weighs less than 1; else the bank itself.
      alpha = select(bank_weight, select(0.0, 1.0 - bank_weight, lead_from_bank), composed);
      if (!(alpha > 0.0)) { continue; }
      from_bank = !composed;
      layer_index = 0u;
    }
    var pass_tile: TileUniform;
    var grime_mask = LAND_GRIME_UNCACHED;
    if (from_layer) {
      let layer = ec_composition_layer(cache, stack, cached, layer_index);
      if (pass_index > LAND_SECOND_PASS) {
        alpha = layer.alpha * select(1.0, 1.0 - bank_weight, layer_index == land_passes_liquid_layer(passes));
        if (!(alpha > 0.0)) { continue; }
      }
      pass_tile = ec_layer_tile(layer.material, tile.tile_height);
      grime_mask = ec_composition_grime_mask(cache, layer.material, cached);
    } else {
      // The fragment's own tile is read again here rather than taken from `tile`, whose fields would then all be live
      // through the loop.
      let source_cell = land_pass_cell(in.world_position.xz) + select(vec2<i32>(0), land_passes_bank_offset(passes), from_bank);
      pass_tile = atlas_read_meta(source_cell.x, source_cell.y);
    }
    pass_tile.terrain_flags |= grime_mask << LAND_PASS_GRIME_SHIFT;
    let pass_color = shade_land(in, pass_tile, ordered_coverage, world_gradients, surface_normal, client_shade,
      use_cheap_path, pass_index != LAND_LEAD_PASS, kr_grunge, decal_light);
    if (pass_index == LAND_LEAD_PASS) {
      hdr_rgb = pass_color;
    } else {
      hdr_rgb = mix(hdr_rgb, pass_color, alpha);
    }
  }
  return hdr_rgb;
}

// The uncached call of compose_land, over the reconstruction's stack: its colour, with w 1, or 0 when no stack covers
// the fragment. The stack is this function's own because a function's variables are zero-initialized at its entry:
// declared in land_color, its zeros were written to scratch for every pixel, and frames were up to 90 % slower;
// here only the fragments the cache misses pay for it.
fn compose_land_uncached(in: LandVertexOutput, tile: TileUniform, world_gradients: LandGradients,
    surface_normal: vec3<f32>, client_shade: f32, use_cheap_path: bool, ec_transitions: bool) -> vec4<f32> {
  var stack: EcTerrainStack;
  let cache = ec_terrain_stack_uncached(&stack, in.world_position.xz);
  var color = vec4<f32>(0.0);
  if (cache.count > 0u) {
    color = vec4<f32>(compose_land(in, tile, world_gradients, surface_normal, client_shade, use_cheap_path, cache,
      &stack, false, true, ec_transitions), 1.0);
  }
  return color;
}

struct LandFragmentOutput {
  @location(0) color: vec4<f32>,
  @builtin(frag_depth) depth: f32,
}

// ClassicUO's Land.AverageZ of the cell `cell`: the mean of the corner pair along the diagonal that rises less, from the
// cell's own z and its neighbours' toward +x, +y and both (Land.ApplyStretch). The same as the cell's z on level
// ground. ClassicUO keeps the bare z for a land with no texmap, which Dynamapper stretches anyway.
fn land_cell_average_z(cell: vec2<i32>) -> i32 {
  // The cell's four corners walk the page table once (atlas_block_texel).
  return land_block_cell_average_z(atlas_block_texel(cell, vec2<u32>(1u)), cell, vec2<i32>(0));
}

// land_cell_average_z of the cell at `origin + offset`, in the block of atlas_block_texel(origin, ...), which holds the
// cell's corners toward +x and +y.
fn land_block_cell_average_z(block_texel: vec3<u32>, origin: vec2<i32>, offset: vec2<i32>) -> i32 {
  let z_top = atlas_read_block_z(block_texel, origin, offset);
  let z_right = atlas_read_block_z(block_texel, origin, offset + vec2<i32>(1, 0));
  let z_left = atlas_read_block_z(block_texel, origin, offset + vec2<i32>(0, 1));
  let z_bottom = atlas_read_block_z(block_texel, origin, offset + vec2<i32>(1, 1));
  if (abs(z_top - z_bottom) <= abs(z_left - z_right)) {
    return (z_top + z_bottom) >> 1u;
  }
  return (z_left + z_right) >> 1u;
}

// The view z of the land's cell at `origin + offset` as its fragments take it (`shade_fragment`), before the cave lift,
// in the block of atlas_block_texel(origin, ...), which holds the cell's corners toward +x and +y.
fn land_cell_view_z(block_texel: vec3<u32>, origin: vec2<i32>, offset: vec2<i32>) -> f32 {
  return cell_priority_view_z(vec2<f32>(origin + offset),
    f32(land_block_cell_average_z(block_texel, origin, offset)) + LAND_PRIORITY_Z_OFFSET);
}

// The nearest view z of the land's fragments on the full-detail triangles around the vertex `vertex` (`vertex`), each
// cell at its own anchor and average z:
// - the four cells around the vertex, which its triangles cover;
// - the sixteen around those where a vertex of the triangles lies on reviewed liquid, which a bank may move;
// - lifted with the player's cave where one of the sixteen is the cave's mouth: they hold the corners of every vertex
//   of the triangles, which say whether it is lifted.
fn land_depth_bound_view_z(vertex: vec2<i32>) -> f32 {
  let reach = LAND_TRIANGLES_CELL_REACH + LAND_BANK_CELL_REACH;
  // The cells' corners, `reach` each way from the vertex, walk the page table once (atlas_block_texel).
  let origin = vertex - vec2<i32>(reach);
  let block_texel = atlas_block_texel(origin, vec2<u32>(u32(2 * reach)));
  var triangles_bound = land_cell_view_z(block_texel, origin, vec2<i32>(reach));
  var banked_bound = triangles_bound;
  var flags = 0u;
  var banked = false;
  for (var dy = -reach; dy < reach; dy++) {
    for (var dx = -reach; dx < reach; dx++) {
      let offset = vec2<i32>(dx, dy);
      let view_z = land_cell_view_z(block_texel, origin, offset + reach);
      let cell_flags = atlas_texel_terrain_flags(atlas_block_tile_texel(block_texel, origin, offset + reach));
      banked_bound = max(banked_bound, view_z);
      flags |= cell_flags;
      if (all(offset >= vec2<i32>(-LAND_TRIANGLES_CELL_REACH)) && all(offset < vec2<i32>(LAND_TRIANGLES_CELL_REACH))) {
        triangles_bound = max(triangles_bound, view_z);
      }
      // A vertex of the triangles, whose own cell says whether a bank moves it.
      if (all(abs(offset) <= vec2<i32>(LAND_TRIANGLES_CELL_REACH))) {
        banked = banked || (cell_flags & TERRAIN_FLAG_REVIEWED_LIQUID) != 0u;
      }
    }
  }
  var bound = select(triangles_bound, banked_bound, banked);
  if ((flags & TERRAIN_FLAG_PLAYER_CAVE) != 0u) {
    bound += cave_lift(scene.cave_lift_z);
  }
  return bound;
}

// The black opening of the player's cave's mouth: on the mouth's land, the cells that never blend, black land and the
// cave exit frames (tile_atlas.rs cell_terrain_flags), whatever their source.
fn cave_mouth_opening(tile: TileUniform) -> bool {
  return (tile.terrain_flags & TERRAIN_FLAG_PLAYER_CAVE) != 0u && terrain_never_blends(tile);
}

// Whether a cell of terrain flags `flags` is the black opening of the player's cave's mouth (`cave_mouth_opening`).
fn cave_mouth_opening_flags(flags: u32) -> bool {
  let opening = TERRAIN_FLAG_PLAYER_CAVE | TERRAIN_FLAG_NEVER_BLENDS;
  return (flags & opening) == opening;
}

// How far, in tiles and at most one, the point `world_xz` of the opening's cell `cell` lies from the land around the
// opening: the nearest of its eight neighbours that is not the opening.
fn cave_mouth_edge_distance(world_xz: vec2<f32>, cell: vec2<i32>) -> f32 {
  // fract, not the point less its floor: the floor, taken for the cell too, stayed live through all the land's passes.
  let f = fract(world_xz);
  var nearest = 1.0;
  for (var dz = -1; dz <= 1; dz++) {
    for (var dx = -1; dx <= 1; dx++) {
      if ((dx == 0 && dz == 0) || cave_mouth_opening_flags(atlas_read_terrain_flags(cell.x + dx, cell.y + dz))) {
        continue;
      }
      let gap_x = select(select(0.0, 1.0 - f.x, dx > 0), f.x, dx < 0);
      let gap_z = select(select(0.0, 1.0 - f.y, dz > 0), f.y, dz < 0);
      nearest = min(nearest, length(vec2<f32>(gap_x, gap_z)));
    }
  }
  return nearest;
}

// How far the opening's black has faded in at `world` in `cell`: from nothing at its border with the land around it to
// whole CAVE_MOUTH_FEATHER_TILES in.
fn cave_mouth_feather(world: vec3<f32>, cell: vec2<i32>) -> f32 {
  return smoothstep(0.0, CAVE_MOUTH_FEATHER_TILES, cave_mouth_edge_distance(world.xz, cell));
}

// How opaque the opening's black is at `world`, like a tunnel's: CAVE_MOUTH_TUNNEL_INSIDE_OPACITY toward the cave's
// interior, below the z-view's land cut, CAVE_MOUTH_OPENING_OPACITY at the cut, CAVE_MOUTH_TUNNEL_OUTSIDE_OPACITY
// toward the outside, above it; CAVE_MOUTH_OPENING_OPACITY throughout while nothing cuts the land.
fn cave_mouth_tunnel_opacity(world: vec3<f32>) -> f32 {
  if (scene.land_max_z >= CAVE_MOUTH_UNCUT_Z) {
    return CAVE_MOUTH_OPENING_OPACITY;
  }
  let toward_outside = clamp((world.y / UO_Z_TO_WORLD_SCALE - scene.land_max_z) / CAVE_MOUTH_TUNNEL_Z_SPAN, -1.0, 1.0);
  let inside = mix(CAVE_MOUTH_TUNNEL_INSIDE_OPACITY, CAVE_MOUTH_OPENING_OPACITY, smoothstep(-1.0, 0.0, toward_outside));
  return mix(inside, CAVE_MOUTH_TUNNEL_OUTSIDE_OPACITY, smoothstep(0.0, 1.0, toward_outside));
}

// How opaque the cave mouth veil draws the fragment at `world` in `cell` whose land colour `land_color` just shaded:
// its texture's black see-through as `cave_mouth_tunnel_opacity`, fading in from its border (`cave_mouth_feather`), its
// rock opaque, so that a Classic frame's painted rock stays solid around the see-through opening.
fn cave_mouth_veil_opacity(world: vec3<f32>, cell: vec2<i32>) -> f32 {
  let rock = smoothstep(CAVE_MOUTH_KEY_BLACK_LUMINANCE, CAVE_MOUTH_KEY_ROCK_LUMINANCE, land_albedo_luminance);
  return mix(cave_mouth_tunnel_opacity(world) * cave_mouth_feather(world, cell), 1.0, rock);
}

// The full-detail mesh's triangle at `world_xz`: its cell, and 1 for the triangle toward +x, 0 for the one toward +z
// (setup_base_mesh.rs QUAD_TRIANGLES, cut from the cell's own corner to the one across).
fn land_full_detail_triangle(world_xz: vec2<f32>) -> vec3<i32> {
  let f = world_xz - floor(world_xz);
  return vec3<i32>(vec2<i32>(floor(world_xz)), select(0, 1, f.x >= f.y));
}

// The plane of the land's full-detail surface at `world_xz`, in world units: its height there, then its slope along x
// and along z. It is the plane of the cell's corners on the full-detail triangle that holds the point
// (`land_full_detail_triangle`), without the moves of the liquid banks (liquid_bank.wesl ec_bank_vertex), a fraction
// of a z.
fn land_full_detail_plane(world_xz: vec2<f32>) -> vec3<f32> {
  let cell = vec2<i32>(floor(world_xz));
  let f = world_xz - floor(world_xz);
  // The third corner: the one toward +x on the triangle that holds it, else the one toward +z.
  let right = f.x >= f.y;
  let side = select(vec2<i32>(0, 1), vec2<i32>(1, 0), right);
  let corners = vec3<f32>(atlas_read_z_near(cell, cell + side, cell + vec2<i32>(1, 1)));
  let z_top = corners.x;
  let z_side = corners.y;
  let z_bottom = corners.z;
  let slope = select(vec2<f32>(z_bottom - z_side, z_side - z_top), vec2<f32>(z_side - z_top, z_bottom - z_side), right);
  return vec3<f32>(z_top + dot(f, slope), slope) * UO_Z_TO_WORLD_SCALE;
}

// How far below the land's full-detail surface the point lies that is `rise` world units up the line of sight from
// `point` toward the camera, along `toward_camera` (`land_full_detail_point`); negative above it.
fn land_full_detail_miss(point: vec3<f32>, toward_camera: vec3<f32>, rise: f32) -> f32 {
  let moved = point + toward_camera * (rise / toward_camera.y);
  return land_full_detail_plane(moved.xz).x - moved.y;
}

// The point of the land's full-detail surface a fragment of a coarser mesh at `point` shows. Those meshes, of the far
// zooms (`vertex`), span several cells a quad, the heights inside it interpolated between its corners: off the
// surface by up to a step of the land within the quad, along its line of sight the point's cell is then one behind or
// before the one the full-detail land shows at its pixel. Where a step down from the terrain's sea to the seabed under
// the statics' sea runs inside a quad, the seabed's cell showed through the sea there, a chevron along the shore every
// quad (2026-12-07). The point moves along its line of sight onto the surface. It steps onto the plane of the
// triangle under it (LAND_FULL_DETAIL_POINT_PLANE_STEPS): on most of the land the first step lands on that triangle,
// and on the surface, for the reads of one triangle's corners. Where the steps fall short, it reaches toward the side
// the surface lies on until it crosses it (LAND_FULL_DETAIL_POINT_FIRST_REACH_Z, LAND_FULL_DETAIL_POINT_REACH_GROWTH,
// LAND_FULL_DETAIL_POINT_REACHES), then walks the stretch between down from its top, from edge to edge of the
// triangles it runs over (LAND_FULL_DETAIL_POINT_WALK_EDGES): over one triangle the miss is linear, so the first
// stretch between edges whose bottom lies under the surface holds the surface's first crossing seen from the camera.
// Cutting the stretch at its ends' misses instead found any crossing in it, on a shore the step's seabed behind the
// terrain's sea, a chevron in the sea at zoom 4 (2026-12-08). A point whose reaches never cross stays.
fn land_full_detail_point(point: vec3<f32>) -> vec3<f32> {
  let toward_camera = world_view_direction(point);
  if (toward_camera.y <= 0.0) {
    return point;
  }
  // How far the line of sight runs along x and z per unit of rise toward the camera.
  let run = toward_camera.xz / toward_camera.y;
  var miss = 0.0;
  var plane_rise = 0.0;
  for (var step = 0u; step < LAND_FULL_DETAIL_POINT_PLANE_STEPS; step++) {
    let at = point.xz + run * plane_rise;
    let plane = land_full_detail_plane(at);
    let rise_miss = plane.x - point.y - plane_rise;
    if (step == 0u) {
      miss = rise_miss;
    }
    if (abs(rise_miss) <= LAND_FULL_DETAIL_POINT_TOLERANCE_Z * UO_Z_TO_WORLD_SCALE) {
      return point + toward_camera * (plane_rise / toward_camera.y);
    }
    // How much of each unit of rise closes the line of sight's miss of the plane.
    let closing = 1.0 - dot(plane.yz, run);
    if (closing < LAND_FULL_DETAIL_POINT_MIN_CLOSING) {
      break;
    }
    let next = plane_rise + rise_miss / closing;
    if (all(land_full_detail_triangle(point.xz + run * next) == land_full_detail_triangle(at))) {
      return point + toward_camera * (next / toward_camera.y);
    }
    plane_rise = next;
  }
  // The stretch's ends, as rises up the line of sight: one on the point's side of the surface, one past it.
  var same_rise = 0.0;
  var same_miss = miss;
  var other_rise = sign(miss) * max(abs(miss), LAND_FULL_DETAIL_POINT_FIRST_REACH_Z * UO_Z_TO_WORLD_SCALE);
  var other_miss = land_full_detail_miss(point, toward_camera, other_rise);
  for (var reach = 1u; reach < LAND_FULL_DETAIL_POINT_REACHES && other_miss * miss > 0.0; reach++) {
    same_rise = other_rise;
    same_miss = other_miss;
    other_rise *= LAND_FULL_DETAIL_POINT_REACH_GROWTH;
    other_miss = land_full_detail_miss(point, toward_camera, other_rise);
  }
  if (other_miss * miss > 0.0) {
    return point;
  }
  // The walk, down the line of sight from the stretch's top, the end above the surface, to its bottom.
  let above = same_miss < 0.0;
  var top_rise = select(other_rise, same_rise, above);
  var top_miss = select(other_miss, same_miss, above);
  let bottom_rise = select(same_rise, other_rise, above);
  let bottom_miss = select(same_miss, other_miss, above);
  // How fast a column's, a row's and a diagonal's line of the triangles' edges come by per unit of rise.
  let edge_rates = vec3<f32>(run.x, run.y, run.x - run.y);
  for (var edge = 0u; edge < LAND_FULL_DETAIL_POINT_WALK_EDGES; edge++) {
    let at = point.xz + run * top_rise;
    let edge_values = vec3<f32>(at.x, at.y, at.x - at.y);
    // The next edge down, or the bottom: the line of sight lies over one triangle down to there, the miss linear.
    var next = bottom_rise;
    for (var edge_line = 0u; edge_line < 3u; edge_line++) {
      let rate = edge_rates[edge_line];
      if (rate != 0.0) {
        let value = edge_values[edge_line];
        let next_value = select(ceil(value - LAND_FULL_DETAIL_POINT_WALK_EDGE_CELLS) - 1.0,
          floor(value + LAND_FULL_DETAIL_POINT_WALK_EDGE_CELLS) + 1.0, rate < 0.0);
        next = max(next, top_rise + (next_value - value) / rate);
      }
    }
    let next_miss = land_full_detail_miss(point, toward_camera, next);
    if (next_miss >= 0.0) {
      let rise = mix(top_rise, next, top_miss / (top_miss - next_miss));
      return point + toward_camera * (rise / toward_camera.y);
    }
    top_rise = next;
    top_miss = next_miss;
  }
  let rise = mix(top_rise, bottom_rise, top_miss / (top_miss - bottom_miss));
  return point + toward_camera * (rise / toward_camera.y);
}

// The point of the land's full-detail surface the coarser mesh's fragment at the framebuffer's `pixel` shows, where
// its line of sight meets the surface at `point` (`land_full_detail_point`), which moves by `point_dx` and `point_dy`
// in x and z a pixel along the screen. The full-detail land and the statics round their corners to the subpixels of
// projection.wesl SCREEN_SNAP_SUBPIXELS, the line of sight meets the exact surface: on a shore where a static's edge
// lies on a land triangle's, the step's under the statics' sea against the terrain's sea, a pixel the static's rounded
// edge left out showed the step's sand in the sea, specks along the shore at zoom 18 (2026-12-08). A point nearer an
// edge of its triangle on the screen than LAND_FULL_DETAIL_SNAP_TIE_PIXELS checks that edge's rounded corners, and
// where the pixel lies past them it moves LAND_FULL_DETAIL_SNAP_TIE_CROSS_CELLS past the edge onto the triangle
// across, at that one's height.
fn land_full_detail_pixel_point(point: vec3<f32>, point_dx: vec2<f32>, point_dy: vec2<f32>, pixel: vec2<f32>)
    -> vec3<f32> {
  let cell = vec2<i32>(floor(point.xz));
  let f = point.xz - floor(point.xz);
  let right = f.x >= f.y;
  // The triangle's corners (land_full_detail_plane): the cell's, the side one, the one across. Its edges run from each
  // corner to the next: their outward normals in x and z, and how far inside each the point lies, in cells.
  let side = select(vec2<i32>(0, 1), vec2<i32>(1, 0), right);
  var corner_cells = array<vec2<i32>, 3>(cell, cell + side, cell + vec2<i32>(1, 1));
  var normals = array<vec2<f32>, 3>(select(vec2<f32>(-1.0, 0.0), vec2<f32>(0.0, -1.0), right),
    select(vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), right),
    select(vec2<f32>(1.0, -1.0), vec2<f32>(-1.0, 1.0), right) * inverseSqrt(2.0));
  let insides = vec3<f32>(min(f.x, f.y), 1.0 - max(f.x, f.y), abs(f.x - f.y) * inverseSqrt(2.0));
  // The edge nearest on the screen, within the tie's pixels: the cells a pixel spans across it.
  var nearest = 3u;
  var nearest_pixels = LAND_FULL_DETAIL_SNAP_TIE_PIXELS;
  for (var edge = 0u; edge < 3u; edge++) {
    let spread = length(vec2<f32>(dot(normals[edge], point_dx), dot(normals[edge], point_dy)));
    if (insides[edge] < nearest_pixels * spread) {
      nearest = edge;
      nearest_pixels = insides[edge] / spread;
    }
  }
  if (nearest == 3u) {
    return point;
  }
  // The corners, the edge's two then the one across, as the full-detail mesh draws them, in pixels from the
  // viewport's centre, y up.
  let corner_z = vec3<f32>(atlas_read_z_near(corner_cells[0], corner_cells[1], corner_cells[2])) * UO_Z_TO_WORLD_SCALE;
  let half_size = view.viewport.zw * 0.5;
  var corners: array<vec2<f32>, 3>;
  for (var corner = 0u; corner < 3u; corner++) {
    let order = (nearest + corner) % 3u;
    let at = vec3<f32>(f32(corner_cells[order].x), corner_z[order], f32(corner_cells[order].y));
    // Rounded again: the clip position carries the rounded one divided by the half size, which a float leaves inexact.
    let clip = camera_relative_world_to_clip(at, vec3<f32>(0.0));
    corners[corner] = round(clip.xy / clip.w * half_size * SCREEN_SNAP_SUBPIXELS) / SCREEN_SNAP_SUBPIXELS;
  }
  let screen = vec2<f32>(pixel.x - view.viewport.x - half_size.x, half_size.y - (pixel.y - view.viewport.y));
  // Which side of the edge the corner across and the pixel lie on. The rounded corners and the pixel's centre lie on
  // a grid of a 64th of a pixel, the products well within a float's 24 bits: a pixel on the edge is on it exactly,
  // and the triangle holds it where the edge is a top or a left one (the rasteriser's top-left rule).
  let edge_line = corners[1] - corners[0];
  let toward_across = edge_line.x * (corners[2] - corners[0]).y - edge_line.y * (corners[2] - corners[0]).x;
  let toward_pixel = (edge_line.x * (screen - corners[0]).y - edge_line.y * (screen - corners[0]).x)
    * sign(toward_across);
  let inward = vec2<f32>(-edge_line.y, edge_line.x) * sign(toward_across);
  let top_left = inward.x > 0.0 || (inward.x == 0.0 && inward.y < 0.0);
  if (toward_across == 0.0 || toward_pixel > 0.0 || (toward_pixel == 0.0 && top_left)) {
    return point;
  }
  let crossed = point.xz + normals[nearest] * (insides[nearest] + LAND_FULL_DETAIL_SNAP_TIE_CROSS_CELLS);
  return vec3<f32>(crossed.x, land_full_detail_plane(crossed).x, crossed.y);
}

// The land's colour, and its depth: its cell's at ClassicUO's land priority, the average z - 2 (art/depth.wesl), moved
// by the cave lift the vertex stage left in world_position.w (`vertex`). The average z comes flat from the triangle's
// first vertex when the fragment lies in that vertex's cell, every fragment of the full-detail mesh off the banks;
// from the atlas otherwise. The black opening of the player's cave's mouth (`cave_mouth_opening`) is the cave mouth
// veil's alone, its black drawn see-through at CAVE_MOUTH_OPENING_OPACITY over what lies behind it, its painted rock
// opaque (`cave_mouth_veil_opacity`); the land leaves it out.
fn shade_fragment(mesh_in: LandVertexOutput) -> LandFragmentOutput {
  var out: LandFragmentOutput;
  // A coarser mesh's fragment shows the full-detail surface's point (`land_full_detail_point`), on the triangle the
  // full-detail mesh draws at its pixel (`land_full_detail_pixel_point`). Its depth bound is the near plane (`vertex`),
  // whatever cell it shows.
  var in = mesh_in;
  let coarse = i32(round(in.uv_b.y)) != LAND_FULL_DETAIL_QUAD_CELLS;
  if (coarse) {
    in.world_position = vec4<f32>(land_full_detail_point(in.world_position.xyz), in.world_position.w);
  }
  let point_dx = dpdx(in.world_position.xz);
  let point_dy = dpdy(in.world_position.xz);
  if (coarse) {
    in.world_position = vec4<f32>(land_full_detail_pixel_point(in.world_position.xyz, point_dx, point_dy,
      in.position.xy), in.world_position.w);
  }
  let last_point = vec2<f32>(ATLAS.map_cells) - vec2<f32>(LAND_MAP_EDGE_INSET_CELLS);
  in.world_position.x = min(in.world_position.x, last_point.x);
  in.world_position.z = min(in.world_position.z, last_point.y);
  let cell = vec2<i32>(floor(in.world_position.xz));
  let veil = scene.cave_mouth_veil != 0.0;
  if (cave_mouth_opening(atlas_read_meta(cell.x, cell.y)) != veil) {
    discard;
  }
  if (scene.cave_mouth_veil == CAVE_MOUTH_BACKDROP_MODE) {
    out.color = vec4<f32>(0.0, 0.0, 0.0, cave_mouth_feather(in.world_position.xyz, cell));
    out.depth = CAVE_MOUTH_BACKDROP_DEPTH;
    return out;
  }
  // The depth comes before the colour, so that one value is live through land_color rather than the inputs it is made
  // of.
  var average_z = in.depth_cell.z;
  if (any(cell != in.depth_cell.xy)) {
    average_z = land_cell_average_z(cell);
  }
  out.depth = view_z_depth(cell_priority_view_z(in.world_position.xz, f32(average_z) + LAND_PRIORITY_Z_OFFSET)
    + in.world_position.w, scene_frame.perspective_depth);
  out.color = land_color(in);
  if (veil) {
    out.color.a = cave_mouth_veil_opacity(in.world_position.xyz, land_pass_cell(in.world_position.xz));
  }
  return out;
}

// The depth is never nearer than the bound the vertex stage leaves in the clip z (`vertex`), nor is the backdrop's,
// so the GPU tests the bound before shading: the land draws after the opaque statics (render/assets/land.rs), and
// those cover most of what they hide before it is shaded. Metal and DirectX 12 refuse the declaration
// (render/early_depth_test.rs).
@if(EARLY_DEPTH_TEST)
@fragment @early_depth_test(less_equal)
fn fragment(in: LandVertexOutput) -> LandFragmentOutput { return shade_fragment(in); }

@if(!EARLY_DEPTH_TEST)
@fragment
fn fragment(in: LandVertexOutput) -> LandFragmentOutput { return shade_fragment(in); }

fn land_color(in: LandVertexOutput) -> vec4<f32> {
  // Debug mode: return a flat color immediately to isolate non-fragment bottlenecks.
  if (LAND_SHADING_MODE == 3u) {
    return vec4<f32>(0.5, 0.5, 0.5, 1.0);
  }
  // Capture the continuous world footprint before ownership/bank/LOD branches.
  // Material-specific repetition scales it without differentiating another pass's UVs.
  let world_dx = dpdx(in.world_position.xyz);
  let world_dy = dpdy(in.world_position.xyz);
  let world_gradients = LandGradients(world_dx.xz, world_dy.xz);
  // On the level water: a coarser mesh's fragment moves along its line of sight (`land_full_detail_point`), by steps
  // where the surface does.
  let toward_camera = world_view_direction(in.world_position.xyz);
  land_liquid_footprint = ec_liquid_footprint(ec_liquid_level_gradient(world_dx, toward_camera),
    ec_liquid_level_gradient(world_dy, toward_camera));
  let surface_normal = land_surface_normal(in);
  let client_shade = land_client_shade(in);
  let use_cheap_path = land_cheap_path(in);
  let cell = vec2<i32>(floor(in.world_position.xz));
  let tile = atlas_read_meta(cell.x, cell.y);
  // Land the Classic client does not draw shows what is behind it.
  if (tile.texture_size == LAND_SOURCE_NODRAW) {
    discard;
  }
  // Land over the player in a cave, with the z-view limit on (z_view.rs), is not drawn either, but for the land of
  // the player's cave's mouth (caves.rs PlayerCave::owns_land).
  let cave_mouth = (tile.terrain_flags & TERRAIN_FLAG_PLAYER_CAVE) != 0u;
  if (!cave_mouth && f32(atlas_read_z(cell.x, cell.y)) > scene.land_max_z) {
    discard;
  }
  var hdr_rgb: vec3<f32>;
  var cache = EcTerrainCache();
  var composed = false;
  var uncached = false;
  let ec_transitions = LAND_EC_TRANSITIONS;
  // A cell that never blends draws alone, no neighbour's coverage over it (coverage.wesl leaves it out of theirs).
  if (ec_transitions && tile.texture_size == 2u && !terrain_never_blends(tile)
      && ec_coverage_params(tile.texture_payload).w != 0u) {
    if (scene_frame.render_zoom > EC_STACK_MAX_ZOOM) {
      // Far out a tile spans two pixels or less: its own material alone, a stack of one layer (a level of detail: the
      // blends between materials go).
      cache = ec_terrain_single_cache(tile.texture_payload);
    } else {
      cache = ec_terrain_cache(in.world_position.xz);
    }
    composed = cache.count > 0u;
    if (!composed) {
      let reconstructed = compose_land_uncached(in, tile, world_gradients, surface_normal, client_shade, use_cheap_path,
        ec_transitions);
      hdr_rgb = reconstructed.rgb;
      uncached = reconstructed.w > 0.0;
      // A missed cache holds only zeros; said again here, they are not live through the uncached call.
      cache = EcTerrainCache();
    }
  }
  if (!uncached) {
    // The cached copy reads no stack: this one is never written or read, and the compilers drop it.
    var no_stack: EcTerrainStack;
    hdr_rgb = compose_land(in, tile, world_gradients, surface_normal, client_shade, use_cheap_path, cache, &no_stack,
      true, composed, ec_transitions);
  }
  // Outside the player's cave, which all land is but its mouth's, darkened and partly desaturated as the statics
  // outside it are (caves.rs CaveSurroundings::Dimmed, art/depth.wesl cave_outside_tone).
  let finished = finish_land(apply_global_lighting_rgb(hdr_rgb, scene.global_lighting));
  let dimming = select(scene.land_outside_dimming, 0.0, cave_mouth);
  return vec4<f32>(mix(finished.rgb, cave_outside_tone(finished.rgb), dimming), finished.a);
}
