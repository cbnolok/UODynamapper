use uocf::uop_container::data_block_header::{DataBlockHeader, DataBlockHeaderRecord};
use uocf::uop_container::file::CompressionFlag;
use uocf::uop_container::hash::{hash_data_block, hash_file_name_single};
use uocf::uop_container::package::{FileReplacement, LoadMode, UopPackage};
use flate2::Compression;
use std::io::Write;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_uop_path(test_name: &str) -> PathBuf {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system time is after unix epoch")
        .as_nanos();
    std::env::temp_dir().join(format!("uocf_{test_name}_{timestamp}.uop"))
}

#[test]
fn package_roundtrip_preserves_raw_and_zlib_entries() {
    let path = temp_uop_path("uop_roundtrip");

    let mut package = UopPackage::new_default();
    package
        .add_file_from_memory(
            b"metadata payload",
            "build/metadata/00000000.bin",
            CompressionFlag::Zlib,
        )
        .expect("add compressed entry");
    package
        .add_file_from_memory(
            b"raw texture bytes",
            "build/textures/00000000.dds",
            CompressionFlag::None,
        )
        .expect("add raw entry");
    package.finalize_and_save(&path).expect("save package");

    let loaded = UopPackage::load(&path).expect("load package");
    let metadata_hash = hash_file_name_single("build/metadata/00000000.bin");
    let texture_hash = hash_file_name_single("build/textures/00000000.dds");

    assert_eq!(loaded.file_count(), 2);
    assert_eq!(loaded.iter_files().count(), 2);
    assert_eq!(loaded.files_by_hash().len(), 2);
    assert_eq!(
        loaded
            .get_file_by_hash(metadata_hash)
            .expect("metadata entry")
            .unpack()
            .expect("metadata payload"),
        b"metadata payload"
    );
    assert_eq!(
        loaded
            .get_file_by_hash(texture_hash)
            .expect("texture entry")
            .unpack()
            .expect("texture payload"),
        b"raw texture bytes"
    );

    let _ = fs::remove_file(path);
}

#[test]
fn package_roundtrip_supports_multiple_blocks() {
    let path = temp_uop_path("uop_multiblock");

    let mut package = UopPackage::new(5, 1).expect("small block package");
    package
        .add_file_from_memory(b"first", "build/block/00000000.bin", CompressionFlag::None)
        .expect("add first entry");
    package
        .add_file_from_memory(b"second", "build/block/00000001.bin", CompressionFlag::Zlib)
        .expect("add second entry");
    package.finalize_and_save(&path).expect("save package");

    let loaded = UopPackage::load(&path).expect("load package");
    let first_hash = hash_file_name_single("build/block/00000000.bin");
    let second_hash = hash_file_name_single("build/block/00000001.bin");

    assert_eq!(loaded.blocks().len(), 2);
    assert_eq!(loaded.file_count(), 2);
    assert_eq!(
        loaded
            .get_file_by_hash(first_hash)
            .expect("first file")
            .unpack()
            .expect("first payload"),
        b"first"
    );
    assert_eq!(
        loaded
            .get_file_by_hash(second_hash)
            .expect("second file")
            .unpack()
            .expect("second payload"),
        b"second"
    );

    let _ = fs::remove_file(path);
}

#[test]
fn package_load_mode_can_defer_payload_loading() {
    let path = temp_uop_path("uop_lazy_load");

    let mut package = UopPackage::new_default();
    package
        .add_file_from_memory(b"lazy payload", "build/lazy.bin", CompressionFlag::Zlib)
        .expect("add lazy entry");
    package.finalize_and_save(&path).expect("save package");

    let file_hash = hash_file_name_single("build/lazy.bin");
    let mut loaded = UopPackage::load_with_mode(&path, LoadMode::Lazy).expect("load package lazily");

    assert_eq!(loaded.load_mode(), LoadMode::Lazy);
    assert_eq!(loaded.files_by_hash().len(), 1);
    assert!(loaded
        .get_file_by_hash(file_hash)
        .expect("lazy file metadata")
        .data()
        .is_none());

    loaded
        .ensure_file_data_loaded_by_hash(file_hash)
        .expect("materialize payload");
    assert!(loaded
        .files_by_hash()
        .get(&file_hash)
        .expect("indexed lazy file after load")
        .data()
        .is_some());
    assert_eq!(
        loaded
            .get_file_by_hash(file_hash)
            .expect("lazy file after load")
            .unpack()
            .expect("lazy payload"),
        b"lazy payload"
    );

    let _ = fs::remove_file(path);
}

