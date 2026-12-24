//! Runtime support for `tex_aux_ec.uddp`.
//!
//! This package holds the image-bearing support texture refs a runtime consumer reads: tileart
//! refs that are not the primary image (hue masks, terrain RGB B and alphas, water stages, noise) of
//! the families listed by the packer (currently WorldArt only). The primary image of each item is in
//! `tex_art_ec.uddp` instead.
//!
//! Package layout:
//! - `metadata/slots.bin`: the version header (`TEX_AUX_EC_SLOT_MANIFEST_MAGIC`, then u32
//!   [`TEX_AUX_EC_METADATA_VERSION`], which versions the whole package), then a flat array of
//!   `TexAuxEcSlotRecord`, sorted by `texture_id`. Read and write it with
//!   [`decode_tex_aux_ec_slots`] and [`encode_tex_aux_ec_slots`].
//! - `textures/{texture_id:08x}`: raw pixel bytes per `texture_id` (format in slot record).
//!   The virtual path is hashed for lookup in the UDDP path-hash index.
//! - The client's missing-texture image (`Data\SystemTextures\missing.tga`) under the reserved
//!   id [`TEX_AUX_EC_MISSING_TEXTURE_ID`], with a slot record like any other image. Required.
//! - One alias slot per referenced source id whose image the EC archive lacks
//!   ([`TEX_AUX_EC_SLOT_FLAG_MISSING_SOURCE`]). It has no payload of its own: its pixels are the
//!   missing-texture image, which the client substitutes in that case. A normal lookup
//!   ([`TexAuxEcPackage::slot_for_texture_id`], [`TexAuxEcPackage::load_rgba`]) therefore returns
//!   the magenta image for an absent id.
//! - `metadata/water_primary_extents.bin`: sorted native `u32 [id, width, height]`
//!   rows for water map-1 images, including primaries not stored in this package.
//! - The client's atmosphere maps (`TerrainTexture.uop` entries 20 to 22: day, night and night-sight
//!   maps), lossless RGBA8888 at their native size, under the reserved keys
//!   [`tex_aux_ec_terrain_texture_key`]; read them with [`TexAuxEcPackage::load_terrain_texture_rgba`].
//!   Required.
//! - The light textures: every `TerrainTexture.uop` entry the tilemeta's item lights name, the same
//!   way under the same keys, with the Light role. Required: the KR-like and Enhanced light sprites
//!   draw them.
//!
//! A package of another version, or without a required entry or slot, fails to load with a message
//! to repack it.
//!
//! The package holds the Kingdom Reborn material textures in [`crate::common::KR_SECTION_ENTRY_PATH`]
//! ([`TexAuxEcPackage::kr_overlay`]): an overlay over the package holding it, of the same layout plus
//! `metadata/ec_equivalents.bin` ([`crate::common::EC_EQUIVALENTS_ENTRY_PATH`], magic
//! [`TEX_AUX_EC_EQUIVALENTS_MAGIC`]): the textures it leaves to that package, whose image is the Kingdom Reborn one
//! re-encoded. Its slots hold only the other textures, so the reserved slots it lists there are not required of it;
//! read it through [`TexAuxEcPackage::overlay_slot`].

use bytemuck::{Pod, Zeroable};
use color_eyre::eyre::{self, WrapErr};
use std::path::Path;
use udd_container::{xxh64_virtual_path, UddpReader, UddpReaderOptions};
use uot_texture_codecs::bc7::{decode_from_vram, RawImageFormat, VramTextureData, VramTextureFormat};

use crate::common::{
    ensure_manifest_version, lists_equivalent, open_kr_section, read_ec_overlay_table, read_pod_vec, EcEquivalentRecord,
    EcOverlayTable,
};
use crate::tex_art_cc::PagePixelFormat;

pub const TEX_AUX_EC_SLOT_MANIFEST_ENTRY_PATH: &str = "metadata/slots.bin";
pub const TEX_AUX_EC_SLOT_MANIFEST_MAGIC: [u8; 4] = *b"AXSL";
/// Version of the whole package, stored after the slot manifest magic.
pub const TEX_AUX_EC_METADATA_VERSION: u32 = 1;
/// Magic and version before the slot records.
const TEX_AUX_EC_SLOT_MANIFEST_HEADER_SIZE: usize = 8;
/// Native (pre-upscale) dimensions of block-0 water primary images. The shader
/// samples other maps, but its local UV window is defined against these images.
pub const TEX_AUX_EC_WATER_EXTENTS_ENTRY_PATH: &str = "metadata/water_primary_extents.bin";
/// `TexAuxEcSlotRecord::flags`: the EC archive lacks this id's image. The slot is an alias of the
/// reserved missing-texture slot: width, height and pixel format are that image's, and its pixels
/// are read from the reserved payload, which is stored once.
pub const TEX_AUX_EC_SLOT_FLAG_MISSING_SOURCE: u8 = 1 << 0;

/// Reserved key of the client's missing-texture image (`Data\SystemTextures\missing.tga`).
///
/// No real texture can have this id. The client builds a tile texture path from its id with a
/// signed `%08d` (`Build/WorldArt/%08d.dds`), so the reachable ids stop at `i32::MAX`; `u32::MAX`
/// would print as `-0000001`, which names no client file.
pub const TEX_AUX_EC_MISSING_TEXTURE_ID: u32 = u32::MAX;

