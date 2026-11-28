//! A reversible projection of housing.bin onto the seven Classic house tables and a KDL companion.

mod extra;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use color_eyre::eyre::{self, WrapErr};

use crate::classic::def_files::{DefDocument, DefLine};
use crate::classic::house_tables::*;
use crate::utils::output_file::{refuse_same_file, write_through_temp};
use crate::utils::path::find_file_ignoring_case;

use super::{
    HousingPiece, HousingPieces, HousingSlot, HousingSlotList, HousingTileType, HOUSING_FEATURE_NO_EXPANSION,
    HOUSING_TILE_TYPE_DOOR, HOUSING_TILE_TYPE_FLOOR, HOUSING_TILE_TYPE_MISC, HOUSING_TILE_TYPE_ROOF,
    HOUSING_TILE_TYPE_STAIRS, HOUSING_TILE_TYPE_TELEPORTER, HOUSING_TILE_TYPE_WALL,
};
use extra::{EXTRA_FILE, HousingExtra, RowExtra, SlotSource, TableExtra};

struct Table {
    tile_type: u32,
    filename: &'static str,
    columns: &'static str,
    has_style: bool,
    /// Classic column indices in binary slot order, for Solid, Multi and Window.
    slot_columns: [&'static [usize]; 3],
    load: fn(&Path) -> eyre::Result<Vec<Vec<u32>>>,
    save: fn(&Path, &str, Vec<Vec<u32>>) -> eyre::Result<()>,
}

impl Table {
    const fn new<const COLUMNS: usize, const MIN_COLUMNS: usize>(
        tile_type: u32,
        filename: &'static str,
        columns: &'static str,
        has_style: bool,
        slot_columns: [&'static [usize]; 3],
    ) -> Self {
        Self {
            tile_type,
            filename,
            columns,
            has_style,
            slot_columns,
            load: load_rows::<COLUMNS, MIN_COLUMNS>,
            save: save_rows::<COLUMNS, MIN_COLUMNS>,
        }
    }

    fn slot_lists(&self) -> impl Iterator<Item = (HousingSlotList, &'static [usize])> + '_ {
        HousingSlotList::ALL.into_iter().zip(self.slot_columns)
    }
}

const CATEGORY_COLUMN: usize = 0;
const STYLE_COLUMN: usize = 1;
const TOOLTIP_COLUMN: usize = 2;
const FIRST_SLOT: u32 = 1;
const FLOOR_COLUMNS_BY_SLOT: &[usize] = &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
const STYLED_COLUMNS_BY_SLOT: &[usize] = &[3, 4, 5, 6, 7, 8, 9, 10];
const FLOOR_COLUMN_NAMES: &str = "Category\tF1\tF2\tF3\tF4\tF5\tF6\tF7\tF8\tF9\tF10\tF11\tF12\tF13\tF14\tF15\tF16\tFeatureMask";
const TABLES: [Table; 7] = [
    Table::new::<STAIRS_COLUMNS, STAIRS_MIN_COLUMNS>(
        HOUSING_TILE_TYPE_STAIRS, STAIRS_FILE,
        "Category\tBlock\tNorth\tEast\tSouth\tWest\tSquared1\tSquared2\tRounded1\tRounded2\tMultiNorth\tMultiEast\tMultiSouth\tMultiWest\tFeatureMask",
        false, [&[2, 3, 4, 5, 6, 7, 8, 9, 1], &[10, 11, 12, 13], &[]],
    ),
    Table::new::<ROOF_COLUMNS, ROOF_MIN_COLUMNS>(
        HOUSING_TILE_TYPE_ROOF, ROOF_FILE,
        "Category\tStyle\tTID\tNorth\tEast\tSouth\tWest\tNSCrosspiece\tEWCrosspiece\tNDent\tEDent\tSDent\tWDent\tNTPiece\tETPiece\tSTPiece\tWTPiece\tXPiece\tExtra Piece\tFeatureMask",
        true, [&[3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18], &[], &[]],
    ),
    Table::new::<DOORS_COLUMNS, DOORS_MIN_COLUMNS>(
        HOUSING_TILE_TYPE_DOOR, DOORS_FILE,
        "Category\tPiece1\tPiece2\tPiece3\tPiece4\tPiece5\tPiece6\tPiece7\tPiece8\tFeatureMask",
        false, [&[1, 2, 3, 4, 5, 6, 7, 8], &[], &[]],
    ),
    Table::new::<FLOORS_COLUMNS, FLOORS_MIN_COLUMNS>(
        HOUSING_TILE_TYPE_FLOOR, FLOORS_FILE, FLOOR_COLUMN_NAMES, false, [FLOOR_COLUMNS_BY_SLOT, &[], &[]],
    ),
    Table::new::<WALLS_COLUMNS, WALLS_MIN_COLUMNS>(
        HOUSING_TILE_TYPE_WALL, WALLS_FILE,
        "Category\tStyle\tTID\tSouth1\tSouth2\tSouth3\tCorner\tEast1\tEast2\tEast3\tPost\tWindowS\tAltWindowS\tWindowE\tAltWindowE\tSecondAltWindowS\tSecondAltWindowE\tFeatureMask",
        true, [STYLED_COLUMNS_BY_SLOT, &[], &[11, 12, 13, 14, 15, 16]],
    ),
    Table::new::<TELEPORTERS_COLUMNS, TELEPORTERS_MIN_COLUMNS>(
        HOUSING_TILE_TYPE_TELEPORTER, TELEPORTERS_FILE, FLOOR_COLUMN_NAMES, false, [FLOOR_COLUMNS_BY_SLOT, &[], &[]],
    ),
    Table::new::<MISC_COLUMNS, MISC_MIN_COLUMNS>(
        HOUSING_TILE_TYPE_MISC, MISC_FILE,
        "Category\tStyle\tTID\tPiece1\tPiece2\tPiece3\tPiece4\tPiece5\tPiece6\tPiece7\tPiece8\tFeatureMask",
        true, [STYLED_COLUMNS_BY_SLOT, &[], &[]],
    ),
];

/// Writes generated Classic tables with the catalog's row and slot assignments, plus a lossless companion.
/// The companion carries tooltip ids and exceptions to what the Classic table columns can represent.
pub fn export_classic_tables(housing: &HousingPieces, dir: &Path) -> eyre::Result<()> {
    let mut extra = HousingExtra::default();
    let mut projected = BTreeMap::new();
    let mut order = Vec::new();
    for (position, entry) in housing.tile_types.iter().enumerate() {
        let table = TABLES.iter().find(|table| table.tile_type == entry.tile_type);
        if let Some(table) = table.filter(|_| {
            // Keep the last occurrence in the Classic table, as the client uses the last type.
            housing.tile_types[position + 1..].iter().all(|other| other.tile_type != entry.tile_type)
        }) {
            let (rows, metadata) = project_table(table, &entry.pieces);
            projected.insert(table.tile_type, rows);
            order.push(table.tile_type);
            if metadata != TableExtra::default() {
                extra.tables.insert(table.tile_type, metadata);
            }
        } else {
            extra.extra_types.push((position, entry.clone()));
        }
    }
    if order.iter().copied().ne(TABLES.iter().map(|table| table.tile_type)) {
        extra.table_order = Some(order);
    }

    fs::create_dir_all(dir).wrap_err_with(|| format!("create {}", dir.display()))?;
    for table in &TABLES {
        (table.save)(&dir.join(table.filename), table.columns, projected.remove(&table.tile_type).unwrap_or_default())?;
    }
    let path = dir.join(EXTRA_FILE);
    let kdl = extra.to_kdl_string();
    write_through_temp(&path, |temp| fs::write(temp, &kdl).wrap_err_with(|| format!("write {}", path.display())))
}

/// Rebuilds housing from the Classic tables. A directory with only the seven tables produces a catalog
/// in Classic table order with zero for tooltip ids that the tables do not store.
pub fn import_classic_tables(dir: &Path) -> eyre::Result<HousingPieces> {
    let mut extra = match find_file_ignoring_case(dir, EXTRA_FILE) {
        Some(path) => {
            let text = fs::read_to_string(&path).wrap_err_with(|| format!("read {}", path.display()))?;
            HousingExtra::from_kdl_str(&text).wrap_err_with(|| format!("read {}", path.display()))?
        }
        None => HousingExtra::default(),
    };
    let mut projected = BTreeMap::new();
    for table in &TABLES {
        let path = find_file_ignoring_case(dir, table.filename).unwrap_or_else(|| dir.join(table.filename));
        let rows = (table.load)(&path)?;
        let metadata = extra.tables.remove(&table.tile_type).unwrap_or_default();
        let pieces = rebuild_table(table, rows, metadata)?;
        projected.insert(table.tile_type, HousingTileType { tile_type: table.tile_type, pieces });
    }
    if let Some(tile_type) = extra.tables.keys().next() {
        eyre::bail!("{EXTRA_FILE}: tile type {tile_type} has no Classic table; use extra-type");
    }

    let order = extra.table_order.unwrap_or_else(|| TABLES.iter().map(|table| table.tile_type).collect());
    let mut tile_types = Vec::new();
    for tile_type in order {
        let entry = projected.remove(&tile_type)
            .ok_or_else(|| eyre::eyre!("{EXTRA_FILE}: unknown or repeated tile type {tile_type} in table-order"))?;
        tile_types.push(entry);
    }
    // An omitted type can acquire rows after export, even when the original payload had no such type.
    tile_types.extend(projected.into_values().filter(|entry| !entry.pieces.is_empty()));
    insert_extras(&mut tile_types, extra.extra_types, "extra-type")?;
    Ok(HousingPieces { tile_types })
}

/// Packs the tables as loose housing.bin, or writes a copy of a base MultiCollection.uop with the rebuilt entry.
/// Returns the number of pieces written.
pub fn pack_classic_tables(dir: &Path, output: &Path, base: Option<&Path>) -> eyre::Result<usize> {
    let housing = import_classic_tables(dir)?;
    let inputs: Vec<_> = TABLES.iter().map(|table| table.filename).chain([EXTRA_FILE])
        .filter_map(|name| find_file_ignoring_case(dir, name)).collect();
    refuse_same_file(inputs.iter().map(|path| path.as_path()).chain(base), output, "housing input")?;
    write_through_temp(output, |temp| match base {
        Some(base) => housing.write_multi_collection(base, temp),
        None => housing.write_housing_bin(temp),
    })?;
    Ok(housing.pieces().count())
}

fn project_table(table: &Table, pieces: &[HousingPiece]) -> (Vec<Vec<u32>>, TableExtra) {
    let mut rows = Vec::new();
    let mut extra = TableExtra::default();
    let last_position: BTreeMap<_, _> = pieces.iter().enumerate()
        .map(|(position, piece)| ((piece.category, piece.group), position)).collect();
    for (position, piece) in pieces.iter().enumerate() {
        let key = (piece.category, piece.group);
        if i32::try_from(piece.category).is_err() || i32::try_from(piece.group).is_err()
            || (!table.has_style && piece.group != 0) || last_position[&key] != position
        {
            extra.extra_pieces.push((position, piece.clone()));
            continue;
        }
        let (row, row_extra) = project_row(table, piece);
        rows.push(row);
        if row_extra != RowExtra::default() {
            extra.rows.insert(key, row_extra);
        }
    }
    (rows, extra)
}

fn project_row(table: &Table, piece: &HousingPiece) -> (Vec<u32>, RowExtra) {
    let mut row = vec![0; table.columns.split('\t').count()];
    let mut extra = RowExtra::default();
    row[CATEGORY_COLUMN] = piece.category;
    if table.has_style {
        row[STYLE_COLUMN] = piece.group;
        row[TOOLTIP_COLUMN] = classic_value(piece.tooltip_cliloc);
    }
    if piece.tooltip_cliloc != (if table.has_style { row[TOOLTIP_COLUMN] } else { 0 }) {
        extra.tooltip = Some(piece.tooltip_cliloc);
    }
    let mask = row.last_mut().expect("every house table has a feature mask");
    if piece.feature_mask != HOUSING_FEATURE_NO_EXPANSION {
        *mask = classic_value(piece.feature_mask);
    }
    if binary_mask(*mask) != piece.feature_mask {
        extra.mask = Some(piece.feature_mask);
    }

    for (index, (list, columns)) in table.slot_lists().enumerate() {
        let slots = piece.slots(list);
        // Text columns represent the final occurrence of a slot. Earlier occurrences stay in the recipe.
        let mut projected = BTreeMap::new();
        for (position, slot) in slots.iter().enumerate() {
            if let Some(column) = slot.slot.checked_sub(FIRST_SLOT).and_then(|offset| columns.get(offset as usize)) {
                row[*column] = classic_value(slot.id);
                if row[*column] == 0 {
                    projected.remove(&slot.slot);
                } else {
                    projected.insert(slot.slot, position);
                }
            }
        }
        let natural = columns_to_slots(columns, &row);
        if slots != natural {
            extra.lists[index] = Some(slots.iter().enumerate().map(|(position, slot)| {
                if projected.get(&slot.slot) == Some(&position) {
                    SlotSource::Column(slot.slot)
                } else {
                    SlotSource::Literal(*slot)
                }
            }).collect());
        }
    }
    (row, extra)
}

fn rebuild_table(table: &Table, rows: Vec<Vec<u32>>, mut extra: TableExtra) -> eyre::Result<Vec<HousingPiece>> {
    let mut pieces = Vec::new();
    let mut seen = BTreeSet::new();
    for row in rows {
        let category = row[CATEGORY_COLUMN];
        let group = if table.has_style { row[STYLE_COLUMN] } else { 0 };
        if !seen.insert((category, group)) {
            eyre::bail!("{}: repeated category {category}, style {group}", table.filename);
        }
        let row_extra = extra.rows.remove(&(category, group)).unwrap_or_default();
        let mut piece = HousingPiece {
            category,
            group,
            feature_mask: row_extra.mask.unwrap_or_else(|| binary_mask(*row.last().expect("row has a mask"))),
            tooltip_cliloc: row_extra.tooltip.unwrap_or_else(|| if table.has_style { row[TOOLTIP_COLUMN] } else { 0 }),
            solid: Vec::new(),
            multis: Vec::new(),
            windows: Vec::new(),
        };
        for ((list, columns), recipe) in table.slot_lists().zip(row_extra.lists) {
            let slots = columns_to_slots(columns, &row);
            *piece.slots_mut(list) = match recipe {
                Some(recipe) => rebuild_slots(slots, columns.len(), recipe)
                    .wrap_err_with(|| format!("{EXTRA_FILE}: {} category {category}, style {group}, {}", table.filename, list.name()))?,
                None => slots,
            };
        }
        pieces.push(piece);
    }
    if let Some(&(category, group)) = extra.rows.keys().next() {
        eyre::bail!("{EXTRA_FILE}: {} has no row for category {category}, style {group}", table.filename);
    }
    insert_extras(&mut pieces, extra.extra_pieces, "extra-piece")?;
    Ok(pieces)
}

fn rebuild_slots(slots: Vec<HousingSlot>, column_count: usize, recipe: Vec<SlotSource>) -> eyre::Result<Vec<HousingSlot>> {
    let mut columns: BTreeMap<_, _> = slots.into_iter().map(|slot| (slot.slot, slot)).collect();
    // Clearing an editable column clears its shadowed entries as well.
    let cleared: BTreeSet<_> = recipe.iter().filter_map(|source| match source {
        SlotSource::Column(slot) if !columns.contains_key(slot) => Some(*slot),
        _ => None,
    }).collect();
    let mut ordered = Vec::new();
    for source in recipe {
        match source {
            SlotSource::Literal(slot) => ordered.extend((!cleared.contains(&slot.slot)).then_some(slot)),
            SlotSource::Column(slot) => {
                if slot < FIRST_SLOT || (slot - FIRST_SLOT) as usize >= column_count {
                    eyre::bail!("slot {slot} has no Classic column");
                }
                ordered.extend(columns.remove(&slot));
            }
        }
    }
    // A newly populated text column is appended to the exceptional list in slot order.
    ordered.extend(columns.into_values());
    Ok(ordered)
}

fn insert_extras<T>(values: &mut Vec<T>, mut extras: Vec<(usize, T)>, kind: &str) -> eyre::Result<()> {
    extras.sort_by_key(|(position, _)| *position);
    let mut previous = None;
    for (position, value) in extras {
        if position > values.len() || previous == Some(position) {
            eyre::bail!("{EXTRA_FILE}: invalid or repeated {kind} position {position}");
        }
        values.insert(position, value);
        previous = Some(position);
    }
    Ok(())
}

fn columns_to_slots(columns: &[usize], row: &[u32]) -> Vec<HousingSlot> {
    columns.iter().enumerate().filter_map(|(offset, &column)| {
        let id = row[column];
        (id != 0).then_some(HousingSlot { slot: FIRST_SLOT + offset as u32, id })
    }).collect()
}

fn classic_value(value: u32) -> u32 {
    if i32::try_from(value).is_ok() { value } else { 0 }
}

fn binary_mask(classic: u32) -> u32 {
    if classic == 0 { HOUSING_FEATURE_NO_EXPANSION } else { classic }
}

fn load_rows<const COLUMNS: usize, const MIN_COLUMNS: usize>(path: &Path) -> eyre::Result<Vec<Vec<u32>>> {
    let doc = DefDocument::<HouseRow<COLUMNS, MIN_COLUMNS>>::load(path)?;
    doc.lines.iter().enumerate().filter_map(|(line, entry)| match entry {
        DefLine::Other(_) => None,
        DefLine::Record { record, .. } => Some(record.client_values().into_iter().map(|value| {
            u32::try_from(value).wrap_err_with(|| format!("{}:{}: negative house column {value}", path.display(), line + 1))
        }).collect()),
    }).collect()
}

fn save_rows<const COLUMNS: usize, const MIN_COLUMNS: usize>(
    path: &Path, columns: &str, rows: Vec<Vec<u32>>,
) -> eyre::Result<()> {
    let types = vec!["int"; COLUMNS].join("\t");
    let mut doc = DefDocument::<HouseRow<COLUMNS, MIN_COLUMNS>> {
        lines: vec![
            DefLine::Other(format!("{types}\tstring\r")),
            DefLine::Other(format!("{columns}\tComment\r")),
            DefLine::Other(String::new()),
        ],
    };
    for row in rows {
        let values = row.into_iter().map(i32::try_from).collect::<Result<_, _>>()?;
        doc.push(HouseRow { values, comment: String::new() });
    }
    doc.save(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_and_companion_preserve_binary_details_and_accept_new_rows() -> eyre::Result<()> {
        const EXTRA_TYPE: u32 = 9;
        const STAIR_TOOLTIP: u32 = 1021826;
        const STAIR_MULTI: u32 = 7600;
        const ORIGINAL_BLOCK: u32 = 1848;
        const EDITED_BLOCK: u32 = 1955;
        let source_piece = HousingPiece {
            category: 0,
            group: 0,
            feature_mask: 0,
            tooltip_cliloc: STAIR_TOOLTIP,
            solid: vec![
                HousingSlot { slot: 9, id: ORIGINAL_BLOCK },
                HousingSlot { slot: 1, id: 1849 },
                HousingSlot { slot: 9, id: EDITED_BLOCK },
            ],
            multis: vec![HousingSlot { slot: 1, id: STAIR_MULTI }],
            windows: vec![HousingSlot { slot: 15, id: 0 }],
        };
        let source = HousingPieces { tile_types: vec![
            HousingTileType { tile_type: EXTRA_TYPE, pieces: vec![source_piece.clone()] },
            HousingTileType { tile_type: HOUSING_TILE_TYPE_STAIRS, pieces: vec![source_piece.clone()] },
        ] };
        let dir = std::env::temp_dir().join(format!("uocf_housing_classic_tables_{}", std::process::id()));
        export_classic_tables(&source, &dir)?;
        let result = (|| -> eyre::Result<()> {
            assert_eq!(source.to_payload_bytes(), import_classic_tables(&dir)?.to_payload_bytes());
            let path = dir.join(STAIRS_FILE);
            let mut table = StairsFile::load(&path)?;
            let record = table.records_mut().next().unwrap();
            assert_eq!(&record.values[..3], &[0, EDITED_BLOCK as i32, 1849]);
            record.values[1] = ORIGINAL_BLOCK as i32;
            let mut new_record = record.clone();
            new_record.values[0] = 1;
            table.push(new_record);
            table.save(&path)?;
            let edited = import_classic_tables(&dir)?;
            let pieces = &edited.tile_type(HOUSING_TILE_TYPE_STAIRS).unwrap().pieces;
            assert_eq!(pieces.len(), 2);
            assert_eq!(pieces[0].solid[2].id, ORIGINAL_BLOCK);
            assert_eq!(pieces[0].tooltip_cliloc, STAIR_TOOLTIP);
            assert_eq!(pieces[1].category, 1);
            assert_eq!(pieces[1].feature_mask, HOUSING_FEATURE_NO_EXPANSION);
            assert_eq!(pieces[1].tooltip_cliloc, 0);

            table.records_mut().next().unwrap().values[1] = 0;
            table.save(&path)?;
            let cleared = import_classic_tables(&dir)?;
            let cleared_piece = &cleared.tile_type(HOUSING_TILE_TYPE_STAIRS).unwrap().pieces[0];
            assert_eq!(cleared_piece.solid, vec![HousingSlot { slot: 1, id: 1849 }]);
            assert_eq!(cleared_piece.windows, source_piece.windows);
            let error = pack_classic_tables(&dir, &path, None).unwrap_err();
            assert!(error.to_string().contains("refusing to overwrite the housing input"));

            table.remove_where(|record| record.values[0] == 0);
            table.save(&path)?;
            let error = import_classic_tables(&dir).unwrap_err();
            assert!(error.to_string().contains("stairs.txt has no row for category 0, style 0"));
            Ok(())
        })();
        fs::remove_dir_all(dir)?;
        result
    }
}