#[test]
fn package_lazy_unpack_reads_one_payload_without_materializing_entry() {
    let path = temp_uop_path("uop_lazy_unpack_one");

    let mut package = UopPackage::new_default();
    package
        .add_file_from_memory(b"selected payload", "build/selected.bin", CompressionFlag::Zlib)
        .expect("add selected entry");
    package.finalize_and_save(&path).expect("save package");

    let file_hash = hash_file_name_single("build/selected.bin");
    let loaded = UopPackage::load_with_mode(&path, LoadMode::Lazy).expect("load package lazily");

    assert_eq!(
        loaded
            .unpack_file_by_hash(file_hash)
            .expect("unpack selected entry")
            .expect("selected entry"),
        b"selected payload"
    );
    assert!(loaded
        .get_file_by_hash(file_hash)
        .expect("lazy file metadata")
        .data()
        .is_none());

    let _ = fs::remove_file(path);
}

#[test]
fn package_lazy_unpack_arc_reads_one_raw_payload_without_materializing_entry() {
    let path = temp_uop_path("uop_lazy_unpack_arc_one");

    let mut package = UopPackage::new_default();
    package
        .add_file_from_memory(b"raw texture bytes", "build/raw.dds", CompressionFlag::None)
        .expect("add raw entry");
    package.finalize_and_save(&path).expect("save package");

    let file_hash = hash_file_name_single("build/raw.dds");
    let loaded = UopPackage::load_with_mode(&path, LoadMode::Lazy).expect("load package lazily");

    let data = loaded
        .unpack_file_arc_by_hash(file_hash)
        .expect("unpack selected raw entry")
        .expect("selected raw entry");
    assert_eq!(&*data, b"raw texture bytes");
    assert!(loaded
        .get_file_by_hash(file_hash)
        .expect("lazy file metadata")
        .data()
        .is_none());

    let _ = fs::remove_file(path);
}

#[test]
fn unpack_arc_shares_loaded_uncompressed_payload() {
    let mut package = UopPackage::new_default();
    package
        .add_file_from_memory(b"raw texture bytes", "build/raw.dds", CompressionFlag::None)
        .expect("add raw entry");

    let file_hash = hash_file_name_single("build/raw.dds");
    let file = package
        .get_file_by_hash(file_hash)
        .expect("raw entry");
    let stored = Arc::clone(file.data().expect("stored raw payload"));
    let unpacked = file.unpack_arc().expect("unpack raw payload");

    assert!(Arc::ptr_eq(&stored, &unpacked));
}

#[test]
fn package_recompress_preserves_mythic_and_zlib_bwt_entries() {
    let path = temp_uop_path("uop_recompress_codecs");

    let mut package = UopPackage::new_default();
    package
        .add_file_from_memory(
            b"mythic payload",
            "build/codecs/00000000.bin",
            CompressionFlag::Mythic,
        )
        .expect("add mythic entry");
    package
        .add_file_from_memory(
            b"zlib bwt payload",
            "build/codecs/00000001.bin",
            CompressionFlag::ZlibBwt,
        )
        .expect("add zlib+bwt entry");

    package
        .recompress(Compression::default())
        .expect("recompress package");
    package.finalize_and_save(&path).expect("save package");

    let loaded = UopPackage::load(&path).expect("load package");
    let mythic_hash = hash_file_name_single("build/codecs/00000000.bin");
    let zlib_bwt_hash = hash_file_name_single("build/codecs/00000001.bin");

    assert_eq!(
        loaded
            .get_file_by_hash(mythic_hash)
            .expect("mythic entry")
            .compression(),
        CompressionFlag::Mythic
    );
    assert_eq!(
        loaded
            .get_file_by_hash(mythic_hash)
            .expect("mythic payload")
            .unpack()
            .expect("decode mythic payload"),
        b"mythic payload"
    );
    assert_eq!(
        loaded
            .get_file_by_hash(zlib_bwt_hash)
            .expect("zlib+bwt entry")
            .compression(),
        CompressionFlag::ZlibBwt
    );
    assert_eq!(
        loaded
            .get_file_by_hash(zlib_bwt_hash)
            .expect("zlib+bwt payload")
            .unpack()
            .expect("decode zlib+bwt payload"),
        b"zlib bwt payload"
    );

    let _ = fs::remove_file(path);
}

