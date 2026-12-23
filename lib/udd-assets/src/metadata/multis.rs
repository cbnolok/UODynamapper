//! `multis.uddp`: the multi definitions, every part of every multi as the client file it was packed from holds it
//! (`metadata/multis.bin`).
//!
//! The packer (`udd-cli pack pack-multis`) reads one source, as ClassicUO does in a UOP install: the Classic
//! client's `MultiCollection.uop`, else its `multi.mul`; the Enhanced client's `MultiCollection.uop` only when no
//! Classic folder is given. A part keeps every field of either format: item id, offsets and z, the `multi.mul` flags
//! (drawn or not), the `flag2` byte of a UOP part or the High Seas dword of a `multi.mul` record, and the string
//! ids of a UOP part's tags. The manifest is a magic, [`MULTIS_FORMAT_VERSION`], the source, the multi count and
//! then, by ascending multi id, each multi's id, part count and parts, all little-endian:
//! `{u16 item_id, i16 x, i16 y, i16 z, u32 flags, u32 flag2, u32 n, n x u32 string id}`.

use std::io::{Cursor, Read};
use std::path::Path;

use byteorder::{LittleEndian, ReadBytesExt, WriteBytesExt};
use color_eyre::eyre::{self, WrapErr};
use udd_container::UddpReader;

use crate::common::{ensure_manifest_version, read_path_entry_cow};

/// The package's file name in a package folder.
pub const MULTIS_FILE_NAME: &str = "multis.uddp";
pub const MULTIS_MANIFEST_ENTRY_PATH: &str = "metadata/multis.bin";
pub const MULTIS_MANIFEST_MAGIC: [u8; 4] = *b"MLTI";
pub const MULTIS_FORMAT_VERSION: u32 = 1;
/// The `multi.mul` flags bit of a part the client draws; the parts without it (`not_drawn` in a UOP) are never
/// drawn.
pub const MULTI_PART_VISIBLE_FLAG: u32 = 0x1;
/// How far a multi's parts may lie from its anchor, in cells along x or y: a bound of sane definitions, which the
/// clients' definitions keep well within (26 cells at most, 2026-12). `udd-cli tool validate` measures a package against it.
pub const MULTI_PART_MAX_REACH: i32 = 32;

/// Bytes of the manifest before its multis: magic, version, source and multi count.
const MANIFEST_HEADER_BYTES: usize = MULTIS_MANIFEST_MAGIC.len() + 3 * size_of::<u32>();
/// Bytes of a multi before its parts: id and part count.
const MULTI_HEADER_BYTES: usize = 2 * size_of::<u32>();
/// Bytes of a part before its string ids: item id, x, y, z, flags, flag2 and the string count.
const PART_FIXED_BYTES: usize = 4 * size_of::<u16>() + 3 * size_of::<u32>();
const STRING_ID_BYTES: usize = size_of::<u32>();

/// The client file a package's definitions were read from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum MultisSource {
    /// The Classic client's `MultiCollection.uop`.
    ClassicUop = 1,
    /// The Classic client's `multi.mul` and `multi.idx` (patched by `verdata.mul` when asked).
    ClassicMul = 2,
    /// The Enhanced client's `MultiCollection.uop`.
    EnhancedUop = 3,
}

impl MultisSource {
    const ALL: [Self; 3] = [Self::ClassicUop, Self::ClassicMul, Self::EnhancedUop];

    fn from_code(code: u32) -> eyre::Result<Self> {
        Self::ALL
            .into_iter()
            .find(|source| *source as u32 == code)
            .ok_or_else(|| eyre::eyre!("multis manifest: unknown source {code}"))
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ClassicUop => "Classic MultiCollection.uop",
            Self::ClassicMul => "Classic multi.mul",
            Self::EnhancedUop => "Enhanced MultiCollection.uop",
        }
    }

    /// Whether the parts carry the UOP string ids (a `multi.mul` has none).
    pub fn is_uop(self) -> bool {
        self != Self::ClassicMul
    }
}

/// One part of a multi, at its offset from the multi's anchor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MultiDefinitionPart {
    pub item_id: u16,
    pub x: i16,
    pub y: i16,
    pub z: i16,
    /// The `multi.mul` flags dword. A UOP part has [`MULTI_PART_VISIBLE_FLAG`] unless it is `not_drawn`, as
    /// `mul-convert` writes it into a `multi.mul`.
    pub flags: u32,
    /// The `flag2` byte of a UOP part (1: the part ignores the multi's hue), or the High Seas dword of a 16-byte
    /// `multi.mul` record (0 in 12-byte files); the two hold the same values in the shipped clients.
    pub flag2: u32,
    /// The string dictionary ids of a UOP part's tags (`house_door`, `shipaccess`); none from a `multi.mul`.
    pub string_ids: Vec<u32>,
}