/// Base of the reserved keys holding the client's atmosphere maps from `TerrainTexture.uop`
/// (`build/terraintexture/%08d.dds`): a key is this bit with the entry number in the low bits
/// ([`tex_aux_ec_terrain_texture_key`]). Like [`TEX_AUX_EC_MISSING_TEXTURE_ID`], no tile texture can
/// reach these keys, whose ids stop at `i32::MAX`; they sort below the missing-texture key.
pub const TEX_AUX_EC_TERRAIN_TEXTURE_KEY_BASE: u32 = 1 << 31;
/// `TerrainTexture.uop` entry of the day map (`00000020_daymap`). Both clients load it and never sample it.
pub const EC_DAY_MAP_TERRAIN_TEXTURE_ENTRY: u32 = 20;
/// `TerrainTexture.uop` entry of the night map (`00000021_nightmap`): the light buffer the night
/// composite starts from before the light sprites are drawn over it.
pub const EC_NIGHT_MAP_TERRAIN_TEXTURE_ENTRY: u32 = 21;
/// `TerrainTexture.uop` entry of the night-sight map (`00000022_nightsightmap`), drawn in place of the
/// night map under night sight.
pub const EC_NIGHT_SIGHT_MAP_TERRAIN_TEXTURE_ENTRY: u32 = 22;
/// The atmosphere maps the packer stores. The three are byte-identical in the KR and Enhanced clients.
pub const EC_ATMOSPHERE_MAP_TERRAIN_TEXTURE_ENTRIES: [u32; 3] = [
    EC_DAY_MAP_TERRAIN_TEXTURE_ENTRY,
    EC_NIGHT_MAP_TERRAIN_TEXTURE_ENTRY,
    EC_NIGHT_SIGHT_MAP_TERRAIN_TEXTURE_ENTRY,
];

/// Reserved key of `TerrainTexture.uop` entry `entry` in this package.
pub const fn tex_aux_ec_terrain_texture_key(entry: u32) -> u32 {
    TEX_AUX_EC_TERRAIN_TEXTURE_KEY_BASE | entry
}

/// Whether `texture_id` is one of the package's reserved keys rather than a tile texture id.
pub const fn is_tex_aux_ec_reserved_key(texture_id: u32) -> bool {
    texture_id >= TEX_AUX_EC_TERRAIN_TEXTURE_KEY_BASE
}

/// Virtual path template for a packed auxiliary texture image.
pub fn texture_entry_path(texture_id: u32) -> String {
    format!("textures/{:08x}", texture_id)
}

/// Magic of the overlay table of this layout ([`TexAuxEcPackage::is_overlay`]), whose ids are texture ids and
/// reserved keys.
pub const TEX_AUX_EC_EQUIVALENTS_MAGIC: [u8; 4] = *b"AXEQ";

/// The overlay entry of this layout, with its path.
pub fn tex_aux_ec_overlay_entries(table: &EcOverlayTable) -> (&'static str, Vec<u8>) {
    table.encode(TEX_AUX_EC_EQUIVALENTS_MAGIC, TEX_AUX_EC_METADATA_VERSION)
}

/// Binary record stored in `metadata/slots.bin`.
///
/// One record per packed auxiliary texture ref.
/// Records are sorted by `texture_id` for runtime binary search.
///
/// The first padding byte carries `pixel_format` (0 = Rgba8888, 1 = Bc7); old UDDP files with
/// all-zero padding read as Rgba8888. The second carries `flags` (`TEX_AUX_EC_SLOT_FLAG_*`).
#[repr(C, align(4))]
#[derive(Debug, Clone, Copy, Default, Pod, Zeroable)]
pub struct TexAuxEcSlotRecord {
    /// Source texture id from `TileMetaItemTextureRef.texture_id`.
    pub texture_id: u32,
    /// Image width in pixels.
    pub width: u16,
    /// Image height in pixels.
    pub height: u16,
    /// Logical family byte (`EcMaterialLogicalFamily as u8`).
    pub logical_family: u8,
    /// Stable role byte (`EcMaterialStableRole as u8`).
    pub stable_role: u8,
    /// Pixel format: 0 = Rgba8888, 1 = Bc7.
    pub pixel_format: u8,
    /// `TEX_AUX_EC_SLOT_FLAG_*` bits.
    pub flags: u8,
}

impl TexAuxEcSlotRecord {
    /// The EC archive lacks the source image; the slot reads the missing-texture image.
    pub fn is_missing_source(&self) -> bool {
        self.flags & TEX_AUX_EC_SLOT_FLAG_MISSING_SOURCE != 0
    }

    /// The id whose `textures/{id:08x}` payload holds this slot's pixels.
    pub fn payload_texture_id(&self) -> u32 {
        if self.is_missing_source() { TEX_AUX_EC_MISSING_TEXTURE_ID } else { self.texture_id }
    }

