// ============================================================================
// land::bindings — Uniform struct definitions, GPU resource bindings, and
//                  compile-time constants shared by all land shader modules.
// ============================================================================

import package::shaders::world::common_bindings::{SceneUniform, SceneFrame, GlobalLightingUniforms, LandEffectsUniform};

// Virtual metadata record extracted from the tile_meta_atlas.
struct TileUniform {
  tile_height:   f32,
  texture_size:  u32, // 0=cc-small array, 1=cc-big array, 2=ec page atlas, 3=missing, 4=cc page atlas,
                      // 5=classic land art, 6=not drawn
  texture_layer: u32,
  texture_hue:   u32,
  texture_origin: vec2<u32>,
  texture_extent: vec2<u32>,
  // 1 when the tile has the IsWet tiledata flag set (animated water effect).
  is_wet: u32,
  // The cell's terrain flags packed by the CPU (tile_atlas.rs TERRAIN_SHADER_FLAG_*): bit 0=the player's cave's
  // mouth, bit 1=never blends, bit 2=liquid; and bit 3, TERRAIN_FLAG_BUMP_ENVIRONMENT, the material's own, from
  // its base lookup slot (LAND_PAGE_LOOKUP_FLAG_BUMP_ENVIRONMENT).
  terrain_flags: u32,
  // Original land-page lookup payload. EC material sampling uses this to load
  // optional detail/mask slots from land_page_lookup.
  texture_payload: u32,
  // Authored terrain stretch/repetition in world tiles. 0 means derive from extent.
  texture_stretch: f32,
};

// Parameters for the LRU paged tile metadata atlas.
struct AtlasParams {
  page_texels: vec2<u32>,
  tiles_per_page: vec2<u32>,
  max_layers: u32,
  world_pages_x: u32,
  map_cells: vec2<u32>,                // The map's size in cells: the land's mesh ends there (main.wesl vertex)
  page_to_layer: array<vec4<u32>, 64>, // Maps 256 logic pages → physical layer (4 per vec4)
};

// Land-specific lighting: parameters that require a 3D mesh with surface
// normals and a view vector (not applicable to flat art tiles).
struct LandLightingUniforms {
    // Toggle
    enable_bent:    u32,
    // TERRAIN_SHADING_SMOOTH_PER_PIXEL or TERRAIN_SHADING_CLIENT_PER_VERTEX; the former _pad0_ slot.
    terrain_shading_model: u32,
    _pad1_:         u32,
    _pad2_:         u32,

    // Intensities
    diffuse_strength:  f32,
    specular_strength: f32,
    rim_strength:      f32,
    fill_strength:     f32,

    sharpness_factor:  f32,
    sharpness_mix:     f32,
    diffuse_wrap:      f32,
    _pad4_:            f32,

    // Hemisphere fill & rim colors (need N / V)
    fill_sky_color: vec4<f32>,
    fill_ground_color: vec4<f32>,
    rim_color: vec4<f32>,
};

// land_light.terrain_shading_model values (mirrors mesh_material.rs).
const TERRAIN_SHADING_SMOOTH_PER_PIXEL: u32 = 0u;
const TERRAIN_SHADING_CLIENT_PER_VERTEX: u32 = 1u;

struct LandStaticLightUniform {
    lights: array<vec4<f32>, 16>,
    colors: array<vec4<f32>, 16>,
    params: vec4<u32>,
};

// The KR and Enhanced materials the land texture variation breaks up (LandTextureVariationUniform in mesh_material.rs,
// content/land_texture_variation.rs): two bits per material id, sixteen materials to a word, four words to a vec4.
const LAND_TEXTURE_VARIATION_MATERIAL_CAPACITY: u32 = 256u;
const LAND_TEXTURE_VARIATION_VEC4_COUNT: u32 = 4u;
struct LandTextureVariationUniform {
    materials: array<vec4<u32>, LAND_TEXTURE_VARIATION_VEC4_COUNT>,
};

// ============================================================================
// Pipeline key (LandMaterialKey in mesh_material.rs): the controls that choose the land's code, compiled into its
// pipeline as Bevy's `constants` module, so a style's pipeline holds only what it runs. Each is the test the land
// made of its uniform field, made once on the CPU; the uniforms keep the fields, for the other shaders.
// ============================================================================

