pub mod cache;
pub mod texture_array;
pub mod routing;
pub mod route_file;
pub(crate) mod aux_layers;
mod aux_atlas;
pub(crate) mod liquid_bump_mean;
pub(crate) mod page_atlas;
#[cfg(test)]
mod liquid_sampling_tests;

use crate::render::terrain::coverage;
use crate::render::terrain::mesh_material::{LandCustomMeshMaterial, LandMaterialKey};
use crate::render::terrain::CHUNK_STORAGE_BLOCKS_DIM;
use crate::app::system_sets::*;
use crate::prelude::*;
use bevy::prelude::*;
use bevy::time::common_conditions::on_timer;
use color_eyre::eyre::{self, WrapErr};
use std::time::{Duration, Instant};
use udd_assets::bc7::{expected_bc7_byte_len, extract_bc7_subrect, ImageExtent, BC7_BLOCK_BYTES, BC7_BLOCK_EDGE};
use udd_assets::{
    tex_art_cc::{PagePixelFormat, TexArtCcPackage},
    tex_land_cc::TexLandCcPackage,
    tex_land_ec::TexLandEcPackage,
    tilemeta::{TileMetaLandTile, TileMetaPackage},
};
use uocf::classic::land_texture::LandTextureSize;
use uocf::enhanced::terrain_definition::TerrainLayerClass;
use uocf::classic::map::{MapBlock, MapBlockRelPos};

pub struct LandTextureCachePlugin {
    pub registered_by: &'static str,
}
impl_tracked_plugin!(LandTextureCachePlugin);

// The small and big texmaps live in separate GPU texture arrays, each starting at its initial layer count and grown
// on demand up to its maximum.
const _: () = assert!(texture_array::TEXARRAY_SMALL_INITIAL_TILE_LAYERS <= texture_array::TEXARRAY_SMALL_MAX_TILE_LAYERS);
const _: () = assert!(texture_array::TEXARRAY_BIG_INITIAL_TILE_LAYERS <= texture_array::TEXARRAY_BIG_MAX_TILE_LAYERS);

/// Compact Classic land-art tiles used for flat wet terrain.
///
/// Classic land art is a 44×44 isometric diamond in `art.mul`, whereas the
/// ordinary terrain path samples the corresponding square `texmaps.mul`
/// texture. Keeping a separate compact atlas lets flat wet cells use the same
/// authored pixels as shoreline statics without replacing either graphic.
struct ClassicLandArtImages {
    atlas: Handle<Image>,
    lookup: Handle<Image>,
}

/// A power of two: the land shaders find a record with a mask and a shift (ec_liquid.wesl ec_lookup_record).
const CLASSIC_LAND_ART_LOOKUP_WIDTH: u32 = 256;
const _: () = assert!(CLASSIC_LAND_ART_LOOKUP_WIDTH.is_power_of_two(),
    "the land shaders shift by the Classic land art lookup's width");
const CLASSIC_LAND_ART_TILE_CAPACITY: u32 = 16_384;
const TILEMETA_FLAG_WET: u64 = 0x80;

enum LandShaderAtlasSource<'a> {
    /// The Classic texmaps, and what the Classic source holds for each land id.
    Cc(&'a std::sync::Arc<TexLandCcPackage>, &'a cache::ClassicLandIndex),
    /// The EC-layout package of the land source, and the other one for the ids it lacks or a route names (routing.rs).
    /// `primary_ids` holds, per lookup row, the land id of `primary` the row is written from: the id a route names,
    /// else the row's own.
    Ec { primary: &'a std::sync::Arc<TexLandEcPackage>, primary_ids: Vec<u32>, secondary: Option<SecondaryEnhancedLand<'a>> },
}

/// The other EC-layout land package's share of the land page atlas: the ids drawn from it, with the land id of the
/// package each draws, and the atlas pages of the pages their slots lie on. A page the atlas package holds as well, a
/// base page of the Kingdom Reborn land (`shared_atlas_page`), is the atlas package's; the others are appended after
/// the atlas package's pages, in ascending order.
struct SecondaryEnhancedLand<'a> {
    source: crate::settings::LandTextureSource,
    package: &'a std::sync::Arc<TexLandEcPackage>,
    ids: Vec<Option<u32>>,
    /// Each page of the package the drawn slots lie on, ascending, with its atlas page.
    pages: Vec<(u32, u32)>,
    /// The pages appended after the atlas package's, ascending.
    appended: Vec<u32>,
}

impl<'a> SecondaryEnhancedLand<'a> {
    /// `atlas`: the atlas package, of `atlas_page_count` pages; `ids`: each lookup row drawn from `package`, and the
    /// land id of the package it draws.
    fn new(source: crate::settings::LandTextureSource, package: &'a std::sync::Arc<TexLandEcPackage>, atlas: &TexLandEcPackage,
        atlas_page_count: u32, ids: impl Iterator<Item = (u32, u32)>) -> Self {
        let mut drawn = vec![None; LAND_PAGE_LOOKUP_TILE_CAPACITY as usize];
        let mut pages = std::collections::BTreeSet::new();
        for (row, source_id) in ids {
            if let Some(drawn) = drawn.get_mut(row as usize) {
                *drawn = Some(source_id);
                pages.extend(enhanced_land_tile_pages(package, source_id));
            }
        }
        let mut appended = Vec::new();
        let pages = pages.into_iter().map(|page| {
            let atlas_page = shared_atlas_page(atlas, package, page).unwrap_or_else(|| {
                appended.push(page);
                atlas_page_count + appended.len() as u32 - 1
            });
            (page, atlas_page)
        }).collect();
        Self { source, package, ids: drawn, pages, appended }
    }

    /// The land id of the package lookup row `row` is written from, if the package draws it.
    fn draws(&self, row: u32) -> Option<u32> {
        self.ids.get(row as usize).copied().flatten()
    }

    /// The atlas page of the package's `page`.
    fn atlas_page(&self, page: u32) -> u32 {
        self.pages.binary_search_by_key(&page, |&(page, _)| page).map_or(0, |index| self.pages[index].1)
    }
}

/// The page of the atlas package `atlas` that holds the texels of page `page` of the other EC-layout package
/// `secondary`, when one is the overlay of the other: the Kingdom Reborn land reads the textures it leaves to
/// tex_land_ec.uddp from that package's pages, appended after its own (`TexLandEcPackage::kr_land`), and its base is
/// always the tex_land_ec.uddp loaded (content.rs `load_kr_land`).
fn shared_atlas_page(atlas: &TexLandEcPackage, secondary: &TexLandEcPackage, page: u32) -> Option<u32> {
    if secondary.is_overlay() {
        return secondary.base_page_index(page);
    }
    (atlas.own_page_count()..atlas.pages().len() as u32).find(|&atlas_page| atlas.base_page_index(atlas_page) == Some(page))
}

/// The bytes of a MiB, for the logs.
const BYTES_PER_MIB: f64 = (1u64 << 20) as f64;
/// A power of two: the land shaders divide by it with shifts (land_bindings.wesl land_page_lookup_texel), and hold it
/// as a constant of their own (`the_land_shaders_hold_the_page_lookups_width`).
const LAND_PAGE_LOOKUP_WIDTH: u32 = 256;
const _: () = assert!(LAND_PAGE_LOOKUP_WIDTH.is_power_of_two(), "the land shaders shift by the page lookup's width");
/// Lookup rows per role: a row per land id, then an area row per land id (`routing::LandRowMap`). Mirrored as
/// `LAND_PAGE_LOOKUP_TILE_CAPACITY` in land/land_bindings.wesl and `LIQUID_LOOKUP_CAPACITY` in ec_liquid.wesl.
const LAND_PAGE_LOOKUP_TILE_CAPACITY: u32 = routing::LAND_ROUTE_ROW_COUNT as u32;
const LAND_PAGE_LOOKUP_ROLE_COUNT: u32 = 8;
const LAND_PAGE_LOOKUP_ROLE_BASE: u32 = 0;
const LAND_PAGE_LOOKUP_ROLE_DETAIL: u32 = 1;
const LAND_PAGE_LOOKUP_ROLE_MASK: u32 = 2;
const LAND_PAGE_LOOKUP_ROLE_NORMAL: u32 = 3;
/// A water material's main colour, or the bump layer's environment map (`LAND_PAGE_LOOKUP_ROLE_ENVIRONMENT` in
/// land/sampling.wesl).
const LAND_PAGE_LOOKUP_ROLE_ANIMATED: u32 = 4;
const LAND_PAGE_LOOKUP_ROLE_LIQUID_PARAMS: u32 = 5;
const LAND_PAGE_LOOKUP_ROLE_COVERAGE_PARAMS: u32 = 6;
/// A Classic texmap's edge colours (`cc_texmap_edge_colors`), on the Classic atlas' rows: the Classic terrain
/// transitions blend two texmaps only where their facing edges differ (land/cc_transitions.wesl). Mirrored as
/// `LAND_PAGE_LOOKUP_ROLE_CC_EDGE_COLORS` in land/land_bindings.wesl.
const LAND_PAGE_LOOKUP_ROLE_CC_EDGE_COLORS: u32 = 7;
/// The mean of a material's bump (`LAND_PAGE_LOOKUP_ROLE_NORMAL`), as f32 bits, on the EC atlas' rows, whose edge
/// colours role is free: the calm water's bump (`liquid_bump_mean_values`). Mirrored as `LIQUID_LOOKUP_ROLE_BUMP_MEAN`
/// in ec_liquid.wesl.
const LAND_PAGE_LOOKUP_ROLE_BUMP_MEAN: u32 = LAND_PAGE_LOOKUP_ROLE_CC_EDGE_COLORS;
/// The strip of a Classic texmap's side averaged into its edge colour: this fraction of the texmap's width or height,
/// at least one texel.
const CC_TEXMAP_EDGE_STRIP_DIVISOR: usize = 8;
/// Set in the alpha byte of a Classic texmap's first edge colour when the Classic transitions may blend it: not drawn
/// for a built surface (`cache::is_built_land_name`). Read as `CC_TRANSITION_BLENDS` in land/cc_transitions.wesl.
const CC_TEXMAP_BLENDS: u32 = 0xFF00_0000;
/// `w` of a liquid-params entry: the scroll comes from the source water tweaks.
const LIQUID_PARAMS_FROM_SOURCE: u32 = 1;
/// A slot's page index bits in the low half of its `x` (`packed_page_and_stretch`). Mirrored as
/// `LAND_PAGE_LOOKUP_PAGE_INDEX_MASK` in land/land_bindings.wesl and `LIQUID_LOOKUP_PAGE_INDEX_MASK` in ec_liquid.wesl.
const LAND_PAGE_LOOKUP_PAGE_INDEX_MASK: u32 = 0x7FFF;
/// Set in the `x` of a material's base slot (role 0) when the material has the bump layer's environment map, items 3
/// and 4 (`write_enhanced_land_lookup`): the land shader moves it into the tile's terrain flags and reads those two
/// roles for these materials alone. Mirrored as `LAND_PAGE_LOOKUP_FLAG_BUMP_ENVIRONMENT` in land/land_bindings.wesl.
const LAND_PAGE_LOOKUP_FLAG_BUMP_ENVIRONMENT: u32 = 0x8000;

fn classic_land_art_payload_id(tile: &TileMetaLandTile) -> Option<u32> {
    if tile.flags & TILEMETA_FLAG_WET == 0 {
        return None;
    }

    // The tile metadata's texture id normally addresses texmaps.mul. We can
    // look the corresponding land art up from the shader's existing payload
    // only when that mapping is identity (or zero, where the renderer already
    // falls back to the original land graphic id).
    let texture_id = u32::from(tile.texture_id);
    (texture_id == 0 || texture_id == tile.tile_id).then_some(tile.tile_id)
}