#[test]
fn resaving_preserves_data_block_headers() {
    // Client packages store a 12-byte header (u16 3, u16 8, u64 FILETIME) before each payload.
    const HEADER: [u8; 12] = [3, 0, 8, 0, 1, 2, 3, 4, 5, 6, 7, 8];
    const WITH_HEADER: &str = "build/header/00000000.bin";
    const WITHOUT_HEADER: &str = "build/header/00000001.bin";
    let first = temp_uop_path("uop_header_first");
    let second = temp_uop_path("uop_header_second");

    let mut package = UopPackage::new_default();
    package
        .add_file_from_memory(b"payload with header", WITH_HEADER, CompressionFlag::Zlib)
        .expect("add entry with header");
    package
        .add_file_from_memory(b"payload without header", WITHOUT_HEADER, CompressionFlag::None)
        .expect("add entry without header");
    package
        .get_file_by_hash_mut(hash_file_name_single(WITH_HEADER))
        .expect("entry with header")
        .set_data_block_header(Arc::from(HEADER.as_slice()));
    package.finalize_and_save(&first).expect("save package");

    for mode in [LoadMode::Eager, LoadMode::Lazy] {
        let mut loaded = UopPackage::load_with_mode(&first, mode).expect("load package");
        loaded.finalize_and_save(&second).expect("save the loaded package");

        let resaved = UopPackage::load(&second).expect("load the saved package");
        let file = resaved.get_file_by_name(WITH_HEADER).expect("entry with header");
        assert_eq!(file.data_block_length() as usize, HEADER.len(), "{mode:?}");
        assert_eq!(file.data_block_header().map(|header| &header[..]), Some(&HEADER[..]), "{mode:?}");
        assert_eq!(file.unpack().expect("payload with header"), b"payload with header", "{mode:?}");
        let file = resaved.get_file_by_name(WITHOUT_HEADER).expect("entry without header");
        assert_eq!(file.data_block_header(), None, "{mode:?}");
        assert_eq!(file.unpack().expect("payload without header"), b"payload without header", "{mode:?}");
    }

    let _ = fs::remove_file(first);
    let _ = fs::remove_file(second);
}

#[test]
fn replacing_a_payload_stamps_a_fresh_header_and_recompressing_keeps_it() {
    // Client packages store a 12-byte header (u16 3, u16 8, u64 FILETIME) before each payload.
    const HEADER: [u8; 12] = [3, 0, 8, 0, 1, 2, 3, 4, 5, 6, 7, 8];
    const EDIT_FILETIME: u64 = 0x01db_2a3b_4c5d_6e7f;
    const REPLACED: &str = "build/replace/00000000.bin";
    const UNCHANGED: &str = "build/replace/00000001.bin";

    let mut package = UopPackage::new_default();
    for path in [REPLACED, UNCHANGED] {
        package
            .add_file_from_memory(b"old payload", path, CompressionFlag::Zlib)
            .expect("add entry");
        let file = package.get_file_by_hash_mut(hash_file_name_single(path)).expect("entry");
        file.set_data_block_header(Arc::from(HEADER.as_slice()));
        file.set_data_block_hash(hash_data_block(&HEADER).expect("hash header"));
    }
    package.set_edit_filetime(Some(EDIT_FILETIME));

    let replaced = hash_file_name_single(REPLACED);
    let unchanged = hash_file_name_single(UNCHANGED);
    assert_eq!(
        package.replace_file(replaced, b"new payload", CompressionFlag::Zlib).expect("replace"),
        FileReplacement::Replaced
    );
    assert_eq!(
        package.replace_file(unchanged, b"old payload", CompressionFlag::Zlib).expect("replace"),
        FileReplacement::Unchanged
    );
    assert!(package.replace_file(hash_file_name_single("build/missing.bin"), b"", CompressionFlag::Zlib).is_err());

    let file = package.get_file_by_hash(replaced).expect("replaced entry");
    let header = DataBlockHeader::parse(file.data_block_header().expect("header")).expect("parse header");
    assert_eq!(header.records(), &[DataBlockHeaderRecord::Timestamp(EDIT_FILETIME)]);
    assert_eq!(file.data_block_hash(), hash_data_block(&header.to_bytes()).expect("hash header"));
    assert_eq!(file.unpack().expect("payload"), b"new payload");
    let file = package.get_file_by_hash(unchanged).expect("unchanged entry");
    assert_eq!(file.data_block_header().map(|header| &header[..]), Some(&HEADER[..]));

    let before: Vec<_> =
        package.iter_files().map(|file| (file.data_block_header().cloned(), file.data_block_hash())).collect();
    package.recompress(Compression::default()).expect("recompress package");
    let after: Vec<_> =
        package.iter_files().map(|file| (file.data_block_header().cloned(), file.data_block_hash())).collect();
    assert_eq!(after, before, "recompressing keeps every header and hash");
}

