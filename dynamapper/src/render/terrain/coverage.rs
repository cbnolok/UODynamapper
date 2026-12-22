//! Original EC terrain ownership parameters and the first layer of each chunk.

use bevy::prelude::*;
use std::collections::BTreeMap;
use udd_assets::tex_land_ec::TexLandEcPackage;
use uocf::enhanced::terrain_definition::TerrainLayerClass;
use crate::render::assets::tile_atlas::is_black_land;
mod cache;
pub(crate) use cache::{RenderStackBakes, init_bake_pipeline as init_stack_bake_pipeline,
    sys_dispatch_bakes as sys_dispatch_stack_cache_bakes, sys_extract_bakes as sys_extract_stack_cache_bakes,
    sys_map_bake_readbacks as sys_map_stack_cache_readbacks, sys_prepare as sys_prepare_stack_cache,
    LAYER_MIB as STACK_CACHE_LAYER_MIB};
#[cfg(test)]
pub(crate) use cache::DEFAULT_BUDGET_MIB as DEFAULT_STACK_CACHE_MIB;

/// GPU role 6: material ID, signed sorting key, cardinal/diagonal bytes,
/// then class (bits 0..2), positive exponent (3), terrain policy (4..6),
/// and linear coverage filtering (7). Mirrored in land/coverage.wesl.
///
/// Edge softness is the client's: `coverage_exponent` 0 gives a hard edge and point filtering, larger values
/// the soft 255 · 0.95^b / 255 · 0.6^b falloff and bilinear filtering (`UOTerrain::BuildTerrainCoverage`).
/// GPU class codes (bits 0..2 of the flags word; 0 is no EC material). Mirrored in land/coverage.wesl.
const GPU_LAYER_CLASS_DEFAULT: u32 = 1;
const GPU_LAYER_CLASS_WATER: u32 = 2;
const GPU_LAYER_CLASS_BUMP: u32 = 3;
/// `UOWaterTerrainLayer::SetMaterialId` 0x004601e0 stores `material × 1000`, so water layers sort after the others.
const WATER_LAYER_SORT_KEY_SCALE: u32 = 1000;
/// Added to the material ids of the EC-layout package drawn for the ids the land source's own package lacks
/// (routing.rs), so a material of the Kingdom Reborn land and one of tex_land_ec.uddp sharing an id stay two coverage
/// layers. The shaders compare material ids only for equality; the sort keys stay the source's.
const SECONDARY_PACKAGE_MATERIAL_ID_OFFSET: u32 = 1 << 24;
/// Bit 7 of the flags word: the material's coverage exponent is not 0, so its mask is filtered linearly and its edge
/// soft. Clear, the mask is point filtered and the edge hard (land/coverage.wesl).
pub(crate) const COVERAGE_FLAG_LINEAR_FILTERING: u32 = 1 << 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EcTerrainParams(pub [u32; 4]);

impl EcTerrainParams {
    pub fn for_tile(package: &TexLandEcPackage, payload: u32) -> Option<Self> {
        // Black land takes no part in the coverage: its material neither spreads over its neighbours nor theirs over
        // it, and it draws alone (tile_atlas.rs `TERRAIN_SHADER_FLAG_NEVER_BLENDS`). A cell that never blends, as a
        // black cave exit frame on the player's cave's mouth, is left out by its flag (land/coverage.wesl, cache.rs).
        if is_black_land(payload) { return None; }
        let id = package.resolve_material_decision(payload).material_id?;
        let source = package.source_material(id)?;
        let class = match source.texture.as_ref()?.layer_class() {
            TerrainLayerClass::Default => GPU_LAYER_CLASS_DEFAULT,
            TerrainLayerClass::Water => GPU_LAYER_CLASS_WATER,
            TerrainLayerClass::Bump => GPU_LAYER_CLASS_BUMP,
        };
        let b = source.coverage_exponent();
        if !b.is_finite() { return None; }
        let weights = coverage_weights(b);
        let key = if class == GPU_LAYER_CLASS_WATER { id.checked_mul(WATER_LAYER_SORT_KEY_SCALE)? } else { id };
        let flags = class | (u32::from(b > 0.0) << 3)
            | (u32::from(ec_land_shader_flags(package, payload)) << 4)
            | (if b != 0.0 { COVERAGE_FLAG_LINEAR_FILTERING } else { 0 });
        Some(Self([id, key, u32::from(weights[0]) | (u32::from(weights[1]) << 8), flags]))
    }

