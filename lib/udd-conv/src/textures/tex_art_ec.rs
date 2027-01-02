//! Build-time and runtime support for `tex_art_ec.uddp`.
//!
//! Sources EC item/static visuals from tileart-owned references: the block-0 (`WorldArt`,
//! `Texture.uop`) image `ArtData::ec_texture` names. That is the KR art; the official client
//! draws it only for items flagged `UseNewArt` (`TileMetaItemTile::uses_new_art`). An item without
//! a block-0 image gets no slot: its Classic art comes from `tex_art_cc.uddp`. The EC legacy-art set
//! (block 1, `LegacyTexture.uop`) is not converted. After the art ids' slots come those of painted pictures for items
//! the client shows by a particle effect alone (`crate::textures::effect_stand_ins`).
//! Package layout:
//! - `pages/{page_index}.rgba8888` or `pages/{page_index}.bc7`: atlas page payloads.
//! - `metadata/pages.bin`: page table with atlas dimensions, occupancy and pixel format.
//! - `metadata/slots.bin`: sparse slot table with one record per art_id, then one per stand-in for an effect.
//! - `metadata/sprite_geometry.json`: per-owner selected source, scales and original windows.
//!
//! This module deliberately separates three concerns:
//! - source selection: decide which EC tileart definitions are actually static art
//!   and which source texture each static should resolve to.
//! - atlas packing: deduplicate identical source textures, pack the decoded images,
//!   then alias repeated slots back to the canonical packed rectangle.
//! - runtime loading: expose a page table and sparse slot table that the renderer
//!   can query without needing to understand any of the original EC source files.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::progress::{ProgressBar, ProgressStyle};
use log::info;
use rayon::prelude::*;
use udd_assets::tilemeta::EcMaterialStableRole;
use udd_assets::tilemeta::TILEMETA_ITEM_TEXTURE_FLAG_PRIMARY_SELECTED;

use byteorder::{LittleEndian, ReadBytesExt, WriteBytesExt};
use color_eyre::eyre::{self, ContextCompat, WrapErr};
use guillotiere::{size2, AtlasAllocator};

use crate::atlas::bc_encode_device::on_bc7_devices;
use crate::bc7::{
    encode_for_vram_with_bc7_rdo_options_and_stage_progress, Bc7RdoOptions, Bc7ProgressStage,
    preferred_bc7_encoder_backend, ImageExtent, RawImageFormat, VramTextureEncoding,
};
use crate::{
    texture_atlas_packing_mode, AtlasPackingMode, extrude_rgba_rect_edges, merge_unplaced_tiles,
    resolve_packing_axis,
};
use crate::package_progress::{
    atlas_payload_finish_message, atlas_payload_progress_message, AssetTaskProgress,
    AssetProgressReporter, AssetTaskProgressStage,
    build_and_write_package_with_progress,
};
use crate::page_compression::{atlas_page_compression, BC7_PAGE_COMPRESSION};
use crate::rgba_bounds::nonzero_alpha_bounds_in_rect;
use crate::source_paths::{find_first_existing_file, source_path_label};
use crate::textures::effect_stand_ins::{effect_stand_ins, stand_in_window};
use crate::textures::stand_in_repair::{self, Picture};
use udd_assets::common::EcOverlayTable;
use udd_assets::tex_art_cc::{page_entry_path, PagePixelFormat};
use udd_assets::tex_art_ec::{
    TexArtEcCropAdjustment, TexArtEcPageRecord, TexArtEcSlotRecord, MISSING_PAGE_INDEX,
    MISSING_PAGE_TILE_INDEX, PAGE_MANIFEST_ENTRY_PATH, PAGE_MANIFEST_MAGIC, SLOT_FLAG_LAND, SLOT_FLAG_PRESENT,
    SLOT_FLAG_STATIC, SLOT_MANIFEST_ENTRY_PATH, SLOT_MANIFEST_MAGIC,
    SPRITE_GEOMETRY_ENTRY_PATH, TEX_ART_EC_EQUIVALENTS_MAGIC, TEX_ART_EC_ITEM_SLOTS, TEX_ART_EC_METADATA_VERSION,
    TexArtEcSpriteGeometry,
};
use udd_container::xxh64_virtual_path;
use udd_container::{
    AddFileRequest, AddOwnedFileRequest, CompressionFlag, DataType, LookupMode, UddpBuilder,
};
use uocf::enhanced::{
    animation_definition::ANIMATION_DEFINITION_UOP_NAME,
    terrain_definition::TerrainDefinitionPackage,
    textures::{TextureFile, Textures},
    tile_database::{ArtDefinition, ArtSpriteDescriptor},
    tileart::{ArtData, ArtTexture, TaeFlag, TileType},
};

use crate::upscale::{apply_upscale_passes, UpscaleFilter, UpscalePass};
use crate::upscale_profile::{UpscaleImageType, UpscaleProfile, UpscaleTarget};
use crate::tex_art_cc::upscale_algorithm_code;

const LEGACY_TEXTURE_UOP_NAME: &str = "LegacyTexture.uop";

/// The art pages' default size. The renderer keeps whole pages resident, and a scene draws sprites from most pages,
/// so smaller pages make what stays resident follow the scene: 1024x1024 pages took the frame benchmark's Kingdom
/// Reborn walk in Britain from 432 MB of sprite atlases to 248 MB, its spill into system memory away, at no cost in
/// frame time, for 2-3% more page area.
pub const DEFAULT_ATLAS_PAGE_WIDTH: u32 = 1024;
pub const DEFAULT_ATLAS_PAGE_HEIGHT: u32 = 1024;
pub const DEFAULT_ATLAS_GUTTER: u16 = 1;
/// Art ids the slot table covers: every id tileart can give.
pub const TEX_ART_EC_SLOT_COUNT: u32 = TEX_ART_EC_ITEM_SLOTS;

pub struct TexArtEcAtlasOptions {
    pub atlas_width: u32,
    pub atlas_height: u32,
    pub gutter: u16,
    pub compression: CompressionFlag,
    pub upscale: UpscaleFilter,
    pub upscale_passes: Vec<UpscalePass>,
    pub upscale_profile: Option<Arc<UpscaleProfile>>,
    pub pixel_format: PagePixelFormat,
    pub bc7_rdo_lambda: f32,
    pub bc7_rdo_lookback_blocks: usize,
}

impl Default for TexArtEcAtlasOptions {
    fn default() -> Self {
        Self {
            atlas_width: DEFAULT_ATLAS_PAGE_WIDTH,
            atlas_height: DEFAULT_ATLAS_PAGE_HEIGHT,
            gutter: DEFAULT_ATLAS_GUTTER,
            compression: BC7_PAGE_COMPRESSION,
            upscale: UpscaleFilter::default(),
            upscale_passes: Vec::new(),
            upscale_profile: None,
            pixel_format: PagePixelFormat::Bc7,
            bc7_rdo_lambda: crate::bc7::NO_BC7_RDO_LAMBDA,
            bc7_rdo_lookback_blocks: crate::bc7::DEFAULT_BC7_RDO_LOOKBACK_BLOCKS,
        }
    }
}

fn art_upscale_passes(options: &TexArtEcAtlasOptions) -> Vec<UpscalePass> {
    if options.upscale_passes.is_empty() {
        vec![UpscalePass::from(options.upscale)]
    } else {
        options.upscale_passes.clone()
    }
}

fn art_upscale_passes_for(options: &TexArtEcAtlasOptions, image_type: UpscaleImageType, art_id: u32) -> Vec<UpscalePass> {
    let fallback = art_upscale_passes(options);
    options
        .upscale_profile
        .as_ref()
        .map(|profile| profile.passes_for(UpscaleTarget::new(image_type, art_id), &fallback))
        .unwrap_or(fallback)
}

fn packing_mode_repr(mode: AtlasPackingMode) -> u8 {
    match mode {
        AtlasPackingMode::MaximumPacking => 0,
        AtlasPackingMode::Bc7Oriented => 1,
    }
}

