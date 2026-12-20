// ============================================================================
// land::atlas — Tile metadata atlas helpers.
//
// Reads per-tile data (height, texture layer, texture size, is_wet flag) from
// the paged LRU atlas: a Rg16Uint texture array that covers the visible world.
// The atlas is kept up to date by the CPU via incremental write_texture calls.
//
// Texel bit layout (set by Rg16u::pack on the Rust side):
//   G bits 0-9:   the signed UO z, two's complement (the world's 10-bit z, uocf world_z WORLD_Z_BITS)
//   G bits 10-12: tex_size / source mode (0=cc-small, 1=cc-big, 2=ec-atlas, 3=missing, 4=cc-atlas,
//                 5=classic land art, 6=not drawn)
//   G bits 13-15: reviewed EC terrain flags, the player's cave's mouth (bit 13, a cell's flag), black land (bit 14)
//                 and liquid (bit 15)
//   R bits 0-14:  the texture payload
//   R bit 15:     is_wet flag (tile has IsWet in tiledata.mul)
// ============================================================================

import package::shaders::world::land::land_bindings::{TileUniform, AtlasParams, ATLAS, tile_meta_atlas, land_page_lookup, land_page_lookup_texel, CHUNK_TILE_NUM_DIM,
  LAND_PAGE_LOOKUP_TILE_CAPACITY, LAND_PAGE_LOOKUP_ROLE_CC_EDGE_COLORS, LAND_PAGE_LOOKUP_PAGE_INDEX_MASK,
  LAND_PAGE_LOOKUP_FLAG_BUMP_ENVIRONMENT, TERRAIN_FLAG_BUMP_ENVIRONMENT};
import package::shaders::world::uo_coords::UO_Z_TO_WORLD_SCALE;

// A layer index no atlas has: the tile falls outside the paged region.
const ATLAS_NO_LAYER: u32 = 0xFFFFFFFFu;
// G bits 0-9: the signed height, sign-extended by extractBits.
const TILE_Z_BITS: u32 = 10u;
// G bits 10-12: the source mode; bits 13-15: the terrain flags.
const TILE_SOURCE_SHIFT: u32 = 10u;
const TILE_SOURCE_BITS: u32 = 3u;
const TILE_FLAGS_SHIFT: u32 = 13u;
const TILE_FLAGS_BITS: u32 = 3u;
// R bits 0-14: the payload; bit 15: is_wet.
const TILE_PAYLOAD_BITS: u32 = 15u;
const TILE_WET_SHIFT: u32 = 15u;

// Map world-space (x,z) tile coordinates, through the LRU page table, to the
// texel in the physical GPU atlas: xy = texel within the page, z = layer.
// z is ATLAS_NO_LAYER when the tile falls outside the paged region.
// Returns once, at its end, as atlas_read_meta (below).
fn atlas_tile_texel(world_x: i32, world_z: i32) -> vec3<u32> {
  var texel = vec3<u32>(0u, 0u, ATLAS_NO_LAYER);
  // A page's sides are powers of two (texture_array.rs TILE_ATLAS_PAGE_TEXELS): the divisions by them are shifts.
  // Divided by the uniform, every inlined page walk took a sequence of instructions where a shift takes one: 3500
  // to 5300 of the land pixel shader's 30600 to 45900 and 2700 of its vertex shader's 7900, and 0.2 to 2.9 ms of
  // GPU at zooms 1 to 25, the most in UOD-Painterly (RADV, 2026-12-09).
  let page_shift = countTrailingZeros(ATLAS.page_texels);
  // A tile east of the page table's row, whose page_index would be the next row's first page's, has no page, as
  // one west of it (tile_atlas.rs TileAtlas::page_index): as u32 a negative x lies east of the row, so one unsigned
  // compare takes the place of the sign's.
  if (u32(world_x) < (ATLAS.world_pages_x << page_shift.x) && world_z >= 0) {
    let wx = u32(world_x);
    let wz = u32(world_z);

    let page_mask = ATLAS.page_texels - 1u;

    let page_x = wx >> page_shift.x;
    let page_y = wz >> page_shift.y;

    let off_x = wx & page_mask.x;
    let off_y = wz & page_mask.y;

    let page_index = page_y * ATLAS.world_pages_x + page_x;
    var layer: u32 = ATLAS_NO_LAYER;
    if (page_index < 256u) {
      let arr_idx = page_index / 4u;
      let comp = page_index % 4u;
      layer = ATLAS.page_to_layer[arr_idx][comp];
    }
    texel = vec3<u32>(off_x, off_y, layer);
  }
  return texel;
}

