use std::io::{Cursor, Read};
use std::path::Path;
use color_eyre::eyre::{self, WrapErr};
use byteorder::{LittleEndian, ReadBytesExt};
use udd_container::UddpReader;
use crate::common::{
    AtlasCacheOptions, AtlasPageCache, decode_atlas_page_rgba, ensure_manifest_version, extract_atlas_subrect_rgba,
    read_path_entry, read_path_entry_cow,
};

pub const PAGE_MANIFEST_ENTRY_PATH: &str = "metadata/pages.bin";
pub const SLOT_MANIFEST_ENTRY_PATH: &str = "metadata/slots.bin";

pub const SLOT_FLAG_PRESENT: u16 = 1 << 0;
pub const SLOT_FLAG_LAND: u16 = 1 << 1;
pub const SLOT_FLAG_STATIC: u16 = 1 << 2;
/// The slot has a mask of the texels a hue recolours (`grey_mask_entry_path`); a hue takes a slot without one whole.
pub const SLOT_FLAG_GREY_MASK: u16 = 1 << 3;
/// The texels of a grey mask's word, the first in the lowest bit.
pub const GREY_MASK_WORD_TEXELS: u32 = u32::BITS;
pub const MISSING_PAGE_INDEX: u32 = u32::MAX;
pub const MISSING_PAGE_TILE_INDEX: u16 = u16::MAX;

pub const PAGE_MANIFEST_MAGIC: [u8; 4] = *b"CAPG";
pub const SLOT_MANIFEST_MAGIC: [u8; 4] = *b"CASL";
/// Bump version when the binary layout of either manifest changes.
pub const TEX_ART_CC_METADATA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[repr(u8)]
pub enum PagePixelFormat {
    Rgba8888 = 0,
    Bc7 = 1,
}

impl PagePixelFormat {
    pub(crate) fn from_repr(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Rgba8888),
            1 => Some(Self::Bc7),
            _ => None,
        }
    }
    pub fn extension(self) -> &'static str {
        match self {
            Self::Rgba8888 => "rgba8888",
            Self::Bc7 => "bc7",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum AtlasPackingMode {
    MaximumPacking = 0,
    Bc7Oriented = 1,
}

impl AtlasPackingMode {
    pub(crate) fn from_repr(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::MaximumPacking),
            1 => Some(Self::Bc7Oriented),
            _ => None,
        }
    }

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TexArtCcPageRecord {
    pub page_index: u32,
    pub tile_count: u32,
    pub used_width: u32,
    pub used_height: u32,
    pub pixel_format: PagePixelFormat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TexArtCcSlotRecord {
    pub art_id: u32,
    pub page_index: u32,
    pub page_tile_index: u16,
    pub flags: u16,
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
    pub upscale_factor: u16,
    pub upscale_algorithm: u16,
    pub draw_offset_x: i16,
    pub draw_offset_y: i16,
}

impl TexArtCcSlotRecord {
    pub fn absent(art_id: u32) -> Self {
        Self {
            art_id,
            page_index: MISSING_PAGE_INDEX,
            page_tile_index: MISSING_PAGE_TILE_INDEX,
            flags: 0,
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            upscale_factor: 1,
            upscale_algorithm: 0,
            draw_offset_x: 0,
            draw_offset_y: 0,
        }
    }

    pub fn is_present(self) -> bool {
        (self.flags & SLOT_FLAG_PRESENT) != 0
    }

    pub fn is_land(self) -> bool {
        (self.flags & SLOT_FLAG_LAND) != 0
    }

    pub fn is_static(self) -> bool {
        (self.flags & SLOT_FLAG_STATIC) != 0
    }

    /// The words of the slot's grey mask in its page's (`TexArtCcPackage::read_page_grey_masks`), 0 without one.
    pub fn grey_mask_words(self) -> u32 {
        if (self.flags & SLOT_FLAG_GREY_MASK) != 0 { grey_mask_words(self.width, self.height) } else { 0 }
    }

    pub fn logical_width(self) -> f32 {
        self.width as f32 / f32::from(self.upscale_factor.max(1))
    }

    pub fn logical_height(self) -> f32 {
        self.height as f32 / f32::from(self.upscale_factor.max(1))
    }

    pub fn upscale_algorithm_name(self) -> &'static str {
        upscale_algorithm_name(self.upscale_algorithm)
    }
}

