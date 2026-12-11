//! The statistics of the sprites of an atlas, read on the GPU from its texels: over a sprite's opaque texels (alpha at
//! least the pass's `min_alpha`), their alpha-weighted mean colour, their bounding box, and the share of that box they
//! cover. Dynamapper keeps a record per art sprite, computed as each atlas page is uploaded: its art shader blends the
//! far-zoom art toward the mean and sizes the radar dots by the box and the coverage. The records stay on the GPU; the
//! shaders that read them decode the layout `sprite_stats.wgsl` documents.

use wgpu::util::DeviceExt;

use crate::SourceRect;

/// Bytes of a sprite's record in the output buffer: four u32.
pub const SPRITE_STATS_RECORD_BYTES: u64 = 16;

const SHADER: &str = include_str!("../shaders/sprite_stats/sprite_stats.wgsl");
const ENTRY: &str = "sprite_stats";
const MIN_ALPHA_CONSTANT: &str = "MIN_ALPHA";

/// A sprite to measure: where it lies in the atlas, and the record its statistics go to.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct SpriteStatsJob {
    layer: u32,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    record: u32,
    _pad: [u32; 2],
}

impl SpriteStatsJob {
    pub fn new(sprite: SourceRect, record: u32) -> Self {
        let SourceRect { layer, x, y, width, height } = sprite;
        Self { layer, x, y, width, height, record, _pad: [0; 2] }
    }
}

/// The compiled pass.
pub struct SpriteStats {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
}

