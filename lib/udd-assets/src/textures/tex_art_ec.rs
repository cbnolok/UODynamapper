use std::io::{Cursor, Read};
use std::path::Path;
use color_eyre::eyre::{self, WrapErr};
use byteorder::{LittleEndian, ReadBytesExt};
use udd_container::{UddpReader, UddpReaderOptions};
use crate::common::{
    AtlasCacheOptions, AtlasPageCache, decode_atlas_page_rgba, ensure_manifest_version, extract_atlas_subrect_rgba,
    lists_equivalent, open_kr_section, read_ec_overlay_table, read_path_entry, read_path_entry_cow, EcEquivalentRecord,
    EcOverlayTable,
};
use crate::tex_art_cc::{upscale_algorithm_name, AtlasPackingMode, PagePixelFormat};

pub const PAGE_MANIFEST_ENTRY_PATH: &str = "metadata/pages.bin";
pub const SLOT_MANIFEST_ENTRY_PATH: &str = "metadata/slots.bin";
pub const SPRITE_GEOMETRY_ENTRY_PATH: &str = "metadata/sprite_geometry.json";

pub const SLOT_FLAG_PRESENT: u16 = 1 << 0;
pub const SLOT_FLAG_LAND: u16 = 1 << 1;
pub const SLOT_FLAG_STATIC: u16 = 1 << 2;
pub const MISSING_PAGE_INDEX: u32 = u32::MAX;
pub const MISSING_PAGE_TILE_INDEX: u16 = u16::MAX;

pub const PAGE_MANIFEST_MAGIC: [u8; 4] = *b"EAPG";
pub const SLOT_MANIFEST_MAGIC: [u8; 4] = *b"EASL";
/// Bump version when the binary layout of either manifest changes.
/// Required source-geometry metadata is also part of this package contract.
pub const TEX_ART_EC_METADATA_VERSION: u32 = 1;
/// Magic of the overlay table of this layout ([`crate::common::EC_EQUIVALENTS_ENTRY_PATH`]), whose ids are art ids:
/// an overlay (the Kingdom Reborn section of `tex_art_ec.uddp`, [`TexArtEcPackage::kr_overlay`]) holds the items whose
/// world art its client draws differently from the client of the package holding it, and lists the others there
/// ([`TexArtEcPackage::overlay_slot`]).
pub const TEX_ART_EC_EQUIVALENTS_MAGIC: [u8; 4] = *b"AREQ";

/// Slots of the art ids, one for every id tileart can give. The slots after them hold the pictures that stand in for an
/// effect ([`TexArtEcSpriteGeometry::stands_in_for`]).
pub const TEX_ART_EC_ITEM_SLOTS: u32 = 0x10000;

/// The Enhanced Client's blank picture (`00005703_blank.tga`), which the records of items and frames name that show
/// only an effect.
pub const BLANK_WORLD_ART_TEXTURE: u32 = 5703;

/// The Enhanced Client's pictures that only back an effect, without an opaque texel: the haze in a moongate, and the
/// grey fields that face either way behind the fields of fire, poison, paralysis and energy.
pub const EFFECT_BACKING_WORLD_ART_TEXTURES: [u32; 3] = [3948, 14662, 14678];

/// The original window builder's legacy pixel unit, against which the descriptor scales are given.
pub const LEGACY_PIXEL_UNIT: f32 = 1.5;

/// Source geometry of a packed sprite. Its source is always the block-0 WorldArt image.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TexArtEcSpriteGeometry {
    pub texture_id: u32,
    pub descriptor: uocf::enhanced::tile_database::ArtSpriteDescriptor,
    /// The mark of a picture no record names, in a slot past the art ids': the item or frame it stands in for, which
    /// the Enhanced Client shows by a particle effect alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stands_in_for: Option<u32>,
}

