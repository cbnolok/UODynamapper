//! The z of the map package: a packed Classic map keeps the bytes of the packages before the 10-bit z, and its
//! `UMAP` record carries the z bounds of its land and statics.
//!
//! The ignored test reads installed packages packed before the z bounds and checks that they decode as before:
//! `UDD_PACKAGE_DIR=/home/claudio/test/uddp TMPDIR=<scratch> cargo test --release -p udd-conv --test integration
//! map_package_z:: -- --ignored --nocapture`.

use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use byteorder::{LittleEndian, WriteBytesExt};
use udd_assets::map_metadata::{decode_map_cell_z, decode_map_package_metadata, MapZBounds};
use udd_container::{DataType, UddpReader};
use udd_conv::cc_map::convert_map_mul_to_uddp_from_sources;

const PACKAGE_DIR_ENV: &str = "UDD_PACKAGE_DIR";
/// Tokuno (map4): 181x181 blocks, the smallest standard map a `map4.mul` length resolves to.
const TOKUNO_MAP_ID: u32 = 4;
const TOKUNO_BLOCKS: usize = 181 * 181;
const BLOCK_CELLS: usize = 64;
const BLOCK_HEADER_BYTES: usize = 4;
const INDEX_ENTRY_ABSENT: i32 = -1;
const STATIC_RECORD_BYTES: i32 = 7;
/// The land z of the first block's cells, then of every other cell.
const FIRST_BLOCK_LAND_Z: [i8; 3] = [i8::MIN, 0, 90];
const OTHER_LAND_Z: i8 = 5;
/// The one static, on the first block, above all land.
const STATIC_Z: i8 = i8::MAX;
const TEXEL_BYTES: usize = 4;
/// The bytes of a cell's `g` the packages stored before the z bounds: the i8 z plus 128 and a zero byte.
const OLD_Z_BIAS: u8 = 128;

fn temp_dir(test_name: &str) -> PathBuf {
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH).expect("system time is after unix epoch").as_nanos();
    std::env::temp_dir().join(format!("uddconv_{test_name}_{timestamp}"))
}

fn first_block_z(cell: usize) -> i8 {
    FIRST_BLOCK_LAND_Z[cell % FIRST_BLOCK_LAND_Z.len()]
}

#[test]
fn a_classic_map_packs_its_old_bytes_and_the_z_bounds_of_land_and_statics() {
    let dir = temp_dir("map_package_z");
    fs::create_dir_all(&dir).expect("create temp dir");

    let mut map = Vec::with_capacity(TOKUNO_BLOCKS * (BLOCK_HEADER_BYTES + BLOCK_CELLS * 3));
    for block in 0..TOKUNO_BLOCKS {
        map.extend_from_slice(&0u32.to_le_bytes());
        for cell in 0..BLOCK_CELLS {
            map.extend_from_slice(&(cell as u16 + 1).to_le_bytes());
            map.push(if block == 0 { first_block_z(cell) } else { OTHER_LAND_Z } as u8);
        }
    }
    fs::write(dir.join(format!("map{TOKUNO_MAP_ID}.mul")), map).expect("write map");

    let mut staidx = Vec::new();
    staidx.write_i32::<LittleEndian>(0).unwrap();
    staidx.write_i32::<LittleEndian>(STATIC_RECORD_BYTES).unwrap();
    staidx.write_i32::<LittleEndian>(0).unwrap();
    for _ in 1..TOKUNO_BLOCKS {
        for _ in 0..3 {
            staidx.write_i32::<LittleEndian>(INDEX_ENTRY_ABSENT).unwrap();
        }
    }
    fs::write(dir.join(format!("staidx{TOKUNO_MAP_ID}.mul")), staidx).expect("write staidx");
    let mut statics = Vec::new();
    statics.write_u16::<LittleEndian>(0x0E75).unwrap();
    statics.extend_from_slice(&[1, 2, STATIC_Z as u8]);
    statics.write_u16::<LittleEndian>(0).unwrap();
    fs::write(dir.join(format!("statics{TOKUNO_MAP_ID}.mul")), statics).expect("write statics");

    let output = dir.join(format!("map{TOKUNO_MAP_ID}.uddp"));
    let summary = convert_map_mul_to_uddp_from_sources(
        std::slice::from_ref(&dir),
        &output,
        TOKUNO_MAP_ID,
        udd_conv::classic_sources::SourceFormatPreference::Mul,
    )
    .expect("pack map");

    let package = UddpReader::open(fs::read(&output).expect("read map package")).expect("open map package");
    let metadata = decode_map_package_metadata(&package.read_file_by_dense_id(summary.chunk_count).unwrap()).unwrap();
    assert_eq!(metadata.z_bounds(), MapZBounds { min: i16::from(i8::MIN), max: i16::from(STATIC_Z) });

    // Chunk 0 holds block 0 at its top left: 32 texels a row.
    let chunk = package.read_file_by_dense_id(0).unwrap();
    for cell in 0..BLOCK_CELLS {
        let texel = ((cell / 8) * 32 + cell % 8) * TEXEL_BYTES;
        let z = first_block_z(cell);
        assert_eq!(&chunk[texel + 2..texel + 4], &[(z as u8).wrapping_add(OLD_Z_BIAS), 0], "cell {cell}");
    }

    let _ = fs::remove_dir_all(dir);
}

/// Every cell of an installed map package decodes to the z the reader before the 10-bit z gave, and a record without
/// the z bounds declares the client files' range.
#[test]
#[ignore = "needs installed packages: set UDD_PACKAGE_DIR and run with --ignored --release"]
fn installed_map_packages_decode_as_before() {
    let dir = PathBuf::from(std::env::var(PACKAGE_DIR_ENV).expect("UDD_PACKAGE_DIR"));
    let mut checked = 0;
    for map_id in 0..u32::from(u8::MAX) {
        let path = dir.join(format!("map{map_id}.uddp"));
        if !path.exists() {
            continue;
        }
        let package = UddpReader::load(&path).expect("open map package");
        let last = package.header().file_count - 1;
        let metadata = decode_map_package_metadata(&package.read_file_by_dense_id(last).unwrap()).unwrap();
        let mut cells = 0u64;
        for id in 0..last {
            assert_ne!(package.find_by_dense_id(id).unwrap().data_type, DataType::Metadata as u8);
            for texel in package.read_file_by_dense_id(id).unwrap().chunks_exact(TEXEL_BYTES) {
                let g = u16::from_le_bytes([texel[2], texel[3]]);
                let before = i16::from(texel[2].wrapping_sub(OLD_Z_BIAS) as i8);
                assert_eq!(decode_map_cell_z(g), Ok(before), "map{map_id} chunk {id}: g {g:#06x}");
                assert!(before >= metadata.min_z && before <= metadata.max_z, "map{map_id} chunk {id}: z {before}");
                cells += 1;
            }
        }
        println!("map{map_id}.uddp: {cells} cells decode as before; z bounds {}..={}", metadata.min_z, metadata.max_z);
        checked += 1;
    }
    assert!(checked > 0, "no map packages in {}", dir.display());
}
