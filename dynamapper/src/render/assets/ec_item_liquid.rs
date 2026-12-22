//! Original item-only fourth sources. Terrain's blend input is a separate graph.

use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use udd_assets::tilemeta::{EcMaterialPhysicalPackage, TileMetaItemTextureRef, TileMetaPackage};
use uocf::enhanced::tileart::ArtMaterial;

const LOOKUP_WIDTH: u32 = 256;
const _: () = assert!(LOOKUP_WIDTH.is_power_of_two(), "the shaders shift by the lookup's width (ec_liquid.wesl `ec_lookup_record`)");
/// Graphics per item source; the Kingdom Reborn items follow the Enhanced ones (`ec_item_surface::KR_ITEM_RECORD_BASE`).
const ITEM_CAPACITY: u32 = 65_536;
const ITEM_RECORD_COUNT: u32 = ITEM_CAPACITY * super::ec_item_surface::ITEM_SOURCE_COUNT as u32;
/// Item position of the water shader's fourth map: the client binds item i to map i.
const FOURTH_SOURCE_POSITION: u8 = 3;

#[derive(Resource, Clone)]
pub struct EcItemLiquidImages {
    /// Shares the terrain auxiliary atlas, including its transparent layer zero.
    pub atlas: Handle<Image>,
    pub lookup: Handle<Image>,
}

fn fourth_source<'a>(material: &ArtMaterial, refs: &'a [TileMetaItemTextureRef])
    -> Option<&'a TileMetaItemTextureRef> {
    if material.block_index != 0 || material.shader_name.as_deref() != Some("UOWaterShader") {
        return None;
    }
    refs.iter().find(|r| r.block_index == material.block_index && r.item_index == FOURTH_SOURCE_POSITION
        && r.is_world_art() && r.physical_package() == EcMaterialPhysicalPackage::Texture
        && r.uv_set <= 1 && r.texture_stretch.is_finite() && r.texture_stretch > 0.0)
}

