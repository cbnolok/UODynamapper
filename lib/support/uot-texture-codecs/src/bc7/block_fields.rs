//! Every BC7 mode (0 to 7) as fields: unpacked from a block, packed back bit for bit, decoded as the format reference
//! decodes them, and re-solved for given pixels (indices picked for fixed endpoints, or endpoints fitted to fixed
//! indices). Each mode keeps its own rules: its subsets and partition (modes 0 to 3 and 7), the anchor texel of each
//! subset whose index leaves out its top bit, its p-bits (one per endpoint in modes 0, 3, 6 and 7, one per subset in
//! mode 1), the rotation of modes 4 and 5 and mode 4's index selector. The lossy conditioning ([`super::condition`])
//! edits blocks through it; the tests check the round trip and the decode against [`super::decode_bc7_to_rgba8888`].

use super::tables::{
    BC7_ANCHOR_SECOND_SUBSET, BC7_ANCHOR_THIRD_SUBSET1, BC7_ANCHOR_THIRD_SUBSET2, BC7_PARTITION2, BC7_PARTITION3,
};

/// Texels of a block.
pub const TEXELS: usize = 16;
const CHANNELS: usize = 4;
const COLOUR_CHANNELS: usize = 3;
const ALPHA: usize = 3;
const BLOCK_BITS: u32 = 128;
/// The interpolation weights of 2-, 3- and 4-bit indices, out of `WEIGHT_ONE`.
const WEIGHTS_2: [u32; 4] = [0, 21, 43, 64];
const WEIGHTS_3: [u32; 8] = [0, 9, 18, 27, 37, 46, 55, 64];
const WEIGHTS_4: [u32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];
const WEIGHT_ONE: u32 = 64;
const WEIGHT_ROUND: u32 = 32;
const WEIGHT_SHIFT: u32 = 6;
/// The most values an index takes (4 bits).
const MAX_INDEX_VALUES: usize = WEIGHTS_4.len();
pub const MODE_4: u8 = 4;
pub const MODE_5: u8 = 5;
pub const MODE_6: u8 = 6;
/// The modes, 0 to 7 (a block whose first byte is zero is the reserved encoding, which has none).
pub const MODES: u8 = 8;
/// The most subsets a mode splits a block into, and so the most endpoints a block holds.
pub const MAX_SUBSETS: usize = 3;
pub const MAX_ENDPOINTS: usize = 2 * MAX_SUBSETS;
/// The alpha of the modes that store none (0 to 3).
const OPAQUE: u8 = u8::MAX;
const PBIT_BITS: u32 = 1;

pub type Rgba = [u8; CHANNELS];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PBits {
    None,
    /// One per endpoint (modes 0, 3, 6 and 7).
    Unique,
    /// One per subset, shared by its two endpoints (mode 1).
    Shared,
}

/// A mode's fields, as the format's table of modes gives them.
struct Layout {
    subsets: usize,
    partition_bits: u32,
    /// Modes 4 and 5: the channel swapped with alpha.
    rotation_bits: u32,
    /// Mode 4: which of its two index sets serves the colour.
    selector_bits: u32,
    colour_bits: u32,
    /// Zero for the modes that store no alpha (they decode opaque).
    alpha_bits: u32,
    pbits: PBits,
    /// The index set every mode has (the one stored first), and modes 4 and 5's second set (zero in the others).
    first_index_bits: u32,
    second_index_bits: u32,
}

const LAYOUTS: [Layout; MODES as usize] = [
    Layout { subsets: 3, partition_bits: 4, rotation_bits: 0, selector_bits: 0, colour_bits: 4, alpha_bits: 0,
        pbits: PBits::Unique, first_index_bits: 3, second_index_bits: 0 },
    Layout { subsets: 2, partition_bits: 6, rotation_bits: 0, selector_bits: 0, colour_bits: 6, alpha_bits: 0,
        pbits: PBits::Shared, first_index_bits: 3, second_index_bits: 0 },
    Layout { subsets: 3, partition_bits: 6, rotation_bits: 0, selector_bits: 0, colour_bits: 5, alpha_bits: 0,
        pbits: PBits::None, first_index_bits: 2, second_index_bits: 0 },
    Layout { subsets: 2, partition_bits: 6, rotation_bits: 0, selector_bits: 0, colour_bits: 7, alpha_bits: 0,
        pbits: PBits::Unique, first_index_bits: 2, second_index_bits: 0 },
    Layout { subsets: 1, partition_bits: 0, rotation_bits: 2, selector_bits: 1, colour_bits: 5, alpha_bits: 6,
        pbits: PBits::None, first_index_bits: 2, second_index_bits: 3 },
    Layout { subsets: 1, partition_bits: 0, rotation_bits: 2, selector_bits: 0, colour_bits: 7, alpha_bits: 8,
        pbits: PBits::None, first_index_bits: 2, second_index_bits: 2 },
    Layout { subsets: 1, partition_bits: 0, rotation_bits: 0, selector_bits: 0, colour_bits: 7, alpha_bits: 7,
        pbits: PBits::Unique, first_index_bits: 4, second_index_bits: 0 },
    Layout { subsets: 2, partition_bits: 6, rotation_bits: 0, selector_bits: 0, colour_bits: 5, alpha_bits: 5,
        pbits: PBits::Unique, first_index_bits: 2, second_index_bits: 0 },
];