fn create_blank_classic_land_art_images(images: &mut Assets<Image>) -> ClassicLandArtImages {
    use bevy::render::render_resource::{
        Extent3d, TextureDimension, TextureFormat, TextureUsages, TextureViewDescriptor,
        TextureViewDimension,
    };

    let mut atlas = Image::new(
        Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        vec![0u8; 4],
        TextureFormat::Rgba8UnormSrgb,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    atlas.texture_descriptor.usage |= TextureUsages::TEXTURE_BINDING;
    atlas.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::D2Array),
        ..Default::default()
    });

    let lookup_height =
        (CLASSIC_LAND_ART_TILE_CAPACITY + CLASSIC_LAND_ART_LOOKUP_WIDTH - 1)
            / CLASSIC_LAND_ART_LOOKUP_WIDTH;
    let mut lookup = Image::new(
        Extent3d {
            width: CLASSIC_LAND_ART_LOOKUP_WIDTH,
            height: lookup_height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        vec![
            0u8;
            (CLASSIC_LAND_ART_LOOKUP_WIDTH * lookup_height * 16) as usize
        ],
        TextureFormat::Rgba32Uint,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    lookup.texture_descriptor.usage |= TextureUsages::TEXTURE_BINDING;

    ClassicLandArtImages {
        atlas: images.add(atlas),
        lookup: images.add(lookup),
    }
}

fn create_classic_land_art_images(
    images: &mut Assets<Image>,
    tex_art_cc: Option<&TexArtCcPackage>,
    tilemeta: Option<&TileMetaPackage>,
    classic_land: &cache::ClassicLandIndex,
) -> eyre::Result<ClassicLandArtImages> {
    use bevy::render::render_resource::{
        Extent3d, TextureDimension, TextureFormat, TextureUsages, TextureViewDescriptor,
        TextureViewDimension,
    };

    let (Some(tex_art_cc), Some(tilemeta)) = (tex_art_cc, tilemeta) else {
        return Ok(create_blank_classic_land_art_images(images));
    };

    // Besides flat wet terrain, the land without a texmap draws its art whole (routing.rs, mode
    // LAND_SOURCE_CLASSIC_ART), keyed by its land id. An id that some tile's texmap payload names is left out: the wet
    // check looks the art up by that payload.
    let texmap_payloads = (0..CLASSIC_LAND_ART_TILE_CAPACITY)
        .filter_map(|id| classic_land.texmap_id(id))
        .collect::<std::collections::HashSet<_>>();
    let art_only = (0..CLASSIC_LAND_ART_TILE_CAPACITY).filter(|&id| {
        classic_land.texmap_id(id).is_none() && classic_land.has_art(id) && !texmap_payloads.contains(&id)
    });
    let mut candidates = tilemeta
        .land_tiles()
        .iter()
        .filter_map(classic_land_art_payload_id)
        .chain(art_only)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .filter_map(|art_id| {
            if art_id >= CLASSIC_LAND_ART_TILE_CAPACITY {
                return None;
            }
            let slot = *tex_art_cc.present_slot(art_id)?;
            (slot.is_land() && slot.width != 0 && slot.height != 0).then_some((art_id, slot))
        })
        .collect::<Vec<_>>();

    if candidates.is_empty() {
        return Ok(create_blank_classic_land_art_images(images));
    }

    // Group by package page so each source page is decoded at most once. The
    // normal sprite cache streams those pages; this one-off derived atlas must
    // not repeatedly decode a full page for every wet tile on it.
    candidates.sort_unstable_by_key(|(art_id, slot)| (slot.page_index, *art_id));

    let atlas_width = candidates
        .iter()
        .map(|(_, slot)| u32::from(slot.width))
        .max()
        .unwrap_or(1)
        .max(1);
    let atlas_height = candidates
        .iter()
        .map(|(_, slot)| u32::from(slot.height))
        .max()
        .unwrap_or(1)
        .max(1);
    let layer_count = candidates.len() as u32 + 1; // layer 0 is the absent sentinel
    // BC7 pages keep their blocks: each slot's blocks are copied into its layer and no page is decoded. The array then
    // takes the art pages' sRGB BC7 format, as the RGBA path takes their sRGB texels.
    let bc7_pages = candidates.iter().all(|(_, slot)| tex_art_cc.pages().get(slot.page_index as usize)
        .is_some_and(|page| page.pixel_format == PagePixelFormat::Bc7));
    let layer_byte_len = if bc7_pages {
        expected_bc7_byte_len(ImageExtent::new(atlas_width, atlas_height)
            .map_err(|error| eyre::eyre!("Classic land art layer: {error}"))?)
    } else {
        (atlas_width * atlas_height * 4) as usize
    };
    let mut atlas_bytes = vec![0u8; layer_byte_len * layer_count as usize];

    let lookup_height =
        (CLASSIC_LAND_ART_TILE_CAPACITY + CLASSIC_LAND_ART_LOOKUP_WIDTH - 1)
            / CLASSIC_LAND_ART_LOOKUP_WIDTH;
    let mut lookup_bytes =
        vec![0u8; (CLASSIC_LAND_ART_LOOKUP_WIDTH * lookup_height * 16) as usize];

    let mut decoded_page_index = u32::MAX;
    // The page's decoded RGBA texels, or its BC7 blocks.
    let mut decoded_page_bytes = Vec::new();
    let mut decoded_page_width = 0u32;
    let mut decoded_page_height = 0u32;

    for (candidate_index, (art_id, slot)) in candidates.into_iter().enumerate() {
        if decoded_page_index != slot.page_index {
            let page = tex_art_cc
                .pages()
                .get(slot.page_index as usize)
                .ok_or_else(|| {
                    eyre::eyre!(
                        "missing tex_art_cc page metadata for Classic land art {}",
                        slot.page_index
                    )
                })?;
            decoded_page_bytes = if bc7_pages {
                tex_art_cc.read_page_bytes(slot.page_index)?
            } else {
                tex_art_cc.read_page_rgba(slot.page_index)?
            };
            decoded_page_index = slot.page_index;
            decoded_page_width = page.used_width;
            decoded_page_height = page.used_height;
        }

        let slot_width = u32::from(slot.width);
        let slot_height = u32::from(slot.height);
        let slot_x = u32::from(slot.x);
        let slot_y = u32::from(slot.y);
        if slot_x + slot_width > decoded_page_width
            || slot_y + slot_height > decoded_page_height
        {
            eyre::bail!(
                "Classic land art {art_id} rect {slot_width}x{slot_height} at {slot_x},{slot_y} exceeds page {} extent {}x{}",
                slot.page_index,
                decoded_page_width,
                decoded_page_height,
            );
        }

        let layer = candidate_index as u32 + 1;
        let layer_start = layer as usize * layer_byte_len;
        if bc7_pages {
            let blocks = classic_land_art_bc7_layer(
                &decoded_page_bytes,
                UVec2::new(tex_art_cc.atlas_width(), tex_art_cc.atlas_height()),
                UVec2::new(decoded_page_width, decoded_page_height),
                UVec2::new(slot_x, slot_y),
                UVec2::new(slot_width, slot_height),
                UVec2::new(atlas_width, atlas_height),
            )
            .wrap_err_with(|| format!("Classic land art {art_id} on BC7 tex_art_cc page {}", slot.page_index))?;
            atlas_bytes[layer_start..layer_start + layer_byte_len].copy_from_slice(&blocks);
        } else {
            let copy_row_bytes = slot_width as usize * 4;
            for row in 0..slot_height {
                let source_start = ((slot_y + row) * decoded_page_width + slot_x) as usize * 4;
                let source_end = source_start + copy_row_bytes;
                let target_start = layer_start + row as usize * atlas_width as usize * 4;
                let target_end = target_start + copy_row_bytes;
                if source_end > decoded_page_bytes.len() {
                    eyre::bail!(
                        "Classic land art {art_id} source pixels exceed decoded page {}",
                        slot.page_index,
                    );
                }
                atlas_bytes[target_start..target_end]
                    .copy_from_slice(&decoded_page_bytes[source_start..source_end]);
            }
        }

        let lookup_offset = art_id as usize * 16;
        for (component_index, value) in [
            layer,
            slot_width,
            slot_height,
            u32::from(slot.upscale_factor.max(1)),
        ]
        .into_iter()
        .enumerate()
        {
            let start = lookup_offset + component_index * 4;
            lookup_bytes[start..start + 4].copy_from_slice(&value.to_le_bytes());
        }
    }

    let mut atlas = Image::new(
        Extent3d {
            width: atlas_width,
            height: atlas_height,
            depth_or_array_layers: layer_count,
        },
        TextureDimension::D2,
        atlas_bytes,
        if bc7_pages { TextureFormat::Bc7RgbaUnormSrgb } else { TextureFormat::Rgba8UnormSrgb },
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    atlas.texture_descriptor.usage |= TextureUsages::TEXTURE_BINDING;
    atlas.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::D2Array),
        ..Default::default()
    });
    console_logger::one(
        LogSev::Info,
        LogAbout::RenderWorldLand,
        &format!(
            "Classic land art array: {layer_count} layers of {atlas_width}x{atlas_height} {:?}, {} bytes",
            atlas.texture_descriptor.format,
            layer_byte_len * layer_count as usize,
        ),
    );

    let mut lookup = Image::new(
        Extent3d {
            width: CLASSIC_LAND_ART_LOOKUP_WIDTH,
            height: lookup_height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        lookup_bytes,
        TextureFormat::Rgba32Uint,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    lookup.texture_descriptor.usage |= TextureUsages::TEXTURE_BINDING;

    Ok(ClassicLandArtImages {
        atlas: images.add(atlas),
        lookup: images.add(lookup),
    })
}

/// One Classic land-art slot's BC7 blocks in the top-left of a `layer`-sized array layer, copied from its page without a
/// decode. Blocks move whole, so the slot rect and the layer must lie on the 4×4 block grid (the BC7 packer places slots
/// on it, and 44 and its upscales are multiples of 4). The page payload covers the atlas or the page's used extent.
fn classic_land_art_bc7_layer(
    page_bytes: &[u8],
    atlas: UVec2,
    used: UVec2,
    origin: UVec2,
    size: UVec2,
    layer: UVec2,
) -> eyre::Result<Vec<u8>> {
    let extent = |size: UVec2| ImageExtent::new(size.x, size.y).map_err(|error| eyre::eyre!("{error}"));
    if [origin, size, layer].iter().any(|value| value.x % BC7_BLOCK_EDGE != 0 || value.y % BC7_BLOCK_EDGE != 0) {
        eyre::bail!(
            "rect {}x{} at {},{} in a {}x{} layer is off the {BC7_BLOCK_EDGE}x{BC7_BLOCK_EDGE} BC7 block grid; repack \
             tex_art_cc with the current packer",
            size.x, size.y, origin.x, origin.y, layer.x, layer.y,
        );
    }
    if size.x > layer.x || size.y > layer.y || (origin + size).x > used.x || (origin + size).y > used.y {
        eyre::bail!(
            "rect {}x{} at {},{} exceeds the page's used extent {}x{} or the {}x{} layer",
            size.x, size.y, origin.x, origin.y, used.x, used.y, layer.x, layer.y,
        );
    }
    let (atlas_extent, used_extent) = (extent(atlas)?, extent(used)?);
    let page_extent = if page_bytes.len() == expected_bc7_byte_len(atlas_extent) {
        atlas_extent
    } else if page_bytes.len() == expected_bc7_byte_len(used_extent) {
        used_extent
    } else {
        eyre::bail!(
            "BC7 page of {} bytes is neither the atlas extent {}x{} nor its used extent {}x{}",
            page_bytes.len(), atlas.x, atlas.y, used.x, used.y,
        );
    };
    let slot_extent = extent(size)?;
    let layer_extent = extent(layer)?;
    let blocks = extract_bc7_subrect(page_bytes, page_extent, origin.x, origin.y, slot_extent);
    let slot_row = slot_extent.blocks_wide() as usize * BC7_BLOCK_BYTES;
    let layer_row = layer_extent.blocks_wide() as usize * BC7_BLOCK_BYTES;
    let mut layer_bytes = vec![0u8; expected_bc7_byte_len(layer_extent)];
    for (source, target) in blocks.chunks_exact(slot_row).zip(layer_bytes.chunks_exact_mut(layer_row)) {
        target[..slot_row].copy_from_slice(source);
    }
    Ok(layer_bytes)
}

fn copy_land_page_into_full_atlas_rgba(
    atlas_width: u32,
    atlas_height: u32,
    used_width: u32,
    used_height: u32,
    used_rgba: &[u8],
) -> eyre::Result<Vec<u8>> {
    let mut atlas_rgba = vec![0u8; (atlas_width * atlas_height * 4) as usize];
    let row_bytes = used_width as usize * 4;
    for row in 0..used_height as usize {
        let src_start = row * row_bytes;
        let src_end = src_start + row_bytes;
        let dst_start = row * atlas_width as usize * 4;
        let dst_end = dst_start + row_bytes;
        atlas_rgba[dst_start..dst_end].copy_from_slice(&used_rgba[src_start..src_end]);
    }

    Ok(atlas_rgba)
}

fn decode_tex_land_cc_page_rgba(package: &TexLandCcPackage, page_index: u32) -> eyre::Result<Vec<u8>> {
    let page = package
        .pages()
        .get(page_index as usize)
        .ok_or_else(|| eyre::eyre!("missing tex_land_cc page metadata for {page_index}"))?;
    let used_rgba = package.read_page_rgba(page_index)?;
    copy_land_page_into_full_atlas_rgba(
        package.atlas_width(),
        package.atlas_height(),
        page.used_width,
        page.used_height,
        &used_rgba,
    )
}

/// One Enhanced land page's texels in the top-left of an `atlas_width`×`atlas_height` layer: the package's own atlas
/// extent, or a larger one when another EC-layout package's pages share the array.
fn decode_tex_land_ec_page_rgba(
    package: &TexLandEcPackage,
    page_index: u32,
    atlas_width: u32,
    atlas_height: u32,
) -> eyre::Result<Vec<u8>> {
    let page = package
        .pages()
        .get(page_index as usize)
        .ok_or_else(|| eyre::eyre!("missing tex_land_ec page metadata for {page_index}"))?;
    let used_rgba = package.read_page_rgba(page_index)?;
    copy_land_page_into_full_atlas_rgba(
        atlas_width,
        atlas_height,
        page.used_width,
        page.used_height,
        &used_rgba,
    )
}

/// The format the Enhanced land pages share, read once from the package: BC7 pages reach the GPU as their blocks.
fn tex_land_ec_page_format(package: &TexLandEcPackage) -> PagePixelFormat {
    package.pages().first().map_or(PagePixelFormat::Rgba8888, |page| page.pixel_format)
}

/// One Enhanced land page's BC7 blocks laid over the whole atlas extent, as its array layer takes them. The packer writes
/// the whole extent; a page of only its used extent has its block rows placed and the rest left zero, which BC7
/// decodes as transparent black like the RGBA path's padding.
fn tex_land_ec_page_bc7_layer(
    page_bytes: &[u8],
    atlas_width: u32,
    atlas_height: u32,
    used_width: u32,
    used_height: u32,
) -> eyre::Result<Vec<u8>> {
    let atlas_extent = ImageExtent::new(atlas_width, atlas_height).map_err(|error| eyre::eyre!("land atlas: {error}"))?;
    let atlas_len = expected_bc7_byte_len(atlas_extent);
    if page_bytes.len() == atlas_len {
        return Ok(page_bytes.to_vec());
    }
    let used_extent = ImageExtent::new(used_width, used_height).map_err(|error| eyre::eyre!("land page: {error}"))?;
    let used_len = expected_bc7_byte_len(used_extent);
    if page_bytes.len() != used_len || used_extent.blocks_wide() > atlas_extent.blocks_wide()
        || used_extent.blocks_high() > atlas_extent.blocks_high()
    {
        eyre::bail!(
            "BC7 land page of {} bytes is neither the atlas extent {atlas_width}x{atlas_height} ({atlas_len} bytes) nor \
             its used extent {used_width}x{used_height} ({used_len} bytes)",
            page_bytes.len()
        );
    }
    let used_row = used_extent.blocks_wide() as usize * BC7_BLOCK_BYTES;
    let atlas_row = atlas_extent.blocks_wide() as usize * BC7_BLOCK_BYTES;
    let mut layer = vec![0u8; atlas_len];
    for (source, target) in page_bytes.chunks_exact(used_row).zip(layer.chunks_exact_mut(atlas_row)) {
        target[..used_row].copy_from_slice(source);
    }
    Ok(layer)
}

fn read_tex_land_ec_page_bc7_layer(package: &TexLandEcPackage, page_index: u32) -> eyre::Result<Vec<u8>> {
    let page = package
        .pages()
        .get(page_index as usize)
        .ok_or_else(|| eyre::eyre!("missing tex_land_ec page metadata for {page_index}"))?;
    tex_land_ec_page_bc7_layer(
        &package.read_page_bytes(page_index)?,
        package.atlas_width(),
        package.atlas_height(),
        page.used_width,
        page.used_height,
    )
}

fn packed_page_and_stretch(page_index: u32, texture_repetition: f32) -> u32 {
    let stretch_q8 = if texture_repetition.is_finite() && texture_repetition > 0.0 {
        (texture_repetition * 256.0).round().clamp(0.0, u16::MAX as f32) as u32
    } else {
        0
    };
    (page_index & LAND_PAGE_LOOKUP_PAGE_INDEX_MASK) | (stretch_q8 << 16)
}

/// Whether lookup values written by `land_lookup_values_from_ec_slot` address a slot of some width and height, as the
/// land shader's `ec_liquid_slot` tells a present one.
fn lookup_slot_has_extent(values: [u32; 4]) -> bool {
    let [.., extent] = values;
    extent & u32::from(u16::MAX) != 0 && extent >> u16::BITS != 0
}

/// `atlas_layer` maps the package's page index to its land page atlas layer.
fn land_lookup_values_from_ec_slot(
    package: &TexLandEcPackage,
    slot_id: u32,
    texture_repetition: f32,
    atlas_layer: &impl Fn(u32) -> u32,
) -> [u32; 4] {
    package
        .slots()
        .get(slot_id as usize)
        .filter(|slot| slot.is_present())
        .map(|slot| {
            [
                packed_page_and_stretch(atlas_layer(slot.page_index), texture_repetition),
                slot.x as u32,
                slot.y as u32,
                (slot.width as u32) | ((slot.height as u32) << 16),
            ]
        })
        .unwrap_or([0, 0, 0, 0])
}

/// The mean colours of the sides of the `width`×`height` texmap at `x`,`y` of an RGBA8 atlas layer `layer_width` texels
/// wide, each the mean of a strip 1/`CC_TEXMAP_EDGE_STRIP_DIVISOR` of the texmap deep and packed as RGBA8 (R in the
/// low byte, alpha 0, the first's left for `CC_TEXMAP_BLENDS`), in the order low u, high u, low v, high v (`CC_EDGE_*`
/// in land/cc_transitions.wesl). Classic texmaps tile per cell, u along world x and v along world y, so two cells meet
/// along these strips: where their colours agree the art already joins (a material's variants, the hand-drawn
/// transition texmaps), and the Classic transitions leave the edge alone.
fn cc_texmap_edge_colors(layer: &[u8], layer_width: usize, x: usize, y: usize, width: usize, height: usize) -> [u32; 4] {
    const RGBA: usize = 4;
    let strip_x = (width / CC_TEXMAP_EDGE_STRIP_DIVISOR).max(1);
    let strip_y = (height / CC_TEXMAP_EDGE_STRIP_DIVISOR).max(1);
    let mean = |columns: std::ops::Range<usize>, rows: std::ops::Range<usize>| {
        let mut sum = [0u64; 3];
        let mut count = 0u64;
        for row in rows {
            for column in columns.clone() {
                let texel = ((y + row) * layer_width + x + column) * RGBA;
                for (channel, total) in sum.iter_mut().enumerate() {
                    *total += u64::from(layer[texel + channel]);
                }
                count += 1;
            }
        }
        sum.iter().enumerate().fold(0u32, |packed, (channel, total)| {
            let value = (total + count / 2) / count.max(1);
            packed | ((value as u32) << (8 * channel))
        })
    };
    [
        mean(0..strip_x, 0..height),
        mean(width - strip_x..width, 0..height),
        mean(0..width, 0..strip_y),
        mean(0..width, height - strip_y..height),
    ]
}

fn write_land_lookup_entry(
    bytes: &mut [u8],
    tile_id: u32,
    role: u32,
    values: [u32; 4],
) {
    let lookup_index = role * LAND_PAGE_LOOKUP_TILE_CAPACITY + tile_id;
    let texel_offset = (lookup_index as usize) * 16;
    for (index, value) in values.into_iter().enumerate() {
        let start = texel_offset + index * 4;
        bytes[start..start + 4].copy_from_slice(&value.to_le_bytes());
    }
}

fn read_land_lookup_entry(bytes: &[u8], tile_id: u32, role: u32) -> [u32; 4] {
    let texel_offset = (role * LAND_PAGE_LOOKUP_TILE_CAPACITY + tile_id) as usize * 16;
    std::array::from_fn(|index| {
        let start = texel_offset + index * 4;
        u32::from_le_bytes(bytes[start..start + 4].try_into().expect("a lookup value"))
    })
}

/// The bump means (`LAND_PAGE_LOOKUP_ROLE_BUMP_MEAN`) of the first `rows` EC rows with a bump, each with the page of its
/// bump: read from the page's texels as it is decoded (page_atlas.rs), once a bump for the rows that share it.
fn liquid_bump_mean_values(lookup_bytes: &[u8], rows: u32) -> impl Iterator<Item = (u32, page_atlas::PageTexelValue)> + '_ {
    (0..rows).filter_map(|row| {
        let normal = read_land_lookup_entry(lookup_bytes, row, LAND_PAGE_LOOKUP_ROLE_NORMAL);
        let [page_and_stretch, x, y, extent] = normal;
        lookup_slot_has_extent(normal).then(|| (page_and_stretch & LAND_PAGE_LOOKUP_PAGE_INDEX_MASK, page_atlas::PageTexelValue {
            entry: LAND_PAGE_LOOKUP_ROLE_BUMP_MEAN * LAND_PAGE_LOOKUP_TILE_CAPACITY + row,
            rect: [x, y, extent & u32::from(u16::MAX), extent >> u16::BITS],
            kind: page_atlas::PageTexelValueKind::BumpMean,
        }))
    })
}

