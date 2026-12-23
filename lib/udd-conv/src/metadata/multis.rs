//! `multis.uddp` from the client files: the multi definitions of one source, every field kept
//! ([`udd_assets::multis`]).
//!
//! The source is the one ClassicUO reads in a UOP install: the Classic client's `MultiCollection.uop`, else its
//! `multi.mul` (patched by `verdata.mul` when asked; the UOP has no patches). The Enhanced client's
//! `MultiCollection.uop` is read only when no Classic folder is given. With both folders, the Enhanced file is read
//! too and compared with the Classic source: each multi that differs is warned of once, and the Classic one is packed.

use std::path::{Path, PathBuf};

use color_eyre::eyre::{self, WrapErr};
use log::{info, warn};
use udd_assets::multis::{
    MultiDefinition, MultiDefinitionPart, MultisPackage, MultisSummary, MULTIS_MANIFEST_ENTRY_PATH,
    MULTI_PART_VISIBLE_FLAG,
};
pub use udd_assets::multis::{MultisSource, MULTIS_FILE_NAME};
use udd_container::{AddFileRequest, CompressionFlag, DataType, LookupMode, UddpBuilder};
use uocf::classic::multi::MultiMap;
use uocf::classic::multi_write::{MultiPartRecord, MULTI_DATA_FILE};
use uocf::enhanced::multis::{MultiCollection, MultiItem, MultiItemPart, MULTI_COLLECTION_UOP_NAME};
use uocf::utils::path::find_file_ignoring_case;

use crate::classic_patches::{load_verdata_if_enabled, ClassicPatchOptions};
use crate::package_progress::build_and_write_package;

pub struct MultisOptions {
    pub compression: CompressionFlag,
    pub classic_patches: ClassicPatchOptions,
}

impl Default for MultisOptions {
    fn default() -> Self {
        Self { compression: CompressionFlag::ZstdNoDict, classic_patches: ClassicPatchOptions::NONE }
    }
}

/// The definitions read for a package, and how they compare with the Enhanced client's.
pub struct ClientMultis {
    pub package: MultisPackage,
    pub source_path: PathBuf,
    /// The Enhanced `MultiCollection.uop` compared with the Classic source, when both folders were given.
    pub compared_with: Option<PathBuf>,
    /// The multis whose Classic and Enhanced definitions differ ([`differing_multis`]).
    pub differing_multis: Vec<u32>,
}

/// What [`convert_client_multis_to_multis_uddp`] packed.
pub struct MultisPackReport {
    pub source: MultisSource,
    pub source_path: PathBuf,
    pub summary: MultisSummary,
    pub compared_with: Option<PathBuf>,
    pub differing_multis: Vec<u32>,
}

/// Packs the multi definitions of `cc_path` (else of `ec_path`) into `out_file`, as one
/// [`MULTIS_MANIFEST_ENTRY_PATH`] entry.
pub fn convert_client_multis_to_multis_uddp(
    cc_path: Option<&Path>,
    ec_path: Option<&Path>,
    out_file: &Path,
    options: &MultisOptions,
) -> eyre::Result<MultisPackReport> {
    info!("Converting multis to {}", out_file.display());
    let multis = read_client_multis(cc_path, ec_path, &options.classic_patches)?;
    let summary = multis.package.summary();
    info!(
        "Packing {} multis, {} parts ({} not drawn) from {}",
        summary.multis,
        summary.parts,
        summary.not_drawn_parts,
        multis.source_path.display()
    );

    let manifest = multis.package.to_manifest_bytes();
    let mut package = UddpBuilder::new(LookupMode::VirtualPathHash);
    package.add_file(AddFileRequest {
        data_type: DataType::Multi as u8,
        compression: options.compression,
        width: 0,
        height: 0,
        virtual_path: Some(MULTIS_MANIFEST_ENTRY_PATH),
        path_hash64: None,
        id: None,
        data: &manifest,
    })?;
    build_and_write_package(package, out_file)?;

    Ok(MultisPackReport {
        source: multis.package.source(),
        source_path: multis.source_path,
        summary,
        compared_with: multis.compared_with,
        differing_multis: multis.differing_multis,
    })
}

