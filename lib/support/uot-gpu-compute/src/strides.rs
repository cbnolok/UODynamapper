//! Measures how far a walking body's planted feet travel in one cycle of its animation (its stride). The frames come
//! as plain RGBA with their anchors; the udd tools feed it the walk and run clips of the animation packages
//! (`udd_conv::animation::mobile_strides`), which store the strides for Dynamapper to pace the cycles by. Two methods:
//! [`planted_foot`] follows the planted foot's ground contact from frame to frame on the CPU (the default), and
//! [`StrideMeasurer`] reads the RIFE flow on the GPU.
//!
//! A stride is in side tiles: the screen travel of the planted foot over a cycle, divided by the 44 px of a step on a
//! side facing (south-west, north-east), whichever facing it was measured on. The art moves the feet the same screen
//! distance a cycle in every facing, while a step along a screen diagonal (north, east, south, west) covers 31.1 px:
//! such a step covers a cycle's stride in the square root of two times as many steps, which Dynamapper applies.
//!
//! The flow: for each pair of frames of a clip (the last with the first too), RIFE's flow at t = 0.5 gives each pixel
//! of the in-between its motion from the first frame to the second (the flow to the second minus the flow to the
//! first). The frames sit on their anchor, so the body stays put and its planted feet move backward at its speed: of
//! the opaque pixels (alpha over one half) in the lowest fifth of the silhouette, the most backward motion along the
//! facing's direction of travel (its 10th percentile) is the body's travel for the pair. Summed over the cycle, it is
//! the stride. The flow follows small feet poorly and measures the human walks a fifth to a third short.
//!
//! Only the side facings (south, south-west, west) measure well, toward and away from the camera the feet barely move
//! on screen. The median of the facings that measured is the stride, even when they disagree (Dynamapper bounds the
//! pace a stride gives); a clip with fewer than [`MIN_FACINGS`] of them, or whose stride is not positive or shorter
//! than [`MIN_STRIDE_TILES`], gets none (its clip keeps its own timing).

pub mod planted_foot;

use std::time::Duration;
use color_eyre::eyre::{self, WrapErr};
use crate::{own_device, ConvUnits, Gpu};
use crate::rife::{RifeModel, RifeWorkspace, RIFE_FLOW_CHANNELS, RIFE_IMAGE_CHANNELS, RIFE_SIZE_MULTIPLE};

/// Facings that must measure for a stride.
pub const MIN_FACINGS: usize = 2;
/// The shortest stride taken. Bodies without planted feet (floating, slithering) measure from a few thousandths to a
/// tenth or two of a tile, as do small creatures whose feet are a few pixels; paced by that, they would play their
/// clips at the fastest the clamp allows. Most walking bodies measure half a tile to three.
pub const MIN_STRIDE_TILES: f32 = 0.25;
/// Half a tile's screen width and height: a step along UO x moves (22, 22) pixels, along UO y (-22, 22).
const HALF_TILE_PX: f32 = 22.0;
/// The screen length of a step on a side facing (along the screen's horizontal): the unit of a stride.
const SIDE_TILE_PX: f32 = 2.0 * HALF_TILE_PX;
/// Facings, 0 north and clockwise, as the clients number them.
pub const FACING_COUNT: u8 = 8;
/// The step in UO x and y of each facing.
const FACING_STEPS: [(i32, i32); FACING_COUNT as usize] =
    [(0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1)];
/// Transparent border around a clip's frames, room for the flow near their edges.
const CANVAS_MARGIN: i32 = 8;
/// The in-between whose flow is read, and the workspace slot it runs in.
const MEASURE_TIMESTEP: f32 = 0.5;
const MEASURE_SLOT: usize = 0;
/// The grey RIFE sees behind a frame (its RGB-over-grey channels).
const BACKDROP_GREY: f32 = 0.5;
/// A pixel of the in-between counts as the body above this alpha.
const OPAQUE_ALPHA: f32 = 0.5;
/// The lowest fraction of the silhouette's height whose motion is read: the feet.
const FEET_BAND: f32 = 0.2;
/// The percentile of the feet's motion along the travel taken as the body's travel: the most backward, the planted
/// feet, without the outliers.
const TRAVEL_PERCENTILE: f32 = 10.0;
const PERCENT: f32 = 100.0;
const MAX_CHANNEL: f32 = 255.0;
const RGBA_BYTES: usize = 4;
const F32_BYTES: u64 = 4;
/// Workspaces kept for reuse, by frame size.
const MAX_CACHED_WORKSPACES: usize = 4;
const POLL_TIMEOUT: Duration = Duration::from_secs(60);