/// Writes the lookup rows of land id `row` from the land id `tile_id` of an EC-layout package: its own, or the one a
/// route names. `secondary` marks the package appended after the atlas package: its material ids are offset so its
/// materials stay distinct from the atlas package's in the coverage transitions. `atlas_layer` maps the package's
/// page index to its atlas layer.
fn write_enhanced_land_lookup(
    lookup_bytes: &mut [u8],
    package: &TexLandEcPackage,
    row: u32,
    tile_id: u32,
    secondary: bool,
    atlas_layer: &impl Fn(u32) -> u32,
) {
    if let Some(params) = coverage::EcTerrainParams::for_tile(package, tile_id) {
        let params = if secondary { params.from_secondary_package() } else { params };
        write_land_lookup_entry(lookup_bytes, row, LAND_PAGE_LOOKUP_ROLE_COVERAGE_PARAMS, params.0);
    }
    if let Some(source) = package.resolve_material_decision(tile_id).material_id
        .and_then(|id| package.source_material(id))
        .and_then(|entry| entry.texture.as_ref())
        .filter(|texture| texture.layer_class() == TerrainLayerClass::Water) {
        // Original Technique[0] selects coordinates; Tweaks[0..2]
        // scroll item 0 (du/dv) in UV units per second
        // (UOWaterTerrainLayer::Draw, see ec_liquid.wesl).
        write_land_lookup_entry(lookup_bytes, row, LAND_PAGE_LOOKUP_ROLE_LIQUID_PARAMS, [
            source.techniques().first().copied().unwrap_or(0) as u32,
            source.tweaks().first().copied().unwrap_or(0.0).to_bits(),
            source.tweaks().get(1).copied().unwrap_or(0.0).to_bits(),
            LIQUID_PARAMS_FROM_SOURCE,
        ]);
    }
    let [layer0, layer1, layer2, layer3, animated] = package.resolve_material_render_layers(tile_id);
    let has_base_layer = layer0
        .as_ref()
        .and_then(|layer| layer.runtime_slot_id)
        .is_some();

    if has_base_layer {
        // The bump class binds item 3 as the normal role and item 4, its environment map, as the animated role
        // (`resolve_material_render_layers`); with both slots present its base slot carries the flag.
        let bump_class = package.resolve_material_decision(tile_id).material_id
            .and_then(|id| package.source_material(id))
            .and_then(|entry| entry.texture.as_ref())
            .is_some_and(|texture| texture.layer_class() == TerrainLayerClass::Bump);
        let mut base_values = None;
        let mut bump_environment_roles = 0;
        for (role, layer) in [
            (LAND_PAGE_LOOKUP_ROLE_BASE, layer0),
            (LAND_PAGE_LOOKUP_ROLE_DETAIL, layer1),
            (LAND_PAGE_LOOKUP_ROLE_MASK, layer2),
            (LAND_PAGE_LOOKUP_ROLE_NORMAL, layer3),
            (LAND_PAGE_LOOKUP_ROLE_ANIMATED, animated),
        ] {
            if let Some(layer) = layer {
                if let Some(slot_id) = layer.runtime_slot_id {
                    let values = land_lookup_values_from_ec_slot(
                        package,
                        slot_id,
                        layer.texture_repetition,
                        atlas_layer,
                    );
                    write_land_lookup_entry(lookup_bytes, row, role, values);
                    let present = lookup_slot_has_extent(values);
                    match role {
                        LAND_PAGE_LOOKUP_ROLE_BASE if present => base_values = Some(values),
                        LAND_PAGE_LOOKUP_ROLE_NORMAL | LAND_PAGE_LOOKUP_ROLE_ANIMATED if present => bump_environment_roles += 1,
                        _ => {}
                    }
                }
            }
        }
        if let Some([x, y, z, w]) = base_values.filter(|_| bump_class && bump_environment_roles == 2) {
            write_land_lookup_entry(lookup_bytes, row, LAND_PAGE_LOOKUP_ROLE_BASE,
                [x | LAND_PAGE_LOOKUP_FLAG_BUMP_ENVIRONMENT, y, z, w]);
        }
    } else if let Some(slot_id) = package.resolve_effective_runtime_slot_id(tile_id) {
        // A tile without a base layer draws its runtime slot alone. In the shipped data these are the
        // tiles with a slot of their own and no material (103, 109-112, 128, 16380-16383), which no
        // facet places; with no material layer the stretch stays 0 and the shader sizes the slot by its
        // extent (`ec_tile_stretch`).
        let texture_repetition = package
            .resolve_material_decision(tile_id)
            .primary_layer_index
            .and_then(|layer_index| {
                package
                    .resolve_material_layer_slot(tile_id, layer_index)
                    .map(|layer| layer.texture_repetition)
            })
            .unwrap_or(0.0);
        let values =
            land_lookup_values_from_ec_slot(package, slot_id, texture_repetition, atlas_layer);
        write_land_lookup_entry(
            lookup_bytes,
            row,
            LAND_PAGE_LOOKUP_ROLE_BASE,
            values,
        );
    }
}

/// The pages of an EC-layout package's slots that `tile_id`'s lookup rows address.
fn enhanced_land_tile_pages(package: &TexLandEcPackage, tile_id: u32) -> impl Iterator<Item = u32> + '_ {
    let layers = package.resolve_material_render_layers(tile_id);
    layers.into_iter().flatten().filter_map(|layer| layer.runtime_slot_id)
        .chain(package.resolve_effective_runtime_slot_id(tile_id))
        .filter_map(|slot_id| package.slots().get(slot_id as usize).filter(|slot| slot.is_present()))
        .map(|slot| slot.page_index)
}

/// The land page atlas of `source` (page_atlas.rs): the atlas package's pages, then the other EC-layout package's
/// appended ones, each read when first drawn, and the lookup that addresses them; without a source, an atlas of no
/// page.
fn create_land_page_atlas(images: &mut Assets<Image>, source: Option<LandShaderAtlasSource<'_>>) -> page_atlas::LandPageAtlas {
    use bevy::render::render_resource::TextureFormat;
    use page_atlas::{LandPageSource, PageTexelValue, PageTexelValueKind};

    let mut lookup_bytes = vec![0u8; page_atlas::LOOKUP_BYTES];
    let Some(source) = source else {
        return page_atlas::LandPageAtlas::new(images, UVec2::ONE, PagePixelFormat::Rgba8888,
            TextureFormat::Rgba8UnormSrgb, Vec::new(), lookup_bytes);
    };

    let (primary_page_count, mut atlas_width, mut atlas_height) = match &source {
        LandShaderAtlasSource::Cc(package, _) => (
            package.pages().len().max(1) as u32,
            package.atlas_width().max(1),
            package.atlas_height().max(1),
        ),
        LandShaderAtlasSource::Ec { primary: package, .. } => (
            package.pages().len().max(1) as u32,
            package.atlas_width().max(1),
            package.atlas_height().max(1),
        ),
    };
    let secondary = match &source {
        LandShaderAtlasSource::Ec { secondary: Some(secondary), .. } => Some(secondary),
        _ => None,
    };
    // The other EC-layout package's pages follow the atlas package's in the same array, padded to the larger extent.
    if let Some(secondary) = secondary {
        atlas_width = atlas_width.max(secondary.package.atlas_width());
        atlas_height = atlas_height.max(secondary.package.atlas_height());
    }

    // Enhanced BC7 pages are uploaded as their blocks (linear, like the Enhanced RGBA pages); the rest as RGBA8888.
    // Pages of two EC-layout packages keep their blocks only when both are BC7 at one extent; otherwise every page
    // is decoded.
    let bc7_pages = match &source {
        LandShaderAtlasSource::Ec { primary, secondary, .. } => tex_land_ec_page_format(primary) == PagePixelFormat::Bc7
            && secondary.as_ref().is_none_or(|secondary| {
                tex_land_ec_page_format(secondary.package) == PagePixelFormat::Bc7
                    && secondary.package.atlas_width() == primary.atlas_width()
                    && secondary.package.atlas_height() == primary.atlas_height()
            }),
        LandShaderAtlasSource::Cc(..) => false,
    };
    let enhanced_page = |package: &std::sync::Arc<TexLandEcPackage>, page| if bc7_pages {
        LandPageSource::EnhancedBc7(std::sync::Arc::clone(package), page)
    } else {
        LandPageSource::EnhancedRgba(std::sync::Arc::clone(package), page)
    };
    let mut pages: Vec<(LandPageSource, Vec<PageTexelValue>)> = (0..primary_page_count).map(|page| (match &source {
        LandShaderAtlasSource::Cc(package, _) => LandPageSource::Classic(std::sync::Arc::clone(package), page),
        LandShaderAtlasSource::Ec { primary, .. } => enhanced_page(primary, page),
    }, Vec::new())).collect();
    if let Some(secondary) = secondary {
        pages.extend(secondary.appended.iter().map(|&page| (enhanced_page(secondary.package, page), Vec::new())));
    }

    // The rows written: the Classic texmap ids, or the EC-layout land ids and the area rows resolved.
    let written_rows = match &source {
        LandShaderAtlasSource::Cc(..) => routing::LAND_ROUTE_TILE_COUNT as u32,
        LandShaderAtlasSource::Ec { primary_ids, .. } => primary_ids.len() as u32,
    }.min(LAND_PAGE_LOOKUP_TILE_CAPACITY);

    for tile_id in 0..written_rows {
        match &source {
            LandShaderAtlasSource::Cc(package, _) => {
                if let Some(slot) = package.present_slot(tile_id) {
                    write_land_lookup_entry(
                        &mut lookup_bytes,
                        tile_id,
                        LAND_PAGE_LOOKUP_ROLE_BASE,
                        [
                            slot.page_index,
                            slot.x as u32,
                            slot.y as u32,
                            (slot.width as u32) | ((slot.height as u32) << 16),
                        ],
                    );
                }
            }
            LandShaderAtlasSource::Ec { primary, primary_ids, secondary } => {
                match secondary.as_ref().and_then(|secondary| Some((secondary, secondary.draws(tile_id)?))) {
                    Some((secondary, source_id)) => write_enhanced_land_lookup(
                        &mut lookup_bytes, secondary.package, tile_id, source_id, true,
                        &|page| secondary.atlas_page(page)),
                    None => write_enhanced_land_lookup(&mut lookup_bytes, primary, tile_id,
                        primary_ids.get(tile_id as usize).copied().unwrap_or(tile_id), false, &|page| page),
                }
            }
        };
    }
    // The values read from the pages' texels: the Classic texmaps' edge colours, the calm water's bump means.
    let page_values: Vec<(u32, PageTexelValue)> = match &source {
        LandShaderAtlasSource::Cc(package, classic) => (0..routing::LAND_ROUTE_TILE_COUNT as u32).filter_map(|id| {
            let slot = package.present_slot(id)?;
            Some((slot.page_index, PageTexelValue {
                entry: LAND_PAGE_LOOKUP_ROLE_CC_EDGE_COLORS * LAND_PAGE_LOOKUP_TILE_CAPACITY + id,
                rect: [slot.x as u32, slot.y as u32, slot.width as u32, slot.height as u32],
                kind: PageTexelValueKind::ClassicEdgeColors { blends: !classic.texmap_is_built(id) },
            }))
        }).collect(),
        LandShaderAtlasSource::Ec { .. } => liquid_bump_mean_values(&lookup_bytes, written_rows).collect(),
    };
    for (page, value) in page_values {
        if let Some((_, values)) = pages.get_mut(page as usize) {
            values.push(value);
        }
    }

    let (pixel_format, texture_format) = match &source {
        LandShaderAtlasSource::Ec { .. } if bc7_pages => (PagePixelFormat::Bc7, TextureFormat::Bc7RgbaUnorm),
        LandShaderAtlasSource::Ec { .. } => (PagePixelFormat::Rgba8888, TextureFormat::Rgba8Unorm),
        LandShaderAtlasSource::Cc(..) => (PagePixelFormat::Rgba8888, TextureFormat::Rgba8UnormSrgb),
    };
    let atlas = page_atlas::LandPageAtlas::new(images, UVec2::new(atlas_width, atlas_height), pixel_format,
        texture_format, pages, lookup_bytes);
    if let Some(secondary) = secondary {
        console_logger::one(LogSev::Info, LogAbout::RenderWorldLand, &format!(
            "The land page atlas holds {} page(s) of {} for the {} land row(s) drawn from it: {} shared with the atlas \
             package, {} appended ({:.1} MiB once loaded).",
            secondary.pages.len(), secondary.source.land_label(), secondary.ids.iter().flatten().count(),
            secondary.pages.len() - secondary.appended.len(), secondary.appended.len(),
            (secondary.appended.len() * atlas.layer_bytes()) as f64 / BYTES_PER_MIB));
    }
    console_logger::one(LogSev::Info, LogAbout::RenderWorldLand, &format!(
        "The land page atlas has {} page(s) of {:.1} MiB, loaded as the land drawn needs them; {} stay for the \
         liquids.", atlas.page_count(), atlas.layer_bytes() as f64 / BYTES_PER_MIB, atlas.pinned_page_count()));
    atlas
}

