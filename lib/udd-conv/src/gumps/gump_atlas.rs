use byteorder::{LittleEndian, WriteBytesExt};
use color_eyre::eyre;
use guillotiere::{size2, AtlasAllocator};
use crate::progress::{ProgressBar, ProgressStyle};
use udd_container::{AddFileRequest, AddOwnedFileRequest, CompressionFlag, DataType, UddpBuilder};

use crate::package_progress::{check_cancelled, AssetTaskProgress, AssetTaskProgressStage};
use crate::page_compression::{atlas_page_compression, LOSSLESS_PAGE_COMPRESSION};
use udd_assets::tex_art_cc::PagePixelFormat;
use crate::rgba_bounds::nonzero_alpha_bounds;
use crate::tex_art_cc::crop_rgba_page;
use crate::{merge_unplaced_tiles, resolve_packing_axis, AtlasPackingMode};

/// The atlas ids, magics and the version of the atlas manifests, which every package carries, are the reader's.
pub use udd_assets::gumps::{
    GUMP_ATLAS_METADATA_VERSION, GUMP_ATLAS_PAGE_ID_BASE, GUMP_ATLAS_PAGE_MANIFEST_ID, GUMP_ATLAS_PAGE_MANIFEST_MAGIC,
    GUMP_ATLAS_SLOT_MANIFEST_ID, GUMP_ATLAS_SLOT_MANIFEST_MAGIC,
};
/// `magic, u32 version, u32 atlas width, u32 atlas height, u32 gutter, u32 count` before a manifest's records.
const GUMP_ATLAS_MANIFEST_HEADER_BYTES: usize = GUMP_ATLAS_PAGE_MANIFEST_MAGIC.len() + 5 * size_of::<u32>();
/// `u32 page index, u32 gump count, u32 used width, u32 used height`.
const GUMP_ATLAS_PAGE_RECORD_BYTES: usize = 4 * size_of::<u32>();
/// `u32 gump id, u32 page index`, then `u16 page gump index, x, y, width, height, upscale factor, offset x, offset y,
/// canvas width, canvas height`.
const GUMP_ATLAS_SLOT_RECORD_BYTES: usize = 2 * size_of::<u32>() + 10 * size_of::<u16>();
/// The bytes of one RGBA8888 texel.
const RGBA_BYTES: usize = 4;

pub const DEFAULT_GUMP_ATLAS_WIDTH: u32 = 2048;
pub const DEFAULT_GUMP_ATLAS_HEIGHT: u32 = 2048;
pub const DEFAULT_GUMP_ATLAS_GUTTER: u16 = 1;
/// The page and slot records are not images, so they never follow the pages into an image codec.
const GUMP_ATLAS_MANIFEST_COMPRESSION: CompressionFlag = CompressionFlag::ZstdNoDict;

pub const PAPERDOLL_EQUIPMENT_GUMP_ID_START: u32 = 50_001;
pub const PAPERDOLL_EQUIPMENT_GUMP_ID_END: u32 = 69_999;

#[derive(Debug, Clone, Copy)]
pub struct GumpAtlasOptions {
    pub atlas_width: u32,
    pub atlas_height: u32,
    pub gutter: u16,
    pub compression: CompressionFlag,
}

impl Default for GumpAtlasOptions {
    fn default() -> Self {
        Self {
            atlas_width: DEFAULT_GUMP_ATLAS_WIDTH,
            atlas_height: DEFAULT_GUMP_ATLAS_HEIGHT,
            gutter: DEFAULT_GUMP_ATLAS_GUTTER,
            compression: LOSSLESS_PAGE_COMPRESSION,
        }
    }
}

/// A whole gump: `width` x `height` physical texels, `upscale_factor` times its logical size.
#[derive(Debug, Clone)]
pub struct DecodedGump {
    pub gump_id: u32,
    pub width: u16,
    pub height: u16,
    pub upscale_factor: u16,
    pub rgba: Vec<u8>,
}

/// A paperdoll gump trimmed to its drawn texels ([`trim_to_drawn_texels`]), as an atlas page stores it.
#[derive(Debug, Clone)]
struct TrimmedGump {
    gump_id: u32,
    /// The stored texels, in physical texels.
    width: u16,
    height: u16,
    upscale_factor: u16,
    /// Where the stored texels start in the original canvas, in logical texels.
    offset_x: u16,
    offset_y: u16,
    /// The original canvas, in logical texels.
    canvas_width: u16,
    canvas_height: u16,
    rgba: Vec<u8>,
}

#[derive(Debug, Clone, Copy)]
pub struct GumpAtlasPageRecord {
    pub page_index: u32,
    pub gump_count: u32,
    pub used_width: u32,
    pub used_height: u32,
}