fn effective_packing_mode(options: &TexArtEcAtlasOptions) -> AtlasPackingMode {
    texture_atlas_packing_mode(options.pixel_format)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TexArtEcBuildSummary {
    pub slot_count: u32,
    pub populated_slot_count: u32,
    pub page_count: u32,
    pub atlas_width: u32,
    pub atlas_height: u32,
    pub cropped_slot_count: u32,
    /// The alpha trim of each art id packed from its `Texture.uop` texture, by art id
    /// ([`build_crop_adjustment_lookup`]), for `tilemeta.uddp`'s EC sampling starts.
    pub ec_crop_adjustments: Vec<Option<TexArtEcCropAdjustment>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SourceClipRect {
    pub left: u16,
    pub top: u16,
    pub right: u16,
    pub bottom: u16,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtTileKind {
    Land,
    Static,
}

impl ArtTileKind {
    fn slot_flags(self) -> u16 {
        match self {
            Self::Land => SLOT_FLAG_PRESENT | SLOT_FLAG_LAND,
            Self::Static => SLOT_FLAG_PRESENT | SLOT_FLAG_STATIC,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DecodedArtTile {
    pub art_id: u32,
    pub kind: ArtTileKind,
    pub width: u16,
    pub height: u16,
    pub upscale_factor: u16,
    pub upscale_algorithm: u16,
    pub draw_offset_x: i16,
    pub draw_offset_y: i16,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone)]
struct PreparedArtDecodeGroup {
    canonical_art_id: u32,
    kind: ArtTileKind,
    source: TextureSourceKey,
    texture_bounds: ArtTexture,
    file: Arc<TextureFile>,
    alias_art_ids: Vec<(u32, i16, i16)>,
}

#[derive(Debug)]
struct DecodedSourceTexture {
    width: u16,
    height: u16,
    rgba: Arc<[u8]>,
}

#[derive(Debug, Clone)]
struct DecodedArtDecodeGroup {
    canonical_art_id: u32,
    kind: ArtTileKind,
    width: u16,
    height: u16,
    upscale_factor: u16,
    upscale_algorithm: u16,
    draw_offset_x: i16,
    draw_offset_y: i16,
    rgba: Vec<u8>,
    source: TextureSourceKey,
    crop_adjustment: TexArtEcCropAdjustment,
    alias_art_ids: Vec<(u32, i16, i16)>,
}

/// The source image of a packed slot: a block-0 `WorldArt` texture id in `Texture.uop`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextureSourceKey {
    World(u32),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct RequestedSourceWindow {
    pub start_x: i32,
    pub start_y: i32,
    pub end_x: i32,
    pub end_y: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CanonicalTileKey {
    pub source: TextureSourceKey,
    pub window: Option<SourceClipRect>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RenderedTileKey {
    pub width: u16,
    pub height: u16,
    pub rgba_len: usize,
    pub rgba_hash: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedTileCanonical {
    pub art_id: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotAlias {
    pub art_id: u32,
    pub canonical_art_id: u32,
    pub draw_offset_x: i16,
    pub draw_offset_y: i16,
}

pub struct TexArtEcLoadedSources {
    pub tileart_path: PathBuf,
    pub terrain_definition_path: PathBuf,
    pub stringdict_path: PathBuf,
    pub texture_uop_path: PathBuf,
    /// The two files only `effect_stand_ins` reads, absent in a folder without them.
    pub animation_definition_path: Option<PathBuf>,
    pub legacy_texture_uop_path: Option<PathBuf>,
    pub terrain_definition: TerrainDefinitionPackage,
    pub terrain_source_texture_ids: HashSet<u32>,
    pub art_definition: ArtDefinition,
    pub world_textures: Textures,
}

impl TexArtEcLoadedSources {
    pub fn terrain_definition(&self) -> &TerrainDefinitionPackage {
        &self.terrain_definition
    }
}

#[derive(Debug, Clone)]
pub struct PlacedTile {
    pub art_id: u32,
    pub kind: ArtTileKind,
    pub page_tile_index: u16,
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
    pub upscale_factor: u16,
    pub upscale_algorithm: u16,
    pub draw_offset_x: i16,
    pub draw_offset_y: i16,
}

#[derive(Debug, Clone)]
pub struct BuiltPage {
    pub record: TexArtEcPageRecord,
    /// Raw RGBA8888 pixels produced by the guillotiere packer.
    pub pixels: Vec<u8>,
    pub placed_tiles: Vec<PlacedTile>,
}

fn find_string_dictionary_path(source_dirs: &[PathBuf]) -> Option<PathBuf> {
    find_first_existing_file(source_dirs, &["string_dictionary.uop"])
}

fn source_file_label(path: &Path) -> String {
    path.parent()
        .map(|parent| source_path_label(parent, path))
        .unwrap_or_else(|| path.display().to_string())
}

pub fn convert_tex_art_ec_uop_to_tex_art_ec_uddp(
    client_dir: &Path,
    out_file: &Path,
    options: &TexArtEcAtlasOptions,
) -> eyre::Result<TexArtEcBuildSummary> {
    convert_tex_art_ec_uop_to_tex_art_ec_uddp_from_sources(&[client_dir.to_path_buf()], out_file, options)
}

pub fn convert_tex_art_ec_uop_to_tex_art_ec_uddp_from_sources(
    source_dirs: &[PathBuf],
    out_file: &Path,
    options: &TexArtEcAtlasOptions,
) -> eyre::Result<TexArtEcBuildSummary> {
    convert_tex_art_ec_uop_to_tex_art_ec_uddp_from_sources_with_progress(
        source_dirs,
        out_file,
        options,
        |_| {},
        |_| {},
    )
}

pub fn convert_tex_art_ec_uop_to_tex_art_ec_uddp_from_sources_with_progress(
    source_dirs: &[PathBuf],
    out_file: &Path,
    options: &TexArtEcAtlasOptions,
    payload_progress: impl Fn(AssetTaskProgress) + Sync,
    package_progress: impl FnMut(udd_container::BuildProgress),
) -> eyre::Result<TexArtEcBuildSummary> {
    let sources = load_tex_art_ec_sources(source_dirs)?;

    convert_tex_art_ec_uop_to_tex_art_ec_uddp_from_loaded_sources_with_progress(
        &sources,
        out_file,
        options,
        payload_progress,
        package_progress,
    )
}

pub fn convert_tex_art_ec_uop_to_tex_art_ec_uddp_from_loaded_sources(
    sources: &TexArtEcLoadedSources,
    out_file: &Path,
    options: &TexArtEcAtlasOptions,
) -> eyre::Result<TexArtEcBuildSummary> {
    convert_tex_art_ec_uop_to_tex_art_ec_uddp_from_loaded_sources_with_progress(
        sources,
        out_file,
        options,
        |_| {},
        |_| {},
    )
}

pub fn convert_tex_art_ec_uop_to_tex_art_ec_uddp_from_loaded_sources_with_progress(
    sources: &TexArtEcLoadedSources,
    out_file: &Path,
    options: &TexArtEcAtlasOptions,
    payload_progress: impl Fn(AssetTaskProgress) + Sync,
    package_progress: impl FnMut(udd_container::BuildProgress),
) -> eyre::Result<TexArtEcBuildSummary> {
    convert_loaded_sources(sources, out_file, options, None, payload_progress, package_progress)
}

/// Packs an overlay (`udd_assets::tex_art_ec::TEX_ART_EC_EQUIVALENTS_MAGIC`): the items of `sources`, whose art
/// definition holds only the items its client draws differently from the base client, and `overlay`, the art ids
/// left to the base package and that package's hash.
pub fn convert_tex_art_ec_overlay_from_loaded_sources(
    sources: &TexArtEcLoadedSources,
    out_file: &Path,
    options: &TexArtEcAtlasOptions,
    overlay: &EcOverlayTable,
) -> eyre::Result<TexArtEcBuildSummary> {
    convert_loaded_sources(sources, out_file, options, Some(overlay), |_| {}, |_| {})
}

fn convert_loaded_sources(
    sources: &TexArtEcLoadedSources,
    out_file: &Path,
    options: &TexArtEcAtlasOptions,
    overlay: Option<&EcOverlayTable>,
    payload_progress: impl Fn(AssetTaskProgress) + Sync,
    mut package_progress: impl FnMut(udd_container::BuildProgress),
) -> eyre::Result<TexArtEcBuildSummary> {
    let payload_progress_reporter = AssetProgressReporter::new(payload_progress);
    let payload_progress = |progress| payload_progress_reporter.report(progress);
    validate_options(options)?;

    if overlay.is_none() {
        info!("Converting EC Art from Texture.uop to {}", out_file.display());
    }
    log::debug!(target: crate::VERBOSE_PACKAGING_TARGET,
        "Using tileart.uop: {}", source_file_label(&sources.tileart_path));
    log::debug!(target: crate::VERBOSE_PACKAGING_TARGET,
        "Using TerrainDefinition.uop: {}",
        source_file_label(&sources.terrain_definition_path)
    );
    log::debug!(target: crate::VERBOSE_PACKAGING_TARGET,
        "Using string dictionary: {}",
        source_file_label(&sources.stringdict_path)
    );
    log::debug!(target: crate::VERBOSE_PACKAGING_TARGET,
        "Using Texture.uop: {}", source_file_label(&sources.texture_uop_path));

    // An overlay leaves them to its base, whose client has the same pictures.
    let mut stand_ins = if overlay.is_none() { effect_stand_ins(sources)? } else { Vec::new() };
    let slot_count = TEX_ART_EC_SLOT_COUNT + stand_ins.len() as u32;
    let (mut decoded_tiles, mut aliases, crop_adjustments, ec_crop_adjustments) = decode_present_tiles(
        &sources.art_definition,
        &sources.terrain_source_texture_ids,
        &sources.world_textures,
        options,
        &payload_progress,
    )?;
    let (stand_in_tiles, stand_in_aliases) = decode_stand_ins(&mut stand_ins, &sources.world_textures, options)?;
    decoded_tiles.extend(stand_in_tiles);
    aliases.extend(stand_in_aliases);

    let (pages, mut slot_records) =
        pack_tiles_into_pages(decoded_tiles, slot_count, options, &payload_progress)?;
    apply_slot_aliases(&mut slot_records, &aliases)?;
    let populated_slot_count = slot_records.iter().filter(|slot| slot.is_present()).count() as u32;
    let page_manifest = serialize_page_manifest(&pages, options)?;
    let slot_manifest = serialize_slot_manifest(&slot_records, options)?;
    let (item_slots, _) = slot_records.split_at(TEX_ART_EC_SLOT_COUNT as usize);
    let mut sprite_geometry = build_sprite_geometry(item_slots, &sources.art_definition)?;
    sprite_geometry.extend((TEX_ART_EC_SLOT_COUNT..).zip(stand_ins));
    let geometry_manifest = serde_json::to_vec(&sprite_geometry)?;

    let mut package = UddpBuilder::new(LookupMode::VirtualPathHash);
    package.add_file(AddFileRequest {
        data_type: DataType::Metadata as u8,
        compression: CompressionFlag::ZstdNoDict,
        width: 0,
        height: 0,
        virtual_path: Some(PAGE_MANIFEST_ENTRY_PATH),
        path_hash64: None,
        id: None,
        data: &page_manifest,
    })?;
    package.add_file(AddFileRequest {
        data_type: DataType::Metadata as u8,
        compression: CompressionFlag::ZstdNoDict,
        width: 0,
        height: 0,
        virtual_path: Some(SLOT_MANIFEST_ENTRY_PATH),
        path_hash64: None,
        id: None,
        data: &slot_manifest,
    })?;

    package.add_file(AddFileRequest {
        data_type: DataType::Metadata as u8, compression: CompressionFlag::ZstdNoDict,
        width: 0, height: 0, virtual_path: Some(SPRITE_GEOMETRY_ENTRY_PATH),
        path_hash64: None, id: None, data: &geometry_manifest,
    })?;
    if let Some((path, data)) = overlay.map(|table| table.encode(TEX_ART_EC_EQUIVALENTS_MAGIC, TEX_ART_EC_METADATA_VERSION)) {
        package.add_file(AddFileRequest {
            data_type: DataType::Metadata as u8, compression: CompressionFlag::ZstdNoDict,
            width: 0, height: 0, virtual_path: Some(path),
            path_hash64: None, id: None, data: &data,
        })?;
    }

    // Determine the final pixel format and encoding for atlas pages.
    let use_bc7 = options.pixel_format == PagePixelFormat::Bc7;

    let (encoding, pixel_format) = if use_bc7 {
        (
            VramTextureEncoding::Bc7(preferred_bc7_encoder_backend()),
            PagePixelFormat::Bc7,
        )
    } else {
        (
            VramTextureEncoding::Rgba8UnormSrgb,
            PagePixelFormat::Rgba8888,
        )
    };

    let compression = options.compression;

    let bc7_extent = if use_bc7 {
        Some(ImageExtent::new(options.atlas_width, options.atlas_height)
            .map_err(|e| eyre::eyre!("{e}"))?)
    } else {
        None
    };
    let progress_message = atlas_payload_progress_message(
        "EC art atlas pages",
        use_bc7,
        compression,
        options.bc7_rdo_lambda,
    );

    let progress_len = if let Some(extent) = bc7_extent {
        pages.len() as u64 * extent.blocks_wide() as u64 * extent.blocks_high() as u64
    } else {
        pages.len() as u64
    };
    let pb = ProgressBar::new(progress_len);
    pb.set_style(ProgressStyle::default_bar()
        .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} {msg} ({eta})")
        .unwrap()
        .progress_chars("#>-"));
    pb.set_message(progress_message);

    let page_count = pages.len() as u32;
    let encoded_pages = if use_bc7 {
        let extent = bc7_extent.expect("BC7 extent is initialized when BC7 output is selected");
        payload_progress(AssetTaskProgress {
            stage: AssetTaskProgressStage::EncodingBc7,
            completed: 0,
            total: progress_len,
        });
        let encode_completed = AtomicU64::new(0);
        let rdo_enabled =
            options.bc7_rdo_lambda.is_finite() && options.bc7_rdo_lambda > f32::EPSILON;
        let rdo_completed = AtomicU64::new(0);
        let rdo_pb = if rdo_enabled {
            payload_progress(AssetTaskProgress {
                stage: AssetTaskProgressStage::ApplyingRdo,
                completed: 0,
                total: progress_len,
            });
            let rdo_pb = ProgressBar::new(progress_len);
            rdo_pb.set_style(ProgressStyle::default_bar()
                .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} applying BC7 RDO to EC art atlas pages ({eta})")
                .unwrap()
                .progress_chars("#>-"));
            Some(rdo_pb)
        } else {
            None
        };
        let report_bc7_progress = |stage: Bc7ProgressStage, units: usize| {
            let units = units as u64;
            match stage {
                Bc7ProgressStage::Encode => {
                    pb.inc(units);
                    let completed = encode_completed
                        .fetch_add(units, Ordering::Relaxed)
                        .saturating_add(units)
                        .min(progress_len);
                    payload_progress(AssetTaskProgress {
                        stage: AssetTaskProgressStage::EncodingBc7,
                        completed,
                        total: progress_len,
                    });
                }
                Bc7ProgressStage::Rdo => {
                    if let Some(rdo_pb) = &rdo_pb {
                        rdo_pb.inc(units);
                    }
                    let completed = rdo_completed
                        .fetch_add(units, Ordering::Relaxed)
                        .saturating_add(units)
                        .min(progress_len);
                    payload_progress(AssetTaskProgress {
                        stage: AssetTaskProgressStage::ApplyingRdo,
                        completed,
                        total: progress_len,
                    });
                }
            }
        };
        let encoded_pages = pages
            .par_iter()
            .map(|page| {
                let page_path = page_entry_path(page.record.page_index, pixel_format);
                let encoded =
                    encode_for_vram_with_bc7_rdo_options_and_stage_progress(
                        &page.pixels,
                        extent,
                        RawImageFormat::Rgba8888,
                        encoding,
                        &on_bc7_devices(Bc7RdoOptions::new(options.bc7_rdo_lambda, options.bc7_rdo_lookback_blocks)),
                        report_bc7_progress,
                    )
                        .map_err(|e| {
                            eyre::eyre!("BC7 encode page {}: {e}", page.record.page_index)
                        })?
                        .into_bytes()
                        .to_vec();
                Ok((
                    page_path,
                    encoded,
                    options.atlas_width,
                    options.atlas_height,
                ))
            })
            .collect::<Vec<eyre::Result<(String, Vec<u8>, u32, u32)>>>();

        let mut resolved = Vec::with_capacity(encoded_pages.len());
        for page in encoded_pages {
            resolved.push(page?);
        }
        if let Some(rdo_pb) = rdo_pb {
            rdo_pb.finish_with_message("BC7 RDO applied to EC art atlas pages");
        }
        resolved
    } else {
        payload_progress(AssetTaskProgress {
            stage: AssetTaskProgressStage::RegisteringPages,
            completed: 0,
            total: progress_len,
        });
        let payload_completed = AtomicU64::new(0);
        pages
            .into_iter()
            .map(|page| {
                pb.inc(1);
                let completed = payload_completed
                    .fetch_add(1, Ordering::Relaxed)
                    .saturating_add(1)
                    .min(progress_len);
                payload_progress(AssetTaskProgress {
                    stage: AssetTaskProgressStage::RegisteringPages,
                    completed,
                    total: progress_len,
                });
                let record = page.record;
                (
                    page_entry_path(record.page_index, pixel_format),
                    crop_rgba_page_owned(
                        page.pixels,
                        options.atlas_width,
                        record.used_width,
                        record.used_height,
                    ),
                    record.used_width,
                    record.used_height,
                )
            })
            .collect()
    };

    for (page_path, encoded, width, height) in encoded_pages {
        package.add_owned_file(AddOwnedFileRequest {
            data_type: DataType::Texture as u8,
            compression: atlas_page_compression(compression, pixel_format, width),
            width,
            height,
            virtual_path: Some(page_path),
            path_hash64: None,
            id: None,
            data: encoded,
        })?;
    }
    pb.finish_with_message(atlas_payload_finish_message(
        "EC art atlas pages",
        use_bc7,
        compression,
        options.bc7_rdo_lambda,
    ));
    payload_progress(AssetTaskProgress {
        stage: if use_bc7 && options.bc7_rdo_lambda.is_finite() && options.bc7_rdo_lambda > f32::EPSILON {
            AssetTaskProgressStage::ApplyingRdo
        } else if use_bc7 {
            AssetTaskProgressStage::EncodingBc7
        } else {
            AssetTaskProgressStage::RegisteringPages
        },
        completed: progress_len,
        total: progress_len,
    });

    build_and_write_package_with_progress(package, out_file, &mut package_progress)?;

    Ok(TexArtEcBuildSummary {
        slot_count,
        populated_slot_count,
        page_count,
        atlas_width: options.atlas_width,
        atlas_height: options.atlas_height,
        cropped_slot_count: crop_adjustments
            .values()
            .filter(|adjustment| **adjustment != TexArtEcCropAdjustment::default())
            .count() as u32,
        ec_crop_adjustments: build_crop_adjustment_lookup(TEX_ART_EC_SLOT_COUNT, &ec_crop_adjustments),
    })
}

/// The alpha trim of each art id packed from its `Texture.uop` texture, by art id, as the EC art packer
/// records it ([`TexArtEcBuildSummary::ec_crop_adjustments`]), without building the atlas.
pub fn compute_tex_art_ec_crop_adjustments_from_sources(
    source_dirs: &[PathBuf],
) -> eyre::Result<Vec<Option<TexArtEcCropAdjustment>>> {
    let sources = load_tex_art_ec_sources(source_dirs)?;
    compute_tex_art_ec_crop_adjustments_from_loaded_sources(&sources)
}

/// [`compute_tex_art_ec_crop_adjustments_from_sources`] from sources already loaded.
pub fn compute_tex_art_ec_crop_adjustments_from_loaded_sources(
    sources: &TexArtEcLoadedSources,
) -> eyre::Result<Vec<Option<TexArtEcCropAdjustment>>> {
    let (_decoded_tiles, _aliases, _canonical_adjustments, ec_crop_adjustments) = decode_present_tiles(
        &sources.art_definition,
        &sources.terrain_source_texture_ids,
        &sources.world_textures,
        &TexArtEcAtlasOptions::default(),
        &|_| {},
    )?;
    Ok(build_crop_adjustment_lookup(TEX_ART_EC_SLOT_COUNT, &ec_crop_adjustments))
}

pub fn load_tex_art_ec_sources(source_dirs: &[PathBuf]) -> eyre::Result<TexArtEcLoadedSources> {
    let tileart_path = find_first_existing_file(source_dirs, &["tileart.uop"])
        .ok_or_else(|| eyre::eyre!("missing required file: tileart.uop"))?;
    let terrain_definition_path = find_first_existing_file(source_dirs, &["TerrainDefinition.uop"])
        .ok_or_else(|| eyre::eyre!("missing required file: TerrainDefinition.uop"))?;
    let stringdict_path = find_string_dictionary_path(source_dirs)
        .ok_or_else(|| eyre::eyre!("missing string_dictionary.uop"))?;
    let texture_uop_path = find_first_existing_file(source_dirs, &["Texture.uop"])
        .ok_or_else(|| eyre::eyre!("missing required file: Texture.uop"))?;
    let world_textures = Textures::new(&texture_uop_path, None, None)
        .wrap_err_with(|| format!("load {}", texture_uop_path.display()))?;

    let art_definition = ArtDefinition::load(&tileart_path, &stringdict_path)
        .wrap_err("load tileart-driven art definition")?;
    let terrain_definition = TerrainDefinitionPackage::load(&terrain_definition_path)
        .wrap_err("load TerrainDefinition.uop")?;
    let terrain_source_texture_ids = terrain_definition
        .land_source_texture_ids()
        .into_iter()
        .collect();

    Ok(TexArtEcLoadedSources {
        tileart_path,
        terrain_definition_path,
        stringdict_path,
        texture_uop_path,
        animation_definition_path: find_first_existing_file(source_dirs, &[ANIMATION_DEFINITION_UOP_NAME]),
        legacy_texture_uop_path: find_first_existing_file(source_dirs, &[LEGACY_TEXTURE_UOP_NAME]),
        terrain_definition,
        terrain_source_texture_ids,
        art_definition,
        world_textures,
    })
}

fn validate_options(options: &TexArtEcAtlasOptions) -> eyre::Result<()> {
    if options.atlas_width == 0 || options.atlas_height == 0 {
        eyre::bail!("atlas dimensions must be greater than zero");
    }
    if options.atlas_width > u16::MAX as u32 || options.atlas_height > u16::MAX as u32 {
        eyre::bail!("atlas dimensions must fit into metadata u16 fields");
    }
    Ok(())
}

fn adjusted_draw_offset(
    art_id: u32,
    texture: &ArtTexture,
    adjustment: TexArtEcCropAdjustment,
) -> eyre::Result<(i16, i16)> {
    adjusted_draw_offset_values(art_id, texture.offset_x, texture.offset_y, adjustment)
}

fn adjusted_draw_offset_values(
    art_id: u32,
    offset_x: i32,
    offset_y: i32,
    adjustment: TexArtEcCropAdjustment,
) -> eyre::Result<(i16, i16)> {
    let adjusted_x = offset_x + i32::from(adjustment.trim_left);
    let adjusted_y = offset_y - i32::from(adjustment.trim_bottom);
    Ok((
        i16::try_from(adjusted_x).map_err(|_| {
            eyre::eyre!("art {art_id} adjusted EC offset_x {adjusted_x} does not fit in i16")
        })?,
        i16::try_from(adjusted_y).map_err(|_| {
            eyre::eyre!("art {art_id} adjusted EC offset_y {adjusted_y} does not fit in i16")
        })?,
    ))
}

/// The block-0 `WorldArt` image of an item, if tileart names one.
fn selected_art_source(art: &ArtData) -> Option<(TextureSourceKey, &ArtTexture)> {
    art.ec_texture.as_ref().map(|texture| (TextureSourceKey::World(texture.texture_id), texture))
}

/// The texels of `texture` an item's slot is cut from (`normalized_source_clip_rect` of it), from its record's window.
pub(crate) fn selected_art_window(art: &ArtData, texture: &ArtTexture) -> ArtTexture {
    let mut window = texture.clone();
    // The original ordinary world-art descriptor includes both end pixels.
    // Material/camera quads have a different window contract; retain their
    // current full-image/empty-window handling rather than clipping them here.
    if art_tile_kind_for_tileart(art.tile_type, art.flags) == ArtTileKind::Static
        && window.end_x > window.start_x && window.end_y > window.start_y {
        window.end_x = window.end_x.saturating_add(1);
        window.end_y = window.end_y.saturating_add(1);
    }
    window
}

/// The largest share of a borrowed world-art image's alpha that an item's copied window may leave out and still get a
/// slot ([`copied_window_cut_share`]): the share above which `docs/client_research/world-art-windows` counts a window as
/// cutting the figure. Of the Enhanced items it applies to, the four glow pieces 0xA1FE-0xA201 (the lantern 2597) leave
/// out nothing and keep theirs; the ship 0xA432/0xA440 (15996, 30.6 %) and the orchid 0xA645-0xA648 (Campion Flowers
/// 3209, 52.9 %) get none. Without Kingdom Reborn's windows (`crate::kr_items::adopt_kr_world_windows`) so do six
/// whose Kingdom Reborn records have their own (0x25A6, 0x25F8-0x25FC, 9.5 to 23 %).
pub const COPIED_WINDOW_MAX_CUT_SHARE: f32 = 0.02;

/// The share of the alpha of `file`, the world-art image of `art` (the item `art_id`), that `window`
/// ([`selected_art_window`]) leaves out, for an item whose window no client reads ([`has_unread_copied_window`]).
/// `None` for the other items and for an image without alpha.
fn copied_window_cut_share(art_id: u16, art: &ArtData, descriptor: Option<&ArtSpriteDescriptor>, window: &ArtTexture,
    file: &TextureFile) -> eyre::Result<Option<f32>> {
    if !has_unread_copied_window(art_id, art, descriptor) {
        return Ok(None);
    }
    let rgba = file.decode_to_rgba8().wrap_err_with(|| format!("decode the world art of item {art_id:#06x}"))?;
    Ok(alpha_share_outside(rgba.width() as u16, rgba.height() as u16, rgba.as_raw(), window))
}

/// Whether the sprite `art` (the item `art_id`) has a world-art window no client reads: it borrows another item's image
/// (its block-0 texture is not its own id), its enhanced window is a copy of its legacy window, and it lacks
/// `UseNewArt`, so the Enhanced Client draws its legacy art instead (`docs/client_research/world-art-windows`).
fn has_unread_copied_window(art_id: u16, art: &ArtData, descriptor: Option<&ArtSpriteDescriptor>) -> bool {
    art.ec_texture.as_ref().is_some_and(|texture| texture.texture_id != u32::from(art_id))
        && descriptor.is_some_and(|descriptor| descriptor.world_window == descriptor.legacy_window)
        && !art.flags2.contains(TaeFlag::UseNewArt)
        && art_tile_kind_for_tileart(art.tile_type, art.flags) == ArtTileKind::Static
}

/// The share of the alpha of an RGBA image that `window` leaves out (as the slot is cut: [`normalized_source_clip_rect`],
/// `None` there taking the whole image); `None` for an image without alpha.
fn alpha_share_outside(width: u16, height: u16, rgba: &[u8], window: &ArtTexture) -> Option<f32> {
    const ALPHA: usize = 3;
    const RGBA_BYTES: usize = 4;
    let alpha = |x: usize, y: usize| u64::from(rgba[(y * usize::from(width) + x) * RGBA_BYTES + ALPHA]);
    let total: u64 = rgba.chunks_exact(RGBA_BYTES).map(|texel| u64::from(texel[ALPHA])).sum();
    if total == 0 {
        return None;
    }
    let Some(clip) = normalized_source_clip_rect(width, height, window) else { return Some(0.0) };
    let inside: u64 = (usize::from(clip.top)..usize::from(clip.bottom))
        .flat_map(|y| (usize::from(clip.left)..usize::from(clip.right)).map(move |x| (x, y)))
        .map(|(x, y)| alpha(x, y))
        .sum();
    Some(1.0 - inside as f32 / total as f32)
}

fn build_sprite_geometry(slots: &[TexArtEcSlotRecord], art: &ArtDefinition)
    -> eyre::Result<std::collections::BTreeMap<u32, TexArtEcSpriteGeometry>> {
    slots.iter().filter(|slot| slot.is_present()).map(|slot| {
        let id = u16::try_from(slot.art_id)?;
        let definition = art.definitions.get(&id).context("missing sprite owner")?;
        let (TextureSourceKey::World(texture_id), _) = selected_art_source(definition)
            .context("packed sprite has no selected source")?;
        let descriptor = art.sprite_descriptors.get(&id).context("missing authored sprite descriptor")?.clone();
        let geometry = TexArtEcSpriteGeometry { texture_id, descriptor, stands_in_for: None };
        let ratio = geometry.legacy_pixel_ratio();
        if !ratio.is_finite() || ratio <= 0.0 {
            eyre::bail!("art {} has invalid authored sprite scale", slot.art_id);
        }
        Ok((slot.art_id, geometry))
    }).collect()
}

fn base_draw_offset(art_id: u32, texture: &ArtTexture) -> eyre::Result<(i16, i16)> {
    adjusted_draw_offset(art_id, texture, TexArtEcCropAdjustment::default())
}

/// The item or frame `stand_in` stands in for.
fn shown_item(stand_in: &TexArtEcSpriteGeometry) -> eyre::Result<u32> {
    stand_in.stands_in_for.context("a stand-in without the item it stands in for")
}

/// The client's pictures of `stand_ins`, by the item or frame each stands in for.
pub(super) fn client_pictures(
    stand_ins: &[TexArtEcSpriteGeometry],
    world_textures: &Textures,
) -> eyre::Result<BTreeMap<u32, Picture>> {
    let mut pictures = BTreeMap::new();
    for (slot, stand_in) in (TEX_ART_EC_SLOT_COUNT..).zip(stand_ins) {
        let window = stand_in_window(stand_in);
        let image = world_textures.get_from_id(stand_in.texture_id)?
            .with_context(|| format!("Texture.uop lost picture {}", stand_in.texture_id))?
            .decode_to_rgba8()?;
        let (width, height) = (image.width() as u16, image.height() as u16);
        let clip = normalized_source_clip_rect(width, height, &window);
        let (width, height, rgba, crop) = crop_rgba_tile_to_bounds_from_slice(width, height, image.as_raw(), clip)?;
        let (offset_x, offset_y) = adjusted_draw_offset(slot, &window, crop)?;
        pictures.insert(shown_item(stand_in)?, Picture {
            width: width.into(), height: height.into(), offset_x: offset_x.into(), offset_y: offset_y.into(), rgba,
        });
    }
    Ok(pictures)
}

/// The pictures of `stand_ins` for the slots after the art ids', repaired (`stand_in_repair`), and the slots that show
/// the same one as another; each stand-in gets the window of its repaired picture. An ordinary item that names the same
/// texture keeps it as it is.
fn decode_stand_ins(
    stand_ins: &mut [TexArtEcSpriteGeometry],
    world_textures: &Textures,
    options: &TexArtEcAtlasOptions,
) -> eyre::Result<(Vec<DecodedArtTile>, Vec<SlotAlias>)> {
    let mut pictures = client_pictures(stand_ins, world_textures)?;
    stand_in_repair::repair(&mut pictures);

    let mut tiles = Vec::new();
    let mut aliases = Vec::new();
    let mut slot_of_picture: HashMap<&Picture, u32> = HashMap::new();
    for (slot, stand_in) in (TEX_ART_EC_SLOT_COUNT..).zip(stand_ins) {
        let picture = &pictures[&shown_item(stand_in)?];
        let (width, height) = (picture.width as u32, picture.height as u32);
        let (draw_offset_x, draw_offset_y) = (i16::try_from(picture.offset_x)?, i16::try_from(picture.offset_y)?);
        stand_in.descriptor.world_window =
            [0, 0, width as i32 - 1, height as i32 - 1, picture.offset_x, picture.offset_y];
        if let Some(&canonical_art_id) = slot_of_picture.get(picture) {
            aliases.push(SlotAlias { art_id: slot, canonical_art_id, draw_offset_x, draw_offset_y });
            continue;
        }
        slot_of_picture.insert(picture, slot);
        let upscale_passes = art_upscale_passes_for(options, UpscaleImageType::ArtItems, slot);
        let (width, height, rgba, upscale_factor, upscale_filter) =
            apply_upscale_passes(width, height, &picture.rgba, &upscale_passes);
        tiles.push(DecodedArtTile {
            art_id: slot,
            kind: ArtTileKind::Static,
            width: width as u16,
            height: height as u16,
            upscale_factor: upscale_factor as u16,
            upscale_algorithm: upscale_algorithm_code(upscale_filter),
            draw_offset_x,
            draw_offset_y,
            rgba,
        });
    }
    Ok((tiles, aliases))
}

/// Decodes the art ids' pictures.
fn decode_present_tiles(
    art_definition: &ArtDefinition,
    terrain_source_texture_ids: &HashSet<u32>,
    world_textures: &Textures,
    options: &TexArtEcAtlasOptions,
    task_progress: &(impl Fn(AssetTaskProgress) + Sync),
) -> eyre::Result<(
    Vec<DecodedArtTile>,
    Vec<SlotAlias>,
    HashMap<u32, TexArtEcCropAdjustment>,
    HashMap<u32, TexArtEcCropAdjustment>,
)> {
    // Art ownership comes from tileart definitions. Resolve each item/static's
    // selected EC or CC texture payload, but keep the slot table keyed by art id.
    // Multiple art ids can intentionally share the same texture payload, but the
    // tileart sampling window is still part of the packed-art contract. Deduping
    // therefore has to key on both the resolved source texture and the requested
    // per-art source window before aliasing slot records afterward.
    let mut decoded_tiles = Vec::new();
    let mut aliases = Vec::new();
    let mut canonical_by_source: HashMap<CanonicalTileKey, usize> = HashMap::new();
    let mut canonical_by_rendered_tile = HashMap::with_capacity(art_definition.definitions.len());
    let mut crop_adjustments = HashMap::new();
    // Each art id's own trim, aliases included: a rendered alias shares another window's pixels, not its origin.
    let mut ec_crop_adjustments = HashMap::new();
    let mut texture_files_by_source = HashMap::<TextureSourceKey, Option<Arc<TextureFile>>>::new();

    let mut art_ids = art_definition
        .definitions
        .keys()
        .copied()
        .collect::<Vec<_>>();
    art_ids.sort_unstable();

    let resolve_pb = ProgressBar::new(art_ids.len() as u64);
    resolve_pb.set_style(ProgressStyle::default_bar()
        .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} extracting EC art tile sources ({eta})")
        .unwrap()
        .progress_chars("#>-"));
    let resolve_total = art_ids.len() as u64;
    task_progress(AssetTaskProgress {
        stage: AssetTaskProgressStage::Extracting,
        completed: 0,
        total: resolve_total,
    });
    let mut decode_groups: Vec<PreparedArtDecodeGroup> = Vec::new();
    let mut liquid_included_count = 0u32;
    let mut liquid_no_base_count = 0u32;
    let mut liquid_unknown_role_count = 0u32;
    let mut no_world_art_count = 0u32;
    let mut world_art_source_absent_count = 0u32;
    let mut copied_window_cuts = Vec::new();

    for (index, art_id) in art_ids.into_iter().enumerate() {
        resolve_pb.inc(1);
        task_progress(AssetTaskProgress {
            stage: AssetTaskProgressStage::Extracting,
            completed: (index + 1) as u64,
            total: resolve_total,
        });
        let art_data = art_definition
            .definitions
            .get(&art_id)
            .context("missing tileart definition during art decode")?;

        if !should_include_art_tile(art_data.tile_type) {
            continue;
        }

        if art_data.tile_type == TileType::Liquid {
            let chosen_texture_id = art_data
                .ec_texture
                .as_ref()
                .map(|t| t.texture_id)
                .or_else(|| art_data.cc_texture.as_ref().map(|t| t.texture_id));
            let stable_role = primary_texture_stable_role(art_data);
            if let Some(reason) = liquid_exclusion_reason(chosen_texture_id, stable_role) {
                tracing::debug!(
                    art_id = art_id,
                    reason = reason.as_str(),
                    "liquid tileart entry excluded from tex_art_ec"
                );
                match reason {
                    LiquidExclusionReason::LiquidNoBase => liquid_no_base_count += 1,
                    LiquidExclusionReason::LiquidUnknownRole => liquid_unknown_role_count += 1,
                }
                continue;
            }
            liquid_included_count += 1;
        }
        let resolved = selected_art_source(art_data);
        if resolved.is_none() {
            no_world_art_count += 1;
        }

        if let Some((source_key, texture_bounds)) = resolved {
            let texture_bounds = selected_art_window(art_data, texture_bounds);
            let file = if let Some(file) = texture_files_by_source.get(&source_key) {
                file.clone()
            } else {
                let TextureSourceKey::World(texture_id) = source_key;
                let file = world_textures.get_from_id(texture_id)?.map(Arc::new);
                texture_files_by_source.insert(source_key, file.clone());
                file
            };
            let Some(file) = file else {
                world_art_source_absent_count += 1;
                continue;
            };
            if let Some(cut) = copied_window_cut_share(art_id, art_data,
                art_definition.sprite_descriptors.get(&art_id), &texture_bounds, &file)?
                .filter(|&cut| cut > COPIED_WINDOW_MAX_CUT_SHARE) {
                copied_window_cuts.push((art_id, cut));
                continue;
            }

            // Tileart ownership is authoritative for tex_art_ec packing.
            // A source texture id may legitimately appear in both terrain and tileart
            // metadata, and shared ids should survive in both packages.
            let canonical_key = CanonicalTileKey {
                source: source_key,
                window: requested_source_window(&texture_bounds),
            };
            let (draw_offset_x, draw_offset_y) = base_draw_offset(art_id as u32, &texture_bounds)?;

            if let Some(&group_index) = canonical_by_source.get(&canonical_key) {
                decode_groups[group_index]
                    .alias_art_ids
                    .push((art_id as u32, draw_offset_x, draw_offset_y));
                continue;
            }

            if should_skip_terrain_material_static(
                art_data,
                &texture_bounds,
                &file,
                terrain_source_texture_ids,
            )? {
                continue;
            }

            canonical_by_source.insert(canonical_key, decode_groups.len());
            decode_groups.push(PreparedArtDecodeGroup {
                canonical_art_id: art_id as u32,
                kind: art_tile_kind_for_tileart(art_data.tile_type, art_data.flags),
                source: source_key,
                texture_bounds: texture_bounds.clone(),
                file,
                alias_art_ids: Vec::new(),
            });
        }
    }
    resolve_pb.finish_with_message("EC art tile sources extracted");
    tracing::info!(
        no_world_art = no_world_art_count,
        world_art_source_absent = world_art_source_absent_count,
        "tex_art_ec: {no_world_art_count} included tileart owners name no block-0 WorldArt image and \
         {world_art_source_absent_count} canonical sources are absent from Texture.uop; those owners get no \
         slot (their Classic art comes from tex_art_cc)"
    );
    log::debug!(target: crate::VERBOSE_PACKAGING_TARGET,
        "tex_art_ec: {} items whose copied window cuts more than {COPIED_WINDOW_MAX_CUT_SHARE} of the borrowed \
         world-art image get no slot (their Classic art comes from tex_art_cc) (item: share cut): {copied_window_cuts:?}",
        copied_window_cuts.len()
    );

    let liquid_excluded_count = liquid_no_base_count + liquid_unknown_role_count;
    tracing::info!(
        liquid_included = liquid_included_count,
        liquid_excluded = liquid_excluded_count,
        excluded_no_base = liquid_no_base_count,
        excluded_unknown_role = liquid_unknown_role_count,
        "tex_art_ec liquid entry summary: included={liquid_included_count} excluded={liquid_excluded_count} \
         (no_base={liquid_no_base_count} unknown_role={liquid_unknown_role_count})"
    );

    let mut source_files_by_key = HashMap::<TextureSourceKey, Arc<TextureFile>>::new();
    for group in &decode_groups {
        source_files_by_key
            .entry(group.source)
            .or_insert_with(|| Arc::clone(&group.file));
    }
    let source_files = source_files_by_key.into_iter().collect::<Vec<_>>();

    let decode_total = (source_files.len() + decode_groups.len()) as u64;
    let decode_pb = ProgressBar::new(decode_total);
    decode_pb.set_style(ProgressStyle::default_bar()
        .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} extracting unique EC art tiles ({eta})")
        .unwrap()
        .progress_chars("#>-"));
    task_progress(AssetTaskProgress {
        stage: AssetTaskProgressStage::Extracting,
        completed: 0,
        total: decode_total,
    });
    let decode_completed = AtomicU64::new(0);
    let decoded_sources = source_files
        .par_iter()
        .map(|(source, file)| -> eyre::Result<(TextureSourceKey, Arc<DecodedSourceTexture>)> {
            let rgba = file.decode_to_rgba8()?;
            decode_pb.inc(1);
            let completed = decode_completed
                .fetch_add(1, Ordering::Relaxed)
                .saturating_add(1)
                .min(decode_total);
            task_progress(AssetTaskProgress {
                stage: AssetTaskProgressStage::Extracting,
                completed,
                total: decode_total,
            });
            Ok((
                *source,
                Arc::new(DecodedSourceTexture {
                    width: rgba.width() as u16,
                    height: rgba.height() as u16,
                    rgba: rgba.into_raw().into(),
                }),
            ))
        })
        .collect::<Vec<_>>();
    let mut decoded_sources_by_key =
        HashMap::<TextureSourceKey, Arc<DecodedSourceTexture>>::with_capacity(decoded_sources.len());
    for decoded_source in decoded_sources {
        let (source, decoded) = decoded_source?;
        decoded_sources_by_key.insert(source, decoded);
    }

    let decoded_groups = decode_groups
        .par_iter()
        .map(|group| -> eyre::Result<DecodedArtDecodeGroup> {
            let source = decoded_sources_by_key
                .get(&group.source)
                .context("missing decoded EC art source texture")?;
            let source_width = source.width;
            let source_height = source.height;
            let clip_rect =
                normalized_source_clip_rect(source_width, source_height, &group.texture_bounds);
            let (width, height, rgba, crop_adjustment) =
                crop_rgba_tile_to_bounds_from_slice(source_width, source_height, &source.rgba, clip_rect)?;
            let (draw_offset_x, draw_offset_y) =
                adjusted_draw_offset(group.canonical_art_id, &group.texture_bounds, crop_adjustment)?;
            let mut alias_art_ids = Vec::with_capacity(group.alias_art_ids.len());
            for &(alias_art_id, alias_offset_x, alias_offset_y) in &group.alias_art_ids {
                let (alias_offset_x, alias_offset_y) = adjusted_draw_offset_values(
                    alias_art_id,
                    i32::from(alias_offset_x),
                    i32::from(alias_offset_y),
                    crop_adjustment,
                )?;
                alias_art_ids.push((alias_art_id, alias_offset_x, alias_offset_y));
            }

            let image_type = match group.kind {
                ArtTileKind::Land => UpscaleImageType::ArtLand,
                ArtTileKind::Static => UpscaleImageType::ArtItems,
            };
            let upscale_passes = art_upscale_passes_for(options, image_type, group.canonical_art_id);
            let (width, height, rgba, upscale_factor, upscale_filter) =
                apply_upscale_passes(width as u32, height as u32, &rgba, &upscale_passes);

            decode_pb.inc(1);
            let completed = decode_completed
                .fetch_add(1, Ordering::Relaxed)
                .saturating_add(1)
                .min(decode_total);
            task_progress(AssetTaskProgress {
                stage: AssetTaskProgressStage::Extracting,
                completed,
                total: decode_total,
            });
            Ok(DecodedArtDecodeGroup {
                canonical_art_id: group.canonical_art_id,
                kind: group.kind,
                width: width as u16,
                height: height as u16,
                upscale_factor: upscale_factor as u16,
                upscale_algorithm: upscale_algorithm_code(upscale_filter),
                draw_offset_x,
                draw_offset_y,
                rgba,
                source: group.source,
                crop_adjustment,
                alias_art_ids,
            })
        })
        .collect::<Vec<_>>();
    decode_pb.finish_with_message("Unique EC art tiles extracted");

    for decoded_group in decoded_groups {
        let decoded_group = decoded_group?;
        let owners = std::iter::once(decoded_group.canonical_art_id)
            .chain(decoded_group.alias_art_ids.iter().map(|&(alias_art_id, _, _)| alias_art_id));
        for art_id in owners {
            ec_crop_adjustments.insert(art_id, decoded_group.crop_adjustment);
        }
        let canonical_art_id = if let Some(rendered_canonical_art_id) = register_rendered_tile_alias(
            decoded_group.canonical_art_id,
            decoded_group.width,
            decoded_group.height,
            &decoded_group.rgba,
            &mut canonical_by_rendered_tile,
        ) {
            aliases.push(SlotAlias {
                art_id: decoded_group.canonical_art_id,
                canonical_art_id: rendered_canonical_art_id,
                draw_offset_x: decoded_group.draw_offset_x,
                draw_offset_y: decoded_group.draw_offset_y,
            });
            rendered_canonical_art_id
        } else {
            crop_adjustments.insert(
                decoded_group.canonical_art_id,
                decoded_group.crop_adjustment,
            );
            decoded_tiles.push(DecodedArtTile {
                art_id: decoded_group.canonical_art_id,
                kind: decoded_group.kind,
                width: decoded_group.width,
                height: decoded_group.height,
                upscale_factor: decoded_group.upscale_factor,
                upscale_algorithm: decoded_group.upscale_algorithm,
                draw_offset_x: decoded_group.draw_offset_x,
                draw_offset_y: decoded_group.draw_offset_y,
                rgba: decoded_group.rgba,
            });
            decoded_group.canonical_art_id
        };

        for (alias_art_id, draw_offset_x, draw_offset_y) in decoded_group.alias_art_ids {
            aliases.push(SlotAlias {
                art_id: alias_art_id,
                canonical_art_id,
                draw_offset_x,
                draw_offset_y,
            });
        }
    }

    decoded_tiles.sort_by(|left, right| {
        let left_area = left.width as u32 * left.height as u32;
        let right_area = right.width as u32 * right.height as u32;
        right_area
            .cmp(&left_area)
            .then_with(|| left.art_id.cmp(&right.art_id))
    });

    Ok((decoded_tiles, aliases, crop_adjustments, ec_crop_adjustments))
}

/// Reason a liquid tileart entry is excluded from `tex_art_ec` packing.
///
/// Entries with no exclusion reason pass base-eligibility and are packed normally.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiquidExclusionReason {
    /// No primary texture id was selected for this entry.
    LiquidNoBase,
    /// The primary image's block has no known UO shader, so its role is `Unknown`.
    LiquidUnknownRole,
}

impl LiquidExclusionReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LiquidNoBase => "LiquidNoBase",
            Self::LiquidUnknownRole => "LiquidUnknownRole",
        }
    }
}

/// Whether the art build considers `art` for a slot ([`is_base_eligible`]); it gets one when its texture is in
/// `Texture.uop`.
pub(crate) fn names_packed_world_art(art: &ArtData) -> bool {
    let chosen = selected_art_source(art).map(|(TextureSourceKey::World(texture_id), _)| texture_id);
    is_base_eligible(art.tile_type, chosen, primary_texture_stable_role(art))
}

/// Returns `true` when the tileart entry should be packed into `tex_art_ec`.
///
/// Entries with no primary image are excluded, and so are liquid entries whose primary image has the
/// `Unknown` role (its block has no known UO shader). All other entries are eligible.
pub fn is_base_eligible(
    tile_type: TileType,
    chosen_texture_id: Option<u32>,
    stable_role: EcMaterialStableRole,
) -> bool {
    liquid_exclusion_reason_for(tile_type, chosen_texture_id, stable_role).is_none()
}

/// Returns the reason a liquid entry should be excluded, or `None` if it is eligible.
///
/// Non-liquid entries with `chosen_texture_id == None` return `LiquidNoBase` so the
/// predicate table stays consistent; in practice only liquid entries are checked here.
fn liquid_exclusion_reason(
    chosen_texture_id: Option<u32>,
    stable_role: EcMaterialStableRole,
) -> Option<LiquidExclusionReason> {
    liquid_exclusion_reason_for(TileType::Liquid, chosen_texture_id, stable_role)
}

fn liquid_exclusion_reason_for(
    tile_type: TileType,
    chosen_texture_id: Option<u32>,
    stable_role: EcMaterialStableRole,
) -> Option<LiquidExclusionReason> {
    if chosen_texture_id.is_none() {
        return Some(LiquidExclusionReason::LiquidNoBase);
    }
    if stable_role == EcMaterialStableRole::Unknown && tile_type == TileType::Liquid {
        return Some(LiquidExclusionReason::LiquidUnknownRole);
    }
    None
}

/// Role of the primary image of an art entry: the item at its block's primary position that names
/// the chosen texture id.
///
/// Returns `Unknown` when no such item exists.
pub fn primary_texture_stable_role(art_data: &uocf::enhanced::tileart::ArtData) -> EcMaterialStableRole {
    use crate::tilemeta::{block_shader_name, texture_item_role};
    use uocf::enhanced::tileart::primary_texture_position;

    let chosen_id = art_data
        .ec_texture
        .as_ref()
        .map(|t| t.texture_id)
        .or_else(|| art_data.cc_texture.as_ref().map(|t| t.texture_id));

    let Some(chosen_id) = chosen_id else {
        return EcMaterialStableRole::Unknown;
    };

    art_data.texture_items.iter().flatten()
        .find(|item| item.id == chosen_id
            && item.item_index == primary_texture_position(block_shader_name(art_data, item.block_index)))
        .map_or(EcMaterialStableRole::Unknown, |item| texture_item_role(art_data, item))
}

fn should_include_art_tile(tile_type: TileType) -> bool {
    // Tileart ownership is authoritative for tex_art_ec packing. Surface-like
    // entries still belong to tileart even when higher-level metadata classifies
    // them as solid or liquid for runtime routing. Entries without a decodable
    // base naturally fall out later when no source texture can be resolved.
    let _ = tile_type;
    true
}

pub fn art_tile_kind_for_tileart(tile_type: TileType, flags: TaeFlag) -> ArtTileKind {
    if tile_type != TileType::Static || flags.contains(TaeFlag::Rotated) {
        ArtTileKind::Land
    } else {
        ArtTileKind::Static
    }
}

pub fn requested_source_window(texture: &ArtTexture) -> Option<SourceClipRect> {
    Some(SourceClipRect {
        left: texture.start_x.max(0) as u16,
        top: texture.start_y.max(0) as u16,
        right: texture.end_x.max(0) as u16,
        bottom: texture.end_y.max(0) as u16,
    })
}

fn should_skip_terrain_material_static(
    _art_data: &ArtData,
    _texture: &ArtTexture,
    _file: &TextureFile,
    _terrain_source_texture_ids: &HashSet<u32>,
) -> eyre::Result<bool> {
    // Tileart ownership is authoritative for tex_art_ec. Sharing a source texture
    // id with terrain materials, or using a whole flat material sheet, is not
    // enough reason to drop a static art entry. If an art-owned surface should
    // route to tex_land_ec instead, routing metadata must prove that separately.
    Ok(false)
}

pub fn register_rendered_tile_alias(
    art_id: u32,
    width: u16,
    height: u16,
    rgba: &[u8],
    canonical_by_rendered_tile: &mut HashMap<RenderedTileKey, Vec<RenderedTileCanonical>>,
) -> Option<u32> {
    let mut hasher = DefaultHasher::new();
    rgba.hash(&mut hasher);
    let key = RenderedTileKey {
        width,
        height,
        rgba_len: rgba.len(),
        rgba_hash: hasher.finish(),
    };

    if let Some(canonicals) = canonical_by_rendered_tile.get_mut(&key) {
        if let Some(canonical) = canonicals.iter().find(|canonical| canonical.rgba == rgba) {
            return Some(canonical.art_id);
        }
        canonicals.push(RenderedTileCanonical {
            art_id,
            rgba: rgba.to_vec(),
        });
        return None;
    }

    canonical_by_rendered_tile.insert(
        key,
        vec![RenderedTileCanonical {
            art_id,
            rgba: rgba.to_vec(),
        }],
    );
    None
}

pub fn normalized_source_clip_rect(
    width: u16,
    height: u16,
    texture: &ArtTexture,
) -> Option<SourceClipRect> {
    let left = texture.start_x.max(0).min(i32::from(width)) as u16;
    let top = texture.start_y.max(0).min(i32::from(height)) as u16;
    let right = texture.end_x.max(0).min(i32::from(width)) as u16;
    let bottom = texture.end_y.max(0).min(i32::from(height)) as u16;

    if right <= left || bottom <= top {
        return None;
    }

    if left == 0 && top == 0 && right == width && bottom == height {
        return None;
    }

    Some(SourceClipRect {
        left,
        top,
        right,
        bottom,
    })
}

pub fn crop_rgba_tile_to_bounds(
    width: u16,
    height: u16,
    rgba: Vec<u8>,
    clip_rect: Option<SourceClipRect>,
) -> eyre::Result<(u16, u16, Vec<u8>, TexArtEcCropAdjustment)> {
    let expected_len = width as usize * height as usize * 4;
    if rgba.len() != expected_len {
        eyre::bail!(
            "invalid RGBA payload length for crop {}x{}: expected {}, got {}",
            width,
            height,
            expected_len,
            rgba.len()
        );
    }

    let width_usize = width as usize;
    let height_usize = height as usize;
    let clip_left = clip_rect.map(|clip| clip.left as usize).unwrap_or(0);
    let clip_top = clip_rect.map(|clip| clip.top as usize).unwrap_or(0);
    let clip_right = clip_rect
        .map(|clip| clip.right as usize)
        .unwrap_or(width_usize);
    let clip_bottom = clip_rect
        .map(|clip| clip.bottom as usize)
        .unwrap_or(height_usize);

    let Some(bounds) = nonzero_alpha_bounds_in_rect(
        &rgba,
        width_usize,
        height_usize,
        clip_left,
        clip_top,
        clip_right,
        clip_bottom,
    ) else {
        if let Some(clip) = clip_rect {
            return crop_rgba_subrect(
                width,
                height,
                &rgba,
                clip.left as usize,
                clip.top as usize,
                clip.right as usize,
                clip.bottom as usize,
                clip.left as usize,
                clip.top as usize,
                clip.right as usize,
                clip.bottom as usize,
            );
        }
        return Ok((width, height, rgba, TexArtEcCropAdjustment::default()));
    };

    if bounds.left == clip_left
        && bounds.top == clip_top
        && bounds.right == clip_right
        && bounds.bottom == clip_bottom
    {
        if let Some(clip) = clip_rect {
            return crop_rgba_subrect(
                width,
                height,
                &rgba,
                clip.left as usize,
                clip.top as usize,
                clip.right as usize,
                clip.bottom as usize,
                clip.left as usize,
                clip.top as usize,
                clip.right as usize,
                clip.bottom as usize,
            );
        }
        return Ok((width, height, rgba, TexArtEcCropAdjustment::default()));
    }

    crop_rgba_subrect(
        width,
        height,
        &rgba,
        clip_left,
        clip_top,
        clip_right,
        clip_bottom,
        bounds.left,
        bounds.top,
        bounds.right,
        bounds.bottom,
    )
}

fn crop_rgba_tile_to_bounds_from_slice(
    width: u16,
    height: u16,
    rgba: &[u8],
    clip_rect: Option<SourceClipRect>,
) -> eyre::Result<(u16, u16, Vec<u8>, TexArtEcCropAdjustment)> {
    let expected_len = width as usize * height as usize * 4;
    if rgba.len() != expected_len {
        eyre::bail!(
            "invalid RGBA payload length for crop {}x{}: expected {}, got {}",
            width,
            height,
            expected_len,
            rgba.len()
        );
    }

    let width_usize = width as usize;
    let height_usize = height as usize;
    let clip_left = clip_rect.map(|clip| clip.left as usize).unwrap_or(0);
    let clip_top = clip_rect.map(|clip| clip.top as usize).unwrap_or(0);
    let clip_right = clip_rect
        .map(|clip| clip.right as usize)
        .unwrap_or(width_usize);
    let clip_bottom = clip_rect
        .map(|clip| clip.bottom as usize)
        .unwrap_or(height_usize);

    let Some(bounds) = nonzero_alpha_bounds_in_rect(
        rgba,
        width_usize,
        height_usize,
        clip_left,
        clip_top,
        clip_right,
        clip_bottom,
    ) else {
        if let Some(clip) = clip_rect {
            return crop_rgba_subrect(
                width,
                height,
                rgba,
                clip.left as usize,
                clip.top as usize,
                clip.right as usize,
                clip.bottom as usize,
                clip.left as usize,
                clip.top as usize,
                clip.right as usize,
                clip.bottom as usize,
            );
        }
        return Ok((width, height, rgba.to_vec(), TexArtEcCropAdjustment::default()));
    };

    if bounds.left == clip_left
        && bounds.top == clip_top
        && bounds.right == clip_right
        && bounds.bottom == clip_bottom
    {
        if let Some(clip) = clip_rect {
            return crop_rgba_subrect(
                width,
                height,
                rgba,
                clip.left as usize,
                clip.top as usize,
                clip.right as usize,
                clip.bottom as usize,
                clip.left as usize,
                clip.top as usize,
                clip.right as usize,
                clip.bottom as usize,
            );
        }
        return Ok((width, height, rgba.to_vec(), TexArtEcCropAdjustment::default()));
    }

    crop_rgba_subrect(
        width,
        height,
        rgba,
        clip_left,
        clip_top,
        clip_right,
        clip_bottom,
        bounds.left,
        bounds.top,
        bounds.right,
        bounds.bottom,
    )
}

fn crop_rgba_subrect(
    width: u16,
    _height: u16,
    rgba: &[u8],
    clip_left: usize,
    clip_top: usize,
    clip_right: usize,
    clip_bottom: usize,
    left: usize,
    top: usize,
    right: usize,
    bottom: usize,
) -> eyre::Result<(u16, u16, Vec<u8>, TexArtEcCropAdjustment)> {
    let cropped_width = (right - left) as u16;
    let cropped_height = (bottom - top) as u16;
    let mut cropped = vec![0u8; cropped_width as usize * cropped_height as usize * 4];
    let src_stride = width as usize * 4;
    let dst_stride = cropped_width as usize * 4;
    for row in 0..cropped_height as usize {
        let src_start = ((top + row) * src_stride) + left * 4;
        let dst_start = row * dst_stride;
        cropped[dst_start..dst_start + dst_stride]
            .copy_from_slice(&rgba[src_start..src_start + dst_stride]);
    }

    Ok((
        cropped_width,
        cropped_height,
        cropped,
        TexArtEcCropAdjustment {
            source_left: left as i16,
            source_top: top as i16,
            trim_left: (left - clip_left) as i16,
            trim_top: (top - clip_top) as i16,
            trim_right: (clip_right - right) as i16,
            trim_bottom: (clip_bottom - bottom) as i16,
        },
    ))
}

/// `adjustments` by art id as a dense table of `slot_count` entries.
pub fn build_crop_adjustment_lookup(
    slot_count: u32,
    adjustments: &HashMap<u32, TexArtEcCropAdjustment>,
) -> Vec<Option<TexArtEcCropAdjustment>> {
    let mut lookup = vec![None; slot_count as usize];
    for (&art_id, &adjustment) in adjustments {
        if let Some(slot) = lookup.get_mut(art_id as usize) {
            *slot = Some(adjustment);
        }
    }
    lookup
}

pub fn apply_slot_aliases(
    slots: &mut [TexArtEcSlotRecord],
    aliases: &[SlotAlias],
) -> eyre::Result<()> {
    for alias in aliases {
        let canonical = *slots
            .get(alias.canonical_art_id as usize)
            .context("canonical tex_art_ec slot outside slot table")?;
        let slot = slots
            .get_mut(alias.art_id as usize)
            .context("alias tex_art_ec slot outside slot table")?;
        if !canonical.is_present() {
            eyre::bail!(
                "canonical tex_art_ec slot {} missing while applying alias {}",
                alias.canonical_art_id,
                alias.art_id
            );
        }
        *slot = TexArtEcSlotRecord {
            art_id: alias.art_id,
            draw_offset_x: alias.draw_offset_x,
            draw_offset_y: alias.draw_offset_y,
            ..canonical
        };
    }
    Ok(())
}

pub fn pack_tiles_into_pages(
    tiles: Vec<DecodedArtTile>,
    slot_count: u32,
    options: &TexArtEcAtlasOptions,
    task_progress: &(impl Fn(AssetTaskProgress) + Sync),
) -> eyre::Result<(Vec<BuiltPage>, Vec<TexArtEcSlotRecord>)> {
    // Like the CC path, keep a sparse slot table for the full art id range. That
    // makes runtime lookup deterministic even when many ids are absent.
    let mut pages = Vec::new();
    let mut slot_records = (0..slot_count)
        .map(TexArtEcSlotRecord::absent)
        .collect::<Vec<_>>();
    let mut remaining = tiles;
    let total_tiles = remaining.len() as u64;
    remaining.sort_by_key(|tile| tile.art_id);
    // On pages of their own, so that the art ids' pages are the same with and without them.
    let mut stand_ins = remaining.split_off(remaining.partition_point(|tile| tile.art_id < TEX_ART_EC_SLOT_COUNT));
    let mut page_index = 0u32;
    let pb = ProgressBar::new(total_tiles);
    pb.set_style(ProgressStyle::default_bar()
        .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} {msg} ({eta})")
        .unwrap()
        .progress_chars("#>-"));
    pb.set_message("creating EC art atlas pages");
    task_progress(AssetTaskProgress {
        stage: AssetTaskProgressStage::PackingAtlas,
        completed: 0,
        total: total_tiles,
    });
    let mut packed_tiles = 0u64;

    while !(remaining.is_empty() && stand_ins.is_empty()) {
        if remaining.is_empty() {
            remaining = std::mem::take(&mut stand_ins);
        }
        pb.set_message(format!("creating EC art atlas page {page_index}"));
        let (page_tiles, leftovers) = take_page_tile_prefix(remaining, options)?;
        let (page, unplaced) = build_page(page_index, page_tiles, options)?;
        if page.placed_tiles.is_empty() {
            eyre::bail!(
                "could not fit any art tile into atlas page {}x{}",
                options.atlas_width,
                options.atlas_height
            );
        }

        for placed in &page.placed_tiles {
            let slot = slot_records
                .get_mut(placed.art_id as usize)
                .context("placed tile art_id outside slot table")?;
            *slot = TexArtEcSlotRecord {
                art_id: placed.art_id,
                page_index,
                page_tile_index: placed.page_tile_index,
                flags: placed.kind.slot_flags(),
                x: placed.x,
                y: placed.y,
                width: placed.width,
                height: placed.height,
                upscale_factor: placed.upscale_factor,
                upscale_algorithm: placed.upscale_algorithm,
                draw_offset_x: placed.draw_offset_x,
                draw_offset_y: placed.draw_offset_y,
            };
        }

        pb.inc(page.placed_tiles.len() as u64);
        packed_tiles = packed_tiles
            .saturating_add(page.placed_tiles.len() as u64)
            .min(total_tiles);
        task_progress(AssetTaskProgress {
            stage: AssetTaskProgressStage::PackingAtlas,
            completed: packed_tiles,
            total: total_tiles,
        });
        pages.push(page);
        remaining = merge_unplaced_tiles(leftovers, unplaced, |tile| tile.art_id);
        page_index += 1;
    }

    pb.finish_with_message(format!("EC art atlas pages created ({page_index} pages)"));

    Ok((pages, slot_records))
}