fn land_shader_source_from_cache<'a>(
    cache: &'a cache::LandTextureCache,
) -> Option<LandShaderAtlasSource<'a>> {
    // The atlas holds the first loaded source of the preferred source's chain (routing.rs).
    match cache.routes().atlas() {
        crate::settings::LandTextureSource::Cc => {
            cache.tex_land_cc.as_ref().map(|package| LandShaderAtlasSource::Cc(package, cache.classic_land()))
        }
        crate::settings::LandTextureSource::Ec | crate::settings::LandTextureSource::Kr => {
            let primary = cache.atlas_enhanced_land()?;
            // A row drawn from the atlas package is written from the land id its route names.
            let atlas = routing::LandTileRoute::Enhanced(cache.routes().atlas());
            let primary_ids = (0..cache.routes().row_count() as u32).map(|row| {
                let target = cache.routes().target(row);
                if target.route == atlas { target.id } else { routing::land_id_of_row(row) }
            }).collect();
            // The other package's pages load only for the ids drawn from it.
            let secondary = cache.secondary_enhanced_land().map(|(source, package)| {
                SecondaryEnhancedLand::new(source, package, primary, primary.pages().len().max(1) as u32,
                    cache.ids_drawn_from(routing::LandTileRoute::Enhanced(source)))
            });
            Some(LandShaderAtlasSource::Ec { primary, primary_ids, secondary })
        }
    }
}

impl Plugin for LandTextureCachePlugin {
    /// Allocate GPU texture array for terrain tiles and TileCache.
    fn build(&self, app: &mut App) {
        log_plugin_build(self);
        // The route file, in front of each land id's source chain and of the static graphics (route_file.rs).
        app.insert_resource(route_file::RouteFileRes::load());
        // The terrain materials the land texture variation breaks up, bound in the land material.
        app.insert_resource(crate::content::land_texture_variation::LandTextureVariationMaterials::load());
        app.add_plugins(bevy::render::extract_resource::ExtractResourcePlugin::<
            cache::TextureArrayImageHandles,
        >::default())
            .add_systems(
                Startup,
                (
                    route_file::sys_select_route_profile,
                    route_file::sys_apply_item_routes,
                    sys_setup_terrain_cache
                        .run_if(resource_exists::<crate::content::TexMap2DRes>),
                )
                    .chain()
                    .in_set(StartupSystems::SetupSceneStage1)
                    .after(StartupSystems::LoadStartupUOFiles),
            );
        // The routes change before the land and statics of the frame are built.
        app.add_systems(Update, (
            route_file::sys_watch_route_file,
            route_file::sys_select_route_profile,
            route_file::sys_apply_item_routes,
        ).chain().before(sys_apply_land_texture_source_changes)
            .before(SceneRenderLandSystems::RenderLandChunks));
        app.add_systems(Update, route_file::sys_show_route_file_notices
            .run_if(in_state(crate::app::app_states::AppState::InGame))
            .run_if(|routes: Res<route_file::RouteFileRes>| routes.has_pending_notices()));

        // Clear pending uploads at the start of each frame (First schedule), which runs BEFORE Update.
        // This is correct: Extract runs AFTER Last (end of previous frame), so by the time we reach
        // First of the next frame, the previous frame's uploads have already been consumed by Extract.
        // Clearing here ensures Update fills a fresh list for the current frame.
        app.add_systems(First, cache::sys_clear_texture_array_uploads);
        app.add_systems(Update, cache::sys_drain_texture_upload_tasks);
        app.add_systems(Update, sys_apply_land_texture_source_changes);
        app.add_systems(Update, (
            sys_stage_land_pages,
            sys_advance_land_page_switch
                .run_if(|cache: Res<cache::LandTextureCache>| cache.incoming_land_pages.is_some()),
        ).chain()
            .after(sys_apply_land_texture_source_changes)
            .before(SceneRenderLandSystems::RenderLandChunks)
            .run_if(resource_exists::<cache::LandTextureCache>));
        app.add_systems(Update, sys_show_land_source_notice
            .after(sys_apply_land_texture_source_changes)
            .run_if(in_state(crate::app::app_states::AppState::InGame))
            .run_if(|cache: Option<Res<cache::LandTextureCache>>| cache.is_some_and(|cache| !cache.pending_land_notices.is_empty())));
        app.add_systems(Update, coverage::sys_prepare_stack_cache
            .after(SceneRenderLandSystems::RenderLandChunks)
            .run_if(in_state(crate::app::app_states::AppState::InGame)));

        let Some(render_app) = app.get_sub_app_mut(bevy::render::RenderApp) else {
            return;
        };
        render_app.init_resource::<cache::RenderTextureArrayUploads>();
        // The land page atlases' layer copies, page uploads and lookup rows (page_atlas.rs).
        render_app.init_resource::<page_atlas::RenderLandPageWork>();
        render_app.init_resource::<page_atlas::RenderLandBlurLevels>();
        render_app.add_systems(bevy::render::ExtractSchedule, page_atlas::sys_extract_land_page_work);
        render_app.add_systems(bevy::render::Render,
            page_atlas::sys_render_land_page_work.in_set(bevy::render::RenderSystems::Queue));
        render_app.add_systems(
            bevy::render::ExtractSchedule,
            cache::sys_extract_texture_array_uploads,
        );
        // The EC terrain stack cache's bakes: run before the frame's passes, after its uploads and asset preparation,
        // and their counts of pages read back once its commands are submitted.
        render_app.init_resource::<coverage::RenderStackBakes>();
        render_app.add_systems(bevy::render::RenderStartup, coverage::init_stack_bake_pipeline);
        render_app.add_systems(bevy::render::ExtractSchedule, coverage::sys_extract_stack_cache_bakes);
        render_app.add_systems(bevy::render::renderer::RenderGraph,
            coverage::sys_dispatch_stack_cache_bakes.in_set(bevy::render::renderer::RenderGraphSystems::Begin));
        render_app.add_systems(bevy::render::Render,
            coverage::sys_map_stack_cache_readbacks.in_set(bevy::render::RenderSystems::Cleanup));

        render_app.add_systems(
            bevy::render::Render,
            cache::sys_render_upload_texture_array.in_set(bevy::render::RenderSystems::Queue),
        );

        app.add_systems(
            Update,
            (sys_pin_active_textures, sys_evict_idle_land_cache)
                .chain()
                .run_if(on_timer(crate::world::IDLE_WORLD_DATA_CHECK_INTERVAL)),
        );
        app.add_systems(Update, sys_apply_texture_array_expansion);
        app.add_systems(Update, sys_apply_tile_atlas_expansion);
    }
}

/// The ring of map blocks around a land chunk that its edge cells read: `draw_mesh` loads it and writes it to the tile
/// atlas with the chunk.
const CHUNK_BORDER_BLOCKS: i32 = 1;

/// The map blocks, in block units, that the land chunk at (`gx`, `gy`) in chunk units, `scale` chunks a side, reads: its
/// own `CHUNK_STORAGE_BLOCKS_DIM` blocks per chunk and the `CHUNK_BORDER_BLOCKS` ring around them. May reach past the
/// map's edges.
pub(crate) fn chunk_read_blocks(gx: u32, gy: u32, scale: u32)
    -> (std::ops::RangeInclusive<i32>, std::ops::RangeInclusive<i32>) {
    let blocks_per_chunk = CHUNK_STORAGE_BLOCKS_DIM as i32;
    let span = scale as i32 * blocks_per_chunk;
    let range = |origin: u32| {
        let first = origin as i32 * blocks_per_chunk;
        first - CHUNK_BORDER_BLOCKS..=first + span - 1 + CHUNK_BORDER_BLOCKS
    };
    (range(gx), range(gy))
}

/// The lookup rows the cells of the map blocks the land chunks `chunks` read draw (`LandRowMap`), as a bitset by row.
/// Each block's rows are kept with it (`MapPlane::block_land_rows`), found where it was decoded (`chunk_loader`), and
/// read from its cells here under `land_rows`, the row map of the plane's map, only when it came without them or they
/// were found under a generation of the row maps (`LandTextureCache::land_rows_generation`) other than `generation`.
/// A block several chunks read (the rings of neighbours, the two scales of a zoom's change) is read once.
/// Reading a block touches it at `now`: a block in view is never idle.
fn view_lookup_rows<'a>(
    plane: &mut crate::world::maps::MapPlane,
    land_rows: &routing::LandRowMap,
    generation: u64,
    chunks: impl Iterator<Item = &'a crate::render::terrain::LCMesh>,
    now: Instant,
) -> Vec<u64> {
    let mut rows = vec![0u64; routing::LAND_ROUTE_ROW_COUNT.div_ceil(u64::BITS as usize)];
    let (width, height) = (plane.size_blocks.width, plane.size_blocks.height);
    // A bit per block of the plane, column by column: set once the block is read.
    let mut read = vec![0u64; (width as usize * height as usize).div_ceil(u64::BITS as usize)];
    for mesh in chunks {
        let (blocks_x, blocks_y) = chunk_read_blocks(mesh.gx, mesh.gy, mesh.scale);
        for bx in blocks_x {
            for bz in blocks_y.clone() {
                if bx < 0 || bx >= width as i32 || bz < 0 || bz >= height as i32 {
                    continue;
                }
                let pos = MapBlockRelPos {
                    x: bx as u32,
                    y: bz as u32,
                };
                let index = (pos.x * height + pos.y) as usize;
                let (read_word, read_bit) = (index / u64::BITS as usize, 1u64 << (index % u64::BITS as usize));
                if read[read_word] & read_bit != 0 {
                    continue;
                }
                read[read_word] |= read_bit;
                let Some(block_rows) = plane.block_land_rows(pos, generation, now,
                    |block| block_lookup_rows(block, pos, land_rows)) else {
                    continue;
                };
                for &row in block_rows {
                    let row = usize::from(row);
                    if let Some(word) = rows.get_mut(row / u64::BITS as usize) {
                        *word |= 1u64 << (row % u64::BITS as usize);
                    }
                }
            }
        }
    }
    rows
}

/// The distinct lookup rows the cells of the map block `block` at `pos` draw (`LandRowMap`): on the loader's lane as
/// the block is decoded (`chunk_loader`), and in the idle check for a block without them (`view_lookup_rows`).
pub(crate) fn block_lookup_rows(block: &MapBlock, pos: MapBlockRelPos, land_rows: &routing::LandRowMap) -> Box<[u16]> {
    // A block's cells draw a few rows: each is looked for among those found before it.
    let mut found = [0u16; MapBlock::CELLS_PER_BLOCK as usize];
    let mut count = 0;
    for (index, cell) in block.cells.iter().enumerate() {
        let (x, y) = crate::render::terrain::draw_mesh::cell_tile(pos.x, pos.y, index);
        let row = land_rows.row(cell.id, x, y);
        if !found[..count].contains(&row) {
            found[count] = row;
            count += 1;
        }
    }
    Box::from(&found[..count])
}

/// The rows set in a bitset by row.
fn bitset_rows(rows: &[u64]) -> impl Iterator<Item = u32> + '_ {
    rows.iter().enumerate().flat_map(|(word_index, &word)| {
        let mut bits = word;
        std::iter::from_fn(move || (bits != 0).then(|| {
            let bit = bits.trailing_zeros();
            bits &= bits - 1;
            word_index as u32 * u64::BITS + bit
        }))
    })
}

/// Pins the land textures of the visible chunks' map blocks, which it touches as well: a block in view is never idle,
/// so `sys_evict_idle_land_cache` keeps it, nor is a land page atlas page the blocks draw.
fn sys_pin_active_textures(
    mut cache_r: ResMut<cache::LandTextureCache>,
    mut map_planes_r: ResMut<crate::content::MapPlanesRes>,
    scene_state_r: Res<crate::render::scene::SceneStateData>,
    chunk_q: Query<&crate::render::terrain::LCMesh>,
    time: Res<Time<Real>>,
) {
    cache_r.clear_pinned_textures();

    let plane = map_planes_r
        .0
        .get_mut(scene_state_r.map_id as usize)
        .and_then(|opt| opt.as_mut())
        .expect("Uncached Map in sys_pin_active_textures");

    let now = time.last_update().unwrap_or_else(Instant::now);
    let rows = view_lookup_rows(plane, &cache_r.land_rows(scene_state_r.map_id), cache_r.land_rows_generation(),
        chunk_q.iter(), now);
    // Textures are pinned by land id.
    for row in bitset_rows(&rows) {
        let land_id = routing::land_id_of_row(row) as usize;
        if let Some(word) = cache_r.pinned_visible_bits.get_mut(land_id >> 6) {
            *word |= 1u64 << (land_id & 63);
        }
    }
    let page_rows: Vec<u32> = bitset_rows(&rows).filter_map(|row| cache_r.land_page_row(row)).collect();
    if let Some(atlas) = cache_r.land_pages.as_mut() {
        atlas.touch_rows(page_rows, now);
    }

    cache_r.visible_hint_count = cache_r
        .pinned_visible_bits
        .iter()
        .map(|w| w.count_ones() as usize)
        .sum();
}

fn sys_evict_idle_land_cache(
    mut cache_r: ResMut<cache::LandTextureCache>,
    mut map_planes_r: ResMut<crate::content::MapPlanesRes>,
    mut tile_atlas: ResMut<crate::render::assets::tile_atlas::TileAtlas>,
    time: Res<Time<Real>>,
) {
    let now = time.last_update().unwrap_or_else(Instant::now);
    // 1. Evict idle GPU layers from the Texture Array cache (VRAM/LRU management)
    let evicted_gpu_layers = cache_r.evict_idle_textures(now);
    if evicted_gpu_layers > 0 {
        console_logger::one(
            LogSev::Info,
            LogAbout::Performance,
            &format!(
                "Evicted {} idle textures from GPU cache.",
                evicted_gpu_layers
            ),
        );
    }

    // 2. Give back the land page atlas layers of the pages no land in view drew for `IDLE_WORLD_DATA_TIMEOUT` (VRAM):
    // the atlas does not shrink, a page mapping again takes a free layer.
    if let Some(atlas) = cache_r.land_pages.as_mut() {
        let evicted_pages = atlas.evict_idle(now, crate::world::IDLE_WORLD_DATA_TIMEOUT);
        if evicted_pages > 0 {
            console_logger::one(LogSev::Info, LogAbout::Performance, &format!(
                "Gave back {evicted_pages} idle land atlas page(s): {} of {} resident in {} layer(s).",
                atlas.resident_page_count(), atlas.page_count(), atlas.layer_count()));
        }
    }

    // 3. Evict idle map blocks from every map plane (CPU RAM): a map left by a teleport keeps no block in view, so its
    // blocks all idle out. A block stays loaded unread for `IDLE_WORLD_DATA_TIMEOUT`: `sys_pin_active_textures` reads
    // the blocks in view every time it runs.
    for plane in map_planes_r.0.iter_mut().flatten() {
        let evicted_blocks = plane.evict_idle_blocks(crate::world::IDLE_WORLD_DATA_TIMEOUT);
        if evicted_blocks > 0 {
            crate::app::allocator::note_world_data_freed();
            console_logger::one(
                LogSev::Info,
                LogAbout::Performance,
                &format!(
                    "Evicted {} idle blocks from MapPlane {}.",
                    evicted_blocks, plane.index
                ),
            );
        }
    }

    // 4. Check whether the texture arrays can be shrunk (usage low for >2 min).
    let (shrink_small, shrink_big) = cache_r.check_shrink_opportunity(now);
    if let Some(target) = shrink_small {
        cache_r.small.requested_resize_to = Some(target);
        console_logger::one(
            LogSev::Info,
            LogAbout::Performance,
            &format!(
                "Requesting texture array shrink (Small): {} → {} layers.",
                cache_r.small.active_layers, target
            ),
        );
    }
    if let Some(target) = shrink_big {
        cache_r.big.requested_resize_to = Some(target);
        console_logger::one(
            LogSev::Info,
            LogAbout::Performance,
            &format!(
                "Requesting texture array shrink (Big): {} → {} layers.",
                cache_r.big.active_layers, target
            ),
        );
    }

    // 5. Check whether the tile metadata atlas can be shrunk.
    {
        let timeout = Duration::from_secs(texture_array::RESOURCE_SHRINK_TIMEOUT_SECS);
        let mapped = tile_atlas.mapped_page_count();
        let capacity = tile_atlas.params.max_layers;
        let usage_ratio = mapped as f32 / capacity.max(1) as f32;
        let elapsed = now.duration_since(tile_atlas.last_high_usage_instant);

        if usage_ratio < texture_array::RESOURCE_SHRINK_THRESHOLD
            && elapsed >= timeout
            && capacity > texture_array::TILE_ATLAS_INITIAL_LAYERS
            && tile_atlas.requested_expansion.is_none()
        {
            let target = ((mapped as f32 * 1.5).ceil() as u32)
                .next_power_of_two()
                .max(texture_array::TILE_ATLAS_INITIAL_LAYERS)
                .min(capacity);
            if target < capacity {
                tile_atlas.requested_expansion = Some(target);
                console_logger::one(
                    LogSev::Info,
                    LogAbout::Performance,
                    &format!("Requesting tile atlas shrink: {capacity} → {target} layers.",),
                );
            }
        }
    }
}