// Query world-space (x,z) tile coordinates and map them, through the LRU
// page table, to the physical GPU atlas layer.  Returns a zero'd TileUniform
// when the requested tile falls outside the paged region.
// It returns once, at its end: the land pass loop inlines it, and its early returns kept a whole TileUniform of the
// previous pass live through the loop (compose_land, main.wesl).
fn atlas_read_meta(world_x: i32, world_z: i32) -> TileUniform {
  let texel = atlas_tile_texel(world_x, world_z);
  let off_x = texel.x;
  let off_y = texel.y;
  let layer = texel.z;

  var tile = TileUniform(0.0, 0u, 0u, 0u, vec2<u32>(0u, 0u), vec2<u32>(0u, 0u), 0u, 0u, 0u, 0.0);
  if (layer < ATLAS.max_layers) {
    // Load from Rg16Uint texture array
    let packed = textureLoad(tile_meta_atlas, vec2<i32>(i32(off_x), i32(off_y)), i32(layer), 0);
    let r = packed.x;
    let g = packed.y;

    // R bits 0-14: the payload, below the is_wet flag.
    let texture_payload = extractBits(r, 0u, TILE_PAYLOAD_BITS);

    // G bits 0-9: the signed height, two's complement.
    let z_i32 = extractBits(i32(g), 0u, TILE_Z_BITS);
    let tile_height = f32(z_i32) * UO_Z_TO_WORLD_SCALE;

    // G bits 10-12: tex_size / source mode (0=cc-small, 1=cc-big, 2=ec-atlas, 3=missing, 4=cc-atlas,
    //               5=classic land art, 6=not drawn; tile_atlas.rs LAND_SOURCE_*).
    // G bits 13-15: reviewed EC terrain flags (bit 0=the player's cave's mouth, a cell's flag; bit 1=black land, or a
    //               black cave exit frame on that mouth, which never blends; bit 2=liquid).
    // R bit 15:     is_wet flag (tile has IsWet in tiledata.mul).
    let tex_size = extractBits(g, TILE_SOURCE_SHIFT, TILE_SOURCE_BITS);
    let terrain_flags = extractBits(g, TILE_FLAGS_SHIFT, TILE_FLAGS_BITS);
    let is_wet   = r >> TILE_WET_SHIFT;  // animated water flag

    tile = TileUniform(tile_height, tex_size, texture_payload, 0u, vec2<u32>(0u), vec2<u32>(0u), is_wet, terrain_flags,
      texture_payload, 0.0);
    if (tex_size == 2u || tex_size == 4u) {
      let slot = textureLoad(land_page_lookup, land_page_lookup_texel(texture_payload), 0);
      let page_index = slot.x & LAND_PAGE_LOOKUP_PAGE_INDEX_MASK;
      let stretch_q8 = slot.x >> 16u;
      let texture_stretch = f32(stretch_q8) / 256.0;
      let packed_wh = slot.w;
      let w = packed_wh & 0xFFFFu;
      let h = packed_wh >> 16u;

      if (w == 0u && h == 0u) {
        tile = TileUniform(tile_height, 3u, 0u, 0u, vec2<u32>(0u, 0u), vec2<u32>(0u, 0u), is_wet, terrain_flags,
          texture_payload, 0.0);
      } else {
        tile = TileUniform(
          tile_height,
          tex_size,
          page_index,
          0u,
          vec2<u32>(slot.y, slot.z),
          vec2<u32>(w, h),
          is_wet,
          // The material's bump layer flag rides on its base slot (land_bindings.wesl).
          terrain_flags | select(0u, TERRAIN_FLAG_BUMP_ENVIRONMENT, (slot.x & LAND_PAGE_LOOKUP_FLAG_BUMP_ENVIRONMENT) != 0u),
          texture_payload,
          texture_stretch,
        );
      }
    }
  }
  return tile;
}