/// Where a paperdoll gump's stored texels sit on an atlas page, and where they go back in its original canvas
/// (`udd_assets::gumps::GumpAtlasSlotRecord`).
#[derive(Debug, Clone, Copy)]
pub struct GumpAtlasSlotRecord {
    pub gump_id: u32,
    pub page_index: u32,
    pub page_gump_index: u16,
    /// The stored texels on the page, in physical texels.
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
    pub upscale_factor: u16,
    /// Where the stored texels start in the original canvas, in logical texels.
    pub offset_x: u16,
    pub offset_y: u16,
    /// The original canvas, in logical texels.
    pub canvas_width: u16,
    pub canvas_height: u16,
}

#[derive(Debug, Clone, Copy)]
struct PlacedGump {
    gump_id: u32,
    page_gump_index: u16,
    x: u16,
    y: u16,
    width: u16,
    height: u16,
    upscale_factor: u16,
    offset_x: u16,
    offset_y: u16,
    canvas_width: u16,
    canvas_height: u16,
}

#[derive(Debug, Clone)]
struct BuiltGumpAtlasPage {
    record: GumpAtlasPageRecord,
    pixels: Vec<u8>,
    placed_gumps: Vec<PlacedGump>,
}

pub fn is_paperdoll_equipment_gump_id(gump_id: u32) -> bool {
    (PAPERDOLL_EQUIPMENT_GUMP_ID_START..=PAPERDOLL_EQUIPMENT_GUMP_ID_END).contains(&gump_id)
}

/// Adds the paperdoll gumps' atlas pages and the page and slot manifests, which every gump package carries even with
/// no paperdoll gump: their version covers the single gumps' payload too. Each gump is stored trimmed to its drawn
/// texels ([`trim_to_drawn_texels`]), its slot record saying where they go back in its original canvas.
pub fn add_gump_atlas_files(
    builder: &mut UddpBuilder,
    gumps: Vec<DecodedGump>,
    options: &GumpAtlasOptions,
) -> eyre::Result<u32> {
    add_gump_atlas_files_with_progress(builder, gumps, options, &|_| {})
}

/// [`add_gump_atlas_files`], reporting the gumps placed on atlas pages as [`AssetTaskProgressStage::PackingAtlas`].
pub fn add_gump_atlas_files_with_progress(
    builder: &mut UddpBuilder,
    gumps: Vec<DecodedGump>,
    options: &GumpAtlasOptions,
    task_progress: &(impl Fn(AssetTaskProgress) + Sync),
) -> eyre::Result<u32> {
    add_gump_atlas_files_with_control(builder, gumps, options, task_progress, &|| false)
}

pub(super) fn add_gump_atlas_files_with_control(
    builder: &mut UddpBuilder,
    gumps: Vec<DecodedGump>,
    options: &GumpAtlasOptions,
    task_progress: &(impl Fn(AssetTaskProgress) + Sync),
    is_cancelled: &(dyn Fn() -> bool + Sync),
) -> eyre::Result<u32> {
    check_cancelled(is_cancelled)?;
    validate_options(options)?;
    let (pages, slots) = pack_gumps_into_pages(gumps, options, task_progress, is_cancelled)?;
    let page_manifest = serialize_page_manifest(options, &pages)?;
    let slot_manifest = serialize_slot_manifest(options, &slots)?;

    builder.add_file(AddFileRequest {
        data_type: DataType::Metadata as u8,
        compression: GUMP_ATLAS_MANIFEST_COMPRESSION,
        width: 0,
        height: 0,
        virtual_path: None,
        path_hash64: None,
        id: Some(GUMP_ATLAS_PAGE_MANIFEST_ID),
        data: &page_manifest,
    })?;
    builder.add_file(AddFileRequest {
        data_type: DataType::Metadata as u8,
        compression: GUMP_ATLAS_MANIFEST_COMPRESSION,
        width: 0,
        height: 0,
        virtual_path: None,
        path_hash64: None,
        id: Some(GUMP_ATLAS_SLOT_MANIFEST_ID),
        data: &slot_manifest,
    })?;

    for page in &pages {
        check_cancelled(is_cancelled)?;
        let payload = crop_rgba_page(
            &page.pixels,
            options.atlas_width,
            page.record.used_width,
            page.record.used_height,
        );
        builder.add_owned_file(AddOwnedFileRequest {
            data_type: DataType::Texture as u8,
            compression: atlas_page_compression(
                options.compression,
                PagePixelFormat::Rgba8888,
                page.record.used_width,
            ),
            width: page.record.used_width,
            height: page.record.used_height,
            virtual_path: None,
            path_hash64: None,
            id: Some(GUMP_ATLAS_PAGE_ID_BASE + page.record.page_index),
            data: payload,
        })?;
    }

    Ok(slots.len() as u32)
}