const LAND_SHADING_MODE: u32 = constants::LAND_KEY_SHADING_MODE;
const LAND_TEXTURE_FILTER: u32 = constants::LAND_KEY_TEXTURE_FILTER;
// effects.terrain_transition_flags: bit 0 enables CC transitions, bit 1 disables EC transitions.
const LAND_TERRAIN_TRANSITION_FLAGS: u32 = constants::LAND_KEY_TERRAIN_TRANSITION_FLAGS;
const LAND_CC_TRANSITIONS: bool = (LAND_TERRAIN_TRANSITION_FLAGS & 1u) != 0u;
const LAND_EC_TRANSITIONS: bool = (LAND_TERRAIN_TRANSITION_FLAGS & 2u) == 0u;
const LAND_LINEAR_FILTERING: bool = constants::LAND_KEY_LINEAR_FILTERING != 0;
const LAND_BLUR: bool = constants::LAND_KEY_BLUR != 0;
const LAND_NORMAL_MAPS: bool = constants::LAND_KEY_NORMAL_MAPS != 0;
const LAND_TEXTURE_VARIATION: bool = constants::LAND_KEY_TEXTURE_VARIATION != 0;
const LAND_GRUNGE: bool = constants::LAND_KEY_GRUNGE != 0;
// The two whose strength stays a uniform: on when it is above zero, and the shader still tests it.
const LAND_SHARPENING: bool = constants::LAND_KEY_SHARPENING != 0;
const LAND_CHEAP_PATH: bool = constants::LAND_KEY_CHEAP_PATH != 0;

// ============================================================================
// GPU resource bindings (group 3, matching Rust #[uniform(10X)] indices)
// ============================================================================

@group(3) @binding(100) var tex_small_sampler: sampler;
@group(3) @binding(101) var tex_small: texture_2d_array<f32>;
@group(3) @binding(102) var tex_big:   texture_2d_array<f32>;
@group(3) @binding(103) var tile_meta_atlas: texture_2d_array<u32>;
@group(3) @binding(109) var land_page_atlas: texture_2d_array<f32>;
@group(3) @binding(110) var land_page_lookup: texture_2d<u32>;
// The blurred copies of the Enhanced and Kingdom Reborn pages' base textures (page_atlas.rs), sRGB-encoded as they are:
// level k is mip k - 1, LAND_BLUR_LEVELS of them (uot-gpu-compute tile_levels.rs TILE_LEVELS).
@group(3) @binding(120) var land_blur_levels: texture_2d_array<f32>;
const LAND_BLUR_LEVELS: u32 = 4u;
// Rows per role of land_page_lookup: a row per land id, then an area row per
// land id (LAND_PAGE_LOOKUP_TILE_CAPACITY in render/assets/land.rs).
const LAND_PAGE_LOOKUP_TILE_CAPACITY: u32 = 32768u;

// The width of land_page_lookup (LAND_PAGE_LOOKUP_WIDTH in render/assets/land.rs), a power of two, so the division and
// remainder by it are a shift and a mask, as the atlas page walk's by the page size (atlas.wesl atlas_tile_texel). A
// constant rather than the texture's own width: FXC (Direct3D 12's compiler before DXC) unrolled a loop that asks for
// a texture's size, and refused the land fragment, whose passes it could not unroll.
const LAND_PAGE_LOOKUP_WIDTH: u32 = 256u;

// The texel of land_page_lookup's entry `index`, in rows of LAND_PAGE_LOOKUP_WIDTH.
fn land_page_lookup_texel(index: u32) -> vec2<i32> {
  return vec2<i32>(i32(index & (LAND_PAGE_LOOKUP_WIDTH - 1u)),
    i32(index >> countTrailingZeros(LAND_PAGE_LOOKUP_WIDTH)));
}