/// The unit screen direction (x right, y down) a body facing `facing` travels in, and the screen pixels of a tile
/// that way.
fn travel_direction(facing: u8) -> (f32, f32, f32) {
    let (step_x, step_y) = FACING_STEPS[usize::from(facing)];
    let x = HALF_TILE_PX * (step_x - step_y) as f32;
    let y = HALF_TILE_PX * (step_x + step_y) as f32;
    let length = x.hypot(y);
    (x / length, y / length, length)
}

/// The `percentile` (0..100) of `values`, interpolated between neighbours as numpy's default does.
fn percentile(values: &mut [f32], percentile: f32) -> f32 {
    values.sort_unstable_by(f32::total_cmp);
    let rank = percentile / PERCENT * (values.len() - 1) as f32;
    let (low, high) = (rank.floor() as usize, rank.ceil() as usize);
    values[low] + (values[high] - values[low]) * (rank - low as f32)
}

/// A frame of a clip: its size, its anchor (the point on the ground, from the frame's top-left corner) and its
/// straight-alpha RGBA rows, top down.
#[derive(Debug, Clone, Copy)]
pub struct StrideFrame<'a> {
    pub width: u16,
    pub height: u16,
    pub anchor_x: i32,
    pub anchor_y: i32,
    pub rgba: &'a [u8],
}

/// One cycle of a body moving toward `facing` (below [`FACING_COUNT`]): its frames in order, drawn mirrored
/// horizontally about the anchor when `mirrored`.
#[derive(Debug, Clone)]
pub struct StrideClip<'a> {
    pub facing: u8,
    pub mirrored: bool,
    pub frames: Vec<StrideFrame<'a>>,
}

/// RIFE at the midpoint of each pair, in a common card aligned to the frame anchors.
pub struct ClipFlow {
    /// Top left of the card, in source pixels relative to the frame anchor.
    pub origin: [i32; 2],
    pub size: [u32; 2],
    values: Vec<f32>,
}

impl ClipFlow {
    /// Each pair gives five row-major planes: backward X/Y to the first frame,
    /// backward X/Y to the second, and the blended alpha. Units are card pixels.
    pub fn pairs(&self) -> impl Iterator<Item = &[f32]> {
        let pixels = self.size[0] as usize * self.size[1] as usize;
        self.values.chunks_exact((RIFE_FLOW_CHANNELS as usize + 1) * pixels)
    }
}

/// The GPU device, the RIFE model, and the workspaces of the frame sizes measured last.
pub struct StrideMeasurer {
    gpu: Gpu,
    adapter: String,
    model: RifeModel,
    workspaces: Vec<((u32, u32), RifeWorkspace)>,
}

impl StrideMeasurer {
    /// Starts a device of its own and compiles RIFE on it, with Practical-RIFE's bilinear blend: the prototype's,
    /// which the method was chosen on and the strides were first measured with. The in-betweens' nearest blend
    /// gives the in-between other edges, so other feet pixels pass the alpha test (Classic body 1's west stride
    /// 1.935 tiles instead of 1.919).
    pub fn new() -> eyre::Result<Self> {
        let (gpu, adapter) = own_device()?;
        // On the shader cores in f32, as PyTorch computes the flow, so a stride does not depend on the device.
        let model = RifeModel::with_bilinear_final_warp(&gpu.device, ConvUnits::ShaderCores)
            .map_err(|error| eyre::eyre!("RIFE: {error}"))?;
        Ok(Self { gpu, adapter, model, workspaces: Vec::new() })
    }

    /// The adapter measuring: its name, backend and driver.
    pub fn adapter(&self) -> &str {
        &self.adapter
    }

    /// The workspace of frames of this size, kept by its padded size.
    fn workspace(&mut self, width: u32, height: u32) -> eyre::Result<&RifeWorkspace> {
        let (width, height) = (width.div_ceil(RIFE_SIZE_MULTIPLE) * RIFE_SIZE_MULTIPLE,
            height.div_ceil(RIFE_SIZE_MULTIPLE) * RIFE_SIZE_MULTIPLE);
        let index = match self.workspaces.iter().position(|(size, _)| *size == (width, height)) {
            Some(index) => index,
            None => {
                if self.workspaces.len() >= MAX_CACHED_WORKSPACES {
                    self.workspaces.remove(0);
                }
                let workspace = RifeWorkspace::new(&self.model, &self.gpu.device, width, height)
                    .map_err(|error| eyre::eyre!("RIFE workspace {width}x{height}: {error}"))?;
                workspace.set_timestep(&self.gpu.queue, MEASURE_SLOT, MEASURE_TIMESTEP);
                self.workspaces.push(((width, height), workspace));
                self.workspaces.len() - 1
            }
        };
        Ok(&self.workspaces[index].1)
    }

