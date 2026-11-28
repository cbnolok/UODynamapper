//! Final dense-id metadata records of the map and statics packages, and the z of a map package cell.
//!
//! Both records version their whole package: a map record covers the 4096-byte `Rg16u` chunks
//! before it, a statics record covers the `StaticTile` chunk arrays before it.
//!
//! A map cell's `g` holds its z as `(z + MAP_CELL_Z_BIAS) mod 2^16` ([`encode_map_cell_z`]): for the `i8` z of the
//! client files that is the biased byte with a zero high byte, as the packages have always stored it, and it reaches
//! the whole world range ([`uocf::world_z`]).

use udd_container::{unpack_type, DataType, FileKey, UddpReader};
use uocf::world_z::{is_world_z, CLIENT_FILE_Z_MAX, CLIENT_FILE_Z_MIN, WORLD_Z_MAX, WORLD_Z_MIN};

const MAP_METADATA_MAGIC: u32 = u32::from_le_bytes(*b"UMAP");
/// Version of the map package layout, chunks included.
pub const MAP_METADATA_VERSION: u32 = 1;
/// The record with the map's z bounds.
const MAP_METADATA_SIZE: usize = 28;
/// The record before the z bounds: its map holds only the client files' `i8` z.
const MAP_METADATA_SIZE_WITHOUT_Z_BOUNDS: usize = 24;

/// Added to a map cell's z before it is stored in the cell's `g` (modulo 2^16).
pub const MAP_CELL_Z_BIAS: i16 = 128;

/// The `g` of a map package cell holding `z`, a world z.
pub const fn encode_map_cell_z(z: i16) -> u16 {
    z.wrapping_add(MAP_CELL_Z_BIAS) as u16
}

/// The z a map package cell's `g` holds, or an error when it lies outside the world range.
pub fn decode_map_cell_z(g: u16) -> Result<i16, String> {
    let z = (g as i16).wrapping_sub(MAP_CELL_Z_BIAS);
    if is_world_z(z as i32) {
        Ok(z)
    } else {
        Err(format!("map cell z {z} (g {g:#06x}) lies outside the world's range {WORLD_Z_MIN}..={WORLD_Z_MAX}"))
    }
}

const STATICS_METADATA_MAGIC: u32 = u32::from_le_bytes(*b"USTA");
/// Version of the statics package layout, chunks included.
pub const STATICS_METADATA_VERSION: u32 = 1;
pub const STATICS_METADATA_SIZE: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MapPackageMetadata {
    pub map_id: u32,
    pub width_tiles: u32,
    pub height_tiles: u32,
    pub chunk_count: u32,
    /// The lowest z of the map's land and statics.
    pub min_z: i16,
    /// The highest z of the map's land and statics.
    pub max_z: i16,
}

impl MapPackageMetadata {
    pub const fn new(map_id: u32, width_tiles: u32, height_tiles: u32, chunk_count: u32, z_bounds: MapZBounds) -> Self {
        Self {
            map_id,
            width_tiles,
            height_tiles,
            chunk_count,
            min_z: z_bounds.min,
            max_z: z_bounds.max,
        }
    }

    /// The lowest and highest z of the map's land and statics.
    pub const fn z_bounds(&self) -> MapZBounds {
        MapZBounds { min: self.min_z, max: self.max_z }
    }
}

/// The lowest and highest z of a map's land and statics, gathered with [`MapZBounds::include`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MapZBounds {
    pub min: i16,
    pub max: i16,
}

impl MapZBounds {
    /// The bounds of a map holding only the client files' `i8` z, as a record without bounds declares.
    pub const CLIENT_FILES: Self = Self { min: CLIENT_FILE_Z_MIN, max: CLIENT_FILE_Z_MAX };

    /// The bounds of the single z `z`.
    pub const fn of(z: i16) -> Self {
        Self { min: z, max: z }
    }

    /// Widens the bounds to `z`.
    pub fn include(&mut self, z: i16) {
        self.min = self.min.min(z);
        self.max = self.max.max(z);
    }
}

pub fn encode_map_package_metadata(metadata: MapPackageMetadata) -> [u8; MAP_METADATA_SIZE] {
    let mut bytes = [0u8; MAP_METADATA_SIZE];
    bytes[0..4].copy_from_slice(&MAP_METADATA_MAGIC.to_le_bytes());
    bytes[4..8].copy_from_slice(&MAP_METADATA_VERSION.to_le_bytes());
    bytes[8..12].copy_from_slice(&metadata.map_id.to_le_bytes());
    bytes[12..16].copy_from_slice(&metadata.width_tiles.to_le_bytes());
    bytes[16..20].copy_from_slice(&metadata.height_tiles.to_le_bytes());
    bytes[20..24].copy_from_slice(&metadata.chunk_count.to_le_bytes());
    bytes[24..26].copy_from_slice(&metadata.min_z.to_le_bytes());
    bytes[26..28].copy_from_slice(&metadata.max_z.to_le_bytes());
    bytes
}