// The role whose row holds a Classic texmap's edge colours (LAND_PAGE_LOOKUP_ROLE_CC_EDGE_COLORS in land.rs); on the EC
// atlas, the bump's mean (ec_liquid.wesl LIQUID_LOOKUP_ROLE_BUMP_MEAN).
const LAND_PAGE_LOOKUP_ROLE_CC_EDGE_COLORS: u32 = 7u;
// A slot's x: its page index in the low 16 bits but the top one, and its stretch (q8) in the high 16. The top bit of
// a material's base slot (role 0) says it has the bump layer's environment map, items 3 and 4 (land.rs
// `write_enhanced_land_lookup`); atlas_read_meta and coverage::ec_layer_tile move it into the tile's terrain_flags
// as TERRAIN_FLAG_BUMP_ENVIRONMENT, so only those materials read roles 3 and 4 (sampling::sample_ec_bump_environment).
const LAND_PAGE_LOOKUP_PAGE_INDEX_MASK: u32 = 0x7FFFu;
const LAND_PAGE_LOOKUP_FLAG_BUMP_ENVIRONMENT: u32 = 0x8000u;
const TERRAIN_FLAG_BUMP_ENVIRONMENT: u32 = 0x8u;
@group(3) @binding(104) var<uniform> ATLAS:        AtlasParams;
@group(3) @binding(105) var<uniform> scene:        SceneUniform;
@group(3) @binding(106) var<uniform> effects:      LandEffectsUniform;
@group(3) @binding(107) var<uniform> global_light:  GlobalLightingUniforms;
@group(3) @binding(108) var<uniform> land_light:   LandLightingUniforms;
@group(3) @binding(111) var<uniform> static_lights: LandStaticLightUniform;
@group(3) @binding(112) var visual_grunge_texture: texture_2d<f32>;
@group(3) @binding(113) var<uniform> texture_variation: LandTextureVariationUniform;
// The land cells under a floor or roof the statics draw over them (mesh_material.rs LandCoverMask): a bitset over the
// box of those cells from `origin`, `rows` rows of `row_words` words, the cell origin + (x, y) bit x % 32 of its row's
// word x / 32.
const LAND_COVER_WORD_BITS: u32 = 32u;
struct LandCover {
  origin: vec2<i32>,
  row_words: u32,
  rows: u32,
  words: array<u32>,
}
@group(3) @binding(114) var<storage, read> land_cover: LandCover;

// Whether a floor or roof the statics draw covers the land of `cell` (LandCoverMask::covers).
fn land_cell_covered(cell: vec2<i32>) -> bool {
  let local = cell - land_cover.origin;
  if (any(local < vec2<i32>(0)) || u32(local.y) >= land_cover.rows
      || u32(local.x) >= land_cover.row_words * LAND_COVER_WORD_BITS) {
    return false;
  }
  let word = land_cover.words[u32(local.y) * land_cover.row_words + u32(local.x) / LAND_COVER_WORD_BITS];
  return ((word >> (u32(local.x) % LAND_COVER_WORD_BITS)) & 1u) != 0u;
}
// Compact Classic art.mul land diamonds for flat wet terrain (layer 0 = absent).
@group(3) @binding(115) var classic_land_art_atlas: texture_2d_array<f32>;
// Rgba32Uint texel = [atlas layer, physical width, physical height, upscale factor].
@group(3) @binding(116) var classic_land_art_lookup: texture_2d<u32>;
// First and last retained pass payloads per 32x32 chunk; 65535 means not prepared.
@group(3) @binding(117) var ec_terrain_bases: texture_2d<u32>;
@group(3) @binding(118) var ec_terrain_stacks: texture_2d_array<u32>;
// The scene's values of the frame, one buffer for the land, art and ground materials (mesh_material.rs
// SCENE_FRAME_BUFFER).
@group(3) @binding(119) var<storage, read> scene_frame: SceneFrame;
// UOD-Painterly's grunge field, shared with the art and ground materials (postprocess/grunge.wesl, mesh_material.rs
// GRUNGE_FIELD_IMAGE): repeating, bilinear.
@group(3) @binding(121) var grunge_field_texture: texture_2d<f32>;
@group(3) @binding(122) var grunge_field_sampler: sampler;

// ============================================================================
// Grid / chunk constants
// ============================================================================

const CHUNK_TILE_NUM_DIM: u32 = 8u;
const DATA_GRID_BORDER:   i32 = 2;
