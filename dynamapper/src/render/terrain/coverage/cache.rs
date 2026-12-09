//! Cache the original sorted ownership stack at each possible bilinear corner.
//! Shading stays in its existing fragment call sites; only reconstruction moves.
use super::EcTerrainParams;
use bevy::math::UVec2;
mod runtime;
pub(crate) use runtime::{RenderStackUploads, StackCache, sys_clear_uploads, sys_extract_uploads, sys_prepare,
    sys_render_upload, DEFAULT_BUDGET_MIB, LAYER_MIB};
#[cfg(test)]
mod gpu_tests;

pub(super) const SIDE: usize = 32;
pub(super) const HALO: usize = SIDE + 2;
pub(super) const NO_MATERIAL: u32 = u32::MAX;
/// A halo cell's coverage flags (`runtime::cell_flags_halo`): liquid, by the wet bit or the reviewed liquid flag, and
/// never blending (tile_atlas.rs `TERRAIN_SHADER_FLAG_NEVER_BLENDS`, a black cave exit frame on the player's cave's
/// mouth): such a cell owns no material, as in land/coverage.wesl.
pub(super) const CELL_LIQUID: u8 = 1 << 0;
pub(super) const CELL_NEVER_BLENDS: u8 = 1 << 1;

/// A chunk's stacks fill pages: squares of PAGE_SIDE x PAGE_SIDE RGBA32Uint texels (64 KiB) of an array layer of the
/// cache texture, which holds PAGES_PER_LAYER of them, row-major (`page_origin`; land/coverage.wesl `ec_cache_texel`).
pub(super) const PAGE_SIDE: u32 = 64;
pub(super) const PAGE_TEXELS: usize = (PAGE_SIDE * PAGE_SIDE) as usize;
pub(super) const LAYER_SIDE: u32 = 1024;
const PAGES_PER_ROW: u32 = LAYER_SIDE / PAGE_SIDE;
pub(super) const PAGES_PER_LAYER: u32 = PAGES_PER_ROW * PAGES_PER_ROW;
/// The first page's texels, row-major from its first: the header of the corner at (x, y) at y * SIDE + x, [layer count,
/// the raw ids of the corner's 2 x 2 cells (two rows of two u16), its location]; then the guard, [chunk x, chunk y, map,
/// 1]; then the corners' layers, one texel each, packed in corner order. The layers of the corners the first page has
/// no room left for fill the next pages, from their first texel: a corner's layers lie in one page, whose texel of its
/// first layer the location holds in its low LOCATION_FIRST_BITS, and the page above them (land/coverage.wesl
/// `EcTerrainCache.location`). A bake numbers its pages from 0, the first; `place_pages` names those it is given.
pub(super) const GUARD_AT: usize = SIDE * SIDE;
pub(super) const FIRST_LAYER_AT: usize = GUARD_AT + 1;
pub(super) const LOCATION_FIRST_BITS: u32 = 12;
const LOCATION_FIRST_MASK: u32 = (1 << LOCATION_FIRST_BITS) - 1;
/// A layer texel: [material, grime masks (`grime_mask`, a byte a corner), payload | alpha codes, weights | flags]. Its
/// alpha at each of its four corners (x, y; next x, y; x, next y; next x, next y) is a code of ALPHA_CODE_BITS above the
/// payload's PAYLOAD_BITS: none, the cardinal weight (the weights' low byte), the diagonal one (their next byte), or
/// owned, 1.0 (land/coverage.wesl `ec_cache_alpha`).
pub(super) const PAYLOAD_BITS: u32 = 16;
pub(super) const ALPHA_CODE_BITS: u32 = 2;
pub(super) const ALPHA_NONE: u32 = 0;
pub(super) const ALPHA_CARDINAL: u32 = 1;
pub(super) const ALPHA_DIAGONAL: u32 = 2;
pub(super) const ALPHA_OWNED: u32 = 3;
/// The layers of one corner's stack at most: the chunk's base and the 16 cells of the 4 x 4 scan.
pub(super) const MAX_STACK_LAYERS: usize = 17;

/// The array layer of the cache texture that holds `page`, and the page's first texel there.
pub(super) fn page_origin(page: u32) -> (u32, UVec2) {
    let within = page % PAGES_PER_LAYER;
    (page / PAGES_PER_LAYER, UVec2::new(within % PAGES_PER_ROW, within / PAGES_PER_ROW) * PAGE_SIDE)
}

fn source_params(raw: u16, params: &[Option<EcTerrainParams>], available: &[bool]) -> Option<[u32; 4]> {
    if !available.get(usize::from(raw)).copied().unwrap_or(false) { return None; }
    params.get(usize::from(raw))?.map(|p| p.0).filter(|p| p[3] != 0)
}

