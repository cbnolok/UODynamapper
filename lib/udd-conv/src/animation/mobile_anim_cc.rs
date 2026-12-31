//! Build-time support for `mobile_anim_cc.uddp`.
//!
//! This package targets classic `anim*.mul` / `anim*.idx` mobile-animation
//! sources plus Classic `AnimationFrame*.uop` packages when present. The atlas
//! packer uses 4-pixel-aligned content extents so the same metadata remains
//! valid for both RGBA8888 and BC7 page payloads.

use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{hash_map::Entry, BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use byteorder::{LittleEndian, WriteBytesExt};
use color_eyre::eyre::{self, ContextCompat, WrapErr};
use guillotiere::{size2, AtlasAllocator};
use crate::progress::{ProgressBar, ProgressStyle};
use log::{info, warn};
use rayon::prelude::*;
use udd_container::{
    AddFileRequest, AddOwnedFileRequest, CompressionFlag, DataType, LookupMode, UddpBuilder,
};
use uocf::animation_sequence::{AnimationSequence, STORED_DIRECTION_COUNT};
use uocf::classic::anim::{AnimFrame, AnimFrameInfo, AnimMap, MAX_ANIM_FILES};
use uocf::classic::animationframe_cc::AnimationFrameCc;
use uocf::classic::body_def::BodyDef;
use uocf::classic::bodyconv_def::BodyConvDef;
use uocf::uop_container::package::{LoadMode, UopPackage};
use uocf::utils::path::find_file_ignoring_case;

use super::animation_sequences::{load_animation_sequences, move_actions};
use super::mobile_prescale::{prescale_package, PrescaleEncoding, PrescaleOptions};
use super::frame_filter_table::{load_mobile_frame_filters, FramePackage, ResolvedFrameFilters};
use super::stride_cache::load_packer_stride_cache;
use super::frame_filters::{apply_frame_filter, FrameFilter};
use crate::atlas::bc_encode_device::{on_bc7_devices_at, Bc7EncodeQuality, MOBILE_ANIM_BC7_QUALITY};
use crate::bc7::{
    encode_for_vram_with_bc7_rdo_options_and_stage_progress_timed, Bc7ProgressStage,
    Bc7RdoOptions, Bc7StageTimings, preferred_bc7_encoder_backend, ImageExtent, RawImageFormat,
    VramTextureEncoding,
};
use crate::bc7_lossy::{condition_page, Bc7LossyLevel, ClipNeighbours, PageClips, MOBILE_ANIM_BC7_LOSSY_LEVEL};
use crate::bc7::condition::Placement;
use crate::page_compression::{mobile_anim_grey_mask_compression, mobile_anim_page_compression};
use crate::package_progress::{
    build_and_write_package_with_control, check_cancelled, AssetProgressReporter, AssetTaskProgress,
    AssetTaskProgressStage,
};
use crate::rgba_bounds::{count_nonzero_alpha, nonzero_alpha_bounds, RgbaBounds};
use crate::prefix_search::{longest_fitting_prefix, LazyPrefix};
use crate::source_paths::{find_first_dir_matching, source_path_label};
use crate::tex_art_cc::{is_grey_texel, is_opaque_texel, pack_grey_mask};
use crate::upscale::{apply_upscale_passes_owned, UpscaleFilter, UpscalePass};
use crate::upscale_profile::{UpscaleImageType, UpscaleProfile, UpscaleTarget};
use crate::{extrude_rgba_rect_edges, resolve_packing_axis, AtlasPackingMode};
use udd_assets::mobile_anim_cc::{
    encode_grey_masks, grey_mask_entry_path, page_entry_path, FrameGreyMask, MobileAnimCcAnimationRecord,
    MobileAnimCcFrameRecord, MobileAnimCcPageRecord, FRAME_HUE_ALL, FRAME_HUE_MASKED, FRAME_HUE_NONE,
    ANIMATION_MANIFEST_ENTRY_PATH, MOBILE_ANIM_CC_FLAG_UOP_SOURCE, BODY_TABLE_ENTRY_PATH, FRAME_MANIFEST_ENTRY_PATH,
    MISSING_PAGE_FRAME_INDEX, MISSING_PAGE_INDEX, PAGE_MANIFEST_ENTRY_PATH,
    ANIMATION_MANIFEST_MAGIC, FRAME_MANIFEST_MAGIC,
    MOBILE_ANIM_CC_METADATA_VERSION, MOB_TYPE_FLAG_USES_UOP_FRAMES, MOB_TYPE_GROUP_ANIMAL, MOB_TYPE_GROUP_EQUIPMENT,
    MOB_TYPE_GROUP_HUMAN, MOB_TYPE_GROUP_MONSTER, MOB_TYPE_GROUP_SEA_MONSTER, MOVE_ACTION_GROUP_COUNT,
    MOVE_ACTION_MOVEMENT_COUNT, NO_MOVE_ACTION, NO_SEQUENCE_FPS, PAGE_MANIFEST_MAGIC,
};
use udd_assets::tex_art_cc::PagePixelFormat;

mod body_table;

use body_table::{
    resolve_classic_bodies, serialize_body_table, ClassicBodyResolveRow, ClassicBodyTable, ClassicBodyTables,
    ClassicMobTypeRow, BODY_RESOLVE_FLAG_BODYCONV_DEF, BODY_RESOLVE_FLAG_BODY_DEF,
};

pub const DEFAULT_ATLAS_PAGE_WIDTH: u32 = 2048;
pub const DEFAULT_ATLAS_PAGE_HEIGHT: u32 = 2048;
pub const DEFAULT_ATLAS_GUTTER: u16 = 4;

const BC7_PROGRESS_FLUSH_UNITS: u64 = 256;
const MOBILE_ANIM_CC_FLAG_UNMAPPED_SOURCE_INDEX: u16 = 1 << 15;
/// Serialized animation record: body, action, direction, file, source index, frame start, frame count, flags, fps.
const ANIMATION_RECORD_SIZE: usize = 24;
/// The Classic client's flying animation switch for `GetActionFps` (`DAT_0074dca5`), set to 1 by both its callers of
/// `FUN_00407f52` (Classic 7.0.102.3, confirmed).
const CLASSIC_FLYING_ANIMATIONS: bool = true;
pub(crate) const CLASSIC_ANIMATIONFRAME_FILES: &[&str] = &[
    "AnimationFrame1.uop",
    "AnimationFrame2.uop",
    "AnimationFrame3.uop",
    "AnimationFrame4.uop",
    "AnimationFrame5.uop",
    "AnimationFrame6.uop",
    "animationframe1.uop",
    "animationframe2.uop",
    "animationframe3.uop",
    "animationframe4.uop",
    "animationframe5.uop",
    "animationframe6.uop",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MobileAnimCcBuildSummary {
    pub animation_count: u32,
    pub frame_count: u32,
    pub packed_frame_count: u32,
    pub page_count: u32,
    pub used_page_pixel_count: u64,
    pub filled_pixel_count: u64,
    pub empty_pixel_count: u64,
    pub atlas_width: u32,
    pub atlas_height: u32,
    /// Source entries that hold data but couldn't be read, each reported in a warning.
    pub skipped_animation_count: u32,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct MobileAnimCcAtlasOptions {
    pub atlas_width: u32,
    pub atlas_height: u32,
    pub gutter: u16,
    pub compression: CompressionFlag,
    pub pixel_format: PagePixelFormat,
    pub bc7_rdo_lambda: f32,
    pub bc7_rdo_lookback_blocks: usize,
    /// The lossy conditioning of the BC7 pages after the encode ([`crate::bc7_lossy`]); ignored for RGBA8888 pages
    /// and the 2x pages of `prescale`.
    pub bc7_lossy: Bc7LossyLevel,
    /// How hard the GPU encode of the BC7 pages searches ([`Bc7EncodeQuality`]); ignored for RGBA8888 pages and the
    /// 2x pages of `prescale`, which take UltraFast.
    pub bc7_quality: Bc7EncodeQuality,
    pub upscale_passes: Vec<UpscalePass>,
    pub upscale_profile: Option<Arc<UpscaleProfile>>,
    /// The MobileFrameFilters.kdl to read; when unset, the copy shipped with the tools
    /// ([`crate::conversion_tables::MOBILE_FRAME_FILTERS_KDL`]).
    #[serde(with = "crate::runtime_jobs::native_path::option")]
    pub frame_filters_path: Option<PathBuf>,
    /// The stride cache (MobileStrides.tsv) to fill the clips from; when unset, the copy shipped with the tools
    /// ([`crate::conversion_tables::MOBILE_STRIDES_TSV`]).
    #[serde(with = "crate::runtime_jobs::native_path::option")]
    pub stride_cache_path: Option<PathBuf>,
    /// The 2x frames made ahead of time and packed beside the frames ([`super::mobile_prescale`]); off by default.
    pub prescale: PrescaleOptions,
}

impl Default for MobileAnimCcAtlasOptions {
    fn default() -> Self {
        Self {
            atlas_width: DEFAULT_ATLAS_PAGE_WIDTH,
            atlas_height: DEFAULT_ATLAS_PAGE_HEIGHT,
            gutter: DEFAULT_ATLAS_GUTTER,
            compression: crate::page_compression::MOBILE_ANIM_PAGE_COMPRESSION,
            pixel_format: PagePixelFormat::Bc7,
            bc7_rdo_lambda: 0.0,
            bc7_rdo_lookback_blocks: crate::bc7::DEFAULT_BC7_RDO_LOOKBACK_BLOCKS,
            bc7_lossy: MOBILE_ANIM_BC7_LOSSY_LEVEL,
            bc7_quality: MOBILE_ANIM_BC7_QUALITY,
            upscale_passes: Vec::new(),
            upscale_profile: None,
            frame_filters_path: None,
            stride_cache_path: None,
            prescale: PrescaleOptions::default(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct DecodedMobileAnimFrame {
    pub global_frame_index: u32,
    pub width: u16,
    pub height: u16,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone)]
struct PresentAnimationCandidate {
    body_id: u16,
    action_id: u16,
    direction: u8,
    file_index: u8,
    source_index: u32,
    flags: u16,
    frames: PresentAnimationFrames,
}

#[derive(Debug, Clone)]
enum PresentAnimationFrames {
    Mul,
    AnimationFrameUop {
        path: Arc<PathBuf>,
        file_hash: u64,
        frame_metadata: Vec<AnimFrameInfo>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum PlannedAnimationSource {
    Mul {
        file_index: u8,
        source_index: u32,
    },
    AnimationFrameUop {
        path: Arc<PathBuf>,
        file_hash: u64,
        /// Stored direction (0..`STORED_DIRECTION_COUNT`) of the entry's frames.
        direction: u8,
    },
}

#[derive(Debug, Clone)]
struct PlannedMobileAnimFrame {
    body_id: u16,
    global_frame_index: u32,
    width: u16,
    height: u16,
    source_left: u16,
    source_top: u16,
    source_width: u16,
    source_height: u16,
    source: PlannedAnimationSource,
    source_frame_index: u16,
    /// The cleanup filter of the frame's body (`MobileFrameFilters.kdl`), set once the body records are known.
    filter: FrameFilter,
}

#[derive(Debug, Clone)]
pub struct BuiltMobileAnimPage {
    pub record: MobileAnimCcPageRecord,
    pub pixels: Vec<u8>,
    /// The page's `grey_mask_entry_path` entry.
    pub grey_masks: Vec<u8>,
    /// The page's frames and their clip neighbours, for the BC7 lossy conditioning; `None` leaves the page as encoded.
    pub clips: Option<PageClips>,
}

struct PackedMobileAnimPages {
    records: Vec<MobileAnimCcPageRecord>,
    stats: MobileAnimPageStats,
    timings: AtlasStageTimings,
}

/// Wall time of the atlas stages of a pack: the page bucket and prefix search, the source frame decodes, the page
/// allocation, blits and gutter extrusion, the page encode (BC7: summed per page, see [`MobileAnimEncodeTimings`])
/// and the page registration.
#[derive(Debug, Clone, Copy, Default)]
struct AtlasStageTimings {
    bucket_selection: Duration,
    frame_decode: Duration,
    page_build: Duration,
    page_encode: Duration,
    encode: MobileAnimEncodeTimings,
}

/// Wall time of every stage of a pack, logged once at the end.
#[derive(Debug, Clone, Copy, Default)]
struct MobileAnimCcStageTimings {
    load_sources: Duration,
    plan: Duration,
    trim: Duration,
    upscale: Duration,
    body_records: Duration,
    atlas: AtlasStageTimings,
    manifests: Duration,
    package_write: Duration,
    total: Duration,
}

impl MobileAnimCcStageTimings {
    fn log(&self) {
        let seconds = |duration: Duration| duration.as_secs_f64();
        let atlas = &self.atlas;
        info!(
            "CC mobile animation stage timing: load sources {:.3}s, plan {:.3}s, trim {:.3}s, upscale {:.3}s, body records {:.3}s, \
             bucket selection {:.3}s, frame decode {:.3}s, page build/blit {:.3}s, page encode {:.3}s \
             (thread time over the pages encoded at once: BC7 input {:.3}s, encode {:.3}s, RDO {:.3}s, flatten {:.3}s, lossy conditioning {:.3}s), page registration {:.3}s, manifests {:.3}s, \
             package compression and write {:.3}s, total {:.3}s",
            seconds(self.load_sources),
            seconds(self.plan),
            seconds(self.trim),
            seconds(self.upscale),
            seconds(self.body_records),
            seconds(atlas.bucket_selection),
            seconds(atlas.frame_decode),
            seconds(atlas.page_build),
            seconds(atlas.page_encode),
            seconds(atlas.encode.bc7.input),
            seconds(atlas.encode.bc7.encode),
            seconds(atlas.encode.bc7.rdo),
            seconds(atlas.encode.bc7.flatten),
            seconds(atlas.encode.condition),
            seconds(atlas.encode.register_pages),
            seconds(self.manifests),
            seconds(self.package_write),
            seconds(self.total),
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AtlasPageSize {
    width: u32,
    height: u32,
}

impl AtlasPageSize {
    fn area(self) -> u64 {
        self.width as u64 * self.height as u64
    }
}

#[derive(Debug, Clone, Copy)]
struct PagePackCandidate<Key> {
    sort_key: Key,
    width_axis: crate::PackingAxis,
    height_axis: crate::PackingAxis,
    alloc_area: u32,
}

struct DecodedPageFrame {
    frame: DecodedMobileAnimFrame,
    width_axis: crate::PackingAxis,
    height_axis: crate::PackingAxis,
    alloc_area: u32,
}

struct PlannedPageFrame {
    frame: PlannedMobileAnimFrame,
    width_axis: crate::PackingAxis,
    height_axis: crate::PackingAxis,
    alloc_area: u32,
}


#[derive(Debug, Clone, Copy, Default)]
struct MobileAnimPageStats {
    used_page_pixel_count: u64,
    filled_pixel_count: u64,
    empty_pixel_count: u64,
}

#[derive(Debug, Clone, Copy, Default)]
struct MobileAnimEncodeTimings {
    bc7: Bc7StageTimings,
    /// The BC7 lossy conditioning, summed over the pages.
    condition: Duration,
    register_pages: Duration,
}

impl MobileAnimEncodeTimings {
    fn add_assign(&mut self, other: Self) {
        self.bc7.add_assign(other.bc7);
        self.condition += other.condition;
        self.register_pages += other.register_pages;
    }
}

pub fn convert_anim_mul_to_mobile_anim_cc_uddp(
    client_dir: &Path,
    out_file: &Path,
    options: &MobileAnimCcAtlasOptions,
) -> eyre::Result<MobileAnimCcBuildSummary> {
    convert_anim_mul_to_mobile_anim_cc_uddp_from_sources(&[client_dir.to_path_buf()], out_file, options)
}

pub fn convert_anim_mul_to_mobile_anim_cc_uddp_from_sources(
    source_dirs: &[PathBuf],
    out_file: &Path,
    options: &MobileAnimCcAtlasOptions,
) -> eyre::Result<MobileAnimCcBuildSummary> {
    convert_anim_mul_to_mobile_anim_cc_uddp_from_sources_with_progress(
        source_dirs,
        out_file,
        options,
        |_| {},
        |_| {},
    )
}

pub fn convert_anim_mul_to_mobile_anim_cc_uddp_from_sources_with_progress(
    source_dirs: &[PathBuf],
    out_file: &Path,
    options: &MobileAnimCcAtlasOptions,
    payload_progress: impl Fn(AssetTaskProgress) + Sync,
    package_progress: impl FnMut(udd_container::BuildProgress),
) -> eyre::Result<MobileAnimCcBuildSummary> {
    convert_anim_mul_to_mobile_anim_cc_uddp_from_sources_with_control(
        source_dirs, out_file, options, payload_progress, package_progress, &|| false,
    )
}

/// Pack the Classic mobile atlas with cooperative cancellation before package assembly starts.
pub fn convert_anim_mul_to_mobile_anim_cc_uddp_from_sources_with_control(
    source_dirs: &[PathBuf],
    out_file: &Path,
    options: &MobileAnimCcAtlasOptions,
    payload_progress: impl Fn(AssetTaskProgress) + Sync,
    mut package_progress: impl FnMut(udd_container::BuildProgress),
    is_cancelled: &(dyn Fn() -> bool + Sync),
) -> eyre::Result<MobileAnimCcBuildSummary> {
    check_cancelled(is_cancelled)?;
    validate_options(options)?;
    let stride_cache = load_packer_stride_cache(options.stride_cache_path.as_deref())?;
    let payload_progress_reporter = AssetProgressReporter::new(payload_progress);
    let payload_progress = |progress| payload_progress_reporter.report(progress);
    let total_timer = Instant::now();

    let client_dir = find_first_dir_matching(source_dirs, &[&["anim.idx", "anim.mul"]])
        .ok_or_else(|| eyre::eyre!(
            "no classic animation sources found in any provided path: expected anim.mul/anim.idx"
        ))?;

    info!(
        "Converting CC mobile animations from classic MUL format to {}",
        out_file.display()
    );
    print_classic_animation_source_files(&client_dir);

    let mut stage_timings = MobileAnimCcStageTimings::default();
    let planning_timer = Instant::now();
    let stage_timer = Instant::now();
    let anim_map = AnimMap::load(&client_dir)
        .wrap_err_with(|| format!("load animation sources from {}", client_dir.display()))?;
    stage_timings.load_sources = stage_timer.elapsed();
    payload_progress(AssetTaskProgress {
        stage: AssetTaskProgressStage::Extracting,
        completed: 0,
        total: 1,
    });
    let stage_timer = Instant::now();
    let (mut planned_frames, mut animation_records, mut frame_records, skipped_animation_count) =
        plan_present_animations(&client_dir, &anim_map, is_cancelled)?;
    stage_timings.plan = stage_timer.elapsed();
    let stage_timer = Instant::now();
    apply_planned_transparent_trim(
        &mut planned_frames,
        &mut frame_records,
        &anim_map,
        options,
        is_cancelled,
    )?;
    stage_timings.trim = stage_timer.elapsed();
    let stage_timer = Instant::now();
    apply_planned_upscale(&mut planned_frames, &mut frame_records, options, is_cancelled)?;
    stage_timings.upscale = stage_timer.elapsed();
    payload_progress(AssetTaskProgress {
        stage: AssetTaskProgressStage::Extracting,
        completed: 1,
        total: 1,
    });
    check_cancelled(is_cancelled)?;
    let packed_frame_count = planned_frames.len() as u32;
    let stage_timer = Instant::now();
    let body_resolve_records = build_body_resolve_records(&client_dir)?;
    let (body_type_records, sequences) = build_body_type_records(&client_dir)?;
    fill_uop_animation_fps(&mut animation_records, &body_type_records, &sequences);
    let body_table = resolve_classic_bodies(ClassicBodyTables {
        body_resolve: &body_resolve_records,
        body_types: &body_type_records,
    }, &animation_records)?;
    set_frame_filters(&mut planned_frames, options, &body_table)?;
    stage_timings.body_records = stage_timer.elapsed();
    info!(
        "CC mobile animation planning prepared {} frames, {} animations, {} body resolves, {} server bodies with \
         frames, {} move action sets in {:.3}s",
        packed_frame_count,
        animation_records.len(),
        body_resolve_records.len(),
        body_table.bodies.len(),
        body_table.move_action_sets.len(),
        planning_timer.elapsed().as_secs_f64()
    );

    let mut package = UddpBuilder::new(LookupMode::VirtualPathHash);
    let pack_timer = Instant::now();
    let clip_neighbours = conditions_pages(options).then(|| clip_neighbours(&planned_frames, &animation_records));
    let packed_pages = pack_planned_frames_into_package(
        &mut package,
        planned_frames,
        &mut frame_records,
        &anim_map,
        options,
        clip_neighbours.as_ref(),
        &payload_progress,
        is_cancelled,
    )?;
    info!(
        "CC mobile animation atlas and texture payload build wrote {} pages in {:.3}s",
        packed_pages.records.len(),
        pack_timer.elapsed().as_secs_f64()
    );
    stage_timings.atlas = packed_pages.timings;

    let stage_timer = Instant::now();
    let page_manifest = serialize_page_record_manifest(&packed_pages.records, options)?;
    let animation_manifest = serialize_animation_manifest(&animation_records)?;
    let frame_manifest = serialize_frame_manifest(&frame_records)?;
    let body_table_manifest = serialize_body_table(&body_table)?;

    for (path, data) in [
        (PAGE_MANIFEST_ENTRY_PATH, page_manifest.as_slice()),
        (ANIMATION_MANIFEST_ENTRY_PATH, animation_manifest.as_slice()),
        (FRAME_MANIFEST_ENTRY_PATH, frame_manifest.as_slice()),
        (BODY_TABLE_ENTRY_PATH, body_table_manifest.as_slice()),
    ] {
        package.add_file(AddFileRequest {
            data_type: DataType::Metadata as u8,
            compression: CompressionFlag::ZstdNoDict,
            width: 0,
            height: 0,
            virtual_path: Some(path),
            path_hash64: None,
            id: None,
            data,
        })?;
    }
    stage_timings.manifests = stage_timer.elapsed();

    let package_timer = Instant::now();
    let previous_strides = super::mobile_strides::strides_before_repack(out_file);
    build_and_write_package_with_control(package, out_file, &mut package_progress, is_cancelled)?;
    super::mobile_strides::keep_repacked_strides(out_file, &client_dir,
        |path| udd_assets::MobileAnimCcPackage::load(path), &previous_strides, &stride_cache)?;
    prescale_package(out_file, out_file, &options.prescale, &PrescaleEncoding { compression: options.compression,
        bc7_rdo_lambda: options.bc7_rdo_lambda, bc7_rdo_lookback_blocks: options.bc7_rdo_lookback_blocks }, false)?;
    stage_timings.package_write = package_timer.elapsed();
    info!(
        "CC mobile animation package build and write completed in {:.3}s",
        stage_timings.package_write.as_secs_f64()
    );

    let summary = MobileAnimCcBuildSummary {
        animation_count: animation_records.len() as u32,
        frame_count: frame_records.len() as u32,
        packed_frame_count,
        page_count: packed_pages.records.len() as u32,
        used_page_pixel_count: packed_pages.stats.used_page_pixel_count,
        filled_pixel_count: packed_pages.stats.filled_pixel_count,
        empty_pixel_count: packed_pages.stats.empty_pixel_count,
        atlas_width: options.atlas_width,
        atlas_height: options.atlas_height,
        skipped_animation_count,
    };
    stage_timings.total = total_timer.elapsed();
    stage_timings.log();
    info!(
        "CC mobile animation conversion completed in {:.3}s",
        stage_timings.total.as_secs_f64()
    );
    Ok(summary)
}

/// Where a Classic body's frames are stored: `AnimationFrame*.uop`, or the `anim*.mul` file index; and the body id.
type ClassicFramesKey = (bool, u8, u16);

fn planned_frames_key(frame: &PlannedMobileAnimFrame) -> ClassicFramesKey {
    match frame.source {
        PlannedAnimationSource::Mul { file_index, .. } => (false, file_index, frame.body_id),
        PlannedAnimationSource::AnimationFrameUop { .. } => (true, 0, frame.body_id),
    }
}

/// Sets each planned frame's cleanup filter: the `MobileFrameFilters.kdl` entries of package "cc", their server
/// bodies followed to the frames the client draws for them (the server body table).
fn set_frame_filters(
    planned_frames: &mut [PlannedMobileAnimFrame],
    options: &MobileAnimCcAtlasOptions,
    body_table: &ClassicBodyTable,
) -> eyre::Result<()> {
    let (path, table) = load_mobile_frame_filters(options.frame_filters_path.as_deref())?;
    println!("Using mobile frame filters: {}", path.display());
    let stored = planned_frames.iter().map(planned_frames_key).collect::<HashSet<_>>();
    let frames_of = |body: u16| {
        let index = body_table.bodies.binary_search_by_key(&body, |record| record.body_id).ok()?;
        let record = &body_table.bodies[index];
        let key = (record.uses_uop_frames(), record.file_index, record.frames_body_id);
        stored.contains(&key).then_some(key)
    };
    let describe = |(uop, file_index, body): ClassicFramesKey| {
        if uop {
            format!("AnimationFrame body {body}")
        } else {
            format!("{} body {body}", classic_anim_mul_name(file_index))
        }
    };
    let resolved: ResolvedFrameFilters<ClassicFramesKey> = table.resolve(FramePackage::Cc, frames_of, describe)?;
    resolved.log(FramePackage::Cc, describe);
    for frame in planned_frames {
        frame.filter = resolved.filter_for(planned_frames_key(frame));
    }
    Ok(())
}

fn summarize_mobile_anim_pages(pages: &[BuiltMobileAnimPage]) -> MobileAnimPageStats {
    let mut stats = MobileAnimPageStats::default();
    for page in pages {
        let filled_pixels = count_nonzero_alpha(&page.pixels);
        stats.add_page_bounds(page.record.used_width, page.record.used_height, filled_pixels);
    }
    stats
}

impl MobileAnimPageStats {
    fn add_page_bounds(&mut self, used_width: u32, used_height: u32, filled_pixels: u64) {
        let used_pixels = used_width as u64 * used_height as u64;
        self.used_page_pixel_count += used_pixels;
        self.filled_pixel_count += filled_pixels;
        self.empty_pixel_count += used_pixels.saturating_sub(filled_pixels);
    }
}

fn print_classic_animation_source_files(client_dir: &Path) {
    for file_index in 0..MAX_ANIM_FILES {
        let mul_name = classic_anim_mul_name(file_index);
        let idx_name = if file_index == 0 {
            "anim.idx".to_string()
        } else {
            format!("anim{}.idx", file_index + 1)
        };
        let idx_path = find_file_ignoring_case(client_dir, &idx_name);
        let mul_path = find_file_ignoring_case(client_dir, mul_name);
        if let (Some(idx_path), Some(mul_path)) = (idx_path, mul_path) {
            println!("Using CC animation index source file: {}", source_path_label(client_dir, &idx_path));
            println!("Using CC animation source file (MUL): {}", source_path_label(client_dir, &mul_path));
        }
    }
    for path in discover_classic_animationframe_paths(client_dir) {
        println!("Using CC animation source file (UOP): {}", source_path_label(client_dir, &path));
    }
}

fn build_body_resolve_records(client_dir: &Path) -> eyre::Result<Vec<ClassicBodyResolveRow>> {
    let mut records = BTreeMap::<u16, ClassicBodyResolveRow>::new();

    let body_def_path = client_dir.join("Body.def");
    if body_def_path.is_file() {
        let body_def = BodyDef::load(&body_def_path)
            .wrap_err_with(|| format!("load {}", body_def_path.display()))?;
        for (&body_id, entry) in body_def.iter() {
            records.insert(body_id, ClassicBodyResolveRow {
                body_id,
                resolved_body_id: entry.graphic,
                hue: entry.hue,
                file_index: 0,
                mount_height: 0,
                flags: BODY_RESOLVE_FLAG_BODY_DEF,
            });
        }
    }

    let bodyconv_path = client_dir.join("Bodyconv.def");
    if bodyconv_path.is_file() {
        let bodyconv = BodyConvDef::load(&bodyconv_path)
            .wrap_err_with(|| format!("load {}", bodyconv_path.display()))?;
        for (&body_id, entry) in bodyconv.iter() {
            records
                .entry(body_id)
                .and_modify(|record| {
                    record.resolved_body_id = entry.graphic;
                    record.file_index = entry.file_index;
                    record.mount_height = entry.mount_height;
                    record.flags |= BODY_RESOLVE_FLAG_BODYCONV_DEF;
                })
                .or_insert(ClassicBodyResolveRow {
                    body_id,
                    resolved_body_id: entry.graphic,
                    hue: 0,
                    file_index: entry.file_index,
                    mount_height: entry.mount_height,
                    flags: BODY_RESOLVE_FLAG_BODYCONV_DEF,
                });
        }
    }

    Ok(records.into_values().collect())
}

/// The `mobtypes.txt` rows, with the move actions of `AnimationSequence.uop` for the UOP-flagged ones (the
/// client reads them for those bodies only: `CMobile_UpdateUopMoveAction` 0x005b6e40, Classic 7.0.102.3), and the
/// sequences, loaded only when a row is UOP-flagged.
fn build_body_type_records(
    client_dir: &Path,
) -> eyre::Result<(Vec<ClassicMobTypeRow>, BTreeMap<u32, AnimationSequence>)> {
    let path = client_dir.join("mobtypes.txt");
    if !path.is_file() {
        return Ok((Vec::new(), BTreeMap::new()));
    }

    let mut records =
        parse_mobtypes_txt(&fs::read_to_string(&path).wrap_err_with(|| format!("read {}", path.display()))?)?;
    let mut sequences = BTreeMap::new();
    if records.iter().any(|record| record.flags & MOB_TYPE_FLAG_USES_UOP_FRAMES != 0) {
        (sequences, _) =
            load_animation_sequences(client_dir, "CC", "UOP bodies keep the fixed movement actions")?;
        fill_uop_move_actions(&mut records, &sequences)?;
    }
    Ok((records, sequences))
}

/// Sets the fps of the UOP records of every UOP-flagged body with a sequence entry to `GetActionFps` of the record's
/// action, flying animations on: `CMobile_SetUopAction` 0x005b6580 sets such a body's frame time to 1000 / that fps
/// (Classic 7.0.102.3, confirmed; the client turns the fps switch on at startup, `FUN_00407f52`). The others keep
/// `NO_SEQUENCE_FPS`.
fn fill_uop_animation_fps(
    animations: &mut [MobileAnimCcAnimationRecord],
    body_types: &[ClassicMobTypeRow],
    sequences: &BTreeMap<u32, AnimationSequence>,
) {
    let uop_bodies = body_types
        .iter()
        .filter(|record| record.flags & MOB_TYPE_FLAG_USES_UOP_FRAMES != 0)
        .map(|record| record.body_id)
        .collect::<HashSet<_>>();
    let mut timed = 0usize;
    for animation in animations
        .iter_mut()
        .filter(|animation| animation.flags & MOBILE_ANIM_CC_FLAG_UOP_SOURCE != 0)
        .filter(|animation| uop_bodies.contains(&animation.body_id))
    {
        if let Some(sequence) = sequences.get(&u32::from(animation.body_id)) {
            animation.fps = sequence.action_fps(u32::from(animation.action_id), CLASSIC_FLYING_ANIMATIONS);
            timed += 1;
        }
    }
    info!("CC UOP animations timed by their sequence fps: {timed}");
}

/// Sets the move actions of every UOP-flagged record from its body's sequence; the others keep `NO_MOVE_ACTION`.
fn fill_uop_move_actions(
    records: &mut [ClassicMobTypeRow],
    sequences: &BTreeMap<u32, AnimationSequence>,
) -> eyre::Result<()> {
    let mut without_sequence = 0usize;
    for record in records.iter_mut().filter(|record| record.flags & MOB_TYPE_FLAG_USES_UOP_FRAMES != 0) {
        let sequence = sequences.get(&u32::from(record.body_id));
        without_sequence += usize::from(sequence.is_none());
        record.move_actions = move_actions(sequence)?;
    }
    info!("CC UOP bodies without an animation sequence: {without_sequence}");
    Ok(())
}

pub(crate) fn parse_mobtypes_txt(text: &str) -> eyre::Result<Vec<ClassicMobTypeRow>> {
    let mut records = BTreeMap::<u16, ClassicMobTypeRow>::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || !line.as_bytes()[0].is_ascii_digit() {
            continue;
        }
        let line = line.split('#').next().unwrap_or("").trim();
        let mut parts = line.split_whitespace();
        let Some(body) = parts.next() else { continue; };
        let Some(type_name) = parts.next() else { continue; };
        let Some(flags) = parts.next() else { continue; };

        let Ok(body_id) = body.parse::<u16>() else { continue; };
        let Some(group_type) = mob_type_group(type_name) else { continue; };
        let flags = u32::from_str_radix(flags.trim_start_matches("0x").trim_start_matches("0X"), 16)
            .unwrap_or(0);

        records.insert(body_id, ClassicMobTypeRow {
            body_id,
            group_type,
            flags: 0x8000_0000 | flags,
            move_actions: [[NO_MOVE_ACTION; MOVE_ACTION_MOVEMENT_COUNT]; MOVE_ACTION_GROUP_COUNT],
        });
    }
    Ok(records.into_values().collect())
}

fn mob_type_group(type_name: &str) -> Option<u8> {
    match type_name.to_ascii_lowercase().as_str() {
        "monster" => Some(MOB_TYPE_GROUP_MONSTER),
        "sea_monster" => Some(MOB_TYPE_GROUP_SEA_MONSTER),
        "animal" => Some(MOB_TYPE_GROUP_ANIMAL),
        "human" => Some(MOB_TYPE_GROUP_HUMAN),
        "equipment" => Some(MOB_TYPE_GROUP_EQUIPMENT),
        _ => None,
    }
}

/// Whether the pack conditions its BC7 pages (`options.bc7_lossy`).
fn conditions_pages(options: &MobileAnimCcAtlasOptions) -> bool {
    options.pixel_format == PagePixelFormat::Bc7 && options.bc7_lossy != Bc7LossyLevel::Lossless
}

/// The clips' consecutive frames for the BC7 lossy conditioning: a Classic frame record has its own placement, keyed by
/// its global frame index; a frame without pixels has none.
fn clip_neighbours(
    planned_frames: &[PlannedMobileAnimFrame],
    animation_records: &[MobileAnimCcAnimationRecord],
) -> ClipNeighbours {
    let placed: HashSet<u32> = planned_frames
        .iter()
        .filter(|frame| frame.width != 0 && frame.height != 0)
        .map(|frame| frame.global_frame_index)
        .collect();
    ClipNeighbours::new(
        animation_records.iter().map(|record| (record.frame_start, u32::from(record.frame_count))),
        |frame| placed.contains(&frame).then_some(u64::from(frame)),
    )
}

/// A packed page's frames (`page_frames`, by global frame index in the packer's order) as the conditioning takes them:
/// their allocations with `options.gutter` around them, their anchors and their clip neighbours on the page.
fn page_clips(
    page_index: u32,
    page_frames: &[u32],
    frame_records: &[MobileAnimCcFrameRecord],
    neighbours: &ClipNeighbours,
    options: &MobileAnimCcAtlasOptions,
) -> PageClips {
    let mut keys = Vec::with_capacity(page_frames.len());
    let mut placements = Vec::with_capacity(page_frames.len());
    for &frame in page_frames {
        let Some(record) = frame_records.get(frame as usize) else { continue };
        if record.page_index != page_index || record.width == 0 || record.height == 0 {
            continue;
        }
        keys.push(u64::from(frame));
        placements.push(Placement::in_gutter(
            u32::from(record.x),
            u32::from(record.y),
            u32::from(record.width),
            u32::from(record.height),
            options.gutter,
            (i32::from(record.center_x), i32::from(record.height) + i32::from(record.center_y)),
        ));
    }
    PageClips { adjacent: neighbours.on_page(&keys), placements }
}

fn validate_options(options: &MobileAnimCcAtlasOptions) -> eyre::Result<()> {
    if options.atlas_width == 0 || options.atlas_height == 0 {
        eyre::bail!("mobile animation atlas dimensions must be non-zero");
    }
    Ok(())
}

fn encode_and_add_mobile_anim_page_chunk(
    package: &mut UddpBuilder,
    pages: &mut Vec<BuiltMobileAnimPage>,
    options: &MobileAnimCcAtlasOptions,
    payload_progress: &(dyn Fn(AssetTaskProgress) + Sync),
    payload_stage: AssetTaskProgressStage,
    payload_completed: &AtomicU64,
    rdo_payload_completed: &AtomicU64,
    payload_total: u64,
    is_cancelled: &(dyn Fn() -> bool + Sync),
) -> eyre::Result<MobileAnimEncodeTimings> {
    check_cancelled(is_cancelled)?;
    let chunk_frames = pages
        .iter()
        .map(|page| page.record.frame_count as u64)
        .sum::<u64>();
    let chunk_bc7_blocks = if options.pixel_format == PagePixelFormat::Bc7 {
        mobile_anim_chunk_bc7_blocks(pages)
    } else {
        0
    };
    for page in pages.iter_mut() {
        package.add_owned_file(AddOwnedFileRequest {
            data_type: DataType::Metadata as u8,
            compression: mobile_anim_grey_mask_compression(options.compression),
            width: 0,
            height: 0,
            virtual_path: Some(grey_mask_entry_path(page.record.page_index)),
            path_hash64: None,
            id: None,
            data: std::mem::take(&mut page.grey_masks),
        })?;
    }
    if options.pixel_format != PagePixelFormat::Bc7 {
        for page in pages.drain(..) {
            package.add_owned_file(AddOwnedFileRequest {
                data_type: DataType::Texture as u8,
                compression: mobile_anim_page_compression(options.compression, PagePixelFormat::Rgba8888),
                width: page.record.used_width,
                height: page.record.used_height,
                virtual_path: Some(page_entry_path(page.record.page_index, PagePixelFormat::Rgba8888)),
                path_hash64: None,
                id: None,
                data: page.pixels,
            })?;
        }
        let completed = payload_completed
            .fetch_add(chunk_frames, Ordering::Relaxed)
            .saturating_add(chunk_frames)
            .min(payload_total);
        payload_progress(AssetTaskProgress {
            stage: payload_stage,
            completed,
            total: payload_total,
        });
        return Ok(MobileAnimEncodeTimings::default());
    }

    let encode_units_completed = AtomicU64::new(0);
    let rdo_units_completed = AtomicU64::new(0);
    let rdo_enabled =
        options.bc7_rdo_lambda.is_finite() && options.bc7_rdo_lambda > f32::EPSILON;
    let report_bc7_progress = |stage: Bc7ProgressStage, units: u64| {
        let (asset_stage, stage_units, stage_completed) = match stage {
            Bc7ProgressStage::Encode => (
                AssetTaskProgressStage::EncodingBc7,
                encode_units_completed.fetch_add(units, Ordering::Relaxed).saturating_add(units),
                payload_completed.load(Ordering::Relaxed),
            ),
            Bc7ProgressStage::Rdo => (
                AssetTaskProgressStage::ApplyingRdo,
                rdo_units_completed.fetch_add(units, Ordering::Relaxed).saturating_add(units),
                rdo_payload_completed.load(Ordering::Relaxed),
            ),
        };
        let chunk_progress = chunk_frames
            .saturating_mul(stage_units.min(chunk_bc7_blocks))
            .checked_div(chunk_bc7_blocks)
            .unwrap_or(chunk_frames);
        payload_progress(AssetTaskProgress {
            stage: asset_stage,
            completed: stage_completed.saturating_add(chunk_progress).min(payload_total),
            total: payload_total,
        });
    };
    let (encoded_pages, bc7_timings, condition) = encode_mobile_anim_page_chunk(
        pages,
        options,
        None,
        if options.pixel_format == PagePixelFormat::Bc7 {
            Some(&report_bc7_progress)
        } else {
            None
        },
        is_cancelled,
    )?;
    check_cancelled(is_cancelled)?;
    let register_timer = Instant::now();
    for (page_path, stored_page, width, height) in encoded_pages {
        package.add_owned_file(AddOwnedFileRequest {
            data_type: DataType::Texture as u8,
            compression: mobile_anim_page_compression(options.compression, options.pixel_format),
            width,
            height,
            virtual_path: Some(page_path),
            path_hash64: None,
            id: None,
            data: stored_page,
        })?;
    }
    let register_pages = register_timer.elapsed();
    pages.clear();
    let completed = payload_completed
        .fetch_add(chunk_frames, Ordering::Relaxed)
        .saturating_add(chunk_frames)
        .min(payload_total);
    if rdo_enabled {
        let completed = rdo_payload_completed
            .fetch_add(chunk_frames, Ordering::Relaxed)
            .saturating_add(chunk_frames)
            .min(payload_total);
        payload_progress(AssetTaskProgress {
            stage: AssetTaskProgressStage::ApplyingRdo,
            completed,
            total: payload_total,
        });
    } else {
        payload_progress(AssetTaskProgress {
            stage: AssetTaskProgressStage::EncodingBc7,
            completed,
            total: payload_total,
        });
    }
    Ok(MobileAnimEncodeTimings {
        bc7: bc7_timings,
        condition,
        register_pages,
    })
}

/// Encodes the chunk's pages in parallel, one task per page, in page order. A page's BC7 encode (at
/// `options.bc7_quality`) and RDO split it as they would alone (the RDO by rows, sized from the pool's thread count,
/// which a nested task sees unchanged), so the blocks are those of encoding the pages one after another; a page with
/// clips is then conditioned at `options.bc7_lossy` on its task. The timings (the conditioning's last) are summed over
/// the pages.
fn encode_mobile_anim_page_chunk(
    pages: &[BuiltMobileAnimPage],
    options: &MobileAnimCcAtlasOptions,
    pb: Option<&ProgressBar>,
    progress: Option<&(dyn Fn(Bc7ProgressStage, u64) + Sync)>,
    is_cancelled: &(dyn Fn() -> bool + Sync),
) -> eyre::Result<(Vec<(String, Vec<u8>, u32, u32)>, Bc7StageTimings, Duration)> {
    debug_assert!(options.pixel_format == PagePixelFormat::Bc7);
    let encoding = VramTextureEncoding::Bc7(preferred_bc7_encoder_backend());
    let rdo_options = on_bc7_devices_at(Bc7RdoOptions::sparse_atlas(
        options.bc7_rdo_lambda,
        options.bc7_rdo_lookback_blocks,
    ), options.bc7_quality);
    let pending_progress = AtomicU64::new(0);
    let encoded = pages
        .par_iter()
        .map(|page| {
            check_cancelled(is_cancelled)?;
            let extent = ImageExtent::new(page.record.used_width, page.record.used_height)
                .map_err(|e| eyre::eyre!("{e}"))?;
            let (encoded, timings) = encode_for_vram_with_bc7_rdo_options_and_stage_progress_timed(
                &page.pixels,
                extent,
                RawImageFormat::Rgba8888,
                encoding,
                &rdo_options,
                |stage, units| {
                    let units = units as u64;
                    add_bc7_progress(pb, &pending_progress, units);
                    if let Some(progress) = progress {
                        progress(stage, units);
                    }
                },
            )
            .map_err(|e| {
                eyre::eyre!("BC7 encode mobile animation page {}: {e}", page.record.page_index)
            })?;
            let mut blocks = encoded.into_bytes().to_vec();
            let condition_timer = Instant::now();
            if let Some(clips) = &page.clips {
                blocks = condition_page(options.bc7_lossy, &page.pixels, page.record.used_width,
                    page.record.used_height, blocks, clips)
                    .map_err(|e| eyre::eyre!("condition mobile animation page {}: {e}", page.record.page_index))?;
            }
            let condition = condition_timer.elapsed();
            let encoded_page = (
                page_entry_path(page.record.page_index, PagePixelFormat::Bc7),
                blocks,
                page.record.used_width,
                page.record.used_height,
            );
            Ok((encoded_page, timings, condition))
        })
        .collect::<eyre::Result<Vec<_>>>()?;
    let mut encoded_pages = Vec::with_capacity(encoded.len());
    let mut bc7_timings = Bc7StageTimings::default();
    let mut condition = Duration::ZERO;
    for (encoded_page, timings, page_condition) in encoded {
        bc7_timings.add_assign(timings);
        condition += page_condition;
        encoded_pages.push(encoded_page);
    }
    flush_bc7_progress(pb, &pending_progress);
    Ok((encoded_pages, bc7_timings, condition))
}

fn mobile_anim_chunk_bc7_blocks(pages: &[BuiltMobileAnimPage]) -> u64 {
    pages
        .iter()
        .map(|page| {
            let blocks_wide = page.record.used_width.div_ceil(crate::BC7_BLOCK_DIM);
            let blocks_high = page.record.used_height.div_ceil(crate::BC7_BLOCK_DIM);
            blocks_wide as u64 * blocks_high as u64
        })
        .sum()
}

fn add_bc7_progress(pb: Option<&ProgressBar>, pending: &AtomicU64, units: u64) {
    let Some(pb) = pb else {
        return;
    };
    let pending_units = pending.fetch_add(units, Ordering::Relaxed) + units;
    if pending_units >= BC7_PROGRESS_FLUSH_UNITS {
        let flush_units = pending.swap(0, Ordering::AcqRel);
        if flush_units != 0 {
            pb.inc(flush_units);
        }
    }
}

fn flush_bc7_progress(pb: Option<&ProgressBar>, pending: &AtomicU64) {
    if let Some(pb) = pb {
        let flush_units = pending.swap(0, Ordering::AcqRel);
        if flush_units != 0 {
            pb.inc(flush_units);
        }
    }
}

fn plan_present_animations(
    client_dir: &Path,
    anim_map: &AnimMap,
    is_cancelled: &(dyn Fn() -> bool + Sync),
) -> eyre::Result<(Vec<PlannedMobileAnimFrame>, Vec<MobileAnimCcAnimationRecord>, Vec<MobileAnimCcFrameRecord>, u32)> {
    check_cancelled(is_cancelled)?;
    let mut planned_frames = Vec::new();
    let mut animation_records = Vec::new();
    let mut frame_records = Vec::new();
    let mut skipped_animation_count = 0u32;

    let mut candidates = collect_present_animation_candidates(anim_map);
    let animationframe_paths = discover_classic_animationframe_paths(client_dir);
    let animationframe_candidates = decode_classic_animationframe_packages(&animationframe_paths, is_cancelled)?;
    candidates.extend(animationframe_candidates);
    let source_summary = format_candidate_source_summary(&candidates);
    println!(
        "Classic mobile animation candidates: {}",
        source_summary
    );

    let pb = ProgressBar::new(candidates.len() as u64);
    pb.set_style(ProgressStyle::default_bar()
        .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} {msg} ({eta})")
        .unwrap()
        .progress_chars("#>-"));
    pb.set_message("planning mobile animation candidates");

    let mut active_source = String::new();
    for candidate in candidates {
        check_cancelled(is_cancelled)?;
        pb.inc(1);
        let source_label = candidate_source_label(&candidate);
        if source_label != active_source {
            active_source = source_label;
            pb.set_message(format!("planning {active_source}"));
        }
        let read = match decode_candidate_animation_frame_metadata(&candidate, anim_map) {
            Ok(frames) if frames.is_empty() => Err("it has no frames".to_string()),
            Ok(frames) if frames.len() > u16::MAX as usize => Err(format!("it has {} frames", frames.len())),
            Ok(frames) => Ok(frames),
            Err(error) => Err(format!("{error:#}")),
        };
        let frames = match read {
            Ok(frames) => frames,
            Err(reason) => {
                // Custom art can't vanish unnoticed: every entry holding data is packed or named here.
                warn!(
                    "Skipped {active_source} entry {} (body {}, action {}, direction {}): {reason}",
                    candidate.source_index, candidate.body_id, candidate.action_id, candidate.direction
                );
                skipped_animation_count += 1;
                continue;
            }
        };
        let frame_count = frames.len() as u16;
        let source = planned_animation_source(&candidate);

        let animation_index = animation_records.len() as u32;
        let frame_start = frame_records.len() as u32;
        for (frame_index, frame) in frames.iter().enumerate() {
            let global_frame_index = frame_records.len() as u32;
            frame_records.push(empty_frame_record(
                animation_index,
                frame_index as u16,
                frame,
            ));
            if frame.width != 0 && frame.height != 0 {
                planned_frames.push(PlannedMobileAnimFrame {
                    body_id: candidate.body_id,
                    global_frame_index,
                    width: frame.width,
                    height: frame.height,
                    source_left: 0,
                    source_top: 0,
                    source_width: frame.width,
                    source_height: frame.height,
                    source: source.clone(),
                    source_frame_index: frame_index as u16,
                    filter: FrameFilter::None,
                });
            }
        }
        animation_records.push(MobileAnimCcAnimationRecord {
            body_id: candidate.body_id,
            action_id: candidate.action_id,
            direction: candidate.direction,
            file_index: candidate.file_index,
            source_index: candidate.source_index,
            frame_start,
            frame_count,
            flags: candidate.flags,
            fps: NO_SEQUENCE_FPS,
        });
    }
    pb.finish_with_message(format!("Classic mobile animations planned from {source_summary}"));
    if skipped_animation_count != 0 {
        warn!("Skipped {skipped_animation_count} Classic animation entries that couldn't be read; each is named above");
    }

    Ok((planned_frames, animation_records, frame_records, skipped_animation_count))
}

fn planned_animation_source(candidate: &PresentAnimationCandidate) -> PlannedAnimationSource {
    match &candidate.frames {
        PresentAnimationFrames::Mul => PlannedAnimationSource::Mul {
            file_index: candidate.file_index,
            source_index: candidate.source_index,
        },
        PresentAnimationFrames::AnimationFrameUop { path, file_hash, .. } => {
            PlannedAnimationSource::AnimationFrameUop {
                path: Arc::clone(path),
                file_hash: *file_hash,
                direction: candidate.direction,
            }
        }
    }
}

fn apply_planned_upscale(
    planned_frames: &mut [PlannedMobileAnimFrame],
    frame_records: &mut [MobileAnimCcFrameRecord],
    options: &MobileAnimCcAtlasOptions,
    is_cancelled: &(dyn Fn() -> bool + Sync),
) -> eyre::Result<()> {
    if options.upscale_passes.is_empty() && options.upscale_profile.is_none() {
        return Ok(());
    }

    for frame in planned_frames {
        check_cancelled(is_cancelled)?;
        let scale = mobile_upscale_passes_for(
            options,
            u32::from(frame.body_id),
            u32::from(frame.source_frame_index),
        )
        .iter()
        .copied()
        .fold(1u32, |scale, pass| scale.saturating_mul(pass.scale_factor()));
        if scale == 1 {
            continue;
        }
        frame.width = scale_u16(frame.width, scale, "mobile animation frame width")?;
        frame.height = scale_u16(frame.height, scale, "mobile animation frame height")?;
        if let Some(record) = frame_records.get_mut(frame.global_frame_index as usize) {
            record.width = scale_u16(record.width, scale, "mobile animation frame record width")?;
            record.height = scale_u16(record.height, scale, "mobile animation frame record height")?;
            record.center_x = scale_i16(record.center_x, scale, "mobile animation frame center_x")?;
            record.center_y = scale_i16(record.center_y, scale, "mobile animation frame center_y")?;
        }
    }
    Ok(())
}

fn apply_planned_transparent_trim(
    planned_frames: &mut [PlannedMobileAnimFrame],
    frame_records: &mut [MobileAnimCcFrameRecord],
    anim_map: &AnimMap,
    options: &MobileAnimCcAtlasOptions,
    is_cancelled: &(dyn Fn() -> bool + Sync),
) -> eyre::Result<()> {
    let frame_bounds = planned_frame_opaque_bounds(planned_frames, anim_map, is_cancelled)?;
    for (frame, bounds) in planned_frames.iter_mut().zip(frame_bounds) {
        let Some(bounds) = bounds else {
            continue;
        };
        if bounds.left == 0
            && bounds.top == 0
            && bounds.right == usize::from(frame.width)
            && bounds.bottom == usize::from(frame.height)
        {
            continue;
        }

        let rows_below = usize::from(frame.height) - bounds.bottom;
        let record = frame_records
            .get_mut(frame.global_frame_index as usize)
            .context("trimmed mobile animation frame outside frame table")?;
        frame.source_left = bounds.left as u16;
        frame.source_top = bounds.top as u16;
        frame.width = (bounds.right - bounds.left) as u16;
        frame.height = (bounds.bottom - bounds.top) as u16;
        frame.source_width = frame.width;
        frame.source_height = frame.height;
        record.width = frame.width;
        record.height = frame.height;
        record.center_x = adjusted_frame_center(
            record.center_x,
            bounds.left as u32,
            "mobile animation frame center_x",
        )?;
        record.center_y = center_y_after_bottom_trim(record.center_y, rows_below)?;
    }

    Ok(())
}

fn has_effective_upscale(passes: &[UpscalePass]) -> bool {
    passes
        .iter()
        .any(|pass| pass.filter().is_none_or(|filter| !matches!(filter, UpscaleFilter::None)))
}

fn mobile_upscale_passes_for(
    options: &MobileAnimCcAtlasOptions,
    body_id: u32,
    frame_id: u32,
) -> Vec<UpscalePass> {
    options
        .upscale_profile
        .as_ref()
        .map(|profile| {
            profile.passes_for(
                UpscaleTarget::with_family(UpscaleImageType::CcMobileAnimationFrames, body_id, frame_id),
                &options.upscale_passes,
            )
        })
        .unwrap_or_else(|| options.upscale_passes.clone())
}

fn scale_u16(value: u16, scale: u32, label: &str) -> eyre::Result<u16> {
    let scaled = u32::from(value).saturating_mul(scale);
    if scaled > u16::MAX as u32 {
        eyre::bail!("{label} exceeds u16 after upscaling: {scaled}");
    }
    Ok(scaled as u16)
}

fn scale_i16(value: i16, scale: u32, label: &str) -> eyre::Result<i16> {
    let scaled = i32::from(value).saturating_mul(scale as i32);
    if scaled < i16::MIN as i32 || scaled > i16::MAX as i32 {
        eyre::bail!("{label} exceeds i16 after upscaling: {scaled}");
    }
    Ok(scaled as i16)
}

fn decode_candidate_animation_frame_metadata<'a>(
    candidate: &'a PresentAnimationCandidate,
    anim_map: &AnimMap,
) -> eyre::Result<Cow<'a, [AnimFrameInfo]>> {
    match &candidate.frames {
        PresentAnimationFrames::Mul => {
            anim_map
                .decode_animation_index_metadata(candidate.file_index, candidate.source_index)
                .map(Cow::Owned)
        }
        PresentAnimationFrames::AnimationFrameUop { frame_metadata, .. } => {
            Ok(Cow::Borrowed(frame_metadata))
        }
    }
}


/// The opaque bounds of every planned frame, in order. Frames sharing a source come in runs; each run decodes its
/// source once, and the runs are decoded in parallel.
fn planned_frame_opaque_bounds(
    planned_frames: &[PlannedMobileAnimFrame],
    anim_map: &AnimMap,
    is_cancelled: &(dyn Fn() -> bool + Sync),
) -> eyre::Result<Vec<Option<RgbaBounds>>> {
    let animationframe_packages = load_planned_animationframe_packages(planned_frames)?;
    let runs: Vec<&[PlannedMobileAnimFrame]> =
        planned_frames.chunk_by(|left, right| left.source == right.source).collect();
    let run_bounds = runs
        .par_iter()
        .map(|run| -> eyre::Result<Vec<Option<RgbaBounds>>> {
            check_cancelled(is_cancelled)?;
            let Some(first) = run.first() else {
                return Ok(Vec::new());
            };
            let decoded_frames = decode_planned_animation_source_shared(&first.source, anim_map, &animationframe_packages)?;
            run.iter()
                .map(|frame| {
                    let Some(decoded_frame) = decoded_frames.get(frame.source_frame_index as usize) else {
                        eyre::bail!(
                            "planned mobile animation frame {} missing source frame {} while trimming",
                            frame.global_frame_index,
                            frame.source_frame_index
                        );
                    };
                    if decoded_frame.width != frame.width || decoded_frame.height != frame.height {
                        eyre::bail!(
                            "planned mobile animation frame {} changed dimensions while trimming: planned {}x{}, decoded {}x{}",
                            frame.global_frame_index,
                            frame.width,
                            frame.height,
                            decoded_frame.width,
                            decoded_frame.height
                        );
                    }
                    transparent_bounds(decoded_frame.width, decoded_frame.height, &decoded_frame.data)
                })
                .collect()
        })
        .collect::<eyre::Result<Vec<_>>>()?;
    Ok(run_bounds.into_iter().flatten().collect())
}

/// `decode_planned_animation_source` over packages shared between threads, read without keeping their payloads.
fn decode_planned_animation_source_shared(
    source: &PlannedAnimationSource,
    anim_map: &AnimMap,
    animationframe_packages: &HashMap<Arc<PathBuf>, UopPackage>,
) -> eyre::Result<Vec<AnimFrame>> {
    match source {
        PlannedAnimationSource::Mul { file_index, source_index } => {
            anim_map.decode_animation_index(*file_index, *source_index)
        }
        PlannedAnimationSource::AnimationFrameUop { path, file_hash, direction } => {
            let package = animationframe_packages
                .get(path)
                .with_context(|| format!("Classic AnimationFrame package {} not loaded", path.display()))?;
            let data = package.unpack_file_by_hash(*file_hash)?.ok_or_else(|| {
                eyre::eyre!("Classic AnimationFrame payload {file_hash:016x} not found in {}", path.display())
            })?;
            AnimationFrameCc::decode_direction(&data, *direction)
        }
    }
}

/// A decoded source: its frames as the atlas takes them, and the grey masks of the client's own.
#[derive(Clone)]
struct DecodedPageSource {
    frames: Arc<Vec<AnimFrame>>,
    grey_masks: Arc<Vec<FrameGreyMask>>,
}

/// The decoded sources of one atlas page's frames.
type PlannedPageSources = HashMap<PlannedAnimationSource, DecodedPageSource>;

/// The Classic AnimationFrame packages the planned frames read, opened lazily.
fn load_planned_animationframe_packages(
    planned_frames: &[PlannedMobileAnimFrame],
) -> eyre::Result<HashMap<Arc<PathBuf>, UopPackage>> {
    let mut packages = HashMap::<Arc<PathBuf>, UopPackage>::new();
    for frame in planned_frames {
        if let PlannedAnimationSource::AnimationFrameUop { path, .. } = &frame.source {
            if let Entry::Vacant(entry) = packages.entry(Arc::clone(path)) {
                let package = UopPackage::load_with_mode(path.as_ref(), LoadMode::Lazy)
                    .wrap_err_with(|| format!("load {}", path.display()))?;
                entry.insert(package);
            }
        }
    }
    Ok(packages)
}

/// The decoded source of every frame of a page: the sources the previous page also used are reused, the others
/// are decoded in parallel.
fn decode_planned_page_sources(
    frames: &[PlannedMobileAnimFrame],
    anim_map: &AnimMap,
    animationframe_packages: &HashMap<Arc<PathBuf>, UopPackage>,
    previous_page_sources: &PlannedPageSources,
) -> eyre::Result<PlannedPageSources> {
    let mut page_sources = PlannedPageSources::new();
    let mut missing_seen = HashSet::new();
    // With the cleanup filter of their frames: one source holds one body's frames.
    let mut missing = Vec::new();
    for frame in frames {
        if page_sources.contains_key(&frame.source) {
            continue;
        }
        match previous_page_sources.get(&frame.source) {
            Some(decoded) => {
                page_sources.insert(frame.source.clone(), decoded.clone());
            }
            None => {
                if missing_seen.insert(&frame.source) {
                    missing.push((&frame.source, frame.filter));
                }
            }
        }
    }
    let decoded = missing
        .par_iter()
        .map(|&(source, filter)| {
            decode_filtered_source(source, filter, anim_map, animationframe_packages)
        })
        .collect::<eyre::Result<Vec<_>>>()?;
    for ((source, _), decoded) in missing.into_iter().zip(decoded) {
        page_sources.insert(source.clone(), decoded);
    }
    Ok(page_sources)
}

/// Decodes a planned source, takes its frames' grey masks and applies their cleanup filter: the stage before any
/// upscale and the atlas blit.
fn decode_filtered_source(
    source: &PlannedAnimationSource,
    filter: FrameFilter,
    anim_map: &AnimMap,
    animationframe_packages: &HashMap<Arc<PathBuf>, UopPackage>,
) -> eyre::Result<DecodedPageSource> {
    let mut frames = decode_planned_animation_source_shared(source, anim_map, animationframe_packages)?;
    let grey_masks = frames.iter().map(|frame| frame_grey_mask([frame.width, frame.height], &frame.data)).collect();
    for frame in &mut frames {
        // Classic frames carry no hue mask: every texel is of one class.
        apply_frame_filter(filter, usize::from(frame.width), usize::from(frame.height), &mut frame.data, &[])?;
    }
    Ok(DecodedPageSource { frames: Arc::new(frames), grey_masks: Arc::new(grey_masks) })
}

/// Which opaque texels of a decoded frame are grey.
fn frame_grey_mask(size: [u16; 2], rgba: &[u8]) -> FrameGreyMask {
    let texels = rgba.as_chunks::<4>().0;
    let opaque = texels.iter().filter(|&&texel| is_opaque_texel(texel)).count();
    let grey = texels.iter().filter(|&&texel| is_grey_texel(texel)).count();
    let width = usize::from(size[0]);
    let (mode, words) = match grey {
        0 => (FRAME_HUE_NONE, Vec::new()),
        _ if grey == opaque => (FRAME_HUE_ALL, Vec::new()),
        _ => (FRAME_HUE_MASKED, pack_grey_mask(size, size, |x, y| is_grey_texel(texels[y * width + x]))),
    };
    FrameGreyMask { mode, width: size[0], words }
}

/// The grey mask of `frame` as its page stores it: that of the client's frame, cropped and upscaled as the frame is.
/// The crop leaves out no opaque texel, so the mode holds.
fn stored_frame_grey_mask(frame: &PlannedMobileAnimFrame, page_sources: &PlannedPageSources)
    -> eyre::Result<FrameGreyMask> {
    let source = page_sources
        .get(&frame.source)
        .and_then(|source| source.grey_masks.get(usize::from(frame.source_frame_index)))
        .context("planned mobile animation source was not decoded for its page")?;
    let words = if source.mode == FRAME_HUE_MASKED {
        pack_grey_mask([frame.source_width, frame.source_height], [frame.width, frame.height], |x, y| {
            source.is_grey(frame.source_left + x as u16, frame.source_top + y as u16)
        })
    } else {
        Vec::new()
    };
    Ok(FrameGreyMask { mode: source.mode, width: frame.width, words })
}

fn page_source_frames(
    page_sources: &PlannedPageSources,
    source: &PlannedAnimationSource,
) -> eyre::Result<Arc<Vec<AnimFrame>>> {
    page_sources
        .get(source)
        .map(|source| Arc::clone(&source.frames))
        .context("planned mobile animation source was not decoded for its page")
}



fn candidate_source_label(candidate: &PresentAnimationCandidate) -> String {
    match &candidate.frames {
        PresentAnimationFrames::Mul => classic_anim_mul_name(candidate.file_index).to_string(),
        PresentAnimationFrames::AnimationFrameUop { .. } => format!(
            "AnimationFrame{}.uop anim_id {}",
            candidate.file_index + 1,
            candidate.source_index
        ),
    }
}

fn candidate_source_summary_label(candidate: &PresentAnimationCandidate) -> String {
    match &candidate.frames {
        PresentAnimationFrames::Mul => classic_anim_mul_name(candidate.file_index).to_string(),
        PresentAnimationFrames::AnimationFrameUop { .. } => {
            format!("AnimationFrame{}.uop", candidate.file_index + 1)
        }
    }
}

fn format_candidate_source_summary(candidates: &[PresentAnimationCandidate]) -> String {
    let mut counts = BTreeMap::<String, usize>::new();
    for candidate in candidates {
        *counts
            .entry(candidate_source_summary_label(candidate))
            .or_insert(0) += 1;
    }
    if counts.is_empty() {
        return "none".to_string();
    }
    counts
        .into_iter()
        .map(|(source, count)| format!("{source}={count}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn classic_anim_mul_name(file_index: u8) -> &'static str {
    match file_index {
        0 => "anim.mul",
        1 => "anim2.mul",
        2 => "anim3.mul",
        3 => "anim4.mul",
        4 => "anim5.mul",
        5 => "anim6.mul",
        _ => "anim*.mul",
    }
}

fn collect_present_animation_candidates(anim_map: &AnimMap) -> Vec<PresentAnimationCandidate> {
    let mut candidates = Vec::new();
    for file_index in 0..MAX_ANIM_FILES {
        let Some(source_index_count) = anim_map.source_index_count(file_index) else {
            continue;
        };
        for source_index in 0..source_index_count {
            let source_index = source_index as u32;
            if !anim_map.has_anim(file_index, source_index) {
                continue;
            }
            let (body_id, action_id, direction, flags) =
                animation_identity_from_source_index(file_index, source_index);
            candidates.push(PresentAnimationCandidate {
                body_id,
                action_id,
                direction,
                file_index,
                source_index,
                flags,
                frames: PresentAnimationFrames::Mul,
            });
        }
    }
    candidates
}

fn discover_classic_animationframe_paths(client_dir: &Path) -> Vec<PathBuf> {
    CLASSIC_ANIMATIONFRAME_FILES
        .iter()
        .map(|name| client_dir.join(name))
        .filter(|path| path.is_file())
        .collect()
}

fn decode_classic_animationframe_packages(
    paths: &[PathBuf],
    is_cancelled: &(dyn Fn() -> bool + Sync),
) -> eyre::Result<Vec<PresentAnimationCandidate>> {
    let mut candidates = Vec::new();
    for path in paths {
        check_cancelled(is_cancelled)?;
        let package = UopPackage::load_with_mode(path, LoadMode::Lazy)
            .wrap_err_with(|| format!("load {}", path.display()))?;
        let file_index = classic_animationframe_uop_index(path)? - 1;
        let mut decoded = decode_classic_animationframe_package(&package, file_index, path, is_cancelled)?;
        candidates.append(&mut decoded);
    }
    Ok(candidates)
}

fn decode_classic_animationframe_package(
    package: &UopPackage,
    file_index: u8,
    path: &Path,
    is_cancelled: &(dyn Fn() -> bool + Sync),
) -> eyre::Result<Vec<PresentAnimationCandidate>> {
    let file_hashes = package
        .iter_files()
        .filter(|file| file.has_size())
        .map(|file| file.filename_hash())
        .collect::<Vec<_>>();
    let file_name = path.file_name().and_then(|name| name.to_str()).unwrap_or("AnimationFrame*.uop");
    let source_path = Arc::new(path.to_path_buf());
    let pb = ProgressBar::new(file_hashes.len() as u64);
    pb.set_style(ProgressStyle::default_bar()
        .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} {msg} ({eta})")
        .unwrap()
        .progress_chars("#>-"));
    pb.set_message(format!("extracting {file_name}"));

    let cancelled = AtomicBool::new(false);
    let parsed = file_hashes
        .par_iter()
        .map_init(
            || package.open_payload_reader(),
            |reader, &file_hash| {
                if is_cancelled() {
                    cancelled.store(true, Ordering::Relaxed);
                    return None;
                }
                pb.inc(1);
                let Ok(reader) = reader.as_mut() else {
                    return None;
                };
                let Ok(Some(data)) = package.unpack_file_by_hash_from_reader(file_hash, reader) else {
                    return None;
                };
                let Ok(animation) = AnimationFrameCc::parse_metadata(&data) else {
                    return None;
                };
                if animation.frames.is_empty() || animation.frames.len() > u16::MAX as usize {
                    return None;
                }
                // The entry holds one action of one body, every stored direction (`uop.rs`).
                let body_id = u16::try_from(animation.anim_id).ok()?;
                let action_id = animation.action?;
                let candidates = (0..STORED_DIRECTION_COUNT as u8)
                    .filter_map(|direction| {
                        let frame_metadata = AnimationFrameCc::direction_metadata(&data, direction).ok()?;
                        (!frame_metadata.is_empty()).then(|| PresentAnimationCandidate {
                            body_id,
                            action_id,
                            direction,
                            file_index,
                            source_index: animation.anim_id,
                            flags: MOBILE_ANIM_CC_FLAG_UOP_SOURCE,
                            frames: PresentAnimationFrames::AnimationFrameUop {
                                path: Arc::clone(&source_path),
                                file_hash,
                                frame_metadata,
                            },
                        })
                    })
                    .collect::<Vec<_>>();
                Some(candidates)
            },
        )
        .collect::<Vec<_>>();
    check_cancelled(&|| cancelled.load(Ordering::Relaxed) || is_cancelled())?;
    let candidates = parsed.into_iter().flatten().flatten().collect::<Vec<_>>();
    pb.finish_with_message(format!("{file_name} extracted"));
    Ok(candidates)
}

fn classic_animationframe_uop_index(path: &Path) -> eyre::Result<u8> {
    let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
        eyre::bail!("invalid Classic AnimationFrame UOP path: {}", path.display());
    };
    let lower = file_name.to_ascii_lowercase();
    let Some(rest) = lower
        .strip_prefix("animationframe")
        .and_then(|value| value.strip_suffix(".uop"))
    else {
        eyre::bail!("invalid Classic AnimationFrame UOP name: {file_name}");
    };
    let index = rest
        .parse::<u8>()
        .wrap_err_with(|| format!("invalid Classic AnimationFrame UOP index in {file_name}"))?;
    if !(1..=MAX_ANIM_FILES).contains(&index) {
        eyre::bail!("unsupported Classic AnimationFrame UOP index in {file_name}");
    }
    Ok(index)
}

fn empty_frame_record(
    animation_index: u32,
    frame_index: u16,
    frame: &AnimFrameInfo,
) -> MobileAnimCcFrameRecord {
    MobileAnimCcFrameRecord {
        animation_index,
        frame_index,
        page_index: MISSING_PAGE_INDEX,
        page_frame_index: MISSING_PAGE_FRAME_INDEX,
        x: 0,
        y: 0,
        width: frame.width,
        height: frame.height,
        center_x: frame.center_x,
        center_y: frame.center_y,
    }
}

pub fn animation_source_index(file_index: u8, body_id: u16, action_id: u16, direction: u8) -> u32 {
    let body = body_id as u32;
    let mut index = match file_index {
        0 => {
            if body < 200 {
                body * 110
            } else if body < 400 {
                22000 + ((body - 200) * 65)
            } else {
                35000 + ((body - 400) * 175)
            }
        }
        1 => {
            if body < 200 {
                body * 110
            } else {
                22000 + ((body - 200) * 65)
            }
        }
        2 => {
            if body < 300 {
                body * 65
            } else if body < 400 {
                33000 + ((body - 300) * 110)
            } else {
                35000 + ((body - 400) * 175)
            }
        }
        _ => {
            if body < 200 && !(file_index == 4 && body == 34) {
                body * 110
            } else if body < 400 {
                22000 + (body.saturating_sub(200) * 65)
            } else {
                35000 + ((body - 400) * 175)
            }
        }
    };

    index += action_id as u32 * 5;
    index += direction.min(4) as u32;
    index
}

fn animation_layout_from_source_index(
    file_index: u8,
    source_index: u32,
) -> Option<(u16, u16, u8)> {
    if file_index == 4 {
        if let Some(layout) = animation_layout_from_group(source_index, 34, 35, 22000, 22) {
            return Some(layout);
        }
    }

    match file_index {
        0 => animation_layout_from_groups(source_index, &[
            (0, 200, 0, 22),
            (200, 400, 22000, 13),
            (400, u16::MAX, 35000, 35),
        ]),
        1 => animation_layout_from_groups(source_index, &[
            (0, 200, 0, 22),
            (200, u16::MAX, 22000, 13),
        ]),
        // anim3.mul: the creatures' indices run into the people's, which start at 35000. The client's file holds
        // creatures up to body 319, then people from 432, so an index past body 319's is a person's.
        2 => animation_layout_from_groups(source_index, &[
            (0, 300, 0, 13),
            (300, 320, 33000, 22),
            (400, u16::MAX, 35000, 35),
        ]),
        _ => animation_layout_from_groups(source_index, &[
            (0, 200, 0, 22),
            (200, 400, 22000, 13),
            (400, u16::MAX, 35000, 35),
        ]),
    }
}

fn animation_identity_from_source_index(
    file_index: u8,
    source_index: u32,
) -> (u16, u16, u8, u16) {
    if let Some((body_id, action_id, direction)) =
        animation_layout_from_source_index(file_index, source_index)
    {
        return (body_id, action_id, direction, 0);
    }

    (
        (source_index & 0xFFFF) as u16,
        (source_index >> 16) as u16,
        file_index,
        MOBILE_ANIM_CC_FLAG_UNMAPPED_SOURCE_INDEX,
    )
}

fn animation_layout_from_groups(
    source_index: u32,
    groups: &[(u16, u16, u32, u16)],
) -> Option<(u16, u16, u8)> {
    for &(body_start, body_end, source_start, action_count) in groups {
        if let Some(layout) = animation_layout_from_group(
            source_index,
            body_start,
            body_end,
            source_start,
            action_count,
        ) {
            return Some(layout);
        }
    }
    None
}

fn animation_layout_from_group(
    source_index: u32,
    body_start: u16,
    body_end: u16,
    source_start: u32,
    action_count: u16,
) -> Option<(u16, u16, u8)> {
    if source_index < source_start || body_end <= body_start {
        return None;
    }
    let stride = action_count as u32 * 5;
    let body_count = body_end as u32 - body_start as u32;
    let rel = source_index - source_start;
    if rel >= body_count * stride {
        return None;
    }
    let body = body_start as u32 + rel / stride;
    let within_body = rel % stride;
    let action = within_body / 5;
    let direction = within_body % 5;
    Some((body as u16, action as u16, direction as u8))
}

fn body_count_for_source(file_index: u8, source_index_count: usize) -> u16 {
    let count = source_index_count as u32;
    let body_count = match file_index {
        0 => {
            if count <= 35000 {
                400
            } else {
                400 + ((count - 35000) / 175)
            }
        }
        1 => {
            if count <= 22000 {
                200
            } else {
                200 + ((count - 22000) / 65)
            }
        }
        _ => {
            if count <= 35000 {
                400
            } else {
                400 + ((count - 35000) / 175)
            }
        }
    };
    body_count.min(u16::MAX as u32) as u16
}

fn action_count_for_body(file_index: u8, body_id: u16) -> u16 {
    match file_index {
        0 => {
            if body_id < 200 {
                22
            } else if body_id < 400 {
                13
            } else {
                35
            }
        }
        1 => {
            if body_id < 200 {
                22
            } else {
                13
            }
        }
        2 => {
            if body_id < 300 {
                13
            } else if body_id < 400 {
                22
            } else {
                35
            }
        }
        _ => {
            if body_id < 200 {
                22
            } else if body_id < 400 {
                13
            } else {
                35
            }
        }
    }
}

pub fn pack_frames_into_pages(
    frames: Vec<DecodedMobileAnimFrame>,
    frame_records: &mut [MobileAnimCcFrameRecord],
    options: &MobileAnimCcAtlasOptions,
) -> eyre::Result<Vec<BuiltMobileAnimPage>> {
    let mut remaining = prepare_decoded_frames(frames, frame_records, options)?;
    let total_frames = remaining.len() as u64;
    remaining.sort_by_key(|frame| frame.global_frame_index);
    let mut pages = Vec::new();
    let mut page_index = 0u32;
    let mut page_pixels = Vec::new();
    let pb = ProgressBar::new(total_frames);
    pb.set_style(ProgressStyle::default_bar()
        .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} {msg} ({eta})")
        .unwrap()
        .progress_chars("#>-"));
    pb.set_message("creating mobile animation atlas pages");
    pb.enable_steady_tick(Duration::from_millis(100));

    while !remaining.is_empty() {
        pb.set_message(format!("creating mobile animation atlas page {page_index}"));
        let (page_size, prefix_len) = select_page_bucket(&remaining, options)?;
        if prefix_len == 0 {
            eyre::bail!(
                "could not fit any mobile animation frame into atlas page {}x{}",
                options.atlas_width,
                options.atlas_height
            );
        }
        let tail = remaining.split_off(prefix_len);
        let page_frames = std::mem::replace(&mut remaining, tail);
        let (page, unplaced, _) =
            build_page(page_index, page_size, page_frames, frame_records, options, &mut page_pixels)?;
        if page.record.frame_count == 0 {
            eyre::bail!(
                "could not fit any mobile animation frame into atlas page {}x{}",
                options.atlas_width,
                options.atlas_height
            );
        }
        if !unplaced.is_empty() {
            eyre::bail!(
                "validated mobile animation atlas page {} left {} frames unplaced",
                page_index,
                unplaced.len()
            );
        }

        pb.inc(page.record.frame_count as u64);
        pages.push(page);
        page_index += 1;
    }
    pb.finish_with_message(format!("Mobile animation atlas pages created ({page_index} pages)"));

    Ok(pages)
}

fn pack_frames_into_package(
    package: &mut UddpBuilder,
    frames: Vec<DecodedMobileAnimFrame>,
    frame_records: &mut [MobileAnimCcFrameRecord],
    options: &MobileAnimCcAtlasOptions,
) -> eyre::Result<PackedMobileAnimPages> {
    let mut remaining = prepare_decoded_frames(frames, frame_records, options)?;
    let total_frames = remaining.len() as u64;
    remaining.sort_by_key(|frame| frame.global_frame_index);
    let mut records = Vec::new();
    let mut stats = MobileAnimPageStats::default();
    let mut page_index = 0u32;
    let mut pending_pages = Vec::new();
    let mut page_pixels = Vec::new();
    let chunk_size = rayon::current_num_threads().max(1);
    let payload_progress = |_progress: AssetTaskProgress| {};
    let payload_stage = if options.pixel_format == PagePixelFormat::Bc7 {
        AssetTaskProgressStage::EncodingBc7
    } else {
        AssetTaskProgressStage::RegisteringPages
    };
    let payload_completed = AtomicU64::new(0);
    let rdo_payload_completed = AtomicU64::new(0);
    let mut atlas_build_time = Duration::ZERO;
    let mut encode_timings = MobileAnimEncodeTimings::default();

    let pb = ProgressBar::new(total_frames);
    pb.set_style(ProgressStyle::default_bar()
        .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} {msg} ({eta})")
        .unwrap()
        .progress_chars("#>-"));
    pb.set_message("creating mobile animation atlas pages");
    pb.enable_steady_tick(Duration::from_millis(100));

    while !remaining.is_empty() {
        pb.set_message(format!("creating mobile animation atlas page {page_index}"));
        let (page_size, prefix_len) = select_page_bucket(&remaining, options)?;
        if prefix_len == 0 {
            eyre::bail!(
                "could not fit any mobile animation frame into atlas page {}x{}",
                options.atlas_width,
                options.atlas_height
            );
        }
        let tail = remaining.split_off(prefix_len);
        let page_frames = std::mem::replace(&mut remaining, tail);
        let page_timer = Instant::now();
        let (page, unplaced, filled_pixel_count) =
            build_page(page_index, page_size, page_frames, frame_records, options, &mut page_pixels)?;
        atlas_build_time += page_timer.elapsed();
        if page.record.frame_count == 0 {
            eyre::bail!(
                "could not fit any mobile animation frame into atlas page {}x{}",
                options.atlas_width,
                options.atlas_height
            );
        }
        if !unplaced.is_empty() {
            eyre::bail!(
                "validated mobile animation atlas page {} left {} frames unplaced",
                page_index,
                unplaced.len()
            );
        }

        pb.inc(page.record.frame_count as u64);
        stats.add_page_bounds(page.record.used_width, page.record.used_height, filled_pixel_count);
        records.push(page.record);
        pending_pages.push(page);
        if pending_pages.len() >= chunk_size {
            let timings = encode_and_add_mobile_anim_page_chunk(
                package,
                &mut pending_pages,
                options,
                &payload_progress,
                payload_stage,
                &payload_completed,
                &rdo_payload_completed,
                total_frames,
                &|| false,
            )?;
            encode_timings.add_assign(timings);
        }
        page_index += 1;
    }

    if !pending_pages.is_empty() {
        let timings = encode_and_add_mobile_anim_page_chunk(
            package,
            &mut pending_pages,
            options,
            &payload_progress,
            payload_stage,
            &payload_completed,
            &rdo_payload_completed,
            total_frames,
            &|| false,
        )?;
        encode_timings.add_assign(timings);
    }

    pb.finish_with_message(format!("Mobile animation atlas pages created ({page_index} pages)"));
    info!(
        "CC mobile animation decoded atlas timing: pages {}, atlas build/blit {:.3}s, BC7 thread time: input {:.3}s, encode {:.3}s, RDO {:.3}s, flatten {:.3}s, page registration {:.3}s",
        page_index,
        atlas_build_time.as_secs_f64(),
        encode_timings.bc7.input.as_secs_f64(),
        encode_timings.bc7.encode.as_secs_f64(),
        encode_timings.bc7.rdo.as_secs_f64(),
        encode_timings.bc7.flatten.as_secs_f64(),
        encode_timings.register_pages.as_secs_f64()
    );

    Ok(PackedMobileAnimPages { records, stats, timings: AtlasStageTimings::default() })
}

fn pack_planned_frames_into_package(
    package: &mut UddpBuilder,
    frames: Vec<PlannedMobileAnimFrame>,
    frame_records: &mut [MobileAnimCcFrameRecord],
    anim_map: &AnimMap,
    options: &MobileAnimCcAtlasOptions,
    clip_neighbours: Option<&ClipNeighbours>,
    payload_progress: &(dyn Fn(AssetTaskProgress) + Sync),
    is_cancelled: &(dyn Fn() -> bool + Sync),
) -> eyre::Result<PackedMobileAnimPages> {
    let mut remaining = frames;
    let total_frames = remaining.len() as u64;
    remaining.sort_by_key(|frame| frame.global_frame_index);
    let mut records = Vec::new();
    let mut stats = MobileAnimPageStats::default();
    let mut page_index = 0u32;
    let mut pending_pages = Vec::new();
    let chunk_size = rayon::current_num_threads().max(1);
    let animationframe_packages = load_planned_animationframe_packages(&remaining)?;
    let mut previous_page_sources = PlannedPageSources::new();

    let pb = ProgressBar::new(total_frames);
    pb.set_style(ProgressStyle::default_bar()
        .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} {msg} ({eta})")
        .unwrap()
        .progress_chars("#>-"));
    pb.set_message("creating mobile animation atlas pages");
    pb.enable_steady_tick(Duration::from_millis(100));
    payload_progress(AssetTaskProgress {
        stage: AssetTaskProgressStage::PackingAtlas,
        completed: 0,
        total: total_frames,
    });
    let mut packed_frames = 0u64;
    let payload_stage = if options.pixel_format == PagePixelFormat::Bc7 {
        AssetTaskProgressStage::EncodingBc7
    } else {
        AssetTaskProgressStage::RegisteringPages
    };
    let payload_completed = AtomicU64::new(0);
    let rdo_payload_completed = AtomicU64::new(0);
    let mut atlas_build_time = Duration::ZERO;
    let mut encode_timings = MobileAnimEncodeTimings::default();
    let mut timings = AtlasStageTimings::default();

    while !remaining.is_empty() {
        check_cancelled(is_cancelled)?;
        pb.set_message(format!("creating mobile animation atlas page {page_index}"));
        let bucket_timer = Instant::now();
        let (page_size, prefix_len) = select_planned_page_bucket(&remaining, options)?;
        timings.bucket_selection += bucket_timer.elapsed();
        if prefix_len == 0 {
            eyre::bail!(
                "could not fit any mobile animation frame into atlas page {}x{}",
                options.atlas_width,
                options.atlas_height
            );
        }
        let tail = remaining.split_off(prefix_len);
        let page_frames = std::mem::replace(&mut remaining, tail);
        let page_frame_indices: Vec<u32> = match clip_neighbours {
            Some(_) => page_frames.iter().map(|frame| frame.global_frame_index).collect(),
            None => Vec::new(),
        };
        let page_timer = Instant::now();
        let (mut page, unplaced, filled_pixel_count) = build_planned_page(
            page_index,
            page_size,
            page_frames,
            frame_records,
            anim_map,
            options,
            &animationframe_packages,
            &mut previous_page_sources,
            &mut timings.frame_decode,
        )?;
        if let Some(neighbours) = clip_neighbours {
            page.clips = Some(page_clips(page_index, &page_frame_indices, frame_records, neighbours, options));
        }
        atlas_build_time += page_timer.elapsed();
        if page.record.frame_count == 0 {
            eyre::bail!(
                "could not fit any mobile animation frame into atlas page {}x{}",
                options.atlas_width,
                options.atlas_height
            );
        }
        if !unplaced.is_empty() {
            eyre::bail!(
                "validated mobile animation atlas page {} left {} frames unplaced",
                page_index,
                unplaced.len()
            );
        }

        pb.inc(page.record.frame_count as u64);
        packed_frames = packed_frames
            .saturating_add(page.record.frame_count as u64)
            .min(total_frames);
        payload_progress(AssetTaskProgress {
            stage: AssetTaskProgressStage::PackingAtlas,
            completed: packed_frames,
            total: total_frames,
        });
        stats.add_page_bounds(page.record.used_width, page.record.used_height, filled_pixel_count);
        records.push(page.record);
        pending_pages.push(page);
        if pending_pages.len() >= chunk_size {
            let encode_timer = Instant::now();
            let chunk_timings = encode_and_add_mobile_anim_page_chunk(
                package,
                &mut pending_pages,
                options,
                payload_progress,
                payload_stage,
                &payload_completed,
                &rdo_payload_completed,
                total_frames,
                is_cancelled,
            )?;
            timings.page_encode += encode_timer.elapsed();
            encode_timings.add_assign(chunk_timings);
        }
        page_index += 1;
    }

    if !pending_pages.is_empty() {
        let encode_timer = Instant::now();
        let chunk_timings = encode_and_add_mobile_anim_page_chunk(
            package,
            &mut pending_pages,
            options,
            payload_progress,
            payload_stage,
            &payload_completed,
            &rdo_payload_completed,
            total_frames,
            is_cancelled,
        )?;
        timings.page_encode += encode_timer.elapsed();
        encode_timings.add_assign(chunk_timings);
    }
    timings.page_build = atlas_build_time.saturating_sub(timings.frame_decode);
    timings.encode = encode_timings;

    pb.finish_with_message(format!("Mobile animation atlas pages created ({page_index} pages)"));
    info!(
        "CC mobile animation planned atlas timing: pages {}, atlas build/blit {:.3}s, BC7 thread time: input {:.3}s, encode {:.3}s, RDO {:.3}s, flatten {:.3}s, page registration {:.3}s",
        page_index,
        atlas_build_time.as_secs_f64(),
        encode_timings.bc7.input.as_secs_f64(),
        encode_timings.bc7.encode.as_secs_f64(),
        encode_timings.bc7.rdo.as_secs_f64(),
        encode_timings.bc7.flatten.as_secs_f64(),
        encode_timings.register_pages.as_secs_f64()
    );

    Ok(PackedMobileAnimPages { records, stats, timings })
}

fn select_page_bucket(
    frames: &[DecodedMobileAnimFrame],
    options: &MobileAnimCcAtlasOptions,
) -> eyre::Result<(AtlasPageSize, usize)> {
    let mut best = None::<(AtlasPageSize, usize, u64)>;
    let candidates = atlas_page_buckets(options)
        .into_par_iter()
        .map(|page_size| -> eyre::Result<Option<(AtlasPageSize, usize, u64)>> {
            let mut page_candidates =
                LazyPrefix::new(frames, |frame| pack_candidate(frame, page_size, options));
            let prefix_len =
                longest_fitting_prefix(&mut page_candidates, |prefix| candidate_prefix_fits(prefix, page_size));
            if prefix_len == 0 {
                return Ok(None);
            }
            let alloc_area = candidate_prefix_alloc_area(page_candidates.load(prefix_len));
            Ok(Some((page_size, prefix_len, alloc_area)))
        })
        .collect::<Vec<_>>();

    for candidate in candidates {
        let Some((page_size, prefix_len, alloc_area)) = candidate? else {
            continue;
        };
        let replace = best
            .map(|(best_size, best_len, best_area)| {
                alloc_area * best_size.area() > best_area * page_size.area()
                    || (alloc_area * best_size.area() == best_area * page_size.area()
                        && (prefix_len > best_len
                            || (prefix_len == best_len && page_size.area() < best_size.area())))
            })
            .unwrap_or(true);
        if replace {
            best = Some((page_size, prefix_len, alloc_area));
        }
    }
    best.map(|(page_size, prefix_len, _)| (page_size, prefix_len))
        .ok_or_else(|| eyre::eyre!(
            "could not fit any mobile animation frame into atlas page {}x{}",
            options.atlas_width,
            options.atlas_height
        ))
}

fn select_planned_page_bucket(
    frames: &[PlannedMobileAnimFrame],
    options: &MobileAnimCcAtlasOptions,
) -> eyre::Result<(AtlasPageSize, usize)> {
    let mut best = None::<(AtlasPageSize, usize, u64)>;
    let candidates = atlas_page_buckets(options)
        .into_par_iter()
        .map(|page_size| -> eyre::Result<Option<(AtlasPageSize, usize, u64)>> {
            let mut page_candidates =
                LazyPrefix::new(frames, |frame| planned_pack_candidate(frame, page_size, options));
            let prefix_len =
                longest_fitting_prefix(&mut page_candidates, |prefix| candidate_prefix_fits(prefix, page_size));
            if prefix_len == 0 {
                return Ok(None);
            }
            let alloc_area = candidate_prefix_alloc_area(page_candidates.load(prefix_len));
            Ok(Some((page_size, prefix_len, alloc_area)))
        })
        .collect::<Vec<_>>();

    for candidate in candidates {
        let Some((page_size, prefix_len, alloc_area)) = candidate? else {
            continue;
        };
        let replace = best
            .map(|(best_size, best_len, best_area)| {
                alloc_area * best_size.area() > best_area * page_size.area()
                    || (alloc_area * best_size.area() == best_area * page_size.area()
                        && (prefix_len > best_len
                            || (prefix_len == best_len && page_size.area() < best_size.area())))
            })
            .unwrap_or(true);
        if replace {
            best = Some((page_size, prefix_len, alloc_area));
        }
    }
    best.map(|(page_size, prefix_len, _)| (page_size, prefix_len))
        .ok_or_else(|| eyre::eyre!(
            "could not fit any mobile animation frame into atlas page {}x{}",
            options.atlas_width,
            options.atlas_height
        ))
}

fn atlas_page_buckets(options: &MobileAnimCcAtlasOptions) -> Vec<AtlasPageSize> {
    let mut buckets = Vec::new();
    for (width, height) in [
        (512, 512),
        (1024, 512),
        (512, 1024),
        (1024, 1024),
        (2048, 1024),
        (1024, 2048),
        (2048, 2048),
    ] {
        if width <= options.atlas_width && height <= options.atlas_height {
            buckets.push(AtlasPageSize { width, height });
        }
    }
    let max_size = AtlasPageSize {
        width: options.atlas_width,
        height: options.atlas_height,
    };
    if !buckets.contains(&max_size) {
        buckets.push(max_size);
    }
    buckets.sort_by_key(|size| size.area());
    buckets
}


fn candidate_prefix_fits<Key: Ord + Copy>(candidates: &[PagePackCandidate<Key>], page_size: AtlasPageSize) -> bool {
    page_pack_candidates_fit(&mut candidates.to_vec(), page_size)
}

fn candidate_prefix_alloc_area<Key>(candidates: &[PagePackCandidate<Key>]) -> u64 {
    candidates
        .iter()
        .map(|candidate| candidate.alloc_area as u64)
        .sum()
}

/// The pack candidate of `frame` in a page of `page_size`, or none when it does not fit one.
fn pack_candidate(
    frame: &DecodedMobileAnimFrame,
    page_size: AtlasPageSize,
    options: &MobileAnimCcAtlasOptions,
) -> Option<PagePackCandidate<u32>> {
    let (width_axis, height_axis) = packing_axes(frame, page_size, options).ok()?;
    Some(PagePackCandidate {
        sort_key: frame.global_frame_index,
        width_axis,
        height_axis,
        alloc_area: width_axis.alloc_extent * height_axis.alloc_extent,
    })
}

/// The pack candidate of `frame` in a page of `page_size`, or none when it does not fit one.
fn planned_pack_candidate(
    frame: &PlannedMobileAnimFrame,
    page_size: AtlasPageSize,
    options: &MobileAnimCcAtlasOptions,
) -> Option<PagePackCandidate<u32>> {
    let (width_axis, height_axis) = planned_packing_axes(frame, page_size, options).ok()?;
    Some(PagePackCandidate {
        sort_key: frame.global_frame_index,
        width_axis,
        height_axis,
        alloc_area: width_axis.alloc_extent * height_axis.alloc_extent,
    })
}


fn page_pack_candidates_fit<Key: Ord + Copy>(
    candidates: &mut [PagePackCandidate<Key>],
    page_size: AtlasPageSize,
) -> bool {
    candidates.sort_by_key(|candidate| (Reverse(candidate.alloc_area), candidate.sort_key));
    let mut allocator = AtlasAllocator::new(size2(
        page_size.width as i32,
        page_size.height as i32,
    ));
    for candidate in candidates {
        if allocator
            .allocate(size2(
                candidate.width_axis.alloc_extent as i32,
                candidate.height_axis.alloc_extent as i32,
            ))
            .is_none()
        {
            return false;
        }
    }
    true
}

fn build_page(
    page_index: u32,
    page_size: AtlasPageSize,
    frames: Vec<DecodedMobileAnimFrame>,
    frame_records: &mut [MobileAnimCcFrameRecord],
    options: &MobileAnimCcAtlasOptions,
    pixels: &mut Vec<u8>,
) -> eyre::Result<(BuiltMobileAnimPage, Vec<DecodedMobileAnimFrame>, u64)> {
    let mut allocator = AtlasAllocator::new(size2(
        page_size.width as i32,
        page_size.height as i32,
    ));
    let page_len = page_size.width as usize * page_size.height as usize * 4;
    pixels.clear();
    pixels.resize(page_len, 0);
    let mut leftovers = Vec::new();
    let mut used_width = 0u32;
    let mut used_height = 0u32;
    let mut page_frame_index = 0u16;
    let mut filled_pixel_count = 0u64;
    let mut grey_masks = Vec::new();

    let page_frames = decoded_page_frames_with_axes(frames, page_size, options)?;

    for page_frame in page_frames {
        let frame = page_frame.frame;
        let width_axis = page_frame.width_axis;
        let height_axis = page_frame.height_axis;
        if let Some(allocation) = allocator.allocate(size2(
            width_axis.alloc_extent as i32,
            height_axis.alloc_extent as i32,
        )) {
            let inner_x = allocation.rectangle.min.x + width_axis.leading_padding as i32;
            let inner_y = allocation.rectangle.min.y + height_axis.leading_padding as i32;
            filled_pixel_count += blit_rgba_frame(
                pixels,
                page_size.width,
                inner_x as u32,
                inner_y as u32,
                frame.width as u32,
                frame.height as u32,
                &frame.rgba,
            )?;
            grey_masks.push(frame_grey_mask([frame.width, frame.height], &frame.rgba));
            extrude_rgba_rect_edges(
                pixels,
                page_size.width,
                page_size.height,
                allocation.rectangle.min.x as u32,
                allocation.rectangle.min.y as u32,
                width_axis.alloc_extent,
                height_axis.alloc_extent,
                inner_x as u32,
                inner_y as u32,
                frame.width as u32,
                frame.height as u32,
            );

            used_width = used_width.max(allocation.rectangle.min.x as u32 + width_axis.alloc_extent);
            used_height = used_height.max(allocation.rectangle.min.y as u32 + height_axis.alloc_extent);
            let record = frame_records
                .get_mut(frame.global_frame_index as usize)
                .context("placed mobile animation frame outside frame table")?;
            record.page_index = page_index;
            record.page_frame_index = page_frame_index;
            record.x = inner_x as u16;
            record.y = inner_y as u16;
            page_frame_index += 1;
        } else {
            leftovers.push(frame);
        }
    }

    let pixels = crate::tex_art_cc::crop_rgba_page(
        pixels,
        page_size.width,
        used_width,
        used_height,
    );

    Ok((
        BuiltMobileAnimPage {
            record: MobileAnimCcPageRecord {
                page_index,
                frame_count: page_frame_index as u32,
                atlas_width: page_size.width,
                atlas_height: page_size.height,
                used_width,
                used_height,
                pixel_format: options.pixel_format,
            },
            pixels,
            grey_masks: encode_grey_masks(&grey_masks),
            clips: None,
        },
        leftovers,
        filled_pixel_count,
    ))
}

fn build_planned_page(
    page_index: u32,
    page_size: AtlasPageSize,
    frames: Vec<PlannedMobileAnimFrame>,
    frame_records: &mut [MobileAnimCcFrameRecord],
    anim_map: &AnimMap,
    options: &MobileAnimCcAtlasOptions,
    animationframe_packages: &HashMap<Arc<PathBuf>, UopPackage>,
    previous_page_sources: &mut PlannedPageSources,
    decode_time: &mut Duration,
) -> eyre::Result<(BuiltMobileAnimPage, Vec<PlannedMobileAnimFrame>, u64)> {
    let mut allocator = AtlasAllocator::new(size2(
        page_size.width as i32,
        page_size.height as i32,
    ));
    let mut leftovers = Vec::new();
    let mut used_width = 0u32;
    let mut used_height = 0u32;
    let mut page_frame_index = 0u16;
    let mut filled_pixel_count = 0u64;
    let upscale_active = has_effective_upscale(&options.upscale_passes) || options.upscale_profile.is_some();

    struct PendingPlannedBlit {
        body_id: u16,
        global_frame_index: u32,
        inner_x: u32,
        inner_y: u32,
        expected_width: u16,
        expected_height: u16,
        source_left: u16,
        source_top: u16,
        source_crop_width: u16,
        source_crop_height: u16,
        decoded_frames: Arc<Vec<AnimFrame>>,
        source_frame_index: u16,
    }

    struct PreparedPlannedBlit {
        global_frame_index: u32,
        inner_x: u32,
        inner_y: u32,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    }

    struct DirectPlannedBlit {
        global_frame_index: u32,
        inner_x: u32,
        inner_y: u32,
        width: u16,
        height: u16,
        source_left: u16,
        source_top: u16,
        source_crop_width: u16,
        source_crop_height: u16,
        decoded_frames: Arc<Vec<AnimFrame>>,
        source_frame_index: u16,
    }

    struct PlannedExtrusion {
        rect_x: u32,
        rect_y: u32,
        rect_width: u32,
        rect_height: u32,
        content_x: u32,
        content_y: u32,
        content_width: u32,
        content_height: u32,
    }

    let decode_timer = Instant::now();
    let page_sources = decode_planned_page_sources(&frames, anim_map, animationframe_packages, previous_page_sources)?;
    *decode_time += decode_timer.elapsed();
    let page_frames = planned_page_frames_with_axes(frames, page_size, options)?;
    let page_frame_capacity = page_frames.len();
    let mut planned_extrusions = Vec::with_capacity(page_frame_capacity);
    let mut placed_frames = Vec::with_capacity(page_frame_capacity);
    let mut pending_blits = if upscale_active {
        Vec::with_capacity(page_frame_capacity)
    } else {
        Vec::new()
    };
    let mut pending_direct_blits = if upscale_active {
        Vec::new()
    } else {
        Vec::with_capacity(page_frame_capacity)
    };

    for page_frame in page_frames {
        let frame = page_frame.frame;
        let width_axis = page_frame.width_axis;
        let height_axis = page_frame.height_axis;
        if let Some(allocation) = allocator.allocate(size2(
            width_axis.alloc_extent as i32,
            height_axis.alloc_extent as i32,
        )) {
            let inner_x = allocation.rectangle.min.x + width_axis.leading_padding as i32;
            let inner_y = allocation.rectangle.min.y + height_axis.leading_padding as i32;
            let global_frame_index = frame.global_frame_index;
            let source_frame_index = frame.source_frame_index;
            let width = frame.width;
            let height = frame.height;
            planned_extrusions.push(PlannedExtrusion {
                rect_x: allocation.rectangle.min.x as u32,
                rect_y: allocation.rectangle.min.y as u32,
                rect_width: width_axis.alloc_extent,
                rect_height: height_axis.alloc_extent,
                content_x: inner_x as u32,
                content_y: inner_y as u32,
                content_width: width as u32,
                content_height: height as u32,
            });
            if upscale_active {
                let decoded_frames = page_source_frames(&page_sources, &frame.source)?;
                let Some(decoded_frame) = decoded_frames.get(source_frame_index as usize) else {
                    eyre::bail!(
                        "planned mobile animation frame {} missing source frame {}",
                        global_frame_index,
                        source_frame_index
                    );
                };
                pending_blits.push(PendingPlannedBlit {
                    body_id: frame.body_id,
                    global_frame_index,
                    inner_x: inner_x as u32,
                    inner_y: inner_y as u32,
                    expected_width: width,
                    expected_height: height,
                    source_left: frame.source_left,
                    source_top: frame.source_top,
                    source_crop_width: frame.source_width,
                    source_crop_height: frame.source_height,
                    decoded_frames,
                    source_frame_index,
                });
            } else {
                let decoded_frames = page_source_frames(&page_sources, &frame.source)?;
                if decoded_frames.get(source_frame_index as usize).is_none() {
                    eyre::bail!(
                        "planned mobile animation frame {} missing source frame {}",
                        global_frame_index,
                        source_frame_index
                    );
                }
                pending_direct_blits.push(DirectPlannedBlit {
                    global_frame_index,
                    inner_x: inner_x as u32,
                    inner_y: inner_y as u32,
                    width,
                    height,
                    source_left: frame.source_left,
                    source_top: frame.source_top,
                    source_crop_width: frame.source_width,
                    source_crop_height: frame.source_height,
                    decoded_frames,
                    source_frame_index,
                });
            }

            used_width = used_width.max(allocation.rectangle.min.x as u32 + width_axis.alloc_extent);
            used_height = used_height.max(allocation.rectangle.min.y as u32 + height_axis.alloc_extent);
            let record = frame_records
                .get_mut(global_frame_index as usize)
                .context("placed mobile animation frame outside frame table")?;
            record.page_index = page_index;
            record.page_frame_index = page_frame_index;
            record.x = inner_x as u16;
            record.y = inner_y as u16;
            page_frame_index += 1;
            placed_frames.push(frame);
        } else {
            leftovers.push(frame);
        }
    }

    let grey_masks = placed_frames
        .par_iter()
        .map(|frame| stored_frame_grey_mask(frame, &page_sources))
        .collect::<eyre::Result<Vec<_>>>()?;
    let mut pixels = vec![0u8; used_width as usize * used_height as usize * 4];
    if upscale_active {
        let prepared_blits = pending_blits
            .into_par_iter()
            .map(|pending| -> eyre::Result<PreparedPlannedBlit> {
                let Some(decoded_frame) = pending.decoded_frames.get(pending.source_frame_index as usize) else {
                    eyre::bail!(
                        "planned mobile animation frame {} missing source frame {}",
                        pending.global_frame_index,
                        pending.source_frame_index
                    );
                };
                let rgba = crop_rgba_frame_window_borrowed(
                    decoded_frame.width,
                    decoded_frame.height,
                    &decoded_frame.data,
                    u32::from(pending.source_left),
                    u32::from(pending.source_top),
                    u32::from(pending.source_crop_width),
                    u32::from(pending.source_crop_height),
                )?
                .into_owned();
                let passes = mobile_upscale_passes_for(
                    options,
                    u32::from(pending.body_id),
                    u32::from(pending.source_frame_index),
                );
                let (width, height, rgba, _, _) = apply_upscale_passes_owned(
                    pending.source_crop_width as u32,
                    pending.source_crop_height as u32,
                    rgba,
                    &passes,
                );
                if width as u16 != pending.expected_width || height as u16 != pending.expected_height {
                    eyre::bail!(
                        "planned mobile animation frame {} changed dimensions: planned {}x{}, decoded {}x{}",
                        pending.global_frame_index,
                        pending.expected_width,
                        pending.expected_height,
                        width,
                        height
                    );
                }
                Ok(PreparedPlannedBlit {
                    global_frame_index: pending.global_frame_index,
                    inner_x: pending.inner_x,
                    inner_y: pending.inner_y,
                    width,
                    height,
                    rgba,
                })
            })
            .collect::<Vec<_>>();

        for prepared in prepared_blits {
            let prepared = prepared?;
            filled_pixel_count += blit_rgba_frame(
                &mut pixels,
                used_width,
                prepared.inner_x,
                prepared.inner_y,
                prepared.width,
                prepared.height,
                &prepared.rgba,
            )
            .wrap_err_with(|| format!("blit mobile animation frame {}", prepared.global_frame_index))?;
        }
    } else {
        for pending in pending_direct_blits {
            let Some(decoded_frame) = pending.decoded_frames.get(pending.source_frame_index as usize) else {
                eyre::bail!(
                    "planned mobile animation frame {} missing source frame {}",
                    pending.global_frame_index,
                    pending.source_frame_index
                );
            };
            filled_pixel_count += blit_rgba_frame_window(
                &mut pixels,
                used_width,
                pending.inner_x,
                pending.inner_y,
                u32::from(decoded_frame.width),
                u32::from(decoded_frame.height),
                &decoded_frame.data,
                u32::from(pending.source_left),
                u32::from(pending.source_top),
                u32::from(pending.source_crop_width),
                u32::from(pending.source_crop_height),
            )
            .wrap_err_with(|| format!("blit mobile animation frame {}", pending.global_frame_index))?;
        }
    }
    *previous_page_sources = page_sources;
    for extrusion in planned_extrusions {
        extrude_rgba_rect_edges(
            &mut pixels,
            used_width,
            used_height,
            extrusion.rect_x,
            extrusion.rect_y,
            extrusion.rect_width,
            extrusion.rect_height,
            extrusion.content_x,
            extrusion.content_y,
            extrusion.content_width,
            extrusion.content_height,
        );
    }

    Ok((
        BuiltMobileAnimPage {
            record: MobileAnimCcPageRecord {
                page_index,
                frame_count: page_frame_index as u32,
                atlas_width: page_size.width,
                atlas_height: page_size.height,
                used_width,
                used_height,
                pixel_format: options.pixel_format,
            },
            pixels,
            grey_masks: encode_grey_masks(&grey_masks),
            clips: None,
        },
        leftovers,
        filled_pixel_count,
    ))
}

fn packing_axes(
    frame: &DecodedMobileAnimFrame,
    page_size: AtlasPageSize,
    options: &MobileAnimCcAtlasOptions,
) -> eyre::Result<(crate::PackingAxis, crate::PackingAxis)> {
    packing_axes_for_dimensions(
        frame.global_frame_index,
        frame.width,
        frame.height,
        page_size,
        options,
    )
}

fn planned_packing_axes(
    frame: &PlannedMobileAnimFrame,
    page_size: AtlasPageSize,
    options: &MobileAnimCcAtlasOptions,
) -> eyre::Result<(crate::PackingAxis, crate::PackingAxis)> {
    packing_axes_for_dimensions(
        frame.global_frame_index,
        frame.width,
        frame.height,
        page_size,
        options,
    )
}

fn packing_axes_for_dimensions(
    global_frame_index: u32,
    width: u16,
    height: u16,
    page_size: AtlasPageSize,
    options: &MobileAnimCcAtlasOptions,
) -> eyre::Result<(crate::PackingAxis, crate::PackingAxis)> {
    let width_axis = resolve_packing_axis(
        width as u32,
        page_size.width,
        options.gutter,
        AtlasPackingMode::Bc7Oriented,
        false,
    );
    let height_axis = resolve_packing_axis(
        height as u32,
        page_size.height,
        options.gutter,
        AtlasPackingMode::Bc7Oriented,
        false,
    );
    match (width_axis, height_axis) {
        (Some(width_axis), Some(height_axis)) => Ok((width_axis, height_axis)),
        _ => eyre::bail!(
            "mobile animation frame {} ({}x{}) does not fit into atlas page {}x{} with gutter {}",
            global_frame_index,
            width,
            height,
            page_size.width,
            page_size.height,
            options.gutter
        ),
    }
}

fn decoded_page_frames_with_axes(
    frames: Vec<DecodedMobileAnimFrame>,
    page_size: AtlasPageSize,
    options: &MobileAnimCcAtlasOptions,
) -> eyre::Result<Vec<DecodedPageFrame>> {
    let mut page_frames = Vec::with_capacity(frames.len());
    for frame in frames {
        let (width_axis, height_axis) = packing_axes(&frame, page_size, options)?;
        page_frames.push(DecodedPageFrame {
            alloc_area: width_axis.alloc_extent * height_axis.alloc_extent,
            frame,
            width_axis,
            height_axis,
        });
    }
    page_frames.sort_by_key(|page_frame| {
        (
            Reverse(page_frame.alloc_area),
            page_frame.frame.global_frame_index,
        )
    });
    Ok(page_frames)
}

fn planned_page_frames_with_axes(
    frames: Vec<PlannedMobileAnimFrame>,
    page_size: AtlasPageSize,
    options: &MobileAnimCcAtlasOptions,
) -> eyre::Result<Vec<PlannedPageFrame>> {
    let mut page_frames = Vec::with_capacity(frames.len());
    for frame in frames {
        let (width_axis, height_axis) = planned_packing_axes(&frame, page_size, options)?;
        page_frames.push(PlannedPageFrame {
            alloc_area: width_axis.alloc_extent * height_axis.alloc_extent,
            frame,
            width_axis,
            height_axis,
        });
    }
    page_frames.sort_by_key(|page_frame| {
        (
            Reverse(page_frame.alloc_area),
            page_frame.frame.global_frame_index,
        )
    });
    Ok(page_frames)
}

fn prepare_decoded_frames(
    frames: Vec<DecodedMobileAnimFrame>,
    frame_records: &mut [MobileAnimCcFrameRecord],
    options: &MobileAnimCcAtlasOptions,
) -> eyre::Result<Vec<DecodedMobileAnimFrame>> {
    frames
        .into_iter()
        .map(|frame| trim_decoded_frame(frame, frame_records))
        .collect()
}

fn trim_decoded_frame(
    frame: DecodedMobileAnimFrame,
    frame_records: &mut [MobileAnimCcFrameRecord],
) -> eyre::Result<DecodedMobileAnimFrame> {
    let Some(bounds) = transparent_bounds(frame.width, frame.height, &frame.rgba)? else {
        return Ok(frame);
    };
    if bounds.left == 0
        && bounds.top == 0
        && bounds.right == usize::from(frame.width)
        && bounds.bottom == usize::from(frame.height)
    {
        return Ok(frame);
    }

    let record = frame_records
        .get_mut(frame.global_frame_index as usize)
        .context("trimmed mobile animation frame outside frame table")?;
    let width = (bounds.right - bounds.left) as u16;
    let height = (bounds.bottom - bounds.top) as u16;
    record.width = width;
    record.height = height;
    record.center_x = adjusted_frame_center(
        record.center_x,
        bounds.left as u32,
        "mobile animation frame center_x",
    )?;
    record.center_y = center_y_after_bottom_trim(record.center_y, usize::from(frame.height) - bounds.bottom)?;
    let global_frame_index = frame.global_frame_index;
    let rgba = crop_rgba_frame_window(
        frame.width,
        frame.height,
        frame.rgba,
        bounds.left as u32,
        bounds.top as u32,
        u32::from(width),
        u32::from(height),
    )?;

    Ok(DecodedMobileAnimFrame {
        global_frame_index,
        width,
        height,
        rgba,
    })
}

fn transparent_bounds(
    width: u16,
    height: u16,
    rgba: &[u8],
) -> eyre::Result<Option<RgbaBounds>> {
    let expected_len = width as usize * height as usize * 4;
    if rgba.len() != expected_len {
        eyre::bail!(
            "invalid RGBA payload length for mobile animation trim {}x{}: expected {}, got {}",
            width,
            height,
            expected_len,
            rgba.len()
        );
    }

    Ok(nonzero_alpha_bounds(rgba, width as usize, height as usize))
}

fn crop_rgba_frame_window(
    source_width: u16,
    source_height: u16,
    rgba: Vec<u8>,
    left: u32,
    top: u32,
    width: u32,
    height: u32,
) -> eyre::Result<Vec<u8>> {
    if left == 0 && top == 0 && width == u32::from(source_width) && height == u32::from(source_height) {
        return Ok(rgba);
    }
    if left + width > u32::from(source_width) || top + height > u32::from(source_height) {
        eyre::bail!(
            "mobile animation frame crop {},{} {}x{} is outside source {}x{}",
            left,
            top,
            width,
            height,
            source_width,
            source_height
        );
    }

    let source_stride = source_width as usize * 4;
    let target_stride = width as usize * 4;
    let mut cropped = vec![0u8; width as usize * height as usize * 4];
    for row in 0..height as usize {
        let source_start = ((top as usize + row) * source_stride) + left as usize * 4;
        let target_start = row * target_stride;
        cropped[target_start..target_start + target_stride]
            .copy_from_slice(&rgba[source_start..source_start + target_stride]);
    }
    Ok(cropped)
}

fn crop_rgba_frame_window_borrowed<'a>(
    source_width: u16,
    source_height: u16,
    rgba: &'a [u8],
    left: u32,
    top: u32,
    width: u32,
    height: u32,
) -> eyre::Result<Cow<'a, [u8]>> {
    if left == 0 && top == 0 && width == u32::from(source_width) && height == u32::from(source_height) {
        return Ok(Cow::Borrowed(rgba));
    }
    if left + width > u32::from(source_width) || top + height > u32::from(source_height) {
        eyre::bail!(
            "mobile animation frame crop {},{} {}x{} is outside source {}x{}",
            left,
            top,
            width,
            height,
            source_width,
            source_height
        );
    }

    let source_stride = source_width as usize * 4;
    let target_stride = width as usize * 4;
    let mut cropped = vec![0u8; width as usize * height as usize * 4];
    for row in 0..height as usize {
        let source_start = ((top as usize + row) * source_stride) + left as usize * 4;
        let target_start = row * target_stride;
        cropped[target_start..target_start + target_stride]
            .copy_from_slice(&rgba[source_start..source_start + target_stride]);
    }
    Ok(Cow::Owned(cropped))
}

/// A Classic anchor's y counts from the image's bottom edge: a run's image row is `y offset + center_y + height`. So
/// rows trimmed from the top change nothing, and rows trimmed from the bottom raise it by their count.
fn center_y_after_bottom_trim(center_y: i16, rows_below: usize) -> eyre::Result<i16> {
    let adjusted = i32::from(center_y) + rows_below as i32;
    i16::try_from(adjusted)
        .map_err(|_| eyre::eyre!("mobile animation frame center_y exceeds i16 after transparent trim: {adjusted}"))
}

fn adjusted_frame_center(center: i16, trim_start: u32, label: &str) -> eyre::Result<i16> {
    let adjusted = i32::from(center) - trim_start as i32;
    i16::try_from(adjusted)
        .map_err(|_| eyre::eyre!("{label} exceeds i16 after transparent trim: {adjusted}"))
}

fn blit_rgba_frame(
    dst: &mut [u8],
    dst_width: u32,
    dst_x: u32,
    dst_y: u32,
    frame_width: u32,
    frame_height: u32,
    src: &[u8],
) -> eyre::Result<u64> {
    blit_rgba_frame_window(
        dst,
        dst_width,
        dst_x,
        dst_y,
        frame_width,
        frame_height,
        src,
        0,
        0,
        frame_width,
        frame_height,
    )
}

fn blit_rgba_frame_window(
    dst: &mut [u8],
    dst_width: u32,
    dst_x: u32,
    dst_y: u32,
    source_width: u32,
    source_height: u32,
    src: &[u8],
    source_left: u32,
    source_top: u32,
    frame_width: u32,
    frame_height: u32,
) -> eyre::Result<u64> {
    let expected_len = source_width as usize * source_height as usize * 4;
    if src.len() != expected_len {
        eyre::bail!(
            "invalid RGBA payload length for mobile animation frame {}x{}: expected {}, got {}",
            source_width,
            source_height,
            expected_len,
            src.len()
        );
    }
    if source_left + frame_width > source_width || source_top + frame_height > source_height {
        eyre::bail!(
            "mobile animation frame crop {},{} {}x{} is outside source {}x{}",
            source_left,
            source_top,
            frame_width,
            frame_height,
            source_width,
            source_height
        );
    }

    let dst_stride = dst_width as usize * 4;
    if dst_stride == 0 || dst.len() % dst_stride != 0 {
        eyre::bail!("invalid mobile animation atlas row stride for width {}", dst_width);
    }
    let dst_height = dst.len() / dst_stride;
    if dst_x + frame_width > dst_width || dst_y + frame_height > dst_height as u32 {
        eyre::bail!(
            "mobile animation frame destination {},{} {}x{} is outside atlas {}x{}",
            dst_x,
            dst_y,
            frame_width,
            frame_height,
            dst_width,
            dst_height
        );
    }

    let source_stride = source_width as usize * 4;
    let src_stride = frame_width as usize * 4;
    let mut filled_pixel_count = 0u64;
    let source_base = source_top as usize * source_stride + source_left as usize * 4;
    let dst_base = dst_y as usize * dst_stride + dst_x as usize * 4;
    let row_count = frame_height as usize;
    let row_pixels = frame_width as usize;

    // SAFETY: lengths and crop/destination bounds are validated above. The source
    // frame and destination atlas are distinct buffers in all call sites.
    unsafe {
        let source_base_ptr = src.as_ptr().add(source_base);
        let dst_base_ptr = dst.as_mut_ptr().add(dst_base);
        for row in 0..row_count {
            let source_row = source_base_ptr.add(row * source_stride);
            let dst_row = dst_base_ptr.add(row * dst_stride);
            filled_pixel_count += count_nonzero_alpha_pixels_unchecked(source_row, row_pixels);
            std::ptr::copy_nonoverlapping(source_row, dst_row, src_stride);
        }
    }

    Ok(filled_pixel_count)
}

unsafe fn count_nonzero_alpha_pixels_unchecked(row: *const u8, pixels: usize) -> u64 {
    let mut count = 0u64;
    let mut alpha = unsafe { row.add(3) };
    for _ in 0..pixels {
        count += unsafe { (*alpha != 0) as u64 };
        alpha = unsafe { alpha.add(4) };
    }
    count
}

pub fn serialize_page_manifest(
    pages: &[BuiltMobileAnimPage],
    options: &MobileAnimCcAtlasOptions,
) -> eyre::Result<Vec<u8>> {
    let records = pages.iter().map(|page| page.record).collect::<Vec<_>>();
    serialize_page_record_manifest(&records, options)
}

fn serialize_page_record_manifest(
    records: &[MobileAnimCcPageRecord],
    options: &MobileAnimCcAtlasOptions,
) -> eyre::Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(26 + records.len() * 24);
    bytes.extend_from_slice(&PAGE_MANIFEST_MAGIC);
    bytes.write_u32::<LittleEndian>(MOBILE_ANIM_CC_METADATA_VERSION)?;
    bytes.write_u32::<LittleEndian>(options.atlas_width)?;
    bytes.write_u32::<LittleEndian>(options.atlas_height)?;
    bytes.write_u32::<LittleEndian>(options.gutter as u32)?;
    bytes.push(options.pixel_format as u8);
    bytes.push(AtlasPackingMode::Bc7Oriented as u8);
    bytes.write_u32::<LittleEndian>(records.len() as u32)?;
    for record in records {
        bytes.write_u32::<LittleEndian>(record.page_index)?;
        bytes.write_u32::<LittleEndian>(record.frame_count)?;
        bytes.write_u32::<LittleEndian>(record.atlas_width)?;
        bytes.write_u32::<LittleEndian>(record.atlas_height)?;
        bytes.write_u32::<LittleEndian>(record.used_width)?;
        bytes.write_u32::<LittleEndian>(record.used_height)?;
    }
    Ok(bytes)
}

pub fn serialize_animation_manifest(
    animations: &[MobileAnimCcAnimationRecord],
) -> eyre::Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(12 + animations.len() * ANIMATION_RECORD_SIZE);
    bytes.extend_from_slice(&ANIMATION_MANIFEST_MAGIC);
    bytes.write_u32::<LittleEndian>(MOBILE_ANIM_CC_METADATA_VERSION)?;
    bytes.write_u32::<LittleEndian>(animations.len() as u32)?;
    for animation in animations {
        bytes.write_u16::<LittleEndian>(animation.body_id)?;
        bytes.write_u16::<LittleEndian>(animation.action_id)?;
        bytes.push(animation.direction);
        bytes.push(animation.file_index);
        bytes.write_u32::<LittleEndian>(animation.source_index)?;
        bytes.write_u32::<LittleEndian>(animation.frame_start)?;
        bytes.write_u16::<LittleEndian>(animation.frame_count)?;
        bytes.write_u16::<LittleEndian>(animation.flags)?;
        bytes.write_f32::<LittleEndian>(animation.fps)?;
    }
    Ok(bytes)
}