/// The words of the grey mask of an image of `width` x `height` texels: rows of whole words, the top row first.
pub fn grey_mask_words(width: u16, height: u16) -> u32 {
    u32::from(width).div_ceil(GREY_MASK_WORD_TEXELS) * u32::from(height)
}

pub fn upscale_algorithm_name(code: u16) -> &'static str {
    match code {
        0 => "None",
        1 => "Nearest",
        2 => "Bilinear",
        3 => "CatmullRom",
        4 => "Lanczos3",
        5 => "SuperSai",
        6 => "FsrEasu",
        7 => "FsrEasuRcas",
        8 => "Depixelize",
        9 => "Nedi",
        10 => "TwoSai",
        11 => "SuperEagle",
        12 => "Lq",
        13 => "Hq",
        14 => "HqTrue",
        15 => "Epx",
        16 => "Xbrz",
        17 => "Mmpx",
        18 => "SuperXbr",
        19 => "Cut1",
        20 => "Cut2",
        21 => "Cut3",
        22 => "ScaleFx",
        23 => "OmniScale",
        24 => "Jinc2",
        25 => "Jinc2Sharp",
        26 => "Jinc2Sharper",
        27 => "Jinc2Sharpest",
        28 => "Vibrance",
        29 => "Saturation",
        30 => "SelectiveWarm",
        31 => "SelectiveGreen",
        32 => "ScaleFxSmartDeblur",
        33 => "UnsharpMaskSmall",
        34 => "HighPassSharpen",
        35 => "LocalLaplacianClarity",
        36 => "UnityContrastEnhance",
        37 => "AdaptiveLogContrast",
        38 => "GuestrDeblur",
        _ => "Unknown",
    }
}

pub struct TexArtCcPackage {
    package: UddpReader,
    atlas_width: u32,
    atlas_height: u32,
    gutter: u16,
    packing_mode: AtlasPackingMode,
    pages: Vec<TexArtCcPageRecord>,
    slots: Vec<TexArtCcSlotRecord>,
    page_cache: AtlasPageCache,
}

impl TexArtCcPackage {
    pub fn load(path: impl AsRef<Path>) -> eyre::Result<Self> {
        Self::load_with_options(path, AtlasCacheOptions::disabled())
    }

    pub fn load_with_options(path: impl AsRef<Path>, options: AtlasCacheOptions) -> eyre::Result<Self> {
        let package = UddpReader::load(path.as_ref())
            .wrap_err_with(|| format!("load {}", path.as_ref().display()))?;
        Self::from_uddp_package_with_options(package, options)
    }

    pub fn load_in_memory(path: impl AsRef<Path>) -> eyre::Result<Self> {
        Self::load_in_memory_with_options(path, AtlasCacheOptions::disabled())
    }

    pub fn load_in_memory_with_options(
        path: impl AsRef<Path>,
        options: AtlasCacheOptions,
    ) -> eyre::Result<Self> {
        let package = UddpReader::load_in_memory(path.as_ref())
            .wrap_err_with(|| format!("load_in_memory {}", path.as_ref().display()))?;
        Self::from_uddp_package_with_options(package, options)
    }

    pub fn from_uddp_package(package: UddpReader) -> eyre::Result<Self> {
        Self::from_uddp_package_with_options(package, AtlasCacheOptions::disabled())
    }