fn sys_apply_land_texture_source_changes(
    settings: Res<crate::settings::Settings>,
    route_file: Res<route_file::RouteFileRes>,
    texmap_2d_r: Res<crate::content::TexMap2DRes>,
    mut cache_r: ResMut<cache::LandTextureCache>,
    mut images: ResMut<Assets<Image>>,
    time: Res<Time<Real>>,
) {
    let desired_source = settings.graphics.land_texture_source;
    let routes_changed = cache_r.land_routes_revision != route_file.revision();
    if cache_r.preferred_source() == desired_source && !routes_changed {
        return;
    }

    let source_changed = cache_r.set_preferred_source(desired_source);
    // A profile that routes only items leaves the land as it is.
    let land_routes_changed = routes_changed && cache_r.set_land_routes(route_file.land_routes(), route_file.revision());
    if !source_changed && !land_routes_changed {
        return;
    }
    // The new source's chain, and the route file's routes in front of it, decide each id's source again: a missing
    // package, id or route target falls back explicitly, logged and, for a missing package or a route not drawn as
    // written, shown in the window.
    resolve_land_routes(&mut cache_r);

    // Terrain source flips only change how the shader resolves land ids into
    // EC atlas slots. The fixed texture arrays still back classic texmaps and
    // remain the path of the ids an EC-layout source routes to Classic texmaps, so clearing or reuploading
    // them here creates visible patchwork while those textures stream back in.
    let _ = (&texmap_2d_r, &time);

    // The new atlas loads the pages the land in view draws before it replaces the bound one
    // (`sys_advance_land_page_switch`): until then the land keeps the old atlas, and its chunks as they are.
    let incoming = create_land_page_atlas(&mut images, land_shader_source_from_cache(&cache_r));
    cache_r.incoming_land_pages = Some(incoming);

    if source_changed {
        console_logger::one(
            LogSev::Info,
            LogAbout::General,
            &format!(
                "Switched land texture source to {}.",
                desired_source.land_label()
            ),
        );
    }
    if land_routes_changed {
        console_logger::one(LogSev::Info, LogAbout::General, "Applied the land routes in force.");
    }

    // ── TEMPORARY EC package diagnostic ─────────────────────────────────────
    if source_changed && desired_source.uses_enhanced_land() {
        if let Some(ec) = cache_r.atlas_enhanced_land() {
            let total_slots = ec.slots().len();
            let present_slots = ec.slots().iter().filter(|s| s.is_present()).count();
            let prov_count = ec.terrain_provenance().len();
            console_logger::one(
                LogSev::Info, LogAbout::General,
                &format!("[EC-DIAG] package: {present_slots}/{total_slots} slots present, {prov_count} provenance records"),
            );
        }
    }
    // ── END TEMPORARY EC package diagnostic ─────────────────────────────────
}

/// Binds the land page atlas of a source switch once it holds the pages the land in view and the liquids draw, then
/// has every chunk written again with the new routes. Until then the land keeps the old atlas and its chunks, and the
/// chunk builds wait (`LandTextureCache::request_land_pages`).
fn sys_advance_land_page_switch(
    mut commands: Commands,
    mut cache_r: ResMut<cache::LandTextureCache>,
    mut map_planes_r: ResMut<crate::content::MapPlanesRes>,
    scene_state_r: Res<crate::render::scene::SceneStateData>,
    chunks: Query<(Entity, &crate::render::terrain::LCMesh)>,
    mut materials: ResMut<Assets<LandCustomMeshMaterial>>,
    shared_mat: Res<crate::render::terrain::draw_mesh::SharedLandMaterial>,
    mut terrain_bases: ResMut<coverage::EcTerrainBases>,
    mut tile_atlas: ResMut<crate::render::assets::tile_atlas::TileAtlas>,
    time: Res<Time<Real>>,
) {
    if cache_r.incoming_land_pages.is_none() {
        return;
    }
    let Some(plane) = map_planes_r.0.get_mut(scene_state_r.map_id as usize).and_then(Option::as_mut) else {
        return;
    };
    let now = time.last_update().unwrap_or_else(Instant::now);
    let rows = view_lookup_rows(plane, &cache_r.land_rows(scene_state_r.map_id), cache_r.land_rows_generation(),
        chunks.iter().map(|(_, chunk)| chunk), now);
    let page_rows: Vec<u32> = bitset_rows(&rows).filter_map(|row| cache_r.land_page_row(row)).collect();
    let incoming = cache_r.incoming_land_pages.as_mut().expect("a switch in progress");
    if !incoming.request_rows(page_rows, now) {
        return;
    }
    let atlas = cache_r.incoming_land_pages.take().expect("a switch in progress");
    if let Some(mut mat) = materials.get_mut(&shared_mat.0) {
        mat.extension.land_page_atlas = atlas.page_atlas();
        mat.extension.land_blur_levels = atlas.blur_levels();
        mat.extension.land_page_lookup = atlas.lookup();
    }
    cache_r.land_pages = Some(atlas);
    // Enhanced and Kingdom Reborn land differ in their terrain definitions, so the per-chunk base ownership and the
    // cached stacks are rebuilt from the packages now drawn. A Classic atlas does not read them.
    terrain_bases.set_sources(coverage::EcTerrainSources::from_cache(&cache_r));
    // The chunks are written again below, with the new routes: until then the atlas holds their cells as routed before.
    tile_atlas.forget_writes();
    // The swap can come frames after the switch, while the chunk sync despawns a teleport's old chunks: one it
    // despawns this frame, before these commands apply, needs no bake.
    for (entity, _) in chunks.iter() {
        commands
            .entity(entity)
            .try_insert(crate::render::terrain::draw_mesh::PendingTextureBake);
    }
}

/// Grows the land page atlases that asked to (binding the grown image of the bound one), makes their blurred copies
/// while the land drawn blurs, and hands their page uploads, layer copies and lookup rows to the extraction. Every frame, before the land chunks ask for pages: a page uploaded
/// by the last frame's extraction is resident to them.
fn sys_stage_land_pages(
    mut cache_r: ResMut<cache::LandTextureCache>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<LandCustomMeshMaterial>>,
    shared_mat: Option<Res<crate::render::terrain::draw_mesh::SharedLandMaterial>>,
) {
    let cache = &mut *cache_r;
    let blurring = shared_mat.as_ref().and_then(|shared_mat| materials.get(&shared_mat.0))
        .is_some_and(|mat| LandMaterialKey::from_effects(&mat.extension.effects_uniform).blurs());
    if let Some(atlas) = cache.land_pages.as_mut() {
        if (atlas.set_blurring(&mut images, blurring) | atlas.take_growth(&mut images))
            && let Some(mut mat) = shared_mat.as_ref().and_then(|shared_mat| materials.get_mut(&shared_mat.0)) {
            mat.extension.land_page_atlas = atlas.page_atlas();
            mat.extension.land_blur_levels = atlas.blur_levels();
        }
        atlas.stage();
    }
    if let Some(atlas) = cache.incoming_land_pages.as_mut() {
        atlas.set_blurring(&mut images, blurring);
        atlas.take_growth(&mut images);
        atlas.stage();
    }
}

/// Routes every land id under the preferred source (routing.rs), logs the one rerouting summary of this load or
/// switch and the routes not drawn as written, and queues the in-window notices of a missing selected package and of
/// those routes.
fn resolve_land_routes(cache: &mut cache::LandTextureCache) {
    let warnings = cache.resolve_routes();
    for warning in &warnings {
        console_logger::one(LogSev::Warn, LogAbout::RenderWorldLand, warning);
    }
    let missing_package = cache.routes().missing_package_notice(&cache.udd_folder);
    if let Some(notice) = &missing_package {
        console_logger::one(LogSev::Warn, LogAbout::RenderWorldLand, notice);
    }
    cache.pending_land_notices = missing_package.into_iter()
        .chain(cache.routes().route_report().map(|_| ROUTES_NOT_AS_WRITTEN_NOTICE.to_string())).collect();
}

/// The in-window notice of land routes not drawn as written; the log names them.
const ROUTES_NOT_AS_WRITTEN_NOTICE: &str = "Some land routes of LandRoutes.kdl are not drawn as written: the log names \
    them and what is drawn instead.";

/// Shows the queued land notices in the window once the world is on screen: in-window messages pushed during loading
/// would expire before the first frame.
fn sys_show_land_source_notice(mut cache: ResMut<cache::LandTextureCache>) {
    for notice in std::mem::take(&mut cache.pending_land_notices) {
        crate::ingame_sysmessage_logger::warning(notice);
    }
}

pub fn sys_setup_terrain_cache(
    mut cmd: Commands,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<LandCustomMeshMaterial>>,
    settings: Res<crate::settings::Settings>,
    texmap_2d_r: Res<crate::content::TexMap2DRes>,
    tilemeta_r: Option<Res<crate::content::TileMetaPackageRes>>,
    tex_art_cc_r: Option<Res<crate::content::TexArtCcPackageRes>>,
    tex_art_ec_r: Option<Res<crate::content::TexArtEcPackageRes>>,
    tex_land_ec_r: Option<Res<crate::content::TexLandEcPackageRes>>,
    tex_land_kr_r: Option<Res<crate::content::TexLandKrPackageRes>>,
    item_packages: (Option<Res<crate::content::TexAuxEcPackageRes>>,
        Option<Res<crate::content::KrItemPackagesRes>>),
    map_planes: Res<crate::content::MapPlanesRes>,
    uo_files_settings: Res<crate::content::UoFilesSettingsRes>,
    shader_presets: Res<crate::render::terrain::mesh_material::LandShaderModePresets>,
    route_file: Res<route_file::RouteFileRes>,
    texture_variation: Res<crate::content::land_texture_variation::LandTextureVariationMaterials>,
) {
    log_system_add_startup::<LandTextureCachePlugin>(StartupSystems::SetupSceneStage1, fname!());
    let (tex_aux_ec_r, kr_items_r) = item_packages;

    let small_layers = texture_array::TEXARRAY_SMALL_INITIAL_TILE_LAYERS;
    let big_layers = texture_array::TEXARRAY_BIG_INITIAL_TILE_LAYERS;

    let handle_small = texture_array::create_gpu_texture_array(
        "land_small_texture_cache",
        &mut images,
        LandTextureSize::Small,
        small_layers,
    );
    let handle_big = texture_array::create_gpu_texture_array(
        "land_big_texture_cache",
        &mut images,
        LandTextureSize::Big,
        big_layers,
    );
    let mut land_texture_cache = cache::LandTextureCache::new(
        handle_small.clone(),
        handle_big.clone(),
        small_layers,
        big_layers,
        settings.graphics.land_texture_source,
    );

    land_texture_cache.tex_art_cc = tex_art_cc_r.as_ref().map(|r| r.0.clone());
    land_texture_cache.tex_land_cc = Some(texmap_2d_r.0.clone());
    land_texture_cache.tex_art_ec = tex_art_ec_r.map(|r| r.0.clone());
    land_texture_cache.tex_land_ec = tex_land_ec_r.as_ref().map(|res| res.0.clone());
    land_texture_cache.tex_land_kr = tex_land_kr_r.as_ref().map(|res| res.0.clone());
    land_texture_cache.set_classic_land(cache::ClassicLandIndex::new(
        tilemeta_r.as_deref().map(|resource| resource.0.as_ref()),
        Some(texmap_2d_r.0.as_ref()),
        tex_art_cc_r.as_deref().map(|resource| resource.0.as_ref()),
    ));
    land_texture_cache.udd_folder = uo_files_settings.0.udd_folder.clone();
    land_texture_cache.set_land_routes(route_file.land_routes(), route_file.revision());
    resolve_land_routes(&mut land_texture_cache);

    use crate::render::terrain::{
        draw_mesh::SharedLandMaterial,
        mesh_material::{LandMaterialExtension, SceneUniform},
    };
    use crate::render::assets::tile_atlas::{AtlasParams, TileAtlas, TileAtlasImageHandle};
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages};

    let land_pages = create_land_page_atlas(&mut images, land_shader_source_from_cache(&land_texture_cache));
    let (land_page_atlas, land_page_lookup) = (land_pages.page_atlas(), land_pages.lookup());
    let land_blur_levels = land_pages.blur_levels();
    land_texture_cache.land_pages = Some(land_pages);

    let classic_land_art_images = create_classic_land_art_images(
        &mut images,
        tex_art_cc_r.as_deref().map(|resource| resource.0.as_ref()),
        tilemeta_r.as_deref().map(|resource| resource.0.as_ref()),
        land_texture_cache.classic_land(),
    )
    .expect("Failed to build Classic land-art shader images");

    let aux_images = aux_atlas::create_aux_atlas_images(
        &mut images,
        tex_aux_ec_r.as_deref().map(|r| r.0.as_ref()),
        tilemeta_r.as_deref().map(|r| r.0.as_ref()),
        land_texture_cache.tex_art_ec.as_deref(),
        kr_items_r.as_deref(),
    );
    cmd.insert_resource(super::ec_item_liquid::EcItemLiquidImages {
        atlas: aux_images.aux_atlas.clone(),
        lookup: aux_images.item_lookup.clone(),
    });
    cmd.insert_resource(super::ec_item_surface::EcItemSurfaceImages {
        atlas: aux_images.aux_atlas.clone(),
        lookup: aux_images.surface_lookup.clone(),
    });

    let terrain_sources = coverage::EcTerrainSources::from_cache(&land_texture_cache);
    cmd.insert_resource(land_texture_cache);

    cmd.insert_resource(cache::TextureArrayImageHandles {
        small: handle_small.clone(),
        big: handle_big.clone(),
    });

    let page_texels = UVec2::splat(texture_array::TILE_ATLAS_PAGE_TEXELS);
    let tiles_per_page = UVec2::splat(texture_array::TILE_ATLAS_TILES_PER_PAGE);
    // Start small — the runtime will grow the atlas on demand if more pages
    // are needed (see sys_apply_tile_atlas_expansion).
    let max_layers = texture_array::TILE_ATLAS_INITIAL_LAYERS;
    let params = AtlasParams {
        page_texels,
        tiles_per_page,
        max_layers,
        world_pages_x: texture_array::TILE_ATLAS_WORLD_PAGES_X,
        ..AtlasParams::default()
    };

    let tile_atlas = TileAtlas::new(params, texture_array::TILE_ATLAS_MAX_LAYERS);
    cmd.insert_resource(tile_atlas);

    let extent = Extent3d {
        width: page_texels.x,
        height: page_texels.y,
        depth_or_array_layers: max_layers,
    };
    let size_bytes = (extent.width
        * extent.height
        * extent.depth_or_array_layers
        * texture_array::TILE_ATLAS_BYTES_PER_TEXEL) as usize;
    let data: Vec<u8> = vec![0u8; size_bytes];

    let mut image = Image::new(
        extent,
        TextureDimension::D2,
        data,
        TextureFormat::Rg16Uint,
        bevy::asset::RenderAssetUsages::RENDER_WORLD, //| bevy::asset::RenderAssetUsages::MAIN_WORLD,
    );
    image.texture_descriptor.usage |= TextureUsages::COPY_DST | TextureUsages::TEXTURE_BINDING;
    image.texture_view_descriptor = Some(bevy::render::render_resource::TextureViewDescriptor {
        dimension: Some(bevy::render::render_resource::TextureViewDimension::D2Array),
        ..Default::default()
    });

    let atlas_image_handle = images.add(image);
    cmd.insert_resource(TileAtlasImageHandle(atlas_image_handle.clone()));
    let base_dimensions = map_planes.0.iter().flatten().fold(UVec2::ONE, |size, plane| {
        size.max(UVec2::new(plane.size_blocks.width.div_ceil(4), plane.size_blocks.height.div_ceil(4)))
    });
    let terrain_bases = coverage::EcTerrainBases::new(
        &mut images,
        base_dimensions,
        terrain_sources,
    );
    let ec_terrain_bases = terrain_bases.image.clone();
    let ec_terrain_stacks = terrain_bases.stack_image();
    cmd.insert_resource(terrain_bases);
    let visual_grunge_texture = images.add(crate::util_lib::image::visual_grunge_image(128));

    let shared_mat =
        crate::render::terrain::mesh_material::LandCustomMeshMaterial {
            base: StandardMaterial {
                unlit: true,
                // The alpha-mask phase, drawn after the opaque statics (statics_draw.rs): the land's depth test then
                // rejects the land they cover before shading it (land/main.wesl `fragment`). The land discards on its
                // own; nothing reads the mask.
                alpha_mode: AlphaMode::Mask(0.5),
                ..Default::default()
            },
            extension: LandMaterialExtension {
                texarray_small: handle_small,
                texarray_big: handle_big,
                land_page_atlas,
                land_blur_levels,
                land_page_lookup,
                tile_meta_atlas: atlas_image_handle,
                atlas_params: params,
                scene_uniform: SceneUniform {
                    // Not read by the land shader: it takes the view direction from Bevy's per-frame view uniform
                    // (`world_view_direction` in shaders/world/projection.wesl), which follows the camera.
                    camera_position:
                        crate::render::view::camera::PlayerCamera::BASE_OFFSET_FROM_PLAYER,
                    land_max_z: crate::render::terrain::mesh_material::LAND_NO_Z_LIMIT,
                    // The active preset's sun; the shader panel pushes the live one whenever it changes.
                    light_direction: crate::settings::shader_presets::get_preset_slot(
                        &shader_presets,
                        &shader_presets.default_preset,
                    )
                    .map(|slot| slot.sun)
                    .unwrap_or_default()
                    .light_direction(),
                    global_lighting: 1.0,
                    adaptive_zoom_simplification: 0.0,
                    ec_reflection_camera_distance:
                        crate::render::view::camera::PlayerCamera::BASE_OFFSET_FROM_PLAYER.length(),
                    cave_mouth_veil: 0.0,
                    cave_lift_z: crate::render::terrain::mesh_material::CAVE_LIFT_CLIENT_FILES_Z,
                    land_outside_dimming: 0.0,
                    _reserved: 0.0,
                    _reserved_pair: Vec2::ZERO,
                },
                effects_uniform: Default::default(),
                global_lighting_uniform: Default::default(),
                land_lighting_uniform: Default::default(),
                static_light_uniform: Default::default(),
                visual_grunge_texture,
                texture_variation_uniform:
                    crate::render::terrain::mesh_material::LandTextureVariationUniform::from_materials(
                        &texture_variation,
                    ),
                classic_land_art_atlas: classic_land_art_images.atlas,
                classic_land_art_lookup: classic_land_art_images.lookup,
                ec_terrain_bases,
                ec_terrain_stacks,
                scene_frame: crate::render::terrain::mesh_material::SCENE_FRAME_BUFFER,
                land_cover: crate::render::terrain::mesh_material::LAND_COVER_BUFFER,
                grunge_field: crate::render::terrain::mesh_material::GRUNGE_FIELD_IMAGE,
            },
        };

    let shared_mat_handle = materials.add(shared_mat);
    cmd.insert_resource(SharedLandMaterial(shared_mat_handle));
}