/// Decodes a map record; one without the z bounds (24 bytes) declares the client files' `i8` range.
pub fn decode_map_package_metadata(bytes: &[u8]) -> Result<MapPackageMetadata, String> {
    if bytes.len() != MAP_METADATA_SIZE && bytes.len() != MAP_METADATA_SIZE_WITHOUT_Z_BOUNDS {
        return Err(format!(
            "invalid map metadata size {}, expected {} (or {} without the z bounds)",
            bytes.len(),
            MAP_METADATA_SIZE,
            MAP_METADATA_SIZE_WITHOUT_Z_BOUNDS
        ));
    }

    let magic = u32::from_le_bytes(bytes[0..4].try_into().expect("slice length checked"));
    if magic != MAP_METADATA_MAGIC {
        return Err("invalid map metadata magic".to_string());
    }

    let version = u32::from_le_bytes(bytes[4..8].try_into().expect("slice length checked"));
    if version != MAP_METADATA_VERSION {
        return Err(format!(
            "map metadata: package version {version} is not supported (current is {MAP_METADATA_VERSION}); \
             repack with the current udd-cli"
        ));
    }

    let z_bounds = if bytes.len() == MAP_METADATA_SIZE {
        let z_at = |offset: usize| i16::from_le_bytes([bytes[offset], bytes[offset + 1]]);
        MapZBounds { min: z_at(24), max: z_at(26) }
    } else {
        MapZBounds::CLIENT_FILES
    };
    if z_bounds.min > z_bounds.max || !is_world_z(z_bounds.min as i32) || !is_world_z(z_bounds.max as i32) {
        return Err(format!(
            "map metadata z bounds {}..={} are not an interval of the world's range {WORLD_Z_MIN}..={WORLD_Z_MAX}",
            z_bounds.min, z_bounds.max
        ));
    }

    Ok(MapPackageMetadata::new(
        u32::from_le_bytes(bytes[8..12].try_into().expect("slice length checked")),
        u32::from_le_bytes(bytes[12..16].try_into().expect("slice length checked")),
        u32::from_le_bytes(bytes[16..20].try_into().expect("slice length checked")),
        u32::from_le_bytes(bytes[20..24].try_into().expect("slice length checked")),
        z_bounds,
    ))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StaticsPackageMetadata {
    pub map_id: u32,
    pub chunk_count: u32,
}

pub fn encode_statics_package_metadata(metadata: StaticsPackageMetadata) -> [u8; STATICS_METADATA_SIZE] {
    let mut bytes = [0u8; STATICS_METADATA_SIZE];
    bytes[0..4].copy_from_slice(&STATICS_METADATA_MAGIC.to_le_bytes());
    bytes[4..8].copy_from_slice(&STATICS_METADATA_VERSION.to_le_bytes());
    bytes[8..12].copy_from_slice(&metadata.map_id.to_le_bytes());
    bytes[12..16].copy_from_slice(&metadata.chunk_count.to_le_bytes());
    bytes
}

pub fn decode_statics_package_metadata(bytes: &[u8]) -> Result<StaticsPackageMetadata, String> {
    let word = |index: usize| u32::from_le_bytes(bytes[index * 4..index * 4 + 4].try_into().expect("slice length checked"));
    if bytes.len() != STATICS_METADATA_SIZE || word(0) != STATICS_METADATA_MAGIC {
        return Err(format!(
            "statics metadata: no {STATICS_METADATA_SIZE}-byte USTA record; repack with the current udd-cli"
        ));
    }
    let version = word(1);
    if version != STATICS_METADATA_VERSION {
        return Err(format!(
            "statics metadata: package version {version} is not supported (current is {STATICS_METADATA_VERSION}); \
             repack with the current udd-cli"
        ));
    }
    Ok(StaticsPackageMetadata { map_id: word(2), chunk_count: word(3) })
}

/// Reads the final metadata record of a statics package and checks that it declares every chunk before it.
pub fn read_statics_package_metadata(package: &UddpReader) -> Result<StaticsPackageMetadata, String> {
    let records = package.records();
    let record = records.last().ok_or("statics package has no records")?;
    let FileKey::Id(id) = record.key else {
        return Err("statics package metadata record is not id addressed".into());
    };
    if unpack_type(record.locator.meta32) != DataType::Metadata as u8 || id as usize + 1 != records.len() {
        return Err("statics package has no final metadata record; repack with the current udd-cli".into());
    }
    let bytes = package.read_file_by_dense_id(id).map_err(|error| format!("read statics metadata: {error}"))?;
    let metadata = decode_statics_package_metadata(&bytes)?;
    if metadata.chunk_count != id {
        return Err(format!(
            "statics metadata declares {} chunks, the package has {id}",
            metadata.chunk_count
        ));
    }
    Ok(metadata)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_package_metadata_round_trips() {
        for (min, max) in [(WORLD_Z_MIN, WORLD_Z_MAX), (-129, 128), (-3, 90)] {
            let metadata = MapPackageMetadata::new(0, 7168, 4096, 229_376, MapZBounds { min, max });

            let bytes = encode_map_package_metadata(metadata);

            assert_eq!(decode_map_package_metadata(&bytes), Ok(metadata));
        }
    }

    /// A record from before the z bounds declares the client files' range; bounds outside the world are refused.
    #[test]
    fn map_package_metadata_without_z_bounds_declares_the_client_range() {
        let bytes = encode_map_package_metadata(MapPackageMetadata::new(2, 8, 8, 1, MapZBounds::of(0)));
        let metadata = decode_map_package_metadata(&bytes[..MAP_METADATA_SIZE_WITHOUT_Z_BOUNDS]).unwrap();
        assert_eq!((metadata.map_id, metadata.chunk_count), (2, 1));
        assert_eq!(metadata.z_bounds(), MapZBounds { min: -128, max: 127 });

        for (min, max) in [(WORLD_Z_MIN - 1, 0), (0, WORLD_Z_MAX + 1), (5, 4)] {
            let mut bad = bytes;
            bad[24..26].copy_from_slice(&min.to_le_bytes());
            bad[26..28].copy_from_slice(&max.to_le_bytes());
            assert!(decode_map_package_metadata(&bad).unwrap_err().contains("z bounds"), "{min}..={max}");
        }
        assert!(decode_map_package_metadata(&bytes[..25]).unwrap_err().contains("invalid map metadata size"));
    }

    /// The i8 z keeps the byte the packages always stored and a zero high byte; the wider z round trips.
    #[test]
    fn map_cell_z_keeps_the_i8_bytes_and_reaches_the_world_range() {
        for z in i8::MIN..=i8::MAX {
            assert_eq!(encode_map_cell_z(i16::from(z)), u16::from((z as u8).wrapping_add(128)), "{z}");
        }
        for z in [WORLD_Z_MIN, -129, -128, 0, 127, 128, WORLD_Z_MAX] {
            assert_eq!(decode_map_cell_z(encode_map_cell_z(z)), Ok(z), "{z}");
        }
        assert!(decode_map_cell_z(encode_map_cell_z(WORLD_Z_MAX + 1)).unwrap_err().contains("outside"));
        assert!(decode_map_cell_z(encode_map_cell_z(WORLD_Z_MIN - 1)).unwrap_err().contains("outside"));
    }

    /// The u32 version field keeps the version 1 bytes of the former u16 version and zero reserved field.
    #[test]
    fn map_package_metadata_version_is_a_u32() {
        let bytes = encode_map_package_metadata(MapPackageMetadata::new(0, 8, 8, 1, MapZBounds::of(0)));
        assert_eq!(&bytes[4..8], &[1, 0, 0, 0]);
        let mut other = bytes;
        other[4..8].copy_from_slice(&2u32.to_le_bytes());
        assert!(decode_map_package_metadata(&other).unwrap_err().contains("repack with the current udd-cli"));
    }

    #[test]
    fn statics_package_metadata_round_trips_and_rejects_other_versions() {
        let metadata = StaticsPackageMetadata { map_id: 2, chunk_count: 3_200 };
        let bytes = encode_statics_package_metadata(metadata);
        assert_eq!(&bytes[0..4], b"USTA");
        assert_eq!(decode_statics_package_metadata(&bytes), Ok(metadata));

        let mut other = bytes;
        other[4..8].copy_from_slice(&(STATICS_METADATA_VERSION + 1).to_le_bytes());
        assert!(decode_statics_package_metadata(&other).unwrap_err().contains("repack with the current udd-cli"));
        assert!(decode_statics_package_metadata(&bytes[..8]).unwrap_err().contains("repack with the current udd-cli"));
    }
}
