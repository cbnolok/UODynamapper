//! The package's textures as layers of a few texture arrays, so that a renderer binds them once and draws effects of
//! any texture together.
//!
//! The layers of an array are square and equally large. A texture smaller than its layer fills it by repeating, so that
//! the layer wraps where the texture does and only the coordinates are scaled ([`LayerPlace::repeats_log2`]). Blocks
//! and pixels are copied as they are stored; only plain pixels whose size does not divide a layer are resampled.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use color_eyre::eyre::{self, WrapErr, ensure, eyre};
use particle_sim::raster::RasterTexture;
use udd_assets::EffectsEcPackage;
use udd_assets::effects_ec::{
    BC_BLOCK_EDGE, BC1_BLOCK_BYTES, BC3_BC7_BLOCK_BYTES, RGBA8_BYTES_PER_PIXEL, TEXTURE_FORMAT_BC1, TEXTURE_FORMAT_BC3,
    TEXTURE_FORMAT_BC7, TEXTURE_FORMAT_RGBA8, TextureData, mip_extent, normalize_resource_name,
};

/// How an array stores its texels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerFormat {
    Bc7,
    Bc3,
    Bc1,
    Rgba8,
}

impl LayerFormat {
    /// The array format of a `TEXTURE_FORMAT_*`; `None` for one without pixels.
    fn of_texture(format: u8) -> Option<Self> {
        match format {
            TEXTURE_FORMAT_BC7 => Some(Self::Bc7),
            TEXTURE_FORMAT_BC3 => Some(Self::Bc3),
            TEXTURE_FORMAT_BC1 => Some(Self::Bc1),
            TEXTURE_FORMAT_RGBA8 => Some(Self::Rgba8),
            _ => None,
        }
    }

    /// Texels along a side of a block; a plain pixel is a block of one.
    fn block_edge(self) -> u32 {
        match self {
            Self::Bc7 | Self::Bc3 | Self::Bc1 => BC_BLOCK_EDGE,
            Self::Rgba8 => 1,
        }
    }

    fn block_bytes(self) -> usize {
        match self {
            Self::Bc7 | Self::Bc3 => BC3_BC7_BLOCK_BYTES,
            Self::Bc1 => BC1_BLOCK_BYTES,
            Self::Rgba8 => RGBA8_BYTES_PER_PIXEL,
        }
    }
}

/// One texture array.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureClass {
    pub format: LayerFormat,
    /// Side of a layer, a power of two.
    pub size: u32,
}

const fn class(format: LayerFormat, size: u32) -> TextureClass {
    TextureClass { format, size }
}

/// The arrays, in the order of the shader's bindings; those of one format by ascending size.
pub const TEXTURE_CLASSES: [TextureClass; 6] = [
    class(LayerFormat::Bc7, 128),
    class(LayerFormat::Bc7, 256),
    class(LayerFormat::Bc7, 512),
    class(LayerFormat::Bc3, 256),
    class(LayerFormat::Bc1, 128),
    class(LayerFormat::Rgba8, 128),
];

/// The layers an array may have: what WebGPU guarantees (`max_texture_array_layers`), and what a [`TextureWord`] holds.
pub const MAX_ARRAY_LAYERS: u32 = 256;

/// Where a texture lies in the arrays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayerPlace {
    /// Index in [`TEXTURE_CLASSES`].
    pub class: usize,
    pub layer: u32,
    /// log2 of how often the texture lies side by side in the layer, along s and t: texture coordinates are divided by
    /// two to this power.
    pub repeats_log2: [u32; 2],
    /// The smallest mip level the layer has.
    pub last_level: u32,
}

const CLASS_MASK: u32 = 0b111;
/// The class of [`TextureWord::WHITE`].
const WHITE_CLASS: u32 = CLASS_MASK;
/// The class of [`TextureWord::picture`], whose other bits are the word it starts at.
const PICTURE_CLASS: u32 = WHITE_CLASS - 1;
const PICTURE_START_SHIFT: u32 = CLASS_MASK.count_ones();
const LAYER_SHIFT: u32 = 3;
const LAYER_MASK: u32 = MAX_ARRAY_LAYERS - 1;
const CLAMP_S_BIT: u32 = 1 << 11;
const CLAMP_T_BIT: u32 = 1 << 12;
const REPEATS_S_SHIFT: u32 = 13;
const REPEATS_T_SHIFT: u32 = 16;
const REPEATS_MASK: u32 = 0b111;
const LAST_LEVEL_SHIFT: u32 = 19;
const LAST_LEVEL_MASK: u32 = 0b1111;

