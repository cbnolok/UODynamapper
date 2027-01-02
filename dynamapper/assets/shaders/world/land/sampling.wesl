// ============================================================================
// land::sampling — Texture sampling helpers for terrain tile albedo.
//
//  Provides direct texture sampling, an optional blur from pre-blurred copies (blurred_albedo), and unsharp-mask
//  sharpening (apply_sharpening).
// ============================================================================
//
// EC land texture world-space tiling
// ===================================
// The Enhanced Client (EC) stores terrain textures as large, tileable images
// (often 64×64 up to 512×512 pixels).  They are NOT designed to fit inside a
// single tile; instead, the EC renders them using world-space UV coordinates:
//
//   uv = world_position.xz / stretch
//
// where "stretch" is the number of world tiles covered by one texture
// repetition.  We derive stretch from the texture's pixel width:
//
//   stretch = texture_extent.x / CC_TILE_PX
//
// CC_TILE_PX = 44.0  — the classic-client isometric tile width in pixels,
// which is also the world-unit denominator used by the EC renderer.
// A 44-px texture repeats once per tile (stretch = 1).  A 176-px texture
// repeats once every 4 tiles (stretch = 4), and so on.
//
// The sampler is configured with AddressMode::Repeat so the fract()-wrapped
// UV tiles seamlessly across the terrain grid.
// ============================================================================


import package::shaders::world::common_bindings::{LandEffectsUniform};
import package::shaders::world::land::land_bindings::{TileUniform, tex_small, tex_big, land_page_atlas, land_blur_levels, LAND_BLUR_LEVELS, land_page_lookup, land_page_lookup_texel, LAND_PAGE_LOOKUP_TILE_CAPACITY, LAND_PAGE_LOOKUP_PAGE_INDEX_MASK, tex_small_sampler, scene_frame, classic_land_art_atlas, classic_land_art_lookup, texture_variation, LAND_TEXTURE_VARIATION_MATERIAL_CAPACITY,
  LAND_LINEAR_FILTERING, LAND_TEXTURE_FILTER, LAND_TEXTURE_VARIATION, LAND_CC_TRANSITIONS};
import package::shaders::world::pixel_art_filters::{pixel_art_uv_iq, pixel_art_uv_iq_grad};
import package::shaders::world::client_filter::{client_filtered_rect_sampled, TEXTURE_FILTER_CLIENT_BILINEAR};
import package::shaders::world::texture_data::texture_color_rgb;
import package::shaders::world::ec_liquid::{ec_liquid_slot, ec_liquid_sample, ec_liquid_texture_uv, ec_liquid_world_uv,
  ec_liquid_environment_uv, ec_lookup_record};

// Width in pixels of one Classic Client isometric tile — the world-unit
// denominator shared by both CC and EC coordinate systems.
const CC_TILE_PX: f32 = 44.0;
const LAND_PAGE_LOOKUP_ROLE_BASE: u32 = 0u;
const LAND_PAGE_LOOKUP_ROLE_DETAIL: u32 = 1u;
const LAND_PAGE_LOOKUP_ROLE_MASK: u32 = 2u;
const LAND_PAGE_LOOKUP_ROLE_NORMAL: u32 = 3u;
// The water's main colour, or the bump layer's environment map (item 4).
const LAND_PAGE_LOOKUP_ROLE_ENVIRONMENT: u32 = 4u;
// The bump layer's stage 4 states (UOBumpMapTerrainLayer::Draw 0x00597f00): BUMPENVMAT00..11 the identity,
// BUMPENVLSCALE 1, BUMPENVLOFFSET 0.
const EC_BUMP_ENVIRONMENT_MATRIX: mat2x2<f32> = mat2x2<f32>(1.0, 0.0, 0.0, 1.0);
const EC_BUMP_LUMINANCE_SCALE: f32 = 1.0;
const EC_BUMP_LUMINANCE_OFFSET: f32 = 0.0;
// The smallest texture blur radius in screen pixels: a smaller one blurs exactly as this one does.
const BLUR_RADIUS_MIN_PIXELS: f32 = 0.5;

// Derivatives of unwrapped world XZ, captured before per-material control flow.
struct LandGradients {
  dx: vec2<f32>,
  dy: vec2<f32>,
}

fn ec_tile_stretch(tile: TileUniform) -> f32 {
  let tile_w = max(f32(tile.texture_extent.x), 1.0);
  return select(tile_w / CC_TILE_PX, tile.texture_stretch, tile.texture_stretch > 0.0);
}

fn ec_tile_gradients(world: LandGradients, tile: TileUniform) -> LandGradients {
  let stretch = ec_tile_stretch(tile);
  return LandGradients(world.dx / stretch, world.dy / stretch);
}

struct LandLookupSlot {
  present: bool,
  texture_layer: u32,
  texture_origin: vec2<u32>,
  texture_extent: vec2<u32>,
  texture_stretch: f32,
};

// ============================================================================
// EC-specific world-space UV helper
// ============================================================================

// Compute the world-space tiling UV for an EC texture.
// The stretch (tiles per repetition) is derived from the texture's pixel width:
//   stretch = texture_extent.x / CC_TILE_PX
// We then wrap with fract() so the texture tiles indefinitely.
// world_xz: the fragment's world-space X and Z coordinates (in tile units).
fn ec_world_uv(world_xz: vec2<f32>, tile: TileUniform) -> vec2<f32> {
  // How many world tiles one texture repetition covers.
  // A 44-px EC texture maps exactly to 1 tile; a 176-px one to 4 tiles, etc.
  let stretch = ec_tile_stretch(tile);
  // World-space UV — wraps to [0,1) so the texture tiles infinitely.
  return fract(world_xz / stretch);
}

fn ec_lookup_uv(payload: u32, role: u32) -> vec2<i32> {
  return land_page_lookup_texel(role * LAND_PAGE_LOOKUP_TILE_CAPACITY + payload);
}

fn read_ec_lookup_slot(payload: u32, role: u32) -> LandLookupSlot {
  let slot = textureLoad(land_page_lookup, ec_lookup_uv(payload, role), 0);
  let packed_wh = slot.w;
  let w = packed_wh & 0xFFFFu;
  let h = packed_wh >> 16u;
  let page_index = slot.x & LAND_PAGE_LOOKUP_PAGE_INDEX_MASK;
  let stretch_q8 = slot.x >> 16u;
  return LandLookupSlot(
    w != 0u || h != 0u,
    page_index,
    vec2<u32>(slot.y, slot.z),
    vec2<u32>(w, h),
    f32(stretch_q8) / 256.0,
  );
}

fn ec_slot_stretch(slot: LandLookupSlot) -> f32 {
  let tile_w = max(f32(slot.texture_extent.x), 1.0);
  return select(tile_w / CC_TILE_PX, slot.texture_stretch, slot.texture_stretch > 0.0);
}

fn ec_slot_world_uv(world_xz: vec2<f32>, slot: LandLookupSlot) -> vec2<f32> {
  return fract(world_xz / ec_slot_stretch(slot));
}

// The screen gradients of ec_slot_world_uv.
fn ec_slot_gradients(world: LandGradients, slot: LandLookupSlot) -> LandGradients {
  let stretch = ec_slot_stretch(slot);
  return LandGradients(world.dx / stretch, world.dy / stretch);
}

