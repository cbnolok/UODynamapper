use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use clap::{Args, ValueEnum};
use color_eyre::eyre::{self, Context, OptionExt, ensure, eyre};
use image::ColorType;
use serde::Serialize;
use udd_assets::animation::{mobile_anim_cc as cc, mobile_anim_ec as ec, mobile_strides::PageMemo};
use udd_container::uddp::UddpReader;

#[cfg(feature = "mobile-flow")]
pub(crate) mod motion;

const SCHEMA_VERSION: u32 = 1;
const CLASSIC_FRAME_SECS: f32 = 0.08;
const MANIFEST: &str = "manifest.json";
const PARTIAL_MANIFEST: &str = "manifest.json.partial";

#[derive(Clone, Copy, Debug, Serialize, ValueEnum)]
#[cfg_attr(feature = "mobile-flow", derive(serde::Deserialize))]
#[serde(rename_all = "lowercase")]
enum Family {
    Cc,
    Ec,
}

#[derive(Args, Debug)]
pub(crate) struct Arguments {
    /// Animation package family.
    family: Family,
    /// Source mobile animation package, opened read-only.
    package: PathBuf,
    /// Server body ID.
    #[arg(long)]
    body: u32,
    /// Exact requested action ID in the package.
    #[arg(long)]
    action: u16,
    /// New directory for this clip's PNGs and manifest.
    #[arg(long)]
    output: PathBuf,
    /// Follow the Enhanced sequence's flying-disabled action and timing.
    #[arg(long)]
    disable_flying: bool,
}

#[derive(Serialize)]
#[cfg_attr(feature = "mobile-flow", derive(serde::Deserialize))]
struct Manifest {
    schema_version: u32,
    family: Family,
    package: String,
    package_hash64: String,
    page_format: String,
    body: u32,
    action: u16,
    flying_enabled: Option<bool>,
    views: Vec<View>,
}

#[derive(Serialize)]
#[cfg_attr(feature = "mobile-flow", derive(serde::Deserialize))]
struct View {
    direction: u8,
    azimuth_step: u8,
    mirrored: bool,
    stored_direction: u8,
    source_body: u32,
    record_action: u16,
    resolved_action: u16,
    source_frame_start: u32,
    frame_count: u16,
    source_file_index: Option<u8>,
    source_index: Option<u32>,
    source_flags: u16,
    fps: f32,
    frame_seconds: f32,
    offset_px: [i32; 2],
    slots: Vec<Slot>,
}

#[derive(Serialize)]
#[cfg_attr(feature = "mobile-flow", derive(serde::Deserialize))]
struct Slot {
    slot: usize,
    status: SlotStatus,
    playback_index: Option<usize>,
    png: Option<String>,
    size: Option<[u16; 2]>,
    anchor_px: Option<[i32; 2]>,
    source_frame_index: Option<u16>,
    source_frame_number: Option<u16>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "mobile-flow", derive(serde::Deserialize))]
#[serde(rename_all = "lowercase")]
enum SlotStatus {
    Present,
    Missing,
    Skipped,
}

impl Slot {
    fn new(slot: usize, status: SlotStatus, size: [u16; 2], anchor: [i32; 2],
        source_frame_index: Option<u16>, source_frame_number: Option<u16>) -> Self {
        let valid_rect = size.into_iter().all(|side| side > 0);
        Self {
            slot, status, playback_index: None, png: None,
            size: valid_rect.then_some(size),
            anchor_px: valid_rect.then_some(anchor),
            source_frame_index, source_frame_number,
        }
    }
}