impl SpriteStats {
    /// Compiles the pass for an atlas whose texels count as opaque from `min_alpha`.
    pub fn new(device: &wgpu::Device, min_alpha: f32) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(ENTRY), source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding, visibility: wgpu::ShaderStages::COMPUTE, ty, count: None,
        };
        let storage = |read_only| wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only }, has_dynamic_offset: false, min_binding_size: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(ENTRY),
            entries: &[
                entry(0, wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2Array, multisampled: false,
                }),
                entry(1, storage(true)),
                entry(2, storage(false)),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(ENTRY), bind_group_layouts: &[Some(&layout)], immediate_size: 0,
        });
        let constants = [(MIN_ALPHA_CONSTANT, f64::from(min_alpha))];
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(ENTRY), layout: Some(&pipeline_layout), module: &module, entry_point: Some(ENTRY),
            compilation_options: wgpu::PipelineCompilationOptions { constants: &constants, ..Default::default() },
            cache: None,
        });
        Self { layout, pipeline }
    }

    /// Records the statistics of the sprites of `jobs` in `atlas` (a 2D array view of a float format) into their
    /// records of `records` (a storage buffer of `SPRITE_STATS_RECORD_BYTES` records).
    pub fn record(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, atlas: &wgpu::TextureView,
        jobs: &[SpriteStatsJob], records: &wgpu::Buffer) {
        let Ok(count) = u32::try_from(jobs.len()) else {
            panic!("{} sprite statistics jobs in one record", jobs.len());
        };
        if count == 0 {
            return;
        }
        let jobs = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("sprite stats jobs"), contents: bytemuck::cast_slice(jobs),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(ENTRY), layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(atlas) },
                wgpu::BindGroupEntry { binding: 1, resource: jobs.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: records.as_entire_binding() },
            ],
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some(ENTRY), timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        // A workgroup a job, those past the device's most along x in further rows.
        let width = count.min(device.limits().max_compute_workgroups_per_dimension);
        pass.dispatch_workgroups(width, count.div_ceil(width), 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPAQUE: f32 = 0.5;
    const LAYERS: u32 = 2;
    const ATLAS_SIDE: u32 = 64;
    const TEXEL_BYTES: usize = 4;
    const RECORDS: usize = 3;
    /// The f16 and unorm16 records' precision.
    const TOLERANCE: f32 = 1e-3;
    /// How far a GPU's sRGB decode may stray from the formula, a fraction of an 8-bit step (RADV reads 188 as 0.5039,
    /// the formula gives 0.5029, a sixth of the step there).
    const SRGB_DECODE_TOLERANCE: f32 = 2e-3;
    const POLL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

    fn gpu() -> Option<crate::Gpu> {
        crate::own_device().ok().map(|(gpu, _)| gpu)
    }

    fn srgb_to_linear(value: u8) -> f32 {
        let value = f32::from(value) / 255.0;
        if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
    }

    /// A sprite's record decoded: mean, coverage, box min, box max.
    fn decode(record: [u32; 4]) -> ([f32; 3], f32, [f32; 2], [f32; 2]) {
        let half = |word: u32, shift: u32| f16_to_f32((word >> shift) as u16);
        let unorm = |word: u32, shift: u32| f32::from((word >> shift) as u16) / f32::from(u16::MAX);
        ([half(record[0], 0), half(record[0], 16), half(record[1], 0)], half(record[1], 16),
            [unorm(record[2], 0), unorm(record[2], 16)], [unorm(record[3], 0), unorm(record[3], 16)])
    }

    fn f16_to_f32(bits: u16) -> f32 {
        let (sign, exponent, mantissa) = (bits >> 15, (bits >> 10) & 0x1f, bits & 0x3ff);
        let magnitude = match exponent {
            0 => f32::from(mantissa) * 2f32.powi(-24),
            _ => (1.0 + f32::from(mantissa) / 1024.0) * 2f32.powi(i32::from(exponent) - 15),
        };
        if sign == 1 { -magnitude } else { magnitude }
    }

    fn close(actual: f32, expected: f32) -> bool {
        (actual - expected).abs() <= TOLERANCE * expected.abs().max(1.0)
    }

    /// Three sprites on the second layer of an sRGB atlas: a few opaque texels and one below the cut, one without an
    /// opaque texel, and one larger than a workgroup's lanes, all opaque.
    #[test]
    fn measures_the_opaque_texels_of_each_sprite() {
        let Some(gpu) = gpu() else {
            println!("skipped: no GPU adapter");
            return;
        };
        let mut texels = vec![0u8; (ATLAS_SIDE * ATLAS_SIDE * LAYERS) as usize * TEXEL_BYTES];
        let mut put = |x: u32, y: u32, rgba: [u8; 4]| {
            let at = ((ATLAS_SIDE * ATLAS_SIDE + y * ATLAS_SIDE + x) as usize) * TEXEL_BYTES;
            texels[at..at + TEXEL_BYTES].copy_from_slice(&rgba);
        };
        // Sprite 0, 8 x 8 at (8, 4): red, half-opaque blue and green texels opaque, one texel under the cut.
        put(8 + 2, 4 + 1, [255, 0, 0, 255]);
        put(8 + 5, 4 + 1, [0, 0, 255, 128]);
        put(8 + 2, 4 + 6, [0, 255, 0, 255]);
        put(8 + 7, 4 + 7, [255, 255, 255, 100]);
        // Sprite 1, 4 x 4 at (0, 0): nothing opaque. Sprite 2, 40 x 30 at (20, 30): all grey.
        put(1, 1, [255, 255, 255, 100]);
        const GREY: u8 = 188;
        for y in 30..60 {
            for x in 20..60 {
                put(x, y, [GREY, GREY, GREY, 255]);
            }
        }
        let texture = gpu.device.create_texture_with_data(&gpu.queue, &wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: ATLAS_SIDE, height: ATLAS_SIDE, depth_or_array_layers: LAYERS },
            mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb, usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        }, wgpu::util::TextureDataOrder::LayerMajor, &texels);
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default()
        });
        let rect = |x, y, width, height| SourceRect { layer: 1, x, y, width, height };
        let jobs = [SpriteStatsJob::new(rect(8, 4, 8, 8), 2), SpriteStatsJob::new(rect(0, 0, 4, 4), 0),
            SpriteStatsJob::new(rect(20, 30, 40, 30), 1)];
        // The records start dirty, so the empty sprite's zeros are written.
        let records = gpu.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None, contents: &[0xff; RECORDS * SPRITE_STATS_RECORD_BYTES as usize],
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        });
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None, size: records.size(), usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let stats = SpriteStats::new(&gpu.device, OPAQUE);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        stats.record(&gpu.device, &mut encoder, &view, &jobs, &records);
        encoder.copy_buffer_to_buffer(&records, 0, &readback, 0, records.size());
        gpu.queue.submit([encoder.finish()]);
        readback.slice(..).map_async(wgpu::MapMode::Read, |result| result.unwrap());
        gpu.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(POLL_TIMEOUT) }).unwrap();
        let words: Vec<u32> = bytemuck::cast_slice(&readback.slice(..).get_mapped_range().unwrap()).to_vec();
        let record = |index: usize| -> [u32; 4] { words[index * 4..index * 4 + 4].try_into().unwrap() };

        assert_eq!(record(0), [0; 4], "a sprite without an opaque texel has no statistics");

        let (mean, coverage, box_min, box_max) = decode(record(2));
        let blue_alpha = 128.0 / 255.0;
        let alpha_sum = 2.0 + blue_alpha;
        for (channel, expected) in [1.0 / alpha_sum, 1.0 / alpha_sum, blue_alpha / alpha_sum].into_iter().enumerate() {
            assert!(close(mean[channel], expected), "mean {mean:?}, channel {channel} expected {expected}");
        }
        // The box spans x 2..6 and y 1..7 of the 8 x 8 sprite: 24 texels, 3 of them opaque.
        assert!(close(coverage, 3.0 / 24.0), "coverage {coverage}");
        for (actual, expected) in box_min.into_iter().chain(box_max).zip([2.0, 1.0, 6.0, 7.0]) {
            assert!(close(actual, expected / 8.0), "box {box_min:?} {box_max:?}");
        }

        let (mean, coverage, box_min, box_max) = decode(record(1));
        assert!(mean.iter().all(|&channel| (channel - srgb_to_linear(GREY)).abs() <= SRGB_DECODE_TOLERANCE),
            "mean {mean:?}, expected {}", srgb_to_linear(GREY));
        assert!(close(coverage, 1.0) && box_min == [0.0; 2] && box_max == [1.0; 2],
            "coverage {coverage}, box {box_min:?} {box_max:?}");
    }
}