// The mean colours of a Classic texmap's sides (texture_size 4, `payload` its texmap id), each packed as RGBA8 for
// unpack4x8unorm: low u, high u, low v, high v (land.rs `cc_texmap_edge_colors`). Zero for any other payload.
fn atlas_read_cc_edge_colors(payload: u32) -> vec4<u32> {
  if (payload >= LAND_PAGE_LOOKUP_TILE_CAPACITY) { return vec4<u32>(0u); }
  let index = LAND_PAGE_LOOKUP_ROLE_CC_EDGE_COLORS * LAND_PAGE_LOOKUP_TILE_CAPACITY + payload;
  return textureLoad(land_page_lookup, land_page_lookup_texel(index), 0);
}

// Convenience wrapper: just return the world-space Y height for a tile.
fn atlas_read_height(world_x: i32, world_z: i32) -> f32 {
  return atlas_read_meta(world_x, world_z).tile_height;
}

// The signed UO z of a tile, 0 outside the paged region like atlas_read_meta,
// without the texture lookups atlas_read_meta also does.
fn atlas_read_z(world_x: i32, world_z: i32) -> i32 {
  return atlas_texel_z(atlas_tile_texel(world_x, world_z));
}

// The signed UO z at an atlas texel (atlas_tile_texel), 0 outside the paged region.
fn atlas_texel_z(texel: vec3<u32>) -> i32 {
  if (texel.z >= ATLAS.max_layers) {
    return 0;
  }
  let packed = textureLoad(tile_meta_atlas, vec2<i32>(texel.xy), i32(texel.z), 0);
  return extractBits(i32(packed.y), 0u, TILE_Z_BITS);
}

// The signed UO z of the tiles at `a`, `b` and `c`, as atlas_read_z. When `b` and `c` lie in the page of `a`, as a
// cell's other corners do but at the page's last row or column, they take the texel of `a` moved by their offset: the
// page walk's shifts and page table lookup run once instead of three times (main.wesl land_full_detail_plane).
fn atlas_read_z_near(a: vec2<i32>, b: vec2<i32>, c: vec2<i32>) -> vec3<i32> {
  let texel = atlas_tile_texel(a.x, a.y);
  let at_a = vec2<i32>(texel.xy);
  let at_b = at_a + b - a;
  let at_c = at_a + c - a;
  var z: vec3<i32>;
  if (texel.z < ATLAS.max_layers && all(min(at_b, at_c) >= vec2<i32>(0))
      && all(max(at_b, at_c) < vec2<i32>(ATLAS.page_texels))) {
    let layer = i32(texel.z);
    let packed = vec3<i32>(i32(textureLoad(tile_meta_atlas, at_a, layer, 0).y),
      i32(textureLoad(tile_meta_atlas, at_b, layer, 0).y), i32(textureLoad(tile_meta_atlas, at_c, layer, 0).y));
    z = extractBits(packed, 0u, TILE_Z_BITS);
  } else {
    z = vec3<i32>(atlas_read_z(a.x, a.y), atlas_read_z(b.x, b.y), atlas_read_z(c.x, c.y));
  }
  return z;
}

