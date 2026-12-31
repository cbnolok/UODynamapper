//! Build-time and runtime support for `tex_art_cc.uddp`.
//!
//! Package layout:
//! - `pages/{page_index}.rgba8888` or `pages/{page_index}.bc7`: atlas page payloads.
//!   When BC7 compression is enabled each page is block-compressed on the BC encode device before
//!   being stored in the UDDP container. RGBA pages are stored uncompressed (TODO: compress them with zstd instead).
//! - `metadata/pages.bin`: page table with atlas dimensions, per-page occupancy, and
//!   the pixel format used for each page.
//! - `metadata/slots.bin`: sparse slot table with one record per `art_id`, including
//!   empty slots from `artidx.mul`.
//! - `masks/{page_index}.bin`: the grey masks of the page's slots, the texels a hue recolours of an item whose hue
//!   leaves the others their colour (tiledata's PartialHue); no entry for a page without one.
//!
//! This module has two layers:
//! - build-time conversion code that reads classic client art, decodes only the
//!   present tiles, and packs them into atlas pages.
//! - runtime loading code that treats the resulting package as a sparse slot table
//!   plus page table, so the renderer can jump directly from `art_id` to page/rect.
//!
//! The key high-level contract is that the slot table is authoritative for lookup,
//! while the page payloads are just backing storage for the rectangles referenced
//! by those slots. Empty records are kept on purpose so classic `art_id` lookups
//! stay O(1) and preserve the original sparse address space.

use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::progress::{ProgressBar, ProgressStyle};
use log::info;
use rayon::prelude::*;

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
use crate::classic_patches::{load_verdata_if_enabled, ClassicPatchOptions};
use crate::classic_sources::{resolve_classic_art_source, SourceFormat, SourceFormatPreference};
use crate::package_progress::{
    atlas_payload_finish_message, atlas_payload_progress_message, AssetTaskProgress,
    AssetProgressReporter, AssetTaskProgressStage,
    build_and_write_package_with_progress,
};
use crate::page_compression::{atlas_page_compression, BC7_PAGE_COMPRESSION};
use crate::source_paths::source_path_label;
use crate::upscale_profile::{UpscaleImageType, UpscaleProfile, UpscaleTarget};
use udd_container::xxh64_virtual_path;
use uocf::classic::art::{ArtMap, ArtSource};
use uocf::classic::tiledata::TileData;
use uocf::utils::path::find_file_ignoring_case;

use crate::upscale::{apply_upscale_passes, UpscaleFilter, UpscalePass};

use udd_assets::tex_art_cc::{
    grey_mask_entry_path, grey_mask_words, page_entry_path, TexArtCcPageRecord, TexArtCcSlotRecord, PagePixelFormat,
    GREY_MASK_WORD_TEXELS, MISSING_PAGE_INDEX, MISSING_PAGE_TILE_INDEX, PAGE_MANIFEST_ENTRY_PATH, SLOT_FLAG_GREY_MASK,
    SLOT_FLAG_LAND, SLOT_FLAG_PRESENT, SLOT_FLAG_STATIC, SLOT_MANIFEST_ENTRY_PATH, PAGE_MANIFEST_MAGIC,
    SLOT_MANIFEST_MAGIC, TEX_ART_CC_METADATA_VERSION,
};
use udd_container::{
    AddFileRequest, AddOwnedFileRequest, CompressionFlag, DataType, LookupMode, UddpBuilder,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TexArtCcBuildSummary {
    pub slot_count: u32,
    pub populated_slot_count: u32,
    pub page_count: u32,
    pub atlas_width: u32,
    pub atlas_height: u32,
}

/// The tile data file the Classic art is packed against, looked up ignoring case. The Classic client reads every art
/// id, flag and height from tiledata.mul and never from tileart.uop (`docs/client_research/ghidra-cc-tileart`), so the
/// Classic client folder the art comes from must hold it.
pub const TEX_ART_CC_TILEDATA_FILE_NAME: &str = "tiledata.mul";

/// The tiledata.mul of `classic_dir`, the Classic client folder the art is read from. `tex_art_cc` requires it: a
/// folder without it is an error naming the folder.
pub fn find_tex_art_cc_tiledata(classic_dir: &Path) -> eyre::Result<PathBuf> {
    find_file_ignoring_case(classic_dir, TEX_ART_CC_TILEDATA_FILE_NAME).ok_or_else(|| {
        eyre::eyre!(
            "missing {TEX_ART_CC_TILEDATA_FILE_NAME} in the Classic client folder {}: tex_art_cc reads the static \
             art's tile data from it",
            classic_dir.display()
        )
    })
}

/// The tiledata.mul `tex_art_cc` would read from `source_dirs`: the one in the folder the Classic art comes from.
pub fn resolve_tex_art_cc_tiledata(
    source_dirs: &[PathBuf],
    preference: SourceFormatPreference,
) -> eyre::Result<PathBuf> {
    find_tex_art_cc_tiledata(&resolve_classic_art_source(source_dirs, preference)?.root)
}

/// The art pages' default size. The renderer keeps whole pages resident, and a scene draws sprites from most pages,
/// so smaller pages make what stays resident follow the scene: 1024x1024 pages took the frame benchmark's Kingdom
/// Reborn walk in Britain from 432 MB of sprite atlases to 248 MB, its spill into system memory away, at no cost in
/// frame time, for 2-3% more page area.
pub const DEFAULT_ATLAS_PAGE_WIDTH: u32 = 1024;
pub const DEFAULT_ATLAS_PAGE_HEIGHT: u32 = 1024;
pub const DEFAULT_ATLAS_GUTTER: u16 = 1;
const CLASSIC_STATIC_ART_ID_OFFSET: u16 = 0x4000;

pub struct TexArtCcAtlasOptions {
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
    pub source_preference: SourceFormatPreference,
}

impl Default for TexArtCcAtlasOptions {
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
            source_preference: SourceFormatPreference::Uop,
        }
    }
}