/// One block of any mode as its fields. Endpoint values are as stored (before the p-bit and the expansion to 8 bits),
/// two per subset (subset `s` has endpoints `2 s` and `2 s + 1`), red, green, blue and alpha, alpha 0 in the modes that
/// store none. The indices are one per texel, the anchor texels' included. The colour set serves alpha too in modes 6
/// and 7; modes 4 and 5 have a set of their own for it, `alpha_index`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Block {
    pub mode: u8,
    /// Modes 0 to 3 and 7: which subset each texel belongs to.
    pub partition: u8,
    /// Modes 4 and 5: the channel swapped with alpha (0 none, 1 red, 2 green, 3 blue).
    pub rotation: u8,
    /// Mode 4: 1 when the colour takes the 3-bit indices.
    pub index_mode: u8,
    pub endpoints: [Rgba; MAX_ENDPOINTS],
    /// One per endpoint; mode 1's two endpoints of a subset hold the same one.
    pub pbits: [u8; MAX_ENDPOINTS],
    pub colour_index: [u8; TEXELS],
    pub alpha_index: [u8; TEXELS],
}

struct Reader {
    bits: u128,
    at: u32,
}

impl Reader {
    fn take(&mut self, count: u32) -> u8 {
        let value = ((self.bits >> self.at) & ((1u128 << count) - 1)) as u8;
        self.at += count;
        value
    }
}

struct Writer {
    bits: u128,
    at: u32,
}

impl Writer {
    fn put(&mut self, value: u8, count: u32) {
        debug_assert!(u32::from(value) < (1 << count), "{value} does not fit {count} bits");
        self.bits |= u128::from(value) << self.at;
        self.at += count;
    }
}

fn expand(value: u8, bits: u32) -> u8 {
    if bits >= 8 {
        return value;
    }
    let shifted = u32::from(value) << (8 - bits);
    (shifted | (shifted >> bits)) as u8
}

fn weights(bits: u32) -> &'static [u32] {
    match bits {
        2 => &WEIGHTS_2,
        3 => &WEIGHTS_3,
        _ => &WEIGHTS_4,
    }
}

fn interpolate(low: u8, high: u8, weight: u32) -> u8 {
    (((WEIGHT_ONE - weight) * u32::from(low) + weight * u32::from(high) + WEIGHT_ROUND) >> WEIGHT_SHIFT) as u8
}

fn rotate(pixel: &mut Rgba, rotation: u8) {
    if rotation > 0 {
        pixel.swap(usize::from(rotation - 1), ALPHA);
    }
}

impl Block {
    /// A block of `mode` with every field zero.
    pub fn empty(mode: u8) -> Self {
        Self { mode, partition: 0, rotation: 0, index_mode: 0, endpoints: [[0; CHANNELS]; MAX_ENDPOINTS],
            pbits: [0; MAX_ENDPOINTS], colour_index: [0; TEXELS], alpha_index: [0; TEXELS] }
    }

    /// The mode of a block's first byte: its lowest set bit.
    pub fn mode_of(bytes: &[u8; 16]) -> Option<u8> {
        (bytes[0] != 0).then(|| bytes[0].trailing_zeros() as u8)
    }