impl MultiDefinitionPart {
    /// Whether the client draws the part.
    pub fn is_drawn(&self) -> bool {
        self.flags & MULTI_PART_VISIBLE_FLAG != 0
    }

    /// The farther of the part's offsets from the anchor, along x or y, in cells.
    pub fn reach(&self) -> i32 {
        i32::from(self.x).abs().max(i32::from(self.y).abs())
    }
}

/// A multi's parts, as its source lists them. A UOP multi may have none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MultiDefinition {
    pub multi_id: u32,
    pub parts: Vec<MultiDefinitionPart>,
}

/// Counts over a package's definitions, for the tools' reports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MultisSummary {
    pub multis: usize,
    pub parts: usize,
    pub not_drawn_parts: usize,
    /// Parts whose `flag2` is not 0.
    pub flag2_parts: usize,
    pub string_ids: usize,
    /// The multi with the most parts (the lowest id of a tie) and its part count.
    pub largest_multi: Option<(u32, usize)>,
    /// The multi whose parts lie farthest from its anchor (the lowest id of a tie) and that reach, in cells.
    pub farthest_reach: Option<(u32, i32)>,
}

impl MultisSummary {
    /// Whether every part lies within [`MULTI_PART_MAX_REACH`] of its multi's anchor.
    pub fn within_max_reach(&self) -> bool {
        self.farthest_reach.is_none_or(|(_, reach)| reach <= MULTI_PART_MAX_REACH)
    }
}

/// A `multis.uddp` package: its source and its definitions by ascending multi id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MultisPackage {
    source: MultisSource,
    definitions: Vec<MultiDefinition>,
}

impl MultisPackage {
    /// The definitions of `source`, sorted by multi id; an id given twice is an error.
    pub fn new(source: MultisSource, mut definitions: Vec<MultiDefinition>) -> eyre::Result<Self> {
        definitions.sort_by_key(|definition| definition.multi_id);
        if let Some(pair) = definitions.windows(2).find(|pair| pair[0].multi_id == pair[1].multi_id) {
            eyre::bail!("multi {} is defined twice", pair[0].multi_id);
        }
        Ok(Self { source, definitions })
    }

    pub fn load(path: impl AsRef<Path>) -> eyre::Result<Self> {
        let package = UddpReader::load(path.as_ref()).wrap_err_with(|| format!("load {}", path.as_ref().display()))?;
        Self::from_uddp_package(&package)
    }

    pub fn load_in_memory(path: impl AsRef<Path>) -> eyre::Result<Self> {
        let package = UddpReader::load_in_memory(path.as_ref())
            .wrap_err_with(|| format!("load_in_memory {}", path.as_ref().display()))?;
        Self::from_uddp_package(&package)
    }

    pub fn from_uddp_package(package: &UddpReader) -> eyre::Result<Self> {
        let manifest = read_path_entry_cow(package, MULTIS_MANIFEST_ENTRY_PATH)
            .wrap_err_with(|| format!("multis.uddp missing {MULTIS_MANIFEST_ENTRY_PATH}"))?;
        Self::from_manifest_bytes(&manifest)
    }

    /// Parses the manifest; a wrong magic, another version, multis out of order or bytes left over are errors.
    pub fn from_manifest_bytes(bytes: &[u8]) -> eyre::Result<Self> {
        let mut cursor = Cursor::new(bytes);
        let mut magic = [0u8; MULTIS_MANIFEST_MAGIC.len()];
        cursor.read_exact(&mut magic).wrap_err("multis manifest: truncated header")?;
        eyre::ensure!(magic == MULTIS_MANIFEST_MAGIC, "multis manifest: invalid magic {magic:?}");
        let version = cursor.read_u32::<LittleEndian>()?;
        ensure_manifest_version("multis manifest", version, MULTIS_FORMAT_VERSION)?;
        let source = MultisSource::from_code(cursor.read_u32::<LittleEndian>()?)?;
        let multi_count = cursor.read_u32::<LittleEndian>()? as usize;

        let mut definitions = Vec::with_capacity(multi_count.min(remaining(&cursor) / MULTI_HEADER_BYTES));
        for _ in 0..multi_count {
            definitions.push(read_definition(&mut cursor).wrap_err("multis manifest: truncated")?);
        }
        eyre::ensure!(remaining(&cursor) == 0, "multis manifest: {} bytes after the last multi", remaining(&cursor));
        if let Some(pair) = definitions.windows(2).find(|pair| pair[0].multi_id >= pair[1].multi_id) {
            eyre::bail!("multis manifest: multi {} follows multi {}", pair[1].multi_id, pair[0].multi_id);
        }
        Ok(Self { source, definitions })
    }