fn packing_mode_repr(mode: AtlasPackingMode) -> u8 {
    match mode {
        AtlasPackingMode::MaximumPacking => 0,
        AtlasPackingMode::Bc7Oriented => 1,
    }
}

fn effective_packing_mode(options: &TexArtCcAtlasOptions) -> AtlasPackingMode {
    texture_atlas_packing_mode(options.pixel_format)
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtTileKind {
    Land,
    Static,
}

impl ArtTileKind {
    pub fn slot_flags(self) -> u16 {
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
    /// The tile's grey mask (`static_grey_mask`), empty without one.
    pub grey_mask: Vec<u32>,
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
    /// As `DecodedArtTile::grey_mask`.
    pub grey_mask: Vec<u32>,
}

impl PlacedTile {
    fn slot_flags(&self) -> u16 {
        self.kind.slot_flags() | if self.grey_mask.is_empty() { 0 } else { SLOT_FLAG_GREY_MASK }
    }
}

#[derive(Debug, Clone)]
pub struct BuiltPage {
    pub record: TexArtCcPageRecord,
    /// Raw RGBA8888 pixels as produced by the guillotiere packer.
    /// Encoded to the final format (RGBA or BC7) at pack time.
    pub pixels: Vec<u8>,
    pub placed_tiles: Vec<PlacedTile>,
}

impl BuiltPage {
    /// The page's `grey_mask_entry_path` entry: its tiles' masks in the slot table's order, by art id.
    fn grey_masks(&self) -> Vec<u8> {
        let mut tiles: Vec<_> = self.placed_tiles.iter().collect();
        tiles.sort_unstable_by_key(|tile| tile.art_id);
        tiles.iter().flat_map(|tile| &tile.grey_mask).flat_map(|word| word.to_le_bytes()).collect()
    }
}

pub(crate) fn upscale_algorithm_code(filter: UpscaleFilter) -> u16 {
    match filter {
        UpscaleFilter::None => 0,
        UpscaleFilter::Nearest2x | UpscaleFilter::Nearest3x | UpscaleFilter::Nearest4x => 1,
        UpscaleFilter::Bilinear2x | UpscaleFilter::Bilinear3x | UpscaleFilter::Bilinear4x => 2,
        UpscaleFilter::CatmullRom2x | UpscaleFilter::CatmullRom3x | UpscaleFilter::CatmullRom4x => 3,
        UpscaleFilter::Lanczos3_2x | UpscaleFilter::Lanczos3_3x | UpscaleFilter::Lanczos3_4x => 4,
        UpscaleFilter::SuperSai2x => 5,
        UpscaleFilter::FsrEasu2x | UpscaleFilter::FsrEasu3x | UpscaleFilter::FsrEasu4x => 6,
        UpscaleFilter::FsrEasuRcas2x | UpscaleFilter::FsrEasuRcas3x | UpscaleFilter::FsrEasuRcas4x => 7,
        UpscaleFilter::KLDepixelize2x | UpscaleFilter::KLDepixelize3x | UpscaleFilter::KLDepixelize4x => 8,
        UpscaleFilter::Nedi2x => 9,
        UpscaleFilter::TwoSai2x => 10,
        UpscaleFilter::SuperEagle2x => 11,
        UpscaleFilter::Lq2x | UpscaleFilter::Lq3x | UpscaleFilter::Lq4x => 12,
        UpscaleFilter::Hq2xSimple | UpscaleFilter::Hq3xSimple | UpscaleFilter::Hq4xSimple => 13,
        UpscaleFilter::Hq2xTrue | UpscaleFilter::Hq3xTrue | UpscaleFilter::Hq4xTrue => 14,
        UpscaleFilter::Epx2x | UpscaleFilter::Epx3x | UpscaleFilter::Epx4x => 15,
        UpscaleFilter::Xbrz2x | UpscaleFilter::Xbrz3x | UpscaleFilter::Xbrz4x => 16,
        UpscaleFilter::Mmpx2x | UpscaleFilter::Mmpx4x => 17,
        UpscaleFilter::SuperXbr2x => 18,
        UpscaleFilter::Cut1_2x => 19,
        UpscaleFilter::Cut2_2x => 20,
        UpscaleFilter::Cut3_2x => 21,
        UpscaleFilter::ScaleFx2x | UpscaleFilter::ScaleFx3x | UpscaleFilter::ScaleFx4x => 22,
        UpscaleFilter::OmniScale2x | UpscaleFilter::OmniScale3x | UpscaleFilter::OmniScale4x => 23,
        UpscaleFilter::Jinc2_2x | UpscaleFilter::Jinc2_3x | UpscaleFilter::Jinc2_4x => 24,
        UpscaleFilter::Jinc2Sharp2x | UpscaleFilter::Jinc2Sharp3x | UpscaleFilter::Jinc2Sharp4x => 25,
        UpscaleFilter::Jinc2Sharper2x | UpscaleFilter::Jinc2Sharper3x | UpscaleFilter::Jinc2Sharper4x => 26,
        UpscaleFilter::Jinc2Sharpest2x | UpscaleFilter::Jinc2Sharpest3x | UpscaleFilter::Jinc2Sharpest4x => 27,
        _ => 0,
    }
}

fn art_upscale_passes(options: &TexArtCcAtlasOptions) -> Vec<UpscalePass> {
    if options.upscale_passes.is_empty() {
        vec![UpscalePass::from(options.upscale)]
    } else {
        options.upscale_passes.clone()
    }
}

fn art_upscale_passes_for(
    options: &TexArtCcAtlasOptions,
    image_type: UpscaleImageType,
    art_id: u32,
) -> Vec<UpscalePass> {
    let fallback = art_upscale_passes(options);
    options
        .upscale_profile
        .as_ref()
        .map(|profile| profile.passes_for(UpscaleTarget::new(image_type, art_id), &fallback))
        .unwrap_or(fallback)
}

pub fn convert_art_mul_to_tex_art_cc_uddp(
    client_dir: &Path,
    out_file: &Path,
    options: &TexArtCcAtlasOptions,
) -> eyre::Result<TexArtCcBuildSummary> {
    convert_art_mul_to_tex_art_cc_uddp_from_sources(&[client_dir.to_path_buf()], out_file, options)
}

pub fn convert_art_mul_to_tex_art_cc_uddp_from_sources(
    source_dirs: &[PathBuf],
    out_file: &Path,
    options: &TexArtCcAtlasOptions,
) -> eyre::Result<TexArtCcBuildSummary> {
    convert_art_mul_to_tex_art_cc_uddp_from_sources_with_patches(
        source_dirs,
        out_file,
        options,
        &ClassicPatchOptions::NONE,
    )
}

pub fn convert_art_mul_to_tex_art_cc_uddp_from_sources_with_patches(
    source_dirs: &[PathBuf],
    out_file: &Path,
    options: &TexArtCcAtlasOptions,
    patch_options: &ClassicPatchOptions,
) -> eyre::Result<TexArtCcBuildSummary> {
    convert_art_mul_to_tex_art_cc_uddp_from_sources_with_patches_and_progress(
        source_dirs,
        out_file,
        options,
        patch_options,
        |_| {},
        |_| {},
    )
}

pub fn convert_art_mul_to_tex_art_cc_uddp_from_sources_with_patches_and_progress(
    source_dirs: &[PathBuf],
    out_file: &Path,
    options: &TexArtCcAtlasOptions,
    patch_options: &ClassicPatchOptions,
    payload_progress: impl Fn(AssetTaskProgress) + Sync,
    mut package_progress: impl FnMut(udd_container::BuildProgress),
) -> eyre::Result<TexArtCcBuildSummary> {
    validate_options(options)?;
    let payload_progress_reporter = AssetProgressReporter::new(payload_progress);
    let payload_progress = |progress| payload_progress_reporter.report(progress);

    let art_source_selection =
        resolve_classic_art_source(source_dirs, options.source_preference)?;

    if art_source_selection.format == SourceFormat::Uop {
        info!(
            "Converting CC Art from UOP format to {}",
            out_file.display()
        );
    } else {
        info!(
            "Converting CC Art from classic MUL format to {}",
            out_file.display()
        );
    }
    if art_source_selection.format == SourceFormat::Uop {
        println!(
            "Using CC art source file (UOP): {}",
            source_path_label(&art_source_selection.root, &art_source_selection.primary_path)
        );
    } else {
        println!(
            "Using CC art source file (MUL): {}",
            source_path_label(&art_source_selection.root, &art_source_selection.primary_path)
        );
    }

    let classic_verdata = load_verdata_if_enabled(source_dirs, patch_options)?;

    let mut art_map = art_source_selection
        .load_art_map()
        .wrap_err_with(|| format!("load art sources from {}", art_source_selection.root.display()))?;
    if art_source_selection.format == SourceFormat::Mul {
        if let Some(verdata) = classic_verdata.clone() {
            art_map = art_map.with_verdata(verdata);
        }
    }

    let art_source = art_source_selection.art_source();
    let tiledata_path = find_tex_art_cc_tiledata(&art_source_selection.root)?;
    info!("Using CC art tile data file: {}", tiledata_path.display());
    println!(
        "Using CC art tile data file: {}",
        source_path_label(&art_source_selection.root, &tiledata_path)
    );

    let tiledata = TileData::load_with_verdata(tiledata_path, classic_verdata)
        .wrap_err("load tiledata-driven CC art draw offset metadata")?;
    let slot_count = art_map.max_id_for_source(art_source);
    let decoded_tiles = decode_present_tiles(
        &art_map,
        art_source,
        options,
        &tiledata,
        &payload_progress,
    )?;

    let (pages, slot_records) =
        pack_tiles_into_pages(decoded_tiles, slot_count, options, &payload_progress)?;
    let populated_slot_count = slot_records.iter().filter(|slot| slot.is_present()).count() as u32;
    let page_manifest = serialize_page_manifest(&pages, options)?;
    let slot_manifest = serialize_slot_manifest(&slot_records, options)?;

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
    for page in &pages {
        let grey_masks = page.grey_masks();
        if grey_masks.is_empty() {
            continue;
        }
        package.add_file(AddFileRequest {
            data_type: DataType::Metadata as u8,
            compression: CompressionFlag::ZstdNoDict,
            width: 0,
            height: 0,
            virtual_path: Some(&grey_mask_entry_path(page.record.page_index)),
            path_hash64: None,
            id: None,
            data: &grey_masks,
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
        "CC art atlas pages",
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
                .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} applying BC7 RDO to CC art atlas pages ({eta})")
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
            rdo_pb.finish_with_message("BC7 RDO applied to CC art atlas pages");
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
        "CC art atlas pages",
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

    Ok(TexArtCcBuildSummary {
        slot_count,
        populated_slot_count,
        page_count,
        atlas_width: options.atlas_width,
        atlas_height: options.atlas_height,
    })
}

fn validate_options(options: &TexArtCcAtlasOptions) -> eyre::Result<()> {
    if options.compression == CompressionFlag::None {
        // Technically this was prohibited for CC Art before, but now we allow it if selected.
        // Actually, let's keep the warning/bail if we really want to prevent it.
        // But for now, let's just allow it since the user can select it.
    }
    if options.atlas_width == 0 || options.atlas_height == 0 {
        eyre::bail!("atlas dimensions must be greater than zero");
    }
    if options.atlas_width > u16::MAX as u32 || options.atlas_height > u16::MAX as u32 {
        eyre::bail!("atlas dimensions must fit into metadata u16 fields");
    }
    Ok(())
}

fn decode_present_tiles(
    art_map: &ArtMap,
    source: ArtSource,
    options: &TexArtCcAtlasOptions,
    tiledata: &TileData,
    task_progress: &(impl Fn(AssetTaskProgress) + Sync),
) -> eyre::Result<Vec<DecodedArtTile>> {
    // Decode every occupied art slot up front so the packer can sort by area and
    // feed the atlas allocator largest-first. Classic clients are messy in practice:
    // some slots are structurally present but malformed, so the converter skips
    // those and reports a compact sample instead of aborting the whole package.
    let mut decoded_tiles = Vec::new();
    let mut skipped_tiles = 0u32;
    let mut skipped_land_tiles = 0u32;
    let mut skipped_static_tiles = 0u32;
    let mut skipped_land_samples = Vec::new();
    let mut skipped_static_samples = Vec::new();
    let mut failed_static_samples = Vec::new();

    let max_id = art_map.max_id_for_source(source);
    let art_ids = (0..max_id)
        .filter(|&art_id| art_map.has_id_from_source(art_id, source))
        .collect::<Vec<_>>();
    let pb = ProgressBar::new(art_ids.len() as u64);
    pb.set_style(ProgressStyle::default_bar()
        .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} extracting CC art tiles ({eta})")
        .unwrap()
        .progress_chars("#>-"));
    let total = art_ids.len() as u64;
    task_progress(AssetTaskProgress {
        stage: AssetTaskProgressStage::Extracting,
        completed: 0,
        total,
    });
    let completed = AtomicU64::new(0);

    enum DecodeOutcome {
        Decoded(DecodedArtTile),
        SkippedLand(String),
        SkippedStatic(String),
        FailedStatic(String),
    }

    let decode_outcomes = art_ids
        .into_par_iter()
        .map(|art_id| {
            let kind = if art_id < 0x4000 {
                ArtTileKind::Land
            } else {
                ArtTileKind::Static
            };
            let mut scratch_raw = Vec::new();

            let outcome = match kind {
                ArtTileKind::Land => {
                    let mut rgba = [0u8; 44 * 44 * 4];
                    match art_map.decode_land_tile_from_source(
                        art_id,
                        source,
                        &mut scratch_raw,
                        &mut rgba,
                    ) {
                        Ok(()) => {
                            let upscale_passes =
                                art_upscale_passes_for(options, UpscaleImageType::ArtLand, art_id);
                            let (w, h, rgba, upscale_factor, upscale_filter) =
                                apply_upscale_passes(44, 44, &rgba, &upscale_passes);
                            DecodeOutcome::Decoded(DecodedArtTile {
                                art_id,
                                kind,
                                width: w as u16,
                                height: h as u16,
                                upscale_factor: upscale_factor as u16,
                                upscale_algorithm: upscale_algorithm_code(upscale_filter),
                                draw_offset_x: 0,
                                draw_offset_y: 0,
                                rgba,
                                grey_mask: Vec::new(),
                            })
                        }
                        Err(error) => DecodeOutcome::SkippedLand(format!("{art_id} ({error})")),
                    }
                }
                ArtTileKind::Static => match art_map.decode_static_tile_from_source(
                    art_id,
                    source,
                    &mut scratch_raw,
                ) {
                    Ok((width, height, rgba)) => {
                        let draw_offsets = classic_static_draw_offset(art_id, width, tiledata)
                            .map_err(|error| format!("{art_id} ({error})"));
                        match draw_offsets {
                            Ok((draw_offset_x, draw_offset_y)) => {
                                let upscale_passes = art_upscale_passes_for(
                                    options,
                                    UpscaleImageType::ArtItems,
                                    art_id,
                                );
                                let source = rgba;
                                let (w, h, rgba, upscale_factor, upscale_filter) =
                                    apply_upscale_passes(width as u32, height as u32, &source, &upscale_passes);
                                let grey_mask = if takes_partial_hue(art_id, tiledata) {
                                    static_grey_mask(&source, [width, height], [w as u16, h as u16])
                                } else {
                                    Vec::new()
                                };
                                DecodeOutcome::Decoded(DecodedArtTile {
                                    art_id,
                                    kind,
                                    width: w as u16,
                                    height: h as u16,
                                    upscale_factor: upscale_factor as u16,
                                    upscale_algorithm: upscale_algorithm_code(upscale_filter),
                                    draw_offset_x,
                                    draw_offset_y,
                                    rgba,
                                    grey_mask,
                                })
                            }
                            Err(sample) => DecodeOutcome::FailedStatic(sample),
                        }
                    }
                    Err(error) => DecodeOutcome::SkippedStatic(format!("{art_id} ({error})")),
                },
            };
            pb.inc(1);
            let completed = completed.fetch_add(1, Ordering::Relaxed).saturating_add(1);
            task_progress(AssetTaskProgress {
                stage: AssetTaskProgressStage::Extracting,
                completed: completed.min(total),
                total,
            });
            outcome
        })
        .collect::<Vec<_>>();

    for outcome in decode_outcomes {
        match outcome {
            DecodeOutcome::Decoded(tile) => decoded_tiles.push(tile),
            DecodeOutcome::SkippedLand(sample) => {
                skipped_tiles += 1;
                skipped_land_tiles += 1;
                if skipped_land_samples.len() < 8 {
                    skipped_land_samples.push(sample);
                }
            }
            DecodeOutcome::SkippedStatic(sample) => {
                skipped_tiles += 1;
                skipped_static_tiles += 1;
                if skipped_static_samples.len() < 8 {
                    skipped_static_samples.push(sample);
                }
            }
            DecodeOutcome::FailedStatic(sample) => {
                if failed_static_samples.len() < 8 {
                    failed_static_samples.push(sample);
                }
            }
        }
    }
    if !failed_static_samples.is_empty() {
        eyre::bail!(
            "failed to resolve tiledata-driven draw offsets for CC static art: {}",
            failed_static_samples.join(", ")
        );
    }
    if skipped_tiles > 0 {
        let land_summary = format_skip_summary(skipped_land_tiles, &skipped_land_samples);
        let static_summary = format_skip_summary(skipped_static_tiles, &skipped_static_samples);
        pb.finish_with_message(format!(
            "CC art tiles extracted (skipped {skipped_tiles} malformed entries; land: {land_summary}; static: {static_summary})"
        ));
    } else {
        pb.finish_with_message("CC art tiles extracted");
    }

    decoded_tiles.sort_by(|left, right| {
        let left_area = left.width as u32 * left.height as u32;
        let right_area = right.width as u32 * right.height as u32;
        right_area
            .cmp(&left_area)
            .then_with(|| left.art_id.cmp(&right.art_id))
    });

    Ok(decoded_tiles)
}

fn format_skip_summary(skipped_count: u32, samples: &[String]) -> String {
    if skipped_count == 0 {
        return "0".to_string();
    }

    if skipped_count as usize > samples.len() {
        format!("{skipped_count} [{}; ...]", samples.join(", "))
    } else {
        format!("{skipped_count} [{}]", samples.join(", "))
    }
}

fn i16_draw_offset(art_id: u32, axis: &str, value: i32) -> eyre::Result<i16> {
    i16::try_from(value).map_err(|_| {
        eyre::eyre!("CC art {art_id} {axis} draw offset {value} does not fit in i16")
    })
}

fn classic_static_draw_offset(
    art_id: u32,
    width: u16,
    tiledata: &TileData,
) -> eyre::Result<(i16, i16)> {
    let item_id = art_id
        .checked_sub(CLASSIC_STATIC_ART_ID_OFFSET as u32)
        .ok_or_else(|| eyre::eyre!("art id is not a classic static slot"))?;
    let item = tiledata
        .item_tiles()
        .get(item_id as usize)
        .filter(|item| item.tile_id >= 0)
        .ok_or_else(|| eyre::eyre!("missing tiledata.mul item entry {item_id}"))?;
    if item.tile_id as u32 != item_id {
        eyre::bail!(
            "tiledata.mul item entry {} has unexpected tile id {}",
            item_id,
            item.tile_id
        );
    }

    // Y is left at 0 (no per-sprite nudge): resolve_static_billboard_bounds already
    // anchors the sprite's bottom edge at ground level and extends it upward by the
    // full decoded height, so a nonzero offset here (e.g. -height) double-counts the
    // height and floats the sprite above the ground by its own on-screen height.
    // The flat-quad path for CC surface-like statics (`cc_surface_like_flat_quad_center_offsets`
    // in dynamapper) ignores stored slot offsets and relies on this bottom-anchored convention.
    Ok((
        i16_draw_offset(art_id, "x", -(i32::from(width) / 2))?,
        i16_draw_offset(art_id, "y", 0)?,
    ))
}

/// Whether a hue recolours only the grey texels of the static: PartialHue in the Classic client's own tile data, the
/// one its art is drawn by (the item flags of `tilemeta.uddp` add the Enhanced Client's).
fn takes_partial_hue(art_id: u32, tiledata: &TileData) -> bool {
    art_id.checked_sub(CLASSIC_STATIC_ART_ID_OFFSET as u32)
        .and_then(|item_id| tiledata.item_tiles().get(item_id as usize))
        .is_some_and(|item| item.flags.partialhue())
}

/// The grey mask (`grey_mask_entry_path`) of a static upscaled to `size` from the decoded texels `rgba`, `source_size`
/// of them. Empty where every opaque texel is grey, since a hue then takes them all.
fn static_grey_mask(rgba: &[u8], source_size: [u16; 2], size: [u16; 2]) -> Vec<u32> {
    let texels = rgba.as_chunks::<4>().0;
    if texels.iter().all(|&texel| !is_opaque_texel(texel) || is_grey_texel(texel)) {
        return Vec::new();
    }
    let source_width = usize::from(source_size[0]);
    pack_grey_mask(source_size, size, |x, y| is_grey_texel(texels[y * source_width + x]))
}

pub(crate) fn is_opaque_texel([.., alpha]: [u8; 4]) -> bool {
    alpha != 0
}

/// Whether a decoded RGBA texel is one the client's partial hues take: opaque, its red, green and blue equal.
pub(crate) fn is_grey_texel(texel: [u8; 4]) -> bool {
    // The client compares the 5 bits its art stores.
    const STORED_SHIFT: u32 = 3;
    let [red, green, blue, _] = texel.map(|channel| channel >> STORED_SHIFT);
    is_opaque_texel(texel) && red == green && red == blue
}

/// The mask words (`grey_mask_words`) of an image upscaled to `size` from `source_size`: a texel has the bit
/// `source_grey` gives the source texel it lies over, as an upscaler blends the greys away. A texel the upscaler adds
/// over a transparent one, widening the outline, so has none and keeps its colour.
pub(crate) fn pack_grey_mask(source_size: [u16; 2], size: [u16; 2], source_grey: impl Fn(usize, usize) -> bool)
    -> Vec<u32> {
    let [source_width, source_height] = source_size.map(usize::from);
    let [width, height] = size.map(usize::from);
    let mut mask = vec![0u32; grey_mask_words(size[0], size[1]) as usize];
    let word_texels = GREY_MASK_WORD_TEXELS as usize;
    let source_columns: Vec<usize> = (0..width).map(|x| x * source_width / width).collect();
    for (y, row) in mask.chunks_exact_mut(width.div_ceil(word_texels)).enumerate() {
        let source_y = y * source_height / height;
        for (x, &source_x) in source_columns.iter().enumerate() {
            row[x / word_texels] |= u32::from(source_grey(source_x, source_y)) << (x % word_texels);
        }
    }
    mask
}

pub fn pack_tiles_into_pages(
    tiles: Vec<DecodedArtTile>,
    slot_count: u32,
    options: &TexArtCcAtlasOptions,
    task_progress: &(impl Fn(AssetTaskProgress) + Sync),
) -> eyre::Result<(Vec<BuiltPage>, Vec<TexArtCcSlotRecord>)> {
    // Build full sparse metadata up front. Empty slots are kept explicitly so the
    // runtime can answer `art_id -> atlas location` without a side lookup table.
    let mut pages = Vec::new();
    let mut slot_records = (0..slot_count)
        .map(TexArtCcSlotRecord::absent)
        .collect::<Vec<_>>();
    let mut remaining = tiles;
    let total_tiles = remaining.len() as u64;
    remaining.sort_by_key(|tile| tile.art_id);
    let mut page_index = 0u32;
    let pb = ProgressBar::new(total_tiles);
    pb.set_style(ProgressStyle::default_bar()
        .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} {msg} ({eta})")
        .unwrap()
        .progress_chars("#>-"));
    pb.set_message("creating CC art atlas pages");
    task_progress(AssetTaskProgress {
        stage: AssetTaskProgressStage::PackingAtlas,
        completed: 0,
        total: total_tiles,
    });
    let mut packed_tiles = 0u64;

    while !remaining.is_empty() {
        pb.set_message(format!("creating CC art atlas page {page_index}"));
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
            *slot = TexArtCcSlotRecord {
                art_id: placed.art_id,
                page_index,
                page_tile_index: placed.page_tile_index,
                flags: placed.slot_flags(),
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

    pb.finish_with_message(format!("CC art atlas pages created ({page_index} pages)"));

    Ok((pages, slot_records))
}

fn take_page_tile_prefix(
    tiles: Vec<DecodedArtTile>,
    options: &TexArtCcAtlasOptions,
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
    options: &TexArtCcAtlasOptions,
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

fn page_prefix_fits(tiles: &[DecodedArtTile], options: &TexArtCcAtlasOptions) -> eyre::Result<bool> {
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
            false,
        );
        let height_axis = resolve_packing_axis(
            tile.height as u32,
            options.atlas_height,
            options.gutter,
            effective_packing_mode(options),
            false,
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

fn sort_tiles_within_page(tiles: &mut [DecodedArtTile], options: &TexArtCcAtlasOptions) {
    tiles.sort_by(|left, right| {
        let left_area = sort_area(left, options);
        let right_area = sort_area(right, options);
        right_area
            .cmp(&left_area)
            .then_with(|| left.art_id.cmp(&right.art_id))
    });
}

fn sort_tile_refs_within_page(tiles: &mut [&DecodedArtTile], options: &TexArtCcAtlasOptions) {
    tiles.sort_by(|left, right| {
        let left_area = sort_area(left, options);
        let right_area = sort_area(right, options);
        right_area
            .cmp(&left_area)
            .then_with(|| left.art_id.cmp(&right.art_id))
    });
}

fn sort_area(tile: &DecodedArtTile, options: &TexArtCcAtlasOptions) -> u32 {
    match effective_packing_mode(options) {
        AtlasPackingMode::MaximumPacking => tile.width as u32 * tile.height as u32,
        AtlasPackingMode::Bc7Oriented => {
            let width_axis = resolve_packing_axis(
                tile.width as u32,
                options.atlas_width,
                options.gutter,
                effective_packing_mode(options),
                false,
            )
            .unwrap_or_else(|| unreachable!("validated before placement"));
            let height_axis = resolve_packing_axis(
                tile.height as u32,
                options.atlas_height,
                options.gutter,
                effective_packing_mode(options),
                false,
            )
            .unwrap_or_else(|| unreachable!("validated before placement"));
            width_axis.alloc_extent * height_axis.alloc_extent
        }
    }
}

fn build_page(
    page_index: u32,
    mut tiles: Vec<DecodedArtTile>,
    options: &TexArtCcAtlasOptions,
) -> eyre::Result<(BuiltPage, Vec<DecodedArtTile>)> {
    // Pages are always assembled as full-size RGBA images in memory even when the
    // stored package payload is later cropped or BC7-encoded. That keeps placement,
    // blitting, and runtime atlas coordinates in one consistent page space.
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
        let width_axis = resolve_packing_axis(
            tile.width as u32,
            options.atlas_width,
            options.gutter,
            effective_packing_mode(options),
            false,
        );
        let height_axis = resolve_packing_axis(
            tile.height as u32,
            options.atlas_height,
            options.gutter,
            effective_packing_mode(options),
            false,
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

            // Track the furthest written texel, not the allocator rectangle. The
            // later crop step trims only guaranteed-empty space from the right/bottom
            // edges while preserving the logical tile coordinates recorded in metadata.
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
                grey_mask: tile.grey_mask,
            });
        } else {
            leftovers.push(tile);
        }
    }

    Ok((
        BuiltPage {
            record: TexArtCcPageRecord {
                page_index,
                tile_count: placed_tiles.len() as u32,
                used_width,
                used_height,
                // Pixel format is not yet known here; it will be resolved at
                // pack time once the caller decides the encoding. Use Rgba8888
                // as the placeholder — it is updated in serialize_page_manifest.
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
    // Only the stored payload is cropped. The atlas still behaves logically as a
    // full `atlas_width x atlas_height` page because manifests keep the slot coords
    // in that original space plus the `used_width/used_height` bounds needed to read
    // the compact payload back.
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
    options: &TexArtCcAtlasOptions,
) -> eyre::Result<Vec<u8>> {
    // The page manifest carries both the logical atlas dimensions and the per-page
    // used rectangle. Readers reconstruct a full page view from those two facts:
    // atlas coordinates stay stable, but package I/O only touches the occupied area.
    let pixel_format = options.pixel_format;
    let mut bytes = Vec::with_capacity(26 + pages.len() * 17);
    bytes.extend_from_slice(&PAGE_MANIFEST_MAGIC);
    bytes.write_u32::<LittleEndian>(TEX_ART_CC_METADATA_VERSION)?;
    bytes.write_u32::<LittleEndian>(options.atlas_width)?;
    bytes.write_u32::<LittleEndian>(options.atlas_height)?;
    bytes.write_u32::<LittleEndian>(options.gutter as u32)?;
    // 1 byte: page pixel format (0 = RGBA8888, 1 = BC7)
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
    slots: &[TexArtCcSlotRecord],
    options: &TexArtCcAtlasOptions,
) -> eyre::Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(25 + slots.len() * 28);
    bytes.extend_from_slice(&SLOT_MANIFEST_MAGIC);
    bytes.write_u32::<LittleEndian>(TEX_ART_CC_METADATA_VERSION)?;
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
    slots: &[TexArtCcSlotRecord],
    atlas_width: u32,
    atlas_height: u32,
    gutter: u16,
    pixel_format: PagePixelFormat,
) -> eyre::Result<Vec<u8>> {
    serialize_slot_manifest(
        slots,
        &TexArtCcAtlasOptions {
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
            source_preference: SourceFormatPreference::Uop,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};
    use uocf::classic::art_write::ArtColors;

    fn temp_source_dir(test_name: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "udd_tex_art_cc_{test_name}_{}_{}",
            std::process::id(),
            stamp
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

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
            grey_mask: Vec::new(),
        }
    }

    #[test]
    fn filtering_ready_art_page_keeps_extruded_gutters_in_used_bounds() {
        let options = TexArtCcAtlasOptions {
            atlas_width: 8,
            atlas_height: 8,
            gutter: 1,
            compression: CompressionFlag::None,
            upscale: UpscaleFilter::None,
            upscale_passes: Vec::new(),
            upscale_profile: None,
            pixel_format: PagePixelFormat::Rgba8888,
            bc7_rdo_lambda: crate::bc7::DEFAULT_BC7_RDO_LAMBDA,
            bc7_rdo_lookback_blocks: crate::bc7::DEFAULT_BC7_RDO_LOOKBACK_BLOCKS,
            source_preference: SourceFormatPreference::Uop,
        };

        let mut tile = tile(7, 2, 2);
        tile.kind = ArtTileKind::Land;

        let (page, leftovers) = build_page(0, vec![tile], &options).unwrap();
        assert!(leftovers.is_empty());
        assert_eq!(page.record.used_width, 4);
        assert_eq!(page.record.used_height, 4);

        let placed = &page.placed_tiles[0];
        let gutter_x = placed.x as u32 + placed.width as u32;
        let gutter_y = placed.y as u32;
        let gutter_offset = ((gutter_y * options.atlas_width + gutter_x) * 4) as usize;
        assert_eq!(&page.pixels[gutter_offset..gutter_offset + 4], &[255, 255, 255, 255]);
    }

    #[test]
    fn tiledata_is_found_in_the_classic_folder_ignoring_case() {
        let dir = temp_source_dir("tiledata_is_found_in_the_classic_folder_ignoring_case");
        fs::write(dir.join("TileData.mul"), b"").unwrap();

        // A file system that ignores case (macOS's, Windows') opens the file by any spelling, so the name can come back
        // as asked rather than as stored.
        let found = find_tex_art_cc_tiledata(&dir).unwrap();
        assert!(found.is_file() && found.parent() == Some(dir.as_path()), "{}", found.display());
        assert!(found.file_name().unwrap().eq_ignore_ascii_case("TileData.mul"), "{}", found.display());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn missing_tiledata_names_the_classic_folder() {
        let dir = temp_source_dir("missing_tiledata_names_the_classic_folder");
        fs::write(dir.join("tileart.uop"), b"").unwrap();

        let error = find_tex_art_cc_tiledata(&dir).unwrap_err().to_string();

        assert!(error.contains("missing tiledata.mul"), "{error}");
        assert!(error.contains(&dir.display().to_string()), "{error}");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn bc7_oriented_art_page_is_block_aligned() {
        let options = TexArtCcAtlasOptions {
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
            source_preference: SourceFormatPreference::Uop,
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

    /// A Classic client folder with the items' art and their tiledata flags, in the layouts before High Seas.
    fn write_classic_items(dir: &Path, items: &[(u32, ArtColors)]) {
        const LAND_TILEDATA_BYTES: usize = 512 * (4 + 32 * 26);
        const ITEM_BLOCKS: usize = 512;
        const ITEM_BYTES: usize = 37;
        const ITEM_BLOCK_BYTES: usize = 4 + 32 * ITEM_BYTES;
        const NO_ART: [u32; 3] = [u32::MAX; 3];
        let mut tiledata = vec![0u8; LAND_TILEDATA_BYTES + ITEM_BLOCKS * ITEM_BLOCK_BYTES];
        let mut index = vec![NO_ART; CLASSIC_STATIC_ART_ID_OFFSET as usize];
        let mut art = Vec::new();
        for (item, (flags, colors)) in items.iter().enumerate() {
            let at = LAND_TILEDATA_BYTES + 4 + item * ITEM_BYTES;
            tiledata[at..at + 4].copy_from_slice(&flags.to_le_bytes());
            let record = colors.encode().unwrap();
            index.push([art.len() as u32, record.len() as u32, 0]);
            art.extend(record);
        }
        fs::write(dir.join("tiledata.mul"), tiledata).unwrap();
        fs::write(dir.join("art.mul"), art).unwrap();
        let index: Vec<u8> = index.concat().into_iter().flat_map(u32::to_le_bytes).collect();
        fs::write(dir.join("artidx.mul"), index).unwrap();
    }

    /// The masks of a package: a PartialHue item's of greys and colours has its greys, one without a grey is empty,
    /// and one of greys alone has none, as an item without the flag. An upscaled texel has its source texel's bit,
    /// though the upscaler blends the greys away.
    #[test]
    fn a_package_holds_the_grey_masks_of_its_partial_hue_items() {
        const PARTIAL_HUE: u32 = 0x40000;
        const NO_COLOR: u16 = 0;
        const GREY: u16 = 0x8000 | 12 << 10 | 12 << 5 | 12;
        const NEARLY_GREY: u16 = 0x8000 | 12 << 10 | 13 << 5 | 12;
        /// More than a mask's word.
        const WIDTH: u16 = 35;
        const HEIGHT: u16 = 3;
        const MIXED: [u16; 4] = [GREY, NEARLY_GREY, NO_COLOR, GREY];
        // The colours of an item's texels, by x + y.
        let items = [(PARTIAL_HUE, MIXED), (PARTIAL_HUE, [GREY, GREY, NO_COLOR, GREY]),
            (PARTIAL_HUE, [NEARLY_GREY, NO_COLOR, NEARLY_GREY, NEARLY_GREY]), (0, MIXED)];
        let color = |colors: [u16; 4], x: u16, y: u16| colors[usize::from(x + y) % colors.len()];
        let dir = temp_source_dir("a_package_holds_the_grey_masks_of_its_partial_hue_items");
        write_classic_items(&dir, &items.map(|(flags, colors)| (flags, ArtColors::Static { width: WIDTH, height: HEIGHT,
            colors: (0..HEIGHT).flat_map(|y| (0..WIDTH).map(move |x| color(colors, x, y))).collect() })));

        for (upscale, scale) in [(UpscaleFilter::None, 1), (UpscaleFilter::Bilinear2x, 2)] {
            let out_file = dir.join(format!("{scale}.uddp"));
            let options = TexArtCcAtlasOptions { upscale, pixel_format: PagePixelFormat::Rgba8888,
                source_preference: SourceFormatPreference::Mul, ..Default::default() };
            convert_art_mul_to_tex_art_cc_uddp_from_sources(&[dir.clone()], &out_file, &options).unwrap();
            let package = udd_assets::tex_art_cc::TexArtCcPackage::load(&out_file).unwrap();
            let masks = package.read_page_grey_masks(0).unwrap();
            let mut next = 0;
            for (item, (_, colors)) in items.into_iter().enumerate() {
                let slot = package.present_slot(u32::from(CLASSIC_STATIC_ART_ID_OFFSET) + item as u32).unwrap();
                assert_eq!((slot.width, slot.height, slot.page_index), (WIDTH * scale, HEIGHT * scale, 0));
                let mask = &masks[next..next + slot.grey_mask_words() as usize];
                next += mask.len();
                assert_eq!(mask.is_empty(), [1, 3].contains(&item), "item {item}, {upscale:?}");
                let row_words = usize::from(slot.width).div_ceil(GREY_MASK_WORD_TEXELS as usize);
                for (row, y) in mask.chunks(row_words).zip(0..) {
                    for x in 0..slot.width {
                        let bit = row[usize::from(x) / 32] >> (x % 32) & 1 == 1;
                        assert_eq!(bit, color(colors, x / scale, y / scale) == GREY,
                            "item {item} {x},{y}, {upscale:?}");
                    }
                }
            }
            assert_eq!(next, masks.len());
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn packed_art_slot_preserves_draw_offset() {
        let options = TexArtCcAtlasOptions {
            atlas_width: 16,
            atlas_height: 16,
            gutter: 1,
            compression: CompressionFlag::None,
            upscale: UpscaleFilter::None,
            upscale_passes: Vec::new(),
            upscale_profile: None,
            pixel_format: PagePixelFormat::Rgba8888,
            bc7_rdo_lambda: crate::bc7::DEFAULT_BC7_RDO_LAMBDA,
            bc7_rdo_lookback_blocks: crate::bc7::DEFAULT_BC7_RDO_LOOKBACK_BLOCKS,
            source_preference: SourceFormatPreference::Uop,
        };
        let mut tile = tile(7, 3, 3);
        tile.draw_offset_x = -5;
        tile.draw_offset_y = 6;

        let (_pages, slots) = pack_tiles_into_pages(vec![tile], 8, &options, &|_| {}).unwrap();

        assert_eq!(slots[7].draw_offset_x, -5);
        assert_eq!(slots[7].draw_offset_y, 6);
    }
}
