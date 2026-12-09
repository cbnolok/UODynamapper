//! The mean of an EC water's bump, which the calm water takes (ec_liquid.wesl `ec_liquid_bump_mean`): made once a bump
//! when its atlas is packed, from the texels the GPU holds, and stored beside the bump's slot, so a calm pixel loads one
//! record in place of the bump's texels. The terrain's sea keeps it on its land page lookup row (land.rs
//! `write_liquid_bump_means`), the statics' sea in its item water record (ec_item_surface/water.rs).

use bevy::prelude::*;
use color_eyre::eyre;
use udd_assets::bc7::{decode_bc7_rect_to_rgba8888, expected_bc7_byte_len, ImageExtent, PixelRect, RawImageFormat};

/// The texels a side the mean averages, at the centres of an even grid over the bump.
const TAPS_PER_AXIS: u32 = 4;
const RGBA_BYTES: usize = 4;

/// One layer of a texture array, as its bytes hold it.
#[derive(Clone, Copy)]
pub(crate) enum LayerTexels<'a> {
    /// RGBA8888 texels, `width` to a row.
    Rgba8 { texels: &'a [u8], width: u32 },
    /// The BC7 blocks of a layer of `extent`.
    Bc7 { blocks: &'a [u8], extent: ImageExtent },
}

impl<'a> LayerTexels<'a> {
    /// Layer `index` of an array of `width`×`height` layers stored one after another in `bytes`: BC7 blocks when `bc7`,
    /// RGBA8888 texels otherwise.
    pub(crate) fn of_array(bytes: &'a [u8], width: u32, height: u32, bc7: bool, index: u32) -> eyre::Result<Self> {
        let extent = ImageExtent::new(width, height)?;
        let layer_len = if bc7 { expected_bc7_byte_len(extent) } else { extent.byte_len(RawImageFormat::Rgba8888) };
        let layer = bytes.get(index as usize * layer_len..).and_then(|rest| rest.get(..layer_len))
            .ok_or_else(|| eyre::eyre!("layer {index} lies outside the texture array"))?;
        Ok(if bc7 { Self::Bc7 { blocks: layer, extent } } else { Self::Rgba8 { texels: layer, width } })
    }
}

impl LayerTexels<'_> {
    /// The texel at `at`, as the GPU reads it: BC7 decodes exactly.
    fn texel(self, at: UVec2) -> eyre::Result<[u8; RGBA_BYTES]> {
        match self {
            Self::Rgba8 { texels, width } => {
                let start = (at.y as usize * width as usize + at.x as usize) * RGBA_BYTES;
                texels.get(start..start + RGBA_BYTES).filter(|_| at.x < width).and_then(|texel| texel.try_into().ok())
                    .ok_or_else(|| eyre::eyre!("texel {at} lies outside the layer"))
            }
            Self::Bc7 { blocks, extent } => {
                let rect = PixelRect { x: at.x, y: at.y, width: 1, height: 1 };
                let texel = decode_bc7_rect_to_rgba8888(blocks, extent, rect)?;
                Ok(texel.try_into().expect("one RGBA8888 texel"))
            }
        }
    }
}

/// The mean of the bump of `extent` at `origin` of `layer`, as the calm water took it at each pixel until 2026-12-08:
/// the texels at the centres of a `TAPS_PER_AXIS`-square grid over the bump, each channel the unorm float of its
/// byte, summed row by row in f32 and divided, so the mean is the shader's to the bit.
pub(crate) fn liquid_bump_mean(layer: LayerTexels, origin: UVec2, extent: UVec2) -> eyre::Result<[f32; RGBA_BYTES]> {
    let mut sum = [0.0f32; RGBA_BYTES];
    for y in 0..TAPS_PER_AXIS {
        for x in 0..TAPS_PER_AXIS {
            // The shader's (tap + 0.5) * extent / taps, truncated: exact in integers.
            let tap = (UVec2::new(x, y) * 2 + UVec2::ONE) * extent / (2 * TAPS_PER_AXIS);
            let texel = layer.texel(origin + tap)?;
            for (total, channel) in sum.iter_mut().zip(texel) {
                *total += f32::from(channel) / f32::from(u8::MAX);
            }
        }
    }
    Ok(sum.map(|total| total / (TAPS_PER_AXIS * TAPS_PER_AXIS) as f32))
}