    pub fn to_manifest_bytes(&self) -> Vec<u8> {
        let parts: usize = self.definitions.iter().map(|definition| definition.parts.len()).sum();
        let string_ids: usize = self.part_iter().map(|part| part.string_ids.len()).sum();
        let mut bytes = Vec::with_capacity(
            MANIFEST_HEADER_BYTES
                + self.definitions.len() * MULTI_HEADER_BYTES
                + parts * PART_FIXED_BYTES
                + string_ids * STRING_ID_BYTES,
        );
        bytes.extend_from_slice(&MULTIS_MANIFEST_MAGIC);
        for value in [MULTIS_FORMAT_VERSION, self.source as u32, count_u32(self.definitions.len())] {
            push_u32(&mut bytes, value);
        }
        for definition in &self.definitions {
            push_u32(&mut bytes, definition.multi_id);
            push_u32(&mut bytes, count_u32(definition.parts.len()));
            for part in &definition.parts {
                bytes.extend_from_slice(&part.item_id.to_le_bytes());
                for value in [part.x, part.y, part.z] {
                    bytes.extend_from_slice(&value.to_le_bytes());
                }
                for value in [part.flags, part.flag2, count_u32(part.string_ids.len())] {
                    push_u32(&mut bytes, value);
                }
                for &string_id in &part.string_ids {
                    push_u32(&mut bytes, string_id);
                }
            }
        }
        bytes
    }

    pub fn source(&self) -> MultisSource {
        self.source
    }

    /// The definitions by ascending multi id.
    pub fn definitions(&self) -> &[MultiDefinition] {
        &self.definitions
    }

    pub fn get(&self, multi_id: u32) -> Option<&MultiDefinition> {
        self.definitions
            .binary_search_by_key(&multi_id, |definition| definition.multi_id)
            .ok()
            .map(|index| &self.definitions[index])
    }

    pub fn summary(&self) -> MultisSummary {
        let mut summary = MultisSummary { multis: self.definitions.len(), ..MultisSummary::default() };
        for definition in &self.definitions {
            let part_count = definition.parts.len();
            if summary.largest_multi.is_none_or(|(_, largest)| part_count > largest) {
                summary.largest_multi = Some((definition.multi_id, part_count));
            }
            let reach = definition.parts.iter().map(MultiDefinitionPart::reach).max();
            if let Some(reach) = reach.filter(|reach| summary.farthest_reach.is_none_or(|(_, far)| *reach > far)) {
                summary.farthest_reach = Some((definition.multi_id, reach));
            }
            summary.parts += part_count;
            for part in &definition.parts {
                summary.not_drawn_parts += usize::from(!part.is_drawn());
                summary.flag2_parts += usize::from(part.flag2 != 0);
                summary.string_ids += part.string_ids.len();
            }
        }
        summary
    }

    fn part_iter(&self) -> impl Iterator<Item = &MultiDefinitionPart> {
        self.definitions.iter().flat_map(|definition| &definition.parts)
    }
}

fn read_definition(cursor: &mut Cursor<&[u8]>) -> eyre::Result<MultiDefinition> {
    let multi_id = cursor.read_u32::<LittleEndian>()?;
    let part_count = cursor.read_u32::<LittleEndian>()? as usize;
    let mut parts = Vec::with_capacity(part_count.min(remaining(cursor) / PART_FIXED_BYTES));
    for _ in 0..part_count {
        let item_id = cursor.read_u16::<LittleEndian>()?;
        let x = cursor.read_i16::<LittleEndian>()?;
        let y = cursor.read_i16::<LittleEndian>()?;
        let z = cursor.read_i16::<LittleEndian>()?;
        let flags = cursor.read_u32::<LittleEndian>()?;
        let flag2 = cursor.read_u32::<LittleEndian>()?;
        let string_count = cursor.read_u32::<LittleEndian>()? as usize;
        let mut string_ids = Vec::with_capacity(string_count.min(remaining(cursor) / STRING_ID_BYTES));
        for _ in 0..string_count {
            string_ids.push(cursor.read_u32::<LittleEndian>()?);
        }
        parts.push(MultiDefinitionPart { item_id, x, y, z, flags, flag2, string_ids });
    }
    Ok(MultiDefinition { multi_id, parts })
}

