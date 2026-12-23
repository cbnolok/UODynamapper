//! Build-time and runtime support for `tex_land_ec.uddp`.
//!
//! Sources one primary EC terrain texture per terrain tile id, using
//! `TerrainDefinition.uop` aliases as the slot ids and the layered terrain
//! material block as the source-texture selector.
//! Package layout:
//! - `pages/{page_index}.rgba8888` or `pages/{page_index}.bc7`: atlas page payloads.
//! - `metadata/pages.bin`: page table with atlas dimensions, occupancy and pixel format.
//! - `metadata/slots.bin`: sparse slot table with one record per land art_id.
//! - `metadata/terrain_provenance.bin`: required terrain-material provenance for each
//!   alias slot, preserving how `TerrainDefinition.uop` collapsed into packed land slots.
//!
//! This package is intentionally richer than a plain atlas:
//! - the slot table is the runtime lookup surface used by the renderer.
//! - the page table describes the packed atlas payloads backing those slots.
//! - the terrain provenance table is required metadata that preserves the semantic
//!   path from TerrainDefinition material entries to alias slots, selected texture ids,
//!   and canonical packed slots.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::progress::{ProgressBar, ProgressStyle};
use log::info;
use rayon::prelude::*;
use serde::Serialize;

use byteorder::{LittleEndian, ReadBytesExt, WriteBytesExt};
use color_eyre::eyre::{self, ContextCompat, WrapErr};
use guillotiere::{size2, AtlasAllocator};