// `gradients` are the screen derivatives of `uv`.
fn sample_ec_lookup_slot_rgba(uv: vec2<f32>, slot: LandLookupSlot, gradients: LandGradients) -> vec4<f32> {
  let layer: i32 = i32(slot.texture_layer);
  let tile_dims = max(vec2<f32>(slot.texture_extent), vec2<f32>(1.0));
  let use_linear = LAND_LINEAR_FILTERING;

  if (LAND_TEXTURE_FILTER == TEXTURE_FILTER_CLIENT_BILINEAR) {
    // The page textures repeat across the world, so the client's taps wrap within the slot.
    return client_filtered_rect_sampled(land_page_atlas, tex_small_sampler, layer, vec2<i32>(slot.texture_origin),
      vec2<i32>(slot.texture_extent), uv * tile_dims, true,
      gradients.dx * tile_dims, gradients.dy * tile_dims, scene_frame.client_view_scale);
  }

  if (use_linear) {
    let atlas_dims = vec2<f32>(textureDimensions(land_page_atlas));
    let seam_uv = pixel_art_uv_iq_grad(uv, tile_dims, gradients.dx, gradients.dy);
    let local_px = clamp(seam_uv * tile_dims, vec2<f32>(0.5), tile_dims - vec2<f32>(0.5));
    let atlas_uv = (vec2<f32>(slot.texture_origin) + local_px) / atlas_dims;
    let atlas_scale = tile_dims / atlas_dims;
    return textureSampleGrad(land_page_atlas, tex_small_sampler, atlas_uv, layer,
      gradients.dx * atlas_scale, gradients.dy * atlas_scale);
  }

  let local_iuv = clamp(vec2<i32>(uv * tile_dims), vec2<i32>(0), vec2<i32>(slot.texture_extent) - 1);
  let atlas_iuv = vec2<i32>(slot.texture_origin) + local_iuv;
  return textureLoad(land_page_atlas, atlas_iuv, layer, 0);
}

fn sample_ec_lookup_slot(uv: vec2<f32>, slot: LandLookupSlot, gradients: LandGradients) -> vec3<f32> {
  return texture_color_rgb(sample_ec_lookup_slot_rgba(uv, slot, gradients).rgb);
}

// The blend factor is the mask texel's alpha alone, as in the client's SetupFourStages (0x005974f0):
// stage 1 selects D3DTA_TEXTURE alpha (no modifier) of item 2, and stage 2's BLENDCURRENTALPHA weights
// item 0 by it. The mask's RGB is never read (the shipped masks hold placeholder art there), and a
// mask without an alpha channel samples as alpha 1, item 0 alone, as Direct3D does.
fn ec_material_mask_value(mask_sample: vec4<f32>) -> f32 {
  return mask_sample.a;
}

// ============================================================================
// Land texture variation
// ============================================================================
//
// The KR and Enhanced terrain textures repeat every few cells in a grid the eye picks out. With a style's
// land_texture_variation on, the materials LandTextureVariation.kdl lists (texture_variation, land_bindings.wesl)
// draw their two colour layers through Mikkelsen's hex tiling ("Practical Real-Time Hex-Tiling", JCGT 2022): a
// triangle grid whose three vertices around a point each show the texture moved by a random offset, and turned by
// a random quarter turn where the list allows it, blended by sharpened barycentric weights that favour the
// brighter sample, so that the blend keeps the texture's contrast. The blend mask (item 2) moves through a coarser
// grid of its own, so its blobs keep their size but no longer repeat with the colours. Every tap keeps explicit
// gradients turned with it, so the filters see the same footprint as the plain tiling and draw no mip seams. The
// transform depends on the world position alone: transitions, coverage layers, blur, sharpening and the bump follow
// it. The variation fades out between two zooms; past the second every land sample takes the
// plain tiling at no extra cost.
//
// Every consumer walks the same four taps: the three hex vertices, then the plain tiling (LAND_VARIATION_PLAIN_TAP),
// which carries the weight the zoom fade leaves it (land_variation_first_tap and land_variation_has_tap). Variation
// off, the plain tap alone has weight 1, and every sum below reduces exactly to the plain sample. A frame keeps only
// the point's triangle; land_variation_tap derives each tap's offset and turn when a loop reaches it.

// Distance between the hex centres of the colour layers, and of the blend mask, in world cells.
const LAND_VARIATION_HEX_EDGE_CELLS: f32 = 2.0;
const LAND_VARIATION_MASK_HEX_EDGE_CELLS: f32 = 12.0;
// The random offsets span this many cells, in steps of 1 / LAND_VARIATION_OFFSET_STEPS_PER_CELL.
const LAND_VARIATION_OFFSET_RANGE_CELLS: f32 = 64.0;
const LAND_VARIATION_OFFSET_STEPS_PER_CELL: f32 = 8.0;
// How strongly the blend favours the brighter sample (0 not at all); Mikkelsen's barycentric weight exponent is 7
// (`land_variation_sharpen`).
const LAND_VARIATION_LUMA_CONTRAST: f32 = 0.6;
const LAND_VARIATION_LUMA_WEIGHTS: vec3<f32> = vec3<f32>(0.299, 0.587, 0.114);
// Taps whose weight is at most this are skipped.
const LAND_VARIATION_MIN_WEIGHT: f32 = 0.002;
// The smallest sum of luminance weights a blend divides by.
const LAND_VARIATION_WEIGHT_EPSILON: f32 = 1e-6;
// A colour sum's weight once the plain tap, the last, is in it.
const LAND_VARIATION_RESOLVED: f32 = -1.0;
// Added to the grid ids of the mask's grid, so that its offsets are not the colours'; added to a grid id for its
// quarter turn, so that the turn is not its offset.
const LAND_VARIATION_MASK_SALT: vec2<i32> = vec2<i32>(15485863, 32452843);
const LAND_VARIATION_TURN_SALT: vec2<i32> = vec2<i32>(7919, 104729);
// The skewed triangle grid: a world point st (in hex edges) is (st.x - st.y / sqrt(3), st.y * 2 / sqrt(3)).
const LAND_VARIATION_SKEW_X: f32 = 0.57735027;
const LAND_VARIATION_SKEW_Y: f32 = 1.15470054;
// The zooms (scene_frame.render_zoom, larger is farther out) over which the variation fades out. Its cost grows as the
// view widens (measured on Enhanced grass: +0.5 ms at zoom 1, +2 ms at 6, +4 ms at 11) while the repetition it hides
// does not fade, so it ends where shade_land's level of detail drops blur and sharpening (zoom 10, main.wesl).
const LAND_VARIATION_FADE_START_ZOOM: f32 = 8.0;
const LAND_VARIATION_FADE_END_ZOOM: f32 = 10.0;
// The last tap of a variation frame, the plain tiling, after its three hex vertices.
const LAND_VARIATION_PLAIN_TAP: u32 = 3u;
// The quarter turns a rotating material's hex vertex picks from.
const LAND_VARIATION_QUARTER_TURNS: u32 = 4u;
// The texture source of the EC-layout materials, KR's and Enhanced's (tile_atlas.rs LAND_SOURCE_EC_ATLAS).
const LAND_SOURCE_EC_ATLAS: u32 = 2u;
// The coverage parameters' lookup role (coverage.wesl), whose x is the material id.
const LAND_PAGE_LOOKUP_ROLE_COVERAGE_PARAMS: u32 = 6u;
// The package-local material id: the secondary EC-layout package's ids carry 1 << 24 on top
// (SECONDARY_PACKAGE_MATERIAL_ID_OFFSET in render/terrain/coverage.rs), and both packages number alike.
const LAND_MATERIAL_ID_MASK: u32 = 0xFFFFFFu;
// The bitmask's layout (content/land_texture_variation.rs): two bits per material, sixteen materials per word.
const LAND_VARIATION_BITS_PER_MATERIAL: u32 = 2u;
const LAND_VARIATION_MATERIALS_PER_WORD: u32 = 16u;
const LAND_VARIATION_WORDS_PER_VEC4: u32 = 4u;
const LAND_VARIATION_ELIGIBLE_BIT: u32 = 1u;
const LAND_VARIATION_ROTATE_BIT: u32 = 2u;