fn sys_apply_texture_array_expansion(
    mut images: ResMut<Assets<Image>>,
    mut cache_r: ResMut<cache::LandTextureCache>,
    mut handles_r: ResMut<cache::TextureArrayImageHandles>,
    mut materials: ResMut<Assets<LandCustomMeshMaterial>>,
    shared_mat: Res<crate::render::terrain::draw_mesh::SharedLandMaterial>,
    texmap_2d_r: Res<crate::content::TexMap2DRes>,
    _settings: Res<crate::settings::Settings>,
    time: Res<Time<Real>>,
) {
    let now = time.last_update().unwrap_or_else(Instant::now);

    let (small_req, big_req) = cache_r.take_resize_requests();
    if small_req.is_none() && big_req.is_none() {
        return;
    }

    let mut resized_small: Option<u32> = None;
    let mut resized_big: Option<u32> = None;

    if let Some(req) = small_req {
        let new_layers = req.clamp(
            texture_array::TEXARRAY_SMALL_INITIAL_TILE_LAYERS,
            texture_array::TEXARRAY_SMALL_MAX_TILE_LAYERS,
        );
        if new_layers != cache_r.small.active_layers {
            let new_handle = texture_array::create_gpu_texture_array(
                "land_small_texture_cache",
                &mut images,
                LandTextureSize::Small,
                new_layers,
            );
            handles_r.small = new_handle.clone();
            cache_r.apply_array_resize(LandTextureSize::Small, new_handle, new_layers);
            cache_r.enqueue_reupload_for_size(
                LandTextureSize::Small,
                texmap_2d_r.0.clone(),
                now,
            );
            resized_small = Some(new_layers);
        }
    }

    if let Some(req) = big_req {
        let new_layers = req.clamp(
            texture_array::TEXARRAY_BIG_INITIAL_TILE_LAYERS,
            texture_array::TEXARRAY_BIG_MAX_TILE_LAYERS,
        );
        if new_layers != cache_r.big.active_layers {
            let new_handle = texture_array::create_gpu_texture_array(
                "land_big_texture_cache",
                &mut images,
                LandTextureSize::Big,
                new_layers,
            );
            handles_r.big = new_handle.clone();
            cache_r.apply_array_resize(LandTextureSize::Big, new_handle, new_layers);
            cache_r.enqueue_reupload_for_size(
                LandTextureSize::Big,
                texmap_2d_r.0.clone(),
                now,
            );
            resized_big = Some(new_layers);
        }
    }

    // CRITICAL: Only call materials.get_mut() when a resize actually happened.
    // Calling get_mut() every frame triggers Bevy's asset change detection,
    // which forces re-extraction of the entire material bind group (3 texture
    // arrays + 5 uniform buffers) for ALL chunk entities every frame. This was
    // the root cause of 95% GPU usage at idle — Bevy re-uploaded all texture
    // array bind groups every frame instead of reusing the cached GPU state.
    if resized_small.is_some() || resized_big.is_some() {
        if let Some(mut mat) = materials.get_mut(&shared_mat.0) {
            mat.extension.texarray_small = handles_r.small.clone();
            mat.extension.texarray_big = handles_r.big.clone();
        }

        console_logger::one(
            LogSev::Info,
            LogAbout::Performance,
            &format!(
                "Resized terrain texture arrays: small={} layers, big={} layers.",
                cache_r.small.active_layers, cache_r.big.active_layers
            ),
        );
    }
}