// The atlas texel of the tile at `origin` when the tiles from it to `origin + extent` all lie in its page, where theirs
// are it moved by their offset (atlas_block_tile_texel): a block of reads walks the page table once instead of once a
// read, as atlas_read_z_near. Its layer is ATLAS_NO_LAYER otherwise, and each read walks the page table itself.
fn atlas_block_texel(origin: vec2<i32>, extent: vec2<u32>) -> vec3<u32> {
  var texel = atlas_tile_texel(origin.x, origin.y);
  if (texel.z >= ATLAS.max_layers || any(texel.xy + extent >= ATLAS.page_texels)) {
    texel.z = ATLAS_NO_LAYER;
  }
  return texel;
}

// The texel of the tile at `origin + offset`, as atlas_tile_texel, in the block of atlas_block_texel(origin, ...).
fn atlas_block_tile_texel(block_texel: vec3<u32>, origin: vec2<i32>, offset: vec2<i32>) -> vec3<u32> {
  var texel = vec3<u32>(block_texel.xy + vec2<u32>(offset), block_texel.z);
  if (block_texel.z == ATLAS_NO_LAYER) {
    texel = atlas_tile_texel(origin.x + offset.x, origin.y + offset.y);
  }
  return texel;
}

// The signed UO z of the tile at `origin + offset`, as atlas_read_z, in the block of atlas_block_texel(origin, ...).
fn atlas_read_block_z(block_texel: vec3<u32>, origin: vec2<i32>, offset: vec2<i32>) -> i32 {
  return atlas_texel_z(atlas_block_tile_texel(block_texel, origin, offset));
}

// The height of the tile at `origin + offset`, as atlas_read_height, in the block of atlas_block_texel(origin, ...).
fn atlas_read_block_height(block_texel: vec3<u32>, origin: vec2<i32>, offset: vec2<i32>) -> f32 {
  return f32(atlas_read_block_z(block_texel, origin, offset)) * UO_Z_TO_WORLD_SCALE;
}

// The reviewed EC terrain flags of a tile (G bits 13-15), 0 outside the paged region, without the
// texture lookups atlas_read_meta also does.
fn atlas_read_terrain_flags(world_x: i32, world_z: i32) -> u32 {
  return atlas_texel_terrain_flags(atlas_tile_texel(world_x, world_z));
}

// The reviewed EC terrain flags at an atlas texel (atlas_tile_texel), 0 outside the paged region.
fn atlas_texel_terrain_flags(texel: vec3<u32>) -> u32 {
  if (texel.z >= ATLAS.max_layers) {
    return 0u;
  }
  let packed = textureLoad(tile_meta_atlas, vec2<i32>(texel.xy), i32(texel.z), 0);
  return extractBits(packed.y, TILE_FLAGS_SHIFT, TILE_FLAGS_BITS);
}

// Near the chunk edge, blend normals toward the original to hide seams.
// Returns a factor in [0,1]: 0 = fully interior, 1 = on the very edge.
fn chunk_edge_blend_factor(world_x: f32, world_z: f32) -> f32 {
  let local_x = fract(world_x / 8.0) * 8.0;
  let local_z = fract(world_z / 8.0) * 8.0;
  let tx = floor(local_x);
  let tz = floor(local_z);
  let dx = min(tx, f32(CHUNK_TILE_NUM_DIM - 1u) - tx);
  let dz = min(tz, f32(CHUNK_TILE_NUM_DIM - 1u) - tz);
  let min_dist = min(dx, dz);
  return 1.0 - smoothstep(0.0, 2.0, min_dist);
}

// The cell of the fragment's world position, for compose_land, its passes and what follows them: its floor, taken at
// each use and written another way than in `shade_fragment` and land_color before them, or the compilers would find
// that value again and keep it live, as two integers beside the position, through every texture tap. A plain conversion
// will not do: land_full_detail_point can leave a fragment less than a cell past the map's north or west edge, at a
// negative position, which it rounds to 0.
fn land_pass_cell(world_xz: vec2<f32>) -> vec2<i32> {
  return -vec2<i32>(ceil(-world_xz));
}