    pub fn from_uddp_package_with_options(
        package: UddpReader,
        options: AtlasCacheOptions,
    ) -> eyre::Result<Self> {
        let page_manifest = read_path_entry_cow(&package, PAGE_MANIFEST_ENTRY_PATH)
            .context("tex_art_cc.uddp missing metadata/pages.bin")?;
        let slot_manifest = read_path_entry_cow(&package, SLOT_MANIFEST_ENTRY_PATH)
            .context("tex_art_cc.uddp missing metadata/slots.bin")?;

        let (page_width, page_height, page_gutter, page_packing_mode, pages) =
            parse_page_manifest(&page_manifest)?;
        let (slot_width, slot_height, slot_gutter, slot_packing_mode, slots) =
            parse_slot_manifest(&slot_manifest)?;

        if (page_width, page_height, page_gutter) != (slot_width, slot_height, slot_gutter) {
            eyre::bail!("tex_art_cc metadata headers disagree on atlas dimensions or gutter");
        }
        if page_packing_mode != slot_packing_mode {
            eyre::bail!("tex_art_cc metadata headers disagree on atlas packing mode");
        }

        Ok(Self {
            package,
            atlas_width: page_width,
            atlas_height: page_height,
            gutter: page_gutter,
            packing_mode: page_packing_mode,
            pages,
            slots,
            page_cache: AtlasPageCache::new(options),
        })
    }

    pub fn package(&self) -> &UddpReader {
        &self.package
    }

    pub fn atlas_width(&self) -> u32 {
        self.atlas_width
    }

    pub fn atlas_height(&self) -> u32 {
        self.atlas_height
    }

    pub fn gutter(&self) -> u16 {
        self.gutter
    }

    pub fn packing_mode(&self) -> AtlasPackingMode {
        self.packing_mode
    }

    pub fn pages(&self) -> &[TexArtCcPageRecord] {
        &self.pages
    }

    pub fn slots(&self) -> &[TexArtCcSlotRecord] {
        &self.slots
    }

    pub fn atlas_cache_enabled(&self) -> bool {
        self.page_cache.is_enabled()
    }

    pub fn clear_atlas_cache(&self) {
        self.page_cache.clear();
    }

    pub fn read_page_bytes(&self, page_index: u32) -> eyre::Result<Vec<u8>> {
        let fmt = self
            .pages
            .get(page_index as usize)
            .map(|p| p.pixel_format)
            .unwrap_or(PagePixelFormat::Rgba8888);
        self.page_cache.read_page_bytes(page_index, || {
            read_path_entry(&self.package, &page_entry_path(page_index, fmt))
                .wrap_err_with(|| format!("unpack atlas page {page_index}"))
        })
    }

    pub fn read_page_rgba(&self, page_index: u32) -> eyre::Result<Vec<u8>> {
        let page = self
            .pages
            .get(page_index as usize)
            .ok_or_else(|| eyre::eyre!("missing atlas page metadata for {page_index}"))?;
        let page_bytes = self.read_page_bytes(page_index)?;
        decode_atlas_page_rgba(
            &page_bytes,
            page.pixel_format,
            self.atlas_width,
            self.atlas_height,
            page.used_width,
            page.used_height,
        )
    }

    /// The grey masks of the slots on a page, one after another in the slot table's order, each its slot's
    /// `grey_mask_words`; empty when no slot there has one.
    pub fn read_page_grey_masks(&self, page_index: u32) -> eyre::Result<Vec<u32>> {
        let words: u32 = self.slots.iter()
            .filter(|slot| slot.is_present() && slot.page_index == page_index)
            .map(|slot| slot.grey_mask_words())
            .sum();
        if words == 0 {
            return Ok(Vec::new());
        }
        let path = grey_mask_entry_path(page_index);
        let bytes = read_path_entry(&self.package, &path).wrap_err_with(|| format!("unpack {path}"))?;
        if bytes.len() != words as usize * size_of::<u32>() {
            eyre::bail!("{path} holds {} bytes, its slots {words} words", bytes.len());
        }
        Ok(bytes.as_chunks().0.iter().map(|word| u32::from_le_bytes(*word)).collect())
    }

    /// The grey mask of `slot`, one of this package's (`read_page_grey_masks`); `None` for one without a mask.
    pub fn read_grey_mask(&self, slot: &TexArtCcSlotRecord) -> eyre::Result<Option<Vec<u32>>> {
        let words = slot.grey_mask_words() as usize;
        if words == 0 {
            return Ok(None);
        }
        let start: u32 = self.slots.iter()
            .filter(|before| before.is_present() && before.page_index == slot.page_index)
            .take_while(|before| before.art_id != slot.art_id)
            .map(|before| before.grey_mask_words())
            .sum();
        let page_masks = self.read_page_grey_masks(slot.page_index)?;
        Ok(Some(page_masks[start as usize..][..words].to_vec()))
    }

