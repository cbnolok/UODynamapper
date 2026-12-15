use bevy::{
    asset::RenderAssetUsages,
    image::{Image, ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    math::{Vec2, Vec3, Vec3Swizzles},
    render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages},
};

pub fn image_from_rgba8(width: u32, height: u32, rgba_buffer_ref: &[u8]) -> Image {
    let mut img = Image::new_fill(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rgba_buffer_ref, // raw pixel buffer
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(), // keeps the texture in MAIN + RENDER worlds
    );
    img.sampler = bevy::image::ImageSampler::linear();
    img
}

pub fn visual_grunge_image(size: u32) -> Image {
    let size = size.max(16);
    let mut data = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let u = x as f32 / size as f32;
            let v = y as f32 / size as f32;
            let coarse = periodic_noise(u, v, 10);
            let fine = periodic_noise(u + 0.31, v - 0.17, 29);
            let streak = ((u * std::f32::consts::TAU * 3.0 + fine * 2.4).sin()
                * (v * std::f32::consts::TAU * 5.0 + coarse * 1.7).cos()
                * 0.5)
                + 0.5;
            let deposit = (coarse * 0.62 + fine * 0.28 + streak * 0.10).clamp(0.0, 1.0);
            let luma = (0.58 + deposit * 0.44).clamp(0.0, 1.0);
            data.push((luma * 235.0) as u8);
            data.push((luma * 241.0) as u8);
            data.push((luma * 255.0) as u8);
            data.push(255);
        }
    }

    let mut image = Image::new(
        Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.usage |= TextureUsages::TEXTURE_BINDING;
    image.sampler = bevy::image::ImageSampler::linear();
    image
}

/// The noise-space units (`p`, postprocess/grunge.wesl) the grunge field's texture spans before it repeats: the first
/// octave's lattice cells across it. Matches GRUNGE_FIELD_PERIOD in postprocess/grunge.wesl.
pub const GRUNGE_FIELD_PERIOD: u32 = 32;
/// The value noise's octaves, each at twice the previous one's frequency and half its amplitude.
const GRUNGE_FIELD_OCTAVES: u32 = 4;
/// The first octave's amplitude: the octaves sum to just under 1.
const GRUNGE_FIELD_FIRST_AMPLITUDE: f32 = 0.5;
/// Each octave's amplitude as a share of the previous one's.
const GRUNGE_FIELD_OCTAVE_GAIN: f32 = 0.5;
/// Texels across a lattice cell of the finest octave, for the bilinear filter to follow its smoothstep.
const GRUNGE_FIELD_TEXELS_PER_FINEST_CELL: u32 = 4;
/// The grunge field's texels across a noise-space unit: 32.
const GRUNGE_FIELD_TEXELS_PER_UNIT: u32 = GRUNGE_FIELD_TEXELS_PER_FINEST_CELL << (GRUNGE_FIELD_OCTAVES - 1);
/// The grunge field's side in texels: 1024.
pub const GRUNGE_FIELD_SIZE: u32 = GRUNGE_FIELD_PERIOD * GRUNGE_FIELD_TEXELS_PER_UNIT;

/// The weathering field UOD-Painterly's grunge reads (postprocess/grunge.wesl `grunge_field`), baked once: four octaves
/// of smoothstep value noise, clamped to 0..1, over `GRUNGE_FIELD_PERIOD` noise-space units. Each octave's lattice
/// wraps at the side, so the texture tiles without a seam under its repeating sampler; texel t's centre is noise-space
/// (t + 0.5) / GRUNGE_FIELD_TEXELS_PER_UNIT. One channel of 8 bits: the shader weighs it at most 0.36 into its mix.
pub fn grunge_field_image() -> Image {
    let size = GRUNGE_FIELD_SIZE as usize;
    let mut field = vec![0.0f32; size * size];
    let mut amplitude = GRUNGE_FIELD_FIRST_AMPLITUDE;
    for octave in 0..GRUNGE_FIELD_OCTAVES {
        let cells = (GRUNGE_FIELD_PERIOD << octave) as usize;
        let hash_offset = GRUNGE_HASH_OCTAVE_OFFSET * (octave + 1) as f32;
        let lattice: Vec<f32> = (0..cells * cells)
            .map(|index| grunge_hash(Vec2::new((index % cells) as f32, (index / cells) as f32) + hash_offset))
            .collect();
        // Each texel's lattice cell and smoothstep weight along an axis, the same for both.
        let texels_per_cell = (size / cells) as f32;
        let axis: Vec<(usize, usize, f32)> = (0..size)
            .map(|texel| {
                let at = (texel as f32 + 0.5) / texels_per_cell;
                let cell = at.floor();
                (cell as usize, (cell as usize + 1) % cells, smooth_interp(at - cell))
            })
            .collect();
        for (row, &(y0, y1, ty)) in field.chunks_exact_mut(size).zip(&axis) {
            for (value, &(x0, x1, tx)) in row.iter_mut().zip(&axis) {
                let a = lattice[y0 * cells + x0];
                let b = lattice[y0 * cells + x1];
                let c = lattice[y1 * cells + x0];
                let d = lattice[y1 * cells + x1];
                let ab = a + (b - a) * tx;
                let cd = c + (d - c) * tx;
                *value += amplitude * (ab + (cd - ab) * ty);
            }
        }
        amplitude *= GRUNGE_FIELD_OCTAVE_GAIN;
    }
    let data = field.iter().map(|&value| (value.clamp(0.0, 1.0) * f32::from(u8::MAX)).round() as u8).collect();

    let mut image = Image::new(
        Extent3d { width: GRUNGE_FIELD_SIZE, height: GRUNGE_FIELD_SIZE, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::R8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..Default::default()
    });
    image
}