    fn layout(&self) -> &'static Layout {
        &LAYOUTS[usize::from(self.mode)]
    }

    pub fn subsets(&self) -> usize {
        self.layout().subsets
    }

    /// The subset texel `texel` belongs to under the block's partition.
    pub fn subset_of(&self, texel: usize) -> usize {
        let at = usize::from(self.partition) * TEXELS + texel;
        match self.subsets() {
            2 => usize::from(BC7_PARTITION2[at]),
            3 => usize::from(BC7_PARTITION3[at]),
            _ => 0,
        }
    }

    /// Each subset's anchor texel, whose colour index the format stores without its top bit (texel 0 for the first
    /// subset and for the alpha set of modes 4 and 5); entries past the block's subsets are 0.
    pub fn anchors(&self) -> [usize; MAX_SUBSETS] {
        let partition = usize::from(self.partition);
        match self.subsets() {
            2 => [0, usize::from(BC7_ANCHOR_SECOND_SUBSET[partition]), 0],
            3 => [0, usize::from(BC7_ANCHOR_THIRD_SUBSET1[partition]), usize::from(BC7_ANCHOR_THIRD_SUBSET2[partition])],
            _ => [0; MAX_SUBSETS],
        }
    }

    fn colour_anchor(&self, texel: usize) -> bool {
        self.anchors()[..self.subsets()].contains(&texel)
    }

    /// The index bits of the colour and the alpha set (0 when the colour set serves alpha too, or the mode has none).
    pub fn index_bits(&self) -> (u32, u32) {
        let layout = self.layout();
        if self.mode == MODE_4 && self.index_mode == 1 {
            (layout.second_index_bits, layout.first_index_bits)
        } else {
            (layout.first_index_bits, layout.second_index_bits)
        }
    }

    /// The bits the index sets take in the block: each texel's index, less the anchors' top bits.
    pub fn index_record_bits(&self) -> u32 {
        let layout = self.layout();
        let second = if layout.second_index_bits > 0 { TEXELS as u32 * layout.second_index_bits - 1 } else { 0 };
        TEXELS as u32 * layout.first_index_bits - layout.subsets as u32 + second
    }

    /// Whether the colour set serves alpha too (modes 6 and 7, which interpolate all four channels with one index).
    fn joint_alpha(&self) -> bool {
        let layout = self.layout();
        layout.alpha_bits > 0 && layout.second_index_bits == 0
    }

    /// The channels the colour set is chosen and fitted on: all four in modes 6 and 7, the colour alone elsewhere (modes
    /// 4 and 5 have an alpha set of their own, modes 0 to 3 decode opaque).
    fn colour_set_channels(&self) -> usize {
        if self.joint_alpha() { CHANNELS } else { COLOUR_CHANNELS }
    }

    pub fn unpack(bytes: &[u8; 16]) -> Option<Self> {
        let mode = Self::mode_of(bytes)?;
        let mut block = Self::empty(mode);
        let layout = block.layout();
        let mut reader = Reader { bits: u128::from_le_bytes(*bytes), at: u32::from(mode) + 1 };
        block.partition = reader.take(layout.partition_bits);
        block.rotation = reader.take(layout.rotation_bits);
        block.index_mode = reader.take(layout.selector_bits);
        let endpoints = 2 * layout.subsets;
        for channel in 0..COLOUR_CHANNELS {
            for endpoint in 0..endpoints {
                block.endpoints[endpoint][channel] = reader.take(layout.colour_bits);
            }
        }
        for endpoint in 0..endpoints {
            block.endpoints[endpoint][ALPHA] = reader.take(layout.alpha_bits);
        }
        match layout.pbits {
            PBits::None => {}
            PBits::Unique => (0..endpoints).for_each(|endpoint| block.pbits[endpoint] = reader.take(PBIT_BITS)),
            PBits::Shared => for subset in 0..layout.subsets {
                let pbit = reader.take(PBIT_BITS);
                block.pbits[2 * subset] = pbit;
                block.pbits[2 * subset + 1] = pbit;
            },
        }
        let (colour_index_bits, alpha_index_bits) = block.index_bits();
        let read_set = |reader: &mut Reader, set: &mut [u8; TEXELS], bits: u32, anchor: &dyn Fn(usize) -> bool| {
            for (texel, index) in set.iter_mut().enumerate() {
                *index = reader.take(if anchor(texel) { bits - 1 } else { bits });
            }
        };
        let mut colour_index = [0; TEXELS];
        let mut alpha_index = [0; TEXELS];
        // Mode 4 stores the 2-bit set first, whichever channels it serves; the second set's anchor is texel 0.
        if mode == MODE_4 && block.index_mode == 1 {
            read_set(&mut reader, &mut alpha_index, alpha_index_bits, &|texel| texel == 0);
            read_set(&mut reader, &mut colour_index, colour_index_bits, &|texel| texel == 0);
        } else {
            read_set(&mut reader, &mut colour_index, colour_index_bits, &|texel| block.colour_anchor(texel));
            if alpha_index_bits > 0 {
                read_set(&mut reader, &mut alpha_index, alpha_index_bits, &|texel| texel == 0);
            }
        }
        block.colour_index = colour_index;
        block.alpha_index = alpha_index;
        debug_assert_eq!(reader.at, BLOCK_BITS);
        Some(block)
    }

    /// The block's bytes; the anchor indices must have their top bit clear (see [`Self::fix_anchors`]).
    pub fn pack(&self) -> [u8; 16] {
        let layout = self.layout();
        let mut writer = Writer { bits: 1u128 << self.mode, at: u32::from(self.mode) + 1 };
        writer.put(self.partition, layout.partition_bits);
        writer.put(self.rotation, layout.rotation_bits);
        writer.put(self.index_mode, layout.selector_bits);
        let endpoints = 2 * layout.subsets;
        for channel in 0..COLOUR_CHANNELS {
            for endpoint in 0..endpoints {
                writer.put(self.endpoints[endpoint][channel], layout.colour_bits);
            }
        }
        for endpoint in 0..endpoints {
            writer.put(self.endpoints[endpoint][ALPHA], layout.alpha_bits);
        }
        match layout.pbits {
            PBits::None => {}
            PBits::Unique => (0..endpoints).for_each(|endpoint| writer.put(self.pbits[endpoint], PBIT_BITS)),
            PBits::Shared => (0..layout.subsets).for_each(|subset| writer.put(self.pbits[2 * subset], PBIT_BITS)),
        }
        let (colour_index_bits, alpha_index_bits) = self.index_bits();
        let write_set = |writer: &mut Writer, set: &[u8; TEXELS], bits: u32, anchor: &dyn Fn(usize) -> bool| {
            for (texel, &index) in set.iter().enumerate() {
                writer.put(index, if anchor(texel) { bits - 1 } else { bits });
            }
        };
        if self.mode == MODE_4 && self.index_mode == 1 {
            write_set(&mut writer, &self.alpha_index, alpha_index_bits, &|texel| texel == 0);
            write_set(&mut writer, &self.colour_index, colour_index_bits, &|texel| texel == 0);
        } else {
            write_set(&mut writer, &self.colour_index, colour_index_bits, &|texel| self.colour_anchor(texel));
            if alpha_index_bits > 0 {
                write_set(&mut writer, &self.alpha_index, alpha_index_bits, &|texel| texel == 0);
            }
        }
        debug_assert_eq!(writer.at, BLOCK_BITS);
        writer.bits.to_le_bytes()
    }

    /// The 8-bit endpoints, before the rotation: each stored value with its p-bit, expanded; alpha 255 in the modes
    /// that store none.
    fn endpoint_values(&self) -> [Rgba; MAX_ENDPOINTS] {
        let layout = self.layout();
        std::array::from_fn(|endpoint| {
            let pbit = self.pbits[endpoint];
            let value = |stored: u8, bits: u32| match layout.pbits {
                PBits::None => expand(stored, bits),
                PBits::Unique | PBits::Shared => expand(stored << 1 | pbit, bits + PBIT_BITS),
            };
            let stored = self.endpoints[endpoint];
            [value(stored[0], layout.colour_bits), value(stored[1], layout.colour_bits),
                value(stored[2], layout.colour_bits),
                if layout.alpha_bits == 0 { OPAQUE } else { value(stored[ALPHA], layout.alpha_bits) }]
        })
    }

    pub fn decode(&self) -> [Rgba; TEXELS] {
        let values = self.endpoint_values();
        let (colour_index_bits, alpha_index_bits) = self.index_bits();
        let (colour_weights, alpha_weights) = (weights(colour_index_bits), weights(alpha_index_bits.max(2)));
        std::array::from_fn(|texel| {
            let subset = self.subset_of(texel);
            let (low, high) = (values[2 * subset], values[2 * subset + 1]);
            let colour_weight = colour_weights[usize::from(self.colour_index[texel])];
            let alpha_weight = if alpha_index_bits == 0 { colour_weight } else {
                alpha_weights[usize::from(self.alpha_index[texel])]
            };
            let mut pixel = [
                interpolate(low[0], high[0], colour_weight),
                interpolate(low[1], high[1], colour_weight),
                interpolate(low[2], high[2], colour_weight),
                interpolate(low[ALPHA], high[ALPHA], alpha_weight),
            ];
            rotate(&mut pixel, self.rotation);
            pixel
        })
    }

    /// Swaps a subset's endpoints (with their p-bits) and inverts its indices where its anchor index has its top bit
    /// set, which the format cannot store, and the same for the alpha set of modes 4 and 5; the decode is unchanged.
    pub fn fix_anchors(&mut self) {
        let (colour_index_bits, alpha_index_bits) = self.index_bits();
        let colour_top = (1u8 << colour_index_bits) - 1;
        let channels = self.colour_set_channels();
        let anchors = self.anchors();
        for subset in 0..self.subsets() {
            if self.colour_index[anchors[subset]] <= colour_top / 2 {
                continue;
            }
            let (low, high) = (2 * subset, 2 * subset + 1);
            for channel in 0..channels {
                let value = self.endpoints[low][channel];
                self.endpoints[low][channel] = self.endpoints[high][channel];
                self.endpoints[high][channel] = value;
            }
            self.pbits.swap(low, high);
            for texel in 0..TEXELS {
                if self.subset_of(texel) == subset {
                    self.colour_index[texel] = colour_top - self.colour_index[texel];
                }
            }
        }
        if alpha_index_bits > 0 {
            let alpha_top = (1u8 << alpha_index_bits) - 1;
            if self.alpha_index[0] > alpha_top / 2 {
                let value = self.endpoints[0][ALPHA];
                self.endpoints[0][ALPHA] = self.endpoints[1][ALPHA];
                self.endpoints[1][ALPHA] = value;
                self.alpha_index.iter_mut().for_each(|index| *index = alpha_top - *index);
            }
        }
    }

    /// Picks each texel's indices for the block's endpoints, nearest in squared error to `pixels`: the colour set on
    /// its subset's endpoints over the colour (all four channels in modes 6 and 7), the alpha set of modes 4 and 5
    /// apart. With `keep_endpoints` an anchor texel takes only the indices it can store, so the endpoints stay as they
    /// are; otherwise any, and [`Self::fix_anchors`] then swaps the subsets whose anchor took another.
    fn select_indices(&mut self, pixels: &[Rgba; TEXELS], keep_endpoints: bool) {
        let values = self.endpoint_values();
        let (colour_index_bits, alpha_index_bits) = self.index_bits();
        let colour_weights = weights(colour_index_bits);
        let channels = self.colour_set_channels();
        let mut palettes = [[[0u8; CHANNELS]; MAX_INDEX_VALUES]; MAX_SUBSETS];
        for (subset, palette) in palettes.iter_mut().enumerate().take(self.subsets()) {
            let (low, high) = (values[2 * subset], values[2 * subset + 1]);
            for (entry, &weight) in palette.iter_mut().zip(colour_weights) {
                *entry = std::array::from_fn(|channel| interpolate(low[channel], high[channel], weight));
            }
        }
        let alpha_weights = weights(alpha_index_bits.max(2));
        let alpha_values: [u8; MAX_INDEX_VALUES] = std::array::from_fn(|at| {
            alpha_weights.get(at).map_or(0, |&weight| interpolate(values[0][ALPHA], values[1][ALPHA], weight))
        });
        let anchors = self.anchors();
        let subsets = self.subsets();
        for texel in 0..TEXELS {
            let mut pixel = pixels[texel];
            rotate(&mut pixel, self.rotation);
            let palette = &palettes[self.subset_of(texel)];
            let anchor = anchors[..subsets].contains(&texel);
            let colour_entries = if keep_endpoints && anchor { colour_weights.len() / 2 } else { colour_weights.len() };
            let error = |entry: &Rgba| -> u32 {
                (0..channels).map(|channel| (i32::from(entry[channel]) - i32::from(pixel[channel])).unsigned_abs().pow(2))
                    .sum()
            };
            self.colour_index[texel] = (0..colour_entries).min_by_key(|&at| error(&palette[at])).unwrap_or(0) as u8;
            if alpha_index_bits > 0 {
                let alpha_entries = if keep_endpoints && texel == 0 { alpha_weights.len() / 2 } else { alpha_weights.len() };
                self.alpha_index[texel] = (0..alpha_entries).min_by_key(|&at| {
                    (i32::from(alpha_values[at]) - i32::from(pixel[ALPHA])).unsigned_abs()
                }).unwrap_or(0) as u8;
            }
        }
    }

    /// Picks each texel's indices for the block's endpoints (see `select_indices`), then fixes the anchors.
    pub fn pick_indices(&mut self, pixels: &[Rgba; TEXELS]) {
        self.select_indices(pixels, false);
        self.fix_anchors();
    }

    /// Picks each texel's indices for the block's endpoints, an anchor taking only the indices it can store, so the
    /// fields before the indices (partition, rotation, selector, endpoints and p-bits) stay exactly as they are.
    pub fn pick_indices_keeping_endpoints(&mut self, pixels: &[Rgba; TEXELS]) {
        self.select_indices(pixels, true);
    }

    /// Fits each subset's colour endpoints (and in modes 6 and 7 their alpha) to `pixels` by least squares for the
    /// block's colour indices, rounds them to the mode's precision with the p-bits that round them nearest (one per
    /// endpoint, or one per subset in mode 1), then picks the indices again for the rounded endpoints. Modes 4 and 5
    /// keep their alpha endpoints. A subset whose indices are all equal has no fit and keeps its endpoints; the block
    /// stays as it is when no subset has one.
    pub fn fit_endpoints(&mut self, pixels: &[Rgba; TEXELS]) {
        if self.fit(pixels) {
            self.pick_indices(pixels);
        }
    }

    /// Fits the endpoints as [`Self::fit_endpoints`] does, keeping the indices as they are, so the index bits stay
    /// exactly as they are.
    pub fn fit_endpoints_keeping_indices(&mut self, pixels: &[Rgba; TEXELS]) {
        self.fit(pixels);
    }

    /// The least-squares fit of [`Self::fit_endpoints`], without picking the indices again; whether a subset had one.
    fn fit(&mut self, pixels: &[Rgba; TEXELS]) -> bool {
        let layout = self.layout();
        let (colour_index_bits, _) = self.index_bits();
        let colour_weights = weights(colour_index_bits);
        let channels = self.colour_set_channels();
        let rotated: [Rgba; TEXELS] = std::array::from_fn(|texel| {
            let mut pixel = pixels[texel];
            rotate(&mut pixel, self.rotation);
            pixel
        });
        let mut fitted_any = false;
        for subset in 0..layout.subsets {
            // Normal equations of value = low (1 - t) + high t over the subset's texels.
            let (mut aa, mut ab, mut bb) = (0f64, 0f64, 0f64);
            let mut ax = [0f64; CHANNELS];
            let mut bx = [0f64; CHANNELS];
            for texel in (0..TEXELS).filter(|&texel| self.subset_of(texel) == subset) {
                let t = f64::from(colour_weights[usize::from(self.colour_index[texel])]) / f64::from(WEIGHT_ONE);
                let (a, b) = (1.0 - t, t);
                aa += a * a;
                ab += a * b;
                bb += b * b;
                for channel in 0..channels {
                    let x = f64::from(rotated[texel][channel]);
                    ax[channel] += a * x;
                    bx[channel] += b * x;
                }
            }
            let determinant = aa * bb - ab * ab;
            if determinant.abs() < f64::EPSILON {
                continue;
            }
            fitted_any = true;
            let fitted: [[f64; CHANNELS]; 2] = [
                std::array::from_fn(|channel| ((bb * ax[channel] - ab * bx[channel]) / determinant).clamp(0.0, 255.0)),
                std::array::from_fn(|channel| ((aa * bx[channel] - ab * ax[channel]) / determinant).clamp(0.0, 255.0)),
            ];
            let bits = |channel: usize| if channel == ALPHA { layout.alpha_bits } else { layout.colour_bits };
            let (low, high) = (2 * subset, 2 * subset + 1);
            match layout.pbits {
                PBits::None => for (endpoint, values) in [(low, &fitted[0]), (high, &fitted[1])] {
                    for channel in 0..channels {
                        self.endpoints[endpoint][channel] = quantize(values[channel], bits(channel));
                    }
                },
                PBits::Unique => for (endpoint, values) in [(low, &fitted[0]), (high, &fitted[1])] {
                    let pbit = best_pbit(&[values], channels, &bits);
                    self.pbits[endpoint] = pbit;
                    for channel in 0..channels {
                        self.endpoints[endpoint][channel] = quantize_with_pbit(values[channel], bits(channel), pbit);
                    }
                },
                PBits::Shared => {
                    let pbit = best_pbit(&[&fitted[0], &fitted[1]], channels, &bits);
                    for (endpoint, values) in [(low, &fitted[0]), (high, &fitted[1])] {
                        self.pbits[endpoint] = pbit;
                        for channel in 0..channels {
                            self.endpoints[endpoint][channel] = quantize_with_pbit(values[channel], bits(channel), pbit);
                        }
                    }
                }
            }
        }
        fitted_any
    }

    /// Rounds every colour endpoint value to a multiple of `1 << drop` of its stored precision, then picks the indices
    /// again. In the modes that store no alpha (0 to 3) the p-bits are only the colour endpoints' lowest bit, so they
    /// are cleared with them. Alpha endpoints, and the p-bits of the modes that store alpha, keep their values, so the
    /// silhouette and coverage edges stay where they are.
    pub fn coarsen_endpoints(&mut self, drop: u32, pixels: &[Rgba; TEXELS]) {
        if drop == 0 {
            return;
        }
        let layout = self.layout();
        let colour_bits = layout.colour_bits;
        let snap = |value: u8, bits: u32| -> u8 {
            let step = 1u32 << drop.min(bits - 1);
            let top = (1u32 << bits) - 1;
            let rounded = ((u32::from(value) + step / 2) / step) * step;
            rounded.min(top - top % step) as u8
        };
        for endpoint in 0..2 * self.subsets() {
            for channel in 0..COLOUR_CHANNELS {
                self.endpoints[endpoint][channel] = snap(self.endpoints[endpoint][channel], colour_bits);
            }
        }
        if layout.alpha_bits == 0 {
            self.pbits = [0; MAX_ENDPOINTS];
        }
        self.pick_indices(pixels);
    }
}