/// A texture and its addressing as the shader reads them. Bits 0-2 class, 3-10 layer, 11 and 12 clamp along s and t,
/// 13-15 and 16-18 log2 of the repeats along s and t, 19-22 the last mip level.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Pod, Zeroable)]
pub struct TextureWord(pub u32);

impl TextureWord {
    /// White everywhere: what the client draws for a texture it does not find.
    pub const WHITE: Self = Self(WHITE_CLASS);

    /// A picture that is not of the package: the renderer keeps it in a buffer of its own, from the word `start` on.
    pub fn picture(start: u32) -> Self {
        Self(PICTURE_CLASS | start << PICTURE_START_SHIFT)
    }

    /// The texture at `place`, wrapping along both axes.
    pub fn new(place: LayerPlace) -> Self {
        let [s, t] = place.repeats_log2;
        Self(
            place.class as u32
                | place.layer << LAYER_SHIFT
                | s << REPEATS_S_SHIFT
                | t << REPEATS_T_SHIFT
                | place.last_level << LAST_LEVEL_SHIFT,
        )
    }

    /// The same texture, clamped to its edge along the axes named. The layer wraps all the same: whoever samples it
    /// clamps the coordinate before dividing it by the repeats, for each mip level on its own, to half a texel within
    /// 0..1. In level `n` the texture has `layer side >> repeats_log2 >> n` texels along the axis. A clamp to 0..1
    /// would mix the opposite edge into the last half texel.
    pub fn addressed(self, clamp_s: bool, clamp_t: bool) -> Self {
        let bits = if clamp_s { CLAMP_S_BIT } else { 0 } | if clamp_t { CLAMP_T_BIT } else { 0 };
        Self(self.0 & !(CLAMP_S_BIT | CLAMP_T_BIT) | bits)
    }

    /// `None` for a word that names no layer of [`TEXTURE_CLASSES`].
    pub fn place(self) -> Option<LayerPlace> {
        let class = (self.0 & CLASS_MASK) as usize;
        (class < TEXTURE_CLASSES.len()).then(|| LayerPlace {
            class,
            layer: self.0 >> LAYER_SHIFT & LAYER_MASK,
            repeats_log2: [self.0 >> REPEATS_S_SHIFT & REPEATS_MASK, self.0 >> REPEATS_T_SHIFT & REPEATS_MASK],
            last_level: self.0 >> LAST_LEVEL_SHIFT & LAST_LEVEL_MASK,
        })
    }

    /// Whether it clamps along s and t.
    pub fn clamps(self) -> [bool; 2] {
        [CLAMP_S_BIT, CLAMP_T_BIT].map(|bit| self.0 & bit != 0)
    }
}

/// One mip level of a layer as a texture upload takes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayerMip {
    pub bytes: Vec<u8>,
    pub bytes_per_row: u32,
    /// Rows of blocks.
    pub rows: u32,
}

/// A layer to upload. An array's layers can have fewer levels than others in it: [`LayerPlace::last_level`] keeps the
/// shader from the missing ones.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayerData {
    /// Index in [`TEXTURE_CLASSES`].
    pub class: usize,
    pub layer: u32,
    /// Level 0 first.
    pub mips: Vec<LayerMip>,
}

/// Where each texture of a package lies.
#[derive(Clone, Debug, Default)]
pub struct TextureLayers {
    /// By the package's spelling of the name.
    words: HashMap<String, TextureWord>,
    layer_counts: [u32; TEXTURE_CLASSES.len()],
}

impl TextureLayers {
    /// Gives every texture of the package that has pixels a layer, and returns the layers to upload.
    pub fn load(package: &EffectsEcPackage) -> eyre::Result<(Self, Vec<LayerData>)> {
        let mut layers = Self::default();
        let mut uploads = Vec::new();
        for index in (0..package.textures().len() as u32).filter(|&index| package.texture(index).has_payload()) {
            let name = package.texture_name(index);
            let upload = layers.add(name, &package.read_texture(index)?).wrap_err_with(|| format!("texture {name}"))?;
            uploads.push(upload);
        }
        Ok((layers, uploads))
    }