    /// Whether land of these parameters meets land of `other` with a hard edge, as the coverage draws it: of two
    /// materials the upper layer (the higher sort key, then material id, as `layer_limits` orders them) covers its own
    /// cells only, and with coverage exponent 0 its point-filtered mask stops at their edge. One material has no edge.
    pub fn meets_with_hard_edge(self, other: Self) -> bool {
        if self.0[0] == other.0[0] { return false; }
        let order = |params: Self| (params.0[1] as i32, params.0[0]);
        let upper = if order(self) > order(other) { self } else { other };
        upper.0[3] & COVERAGE_FLAG_LINEAR_FILTERING == 0
    }

    /// These parameters as the second EC-layout package of the land page atlas has them.
    pub fn from_secondary_package(self) -> Self {
        let [id, key, weights, flags] = self.0;
        Self([id + SECONDARY_PACKAGE_MATERIAL_ID_OFFSET, key, weights, flags])
    }
}

/// The terrain parameters of each lookup row (a land id, or an area row: routing.rs), from the EC-layout package the
/// land page atlas draws it from: the atlas package, or the other one for the rows routed to it. Mirrors the atlas
/// lookup's role 6 (`write_enhanced_land_lookup`); rows not resolved have none.
pub struct EcTerrainSources {
    pub params: Vec<Option<EcTerrainParams>>,
}

impl EcTerrainSources {
    pub fn none() -> Self {
        Self { params: vec![None; crate::render::assets::land::routing::LAND_ROUTE_ROW_COUNT] }
    }

    pub fn from_cache(cache: &crate::render::assets::land::cache::LandTextureCache) -> Self {
        let Some(primary) = cache.atlas_enhanced_land() else { return Self::none() };
        let secondary = cache.secondary_enhanced_land().map(|(_, package)| package);
        let row_count = cache.routes().row_count() as u32;
        let params = (0..crate::render::assets::land::routing::LAND_ROUTE_ROW_COUNT as u32).map(|id| {
            if id >= row_count {
                return None;
            }
            // The land id a route names draws its terrain parameters too.
            let routed = cache.routed_enhanced_land(id);
            match (routed, secondary) {
                (Some((package, target)), Some(secondary)) if std::sync::Arc::ptr_eq(package, secondary) => {
                    EcTerrainParams::for_tile(package, target).map(EcTerrainParams::from_secondary_package)
                }
                (Some((package, target)), _) if std::sync::Arc::ptr_eq(package, primary) => {
                    EcTerrainParams::for_tile(primary, target)
                }
                _ => EcTerrainParams::for_tile(primary, crate::render::assets::land::routing::land_id_of_row(id)),
            }
        }).collect();
        Self { params }
    }
}

fn coverage_weights(b: f32) -> [u8; 2] {
    if b <= 0.0 { return [0, 0]; }
    [0.95f32, 0.60f32].map(|base| (255.0 * f64::from(base).powf(f64::from(b))).trunc() as u8)
}

pub fn ec_land_shader_flags(package: &TexLandEcPackage, tile_id: u32) -> u16 {
    use crate::render::assets::tile_atlas::TERRAIN_SHADER_FLAG_REVIEWED_LIQUID;
    let Some(material_id) = package.resolve_material_decision(tile_id).material_id else {
        return 0;
    };
    let mut flags = 0u16;
    if package.source_material(material_id).and_then(|entry| entry.texture.as_ref())
        .is_some_and(|texture| texture.layer_class() == TerrainLayerClass::Water) {
        flags |= TERRAIN_SHADER_FLAG_REVIEWED_LIQUID;
    }
    flags
}