#[test]
fn get_file_by_hash_returns_none_for_missing_entry() {
    let mut package = UopPackage::new_default();
    package
        .add_file_from_memory(b"known", "build/known.bin", CompressionFlag::None)
        .expect("add known entry");

    assert!(package
        .get_file_by_hash(hash_file_name_single("build/missing.bin"))
        .is_none());
}

#[test]
fn get_file_by_name_batch_returns_first_matching_candidate() {
    let mut package = UopPackage::new_default();
    package
        .add_file_from_memory(b"second", "build/candidates/00000002.bin", CompressionFlag::None)
        .expect("add second candidate");
    package
        .add_file_from_memory(b"third", "build/candidates/00000003.bin", CompressionFlag::None)
        .expect("add third candidate");

    let candidates = [
        "build/candidates/00000000.bin",
        "build/candidates/00000001.bin",
        "build/candidates/00000002.bin",
        "build/candidates/00000003.bin",
    ];
    let mut scratch_hashes = Vec::new();
    let (index, hash, file) = package
        .get_file_by_name_batch(&candidates, &mut scratch_hashes)
        .expect("find first matching candidate");

    assert_eq!(index, 2);
    assert_eq!(hash, hash_file_name_single(candidates[2]));
    assert_eq!(scratch_hashes.len(), candidates.len());
    assert_eq!(
        file.unpack().expect("unpack matched candidate"),
        b"second"
    );
}

#[test]
fn load_rejects_invalid_magic() {
    let path = temp_uop_path("uop_invalid_magic");
    let mut file = fs::File::create(&path).expect("create temp file");
    file.write_all(b"NOPE").expect("write bad magic");
    file.flush().expect("flush bad file");

    let error = UopPackage::load(&path)
        .err()
        .expect("invalid magic must fail");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);

    let _ = fs::remove_file(path);
}

/// A damaged package is refused, without hanging or allocating what a damaged count or size asks for: a block that
/// points back at itself or past the end of the file, a block table longer than the file, an entry stored past it.
#[test]
fn load_rejects_damaged_block_chains_and_tables() {
    /// The header field holding the first block's address.
    const START_ADDRESS_FIELD: usize = 12;
    /// A block's fields: its entry count, then the next block's address; then its entry records.
    const NEXT_BLOCK_FIELD: usize = 4;
    const ENTRY_RECORDS: usize = 12;
    /// An entry record's compressed size.
    const COMPRESSED_SIZE_FIELD: usize = 12;
    const PAST_THE_END: u64 = 1 << 40;

    let source = temp_uop_path("uop_damaged_source");
    let mut package = UopPackage::new(5, 1).expect("small block package");
    package.add_file_from_memory(b"first", "build/block/00000000.bin", CompressionFlag::None).expect("add first entry");
    package.add_file_from_memory(b"second", "build/block/00000001.bin", CompressionFlag::None).expect("add second entry");
    package.finalize_and_save(&source).expect("save package");
    let bytes = fs::read(&source).expect("read package");
    let field = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
    let first_block = field(START_ADDRESS_FIELD) as usize;

    let damage: [(&str, Box<dyn Fn(&mut Vec<u8>)>); 4] = [
        ("loops back", Box::new(|bytes| {
            let at = first_block + NEXT_BLOCK_FIELD;
            bytes[at..at + 8].copy_from_slice(&(first_block as u64).to_le_bytes());
        })),
        ("points at", Box::new(|bytes| {
            let at = first_block + NEXT_BLOCK_FIELD;
            bytes[at..at + 8].copy_from_slice(&PAST_THE_END.to_le_bytes());
        })),
        ("of 4294967295 entries", Box::new(|bytes| {
            bytes[first_block..first_block + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        })),
        ("bytes at", Box::new(|bytes| {
            let at = first_block + ENTRY_RECORDS + COMPRESSED_SIZE_FIELD;
            bytes[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        })),
    ];
    for (message, damage) in damage {
        let path = temp_uop_path("uop_damaged");
        let mut damaged = bytes.clone();
        damage(&mut damaged);
        fs::write(&path, damaged).expect("write damaged copy");
        for mode in [LoadMode::Lazy, LoadMode::Eager] {
            let error = UopPackage::load_with_mode(&path, mode).err().expect("a damaged package must fail");
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidData, "{error}");
            assert!(error.to_string().contains(message), "{message}: {error}");
        }
        let _ = fs::remove_file(path);
    }
    let _ = fs::remove_file(source);
}
