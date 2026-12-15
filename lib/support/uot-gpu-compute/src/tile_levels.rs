//! The blurred copies of the repeating textures of an atlas: level k is the texture shrunk by 2^k, each texel a tent of
//! the level before it, read around the texture's edges so that no neighbour on the atlas leaks in and the copy repeats
//! as the texture does. Dynamapper's land shader blurs a ground texture with a tap of the two levels nearest its radius,
//! where it took nine taps of the texture.
//!
//! The levels are the mips of a texture of half the atlas's size, Rgba8Unorm, `TILE_LEVELS` of them. A texture whose
//! corner on the atlas is no multiple of 2^k lies at the next texel of level k (`level_origin`), so a shader samples a
//! level on its own, never between two by the sampler. The textures need a gap of a few texels between them for
//! that: `level_origin` of one never falls into the one before when their corners are at least the texture's size apart.

use crate::SourceRect;

/// The levels: level k, from 1, is the atlas shrunk by 2^k.
pub const TILE_LEVELS: u32 = 4;
/// The format of the levels' texture: the colours as the atlas holds them, sRGB-encoded.
pub const TILE_LEVELS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

const SHADER: &str = include_str!("../shaders/tile_levels/tile_levels.wgsl");
const ENTRY: &str = "tile_level";
/// The shader's workgroup side.
const WORKGROUP_SIDE: u32 = 8;

/// `Job` in the shader.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Job {
    source_origin: [u32; 2],
    source_size: [u32; 2],
    target_origin: [u32; 2],
    layer: u32,
    padding: u32,
}

/// Where a texture whose corner on the atlas is `origin` starts on level `level`, along one axis.
pub fn level_origin(origin: u32, level: u32) -> u32 {
    origin.div_ceil(1 << level)
}

/// The compiled pass.
pub struct TileLevels {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
}