    /// Flow for each adjacent pair in playback order. With `cyclic`, the last pair leads back to the first frame.
    pub fn clip_flow(&mut self, frames: &[StrideFrame<'_>], cyclic: bool) -> eyre::Result<Option<ClipFlow>> {
        let count = frames.len();
        if count < 2 {
            return Ok(None);
        }
        let pair_count = if cyclic { count } else { count - 1 };
        let bounds = (|| {
            let left = frames.iter().map(|frame| -frame.anchor_x).min()? - CANVAS_MARGIN;
            let top = frames.iter().map(|frame| -frame.anchor_y).min()? - CANVAS_MARGIN;
            let right = frames.iter().map(|frame| i32::from(frame.width) - frame.anchor_x).max()? + CANVAS_MARGIN;
            let bottom = frames.iter().map(|frame| i32::from(frame.height) - frame.anchor_y).max()? + CANVAS_MARGIN;
            Some((left, top, right, bottom))
        })();
        let Some((left, top, right, bottom)) = bounds else { return Ok(None) };
        let (width, height) = self.workspace((right - left) as u32, (bottom - top) as u32)?.size();
        let plane = (width * height) as usize;
        let image_floats = RIFE_IMAGE_CHANNELS as usize * plane;

        // Every frame's channels on the canvas: RGB over grey, premultiplied RGB, alpha. The grey covers the whole
        // canvas, not the padding, as in the prototype: grey on each frame's own rectangle alone changes the flow
        // near the feet.
        let mut images = vec![0f32; count * image_floats];
        for (frame, image) in frames.iter().zip(images.chunks_exact_mut(image_floats)) {
            for channel in 0..3 {
                for row in image[channel * plane..][..plane].chunks_exact_mut(width as usize)
                    .take((bottom - top) as usize) {
                    row[..(right - left) as usize].fill(BACKDROP_GREY);
                }
            }
            let (frame_width, frame_height) = (usize::from(frame.width), usize::from(frame.height));
            let x0 = (-frame.anchor_x - left) as usize;
            let y0 = (-frame.anchor_y - top) as usize;
            for y in 0..frame_height {
                for x in 0..frame_width {
                    let texel = &frame.rgba[(y * frame_width + x) * RGBA_BYTES..][..RGBA_BYTES];
                    let alpha = f32::from(texel[3]) / MAX_CHANNEL;
                    let at = (y0 + y) * width as usize + x0 + x;
                    for channel in 0..3 {
                        let premultiplied = f32::from(texel[channel]) / MAX_CHANNEL * alpha;
                        image[channel * plane + at] = premultiplied + BACKDROP_GREY * (1.0 - alpha);
                        image[(3 + channel) * plane + at] = premultiplied;
                    }
                    image[(RIFE_IMAGE_CHANNELS as usize - 1) * plane + at] = alpha;
                }
            }
        }

        let device = &self.gpu.device;
        let upload = wgpu::util::DeviceExt::create_buffer_init(device, &wgpu::util::BufferInitDescriptor {
            label: Some("stride frames"), contents: bytemuck::cast_slice(&images), usage: wgpu::BufferUsages::COPY_SRC,
        });
        let workspace = &self.workspaces.iter().find(|(size, _)| *size == (width, height))
            .expect("the workspace just made or kept").1;
        let pair_bytes = workspace.flow_and_alpha_bytes();
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("clip flow"), size: pair_bytes * pair_count as u64, mapped_at_creation: false,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        });
        let image_bytes = image_floats as u64 * F32_BYTES;
        let mut encoder = device.create_command_encoder(&Default::default());
        for index in 0..pair_count {
            let next = (index + 1) % count;
            encoder.copy_buffer_to_buffer(&upload, index as u64 * image_bytes, workspace.input(), 0, image_bytes);
            encoder.copy_buffer_to_buffer(&upload, next as u64 * image_bytes, workspace.input(), image_bytes,
                image_bytes);
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                workspace.encode().iter().chain(workspace.interpolate(MEASURE_SLOT))
                    .for_each(|dispatch| dispatch.record(&mut pass));
            }
            workspace.copy_flow_and_alpha(&mut encoder, &readback, index as u64 * pair_bytes);
        }
        self.gpu.queue.submit([encoder.finish()]);
        let slice = readback.slice(..);
        let (sender, receiver) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(POLL_TIMEOUT) })
            .map_err(|error| eyre::eyre!("wait for the GPU: {error}"))?;
        receiver.recv().wrap_err("the flow readback was dropped")?.wrap_err("map the flow readback")?;
        let values: Vec<f32> = bytemuck::cast_slice(&slice.get_mapped_range()
            .map_err(|error| eyre::eyre!("read the flow: {error}"))?).to_vec();
        readback.unmap();

        Ok(Some(ClipFlow { origin: [left, top], size: [width, height], values }))
    }

    /// The body's travel over one cycle of `clip`, in screen pixels along `(ux, uy)` in the clip's stored frames;
    /// none when an in-between shows no body.
    fn travel_px(&mut self, clip: &StrideClip, ux: f32, uy: f32) -> eyre::Result<Option<f32>> {
        let Some(flow) = self.clip_flow(&clip.frames, true)? else { return Ok(None) };
        let [width, height] = flow.size;
        let plane = (width * height) as usize;
        let mut travel = 0.0;
        let mut along = Vec::new();
        for pair in flow.pairs() {
            let [to_first_x, to_first_y, to_second_x, to_second_y] =
                std::array::from_fn(|channel| &pair[channel * plane..][..plane]);
            let alpha = &pair[RIFE_FLOW_CHANNELS as usize * plane..][..plane];
            let rows = (0..plane).filter(|&at| alpha[at] > OPAQUE_ALPHA).map(|at| at / width as usize);
            let (top, bottom) = rows.fold((usize::MAX, 0), |(top, bottom), row| (top.min(row), bottom.max(row)));
            if top > bottom {
                return Ok(None);
            }
            let feet_from = bottom as f32 - FEET_BAND * (bottom - top) as f32;
            along.clear();
            along.extend((0..plane)
                .filter(|&at| alpha[at] > OPAQUE_ALPHA && (at / width as usize) as f32 >= feet_from)
                .map(|at| (to_second_x[at] - to_first_x[at]) * ux + (to_second_y[at] - to_first_y[at]) * uy));
            travel -= percentile(&mut along, TRAVEL_PERCENTILE);
        }
        Ok(Some(travel))
    }

    /// Measures the clips of a movement in several facings (the side ones; `None` where a facing has no frames), in
    /// side tiles.
    pub fn measure<const FACINGS: usize>(&mut self, clips: &[Option<StrideClip>; FACINGS])
        -> eyre::Result<Measurement<FACINGS>> {
        let mut facings = [None; FACINGS];
        for (facing, clip) in facings.iter_mut().zip(clips) {
            let Some(clip) = clip.as_ref() else { continue };
            eyre::ensure!(clip.facing < FACING_COUNT, "facing {} of {FACING_COUNT}", clip.facing);
            let (mut ux, uy, _) = travel_direction(clip.facing);
            if clip.mirrored {
                ux = -ux;
            }
            *facing = self.travel_px(clip, ux, uy)?.map(|travel| travel / SIDE_TILE_PX);
        }
        Ok(Measurement::of_facings(facings))
    }
}