pub(crate) fn run(args: Arguments) -> eyre::Result<()> {
    let package = UddpReader::load(&args.package)
        .wrap_err_with(|| format!("open animation package {}", args.package.display()))?;
    let package_hash64 = format!("{:016x}", package.stored_package_hash64());
    let (page_format, flying_enabled, views) = match args.family {
        Family::Cc => {
            ensure!(!args.disable_flying, "--disable-flying applies only to Enhanced frames");
            let package = cc::MobileAnimCcPackage::from_uddp_package(package)?;
            (package.pixel_format().extension(), None, export_classic(&args, &package)?)
        }
        Family::Ec => {
            let package = ec::MobileAnimEcPackage::from_uddp_package(package)?;
            let flying_enabled = !args.disable_flying;
            (package.pixel_format().extension(), Some(flying_enabled), export_enhanced(&args, &package, flying_enabled)?)
        }
    };
    let manifest = Manifest {
        schema_version: SCHEMA_VERSION,
        family: args.family,
        package: args.package.display().to_string(),
        package_hash64,
        page_format: page_format.to_owned(),
        body: args.body,
        action: args.action,
        flying_enabled,
        views,
    };
    let partial = args.output.join(PARTIAL_MANIFEST);
    {
        let mut writer = BufWriter::new(File::create(&partial)?);
        serde_json::to_writer_pretty(&mut writer, &manifest)?;
        writer.write_all(b"\n")?;
        writer.flush()?;
    }
    let path = args.output.join(MANIFEST);
    fs::rename(&partial, &path)?;
    println!("{}", path.display());
    Ok(())
}

fn export_classic(args: &Arguments, package: &cc::MobileAnimCcPackage) -> eyre::Result<Vec<View>> {
    let body = u16::try_from(args.body).wrap_err("Classic body must fit in u16")?;
    let plans = (cc::FIRST_STORED_DIRECTION..cc::DIRECTION_COUNT).map(|direction| {
        let (stored_direction, mirrored) = cc::classic_stored_direction(direction).expect("native Classic direction");
        let record = package.server_body_animation(body, args.action, stored_direction)
            .ok_or_else(|| eyre!("Classic body {body} action {} has no native view {direction}", args.action))?;
        let fps = record.fps;
        Ok((View {
            direction, mirrored, stored_direction,
            azimuth_step: direction - cc::FIRST_STORED_DIRECTION,
            source_body: u32::from(record.body_id),
            record_action: record.action_id, resolved_action: record.action_id,
            source_frame_start: record.frame_start, frame_count: record.frame_count,
            source_file_index: Some(record.file_index), source_index: Some(record.source_index),
            source_flags: record.flags, fps, frame_seconds: frame_seconds(fps),
            offset_px: [0, 0], slots: Vec::new(),
        }, record))
    }).collect::<eyre::Result<_>>()?;
    write_views(&args.output, plans, |record| package.animation_frames(record), |_, slot, frame| {
        let size = [frame.width, frame.height];
        let anchor = [i32::from(frame.center_x), i32::from(frame.height) + i32::from(frame.center_y)];
        let status = slot_status(size, frame.page_index == cc::MISSING_PAGE_INDEX, false);
        Slot::new(slot, status, size, anchor, Some(frame.frame_index), None)
    }, |frame, memo| package.read_frame_rgba_in(frame, memo))
}

fn export_enhanced(args: &Arguments, package: &ec::MobileAnimEcPackage, flying_enabled: bool)
    -> eyre::Result<Vec<View>> {
    let plans = (ec::FIRST_STORED_DIRECTION..ec::DIRECTION_COUNT).map(|direction| {
        // The runtime's resolver can substitute an unrelated action for an absent request.
        // Admit only an exact sequence request, then apply its normal alias and flight rules.
        ensure!(package.animation(args.body, args.action, direction).is_some(),
            "Enhanced body {} action {} has no native view {direction}", args.body, args.action);
        let resolved = package.resolve_animation(args.body, args.action, direction, flying_enabled)
            .ok_or_eyre("Enhanced action has no frame record in the selected flight mode")?;
        let record = resolved.record;
        ensure!(record.flags & ec::ANIMATION_FLAG_UNDIRECTED == 0,
            "Enhanced body {} action {} reuses an undirected clip", args.body, args.action);
        let (x, y_up) = ec::mobile_layer_offsets(record, None).body;
        let fps = resolved.fps;
        Ok((View {
            direction, mirrored: record.is_mirrored(), stored_direction: record.direction,
            azimuth_step: direction - ec::FIRST_STORED_DIRECTION,
            source_body: record.source_body_id,
            record_action: record.action_id, resolved_action: record.resolved_action_id,
            source_frame_start: record.frame_start, frame_count: record.frame_count,
            source_file_index: None, source_index: None, source_flags: record.flags,
            fps, frame_seconds: frame_seconds(fps), offset_px: [x, -y_up], slots: Vec::new(),
        }, record))
    }).collect::<eyre::Result<_>>()?;
    write_views(&args.output, plans, |record| package.animation_frames(record), |record, slot, frame| {
        let size = [frame.width, frame.height];
        let anchor = [i32::from(frame.center_x), i32::from(frame.center_y)];
        let status = slot_status(size, frame.page_index == ec::MISSING_PAGE_INDEX, record.is_frame_skipped(slot as u32));
        let source_index = (frame.source_frame_index != ec::MISSING_SOURCE_FRAME_INDEX).then_some(frame.source_frame_index);
        Slot::new(slot, status, size, anchor, source_index, Some(frame.source_frame_number))
    }, |frame, memo| package.read_frame_rgba_in(frame, memo))
}