// Whether a tile's material varies, and turns its taps. How strongly is the view's, the same for every fragment
// (land_variation_zoom_fade): kept here, it was one more value live through the taps, where a flag takes none of the
// registers they are short of.
struct LandVariation {
  varied: bool,
  rotate: bool,
}

// The triangle of the hex grid around a world point: its three vertices are taps 0 to 2, the plain tiling tap 3.
struct LandVariationFrame {
  // Whether the point is in its grid cell's upper triangle (1) or its lower one (0).
  upper: bool,
  // The hex vertices' weights, summing to 1.
  weights: vec3<f32>,
  varied: bool,
  rotate: bool,
}

// One tap of a frame: it reads the world point turn * (p - origin) + shift; the plain tap reads p.
struct LandVariationTap {
  plain: bool,
  // The turn, in quarters (land_variation_turned).
  turns: u32,
  origin: vec2<f32>,
  shift: vec2<f32>,
  // The tap's weight in the sample, and a hex vertex's share of the varied part.
  weight: f32,
  share: f32,
}

// The bits of a material in the list: LAND_VARIATION_ELIGIBLE_BIT, LAND_VARIATION_ROTATE_BIT.
fn land_texture_variation_bits(material_id: u32) -> u32 {
  if (material_id >= LAND_TEXTURE_VARIATION_MATERIAL_CAPACITY) {
    return 0u;
  }
  let word = material_id / LAND_VARIATION_MATERIALS_PER_WORD;
  let packed = texture_variation.materials[word / LAND_VARIATION_WORDS_PER_VEC4][word % LAND_VARIATION_WORDS_PER_VEC4];
  let shift = (material_id % LAND_VARIATION_MATERIALS_PER_WORD) * LAND_VARIATION_BITS_PER_MATERIAL;
  return (packed >> shift) & ((1u << LAND_VARIATION_BITS_PER_MATERIAL) - 1u);
}

// How strongly the varying materials vary at the view's zoom: 1 fully, 0 the plain tiling.
fn land_variation_zoom_fade() -> f32 {
  return 1.0 - smoothstep(LAND_VARIATION_FADE_START_ZOOM, LAND_VARIATION_FADE_END_ZOOM, scene_frame.render_zoom);
}

// How strongly a frame varies: 0, the plain tiling, where its material does not.
fn land_variation_fade(frame: LandVariationFrame) -> f32 {
  return select(0.0, land_variation_zoom_fade(), frame.varied);
}

// The variation of a tile: none unless the style has it on, the view is near enough and the tile is an EC-layout
// material the list names. The zoom and the flag come first, so that a plain view reads no lookup.
fn land_texture_variation(tile: TileUniform) -> LandVariation {
  var variation = LandVariation(false, false);
  if (!LAND_TEXTURE_VARIATION || tile.texture_size != LAND_SOURCE_EC_ATLAS) {
    return variation;
  }
  if (land_variation_zoom_fade() <= 0.0 || tile.texture_payload >= LAND_PAGE_LOOKUP_TILE_CAPACITY) {
    return variation;
  }
  let params = textureLoad(land_page_lookup, ec_lookup_uv(tile.texture_payload, LAND_PAGE_LOOKUP_ROLE_COVERAGE_PARAMS), 0);
  if (params.w == 0u) {
    return variation;
  }
  let bits = land_texture_variation_bits(params.x & LAND_MATERIAL_ID_MASK);
  if ((bits & LAND_VARIATION_ELIGIBLE_BIT) == 0u) {
    return variation;
  }
  variation.varied = true;
  variation.rotate = (bits & LAND_VARIATION_ROTATE_BIT) != 0u;
  return variation;
}

// A hash of a grid id to two values in [0, 1) (pcg2d, Jarzynski and Olano 2020).
fn land_variation_hash(id: vec2<i32>) -> vec2<f32> {
  const PCG_MULTIPLIER: u32 = 1664525u;
  const PCG_INCREMENT: u32 = 1013904223u;
  const PCG_SHIFT: u32 = 16u;
  const TWO_POW_32: f32 = 4294967296.0;
  var v = vec2<u32>(bitcast<u32>(id.x), bitcast<u32>(id.y)) * PCG_MULTIPLIER + vec2<u32>(PCG_INCREMENT);
  v.x += v.y * PCG_MULTIPLIER;
  v.y += v.x * PCG_MULTIPLIER;
  v = v ^ (v >> vec2<u32>(PCG_SHIFT));
  v.x += v.y * PCG_MULTIPLIER;
  v.y += v.x * PCG_MULTIPLIER;
  v = v ^ (v >> vec2<u32>(PCG_SHIFT));
  return vec2<f32>(v) / TWO_POW_32;
}

// As land_variation_turned, by a rotation's products: for a tap's point, whose last bit decides the texel of a pixel
// centred on a texel's edge. The gradients take the selects, which keep fewer values live.
fn land_variation_turned_point(v: vec2<f32>, turns: u32) -> vec2<f32> {
  let sign = 1.0 - f32(turns & 2u);
  let odd = (turns & 1u) != 0u;
  let cosine = select(sign, 0.0, odd);
  let sine = select(0.0, sign, odd);
  return vec2<f32>(cosine * v.x - sine * v.y, sine * v.x + cosine * v.y);
}

// `v` turned by `turns` quarter turns, 0 to 3.
fn land_variation_turned(v: vec2<f32>, turns: u32) -> vec2<f32> {
  let odd = select(v, vec2<f32>(-v.y, v.x), (turns & 1u) != 0u);
  return select(odd, -odd, (turns & 2u) != 0u);
}

// A world point on the skewed triangle grid of edge `edge` cells: the whole parts are its grid cell.
fn land_variation_skewed(world_xz: vec2<f32>, edge: f32) -> vec2<f32> {
  let st = world_xz / edge;
  return vec2<f32>(st.x - LAND_VARIATION_SKEW_X * st.y, LAND_VARIATION_SKEW_Y * st.y);
}