fn quantize(value: f64, bits: u32) -> u8 {
    // The stored value whose expansion is nearest.
    let top = (1u32 << bits) - 1;
    let guess = (value * f64::from(top) / 255.0).round() as i64;
    (guess - 1..=guess + 1).filter(|&v| v >= 0 && v <= i64::from(top))
        .min_by(|&p, &q| {
            let error = |v: i64| (f64::from(expand(v as u8, bits)) - value).abs();
            error(p).total_cmp(&error(q))
        })
        .unwrap_or(0) as u8
}

/// The stored value of `bits` bits whose expansion with the p-bit `pbit` is nearest to `value` (the nearest by rounding
/// first, so ties keep it).
fn quantize_with_pbit(value: f64, bits: u32, pbit: u8) -> u8 {
    let top = (1i64 << bits) - 1;
    let scale = f64::from((1u32 << (bits + PBIT_BITS)) - 1) / 255.0;
    let guess = (((value * scale - f64::from(pbit)) / 2.0).round() as i64).clamp(0, top);
    let error = |v: i64| (f64::from(expand((v as u8) << 1 | pbit, bits + PBIT_BITS)) - value).abs();
    [guess, guess - 1, guess + 1].into_iter().filter(|&v| (0..=top).contains(&v))
        .min_by(|&p, &q| error(p).total_cmp(&error(q)))
        .unwrap_or(0) as u8
}