    /// The word of a texture by any spelling of its name, wrapping along both axes; `None` when the package has no
    /// pixels for it, which the client draws [`TextureWord::WHITE`]. The package's own spelling is found the fastest.
    pub fn word(&self, name: &str) -> Option<TextureWord> {
        self.words.get(name).or_else(|| self.words.get(&normalize_resource_name(name))).copied()
    }

    /// Layers in use of the array `class` (index in [`TEXTURE_CLASSES`]).
    pub fn layer_count(&self, class: usize) -> u32 {
        self.layer_counts[class]
    }

    fn add(&mut self, name: &str, texture: &TextureData) -> eyre::Result<LayerData> {
        let Fitted { class, repeats_log2, mips } = fit(texture)?;
        let last_level = mips.len().checked_sub(1).ok_or_else(|| eyre!("smaller than a block, it cannot repeat"))?;
        let layer = self.layer_counts[class];
        ensure!(layer < MAX_ARRAY_LAYERS, "the array of {:?} is full", TEXTURE_CLASSES[class]);
        self.layer_counts[class] += 1;
        let place = LayerPlace { class, layer, repeats_log2, last_level: last_level as u32 };
        self.words.insert(name.to_owned(), TextureWord::new(place));
        Ok(LayerData { class, layer, mips })
    }
}

/// A texture spread over a layer of its array.
struct Fitted {
    class: usize,
    repeats_log2: [u32; 2],
    mips: Vec<LayerMip>,
}

/// Spreads a texture over a layer of the smallest array that holds it.
fn fit(texture: &TextureData) -> eyre::Result<Fitted> {
    let &TextureData { width, height, format, .. } = texture;
    let array_format = LayerFormat::of_texture(format).ok_or_else(|| eyre!("format {format} has no array"))?;
    let of_format = |class: &TextureClass| class.format == array_format;
    let holds = |class: &TextureClass| of_format(class) && class.size >= width.max(height);
    let class = TEXTURE_CLASSES.iter().position(holds);
    if let Some(class) = class {
        let size = TEXTURE_CLASSES[class].size;
        if size.is_multiple_of(width) && size.is_multiple_of(height) {
            // A layer's side is a power of two, so the quotient is one too.
            let repeats_log2 = [(size / width).ilog2(), (size / height).ilog2()];
            return Ok(Fitted { class, repeats_log2, mips: repeated_mips(texture, array_format, repeats_log2) });
        }
    }
    ensure!(array_format == LayerFormat::Rgba8, "{width}x{height} {array_format:?} does not fill a layer by repeating");
    let class = class.or_else(|| TEXTURE_CLASSES.iter().rposition(of_format)).ok_or_else(|| eyre!("no RGBA8 array"))?;
    let resampled = resampled(texture, TEXTURE_CLASSES[class].size)?;
    let repeats_log2 = [0, 0];
    Ok(Fitted { class, repeats_log2, mips: repeated_mips(&resampled, array_format, repeats_log2) })
}

/// The levels of `texture`, each repeated along s and t. They end before the level that would be narrower than a block
/// along an axis it repeats on: its copies would have to share a block. None is left of a texture that is as narrow
/// itself.
fn repeated_mips(texture: &TextureData, format: LayerFormat, repeats_log2: [u32; 2]) -> Vec<LayerMip> {
    let edge = format.block_edge();
    let [repeats_s, repeats_t] = repeats_log2.map(|log2| 1usize << log2);
    let mut levels = texture.data.as_slice();
    let mut mips = Vec::with_capacity(texture.mip_count as usize);
    for level in 0..texture.mip_count {
        if (repeats_s > 1 && texture.width >> level < edge) || (repeats_t > 1 && texture.height >> level < edge) {
            break;
        }
        let (width, height) = mip_extent(texture.width, texture.height, level);
        let row_bytes = width.div_ceil(edge) as usize * format.block_bytes();
        let rows = height.div_ceil(edge) as usize;
        let (blocks, rest) = levels.split_at(row_bytes * rows);
        levels = rest;
        let repeated_rows = blocks.chunks_exact(row_bytes).flat_map(|row| row.repeat(repeats_s)).collect::<Vec<u8>>();
        mips.push(LayerMip {
            bytes: repeated_rows.repeat(repeats_t),
            bytes_per_row: (row_bytes * repeats_s) as u32,
            rows: (rows * repeats_t) as u32,
        });
    }
    mips
}

