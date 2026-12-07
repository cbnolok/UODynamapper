//! Cache the original sorted ownership stack at each possible bilinear corner.
//! Shading stays in its existing fragment call sites; only reconstruction moves.
use super::EcTerrainParams;
use bevy::math::UVec2;
mod runtime;
pub(crate) use runtime::{RenderStackUploads, StackCache, sys_clear_uploads, sys_extract_uploads, sys_prepare,
    sys_render_upload};
#[cfg(test)]
mod gpu_tests;

pub(super) const SIDE: usize = 32;
pub(super) const HALO: usize = SIDE + 2;
pub(super) const RECORDS_PER_CORNER: usize = 1 + 17 * 2;
pub(super) const WIDTH: usize = SIDE * RECORDS_PER_CORNER;
pub(super) const HEIGHT: usize = SIDE + 1;
pub(super) const NO_MATERIAL: u32 = u32::MAX;
/// A halo cell's coverage flags (`runtime::cell_flags_halo`): liquid, by the wet bit or the reviewed liquid flag, and
/// never blending (tile_atlas.rs `TERRAIN_SHADER_FLAG_NEVER_BLENDS`, a black cave exit frame on the player's cave's
/// mouth): such a cell owns no material, as in land/coverage.wesl.
pub(super) const CELL_LIQUID: u8 = 1 << 0;
pub(super) const CELL_NEVER_BLENDS: u8 = 1 << 1;

fn source_params(raw: u16, params: &[Option<EcTerrainParams>], available: &[bool]) -> Option<[u32; 4]> {
    if !available.get(usize::from(raw)).copied().unwrap_or(false) { return None; }
    params.get(usize::from(raw))?.map(|p| p.0).filter(|p| p[3] != 0)
}

fn packed_layer(payload: u16, params: [u32; 4]) -> [u32; 4] {
    [params[0], params[1], u32::from(payload), params[2] | (params[3] << 16)]
}

fn mask_byte(owners: &[u32; SIDE * SIDE], material: u32, x: usize, y: usize, weights: u32) -> u8 {
    let index = y * SIDE + x;
    if owners[index] == material { return 255; }
    let horizontal = x > 0 && x < SIDE - 1;
    let vertical = y > 0 && y < SIDE - 1;
    if horizontal && (owners[index - 1] == material || owners[index + 1] == material) {
        return weights as u8;
    }
    if vertical && (owners[index - SIDE] == material || owners[index + SIDE] == material) {
        return weights as u8;
    }
    if horizontal && vertical && [index - SIDE - 1, index - SIDE + 1, index + SIDE - 1, index + SIDE + 1]
        .into_iter().any(|at| owners[at] == material) {
        return (weights >> 8) as u8;
    }
    0
}