// The frame of the triangle grid of edge `edge` cells around a world point. A plain variation leaves the hex
// weights 0.
fn land_variation_frame(world_xz: vec2<f32>, edge: f32, variation: LandVariation) -> LandVariationFrame {
  var frame: LandVariationFrame;
  if (!variation.varied) {
    return frame;
  }
  frame.varied = true;
  frame.rotate = variation.rotate;
  let f = fract(land_variation_skewed(world_xz, edge));
  // The point's triangle, lower (s 0) or upper (s 1), and its barycentric weights for the vertices
  // cell + (s, s), cell + (s, 1 - s) and cell + (1 - s, s).
  let z = 1.0 - f.x - f.y;
  frame.upper = z < 0.0;
  let s = select(0.0, 1.0, frame.upper);
  let s2 = 2.0 * s - 1.0;
  let barycentric = vec3<f32>(-z * s2, s - f.y * s2, s - f.x * s2);
  let sharpened = land_variation_sharpen(max(barycentric, vec3<f32>(0.0)));
  frame.weights = sharpened / (sharpened.x + sharpened.y + sharpened.z);
  return frame;
}

// Barycentric weights to the power 7, Mikkelsen's exponent, by four multiplications: pow is two transcendental
// instructions a component, and the frame is made for every land sample site, which took UOD-Painterly's frame 0.14-0.33
// ms more at 1900 x 1000.
fn land_variation_sharpen(b: vec3<f32>) -> vec3<f32> {
  let b2 = b * b;
  return b2 * b2 * b2 * b;
}

// Tap i of a frame of the grid of edge `edge`, its grid ids moved by `salt`. Both are the call's constants rather than
// the frame's fields, where a plain frame's zeros made them values live through the taps. A hex vertex's offset and turn
// come from a hash of its grid id, computed here rather than kept in arrays in the frame: dynamically indexed arrays
// made the land shader much slower to compile.
fn land_variation_tap(frame: LandVariationFrame, i: u32, world_xz: vec2<f32>, edge: f32, salt: vec2<i32>) -> LandVariationTap {
  var tap = LandVariationTap(true, 0u, vec2<f32>(0.0), vec2<f32>(0.0),
    1.0 - land_variation_fade(frame), 0.0);
  if (i == LAND_VARIATION_PLAIN_TAP) {
    return tap;
  }
  let s = select(0, 1, frame.upper);
  // The cell is found again rather than kept in the frame, two more values live through the taps.
  let cell = vec2<i32>(floor(land_variation_skewed(world_xz, edge)));
  let vertex_id = cell + vec2<i32>(select(s, 1 - s, i == 2u), select(s, 1 - s, i == 1u));
  let vertex = vec2<f32>(vertex_id);
  // The select, always `edge` here, keeps the compiler from folding the edge into the skew: that rounds the centre
  // differently, which moves the pixels whose centre lies on a texel's edge to the next texel.
  let centre = vec2<f32>(vertex.x + 0.5 * vertex.y, vertex.y / LAND_VARIATION_SKEW_Y) * select(0.0, edge, frame.varied);
  let id = vertex_id + salt;
  let offset = floor(land_variation_hash(id) * LAND_VARIATION_OFFSET_RANGE_CELLS * LAND_VARIATION_OFFSET_STEPS_PER_CELL)
    / LAND_VARIATION_OFFSET_STEPS_PER_CELL;
  tap.turns = select(0u, u32(land_variation_hash(id + LAND_VARIATION_TURN_SALT).x * f32(LAND_VARIATION_QUARTER_TURNS)),
    frame.rotate);
  tap.plain = false;
  tap.origin = centre;
  tap.shift = centre + offset;
  tap.share = frame.weights[i];
  tap.weight = tap.share * land_variation_zoom_fade();
  return tap;
}

// The taps a loop over a frame walks, from the first while there is one (land_variation_has_tap): the plain tiling alone
// when the variation is off, the hex vertices alone when it is in full. Both depend on the frame, so that the shader
// compilers keep each loop rolled: unrolled, every land sample site would inline its texture reads four times over.
fn land_variation_first_tap(frame: LandVariationFrame) -> u32 {
  return select(LAND_VARIATION_PLAIN_TAP, 0u, frame.varied);
}

// Whether the frame has tap i. It asks the frame rather than an end tap, one more value live through the taps.
fn land_variation_has_tap(frame: LandVariationFrame, i: u32) -> bool {
  return i < LAND_VARIATION_PLAIN_TAP || (i == LAND_VARIATION_PLAIN_TAP && land_variation_has_plain_tap(frame));
}

// Whether the plain tiling weighs anything: the material does not vary, or not in full.
fn land_variation_has_plain_tap(frame: LandVariationFrame) -> bool {
  return !frame.varied || land_variation_zoom_fade() < 1.0;
}

// Whether tap i is sampled: a hex vertex above LAND_VARIATION_MIN_WEIGHT, the plain tiling whenever it weighs
// anything, so that the plain path stays exact.
fn land_variation_tap_active(frame: LandVariationFrame, i: u32) -> bool {
  if (i == LAND_VARIATION_PLAIN_TAP) {
    return land_variation_has_plain_tap(frame);
  }
  return frame.weights[i] * land_variation_zoom_fade() > LAND_VARIATION_MIN_WEIGHT;
}

// The world point a tap reads for the world point p.
fn land_variation_tap_point(tap: LandVariationTap, p: vec2<f32>) -> vec2<f32> {
  if (tap.plain) {
    return p;
  }
  return land_variation_turned_point(p - tap.origin, tap.turns) + tap.shift;
}

// The screen gradients of a tap's point: those of the world point's, turned with it. Each texture of a material takes
// them from its own gradients, scaled to its stretch first: turned before, the world's were four more values live
// through the first texture's taps, for the second's.
fn land_variation_tap_gradients(tap: LandVariationTap, gradients: LandGradients) -> LandGradients {
  return LandGradients(land_variation_turned(gradients.dx, tap.turns), land_variation_turned(gradients.dy, tap.turns));
}

// How much a hex vertex's colour counts in the blend: brighter samples more, keeping the texture's contrast.
fn land_variation_luma_weight(color: vec3<f32>) -> f32 {
  return mix(1.0, dot(color, LAND_VARIATION_LUMA_WEIGHTS), LAND_VARIATION_LUMA_CONTRAST);
}

// Accumulates the colours of a frame's taps: the hex vertices by their weights and luminance, the plain tap apart.
struct LandVariationColorSum {
  color: vec3<f32>,
  weight: f32,
}

fn land_variation_add_color(sum: ptr<function, LandVariationColorSum>, tap: LandVariationTap, color: vec3<f32>,
    frame: LandVariationFrame) {
  if (tap.plain) {
    (*sum).color = land_variation_faded_color(*sum, frame) + color * (1.0 - land_variation_fade(frame));
    (*sum).weight = LAND_VARIATION_RESOLVED;
  } else {
    let weight = tap.share * land_variation_luma_weight(color);
    (*sum).color += color * weight;
    (*sum).weight += weight;
  }
}

// The hex vertices' colour by the weight the zoom fade gives them; black without one.
fn land_variation_faded_color(sum: LandVariationColorSum, frame: LandVariationFrame) -> vec3<f32> {
  return select(vec3<f32>(0.0), sum.color / max(sum.weight, LAND_VARIATION_WEIGHT_EPSILON), sum.weight > 0.0) * land_variation_fade(frame);
}

// The varied colour faded with the plain one; the plain colour exactly when the variation is off.
fn land_variation_resolve_color(sum: LandVariationColorSum, frame: LandVariationFrame) -> vec3<f32> {
  return select(land_variation_faded_color(sum, frame), sum.color, sum.weight == LAND_VARIATION_RESOLVED);
}