fn validate_options(options: &GumpAtlasOptions) -> eyre::Result<()> {
    if options.atlas_width == 0 || options.atlas_height == 0 {
        eyre::bail!("gump atlas dimensions must be greater than zero");
    }
    if options.atlas_width > u16::MAX as u32 || options.atlas_height > u16::MAX as u32 {
        eyre::bail!("gump atlas dimensions must fit into metadata u16 fields");
    }
    Ok(())
}

/// Trims a gump to the rectangle around its drawn (alpha > 0) texels, widened to whole logical texels so its offset in
/// the canvas is a whole number of logical texels (the user, 2026-11-06). Texels outside the rectangle are dropped, so
/// the canvas comes back with them transparent black (`udd_assets::gumps::GumpImage::canvas_rgba`). A gump with no
/// drawn texel keeps one transparent logical texel at the canvas origin, and a 0x0 gump none.
fn trim_to_drawn_texels(gump: DecodedGump) -> eyre::Result<TrimmedGump> {
    let factor = gump.upscale_factor.max(1);
    let logical = usize::from(factor);
    let (width, height) = (usize::from(gump.width), usize::from(gump.height));
    eyre::ensure!(
        width % logical == 0 && height % logical == 0,
        "paperdoll gump {} ({}x{}) is not a whole number of logical texels at upscale {factor}",
        gump.gump_id,
        gump.width,
        gump.height
    );
    eyre::ensure!(
        gump.rgba.len() == width * height * RGBA_BYTES,
        "paperdoll gump {} ({}x{}) has {} RGBA bytes",
        gump.gump_id,
        gump.width,
        gump.height,
        gump.rgba.len()
    );
    let align_down = |value: usize| value / logical * logical;
    let align_up = |value: usize| value.div_ceil(logical) * logical;
    let (left, top, right, bottom, drawn) = match nonzero_alpha_bounds(&gump.rgba, width, height) {
        Some(bounds) => {
            (align_down(bounds.left), align_down(bounds.top), align_up(bounds.right), align_up(bounds.bottom), true)
        }
        None if width == 0 || height == 0 => (0, 0, 0, 0, false),
        None => (0, 0, logical, logical, false),
    };
    let stored_width = right - left;
    let stored_height = bottom - top;
    let rgba = if !drawn {
        vec![0u8; stored_width * stored_height * RGBA_BYTES]
    } else if (left, top, stored_width, stored_height) == (0, 0, width, height) {
        gump.rgba
    } else {
        let mut rgba = Vec::with_capacity(stored_width * stored_height * RGBA_BYTES);
        for row in gump.rgba.chunks_exact(width * RGBA_BYTES).skip(top).take(stored_height) {
            rgba.extend_from_slice(&row[left * RGBA_BYTES..right * RGBA_BYTES]);
        }
        rgba
    };
    Ok(TrimmedGump {
        gump_id: gump.gump_id,
        width: stored_width as u16,
        height: stored_height as u16,
        upscale_factor: factor,
        offset_x: (left / logical) as u16,
        offset_y: (top / logical) as u16,
        canvas_width: gump.width / factor,
        canvas_height: gump.height / factor,
        rgba,
    })
}