/// Reads the definitions [`convert_client_multis_to_multis_uddp`] packs, and compares them with the Enhanced
/// client's when both folders are given, warning once for each multi that differs.
pub fn read_client_multis(
    cc_path: Option<&Path>,
    ec_path: Option<&Path>,
    classic_patches: &ClassicPatchOptions,
) -> eyre::Result<ClientMultis> {
    let (source, source_path) = multis_source(cc_path, ec_path)?;
    let package = match (source, cc_path) {
        (MultisSource::ClassicMul, Some(cc_path)) => load_mul_multis(cc_path, classic_patches).wrap_err_with(|| {
            format!("{} has no {MULTI_COLLECTION_UOP_NAME}, and its {MULTI_DATA_FILE} does not read", cc_path.display())
        })?,
        _ => {
            if source == MultisSource::ClassicUop && classic_patches.verdata {
                info!("verdata.mul patches {MULTI_DATA_FILE} only: {} is read as it is", source_path.display());
            }
            load_uop_multis(&source_path, source)?
        }
    };

    let enhanced = cc_path.and(ec_path).and_then(|ec_path| {
        let found = find_file_ignoring_case(ec_path, MULTI_COLLECTION_UOP_NAME);
        if found.is_none() {
            warn!("no {MULTI_COLLECTION_UOP_NAME} in {}: the multis are not compared", ec_path.display());
        }
        found
    });
    let Some(enhanced_path) = enhanced else {
        return Ok(ClientMultis { package, source_path, compared_with: None, differing_multis: Vec::new() });
    };

    let enhanced = load_uop_multis(&enhanced_path, MultisSource::EnhancedUop)?;
    let differing = differing_multis(&package, &enhanced);
    for &multi_id in &differing {
        let part_count = |package: &MultisPackage| package.get(multi_id).map_or(0, |definition| definition.parts.len());
        warn!(
            "multi {multi_id}: the {} ({} parts) and the {} ({} parts) differ; the {} is packed",
            package.source().label(),
            part_count(&package),
            enhanced.source().label(),
            part_count(&enhanced),
            package.source().label()
        );
    }
    info!("Compared with {}: {} of the multis differ", enhanced_path.display(), differing.len());
    Ok(ClientMultis { package, source_path, compared_with: Some(enhanced_path), differing_multis: differing })
}

/// The file [`read_client_multis`] reads the definitions from: the Classic `MultiCollection.uop`, else the Classic
/// `multi.mul` (which may be missing too), and only without a Classic folder the Enhanced `MultiCollection.uop`.
pub fn multis_source(cc_path: Option<&Path>, ec_path: Option<&Path>) -> eyre::Result<(MultisSource, PathBuf)> {
    if let Some(cc_path) = cc_path {
        return Ok(match find_file_ignoring_case(cc_path, MULTI_COLLECTION_UOP_NAME) {
            Some(uop) => (MultisSource::ClassicUop, uop),
            None => (MultisSource::ClassicMul, cc_path.join(MULTI_DATA_FILE)),
        });
    }
    let ec_path = ec_path.ok_or_else(|| eyre::eyre!("multis need a Classic or an Enhanced client folder"))?;
    let uop = find_file_ignoring_case(ec_path, MULTI_COLLECTION_UOP_NAME)
        .ok_or_else(|| eyre::eyre!("no {MULTI_COLLECTION_UOP_NAME} in {}", ec_path.display()))?;
    Ok((MultisSource::EnhancedUop, uop))
}

/// The multis of a `MultiCollection.uop` in the Enhanced layout, which the Classic client's shares; a multi without
/// parts is kept.
pub fn load_uop_multis(path: &Path, source: MultisSource) -> eyre::Result<MultisPackage> {
    let collection = MultiCollection::load(path).wrap_err_with(|| format!("read {}", path.display()))?;
    MultisPackage::new(source, collection.items.iter().map(uop_definition).collect())
}

/// The multis of the Classic `multi.mul` in `cc_path`, patched by its `verdata.mul` when asked; an absent or empty
/// multi is left out.
pub fn load_mul_multis(cc_path: &Path, classic_patches: &ClassicPatchOptions) -> eyre::Result<MultisPackage> {
    let mut multis = MultiMap::load(cc_path)?;
    if let Some(verdata) = load_verdata_if_enabled(&[cc_path.to_path_buf()], classic_patches)? {
        multis = multis.with_verdata(verdata);
    }
    let definitions = multis
        .load_all_records()?
        .into_iter()
        .enumerate()
        .filter(|(_, records)| !records.is_empty())
        .map(|(multi_id, records)| mul_definition(multi_id as u32, &records))
        .collect();
    MultisPackage::new(MultisSource::ClassicMul, definitions)
}

fn uop_definition(item: &MultiItem) -> MultiDefinition {
    MultiDefinition { multi_id: item.id, parts: item.parts.iter().map(uop_part).collect() }
}

/// A UOP part with the `multi.mul` flags `mul-convert` gives it: [`MULTI_PART_VISIBLE_FLAG`] unless `not_drawn`.
fn uop_part(part: &MultiItemPart) -> MultiDefinitionPart {
    MultiDefinitionPart {
        item_id: part.item_id,
        x: part.x,
        y: part.y,
        z: part.z,
        flags: if part.not_drawn { 0 } else { MULTI_PART_VISIBLE_FLAG },
        flag2: u32::from(part.flag2),
        string_ids: part.string_ids.clone(),
    }
}

fn mul_definition(multi_id: u32, records: &[MultiPartRecord]) -> MultiDefinition {
    let parts = records
        .iter()
        .map(|record| MultiDefinitionPart {
            item_id: record.part.item_id,
            x: record.part.x,
            y: record.part.y,
            z: record.part.z,
            flags: record.part.flags,
            flag2: record.high_seas_field,
            string_ids: Vec::new(),
        })
        .collect();
    MultiDefinition { multi_id, parts }
}