    pub fn present_slot(&self, art_id: u32) -> Option<&TexArtCcSlotRecord> {
        self.slots
            .get(art_id as usize)
            .filter(|slot| slot.is_present())
    }

    /// Decode a single present slot's own pixels (its `width`x`height` sub-rect) as tightly
    /// packed RGBA8, handling both RGBA8888 and BC7 pages (BC7 block alignment included).
    /// Mirrors `TexLandCcPackage::get_pixel_data`.
    pub fn get_pixel_data(&self, art_id: u32) -> Option<Vec<u8>> {
        let slot = *self.present_slot(art_id)?;
        let page = self.pages.get(slot.page_index as usize)?;
        let page_bytes = self.read_page_bytes(slot.page_index).ok()?;
        extract_atlas_subrect_rgba(
            &page_bytes,
            page.pixel_format,
            self.atlas_width,
            self.atlas_height,
            page.used_width,
            page.used_height,
            slot.x,
            slot.y,
            slot.width,
            slot.height,
        )
        .ok()
    }

    /// `get_pixel_data` for several slots, unpacking each atlas page they lie on once: `None` for an absent slot or
    /// one that fails to decode, in the order of `art_ids`.
    pub fn get_pixel_data_many(&self, art_ids: &[u32]) -> Vec<Option<Vec<u8>>> {
        let mut by_page = std::collections::BTreeMap::<u32, Vec<usize>>::new();
        for (index, art_id) in art_ids.iter().enumerate() {
            if let Some(slot) = self.present_slot(*art_id) {
                by_page.entry(slot.page_index).or_default().push(index);
            }
        }
        let mut pixels = vec![None; art_ids.len()];
        for (page_index, indices) in by_page {
            let (Some(page), Ok(page_bytes)) = (self.pages.get(page_index as usize), self.read_page_bytes(page_index))
            else {
                continue;
            };
            for index in indices {
                let Some(slot) = self.present_slot(art_ids[index]) else { continue };
                pixels[index] = extract_atlas_subrect_rgba(
                    &page_bytes,
                    page.pixel_format,
                    self.atlas_width,
                    self.atlas_height,
                    page.used_width,
                    page.used_height,
                    slot.x,
                    slot.y,
                    slot.width,
                    slot.height,
                )
                .ok();
            }
        }
        pixels
    }
}

fn parse_page_manifest(bytes: &[u8]) -> eyre::Result<(u32, u32, u16, AtlasPackingMode, Vec<TexArtCcPageRecord>)> {
    let mut cursor = Cursor::new(bytes);
    let mut magic = [0u8; 4];
    cursor.read_exact(&mut magic)?;
    if magic != PAGE_MANIFEST_MAGIC { eyre::bail!("invalid magic"); }
    let version = cursor.read_u32::<LittleEndian>()?;
    ensure_manifest_version("tex_art_cc page manifest", version, TEX_ART_CC_METADATA_VERSION)?;
    let w = cursor.read_u32::<LittleEndian>()?;
    let h = cursor.read_u32::<LittleEndian>()?;
    let g = cursor.read_u32::<LittleEndian>()? as u16;
    let pixel_format = PagePixelFormat::from_repr(cursor.read_u8()?)
        .ok_or_else(|| eyre::eyre!("invalid tex_art_cc page pixel format"))?;
    let packing_mode = AtlasPackingMode::from_repr(cursor.read_u8()?)
        .ok_or_else(|| eyre::eyre!("invalid tex_art_cc atlas packing mode"))?;
    let count = cursor.read_u32::<LittleEndian>()? as usize;
    let mut pages = Vec::with_capacity(count);
    for _ in 0..count {
        let page_index = cursor.read_u32::<LittleEndian>()?;
        let tile_count = cursor.read_u32::<LittleEndian>()?;
        let used_width = cursor.read_u32::<LittleEndian>()?;
        let used_height = cursor.read_u32::<LittleEndian>()?;
        pages.push(TexArtCcPageRecord {
            page_index,
            tile_count,
            used_width,
            used_height,
            pixel_format,
        });
    }
    Ok((w, h, g, packing_mode, pages))
}