fn pack_gumps_into_pages(
    gumps: Vec<DecodedGump>,
    options: &GumpAtlasOptions,
    task_progress: &(impl Fn(AssetTaskProgress) + Sync),
    is_cancelled: &(dyn Fn() -> bool + Sync),
) -> eyre::Result<(Vec<BuiltGumpAtlasPage>, Vec<GumpAtlasSlotRecord>)> {
    let mut pages = Vec::new();
    let mut slots = Vec::new();
    let mut remaining = gumps.into_iter().map(|gump| {
        check_cancelled(is_cancelled)?;
        trim_to_drawn_texels(gump)
    }).collect::<eyre::Result<Vec<_>>>()?;
    let total_gumps = remaining.len() as u64;
    remaining.sort_by_key(|gump| gump.gump_id);
    let mut page_index = 0u32;
    let pb = ProgressBar::new(total_gumps);
    pb.set_style(ProgressStyle::default_bar()
        .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} {msg} ({eta})")
        .unwrap()
        .progress_chars("#>-"));
    pb.set_message("creating gump atlas pages");
    task_progress(AssetTaskProgress {
        stage: AssetTaskProgressStage::PackingAtlas,
        completed: 0,
        total: total_gumps,
    });
    let mut packed_gumps = 0u64;

    while !remaining.is_empty() {
        check_cancelled(is_cancelled)?;
        pb.set_message(format!("creating gump atlas page {page_index}"));
        let (page_gumps, leftovers) = take_page_gump_prefix(remaining, options)?;
        let (page, unplaced) = build_page(page_index, page_gumps, options)?;
        if page.placed_gumps.is_empty() {
            eyre::bail!(
                "could not fit any paperdoll gump into atlas page {}x{}",
                options.atlas_width,
                options.atlas_height
            );
        }

        slots.extend(page.placed_gumps.iter().map(|placed| GumpAtlasSlotRecord {
            gump_id: placed.gump_id,
            page_index,
            page_gump_index: placed.page_gump_index,
            x: placed.x,
            y: placed.y,
            width: placed.width,
            height: placed.height,
            upscale_factor: placed.upscale_factor,
            offset_x: placed.offset_x,
            offset_y: placed.offset_y,
            canvas_width: placed.canvas_width,
            canvas_height: placed.canvas_height,
        }));

        pb.inc(page.placed_gumps.len() as u64);
        packed_gumps = packed_gumps
            .saturating_add(page.placed_gumps.len() as u64)
            .min(total_gumps);
        task_progress(AssetTaskProgress {
            stage: AssetTaskProgressStage::PackingAtlas,
            completed: packed_gumps,
            total: total_gumps,
        });
        pages.push(page);
        remaining = merge_unplaced_tiles(leftovers, unplaced, |gump| gump.gump_id);
        page_index += 1;
    }

    pb.finish_with_message(format!("Gump atlas pages created ({page_index} pages)"));

    Ok((pages, slots))
}

fn take_page_gump_prefix(
    gumps: Vec<TrimmedGump>,
    options: &GumpAtlasOptions,
) -> eyre::Result<(Vec<TrimmedGump>, Vec<TrimmedGump>)> {
    let prefix_len = max_fitting_page_prefix_len(&gumps, options)?;
    if prefix_len == 0 {
        eyre::bail!(
            "could not fit any paperdoll gump into atlas page {}x{}",
            options.atlas_width,
            options.atlas_height
        );
    }

    let mut leftovers = gumps;
    let selected = leftovers.drain(..prefix_len).collect::<Vec<_>>();
    Ok((selected, leftovers))
}

fn max_fitting_page_prefix_len(gumps: &[TrimmedGump], options: &GumpAtlasOptions) -> eyre::Result<usize> {
    let mut low = 1usize;
    let mut high = gumps.len();
    let mut best = 0usize;

    while low <= high {
        let mid = low + (high - low) / 2;
        if page_prefix_fits(&gumps[..mid], options)? {
            best = mid;
            low = mid + 1;
        } else {
            high = mid.saturating_sub(1);
        }
    }

    Ok(best)
}

