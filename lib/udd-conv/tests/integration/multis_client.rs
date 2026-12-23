//! The multi definitions `multis.uddp` packs, read from real clients: the counts of the reference release (the 2024
//! clients, as `uocf`'s `multi_collection_client_entries` counts them), the Classic and Enhanced `MultiCollection.uop`
//! agree, and a written package reads back the same. The Classic `multi.mul` is compared with the UOP and the multis
//! that differ are printed. Needs real clients: set `UO_CC_CLIENT_DIR` and `UO_EC_CLIENT_DIR`; the package goes to
//! `std::env::temp_dir()` (set `TMPDIR` to choose it) and is deleted afterwards.

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use udd_assets::multis::{MultisPackage, MultisSource};
use udd_conv::classic_patches::ClassicPatchOptions;
use udd_conv::multis::{
    convert_client_multis_to_multis_uddp, differing_multis, load_mul_multis, read_client_multis, MultisOptions,
};

const CC_CLIENT_DIR_ENV: &str = "UO_CC_CLIENT_DIR";
const EC_CLIENT_DIR_ENV: &str = "UO_EC_CLIENT_DIR";
const EXPECTED_MULTIS: usize = 862;
const EXPECTED_PARTS: usize = 178_808;
const EXPECTED_NOT_DRAWN_PARTS: usize = 4_026;
const EXPECTED_FLAG2_PARTS: usize = 1_359;
const EXPECTED_STRING_IDS: usize = 3_914;

fn client_dirs() -> Option<(PathBuf, PathBuf)> {
    let cc = std::env::var_os(CC_CLIENT_DIR_ENV).map(PathBuf::from);
    let ec = std::env::var_os(EC_CLIENT_DIR_ENV).map(PathBuf::from);
    if cc.is_none() || ec.is_none() {
        println!("set {CC_CLIENT_DIR_ENV} and {EC_CLIENT_DIR_ENV}; skipped");
    }
    cc.zip(ec)
}

#[test]
#[ignore = "needs real clients: set UO_CC_CLIENT_DIR and UO_EC_CLIENT_DIR, run with --ignored"]
fn classic_and_enhanced_multis_agree_and_pack_every_part() {
    let Some((cc_dir, ec_dir)) = client_dirs() else { return };
    let patches = ClassicPatchOptions::NONE;

    let classic = read_client_multis(Some(&cc_dir), None, &patches).expect("read the Classic multis");
    assert_eq!(classic.package.source(), MultisSource::ClassicUop, "the Classic UOP is read before multi.mul");
    let summary = classic.package.summary();
    assert_eq!(
        (summary.multis, summary.parts, summary.not_drawn_parts, summary.flag2_parts, summary.string_ids),
        (EXPECTED_MULTIS, EXPECTED_PARTS, EXPECTED_NOT_DRAWN_PARTS, EXPECTED_FLAG2_PARTS, EXPECTED_STRING_IDS)
    );
    println!("largest multi {:?}, farthest reach {:?}", summary.largest_multi, summary.farthest_reach);

    let enhanced = read_client_multis(None, Some(&ec_dir), &patches).expect("read the Enhanced multis");
    assert_eq!(enhanced.package.source(), MultisSource::EnhancedUop);
    assert_eq!(enhanced.package.definitions(), classic.package.definitions(), "the two UOP files hold the same multis");
    let both = read_client_multis(Some(&cc_dir), Some(&ec_dir), &patches).expect("read and compare both");
    assert!(both.compared_with.is_some());
    assert!(both.differing_multis.is_empty(), "{:?}", both.differing_multis);

    let mul = load_mul_multis(&cc_dir, &patches).expect("read the Classic multi.mul");
    let mul_differing = differing_multis(&mul, &classic.package);
    let has_parts =
        |package: &MultisPackage, multi_id: u32| package.get(multi_id).is_some_and(|multi| !multi.parts.is_empty());
    let only_in_uop = mul_differing.iter().filter(|&&multi_id| !has_parts(&mul, multi_id)).count();
    let only_in_mul = mul_differing.iter().filter(|&&multi_id| !has_parts(&classic.package, multi_id)).count();
    println!(
        "multi.mul: {} multis, {} parts; {} multis differ from the UOP ({only_in_uop} only in the UOP, {only_in_mul} \
         only in multi.mul): {mul_differing:?}",
        mul.summary().multis,
        mul.summary().parts,
        mul_differing.len()
    );

    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH).expect("system time is after unix epoch").as_nanos();
    let dir = std::env::temp_dir().join(format!("uddconv_multis_client_{timestamp}"));
    fs::create_dir_all(&dir).expect("create temp dir");
    let path = dir.join("multis.uddp");
    let report = convert_client_multis_to_multis_uddp(Some(&cc_dir), Some(&ec_dir), &path, &MultisOptions::default())
        .expect("pack multis.uddp");
    assert_eq!(report.summary, summary);
    assert_eq!(MultisPackage::load(&path).expect("read multis.uddp back"), classic.package);
    fs::remove_dir_all(&dir).ok();
}