fn remaining(cursor: &Cursor<&[u8]>) -> usize {
    cursor.get_ref().len().saturating_sub(cursor.position() as usize)
}

fn push_u32(bytes: &mut Vec<u8>, value: u32) {
    bytes.write_u32::<LittleEndian>(value).expect("writing to a Vec cannot fail");
}

/// A count as the manifest stores it; the client files hold at most 0x10000 multis of far fewer parts.
fn count_u32(count: usize) -> u32 {
    u32::try_from(count).expect("a multis count fits u32")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(item_id: u16, x: i16, y: i16, z: i16, flags: u32, flag2: u32, string_ids: Vec<u32>) -> MultiDefinitionPart {
        MultiDefinitionPart { item_id, x, y, z, flags, flag2, string_ids }
    }

    fn sample_package() -> MultisPackage {
        let definitions = vec![
            MultiDefinition {
                multi_id: 7,
                parts: vec![
                    part(0x0064, -3, 40, 0, MULTI_PART_VISIBLE_FLAG, 1, vec![12, 4_000_000_000]),
                    part(0x3FFF, 2, -1, -8, 0, 0, Vec::new()),
                ],
            },
            MultiDefinition { multi_id: 2, parts: Vec::new() },
            MultiDefinition { multi_id: 9000, parts: vec![part(0xFFFF, 0, 0, 123, 0x100, 0x7F7F_FFFE, vec![3])] },
        ];
        MultisPackage::new(MultisSource::ClassicUop, definitions).unwrap()
    }

    #[test]
    fn manifest_round_trips_every_field() {
        let package = sample_package();
        let bytes = package.to_manifest_bytes();
        let read = MultisPackage::from_manifest_bytes(&bytes).unwrap();
        assert_eq!(read, package);
        assert_eq!(read.definitions().iter().map(|definition| definition.multi_id).collect::<Vec<_>>(), [2, 7, 9000]);
        assert_eq!(read.get(7).unwrap().parts[0].string_ids, [12, 4_000_000_000]);
        assert!(read.get(8).is_none());
    }

    #[test]
    fn another_version_asks_for_a_repack() {
        let mut bytes = sample_package().to_manifest_bytes();
        let version_at = MULTIS_MANIFEST_MAGIC.len();
        bytes[version_at..version_at + size_of::<u32>()].copy_from_slice(&(MULTIS_FORMAT_VERSION + 1).to_le_bytes());
        let error = format!("{:#}", MultisPackage::from_manifest_bytes(&bytes).unwrap_err());
        assert!(error.contains("repack with the current udd-cli"), "{error}");
    }

    #[test]
    fn truncated_and_padded_manifests_fail() {
        let bytes = sample_package().to_manifest_bytes();
        assert!(MultisPackage::from_manifest_bytes(&bytes[..bytes.len() - 1]).is_err());
        let mut padded = bytes.clone();
        padded.push(0);
        assert!(MultisPackage::from_manifest_bytes(&padded).is_err());
        let mut wrong_magic = bytes;
        wrong_magic[0] ^= 1;
        assert!(MultisPackage::from_manifest_bytes(&wrong_magic).is_err());
    }

    #[test]
    fn a_multi_defined_twice_is_refused() {
        let twice = vec![MultiDefinition { multi_id: 1, parts: Vec::new() }; 2];
        assert!(MultisPackage::new(MultisSource::ClassicMul, twice).is_err());
    }

    #[test]
    fn summary_counts_parts_and_finds_the_largest_and_the_farthest() {
        let summary = sample_package().summary();
        assert_eq!(
            summary,
            MultisSummary {
                multis: 3,
                parts: 3,
                not_drawn_parts: 2,
                flag2_parts: 2,
                string_ids: 3,
                largest_multi: Some((7, 2)),
                farthest_reach: Some((7, 40)),
            }
        );
        assert!(!summary.within_max_reach());
        assert!(part(1, -MULTI_PART_MAX_REACH as i16, 0, 0, 0, 0, Vec::new()).reach() <= MULTI_PART_MAX_REACH);
    }
}