fn parse_slot_manifest(bytes: &[u8]) -> eyre::Result<(u32, u32, u16, AtlasPackingMode, Vec<TexArtCcSlotRecord>)> {
    let mut cursor = Cursor::new(bytes);
    let mut magic = [0u8; 4];
    cursor.read_exact(&mut magic)?;
    if magic != SLOT_MANIFEST_MAGIC { eyre::bail!("invalid magic"); }
    let version = cursor.read_u32::<LittleEndian>()?;
    ensure_manifest_version("tex_art_cc slot manifest", version, TEX_ART_CC_METADATA_VERSION)?;
    let w = cursor.read_u32::<LittleEndian>()?;
    let h = cursor.read_u32::<LittleEndian>()?;
    let g = cursor.read_u32::<LittleEndian>()? as u16;
    let packing_mode = AtlasPackingMode::from_repr(cursor.read_u8()?)
        .ok_or_else(|| eyre::eyre!("invalid tex_art_cc atlas packing mode"))?;
    let count = cursor.read_u32::<LittleEndian>()? as usize;
    let mut slots = Vec::with_capacity(count);
    for _ in 0..count {
        slots.push(TexArtCcSlotRecord {
            art_id: cursor.read_u32::<LittleEndian>()?,
            page_index: cursor.read_u32::<LittleEndian>()?,
            page_tile_index: cursor.read_u16::<LittleEndian>()?,
            flags: cursor.read_u16::<LittleEndian>()?,
            x: cursor.read_u16::<LittleEndian>()?,
            y: cursor.read_u16::<LittleEndian>()?,
            width: cursor.read_u16::<LittleEndian>()?,
            height: cursor.read_u16::<LittleEndian>()?,
            upscale_factor: cursor.read_u16::<LittleEndian>()?.max(1),
            upscale_algorithm: cursor.read_u16::<LittleEndian>()?,
            draw_offset_x: cursor.read_i16::<LittleEndian>()?,
            draw_offset_y: cursor.read_i16::<LittleEndian>()?,
        });
    }
    Ok((w, h, g, packing_mode, slots))
}

pub fn page_entry_path(page_index: u32, fmt: PagePixelFormat) -> String {
    format!("pages/{page_index:05}.{}", fmt.extension())
}

/// The grey masks of the page's slots that have one (`TexArtCcPackage::read_page_grey_masks`), little-endian words. The
/// client hues an item of tiledata's PartialHue only where its art is grey (equal 5-bit red, green and blue), a test
/// the page's BC7 texels no longer pass, so the packer stores it: a bit per texel of the slot, set where the texel is
/// opaque and grey.
pub fn grey_mask_entry_path(page_index: u32) -> String {
    format!("masks/{page_index:05}.bin")
}

#[cfg(test)]
mod tests {
    use super::*;
    use udd_container::{AddFileRequest, CompressionFlag, DataType, LookupMode, UddpBuilder};

    /// A pixel format byte this reader doesn't know is an error, not a panic.
    #[test]
    fn unknown_page_pixel_format_is_an_error() {
        const UNKNOWN_PIXEL_FORMAT: u8 = u8::MAX;
        const NO_PAGES: u32 = 0;
        let mut bytes = PAGE_MANIFEST_MAGIC.to_vec();
        bytes.extend_from_slice(&TEX_ART_CC_METADATA_VERSION.to_le_bytes());
        for width_height_gutter in [0u32; 3] {
            bytes.extend_from_slice(&width_height_gutter.to_le_bytes());
        }
        bytes.push(UNKNOWN_PIXEL_FORMAT);
        bytes.push(AtlasPackingMode::MaximumPacking as u8);
        bytes.extend_from_slice(&NO_PAGES.to_le_bytes());

        let error = parse_page_manifest(&bytes).unwrap_err();
        assert!(error.to_string().contains("pixel format"), "{error}");
    }