/// Grows (or shrinks) the tile metadata atlas when `TileAtlas::requested_expansion`
/// has been set by the LRU paging logic (or when the shrink heuristic fires).
fn sys_apply_tile_atlas_expansion(
    mut images: ResMut<Assets<Image>>,
    mut tile_atlas: ResMut<crate::render::assets::tile_atlas::TileAtlas>,
    mut atlas_handle: ResMut<
        crate::render::assets::tile_atlas::TileAtlasImageHandle,
    >,
    mut materials: ResMut<Assets<LandCustomMeshMaterial>>,
    shared_mat: Res<crate::render::terrain::draw_mesh::SharedLandMaterial>,
    mut commands: Commands,
    chunks: Query<Entity, With<crate::render::terrain::LCMesh>>,
) {
    let Some(new_layers) = tile_atlas.requested_expansion else {
        return;
    };
    let new_layers = new_layers.clamp(
        texture_array::TILE_ATLAS_INITIAL_LAYERS,
        tile_atlas.max_layers_limit,
    );
    if new_layers == tile_atlas.params.max_layers {
        tile_atlas.requested_expansion = None;
        return;
    }

    let old_layers = tile_atlas.params.max_layers;
    let page_texels = tile_atlas.params.page_texels;

    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages};

    let extent = Extent3d {
        width: page_texels.x,
        height: page_texels.y,
        depth_or_array_layers: new_layers,
    };
    let size_bytes = (extent.width
        * extent.height
        * extent.depth_or_array_layers
        * texture_array::TILE_ATLAS_BYTES_PER_TEXEL) as usize;
    let data: Vec<u8> = vec![0u8; size_bytes];

    let mut image = Image::new(
        extent,
        TextureDimension::D2,
        data,
        TextureFormat::Rg16Uint,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.usage |= TextureUsages::COPY_DST | TextureUsages::TEXTURE_BINDING;
    image.texture_view_descriptor = Some(bevy::render::render_resource::TextureViewDescriptor {
        dimension: Some(bevy::render::render_resource::TextureViewDimension::D2Array),
        ..Default::default()
    });

    let new_handle = images.add(image);
    atlas_handle.0 = new_handle.clone();

    // Clear all page mappings — the mesh renderer will re-populate them.
    tile_atlas.apply_resize(new_layers);

    for e in chunks.iter() {
        commands
            .entity(e)
            .insert(crate::render::terrain::draw_mesh::PendingTextureBake);
    }

    // Update the shared material so the shader sees the new texture.
    if let Some(mut mat) = materials.get_mut(&shared_mat.0) {
        mat.extension.tile_meta_atlas = new_handle;
        mat.extension.atlas_params = tile_atlas.params;
    }

    let direction = if new_layers > old_layers {
        "Expanded"
    } else {
        "Shrunk"
    };
    console_logger::one(
        LogSev::Info,
        LogAbout::Performance,
        &format!(
            "{direction} tile metadata atlas: {old_layers} → {new_layers} layers \
             ({} MB VRAM).",
            (page_texels.x as u64
                * page_texels.y as u64
                * new_layers as u64
                * texture_array::TILE_ATLAS_BYTES_PER_TEXEL as u64)
                / (1024 * 1024)
        ),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::{uuid::Uuid, AssetId};

    /// A base page of the Kingdom Reborn land is the Enhanced land's page it reads, whichever of the two the atlas
    /// holds: the land page atlas keeps one layer of it.
    #[test]
    #[ignore = "requires current canonical packages in DYNAMAPPER_TEST_PACKAGES"]
    fn the_kingdom_reborn_base_pages_are_the_enhanced_atlas_pages() {
        let root = std::path::PathBuf::from(std::env::var_os("DYNAMAPPER_TEST_PACKAGES")
            .expect("set DYNAMAPPER_TEST_PACKAGES to the matching current package directory"));
        let land = TexLandEcPackage::load(root.join("tex_land_ec.uddp")).unwrap();
        let kr_land = land.kr_land(udd_container::UddpReaderOptions::disabled(), udd_assets::AtlasCacheOptions::disabled())
            .unwrap().expect("the Kingdom Reborn land");
        let mut shared = 0;
        for page in 0..kr_land.pages().len() as u32 {
            let ec_page = shared_atlas_page(&land, &kr_land, page);
            assert_eq!(ec_page, kr_land.base_page_index(page));
            if let Some(ec_page) = ec_page {
                assert_eq!(kr_land.read_page_bytes(page).unwrap(), land.read_page_bytes(ec_page).unwrap());
                assert_eq!(shared_atlas_page(&kr_land, &land, ec_page), Some(page));
                shared += 1;
            }
        }
        assert!(shared > 0 && shared < kr_land.pages().len());
        // An Enhanced page the Kingdom Reborn land does not read is its own.
        let unread = (0..land.pages().len() as u32).find(|&page| !(0..kr_land.pages().len() as u32)
            .any(|kr_page| kr_land.base_page_index(kr_page) == Some(page)));
        assert!(unread.is_none_or(|page| shared_atlas_page(&kr_land, &land, page).is_none()));
    }

    /// The pin covers the map blocks under a visible chunk, in block units, and the ring its edges read: before
    /// 2026-11-16 it took the chunk's coordinates for block coordinates, so the blocks in view went idle and were
    /// evicted after 60 seconds.
    #[test]
    fn the_pin_covers_the_blocks_under_the_chunk_and_their_ring() {
        use crate::render::terrain::{MAP_STORAGE_BLOCK_TILE_DIM, TILE_NUM_PER_CHUNK_DIM};
        const GX: u32 = 10;
        const GY: u32 = 23;
        for scale in [1, 2, 4] {
            let (blocks_x, blocks_y) = chunk_read_blocks(GX, GY, scale);
            let side = (scale * CHUNK_STORAGE_BLOCKS_DIM) as i32 + 2 * CHUNK_BORDER_BLOCKS;
            assert_eq!(blocks_x.clone().count() as i32, side);
            assert_eq!(blocks_y.clone().count() as i32, side);
            // Every tile of the chunk and the tile ring around it lies in a pinned block.
            let tiles = |origin: u32| {
                let first = (origin * TILE_NUM_PER_CHUNK_DIM) as i32;
                first - 1..=first + (scale * TILE_NUM_PER_CHUNK_DIM) as i32
            };
            let block = |tile: i32| tile.div_euclid(MAP_STORAGE_BLOCK_TILE_DIM as i32);
            assert!(tiles(GX).all(|tile| blocks_x.contains(&block(tile))), "scale {scale}");
            assert!(tiles(GY).all(|tile| blocks_y.contains(&block(tile))), "scale {scale}");
        }
    }

    /// The view's lookup rows are those of every cell of the blocks its chunks read, kept with each block: those it was
    /// loaded with, found again under another generation of the row map, and found from its cells for a block loaded
    /// without them into the place of an evicted one, never the evicted one's. Each block read is touched, so only the
    /// blocks no chunk reads idle out.
    #[test]
    fn the_view_rows_are_its_cells_rows_kept_with_their_blocks() {
        use crate::content::land_routes::{RouteArea, RouteAreas, TileRect};
        use crate::render::terrain::{draw_mesh::cell_tile, LCMesh, MAP_STORAGE_BLOCK_TILE_DIM};
        use crate::world::maps::{BlockLandRows, MapPlane};
        use uocf::classic::map::{MapCell, MapSizeBlocks};
        const MAP: u32 = 0;
        // Three chunks wide and two high: the two chunks below read part of it, their rings overlapping.
        const SIZE: MapSizeBlocks =
            MapSizeBlocks { width: 3 * CHUNK_STORAGE_BLOCKS_DIM, height: 2 * CHUNK_STORAGE_BLOCKS_DIM };
        // Waited past the blocks' insertion, so those no chunk read are idle and those read are not.
        const IDLE: Duration = Duration::from_millis(50);
        // The land id of every block's first cell, with an area row inside the area's tiles.
        const AREA_ID: u16 = 7;
        const AREA_EDGE: u16 = (2 * MAP_STORAGE_BLOCK_TILE_DIM - 1) as u16;
        // The other cells draw ids of their block's own, from the first loaded's and then from the reloaded's.
        const BLOCK_IDS: usize = 4;
        const FIRST_ID: u16 = 100;
        const RELOADED_FIRST_ID: u16 = 1000;

        let map_block = |x: u32, y: u32, first_id: u16| MapBlock {
            internal_coords: MapBlockRelPos { x, y },
            cells: std::array::from_fn(|index| MapCell {
                id: if index == 0 {
                    AREA_ID
                } else {
                    first_id + ((x * SIZE.height + y) as usize * BLOCK_IDS + index % BLOCK_IDS) as u16
                },
                z: 0,
            }),
        };
        let chunks =
            [0, 1].map(|gx| LCMesh { parent_map_id: MAP, gx, gy: 0, scale: 1, last_blocks_loaded_version: None });
        let positions: Vec<(u32, u32)> = (0..SIZE.width).flat_map(|x| (0..SIZE.height).map(move |y| (x, y))).collect();
        let is_read = |x: u32, y: u32| chunks.iter().any(|chunk| {
            let (blocks_x, blocks_y) = chunk_read_blocks(chunk.gx, chunk.gy, chunk.scale);
            blocks_x.contains(&(x as i32)) && blocks_y.contains(&(y as i32))
        });
        let read_count = positions.iter().filter(|&&(x, y)| is_read(x, y)).count();
        // The rows of every cell of the blocks read, as the check found them before 2026-12-17.
        let every_cell = |plane: &MapPlane, land_rows: &routing::LandRowMap| -> Vec<u32> {
            let rows: std::collections::BTreeSet<u32> = positions.iter().filter(|&&(x, y)| is_read(x, y))
                .flat_map(|&(x, y)| {
                    let block = plane.block_no_update(MapBlockRelPos { x, y }).expect("a block loaded");
                    block.cells.iter().enumerate().map(move |(index, cell)| {
                        let (tile_x, tile_y) = cell_tile(x, y, index);
                        u32::from(land_rows.row(cell.id, tile_x, tile_y))
                    })
                }).collect();
            rows.into_iter().collect()
        };
        let view_rows = |plane: &mut MapPlane, land_rows: &routing::LandRowMap, generation: u64| -> Vec<u32> {
            bitset_rows(&view_lookup_rows(plane, land_rows, generation, chunks.iter(), Instant::now())).collect()
        };

        let everywhere = routing::LandRowMap::default();
        let mut area_ids = vec![false; routing::LAND_ROUTE_TILE_COUNT];
        area_ids[usize::from(AREA_ID)] = true;
        let area = TileRect { x1: 0, y1: 0, x2: AREA_EDGE, y2: AREA_EDGE };
        let areas = RouteAreas { apply_in: vec![RouteArea { map: None, rect: area, line: 0 }], skip_in: Vec::new() };
        let in_area = routing::LandRowMap::new(Some(std::sync::Arc::from(area_ids)), areas.on_map(MAP));
        let area_row = u32::from(AREA_ID) + routing::LAND_ROUTE_TILE_COUNT as u32;

        let mut plane = MapPlane::with_one_chunk(MAP, SIZE, FIRST_ID);
        // Loaded as the loader hands them over (`chunk_loader`), with their cells' rows under generation 0.
        plane.insert_preloaded_blocks(positions.iter().map(|&(x, y)| {
            let block = map_block(x, y, FIRST_ID);
            let rows = block_lookup_rows(&block, block.internal_coords, &everywhere);
            (block, Some(BlockLandRows::new(0, rows)))
        }).collect());
        std::thread::sleep(IDLE);
        let rows = view_rows(&mut plane, &everywhere, 0);
        assert_eq!(rows, every_cell(&plane, &everywhere));
        assert!(rows.contains(&u32::from(AREA_ID)) && !rows.contains(&area_row));
        // The rows kept stand while the generation does, whatever row map comes with it, and are found again under
        // the next.
        assert_eq!(view_rows(&mut plane, &in_area, 0), rows);
        let area_rows = view_rows(&mut plane, &in_area, 1);
        assert_eq!(area_rows, every_cell(&plane, &in_area));
        assert!(area_rows.contains(&u32::from(AREA_ID)) && area_rows.contains(&area_row));

        // Only the blocks no chunk read idle out.
        assert_eq!(plane.evict_idle_blocks(IDLE), positions.len() - read_count);
        assert!(positions.iter().all(|&(x, y)| plane.is_block_cached(&MapBlockRelPos { x, y }) == is_read(x, y)));

        // The blocks read idle out in their turn while those not read are loaded again into the places they left, so
        // the plane keeps its arena. The places the blocks read leave, which hold their rows of generation 1, take
        // them loaded again with other cells and without rows: the rows are those of the new cells.
        std::thread::sleep(IDLE);
        let unread = positions.iter().filter(|&&(x, y)| !is_read(x, y));
        plane.insert_preloaded_blocks(unread.map(|&(x, y)| (map_block(x, y, FIRST_ID), None)).collect());
        assert_eq!(plane.evict_idle_blocks(IDLE), read_count);
        let read = positions.iter().filter(|&&(x, y)| is_read(x, y));
        plane.insert_preloaded_blocks(read.map(|&(x, y)| (map_block(x, y, RELOADED_FIRST_ID), None)).collect());
        let reloaded_rows = view_rows(&mut plane, &in_area, 1);
        assert_eq!(reloaded_rows, every_cell(&plane, &in_area));
        assert_ne!(reloaded_rows, area_rows);
    }

    /// A Classic texmap's edge colours are the rounded means of its own strips along each side, low u, high u, low v,
    /// high v, packed R, G, B from the low byte, whatever lies around it on the layer.
    #[test]
    fn cc_texmap_edge_colors_average_each_side_of_the_slot() {
        const LAYER_WIDTH: usize = 20;
        const LAYER_HEIGHT: usize = 20;
        const X: usize = 2;
        const Y: usize = 3;
        const SIDE: usize = 16;
        // Two texels deep, the strip of a 16-texel texmap.
        const STRIP: usize = SIDE / CC_TEXMAP_EDGE_STRIP_DIVISOR;
        const OUTSIDE: [u8; 4] = [255, 0, 255, 255];
        let mut layer = [OUTSIDE; LAYER_WIDTH * LAYER_HEIGHT];
        for row in 0..SIDE {
            for column in 0..SIDE {
                // Red rises along u, green along v, blue is constant, alpha is ignored.
                let u = if column < STRIP { 10 } else if column >= SIDE - STRIP { 30 } else { 20 };
                let v = if row < STRIP { 40 } else if row >= SIDE - STRIP { 60 } else { 50 };
                layer[(Y + row) * LAYER_WIDTH + X + column] = [u, v, 7, 0];
            }
        }
        let pack = |r: u32, g: u32, b: u32| r | (g << 8) | (b << 16);
        // A side's strip crosses both strips of the other axis: (2 × 40 + 12 × 50 + 2 × 60) / 16 = 50.
        assert_eq!(cc_texmap_edge_colors(layer.as_flattened(), LAYER_WIDTH, X, Y, SIDE, SIDE),
            [pack(10, 50, 7), pack(30, 50, 7), pack(20, 40, 7), pack(20, 60, 7)]);
        // A texmap narrower than the divisor still averages one texel per side.
        assert_eq!(cc_texmap_edge_colors(layer.as_flattened(), LAYER_WIDTH, X, Y, 1, 1), [pack(10, 40, 7); 4]);
    }

    /// An EC row with a bump holds the shader's 16-tap mean of the bump's texels in its bump mean role, from the atlas
    /// layer its slot names, whatever the slot's stretch; a row without one keeps zero.
    #[test]
    fn ec_rows_hold_their_bump_means() {
        use liquid_bump_mean::{noise_bytes, shader_taps_mean};
        const EDGE: u32 = 32;
        const LAYERS: u32 = 2;
        const RGBA_BYTES: u32 = 4;
        let atlas = noise_bytes((EDGE * EDGE * LAYERS * RGBA_BYTES) as usize);
        let layer_bytes = (EDGE * EDGE * RGBA_BYTES) as usize;
        let lookup_len = (LAND_PAGE_LOOKUP_TILE_CAPACITY * LAND_PAGE_LOOKUP_ROLE_COUNT) as usize * 16;
        let mut lookup = vec![0u8; lookup_len];
        let slot = |layer: u32, stretch: f32, origin: UVec2, extent: UVec2| [packed_page_and_stretch(layer, stretch),
            origin.x, origin.y, extent.x | extent.y << u16::BITS];
        let (first, second) = ((UVec2::new(3, 5), UVec2::new(21, 13)), (UVec2::new(16, 0), UVec2::new(16, 32)));
        write_land_lookup_entry(&mut lookup, 0, LAND_PAGE_LOOKUP_ROLE_NORMAL, slot(0, 8.0, first.0, first.1));
        write_land_lookup_entry(&mut lookup, 1, LAND_PAGE_LOOKUP_ROLE_NORMAL, slot(0, 2.0, first.0, first.1));
        write_land_lookup_entry(&mut lookup, 3, LAND_PAGE_LOOKUP_ROLE_NORMAL, slot(1, 8.0, second.0, second.1));
        // Each page's values from its texels alone, as the page atlas reads them when it decodes the page.
        let values: Vec<_> = liquid_bump_mean_values(&lookup, 4).collect();
        for page in 0..LAYERS {
            let page_values: Vec<_> = values.iter().filter(|(value_page, _)| *value_page == page).map(|(_, value)| *value)
                .collect();
            let layer = &atlas[page as usize * layer_bytes..(page as usize + 1) * layer_bytes];
            for (entry, record) in page_atlas::read_texel_values(&page_values, layer, UVec2::splat(EDGE), false) {
                write_land_lookup_entry(&mut lookup, entry % LAND_PAGE_LOOKUP_TILE_CAPACITY,
                    entry / LAND_PAGE_LOOKUP_TILE_CAPACITY, record);
            }
        }
        let expected = |layer: usize, (origin, extent): (UVec2, UVec2)| shader_taps_mean(
            &atlas[layer * layer_bytes..(layer + 1) * layer_bytes], EDGE, origin, extent).map(f32::to_bits);
        let mean = |row| read_land_lookup_entry(&lookup, row, LAND_PAGE_LOOKUP_ROLE_BUMP_MEAN);
        assert_eq!(mean(0), expected(0, first));
        assert_eq!(mean(1), expected(0, first));
        assert_eq!(mean(2), [0; 4]);
        assert_eq!(mean(3), expected(1, second));
        assert_ne!(mean(0), mean(3));
    }

    /// Floors, flagstones and brick are built surfaces, worn or not and with their names cut by the tiledata field;
    /// grown land, cobblestone roads, and names only starting like a built one's, are not.
    #[test]
    fn built_land_names_are_floors_flagstones_and_brick() {
        for name in ["brick", "decimated_flagstone", "wooden floor", "decimated_brick", "Marble", "sand stone", "stone",
            "tile", "decimated_stone_pave"] {
            assert!(cache::is_built_land_name(name), "{name}");
        }
        for name in ["grass", "dirt", "decimated_dirt", "rock", "sand", "stone moss", "NoName", "", "cobblestones",
            "decimated_cobbleston", "til", "furrows", "embank"] {
            assert!(!cache::is_built_land_name(name), "{name}");
        }
    }

    /// A BC7 land layer is the atlas extent's block bytes: whole-extent pages pass through, used-extent pages have their
    /// block rows placed, and any other length is an error.
    #[test]
    fn bc7_land_layers_take_the_atlas_extent_byte_length() {
        const ATLAS_EDGE: u32 = 16;
        const USED_WIDTH: u32 = 8;
        const USED_HEIGHT: u32 = 6;
        const BLOCK_FILL: u8 = 7;
        let atlas_len = expected_bc7_byte_len(ImageExtent::new(ATLAS_EDGE, ATLAS_EDGE).unwrap());
        let whole = vec![BLOCK_FILL; atlas_len];
        assert_eq!(tex_land_ec_page_bc7_layer(&whole, ATLAS_EDGE, ATLAS_EDGE, USED_WIDTH, USED_HEIGHT).unwrap(), whole);

        let used_extent = ImageExtent::new(USED_WIDTH, USED_HEIGHT).unwrap();
        let used = vec![BLOCK_FILL; expected_bc7_byte_len(used_extent)];
        let layer = tex_land_ec_page_bc7_layer(&used, ATLAS_EDGE, ATLAS_EDGE, USED_WIDTH, USED_HEIGHT).unwrap();
        assert_eq!(layer.len(), atlas_len);
        let atlas_row = ImageExtent::new(ATLAS_EDGE, ATLAS_EDGE).unwrap().blocks_wide() as usize * BC7_BLOCK_BYTES;
        let used_row = used_extent.blocks_wide() as usize * BC7_BLOCK_BYTES;
        for (row, bytes) in layer.chunks_exact(atlas_row).enumerate() {
            let inside = row < used_extent.blocks_high() as usize;
            assert!(bytes[..used_row].iter().all(|&byte| byte == if inside { BLOCK_FILL } else { 0 }), "row {row}");
            assert!(bytes[used_row..].iter().all(|&byte| byte == 0), "row {row}");
        }

        assert!(tex_land_ec_page_bc7_layer(&whole[1..], ATLAS_EDGE, ATLAS_EDGE, USED_WIDTH, USED_HEIGHT).is_err());
    }

    /// A Classic land-art BC7 layer is `extract_bc7_subrect` of the slot's page blocks in its top-left and zero blocks
    /// elsewhere, at the BC7 byte length of the layer, for pages of either payload extent; a rect off the block grid or a
    /// payload of another length is refused.
    #[test]
    fn classic_land_art_bc7_layers_copy_the_slot_blocks() {
        const ATLAS_EDGE: u32 = 32;
        const USED_WIDTH: u32 = 24;
        const USED_HEIGHT: u32 = 20;
        const SLOT_ORIGIN: UVec2 = UVec2::new(8, 4);
        const SLOT_SIZE: UVec2 = UVec2::new(12, 16);
        const LAYER: UVec2 = UVec2::new(16, 16);
        const OFF_GRID: UVec2 = UVec2::new(2, 0);
        // Distinct non-zero bytes, so a misplaced block or a missing copy shows.
        const BYTE_CYCLE: usize = 251;
        let atlas = UVec2::splat(ATLAS_EDGE);
        let used = UVec2::new(USED_WIDTH, USED_HEIGHT);
        let slot_extent = ImageExtent::new(SLOT_SIZE.x, SLOT_SIZE.y).unwrap();
        let layer_extent = ImageExtent::new(LAYER.x, LAYER.y).unwrap();
        let slot_row = slot_extent.blocks_wide() as usize * BC7_BLOCK_BYTES;
        let layer_row = layer_extent.blocks_wide() as usize * BC7_BLOCK_BYTES;
        for payload in [atlas, used] {
            let page_extent = ImageExtent::new(payload.x, payload.y).unwrap();
            let page: Vec<u8> = (0..expected_bc7_byte_len(page_extent)).map(|i| (i % BYTE_CYCLE) as u8 + 1).collect();
            let layer = classic_land_art_bc7_layer(&page, atlas, used, SLOT_ORIGIN, SLOT_SIZE, LAYER).unwrap();
            assert_eq!(layer.len(), expected_bc7_byte_len(layer_extent));
            let blocks = extract_bc7_subrect(&page, page_extent, SLOT_ORIGIN.x, SLOT_ORIGIN.y, slot_extent);
            for (row, bytes) in layer.chunks_exact(layer_row).enumerate() {
                let source = blocks.chunks_exact(slot_row).nth(row);
                assert_eq!(&bytes[..slot_row], source.unwrap_or(&vec![0; slot_row][..]), "row {row}");
                assert!(bytes[slot_row..].iter().all(|&byte| byte == 0), "row {row}");
            }
            assert!(classic_land_art_bc7_layer(&page, atlas, used, SLOT_ORIGIN + OFF_GRID, SLOT_SIZE, LAYER).is_err());
            assert!(classic_land_art_bc7_layer(&page, atlas, used, SLOT_ORIGIN, SLOT_SIZE + OFF_GRID, LAYER).is_err());
            assert!(classic_land_art_bc7_layer(&page[1..], atlas, used, SLOT_ORIGIN, SLOT_SIZE, LAYER).is_err());
        }
    }
    use bevy::shader::{
        Shader, ShaderCache, ShaderCacheError, ShaderCacheSource, ValidateShader,
    };
    use wgpu::naga;

    /// Parses and validates the composed WGSL with naga, standing in for the GPU
    /// shader module creation that the real `PipelineCache` would perform.
    fn validate_shader_module(
        _device: &(),
        source: ShaderCacheSource<'_>,
        _validation: &ValidateShader,
    ) -> Result<(), ShaderCacheError> {
        let ShaderCacheSource::Wgsl(wgsl) = source else {
            return Err(ShaderCacheError::CreateShaderModule("expected WGSL output".into()));
        };
        let module = naga::front::wgsl::parse_str(&wgsl)
            .map_err(|error| ShaderCacheError::CreateShaderModule(error.emit_to_string(&wgsl)))?;
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .map_err(|error| ShaderCacheError::CreateShaderModule(error.emit_to_string(&wgsl)))?;
        Ok(())
    }

    fn land_tile(tile_id: u32, texture_id: u16, flags: u64) -> TileMetaLandTile {
        TileMetaLandTile {
            tile_id,
            texture_id,
            tile_type: 0,
            _pad1: 0,
            flags,
            radar_color: [0; 4],
            name: [0; 20],
        }
    }

    #[test]
    fn classic_land_art_payload_requires_wet_identity_mapping() {
        assert_eq!(
            classic_land_art_payload_id(&land_tile(168, 0, TILEMETA_FLAG_WET)),
            Some(168)
        );
        assert_eq!(
            classic_land_art_payload_id(&land_tile(310, 310, TILEMETA_FLAG_WET)),
            Some(310)
        );
        assert_eq!(classic_land_art_payload_id(&land_tile(168, 0, 0)), None);
        assert_eq!(
            classic_land_art_payload_id(&land_tile(168, 42, TILEMETA_FLAG_WET)),
            None
        );
    }

    /// KR-like's land grain is seeded by the world position alone (STYLE_RULES §5, d49b3366): the tile's texture
    /// payload, its former salt, is the texmap array's cache layer for Classic land under an EC-layout source, so the
    /// grain moved with residency. Of the tile it reads only whether the land is liquid, which it leaves alone. The
    /// land shader cannot be composed in a test, so the guard reads its source.
    #[test]
    fn the_kr_land_grain_is_seeded_by_the_world_position_alone() {
        const LAND_MAIN_WESL: &str = include_str!("../../../assets/shaders/world/land/main.wesl");
        const GRAIN_SEED: &str = "hash(floor(world_xz * KR_MATERIAL_GRAIN_CELLS_PER_TILE))";
        const LIQUID_TILE_TEST: &str =
            "tile.is_wet == 1u || (tile.terrain_flags & TERRAIN_FLAG_REVIEWED_LIQUID) != 0u";
        let body = crate::util_lib::wesl_source::wesl_fn_body(LAND_MAIN_WESL, "apply_kr_material_micro_contrast");
        let hashes = body.matches("hash(").count();
        assert_eq!(hashes, 1, "the grain is one hash");
        assert!(body.contains(&format!("let grain = {GRAIN_SEED};")), "the grain hashes its world cell alone");
        assert_eq!(body.matches("tile.").count(), 2, "the tile only says whether the land is liquid");
        assert!(body.contains(LIQUID_TILE_TEST));
        // The caller passes the fragment's world position.
        let call = LAND_MAIN_WESL.split("apply_kr_material_micro_contrast(").nth(2).expect("one call");
        let arguments = call.split(')').next().unwrap().split(',').map(str::trim).collect::<Vec<_>>();
        assert_eq!(arguments[2], "in.world_position.xz", "{arguments:?}");
    }

    #[test]
    fn the_bump_environment_flag_lies_above_every_page_index_as_the_shaders_read_it() {
        const LAND_BINDINGS_WESL: &str = include_str!("../../../assets/shaders/world/land/land_bindings.wesl");
        const EC_LIQUID_WESL: &str = include_str!("../../../assets/shaders/world/ec_liquid.wesl");
        const STRETCH: f32 = 12.0;
        let packed = packed_page_and_stretch(u32::MAX, STRETCH);
        assert_eq!(packed & LAND_PAGE_LOOKUP_FLAG_BUMP_ENVIRONMENT, 0, "no page index reaches the flag");
        assert_eq!(packed & LAND_PAGE_LOOKUP_PAGE_INDEX_MASK, LAND_PAGE_LOOKUP_PAGE_INDEX_MASK);
        assert_eq!((packed | LAND_PAGE_LOOKUP_FLAG_BUMP_ENVIRONMENT) >> u16::BITS, packed >> u16::BITS, "the stretch keeps");
        for constant in [
            format!("const LAND_PAGE_LOOKUP_PAGE_INDEX_MASK: u32 = 0x{LAND_PAGE_LOOKUP_PAGE_INDEX_MASK:X}u;"),
            format!("const LAND_PAGE_LOOKUP_FLAG_BUMP_ENVIRONMENT: u32 = 0x{LAND_PAGE_LOOKUP_FLAG_BUMP_ENVIRONMENT:X}u;"),
        ] {
            assert!(LAND_BINDINGS_WESL.contains(&constant), "{constant}");
        }
        let liquid_mask = format!("const LIQUID_LOOKUP_PAGE_INDEX_MASK: u32 = 0x{LAND_PAGE_LOOKUP_PAGE_INDEX_MASK:x}u;");
        assert!(EC_LIQUID_WESL.contains(&liquid_mask), "{liquid_mask}");
        // A slot is present with a width and a height, as `ec_liquid_slot` reads it.
        assert!(lookup_slot_has_extent([0, 0, 0, 64 | (64 << u16::BITS)]));
        assert!(!lookup_slot_has_extent([0, 0, 0, 64]));
        assert!(!lookup_slot_has_extent([0, 0, 0, 64 << u16::BITS]));
    }

    /// The land shaders find a lookup record's texel by the lookup's width, which they hold as a constant.
    #[test]
    fn the_land_shaders_hold_the_page_lookups_width() {
        let width = format!("const LAND_PAGE_LOOKUP_WIDTH: u32 = {LAND_PAGE_LOOKUP_WIDTH}u;");
        assert!(include_str!("../../../assets/shaders/world/land/land_bindings.wesl").contains(&width), "{width}");
    }

    /// The shader reads as many blurred copies as the pass makes.
    #[test]
    fn the_land_blur_reads_every_level() {
        let levels = format!("const LAND_BLUR_LEVELS: u32 = {}u;", uot_gpu_compute::tile_levels::TILE_LEVELS);
        assert!(include_str!("../../../assets/shaders/world/land/land_bindings.wesl").contains(&levels), "{levels}");
    }

    #[test]
    fn world_entry_points_discover_shader_dependencies() {
        // Bevy returns no imports when WESL parsing fails, e.g. an import after
        // a struct. Library-only composition cannot catch that entry-point bug.
        for (source, path) in [
            (include_str!("../../../assets/shaders/world/land/main.wesl"), "shaders/world/land/main.wesl"),
            (include_str!("../../../assets/shaders/world/art/main.wesl"), "shaders/world/art/main.wesl"),
            (include_str!("../../../assets/shaders/world/art/ground.wesl"), "shaders/world/art/ground.wesl"),
        ] {
            let shader = Shader::from_wesl(source, path);
            assert!(shader.imports.iter().any(|import| matches!(import,
                bevy::shader::ShaderImport::AssetPath(path) if path == "/shaders/world/projection")),
                "{path} did not parse/discover the shared projection");
        }
    }

    #[test]
    fn land_sampling_shader_composes() {
        let mut shader_cache = ShaderCache::<(), ()>::new((), validate_shader_module);
        let shader_id = |n: u128| AssetId::<Shader>::Uuid {
            uuid: Uuid::from_u128(n),
        };

        let shaders = [
            Shader::from_wesl(
                include_str!("../../../assets/shaders/world/uo_coords.wesl"),
                "shaders/world/uo_coords.wesl",
            ),
            Shader::from_wesl(
                include_str!("../../../assets/shaders/world/common_bindings.wesl"),
                "shaders/world/common_bindings.wesl",
            ),
            Shader::from_wesl(
                include_str!("../../../assets/shaders/world/land/land_bindings.wesl"),
                "shaders/world/land/land_bindings.wesl",
            ),
            Shader::from_wesl(
                include_str!("../../../assets/shaders/world/pixel_art_filters.wesl"),
                "shaders/world/pixel_art_filters.wesl",
            ),
            Shader::from_wesl(
                include_str!("../../../assets/shaders/world/client_filter.wesl"),
                "shaders/world/client_filter.wesl",
            ),
            Shader::from_wesl(
                include_str!("../../../assets/shaders/world/texture_data.wesl"),
                "shaders/world/texture_data.wesl",
            ),
            Shader::from_wesl(
                include_str!("../../../assets/shaders/world/ec_liquid.wesl"),
                "shaders/world/ec_liquid.wesl",
            ),
            Shader::from_wesl(
                include_str!("../../../assets/shaders/world/ec_item_liquid.wesl"),
                "shaders/world/ec_item_liquid.wesl",
            ),
            Shader::from_wesl(
                include_str!("../../../assets/shaders/world/ec_item_surface.wesl"),
                "shaders/world/ec_item_surface.wesl",
            ),
            Shader::from_wesl(
                include_str!("../../../assets/shaders/world/land/sampling.wesl"),
                "shaders/world/land/sampling.wesl",
            ),
            Shader::from_wesl(
                include_str!("../../../assets/shaders/world/land/atlas.wesl"),
                "shaders/world/land/atlas.wesl",
            ),
            Shader::from_wesl(
                include_str!("../../../assets/shaders/world/land/coverage.wesl"),
                "shaders/world/land/coverage.wesl",
            ),
            Shader::from_wesl(
                include_str!("../../../assets/shaders/world/land/liquid_bank.wesl"),
                "shaders/world/land/liquid_bank.wesl",
            ),
            Shader::from_wesl(
                include_str!("../../../assets/shaders/world/land/normals.wesl"),
                "shaders/world/land/normals.wesl",
            ),
            Shader::from_wesl(
                include_str!("../../../assets/shaders/world/land/lighting.wesl"),
                "shaders/world/land/lighting.wesl",
            ),
            Shader::from_wesl(
                include_str!("../../../assets/shaders/world/land/bump.wesl"),
                "shaders/world/land/bump.wesl",
            ),
        ];
        for (n, shader) in (1..).zip(shaders) {
            shader_cache.set_shader(shader_id(n), shader);
        }

        // WESL strips everything an entry point does not reach, so a library module
        // compiled on its own composes to nothing. Compose a minimal entry point that
        // calls the sampling functions used by `land/main.wesl` instead.
        let root_id = shader_id(0);
        shader_cache.set_shader(
            root_id,
            Shader::from_wesl(
                r#"
import package::shaders::world::land::land_bindings::{TileUniform, land_page_atlas, land_page_lookup, tex_small_sampler};
import package::shaders::world::ec_liquid::{sample_ec_liquid, ec_liquid_reflection_uv, ec_liquid_world_uv};
import package::shaders::world::ec_item_liquid::apply_ec_item_liquid;
import package::shaders::world::ec_item_surface::apply_ec_item_surface;
import package::shaders::world::land::coverage::{ec_terrain_cache, ec_cache_layer, ec_layer_tile};
import package::shaders::world::land::liquid_bank::{ec_liquid_bank, ec_bank_vertex};
import package::shaders::world::land::normals::client_vertex_terrain_shade;
import package::shaders::world::land::bump::{land_derived_bump_tilt, land_bump_light_ratio};
import package::shaders::world::land::sampling::{
    LandGradients, apply_sharpening, blurred_albedo, classic_land_art_is_present,
    sample_classic_land_art, sample_ec_material_albedo,
    sample_ec_bump_environment, sample_tile_albedo,
};

@fragment
fn fragment() -> @location(0) vec4<f32> {
    let cache = ec_terrain_cache(vec2<f32>(0.0));
    var tile = ec_layer_tile(ec_cache_layer(cache, 0u).material, 0.0);
    tile.tile_height = ec_bank_vertex(vec2<i32>(0), tile).y;
    let bank = ec_liquid_bank(vec3<f32>(0.0), tile, 0u, 1.0);
    tile.tile_height += bank.weight;
    let gradients = LandGradients(vec2<f32>(0.01, 0.0), vec2<f32>(0.0, 0.01));
    let uv = vec2<f32>(0.0);
    var color = sample_tile_albedo(uv, tile, gradients) + sample_ec_material_albedo(uv, tile, gradients, 0.0);
    color = blurred_albedo(apply_sharpening(color, uv, tile, 0.0, uv, gradients), uv, tile, 0.0, 1.0, uv, gradients);
    if (classic_land_art_is_present(0u)) {
        color += sample_classic_land_art(uv, 0u);
    }
    let normal = vec4<f32>(0.0, 1.0, 0.0, 1.0);
    color *= client_vertex_terrain_shade(vec3<f32>(0.5), normal.xyz);
    let bumped = normalize(normal.xyz + land_derived_bump_tilt(uv, tile, gradients));
    color *= land_bump_light_ratio(normal.xyz, bumped, vec3<f32>(0.0, 1.0, 0.0), true);
    let reflection_uv = ec_liquid_reflection_uv(vec3<f32>(0.0, 0.0, -1.0));
    color += sample_ec_bump_environment(tile.texture_payload, uv, reflection_uv);
    color += sample_ec_liquid(land_page_atlas, land_page_lookup, tex_small_sampler,
        0u, uv, ec_liquid_world_uv(uv), reflection_uv, 0.0, true, true, 0.0).rgb;
    let liquid = apply_ec_item_liquid(vec4<f32>(color, normal.w),
        land_page_atlas, land_page_lookup, tex_small_sampler, 6038u,
        uv, uv, 0.0, true, true, vec2<f32>(0.0));
    return apply_ec_item_surface(liquid, land_page_atlas, land_page_lookup, tex_small_sampler,
        vec4<u32>(0u), uv, uv, true, true);
}
"#,
                "shaders/test/land_sampling_root.wesl",
            ),
        );
        // The land modules read the pipeline key, which the land material compiles in (mesh_material.rs).
        let key = crate::render::terrain::mesh_material::LandMaterialKey::from_effects(&Default::default());
        shader_cache.get(0, root_id, &key.shader_defs()).unwrap();
    }
}