pub(super) fn build_stack_layer(chunk: UVec2, map: u32, raw: &[u16; HALO * HALO],
    params: &[Option<EcTerrainParams>], available: &[bool], cells: &[u8; HALO * HALO],
    limits: [u16; 2]) -> Option<Vec<[u32; 4]>> {
    // Base selection is independent of image residency, just as in the shader.
    let base = params.get(usize::from(limits[0]))?.as_ref()?.0;
    let last_key = params.get(usize::from(limits[1]))?.as_ref()?.0[1] as i32;
    if base[3] == 0 { return None; }
    let owning_params = |at: usize| (cells[at] & CELL_NEVER_BLENDS == 0)
        .then(|| source_params(raw[at], params, available)).flatten();
    let material = |x: usize, y: usize| owning_params(y * HALO + x).map(|p| p[0]).unwrap_or(NO_MATERIAL);
    let mut owners = [NO_MATERIAL; SIDE * SIDE];
    for y in 0..SIDE {
        for x in 0..SIDE {
            let Some(p) = owning_params((y + 1) * HALO + x + 1) else { continue; };
            if p[1] as i32 > last_key { continue; }
            let mut owned = true;
            if p[3] & 8 != 0 {
                let dx = if x == 0 { -1 } else if x == SIDE - 1 { 1 } else { 0 };
                let dy = if y == 0 { -1 } else if y == SIDE - 1 { 1 } else { 0 };
                let outside_x = (x as i32 + 1 + dx) as usize;
                let outside_y = (y as i32 + 1 + dy) as usize;
                if dx != 0 { owned &= material(outside_x, y + 1) == p[0]; }
                if dy != 0 { owned &= material(x + 1, outside_y) == p[0]; }
                if dx != 0 && dy != 0 { owned &= material(outside_x, outside_y) == p[0]; }
            }
            if owned { owners[y * SIDE + x] = p[0]; }
        }
    }
    let mut output = vec![[0; 4]; WIDTH * HEIGHT];
    let mut layers = Vec::with_capacity(17);
    for y in 0..SIDE {
        for x in 0..SIDE {
            layers.clear();
            layers.push(packed_layer(limits[0], base));
            // Match the shader's clipped 4x4 row-major scan, including its first
            // alias. Raw payloads also seed grain and legacy auxiliary lookups.
            for dy in -1..=2 {
                for dx in -1..=2 {
                    let (px, py) = (x as i32 + dx, y as i32 + dy);
                    if !(0..SIDE as i32).contains(&px) || !(0..SIDE as i32).contains(&py) { continue; }
                    let (px, py) = (px as usize, py as usize);
                    let owner = owners[py * SIDE + px];
                    if owner == NO_MATERIAL || layers.iter().any(|p| p[0] == owner) { continue; }
                    let payload = raw[(py + 1) * HALO + px + 1];
                    layers.push(packed_layer(payload, source_params(payload, params, available)?));
                }
            }
            // Equal signed keys retain scan order, as in the insertion sort.
            layers.sort_by_key(|p| p[1] as i32);
            let offset = y * WIDTH + x * RECORDS_PER_CORNER;
            let next_x = (x + 1).min(SIDE - 1);
            let next_y = (y + 1).min(SIDE - 1);
            let raw_pair = |row: usize| u32::from(raw[(row + 1) * HALO + x + 1])
                | (u32::from(raw[(row + 1) * HALO + next_x + 1]) << 16);
            output[offset] = [layers.len() as u32, raw_pair(y), raw_pair(next_y), 0];
            for (index, layer) in layers.iter().copied().enumerate() {
                let alpha = if index == 0 { [1.0f32.to_bits(); 4] } else {
                    [(x, y), (next_x, y), (x, next_y), (next_x, next_y)].map(|(px, py)| {
                        let byte = mask_byte(&owners, layer[0], px, py, layer[3]);
                        // Match the original shader's literal owned value and
                        // constant-reciprocal cardinal/diagonal normalization.
                        let value = if byte == 255 { 1.0 } else { f32::from(byte) * (1.0f32 / 255.0) };
                        value.to_bits()
                    })
                };
                let mut cached_layer = layer;
                // Sorting is complete. Its key word can hold the exact eight
                // grime-neighbor decisions for each of the four owning cells.
                cached_layer[1] = [(x, y), (next_x, y), (x, next_y), (next_x, next_y)]
                    .into_iter().enumerate().fold(0, |word, (corner, (px, py))| {
                        word | (u32::from(grime_mask(raw, available, cells, layer, px, py)) << (corner * 8))
                    });
                output[offset + 1 + index * 2] = cached_layer;
                output[offset + 2 + index * 2] = alpha;
            }
        }
    }
    output[SIDE * WIDTH] = [chunk.x, chunk.y, map, 1];
    Some(output)
}