/// Level 0 of an RGBA8 texture stretched to `size` x `size` with the simulator's sampler, which wraps.
fn resampled(texture: &TextureData, size: u32) -> eyre::Result<TextureData> {
    let (width, height) = (texture.width as usize, texture.height as usize);
    let level_0 = texture.data.get(..width * height * RGBA8_BYTES_PER_PIXEL);
    let source = level_0
        .and_then(|pixels| RasterTexture::from_rgba8(width, height, pixels))
        .ok_or_else(|| eyre!("{width}x{height}: bad texture size"))?;
    // The middle of a texel of the layer, in the texture's coordinates.
    let middle = |texel: u32| (texel as f32 + 0.5) / size as f32;
    let data = (0..size)
        .flat_map(|y| (0..size).map(move |x| (x, y)))
        .flat_map(|(x, y)| source.sample(middle(x), middle(y)))
        .map(|channel| (channel * f32::from(u8::MAX)).round() as u8)
        .collect();
    Ok(TextureData { width: size, height: size, format: texture.format, mip_count: 1, data })
}

#[cfg(test)]
mod tests {
    use particle_sim::nif::desc::{TextureAddressing, TextureFilter};

    use super::*;
    use crate::test_package::{self, TestPackage};

    const WRAP: TextureAddressing = TextureAddressing { wrap_s: true, wrap_t: true };
    /// The steps a sampled coordinate takes, not a multiple of a texel, and their number: from -1.5 to 2.5 repeats.
    const COORDINATE_START: f32 = -1.5;
    const COORDINATE_STEP: f32 = 0.137;
    const COORDINATE_COUNT: usize = 30;
    const SAMPLE_TOLERANCE: f32 = 1e-4;
    const RGBA8_128: usize = 5;
    const BC1_128: usize = 4;

    /// Different pixels everywhere, in every level.
    fn patterned(width: u32, height: u32, mip_count: u32) -> TextureData {
        let texels: u32 = (0..mip_count).map(|level| mip_extent(width, height, level)).map(|(w, h)| w * h).sum();
        // Low bytes of multiples of odd numbers: neighbours differ in every channel.
        let data = (0..texels).flat_map(|texel| [37, 101, 11, 83].map(|factor| (texel * factor) as u8)).collect();
        TextureData { width, height, format: TEXTURE_FORMAT_RGBA8, mip_count, data }
    }

    /// An RGBA8 texture as the simulator samples it, with all its levels.
    fn raster_of(texture: &TextureData) -> RasterTexture {
        let mut rest = texture.data.as_slice();
        let levels: Vec<&[u8]> = (0..texture.mip_count)
            .map(|level| {
                let (width, height) = mip_extent(texture.width, texture.height, level);
                let (pixels, below) = rest.split_at((width * height) as usize * RGBA8_BYTES_PER_PIXEL);
                rest = below;
                pixels
            })
            .collect();
        RasterTexture::from_rgba8_levels(texture.width as usize, texture.height as usize, &levels).unwrap()
    }

    #[test]
    fn texture_words_round_trip() {
        let last_class = TEXTURE_CLASSES.len() - 1;
        let places = [(0, [0, 0], 0), (MAX_ARRAY_LAYERS - 1, [7, 5], 9), (17, [1, 6], 3)];
        for (class, at) in (0..=last_class).flat_map(|class| places.map(|at| (class, at))) {
            let (layer, repeats_log2, last_level) = at;
            let place = LayerPlace { class, layer, repeats_log2, last_level };
            for clamps in [[false, false], [true, false], [false, true], [true, true]] {
                let word = TextureWord::new(place).addressed(!clamps[0], !clamps[1]).addressed(clamps[0], clamps[1]);
                assert_eq!((word.place(), word.clamps()), (Some(place), clamps), "{word:?}");
            }
        }
        assert_eq!(TextureWord::WHITE.addressed(true, false).place(), None);
        assert!(last_class < WHITE_CLASS as usize - 1, "a class is left between the arrays and white");
    }