    /// The payload holds BC7 blocks ([`TexAuxEcPackage::load_bc7`] reads them as stored).
    pub fn is_bc7(&self) -> bool {
        self.pixel_format == PagePixelFormat::Bc7 as u8
    }
}

/// Bytes of `metadata/slots.bin`: the version header, then `slots`.
pub fn encode_tex_aux_ec_slots(slots: &[TexAuxEcSlotRecord]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(TEX_AUX_EC_SLOT_MANIFEST_HEADER_SIZE + std::mem::size_of_val(slots));
    bytes.extend_from_slice(&TEX_AUX_EC_SLOT_MANIFEST_MAGIC);
    bytes.extend_from_slice(&TEX_AUX_EC_METADATA_VERSION.to_le_bytes());
    bytes.extend_from_slice(bytemuck::cast_slice(slots));
    bytes
}

/// Slot records of `metadata/slots.bin`, after checking its version header.
pub fn decode_tex_aux_ec_slots(bytes: &[u8]) -> eyre::Result<Vec<TexAuxEcSlotRecord>> {
    eyre::ensure!(
        bytes.len() >= TEX_AUX_EC_SLOT_MANIFEST_HEADER_SIZE && bytes[0..4] == TEX_AUX_EC_SLOT_MANIFEST_MAGIC,
        "{TEX_AUX_EC_SLOT_MANIFEST_ENTRY_PATH}: no AXSL version header; repack with the current udd-cli"
    );
    let version = u32::from_le_bytes(bytes[4..8].try_into().expect("slice length checked"));
    ensure_manifest_version(TEX_AUX_EC_SLOT_MANIFEST_ENTRY_PATH, version, TEX_AUX_EC_METADATA_VERSION)?;
    read_pod_vec(&bytes[TEX_AUX_EC_SLOT_MANIFEST_HEADER_SIZE..], TEX_AUX_EC_SLOT_MANIFEST_ENTRY_PATH)
}

/// Runtime handle for an auxiliary texture slot.
#[derive(Debug, Clone)]
pub struct SlotInfo {
    pub texture_id: u32,
    pub width: u16,
    pub height: u16,
    pub logical_family: u8,
    pub stable_role: u8,
    pub pixel_format: u8,
    /// The id of the payload holding the pixels: `texture_id`, or the reserved missing-texture id
    /// for an absent source. Images can be cached by it.
    pub payload_texture_id: u32,
}

impl SlotInfo {
    /// The EC archive lacks the source image; the pixels are the client's missing-texture image.
    pub fn is_missing_source(&self) -> bool {
        self.payload_texture_id != self.texture_id
    }
}

/// Runtime reader for `tex_aux_ec.uddp`.
pub struct TexAuxEcPackage {
    package: UddpReader,
    slots: Vec<TexAuxEcSlotRecord>,
    water_primary_extents: Vec<[u32; 3]>,
    /// `metadata/ec_equivalents.bin` of an overlay.
    overlay: Option<EcOverlayTable>,
}

impl From<&TexAuxEcSlotRecord> for SlotInfo {
    fn from(slot: &TexAuxEcSlotRecord) -> Self {
        Self {
            texture_id: slot.texture_id,
            width: slot.width,
            height: slot.height,
            logical_family: slot.logical_family,
            stable_role: slot.stable_role,
            pixel_format: slot.pixel_format,
            payload_texture_id: slot.payload_texture_id(),
        }
    }
}

impl TexAuxEcPackage {
    pub fn load(path: impl AsRef<Path>) -> eyre::Result<Self> {
        let package = UddpReader::load(path.as_ref())
            .wrap_err_with(|| format!("load {}", path.as_ref().display()))?;
        Self::from_uddp_package(package)
    }

    pub fn from_uddp_package(package: UddpReader) -> eyre::Result<Self> {
        let slot_bytes = crate::common::read_path_entry_cow(&package, TEX_AUX_EC_SLOT_MANIFEST_ENTRY_PATH)
            .wrap_err("read tex_aux_ec slot manifest")?;
        let slots = decode_tex_aux_ec_slots(slot_bytes.as_ref())?;
        eyre::ensure!(slots.windows(2).all(|pair| pair[0].texture_id < pair[1].texture_id),
            "{TEX_AUX_EC_SLOT_MANIFEST_ENTRY_PATH} is not sorted by unique texture id");
        let overlay = read_ec_overlay_table(&package, TEX_AUX_EC_EQUIVALENTS_MAGIC, TEX_AUX_EC_METADATA_VERSION)?;
        let left_to_base = |key: u32| overlay.as_ref().is_some_and(|table| lists_equivalent(&table.equivalents, key));
        let reserved_keys = EC_ATMOSPHERE_MAP_TERRAIN_TEXTURE_ENTRIES.into_iter().map(tex_aux_ec_terrain_texture_key)
            .chain([TEX_AUX_EC_MISSING_TEXTURE_ID])
            .filter(|&key| !left_to_base(key));
        for key in reserved_keys {
            let slot = slots.binary_search_by_key(&key, |slot| slot.texture_id).ok().map(|pos| &slots[pos]);
            eyre::ensure!(slot.is_some_and(|slot| !slot.is_missing_source()),
                "tex_aux_ec has no reserved slot {key:#x} (the missing-texture image and the atmosphere maps); \
                 repack with the current udd-cli");
        }
        let extent_bytes = crate::common::read_path_entry_cow(&package, TEX_AUX_EC_WATER_EXTENTS_ENTRY_PATH)
            .wrap_err("read native water-primary extents; repack with the current udd-cli")?;
        let water_primary_extents = read_pod_vec::<[u32; 3]>(extent_bytes.as_ref(), TEX_AUX_EC_WATER_EXTENTS_ENTRY_PATH)?;
        eyre::ensure!(water_primary_extents.windows(2).all(|pair| pair[0][0] < pair[1][0])
            && water_primary_extents.iter().all(|row| row[1] > 0 && row[2] > 0),
            "invalid native water-primary extents");
        Ok(Self { package, slots, water_primary_extents, overlay })
    }