// The blend mask's value at a world point, through the mask's own grid when the material varies.
fn ec_material_mask_value_varied(world_xz: vec2<f32>, mask: LandLookupSlot, world: LandGradients, variation: LandVariation) -> f32 {
  let frame = land_variation_frame(world_xz, LAND_VARIATION_MASK_HEX_EDGE_CELLS, variation);
  var value = 0.0;
  // One call site in a loop: every land sample inlines its texture reads.
  for (var i = land_variation_first_tap(frame); land_variation_has_tap(frame, i); i++) {
    if (land_variation_tap_active(frame, i)) {
      let tap = land_variation_tap(frame, i, world_xz, LAND_VARIATION_MASK_HEX_EDGE_CELLS, LAND_VARIATION_MASK_SALT);
      let mask_uv = ec_slot_world_uv(land_variation_tap_point(tap, world_xz), mask);
      let mask_gradients = land_variation_tap_gradients(tap, ec_slot_gradients(world, mask));
      value += ec_material_mask_value(sample_ec_lookup_slot_rgba(mask_uv, mask, mask_gradients))
        * tap.weight;
    }
  }
  return value;
}

// An EC material's colour: item 0 (base) and item 1 (detail) blended by the alpha of item 2 (mask). Every tap takes
// its base uv from its point, the plain tiling's quantized to `quantize_cells` cells when that is above 0 (the
// adaptive cheap path). The plain uv is made in the loop rather than passed in, so that it is not live through the
// taps (docs/agent_notes/shader_compile_progress.md, "The land pipeline at 8 waves").
fn sample_ec_material_albedo(world_xz: vec2<f32>, tile: TileUniform, world: LandGradients,
    quantize_cells: f32) -> vec3<f32> {
  let mask = read_ec_lookup_slot(tile.texture_payload, LAND_PAGE_LOOKUP_ROLE_MASK);
  let layered = mask.present && read_ec_lookup_slot(tile.texture_payload, LAND_PAGE_LOOKUP_ROLE_DETAIL).present;
  let variation = land_texture_variation(tile);
  var mask_value = 1.0;
  if (layered) {
    mask_value = ec_material_mask_value_varied(world_xz, mask, world, variation);
  }
  let frame = land_variation_frame(world_xz, LAND_VARIATION_HEX_EDGE_CELLS, variation);
  var sum = LandVariationColorSum(vec3<f32>(0.0), 0.0);
  // One base and one detail sample site: every land sample inlines its filter, so fewer call sites compile faster.
  for (var i = land_variation_first_tap(frame); land_variation_has_tap(frame, i); i++) {
    if (land_variation_tap_active(frame, i)) {
      let tap = land_variation_tap(frame, i, world_xz, LAND_VARIATION_HEX_EDGE_CELLS, vec2<i32>(0));
      let p = land_variation_tap_point(tap, world_xz);
      let base = read_ec_lookup_slot(tile.texture_payload, LAND_PAGE_LOOKUP_ROLE_BASE);
      var uv = ec_slot_world_uv(p, base);
      if (i == LAND_VARIATION_PLAIN_TAP && quantize_cells > 0.0) {
        uv = (floor(uv * quantize_cells) + vec2<f32>(0.5)) / quantize_cells;
      }
      var color = sample_ec_lookup_slot(uv, base, land_variation_tap_gradients(tap, ec_slot_gradients(world, base)));
      if (layered) {
        let detail = read_ec_lookup_slot(tile.texture_payload, LAND_PAGE_LOOKUP_ROLE_DETAIL);
        let detail_color = sample_ec_lookup_slot(ec_slot_world_uv(p, detail), detail,
          land_variation_tap_gradients(tap, ec_slot_gradients(world, detail)));
        // The client's SetupFourStages: item0 · a + item1 · (1 − a), a = the blend item alpha
        // (base = item 0, detail = item 1).
        color = mix(detail_color, color, mask_value);
      }
      land_variation_add_color(&sum, tap, color, frame);
    }
  }
  return land_variation_resolve_color(sum, frame);
}

fn ec_material_has_liquid_normal(tile: TileUniform) -> bool {
  return read_ec_lookup_slot(tile.texture_payload, LAND_PAGE_LOOKUP_ROLE_NORMAL).present;
}

// The bump layer's environment map (UOBumpMapTerrainLayer::Draw 0x00597f00, material 8, snow; uosa_terrain_layers.md,
// §2): with six stages the client sets stage 4 to BUMPENVMAPLUMINANCE on item 3 (identity matrix, LSCALE 1,
// LOFFSET 0; the colour of stages 0..3 passes through) and stage 5 to ADD(item 4, CURRENT), item 4's coordinates
// the camera-space reflection vector. Item 3's (R, G) move item 4's coordinates after its texture transform, and its
// luminance, clamped to [0, 1] after the scale and offset, scales item 4's colour. Returns the encoded colour stage 5
// adds to the lit material, black for every material without both items (only the bump class binds role 4 outside
// the liquids, which take `ec_liquid::sample_ec_liquid`). Item 3 is unsigned DXT1, read unexpanded as the water's
// du/dv is (ec_liquid.wesl); it stays still (the bump layer sets no texture translation) and keeps the plain tiling
// under the land texture variation, which only the colour layers take. The luminance is item 3's blue, the L of
// Direct3D's bump-luminance formats; the shipped item 3 is blue 255 in every texel, so it is 1. shade_land calls it only
// for a tile with TERRAIN_FLAG_BUMP_ENVIRONMENT (land_bindings.wesl), the materials that bind both items. Both
// are always filtered, whatever Texture Smoothness is, as the liquids' textures are and as the client filters them (map
// flags 0x3100, UOSA 4.0.102.3, 0x461590). The snow's own colour layers follow the setting, as all other land does.
fn sample_ec_bump_environment(payload: u32, world_xz: vec2<f32>, reflection_uv: vec2<f32>) -> vec3<f32> {
  let environment = ec_liquid_slot(land_page_lookup, payload, LAND_PAGE_LOOKUP_ROLE_ENVIRONMENT);
  if (!environment.present) {
    return vec3<f32>(0.0);
  }
  let bump = ec_liquid_slot(land_page_lookup, payload, LAND_PAGE_LOOKUP_ROLE_NORMAL);
  if (!bump.present) {
    return vec3<f32>(0.0);
  }
  let bump_uv = ec_liquid_texture_uv(ec_liquid_world_uv(world_xz), bump.stretch, vec2<f32>(0.0));
  let bump_texel = ec_liquid_sample(land_page_atlas, tex_small_sampler, bump, bump_uv, true, true);
  let environment_uv = ec_liquid_environment_uv(reflection_uv, environment.stretch)
    + EC_BUMP_ENVIRONMENT_MATRIX * bump_texel.rg;
  let luminance = clamp(bump_texel.b * EC_BUMP_LUMINANCE_SCALE + EC_BUMP_LUMINANCE_OFFSET, 0.0, 1.0);
  return ec_liquid_sample(land_page_atlas, tex_small_sampler, environment, environment_uv, true, true).rgb * luminance;
}

// ============================================================================
// Basic albedo sampling
// ============================================================================

struct ClassicLandArtSlot {
  layer: u32,
  extent: vec2<u32>,
};

fn read_classic_land_art_slot(tile_payload: u32) -> ClassicLandArtSlot {
  let slot = ec_lookup_record(classic_land_art_lookup, tile_payload);
  return ClassicLandArtSlot(slot.x, vec2<u32>(slot.y, slot.z));
}