    #[test]
    fn every_size_of_a_layer_fits_the_word() {
        for class in TEXTURE_CLASSES {
            assert!(class.size.is_power_of_two());
            assert!(class.size.ilog2() <= LAST_LEVEL_MASK);
            assert!((class.size / class.format.block_edge()).ilog2() <= REPEATS_MASK, "{class:?}");
        }
    }

    /// A layer sampled as [`TextureWord::addressed`] says, at a level of detail from 0 to the last level.
    fn sample_layer(layer: &RasterTexture, word: TextureWord, coordinates: [f32; 2], lod: f32) -> [f32; 4] {
        let place = word.place().unwrap();
        let in_level = |level: u32| {
            let [s, t] = [0, 1].map(|axis| {
                let texels = TEXTURE_CLASSES[place.class].size >> place.repeats_log2[axis] >> level;
                let half_texel = 0.5 / texels as f32;
                let coordinate = coordinates[axis];
                let addressed =
                    if word.clamps()[axis] { coordinate.clamp(half_texel, 1.0 - half_texel) } else { coordinate };
                addressed / (1u32 << place.repeats_log2[axis]) as f32
            });
            layer.sample_filtered(s, t, level as f32, WRAP, TextureFilter::TRILERP)
        };
        let (finer, coarser) = (in_level(lod.floor() as u32), in_level(lod.ceil() as u32));
        std::array::from_fn(|channel| finer[channel] + (coarser[channel] - finer[channel]) * lod.fract())
    }

