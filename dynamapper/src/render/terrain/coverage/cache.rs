//! Cache the original sorted ownership stack at each possible bilinear corner.
//! Shading stays in its existing fragment call sites; only reconstruction moves: the GPU bakes the stacks with the
//! fragment's own builder (bake.rs, land/coverage_bake.wesl), into the pages the cache gives them (runtime.rs).
use bevy::math::UVec2;
mod bake;
mod runtime;
pub(crate) use bake::{init_pipeline as init_bake_pipeline, sys_dispatch as sys_dispatch_bakes,
    sys_map_readbacks as sys_map_bake_readbacks, RenderStackBakes};
pub(crate) use runtime::{StackCache, sys_extract_bakes, sys_prepare, DEFAULT_BUDGET_MIB, LAYER_MIB};
#[cfg(test)]
mod gpu_tests;

pub(super) const SIDE: usize = 32;
pub(super) const HALO: usize = SIDE + 2;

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
/// `EcTerrainCache.location`). A bake lays them out into the pages the cache gives it, the first the one the bases name
/// (land/coverage_bake.wesl).
pub(super) const GUARD_AT: usize = SIDE * SIDE;
pub(super) const FIRST_LAYER_AT: usize = GUARD_AT + 1;
#[cfg(test)]
pub(super) const LOCATION_FIRST_BITS: u32 = 12;
/// The layers of one corner's stack at most: the chunk's base and the 16 cells of the 4 x 4 scan.
pub(super) const MAX_STACK_LAYERS: usize = 17;
/// The pages a chunk's stacks take at most: its corners' layers, MAX_STACK_LAYERS each at most, fill its first page
/// after the headers and the guard, then whole pages; a corner's lie in one page, so a page a corner's layers leave for
/// the next holds fewer than MAX_STACK_LAYERS texels unused.
pub(super) const MAX_CHUNK_PAGES: usize = {
    let unused = MAX_STACK_LAYERS - 1;
    let first = PAGE_TEXELS - FIRST_LAYER_AT - unused;
    1 + (SIDE * SIDE * MAX_STACK_LAYERS - first).div_ceil(PAGE_TEXELS - unused)
};

/// The array layer of the cache texture that holds `page`, and the page's first texel there.
pub(super) fn page_origin(page: u32) -> (u32, UVec2) {
    let within = page % PAGES_PER_LAYER;
    (page / PAGES_PER_LAYER, UVec2::new(within % PAGES_PER_ROW, within / PAGES_PER_ROW) * PAGE_SIDE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util_lib::wesl_source::{wesl_const, wesl_f32_const};

    const COVERAGE_WESL: &str = include_str!("../../../../assets/shaders/world/land/coverage.wesl");
    const BAKE_WESL: &str = include_str!("../../../../assets/shaders/world/land/coverage_bake.wesl");
    const LOCATION_FIRST_MASK: u32 = (1 << LOCATION_FIRST_BITS) - 1;
    /// A layer texel: [material, grime masks (a byte a corner), payload | alpha codes, weights | flags]. Its alpha at
    /// each of its four corners (x, y; next x, y; x, next y; next x, next y) is a code of ALPHA_CODE_BITS above the
    /// payload's PAYLOAD_BITS: none, the cardinal weight (the weights' low byte), the diagonal one (their next byte), or
    /// owned, 1.0 (land/coverage.wesl `ec_cache_alpha`).
    pub(super) const PAYLOAD_BITS: u32 = 16;
    pub(super) const ALPHA_CODE_BITS: u32 = 2;
    pub(super) const ALPHA_NONE: u32 = 0;
    pub(super) const ALPHA_CARDINAL: u32 = 1;
    pub(super) const ALPHA_DIAGONAL: u32 = 2;
    pub(super) const ALPHA_OWNED: u32 = 3;

    /// A u32 constant of a shader `source`.
    fn u32_const(source: &str, name: &str) -> u32 {
        let value = wesl_const(source, name);
        value.trim_end_matches('u').parse().unwrap_or_else(|_| panic!("`const {name}` is `{value}`"))
    }

    /// A corner location's page and its first layer's texel there.
    pub(super) fn location(location: u32) -> (usize, usize) {
        ((location >> LOCATION_FIRST_BITS) as usize, (location & LOCATION_FIRST_MASK) as usize)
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

    /// The bake lays out a chunk as the cache sizes it: its corners, the pages a job names, its limits and its raw
    /// pairs' fields; and its threads take the corners in equal shares.
    #[test]
    fn the_bake_lays_out_the_chunks_the_cache_sizes() {
        // A job's words before its pages (bake.rs `BakeJob`): its chunk's two, its map, its limits, its page count.
        const JOB_WORDS_BEFORE_PAGES: usize = 5;
        assert_eq!(u32_const(BAKE_WESL, "EC_BAKE_SIDE") as usize, SIDE);
        assert_eq!(u32_const(BAKE_WESL, "EC_BAKE_MAX_PAGES") as usize, MAX_CHUNK_PAGES);
        assert_eq!(u32_const(BAKE_WESL, "EC_BAKE_LIMIT_BITS"), bake::LIMIT_BITS);
        assert_eq!(u32_const(BAKE_WESL, "EC_BAKE_PAIR_BITS"), u16::BITS);
        assert_eq!(size_of::<bake::BakeJob>(), (JOB_WORDS_BEFORE_PAGES + MAX_CHUNK_PAGES) * size_of::<u32>());
        let threads = u32_const(BAKE_WESL, "EC_BAKE_WORKGROUP_SIZE") as usize;
        assert_eq!(SIDE * SIDE % threads, 0, "{threads} threads share the corners unequally");
        // The stacks of a chunk whose every corner has the most layers take the most pages.
        let mut pages = 1;
        let mut first = FIRST_LAYER_AT;
        for _ in 0..SIDE * SIDE {
            if first + MAX_STACK_LAYERS > PAGE_TEXELS { (pages, first) = (pages + 1, 0); }
            first += MAX_STACK_LAYERS;
        }
        assert_eq!(pages, MAX_CHUNK_PAGES);
    }

    #[test]
    fn the_shader_packs_every_cache_location() {
        // A bilinear 2 x 2's corners of the owning cell: the corner field holds delta.y * 2 + delta.x.
        const BILINEAR_CORNERS: usize = 4;
        let bits = |name: &str| u32_const(COVERAGE_WESL, name);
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
        let value = |name: &str| u32_const(COVERAGE_WESL, name);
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