fn classic_land_art_is_present(tile_payload: u32) -> bool {
  return read_classic_land_art_slot(tile_payload).layer != 0u;
}

// Classic land art stores an isometric diamond in a square bitmap, while the
// terrain mesh is an axis-aligned XZ cell. Inverse of the flat static quad's
// geometry (world_x = art_u + art_v - 0.5, world_z = art_v - art_u + 0.5).
fn classic_flat_art_uv_from_world_cell_uv(world_cell_uv: vec2<f32>) -> vec2<f32> {
  return vec2<f32>(
    0.5 + 0.5 * (world_cell_uv.x - world_cell_uv.y),
    0.5 * (world_cell_uv.x + world_cell_uv.y),
  );
}

fn sample_classic_land_art(world_cell_uv: vec2<f32>, tile_payload: u32) -> vec3<f32> {
  let slot = read_classic_land_art_slot(tile_payload);
  let tile_dims = max(vec2<f32>(slot.extent), vec2<f32>(1.0));
  let atlas_dims = vec2<f32>(textureDimensions(classic_land_art_atlas).xy);
  let art_uv = classic_flat_art_uv_from_world_cell_uv(world_cell_uv);
  let layer = i32(slot.layer);

  if (LAND_LINEAR_FILTERING) {
    let seam_uv = pixel_art_uv_iq(art_uv, tile_dims);
    let local_px = clamp(seam_uv * tile_dims, vec2<f32>(0.5), tile_dims - vec2<f32>(0.5));
    let atlas_uv = local_px / atlas_dims;
    return textureSample(classic_land_art_atlas, tex_small_sampler, atlas_uv, layer).rgb;
  }

  let local_iuv = clamp(
    vec2<i32>(art_uv * tile_dims),
    vec2<i32>(0),
    vec2<i32>(slot.extent) - vec2<i32>(1),
  );
  return textureLoad(classic_land_art_atlas, local_iuv, layer, 0).rgb;
}

// Texture source modes of a tile (tile_atlas.rs LAND_SOURCE_*; atlas.wesl): no land source has the id, or it is
// Classic land without a texmap, drawn from its land art as the Classic client draws it (routing.rs).
const LAND_SOURCE_MISSING: u32 = 3u;
const LAND_SOURCE_CLASSIC_ART: u32 = 5u;
// Classic land the Classic client does not draw: the fragment is discarded (main.wesl). A neighbour's sample of it,
// for a transition or a blur tap, is black, the colour behind the land.
const LAND_SOURCE_NODRAW: u32 = 6u;
const LAND_NODRAW_COLOR: vec3<f32> = vec3<f32>(0.0);
// The missing-texture pattern: a checker of this many cells per tile side, in two colours no terrain has.
const MISSING_TEXTURE_CHECKER_CELLS: f32 = 4.0;
const MISSING_TEXTURE_COLOR_A: vec3<f32> = vec3<f32>(1.0, 0.0, 1.0);
const MISSING_TEXTURE_COLOR_B: vec3<f32> = vec3<f32>(0.0, 0.0, 0.0);

fn missing_texture_pattern(uv: vec2<f32>) -> vec3<f32> {
  let cell = vec2<i32>(floor(fract(uv) * MISSING_TEXTURE_CHECKER_CELLS));
  return select(MISSING_TEXTURE_COLOR_B, MISSING_TEXTURE_COLOR_A, ((cell.x + cell.y) & 1) == 0);
}

// Single-tap albedo: linear (textureSample) or nearest (textureLoad).
// For CC/array tiles, uv is the [0,1) coordinate within the tile.
// For EC atlas tiles, uv must already be the world-space tiling UV (see ec_world_uv);
// gradients are the continuous world footprint divided by this material's stretch.
// It returns once, at its end, as sample_tile_albedo_grad does: the land pass loop inlines both, and their early
// returns from inside the source branches kept the colours of the previous pass live through the loop (compose_land,
// main.wesl).
fn sample_tile_albedo(uv: vec2<f32>, tile: TileUniform, gradients: LandGradients) -> vec3<f32> {
  let layer: i32 = i32(tile.texture_layer);
  let use_linear = LAND_LINEAR_FILTERING;

  var albedo: vec3<f32>;
  if (tile.texture_size == LAND_SOURCE_MISSING) {
    albedo = missing_texture_pattern(uv);
  } else if (tile.texture_size == LAND_SOURCE_NODRAW) {
    albedo = LAND_NODRAW_COLOR;
  } else if (tile.texture_size == LAND_SOURCE_CLASSIC_ART) {
    albedo = sample_classic_land_art(fract(uv), tile.texture_payload);
  } else if (tile.texture_size == 2u || tile.texture_size == 4u) {
    // Page-atlas path. For EC (2) the caller passes world-space tiling UVs.
    // For CC atlas (4) the caller passes per-tile local UVs.
    // Map the tiling UV → atlas pixel coordinates within this texture's slot.
    let tile_dims = max(vec2<f32>(tile.texture_extent), vec2<f32>(1.0));
    let atlas_dims = vec2<f32>(textureDimensions(land_page_atlas));
    if (use_linear) {
      // Sub-pixel bias keeps samples inside the texture's atlas region.
      var seam_uv: vec2<f32>;
      if (tile.texture_size == 2u) {
        seam_uv = pixel_art_uv_iq_grad(uv, tile_dims, gradients.dx, gradients.dy);
      } else {
        seam_uv = pixel_art_uv_iq(uv, tile_dims);
      }
      let local_px = clamp(seam_uv * tile_dims, vec2<f32>(0.5), tile_dims - vec2<f32>(0.5));
      let atlas_uv = (vec2<f32>(tile.texture_origin) + local_px) / atlas_dims;
      if (tile.texture_size == 2u) {
        let atlas_scale = tile_dims / atlas_dims;
        let color = textureSampleGrad(land_page_atlas, tex_small_sampler, atlas_uv, layer,
          gradients.dx * atlas_scale, gradients.dy * atlas_scale).rgb;
        albedo = texture_color_rgb(color);
      } else {
        albedo = textureSample(land_page_atlas, tex_small_sampler, atlas_uv, layer).rgb;
      }
    } else {
      let local_iuv = clamp(vec2<i32>(uv * tile_dims), vec2<i32>(0), vec2<i32>(tile.texture_extent) - 1);
      let atlas_iuv = vec2<i32>(tile.texture_origin) + local_iuv;
      let color = textureLoad(land_page_atlas, atlas_iuv, layer, 0).rgb;
      albedo = select(color, texture_color_rgb(color), tile.texture_size == 2u);
    }
  } else if (tile.texture_size == 1u) {
    if (use_linear) {
      let dims = vec2<f32>(textureDimensions(tex_big));
      albedo = textureSample(tex_big, tex_small_sampler, pixel_art_uv_iq(uv, dims), layer).rgb;
    } else {
      let dims = vec2<f32>(textureDimensions(tex_big));
      let iuv = vec2<i32>(uv * dims);
      albedo = textureLoad(tex_big, iuv, layer, 0).rgb;
    }
  } else {
    if (use_linear) {
      let dims = vec2<f32>(textureDimensions(tex_small));
      albedo = textureSample(tex_small, tex_small_sampler, pixel_art_uv_iq(uv, dims), layer).rgb;
    } else {
      let dims = vec2<f32>(textureDimensions(tex_small));
      let iuv = vec2<i32>(uv * dims);
      albedo = textureLoad(tex_small, iuv, layer, 0).rgb;
    }
  }
  return albedo;
}

