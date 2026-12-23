//! The statistics of the sprites of an atlas, read on the GPU from its texels: over a sprite's opaque texels (alpha at
//! least the pass's `min_alpha`), their alpha-weighted mean colour, their bounding box, and the share of that box they
//! cover; whether the sprite is a cutout, its every texel opaque or of alpha 0; and the sprite's levels, its copies
//! shrunk by 2^`SPRITE_FIRST_LEVEL` to 2^`SPRITE_LAST_LEVEL`, each texel the mean of its block of the sprite's own
//! texels by the same rule, so that no neighbour on the atlas leaks in. A sprite may have a mask of its grey texels,
//! which the caller keeps in the levels buffer: its record names it, and its levels come with the grey in each of their
//! texels.
//! Dynamapper keeps a record per art sprite and the levels of each page's sprites, computed as each atlas page is
//! uploaded: its art shader draws the far-zoom art from the levels and sizes the radar dots by the box and the
//! coverage. The records and levels stay on the GPU; the shaders that read them decode the layouts
//! `sprite_stats.wgsl` documents.

use wgpu::util::DeviceExt;

use crate::SourceRect;

/// Bytes of a sprite's record in the output buffer: eight u32.
pub const SPRITE_STATS_RECORD_BYTES: u64 = 32;
/// The first and last levels a sprite's levels hold: level k is the sprite shrunk by 2^k.
pub const SPRITE_FIRST_LEVEL: u32 = 2;
pub const SPRITE_LAST_LEVEL: u32 = 5;
/// Bytes of a level texel: its colour, sRGB-encoded, and coverage, a byte each.
pub const SPRITE_LEVEL_TEXEL_BYTES: u64 = 4;

const SHADER: &str = include_str!("../shaders/sprite_stats/sprite_stats.wgsl");
const ENTRY: &str = "sprite_stats";
const MIN_ALPHA_CONSTANT: &str = "MIN_ALPHA";
/// `SpriteStatsJob::flags`: the job writes the sprite's levels (`JOB_WRITES_LEVELS` in the shader).
const JOB_WRITES_LEVELS: u32 = 1;

/// The texels of the levels of a sprite of `width` x `height`: level k is ceil(width / 2^k) x ceil(height / 2^k).
pub fn sprite_level_texels(width: u32, height: u32) -> u32 {
    (SPRITE_FIRST_LEVEL..=SPRITE_LAST_LEVEL).map(|level| width.div_ceil(1 << level) * height.div_ceil(1 << level)).sum()
}

/// The words, of a level texel's size, that the levels of a sprite of `width` x `height` take: their texels, and for a
/// sprite with a mask the grey in each of them and in the whole sprite.
pub fn sprite_level_words(width: u32, height: u32, masked: bool) -> u32 {
    let texels = sprite_level_texels(width, height);
    if masked { 2 * texels + 1 } else { texels }
}

/// A sprite to measure: where it lies in the atlas, the record its statistics go to, where its levels go, and the
/// mask of its grey texels.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct SpriteStatsJob {
    layer: u32,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    record: u32,
    levels: u32,
    mask: u32,
    flags: u32,
}

/// `SpriteStatsJob::mask` and the record's word: the sprite has no mask.
const NO_MASK: u32 = 0;

impl SpriteStatsJob {
    /// The job of `sprite`, its statistics into `record` and its levels (`sprite_level_words`) from word `levels`.
    pub fn new(sprite: SourceRect, record: u32, levels: u32) -> Self {
        let SourceRect { layer, x, y, width, height } = sprite;
        Self { layer, x, y, width, height, record, levels, mask: NO_MASK, flags: JOB_WRITES_LEVELS }
    }

    /// The job, its levels written by another job of the same rectangle, with a mask if it has one: its record points
    /// at them.
    pub fn sharing_levels(self) -> Self {
        Self { flags: self.flags & !JOB_WRITES_LEVELS, ..self }
    }

    /// The job of a sprite with a mask of its grey texels, written before the pass from word `mask` of the levels
    /// buffer, past 0: a bit a texel, in rows of whole words from each word's lowest bit.
    pub fn with_mask(self, mask: u32) -> Self {
        assert_ne!(mask, NO_MASK, "a mask at the word that stands for none");
        Self { mask, ..self }
    }