/// `sources` are the item sources' record bases and tile data (`ec_item_surface::ItemRecordSource`); `assign` places
/// a texture ref of the source at that index in the auxiliary atlas.
pub(super) fn create_lookup(
    images: &mut Assets<Image>,
    sources: &[(u32, &TileMetaPackage)],
    mut assign: impl FnMut(usize, &TileMetaItemTextureRef) -> Option<(u32, UVec2)>,
) -> Handle<Image> {
    // Two Rgba32Uint records per graphic, independent of the 14-bit land IDs.
    // First: atlas layer, width, height, Technique[1].
    // Second: repetition and two scroll velocities as f32 bits, original UV set.
    let mut records = vec![[0u32; 4]; (ITEM_RECORD_COUNT * 2) as usize];
    for (source_index, &(base, tilemeta)) in sources.iter().enumerate() {
        for tile in tilemeta.item_tiles().iter().filter(|tile| tile.tile_id < ITEM_CAPACITY) {
            let Some(material) = tilemeta.item_material(tile.tile_id, 0) else { continue; };
            let Some(source) = fourth_source(material, tilemeta.item_texture_refs(tile.tile_id)) else { continue; };
            let Some((layer, extent)) = assign(source_index, source) else { continue; };
            let index = (base + tile.tile_id) as usize * 2;
            records[index] = [layer, extent.x, extent.y, material.technique.get(1).copied().unwrap_or(0) as u32];
            records[index + 1] = [source.texture_stretch.to_bits(),
                material.tweaks.get(2).copied().unwrap_or(0.0).to_bits(),
                material.tweaks.get(3).copied().unwrap_or(0.0).to_bits(), source.uv_set];
        }
    }
    images.add(Image::new(
        Extent3d { width: LOOKUP_WIDTH, height: ITEM_RECORD_COUNT * 2 / LOOKUP_WIDTH, depth_or_array_layers: 1 },
        TextureDimension::D2,
        bytemuck::cast_slice(&records).to_vec(),
        TextureFormat::Rgba32Uint,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fourth_source_uses_original_shader_position_and_physical_family() {
        let material = ArtMaterial { shader_name: Some("UOWaterShader".into()), ..Default::default() };
        let source = TileMetaItemTextureRef {
            texture_id: 6038, texture_type: 1, physical_package: EcMaterialPhysicalPackage::Texture as u8,
            item_index: FOURTH_SOURCE_POSITION, uv_set: 0, texture_stretch: 1.0, ..Default::default()
        };
        let refs = [TileMetaItemTextureRef { block_index: 1, ..source }, source];
        assert_eq!(fourth_source(&material, &refs).unwrap().block_index, 0);
        for wrong in [
            TileMetaItemTextureRef { physical_package: EcMaterialPhysicalPackage::LegacyTexture as u8, ..source },
            TileMetaItemTextureRef { item_index: FOURTH_SOURCE_POSITION - 1, ..source },
            TileMetaItemTextureRef { uv_set: 2, ..source },
            TileMetaItemTextureRef { texture_stretch: f32::NAN, ..source },
        ] {
            assert!(fourth_source(&material, &[wrong]).is_none());
        }
        let terrain = ArtMaterial { shader_name: Some("UOWaterTerrainLayer".into()), ..material };
        assert!(fourth_source(&terrain, &[source]).is_none());
    }

    #[test]
    fn item_lookup_keeps_masks_and_parameters_distinct_above_land_capacity() {
        use bytemuck::Zeroable;
        use udd_assets::tilemeta::*;
        use udd_container::{AddFileRequest, CompressionFlag, DataType, LookupMode, UddpBuilder, UddpReader};

        let mut items = vec![TileMetaItemTile::zeroed(); 17002];
        for (id, item) in items.iter_mut().enumerate() { item.tile_id = id as u32; }
        let mut spans = vec![TileMetaItemTextureRefSpan::zeroed(); items.len()];
        spans[17000] = TileMetaItemTextureRefSpan { start: 0, len: 1, ..Default::default() };
        spans[17001] = TileMetaItemTextureRefSpan { start: 1, len: 1, ..Default::default() };
        let refs = [6038, 2100014].map(|texture_id| TileMetaItemTextureRef {
            texture_id, texture_type: 1, physical_package: EcMaterialPhysicalPackage::Texture as u8,
            item_index: FOURTH_SOURCE_POSITION, texture_stretch: 1.0, ..Default::default()
        });
        let source = br#"{"17000":[{"block_index":0,"shader_name":"UOWaterShader","technique":[0,1],"tweaks":[0,0,-0.02,0.001],"field_04":0}],"17001":[{"block_index":0,"shader_name":"UOWaterShader","technique":[0,2],"tweaks":[0,0,0,0],"field_04":0}]}"#;
        let definitions = TileMetaItemDefinitions::default().to_bytes().unwrap();
        let refs = encode_item_texture_refs(&refs);
        let lights = encode_item_lights(&[]);
        let tileart_records = udd_assets::tilemeta::TileMetaTileArtRecords::default().to_bytes();
        let classic_paperdoll = udd_assets::tilemeta::TileMetaClassicPaperdoll::default().to_bytes();
        let animations = udd_assets::tilemeta::TileMetaItemAnimations::default().to_bytes();
        let mut builder = UddpBuilder::new(LookupMode::VirtualPathHash);
        for (path, data) in [
            (TILEMETA_LAND_ENTRY_PATH, b"".as_slice()),
            (TILEMETA_ITEM_ENTRY_PATH, bytemuck::cast_slice(&items)),
            (TILEMETA_ITEM_TEXTURE_REF_INDEX_ENTRY_PATH, bytemuck::cast_slice(&spans)),
            (TILEMETA_ITEM_TEXTURE_REF_ENTRY_PATH, refs.as_slice()),
            (TILEMETA_ITEM_MATERIAL_ENTRY_PATH, source.as_slice()),
            (TILEMETA_ITEM_DEFINITION_ENTRY_PATH, definitions.as_slice()),
            (TILEMETA_ITEM_LIGHT_ENTRY_PATH, lights.as_slice()),
            (udd_assets::tilemeta::TILEMETA_TILEART_RECORD_ENTRY_PATH, tileart_records.as_slice()),
            (udd_assets::tilemeta::TILEMETA_CLASSIC_PAPERDOLL_ENTRY_PATH, classic_paperdoll.as_slice()),
            (udd_assets::tilemeta::TILEMETA_ITEM_ANIMATION_ENTRY_PATH, animations.as_slice()),
        ] {
            builder.add_file(AddFileRequest {
                data_type: DataType::Metadata as u8, compression: CompressionFlag::ZstdNoDict,
                width: 0, height: 0, virtual_path: Some(path), path_hash64: None, id: None, data,
            }).unwrap();
        }
        let tilemeta = TileMetaPackage::from_uddp_package(UddpReader::open(builder.build().unwrap()).unwrap()).unwrap();
        let mut images = Assets::<Image>::default();
        // The second source stands for the Kingdom Reborn items: its records follow the first source's, with its layers.
        const KR_LAYER_OFFSET: u32 = 1;
        let kr_base = super::super::ec_item_surface::KR_ITEM_RECORD_BASE;
        let lookup = create_lookup(&mut images, &[(0, &tilemeta), (kr_base, &tilemeta)],
            |source, r| Some((r.texture_id + source as u32 * KR_LAYER_OFFSET, UVec2::splat(64))));
        let records: &[[u32; 4]] = bytemuck::cast_slice(images.get(&lookup).unwrap().data.as_ref().unwrap());
        assert_eq!(records[17000 * 2], [6038, 64, 64, 1]);
        assert_eq!(records[17001 * 2], [2100014, 64, 64, 2]);
        assert_eq!(records[17000 * 2 + 1], [1.0f32.to_bits(), (-0.02f32).to_bits(), 0.001f32.to_bits(), 0]);
        assert_eq!(records[0], [0; 4]);
        let kr = (kr_base + 17000) as usize * 2;
        assert_eq!(records[kr], [6038 + KR_LAYER_OFFSET, 64, 64, 1]);
        assert_eq!(records[kr + 1], records[17000 * 2 + 1]);
    }
}