// A tile's own texture under the selected texture filter (`LAND_TEXTURE_FILTER`): the KR client's filter, or
// the pixel-art sample_tile_albedo. Only the tile's own texture, the EC material layers and their transition
// neighbours take the client filter. Blur and sharpening taps, the adaptive cheap path and the CC transitions
// keep sample_tile_albedo: every land sample inlines its filter, and the client's on all of them made the land
// shader twice as slow to compile.
fn sample_tile_albedo_filtered(uv: vec2<f32>, tile: TileUniform, gradients: LandGradients) -> vec3<f32> {
  if (tile.texture_size != LAND_SOURCE_MISSING && tile.texture_size != LAND_SOURCE_CLASSIC_ART
      && tile.texture_size != LAND_SOURCE_NODRAW && LAND_TEXTURE_FILTER == TEXTURE_FILTER_CLIENT_BILINEAR) {
    return sample_tile_albedo_client(uv, tile, gradients);
  }
  return sample_tile_albedo(uv, tile, gradients);
}

// The KR client's filter (client_filter.wesl) on a page-atlas tile texture. EC page textures repeat across the
// world, so their taps wrap; a CC atlas slot holds one tile's texture and its taps clamp to the slot.
// `gradients` are the screen derivatives of `uv`.
fn sample_page_tile_albedo_client(uv: vec2<f32>, tile: TileUniform, gradients: LandGradients) -> vec3<f32> {
  let layer: i32 = i32(tile.texture_layer);
  let tile_dims = max(vec2<f32>(tile.texture_extent), vec2<f32>(1.0));
  let color = client_filtered_rect_sampled(land_page_atlas, tex_small_sampler, layer, vec2<i32>(tile.texture_origin),
    vec2<i32>(tile.texture_extent), uv * tile_dims, tile.texture_size == 2u,
    gradients.dx * tile_dims, gradients.dy * tile_dims, scene_frame.client_view_scale).rgb;
  return select(color, texture_color_rgb(color), tile.texture_size == 2u);
}

// The KR client's filter on any tile texture: the page atlases, or the texmap arrays, whose textures repeat
// across the world. `gradients` are the screen derivatives of `uv`.
fn sample_tile_albedo_client(uv: vec2<f32>, tile: TileUniform, gradients: LandGradients) -> vec3<f32> {
  let layer: i32 = i32(tile.texture_layer);
  if (tile.texture_size == 2u || tile.texture_size == 4u) {
    return sample_page_tile_albedo_client(uv, tile, gradients);
  }
  if (tile.texture_size == 1u) {
    let dims = vec2<i32>(textureDimensions(tex_big));
    return client_filtered_rect_sampled(tex_big, tex_small_sampler, layer, vec2<i32>(0), dims, uv * vec2<f32>(dims), true,
      gradients.dx * vec2<f32>(dims), gradients.dy * vec2<f32>(dims), scene_frame.client_view_scale).rgb;
  }
  let dims = vec2<i32>(textureDimensions(tex_small));
  return client_filtered_rect_sampled(tex_small, tex_small_sampler, layer, vec2<i32>(0), dims, uv * vec2<f32>(dims), true,
    gradients.dx * vec2<f32>(dims), gradients.dy * vec2<f32>(dims), scene_frame.client_view_scale).rgb;
}

// Gradient-stable tap: explicit dPdx/dPdy, taken before material-dependent branches.
// NOTE: the WGSL signature is textureSampleGrad(tex, sampler, uv, layer, ddx, ddy).
fn sample_tile_albedo_grad(uv: vec2<f32>, tile: TileUniform, ddx_uv: vec2<f32>, ddy_uv: vec2<f32>) -> vec3<f32> {
  let layer: i32 = i32(tile.texture_layer);
  let use_linear = LAND_LINEAR_FILTERING;

  var albedo: vec3<f32>;
  if (tile.texture_size == LAND_SOURCE_MISSING) {
    albedo = missing_texture_pattern(uv);
  } else if (tile.texture_size == LAND_SOURCE_NODRAW) {
    albedo = LAND_NODRAW_COLOR;
  } else if (tile.texture_size == LAND_SOURCE_CLASSIC_ART) {
    albedo = sample_classic_land_art(fract(uv), tile.texture_payload);
  } else if (tile.texture_size == 2u || tile.texture_size == 4u) {
    let tile_dims = max(vec2<f32>(tile.texture_extent), vec2<f32>(1.0));
    if (use_linear) {
      let atlas_dims = vec2<f32>(textureDimensions(land_page_atlas));
      var seam_uv: vec2<f32>;
      if (tile.texture_size == 2u || (tile.texture_size == 4u && tile.is_wet == 0u
          && (tile.terrain_flags & 4u) == 0u && LAND_CC_TRANSITIONS)) {
        seam_uv = pixel_art_uv_iq_grad(uv, tile_dims, ddx_uv, ddy_uv);
      } else {
        seam_uv = pixel_art_uv_iq(uv, tile_dims);
      }
      let local_px = clamp(seam_uv * tile_dims, vec2<f32>(0.5), tile_dims - vec2<f32>(0.5));
      let atlas_uv = (vec2<f32>(tile.texture_origin) + local_px) / atlas_dims;
      let atlas_ddx = ddx_uv * (tile_dims / atlas_dims);
      let atlas_ddy = ddy_uv * (tile_dims / atlas_dims);
      let color = textureSampleGrad(land_page_atlas, tex_small_sampler, atlas_uv, layer, atlas_ddx, atlas_ddy).rgb;
      albedo = select(color, texture_color_rgb(color), tile.texture_size == 2u);
    } else {
      let local_iuv = clamp(vec2<i32>(uv * tile_dims), vec2<i32>(0), vec2<i32>(tile.texture_extent) - 1);
      let atlas_iuv = vec2<i32>(tile.texture_origin) + local_iuv;
      let color = textureLoad(land_page_atlas, atlas_iuv, layer, 0).rgb;
      albedo = select(color, texture_color_rgb(color), tile.texture_size == 2u);
    }
  } else if (tile.texture_size == 1u) {
    if (use_linear) {
      let dims = vec2<f32>(textureDimensions(tex_big));
      albedo = textureSampleGrad(tex_big,   tex_small_sampler, pixel_art_uv_iq(uv, dims), layer, ddx_uv, ddy_uv).rgb;
    } else {
      let dims = vec2<f32>(textureDimensions(tex_big));
      let iuv = vec2<i32>(uv * dims);
      albedo = textureLoad(tex_big, iuv, layer, 0).rgb;
    }
  } else {
    if (use_linear) {
      let dims = vec2<f32>(textureDimensions(tex_small));
      albedo = textureSampleGrad(tex_small, tex_small_sampler, pixel_art_uv_iq(uv, dims), layer, ddx_uv, ddy_uv).rgb;
    } else {
      let dims = vec2<f32>(textureDimensions(tex_small));
      let iuv = vec2<i32>(uv * dims);
      albedo = textureLoad(tex_small, iuv, layer, 0).rgb;
    }
  }
  return albedo;
}