fn take_page_tile_prefix(
    tiles: Vec<DecodedArtTile>,
    options: &TexArtEcAtlasOptions,
) -> eyre::Result<(Vec<DecodedArtTile>, Vec<DecodedArtTile>)> {
    let prefix_len = max_fitting_page_prefix_len(&tiles, options)?;

    if prefix_len == 0 {
        eyre::bail!(
            "could not fit any art tile into atlas page {}x{}",
            options.atlas_width,
            options.atlas_height
        );
    }

    let mut selected = tiles;
    let leftovers = selected.split_off(prefix_len);
    Ok((selected, leftovers))
}

fn max_fitting_page_prefix_len(
    tiles: &[DecodedArtTile],
    options: &TexArtEcAtlasOptions,
) -> eyre::Result<usize> {
    let mut low = 1usize;
    let mut high = tiles.len();
    let mut best = 0usize;

    while low <= high {
        let mid = low + (high - low) / 2;
        if page_prefix_fits(&tiles[..mid], options)? {
            best = mid;
            low = mid + 1;
        } else {
            high = mid.saturating_sub(1);
        }
    }

    Ok(best)
}

fn page_prefix_fits(tiles: &[DecodedArtTile], options: &TexArtEcAtlasOptions) -> eyre::Result<bool> {
    let mut to_pack = tiles.iter().collect::<Vec<_>>();
    sort_tile_refs_within_page(&mut to_pack, options);

    let mut allocator = AtlasAllocator::new(size2(
        options.atlas_width as i32,
        options.atlas_height as i32,
    ));

    for tile in &to_pack {
        let width_axis = resolve_packing_axis(
            tile.width as u32,
            options.atlas_width,
            options.gutter,
            effective_packing_mode(options),
            true,
        );
        let height_axis = resolve_packing_axis(
            tile.height as u32,
            options.atlas_height,
            options.gutter,
            effective_packing_mode(options),
            true,
        );
        let (Some(width_axis), Some(height_axis)) = (width_axis, height_axis) else {
            eyre::bail!(
                "art tile {} ({}x{}) does not fit into atlas page {}x{} with gutter {}",
                tile.art_id,
                tile.width,
                tile.height,
                options.atlas_width,
                options.atlas_height,
                options.gutter
            );
        };

        if allocator
            .allocate(size2(width_axis.alloc_extent as i32, height_axis.alloc_extent as i32))
            .is_none()
        {
            return Ok(false);
        }
    }

    Ok(true)
}