fn grime_mask(raw: &[u16; HALO * HALO], available: &[bool], cells: &[u8; HALO * HALO],
    layer: [u32; 4], x: usize, y: usize) -> u8 {
    let flags = layer[3] >> 16;
    let liquid = flags & 7 == 2 || flags & 64 != 0;
    let offsets = [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)];
    offsets.into_iter().enumerate().fold(0, |mask, (bit, (dx, dy))| {
        let at = (y as i32 + 1 + dy) as usize * HALO + (x as i32 + 1 + dx) as usize;
        let neighbor = raw[at];
        if u32::from(neighbor) != layer[2] && available.get(usize::from(neighbor)).copied().unwrap_or(false)
            && (cells[at] & CELL_LIQUID != 0) == liquid { mask | (1 << bit) } else { mask }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Vec<Option<EcTerrainParams>>, Vec<bool>, [u16; HALO * HALO]) {
        let mut params = vec![None; 64];
        params[1] = Some(EcTerrainParams([1, 1, 242 | (153 << 8), 137]));
        params[2] = Some(EcTerrainParams([2, 2, 242 | (153 << 8), 137]));
        params[3] = params[2];
        let mut raw = [2; HALO * HALO];
        raw[HALO + 1] = 1;
        (params, vec![true; 64], raw)
    }

    #[test]
    fn preserves_canonical_base_and_first_nonbase_alias() {
        let (params, available, mut raw) = fixture();
        raw[15 * HALO + 15] = 3; // First candidate for corner (15,15).
        let output = build_stack_layer(UVec2::new(4, 5), 7, &raw, &params, &available, &[0; HALO * HALO], [1, 2]).unwrap();
        let at = 15 * WIDTH + 15 * RECORDS_PER_CORNER;
        assert_eq!(output[at][0], 2);
        assert_eq!(output[at + 1][2], 1);
        assert_eq!(output[at + 3][2], 3);
        assert_eq!(output[at + 3][1], 0xFFFF_FFEF); // The raw alias matches only NW of the first cell.
        assert_eq!(output[at + 4], [1.0f32.to_bits(); 4]);
        assert_eq!(output[SIDE * WIDTH], [4, 5, 7, 1]);
    }

    #[test]
    fn positive_edge_membership_requires_exterior_owners() {
        let (mut params, available, mut raw) = fixture();
        for x in 0..HALO { raw[x] = 1; }
        for y in 0..HALO { raw[y * HALO] = 1; }
        raw[HALO + 1] = 2;
        let output = build_stack_layer(UVec2::ZERO, 0, &raw, &params, &available, &[0; HALO * HALO], [1, 2]).unwrap();
        assert_eq!(output[4][0], 0.0f32.to_bits());
        params[2].as_mut().unwrap().0[3] = 1; // Point mask, no positive exponent.
        let output = build_stack_layer(UVec2::ZERO, 0, &raw, &params, &available, &[0; HALO * HALO], [1, 2]).unwrap();
        assert_eq!(output[4][0], 1.0f32.to_bits());
    }

    #[test]
    fn grime_neighbors_preserve_raw_aliases_liquids_and_missing_sources() {
        let (params, mut available, mut raw) = fixture();
        let mut cells = [0; HALO * HALO];
        let center = 16 * HALO + 16;
        cells[center - 1] = CELL_LIQUID;
        raw[center + 1] = 7;
        available.resize(8, true);
        available[7] = false;
        raw[center - HALO] = 1;
        let layer = packed_layer(1, params[1].unwrap().0);
        assert_eq!(grime_mask(&raw, &available, &cells, layer, 15, 15), 0xF8);
        let mut liquid = layer;
        liquid[3] = 2 << 16;
        assert_eq!(grime_mask(&raw, &available, &cells, liquid, 15, 15), 1);
        liquid[3] = (1 | 64) << 16; // Reviewed liquid without the water class.
        assert_eq!(grime_mask(&raw, &available, &cells, liquid, 15, 15), 1);
    }

    /// A cell that never blends (a black cave exit frame on the player's cave's mouth) owns no material: its material
    /// spreads over no neighbour and joins no stack, while the same material on a cell that blends does both.
    #[test]
    fn a_cell_that_never_blends_owns_no_material() {
        const FRAME: u16 = 4;
        const FRAME_MATERIAL: u32 = 4;
        let (mut params, available, mut raw) = fixture();
        params[usize::from(FRAME)] = Some(EcTerrainParams([FRAME_MATERIAL, 0, 242 | (153 << 8), 137]));
        let frame_cell = 16 * HALO + 16;
        raw[frame_cell] = FRAME;
        // The corner records of the frame cell (15, 15) and of its neighbours up to (16, 16).
        let has_frame_layer = |output: &[[u32; 4]], x: usize, y: usize| {
            let at = y * WIDTH + x * RECORDS_PER_CORNER;
            (0..output[at][0] as usize).any(|index| output[at + 1 + index * 2][0] == FRAME_MATERIAL)
        };
        let blending = build_stack_layer(UVec2::ZERO, 0, &raw, &params, &available, &[0; HALO * HALO], [1, 2]).unwrap();
        let mut cells = [0; HALO * HALO];
        cells[frame_cell] = CELL_NEVER_BLENDS;
        let alone = build_stack_layer(UVec2::ZERO, 0, &raw, &params, &available, &cells, [1, 2]).unwrap();
        for (x, y) in [(14, 14), (15, 15), (16, 16)] {
            assert!(has_frame_layer(&blending, x, y), "({x}, {y})");
            assert!(!has_frame_layer(&alone, x, y), "({x}, {y})");
        }
    }

    /// land/coverage.wesl packs a cache hit's header texel, slot and corner into one u32 (`EcTerrainCache.location`):
    /// each field's bits must hold the largest value this cache lays out.
    #[test]
    fn the_shader_packs_every_cache_location() {
        use crate::util_lib::wesl_source::wesl_const;
        const COVERAGE_WESL: &str = include_str!("../../../../assets/shaders/world/land/coverage.wesl");
        // A bilinear 2 x 2's corners of the owning cell: the corner field holds delta.y * 2 + delta.x.
        const BILINEAR_CORNERS: usize = 4;
        let bits = |name: &str| -> u32 {
            let value = wesl_const(COVERAGE_WESL, name);
            value.trim_end_matches('u').parse().unwrap_or_else(|_| panic!("`const {name}` is `{value}`"))
        };
        let fits = |largest: usize, name: &str| assert!(largest < 1 << bits(name), "{largest} overflows {name}");
        // The header texel of the last corner of a chunk (`ec_terrain_cache`'s `header_at`).
        fits((SIDE - 1) * RECORDS_PER_CORNER, "EC_CACHE_AT_X_BITS");
        fits(SIDE - 1, "EC_CACHE_AT_Y_BITS");
        fits(runtime::MAX_SLOTS - 1, "EC_CACHE_SLOT_BITS");
        let used = bits("EC_CACHE_AT_X_BITS") + bits("EC_CACHE_AT_Y_BITS") + bits("EC_CACHE_SLOT_BITS");
        assert!((BILINEAR_CORNERS - 1) < 1 << (u32::BITS - used), "the corner overflows the location");
    }

    /// The cache bakes nothing beyond the zoom where the land shader stops reading it.
    #[test]
    fn the_cache_and_the_shader_stop_at_one_zoom() {
        use crate::util_lib::wesl_source::wesl_f32_const;
        const COVERAGE_WESL: &str = include_str!("../../../../assets/shaders/world/land/coverage.wesl");
        assert_eq!(wesl_f32_const(COVERAGE_WESL, "EC_STACK_MAX_ZOOM"), runtime::EC_STACK_MAX_ZOOM);
    }
}