impl TexArtEcSpriteGeometry {
    /// The WorldArt scale over the legacy pixel unit (1.5) the original window builder uses.
    pub fn legacy_pixel_ratio(&self) -> f32 {
        self.descriptor.world_art_scale / LEGACY_PIXEL_UNIT
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TexArtEcCropAdjustment {
    pub source_left: i16,
    pub source_top: i16,
    pub trim_left: i16,
    pub trim_top: i16,
    pub trim_right: i16,
    pub trim_bottom: i16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TexArtEcPageRecord {
    pub page_index: u32,
    pub tile_count: u32,
    pub used_width: u32,
    pub used_height: u32,
    pub pixel_format: PagePixelFormat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TexArtEcSlotRecord {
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

impl TexArtEcSlotRecord {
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

pub struct TexArtEcPackage {
    package: UddpReader,
    atlas_width: u32,
    atlas_height: u32,
    gutter: u16,
    packing_mode: AtlasPackingMode,
    pages: Vec<TexArtEcPageRecord>,
    slots: Vec<TexArtEcSlotRecord>,
    sprite_geometry: std::collections::BTreeMap<u32, TexArtEcSpriteGeometry>,
    /// The slots of the pictures that stand in for an effect, by the item or frame.
    effect_stand_ins: std::collections::BTreeMap<u32, u32>,
    page_cache: AtlasPageCache,
    /// `metadata/ec_equivalents.bin` of an overlay.
    overlay: Option<EcOverlayTable>,
}

impl TexArtEcPackage {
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
            .context("tex_art_ec.uddp missing metadata/pages.bin")?;
        let slot_manifest = read_path_entry_cow(&package, SLOT_MANIFEST_ENTRY_PATH)
            .context("tex_art_ec.uddp missing metadata/slots.bin")?;

        let (page_width, page_height, page_gutter, page_packing_mode, pages) =
            parse_page_manifest(&page_manifest)?;
        let (slot_width, slot_height, slot_gutter, slot_packing_mode, slots) =
            parse_slot_manifest(&slot_manifest)?;
        let geometry_bytes = read_path_entry_cow(&package, SPRITE_GEOMETRY_ENTRY_PATH)
            .context("tex_art_ec missing source sprite geometry; rebuild tex_art_ec.uddp")?;
        let sprite_geometry = parse_sprite_geometry(&geometry_bytes, &slots)?;
        let effect_stand_ins = sprite_geometry.iter()
            .filter_map(|(&slot, geometry)| Some((geometry.stands_in_for?, slot)))
            .collect();
        let overlay = read_ec_overlay_table(&package, TEX_ART_EC_EQUIVALENTS_MAGIC, TEX_ART_EC_METADATA_VERSION)?;
        if let Some(listed) = overlay.as_ref().and_then(|table| table.equivalents.iter()
            .find(|record| slots.get(record.id as usize).is_some_and(|slot| slot.is_present()))) {
            eyre::bail!("tex_art_ec overlay both holds and leaves to its base art {}; repack it", listed.id);
        }

        if (page_width, page_height, page_gutter) != (slot_width, slot_height, slot_gutter) {
            eyre::bail!("tex_art_ec metadata headers disagree on atlas dimensions or gutter");
        }
        if page_packing_mode != slot_packing_mode {
            eyre::bail!("tex_art_ec metadata headers disagree on atlas packing mode");
        }

        Ok(Self {
            package,
            atlas_width: page_width,
            atlas_height: page_height,
            gutter: page_gutter,
            packing_mode: page_packing_mode,
            pages,
            slots,
            sprite_geometry,
            effect_stand_ins,
            page_cache: AtlasPageCache::new(options),
            overlay,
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

    pub fn pages(&self) -> &[TexArtEcPageRecord] {
        &self.pages
    }

    pub fn slots(&self) -> &[TexArtEcSlotRecord] {
        &self.slots
    }

    pub fn sprite_geometry(&self, art_id: u32) -> Option<&TexArtEcSpriteGeometry> {
        self.sprite_geometry.get(&art_id)
    }

    pub fn atlas_cache_enabled(&self) -> bool {
        self.page_cache.is_enabled()
    }

    pub fn clear_atlas_cache(&self) {
        self.page_cache.clear();
    }

    pub fn slot_record(&self, art_id: u32) -> Option<&TexArtEcSlotRecord> {
        self.slots.get(art_id as usize)
    }

    pub fn present_slot(&self, art_id: u32) -> Option<&TexArtEcSlotRecord> {
        self.slot_record(art_id).filter(|slot| slot.is_present())
    }

    /// The slot of the painted picture for `item`, an item (or a frame of one) the Enhanced Client shows by a particle
    /// effect alone, whose own slot is blank: an index for [`Self::slot_record`] and [`Self::sprite_geometry`]. An item
    /// that has one has one for each of its frames.
    pub fn effect_stand_in(&self, item: u32) -> Option<u32> {
        self.effect_stand_ins.get(&item).copied()
    }

    /// Whether this is an overlay: a package that holds only the items whose world art its client draws differently
    /// from the client of the base package beside it, and lists the others ([`Self::equivalents`]).
    pub fn is_overlay(&self) -> bool {
        self.overlay.is_some()
    }

    /// The art ids an overlay leaves to its base package, sorted; empty for a full package.
    pub fn equivalents(&self) -> &[EcEquivalentRecord] {
        self.overlay.as_ref().map_or(&[], |table| &table.equivalents)
    }

    /// The Kingdom Reborn item art this package holds ([`crate::common::KR_SECTION_ENTRY_PATH`]), an overlay over this
    /// package read in place with `options`; `None` when it holds none.
    pub fn kr_overlay(&self, options: AtlasCacheOptions) -> eyre::Result<Option<TexArtEcPackage>> {
        let Some(section) = open_kr_section(&self.package, UddpReaderOptions::disabled())? else {
            return Ok(None);
        };
        let overlay = Self::from_uddp_package_with_options(section, options).wrap_err("the Kingdom Reborn item art")?;
        eyre::ensure!(overlay.is_overlay(), "the Kingdom Reborn item art is no overlay; repack with the current udd-cli");
        Ok(Some(overlay))
    }

    /// The present slot of `art_id` read through this overlay over `base`, with the package holding it: this
    /// package's slot, or else, for an art id it leaves to `base` ([`Self::equivalents`]), `base`'s. A full package
    /// reads only itself.
    pub fn overlay_slot<'a>(&'a self, base: &'a TexArtEcPackage, art_id: u32)
        -> Option<(&'a TexArtEcPackage, &'a TexArtEcSlotRecord)> {
        if let Some(slot) = self.present_slot(art_id) {
            return Some((self, slot));
        }
        if !lists_equivalent(self.equivalents(), art_id) {
            return None;
        }
        base.present_slot(art_id).map(|slot| (base, slot))
    }

    pub fn read_page_bytes(&self, page_index: u32) -> eyre::Result<Vec<u8>> {
        let fmt = self
            .pages
            .get(page_index as usize)
            .map(|p| p.pixel_format)
            .unwrap_or(PagePixelFormat::Rgba8888);
        self.page_cache.read_page_bytes(page_index, || {
            read_path_entry(&self.package, &crate::tex_art_cc::page_entry_path(page_index, fmt))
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

    /// The pixels of the present slot `art_id` as tightly packed RGBA8, as `TexArtCcPackage::get_pixel_data` gives
    /// them.
    pub fn get_pixel_data(&self, art_id: u32) -> Option<Vec<u8>> {
        let slot = self.present_slot(art_id)?;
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
}

fn parse_sprite_geometry(bytes: &[u8], slots: &[TexArtEcSlotRecord])
    -> eyre::Result<std::collections::BTreeMap<u32, TexArtEcSpriteGeometry>> {
    let records: std::collections::BTreeMap<u32, TexArtEcSpriteGeometry> = serde_json::from_slice(bytes)
        .context("parse EC sprite geometry")?;
    for slot in slots.iter().filter(|slot| slot.is_present()) {
        let geometry = records.get(&slot.art_id)
            .ok_or_else(|| eyre::eyre!("art {} missing source sprite geometry; rebuild tex_art_ec.uddp", slot.art_id))?;
        let ratio = geometry.legacy_pixel_ratio();
        if !ratio.is_finite() || ratio <= 0.0 {
            eyre::bail!("art {} has invalid authored sprite scale", slot.art_id);
        }
        eyre::ensure!((slot.art_id >= TEX_ART_EC_ITEM_SLOTS) == geometry.stands_in_for.is_some(),
            "slot {} of tex_art_ec: a picture stands in for an effect past the art ids' slots, and only there",
            slot.art_id);
    }
    Ok(records)
}

fn parse_page_manifest(bytes: &[u8]) -> eyre::Result<(u32, u32, u16, AtlasPackingMode, Vec<TexArtEcPageRecord>)> {
    let mut cursor = Cursor::new(bytes);
    let mut magic = [0u8; 4];
    cursor.read_exact(&mut magic)?;
    if magic != PAGE_MANIFEST_MAGIC { eyre::bail!("invalid magic"); }
    let version = cursor.read_u32::<LittleEndian>()?;
    ensure_manifest_version("tex_art_ec page manifest", version, TEX_ART_EC_METADATA_VERSION)?;
    let w = cursor.read_u32::<LittleEndian>()?;
    let h = cursor.read_u32::<LittleEndian>()?;
    let g = cursor.read_u32::<LittleEndian>()? as u16;
    let pixel_format = PagePixelFormat::from_repr(cursor.read_u8()?)
        .ok_or_else(|| eyre::eyre!("invalid tex_art_ec page pixel format"))?;
    let packing_mode = AtlasPackingMode::from_repr(cursor.read_u8()?)
        .ok_or_else(|| eyre::eyre!("invalid tex_art_ec atlas packing mode"))?;
    let count = cursor.read_u32::<LittleEndian>()? as usize;
    let mut pages = Vec::with_capacity(count);
    for _ in 0..count {
        let page_index = cursor.read_u32::<LittleEndian>()?;
        let tile_count = cursor.read_u32::<LittleEndian>()?;
        let used_width = cursor.read_u32::<LittleEndian>()?;
        let used_height = cursor.read_u32::<LittleEndian>()?;
        pages.push(TexArtEcPageRecord {
            page_index,
            tile_count,
            used_width,
            used_height,
            pixel_format,
        });
    }
    Ok((w, h, g, packing_mode, pages))
}

fn parse_slot_manifest(bytes: &[u8]) -> eyre::Result<(u32, u32, u16, AtlasPackingMode, Vec<TexArtEcSlotRecord>)> {
    let mut cursor = Cursor::new(bytes);
    let mut magic = [0u8; 4];
    cursor.read_exact(&mut magic)?;
    if magic != SLOT_MANIFEST_MAGIC { eyre::bail!("invalid magic"); }
    let version = cursor.read_u32::<LittleEndian>()?;
    ensure_manifest_version("tex_art_ec slot manifest", version, TEX_ART_EC_METADATA_VERSION)?;
    let w = cursor.read_u32::<LittleEndian>()?;
    let h = cursor.read_u32::<LittleEndian>()?;
    let g = cursor.read_u32::<LittleEndian>()? as u16;
    let packing_mode = AtlasPackingMode::from_repr(cursor.read_u8()?)
        .ok_or_else(|| eyre::eyre!("invalid tex_art_ec atlas packing mode"))?;
    let count = cursor.read_u32::<LittleEndian>()? as usize;
    let mut slots = Vec::with_capacity(count);
    for _ in 0..count {
        slots.push(TexArtEcSlotRecord {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A pixel format byte this reader doesn't know is an error, not a panic.
    #[test]
    fn unknown_page_pixel_format_is_an_error() {
        const UNKNOWN_PIXEL_FORMAT: u8 = u8::MAX;
        const NO_PAGES: u32 = 0;
        let mut bytes = PAGE_MANIFEST_MAGIC.to_vec();
        bytes.extend_from_slice(&TEX_ART_EC_METADATA_VERSION.to_le_bytes());
        for width_height_gutter in [0u32; 3] {
            bytes.extend_from_slice(&width_height_gutter.to_le_bytes());
        }
        bytes.push(UNKNOWN_PIXEL_FORMAT);
        bytes.push(AtlasPackingMode::MaximumPacking as u8);
        bytes.extend_from_slice(&NO_PAGES.to_le_bytes());

        let error = parse_page_manifest(&bytes).unwrap_err();
        assert!(error.to_string().contains("pixel format"), "{error}");
    }

    #[test]
    fn present_sprites_require_complete_positive_source_geometry() {
        let mut slot = TexArtEcSlotRecord::absent(77);
        slot.flags = SLOT_FLAG_PRESENT;
        assert!(parse_sprite_geometry(b"{}", &[slot]).is_err());
        let mut manifest = serde_json::json!({"77":{
            "texture_id":123, "descriptor":{
                "source_tile_id":77, "world_art_scale":0.8, "legacy_art_scale":1.5,
                "world_window":[0,0,100,200,-50,0], "legacy_window":[0,0,44,44,-22,0],
            }
        }});
        let records = parse_sprite_geometry(&serde_json::to_vec(&manifest).unwrap(), &[slot]).unwrap();
        assert!((records[&77].legacy_pixel_ratio() - 0.8 / 1.5).abs() < 0.000001);
        for scale in [0.0, -0.8] {
            manifest["77"]["descriptor"]["world_art_scale"] = serde_json::json!(scale);
            assert!(parse_sprite_geometry(&serde_json::to_vec(&manifest).unwrap(), &[slot]).is_err());
        }
        manifest["77"]["descriptor"].as_object_mut().unwrap().remove("world_art_scale");
        assert!(parse_sprite_geometry(&serde_json::to_vec(&manifest).unwrap(), &[slot]).is_err());
    }

    /// A picture in a slot past the art ids' says which item it stands in for, and one of an art id does not.
    #[test]
    fn only_slots_past_the_art_ids_stand_in_for_an_effect() {
        const ITEM: u32 = 0x1A47;
        let parse = |id: u32, stands_in_for: Option<u32>| {
            let slot = TexArtEcSlotRecord { flags: SLOT_FLAG_PRESENT, ..TexArtEcSlotRecord::absent(id) };
            let geometry = TexArtEcSpriteGeometry {
                texture_id: ITEM,
                descriptor: uocf::enhanced::tile_database::ArtSpriteDescriptor {
                    source_tile_id: ITEM, world_art_scale: 1.0, legacy_art_scale: 1.5,
                    world_window: [0, 0, 64, 65, 0, 0], legacy_window: [0, 0, 44, 44, 0, 0],
                },
                stands_in_for,
            };
            let manifest = serde_json::to_vec(&std::collections::BTreeMap::from([(id, geometry)])).unwrap();
            assert_eq!(stands_in_for.is_some(), String::from_utf8_lossy(&manifest).contains("stands_in_for"));
            parse_sprite_geometry(&manifest, &[slot])
        };
        assert_eq!(parse(TEX_ART_EC_ITEM_SLOTS, Some(ITEM)).unwrap()[&TEX_ART_EC_ITEM_SLOTS].stands_in_for, Some(ITEM));
        assert!(parse(ITEM, None).is_ok());
        assert!(parse(TEX_ART_EC_ITEM_SLOTS, None).is_err());
        assert!(parse(ITEM, Some(ITEM)).is_err());
    }
}