/// The multis whose parts differ between `a` and `b`, by ascending id, in the fields both sources hold: item id,
/// offsets, z, drawn or not, `flag2`, and the string ids when both are UOP files. A multi only one of them lists
/// counts as one without parts.
pub fn differing_multis(a: &MultisPackage, b: &MultisPackage) -> Vec<u32> {
    let compare_strings = a.source().is_uop() && b.source().is_uop();
    let same_part = |left: &MultiDefinitionPart, right: &MultiDefinitionPart| {
        (left.item_id, left.x, left.y, left.z, left.is_drawn(), left.flag2)
            == (right.item_id, right.x, right.y, right.z, right.is_drawn(), right.flag2)
            && (!compare_strings || left.string_ids == right.string_ids)
    };
    let mut ids: Vec<u32> =
        a.definitions().iter().chain(b.definitions()).map(|definition| definition.multi_id).collect();
    ids.sort_unstable();
    ids.dedup();
    ids.into_iter()
        .filter(|&multi_id| {
            let (left, right) = (listed_parts(a, multi_id), listed_parts(b, multi_id));
            left.len() != right.len() || left.iter().zip(right).any(|(left, right)| !same_part(left, right))
        })
        .collect()
}

/// The parts of `multi_id`; none for a multi `package` does not list.
fn listed_parts(package: &MultisPackage, multi_id: u32) -> &[MultiDefinitionPart] {
    package.get(multi_id).map_or(&[], |definition| &definition.parts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use uocf::classic::multi::MultiPart;

    const HIGH_SEAS_FIELD: u32 = 1;
    const STRING_ID: u32 = 42;

    fn uop_item(id: u32, not_drawn: bool, flag2: u8, string_ids: Vec<u32>) -> MultiItem {
        MultiItem::new(id, vec![MultiItemPart { item_id: 0x0064, x: -2, y: 3, z: 7, not_drawn, flag2, string_ids }])
    }

    fn package(source: MultisSource, definitions: Vec<MultiDefinition>) -> MultisPackage {
        MultisPackage::new(source, definitions).unwrap()
    }

    #[test]
    fn uop_parts_keep_not_drawn_flag2_and_string_ids() {
        let drawn = uop_definition(&uop_item(5, false, 1, vec![STRING_ID]));
        let hidden = uop_definition(&uop_item(6, true, 0, Vec::new()));
        assert_eq!(drawn.multi_id, 5);
        assert_eq!(
            drawn.parts,
            [MultiDefinitionPart {
                item_id: 0x0064,
                x: -2,
                y: 3,
                z: 7,
                flags: MULTI_PART_VISIBLE_FLAG,
                flag2: 1,
                string_ids: vec![STRING_ID]
            }]
        );
        assert!(drawn.parts[0].is_drawn());
        assert!(!hidden.parts[0].is_drawn());
    }

    #[test]
    fn mul_records_keep_flags_and_the_high_seas_field() {
        let flags = 0x0100 | MULTI_PART_VISIBLE_FLAG;
        let record = MultiPartRecord {
            part: MultiPart { item_id: 0x3FFF, x: 1, y: -1, z: -8, flags },
            high_seas_field: HIGH_SEAS_FIELD,
        };
        let definition = mul_definition(3, &[record]);
        assert_eq!((definition.parts[0].flags, definition.parts[0].flag2), (flags, HIGH_SEAS_FIELD));
        assert!(definition.parts[0].string_ids.is_empty());
    }

    #[test]
    fn differing_multis_compares_the_fields_both_sources_hold() {
        let uop = |items: Vec<MultiItem>| package(MultisSource::ClassicUop, items.iter().map(uop_definition).collect());
        let tagged = || uop_item(1, false, 1, vec![STRING_ID]);
        let enhanced = package(MultisSource::EnhancedUop, vec![uop_definition(&tagged())]);

        assert!(differing_multis(&uop(vec![tagged()]), &enhanced).is_empty());
        assert_eq!(differing_multis(&uop(vec![uop_item(1, false, 1, Vec::new())]), &enhanced), [1]);
        assert_eq!(differing_multis(&uop(vec![uop_item(1, true, 1, vec![STRING_ID])]), &enhanced), [1]);
        assert_eq!(differing_multis(&uop(vec![tagged(), uop_item(4, false, 0, Vec::new())]), &enhanced), [4]);
        // A multi listed without parts is the same as one not listed.
        assert!(differing_multis(&uop(vec![tagged(), MultiItem::new(9, Vec::new())]), &enhanced).is_empty());

        // A multi.mul has no string ids, and any flags with the visible bit draw the part.
        let record = MultiPartRecord {
            part: MultiPart { item_id: 0x0064, x: -2, y: 3, z: 7, flags: 0x0100 | MULTI_PART_VISIBLE_FLAG },
            high_seas_field: HIGH_SEAS_FIELD,
        };
        let mul = package(MultisSource::ClassicMul, vec![mul_definition(1, &[record])]);
        assert!(differing_multis(&mul, &enhanced).is_empty());
    }
}