/// The next `EcTerrainBases::sources_revision`, shared by every instance: bases made anew never repeat the revision
/// of another's parameters.
static NEXT_SOURCES_REVISION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_sources_revision() -> u64 {
    NEXT_SOURCES_REVISION.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

#[derive(Resource)]
pub struct EcTerrainBases {
    pub image: Handle<Image>,
    pub params: Vec<Option<EcTerrainParams>>,
    cache: cache::StackCache,
    dimensions: UVec2,
    map: Option<u32>,
    values: Vec<[u16; 4]>,
    dirty: bool,
    /// Changes with `params`, at `set_sources`, and is never the same in two instances: what the statics read of
    /// `params` (art/static_surface.rs) is redrawn when it changes.
    sources_revision: u64,
}

impl EcTerrainBases {
    pub fn new(images: &mut Assets<Image>, dimensions: UVec2, sources: EcTerrainSources) -> Self {
        use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
        let dimensions = dimensions.max(UVec2::ONE);
        let values = vec![[u16::MAX; 4]; (dimensions.x * dimensions.y) as usize];
        let image = images.add(Image::new(
            Extent3d { width: dimensions.x, height: dimensions.y, depth_or_array_layers: 1 },
            TextureDimension::D2, bytemuck::cast_slice(&values).to_vec(), TextureFormat::Rgba16Uint,
            bevy::asset::RenderAssetUsages::MAIN_WORLD | bevy::asset::RenderAssetUsages::RENDER_WORLD,
        ));
        let cache = cache::StackCache::new(images);
        Self { image, params: sources.params, cache, dimensions, map: None, values, dirty: false,
            sources_revision: next_sources_revision() }
    }

    /// The revision of `params`, which changes with the land source drawn.
    pub fn sources_revision(&self) -> u64 { self.sources_revision }

    pub fn stack_image(&self) -> Handle<Image> { self.cache.image.clone() }

    /// Takes the terrain parameters of the land source now drawn (the source changed, and with it the EC-layout package
    /// each id comes from) and drops every published base and cached stack, so the next chunk pass republishes them;
    /// the image handles stay bound to the land material.
    pub fn set_sources(&mut self, sources: EcTerrainSources) {
        self.params = sources.params;
        self.sources_revision = next_sources_revision();
        self.cache.clear();
        self.map = None;
        self.values.fill([u16::MAX; 4]);
        self.dirty = true;
    }

    pub fn cached_chunk_count(&self) -> usize {
        self.values.iter().filter(|value| value[2] != u16::MAX).count()
    }

    /// The stack cache's texture layers, the chunks in its pages and the pages they take, and the chunks its budget had
    /// too few pages for.
    pub fn stack_cache_usage(&self) -> (u32, usize, usize, usize) { self.cache.usage() }

    pub fn begin_map(&mut self, map: u32) {
        if self.map != Some(map) {
            self.map = Some(map);
            self.values.fill([u16::MAX; 4]);
            self.cache.clear();
            self.dirty = true;
        }
    }

    pub fn set(&mut self, chunk: UVec2, limits: [u16; 2]) {
        if chunk.x >= self.dimensions.x || chunk.y >= self.dimensions.y { return; }
        let value = &mut self.values[(chunk.y * self.dimensions.x + chunk.x) as usize];
        if [value[0], value[1]] != limits {
            *value = [limits[0], limits[1], u16::MAX, u16::MAX];
            self.dirty = true;
            self.cache.limits_changed(chunk);
        }
    }

    pub fn flush(&mut self, images: &mut Assets<Image>) {
        if self.dirty {
            images.get_mut(&self.image).expect("EC terrain base image").data =
                Some(bytemuck::cast_slice(&self.values).to_vec());
            self.dirty = false;
        }
    }
}

/// All chunk materials participate in the original sorting, including a base
/// whose ownership is outside this fragment's immediate neighborhood.
pub fn layer_limits(payloads: impl IntoIterator<Item = u16>, params: &[Option<EcTerrainParams>]) -> Option<[u16; 2]> {
    let mut layers = BTreeMap::new();
    for payload in payloads {
        if let Some(Some(p)) = params.get(usize::from(payload)) {
            layers.entry((p.0[1] as i32, p.0[0]))
                .and_modify(|alias: &mut u16| *alias = (*alias).min(payload))
                .or_insert(payload);
        }
    }
    // Original shader 0x596c80 caps the sorted pass vector at 49 entries.
    let mut passes = layers.into_values().take(49);
    let first = passes.next()?;
    Some([first, passes.last().unwrap_or(first)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovered_weights_truncate_the_original_float_constants() {
        assert_eq!(coverage_weights(0.0), [0, 0]);
        assert_eq!(coverage_weights(1.0), [242, 153]);
        assert_eq!(coverage_weights(5.0), [197, 19]);
        assert_eq!(coverage_weights(0.15), [253, 236]);
    }

    #[test]
    fn chunk_base_uses_original_sort_key_and_deterministic_alias() {
        let mut params = vec![None; 65536];
        params[6000] = Some(EcTerrainParams([5, 5000, 0, 2]));
        params[200] = Some(EcTerrainParams([70, 70, 0, 1]));
        params[100] = params[200];
        assert_eq!(layer_limits([6000, 200, 100, 65535], &params), Some([100, 6000]));
        assert_eq!(layer_limits([65535], &params), None);
    }

    #[test]
    fn chunk_pass_limit_counts_materials_instead_of_aliases() {
        let mut params = vec![None; 16384];
        for id in 1..=60 {
            params[1000 + id] = Some(EcTerrainParams([id as u32, id as u32, 0, 1]));
            params[2000 + id] = params[1000 + id];
        }
        assert_eq!(layer_limits((1001..=1060).chain(2001..=2060), &params), Some([1001, 1049]));
    }

    #[test]
    fn the_upper_material_decides_whether_an_edge_is_hard() {
        let soft = |id: u32| EcTerrainParams([id, id, 242 | (153 << 8),
            GPU_LAYER_CLASS_DEFAULT | COVERAGE_FLAG_LINEAR_FILTERING]);
        let hard = |id: u32| EcTerrainParams([id, id, 0, GPU_LAYER_CLASS_DEFAULT]);
        // Grass (3) beside a wooden floor (11, exponent 0): the floor is the upper layer and stops at its cells.
        assert!(soft(3).meets_with_hard_edge(hard(11)));
        assert!(hard(11).meets_with_hard_edge(soft(3)));
        // A soft upper layer covers a hard lower one softly; land of one material has no edge.
        assert!(!hard(3).meets_with_hard_edge(soft(11)));
        assert!(!soft(3).meets_with_hard_edge(soft(11)));
        assert!(!hard(11).meets_with_hard_edge(hard(11)));
        // Water sorts by its scaled key, above a solid of a higher id.
        let hard_water = EcTerrainParams([5, 5 * WATER_LAYER_SORT_KEY_SCALE, 0, GPU_LAYER_CLASS_WATER]);
        let soft_water = EcTerrainParams([5, 5 * WATER_LAYER_SORT_KEY_SCALE, 0,
            GPU_LAYER_CLASS_WATER | COVERAGE_FLAG_LINEAR_FILTERING]);
        assert!(soft(70).meets_with_hard_edge(hard_water));
        assert!(!hard(70).meets_with_hard_edge(soft_water));
    }

    #[test]
    fn map_switch_clears_cached_chunk_bases() {
        let mut images = Assets::default();
        let mut bases = EcTerrainBases::new(&mut images, UVec2::splat(2), EcTerrainSources::none());
        bases.begin_map(0);
        bases.set(UVec2::ZERO, [5, 5]);
        bases.flush(&mut images);
        assert_eq!(&images.get(&bases.image).unwrap().data.as_ref().unwrap()[..2], &5u16.to_le_bytes());
        bases.begin_map(1);
        bases.flush(&mut images);
        assert!(bases.values.iter().all(|&value| value == [u16::MAX; 4]));
    }
}