    /// A package of the slots, on an atlas without page payloads, with the mask words of its page 0, if any.
    fn package(slots: &[TexArtCcSlotRecord], page_masks: Option<&[u32]>) -> TexArtCcPackage {
        const ATLAS_SIDE: u32 = 256;
        const GUTTER: u32 = 0;
        const NO_PAGES: u32 = 0;
        let header = |magic: [u8; 4]| {
            let words = [TEX_ART_CC_METADATA_VERSION, ATLAS_SIDE, ATLAS_SIDE, GUTTER];
            magic.into_iter().chain(words.into_iter().flat_map(u32::to_le_bytes)).collect::<Vec<u8>>()
        };
        let mut pages = header(PAGE_MANIFEST_MAGIC);
        pages.extend([PagePixelFormat::Bc7 as u8, AtlasPackingMode::Bc7Oriented as u8]);
        pages.extend(NO_PAGES.to_le_bytes());
        let mut table = header(SLOT_MANIFEST_MAGIC);
        table.push(AtlasPackingMode::Bc7Oriented as u8);
        table.extend((slots.len() as u32).to_le_bytes());
        for slot in slots {
            table.extend([slot.art_id, slot.page_index].into_iter().flat_map(u32::to_le_bytes));
            table.extend([slot.page_tile_index, slot.flags, slot.x, slot.y, slot.width, slot.height,
                slot.upscale_factor, slot.upscale_algorithm].into_iter().flat_map(u16::to_le_bytes));
            table.extend([slot.draw_offset_x, slot.draw_offset_y].into_iter().flat_map(i16::to_le_bytes));
        }
        let masks: Option<Vec<u8>> = page_masks.map(|words| words.iter().copied().flat_map(u32::to_le_bytes).collect());

        let mut builder = UddpBuilder::new(LookupMode::VirtualPathHash);
        let entries = [(PAGE_MANIFEST_ENTRY_PATH.to_string(), pages), (SLOT_MANIFEST_ENTRY_PATH.to_string(), table)];
        for (path, data) in entries.into_iter().chain(masks.map(|masks| (grey_mask_entry_path(0), masks))) {
            builder.add_file(AddFileRequest {
                data_type: DataType::Metadata as u8, compression: CompressionFlag::None, width: 0, height: 0,
                virtual_path: Some(&path), path_hash64: None, id: None, data: &data,
            }).unwrap();
        }
        TexArtCcPackage::from_uddp_package(UddpReader::open(builder.build().unwrap()).unwrap()).unwrap()
    }

    /// Only the slots with the flag have mask words, as many as their rows of whole words take; a page without such a
    /// slot, as every one of a package without masks, needs no entry, and an entry of another size is an error.
    #[test]
    fn a_page_holds_the_grey_masks_of_its_flagged_slots() {
        let slot = |art_id, page_index, width, masked: bool| TexArtCcSlotRecord {
            page_index, page_tile_index: 0, width, height: 2,
            flags: SLOT_FLAG_PRESENT | SLOT_FLAG_STATIC | if masked { SLOT_FLAG_GREY_MASK } else { 0 },
            ..TexArtCcSlotRecord::absent(art_id)
        };
        let slots = [slot(0, 0, 32, true), slot(1, 0, 40, false), slot(2, 0, 33, true), slot(3, 1, 8, false),
            TexArtCcSlotRecord::absent(4)];
        assert_eq!(slots.map(TexArtCcSlotRecord::grey_mask_words), [2, 0, 4, 0, 0]);

        let words = [1, 2, 3, 4, 5, 6];
        let masked = package(&slots, Some(&words));
        assert_eq!(masked.read_page_grey_masks(0).unwrap(), words);
        assert!(masked.read_page_grey_masks(1).unwrap().is_empty());
        let own_masks = slots.map(|slot| masked.read_grey_mask(&slot).unwrap());
        assert_eq!(own_masks, [Some(words[..2].to_vec()), None, Some(words[2..].to_vec()), None, None]);
        assert!(package(&slots, Some(&words[1..])).read_page_grey_masks(0).is_err());
        assert!(package(&slots, None).read_page_grey_masks(0).is_err());
        assert!(package(&slots[1..2], None).read_page_grey_masks(0).unwrap().is_empty());
    }
}