/// The p-bit whose rounding of `endpoints` (fitted values per channel) is nearest, over their first `channels`
/// channels; 0 on a tie.
fn best_pbit(endpoints: &[&[f64; CHANNELS]], channels: usize, bits: &dyn Fn(usize) -> u32) -> u8 {
    (0..2u8).min_by(|&p, &q| {
        let cost = |pbit: u8| -> f64 {
            endpoints.iter().map(|values| (0..channels).map(|channel| {
                let stored = quantize_with_pbit(values[channel], bits(channel), pbit);
                (f64::from(expand(stored << 1 | pbit, bits(channel) + PBIT_BITS)) - values[channel]).powi(2)
            }).sum::<f64>()).sum()
        };
        cost(p).total_cmp(&cost(q))
    }).unwrap_or(0)
}

/// A random block of `mode` with its anchors fixed, from `seed`: every field drawn in its range.
#[cfg(test)]
pub(crate) fn sample_block(mode: u8, seed: u64) -> Block {
    let mut state = seed;
    let mut next = |bits: u32| {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((state >> 33) & ((1 << bits) - 1)) as u8
    };
    let mut block = Block::empty(mode);
    let layout = block.layout();
    block.partition = next(layout.partition_bits);
    block.rotation = next(layout.rotation_bits);
    block.index_mode = next(layout.selector_bits);
    for endpoint in 0..2 * layout.subsets {
        for channel in 0..COLOUR_CHANNELS {
            block.endpoints[endpoint][channel] = next(layout.colour_bits);
        }
        block.endpoints[endpoint][ALPHA] = next(layout.alpha_bits);
        block.pbits[endpoint] = if layout.pbits == PBits::None { 0 } else { next(PBIT_BITS) };
    }
    if layout.pbits == PBits::Shared {
        for subset in 0..layout.subsets {
            block.pbits[2 * subset + 1] = block.pbits[2 * subset];
        }
    }
    let (colour_index_bits, alpha_index_bits) = block.index_bits();
    for texel in 0..TEXELS {
        block.colour_index[texel] = next(colour_index_bits);
        block.alpha_index[texel] = next(alpha_index_bits);
    }
    block.fix_anchors();
    block
}