/// The scale and the offset of `grunge_hash`.
const GRUNGE_HASH_SCALE: f32 = 0.1031;
const GRUNGE_HASH_OFFSET: f32 = 19.19;
/// Octave k's lattice point i hashes i + (k + 1) times this: the octaves read distinct hashes, as the shader's did at
/// p * 2^k, and none the hash's 0 at the origin, which every octave's would put on the same texel.
const GRUNGE_HASH_OCTAVE_OFFSET: Vec2 = Vec2::new(41.0, 23.0);

/// The grunge's lattice hash of the integer point `p`, in 0..1: the hash without sine the shader's value noise used
/// before the field was baked.
fn grunge_hash(p: Vec2) -> f32 {
    let p3 = (Vec3::new(p.x, p.y, p.x) * GRUNGE_HASH_SCALE).fract_gl();
    let p3 = p3 + p3.dot(p3.yzx() + Vec3::splat(GRUNGE_HASH_OFFSET));
    ((p3.x + p3.y) * p3.z).fract()
}

fn periodic_noise(u: f32, v: f32, cells: u32) -> f32 {
    let x = u * cells as f32;
    let y = v * cells as f32;
    let xi = x.floor() as i32;
    let yi = y.floor() as i32;
    let tx = smooth_interp(x - xi as f32);
    let ty = smooth_interp(y - yi as f32);

    let a = periodic_hash(xi, yi, cells);
    let b = periodic_hash(xi + 1, yi, cells);
    let c = periodic_hash(xi, yi + 1, cells);
    let d = periodic_hash(xi + 1, yi + 1, cells);
    let ab = a + (b - a) * tx;
    let cd = c + (d - c) * tx;
    ab + (cd - ab) * ty
}

fn smooth_interp(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

fn periodic_hash(x: i32, y: i32, period: u32) -> f32 {
    let period = period as i32;
    let x = x.rem_euclid(period) as u32;
    let y = y.rem_euclid(period) as u32;
    let mut n = x.wrapping_mul(0x85eb_ca6b) ^ y.wrapping_mul(0xc2b2_ae35);
    n ^= n >> 16;
    n = n.wrapping_mul(0x7feb_352d);
    n ^= n >> 15;
    (n & 0x00ff_ffff) as f32 / 0x00ff_ffff as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util_lib::wesl_source::wesl_f32_const;

    const GRUNGE_WESL: &str = include_str!("../../assets/shaders/postprocess/grunge.wesl");
    /// The field's mean, about the octaves' sum of amplitudes over two, and the least spread of its values the
    /// weathering needs: its 5th and 95th percentiles at least this far apart.
    const FIELD_MEAN_RANGE: std::ops::RangeInclusive<f64> = 0.40..=0.54;
    const FIELD_MIN_PERCENTILE_SPREAD: f64 = 0.25;
    const LOW_PERCENTILE: f64 = 0.05;
    const HIGH_PERCENTILE: f64 = 0.95;

    fn field_texels() -> Vec<u8> {
        grunge_field_image().data.expect("the bake keeps its texels")
    }

    #[test]
    fn the_shader_reads_the_period_the_field_is_baked_over() {
        assert_eq!(wesl_f32_const(GRUNGE_WESL, "GRUNGE_FIELD_PERIOD"), GRUNGE_FIELD_PERIOD as f32);
    }

    /// The field tiles: from the last row or column to the first, across the wrap, its values step no more than
    /// between any two neighbours inside it.
    #[test]
    fn the_grunge_field_tiles_without_a_seam() {
        let size = GRUNGE_FIELD_SIZE as usize;
        let texels = field_texels();
        assert_eq!(texels.len(), size * size);
        let at = |x: usize, y: usize| i16::from(texels[y * size + x]);
        let mut inner_step = 0;
        for y in 0..size {
            for x in 0..size - 1 {
                inner_step = inner_step.max((at(x + 1, y) - at(x, y)).abs()).max((at(y, x + 1) - at(y, x)).abs());
            }
        }
        let wrap_step = (0..size)
            .map(|t| (at(0, t) - at(size - 1, t)).abs().max((at(t, 0) - at(t, size - 1)).abs()))
            .max()
            .unwrap();
        assert!(wrap_step <= inner_step, "across the wrap {wrap_step}, inside {inner_step}");
    }

    /// The field's values spread around its mean as the shader's four octaves of value noise did, and every bake is
    /// the same.
    #[test]
    fn the_grunge_field_spreads_like_its_octaves_and_is_deterministic() {
        let texels = field_texels();
        assert_eq!(texels, field_texels());
        let unit = |value: u8| f64::from(value) / f64::from(u8::MAX);
        let mean = texels.iter().map(|&value| unit(value)).sum::<f64>() / texels.len() as f64;
        let mut sorted = texels.clone();
        sorted.sort_unstable();
        let percentile = |share: f64| unit(sorted[(share * (sorted.len() - 1) as f64) as usize]);
        let spread = percentile(HIGH_PERCENTILE) - percentile(LOW_PERCENTILE);
        assert!(FIELD_MEAN_RANGE.contains(&mean), "mean {mean}");
        assert!(spread >= FIELD_MIN_PERCENTILE_SPREAD, "5%-95% spread {spread}");
    }
}