fn sort_tiles_within_page(tiles: &mut [DecodedArtTile], options: &TexArtEcAtlasOptions) {
    tiles.sort_by(|left, right| {
        let left_area = sort_area(left, options);
        let right_area = sort_area(right, options);
        right_area
            .cmp(&left_area)
            .then_with(|| left.art_id.cmp(&right.art_id))
    });
}

fn sort_tile_refs_within_page(tiles: &mut [&DecodedArtTile], options: &TexArtEcAtlasOptions) {
    tiles.sort_by(|left, right| {
        let left_area = sort_area(left, options);
        let right_area = sort_area(right, options);
        right_area
            .cmp(&left_area)
            .then_with(|| left.art_id.cmp(&right.art_id))
    });
}

fn sort_area(tile: &DecodedArtTile, options: &TexArtEcAtlasOptions) -> u32 {
    match effective_packing_mode(options) {
        AtlasPackingMode::MaximumPacking => tile.width as u32 * tile.height as u32,
        AtlasPackingMode::Bc7Oriented => {
            let width_axis = resolve_packing_axis(
                tile.width as u32,
                options.atlas_width,
                options.gutter,
                effective_packing_mode(options),
                true,
            )
            .unwrap_or_else(|| unreachable!("validated before placement"));
            let height_axis = resolve_packing_axis(
                tile.height as u32,
                options.atlas_height,
                options.gutter,
                effective_packing_mode(options),
                true,
            )
            .unwrap_or_else(|| unreachable!("validated before placement"));
            width_axis.alloc_extent * height_axis.alloc_extent
        }
    }
}