    /// Whether this is an overlay: a package that holds only the textures its client draws differently from the
    /// client of the base package beside it, and lists the others ([`Self::equivalents`]).
    pub fn is_overlay(&self) -> bool {
        self.overlay.is_some()
    }

    /// The textures an overlay leaves to its base package, sorted by key; empty for a full package.
    pub fn equivalents(&self) -> &[EcEquivalentRecord] {
        self.overlay.as_ref().map_or(&[], |table| &table.equivalents)
    }

    /// The Kingdom Reborn material textures this package holds ([`crate::common::KR_SECTION_ENTRY_PATH`]), an overlay
    /// over this package read in place; `None` when it holds none.
    pub fn kr_overlay(&self) -> eyre::Result<Option<TexAuxEcPackage>> {
        let Some(section) = open_kr_section(&self.package, UddpReaderOptions::disabled())? else {
            return Ok(None);
        };
        let overlay = Self::from_uddp_package(section).wrap_err("the Kingdom Reborn material textures")?;
        eyre::ensure!(overlay.is_overlay(), "the Kingdom Reborn material textures are no overlay; repack with the \
            current udd-cli");
        Ok(Some(overlay))
    }

    /// The slot of `texture_id` read through this overlay over `base`, with the package holding its payload: this
    /// package's slot, whose payload is here or (a missing-source alias of a missing-texture image left to the base)
    /// in `base`, or else, for a texture it leaves to `base` ([`Self::equivalents`]), `base`'s slot. A full package
    /// reads only itself.
    pub fn overlay_slot<'a>(&'a self, base: &'a TexAuxEcPackage, texture_id: u32) -> Option<(&'a TexAuxEcPackage, SlotInfo)> {
        if let Some(slot) = self.slot_for_texture_id(texture_id) {
            let payload_here = !self.left_to_base(slot.payload_texture_id);
            return Some((if payload_here { self } else { base }, slot));
        }
        if !self.left_to_base(texture_id) {
            return None;
        }
        base.slot_for_texture_id(texture_id).map(|slot| (base, slot))
    }

    fn left_to_base(&self, texture_id: u32) -> bool {
        lists_equivalent(self.equivalents(), texture_id)
    }

    /// Full source dimensions, independent of the trimmed art slot and auxiliary upscaling.
    /// This does not decode or upload the hardware-fallback image.
    pub fn water_primary_extent(&self, texture_id: u32) -> Option<[u32; 2]> {
        let pos = self.water_primary_extents.binary_search_by_key(&texture_id, |row| row[0]).ok()?;
        Some([self.water_primary_extents[pos][1], self.water_primary_extents[pos][2]])
    }

    /// Return slot metadata for the given `texture_id`, if packed. For a source the EC archive
    /// lacks, this is the alias of the missing-texture image (`SlotInfo::is_missing_source`).
    pub fn slot_for_texture_id(&self, texture_id: u32) -> Option<SlotInfo> {
        let pos = self
            .slots
            .binary_search_by_key(&texture_id, |slot| slot.texture_id)
            .ok()?;
        Some(SlotInfo::from(&self.slots[pos]))
    }

    /// The client's missing-texture image, which every package but an overlay carries.
    pub fn missing_texture_slot(&self) -> SlotInfo {
        self.slot_for_texture_id(TEX_AUX_EC_MISSING_TEXTURE_ID)
            .expect("from_uddp_package checked the missing-texture slot of a full package")
    }

    /// The RGBA8888 pixels and extent of `TerrainTexture.uop` entry `entry`: one of
    /// [`EC_ATMOSPHERE_MAP_TERRAIN_TEXTURE_ENTRIES`], or a light texture the tilemeta's item lights name, which every
    /// package carries.
    pub fn load_terrain_texture_rgba(&self, entry: u32) -> eyre::Result<(u16, u16, Vec<u8>)> {
        let key = tex_aux_ec_terrain_texture_key(entry);
        let slot = self.slot_for_texture_id(key)
            .ok_or_else(|| eyre::eyre!("tex_aux_ec has no TerrainTexture.uop entry {entry}"))?;
        let rgba = self.load_rgba(key)?.ok_or_else(|| eyre::eyre!("tex_aux_ec slot {key:#x} has no payload"))?;
        Ok((slot.width, slot.height, rgba))
    }

    /// Load the RGBA8888 pixels for the given `texture_id`.
    ///
    /// Returns `None` when the id is not present in the package. A missing-source alias returns the
    /// missing-texture image. Transparently decodes BC7-encoded entries so callers always receive
    /// RGBA8888.
    pub fn load_rgba(&self, texture_id: u32) -> eyre::Result<Option<Vec<u8>>> {
        let Some((bc7, bytes)) = self.read_payload(texture_id)? else { return Ok(None) };
        if bc7 {
            let vram = Self::bc7_container(texture_id, &bytes)?;
            let rgba = decode_from_vram(&vram, RawImageFormat::Rgba8888)
                .map_err(|e| eyre::eyre!("decode BC7 for tex_aux_ec texture {texture_id}: {e}"))?;
            Ok(Some(rgba))
        } else {
            Ok(Some(bytes))
        }
    }

    /// Load the BC7 blocks for the given `texture_id` as stored, without decoding them, for an upload that keeps them.
    ///
    /// Returns `None` when the id is not present in the package; a missing-source alias returns the missing-texture
    /// image. An RGBA8888 entry is an error: [`Self::load_rgba`] reads every entry.
    pub fn load_bc7(&self, texture_id: u32) -> eyre::Result<Option<VramTextureData>> {
        let Some((bc7, bytes)) = self.read_payload(texture_id)? else { return Ok(None) };
        eyre::ensure!(bc7, "tex_aux_ec texture {texture_id} is RGBA8888, not BC7");
        let vram = Self::bc7_container(texture_id, &bytes)?;
        eyre::ensure!(vram.format() == VramTextureFormat::Bc7RgbaUnormSrgb,
            "tex_aux_ec texture {texture_id} container holds {:?}, not BC7", vram.format());
        Ok(Some(vram))
    }

    /// Whether the id's slot is BC7, and its payload's stored bytes; `None` when the package has no payload for it.
    fn read_payload(&self, texture_id: u32) -> eyre::Result<Option<(bool, Vec<u8>)>> {
        let slot_pos = self
            .slots
            .binary_search_by_key(&texture_id, |s| s.texture_id)
            .ok();
        let payload_texture_id = slot_pos.map_or(texture_id, |pos| self.slots[pos].payload_texture_id());
        let path = texture_entry_path(payload_texture_id);
        let hash = xxh64_virtual_path(&path);
        match self.package.read_file_by_path_hash(hash) {
            Ok(bytes) => Ok(Some((slot_pos.is_some_and(|pos| self.slots[pos].is_bc7()), bytes))),
            Err(udd_container::uddp::FormatError::FileNotFound) => Ok(None),
            Err(e) => Err(eyre::eyre!("load tex_aux_ec texture {texture_id}: {e}")),
        }
    }

    fn bc7_container(texture_id: u32, bytes: &[u8]) -> eyre::Result<VramTextureData> {
        VramTextureData::from_container_bytes(bytes)
            .map_err(|e| eyre::eyre!("parse BC7 container for tex_aux_ec texture {texture_id}: {e}"))
    }

    pub fn slots(&self) -> &[TexAuxEcSlotRecord] {
        &self.slots
    }

    /// The `TerrainTexture.uop` entries of the light textures it holds (the Light role), in order: the textures the
    /// tilemeta's item lights name.
    pub fn light_texture_entries(&self) -> impl Iterator<Item = u32> + '_ {
        const LIGHT: u8 = crate::tilemeta::EcMaterialStableRole::Light as u8;
        self.slots.iter()
            .filter(|slot| slot.texture_id != TEX_AUX_EC_MISSING_TEXTURE_ID
                && is_tex_aux_ec_reserved_key(slot.texture_id) && slot.stable_role == LIGHT && !slot.is_missing_source())
            .map(|slot| slot.texture_id & !TEX_AUX_EC_TERRAIN_TEXTURE_KEY_BASE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use udd_container::{AddFileRequest, CompressionFlag, DataType, LookupMode, UddpBuilder};
    use crate::common::KR_SECTION_ENTRY_PATH;

    const WORLD_ART: u8 = crate::tilemeta::EcMaterialLogicalFamily::WorldArt as u8;
    const SYSTEM_TEXTURES: u8 = crate::tilemeta::EcMaterialLogicalFamily::SystemTextures as u8;
    const TEXTURES: u8 = crate::tilemeta::EcMaterialLogicalFamily::Textures as u8;
    const PACKED_ID: u32 = 20_002_472;
    const ABSENT_ID: u32 = 20_004_039;
    const UNLISTED_ID: u32 = 20_000_001;
    const IMAGE_SIDE: u16 = 2;
    const RGBA_CHANNELS: usize = 4;
    const MISSING_PIXEL: [u8; 4] = [255, 0, 192, 255];
    const PACKED_PIXEL: [u8; 4] = [10, 20, 30, 40];

    fn slot(texture_id: u32, logical_family: u8) -> TexAuxEcSlotRecord {
        TexAuxEcSlotRecord { texture_id, width: IMAGE_SIDE, height: IMAGE_SIDE, logical_family, ..Default::default() }
    }

    fn alias(texture_id: u32) -> TexAuxEcSlotRecord {
        TexAuxEcSlotRecord { flags: TEX_AUX_EC_SLOT_FLAG_MISSING_SOURCE, ..slot(texture_id, WORLD_ART) }
    }

    /// The slots every package carries, sorted: the atmosphere maps and the missing-texture image.
    fn reserved_slots() -> Vec<TexAuxEcSlotRecord> {
        EC_ATMOSPHERE_MAP_TERRAIN_TEXTURE_ENTRIES.into_iter()
            .map(|entry| slot(tex_aux_ec_terrain_texture_key(entry), TEXTURES))
            .chain([slot(TEX_AUX_EC_MISSING_TEXTURE_ID, SYSTEM_TEXTURES)])
            .collect()
    }

    /// `tile_slots`, which must be sorted, then [`reserved_slots`].
    fn package(tile_slots: &[TexAuxEcSlotRecord]) -> eyre::Result<TexAuxEcPackage> {
        package_of(&[tile_slots, &reserved_slots()].concat())
    }

    /// `slots` must be sorted; payloads are written for the non-alias slots only.
    fn package_of(slots: &[TexAuxEcSlotRecord]) -> eyre::Result<TexAuxEcPackage> {
        package_with(slots, &[], PACKED_PIXEL)
    }

    /// [`package_of`] with the overlay entries `overlay_entries` (none for a full package), its packed payloads
    /// `pixel`.
    fn package_with(slots: &[TexAuxEcSlotRecord], overlay_entries: &[(&str, Vec<u8>)], packed_pixel: [u8; 4])
        -> eyre::Result<TexAuxEcPackage> {
        TexAuxEcPackage::from_uddp_package(UddpReader::open(package_bytes_with(slots, overlay_entries, packed_pixel)?)?)
    }

    /// The bytes of [`package_with`]; its extra entries are stored uncompressed.
    fn package_bytes_with(slots: &[TexAuxEcSlotRecord], overlay_entries: &[(&str, Vec<u8>)], packed_pixel: [u8; 4])
        -> eyre::Result<Vec<u8>> {
        let mut builder = UddpBuilder::new(LookupMode::VirtualPathHash);
        for (path, data) in overlay_entries {
            builder.add_file(AddFileRequest {
                data_type: DataType::Metadata as u8, compression: CompressionFlag::None, width: 0, height: 0,
                virtual_path: Some(path), path_hash64: None, id: None, data,
            })?;
        }
        builder.add_file(AddFileRequest {
            data_type: DataType::Metadata as u8, compression: CompressionFlag::None, width: 0, height: 0,
            virtual_path: Some(TEX_AUX_EC_SLOT_MANIFEST_ENTRY_PATH), path_hash64: None, id: None,
            data: &encode_tex_aux_ec_slots(slots),
        })?;
        builder.add_file(AddFileRequest {
            data_type: DataType::Metadata as u8, compression: CompressionFlag::None, width: 0, height: 0,
            virtual_path: Some(TEX_AUX_EC_WATER_EXTENTS_ENTRY_PATH), path_hash64: None, id: None,
            data: bytemuck::cast_slice(&[[4651u32, 64, 32]]),
        })?;
        let images: Vec<(String, Vec<u8>)> = slots.iter().filter(|slot| !slot.is_missing_source()).map(|slot| {
            let pixel = if slot.texture_id == TEX_AUX_EC_MISSING_TEXTURE_ID { MISSING_PIXEL } else { packed_pixel };
            (texture_entry_path(slot.texture_id), pixel.repeat(usize::from(IMAGE_SIDE) * usize::from(IMAGE_SIDE)))
        }).collect();
        for (path, data) in &images {
            builder.add_file(AddFileRequest {
                data_type: DataType::Texture as u8, compression: CompressionFlag::None,
                width: IMAGE_SIDE.into(), height: IMAGE_SIDE.into(), virtual_path: Some(path),
                path_hash64: None, id: None, data,
            })?;
        }
        Ok(builder.build()?)
    }

    /// The light textures are the reserved keys of the Light role, listed by their entry; the atmosphere maps are not.
    #[test]
    fn the_light_textures_are_the_terrain_textures_of_the_light_role() -> eyre::Result<()> {
        const LIGHT: u8 = crate::tilemeta::EcMaterialStableRole::Light as u8;
        const LIGHT_ENTRIES: [u32; 2] = [1, 40];
        let lights = LIGHT_ENTRIES.map(|entry| TexAuxEcSlotRecord { stable_role: LIGHT,
            ..slot(tex_aux_ec_terrain_texture_key(entry), TEXTURES) });
        let reserved = reserved_slots();
        let (missing, atmosphere) = reserved.split_last().expect("missing-texture slot");
        let slots = [&[slot(PACKED_ID, WORLD_ART), lights[0]][..], atmosphere, &[lights[1], *missing]].concat();
        let lit = package_of(&slots)?;
        assert_eq!(lit.light_texture_entries().collect::<Vec<_>>(), LIGHT_ENTRIES);
        assert_eq!(package(&[])?.light_texture_entries().count(), 0, "no light texture");
        Ok(())
    }

    #[test]
    fn an_absent_source_reads_the_missing_texture_through_a_normal_lookup() -> eyre::Result<()> {
        let package = package(&[slot(PACKED_ID, WORLD_ART), alias(ABSENT_ID)])?;
        let packed = package.slot_for_texture_id(PACKED_ID).expect("packed slot");
        assert!(!packed.is_missing_source());
        assert_eq!(&package.load_rgba(PACKED_ID)?.expect("packed pixels")[..RGBA_CHANNELS], &PACKED_PIXEL);

        let absent = package.slot_for_texture_id(ABSENT_ID).expect("alias slot");
        assert!(absent.is_missing_source());
        assert_eq!(absent.logical_family, WORLD_ART, "the alias keeps the ref family consumers check");
        assert_eq!(absent.payload_texture_id, TEX_AUX_EC_MISSING_TEXTURE_ID);
        assert_eq!(&package.load_rgba(ABSENT_ID)?.expect("missing-texture pixels")[..RGBA_CHANNELS], &MISSING_PIXEL);

        assert!(package.slot_for_texture_id(UNLISTED_ID).is_none());
        assert!(package.load_rgba(UNLISTED_ID)?.is_none());
        assert!(!package.missing_texture_slot().is_missing_source());
        assert_eq!(package.water_primary_extent(4651), Some([64, 32]));
        assert_eq!(package.water_primary_extent(7379), None);
        Ok(())
    }

    /// The Kingdom Reborn overlay a package holds reads its own slots, then the ones it lists from that package; its
    /// listed missing-texture image is the base's, and it holds none of the textures it leaves.
    #[test]
    fn an_overlay_reads_through_to_the_textures_it_leaves_to_its_base() -> eyre::Result<()> {
        const OVERLAY_PIXEL: [u8; 4] = [50, 60, 70, 80];
        const LEFT_ID: u32 = 20_002_480;
        let left = [LEFT_ID, TEX_AUX_EC_MISSING_TEXTURE_ID]
            .map(|id| EcEquivalentRecord { id, difference: 0.5 });
        let reserved = reserved_slots();
        let (missing, atmosphere) = reserved.split_last().expect("missing-texture slot");
        let overlay_slots = [&[slot(PACKED_ID, WORLD_ART), alias(ABSENT_ID)][..], atmosphere].concat();
        let table = EcOverlayTable { equivalents: left.to_vec() };
        let section = package_bytes_with(&overlay_slots, &[tex_aux_ec_overlay_entries(&table)], OVERLAY_PIXEL)?;
        let base_slots = [slot(UNLISTED_ID + 1, WORLD_ART), slot(PACKED_ID, WORLD_ART), slot(LEFT_ID, WORLD_ART)];
        let base = package_with(&[&base_slots[..], &reserved].concat(), &[(KR_SECTION_ENTRY_PATH, section)], PACKED_PIXEL)?;
        let overlay = base.kr_overlay()?.expect("the Kingdom Reborn section");
        assert!(overlay.is_overlay() && !base.is_overlay());
        assert!(overlay.kr_overlay()?.is_none() && package(&[])?.kr_overlay()?.is_none());
        assert_eq!(overlay.equivalents().len(), left.len());
        assert!(overlay.slot_for_texture_id(missing.texture_id).is_none(), "left to the base");

        let (holder, packed) = overlay.overlay_slot(&base, PACKED_ID).expect("own slot");
        assert!(std::ptr::eq(holder, &overlay));
        assert_eq!(&holder.load_rgba(packed.payload_texture_id)?.expect("own pixels")[..RGBA_CHANNELS], &OVERLAY_PIXEL);
        let (holder, listed) = overlay.overlay_slot(&base, LEFT_ID).expect("listed slot");
        assert!(std::ptr::eq(holder, &base));
        assert_eq!(&holder.load_rgba(listed.payload_texture_id)?.expect("base pixels")[..RGBA_CHANNELS], &PACKED_PIXEL);
        let (holder, absent) = overlay.overlay_slot(&base, ABSENT_ID).expect("alias slot");
        assert!(absent.is_missing_source() && std::ptr::eq(holder, &base), "the alias payload is the base's");
        assert_eq!(&holder.load_rgba(absent.payload_texture_id)?.expect("missing pixels")[..RGBA_CHANNELS], &MISSING_PIXEL);
        assert!(overlay.overlay_slot(&base, UNLISTED_ID + 1).is_none(), "neither held nor listed");
        assert!(base.overlay_slot(&base, LEFT_ID).is_some(), "a full package reads itself");
        Ok(())
    }

    /// A BC7 slot's blocks come back as stored and decode through `load_rgba`; an RGBA slot is no BC7 source.
    #[test]
    fn bc7_entries_load_as_their_blocks() -> eyre::Result<()> {
        const BC7_ID: u32 = 20_002_473;
        // Any 16 bytes are one decodable BC7 block; distinct ones show a reordered copy.
        const BLOCK: [u8; uot_texture_codecs::bc7::BC7_BLOCK_BYTES] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
        let extent = uot_texture_codecs::bc7::ImageExtent::new(IMAGE_SIDE.into(), IMAGE_SIDE.into())?;
        let rgba = PACKED_PIXEL.repeat(usize::from(IMAGE_SIDE) * usize::from(IMAGE_SIDE));
        let blocks = VramTextureData::new(extent, VramTextureFormat::Bc7RgbaUnormSrgb, BLOCK.to_vec().into())?;
        let bc7_slot = TexAuxEcSlotRecord { pixel_format: PagePixelFormat::Bc7 as u8, ..slot(BC7_ID, WORLD_ART) };
        let mut builder = UddpBuilder::new(LookupMode::VirtualPathHash);
        let reserved = reserved_slots();
        let slots = [&[slot(PACKED_ID, WORLD_ART), bc7_slot][..], &reserved].concat();
        let reserved_payloads = reserved.iter().map(|slot| (texture_entry_path(slot.texture_id), rgba.clone()));
        for (path, data) in [(TEX_AUX_EC_SLOT_MANIFEST_ENTRY_PATH.to_string(), encode_tex_aux_ec_slots(&slots)),
            (TEX_AUX_EC_WATER_EXTENTS_ENTRY_PATH.to_string(), bytemuck::cast_slice(&[[4651u32, 64, 32]]).to_vec()),
            (texture_entry_path(PACKED_ID), rgba.clone()), (texture_entry_path(BC7_ID), blocks.to_container_bytes())]
            .into_iter().chain(reserved_payloads) {
            builder.add_file(AddFileRequest {
                data_type: DataType::Metadata as u8, compression: CompressionFlag::None, width: 0, height: 0,
                virtual_path: Some(path.as_str()), path_hash64: None, id: None, data: &data,
            })?;
        }
        let package = TexAuxEcPackage::from_uddp_package(UddpReader::open(builder.build()?)?)?;
        assert!(package.slots()[1].is_bc7() && !package.slots()[0].is_bc7());
        let loaded = package.load_bc7(BC7_ID)?.expect("BC7 blocks");
        assert_eq!((loaded.bytes(), loaded.extent()), (blocks.bytes(), extent));
        assert_eq!(package.load_rgba(BC7_ID)?, Some(decode_from_vram(&blocks, RawImageFormat::Rgba8888)?));
        assert!(package.load_bc7(PACKED_ID).is_err());
        assert!(package.load_bc7(UNLISTED_ID)?.is_none());
        Ok(())
    }

    #[test]
    fn atmosphere_maps_sit_on_reserved_keys_between_tile_ids_and_the_missing_texture() -> eyre::Result<()> {
        /// A `TerrainTexture.uop` entry the packer does not store.
        const UNSTORED_ENTRY: u32 = 23;
        assert!(EC_ATMOSPHERE_MAP_TERRAIN_TEXTURE_ENTRIES.into_iter()
            .map(tex_aux_ec_terrain_texture_key)
            .all(|key| key > i32::MAX as u32 && key < TEX_AUX_EC_MISSING_TEXTURE_ID && is_tex_aux_ec_reserved_key(key)));
        assert!(!is_tex_aux_ec_reserved_key(i32::MAX as u32));
        let package = package(&[slot(PACKED_ID, WORLD_ART)])?;
        let (width, height, rgba) = package.load_terrain_texture_rgba(EC_NIGHT_MAP_TERRAIN_TEXTURE_ENTRY)?;
        assert_eq!((width, height, &rgba[..RGBA_CHANNELS]), (IMAGE_SIDE, IMAGE_SIDE, &PACKED_PIXEL[..]));
        assert!(package.load_terrain_texture_rgba(UNSTORED_ENTRY).is_err());
        Ok(())
    }

    #[test]
    fn every_reserved_slot_is_required() {
        let reserved = reserved_slots();
        for left_out in 0..reserved.len() {
            let mut slots = vec![slot(PACKED_ID, WORLD_ART)];
            slots.extend(reserved.iter().enumerate().filter(|(index, _)| *index != left_out).map(|(_, slot)| *slot));
            let message = package_of(&slots).err().expect("a reserved slot is missing").to_string();
            assert!(message.contains("repack with the current udd-cli"), "{message}");
        }
        assert!(package(&[slot(PACKED_ID, WORLD_ART)]).is_ok());
        assert!(package_of(&[&reserved[..], &[slot(PACKED_ID, WORLD_ART)]].concat()).is_err(), "unsorted");
    }

    #[test]
    fn the_slot_manifest_header_rejects_other_versions_with_the_repack_message() -> eyre::Result<()> {
        let slots = [slot(PACKED_ID, WORLD_ART)];
        let bytes = encode_tex_aux_ec_slots(&slots);
        assert_eq!(&bytes[..4], b"AXSL");
        assert_eq!(decode_tex_aux_ec_slots(&bytes)?.len(), 1);
        let mut other = bytes.clone();
        other[4..8].copy_from_slice(&(TEX_AUX_EC_METADATA_VERSION + 1).to_le_bytes());
        for bytes in [other, bytemuck::cast_slice(&slots).to_vec()] {
            let message = decode_tex_aux_ec_slots(&bytes).unwrap_err().to_string();
            assert!(message.contains("repack with the current udd-cli"), "{message}");
        }
        Ok(())
    }
}