fn frame_seconds(fps: f32) -> f32 {
    if fps > 0.0 { fps.recip() } else { CLASSIC_FRAME_SECS }
}

fn slot_status(size: [u16; 2], missing_page: bool, skipped: bool) -> SlotStatus {
    if skipped {
        SlotStatus::Skipped
    } else if missing_page || size.contains(&0) {
        SlotStatus::Missing
    } else {
        SlotStatus::Present
    }
}

fn write_views<'a, A: Copy, F: 'a>(output: &Path, plans: Vec<(View, A)>, frames: impl Fn(A) -> &'a [F],
    describe: impl Fn(A, usize, &F) -> Slot, read_rgba: impl Fn(&F, &mut PageMemo) -> eyre::Result<Vec<u8>>)
    -> eyre::Result<Vec<View>> {
    let first = &plans.first().ok_or_eyre("no native views")?.0;
    let mut spans = Vec::new();
    for (view, record) in &plans {
        ensure!(!view.mirrored && view.frame_count > 0 && frames(*record).len() == usize::from(view.frame_count),
            "view {} has no valid independent frame span", view.direction);
        ensure!(view.source_body == first.source_body && view.resolved_action == first.resolved_action
            && view.source_file_index == first.source_file_index && view.source_flags == first.source_flags,
            "view {} uses a different artwork source or resolved action", view.direction);
        ensure!(view.fps.is_finite() && view.frame_seconds.is_finite(), "invalid timing for view {}", view.direction);
        let start = view.source_frame_start;
        let end = start.checked_add(u32::from(view.frame_count)).ok_or_eyre("invalid frame span")?;
        ensure!(!spans.iter().any(|&(from, to)| start < to && from < end),
            "view {} shares frames with another native view", view.direction);
        spans.push((start, end));
    }
    if let Some(parent) = output.parent().filter(|path| !path.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    fs::create_dir(output).wrap_err_with(|| format!("create new export directory {}", output.display()))?;

    let mut memo = PageMemo::default();
    let mut views = Vec::with_capacity(plans.len());
    for (mut view, record) in plans {
        let folder = format!("view-{}", view.direction);
        fs::create_dir(output.join(&folder))?;
        let mut playback_index = 0;
        for (index, frame) in frames(record).iter().enumerate() {
            let mut slot = describe(record, index, frame);
            if slot.status == SlotStatus::Present {
                let [width, height] = slot.size.expect("present frame has a rectangle").map(u32::from);
                let png = format!("{folder}/{index:03}.png");
                let rgba = read_rgba(frame, &mut memo)
                    .wrap_err_with(|| format!("view {}, slot {index}", view.direction))?;
                image::save_buffer(output.join(&png), &rgba, width, height, ColorType::Rgba8)
                    .wrap_err_with(|| format!("write PNG {png}"))?;
                slot.png = Some(png);
                slot.playback_index = Some(playback_index);
                playback_index += 1;
            }
            view.slots.push(slot);
        }
        ensure!(playback_index > 0, "view {} has no visible frames", view.direction);
        views.push(view);
    }
    Ok(views)
}