fn build_page(
    page_index: u32,
    mut tiles: Vec<DecodedArtTile>,
    options: &TexArtEcAtlasOptions,
) -> eyre::Result<(BuiltPage, Vec<DecodedArtTile>)> {
    // The working page is always a full-size RGBA canvas. Cropping happens only
    // at storage time so slot coordinates remain expressed in atlas-page space.
    let mut allocator = AtlasAllocator::new(size2(
        options.atlas_width as i32,
        options.atlas_height as i32,
    ));
    let mut pixels = vec![0u8; options.atlas_width as usize * options.atlas_height as usize * 4];
    let mut placed_tiles = Vec::new();
    let mut leftovers = Vec::new();
    let mut used_width = 0u32;
    let mut used_height = 0u32;
    let _gutter = i32::from(options.gutter);

    sort_tiles_within_page(&mut tiles, options);

    for tile in tiles {
        // A few EC statics legitimately span the full atlas width. Keep the gutter
        // where it fits, but drop it on a saturated axis so those tiles can still be packed.
        let width_axis = resolve_packing_axis(
            tile.width as u32,
            options.atlas_width,
            options.gutter,
            effective_packing_mode(options),
            true,
        );
        let height_axis = resolve_packing_axis(
            tile.height as u32,
            options.atlas_height,
            options.gutter,
            effective_packing_mode(options),
            true,
        );
        let (Some(width_axis), Some(height_axis)) = (width_axis, height_axis) else {
            eyre::bail!(
                "art tile {} ({}x{}) does not fit into atlas page {}x{} with gutter {}",
                tile.art_id,
                tile.width,
                tile.height,
                options.atlas_width,
                options.atlas_height,
                options.gutter
            );
        };

        if let Some(allocation) = allocator.allocate(size2(
            width_axis.alloc_extent as i32,
            height_axis.alloc_extent as i32,
        )) {
            let inner_x = allocation.rectangle.min.x + width_axis.leading_padding as i32;
            let inner_y = allocation.rectangle.min.y + height_axis.leading_padding as i32;
            blit_rgba_tile(
                &mut pixels,
                options.atlas_width,
                inner_x as u32,
                inner_y as u32,
                tile.width as u32,
                tile.height as u32,
                &tile.rgba,
            )?;
            let filtering_ready = matches!(tile.kind, ArtTileKind::Land);
            if filtering_ready {
                extrude_rgba_rect_edges(
                    &mut pixels,
                    options.atlas_width,
                    options.atlas_height,
                    allocation.rectangle.min.x as u32,
                    allocation.rectangle.min.y as u32,
                    width_axis.alloc_extent,
                    height_axis.alloc_extent,
                    inner_x as u32,
                    inner_y as u32,
                    tile.width as u32,
                    tile.height as u32,
                );
            }

            // Record the furthest texel that carries real image data. The package
            // stores only `used_width x used_height`, while the manifest preserves
            // the original atlas dimensions needed to interpret these coordinates.
            if filtering_ready {
                used_width = used_width.max(allocation.rectangle.min.x as u32 + width_axis.alloc_extent);
                used_height = used_height.max(allocation.rectangle.min.y as u32 + height_axis.alloc_extent);
            } else {
                used_width = used_width.max(inner_x as u32 + width_axis.used_extent);
                used_height = used_height.max(inner_y as u32 + height_axis.used_extent);
            }
            placed_tiles.push(PlacedTile {
                art_id: tile.art_id,
                kind: tile.kind,
                page_tile_index: placed_tiles.len() as u16,
                x: inner_x as u16,
                y: inner_y as u16,
                width: tile.width,
                height: tile.height,
                upscale_factor: tile.upscale_factor,
                upscale_algorithm: tile.upscale_algorithm,
                draw_offset_x: tile.draw_offset_x,
                draw_offset_y: tile.draw_offset_y,
            });
        } else {
            leftovers.push(tile);
        }
    }

    Ok((
        BuiltPage {
            record: TexArtEcPageRecord {
                page_index,
                tile_count: placed_tiles.len() as u32,
                used_width,
                used_height,
                pixel_format: PagePixelFormat::Rgba8888,
            },
            pixels,
            placed_tiles,
        },
        leftovers,
    ))
}