use crate::atlas::bc_encode_device::on_bc7_devices;
use crate::bc7::{
    encode_for_vram_with_bc7_rdo_options_and_stage_progress, Bc7RdoOptions, Bc7ProgressStage,
    preferred_bc7_encoder_backend, ImageExtent, RawImageFormat, VramTextureEncoding,
};
use crate::{
    texture_atlas_packing_mode, AtlasPackingMode, extrude_rgba_rect_edges, resolve_packing_axis,
};
use crate::package_progress::{
    atlas_payload_finish_message, atlas_payload_progress_message, AssetTaskProgress,
    AssetProgressReporter, AssetTaskProgressStage,
    build_and_write_package_with_progress,
};
use crate::conversion_tables::{EC_TERRAIN_OVERRIDES_KDL, TERRAIN_TRANSCODE_KDL};
use crate::page_compression::{atlas_page_compression, BC7_PAGE_COMPRESSION};
use crate::source_paths::{find_first_existing_file, source_path_label_from_dirs};
use udd_assets::tex_art_cc::{page_entry_path, PagePixelFormat};
use uocf::utils::bundled_files;
use udd_assets::tex_land_ec::{
    TexLandEcPageRecord, TexLandEcSlotRecord, TexLandEcTerrainProvenanceRecord,
    MISSING_PAGE_INDEX, MISSING_PAGE_TILE_INDEX, MISSING_SLOT_ID, MISSING_TERRAIN_LAYER_INDEX,
    MISSING_TEXTURE_ID, OVERLAY_SLOT_MANIFEST_MAGIC, SLOT_FLAG_BASE_PAGE, TERRAIN_LAYER_ROLE_NONE,
    TERRAIN_OVERRIDES_SCHEMA, TERRAIN_OVERRIDES_SCHEMA_VERSION, TEX_LAND_EC_METADATA_VERSION,
    TEX_LAND_EC_TERRAIN_PROVENANCE_VERSION,
    UDDP_PAGE_MANIFEST_ENTRY_VPATH, UDDP_SLOT_MANIFEST_ENTRY_VPATH,
    UDDP_TERRAIN_OVERRIDES_ENTRY_VPATH, UDDP_TERRAIN_PROVENANCE_ENTRY_VPATH,
    UDDP_TRANSCODE_ENTRY_VPATH, UDDP_LEGACY_TERRAIN_MAP_ENTRY_VPATH, UDDP_SOURCE_MATERIALS_ENTRY_VPATH,
};
use udd_assets::ec_terrain_overrides::{
    EcTerrainOverrideEntry, EcTerrainOverrides, TerrainIgnoreOverride, TerrainLayerOverride,
    TerrainTextureOverride,
};
use udd_container::xxh64_virtual_path;
use udd_container::{
    AddFileRequest, AddOwnedFileRequest, CompressionFlag, DataType, LookupMode, UddpBuilder,
};
use uocf::enhanced::{
    terrain_definition::{
        TerrainDefinitionEntry, TerrainDefinitionPackage, TerrainLayerClass, TerrainLayerRole,
    },
    textures::{ECImageFormat, TextureFile, Textures},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TerrainTextureSelection {
    slot_id: u32,
    texture_id: u32,
}

pub struct SlotAlias {
    pub art_id: u32,
    pub canonical_art_id: u32,
}

#[derive(Debug, Clone)]
struct DecodedLayerTexture {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

const PAGE_MANIFEST_MAGIC: [u8; 4] = *b"ELPG";
const SLOT_MANIFEST_MAGIC: [u8; 4] = *b"ELSL";
const TERRAIN_PROVENANCE_MAGIC: [u8; 4] = *b"ELTP";
/// Magic, version and record count.
const TERRAIN_PROVENANCE_HEADER_BYTES: usize = 12;
/// Ten u32/i32/f32 fields, the u64 alias flags, the class byte and the role byte.
const TERRAIN_PROVENANCE_RECORD_BYTES: usize = 50;

pub const DEFAULT_ATLAS_PAGE_WIDTH: u32 = 2048;
pub const DEFAULT_ATLAS_PAGE_HEIGHT: u32 = 2048;
pub const DEFAULT_ATLAS_GUTTER: u16 = 1;

#[derive(Debug, Serialize)]
struct TerrainOverridesMetadata {
    schema: &'static str,
    schema_version: u32,
    /// The table's file name only, so the same table packs to the same bytes from any checkout.
    source_path: String,
    override_count: u32,
    active_action_count: u32,
    entries: Vec<TerrainOverrideMetadataEntry>,
}

#[derive(Debug, Serialize)]
struct TerrainOverrideMetadataEntry {
    material_id: u32,
    active_action_count: u32,
    layers: Vec<TerrainLayerMetadata>,
    textures: Vec<TerrainTextureMetadata>,
    ignore: Option<TerrainIgnoreMetadata>,
}

#[derive(Debug, Serialize)]
struct TerrainLayerMetadata {
    role: String,
    texture_id: u32,
    stretch: Option<f32>,
    code: Option<String>,
}

#[derive(Debug, Serialize)]
struct TerrainTextureMetadata {
    texture_id: u32,
    role: Option<String>,
    code: Option<String>,
}

#[derive(Debug, Serialize)]
struct TerrainIgnoreMetadata {
    code: Option<String>,
}

use crate::upscale::{apply_upscale_passes, UpscaleConfig, UpscaleFilter, UpscalePass};
use crate::upscale_profile::{UpscaleImageType, UpscaleProfile, UpscaleTarget};

/// The Zstd level of BC7 land blocks unless the packer is asked for another: the lossy Enhanced land (BC7 with fix C,
/// no RDO, straight colour; decided 2026-11-05, `docs/agent_notes/uddp_anim_format_requirements.md` section 8).
pub const BC7_LAND_PAGE_ZSTD_LEVEL: i32 = crate::page_compression::BC7_PAGE_ZSTD_LEVEL;

/// The land tile ids the runtime resolves to render layers: dynamapper's land page lookup capacity.
const LAND_TILE_ID_COUNT: u32 = 0x4000;

/// The render roles of [`udd_assets::tex_land_ec::TexLandEcPackage::resolve_material_render_layers`] whose alpha is
/// logged for BC7, in its order; the fifth, the animated liquid, is left out.
const ALPHA_LOGGED_RENDER_ROLES: [&str; 4] = ["base", "detail", "mask", "normal"];

#[derive(Clone)]
pub struct TexLandEcAtlasOptions {
    pub atlas_width: u32,
    pub atlas_height: u32,
    pub gutter: u16,
    pub compression: CompressionFlag,
    pub upscale_64: UpscaleConfig,
    pub upscale_128: UpscaleConfig,
    pub upscale_256: UpscaleConfig,
    pub upscale_512: UpscaleConfig,
    pub upscale_64_passes: Vec<UpscalePass>,
    pub upscale_128_passes: Vec<UpscalePass>,
    pub upscale_256_passes: Vec<UpscalePass>,
    pub upscale_512_passes: Vec<UpscalePass>,
    pub upscale_profile: Option<Arc<UpscaleProfile>>,
    pub pixel_format: PagePixelFormat,
    pub bc7_rdo_lambda: f32,
    pub bc7_rdo_lookback_blocks: usize,
    /// The TerrainTranscode.kdl to embed; when unset, the copy shipped with the tools
    /// ([`TERRAIN_TRANSCODE_KDL`]). The package always carries one: it is the only routing table the runtime reads.
    pub transcode_kdl_path: Option<PathBuf>,
    /// The EcTerrainOverrides.kdl to embed; when unset, the copy shipped with the tools
    /// ([`EC_TERRAIN_OVERRIDES_KDL`]). The package always carries it: it is the only terrain overrides table the runtime
    /// reads.
    pub terrain_overrides_kdl_path: Option<PathBuf>,
}

impl Default for TexLandEcAtlasOptions {
    fn default() -> Self {
        Self {
            atlas_width: DEFAULT_ATLAS_PAGE_WIDTH,
            atlas_height: DEFAULT_ATLAS_PAGE_HEIGHT,
            gutter: DEFAULT_ATLAS_GUTTER,
            compression: BC7_PAGE_COMPRESSION,
            upscale_64: UpscaleConfig::default(),
            upscale_128: UpscaleConfig::default(),
            upscale_256: UpscaleConfig::default(),
            upscale_512: UpscaleConfig::default(),
            upscale_64_passes: Vec::new(),
            upscale_128_passes: Vec::new(),
            upscale_256_passes: Vec::new(),
            upscale_512_passes: Vec::new(),
            upscale_profile: None,
            pixel_format: PagePixelFormat::Bc7,
            bc7_rdo_lambda: crate::bc7::NO_BC7_RDO_LAMBDA,
            bc7_rdo_lookback_blocks: crate::bc7::DEFAULT_BC7_RDO_LOOKBACK_BLOCKS,
            transcode_kdl_path: None,
            terrain_overrides_kdl_path: None,
        }
    }
}

fn land_upscale_passes_for(options: &TexLandEcAtlasOptions, texture_id: u32, fallback: &[UpscalePass]) -> Vec<UpscalePass> {
    options
        .upscale_profile
        .as_ref()
        .map(|profile| {
            profile.passes_for(
                UpscaleTarget::new(UpscaleImageType::EcLandTextures, texture_id),
                fallback,
            )
        })
        .unwrap_or_else(|| fallback.to_vec())
}

fn packing_mode_repr(mode: AtlasPackingMode) -> u8 {
    match mode {
        AtlasPackingMode::MaximumPacking => 0,
        AtlasPackingMode::Bc7Oriented => 1,
    }
}

fn effective_packing_mode(options: &TexLandEcAtlasOptions) -> AtlasPackingMode {
    texture_atlas_packing_mode(options.pixel_format)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TexLandEcBuildSummary {
    pub terrain_entry_count: u32,
    pub terrain_alias_ref_count: u32,
    pub unique_alias_slot_count: u32,
    pub unique_source_texture_count: u32,
    pub unique_texture_selection_count: u32,
    pub unique_packed_texture_count: u32,
    pub terrain_override_entry_count: u32,
    pub terrain_override_source: PathBuf,
    pub ignored_source_texture_ids: Vec<u32>,
    pub slot_count: u32,
    pub populated_slot_count: u32,
    pub page_count: u32,
    /// Textures whose slots lie on the base package's pages ([`LandPackageInputs::base_slots`]), not packed here.
    pub base_texture_count: u32,
    pub atlas_width: u32,
    pub atlas_height: u32,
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
    pub rgba: Vec<u8>,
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
}

#[derive(Debug, Clone)]
pub struct BuiltPage {
    pub record: TexLandEcPageRecord,
    pub pixels: Vec<u8>,
    pub placed_tiles: Vec<PlacedTile>,
}

pub const SLOT_FLAG_PRESENT: u16 = 1 << 0;
pub const SLOT_FLAG_LAND: u16 = 1 << 1;
pub const SLOT_FLAG_STATIC: u16 = 1 << 2;

pub fn convert_tex_land_ec_uop_to_tex_land_ec_uddp(
    client_dir: &Path,
    out_file: &Path,
    options: &TexLandEcAtlasOptions,
) -> eyre::Result<TexLandEcBuildSummary> {
    convert_tex_land_ec_uop_to_tex_land_ec_uddp_from_sources(&[client_dir.to_path_buf()], out_file, options)
}

pub fn convert_tex_land_ec_uop_to_tex_land_ec_uddp_from_sources(
    source_dirs: &[PathBuf],
    out_file: &Path,
    options: &TexLandEcAtlasOptions,
) -> eyre::Result<TexLandEcBuildSummary> {
    convert_tex_land_ec_uop_to_tex_land_ec_uddp_from_sources_with_progress(
        source_dirs,
        out_file,
        options,
        |_| {},
        |_| {},
    )
}

pub fn convert_tex_land_ec_uop_to_tex_land_ec_uddp_from_sources_with_progress(
    source_dirs: &[PathBuf],
    out_file: &Path,
    options: &TexLandEcAtlasOptions,
    payload_progress: impl Fn(AssetTaskProgress) + Sync,
    mut package_progress: impl FnMut(udd_container::BuildProgress),
) -> eyre::Result<TexLandEcBuildSummary> {
    validate_options(options)?;

    let terrain_definition_path = find_first_existing_file(source_dirs, &["TerrainDefinition.uop"])
        .ok_or_else(|| eyre::eyre!("missing required file: TerrainDefinition.uop"))?;
    let texture_uop_path = find_first_existing_file(source_dirs, &["Texture.uop"]);

    if texture_uop_path.is_none() {
        eyre::bail!("missing required file: Texture.uop");
    }

    info!(
        "Converting EC Land from TerrainDefinition.uop / Texture.uop to {}",
        out_file.display()
    );
    log::debug!(target: crate::VERBOSE_PACKAGING_TARGET,
        "Using TerrainDefinition.uop: {}",
        source_path_label_from_dirs(source_dirs, &terrain_definition_path)
    );
    if let Some(path) = texture_uop_path.as_ref() {
        log::debug!(target: crate::VERBOSE_PACKAGING_TARGET,
            "Using Texture.uop: {}", source_path_label_from_dirs(source_dirs, path));
    }

    let world_textures = if let Some(texture_uop_path) = texture_uop_path.as_ref() {
        Some(
            Textures::new(texture_uop_path, None, None)
                .wrap_err_with(|| format!("load {}", texture_uop_path.display()))?,
        )
    } else {
        None
    };

    let terrain_definition = TerrainDefinitionPackage::load(&terrain_definition_path)
        .wrap_err("load TerrainDefinition.uop")?;

    convert_tex_land_ec_uop_to_tex_land_ec_uddp_from_loaded_sources_with_progress(
        source_dirs,
        &terrain_definition_path,
        texture_uop_path.as_deref(),
        &terrain_definition,
        world_textures.as_ref(),
        out_file,
        options,
        payload_progress,
        package_progress,
    )
}

pub fn convert_tex_land_ec_uop_to_tex_land_ec_uddp_from_loaded_sources(
    source_dirs: &[PathBuf],
    terrain_definition_path: &Path,
    texture_uop_path: Option<&Path>,
    terrain_definition: &TerrainDefinitionPackage,
    world_textures: Option<&Textures>,
    out_file: &Path,
    options: &TexLandEcAtlasOptions,
) -> eyre::Result<TexLandEcBuildSummary> {
    convert_tex_land_ec_uop_to_tex_land_ec_uddp_from_loaded_sources_with_progress(
        source_dirs,
        terrain_definition_path,
        texture_uop_path,
        terrain_definition,
        world_textures,
        out_file,
        options,
        |_| {},
        |_| {},
    )
}

pub fn convert_tex_land_ec_uop_to_tex_land_ec_uddp_from_loaded_sources_with_progress(
    source_dirs: &[PathBuf],
    terrain_definition_path: &Path,
    texture_uop_path: Option<&Path>,
    terrain_definition: &TerrainDefinitionPackage,
    world_textures: Option<&Textures>,
    out_file: &Path,
    options: &TexLandEcAtlasOptions,
    payload_progress: impl Fn(AssetTaskProgress) + Sync,
    package_progress: impl FnMut(udd_container::BuildProgress),
) -> eyre::Result<TexLandEcBuildSummary> {
    validate_options(options)?;
    // Before the decode and the packing, so a missing or invalid table fails at once.
    let transcode = read_transcode_kdl(options.transcode_kdl_path.as_deref())?;
    let terrain_overrides = read_terrain_overrides_kdl(options.terrain_overrides_kdl_path.as_deref())?;
    let legacy_terrain_map_csv = match find_first_existing_file(source_dirs, &["GameData.uop"]) {
        Some(game_data_path) => {
            let source_map = uocf::enhanced::legacy_terrain_map::LegacyTerrainMap::load(&game_data_path)
                .wrap_err_with(|| format!("load original EC terrain routing from {}", game_data_path.display()))?;
            info!("Preserving {} original EC terrain routes and their subtypes from GameData.uop", source_map.routes.len());
            Some(source_map.source_csv)
        }
        None => None,
    };

    info!(
        "Converting EC Land from TerrainDefinition.uop / Texture.uop to {}",
        out_file.display()
    );
    log::debug!(target: crate::VERBOSE_PACKAGING_TARGET,
        "Using TerrainDefinition.uop: {}",
        source_path_label_from_dirs(source_dirs, terrain_definition_path)
    );
    if let Some(path) = texture_uop_path {
        log::debug!(target: crate::VERBOSE_PACKAGING_TARGET,
            "Using Texture.uop: {}", source_path_label_from_dirs(source_dirs, path));
    }

    build_land_package(
        LandPackageInputs {
            terrain_definition,
            textures: LandTexturePool::Single(world_textures),
            transcode,
            legacy_terrain_map_csv,
            terrain_overrides,
            extra_entries: Vec::new(),
            base_slots: HashMap::new(),
        },
        out_file,
        options,
        payload_progress,
        package_progress,
    )
}

/// The `Texture.uop` each land texture id is read from.
pub(crate) enum LandTexturePool<'a> {
    /// Every id from one client's textures (the Enhanced land), or from none.
    Single(Option<&'a Textures>),
    /// Each id from the client chosen for it (the Kingdom Reborn land); an id not listed is missing.
    PerTexture(HashMap<u32, &'a Textures>),
}

impl<'a> LandTexturePool<'a> {
    fn textures_for(&self, texture_id: u32) -> Option<&'a Textures> {
        match self {
            Self::Single(textures) => *textures,
            Self::PerTexture(by_texture_id) => by_texture_id.get(&texture_id).copied(),
        }
    }
}

/// An entry a land package carries beside the Enhanced land layout's own (the Kingdom Reborn grunge texture).
pub(crate) struct ExtraLandEntry {
    pub virtual_path: &'static str,
    pub data_type: DataType,
    pub compression: CompressionFlag,
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// What a land package is built from, beside the options.
pub(crate) struct LandPackageInputs<'a> {
    /// The definitions, alias flags in the Enhanced Client layout.
    pub terrain_definition: &'a TerrainDefinitionPackage,
    pub textures: LandTexturePool<'a>,
    /// `metadata/transcode.bin`: the routing table's path (or label) and its KDL text.
    pub transcode: (PathBuf, Vec<u8>),
    /// `metadata/legacy_terrain_map.csv`, when there is one.
    pub legacy_terrain_map_csv: Option<Vec<u8>>,
    pub terrain_overrides: LoadedTerrainOverrides,
    pub extra_entries: Vec<ExtraLandEntry>,
    /// The textures left to the base package (the Enhanced land under the Kingdom Reborn overlay), each with the base
    /// package's slot: they are not decoded or packed, and their slots, and the land slots aliasing them, are the base
    /// slot with [`SLOT_FLAG_BASE_PAGE`]. Empty for a full package.
    pub base_slots: HashMap<u32, TexLandEcSlotRecord>,
}

/// Builds a package in the `tex_land_ec.uddp` layout: the Enhanced land and the Kingdom Reborn land
/// ([`crate::textures::tex_land_kr`]) share it, so they differ only in their inputs.
pub(crate) fn build_land_package(
    inputs: LandPackageInputs<'_>,
    out_file: &Path,
    options: &TexLandEcAtlasOptions,
    payload_progress: impl Fn(AssetTaskProgress) + Sync,
    mut package_progress: impl FnMut(udd_container::BuildProgress),
) -> eyre::Result<TexLandEcBuildSummary> {
    let LandPackageInputs {
        terrain_definition,
        textures,
        transcode: (transcode_kdl_path, transcode_bytes),
        legacy_terrain_map_csv,
        terrain_overrides,
        extra_entries,
        base_slots,
    } = inputs;
    let payload_progress_reporter = AssetProgressReporter::new(payload_progress);
    let payload_progress = |progress| payload_progress_reporter.report(progress);

    let terrain_entry_count = terrain_definition.entries.len() as u32;
    let terrain_alias_ref_count = terrain_definition
        .entries
        .iter()
        .map(|entry| entry.aliases.len() as u32)
        .sum();
    let terrain_override_layers_by_material = terrain_override_layers_by_material(&terrain_overrides.overrides);
    let terrain_override_texture_ids = terrain_override_layers_by_material
        .values()
        .flat_map(|layers| layers.keys().copied())
        .collect::<BTreeSet<_>>();
    let land_slot_ids = terrain_definition.land_slot_ids();
    let source_texture_ids = terrain_definition
        .land_source_texture_ids()
        .into_iter()
        .chain(terrain_override_texture_ids.iter().copied())
        .collect::<BTreeSet<_>>();
    let unique_alias_slot_count = land_slot_ids.len() as u32;
    let selections = terrain_definition
        .texture_selections()
        .into_iter()
        .map(|(slot_id, texture_id)| TerrainTextureSelection {
            slot_id,
            texture_id,
        })
        .collect::<Vec<_>>();
    let unique_source_texture_count = source_texture_ids.len() as u32;
    let unique_texture_selection_count = selections.len() as u32;
    let (decoded_tiles, base_slot_records, aliases, texture_slot_by_texture_id, ignored_source_texture_ids) =
        decode_present_tiles(
            &textures,
            terrain_definition,
            &terrain_override_texture_ids,
            &base_slots,
            options,
            &payload_progress,
        )?;
    let slot_count = land_slot_ids
        .iter()
        .copied()
        .chain(decoded_tiles.iter().map(|tile| tile.art_id))
        .chain(base_slot_records.iter().map(|slot| slot.art_id))
        .max()
        .map(|max_id| max_id + 1)
        .unwrap_or(0);
    let unique_packed_texture_count = decoded_tiles.len() as u32;
    let base_texture_count = base_slot_records.len() as u32;

    let (pages, mut slot_records) =
        pack_tiles_into_pages(decoded_tiles, slot_count, options, &payload_progress)?;
    for base_slot in base_slot_records {
        slot_records[base_slot.art_id as usize] = base_slot;
    }
    apply_slot_aliases(&mut slot_records, &aliases)?;
    let populated_slot_count = slot_records.iter().filter(|slot| slot.is_present()).count() as u32;

    // Build provenance after packing so canonical_slot_id reflects the real packed slot.
    let terrain_provenance = build_terrain_provenance_records(
        terrain_definition,
        &selections,
        &texture_slot_by_texture_id,
        &terrain_override_layers_by_material,
    );

    let page_manifest = serialize_page_manifest(&pages, options)?;
    let slot_manifest = serialize_slot_manifest(&slot_records, options)?;
    let terrain_provenance_manifest = serialize_terrain_provenance_manifest(&terrain_provenance)?;
    let terrain_overrides_manifest =
        serialize_terrain_overrides_metadata_from_overrides(&terrain_overrides.path, &terrain_overrides.overrides)?;
    let terrain_override_entry_count = terrain_overrides_manifest.entry_count;

    let mut package = UddpBuilder::new(LookupMode::VirtualPathHash);
    package.add_file(AddFileRequest {
        data_type: DataType::Metadata as u8,
        compression: CompressionFlag::ZstdNoDict,
        width: 0,
        height: 0,
        virtual_path: Some(UDDP_PAGE_MANIFEST_ENTRY_VPATH),
        path_hash64: None,
        id: None,
        data: &page_manifest,
    })?;
    package.add_file(AddFileRequest {
        data_type: DataType::Metadata as u8,
        compression: CompressionFlag::ZstdNoDict,
        width: 0,
        height: 0,
        virtual_path: Some(UDDP_SLOT_MANIFEST_ENTRY_VPATH),
        path_hash64: None,
        id: None,
        data: &slot_manifest,
    })?;
    package.add_file(AddFileRequest {
        data_type: DataType::Metadata as u8,
        compression: CompressionFlag::ZstdNoDict,
        width: 0,
        height: 0,
        virtual_path: Some(UDDP_TERRAIN_PROVENANCE_ENTRY_VPATH),
        path_hash64: None,
        id: None,
        data: &terrain_provenance_manifest,
    })?;
    package.add_file(AddFileRequest {
        data_type: DataType::Metadata as u8,
        compression: CompressionFlag::ZstdNoDict,
        width: 0,
        height: 0,
        virtual_path: Some(UDDP_TERRAIN_OVERRIDES_ENTRY_VPATH),
        path_hash64: None,
        id: None,
        data: &terrain_overrides_manifest.bytes,
    })?;

    info!("Embedding terrain routing from {}", transcode_kdl_path.display());
    package.add_file(AddFileRequest {
        data_type: DataType::Metadata as u8,
        compression: CompressionFlag::ZstdNoDict,
        width: 0,
        height: 0,
        virtual_path: Some(UDDP_TRANSCODE_ENTRY_VPATH),
        path_hash64: None,
        id: None,
        data: &transcode_bytes,
    })?;

    if let Some(legacy_terrain_map_csv) = legacy_terrain_map_csv.as_ref() {
        package.add_file(AddFileRequest {
            data_type: DataType::Metadata as u8,
            compression: CompressionFlag::ZstdNoDict,
            width: 0,
            height: 0,
            virtual_path: Some(UDDP_LEGACY_TERRAIN_MAP_ENTRY_VPATH),
            path_hash64: None,
            id: None,
            data: legacy_terrain_map_csv,
        })?;
    }

    let source_materials = serde_json::to_vec(&terrain_definition.entries)?;
    package.add_file(AddFileRequest {
        data_type: DataType::Metadata as u8,
        compression: CompressionFlag::ZstdNoDict,
        width: 0,
        height: 0,
        virtual_path: Some(UDDP_SOURCE_MATERIALS_ENTRY_VPATH),
        path_hash64: None,
        id: None,
        data: &source_materials,
    })?;
    for entry in extra_entries {
        package.add_owned_file(AddOwnedFileRequest {
            data_type: entry.data_type as u8,
            compression: entry.compression,
            width: entry.width,
            height: entry.height,
            virtual_path: Some(entry.virtual_path.to_owned()),
            path_hash64: None,
            id: None,
            data: entry.data,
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
        "EC land atlas pages",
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
                .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} applying BC7 RDO to EC land atlas pages ({eta})")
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
            rdo_pb.finish_with_message("BC7 RDO applied to EC land atlas pages");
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
            .iter()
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
                (
                    page_entry_path(page.record.page_index, pixel_format),
                    crop_rgba_page(
                        &page.pixels,
                        options.atlas_width,
                        page.record.used_width,
                        page.record.used_height,
                    ),
                    page.record.used_width,
                    page.record.used_height,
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
        "EC land atlas pages",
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
    if use_bc7 {
        log_translucent_texels_per_render_role(out_file, &pages)?;
    }

    Ok(TexLandEcBuildSummary {
        terrain_entry_count,
        terrain_alias_ref_count,
        unique_alias_slot_count,
        unique_source_texture_count,
        unique_texture_selection_count,
        unique_packed_texture_count,
        terrain_override_entry_count,
        terrain_override_source: terrain_overrides.path,
        ignored_source_texture_ids,
        slot_count,
        populated_slot_count,
        page_count: pages.len() as u32,
        base_texture_count,
        atlas_width: options.atlas_width,
        atlas_height: options.atlas_height,
    })
}

/// Texels with alpha below 255 in the lossless pages, over the distinct textures of one render role.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct TranslucentTexelTally {
    texture_count: u32,
    translucent_texture_count: u32,
    texel_count: u64,
    translucent_texel_count: u64,
}

/// Counts the texels whose alpha is below 255 in one `width` x `height` rect of an RGBA page `page_width` texels wide.
fn tally_translucent_texels(
    tally: &mut TranslucentTexelTally,
    rgba: &[u8],
    page_width: usize,
    (x, y, width, height): (usize, usize, usize, usize),
) {
    const RGBA_CHANNELS: usize = 4;
    const ALPHA_CHANNEL: usize = 3;
    let translucent = (y..y + height)
        .map(|row| {
            let start = (row * page_width + x) * RGBA_CHANNELS;
            rgba[start..start + width * RGBA_CHANNELS]
                .chunks_exact(RGBA_CHANNELS)
                .filter(|texel| texel[ALPHA_CHANNEL] < u8::MAX)
                .count() as u64
        })
        .sum::<u64>();
    tally.texture_count += 1;
    tally.translucent_texture_count += u32::from(translucent > 0);
    tally.texel_count += (width * height) as u64;
    tally.translucent_texel_count += translucent;
}

/// Logs, per render role, the texels whose alpha is below 255 in the lossless pages: BC7 keeps straight colour and codes
/// alpha with it, so this is where its alpha error can show. The roles come from the written package, read as the
/// runtime reads them: a tile without a base layer binds its effective slot as the base.
fn log_translucent_texels_per_render_role(out_file: &Path, pages: &[BuiltPage]) -> eyre::Result<()> {
    let package = udd_assets::tex_land_ec::TexLandEcPackage::load(out_file)
        .wrap_err_with(|| format!("reopen {} to count alpha per render role", out_file.display()))?;
    let mut slots_by_role: [BTreeSet<u32>; ALPHA_LOGGED_RENDER_ROLES.len()] = Default::default();
    for tile_id in 0..LAND_TILE_ID_COUNT {
        let layers = package.resolve_material_render_layers(tile_id);
        if layers[0].as_ref().and_then(|layer| layer.runtime_slot_id).is_some() {
            for (slots, layer) in slots_by_role.iter_mut().zip(&layers) {
                slots.extend(layer.as_ref().and_then(|layer| layer.runtime_slot_id));
            }
        } else {
            slots_by_role[0].extend(package.resolve_effective_runtime_slot_id(tile_id));
        }
    }
    let pages_by_index = pages.iter().map(|page| (page.record.page_index, page)).collect::<HashMap<_, _>>();
    let page_width = package.atlas_width() as usize;
    for (role, slots) in ALPHA_LOGGED_RENDER_ROLES.iter().zip(&slots_by_role) {
        // Aliased slots share one packed texture: count each rect once.
        let rects = slots
            .iter()
            .filter_map(|&slot_id| package.slots().get(slot_id as usize))
            // A slot on the base package's pages is counted with that package.
            .filter(|slot| slot.is_present() && !slot.is_base_page())
            .map(|slot| (slot.page_index, slot.x, slot.y, slot.width, slot.height))
            .collect::<BTreeSet<_>>();
        let mut tally = TranslucentTexelTally::default();
        for (page_index, x, y, width, height) in rects {
            let page = pages_by_index
                .get(&page_index)
                .ok_or_else(|| eyre::eyre!("EC land slot on missing page {page_index}"))?;
            tally_translucent_texels(
                &mut tally,
                &page.pixels,
                page_width,
                (usize::from(x), usize::from(y), usize::from(width), usize::from(height)),
            );
        }
        info!(
            "EC land BC7, {role} role: {} of {} texels ({} of {} textures) have alpha below 255",
            tally.translucent_texel_count,
            tally.texel_count,
            tally.translucent_texture_count,
            tally.texture_count
        );
    }
    Ok(())
}

pub(crate) fn validate_options(options: &TexLandEcAtlasOptions) -> eyre::Result<()> {
    if options.atlas_width == 0 || options.atlas_height == 0 {
        eyre::bail!("atlas dimensions must be greater than zero");
    }
    if options.atlas_width > u16::MAX as u32 || options.atlas_height > u16::MAX as u32 {
        eyre::bail!("atlas dimensions must fit into metadata u16 fields");
    }
    if options.pixel_format == PagePixelFormat::Bc7
        && (options.atlas_width % 4 != 0 || options.atlas_height % 4 != 0)
    {
        eyre::bail!("BC7 compression requires atlas dimensions divisible by 4");
    }
    Ok(())
}

/// The terrain routing table to embed, and its bytes: the one given, else the copy shipped with the tools.
pub(crate) fn read_transcode_kdl(given: Option<&Path>) -> eyre::Result<(PathBuf, Vec<u8>)> {
    let path = bundled_files::resolve(given, TERRAIN_TRANSCODE_KDL)?;
    let bytes = fs::read(&path).wrap_err_with(|| format!("read {}", path.display()))?;
    // The runtime reads the embedded copy strictly; reject a file it would not read.
    let text = std::str::from_utf8(&bytes).wrap_err_with(|| format!("{}: not UTF-8 text", path.display()))?;
    udd_assets::eckr_terrain_kdl::EckrTerrainRouting::from_str(&path.display().to_string(), text)?;
    Ok((path, bytes))
}

struct SerializedTerrainOverridesMetadata {
    bytes: Vec<u8>,
    entry_count: u32,
}

pub(crate) struct LoadedTerrainOverrides {
    path: PathBuf,
    overrides: EcTerrainOverrides,
}

/// The terrain overrides table to embed, read strictly: the one given, else the copy shipped with the tools.
pub(crate) fn read_terrain_overrides_kdl(given: Option<&Path>) -> eyre::Result<LoadedTerrainOverrides> {
    let path = bundled_files::resolve(given, EC_TERRAIN_OVERRIDES_KDL)?;
    let overrides = EcTerrainOverrides::load(&path)?;
    Ok(LoadedTerrainOverrides { path, overrides })
}

fn serialize_terrain_overrides_metadata(
    path: &Path,
) -> eyre::Result<SerializedTerrainOverridesMetadata> {
    let overrides = EcTerrainOverrides::load(path)?;
    serialize_terrain_overrides_metadata_from_overrides(path, &overrides)
}

fn serialize_terrain_overrides_metadata_from_overrides(
    path: &Path,
    overrides: &EcTerrainOverrides,
) -> eyre::Result<SerializedTerrainOverridesMetadata> {
    let mut entries = overrides
        .to_map()
        .into_values()
        .filter(|entry| entry.active_action_count() > 0)
        .map(terrain_override_metadata_entry)
        .collect::<Vec<_>>();
    entries.sort_by_key(|entry| entry.material_id);

    let active_action_count = entries
        .iter()
        .map(|entry| entry.active_action_count)
        .sum::<u32>();
    let metadata = TerrainOverridesMetadata {
        schema: TERRAIN_OVERRIDES_SCHEMA,
        schema_version: TERRAIN_OVERRIDES_SCHEMA_VERSION,
        source_path: path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string()),
        override_count: entries.len() as u32,
        active_action_count,
        entries,
    };
    let entry_count = metadata.override_count;
    let mut bytes = serde_json::to_vec_pretty(&metadata)
        .wrap_err_with(|| format!("serialize terrain overrides metadata from {}", path.display()))?;
    bytes.push(b'\n');

    Ok(SerializedTerrainOverridesMetadata { bytes, entry_count })
}

#[derive(Debug, Clone, Copy)]
struct TerrainLayerProvenance {
    layer_index: u32,
    texture_repetition: f32,
    /// The role of a source item by position; `None` for an override or missing layer.
    role: Option<TerrainLayerRole>,
}

/// The texture ids the terrain overrides table names, which the land packs beside the definitions' own.
pub(crate) fn terrain_override_texture_ids(terrain_overrides: &LoadedTerrainOverrides) -> BTreeSet<u32> {
    terrain_override_layers_by_material(&terrain_overrides.overrides)
        .values()
        .flat_map(|layers| layers.keys().copied())
        .collect()
}

fn terrain_override_layers_by_material(
    overrides: &EcTerrainOverrides,
) -> HashMap<u32, BTreeMap<u32, TerrainLayerProvenance>> {
    let mut layers_by_material = HashMap::<u32, BTreeMap<u32, TerrainLayerProvenance>>::new();
    for (material_id, entry) in overrides.to_map() {
        let layers = layers_by_material.entry(material_id).or_default();
        for (index, layer) in entry.layers.iter().enumerate() {
            layers.insert(
                layer.texture,
                TerrainLayerProvenance {
                    layer_index: index as u32,
                    texture_repetition: layer.stretch.unwrap_or(1.0),
                    role: None,
                },
            );
        }
        for texture in &entry.textures {
            layers.entry(texture.texture).or_insert(TerrainLayerProvenance {
                layer_index: MISSING_TERRAIN_LAYER_INDEX,
                texture_repetition: 1.0,
                role: None,
            });
        }
    }
    layers_by_material
}

fn terrain_override_metadata_entry(entry: EcTerrainOverrideEntry) -> TerrainOverrideMetadataEntry {
    TerrainOverrideMetadataEntry {
        material_id: entry.id,
        active_action_count: entry.active_action_count() as u32,
        layers: entry
            .layers
            .into_iter()
            .map(terrain_layer_metadata)
            .collect(),
        textures: entry
            .textures
            .into_iter()
            .map(terrain_texture_metadata)
            .collect(),
        ignore: entry.ignore.map(terrain_ignore_metadata),
    }
}

fn terrain_layer_metadata(layer: TerrainLayerOverride) -> TerrainLayerMetadata {
    TerrainLayerMetadata {
        role: layer.role,
        texture_id: layer.texture,
        stretch: layer.stretch,
        code: layer.code,
    }
}

fn terrain_texture_metadata(texture: TerrainTextureOverride) -> TerrainTextureMetadata {
    TerrainTextureMetadata {
        texture_id: texture.texture,
        role: texture.role,
        code: texture.code,
    }
}

fn terrain_ignore_metadata(ignore: TerrainIgnoreOverride) -> TerrainIgnoreMetadata {
    TerrainIgnoreMetadata { code: ignore.code }
}

fn build_terrain_provenance_records(
    terrain_definition: &TerrainDefinitionPackage,
    selections: &[TerrainTextureSelection],
    texture_slot_by_texture_id: &HashMap<u32, u32>,
    override_layers_by_material: &HashMap<u32, BTreeMap<u32, TerrainLayerProvenance>>,
) -> Vec<TexLandEcTerrainProvenanceRecord> {
    let selected_texture_by_slot = selections
        .iter()
        .map(|selection| (selection.slot_id, selection.texture_id))
        .collect::<HashMap<_, _>>();

    let mut records = Vec::new();
    for entry in &terrain_definition.entries {
        let primary = terrain_primary_provenance(entry);
        let runtime_slot_id = entry
            .runtime_slot_ids()
            .first()
            .copied()
            .unwrap_or(entry.id);
        for alias in &entry.aliases {
            let provenance_slot_id = if alias.legacy_land_id == 0 {
                runtime_slot_id
            } else {
                alias.legacy_land_id
            };
            // Every source item gets its own record: when a material repeats a texture (item 0 and item 1 the same,
            // for example), each item keeps its layer index and stretch, so item 0 still resolves.
            let mut selected_layers = BTreeMap::<u32, Vec<TerrainLayerProvenance>>::new();
            if let Some(texture) = entry.texture.as_ref() {
                for (layer_index, layer) in texture.layers.iter().enumerate() {
                    if let Some(texture_id) = layer.texture_id {
                        selected_layers.entry(texture_id).or_default().push(TerrainLayerProvenance {
                            layer_index: layer_index as u32,
                            texture_repetition: layer.texture_repetition,
                            role: Some(texture.layer_role(layer_index)),
                        });
                    }
                }
            }
            if let Some(selected_texture_id) = selected_texture_by_slot.get(&provenance_slot_id).copied() {
                selected_layers.entry(selected_texture_id).or_insert_with(|| vec![TerrainLayerProvenance {
                    layer_index: MISSING_TERRAIN_LAYER_INDEX,
                    texture_repetition: 1.0,
                    role: None,
                }]);
            }
            if let Some(override_layers) = override_layers_by_material.get(&entry.id) {
                // An override layer replaces every source record of its texture.
                selected_layers.extend(override_layers.iter().map(|(texture_id, layer)| (*texture_id, vec![*layer])));
            }

            if selected_layers.is_empty() {
                selected_layers.insert(
                    MISSING_TEXTURE_ID,
                    vec![TerrainLayerProvenance {
                        layer_index: MISSING_TERRAIN_LAYER_INDEX,
                        texture_repetition: 0.0,
                        role: None,
                    }],
                );
            }

            // The records of a repeated texture go last item first: the surface-like statics take the stretch of a
            // texture's first record, and the last item's is the one that matches them (CoolLava repeats 2000103 at
            // 6 then 4, and the lava items' own tileart draws it at 4).
            for (selected_texture_id, selected_layer) in selected_layers
                .into_iter()
                .flat_map(|(texture_id, layers)| layers.into_iter().rev().map(move |layer| (texture_id, layer)))
            {
                let canonical_slot_id = texture_slot_by_texture_id
                    .get(&selected_texture_id)
                    .copied()
                    .unwrap_or(MISSING_SLOT_ID);
                records.push(TexLandEcTerrainProvenanceRecord {
                    material_id: entry.id,
                    material_name_id: entry.name_index as i32,
                    alias_count_index: alias.subtype,
                    alias_slot_id: alias.legacy_land_id,
                    alias_tile_flags: alias.tile_flags,
                    selected_texture_id,
                    canonical_slot_id,
                    selected_layer_index: selected_layer.layer_index,
                    selected_texture_repetition: selected_layer.texture_repetition,
                    primary_texture_id: primary.texture_id,
                    primary_layer_index: primary.layer_index,
                    layer_class: entry.layer_class(),
                    selected_layer_role: selected_layer.role,
                });
            }
        }
    }

    // A stable sort: the records of a repeated texture keep the order above.
    records.sort_by_key(|record| {
        (
            record.alias_slot_id,
            record.material_id,
            record.alias_count_index,
            record.selected_texture_id,
        )
    });
    records
}

#[derive(Debug, Clone, Copy)]
struct TerrainPrimaryProvenance {
    texture_id: u32,
    layer_index: u32,
}

/// The primary item by the client's rule ([`TerrainLayerClass::primary_item`]).
fn terrain_primary_provenance(entry: &TerrainDefinitionEntry) -> TerrainPrimaryProvenance {
    match entry.primary_texture_layer() {
        Some((position, layer)) => TerrainPrimaryProvenance {
            texture_id: layer.texture_id.unwrap_or(MISSING_TEXTURE_ID),
            layer_index: position as u32,
        },
        None => TerrainPrimaryProvenance {
            texture_id: MISSING_TEXTURE_ID,
            layer_index: MISSING_TERRAIN_LAYER_INDEX,
        },
    }
}

/// The decoded textures to pack, the slots of the textures left to the base package (`base_slots`, each given its own
/// slot id as a packed one would be), the land slot aliases, the slot of each texture and the textures found nowhere.
fn decode_present_tiles(
    textures: &LandTexturePool<'_>,
    terrain_definition: &TerrainDefinitionPackage,
    override_texture_ids: &BTreeSet<u32>,
    base_slots: &HashMap<u32, TexLandEcSlotRecord>,
    options: &TexLandEcAtlasOptions,
    task_progress: &(impl Fn(AssetTaskProgress) + Sync),
) -> eyre::Result<(
    Vec<DecodedArtTile>,
    Vec<TexLandEcSlotRecord>,
    Vec<SlotAlias>,
    HashMap<u32, u32>,
    Vec<u32>,
)> {
    // Pack raw terrain source textures directly. Runtime terrain shading can
    // decide how to combine them later; build-time packing should not flatten
    // layered materials into one representative image.
    let mut decoded_tiles: Vec<DecodedArtTile> = Vec::new();
    let mut base_slot_records = Vec::new();
    let mut aliases = Vec::new();
    let mut texture_slot_by_texture_id = HashMap::new();
    let mut ignored_source_texture_ids = Vec::new();
    let texture_ids = terrain_definition
        .land_source_texture_ids()
        .into_iter()
        .chain(override_texture_ids.iter().copied())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let mut next_synthetic_slot_id = terrain_definition
        .land_slot_ids()
        .into_iter()
        .next_back()
        .map(|max_id| max_id + 1)
        .unwrap_or(0);

    let texture_pb = ProgressBar::new(texture_ids.len() as u64);
    texture_pb.set_style(ProgressStyle::default_bar()
        .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} extracting unique EC land textures ({eta})")
        .unwrap()
        .progress_chars("#>-"));
    let texture_total = texture_ids.len() as u64;
    task_progress(AssetTaskProgress {
        stage: AssetTaskProgressStage::Extracting,
        completed: 0,
        total: texture_total,
    });
    let texture_completed = AtomicU64::new(0);
    let decoded_textures = texture_ids
        .par_iter()
        .map(
            |&texture_id| -> eyre::Result<(u32, Option<DecodedLayerTexture>)> {
                let decoded = if base_slots.contains_key(&texture_id) {
                    None
                } else {
                    decode_layer_texture_rgba(texture_id, textures.textures_for(texture_id))?
                };
                texture_pb.inc(1);
                let completed = texture_completed
                    .fetch_add(1, Ordering::Relaxed)
                    .saturating_add(1)
                    .min(texture_total);
                task_progress(AssetTaskProgress {
                    stage: AssetTaskProgressStage::Extracting,
                    completed,
                    total: texture_total,
                });
                Ok((texture_id, decoded))
            },
        )
        .collect::<Vec<_>>();
    texture_pb.finish_with_message("Unique EC land textures extracted");

    decoded_tiles.reserve(texture_ids.len());
    for (&texture_id, decoded_texture) in texture_ids.iter().zip(decoded_textures) {
        let (decoded_texture_id, decoded) = decoded_texture?;
        debug_assert_eq!(texture_id, decoded_texture_id);
        // Slot ids go in texture order whichever package holds the pixels, so they match a full package's.
        if let Some(base_slot) = base_slots.get(&texture_id) {
            let slot_id = next_synthetic_slot_id;
            next_synthetic_slot_id += 1;
            texture_slot_by_texture_id.insert(texture_id, slot_id);
            base_slot_records.push(TexLandEcSlotRecord {
                art_id: slot_id,
                flags: base_slot.flags | SLOT_FLAG_BASE_PAGE,
                ..*base_slot
            });
            continue;
        }
        let Some(mut decoded) = decoded else {
            ignored_source_texture_ids.push(texture_id);
            continue;
        };

        let upscale_config = match (decoded.width, decoded.height) {
            (64, 64) => Some((&options.upscale_64, options.upscale_64_passes.as_slice())),
            (128, 128) => Some((&options.upscale_128, options.upscale_128_passes.as_slice())),
            (256, 256) => Some((&options.upscale_256, options.upscale_256_passes.as_slice())),
            (512, 512) => Some((&options.upscale_512, options.upscale_512_passes.as_slice())),
            _ => None,
        };

        if let Some((cfg, passes)) = upscale_config {
            let passes = land_upscale_passes_for(options, texture_id, passes);
            if !passes.is_empty() {
                let (width, height, rgba, _, _) =
                    apply_upscale_passes(decoded.width, decoded.height, &decoded.rgba, &passes);
                decoded.width = width;
                decoded.height = height;
                decoded.rgba = rgba;
            } else if cfg.target_size > 0 && !matches!(cfg.filter, UpscaleFilter::None) {
                let rgba = cfg.filter.apply_to_size(
                    decoded.width,
                    decoded.height,
                    &decoded.rgba,
                    cfg.target_size,
                    cfg.target_size,
                );
                decoded.width = cfg.target_size;
                decoded.height = cfg.target_size;
                decoded.rgba = rgba;
            }
        }

        let synthetic_slot_id = next_synthetic_slot_id;
        next_synthetic_slot_id += 1;
        texture_slot_by_texture_id.insert(texture_id, synthetic_slot_id);

        decoded_tiles.push(DecodedArtTile {
            art_id: synthetic_slot_id,
            kind: ArtTileKind::Land,
            width: decoded.width as u16,
            height: decoded.height as u16,
            rgba: decoded.rgba,
        });
    }

    let pb = ProgressBar::new(terrain_definition.entries.len() as u64);
    pb.set_style(ProgressStyle::default_bar()
        .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} aliasing land slots ({eta})")
        .unwrap()
        .progress_chars("#>-"));
    let alias_total = terrain_definition.entries.len() as u64;
    task_progress(AssetTaskProgress {
        stage: AssetTaskProgressStage::Extracting,
        completed: 0,
        total: alias_total,
    });

    let texture_selection_by_slot = terrain_definition
        .texture_selections()
        .into_iter()
        .collect::<HashMap<_, _>>();
    let mut claimed_slots = HashSet::new();

    for (index, entry) in terrain_definition.entries.iter().enumerate() {
        pb.inc(1);
        task_progress(AssetTaskProgress {
            stage: AssetTaskProgressStage::Extracting,
            completed: (index + 1) as u64,
            total: alias_total,
        });

        let claimed_aliases = entry
            .runtime_slot_ids()
            .into_iter()
            .filter(|slot_id| claimed_slots.insert(*slot_id))
            .collect::<Vec<_>>();

        if claimed_aliases.is_empty() {
            continue;
        }

        let canonical_texture_id = claimed_aliases
            .iter()
            .find_map(|slot_id| texture_selection_by_slot.get(slot_id).copied())
            .or_else(|| entry.primary_texture_id());

        let Some(canonical_texture_id) = canonical_texture_id else {
            continue;
        };

        let Some(&canonical_slot_id) = texture_slot_by_texture_id.get(&canonical_texture_id) else {
            continue;
        };

        for alias_art_id in claimed_aliases {
            if alias_art_id == canonical_slot_id {
                continue;
            }
            aliases.push(SlotAlias {
                art_id: alias_art_id,
                canonical_art_id: canonical_slot_id,
            });
        }
    }
    pb.finish_with_message("Land slots aliased");

    decoded_tiles.sort_by(|left, right| {
        let left_area = left.width as u32 * left.height as u32;
        let right_area = right.width as u32 * right.height as u32;
        right_area
            .cmp(&left_area)
            .then_with(|| left.art_id.cmp(&right.art_id))
    });

    Ok((
        decoded_tiles,
        base_slot_records,
        aliases,
        texture_slot_by_texture_id,
        ignored_source_texture_ids,
    ))
}

/// A terrain layer image from `Texture.uop`. Classic land comes from `tex_land_cc.uddp`, so the EC
/// legacy-art pool (`LegacyTexture.uop`) is not read; on the shipped client every terrain layer id
/// resolves from `Texture.uop`.
fn decode_layer_texture_rgba(
    texture_id: u32,
    world_textures: Option<&Textures>,
) -> eyre::Result<Option<DecodedLayerTexture>> {
    let file = match world_textures {
        Some(world_textures) => find_layer_texture_file(texture_id, world_textures)?,
        None => None,
    };

    let decoded = if let Some(file) = file {
        let rgba = file.decode_to_rgba8()?;
        Some(DecodedLayerTexture {
            width: rgba.width(),
            height: rgba.height(),
            rgba: rgba.into_raw(),
        })
    } else {
        None
    };

    Ok(decoded)
}

/// The file of a terrain layer texture id in `world_textures`: its `build/worldart/land/` variant, else the id's own.
pub(crate) fn find_layer_texture_file(texture_id: u32, world_textures: &Textures) -> eyre::Result<Option<TextureFile>> {
    let world_terrain_hash = texture_path_hash("build/worldart/land/", texture_id, ".dds");
    match world_textures.get_from_hash(world_terrain_hash, None, ECImageFormat::DDS)? {
        Some(file) => Ok(Some(file)),
        None => world_textures.get_from_id(texture_id),
    }
}

fn texture_path_hash(prefix: &str, texture_id: u32, suffix: &str) -> u64 {
    let mut path_buf = [0u8; 64];
    let len = {
        let full_len = path_buf.len();
        let mut slice = &mut path_buf[..];
        write!(slice, "{prefix}{texture_id:08}{suffix}")
            .expect("texture path fits stack buffer");
        full_len - slice.len()
    };
    let path = unsafe { std::str::from_utf8_unchecked(&path_buf[..len]) };
    uocf::uop_container::hash::hash_file_name_single(path)
}

pub fn apply_slot_aliases(
    slots: &mut [TexLandEcSlotRecord],
    aliases: &[SlotAlias],
) -> eyre::Result<()> {
    for alias in aliases {
        let canonical = *slots
            .get(alias.canonical_art_id as usize)
            .context("canonical tex_land_ec slot outside slot table")?;
        let slot = slots
            .get_mut(alias.art_id as usize)
            .context("alias tex_land_ec slot outside slot table")?;
        if !canonical.is_present() {
            eyre::bail!(
                "canonical tex_land_ec slot {} missing while applying alias {}",
                alias.canonical_art_id,
                alias.art_id
            );
        }
        *slot = TexLandEcSlotRecord {
            art_id: alias.art_id,
            ..canonical
        };
    }
    Ok(())
}

pub fn pack_tiles_into_pages(
    tiles: Vec<DecodedArtTile>,
    slot_count: u32,
    options: &TexLandEcAtlasOptions,
    task_progress: &(impl Fn(AssetTaskProgress) + Sync),
) -> eyre::Result<(Vec<BuiltPage>, Vec<TexLandEcSlotRecord>)> {
    // Preserve the dense land-id address space in metadata even though the packed
    // payload contains only present tiles. Runtime lookup then becomes a single array read.
    let mut pages = Vec::new();
    let mut slot_records = (0..slot_count)
        .map(TexLandEcSlotRecord::absent)
        .collect::<Vec<_>>();
    let mut remaining = tiles;
    let total_tiles = remaining.len() as u64;
    let mut page_index = 0u32;
    let pb = ProgressBar::new(total_tiles);
    pb.set_style(ProgressStyle::default_bar()
        .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} {msg} ({eta})")
        .unwrap()
        .progress_chars("#>-"));
    pb.set_message("creating EC land atlas pages");
    task_progress(AssetTaskProgress {
        stage: AssetTaskProgressStage::PackingAtlas,
        completed: 0,
        total: total_tiles,
    });
    let mut packed_tiles = 0u64;

    while !remaining.is_empty() {
        pb.set_message(format!("creating EC land atlas page {page_index}"));
        let (page, leftovers) = build_page(page_index, remaining, options)?;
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
            *slot = TexLandEcSlotRecord {
                art_id: placed.art_id,
                page_index,
                page_tile_index: placed.page_tile_index,
                flags: placed.kind.slot_flags(),
                x: placed.x,
                y: placed.y,
                width: placed.width,
                height: placed.height,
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
        remaining = leftovers;
        page_index += 1;
    }

    pb.finish_with_message(format!("EC land atlas pages created ({page_index} pages)"));

    Ok((pages, slot_records))
}

fn build_page(
    page_index: u32,
    mut tiles: Vec<DecodedArtTile>,
    options: &TexLandEcAtlasOptions,
) -> eyre::Result<(BuiltPage, Vec<DecodedArtTile>)> {
    // Assemble into a full-size RGBA page first, then store a cropped payload later.
    // This keeps placement logic and manifest coordinates expressed in one atlas space.
    let mut allocator = AtlasAllocator::new(size2(
        options.atlas_width as i32,
        options.atlas_height as i32,
    ));
    let mut pixels = vec![0u8; options.atlas_width as usize * options.atlas_height as usize * 4];
    let mut placed_tiles = Vec::new();
    let mut leftovers = Vec::new();
    let mut used_width = 0u32;
    let mut used_height = 0u32;

    sort_tiles_within_page(&mut tiles, options);

    for tile in tiles {
        // Some EC land textures already span the full atlas width or height.
        // In that case a symmetric gutter would make them mathematically impossible
        // to place, so drop the gutter only on the overflowing axis.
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

            // Store the occupied rectangle in texel space. The package writer crops
            // to exactly this rectangle, which is why wide but short land strips can
            // compress so well compared with saving whole 2048x2048 pages verbatim.
            used_width = used_width.max(allocation.rectangle.min.x as u32 + width_axis.alloc_extent);
            used_height = used_height.max(allocation.rectangle.min.y as u32 + height_axis.alloc_extent);
            placed_tiles.push(PlacedTile {
                art_id: tile.art_id,
                kind: tile.kind,
                page_tile_index: placed_tiles.len() as u16,
                x: inner_x as u16,
                y: inner_y as u16,
                width: tile.width,
                height: tile.height,
            });
        } else {
            leftovers.push(tile);
        }
    }

    Ok((
        BuiltPage {
            record: TexLandEcPageRecord {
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

fn sort_tiles_within_page(tiles: &mut [DecodedArtTile], options: &TexLandEcAtlasOptions) {
    if effective_packing_mode(options) != AtlasPackingMode::Bc7Oriented {
        return;
    }

    tiles.sort_by(|left, right| {
        let left_area = sort_area(left, options);
        let right_area = sort_area(right, options);
        right_area
            .cmp(&left_area)
            .then_with(|| left.art_id.cmp(&right.art_id))
    });
}

fn sort_area(tile: &DecodedArtTile, options: &TexLandEcAtlasOptions) -> u32 {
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
    // Copy only the occupied top-left rectangle into the stored payload. Readers use
    // the manifest's `used_*` bounds to reconstruct the compact buffer correctly and
    // the slot metadata still points into the original logical atlas coordinate space.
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

pub fn serialize_page_manifest(
    pages: &[BuiltPage],
    options: &TexLandEcAtlasOptions,
) -> eyre::Result<Vec<u8>> {
    // The manifest separates two concerns: logical atlas dimensions for consumers,
    // and compact stored bounds for I/O. That split is what lets the package shrink
    // aggressively without changing any slot coordinates.
    let pixel_format = options.pixel_format;
    let mut bytes = Vec::with_capacity(26 + pages.len() * 16);
    bytes.extend_from_slice(&PAGE_MANIFEST_MAGIC);
    bytes.write_u32::<LittleEndian>(TEX_LAND_EC_METADATA_VERSION)?;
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
    slots: &[TexLandEcSlotRecord],
    options: &TexLandEcAtlasOptions,
) -> eyre::Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(25 + slots.len() * 20);
    // A table with slots on base pages has its own magic, which a reader unaware of them refuses.
    let base_page_layout = slots.iter().any(|slot| slot.is_base_page());
    bytes.extend_from_slice(if base_page_layout { &OVERLAY_SLOT_MANIFEST_MAGIC } else { &SLOT_MANIFEST_MAGIC });
    bytes.write_u32::<LittleEndian>(TEX_LAND_EC_METADATA_VERSION)?;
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
    }
    Ok(bytes)
}

/// The slot manifest of a package whose pages are `pixel_format`: the page and slot manifests name one packing mode.
pub fn encode_slot_manifest(
    slots: &[TexLandEcSlotRecord],
    atlas_width: u32,
    atlas_height: u32,
    gutter: u16,
    pixel_format: PagePixelFormat,
) -> eyre::Result<Vec<u8>> {
    serialize_slot_manifest(
        slots,
        &TexLandEcAtlasOptions {
            atlas_width,
            atlas_height,
            gutter,
            compression: CompressionFlag::None,
            upscale_64: UpscaleConfig::default(),
            upscale_128: UpscaleConfig::default(),
            upscale_256: UpscaleConfig::default(),
            upscale_512: UpscaleConfig::default(),
            upscale_64_passes: Vec::new(),
            upscale_128_passes: Vec::new(),
            upscale_256_passes: Vec::new(),
            upscale_512_passes: Vec::new(),
            upscale_profile: None,
            pixel_format,
            bc7_rdo_lambda: crate::bc7::DEFAULT_BC7_RDO_LAMBDA,
            bc7_rdo_lookback_blocks: crate::bc7::DEFAULT_BC7_RDO_LOOKBACK_BLOCKS,
            transcode_kdl_path: None,
            terrain_overrides_kdl_path: None,
        },
    )
}

pub fn serialize_terrain_provenance_manifest(
    records: &[TexLandEcTerrainProvenanceRecord],
) -> eyre::Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(
        TERRAIN_PROVENANCE_HEADER_BYTES + records.len() * TERRAIN_PROVENANCE_RECORD_BYTES,
    );
    bytes.extend_from_slice(&TERRAIN_PROVENANCE_MAGIC);
    bytes.write_u32::<LittleEndian>(TEX_LAND_EC_TERRAIN_PROVENANCE_VERSION)?;
    bytes.write_u32::<LittleEndian>(records.len() as u32)?;
    for record in records {
        bytes.write_u32::<LittleEndian>(record.material_id)?;
        bytes.write_i32::<LittleEndian>(record.material_name_id)?;
        bytes.write_u32::<LittleEndian>(record.alias_count_index)?;
        bytes.write_u32::<LittleEndian>(record.alias_slot_id)?;
        bytes.write_u64::<LittleEndian>(record.alias_tile_flags)?;
        bytes.write_u32::<LittleEndian>(record.selected_texture_id)?;
        bytes.write_u32::<LittleEndian>(record.canonical_slot_id)?;
        bytes.write_u32::<LittleEndian>(record.selected_layer_index)?;
        bytes.write_f32::<LittleEndian>(record.selected_texture_repetition)?;
        bytes.write_u32::<LittleEndian>(record.primary_texture_id)?;
        bytes.write_u32::<LittleEndian>(record.primary_layer_index)?;
        bytes.write_u8(record.layer_class as u8)?;
        bytes.write_u8(record.selected_layer_role.map_or(TERRAIN_LAYER_ROLE_NONE, |role| role as u8))?;
    }
    Ok(bytes)
}

pub fn encode_terrain_provenance_manifest(
    records: &[TexLandEcTerrainProvenanceRecord],
) -> eyre::Result<Vec<u8>> {
    serialize_terrain_provenance_manifest(records)
}

#[cfg(test)]
mod tests {
    use super::*;
    use uocf::enhanced::terrain_definition::{
        TerrainDefinitionEntry, TerrainDefinitionPackage, TerrainDefinitionTexture,
        TerrainDefinitionTextureLayer, TerrainDefinitionTileAlias,
    };

    fn tile(art_id: u32, width: u16, height: u16) -> DecodedArtTile {
        DecodedArtTile {
            art_id,
            kind: ArtTileKind::Static,
            width,
            height,
            rgba: vec![255; width as usize * height as usize * 4],
        }
    }

    /// Only texels below full alpha count, inside the rect; a texture counts as translucent once.
    #[test]
    fn translucent_texels_are_counted_inside_their_rect() {
        const PAGE_WIDTH: usize = 4;
        const PAGE_HEIGHT: usize = 3;
        const OPAQUE: [u8; 4] = [10, 20, 30, 255];
        const TRANSLUCENT: [u8; 4] = [10, 20, 30, 254];
        let mut rgba = OPAQUE.repeat(PAGE_WIDTH * PAGE_HEIGHT);
        for (x, y) in [(1, 1), (2, 1), (3, 2)] {
            let start = (y * PAGE_WIDTH + x) * TRANSLUCENT.len();
            rgba[start..start + TRANSLUCENT.len()].copy_from_slice(&TRANSLUCENT);
        }
        let mut tally = TranslucentTexelTally::default();
        tally_translucent_texels(&mut tally, &rgba, PAGE_WIDTH, (1, 1, 2, 2));
        tally_translucent_texels(&mut tally, &rgba, PAGE_WIDTH, (0, 0, 1, 1));
        assert_eq!(
            tally,
            TranslucentTexelTally { texture_count: 2, translucent_texture_count: 1, texel_count: 5, translucent_texel_count: 2 }
        );
    }

    #[test]
    fn bc7_oriented_land_page_is_block_aligned() {
        let options = TexLandEcAtlasOptions {
            atlas_width: 16,
            atlas_height: 16,
            gutter: 1,
            compression: CompressionFlag::None,
            upscale_64: UpscaleConfig::default(),
            upscale_128: UpscaleConfig::default(),
            upscale_256: UpscaleConfig::default(),
            upscale_512: UpscaleConfig::default(),
            upscale_64_passes: Vec::new(),
            upscale_128_passes: Vec::new(),
            upscale_256_passes: Vec::new(),
            upscale_512_passes: Vec::new(),
            upscale_profile: None,
            pixel_format: PagePixelFormat::Bc7,
            bc7_rdo_lambda: crate::bc7::DEFAULT_BC7_RDO_LAMBDA,
            bc7_rdo_lookback_blocks: crate::bc7::DEFAULT_BC7_RDO_LOOKBACK_BLOCKS,
            transcode_kdl_path: None,
            terrain_overrides_kdl_path: None,
        };

        let (page, leftovers) = build_page(0, vec![tile(11, 3, 3)], &options).unwrap();
        assert!(leftovers.is_empty());
        assert_eq!(page.placed_tiles.len(), 1);
        let placed = &page.placed_tiles[0];
        assert_eq!(placed.x % 4, 0);
        assert_eq!(placed.y % 4, 0);
        assert_eq!(page.record.used_width % 4, 0);
        assert_eq!(page.record.used_height % 4, 0);
    }

    #[test]
    fn terrain_provenance_includes_layer_only_texture_ids() {
        let terrain_definition = TerrainDefinitionPackage {
            entries: vec![TerrainDefinitionEntry {
                id: 13,
                name_index: 0,
                aliases: vec![TerrainDefinitionTileAlias {
                    subtype: 0,
                    legacy_land_id: 581,
                    tile_flags: 0,
                }],
                texture: Some(TerrainDefinitionTexture {
                    layers: vec![
                        TerrainDefinitionTextureLayer {
                            texture_id: Some(2000130),
                            texture_repetition: 1.0,
                            ..Default::default()
                        },
                        TerrainDefinitionTextureLayer {
                            texture_id: Some(2000131),
                            texture_repetition: 4.0,
                            sampler_index: 1,
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                }),
                ..Default::default()
            }],
        };
        let selections = vec![TerrainTextureSelection {
            slot_id: 581,
            texture_id: 2000131,
        }];
        let texture_slot_by_texture_id =
            HashMap::from([(2000130, 9001), (2000131, 9002), (2000132, 9003)]);
        let override_texture_ids = HashMap::from([(
            13,
            BTreeMap::from([(
                2000132,
                TerrainLayerProvenance {
                    layer_index: 2,
                    texture_repetition: 6.0,
                    role: None,
                },
            )]),
        )]);

        let records = build_terrain_provenance_records(
            &terrain_definition,
            &selections,
            &texture_slot_by_texture_id,
            &override_texture_ids,
        );

        assert!(records.iter().any(|record| {
            record.material_id == 13
                && record.alias_slot_id == 581
                && record.selected_texture_id == 2000130
                && record.canonical_slot_id == 9001
        }));
        assert!(records.iter().any(|record| {
            record.material_id == 13
                && record.alias_slot_id == 581
                && record.selected_texture_id == 2000131
                && record.canonical_slot_id == 9002
        }));
        assert!(records.iter().any(|record| {
            record.material_id == 13
                && record.alias_slot_id == 581
                && record.selected_texture_id == 2000132
                && record.canonical_slot_id == 9003
                && record.selected_layer_index == 2
                && record.selected_texture_repetition == 6.0
        }));
        // The primary is item 0 for a default layer, whatever its stretch.
        for record in &records {
            assert_eq!(record.primary_texture_id, 2000130);
            assert_eq!(record.primary_layer_index, 0);
            assert_eq!(record.layer_class, TerrainLayerClass::Default);
        }
        let role_of = |texture_id: u32| {
            records.iter().find(|record| record.selected_texture_id == texture_id).map(|record| record.selected_layer_role)
        };
        assert_eq!(role_of(2000130), Some(Some(TerrainLayerRole::ColourA)));
        assert_eq!(role_of(2000131), Some(Some(TerrainLayerRole::ColourB)));
        assert_eq!(role_of(2000132), Some(None));
    }

    /// A texture that several items repeat gets one record per item, last item first, each with its own layer
    /// index, stretch and role; an override of that texture replaces them all.
    #[test]
    fn terrain_provenance_keeps_every_item_of_a_repeated_texture() {
        const MATERIAL: u32 = 156;
        const ALIAS_SLOT: u32 = 10156;
        const REPEATED: u32 = 2000101;
        const MASK: u32 = 1000003;
        const REPEATED_SLOT: u32 = 9001;
        const MASK_SLOT: u32 = 9002;
        const UNUSED_POSITION: usize = 3;
        const OVERRIDDEN_MATERIAL: u32 = 157;
        const OVERRIDE_LAYER: u32 = 1;
        const OVERRIDE_STRETCH: f32 = 2.0;
        // Items [REPEATED @ 4, REPEATED @ 4, MASK @ 16, REPEATED @ 1], as the shipped "Light Sandstone corners".
        const ITEMS: [(u32, f32); 4] = [(REPEATED, 4.0), (REPEATED, 4.0), (MASK, 16.0), (REPEATED, 1.0)];
        let entry = |id: u32| TerrainDefinitionEntry {
            id,
            aliases: vec![TerrainDefinitionTileAlias { subtype: 0, legacy_land_id: ALIAS_SLOT, tile_flags: 0 }],
            texture: Some(TerrainDefinitionTexture {
                layers: ITEMS
                    .iter()
                    .map(|&(texture_id, texture_repetition)| TerrainDefinitionTextureLayer {
                        texture_id: Some(texture_id),
                        texture_repetition,
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let terrain_definition = TerrainDefinitionPackage { entries: vec![entry(MATERIAL), entry(OVERRIDDEN_MATERIAL)] };
        let texture_slot_by_texture_id = HashMap::from([(REPEATED, REPEATED_SLOT), (MASK, MASK_SLOT)]);
        let overrides = HashMap::from([(
            OVERRIDDEN_MATERIAL,
            BTreeMap::from([(
                REPEATED,
                TerrainLayerProvenance { layer_index: OVERRIDE_LAYER, texture_repetition: OVERRIDE_STRETCH, role: None },
            )]),
        )]);

        let records = build_terrain_provenance_records(&terrain_definition, &[], &texture_slot_by_texture_id, &overrides);

        let repeated = |material_id: u32| {
            records
                .iter()
                .filter(|record| record.material_id == material_id && record.selected_texture_id == REPEATED)
                .map(|record| (record.selected_layer_index, record.selected_texture_repetition, record.selected_layer_role))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            repeated(MATERIAL),
            vec![
                (UNUSED_POSITION as u32, 1.0, Some(TerrainLayerClass::Default.role(UNUSED_POSITION))),
                (1, 4.0, Some(TerrainLayerRole::ColourB)),
                (0, 4.0, Some(TerrainLayerRole::ColourA)),
            ]
        );
        assert_eq!(repeated(OVERRIDDEN_MATERIAL), vec![(OVERRIDE_LAYER, OVERRIDE_STRETCH, None)]);
        assert!(records
            .iter()
            .all(|record| record.selected_texture_id != REPEATED || record.canonical_slot_id == REPEATED_SLOT));
    }

    #[test]
    fn terrain_override_metadata_preserves_reviewed_codes() {
        let path = std::env::temp_dir().join(format!(
            "ec_terrain_overrides_metadata_test_{}.kdl",
            std::process::id()
        ));
        std::fs::write(
            &path,
            r#"
terrain 52 {
    layer "t0" tex=2000510 stretch=5.0 code="reviewed_layer_texture"
}
"#,
        )
        .expect("write override fixture");

        let manifest = serialize_terrain_overrides_metadata(&path)
            .expect("serialize terrain override metadata");
        let json = String::from_utf8(manifest.bytes).expect("metadata json is utf8");
        let _ = std::fs::remove_file(&path);

        assert_eq!(manifest.entry_count, 1);
        assert!(json.contains("\"schema\": \"tex_land_ec_terrain_overrides\""));
        assert!(json.contains("\"material_id\": 52"));
        assert!(json.contains("\"code\": \"reviewed_layer_texture\""));
        assert!(json.contains("\"texture_id\": 2000510"));
    }

    /// The record names the table by file name, so two checkouts pack the same table to the same bytes.
    #[test]
    fn terrain_overrides_metadata_is_the_same_from_any_checkout() {
        let shipped = EC_TERRAIN_OVERRIDES_KDL.checkout_dir().join(EC_TERRAIN_OVERRIDES_KDL.relative_path());
        let root = std::env::temp_dir().join(format!("ec_terrain_overrides_checkouts_{}", std::process::id()));
        let copies = ["checkout_a", "checkout_b"].map(|checkout| {
            let dir = root.join(checkout).join("assets");
            std::fs::create_dir_all(&dir).unwrap();
            let copy = dir.join(shipped.file_name().unwrap());
            std::fs::copy(&shipped, &copy).unwrap();
            copy
        });

        let [first, second] = copies.map(|copy| serialize_terrain_overrides_metadata(&copy).unwrap().bytes);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(first, second);
        let json: serde_json::Value = serde_json::from_slice(&first).unwrap();
        assert_eq!(json["source_path"], "EcTerrainOverrides.kdl");
    }

    /// No table given: the shipped one. A given table must exist and read strictly.
    #[test]
    fn the_routing_table_defaults_to_the_shipped_one_and_must_be_valid() {
        let (shipped, bytes) = read_transcode_kdl(None).expect("the shipped routing table");
        assert_eq!(shipped, TERRAIN_TRANSCODE_KDL.checkout_dir().join(TERRAIN_TRANSCODE_KDL.relative_path()));
        assert_eq!(bytes, std::fs::read(&shipped).unwrap());

        let dir = std::env::temp_dir().join(format!("ec_terrain_transcode_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let missing = dir.join("missing.kdl");
        let error = read_transcode_kdl(Some(&missing)).unwrap_err().to_string();
        assert!(error.contains(&missing.display().to_string()), "{error}");

        let invalid = dir.join("invalid.kdl");
        std::fs::write(&invalid, "row 1 2\n").unwrap();
        let error = read_transcode_kdl(Some(&invalid)).unwrap_err().to_string();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(error.contains("unknown node `row`"), "{error}");
    }

    /// No terrain overrides table given: the shipped one. A given table must exist and read strictly.
    #[test]
    fn the_terrain_overrides_default_to_the_shipped_table_and_must_be_valid() {
        let shipped = read_terrain_overrides_kdl(None).expect("the shipped terrain overrides");
        assert_eq!(shipped.path, EC_TERRAIN_OVERRIDES_KDL.checkout_dir().join(EC_TERRAIN_OVERRIDES_KDL.relative_path()));

        let dir = std::env::temp_dir().join(format!("ec_terrain_overrides_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let missing = dir.join("missing.kdl");
        let error = read_terrain_overrides_kdl(Some(&missing)).err().expect("a missing table").to_string();
        assert!(error.contains(&missing.display().to_string()), "{error}");

        let invalid = dir.join("invalid.kdl");
        std::fs::write(&invalid, "row 1 2\n").unwrap();
        let error = read_terrain_overrides_kdl(Some(&invalid)).err().expect("an invalid table").to_string();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(error.contains("unknown node `row`"), "{error}");
    }

    /// The textures left to the base package take the slot ids a full package gives them, in texture order, with the
    /// base slot's page and rect, and the land slots aliasing them copy that slot; they are not decoded.
    #[test]
    fn textures_left_to_the_base_keep_their_slot_ids_and_the_base_slot() {
        const LAND_SLOT: u32 = 581;
        const FIRST_TEXTURE: u32 = 2_000_130;
        const SECOND_TEXTURE: u32 = 2_000_131;
        const BASE_PAGE: u32 = 4;
        const BASE_X: u16 = 64;
        const BASE_SIDE: u16 = 128;
        let terrain_definition = TerrainDefinitionPackage {
            entries: vec![TerrainDefinitionEntry {
                id: 13,
                name_index: 0,
                aliases: vec![TerrainDefinitionTileAlias { subtype: 0, legacy_land_id: LAND_SLOT, tile_flags: 0 }],
                texture: Some(TerrainDefinitionTexture {
                    layers: [FIRST_TEXTURE, SECOND_TEXTURE].into_iter()
                        .map(|texture_id| TerrainDefinitionTextureLayer {
                            texture_id: Some(texture_id), texture_repetition: 1.0, ..Default::default()
                        })
                        .collect(),
                    ..Default::default()
                }),
                ..Default::default()
            }],
        };
        let base_slot = |texture_index: u16| TexLandEcSlotRecord {
            art_id: 0,
            page_index: BASE_PAGE,
            page_tile_index: texture_index,
            flags: SLOT_FLAG_PRESENT | SLOT_FLAG_LAND,
            x: BASE_X * texture_index,
            y: 0,
            width: BASE_SIDE,
            height: BASE_SIDE,
        };
        let base_slots = HashMap::from([(FIRST_TEXTURE, base_slot(0)), (SECOND_TEXTURE, base_slot(1))]);

        // No textures to read from: a texture the base does not hold would be found nowhere.
        let (decoded, base_records, aliases, slot_by_texture, ignored) = decode_present_tiles(
            &LandTexturePool::Single(None), &terrain_definition, &BTreeSet::new(), &base_slots,
            &TexLandEcAtlasOptions::default(), &|_| {},
        )
        .unwrap();

        assert!(decoded.is_empty() && ignored.is_empty());
        let first_slot = LAND_SLOT + 1;
        assert_eq!(slot_by_texture, HashMap::from([(FIRST_TEXTURE, first_slot), (SECOND_TEXTURE, first_slot + 1)]));
        assert_eq!(base_records.len(), 2);
        for (record, texture_index) in base_records.iter().zip(0..) {
            assert_eq!(*record, TexLandEcSlotRecord {
                art_id: first_slot + u32::from(texture_index),
                flags: SLOT_FLAG_PRESENT | SLOT_FLAG_LAND | SLOT_FLAG_BASE_PAGE,
                ..base_slot(texture_index)
            });
        }

        let mut slots = (0..first_slot + 2).map(TexLandEcSlotRecord::absent).collect::<Vec<_>>();
        for record in &base_records {
            slots[record.art_id as usize] = *record;
        }
        apply_slot_aliases(&mut slots, &aliases).unwrap();
        assert_eq!(slots[LAND_SLOT as usize], TexLandEcSlotRecord { art_id: LAND_SLOT, ..base_records[0] });
        assert!(slots[LAND_SLOT as usize].is_base_page());
    }
}
