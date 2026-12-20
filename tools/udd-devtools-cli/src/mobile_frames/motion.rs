use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Write};
use std::path::PathBuf;

use clap::Args;
use color_eyre::eyre::{self, Context, OptionExt, ensure};
use serde::Serialize;
use uot_gpu_compute::strides::{StrideFrame, StrideMeasurer};

use super::{MANIFEST, Manifest, PARTIAL_MANIFEST, SCHEMA_VERSION, SlotStatus};

const FLOW_SCHEMA_VERSION: u32 = 1;

#[derive(Args, Debug)]
pub(crate) struct Arguments {
    /// The manifest written by mobile-frames.
    manifest: PathBuf,
    /// New directory for the flow planes and their manifest.
    #[arg(long)]
    output: PathBuf,
    /// Only export this native direction. Repeat for multiple directions.
    #[arg(long)]
    direction: Vec<u8>,
    /// Add a pair from the final pose to the first.
    #[arg(long)]
    cyclic: bool,
}

#[derive(Serialize)]
struct MotionManifest {
    schema_version: u32,
    source_manifest: PathBuf,
    adapter: String,
    cyclic: bool,
    views: Vec<MotionView>,
}

#[derive(Serialize)]
struct MotionView {
    direction: u8,
    origin_px: [i32; 2],
    size: [u32; 2],
    pairs: Vec<Pair>,
}

#[derive(Serialize)]
struct Pair {
    first_slot: usize,
    next_slot: usize,
    planes: String,
}

pub(crate) fn run(args: Arguments) -> eyre::Result<()> {
    let path = args.manifest.canonicalize().wrap_err("locate the sprite manifest")?;
    let source = path.parent().ok_or_eyre("the sprite manifest has no parent")?;
    let input: Manifest = serde_json::from_reader(BufReader::new(File::open(&path)?))?;
    ensure!(input.schema_version == SCHEMA_VERSION, "unsupported mobile frame manifest");
    ensure!(args.direction.iter().all(|d| input.views.iter().any(|view| view.direction == *d)),
        "a selected direction is absent from the source manifest");
    let mut rife = StrideMeasurer::new()?;
    if let Some(parent) = args.output.parent().filter(|path| !path.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    fs::create_dir(&args.output).wrap_err_with(|| format!("create new flow directory {}", args.output.display()))?;
    let mut views = Vec::new();
    for view in input.views.iter().filter(|view| args.direction.is_empty() || args.direction.contains(&view.direction)) {
        ensure!(!view.mirrored, "direction {} is a mirrored view", view.direction);
        let mut slots: Vec<_> = view.slots.iter().filter(|slot| slot.status == SlotStatus::Present).collect();
        slots.sort_by_key(|slot| slot.playback_index);
        ensure!(slots.windows(2).all(|pair| pair[0].slot < pair[1].slot),
            "direction {} has inconsistent playback order", view.direction);
        let crops = slots.iter().map(|slot| {
            let file = source.join(slot.png.as_deref().ok_or_eyre("missing frame PNG")?);
            image::open(&file).map(|rgba| rgba.into_rgba8()).wrap_err_with(|| format!("load {}", file.display()))
        }).collect::<eyre::Result<Vec<_>>>()?;
        let frames = slots.iter().zip(&crops).map(|(slot, image)| {
            let [width, height] = slot.size.ok_or_eyre("missing frame size")?;
            ensure!((u32::from(width), u32::from(height)) == image.dimensions(), "PNG size differs from its manifest");
            let [x, y] = slot.anchor_px.ok_or_eyre("missing frame anchor")?;
            Ok(StrideFrame { width, height, anchor_x: x - view.offset_px[0], anchor_y: y - view.offset_px[1],
                rgba: image.as_raw() })
        }).collect::<eyre::Result<Vec<_>>>()?;
        let Some(flow) = rife.clip_flow(&frames, args.cyclic)? else { continue };
        let mut pairs = Vec::new();
        for (index, values) in flow.pairs().enumerate() {
            let first_slot = slots[index].slot;
            let next_slot = slots[(index + 1) % slots.len()].slot;
            let planes = format!("view-{}-{first_slot:03}-{next_slot:03}.f32le", view.direction);
            let mut writer = BufWriter::new(File::create(args.output.join(&planes))?);
            for value in values {
                writer.write_all(&value.to_le_bytes())?;
            }
            writer.flush()?;
            pairs.push(Pair { first_slot, next_slot, planes });
        }
        views.push(MotionView { direction: view.direction, origin_px: flow.origin, size: flow.size, pairs });
    }
    ensure!(!views.is_empty(), "none of the selected directions has a frame pair");
    let report = MotionManifest { schema_version: FLOW_SCHEMA_VERSION, source_manifest: path, cyclic: args.cyclic,
        adapter: rife.adapter().to_owned(), views };
    let partial = args.output.join(PARTIAL_MANIFEST);
    {
        let mut writer = BufWriter::new(File::create(&partial)?);
        serde_json::to_writer_pretty(&mut writer, &report)?;
        writer.write_all(b"\n")?;
        writer.flush()?;
    }
    let path = args.output.join(MANIFEST);
    fs::rename(&partial, &path)?;
    println!("{}", path.display());
    Ok(())
}