fn blit_rgba_tile(
    dst: &mut [u8],
    dst_width: u32,
    dst_x: u32,
    dst_y: u32,
    tile_width: u32,
    tile_height: u32,
    src: &[u8],
) -> eyre::Result<()> {
    let expected_len = tile_width as usize * tile_height as usize * 4;
    if src.len() != expected_len {
        eyre::bail!(
            "invalid RGBA payload length for tile {}x{}: expected {}, got {}",
            tile_width,
            tile_height,
            expected_len,
            src.len()
        );
    }

    let dst_stride = dst_width as usize * 4;
    let src_stride = tile_width as usize * 4;
    for row in 0..tile_height as usize {
        let src_start = row * src_stride;
        let dst_start = ((dst_y as usize + row) * dst_stride) + dst_x as usize * 4;
        let dst_end = dst_start + src_stride;
        dst[dst_start..dst_end].copy_from_slice(&src[src_start..src_start + src_stride]);
    }

    Ok(())
}

pub fn crop_rgba_page(src: &[u8], src_width: u32, crop_width: u32, crop_height: u32) -> Vec<u8> {
    // The crop is intentionally one-sided: we remove only empty rows/columns from
    // the lower-right region. That avoids rewriting slot coordinates or changing
    // the atlas origin while still cutting a large amount of dead transparent space.
    let mut cropped = vec![0u8; crop_width as usize * crop_height as usize * 4];
    let src_stride = src_width as usize * 4;
    let dst_stride = crop_width as usize * 4;

    for row in 0..crop_height as usize {
        let src_start = row * src_stride;
        let dst_start = row * dst_stride;
        cropped[dst_start..dst_start + dst_stride]
            .copy_from_slice(&src[src_start..src_start + dst_stride]);
    }

    cropped
}