    /// The job, its levels and its mask `base` words farther.
    pub fn with_levels_base(self, base: u32) -> Self {
        let mask = if self.mask == NO_MASK { NO_MASK } else { self.mask + base };
        Self { levels: self.levels + base, mask, ..self }
    }

    /// Where the job's levels end, in words.
    pub fn levels_end(&self) -> u32 {
        self.levels + sprite_level_words(self.width, self.height, self.mask != NO_MASK)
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
                entry(3, storage(false)),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(ENTRY), bind_group_layouts: &[Some(&layout)], immediate_size: 0,
        });
        let constants = [(MIN_ALPHA_CONSTANT, f64::from(min_alpha))];
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(ENTRY), layout: Some(&pipeline_layout), module: &module, entry_point: Some(ENTRY),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &constants,
                // Not zeroed (FXC took about 40 s to compile that): the shader writes every workgroup element first.
                zero_initialize_workgroup_memory: false,
            },
            cache: None,
        });
        Self { layout, pipeline }
    }

    /// Records the statistics of the sprites of `jobs` in `atlas` (a 2D array view of a float format) into their
    /// records of `records` (a storage buffer of `SPRITE_STATS_RECORD_BYTES` records), and their levels into `levels`
    /// (a storage buffer of `SPRITE_LEVEL_TEXEL_BYTES` words, reaching past every job's `levels_end`), which holds the
    /// jobs' masks already.
    pub fn record(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, atlas: &wgpu::TextureView,
        jobs: &[SpriteStatsJob], records: &wgpu::Buffer, levels: &wgpu::Buffer) {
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
                wgpu::BindGroupEntry { binding: 3, resource: levels.as_entire_binding() },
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
    use crate::test_readback::read_back;

    const OPAQUE: f32 = 0.5;
    const LAYERS: u32 = 2;
    const ATLAS_SIDE: u32 = 64;
    const TEXEL_BYTES: usize = 4;
    const RECORDS: usize = 5;
    const RECORD_WORDS: usize = (SPRITE_STATS_RECORD_BYTES / 4) as usize;
    /// Room for the levels of the test's sprites, which the levels buffer starts filled with: a texel not written
    /// keeps it.
    const LEVEL_TEXELS: usize = 1024;
    const UNWRITTEN: u32 = u32::MAX;
    /// The f16 and unorm16 records' precision.
    const TOLERANCE: f32 = 1e-3;
    /// How far a GPU's sRGB decode may stray from the formula, a fraction of an 8-bit step (RADV reads 188 as 0.5039,
    /// the formula gives 0.5029, a sixth of the step there).
    const SRGB_DECODE_TOLERANCE: f32 = 2e-3;
    /// A level texel's colour bytes, sRGB-encoded from a linear mean of decoded texels: within a step of the
    /// formula's.
    const LEVEL_BYTE_TOLERANCE: i32 = 1;
    /// The grey share of a level texel, a unorm16 of a ratio of sums of exact alphas.
    const GREY_SHARE_TOLERANCE: f32 = 1e-4;

    fn gpu() -> Option<crate::Gpu> {
        crate::own_device().ok().map(|(gpu, _)| gpu)
    }

    fn srgb_to_linear(value: u8) -> f32 {
        let value = f32::from(value) / 255.0;
        if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
    }

    fn linear_to_srgb_byte(value: f32) -> u8 {
        let value = value.clamp(0.0, 1.0);
        let encoded = if value <= 0.0031308 { value * 12.92 } else { 1.055 * value.powf(1.0 / 2.4) - 0.055 };
        (encoded * 255.0).round() as u8
    }

    /// Whether a sprite's record has it for a cutout.
    fn cutout(record: &[u32]) -> bool {
        assert!(record[6] <= 1, "{record:?}");
        record[6] == 1
    }

    /// A sprite's record decoded: mean, coverage, box min, box max, levels start, width and height.
    fn decode(record: &[u32]) -> ([f32; 3], f32, [f32; 2], [f32; 2], u32, [u32; 2]) {
        let half = |word: u32, shift: u32| f16_to_f32((word >> shift) as u16);
        let unorm = |word: u32, shift: u32| f32::from((word >> shift) as u16) / f32::from(u16::MAX);
        ([half(record[0], 0), half(record[0], 16), half(record[1], 0)], half(record[1], 16),
            [unorm(record[2], 0), unorm(record[2], 16)], [unorm(record[3], 0), unorm(record[3], 16)], record[4],
            [record[5] & 0xffff, record[5] >> 16])
    }

    fn f16_to_f32(bits: u16) -> f32 {
        let (sign, exponent, mantissa) = (bits >> 15, (bits >> 10) & 0x1f, bits & 0x3ff);
        let magnitude = match exponent {
            0 => f32::from(mantissa) * 2f32.powi(-24),
            _ => (1.0 + f32::from(mantissa) / 1024.0) * 2f32.powi(i32::from(exponent) - 15),
        };
        if sign == 1 { -magnitude } else { magnitude }
    }

    /// A word of two unorm16.
    fn unorm_pair(word: u32) -> [f32; 2] {
        [word & 0xffff, word >> 16].map(|half| half as f32 / f32::from(u16::MAX))
    }

    /// The words of the mask of a sprite of `width` x `height`, set where `grey` is.
    fn mask_words(width: u32, height: u32, grey: impl Fn(u32, u32) -> bool) -> Vec<u32> {
        (0..height).flat_map(|y| {
            let grey = &grey;
            (0..width.div_ceil(u32::BITS)).map(move |word| (0..u32::BITS)
                .filter(|bit| word * u32::BITS + bit < width && grey(word * u32::BITS + bit, y))
                .fold(0, |bits, bit| bits | 1 << bit))
        }).collect()
    }

    fn close(actual: f32, expected: f32) -> bool {
        (actual - expected).abs() <= TOLERANCE * expected.abs().max(1.0)
    }

    /// The texels of a test atlas's second layer, RGBA8 sRGB, with what the test puts there.
    struct Layer(Vec<u8>);

    impl Layer {
        fn put(&mut self, x: u32, y: u32, rgba: [u8; 4]) {
            let at = ((ATLAS_SIDE * ATLAS_SIDE + y * ATLAS_SIDE + x) as usize) * TEXEL_BYTES;
            self.0[at..at + TEXEL_BYTES].copy_from_slice(&rgba);
        }

        fn get(&self, x: u32, y: u32) -> [u8; 4] {
            let at = ((ATLAS_SIDE * ATLAS_SIDE + y * ATLAS_SIDE + x) as usize) * TEXEL_BYTES;
            self.0[at..at + TEXEL_BYTES].try_into().unwrap()
        }

        /// Texel `at` of level `level` of the sprite `rect` (x, y, width, height), as the shader documents it: the
        /// mean of its block's opaque texels, the `grey` ones their red in every channel, and the share of the block
        /// they cover in 255ths, rounded up, or `None` without any.
        fn level_texel(&self, [x, y, width, height]: [u32; 4], level: u32, at: [u32; 2],
            grey: impl Fn(u32, u32) -> bool) -> Option<([f32; 3], u32)> {
            let side = 1 << level;
            let (mut sum, mut alpha, mut count, mut area) = ([0.0f32; 3], 0.0f32, 0u32, 0u32);
            for dy in 0..side {
                for dx in 0..side {
                    let (tx, ty) = (at[0] * side + dx, at[1] * side + dy);
                    if tx >= width || ty >= height {
                        continue;
                    }
                    area += 1;
                    let texel = self.get(x + tx, y + ty);
                    let a = f32::from(texel[3]) / 255.0;
                    if a >= OPAQUE {
                        for channel in 0..3 {
                            let stored = if grey(tx, ty) { texel[0] } else { texel[channel] };
                            sum[channel] += srgb_to_linear(stored) * a;
                        }
                        alpha += a;
                        count += 1;
                    }
                }
            }
            (count > 0).then(|| (sum.map(|channel| channel / alpha), (count * 255).div_ceil(area)))
        }

        /// The grey in the block of the sprite `rect` of `side` texels a side at `at`, as the shader documents it: the
        /// red of its opaque texels that are `grey` by their weight in the block's mean, and that weight; zeros
        /// without an opaque texel.
        fn grey_in(&self, [x, y, width, height]: [u32; 4], side: u32, at: [u32; 2], grey: impl Fn(u32, u32) -> bool)
            -> [f32; 2] {
            let (mut red, mut grey_alpha, mut alpha) = (0.0f32, 0.0f32, 0.0f32);
            for ty in (at[1] * side..(at[1] + 1) * side).filter(|&ty| ty < height) {
                for tx in (at[0] * side..(at[0] + 1) * side).filter(|&tx| tx < width) {
                    let texel = self.get(x + tx, y + ty);
                    let a = f32::from(texel[3]) / 255.0;
                    if a >= OPAQUE {
                        alpha += a;
                        if grey(tx, ty) {
                            red += srgb_to_linear(texel[0]) * a;
                            grey_alpha += a;
                        }
                    }
                }
            }
            if alpha > 0.0 { [red / alpha, grey_alpha / alpha] } else { [0.0; 2] }
        }
    }

    /// The grey of the levels of the sprite `rect`, whose words follow its levels' texels from `start` in `levels`,
    /// checked against `Layer::grey_in`, and that of the whole sprite after them.
    fn check_level_greys(layer: &Layer, levels: &[u32], start: u32, rect: [u32; 4], grey: impl Fn(u32, u32) -> bool) {
        let [_, _, width, height] = rect;
        let blocks = (SPRITE_FIRST_LEVEL..=SPRITE_LAST_LEVEL).flat_map(|level| {
            let side = 1 << level;
            (0..height.div_ceil(side)).flat_map(move |y| (0..width.div_ceil(side)).map(move |x| (side, [x, y])))
        });
        let whole_sprite = std::iter::once((width.max(height), [0, 0]));
        let words = &levels[(start + sprite_level_texels(width, height)) as usize..];
        for ((side, at), &word) in blocks.chain(whole_sprite).zip(words) {
            let ([red, share], expected) = (unorm_pair(word), layer.grey_in(rect, side, at, &grey));
            assert!((red - expected[0]).abs() <= SRGB_DECODE_TOLERANCE
                && (share - expected[1]).abs() <= GREY_SHARE_TOLERANCE,
                "the block of {side} texels at {at:?} of {rect:?}: {red} {share}, expected {expected:?}");
        }
    }

    /// The texels of the levels of the sprite `rect` starting at `start` in `levels`, checked against
    /// `Layer::level_texel`.
    fn check_levels(layer: &Layer, levels: &[u32], start: u32, rect: [u32; 4], grey: impl Fn(u32, u32) -> bool) {
        let [_, _, width, height] = rect;
        let mut at_level = start as usize;
        for level in SPRITE_FIRST_LEVEL..=SPRITE_LAST_LEVEL {
            let (level_width, level_height) = (width.div_ceil(1 << level), height.div_ceil(1 << level));
            for y in 0..level_height {
                for x in 0..level_width {
                    let texel = levels[at_level + (y * level_width + x) as usize];
                    let bytes = texel.to_le_bytes();
                    match layer.level_texel(rect, level, [x, y], &grey) {
                        None => assert_eq!(texel, 0, "level {level} texel {x},{y} of {rect:?} has no opaque texel"),
                        Some((mean, coverage)) => {
                            for channel in 0..3 {
                                let expected = linear_to_srgb_byte(mean[channel]);
                                assert!((i32::from(bytes[channel]) - i32::from(expected)).abs() <= LEVEL_BYTE_TOLERANCE,
                                    "level {level} texel {x},{y} of {rect:?}: {bytes:?}, mean {expected} expected");
                            }
                            assert_eq!(u32::from(bytes[3]), coverage,
                                "level {level} texel {x},{y} of {rect:?}: coverage {coverage}");
                        }
                    }
                }
            }
            at_level += (level_width * level_height) as usize;
        }
    }

    /// Sprites on the second layer of an sRGB atlas: a few opaque texels and one below the cut, one without an opaque
    /// texel, one larger than a workgroup's lanes, all opaque, one of two colours across two tiles of the last level
    /// with a hole, and the same rectangle as the first measured for another record, sharing its levels. The first, the
    /// one of two colours and the last have a mask of grey texels, which halves each block of the two colours.
    #[test]
    fn measures_the_opaque_texels_of_each_sprite() {
        let Some(gpu) = gpu() else {
            println!("skipped: no GPU adapter");
            return;
        };
        let mut layer = Layer(vec![0u8; (ATLAS_SIDE * ATLAS_SIDE * LAYERS) as usize * TEXEL_BYTES]);
        // Sprite 0, 8 x 8 at (8, 4): red, half-opaque blue and green texels opaque, one texel under the cut.
        layer.put(8 + 2, 4 + 1, [255, 0, 0, 255]);
        layer.put(8 + 5, 4 + 1, [0, 0, 255, 128]);
        layer.put(8 + 2, 4 + 6, [0, 255, 0, 255]);
        layer.put(8 + 7, 4 + 7, [255, 255, 255, 100]);
        // Sprite 1, 4 x 4 at (0, 0): nothing opaque. Sprite 2, 40 x 30 at (20, 30): all grey.
        layer.put(1, 1, [255, 255, 255, 100]);
        const GREY: u8 = 188;
        for y in 30..60 {
            for x in 20..60 {
                layer.put(x, y, [GREY, GREY, GREY, 255]);
            }
        }
        // Sprite 3, 37 x 6 at (0, 16): orange left of x 21, teal from it, translucent texels on its second row, a
        // hole at x 9..14.
        for y in 0..6 {
            for x in (0..37).filter(|x| !(9..14).contains(x)) {
                let alpha = if y == 1 { 200 } else { 255 };
                layer.put(x, 16 + y, if x < 21 { [230, 120, 20, alpha] } else { [20, 140, 150, alpha] });
            }
        }
        let texture = gpu.device.create_texture_with_data(&gpu.queue, &wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: ATLAS_SIDE, height: ATLAS_SIDE, depth_or_array_layers: LAYERS },
            mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb, usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        }, wgpu::util::TextureDataOrder::LayerMajor, &layer.0);
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default()
        });
        let rect = |[x, y, width, height]: [u32; 4]| SourceRect { layer: 1, x, y, width, height };
        let sprites = [[8, 4, 8, 8], [0, 0, 4, 4], [20, 30, 40, 30], [0, 16, 37, 6]];
        // Sprite 0's red texel and its two texels under the cut are grey, sprite 3's a chequerboard.
        let first_grey = |x: u32, y: u32| [(2, 1), (7, 7), (0, 0)].contains(&(x, y));
        let chequered = |x: u32, y: u32| (x + y) % 2 == 0;
        let masks = [mask_words(8, 8, first_grey), vec![], vec![], mask_words(37, 6, chequered)];
        // Each sprite's levels after the one before's, past a gap; the jobs' levels count from a base.
        const LEVELS_GAP: u32 = 3;
        const LEVELS_BASE: u32 = 5;
        let mut starts = Vec::new();
        let mut next = 0;
        for ([_, _, width, height], mask) in sprites.into_iter().zip(&masks) {
            starts.push(next);
            next += sprite_level_words(width, height, !mask.is_empty()) + LEVELS_GAP;
        }
        // Record 4: sprite 0's rectangle again, pointing at its levels, which it does not write.
        let shared_start = next;
        next += sprite_level_words(8, 8, true);
        // The masks after the levels. The buffer starts with them, every other word `UNWRITTEN`.
        let mut initial_words = [UNWRITTEN; LEVEL_TEXELS];
        let mut mask_starts = [NO_MASK; 4];
        for (mask_start, mask) in mask_starts.iter_mut().zip(&masks).filter(|(_, mask)| !mask.is_empty()) {
            *mask_start = next;
            let at = (LEVELS_BASE + next) as usize;
            initial_words[at..at + mask.len()].copy_from_slice(mask);
            next += mask.len() as u32;
        }
        let records_of = [2, 0, 1, 3];
        let job = |sprite: usize, record, start| {
            let job = SpriteStatsJob::new(rect(sprites[sprite]), record, start);
            let mask = mask_starts[sprite];
            if mask == NO_MASK { job } else { job.with_mask(mask) }.with_levels_base(LEVELS_BASE)
        };
        let mut jobs: Vec<SpriteStatsJob> = (0..sprites.len())
            .map(|sprite| job(sprite, records_of[sprite], starts[sprite]))
            .collect();
        jobs.push(job(0, 4, shared_start).sharing_levels());
        assert!(jobs.iter().all(|job| job.levels_end() as usize <= LEVEL_TEXELS));
        // The records and levels start dirty, so the empty sprite's zeros are written.
        let records = gpu.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None, contents: &[0xff; RECORDS * SPRITE_STATS_RECORD_BYTES as usize],
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        });
        let levels = gpu.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None, contents: bytemuck::cast_slice(&initial_words),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        });
        let readback = |buffer: &wgpu::Buffer| gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None, size: buffer.size(), usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let (records_readback, levels_readback) = (readback(&records), readback(&levels));
        let stats = SpriteStats::new(&gpu.device, OPAQUE);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        stats.record(&gpu.device, &mut encoder, &view, &jobs, &records, &levels);
        encoder.copy_buffer_to_buffer(&records, 0, &records_readback, 0, records.size());
        encoder.copy_buffer_to_buffer(&levels, 0, &levels_readback, 0, levels.size());
        gpu.queue.submit([encoder.finish()]);
        let words: Vec<u32> = read_back(&gpu.device, &records_readback);
        let level_words: Vec<u32> = read_back(&gpu.device, &levels_readback);
        let record = |index: usize| &words[index * RECORD_WORDS..(index + 1) * RECORD_WORDS];

        assert_eq!(record(0), [0; RECORD_WORDS], "a sprite without an opaque texel has no statistics");

        let (mean, coverage, box_min, box_max, levels_start, size) = decode(record(2));
        let blue_alpha = 128.0 / 255.0;
        let alpha_sum = 2.0 + blue_alpha;
        // The red texel is a grey one: its red in every channel.
        let expected_mean = [1.0, 1.0 + 1.0, 1.0 + blue_alpha].map(|sum| sum / alpha_sum);
        for (channel, expected) in expected_mean.into_iter().enumerate() {
            assert!(close(mean[channel], expected), "mean {mean:?}, channel {channel} expected {expected}");
        }
        // The box spans x 2..6 and y 1..7 of the 8 x 8 sprite: 24 texels, 3 of them opaque.
        assert!(close(coverage, 3.0 / 24.0), "coverage {coverage}");
        for (actual, expected) in box_min.into_iter().chain(box_max).zip([2.0, 1.0, 6.0, 7.0]) {
            assert!(close(actual, expected / 8.0), "box {box_min:?} {box_max:?}");
        }
        assert_eq!((levels_start, size), (starts[0] + LEVELS_BASE, [8, 8]));

        let (mean, coverage, box_min, box_max, levels_start, size) = decode(record(1));
        assert!(mean.iter().all(|&channel| (channel - srgb_to_linear(GREY)).abs() <= SRGB_DECODE_TOLERANCE),
            "mean {mean:?}, expected {}", srgb_to_linear(GREY));
        assert!(close(coverage, 1.0) && box_min == [0.0; 2] && box_max == [1.0; 2],
            "coverage {coverage}, box {box_min:?} {box_max:?}");
        assert_eq!((levels_start, size), (starts[2] + LEVELS_BASE, [40, 30]));

        // Sprite 0 has a texel under the cut; sprites 2 and 3 have none, sprite 3 a hole and translucent texels over
        // the cut.
        assert_eq!([2, 4, 1, 3].map(|index| cutout(record(index))), [false, false, true, true]);

        let named_masks = [2, 1, 3, 4].map(|index| record(index)[7]);
        assert_eq!(named_masks, [mask_starts[0] + LEVELS_BASE, NO_MASK, mask_starts[3] + LEVELS_BASE,
            mask_starts[0] + LEVELS_BASE]);

        let shared = decode(record(4));
        assert_eq!(&record(4)[..4], &record(2)[..4], "the same rectangle has the same statistics");
        assert_eq!((shared.4, shared.5), (shared_start + LEVELS_BASE, [8, 8]));

        check_levels(&layer, &level_words, starts[0] + LEVELS_BASE, sprites[0], first_grey);
        for unmasked in [1, 2] {
            check_levels(&layer, &level_words, starts[unmasked] + LEVELS_BASE, sprites[unmasked], |_, _| false);
        }
        check_levels(&layer, &level_words, starts[3] + LEVELS_BASE, sprites[3], chequered);
        check_level_greys(&layer, &level_words, starts[0] + LEVELS_BASE, sprites[0], first_grey);
        check_level_greys(&layer, &level_words, starts[3] + LEVELS_BASE, sprites[3], chequered);
        // The gaps and what the sharing job points at stay unwritten.
        for ((&[_, _, width, height], &start), mask) in sprites.iter().zip(&starts).zip(&masks) {
            let end = (LEVELS_BASE + start + sprite_level_words(width, height, !mask.is_empty())) as usize;
            assert!(level_words[end..end + LEVELS_GAP as usize].iter().all(|&texel| texel == UNWRITTEN));
        }
        let shared_levels = (LEVELS_BASE + shared_start) as usize;
        assert!(level_words[shared_levels..shared_levels + sprite_level_words(8, 8, true) as usize].iter()
            .all(|&texel| texel == UNWRITTEN));
    }
}