pub fn serialize_frame_manifest(frames: &[MobileAnimCcFrameRecord]) -> eyre::Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(12 + frames.len() * 24);
    bytes.extend_from_slice(&FRAME_MANIFEST_MAGIC);
    bytes.write_u32::<LittleEndian>(MOBILE_ANIM_CC_METADATA_VERSION)?;
    bytes.write_u32::<LittleEndian>(frames.len() as u32)?;
    for frame in frames {
        bytes.write_u32::<LittleEndian>(frame.animation_index)?;
        bytes.write_u16::<LittleEndian>(frame.frame_index)?;
        bytes.write_u32::<LittleEndian>(frame.page_index)?;
        bytes.write_u16::<LittleEndian>(frame.page_frame_index)?;
        bytes.write_u16::<LittleEndian>(frame.x)?;
        bytes.write_u16::<LittleEndian>(frame.y)?;
        bytes.write_u16::<LittleEndian>(frame.width)?;
        bytes.write_u16::<LittleEndian>(frame.height)?;
        bytes.write_i16::<LittleEndian>(frame.center_x)?;
        bytes.write_i16::<LittleEndian>(frame.center_y)?;
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use udd_container::{AddFileRequest, DataType, UddpReader};
    use udd_assets::MobileAnimCcPackage;
    use udd_assets::mobile_anim_cc::MobileAnimCcBodyRecord;

    /// Pages whose RDO splits into row chunks (more blocks than the parallel threshold) and changes blocks.
    const PARALLEL_TEST_PAGES: u32 = 4;
    const PARALLEL_TEST_PAGE_WIDTH: u32 = 256;
    const PARALLEL_TEST_PAGE_HEIGHT: u32 = 192;
    const PARALLEL_TEST_RDO_LAMBDA: f32 = 1.0;

    /// A page of soft noisy sprites on a transparent ground, seeded by the page index.
    fn parallel_test_pixels(page_index: u32) -> Vec<u8> {
        let (width, height) = (PARALLEL_TEST_PAGE_WIDTH, PARALLEL_TEST_PAGE_HEIGHT);
        let mut state = 0x9E37_79B9u32 ^ page_index.wrapping_mul(0x85EB_CA6B);
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        for y in 0..height {
            for x in 0..width {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                if (x / 24 + y / 24 + page_index) % 3 == 0 {
                    continue;
                }
                let noise = (state & 0x1F) as u8;
                let index = ((y * width + x) * 4) as usize;
                pixels[index..index + 4].copy_from_slice(&[
                    (x as u8).wrapping_add(noise),
                    (y as u8).wrapping_add(noise),
                    0x80u8.wrapping_add(noise),
                    0xFF,
                ]);
            }
        }
        pixels
    }

    #[test]
    fn page_chunk_encodes_in_parallel_with_the_bytes_of_a_serial_loop() {
        let options = MobileAnimCcAtlasOptions {
            atlas_width: PARALLEL_TEST_PAGE_WIDTH,
            atlas_height: PARALLEL_TEST_PAGE_HEIGHT,
            gutter: 0,
            compression: CompressionFlag::None,
            pixel_format: PagePixelFormat::Bc7,
            bc7_rdo_lambda: PARALLEL_TEST_RDO_LAMBDA,
            bc7_rdo_lookback_blocks: crate::bc7::DEFAULT_BC7_RDO_LOOKBACK_BLOCKS,
            bc7_lossy: crate::bc7_lossy::Bc7LossyLevel::Lossless,
            bc7_quality: MOBILE_ANIM_BC7_QUALITY,
            upscale_passes: Vec::new(),
            upscale_profile: None,
            frame_filters_path: None,
            stride_cache_path: None,
            prescale: Default::default(),
        };
        let pages: Vec<BuiltMobileAnimPage> = (0..PARALLEL_TEST_PAGES)
            .map(|page_index| BuiltMobileAnimPage {
                record: MobileAnimCcPageRecord {
                    page_index,
                    frame_count: 1,
                    atlas_width: PARALLEL_TEST_PAGE_WIDTH,
                    atlas_height: PARALLEL_TEST_PAGE_HEIGHT,
                    used_width: PARALLEL_TEST_PAGE_WIDTH,
                    used_height: PARALLEL_TEST_PAGE_HEIGHT,
                    pixel_format: PagePixelFormat::Bc7,
                },
                pixels: parallel_test_pixels(page_index),
                grey_masks: Vec::new(),
                clips: None,
            })
            .collect();
        let (parallel, _, _) = encode_mobile_anim_page_chunk(&pages, &options, None, None, &|| false).unwrap();

        let rdo_options =
            Bc7RdoOptions::sparse_atlas(options.bc7_rdo_lambda, options.bc7_rdo_lookback_blocks);
        let encoding = VramTextureEncoding::Bc7(preferred_bc7_encoder_backend());
        let mut rdo_changed_blocks = false;
        assert_eq!(parallel.len(), pages.len());
        for (page, (path, bytes, width, height)) in pages.iter().zip(&parallel) {
            let extent = ImageExtent::new(page.record.used_width, page.record.used_height).unwrap();
            let encode = |rdo_options: &Bc7RdoOptions| {
                encode_for_vram_with_bc7_rdo_options_and_stage_progress_timed(
                    &page.pixels,
                    extent,
                    RawImageFormat::Rgba8888,
                    encoding,
                    rdo_options,
                    |_, _| {},
                )
                .unwrap()
                .0
                .into_bytes()
                .to_vec()
            };
            let serial = encode(&rdo_options);
            assert_eq!(path, &page_entry_path(page.record.page_index, PagePixelFormat::Bc7));
            assert_eq!((*width, *height), (page.record.used_width, page.record.used_height));
            assert!(bytes == &serial, "page {} differs from the serial encode", page.record.page_index);
            let plain = encode(&Bc7RdoOptions::sparse_atlas(
                crate::bc7::NO_BC7_RDO_LAMBDA,
                options.bc7_rdo_lookback_blocks,
            ));
            rdo_changed_blocks |= plain != serial;
        }
        assert!(rdo_changed_blocks, "the RDO left every block as encoded, so the test proves nothing");
    }

    fn frame(global_frame_index: u32, width: u16, height: u16) -> DecodedMobileAnimFrame {
        DecodedMobileAnimFrame {
            global_frame_index,
            width,
            height,
            rgba: vec![255u8; width as usize * height as usize * 4],
        }
    }

    fn sparse_frame(global_frame_index: u32) -> DecodedMobileAnimFrame {
        let width = 6u16;
        let height = 6u16;
        let mut rgba = vec![0u8; width as usize * height as usize * 4];
        for y in 2..5usize {
            for x in 1..4usize {
                let index = (y * width as usize + x) * 4;
                rgba[index..index + 4].copy_from_slice(&[10, 20, 30, 255]);
            }
        }
        DecodedMobileAnimFrame {
            global_frame_index,
            width,
            height,
            rgba,
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "mobile_anim_cc_{name}_{}_{}",
            std::process::id(),
            timestamp
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn cropped_window_blit_copies_source_rect_and_counts_alpha() {
        let mut src = vec![0u8; 4 * 3 * 4];
        for y in 0..3usize {
            for x in 0..4usize {
                let index = (y * 4 + x) * 4;
                let alpha = if x == 2 && y == 1 { 0 } else { 255 };
                src[index..index + 4].copy_from_slice(&[x as u8, y as u8, (x + y) as u8, alpha]);
            }
        }
        let mut dst = vec![0u8; 5 * 4 * 4];

        let filled = blit_rgba_frame_window(
            &mut dst,
            5,
            2,
            1,
            4,
            3,
            &src,
            1,
            1,
            2,
            2,
        )
        .unwrap();

        assert_eq!(filled, 3);
        for y in 0..2usize {
            for x in 0..2usize {
                let dst_index = ((y + 1) * 5 + x + 2) * 4;
                let src_index = ((y + 1) * 4 + x + 1) * 4;
                assert_eq!(&dst[dst_index..dst_index + 4], &src[src_index..src_index + 4]);
            }
        }
        assert_eq!(&dst[0..4], &[0, 0, 0, 0]);
    }

    #[test]
    fn source_index_matches_classic_layout() {
        assert_eq!(animation_source_index(0, 0, 0, 0), 0);
        assert_eq!(animation_source_index(0, 1, 0, 0), 110);
        assert_eq!(animation_source_index(0, 200, 0, 0), 22000);
        assert_eq!(animation_source_index(0, 400, 0, 0), 35000);
        assert_eq!(animation_source_index(2, 300, 0, 0), 33000);
        assert_eq!(animation_source_index(4, 34, 0, 0), 22000);
        assert_eq!(animation_source_index(0, 0, 2, 3), 13);
    }

    #[test]
    fn source_index_reverse_mapping_matches_classic_layout() {
        for &(file_index, body_id, action_id, direction) in &[
            (0, 0, 0, 0),
            (0, 1, 0, 0),
            (0, 200, 0, 0),
            (0, 400, 0, 0),
            (2, 300, 0, 0),
            (2, 318, 3, 0),
            (2, 319, 21, 4),
            (2, 432, 0, 0),
            (2, 444, 34, 4),
            (0, 0, 2, 3),
        ] {
            let source_index = animation_source_index(file_index, body_id, action_id, direction);
            assert_eq!(
                animation_layout_from_source_index(file_index, source_index),
                Some((body_id, action_id, direction))
            );
        }
    }

    #[test]
    fn unmapped_source_index_keeps_original_index_identity() {
        let source_index = 0xFFFF_FFFE;
        let (body_id, action_id, direction, flags) =
            animation_identity_from_source_index(1, source_index);

        assert_eq!(body_id, 0xFFFE);
        assert_eq!(action_id, 0xFFFF);
        assert_eq!(direction, 1);
        assert_eq!(flags, MOBILE_ANIM_CC_FLAG_UNMAPPED_SOURCE_INDEX);
    }

    #[test]
    fn packer_uses_four_pixel_aligned_extents() {
        let options = MobileAnimCcAtlasOptions {
            atlas_width: 16,
            atlas_height: 16,
            gutter: 0,
            compression: CompressionFlag::None,
            pixel_format: PagePixelFormat::Rgba8888,
            bc7_rdo_lambda: 0.0,
            bc7_rdo_lookback_blocks: crate::bc7::DEFAULT_BC7_RDO_LOOKBACK_BLOCKS,
            bc7_lossy: crate::bc7_lossy::Bc7LossyLevel::Lossless,
            bc7_quality: MOBILE_ANIM_BC7_QUALITY,
            upscale_passes: Vec::new(),
            upscale_profile: None,
            frame_filters_path: None,
            stride_cache_path: None,
            prescale: Default::default(),
        };
        let mut records = vec![
            MobileAnimCcFrameRecord {
                animation_index: 0,
                frame_index: 0,
                page_index: MISSING_PAGE_INDEX,
                page_frame_index: MISSING_PAGE_FRAME_INDEX,
                x: 0,
                y: 0,
                width: 5,
                height: 5,
                center_x: 0,
                center_y: 0,
            },
            MobileAnimCcFrameRecord {
                animation_index: 0,
                frame_index: 1,
                page_index: MISSING_PAGE_INDEX,
                page_frame_index: MISSING_PAGE_FRAME_INDEX,
                x: 0,
                y: 0,
                width: 5,
                height: 5,
                center_x: 0,
                center_y: 0,
            },
        ];

        let pages = pack_frames_into_pages(vec![frame(0, 5, 5), frame(1, 5, 5)], &mut records, &options).unwrap();

        assert_eq!(pages.len(), 1);
        assert_eq!(records[0].page_index, 0);
        assert_eq!(records[1].page_index, 0);
        assert_eq!(records[0].x % 4, 0);
        assert_eq!(records[1].x % 4, 0);
        assert!(pages[0].record.used_width % 4 == 0 || pages[0].record.used_height % 4 == 0);
    }

    #[test]
    fn packer_retains_extruded_filter_gutter() {
        let options = MobileAnimCcAtlasOptions {
            atlas_width: 16,
            atlas_height: 16,
            gutter: 4,
            compression: CompressionFlag::None,
            pixel_format: PagePixelFormat::Rgba8888,
            bc7_rdo_lambda: 0.0,
            bc7_rdo_lookback_blocks: crate::bc7::DEFAULT_BC7_RDO_LOOKBACK_BLOCKS,
            bc7_lossy: crate::bc7_lossy::Bc7LossyLevel::Lossless,
            bc7_quality: MOBILE_ANIM_BC7_QUALITY,
            upscale_passes: Vec::new(),
            upscale_profile: None,
            frame_filters_path: None,
            stride_cache_path: None,
            prescale: Default::default(),
        };
        let mut records = vec![MobileAnimCcFrameRecord {
            animation_index: 0,
            frame_index: 0,
            page_index: MISSING_PAGE_INDEX,
            page_frame_index: MISSING_PAGE_FRAME_INDEX,
            x: 0,
            y: 0,
            width: 5,
            height: 5,
            center_x: 0,
            center_y: 0,
        }];

        let pages = pack_frames_into_pages(vec![frame(0, 5, 5)], &mut records, &options).unwrap();

        assert_eq!(pages.len(), 1);
        let page = &pages[0];
        assert_eq!(page.record.used_width, 16);
        assert_eq!(page.record.used_height, 16);
        let placed = records[0];
        let right_gutter = ((placed.y as u32 * page.record.used_width
            + placed.x as u32
            + placed.width as u32)
            * 4) as usize;
        let left_gutter = ((placed.y as u32 * page.record.used_width + placed.x as u32 - 1) * 4) as usize;
        assert_eq!(&page.pixels[right_gutter..right_gutter + 4], &[255, 255, 255, 255]);
        assert_eq!(&page.pixels[left_gutter..left_gutter + 4], &[255, 255, 255, 255]);
    }

    #[test]
    fn transparent_trim_updates_frame_bounds_and_centers() {
        let options = MobileAnimCcAtlasOptions {
            atlas_width: 16,
            atlas_height: 16,
            gutter: 0,
            compression: CompressionFlag::None,
            pixel_format: PagePixelFormat::Rgba8888,
            bc7_rdo_lambda: 0.0,
            bc7_rdo_lookback_blocks: crate::bc7::DEFAULT_BC7_RDO_LOOKBACK_BLOCKS,
            bc7_lossy: crate::bc7_lossy::Bc7LossyLevel::Lossless,
            bc7_quality: MOBILE_ANIM_BC7_QUALITY,
            upscale_passes: Vec::new(),
            upscale_profile: None,
            frame_filters_path: None,
            stride_cache_path: None,
            prescale: Default::default(),
        };
        let mut records = vec![MobileAnimCcFrameRecord {
            animation_index: 0,
            frame_index: 0,
            page_index: MISSING_PAGE_INDEX,
            page_frame_index: MISSING_PAGE_FRAME_INDEX,
            x: 0,
            y: 0,
            width: 6,
            height: 6,
            center_x: 4,
            center_y: 5,
        }];

        let pages = pack_frames_into_pages(vec![sparse_frame(0)], &mut records, &options).unwrap();

        assert_eq!(pages.len(), 1);
        assert_eq!(records[0].width, 3);
        assert_eq!(records[0].height, 3);
        assert_eq!(records[0].center_x, 3);
        assert_eq!(records[0].center_y, 6, "one row trimmed from the bottom");
        assert_eq!(pages[0].record.used_width % 4, 0);
        assert_eq!(pages[0].record.used_height % 4, 0);
    }

    #[test]
    fn packer_uses_smallest_effective_bucket() {
        let options = MobileAnimCcAtlasOptions {
            atlas_width: 2048,
            atlas_height: 2048,
            gutter: 4,
            compression: CompressionFlag::None,
            pixel_format: PagePixelFormat::Rgba8888,
            bc7_rdo_lambda: 0.0,
            bc7_rdo_lookback_blocks: crate::bc7::DEFAULT_BC7_RDO_LOOKBACK_BLOCKS,
            bc7_lossy: crate::bc7_lossy::Bc7LossyLevel::Lossless,
            bc7_quality: MOBILE_ANIM_BC7_QUALITY,
            upscale_passes: Vec::new(),
            upscale_profile: None,
            frame_filters_path: None,
            stride_cache_path: None,
            prescale: Default::default(),
        };
        let mut records = vec![MobileAnimCcFrameRecord {
            animation_index: 0,
            frame_index: 0,
            page_index: MISSING_PAGE_INDEX,
            page_frame_index: MISSING_PAGE_FRAME_INDEX,
            x: 0,
            y: 0,
            width: 16,
            height: 16,
            center_x: 0,
            center_y: 0,
        }];

        let pages = pack_frames_into_pages(vec![frame(0, 16, 16)], &mut records, &options).unwrap();

        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0].record.atlas_width, 512);
        assert_eq!(pages[0].record.atlas_height, 512);
    }

    #[test]
    fn packer_skips_buckets_that_cannot_fit_candidate_frame() {
        let options = MobileAnimCcAtlasOptions {
            atlas_width: 2048,
            atlas_height: 2048,
            gutter: 4,
            compression: CompressionFlag::None,
            pixel_format: PagePixelFormat::Rgba8888,
            bc7_rdo_lambda: 0.0,
            bc7_rdo_lookback_blocks: crate::bc7::DEFAULT_BC7_RDO_LOOKBACK_BLOCKS,
            bc7_lossy: crate::bc7_lossy::Bc7LossyLevel::Lossless,
            bc7_quality: MOBILE_ANIM_BC7_QUALITY,
            upscale_passes: Vec::new(),
            upscale_profile: None,
            frame_filters_path: None,
            stride_cache_path: None,
            prescale: Default::default(),
        };
        let mut records = vec![MobileAnimCcFrameRecord {
            animation_index: 0,
            frame_index: 0,
            page_index: MISSING_PAGE_INDEX,
            page_frame_index: MISSING_PAGE_FRAME_INDEX,
            x: 0,
            y: 0,
            width: 768,
            height: 768,
            center_x: 0,
            center_y: 0,
        }];

        let pages = pack_frames_into_pages(vec![frame(0, 768, 768)], &mut records, &options).unwrap();

        assert_eq!(pages.len(), 1);
        assert!(pages[0].record.atlas_width >= 1024);
        assert!(pages[0].record.atlas_height >= 1024);
        assert_eq!(records[0].page_index, 0);
    }

    #[test]
    fn serialized_package_roundtrips_through_reader() {
        const ROUNDTRIP_FPS: f32 = 12.5;
        let options = MobileAnimCcAtlasOptions {
            atlas_width: 16,
            atlas_height: 16,
            gutter: 4,
            compression: CompressionFlag::ZstdNoDict,
            pixel_format: PagePixelFormat::Rgba8888,
            bc7_rdo_lambda: 0.0,
            bc7_rdo_lookback_blocks: crate::bc7::DEFAULT_BC7_RDO_LOOKBACK_BLOCKS,
            bc7_lossy: crate::bc7_lossy::Bc7LossyLevel::Lossless,
            bc7_quality: MOBILE_ANIM_BC7_QUALITY,
            upscale_passes: Vec::new(),
            upscale_profile: None,
            frame_filters_path: None,
            stride_cache_path: None,
            prescale: Default::default(),
        };
        let mut frame_records = vec![MobileAnimCcFrameRecord {
            animation_index: 0,
            frame_index: 0,
            page_index: MISSING_PAGE_INDEX,
            page_frame_index: MISSING_PAGE_FRAME_INDEX,
            x: 0,
            y: 0,
            width: 4,
            height: 4,
            center_x: 2,
            center_y: -1,
        }];
        let pages = pack_frames_into_pages(vec![frame(0, 4, 4)], &mut frame_records, &options).unwrap();
        let animations = vec![MobileAnimCcAnimationRecord {
            body_id: 1,
            action_id: 2,
            direction: 3,
            file_index: 0,
            source_index: 13,
            frame_start: 0,
            frame_count: 1,
            flags: MOBILE_ANIM_CC_FLAG_UOP_SOURCE,
            fps: ROUNDTRIP_FPS,
        }];
        let page_manifest = serialize_page_manifest(&pages, &options).unwrap();
        let animation_manifest = serialize_animation_manifest(&animations).unwrap();
        let frame_manifest = serialize_frame_manifest(&frame_records).unwrap();
        let stand_walk_run = [4, 0, 2];
        let body_table = ClassicBodyTable {
            bodies: vec![MobileAnimCcBodyRecord {
                body_id: 7,
                frames_body_id: 8,
                file_index: 2,
                flags: 0,
                group_type: MOB_TYPE_GROUP_HUMAN,
                mount_height: -1,
                mob_type_flags: 0x8000_0001,
                hue: 9,
                move_action_set: 0,
                movement_actions: [stand_walk_run, [25, 23, 24]],
            }],
            move_action_sets: vec![[[NO_MOVE_ACTION; MOVE_ACTION_MOVEMENT_COUNT], stand_walk_run, stand_walk_run]],
        };
        let body_table_manifest = serialize_body_table(&body_table).unwrap();
        let page_path = page_entry_path(0, PagePixelFormat::Rgba8888);
        let stored_page = pages[0].pixels.clone();

        let mut builder = UddpBuilder::new(LookupMode::VirtualPathHash);
        for (path, data, data_type) in [
            (PAGE_MANIFEST_ENTRY_PATH, page_manifest.as_slice(), DataType::Metadata),
            (ANIMATION_MANIFEST_ENTRY_PATH, animation_manifest.as_slice(), DataType::Metadata),
            (FRAME_MANIFEST_ENTRY_PATH, frame_manifest.as_slice(), DataType::Metadata),
            (BODY_TABLE_ENTRY_PATH, body_table_manifest.as_slice(), DataType::Metadata),
            (page_path.as_str(), stored_page.as_slice(), DataType::Texture),
        ] {
            builder.add_file(AddFileRequest {
                data_type: data_type as u8,
                compression: CompressionFlag::ZstdNoDict,
                width: 0,
                height: 0,
                virtual_path: Some(path),
                path_hash64: None,
                id: None,
                data,
            }).unwrap();
        }

        let package = MobileAnimCcPackage::from_uddp_package(
            UddpReader::open(builder.build().unwrap()).unwrap(),
        ).unwrap();

        assert_eq!(package.pages().len(), 1);
        assert_eq!(package.animation(1, 2, 3).unwrap().source_index, 13);
        assert_eq!(package.animation(1, 2, 3).unwrap().fps, ROUNDTRIP_FPS);
        assert_eq!(package.animation_frames(package.animation(1, 2, 3).unwrap())[0].center_y, -1);
        assert_eq!(package.bodies(), body_table.bodies);
        assert_eq!(package.move_action_sets(), body_table.move_action_sets);
        assert_eq!(package.read_page_bytes(0).unwrap().len(), stored_page.len());
    }

    /// The clips of a BC7 package hand on the same stored frames from pages in the field split (codecs 4 and 5),
    /// whose clips join only their blocks, as from plain Zstd pages.
    #[test]
    fn split_pages_hand_on_the_frames_of_plain_pages() {
        use udd_assets::animation::mobile_strides::MobileAnimClips;
        const ATLAS_SIDE: u32 = 64;
        const DIRECTIONS: u8 = 5;
        const FRAMES_PER_CLIP: u16 = 3;
        const DISTINCT_BLOCKS: usize = 32;
        const TEST_ZSTD_LEVEL: i32 = 3;
        const SIZES: [(u16, u16); 5] = [(5, 7), (12, 9), (4, 4), (16, 13), (3, 10)];
        let options = MobileAnimCcAtlasOptions {
            atlas_width: ATLAS_SIDE,
            atlas_height: ATLAS_SIDE,
            gutter: 0,
            compression: CompressionFlag::None,
            pixel_format: PagePixelFormat::Bc7,
            ..Default::default()
        };
        let mut frames = Vec::new();
        let mut frame_records = Vec::new();
        let mut animations = Vec::new();
        for direction in 0..DIRECTIONS {
            animations.push(MobileAnimCcAnimationRecord {
                body_id: 1, action_id: 2, direction, file_index: 0, source_index: u32::from(direction),
                frame_start: frame_records.len() as u32, frame_count: FRAMES_PER_CLIP, flags: 0, fps: 0.0,
            });
            for frame_index in 0..FRAMES_PER_CLIP {
                let global = frame_records.len();
                let (width, height) = SIZES[global % SIZES.len()];
                frames.push(frame(global as u32, width, height));
                frame_records.push(MobileAnimCcFrameRecord {
                    animation_index: u32::from(direction), frame_index, page_index: MISSING_PAGE_INDEX,
                    page_frame_index: MISSING_PAGE_FRAME_INDEX, x: 0, y: 0, width, height, center_x: 1,
                    center_y: 2,
                });
            }
        }
        let pages = pack_frames_into_pages(frames, &mut frame_records, &options).unwrap();
        // Blocks of every BC7 mode (and the reserved one) in place of an encode: the clips hand on blocks as stored.
        let mut state = 0x2545_F491u32;
        let distinct: Vec<u8> = (0..DISTINCT_BLOCKS * 16).map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        }).collect();
        let atlas_blocks = (ATLAS_SIDE / 4 * (ATLAS_SIDE / 4)) as usize;
        let page_blocks = |page: u32| -> Vec<u8> {
            (0..atlas_blocks).flat_map(|block| {
                let at = (block * 7 + page as usize) % DISTINCT_BLOCKS * 16;
                distinct[at..at + 16].to_vec()
            }).collect()
        };
        let manifests = [
            (PAGE_MANIFEST_ENTRY_PATH, serialize_page_manifest(&pages, &options).unwrap()),
            (ANIMATION_MANIFEST_ENTRY_PATH, serialize_animation_manifest(&animations).unwrap()),
            (FRAME_MANIFEST_ENTRY_PATH, serialize_frame_manifest(&frame_records).unwrap()),
            (BODY_TABLE_ENTRY_PATH, body_table_of(&animations)),
        ];
        let package = |compression: CompressionFlag, codec: udd_container::Codec| {
            let mut builder = UddpBuilder::new(LookupMode::VirtualPathHash);
            for (path, data) in &manifests {
                builder.add_file(AddFileRequest { data_type: DataType::Metadata as u8,
                    compression: CompressionFlag::ZstdNoDict, width: 0, height: 0, virtual_path: Some(path),
                    path_hash64: None, id: None, data }).unwrap();
            }
            for page in &pages {
                let index = page.record.page_index;
                builder.add_owned_file(AddOwnedFileRequest { data_type: DataType::Texture as u8, compression,
                    width: 0, height: 0, virtual_path: Some(page_entry_path(index, PagePixelFormat::Bc7)),
                    path_hash64: None, id: None, data: page_blocks(index) }).unwrap();
            }
            let reader = UddpReader::open(builder.build().unwrap()).unwrap();
            let page_path = udd_container::xxh64_virtual_path(&page_entry_path(0, PagePixelFormat::Bc7));
            let record = reader.records().into_iter()
                .find(|record| record.key == udd_container::FileKey::PathHash(page_path)).unwrap();
            assert_eq!(udd_container::unpack_codec(record.locator.meta32), codec, "the page must shrink");
            MobileAnimCcPackage::from_uddp_package(reader).unwrap()
        };
        let plain = package(CompressionFlag::ZstdNoDictLevel(TEST_ZSTD_LEVEL), udd_container::Codec::ZstdNoDict);
        let clips = |package: &MobileAnimCcPackage| -> Vec<_> {
            (0..u8::MAX).map(|direction| package.stored_clip(1, 2, direction).unwrap()).collect()
        };
        let expected = clips(&plain);
        let frames = expected.iter().flatten().map(|clip| clip.frames.len()).sum::<usize>();
        assert!(frames >= (usize::from(DIRECTIONS) * FRAMES_PER_CLIP as usize), "{frames} frames");
        for (compression, codec) in [
            (CompressionFlag::Bc7FieldsZstdLevel(TEST_ZSTD_LEVEL), udd_container::Codec::Bc7FieldsZstd),
            (CompressionFlag::Bc7FieldsLz4Hc, udd_container::Codec::Bc7FieldsLz4Hc),
        ] {
            let split = package(compression, codec);
            assert_eq!(clips(&split), expected, "{codec:?}");
            // A frame read alone, outside a clip, too.
            for frame in plain.frames() {
                assert_eq!(split.read_frame_stored(frame).unwrap(), plain.read_frame_stored(frame).unwrap());
            }
        }
    }

    /// The body table of `animations` without `Body.def`, `Bodyconv.def` or `mobtypes.txt`: each body draws its own.
    fn body_table_of(animations: &[MobileAnimCcAnimationRecord]) -> Vec<u8> {
        let tables = ClassicBodyTables { body_resolve: &[], body_types: &[] };
        serialize_body_table(&resolve_classic_bodies(tables, animations).unwrap()).unwrap()
    }

    /// A package of one UOP body's one frame ([`sparse_frame`], stored cropped to its opaque texels), written to `path`.
    fn write_one_frame_package(path: &Path) {
        let options = MobileAnimCcAtlasOptions {
            atlas_width: 64,
            atlas_height: 64,
            gutter: 0,
            compression: CompressionFlag::None,
            pixel_format: PagePixelFormat::Rgba8888,
            ..Default::default()
        };
        let mut frame_records = vec![MobileAnimCcFrameRecord {
            animation_index: 0, frame_index: 0, page_index: MISSING_PAGE_INDEX,
            page_frame_index: MISSING_PAGE_FRAME_INDEX, x: 0, y: 0, width: 6, height: 6, center_x: 2, center_y: 3,
        }];
        let pages = pack_frames_into_pages(vec![sparse_frame(0)], &mut frame_records, &options).unwrap();
        let animations = vec![MobileAnimCcAnimationRecord {
            body_id: 1, action_id: 2, direction: 3, file_index: 0, source_index: 13, frame_start: 0, frame_count: 1,
            flags: MOBILE_ANIM_CC_FLAG_UOP_SOURCE, fps: 0.0,
        }];
        let mut builder = UddpBuilder::new(LookupMode::VirtualPathHash);
        let page_path = page_entry_path(0, PagePixelFormat::Rgba8888);
        let grey_mask_path = grey_mask_entry_path(0);
        for (path, data, data_type) in [
            (PAGE_MANIFEST_ENTRY_PATH, serialize_page_manifest(&pages, &options).unwrap(), DataType::Metadata),
            (ANIMATION_MANIFEST_ENTRY_PATH, serialize_animation_manifest(&animations).unwrap(), DataType::Metadata),
            (FRAME_MANIFEST_ENTRY_PATH, serialize_frame_manifest(&frame_records).unwrap(), DataType::Metadata),
            (BODY_TABLE_ENTRY_PATH, body_table_of(&animations), DataType::Metadata),
            (page_path.as_str(), pages[0].pixels.clone(), DataType::Texture),
            (grey_mask_path.as_str(), pages[0].grey_masks.clone(), DataType::Metadata),
        ] {
            builder.add_file(AddFileRequest { data_type: data_type as u8, compression: CompressionFlag::None,
                width: 0, height: 0, virtual_path: Some(path), path_hash64: None, id: None, data: &data }).unwrap();
        }
        std::fs::write(path, builder.build().unwrap()).unwrap();
    }

    #[test]
    #[ignore = "requires a GPU adapter; run explicitly for prescale changes"]
    fn prescaled_frames_are_the_upscale_of_the_stored_frames_and_go_when_none_is_chosen() {
        use udd_assets::animation::mobile_strides::{MobileAnimClips, StoredFramePixels};
        use uot_gpu_compute::frame_upscales::{upscale_workspace_canvas, FrameUpscaler};
        let dir = temp_dir("prescale");
        let path = dir.join("mobile_anim_cc.uddp");
        write_one_frame_package(&path);
        let (width, height) = {
            let package = MobileAnimCcPackage::load(&path).unwrap();
            (package.frames()[0].width, package.frames()[0].height)
        };
        let side = width.max(height);
        let encoding = PrescaleEncoding { compression: CompressionFlag::ZstdNoDict, bc7_rdo_lambda: 0.0,
            bc7_rdo_lookback_blocks: crate::bc7::DEFAULT_BC7_RDO_LOOKBACK_BLOCKS };
        let chosen = PrescaleOptions { enabled: true, max_side: Some(side), table_path: None };
        let summary = prescale_package(&path, &path, &chosen, &encoding, true).unwrap();
        assert_eq!((summary.frame_sets, summary.frames, summary.pages), (1, 1, 1));
        assert_eq!(summary.comparison.unwrap().canvas_differing, 0, "one frame: its canvas is its clip's");

        let package = MobileAnimCcPackage::load(&path).unwrap();
        let stored = package.read_frame_rgba(&package.frames()[0]).unwrap();
        let frame = uot_gpu_compute::strides::StrideFrame { width, height, anchor_x: 0, anchor_y: 0, rgba: &stored };
        let canvas = upscale_workspace_canvas(u32::from(width), u32::from(height));
        let expected = FrameUpscaler::new(u32::from(side)).unwrap().upscale_on(&frame, true, canvas).unwrap();
        assert_eq!(package.read_upscaled_frame_rgba(0).unwrap().unwrap(), expected.rgba);
        // The server direction drawing the stored one unmirrored.
        let direction = (0..u8::MAX).find(|&direction| {
            package.stored_clip(1, 2, direction).unwrap().is_some_and(|clip| !clip.mirrored)
        }).expect("a direction draws the stored one");
        let clip = package.upscaled_stored_clip(1, 2, direction).unwrap().expect("the clip has its 2x frames");
        let one_x = package.stored_clip(1, 2, direction).unwrap().unwrap();
        assert_eq!((u32::from(clip.frames[0].width), u32::from(clip.frames[0].height)),
            (expected.width, expected.height));
        assert_eq!(clip.frames[0].anchor_x, (one_x.frames[0].anchor_x + 2) * 2);
        assert!(matches!(&clip.frames[0].pixels, StoredFramePixels::Rgba8(pixels) if *pixels == expected.rgba));
        drop(package);

        let none = PrescaleOptions { enabled: true, max_side: Some(side - 1), table_path: None };
        let summary = prescale_package(&path, &path, &none, &encoding, false).unwrap();
        assert_eq!(summary.frames, 0);
        let package = MobileAnimCcPackage::load(&path).unwrap();
        assert!(package.upscaled_frames().is_none());
        assert!(package.read_page_grey_masks(0).unwrap().is_some(), "both rewrites keep the grey masks");
        assert!(!package.has_upscaled_clip(1, 2, direction));
        drop(package);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn streaming_packer_writes_package_pages_without_retaining_page_pixels() {
        let options = MobileAnimCcAtlasOptions {
            atlas_width: 16,
            atlas_height: 16,
            gutter: 4,
            compression: CompressionFlag::ZstdNoDict,
            pixel_format: PagePixelFormat::Rgba8888,
            bc7_rdo_lambda: 0.0,
            bc7_rdo_lookback_blocks: crate::bc7::DEFAULT_BC7_RDO_LOOKBACK_BLOCKS,
            bc7_lossy: crate::bc7_lossy::Bc7LossyLevel::Lossless,
            bc7_quality: MOBILE_ANIM_BC7_QUALITY,
            upscale_passes: Vec::new(),
            upscale_profile: None,
            frame_filters_path: None,
            stride_cache_path: None,
            prescale: Default::default(),
        };
        let mut frame_records = vec![MobileAnimCcFrameRecord {
            animation_index: 0,
            frame_index: 0,
            page_index: MISSING_PAGE_INDEX,
            page_frame_index: MISSING_PAGE_FRAME_INDEX,
            x: 0,
            y: 0,
            width: 4,
            height: 4,
            center_x: 0,
            center_y: 0,
        }];
        let animations = vec![MobileAnimCcAnimationRecord {
            body_id: 1,
            action_id: 0,
            direction: 0,
            file_index: 0,
            source_index: 0,
            frame_start: 0,
            frame_count: 1,
            flags: 0,
            fps: NO_SEQUENCE_FPS,
        }];

        let mut builder = UddpBuilder::new(LookupMode::VirtualPathHash);
        let packed_pages =
            pack_frames_into_package(&mut builder, vec![frame(0, 4, 4)], &mut frame_records, &options).unwrap();
        let page_manifest = serialize_page_record_manifest(&packed_pages.records, &options).unwrap();
        let animation_manifest = serialize_animation_manifest(&animations).unwrap();
        let frame_manifest = serialize_frame_manifest(&frame_records).unwrap();
        let body_table_manifest = body_table_of(&animations);

        for (path, data) in [
            (PAGE_MANIFEST_ENTRY_PATH, page_manifest.as_slice()),
            (ANIMATION_MANIFEST_ENTRY_PATH, animation_manifest.as_slice()),
            (FRAME_MANIFEST_ENTRY_PATH, frame_manifest.as_slice()),
            (BODY_TABLE_ENTRY_PATH, body_table_manifest.as_slice()),
        ] {
            builder.add_file(AddFileRequest {
                data_type: DataType::Metadata as u8,
                compression: CompressionFlag::ZstdNoDict,
                width: 0,
                height: 0,
                virtual_path: Some(path),
                path_hash64: None,
                id: None,
                data,
            }).unwrap();
        }

        let package = MobileAnimCcPackage::from_uddp_package(
            UddpReader::open(builder.build().unwrap()).unwrap(),
        ).unwrap();

        assert_eq!(packed_pages.records.len(), 1);
        assert_eq!(package.pages().len(), 1);
        assert_eq!(package.animation(1, 0, 0).unwrap().frame_count, 1);
        let page = package.pages()[0];
        assert_eq!(
            package.read_page_bytes(0).unwrap().len(),
            page.used_width as usize * page.used_height as usize * 4
        );
        assert_eq!(package.read_page_grey_masks(0).unwrap().expect("the page has its masks").len(), 1);
    }

    #[test]
    fn mobtypes_parser_normalizes_known_types_and_flags() {
        let records = parse_mobtypes_txt(
            "
            # comment
            7 human 00000001
            8 monster 0x00000002 # trailing comment
            invalid animal 00000004
            ",
        )
        .unwrap();

        assert_eq!(records.len(), 2);
        let no_move_actions = [[NO_MOVE_ACTION; MOVE_ACTION_MOVEMENT_COUNT]; MOVE_ACTION_GROUP_COUNT];
        assert_eq!(records[0], ClassicMobTypeRow {
            body_id: 7,
            group_type: 3,
            flags: 0x8000_0001,
            move_actions: no_move_actions,
        });
        assert_eq!(records[1], ClassicMobTypeRow {
            body_id: 8,
            group_type: 0,
            flags: 0x8000_0002,
            move_actions: no_move_actions,
        });
    }

    #[test]
    fn uop_flagged_rows_take_the_move_actions_of_their_sequence() {
        use uocf::animation_sequence::{ActionGroup, MoveActions, GROUP_PEACE, MOVE_STAND, MOVE_WALK};
        let (uop_body, mul_body, sequenceless_uop_body) = (714, 1, 667);
        let (stand, walk) = (1, 0);
        let peace = ActionGroup {
            parent: None,
            default_action: stand,
            transitions: BTreeMap::new(),
            moves: BTreeMap::from([
                (MOVE_STAND, MoveActions { action: stand, alternate: stand }),
                (MOVE_WALK, MoveActions { action: walk, alternate: walk }),
            ]),
            typed: BTreeMap::new(),
        };
        let sequence = AnimationSequence {
            stored_id: u32::from(uop_body),
            offsets: Default::default(),
            extra_offsets: Default::default(),
            actions: BTreeMap::new(),
            groups: BTreeMap::from([(GROUP_PEACE, peace)]),
            repeated_actions: Vec::new(),
        };
        let sequences = [uop_body, mul_body]
            .map(|body| (u32::from(body), sequence.clone()))
            .into_iter()
            .collect::<BTreeMap<_, _>>();
        let mut records = parse_mobtypes_txt(&format!(
            "{uop_body} monster 10000\n{mul_body} monster 0\n{sequenceless_uop_body} human 10000\n"
        ))
        .unwrap();
        fill_uop_move_actions(&mut records, &sequences).unwrap();

        let no_group = [NO_MOVE_ACTION; MOVE_ACTION_MOVEMENT_COUNT];
        let record = |body: u16| records.iter().find(|record| record.body_id == body).unwrap().move_actions;
        // Run takes the default action of the group.
        assert_eq!(record(uop_body), [no_group, [stand as u16, walk as u16, stand as u16], no_group]);
        assert_eq!(record(mul_body), [no_group; MOVE_ACTION_GROUP_COUNT]);
        assert_eq!(record(sequenceless_uop_body), [no_group; MOVE_ACTION_GROUP_COUNT]);
    }

    #[test]
    fn uop_animations_of_uop_flagged_bodies_take_their_sequence_fps() {
        use uocf::animation_sequence::SequenceAction;
        const WALK_FPS: f32 = 12.0;
        let (uop_body, unflagged_body, sequenceless_uop_body) = (826u16, 2u16, 667u16);
        let (walk, run_alias_of_walk, missing) = (22u16, 24u16, 30u16);
        let action = |alias: Option<u32>, fps: f32| SequenceAction {
            frame_count: if alias.is_none() { 1 } else { 0 },
            alias,
            fps,
            offsets: Default::default(),
            extra_offsets: Default::default(),
            frame_effects: BTreeMap::new(),
            skipped_frames: Default::default(),
            base_frame: 0,
            kr_extra: None,
        };
        let sequence = AnimationSequence {
            stored_id: u32::from(uop_body),
            offsets: Default::default(),
            extra_offsets: Default::default(),
            actions: BTreeMap::from([
                (u32::from(walk), action(None, WALK_FPS)),
                (u32::from(run_alias_of_walk), action(Some(u32::from(walk)), 0.0)),
            ]),
            groups: BTreeMap::new(),
            repeated_actions: Vec::new(),
        };
        let sequences = [uop_body, unflagged_body]
            .map(|body| (u32::from(body), sequence.clone()))
            .into_iter()
            .collect::<BTreeMap<_, _>>();
        let body_types = parse_mobtypes_txt(&format!(
            "{uop_body} monster 10000\n{unflagged_body} monster 0\n{sequenceless_uop_body} human 10000\n"
        ))
        .unwrap();
        let record = |body_id: u16, action_id: u16, flags: u16| MobileAnimCcAnimationRecord {
            body_id,
            action_id,
            direction: 0,
            file_index: 0,
            source_index: 0,
            frame_start: 0,
            frame_count: 1,
            flags,
            fps: NO_SEQUENCE_FPS,
        };
        let uop = MOBILE_ANIM_CC_FLAG_UOP_SOURCE;
        let mut animations = vec![
            record(uop_body, walk, uop),
            record(uop_body, run_alias_of_walk, uop),
            // A missing action resolves to the lowest plain one, as in the client.
            record(uop_body, missing, uop),
            record(uop_body, walk, 0),
            record(unflagged_body, walk, uop),
            record(sequenceless_uop_body, walk, uop),
        ];

        fill_uop_animation_fps(&mut animations, &body_types, &sequences);

        let fps = animations.iter().map(|animation| animation.fps).collect::<Vec<_>>();
        assert_eq!(fps, [WALK_FPS, WALK_FPS, WALK_FPS, NO_SEQUENCE_FPS, NO_SEQUENCE_FPS, NO_SEQUENCE_FPS]);
    }

    #[test]
    fn body_resolve_records_merge_body_def_and_bodyconv_def() {
        let dir = temp_dir("body_resolve");
        std::fs::write(dir.join("Body.def"), "7 {8} 9\n10 {11} 12\n").unwrap();
        std::fs::write(dir.join("Bodyconv.def"), "7 20\n8 21\n").unwrap();

        let records = build_body_resolve_records(&dir).unwrap();

        assert_eq!(records.len(), 3);
        assert_eq!(records[0], ClassicBodyResolveRow {
            body_id: 7,
            resolved_body_id: 20,
            hue: 9,
            file_index: 1,
            mount_height: 0,
            flags: BODY_RESOLVE_FLAG_BODY_DEF | BODY_RESOLVE_FLAG_BODYCONV_DEF,
        });
        assert_eq!(records[1], ClassicBodyResolveRow {
            body_id: 8,
            resolved_body_id: 21,
            hue: 0,
            file_index: 1,
            mount_height: 0,
            flags: BODY_RESOLVE_FLAG_BODYCONV_DEF,
        });
        assert_eq!(records[2], ClassicBodyResolveRow {
            body_id: 10,
            resolved_body_id: 11,
            hue: 12,
            file_index: 0,
            mount_height: 0,
            flags: BODY_RESOLVE_FLAG_BODY_DEF,
        });
        std::fs::remove_dir_all(dir).ok();
    }
}