pub fn crop_rgba_page_owned(
    mut src: Vec<u8>,
    src_width: u32,
    crop_width: u32,
    crop_height: u32,
) -> Vec<u8> {
    let dst_len = crop_width as usize * crop_height as usize * 4;
    if crop_width == src_width && dst_len <= src.len() {
        src.truncate(dst_len);
        return src;
    }

    crop_rgba_page(&src, src_width, crop_width, crop_height)
}

pub fn serialize_page_manifest(
    pages: &[BuiltPage],
    options: &TexArtEcAtlasOptions,
) -> eyre::Result<Vec<u8>> {
    // Manifest records tell the reader how to reinterpret cropped payloads as
    // logical atlas pages. `used_width/used_height` describe the stored bytes,
    // while `atlas_width/atlas_height` keep the public coordinate system stable.
    let pixel_format = options.pixel_format;
    let mut bytes = Vec::with_capacity(26 + pages.len() * 16);
    bytes.extend_from_slice(&PAGE_MANIFEST_MAGIC);
    bytes.write_u32::<LittleEndian>(TEX_ART_EC_METADATA_VERSION)?;
    bytes.write_u32::<LittleEndian>(options.atlas_width)?;
    bytes.write_u32::<LittleEndian>(options.atlas_height)?;
    bytes.write_u32::<LittleEndian>(options.gutter as u32)?;
    bytes.push(pixel_format as u8);
    bytes.push(packing_mode_repr(effective_packing_mode(options)));
    bytes.write_u32::<LittleEndian>(pages.len() as u32)?;
    for page in pages {
        bytes.write_u32::<LittleEndian>(page.record.page_index)?;
        bytes.write_u32::<LittleEndian>(page.record.tile_count)?;
        bytes.write_u32::<LittleEndian>(page.record.used_width)?;
        bytes.write_u32::<LittleEndian>(page.record.used_height)?;
    }
    Ok(bytes)
}

pub fn serialize_slot_manifest(
    slots: &[TexArtEcSlotRecord],
    options: &TexArtEcAtlasOptions,
) -> eyre::Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(25 + slots.len() * 28);
    bytes.extend_from_slice(&SLOT_MANIFEST_MAGIC);
    bytes.write_u32::<LittleEndian>(TEX_ART_EC_METADATA_VERSION)?;
    bytes.write_u32::<LittleEndian>(options.atlas_width)?;
    bytes.write_u32::<LittleEndian>(options.atlas_height)?;
    bytes.write_u32::<LittleEndian>(options.gutter as u32)?;
    bytes.push(packing_mode_repr(effective_packing_mode(options)));
    bytes.write_u32::<LittleEndian>(slots.len() as u32)?;
    for slot in slots {
        bytes.write_u32::<LittleEndian>(slot.art_id)?;
        bytes.write_u32::<LittleEndian>(slot.page_index)?;
        bytes.write_u16::<LittleEndian>(slot.page_tile_index)?;
        bytes.write_u16::<LittleEndian>(slot.flags)?;
        bytes.write_u16::<LittleEndian>(slot.x)?;
        bytes.write_u16::<LittleEndian>(slot.y)?;
        bytes.write_u16::<LittleEndian>(slot.width)?;
        bytes.write_u16::<LittleEndian>(slot.height)?;
        bytes.write_u16::<LittleEndian>(slot.upscale_factor.max(1))?;
        bytes.write_u16::<LittleEndian>(slot.upscale_algorithm)?;
        bytes.write_i16::<LittleEndian>(slot.draw_offset_x)?;
        bytes.write_i16::<LittleEndian>(slot.draw_offset_y)?;
    }
    Ok(bytes)
}