// ============================================================================
// Sharpening & blur
// ============================================================================

// Simple sharpening filter (Unsharp Masking style).
// With the land texture variation, each tap of the colour layers' frame reads its neighbours around its own point,
// so that the plain tiling does not show through. `world_xz` is the pixel's world position.
fn apply_sharpening(color: vec3<f32>, uv: vec2<f32>, tile: TileUniform, amount: f32, world_xz: vec2<f32>,
    gradients: LandGradients) -> vec3<f32> {
  if (amount <= 0.0) { return color; }

  // Approximate a 1-pixel offset in UV space
  var fw: vec2<f32>;
  if (tile.texture_size == 2u) { fw = abs(gradients.dx) + abs(gradients.dy); }
  else { fw = fwidth(uv); }
  // A quarter turn swaps the gradients' axes: the offset holds for every tap.
  let off = max(fw.x, fw.y);

  let frame = land_variation_frame(world_xz, LAND_VARIATION_HEX_EDGE_CELLS, land_texture_variation(tile));
  var sum = LandVariationColorSum(vec3<f32>(0.0), 0.0);
  // One call site in a loop: every land sample inlines its texture reads.
  for (var i = land_variation_first_tap(frame); land_variation_has_tap(frame, i); i++) {
    if (land_variation_tap_active(frame, i)) {
      let tap = land_variation_tap(frame, i, world_xz, LAND_VARIATION_HEX_EDGE_CELLS, vec2<i32>(0));
      let tap_uv = select(ec_world_uv(land_variation_tap_point(tap, world_xz), tile), uv, tap.plain);
      let tap_gradients = land_variation_tap_gradients(tap, gradients);
      let s1 = sample_tile_albedo(tap_uv + vec2<f32>(off, 0.0), tile, tap_gradients);
      let s2 = sample_tile_albedo(tap_uv - vec2<f32>(off, 0.0), tile, tap_gradients);
      let s3 = sample_tile_albedo(tap_uv + vec2<f32>(0.0, off), tile, tap_gradients);
      let s4 = sample_tile_albedo(tap_uv - vec2<f32>(0.0, off), tile, tap_gradients);
      land_variation_add_color(&sum, tap, (s1 + s2 + s3 + s4) * 0.25, frame);
    }
  }

  let neighbor_avg = land_variation_resolve_color(sum, frame);
  return color + (color - neighbor_avg) * amount;
}

// The blur's radius in texels is read from the level whose texel spans twice it, this many levels nearer: the bias under
// which a tap of the two nearest levels comes closest to the nine taps of the texture it replaced
// (docs/agent_notes/fps_and_cpu_targets.md, "UOD-Painterly's blur").
const BLUR_LEVEL_BIAS: f32 = -0.5;

// `base` blurred by `strength` with a radius in *screen pixels* on the continuous EC footprint: mixed with the tile's
// texture read from its blurred copies (land_blur_levels, uot-gpu-compute tile_levels.rs) at the two levels nearest the
// radius, the texture itself being level 0.
// Only the Enhanced and Kingdom Reborn textures have copies: the others keep `base`.
fn blurred_albedo(base: vec3<f32>, plain_xz: vec2<f32>, tile: TileUniform, radius_in_pixels: f32, strength: f32,
    world_xz: vec2<f32>, world: LandGradients) -> vec3<f32> {
  var color = base;
  if (tile.texture_size == LAND_SOURCE_EC_ATLAS) {
    let slot = read_ec_lookup_slot(tile.texture_payload, LAND_PAGE_LOOKUP_ROLE_BASE);
    let stretch = ec_slot_stretch(slot);
    // A quarter turn swaps the gradients' axes: the level holds for every tap of the variation.
    let footprint = (abs(world.dx / stretch) + abs(world.dy / stretch)) * vec2<f32>(slot.texture_extent);
    // The Blur Radius slider starts at this floor (BLUR_RADIUS_MIN_PIXELS in mesh_material.rs).
    let radius = max(radius_in_pixels, BLUR_RADIUS_MIN_PIXELS) * max(footprint.x, footprint.y);
    let level = clamp(log2(max(2.0 * radius, BLUR_MIN_SPAN_TEXELS)) + BLUR_LEVEL_BIAS, 0.0, f32(LAND_BLUR_LEVELS));

    // With the land texture variation, each tap of the colour layers' frame reads the copies around its own point, so
    // that the plain tiling does not show through.
    let frame = land_variation_frame(world_xz, LAND_VARIATION_HEX_EDGE_CELLS, land_texture_variation(tile));
    var sum = LandVariationColorSum(vec3<f32>(0.0), 0.0);
    // One call site in a loop: every land sample inlines its texture reads.
    for (var i = land_variation_first_tap(frame); land_variation_has_tap(frame, i); i++) {
      if (land_variation_tap_active(frame, i)) {
        let tap = land_variation_tap(frame, i, world_xz, LAND_VARIATION_HEX_EDGE_CELLS, vec2<i32>(0));
        let tap_uv = ec_slot_world_uv(select(land_variation_tap_point(tap, world_xz), plain_xz, tap.plain), slot);
        land_variation_add_color(&sum, tap, sample_blur_levels(tap_uv, slot, level), frame);
      }
    }
    color = mix(base, land_variation_resolve_color(sum, frame), strength);
  }
  return color;
}

// Keeps the logarithm of a blur that spans no texel finite: short of the first level whatever the bias.
const BLUR_MIN_SPAN_TEXELS: f32 = 0.5;

// An Enhanced texture's blurred copies at `uv`, between the two levels around `level`; level 0 is the texture itself. A texture starts at its own
// texel of each level (uot-gpu-compute tile_levels.rs level_origin), so each is read on its own.
fn sample_blur_levels(uv: vec2<f32>, slot: LandLookupSlot, level: f32) -> vec3<f32> {
  let nearer = min(u32(level), LAND_BLUR_LEVELS - 1u);
  var nearer_color: vec3<f32>;
  if (nearer == 0u) {
    nearer_color = textureSampleLevel(land_page_atlas, tex_small_sampler, blur_level_uv(uv, slot, nearer),
      i32(slot.texture_layer), 0.0).rgb;
  } else {
    nearer_color = textureSampleLevel(land_blur_levels, tex_small_sampler, blur_level_uv(uv, slot, nearer),
      i32(slot.texture_layer), f32(nearer - 1u)).rgb;
  }
  let farther_color = textureSampleLevel(land_blur_levels, tex_small_sampler, blur_level_uv(uv, slot, nearer + 1u),
    i32(slot.texture_layer), f32(nearer)).rgb;
  return texture_color_rgb(mix(nearer_color, farther_color, level - f32(nearer)));
}

// Where `uv` of a texture lies on level `level` of the copies, kept inside the texture's own texels.
fn blur_level_uv(uv: vec2<f32>, slot: LandLookupSlot, level: u32) -> vec2<f32> {
  let origin = vec2<f32>((slot.texture_origin + (1u << level) - 1u) >> vec2<u32>(level));
  let extent = vec2<f32>(slot.texture_extent >> vec2<u32>(level));
  let dims = vec2<f32>(textureDimensions(land_page_atlas) >> vec2<u32>(level));
  return (origin + clamp(uv * extent, vec2<f32>(0.5), extent - 0.5)) / dims;
}