fn packed_layer(payload: u16, params: [u32; 4]) -> [u32; 4] {
    [params[0], params[1], u32::from(payload), params[2] | (params[3] << 16)]
}

/// The alpha code of `material` at the cell (x, y), as the original mask's byte: owned, or the cardinal or the diagonal
/// weight where a neighbour owns it.
fn alpha_code(owners: &[u32; SIDE * SIDE], material: u32, x: usize, y: usize) -> u32 {
    let index = y * SIDE + x;
    if owners[index] == material { return ALPHA_OWNED; }
    let horizontal = x > 0 && x < SIDE - 1;
    let vertical = y > 0 && y < SIDE - 1;
    if horizontal && (owners[index - 1] == material || owners[index + 1] == material) {
        return ALPHA_CARDINAL;
    }
    if vertical && (owners[index - SIDE] == material || owners[index + SIDE] == material) {
        return ALPHA_CARDINAL;
    }
    if horizontal && vertical && [index - SIDE - 1, index - SIDE + 1, index + SIDE - 1, index + SIDE + 1]
        .into_iter().any(|at| owners[at] == material) {
        return ALPHA_DIAGONAL;
    }
    ALPHA_NONE
}

/// The pages of `chunk`'s stacks, PAGE_TEXELS texels each, numbered from 0; none when its base or a layer has no
/// terrain parameters.
pub(super) fn build_stack_pages(chunk: UVec2, map: u32, raw: &[u16; HALO * HALO],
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
    let mut output = vec![[0; 4]; PAGE_TEXELS];
    let (mut page, mut first_layer) = (0, FIRST_LAYER_AT);
    let mut layers = Vec::with_capacity(MAX_STACK_LAYERS);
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
            if first_layer + layers.len() > PAGE_TEXELS {
                output.resize(output.len() + PAGE_TEXELS, [0; 4]);
                (page, first_layer) = (page + 1, 0);
            }
            let next_x = (x + 1).min(SIDE - 1);
            let next_y = (y + 1).min(SIDE - 1);
            let raw_pair = |row: usize| u32::from(raw[(row + 1) * HALO + x + 1])
                | (u32::from(raw[(row + 1) * HALO + next_x + 1]) << 16);
            output[y * SIDE + x] = [layers.len() as u32, raw_pair(y), raw_pair(next_y),
                first_layer as u32 | (page << LOCATION_FIRST_BITS)];
            let corners = [(x, y), (next_x, y), (x, next_y), (next_x, next_y)];
            for (index, layer) in layers.iter().copied().enumerate() {
                // The base layer is owned at every corner. The shader decodes the codes with the original shader's
                // literal owned value and constant-reciprocal cardinal/diagonal normalization.
                let codes = corners.into_iter().enumerate().fold(0, |codes, (corner, (px, py))| {
                    let code = if index == 0 { ALPHA_OWNED } else { alpha_code(&owners, layer[0], px, py) };
                    codes | (code << (corner as u32 * ALPHA_CODE_BITS))
                });
                let mut cached_layer = layer;
                // Sorting is complete. Its key word can hold the exact eight
                // grime-neighbor decisions for each of the four owning cells.
                cached_layer[1] = corners.into_iter().enumerate().fold(0, |word, (corner, (px, py))| {
                    word | (u32::from(grime_mask(raw, available, cells, layer, px, py)) << (corner * 8))
                });
                cached_layer[2] |= codes << PAYLOAD_BITS;
                output[page as usize * PAGE_TEXELS + first_layer + index] = cached_layer;
            }
            first_layer += layers.len();
        }
    }
    output[GUARD_AT] = [chunk.x, chunk.y, map, 1];
    Some(output)
}