    #[test]
    fn a_repeated_layer_is_sampled_like_its_texture() {
        // The width and height, the levels down to 1x1, and what is kept of them: the repeats and the levels before the
        // one half a texel high.
        for (width, height, levels, repeats_log2, kept) in
            [(4, 4, 3, [5, 5], 3), (8, 2, 4, [4, 6], 2), (128, 16, 8, [0, 3], 5)]
        {
            let texture = patterned(width, height, levels);
            let fitted = fit(&texture).unwrap();
            assert_eq!((fitted.class, fitted.repeats_log2, fitted.mips.len()), (RGBA8_128, repeats_log2, kept));
            let size = TEXTURE_CLASSES[RGBA8_128].size as usize;
            let mips: Vec<&[u8]> = fitted.mips.iter().map(|mip| mip.bytes.as_slice()).collect();
            let layer = RasterTexture::from_rgba8_levels(size, size, &mips).unwrap();
            assert_eq!(layer.level_count(), kept);
            let texture = raster_of(&texture);
            assert_eq!(texture.level_count(), levels as usize);

            let place = LayerPlace { class: RGBA8_128, layer: 0, repeats_log2, last_level: kept as u32 - 1 };
            let coordinate = |step: usize| COORDINATE_START + step as f32 * COORDINATE_STEP;
            let steps = (0..COORDINATE_COUNT * COORDINATE_COUNT).map(|i| (i % COORDINATE_COUNT, i / COORDINATE_COUNT));
            for (s, t) in steps.map(|(s, t)| (coordinate(s), coordinate(t))) {
                for [clamp_s, clamp_t] in [[false, false], [true, false], [false, true], [true, true]] {
                    let word = TextureWord::new(place).addressed(clamp_s, clamp_t);
                    let addressing = TextureAddressing { wrap_s: !clamp_s, wrap_t: !clamp_t };
                    for lod in [0.0, 0.3, 1.0, 1.6, 2.0, 3.5].into_iter().filter(|&lod| lod <= (kept - 1) as f32) {
                        let expected = texture.sample_filtered(s, t, lod, addressing, TextureFilter::TRILERP);
                        let sampled = sample_layer(&layer, word, [s, t], lod);
                        let near = expected.iter().zip(sampled).all(|(a, b)| (a - b).abs() < SAMPLE_TOLERANCE);
                        assert!(near, "{width}x{height}, ({s}, {t}) at level {lod}, {addressing:?}: {expected:?} and \
                                       {sampled:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn blocks_are_repeated_whole() {
        // 8x4 texels: two blocks beside each other, then one of level 1 (4x2) and one each of the levels 2x1 and 1x1.
        let block = |value: u8| [value; BC1_BLOCK_BYTES];
        let data = [block(1), block(2), block(3), block(4), block(5)].concat();
        let texture = TextureData { width: 8, height: 4, format: TEXTURE_FORMAT_BC1, mip_count: 4, data };
        let Fitted { class, repeats_log2, mips } = fit(&texture).unwrap();
        assert_eq!((class, repeats_log2), (BC1_128, [4, 5]));
        assert_eq!(mips.len(), 1, "level 1 is two texels high, half a block");
        let blocks_per_side = TEXTURE_CLASSES[class].size / BC_BLOCK_EDGE;
        assert_eq!((mips[0].bytes_per_row, mips[0].rows), (blocks_per_side * BC1_BLOCK_BYTES as u32, blocks_per_side));
        let pairs = blocks_per_side * blocks_per_side / 2;
        assert_eq!(mips[0].bytes, [block(1), block(2)].concat().repeat(pairs as usize));

        // A texture as large as its layer keeps the levels smaller than a block.
        let side = TEXTURE_CLASSES[class].size;
        let full = TextureData { width: side, height: side, mip_count: side.ilog2() + 1, ..texture };
        let length = udd_assets::effects_ec::texture_payload_len(full.format, side, side, full.mip_count).unwrap();
        let full = fit(&TextureData { data: vec![7; length], ..full }).unwrap();
        assert_eq!((full.repeats_log2, full.mips.len() as u32), ([0, 0], side.ilog2() + 1));
        assert_eq!(full.mips.last().unwrap().bytes, block(7));
    }

    #[test]
    fn a_texture_narrower_than_a_block_is_refused() {
        for (width, height) in [(2, 2), (2, 128), (128, 1)] {
            let length = udd_assets::effects_ec::texture_payload_len(TEXTURE_FORMAT_BC7, width, height, 1).unwrap();
            let format = TEXTURE_FORMAT_BC7;
            let texture = TextureData { width, height, format, mip_count: 1, data: vec![0; length] };
            assert!(TextureLayers::default().add("tiny.tga", &texture).is_err(), "{width}x{height}");
        }
    }

    #[test]
    fn plain_pixels_of_an_odd_size_are_resampled() {
        for (width, height) in [(125, 125), (129, 128)] {
            let texture = patterned(width, height, 1);
            let Fitted { class, repeats_log2, mips } = fit(&texture).unwrap();
            assert_eq!((class, repeats_log2, mips.len()), (RGBA8_128, [0, 0], 1));
            let size = TEXTURE_CLASSES[class].size as usize;
            assert_eq!(mips[0].bytes.len(), size * size * RGBA8_BYTES_PER_PIXEL);
        }
        let grey = TextureData { data: vec![90; 125 * 125 * RGBA8_BYTES_PER_PIXEL], ..patterned(125, 125, 1) };
        assert!(fit(&grey).unwrap().mips[0].bytes.iter().all(|&byte| byte == 90));
        let blocks = TextureData { format: TEXTURE_FORMAT_BC7, ..patterned(12, 12, 1) };
        assert!(fit(&blocks).is_err(), "blocks are not resampled");
    }

    #[test]
    fn every_texture_with_pixels_has_a_word() {
        let (package, _) = test_package::open(TestPackage::standard());
        let (layers, uploads) = TextureLayers::load(&package).unwrap();
        assert_eq!(uploads.len(), 3);
        assert_eq!(layers.layer_count(RGBA8_128), 3);
        assert!(layers.word("Data\\Effects\\SPARK.TGA").is_some());
        assert_eq!(layers.word("gone.tga"), None);
        assert_eq!(layers.word("never.tga"), None);
        for (upload, name) in uploads.iter().zip(["smoke.nif#0", "spark.tga", "unused.tga"]) {
            let place = layers.word(name).unwrap().place().unwrap();
            assert_eq!((place.class, place.layer), (upload.class, upload.layer));
            assert_eq!(place.last_level as usize + 1, upload.mips.len());
        }
    }
}