/// A clip's measurement: the stride of each facing that measured, and the verdict.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measurement<const FACINGS: usize> {
    pub facings: [Option<f32>; FACINGS],
    /// How far the facings' strides spread (largest minus smallest) as a fraction of their median, for the log.
    pub spread: Option<f32>,
    /// The stride in tiles, or why the clip has none.
    pub stride: Result<f32, &'static str>,
}

impl<const FACINGS: usize> Measurement<FACINGS> {
    pub(crate) fn of_facings(facings: [Option<f32>; FACINGS]) -> Self {
        let mut strides: Vec<f32> = facings.iter().flatten().copied().collect();
        if strides.len() < MIN_FACINGS {
            return Self { facings, spread: None, stride: Err("too few facings") };
        }
        let median = percentile(&mut strides, PERCENT / 2.0);
        let spread = (median > 0.0).then(|| (strides[strides.len() - 1] - strides[0]) / median);
        let stride = if median <= 0.0 {
            Err("not positive")
        } else if median < MIN_STRIDE_TILES {
            Err("too short")
        } else {
            Ok(median)
        };
        Self { facings, spread, stride }
    }

    /// `ok`, or why the clip has no stride.
    pub fn verdict(&self) -> &'static str {
        self.stride.err().unwrap_or("ok")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a RIFE compute adapter; run explicitly for changes to clip flow"]
    fn clip_flow_recovers_translation_between_different_crops() {
        use image::{Rgba, RgbaImage};

        const MOTIF_SIZE: (u32, u32) = (41, 39);
        const FRAME_LAYOUT: [((u16, u16), (u32, u32), (i32, i32)); 2] =
            [((58, 64), (9, 17), (25, 32)), ((53, 52), (7, 5), (19, 23))];
        const MIN_INTERIOR_ALPHA: f32 = 0.85;
        const TOLERANCE_PX: f32 = 1.5;

        let motif = RgbaImage::from_fn(MOTIF_SIZE.0, MOTIF_SIZE.1, |x, y| {
            let color = match (x, y) {
                (5..=18, 7..=18) => [234, 187, 86, 255],
                (17..=35, 14..=32) => [39, 197, 137, 255],
                (1..=39, 1..=37) => [137, 75, 171, 255],
                _ => [0, 0, 0, 0],
            };
            Rgba(color)
        });
        let frames = FRAME_LAYOUT.map(|((width, height), (left, top), _)| {
            let mut canvas = RgbaImage::new(u32::from(width), u32::from(height));
            image::imageops::replace(&mut canvas, &motif, i64::from(left), i64::from(top));
            canvas
        });
        let input = std::array::from_fn::<_, { FRAME_LAYOUT.len() }, _>(|i| {
            let ((width, height), _, (anchor_x, anchor_y)) = FRAME_LAYOUT[i];
            StrideFrame { width, height, anchor_x, anchor_y, rgba: frames[i].as_raw() }
        });
        let mut rife = StrideMeasurer::new().unwrap();
        let open = rife.clip_flow(&input, false).unwrap().unwrap();
        let cyclic = rife.clip_flow(&input, true).unwrap().unwrap();
        assert_eq!(open.origin, [-33, -40]);
        assert_eq!(open.size, cyclic.size);
        assert_eq!(open.pairs().count(), 1);
        let [forward, reverse]: [&[f32]; 2] = cyclic.pairs().collect::<Vec<_>>().try_into().unwrap();
        assert_eq!(open.pairs().next().unwrap(), forward);
        let plane = open.size[0] as usize * open.size[1] as usize;
        for (pair, expected) in [(forward, [4.0, -3.0]), (reverse, [-4.0, 3.0])] {
            for (axis, target) in expected.into_iter().enumerate() {
                let mut deltas: Vec<_> = (0..plane).filter(|&i| pair[RIFE_FLOW_CHANNELS as usize * plane + i]
                    > MIN_INTERIOR_ALPHA).map(|i| pair[(axis + 2) * plane + i] - pair[axis * plane + i]).collect();
                assert!(!deltas.is_empty(), "RIFE lost the translated motif");
                let median = percentile(&mut deltas, PERCENT / 2.0);
                assert!((median - target).abs() <= TOLERANCE_PX, "axis {axis}: expected {target}, got {median}");
            }
        }
    }