/// Names the pages of a bake (`build_stack_pages`) in its headers' locations: `pages[n]` for its page n.
pub(super) fn place_pages(stacks: &mut [[u32; 4]], pages: &[u32]) {
    for header in &mut stacks[..GUARD_AT] {
        let page = pages[(header[3] >> LOCATION_FIRST_BITS) as usize];
        header[3] = (header[3] & LOCATION_FIRST_MASK) | (page << LOCATION_FIRST_BITS);
    }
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
    use crate::util_lib::wesl_source::{wesl_const, wesl_f32_const};

    const COVERAGE_WESL: &str = include_str!("../../../../assets/shaders/world/land/coverage.wesl");

    fn fixture() -> (Vec<Option<EcTerrainParams>>, Vec<bool>, [u16; HALO * HALO]) {
        let mut params = vec![None; 64];
        params[1] = Some(EcTerrainParams([1, 1, 242 | (153 << 8), 137]));
        params[2] = Some(EcTerrainParams([2, 2, 242 | (153 << 8), 137]));
        params[3] = params[2];
        let mut raw = [2; HALO * HALO];
        raw[HALO + 1] = 1;
        (params, vec![true; 64], raw)
    }

    /// The pages of a chunk's stacks.
    pub(super) fn stacks(stacks: Option<Vec<[u32; 4]>>) -> Vec<[u32; 4]> {
        stacks.expect("the chunk has stacks")
    }

    /// A corner location's page and its first layer's texel there.
    pub(super) fn location(location: u32) -> (usize, usize) {
        ((location >> LOCATION_FIRST_BITS) as usize, (location & LOCATION_FIRST_MASK) as usize)
    }

    /// The layers of the corner at (x, y) of a bake's pages.
    fn corner_layers(stacks: &[[u32; 4]], x: usize, y: usize) -> &[[u32; 4]] {
        let [count, _, _, at] = stacks[y * SIDE + x];
        let (page, first) = location(at);
        &stacks[page * PAGE_TEXELS + first..][..count as usize]
    }

    /// The original shader's mask normalization of an alpha byte: an owned or 255 byte is 1.0 exactly, any other is the
    /// byte times the f32 reciprocal of 255 (`ec_cache_alpha` in land/coverage.wesl decodes the codes to these).
    pub(super) fn original_alpha(byte: u8) -> f32 {
        if byte == 255 { 1.0 } else { f32::from(byte) * (1.0f32 / 255.0) }
    }

    /// The alpha of a layer texel at a corner (0..4), as the original normalization of the byte its code names.
    fn alpha(layer: [u32; 4], corner: u32) -> f32 {
        let code = (layer[2] >> (PAYLOAD_BITS + corner * ALPHA_CODE_BITS)) & ((1 << ALPHA_CODE_BITS) - 1);
        match code {
            ALPHA_NONE => 0.0,
            ALPHA_CARDINAL => original_alpha(layer[3] as u8),
            ALPHA_DIAGONAL => original_alpha((layer[3] >> 8) as u8),
            _ => 1.0,
        }
    }

    #[test]
    fn preserves_canonical_base_and_first_nonbase_alias() {
        let (params, available, mut raw) = fixture();
        raw[15 * HALO + 15] = 3; // First candidate for corner (15,15).
        let output = stacks(build_stack_pages(UVec2::new(4, 5), 7, &raw, &params, &available, &[0; HALO * HALO], [1, 2]));
        let layers = corner_layers(&output, 15, 15);
        assert_eq!(layers.len(), 2);
        assert_eq!(layers[0][2] & 0xFFFF, 1);
        assert_eq!(layers[1][2] & 0xFFFF, 3);
        assert_eq!(layers[1][1], 0xFFFF_FFEF); // The raw alias matches only NW of the first cell.
        assert_eq!([0, 1, 2, 3].map(|corner| alpha(layers[1], corner)), [1.0; 4]);
        assert_eq!(output[GUARD_AT], [4, 5, 7, 1]);
    }

    #[test]
    fn positive_edge_membership_requires_exterior_owners() {
        let (mut params, available, mut raw) = fixture();
        for x in 0..HALO { raw[x] = 1; }
        for y in 0..HALO { raw[y * HALO] = 1; }
        raw[HALO + 1] = 2;
        let output = stacks(build_stack_pages(UVec2::ZERO, 0, &raw, &params, &available, &[0; HALO * HALO], [1, 2]));
        assert_eq!(alpha(corner_layers(&output, 0, 0)[1], 0).to_bits(), 0.0f32.to_bits());
        params[2].as_mut().unwrap().0[3] = 1; // Point mask, no positive exponent.
        let output = stacks(build_stack_pages(UVec2::ZERO, 0, &raw, &params, &available, &[0; HALO * HALO], [1, 2]));
        assert_eq!(alpha(corner_layers(&output, 0, 0)[1], 0).to_bits(), 1.0f32.to_bits());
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
            corner_layers(output, x, y).iter().any(|layer| layer[0] == FRAME_MATERIAL)
        };
        let blending = stacks(build_stack_pages(UVec2::ZERO, 0, &raw, &params, &available, &[0; HALO * HALO], [1, 2]));
        let mut cells = [0; HALO * HALO];
        cells[frame_cell] = CELL_NEVER_BLENDS;
        let alone = stacks(build_stack_pages(UVec2::ZERO, 0, &raw, &params, &available, &cells, [1, 2]));
        for (x, y) in [(14, 14), (15, 15), (16, 16)] {
            assert!(has_frame_layer(&blending, x, y), "({x}, {y})");
            assert!(!has_frame_layer(&alone, x, y), "({x}, {y})");
        }
    }

    /// A chunk's layers fill its first page right after the guard, each corner's after the previous corner's; those of
    /// the corners it has no room left for fill the next pages, a corner's in one page. Placed, each header names its
    /// corner's page.
    #[test]
    fn a_chunk_whose_layers_outgrow_its_first_page_fills_more() {
        // Pages for the bake: not in order, and in different layers.
        const PAGES: [u32; 5] = [PAGES_PER_LAYER + 7, 3, 2 * PAGES_PER_LAYER - 1, PAGES_PER_LAYER, 40];
        let (mut params, available, mut raw) = fixture();
        let output = stacks(build_stack_pages(UVec2::ZERO, 0, &raw, &params, &available, &[0; HALO * HALO], [1, 2]));
        assert_eq!(output.len(), PAGE_TEXELS);
        assert_eq!(output[0][3] as usize, FIRST_LAYER_AT);
        for at in 1..SIDE * SIDE { assert_eq!(output[at][3], output[at - 1][3] + output[at - 1][0], "corner {at}"); }
        // A checkerboard of 16 materials whose cells own the chunk's edges too: every 4 x 4 scan the chunk's edges
        // don't clip holds all 16, which with the base fill MAX_STACK_LAYERS, the most a chunk lays out. Its 124 x 124
        // scanned cells and 1024 bases, 16400 layer texels, far beyond the first page's 3071: the most pages it takes.
        const MATERIALS: usize = 16;
        const MOST_PAGES: usize = 5;
        // The flag (the bake's `p[3] & 8`) that leaves a chunk's edge cell unowned when the cell outside differs.
        const OWNED_WHEN_OUTSIDE_MATCHES: u32 = 8;
        for id in 0..MATERIALS {
            params[10 + id] = Some(EcTerrainParams([10 + id as u32, 10 + id as u32, 242 | (153 << 8),
                137 & !OWNED_WHEN_OUTSIDE_MATCHES]));
        }
        for y in 0..HALO {
            for x in 0..HALO { raw[y * HALO + x] = (10 + (y % 4) * 4 + x % 4) as u16; }
        }
        let baked = stacks(build_stack_pages(UVec2::ZERO, 0, &raw, &params, &available, &[0; HALO * HALO], [1, 25]));
        assert_eq!(baked.len(), MOST_PAGES * PAGE_TEXELS);
        assert_eq!(baked[GUARD_AT], [0, 0, 0, 1]);
        let mut placed = baked.clone();
        place_pages(&mut placed, &PAGES);
        let mut previous = (0, FIRST_LAYER_AT);
        for at in 0..SIDE * SIDE {
            let [count, _, _, location_at] = baked[at];
            let (page, first) = location(location_at);
            let unclipped = |v: usize| (1..SIDE - 2).contains(&v);
            if unclipped(at % SIDE) && unclipped(at / SIDE) {
                assert_eq!(count as usize, MAX_STACK_LAYERS, "corner {at}");
            }
            assert!(first + count as usize <= PAGE_TEXELS, "corner {at}");
            // Each corner's layers follow the previous corner's, or begin the next page.
            assert!((page, first) == previous || (page == previous.0 + 1 && first == 0), "corner {at}");
            previous = (page, first + count as usize);
            assert_eq!(location(placed[at][3]), (PAGES[page] as usize, first), "corner {at}");
        }
        assert_eq!(previous.0, MOST_PAGES - 1);
        assert_eq!(placed[GUARD_AT..], baked[GUARD_AT..]);
    }

    /// land/coverage.wesl takes a cache hit's first layer texel and page from its header's location, and packs its corner
    /// above them into one u32 (`EcTerrainCache.location`): each field's bits must hold the largest value this cache
    /// lays out.
    #[test]
    fn the_shader_packs_every_cache_location() {
        // A bilinear 2 x 2's corners of the owning cell: the corner field holds delta.y * 2 + delta.x.
        const BILINEAR_CORNERS: usize = 4;
        let bits = |name: &str| -> u32 {
            let value = wesl_const(COVERAGE_WESL, name);
            value.trim_end_matches('u').parse().unwrap_or_else(|_| panic!("`const {name}` is `{value}`"))
        };
        let fits = |largest: usize, name: &str| assert!(largest < 1 << bits(name), "{largest} overflows {name}");
        // A corner's first layer lies within its page, before at least that layer.
        assert_eq!(bits("EC_CACHE_FIRST_BITS"), LOCATION_FIRST_BITS);
        fits(PAGE_TEXELS - 1, "EC_CACHE_FIRST_BITS");
        // The last page of the most layers the cache grows to, below the bases' unpublished page, u16::MAX.
        let last_page = (runtime::MAX_LAYERS * PAGES_PER_LAYER - 1) as usize;
        assert!(last_page < usize::from(u16::MAX), "{last_page} is not below the unpublished page");
        fits(last_page, "EC_CACHE_PAGE_BITS");
        let used = bits("EC_CACHE_FIRST_BITS") + bits("EC_CACHE_PAGE_BITS");
        assert!((BILINEAR_CORNERS - 1) < 1 << (u32::BITS - used), "the corner overflows the location");
    }

    /// The shader reads the page layout this cache writes.
    #[test]
    fn the_shader_reads_the_page_layout_the_cache_writes() {
        let value = |name: &str| -> u32 {
            let value = wesl_const(COVERAGE_WESL, name);
            value.trim_end_matches('u').parse().unwrap_or_else(|_| panic!("`const {name}` is `{value}`"))
        };
        assert_eq!(value("EC_CACHE_PAGE_SIDE"), PAGE_SIDE);
        assert_eq!(value("EC_CACHE_PAGES_PER_ROW"), PAGES_PER_ROW);
        assert_eq!(value("EC_CACHE_GUARD_AT") as usize, GUARD_AT);
        assert_eq!(value("EC_CACHE_PAYLOAD_BITS"), PAYLOAD_BITS);
        assert_eq!(value("EC_CACHE_ALPHA_BITS"), ALPHA_CODE_BITS);
        assert_eq!(value("EC_CACHE_ALPHA_NONE"), ALPHA_NONE);
        assert_eq!(value("EC_CACHE_ALPHA_CARDINAL"), ALPHA_CARDINAL);
        assert_eq!(value("EC_CACHE_ALPHA_OWNED"), ALPHA_OWNED);
        assert_eq!(value("EC_CACHE_MAX_LAYERS") as usize, MAX_STACK_LAYERS);
        for page in [0, 1, PAGES_PER_ROW, PAGES_PER_LAYER - 1, PAGES_PER_LAYER, 3 * PAGES_PER_LAYER + 37] {
            let (layer, origin) = page_origin(page);
            assert_eq!(layer, page / PAGES_PER_LAYER);
            assert!(origin.x + PAGE_SIDE <= LAYER_SIDE && origin.y + PAGE_SIDE <= LAYER_SIDE, "page {page}");
        }
        assert_eq!(page_origin(PAGES_PER_ROW + 1).1, UVec2::splat(PAGE_SIDE));
    }

    /// The shader's alpha scale is the f32 reciprocal of 255 (0x3B808081), which the original normalization multiplies
    /// by: a division by 255.0 differs from it for 126 bytes, so the decode reproduces every byte's bits only by it.
    #[test]
    fn the_shader_decodes_every_weight_with_the_original_normalization() {
        const RECIPROCAL_OF_255_BITS: u32 = 0x3B80_8081;
        const DIVISION_DIFFERS: usize = 126;
        let scale = wesl_f32_const(COVERAGE_WESL, "EC_CACHE_ALPHA_SCALE");
        assert_eq!(scale.to_bits(), RECIPROCAL_OF_255_BITS);
        assert_eq!((1.0f32 / 255.0).to_bits(), RECIPROCAL_OF_255_BITS);
        let differs = (0..=u8::MAX).filter(|&byte| byte != u8::MAX
            && (f32::from(byte) * scale).to_bits() != (f32::from(byte) / 255.0).to_bits()).count();
        assert_eq!(differs, DIVISION_DIFFERS);
        for byte in 0..=u8::MAX {
            let weights = u32::from(byte) | (u32::from(byte) << 8);
            for code in [ALPHA_CARDINAL, ALPHA_DIAGONAL] {
                let layer = [0, 0, code << PAYLOAD_BITS, weights];
                assert_eq!(alpha(layer, 0).to_bits(), original_alpha(byte).to_bits(), "byte {byte}, code {code}");
            }
        }
    }

    /// The cache bakes nothing beyond the zoom where the land shader stops reading it.
    #[test]
    fn the_cache_and_the_shader_stop_at_one_zoom() {
        assert_eq!(wesl_f32_const(COVERAGE_WESL, "EC_STACK_MAX_ZOOM"), runtime::EC_STACK_MAX_ZOOM);
    }
}