fn page_prefix_fits(gumps: &[TrimmedGump], options: &GumpAtlasOptions) -> eyre::Result<bool> {
    let mut to_pack = gumps.to_vec();
    sort_gumps_within_page(&mut to_pack);
    let mut allocator = AtlasAllocator::new(size2(
        options.atlas_width as i32,
        options.atlas_height as i32,
    ));

    for gump in &to_pack {
        let width_axis = resolve_packing_axis(
            gump.width as u32,
            options.atlas_width,
            options.gutter,
            AtlasPackingMode::MaximumPacking,
            false,
        );
        let height_axis = resolve_packing_axis(
            gump.height as u32,
            options.atlas_height,
            options.gutter,
            AtlasPackingMode::MaximumPacking,
            false,
        );
        let (Some(width_axis), Some(height_axis)) = (width_axis, height_axis) else {
            eyre::bail!(
                "paperdoll gump {} ({}x{}) does not fit into atlas page {}x{} with gutter {}",
                gump.gump_id,
                gump.width,
                gump.height,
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

fn build_page(
    page_index: u32,
    mut gumps: Vec<TrimmedGump>,
    options: &GumpAtlasOptions,
) -> eyre::Result<(BuiltGumpAtlasPage, Vec<TrimmedGump>)> {
    let mut allocator = AtlasAllocator::new(size2(
        options.atlas_width as i32,
        options.atlas_height as i32,
    ));
    let mut pixels = vec![0u8; options.atlas_width as usize * options.atlas_height as usize * 4];
    let mut placed_gumps = Vec::new();
    let mut leftovers = Vec::new();
    let mut used_width = 0u32;
    let mut used_height = 0u32;

    sort_gumps_within_page(&mut gumps);

    for gump in gumps {
        let width_axis = resolve_packing_axis(
            gump.width as u32,
            options.atlas_width,
            options.gutter,
            AtlasPackingMode::MaximumPacking,
            false,
        );
        let height_axis = resolve_packing_axis(
            gump.height as u32,
            options.atlas_height,
            options.gutter,
            AtlasPackingMode::MaximumPacking,
            false,
        );
        let (Some(width_axis), Some(height_axis)) = (width_axis, height_axis) else {
            eyre::bail!(
                "paperdoll gump {} ({}x{}) does not fit into atlas page {}x{} with gutter {}",
                gump.gump_id,
                gump.width,
                gump.height,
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
            blit_rgba_gump(
                &mut pixels,
                options.atlas_width,
                inner_x as u32,
                inner_y as u32,
                gump.width as u32,
                gump.height as u32,
                &gump.rgba,
            )?;
            used_width = used_width.max(inner_x as u32 + width_axis.used_extent);
            used_height = used_height.max(inner_y as u32 + height_axis.used_extent);
            placed_gumps.push(PlacedGump {
                gump_id: gump.gump_id,
                page_gump_index: placed_gumps.len() as u16,
                x: inner_x as u16,
                y: inner_y as u16,
                width: gump.width,
                height: gump.height,
                upscale_factor: gump.upscale_factor,
                offset_x: gump.offset_x,
                offset_y: gump.offset_y,
                canvas_width: gump.canvas_width,
                canvas_height: gump.canvas_height,
            });
        } else {
            leftovers.push(gump);
        }
    }

    Ok((
        BuiltGumpAtlasPage {
            record: GumpAtlasPageRecord {
                page_index,
                gump_count: placed_gumps.len() as u32,
                used_width,
                used_height,
            },
            pixels,
            placed_gumps,
        },
        leftovers,
    ))
}

fn sort_gumps_within_page(gumps: &mut [TrimmedGump]) {
    gumps.sort_by(|left, right| {
        let left_area = left.width as u32 * left.height as u32;
        let right_area = right.width as u32 * right.height as u32;
        right_area
            .cmp(&left_area)
            .then_with(|| left.gump_id.cmp(&right.gump_id))
    });
}

fn blit_rgba_gump(
    dst: &mut [u8],
    dst_width: u32,
    dst_x: u32,
    dst_y: u32,
    gump_width: u32,
    gump_height: u32,
    src: &[u8],
) -> eyre::Result<()> {
    let expected_len = gump_width as usize * gump_height as usize * 4;
    if src.len() != expected_len {
        eyre::bail!(
            "invalid RGBA payload length for gump {}x{}: expected {}, got {}",
            gump_width,
            gump_height,
            expected_len,
            src.len()
        );
    }

    let dst_stride = dst_width as usize * 4;
    let src_stride = gump_width as usize * 4;
    for row in 0..gump_height as usize {
        let src_start = row * src_stride;
        let dst_start = ((dst_y as usize + row) * dst_stride) + dst_x as usize * 4;
        let dst_end = dst_start + src_stride;
        dst[dst_start..dst_end].copy_from_slice(&src[src_start..src_start + src_stride]);
    }

    Ok(())
}

fn serialize_page_manifest(
    options: &GumpAtlasOptions,
    pages: &[BuiltGumpAtlasPage],
) -> eyre::Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(GUMP_ATLAS_MANIFEST_HEADER_BYTES + pages.len() * GUMP_ATLAS_PAGE_RECORD_BYTES);
    bytes.extend_from_slice(&GUMP_ATLAS_PAGE_MANIFEST_MAGIC);
    bytes.write_u32::<LittleEndian>(GUMP_ATLAS_METADATA_VERSION)?;
    bytes.write_u32::<LittleEndian>(options.atlas_width)?;
    bytes.write_u32::<LittleEndian>(options.atlas_height)?;
    bytes.write_u32::<LittleEndian>(u32::from(options.gutter))?;
    bytes.write_u32::<LittleEndian>(pages.len() as u32)?;
    for page in pages {
        bytes.write_u32::<LittleEndian>(page.record.page_index)?;
        bytes.write_u32::<LittleEndian>(page.record.gump_count)?;
        bytes.write_u32::<LittleEndian>(page.record.used_width)?;
        bytes.write_u32::<LittleEndian>(page.record.used_height)?;
    }
    Ok(bytes)
}

fn serialize_slot_manifest(
    options: &GumpAtlasOptions,
    slots: &[GumpAtlasSlotRecord],
) -> eyre::Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(GUMP_ATLAS_MANIFEST_HEADER_BYTES + slots.len() * GUMP_ATLAS_SLOT_RECORD_BYTES);
    bytes.extend_from_slice(&GUMP_ATLAS_SLOT_MANIFEST_MAGIC);
    bytes.write_u32::<LittleEndian>(GUMP_ATLAS_METADATA_VERSION)?;
    bytes.write_u32::<LittleEndian>(options.atlas_width)?;
    bytes.write_u32::<LittleEndian>(options.atlas_height)?;
    bytes.write_u32::<LittleEndian>(u32::from(options.gutter))?;
    bytes.write_u32::<LittleEndian>(slots.len() as u32)?;
    for slot in slots {
        bytes.write_u32::<LittleEndian>(slot.gump_id)?;
        bytes.write_u32::<LittleEndian>(slot.page_index)?;
        bytes.write_u16::<LittleEndian>(slot.page_gump_index)?;
        bytes.write_u16::<LittleEndian>(slot.x)?;
        bytes.write_u16::<LittleEndian>(slot.y)?;
        bytes.write_u16::<LittleEndian>(slot.width)?;
        bytes.write_u16::<LittleEndian>(slot.height)?;
        bytes.write_u16::<LittleEndian>(slot.upscale_factor.max(1))?;
        bytes.write_u16::<LittleEndian>(slot.offset_x)?;
        bytes.write_u16::<LittleEndian>(slot.offset_y)?;
        bytes.write_u16::<LittleEndian>(slot.canvas_width)?;
        bytes.write_u16::<LittleEndian>(slot.canvas_height)?;
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use byteorder::ReadBytesExt;
    use std::io::Cursor;
    use udd_container::{LookupMode, UddpReader};

    #[test]
    fn paperdoll_equipment_range_matches_profile_offsets() {
        assert!(!is_paperdoll_equipment_gump_id(50_000));
        assert!(is_paperdoll_equipment_gump_id(50_001));
        assert!(is_paperdoll_equipment_gump_id(60_001));
        assert!(is_paperdoll_equipment_gump_id(69_999));
        assert!(!is_paperdoll_equipment_gump_id(70_000));
    }

    #[test]
    fn gump_atlas_packs_and_serializes_metadata() {
        let gumps = vec![
            DecodedGump {
                gump_id: 50_001,
                width: 2,
                height: 2,
                upscale_factor: 1,
                rgba: vec![255; 16],
            },
            DecodedGump {
                gump_id: 60_001,
                width: 1,
                height: 1,
                upscale_factor: 1,
                rgba: vec![255; 4],
            },
        ];
        let options = GumpAtlasOptions {
            atlas_width: 8,
            atlas_height: 8,
            gutter: 1,
            compression: CompressionFlag::None,
        };

        let (pages, slots) = pack_gumps_into_pages(gumps, &options, &|_| {}, &|| false).unwrap();
        let page_manifest = serialize_page_manifest(&options, &pages).unwrap();
        let slot_manifest = serialize_slot_manifest(&options, &slots).unwrap();

        assert_eq!(pages.len(), 1);
        assert_eq!(slots.len(), 2);
        assert_eq!(&page_manifest[..4], &GUMP_ATLAS_PAGE_MANIFEST_MAGIC);
        assert_eq!(&slot_manifest[..4], &GUMP_ATLAS_SLOT_MANIFEST_MAGIC);
    }

    #[test]
    fn gump_atlas_writes_reserved_sparse_entries() {
        let options = GumpAtlasOptions {
            atlas_width: 8,
            atlas_height: 8,
            gutter: 1,
            compression: CompressionFlag::None,
        };
        let mut builder = UddpBuilder::new(LookupMode::SparseId);

        let packed_count = add_gump_atlas_files(
            &mut builder,
            vec![
                solid_gump(50_001, 2, 2),
                solid_gump(60_001, 1, 1),
            ],
            &options,
        )
        .expect("add atlas files");
        let package = UddpReader::open(builder.build().expect("build package")).expect("open package");

        assert_eq!(packed_count, 2);
        assert_eq!(package.lookup_mode(), LookupMode::SparseId);
        assert_eq!(
            package
                .find_by_sparse_id(GUMP_ATLAS_PAGE_MANIFEST_ID)
                .expect("page manifest")
                .data_type,
            DataType::Metadata as u8
        );
        assert_eq!(
            package
                .find_by_sparse_id(GUMP_ATLAS_SLOT_MANIFEST_ID)
                .expect("slot manifest")
                .data_type,
            DataType::Metadata as u8
        );
        assert_eq!(
            package
                .find_by_sparse_id(GUMP_ATLAS_PAGE_ID_BASE)
                .expect("atlas page")
                .data_type,
            DataType::Texture as u8
        );

        let page_manifest = package
            .read_file_by_sparse_id(GUMP_ATLAS_PAGE_MANIFEST_ID)
            .expect("read page manifest");
        let slot_manifest = package
            .read_file_by_sparse_id(GUMP_ATLAS_SLOT_MANIFEST_ID)
            .expect("read slot manifest");

        assert_eq!(page_manifest_header(&page_manifest), (8, 8, 1, 1));
        assert_eq!(slot_manifest_header(&slot_manifest), (8, 8, 1, 2));
    }

    #[test]
    fn gump_atlas_with_another_page_compression_reads_back() {
        const GUMP_ID: u32 = PAPERDOLL_EQUIPMENT_GUMP_ID_START;
        const WIDTH: u16 = 2;
        const HEIGHT: u16 = 1;
        let rgba = vec![1, 2, 3, 255, 5, 6, 7, 255];
        let mut builder = UddpBuilder::new(LookupMode::SparseId);
        add_gump_atlas_files(
            &mut builder,
            vec![DecodedGump {
                gump_id: GUMP_ID,
                width: WIDTH,
                height: HEIGHT,
                upscale_factor: 1,
                rgba: rgba.clone(),
            }],
            &GumpAtlasOptions {
                compression: CompressionFlag::ZstdNoDict,
                ..GumpAtlasOptions::default()
            },
        )
        .unwrap();

        let reader = UddpReader::open(builder.build().unwrap()).unwrap();
        let package = udd_assets::gumps::GumpsPackage::from_uddp_package(reader).unwrap();

        assert_eq!(package.read_gump_rgba(GUMP_ID).unwrap(), (u32::from(WIDTH), u32::from(HEIGHT), rgba));
    }

    /// Each gump is stored trimmed to its drawn texels, widened to whole logical texels, and reads back with that
    /// rectangle and its canvas: padded, the canvas it was packed from. At 1x, at 2x upscale (the drawn texels at
    /// physical 3,2 and 4,3 widen to 2,2..6,4), and with no drawn texel (one transparent logical texel kept).
    #[test]
    fn trimmed_gumps_read_back_their_whole_canvas() {
        use udd_assets::gumps::GumpRect;
        const DRAWN: [u8; 4] = [10, 20, 30, 255];
        const SOFT: [u8; 4] = [40, 50, 60, 128];
        let cases = [
            (50_001, 5, 4, 1, vec![(1, 1), (3, 2)], GumpRect { x: 1, y: 1, width: 3, height: 2 }),
            (50_002, 8, 6, 2, vec![(3, 2), (4, 3)], GumpRect { x: 2, y: 2, width: 4, height: 2 }),
            (50_003, 4, 4, 2, vec![], GumpRect { x: 0, y: 0, width: 2, height: 2 }),
        ];
        let gumps = cases
            .iter()
            .map(|(gump_id, width, height, upscale_factor, drawn, _)| {
                let mut rgba = vec![0u8; usize::from(*width) * usize::from(*height) * RGBA_BYTES];
                for (&(x, y), texel) in drawn.iter().zip([DRAWN, SOFT]) {
                    let start = (y * usize::from(*width) + x) * RGBA_BYTES;
                    rgba[start..start + RGBA_BYTES].copy_from_slice(&texel);
                }
                DecodedGump { gump_id: *gump_id, width: *width, height: *height, upscale_factor: *upscale_factor, rgba }
            })
            .collect::<Vec<_>>();
        let mut builder = UddpBuilder::new(LookupMode::SparseId);
        add_gump_atlas_files(&mut builder, gumps.clone(), &GumpAtlasOptions::default()).unwrap();
        let package =
            udd_assets::gumps::GumpsPackage::from_uddp_package(UddpReader::open(builder.build().unwrap()).unwrap())
                .unwrap();

        for ((gump_id, width, height, upscale_factor, _, stored_rect), gump) in cases.iter().zip(&gumps) {
            let image = package.read_gump_image(*gump_id).unwrap();
            assert_eq!((image.physical_width, image.physical_height), (u32::from(*width), u32::from(*height)));
            let factor = u32::from(*upscale_factor);
            assert_eq!((image.logical_width, image.logical_height), (u32::from(*width) / factor, u32::from(*height) / factor));
            assert_eq!(image.upscale_factor, *upscale_factor);
            assert_eq!(image.stored_rect, *stored_rect, "gump {gump_id}");
            assert_eq!(image.canvas_rgba().as_ref(), gump.rgba.as_slice(), "gump {gump_id}");
            assert_eq!(package.read_gump_rgba(*gump_id).unwrap(), (u32::from(*width), u32::from(*height), gump.rgba.clone()));
        }
    }

    /// A gump that isn't a whole number of logical texels can't be trimmed to whole logical texels.
    #[test]
    fn a_gump_of_part_logical_texels_is_refused() {
        let gump = DecodedGump { gump_id: 50_001, width: 3, height: 2, upscale_factor: 2, rgba: vec![255; 3 * 2 * RGBA_BYTES] };
        let error = trim_to_drawn_texels(gump).unwrap_err();
        assert!(error.to_string().contains("not a whole number of logical texels"), "{error}");
    }

    /// A package without paperdoll gumps still carries the manifests, at the version the reader expects.
    #[test]
    fn gump_atlas_manifests_are_written_without_paperdoll_gumps() {
        let mut builder = UddpBuilder::new(LookupMode::SparseId);
        assert_eq!(add_gump_atlas_files(&mut builder, Vec::new(), &GumpAtlasOptions::default()).unwrap(), 0);
        let package = UddpReader::open(builder.build().unwrap()).unwrap();

        let page_manifest = package.read_file_by_sparse_id(GUMP_ATLAS_PAGE_MANIFEST_ID).expect("read page manifest");
        let slot_manifest = package.read_file_by_sparse_id(GUMP_ATLAS_SLOT_MANIFEST_ID).expect("read slot manifest");
        let empty = (DEFAULT_GUMP_ATLAS_WIDTH, DEFAULT_GUMP_ATLAS_HEIGHT, u32::from(DEFAULT_GUMP_ATLAS_GUTTER), 0);
        assert_eq!(page_manifest_header(&page_manifest), empty);
        assert_eq!(slot_manifest_header(&slot_manifest), empty);
        assert!(udd_assets::gumps::GumpsPackage::from_uddp_package(package).is_ok());
    }

    #[test]
    fn gump_atlas_splits_across_pages_when_needed() {
        let options = GumpAtlasOptions {
            atlas_width: 4,
            atlas_height: 4,
            gutter: 0,
            compression: CompressionFlag::None,
        };

        let reported = std::sync::Mutex::new(Vec::new());
        let (pages, slots) = pack_gumps_into_pages(
            vec![solid_gump(50_001, 3, 3), solid_gump(50_002, 3, 3)],
            &options,
            &|progress| reported.lock().unwrap().push(progress),
            &|| false,
        )
        .expect("pack gumps");

        assert_eq!(pages.len(), 2);
        assert_eq!(slots.len(), 2);
        assert_eq!(slots[0].page_index, 0);
        assert_eq!(slots[1].page_index, 1);
        // One report before the first page and one per page, each counting the gumps placed so far.
        let completed: Vec<(AssetTaskProgressStage, u64, u64)> = reported
            .into_inner()
            .unwrap()
            .into_iter()
            .map(|progress| (progress.stage, progress.completed, progress.total))
            .collect();
        assert_eq!(
            completed,
            vec![
                (AssetTaskProgressStage::PackingAtlas, 0, 2),
                (AssetTaskProgressStage::PackingAtlas, 1, 2),
                (AssetTaskProgressStage::PackingAtlas, 2, 2),
            ]
        );
    }

    #[test]
    fn gump_atlas_rejects_gumps_larger_than_page() {
        let options = GumpAtlasOptions {
            atlas_width: 4,
            atlas_height: 4,
            gutter: 0,
            compression: CompressionFlag::None,
        };

        let error = pack_gumps_into_pages(vec![solid_gump(50_001, 5, 4)], &options, &|_| {}, &|| false)
            .expect_err("oversized gump should not fit");

        assert!(error.to_string().contains("does not fit into atlas page"));
    }

    fn solid_gump(gump_id: u32, width: u16, height: u16) -> DecodedGump {
        DecodedGump {
            gump_id,
            width,
            height,
            upscale_factor: 1,
            rgba: vec![255; width as usize * height as usize * 4],
        }
    }

    fn page_manifest_header(bytes: &[u8]) -> (u32, u32, u32, u32) {
        assert_eq!(&bytes[..4], &GUMP_ATLAS_PAGE_MANIFEST_MAGIC);
        read_manifest_common_header(bytes)
    }

    fn slot_manifest_header(bytes: &[u8]) -> (u32, u32, u32, u32) {
        assert_eq!(&bytes[..4], &GUMP_ATLAS_SLOT_MANIFEST_MAGIC);
        read_manifest_common_header(bytes)
    }

    fn read_manifest_common_header(bytes: &[u8]) -> (u32, u32, u32, u32) {
        let mut cursor = Cursor::new(&bytes[4..]);
        let version = cursor.read_u32::<LittleEndian>().expect("version");
        let width = cursor.read_u32::<LittleEndian>().expect("width");
        let height = cursor.read_u32::<LittleEndian>().expect("height");
        let gutter = cursor.read_u32::<LittleEndian>().expect("gutter");
        let count = cursor.read_u32::<LittleEndian>().expect("count");

        assert_eq!(version, GUMP_ATLAS_METADATA_VERSION);
        (width, height, gutter, count)
    }
}