    #[test]
    fn the_side_facings_travel_across_the_screen_a_tile_at_a_time() {
        let (x, y, px) = travel_direction(5);
        assert!((x + 1.0).abs() < 1e-6 && y.abs() < 1e-6 && (px - 2.0 * HALF_TILE_PX).abs() < 1e-4);
        let (x, y, px) = travel_direction(4);
        assert!((x + y).abs() < 1e-6 && y > 0.0 && (px - 2.0f32.sqrt() * HALF_TILE_PX).abs() < 1e-4);
        let (x, y, _) = travel_direction(6);
        assert!((x - y).abs() < 1e-6 && y < 0.0);
    }

    #[test]
    fn a_percentile_interpolates_as_numpy() {
        let mut values = [4.0, 1.0, 3.0, 2.0];
        assert!((percentile(&mut values, 10.0) - 1.3).abs() < 1e-6);
        assert!((percentile(&mut values, 50.0) - 2.5).abs() < 1e-6);
    }

    #[test]
    fn a_stride_is_the_median_of_at_least_two_facings_and_long_enough() {
        let stride = |facings| Measurement::<3>::of_facings(facings).stride;
        assert_eq!(stride([Some(1.0), Some(2.0), Some(4.0)]), Ok(2.0));
        assert_eq!(stride([Some(1.0), None, Some(2.0)]), Ok(1.5));
        assert_eq!(stride([Some(1.0), None, None]), Err("too few facings"));
        assert_eq!(stride([Some(0.1), Some(0.2), None]), Err("too short"));
        assert_eq!(stride([Some(-1.0), Some(0.5), None]), Err("not positive"));
    }
}