/// Squared error of a decoded block against its pixels, all four channels.
#[cfg(test)]
fn error(decoded: &[Rgba; TEXELS], pixels: &[Rgba; TEXELS]) -> u32 {
    decoded.iter().zip(pixels).map(|(a, b)| {
        (0..CHANNELS).map(|channel| (i32::from(a[channel]) - i32::from(b[channel])).unsigned_abs().pow(2)).sum::<u32>()
    }).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One level of error per channel and texel, squared and summed, twice over.
    const FIT_TOLERANCE: u32 = 2 * (TEXELS * CHANNELS) as u32;
    const SEEDS: u64 = 500;

    fn reference_decode(bytes: &[u8; 16]) -> Vec<u8> {
        let extent = crate::bc7::ImageExtent::new(4, 4).unwrap();
        crate::bc7::decode_bc7_to_rgba8888(bytes, extent).unwrap()
    }

    #[test]
    fn blocks_round_trip_and_decode_as_the_reference_does() {
        for mode in 0..MODES {
            for seed in 0..SEEDS {
                let block = sample_block(mode, seed);
                let bytes = block.pack();
                assert_eq!(Block::unpack(&bytes), Some(block), "mode {mode} seed {seed}");
                let decoded: Vec<u8> = block.decode().iter().flatten().copied().collect();
                assert_eq!(decoded, reference_decode(&bytes), "mode {mode} seed {seed}");
            }
        }
        // The reserved encoding has no fields.
        assert_eq!(Block::unpack(&[0; 16]), None);
    }

    #[test]
    fn every_mode_fills_its_block_and_records_its_index_bits() {
        // The index bits of each mode as the format lays them out (udd_container::bc7_fields::INDEX_BITS).
        const INDEX_RECORD_BITS: [u32; MODES as usize] = [45, 46, 29, 30, 78, 62, 63, 30];
        for mode in 0..MODES {
            assert_eq!(Block::empty(mode).index_record_bits(), INDEX_RECORD_BITS[usize::from(mode)]);
        }
    }

    #[test]
    fn fixing_anchors_keeps_the_decode() {
        for mode in 0..MODES {
            for seed in 0..SEEDS {
                let mut block = sample_block(mode, seed);
                // Every anchor of every set at its top index.
                let top = |bits: u32| (1u8 << bits) - 1;
                let (colour_index_bits, alpha_index_bits) = block.index_bits();
                for &anchor in &block.anchors()[..block.subsets()] {
                    block.colour_index[anchor] = top(colour_index_bits);
                }
                if alpha_index_bits > 0 {
                    block.alpha_index[0] = top(alpha_index_bits);
                }
                let before = block.decode();
                block.fix_anchors();
                assert_eq!(block.decode(), before, "mode {mode} seed {seed}");
                assert_eq!(Block::unpack(&block.pack()), Some(block), "mode {mode} seed {seed}");
                assert_eq!(block.decode().iter().flatten().copied().collect::<Vec<_>>(), reference_decode(&block.pack()));
            }
        }
    }

    #[test]
    fn picked_indices_never_lose_to_the_original_ones() {
        for mode in 0..MODES {
            for seed in 0..SEEDS {
                let block = sample_block(mode, seed);
                let pixels = block.decode();
                let mut picked = block;
                picked.pick_indices(&pixels);
                // Modes 6 and 7 pick all channels at once and the others each set apart, so the error of each set can
                // only fall; ties may choose other indices.
                assert_eq!(error(&picked.decode(), &pixels), 0, "mode {mode} seed {seed}");
                // Keeping the endpoints, the fields before the indices stay as they are; the anchors may lose.
                let mut kept = block;
                kept.pick_indices_keeping_endpoints(&pixels);
                assert_eq!(Block::unpack(&kept.pack()), Some(kept), "mode {mode} seed {seed}");
                assert_eq!((kept.partition, kept.rotation, kept.index_mode, kept.endpoints, kept.pbits),
                    (block.partition, block.rotation, block.index_mode, block.endpoints, block.pbits));
                // Fitting the endpoints to the block's own decode finds them again, up to the rounding of the
                // interpolated values.
                let mut fitted = block;
                fitted.fit_endpoints(&pixels);
                assert!(error(&fitted.decode(), &pixels) <= FIT_TOLERANCE, "mode {mode} seed {seed}: {}",
                    error(&fitted.decode(), &pixels));
                assert_eq!(Block::unpack(&fitted.pack()), Some(fitted), "mode {mode} seed {seed}");
            }
        }
    }

    #[test]
    fn coarsened_endpoints_are_multiples_of_the_step_and_keep_alpha() {
        const DROP: u32 = 2;
        for mode in 0..MODES {
            for seed in 0..SEEDS {
                let block = sample_block(mode, seed);
                let pixels = block.decode();
                let mut coarse = block;
                coarse.coarsen_endpoints(DROP, &pixels);
                let step = 1u8 << DROP.min(coarse.layout().colour_bits - 1);
                for endpoint in 0..2 * coarse.subsets() {
                    assert!(coarse.endpoints[endpoint][..COLOUR_CHANNELS].iter().all(|value| value % step == 0),
                        "mode {mode} seed {seed}");
                }
                assert_eq!(Block::unpack(&coarse.pack()), Some(coarse), "mode {mode} seed {seed}");
                if coarse.layout().alpha_bits == 0 {
                    // Opaque modes: the p-bits are colour and cleared with it.
                    assert!(coarse.pbits.iter().all(|&pbit| pbit == 0), "mode {mode} seed {seed}");
                    continue;
                }
                // The alpha endpoints and p-bits are the block's, in the order the anchors left them.
                let mut alphas: Vec<(u8, u8)> = (0..2 * block.subsets()).map(|e| (block.endpoints[e][ALPHA], block.pbits[e]))
                    .collect();
                let mut kept: Vec<(u8, u8)> = (0..2 * coarse.subsets()).map(|e| (coarse.endpoints[e][ALPHA], coarse.pbits[e]))
                    .collect();
                alphas.sort_unstable();
                kept.sort_unstable();
                assert_eq!(alphas, kept, "mode {mode} seed {seed}");
            }
        }
    }
}