impl TileLevels {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(ENTRY), source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding, visibility: wgpu::ShaderStages::COMPUTE, ty, count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(ENTRY),
            entries: &[
                entry(0, wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2Array, multisampled: false,
                }),
                entry(1, wgpu::BindingType::StorageTexture {
                    access: wgpu::StorageTextureAccess::WriteOnly, format: TILE_LEVELS_FORMAT,
                    view_dimension: wgpu::TextureViewDimension::D2Array,
                }),
                entry(2, wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: true,
                    min_binding_size: wgpu::BufferSize::new(size_of::<Job>() as u64),
                }),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(ENTRY), bind_group_layouts: &[Some(&layout)], immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(ENTRY), layout: Some(&pipeline_layout), module: &module, entry_point: Some(ENTRY),
            compilation_options: Default::default(), cache: None,
        });
        Self { layout, pipeline }
    }

    /// Records the levels of the textures `tiles` of `atlas` (a 2D array view of sRGB-encoded colours in a linear
    /// format) into `levels`, a texture of `TILE_LEVELS_FORMAT` with as many layers, half the atlas's size and
    /// `TILE_LEVELS` mips. A tile's sides are multiples of 2^`TILE_LEVELS`.
    pub fn record(&self, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder,
        atlas: &wgpu::TextureView, levels: &wgpu::Texture, tiles: &[SourceRect]) {
        if tiles.is_empty() {
            return;
        }
        // Every level's jobs, level after level, each at a dynamic offset.
        let stride = (size_of::<Job>() as u32).next_multiple_of(device.limits().min_uniform_buffer_offset_alignment);
        let mut bytes = vec![0u8; stride as usize * tiles.len() * TILE_LEVELS as usize];
        let slots = bytes.chunks_exact_mut(stride as usize);
        for (slot, (level, tile)) in slots.zip((1..=TILE_LEVELS).flat_map(|level| tiles.iter().map(move |tile| (level, tile)))) {
            let job = Job {
                source_origin: [tile.x, tile.y].map(|origin| level_origin(origin, level - 1)),
                source_size: [tile.width, tile.height].map(|side| side >> (level - 1)),
                target_origin: [tile.x, tile.y].map(|origin| level_origin(origin, level)),
                layer: tile.layer,
                padding: 0,
            };
            slot[..size_of::<Job>()].copy_from_slice(bytemuck::bytes_of(&job));
        }
        let jobs = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tile levels jobs"), size: bytes.len() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false,
        });
        queue.write_buffer(&jobs, 0, &bytes);
        let view = |level: u32| levels.create_view(&wgpu::TextureViewDescriptor {
            label: Some("tile level"), dimension: Some(wgpu::TextureViewDimension::D2Array),
            base_mip_level: level - 1, mip_level_count: Some(1), ..Default::default()
        });
        let views: Vec<wgpu::TextureView> = (1..=TILE_LEVELS).map(view).collect();
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some(ENTRY), timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        for level in 1..=TILE_LEVELS {
            let index = level as usize - 1;
            let source = if level == 1 { atlas } else { &views[index - 1] };
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(ENTRY), layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(source) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&views[index]) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &jobs, offset: 0, size: wgpu::BufferSize::new(size_of::<Job>() as u64),
                    }) },
                ],
            });
            for (tile_index, tile) in tiles.iter().enumerate() {
                pass.set_bind_group(0, &bind_group, &[(index * tiles.len() + tile_index) as u32 * stride]);
                pass.dispatch_workgroups((tile.width >> level).div_ceil(WORKGROUP_SIDE),
                    (tile.height >> level).div_ceil(WORKGROUP_SIDE), 1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::util::DeviceExt;

    const ATLAS_SIDE: u32 = 128;
    const LAYERS: u32 = 2;
    const TEXEL_BYTES: usize = 4;
    const POLL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);
    /// 8-bit rounding of each level.
    const TOLERANCE: i32 = 2;

    /// The textures of a page stay apart on every level, at corners the levels do not divide.
    #[test]
    fn level_origins_keep_the_textures_apart() {
        const SPACING: u32 = 72;
        const SIDE: u32 = 64;
        for level in 1..=TILE_LEVELS {
            for at in 0..16 {
                let origin = 4 + at * SPACING;
                assert!(level_origin(origin, level) + (SIDE >> level) <= level_origin(origin + SPACING, level));
            }
        }
    }

    /// A texture of one colour stays that colour on every level whatever surrounds it, and stripes repeating along x
    /// average to their linear mean from the level whose texel covers them.
    #[test]
    fn levels_average_a_repeating_texture() {
        let Ok((gpu, _)) = crate::own_device() else {
            println!("skipped: no GPU adapter");
            return;
        };
        const FLAT: [u8; 4] = [90, 140, 30, 255];
        const AROUND: [u8; 4] = [255, 0, 255, 255];
        let flat = SourceRect { layer: 1, x: 4, y: 12, width: 32, height: 48 };
        let stripes = SourceRect { layer: 1, x: 44, y: 12, width: 64, height: 32 };
        let inside = |tile: &SourceRect, x, y| x >= tile.x && y >= tile.y && x < tile.x + tile.width && y < tile.y + tile.height;
        let texels: Vec<u8> = (0..LAYERS).flat_map(|layer| (0..ATLAS_SIDE).flat_map(move |y| (0..ATLAS_SIDE).flat_map(move |x| {
            if layer == 1 && inside(&flat, x, y) {
                FLAT
            } else if layer == 1 && inside(&stripes, x, y) {
                if (x - stripes.x) % 2 == 0 { [0, 0, 0, 255] } else { [255, 255, 255, 255] }
            } else {
                AROUND
            }
        }))).collect();
        let extent = |side| wgpu::Extent3d { width: side, height: side, depth_or_array_layers: LAYERS };
        let atlas = gpu.device.create_texture_with_data(&gpu.queue, &wgpu::TextureDescriptor {
            label: None, size: extent(ATLAS_SIDE), mip_level_count: 1, sample_count: 1,
            dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[],
        }, wgpu::util::TextureDataOrder::LayerMajor, &texels);
        let levels = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: None, size: extent(ATLAS_SIDE / 2), mip_level_count: TILE_LEVELS, sample_count: 1,
            dimension: wgpu::TextureDimension::D2, format: TILE_LEVELS_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::COPY_SRC, view_formats: &[],
        });
        let view = atlas.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default()
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        TileLevels::new(&gpu.device).record(&gpu.device, &gpu.queue, &mut encoder, &view, &levels, &[flat, stripes]);
        let readbacks: Vec<(u32, u32, wgpu::Buffer)> = (1..=TILE_LEVELS).map(|level| {
            let side = ATLAS_SIDE >> level;
            let row = (side * TEXEL_BYTES as u32).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
            let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: None, size: u64::from(row * side), usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo { texture: &levels, mip_level: level - 1,
                    origin: wgpu::Origin3d { x: 0, y: 0, z: 1 }, aspect: wgpu::TextureAspect::All },
                wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout {
                    offset: 0, bytes_per_row: Some(row), rows_per_image: None } },
                wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 });
            (level, row, buffer)
        }).collect();
        gpu.queue.submit([encoder.finish()]);
        for (_, _, buffer) in &readbacks {
            buffer.slice(..).map_async(wgpu::MapMode::Read, |result| result.unwrap());
        }
        gpu.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(POLL_TIMEOUT) }).unwrap();
        // Half black and half white in linear light, sRGB-encoded.
        const HALF_LIGHT: u8 = 188;
        for (level, row, buffer) in &readbacks {
            let bytes = buffer.slice(..).get_mapped_range().unwrap().to_vec();
            for (tile, expected) in [(flat, FLAT), (stripes, [HALF_LIGHT, HALF_LIGHT, HALF_LIGHT, 255])] {
                for y in 0..tile.height >> level {
                    for x in 0..tile.width >> level {
                        let (tx, ty) = (level_origin(tile.x, *level) + x, level_origin(tile.y, *level) + y);
                        let at = (ty * row) as usize + tx as usize * TEXEL_BYTES;
                        for channel in 0..TEXEL_BYTES {
                            assert!((i32::from(bytes[at + channel]) - i32::from(expected[channel])).abs() <= TOLERANCE,
                                "level {level} texel {x},{y} of {tile:?}: {:?}, expected {expected:?}",
                                &bytes[at..at + TEXEL_BYTES]);
                        }
                    }
                }
            }
        }
    }
}
