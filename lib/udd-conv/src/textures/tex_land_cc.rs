//! Build-time and runtime support for `tex_land_cc.uddp`.
//!
//! Package layout:
//! - `pages/{page_index}.rgba8888` or `pages/{page_index}.bc7`: atlas page payloads.
//! - `metadata/pages.bin`: page table with atlas dimensions, per-page occupancy, and
//!   the pixel format used for each page.
//! - `metadata/slots.bin`: sparse slot table with one record per `texmap_id`.
//!
//! This is modeled after `tex_art_cc.uddp` but for the 128x128/64x64 terrain textures
//! found in `texmaps.mul`.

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
use crate::classic_patches::{load_verdata_if_enabled, ClassicPatchOptions};
use crate::{
    texture_atlas_packing_mode, AtlasPackingMode, extrude_rgba_rect_edges, merge_unplaced_tiles,
    resolve_packing_axis,
};
use crate::package_progress::{
    atlas_payload_finish_message, atlas_payload_progress_message, AssetTaskProgress,
    AssetProgressReporter, AssetTaskProgressStage,
    build_and_write_package_with_progress,
};
use crate::page_compression::{atlas_page_compression, LOSSLESS_PAGE_COMPRESSION};
use crate::source_paths::{find_first_existing_file, source_path_label};
use udd_assets::tex_art_cc::PagePixelFormat;
use udd_assets::tex_land_cc::{
    page_entry_path, TexLandCcPageRecord, TexLandCcSlotRecord, MISSING_PAGE_INDEX,
    MISSING_PAGE_TILE_INDEX, PAGE_MANIFEST_ENTRY_PATH, SLOT_FLAG_PRESENT, SLOT_MANIFEST_ENTRY_PATH,
    PAGE_MANIFEST_MAGIC, SLOT_MANIFEST_MAGIC, TEX_LAND_CC_METADATA_VERSION,
};
use udd_container::xxh64_virtual_path;
use udd_container::{
    AddFileRequest, AddOwnedFileRequest, CompressionFlag, DataType, LookupMode, UddpBuilder,
};
use uocf::classic::land_texture::TexMap;

use crate::upscale::{apply_upscale_passes, UpscaleConfig, UpscaleFilter, UpscalePass};
use crate::upscale_profile::{UpscaleImageType, UpscaleProfile, UpscaleTarget};


pub const DEFAULT_ATLAS_PAGE_WIDTH: u32 = 2048;
pub const DEFAULT_ATLAS_PAGE_HEIGHT: u32 = 2048;
pub const DEFAULT_ATLAS_GUTTER: u16 = 1;

/// Why the packers refuse BC7 for Classic land (decided 2026-11-05, `docs/agent_notes/uddp_anim_format_requirements.md`
/// section 8): the CLI's error and the converter GUI's tooltip.
pub const CLASSIC_LAND_LOSSY_REFUSAL: &str = "Classic land stays lossless: BC7 would be 17.4 MB on disk against 18.6 MB \
    lossless, at a median SSIMULACRA2 of 76.1 with 30 % of the textures at 80 or more; its gain is VRAM (108 MiB down to \
    27 with every page loaded).";

pub struct TexLandCcAtlasOptions {
    pub atlas_width: u32,
    pub atlas_height: u32,
    pub gutter: u16,
    pub compression: CompressionFlag,
    pub upscale_64: UpscaleConfig,
    pub upscale_128: UpscaleConfig,
    pub upscale_64_passes: Vec<UpscalePass>,
    pub upscale_128_passes: Vec<UpscalePass>,
    pub upscale_profile: Option<Arc<UpscaleProfile>>,
    pub pixel_format: PagePixelFormat,
    pub bc7_rdo_lambda: f32,
    pub bc7_rdo_lookback_blocks: usize,
}

impl Default for TexLandCcAtlasOptions {
    fn default() -> Self {
        Self {
            atlas_width: DEFAULT_ATLAS_PAGE_WIDTH,
            atlas_height: DEFAULT_ATLAS_PAGE_HEIGHT,
            gutter: DEFAULT_ATLAS_GUTTER,
            compression: LOSSLESS_PAGE_COMPRESSION,
            upscale_64: UpscaleConfig::default(),
            upscale_128: UpscaleConfig::default(),
            upscale_64_passes: Vec::new(),
            upscale_128_passes: Vec::new(),
            upscale_profile: None,
            pixel_format: PagePixelFormat::Rgba8888,
            bc7_rdo_lambda: crate::bc7::NO_BC7_RDO_LAMBDA,
            bc7_rdo_lookback_blocks: crate::bc7::DEFAULT_BC7_RDO_LOOKBACK_BLOCKS,
        }
    }
}

