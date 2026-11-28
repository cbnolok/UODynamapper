//! Conversion between High Seas MUL part records and the Classic MultiCollection package.

use std::path::Path;

use clap::ValueEnum;
use color_eyre::eyre::{self, WrapErr};
use uocf::classic::indexed_mul::{IndexedEntry, IndexedMul};
use uocf::classic::multi::MultiPart;
use uocf::classic::multi_write::{
    HIGH_SEAS_PART_BYTES, LEGACY_PART_BYTES, MultiMulFile, MultiPartRecord, encode_parts,
};
use uocf::enhanced::multis::{MAX_MULTI_COLLECTION_ID, MultiCollection, MultiItem, MultiItemPart, housing_hash};
use uocf::uop_container::file::CompressionFlag;
use uocf::uop_container::package::{NewEntryCompression, UopPackage};
use uocf::utils::output_file::write_through_temp;

pub const HOUSING_FILE: &str = "housing.bin";
const VISIBLE_PART_FLAG: u32 = 1;
const ABSENT_LOOKUP: u32 = u32::MAX;
const MULTI_PACKAGE_VERSION: u32 = 4;

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum MultiLayout {
    /// The 12-byte MUL records used before High Seas.
    Legacy,
    /// The 16-byte MUL records with the additional High Seas field.
    HighSeas,
}

pub fn extract(source: &Path, mul: &Path, index: &Path, housing: &Path) -> eyre::Result<()> {
    let package = UopPackage::load(source)?;
    let collection = MultiCollection::from_package(&package)?;
    let housing_bytes = package.unpack_file_by_hash(housing_hash())?;
    let supported = collection.items.len() + usize::from(housing_bytes.is_some());
    let unmapped = package.iter_files().filter(|file| file.has_size()).count().saturating_sub(supported);
    if unmapped > 0 {
        log::warn!("{unmapped} package entries have no MUL representation; use a source UOP template to keep them");
    }

    let absent = IndexedEntry::Absent { lookup: ABSENT_LOOKUP, size: 0, extra: 0 };
    let mut container = IndexedMul {
        entries: vec![absent; MAX_MULTI_COLLECTION_ID as usize],
        index_tail: Vec::new(),
        data_tail: Vec::new(),
        data_order: Vec::new(),
    };
    let mut skipped_empty = 0;
    for item in &collection.items {
        if item.parts.is_empty() {
            skipped_empty += 1;
            continue;
        }
        let records: Vec<_> = item.parts.iter().map(|part| MultiPartRecord {
            part: MultiPart {
                item_id: part.item_id,
                x: part.x,
                y: part.y,
                z: part.z,
                flags: if part.not_drawn { 0 } else { VISIBLE_PART_FLAG },
            },
            high_seas_field: u32::from(part.flag2),
        }).collect();
        let payload = encode_parts(&records, HIGH_SEAS_PART_BYTES)?;
        container.entries[item.id as usize] = IndexedEntry::Present { extra: 0, payload };
    }
    if skipped_empty > 0 {
        log::warn!("{skipped_empty} empty multis have no MUL record; use a source UOP template to keep them");
    }
    container.save(index, mul)?;
    if let Some(bytes) = housing_bytes {
        write_through_temp(housing, |temp| Ok(std::fs::write(temp, bytes)?))?;
    }
    Ok(())
}

pub fn pack(
    mul: &Path,
    index: &Path,
    output: &Path,
    housing: &Path,
    layout: Option<MultiLayout>,
    template: Option<UopPackage>,
) -> eyre::Result<()> {
    let index_bytes = std::fs::read(index).wrap_err_with(|| format!("read {}", index.display()))?;
    let data = std::fs::read(mul).wrap_err_with(|| format!("read {}", mul.display()))?;
    let explicit_layout = layout.or_else(|| data.is_empty().then_some(MultiLayout::HighSeas));
    let file = if let Some(layout) = explicit_layout {
        let part_bytes = match layout {
            MultiLayout::Legacy => LEGACY_PART_BYTES,
            MultiLayout::HighSeas => HIGH_SEAS_PART_BYTES,
        };
        MultiMulFile::from_container(IndexedMul::from_bytes(&index_bytes, &data)?, part_bytes)?
    } else {
        MultiMulFile::from_bytes(&index_bytes, &data)
            .wrap_err("detecting multi MUL layout (use --multi-layout if both record sizes fit)")?
    };
    let (mut package, original) = match template {
        Some(package) => {
            let original = MultiCollection::from_package(&package)?;
            (package, Some(original))
        }
        None => (UopPackage::new(MULTI_PACKAGE_VERSION, super::LegacyMulFileConverter::TABLE_SIZE)?, None),
    };
    let mut items = Vec::new();
    for id in 0..file.len() {
        let Some(parts) = file.parts(id)? else { continue };
        eyre::ensure!(id < MAX_MULTI_COLLECTION_ID as usize, "multi {id} does not fit the UOP's 16-bit id");
        let from_template = original.as_ref().and_then(|source| source.get(id as u32));
        items.push(mul_item(id as u32, parts, from_template)?);
    }
    if let Some(original) = &original {
        items.extend(original.items.iter().filter(|item| {
            item.parts.is_empty()
                && file.container.entries.get(item.id as usize).and_then(IndexedEntry::payload).is_none()
        }).cloned());
    }
    MultiCollection::from_items(items)?.apply_to_package(&mut package)?;
    match std::fs::read(housing) {
        Ok(bytes) => {
            let hash = housing_hash();
            if let Some(existing) = package.get_file_by_hash(hash) {
                package.replace_file(hash, &bytes, existing.compression())?;
            } else {
                package.add_entry(hash, &bytes, NewEntryCompression::Flag(CompressionFlag::Zlib))?;
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if package.get_file_by_hash(housing_hash()).is_none() {
                log::warn!("{} is absent; {} will contain multis only", housing.display(), output.display());
            }
        }
        Err(error) => return Err(error).wrap_err_with(|| format!("read {}", housing.display())),
    }
    write_through_temp(output, |temp| Ok(package.finalize_and_save(temp)?))?;
    Ok(())
}

fn mul_item(id: u32, parts: Vec<MultiPartRecord>, original: Option<&MultiItem>) -> eyre::Result<MultiItem> {
    let parts = parts.into_iter().enumerate().map(|(index, record)| {
        let MultiPart { item_id, x, y, z, flags } = record.part;
        let flag2 = u8::try_from(record.high_seas_field)
            .wrap_err_with(|| format!("multi {id}, part {index}: High Seas field does not fit the UOP flag byte"))?;
        let string_ids = original
            .and_then(|item| item.parts.get(index))
            .filter(|part| (part.item_id, part.x, part.y, part.z) == (item_id, x, y, z))
            .map_or_else(Vec::new, |part| part.string_ids.clone());
        Ok(MultiItemPart { item_id, x, y, z, not_drawn: flags & VISIBLE_PART_FLAG == 0, flag2, string_ids })
    }).collect::<eyre::Result<_>>()?;
    Ok(MultiItem::new(id, parts))
}
