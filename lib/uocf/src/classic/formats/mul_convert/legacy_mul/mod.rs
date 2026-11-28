// Credits:
// "Mythic" decompression from UOFiddler's MythicDecompress.cs.
// BWT decompression from ClassicUO.
// Most of the other code from LegacyMUL(CL)-N.

// TODO: use crate::uop_container library instead of reinventing the wheel.

use std::{
    collections::HashMap,
    fs::File,
    io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::Path,
};

use byteorder::{LittleEndian, ReadBytesExt, WriteBytesExt};
use flate2::read::ZlibDecoder;
use crate::uop_container::{
    compression::{mythic_decompress, zlib_bwt_codec},
    hash::{hash_data_block, hash_file_name_single},
    package::UopPackage,
};

pub mod multis;
mod pack;
mod unpack;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileType {
    ArtLegacyMul,
    GumpartLegacyMul,
    SoundLegacyMul,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompressionFlag {
    None = 0,
    Zlib = 1,
    Mythic = 2,
    ZlibBwt = 3,
}

impl From<i16> for CompressionFlag {
    fn from(value: i16) -> Self {
        match value {
            0 => CompressionFlag::None,
            1 => CompressionFlag::Zlib,
            2 => CompressionFlag::Mythic,
            3 => CompressionFlag::ZlibBwt,
            _ => CompressionFlag::None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct IdxEntry {
    id: i32,
    offset: i32,
    size: i32,
    extra: i32,
}

#[derive(Debug, Clone, Copy)]
struct TableEntry {
    offset: u64,
    header_length: u32,
    size: u32,
    decompressed_size: u32,
    identifier: u64,
    hash: u32,
    compression_flag: i16,
}

pub struct LegacyMulFileConverter;

impl LegacyMulFileConverter {
    const FIRST_TABLE: u64 = 0x200;
    const TABLE_SIZE: u32 = 0x64;

    pub fn to_uop(
        in_file: &Path,
        in_file_idx: Option<&Path>,
        out_file: &Path,
        file_type: FileType,
        template: Option<&UopPackage>,
    ) -> io::Result<()> {
        pack::to_uop(
            in_file,
            in_file_idx,
            out_file,
            file_type,
            template,
        )
    }

    pub fn from_uop(
        in_file: &Path,
        out_file: &Path,
        out_file_idx: Option<&Path>,
        file_type: FileType,
    ) -> io::Result<()> {
        unpack::from_uop(
            in_file,
            out_file,
            out_file_idx,
            file_type,
        )
    }
}

fn read_and_decompress_entry(
    reader: &mut BufReader<File>,
    entry: &TableEntry,
) -> io::Result<Vec<u8>> {
    reader.seek(SeekFrom::Start(entry.offset + entry.header_length as u64))?;
    let mut chunk_data = vec![0; entry.size as usize];
    reader.read_exact(&mut chunk_data)?;

    match CompressionFlag::from(entry.compression_flag) {
        CompressionFlag::Zlib => {
            let mut decoder = ZlibDecoder::new(chunk_data.as_slice());
            let mut decompressed = vec![0; entry.decompressed_size as usize];
            decoder.read_exact(&mut decompressed)?;
            Ok(decompressed)
        }
        CompressionFlag::Mythic => mythic_decompress::decompress_with_header(&chunk_data),
        CompressionFlag::ZlibBwt => zlib_bwt_codec::decompress(&chunk_data),
        CompressionFlag::None => Ok(chunk_data),
    }
}

/// The original art index size is also expected by Classic art tools.
const ART_ID_LIMIT: i32 = 0x13FDC;
const OTHER_ID_LIMIT: i32 = 0x7FFFF;

impl FileType {
    fn id_limit(self) -> i32 {
        match self {
            Self::ArtLegacyMul => ART_ID_LIMIT,
            Self::GumpartLegacyMul | Self::SoundLegacyMul => OTHER_ID_LIMIT,
        }
    }

    fn filename_hash(self, id: i32) -> u64 {
        let path = match self {
            Self::ArtLegacyMul => format!("build/artlegacymul/{id:08}.tga"),
            Self::GumpartLegacyMul => format!("build/gumpartlegacymul/{id:08}.tga"),
            Self::SoundLegacyMul => format!("build/soundlegacymul/{id:08}.dat"),
        };
        hash_file_name_single(&path)
    }
}

fn short_gump_hash(id: i32) -> u64 {
    hash_file_name_single(&format!("build/gumpartlegacymul/{id:07}.tga"))
}

fn read_exact_array<const N: usize>(
    data: &[u8],
    offset: usize,
    field_name: &'static str,
) -> io::Result<[u8; N]> {
    let end = offset.checked_add(N).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{field_name} offset overflow"),
        )
    })?;
    let bytes = data.get(offset..end).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::UnexpectedEof,
            format!("truncated {field_name}"),
        )
    })?;
    bytes.try_into().map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid {field_name} byte width"),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn sound_mul_uop_roundtrip_preserves_payload() -> io::Result<()> {
        let temp = std::env::temp_dir().join(format!(
            "uocf-cli-sound-roundtrip-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&temp)?;

        let sound_mul = temp.join("sound.mul");
        let sound_idx = temp.join("soundidx.mul");
        let sound_uop = temp.join("soundLegacyMUL.uop");
        let out_mul = temp.join("out_sound.mul");
        let out_idx = temp.join("out_soundidx.mul");
        let payload = b"RIFFdemo-wave-payload";

        std::fs::write(&sound_mul, payload)?;
        {
            let mut idx = BufWriter::new(File::create(&sound_idx)?);
            idx.write_i32::<LittleEndian>(0)?;
            idx.write_i32::<LittleEndian>(payload.len() as i32)?;
            idx.write_i32::<LittleEndian>(1)?;
        }

        LegacyMulFileConverter::to_uop(
            &sound_mul,
            Some(&sound_idx),
            &sound_uop,
            FileType::SoundLegacyMul,
            None,
        )?;
        LegacyMulFileConverter::from_uop(
            &sound_uop,
            &out_mul,
            Some(&out_idx),
            FileType::SoundLegacyMul,
        )?;

        assert_eq!(std::fs::read(&out_mul)?, payload);
        let mut idx = BufReader::new(File::open(&out_idx)?);
        assert_eq!(idx.read_i32::<LittleEndian>()?, 0);
        assert_eq!(idx.read_i32::<LittleEndian>()?, payload.len() as i32);
        assert_eq!(idx.read_i32::<LittleEndian>()?, 1);

        let _ = std::fs::remove_dir_all(temp);
        Ok(())
    }

    #[test]
    fn art_mul_uop_roundtrip_preserves_payload_and_index() -> io::Result<()> {
        let temp = temp_dir("art-roundtrip")?;
        let art_mul = temp.join("art.mul");
        let art_idx = temp.join("artidx.mul");
        let art_uop = temp.join("artLegacyMUL.uop");
        let out_mul = temp.join("out_art.mul");
        let out_idx = temp.join("out_artidx.mul");
        let payload = b"art-payload";

        std::fs::write(&art_mul, payload)?;
        write_idx_entry(&art_idx, 0, payload.len() as i32, 0)?;

        LegacyMulFileConverter::to_uop(
            &art_mul,
            Some(&art_idx),
            &art_uop,
            FileType::ArtLegacyMul,
            None,
        )?;
        LegacyMulFileConverter::from_uop(
            &art_uop,
            &out_mul,
            Some(&out_idx),
            FileType::ArtLegacyMul,
        )?;

        assert_eq!(std::fs::read(&out_mul)?, payload);
        assert_idx_entry(&out_idx, 0, payload.len() as i32, 0)?;

        let _ = std::fs::remove_dir_all(temp);
        Ok(())
    }

    #[test]
    fn gump_mul_uop_roundtrip_preserves_payload_and_dimensions() -> io::Result<()> {
        let temp = temp_dir("gump-roundtrip")?;
        let gump_mul = temp.join("gumpart.mul");
        let gump_idx = temp.join("gumpidx.mul");
        let gump_uop = temp.join("gumpartLegacyMUL.uop");
        let out_mul = temp.join("out_gumpart.mul");
        let out_idx = temp.join("out_gumpidx.mul");
        let payload = b"gump-payload";
        let extra = (2i32 << 16) | 3;

        std::fs::write(&gump_mul, payload)?;
        write_idx_entry(&gump_idx, 0, payload.len() as i32, extra)?;

        LegacyMulFileConverter::to_uop(
            &gump_mul,
            Some(&gump_idx),
            &gump_uop,
            FileType::GumpartLegacyMul,
            None,
        )?;
        LegacyMulFileConverter::from_uop(
            &gump_uop,
            &out_mul,
            Some(&out_idx),
            FileType::GumpartLegacyMul,
        )?;

        assert_eq!(std::fs::read(&out_mul)?, payload);
        assert_idx_entry(&out_idx, 0, payload.len() as i32, extra)?;

        let _ = std::fs::remove_dir_all(temp);
        Ok(())
    }

    #[test]
    fn gump_template_preserves_seven_digit_alias() -> io::Result<()> {
        const OLD_SLOT: i32 = 9834;
        const OLD_HASH: u64 = 0x9061_42ef_e9fd_b38a;
        let temp = temp_dir("gump-short-name")?;
        let gump_mul = temp.join("gumpart.mul");
        let gump_idx = temp.join("gumpidx.mul");
        let source = temp.join("source.uop");
        let canonical = temp.join("canonical.uop");
        let repacked = temp.join("repacked.uop");
        let mut payload = vec![1, 0, 0, 0, 2, 0, 0, 0];
        payload.extend_from_slice(b"gump-payload");
        let mut template = UopPackage::new_default();
        template.add_entry(
            OLD_HASH,
            &payload,
            crate::uop_container::package::NewEntryCompression::Flag(crate::uop_container::file::CompressionFlag::None),
        )?;
        template.finalize_and_save(&source)?;

        let file_type = FileType::GumpartLegacyMul;
        LegacyMulFileConverter::from_uop(&source, &gump_mul, Some(&gump_idx), file_type)?;
        let records = mul_records(&gump_mul, Some(&gump_idx))?;
        assert_eq!(records[OLD_SLOT as usize], Some((0x0001_0002, payload[8..].to_vec())));

        LegacyMulFileConverter::to_uop(&gump_mul, Some(&gump_idx), &canonical, file_type, None)?;
        assert_eq!(payloads(&canonical)?, [(file_type.filename_hash(OLD_SLOT), payload.clone())].into());
        LegacyMulFileConverter::to_uop(&gump_mul, Some(&gump_idx), &repacked, file_type, Some(&template))?;
        assert_eq!(payloads(&repacked)?, [(OLD_HASH, payload)].into());
        std::fs::remove_dir_all(temp)?;
        Ok(())
    }

    #[test]
    fn multi_conversion_preserves_high_ids_flags_and_housing() -> color_eyre::eyre::Result<()> {
        use crate::classic::multi_write::MultiMulFile;
        use crate::enhanced::multis::{MultiCollection, MultiItem, MultiItemPart, housing_hash};
        use crate::uop_container::file::CompressionFlag as Flag;
        use crate::uop_container::package::NewEntryCompression;

        const NEW_CLIENT_MULTI: u32 = 9000;
        let temp = temp_dir("multi-roundtrip")?;
        let source = temp.join("source.uop");
        let packed = temp.join("packed.uop");
        let with_template = temp.join("with-template.uop");
        let mul = temp.join("multi.mul");
        let idx = temp.join("multiidx.mul");
        let housing = temp.join("housing.bin");
        let housing_bytes = [0u8; size_of::<u32>()];

        let original = MultiItem::new(NEW_CLIENT_MULTI, vec![MultiItemPart {
            item_id: 123, x: -2, y: 3, z: -260, not_drawn: false, flag2: 1, string_ids: vec![7],
        }]);
        let mut package = UopPackage::new_default();
        MultiCollection::from_items(vec![original.clone()])?.apply_to_package(&mut package)?;
        package.add_entry(housing_hash(), &housing_bytes, NewEntryCompression::Flag(Flag::Zlib))?;
        package.finalize_and_save(&source)?;

        multis::extract(&source, &mul, &idx, &housing)?;
        assert_eq!(std::fs::read(&housing)?, housing_bytes);
        let records = MultiMulFile::load(&temp)?.parts(NEW_CLIENT_MULTI as usize)?.unwrap();
        assert_eq!((records[0].part.z, records[0].part.flags, records[0].high_seas_field), (-260, 1, 1));

        multis::pack(&mul, &idx, &packed, &housing, None, None)?;
        let mut untagged = original.clone();
        untagged.parts[0].string_ids.clear();
        assert_eq!(MultiCollection::load(&packed)?.get(NEW_CLIENT_MULTI), Some(&untagged));
        assert_eq!(UopPackage::load(&packed)?.unpack_file_by_hash(housing_hash())?.unwrap(), housing_bytes);

        multis::pack(&mul, &idx, &with_template, &housing, None, Some(UopPackage::load(&source)?))?;
        assert_eq!(MultiCollection::load(&with_template)?.get(NEW_CLIENT_MULTI), Some(&original));
        assert_eq!(std::fs::read(&source)?, std::fs::read(&with_template)?);
        std::fs::remove_dir_all(temp)?;
        Ok(())
    }

    fn temp_dir(name: &str) -> io::Result<std::path::PathBuf> {
        let path = std::env::temp_dir().join(format!(
            "uocf-cli-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&path)?;
        Ok(path)
    }

    fn write_idx_entry(path: &std::path::Path, offset: i32, size: i32, extra: i32) -> io::Result<()> {
        let mut idx = BufWriter::new(File::create(path)?);
        idx.write_i32::<LittleEndian>(offset)?;
        idx.write_i32::<LittleEndian>(size)?;
        idx.write_i32::<LittleEndian>(extra)?;
        Ok(())
    }

    /// Every payload of an unpacked real package, by name hash (empty slots left out).
    fn payloads(path: &std::path::Path) -> io::Result<std::collections::BTreeMap<u64, Vec<u8>>> {
        let package = crate::uop_container::package::UopPackage::load(path)?;
        let hashes: Vec<u64> =
            package.iter_files().filter(|file| !file.is_empty_slot()).map(|file| file.filename_hash()).collect();
        hashes.into_iter().map(|hash| Ok((hash, package.unpack_file_by_hash(hash)?.unwrap_or_default()))).collect()
    }

    /// The records of a MUL and IDX pair by index: `(extra, payload)`, `None` for an empty slot. The MUL alone (a
    /// map) is one record.
    fn mul_records(mul: &std::path::Path, idx: Option<&std::path::Path>) -> io::Result<Vec<Option<(i32, Vec<u8>)>>> {
        const IDX_ENTRY_BYTES: usize = 12;
        const FIELD_BYTES: usize = 4;
        let data = std::fs::read(mul)?;
        let Some(idx) = idx else { return Ok(vec![Some((0, data))]) };
        let field = |entry: &[u8], index: usize| {
            i32::from_le_bytes(entry[index * FIELD_BYTES..(index + 1) * FIELD_BYTES].try_into().unwrap())
        };
        Ok(std::fs::read(idx)?
            .chunks_exact(IDX_ENTRY_BYTES)
            .map(|entry| {
                let (offset, size, extra) = (field(entry, 0), field(entry, 1), field(entry, 2));
                (offset >= 0 && size > 0).then(|| (extra, data[offset as usize..(offset + size) as usize].to_vec()))
            })
            .collect())
    }

    /// `mul-convert` on the real Classic packages: each is extracted to MUL (and IDX), packed back to a UOP holding
    /// the same payloads under the same names, and that UOP extracts to the same records (the MUL's record order
    /// follows the package's entry order, which the pack does not keep).
    #[test]
    #[ignore = "needs a real Classic client: set UO_CC_CLIENT_DIR and run with --ignored --release"]
    fn real_classic_packages_extract_and_pack_back_to_their_payloads() -> io::Result<()> {
        const CC_CLIENT_DIR_ENV: &str = "UO_CC_CLIENT_DIR";
        let dir = std::path::PathBuf::from(
            std::env::var_os(CC_CLIENT_DIR_ENV).unwrap_or_else(|| panic!("set {CC_CLIENT_DIR_ENV}")),
        );
        let cases = [
            ("artLegacyMUL.uop", FileType::ArtLegacyMul, true),
            ("gumpartLegacyMUL.uop", FileType::GumpartLegacyMul, true),
            ("soundLegacyMUL.uop", FileType::SoundLegacyMul, true),
        ];
        for (name, file_type, has_idx) in cases {
            let source = dir.join(name);
            let temp = temp_dir("real-repack")?;
            let (mul, idx) = (temp.join("out.mul"), temp.join("out.idx"));
            let (packed, mul_again, idx_again) = (temp.join("packed.uop"), temp.join("again.mul"), temp.join("again.idx"));
            let idx_arg = |path: &std::path::Path| has_idx.then(|| path.to_path_buf());
            LegacyMulFileConverter::from_uop(&source, &mul, idx_arg(&idx).as_deref(), file_type)?;
            LegacyMulFileConverter::to_uop(&mul, idx_arg(&idx).as_deref(), &packed, file_type, None)?;
            let (original, repacked) = (payloads(&source)?, payloads(&packed)?);
            let missing = original.keys().filter(|hash| !repacked.contains_key(hash)).count();
            let differing = original.iter().filter(|(hash, bytes)| repacked.get(hash).is_some_and(|other| other != *bytes)).count();
            let extra = repacked.len().saturating_sub(original.len() - missing);
            println!("{name}: {} entries; repacked {}, missing {missing}, differing {differing}, extra {extra}", original.len(), repacked.len());
            LegacyMulFileConverter::from_uop(&packed, &mul_again, idx_arg(&idx_again).as_deref(), file_type)?;
            let records = mul_records(&mul, idx_arg(&idx).as_deref())?;
            let same_records = records == mul_records(&mul_again, idx_arg(&idx_again).as_deref())?;
            let same_bytes = std::fs::read(&mul)? == std::fs::read(&mul_again)?;
            println!(
                "{name}: {} records extracted again identical {same_records} (MUL bytes identical {same_bytes})",
                records.iter().flatten().count()
            );
            std::fs::remove_dir_all(&temp)?;
            assert_eq!((missing, differing, extra), (0, 0, 0), "{name}: payloads");
            assert!(same_records, "{name}: the repacked package extracts differently");
        }
        Ok(())
    }

    fn assert_idx_entry(
        path: &std::path::Path,
        expected_offset: i32,
        expected_size: i32,
        expected_extra: i32,
    ) -> io::Result<()> {
        let mut idx = BufReader::new(File::open(path)?);
        assert_eq!(idx.read_i32::<LittleEndian>()?, expected_offset);
        assert_eq!(idx.read_i32::<LittleEndian>()?, expected_size);
        assert_eq!(idx.read_i32::<LittleEndian>()?, expected_extra);
        Ok(())
    }
}