/// The shader's mean until 2026-12-08 in its own float arithmetic, over the decoded RGBA8888 `texels` of a layer
/// `width` wide: what a stored mean must equal.
#[cfg(test)]
pub(crate) fn shader_taps_mean(texels: &[u8], width: u32, origin: UVec2, extent: UVec2) -> [f32; RGBA_BYTES] {
    let taps = TAPS_PER_AXIS as f32;
    let mut sum = [0.0f32; RGBA_BYTES];
    for y in 0..TAPS_PER_AXIS {
        for x in 0..TAPS_PER_AXIS {
            let tap = origin + ((Vec2::new(x as f32, y as f32) + Vec2::splat(0.5)) * extent.as_vec2() / taps).as_uvec2();
            let start = (tap.y * width + tap.x) as usize * RGBA_BYTES;
            for (total, &channel) in sum.iter_mut().zip(&texels[start..start + RGBA_BYTES]) {
                *total += f32::from(channel) / f32::from(u8::MAX);
            }
        }
    }
    sum.map(|total| total / (taps * taps))
}

/// Bytes of no pattern a tap could hide in, the same each run.
#[cfg(test)]
pub(crate) fn noise_bytes(len: usize) -> Vec<u8> {
    let mut state = 0x2545_f491u32;
    (0..len).map(|_| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        (state >> 24) as u8
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use udd_assets::bc7::{decode_from_vram, encode_for_vram, preferred_bc7_encoder_backend, VramTextureEncoding};

    /// A BC7 layer's mean is its decoded texels', as the GPU decodes BC7 exactly; slots off the block grid and of odd
    /// extents included.
    #[test]
    fn a_bc7_mean_is_its_decoded_texels() {
        const EDGE: u32 = 32;
        let extent = ImageExtent::new(EDGE, EDGE).unwrap();
        let blocks = encode_for_vram(&noise_bytes((EDGE * EDGE) as usize * RGBA_BYTES), extent,
            RawImageFormat::Rgba8888, VramTextureEncoding::Bc7(preferred_bc7_encoder_backend())).unwrap();
        let decoded = decode_from_vram(&blocks, RawImageFormat::Rgba8888).unwrap();
        let layer = LayerTexels::of_array(blocks.bytes(), EDGE, EDGE, true, 0).unwrap();
        for (origin, slot) in [(UVec2::ZERO, UVec2::splat(EDGE)), (UVec2::new(5, 9), UVec2::new(19, 13)),
            (UVec2::new(30, 1), UVec2::new(2, 31))] {
            assert_eq!(liquid_bump_mean(layer, origin, slot).unwrap().map(f32::to_bits),
                shader_taps_mean(&decoded, EDGE, origin, slot).map(f32::to_bits), "slot {slot} at {origin}");
        }
    }

    /// The taps sit at the centres of a 4×4 grid over the bump, from its origin, and the mean is their channels' f32
    /// sum, row by row, divided; a tap off the layer is an error.
    #[test]
    fn the_mean_takes_the_grid_centres_of_the_slot() {
        const LAYER_EDGE: u32 = 12;
        const ORIGIN: UVec2 = UVec2::new(3, 1);
        const EXTENT: UVec2 = UVec2::new(8, 6);
        // floor((2i + 1) × extent / 8) from the origin.
        const COLUMNS: [u8; 4] = [4, 6, 8, 10];
        const ROWS: [u8; 4] = [1, 3, 4, 6];
        const BLUE: u8 = 7;
        // Each texel's red is its column, its green its row.
        let texels: Vec<u8> = (0..LAYER_EDGE * LAYER_EDGE)
            .flat_map(|i| [(i % LAYER_EDGE) as u8, (i / LAYER_EDGE) as u8, BLUE, u8::MAX]).collect();
        let layer = LayerTexels::Rgba8 { texels: &texels, width: LAYER_EDGE };
        let mut sum = [0.0f32; RGBA_BYTES];
        for row in ROWS {
            for column in COLUMNS {
                for (total, channel) in sum.iter_mut().zip([column, row, BLUE, u8::MAX]) {
                    *total += f32::from(channel) / f32::from(u8::MAX);
                }
            }
        }
        let mean = liquid_bump_mean(layer, ORIGIN, EXTENT).unwrap();
        assert_eq!(mean.map(f32::to_bits), sum.map(|total| (total / (COLUMNS.len() * ROWS.len()) as f32).to_bits()));
        assert!(liquid_bump_mean(layer, UVec2::new(LAYER_EDGE - 1, 0), EXTENT).is_err(), "a slot past the layer's edge");
        assert!(liquid_bump_mean(layer, UVec2::new(0, LAYER_EDGE - 1), EXTENT).is_err(), "a slot past the layer's end");
    }
}