/// The slot manifest of a package whose pages are `pixel_format`: the page and slot manifests name one packing mode.
pub fn encode_slot_manifest(
    slots: &[TexArtEcSlotRecord],
    atlas_width: u32,
    atlas_height: u32,
    gutter: u16,
    pixel_format: PagePixelFormat,
) -> eyre::Result<Vec<u8>> {
    serialize_slot_manifest(
        slots,
        &TexArtEcAtlasOptions {
            atlas_width,
            atlas_height,
            gutter,
            compression: CompressionFlag::None,
            upscale: UpscaleFilter::default(),
            upscale_passes: Vec::new(),
            upscale_profile: None,
            pixel_format,
            bc7_rdo_lambda: crate::bc7::DEFAULT_BC7_RDO_LAMBDA,
            bc7_rdo_lookback_blocks: crate::bc7::DEFAULT_BC7_RDO_LOOKBACK_BLOCKS,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tile(art_id: u32, width: u16, height: u16) -> DecodedArtTile {
        DecodedArtTile {
            art_id,
            kind: ArtTileKind::Static,
            width,
            height,
            upscale_factor: 1,
            upscale_algorithm: 0,
            draw_offset_x: 0,
            draw_offset_y: 0,
            rgba: vec![255; width as usize * height as usize * 4],
        }
    }

    #[test]
    fn requeue_path_preserves_all_unplaced_tiles() {
        let merged = merge_unplaced_tiles(
            vec![tile(10, 1, 1), tile(30, 1, 1)],
            vec![tile(20, 1, 1), tile(15, 1, 1)],
            |tile| tile.art_id,
        );

        let ids = merged.into_iter().map(|tile| tile.art_id).collect::<Vec<_>>();
        assert_eq!(ids, vec![10, 15, 20, 30]);
    }

    #[test]
    fn aliased_pixels_keep_owner_scales() {
        use uocf::enhanced::tile_database::ArtSpriteDescriptor;
        let descriptor = |scale| ArtSpriteDescriptor {
            source_tile_id: 77, world_art_scale: scale, legacy_art_scale: 1.5,
            world_window: [0,0,66,66,-33,0], legacy_window: [0,0,44,44,-22,0],
        };
        let art = ArtDefinition {
            definitions: [1u16,2].map(|id| (id, ArtData {
                ec_texture: Some(ArtTexture { texture_id: 77, ..ArtTexture::default() }),
                cc_texture: Some(ArtTexture { texture_id: 88, ..ArtTexture::default() }),
                ..ArtData::default()
            })).into_iter().collect(),
            sprite_descriptors: [(1,descriptor(0.8)),(2,descriptor(1.2))].into_iter().collect(),
        };
        let mut first = TexArtEcSlotRecord::absent(1);
        first.flags = SLOT_FLAG_PRESENT;
        let slots = [first, TexArtEcSlotRecord { art_id: 2, ..first }];
        let world = build_sprite_geometry(&slots, &art).unwrap();
        assert_eq!(world[&1].texture_id, 77);
        assert!((world[&1].legacy_pixel_ratio() - 0.8 / 1.5).abs() < 0.000001);
        assert!((world[&2].legacy_pixel_ratio() - 1.2 / 1.5).abs() < 0.000001);
        let mut classic_only = art.clone();
        classic_only.definitions.values_mut().for_each(|definition| definition.ec_texture = None);
        assert!(build_sprite_geometry(&slots, &classic_only).is_err(), "no block-0 image, no slot to describe");
    }

    #[test]
    fn ordinary_world_windows_retain_the_authored_last_row_and_column() {
        let art = ArtData { tile_type: TileType::Static, ..ArtData::default() };
        let texture = ArtTexture { end_x: 2, end_y: 2, ..ArtTexture::default() };
        let window = selected_art_window(&art, &texture);
        let clip = normalized_source_clip_rect(4, 4, &window);
        let rgba = vec![255; 4 * 4 * 4];
        let (width, height, pixels, _) = crop_rgba_tile_to_bounds(4, 4, rgba, clip).unwrap();
        assert_eq!((width, height, pixels.len()), (3, 3, 36));
        let quad = ArtData { flags: TaeFlag::Rotated, ..art.clone() };
        let window = selected_art_window(&quad, &texture);
        assert_eq!((window.end_x, window.end_y), (2, 2));
        let empty = selected_art_window(&art, &ArtTexture::default());
        assert_eq!(requested_source_window(&empty), requested_source_window(&ArtTexture::default()));
    }

    #[test]
    fn a_borrowed_image_through_a_copied_window_is_unread_unless_the_record_uses_new_art() {
        const ITEM: u16 = 0xA645;
        const BORROWED: u32 = 3209;
        let copied = ArtSpriteDescriptor { source_tile_id: u32::from(ITEM), world_art_scale: 1.0, legacy_art_scale: 1.5,
            world_window: [0, 0, 44, 44, 0, 0], legacy_window: [0, 0, 44, 44, 0, 0] };
        let art = ArtData { ec_texture: Some(ArtTexture { texture_id: BORROWED, ..ArtTexture::default() }),
            ..ArtData::default() };
        assert!(has_unread_copied_window(ITEM, &art, Some(&copied)));
        let own = ArtData { ec_texture: Some(ArtTexture { texture_id: u32::from(ITEM), ..ArtTexture::default() }),
            ..art.clone() };
        assert!(!has_unread_copied_window(ITEM, &own, Some(&copied)), "its own image");
        let authored = ArtSpriteDescriptor { world_window: [0, 0, 60, 80, -8, -20], ..copied.clone() };
        assert!(!has_unread_copied_window(ITEM, &art, Some(&authored)), "a window of its own");
        let new_art = ArtData { flags2: TaeFlag::UseNewArt, ..art.clone() };
        assert!(!has_unread_copied_window(ITEM, &new_art, Some(&copied)), "the Enhanced Client reads it");
        let quad = ArtData { flags: TaeFlag::Rotated, ..art.clone() };
        assert!(!has_unread_copied_window(ITEM, &quad, Some(&copied)), "a camera quad, not a sprite window");
        assert!(!has_unread_copied_window(ITEM, &art, None));
    }

    #[test]
    fn the_cut_share_is_the_alpha_outside_the_cut_window() {
        const SIDE: u16 = 4;
        const OPAQUE: u8 = 255;
        // Full alpha in the left half, a quarter of it in the right.
        let rgba: Vec<u8> = (0..SIDE * SIDE)
            .flat_map(|texel| [0, 0, 0, if texel % SIDE < SIDE / 2 { OPAQUE } else { OPAQUE / 4 }]).collect();
        let window = |end_x, end_y| ArtTexture { end_x, end_y, ..ArtTexture::default() };
        let total = 8.0 * f32::from(OPAQUE) + 8.0 * f32::from(OPAQUE / 4);
        let share = alpha_share_outside(SIDE, SIDE, &rgba, &window(2, 4)).unwrap();
        assert!((share - 8.0 * f32::from(OPAQUE / 4) / total).abs() < 1e-6, "{share}");
        assert_eq!(alpha_share_outside(SIDE, SIDE, &rgba, &window(4, 4)), Some(0.0), "the whole image");
        assert_eq!(alpha_share_outside(SIDE, SIDE, &rgba, &window(0, 0)), Some(0.0), "no window: the whole image");
        assert_eq!(alpha_share_outside(SIDE, SIDE, &vec![0; rgba.len()], &window(2, 4)), None, "no alpha");
    }

    #[test]
    fn bc7_oriented_art_page_is_block_aligned() {
        let options = TexArtEcAtlasOptions {
            atlas_width: 16,
            atlas_height: 16,
            gutter: 1,
            compression: CompressionFlag::None,
            upscale: UpscaleFilter::None,
            upscale_passes: Vec::new(),
            upscale_profile: None,
            pixel_format: PagePixelFormat::Bc7,
            bc7_rdo_lambda: crate::bc7::DEFAULT_BC7_RDO_LAMBDA,
            bc7_rdo_lookback_blocks: crate::bc7::DEFAULT_BC7_RDO_LOOKBACK_BLOCKS,
        };

        let (page, leftovers) = build_page(0, vec![tile(7, 3, 3)], &options).unwrap();
        assert!(leftovers.is_empty());
        assert_eq!(page.placed_tiles.len(), 1);
        let placed = &page.placed_tiles[0];
        assert_eq!(placed.x % 4, 0);
        assert_eq!(placed.y % 4, 0);
        assert_eq!(page.record.used_width % 4, 0);
        assert_eq!(page.record.used_height % 4, 0);
        assert_eq!(placed.width, 3);
        assert_eq!(placed.height, 3);
    }

    #[test]
    fn art_decode_includes_tileart_owned_surface_entries() {
        assert!(should_include_art_tile(TileType::Static));
        assert!(should_include_art_tile(TileType::Solid));
        assert!(should_include_art_tile(TileType::Liquid));
    }

    #[test]
    fn slot_alias_preserves_alias_draw_offset() {
        let mut slots = vec![
            TexArtEcSlotRecord {
                art_id: 0,
                page_index: 2,
                page_tile_index: 3,
                flags: SLOT_FLAG_PRESENT | SLOT_FLAG_STATIC,
                x: 4,
                y: 5,
                width: 6,
                height: 7,
                upscale_factor: 1,
                upscale_algorithm: 0,
                draw_offset_x: 8,
                draw_offset_y: 9,
            },
            TexArtEcSlotRecord::absent(1),
        ];

        apply_slot_aliases(
            &mut slots,
            &[SlotAlias {
                art_id: 1,
                canonical_art_id: 0,
                draw_offset_x: -10,
                draw_offset_y: 11,
            }],
        )
        .unwrap();

        assert_eq!(slots[1].page_index, slots[0].page_index);
        assert_eq!(slots[1].x, slots[0].x);
        assert_eq!(slots[1].y, slots[0].y);
        assert_eq!(slots[1].draw_offset_x, -10);
        assert_eq!(slots[1].draw_offset_y, 11);
    }

    // --- Phase 7: liquid base-eligibility predicate ---

    #[test]
    fn liquid_with_base_role_is_included() {
        assert!(is_base_eligible(
            TileType::Liquid,
            Some(42),
            EcMaterialStableRole::Base,
        ));
    }

    #[test]
    fn liquid_with_secondary_base_role_is_included() {
        assert!(is_base_eligible(
            TileType::Liquid,
            Some(42),
            EcMaterialStableRole::SecondaryBase,
        ));
    }

    #[test]
    fn liquid_with_no_texture_id_is_excluded() {
        assert!(!is_base_eligible(
            TileType::Liquid,
            None,
            EcMaterialStableRole::Base,
        ));
    }

    #[test]
    fn liquid_with_unknown_role_is_excluded_and_other_types_are_not() {
        assert!(!is_base_eligible(TileType::Liquid, Some(42), EcMaterialStableRole::Unknown));
        assert!(is_base_eligible(TileType::Static, Some(42), EcMaterialStableRole::Unknown));
        assert!(is_base_eligible(TileType::Solid, Some(42), EcMaterialStableRole::Unknown));
    }

    #[test]
    fn liquid_exclusion_reasons_are_correct() {
        assert_eq!(
            liquid_exclusion_reason(None, EcMaterialStableRole::Unknown),
            Some(LiquidExclusionReason::LiquidNoBase),
        );
        assert_eq!(
            liquid_exclusion_reason(Some(1), EcMaterialStableRole::Unknown),
            Some(LiquidExclusionReason::LiquidUnknownRole),
        );
        assert_eq!(liquid_exclusion_reason(Some(1), EcMaterialStableRole::Base), None);
    }
}