fn packing_mode_repr(mode: AtlasPackingMode) -> u8 {
    match mode {
        AtlasPackingMode::MaximumPacking => 0,
        AtlasPackingMode::Bc7Oriented => 1,
    }
}

fn effective_packing_mode(options: &TexLandCcAtlasOptions) -> AtlasPackingMode {
    texture_atlas_packing_mode(options.pixel_format)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TexLandCcBuildSummary {
    pub slot_count: u32,
    pub populated_slot_count: u32,
    pub page_count: u32,
    pub atlas_width: u32,
    pub atlas_height: u32,
}

#[derive(Debug, Clone)]
pub struct DecodedTexmapTile {
    pub id: u32,
    pub width: u16,
    pub height: u16,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct PlacedTile {
    pub id: u32,
    pub page_tile_index: u16,
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

#[derive(Debug, Clone)]
pub struct BuiltPage {
    pub record: TexLandCcPageRecord,
    pub pixels: Vec<u8>,
    pub placed_tiles: Vec<PlacedTile>,
}

pub fn convert_texmaps_mul_to_tex_land_cc_uddp(
    client_dir: &Path,
    out_file: &Path,
    options: &TexLandCcAtlasOptions,
) -> eyre::Result<TexLandCcBuildSummary> {
    convert_texmaps_mul_to_tex_land_cc_uddp_with_patches(
        client_dir,
        out_file,
        options,
        &ClassicPatchOptions::NONE,
    )
}

pub fn convert_texmaps_mul_to_tex_land_cc_uddp_with_patches(
    client_dir: &Path,
    out_file: &Path,
    options: &TexLandCcAtlasOptions,
    patch_options: &ClassicPatchOptions,
) -> eyre::Result<TexLandCcBuildSummary> {
    convert_texmaps_mul_to_tex_land_cc_uddp_with_patches_and_progress(
        client_dir,
        out_file,
        options,
        patch_options,
        |_| {},
        |_| {},
    )
}

pub fn convert_texmaps_mul_to_tex_land_cc_uddp_with_patches_and_progress(
    client_dir: &Path,
    out_file: &Path,
    options: &TexLandCcAtlasOptions,
    patch_options: &ClassicPatchOptions,
    payload_progress: impl Fn(AssetTaskProgress) + Sync,
    mut package_progress: impl FnMut(udd_container::BuildProgress),
) -> eyre::Result<TexLandCcBuildSummary> {
    let payload_progress_reporter = AssetProgressReporter::new(payload_progress);
    let payload_progress = |progress| payload_progress_reporter.report(progress);
    let texmaps_path = find_first_existing_file(&[client_dir.to_path_buf()], &["texmaps.mul"])
        .ok_or_else(|| eyre::eyre!("missing texmaps.mul in {}", client_dir.display()))?;
    let texidx_path = find_first_existing_file(&[client_dir.to_path_buf()], &["texidx.mul"])
        .ok_or_else(|| eyre::eyre!("missing texidx.mul in {}", client_dir.display()))?;

    info!("Converting CC TexMaps to {}", out_file.display());
    println!("Using CC texmap source file: {}", source_path_label(client_dir, &texmaps_path));
    println!("Using CC texmap index source file: {}", source_path_label(client_dir, &texidx_path));

    let texmap_source = TexMap::load_with_verdata(
        texmaps_path,
        texidx_path,
        load_verdata_if_enabled(&[client_dir.to_path_buf()], patch_options)?,
    )
        .wrap_err_with(|| format!("load texmaps from {}", client_dir.display()))?;

    let slot_count = texmap_source.len() as u32;
    let decoded_tiles = decode_present_tiles(&texmap_source, options, &payload_progress)?;
    let populated_slot_count = decoded_tiles.len() as u32;

    let (pages, slot_records) =
        pack_tiles_into_pages(decoded_tiles, slot_count, options, &payload_progress)?;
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

    let bc7_extent = if use_bc7 {
        Some(ImageExtent::new(options.atlas_width, options.atlas_height)
            .map_err(|e| eyre::eyre!("{e}"))?)
    } else {
        None
    };
    let progress_message = atlas_payload_progress_message(
        "CC texmap atlas pages",
        use_bc7,
        options.compression,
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
                .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} applying BC7 RDO to CC texmap atlas pages ({eta})")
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
        pages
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
            .collect::<Vec<eyre::Result<(String, Vec<u8>, u32, u32)>>>()
            .into_iter()
            .collect::<eyre::Result<Vec<_>>>()
            .inspect(|encoded_pages| {
                if let Some(rdo_pb) = rdo_pb {
                    rdo_pb.finish_with_message("BC7 RDO applied to CC texmap atlas pages");
                }
            })?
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
            compression: atlas_page_compression(options.compression, pixel_format, width),
            width,
            height,
            virtual_path: Some(page_path),
            path_hash64: None,
            id: None,
            data: encoded,
        })?;
    }
    pb.finish_with_message(atlas_payload_finish_message(
        "CC texmap atlas pages",
        use_bc7,
        options.compression,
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

    Ok(TexLandCcBuildSummary {
        slot_count,
        populated_slot_count,
        page_count: pages.len() as u32,
        atlas_width: options.atlas_width,
        atlas_height: options.atlas_height,
    })
}

fn decode_present_tiles(
    texmap_source: &TexMap,
    options: &TexLandCcAtlasOptions,
    task_progress: &(impl Fn(AssetTaskProgress) + Sync),
) -> eyre::Result<Vec<DecodedTexmapTile>> {
    let mut decoded_tiles = Vec::new();
    let max_id = texmap_source.len();
    let now = std::time::Instant::now();

    let pb = ProgressBar::new(max_id as u64);
    pb.set_style(ProgressStyle::default_bar()
        .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} extracting CC texmaps ({eta})")
        .unwrap()
        .progress_chars("#>-"));
    task_progress(AssetTaskProgress {
        stage: AssetTaskProgressStage::Extracting,
        completed: 0,
        total: max_id as u64,
    });

    for id in 0..max_id {
        if let Some(rgba_arc) = texmap_source.get_pixel_data(id, now) {
            let element = texmap_source.element(id).unwrap();
            let (orig_w, orig_h) = element.size().dimensions();

            let (w, h, rgba) = if orig_w == 64 && orig_h == 64 {
                let passes = land_upscale_passes_for(options, id as u32, &options.upscale_64_passes);
                apply_upscale_config(
                    orig_w,
                    orig_h,
                    &rgba_arc,
                    options.upscale_64,
                    &passes,
                )
            } else if orig_w == 128 && orig_h == 128 {
                let passes = land_upscale_passes_for(options, id as u32, &options.upscale_128_passes);
                apply_upscale_config(
                    orig_w,
                    orig_h,
                    &rgba_arc,
                    options.upscale_128,
                    &passes,
                )
            } else {
                (orig_w, orig_h, rgba_arc.to_vec())
            };
            decoded_tiles.push(DecodedTexmapTile {
                id: id as u32,
                width: w as u16,
                height: h as u16,
                rgba,
            });
        }
        pb.inc(1);
        task_progress(AssetTaskProgress {
            stage: AssetTaskProgressStage::Extracting,
            completed: id.saturating_add(1) as u64,
            total: max_id as u64,
        });
    }
    pb.finish_with_message("CC texmaps extracted");

    // Sort by area descending for better packing
    decoded_tiles.sort_by(|a, b| {
        let area_a = a.width as u32 * a.height as u32;
        let area_b = b.width as u32 * b.height as u32;
        area_b.cmp(&area_a).then_with(|| a.id.cmp(&b.id))
    });

    Ok(decoded_tiles)
}

fn apply_upscale_config(
    width: u32,
    height: u32,
    rgba: &[u8],
    config: UpscaleConfig,
    passes: &[UpscalePass],
) -> (u32, u32, Vec<u8>) {
    if !passes.is_empty() {
        let (width, height, rgba, _, _) = apply_upscale_passes(width, height, rgba, passes);
        return (width, height, rgba);
    }

    if matches!(config.filter, UpscaleFilter::None) {
        return (width, height, rgba.to_vec());
    }

    let target = if config.target_size == 0 {
        width * config.filter.scale_factor()
    } else {
        config.target_size
    };
    (
        target,
        target,
        config
            .filter
            .apply_to_size(width, height, rgba, target, target),
    )
}

fn land_upscale_passes_for(options: &TexLandCcAtlasOptions, texture_id: u32, fallback: &[UpscalePass]) -> Vec<UpscalePass> {
    options
        .upscale_profile
        .as_ref()
        .map(|profile| {
            profile.passes_for(
                UpscaleTarget::new(UpscaleImageType::CcLandTextures, texture_id),
                fallback,
            )
        })
        .unwrap_or_else(|| fallback.to_vec())
}

fn pack_tiles_into_pages(
    tiles: Vec<DecodedTexmapTile>,
    slot_count: u32,
    options: &TexLandCcAtlasOptions,
    task_progress: &(impl Fn(AssetTaskProgress) + Sync),
) -> eyre::Result<(Vec<BuiltPage>, Vec<TexLandCcSlotRecord>)> {
    let mut pages = Vec::new();
    let mut slot_records = (0..slot_count)
        .map(TexLandCcSlotRecord::absent)
        .collect::<Vec<_>>();
    let mut remaining = tiles;
    let total_tiles = remaining.len() as u64;
    let mut page_index = 0u32;
    let pb = ProgressBar::new(total_tiles);
    pb.set_style(ProgressStyle::default_bar()
        .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} {msg} ({eta})")
        .unwrap()
        .progress_chars("#>-"));
    pb.set_message("creating CC texmap atlas pages");
    task_progress(AssetTaskProgress {
        stage: AssetTaskProgressStage::PackingAtlas,
        completed: 0,
        total: total_tiles,
    });
    let mut packed_tiles = 0u64;

    while !remaining.is_empty() {
        pb.set_message(format!("creating CC texmap atlas page {page_index}"));
        let prefix_len = max_fitting_page_prefix_len(&remaining, options)?;
        if prefix_len == 0 {
            eyre::bail!("could not fit any texmap tile into atlas page");
        }

        let mut page_tiles = remaining.drain(..prefix_len).collect::<Vec<_>>();
        let (page, unplaced) = build_page(page_index, page_tiles, options)?;
        for placed in &page.placed_tiles {
            let slot = &mut slot_records[placed.id as usize];
            *slot = TexLandCcSlotRecord {
                id: placed.id,
                page_index,
                page_tile_index: placed.page_tile_index,
                flags: SLOT_FLAG_PRESENT,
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
        remaining = merge_unplaced_tiles(remaining, unplaced, |tile| tile.id);
        page_index += 1;
    }

    pb.finish_with_message(format!("CC texmap atlas pages created ({page_index} pages)"));

    Ok((pages, slot_records))
}

fn max_fitting_page_prefix_len(
    tiles: &[DecodedTexmapTile],
    options: &TexLandCcAtlasOptions,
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

fn page_prefix_fits(
    tiles: &[DecodedTexmapTile],
    options: &TexLandCcAtlasOptions,
) -> eyre::Result<bool> {
    let mut tiles = tiles.to_vec();
    sort_tiles_within_page(&mut tiles, options);
    let mut allocator = AtlasAllocator::new(size2(
        options.atlas_width as i32,
        options.atlas_height as i32,
    ));

    for tile in &tiles {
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
            eyre::bail!("tile too large for atlas");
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

fn sort_tiles_within_page(tiles: &mut [DecodedTexmapTile], options: &TexLandCcAtlasOptions) {
    if effective_packing_mode(options) != AtlasPackingMode::Bc7Oriented {
        return;
    }

    tiles.sort_by(|left, right| {
        let left_area = sort_area(left, options);
        let right_area = sort_area(right, options);
        right_area
            .cmp(&left_area)
            .then_with(|| left.id.cmp(&right.id))
    });
}

fn sort_area(tile: &DecodedTexmapTile, options: &TexLandCcAtlasOptions) -> u32 {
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

fn build_page(
    page_index: u32,
    mut tiles: Vec<DecodedTexmapTile>,
    options: &TexLandCcAtlasOptions,
) -> eyre::Result<(BuiltPage, Vec<DecodedTexmapTile>)> {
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
            eyre::bail!("tile too large for atlas");
        };

        if let Some(allocation) = allocator.allocate(size2(
            width_axis.alloc_extent as i32,
            height_axis.alloc_extent as i32,
        )) {
            let x = allocation.rectangle.min.x as u32 + width_axis.leading_padding;
            let y = allocation.rectangle.min.y as u32 + height_axis.leading_padding;

            blit_rgba_tile(
                &mut pixels,
                options.atlas_width,
                x,
                y,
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
                x,
                y,
                tile.width as u32,
                tile.height as u32,
            );

            used_width = used_width.max(allocation.rectangle.min.x as u32 + width_axis.alloc_extent);
            used_height = used_height.max(allocation.rectangle.min.y as u32 + height_axis.alloc_extent);

            placed_tiles.push(PlacedTile {
                id: tile.id,
                page_tile_index: placed_tiles.len() as u16,
                x: x as u16,
                y: y as u16,
                width: tile.width,
                height: tile.height,
            });
        } else {
            leftovers.push(tile);
        }
    }

    Ok((
        BuiltPage {
            record: TexLandCcPageRecord {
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
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    src: &[u8],
) -> eyre::Result<()> {
    let expected_src_len = w as usize * h as usize * 4;
    if src.len() != expected_src_len {
        eyre::bail!(
            "invalid RGBA tile length for {w}x{h}: expected {expected_src_len}, got {}",
            src.len()
        );
    }

    let dst_stride = dst_width as usize * 4;
    let src_stride = w as usize * 4;
    for row in 0..h as usize {
        let src_start = row * src_stride;
        let dst_start = (y as usize + row) * dst_stride + x as usize * 4;
        dst[dst_start..dst_start + src_stride]
            .copy_from_slice(&src[src_start..src_start + src_stride]);
    }
    Ok(())
}

fn crop_rgba_page(src: &[u8], src_width: u32, crop_width: u32, crop_height: u32) -> Vec<u8> {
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

fn serialize_page_manifest(
    pages: &[BuiltPage],
    options: &TexLandCcAtlasOptions,
) -> eyre::Result<Vec<u8>> {
    let pixel_format = options.pixel_format;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&PAGE_MANIFEST_MAGIC);
    bytes.write_u32::<LittleEndian>(TEX_LAND_CC_METADATA_VERSION)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn tile(id: u32, width: u16, height: u16) -> DecodedTexmapTile {
        DecodedTexmapTile {
            id,
            width,
            height,
            rgba: vec![255; width as usize * height as usize * 4],
        }
    }

    #[test]
    fn none_upscale_config_preserves_original_pixels_and_size() {
        let rgba = vec![7u8; 64 * 64 * 4];
        let (width, height, out) = apply_upscale_config(
            64,
            64,
            &rgba,
            UpscaleConfig {
                target_size: 256,
                filter: UpscaleFilter::None,
            },
            &[],
        );

        assert_eq!(width, 64);
        assert_eq!(height, 64);
        assert_eq!(out.len(), rgba.len());
        assert_eq!(out, rgba);
    }

    #[test]
    fn bc7_oriented_land_page_is_block_aligned() {
        let options = TexLandCcAtlasOptions {
            atlas_width: 16,
            atlas_height: 16,
            gutter: 1,
            compression: CompressionFlag::None,
            upscale_64: UpscaleConfig::default(),
            upscale_128: UpscaleConfig::default(),
            upscale_64_passes: Vec::new(),
            upscale_128_passes: Vec::new(),
            upscale_profile: None,
            pixel_format: PagePixelFormat::Bc7,
            bc7_rdo_lambda: crate::bc7::DEFAULT_BC7_RDO_LAMBDA,
            bc7_rdo_lookback_blocks: crate::bc7::DEFAULT_BC7_RDO_LOOKBACK_BLOCKS,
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
}

fn serialize_slot_manifest(
    slots: &[TexLandCcSlotRecord],
    options: &TexLandCcAtlasOptions,
) -> eyre::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&SLOT_MANIFEST_MAGIC);
    bytes.write_u32::<LittleEndian>(TEX_LAND_CC_METADATA_VERSION)?;
    bytes.write_u32::<LittleEndian>(options.atlas_width)?;
    bytes.write_u32::<LittleEndian>(options.atlas_height)?;
    bytes.write_u32::<LittleEndian>(options.gutter as u32)?;
    bytes.push(packing_mode_repr(effective_packing_mode(options)));
    bytes.write_u32::<LittleEndian>(slots.len() as u32)?;
    for slot in slots {
        bytes.write_u32::<LittleEndian>(slot.id)?;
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
