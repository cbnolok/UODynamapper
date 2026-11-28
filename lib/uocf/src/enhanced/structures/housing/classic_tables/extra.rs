//! The version 1 companion to the Classic housing tables. `row` identifies a text record by category and group.
//! Its optional properties override a field, and its optional list recipes interleave text columns with records
//! the table cannot represent. `extra-piece` and `extra-type` insert full housing KDL at zero-based positions.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use color_eyre::eyre;
use uot_kdl::ast::{Node, SpannedNode};
use uot_kdl::span::LineSpan;
use uot_kdl::strict::{self, NodeSchema, arguments, error_at, property, required_property};

use super::super::kdl_text::{
    PIECE_SCHEMA, TILE_TYPE_SCHEMA, parse_piece, parse_tile_type, reject_type_name, value_u32, write_piece,
    write_tile_type,
};
use super::super::{HousingPiece, HousingSlot, HousingSlotList, HousingTileType, housing_tile_type_name};

pub(super) const EXTRA_FILE: &str = "housing-extra.kdl";
const VERSION: u32 = 1;
const VERSION_NODE: &str = "version";
const TABLE_ORDER_NODE: &str = "table-order";
const TABLE_NODE: &str = "table";
const EXTRA_TYPE_NODE: &str = "extra-type";
const ROW_NODE: &str = "row";
const EXTRA_PIECE_NODE: &str = "extra-piece";
const CATEGORY: &str = "category";
const GROUP: &str = "group";
const MASK: &str = "mask";
const TOOLTIP: &str = "tooltip";
const COLUMN_NODE: &str = "column";
const SLOT_NODE: &str = "slot";

const RECIPE_SCHEMA: &[NodeSchema] = &[NodeSchema::leaf(COLUMN_NODE, &[]), NodeSchema::leaf(SLOT_NODE, &[])];
const fn slot_list_schema(name: &'static str) -> NodeSchema {
    NodeSchema { name, properties: &[], children: RECIPE_SCHEMA }
}

const SCHEMA: &[NodeSchema] = &[
    NodeSchema::leaf(VERSION_NODE, &[]),
    NodeSchema::leaf(TABLE_ORDER_NODE, &[]),
    NodeSchema {
        name: TABLE_NODE,
        properties: &[],
        children: &[
            NodeSchema {
                name: ROW_NODE,
                properties: &[CATEGORY, GROUP, MASK, TOOLTIP],
                children: &[slot_list_schema("solid"), slot_list_schema("multi"), slot_list_schema("window")],
            },
            NodeSchema { name: EXTRA_PIECE_NODE, properties: &[], children: &[PIECE_SCHEMA] },
        ],
    },
    NodeSchema { name: EXTRA_TYPE_NODE, properties: &[], children: &[TILE_TYPE_SCHEMA] },
];

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct HousingExtra {
    pub table_order: Option<Vec<u32>>,
    pub extra_types: Vec<(usize, HousingTileType)>,
    pub tables: BTreeMap<u32, TableExtra>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct TableExtra {
    pub rows: BTreeMap<(u32, u32), RowExtra>,
    pub extra_pieces: Vec<(usize, HousingPiece)>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct RowExtra {
    pub tooltip: Option<u32>,
    pub mask: Option<u32>,
    pub lists: [Option<Vec<SlotSource>>; HousingSlotList::ALL.len()],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SlotSource {
    Column(u32),
    Literal(HousingSlot),
}

impl HousingExtra {
    pub(super) fn from_kdl_str(text: &str) -> eyre::Result<Self> {
        parse_document(text).map_err(|error| strict::in_file(EXTRA_FILE, error))
    }

    pub(super) fn to_kdl_string(&self) -> String {
        let mut text = String::from("\
// Companion to the seven Classic housing tables. Row keys are category and group (defaults to 0).
// In list recipes, column reads a logical slot from the text row, and slot supplies a literal slot and ID.
// The indices on extra-type and extra-piece are zero-based positions in the rebuilt binary.
");
        writeln!(text, "{VERSION_NODE} {VERSION}").unwrap();
        if let Some(order) = &self.table_order {
            text.push_str(TABLE_ORDER_NODE);
            for id in order {
                write!(text, " {id}").unwrap();
            }
            text.push('\n');
        }
        for (&tile_type, table) in &self.tables {
            writeln!(text, "{TABLE_NODE} {tile_type} {{").unwrap();
            for (&(category, group), row) in &table.rows {
                write_row(&mut text, category, group, row);
            }
            for (index, piece) in &table.extra_pieces {
                writeln!(text, "    {EXTRA_PIECE_NODE} {index} {{").unwrap();
                write_piece(&mut text, piece, "        ");
                text.push_str("    }\n");
            }
            text.push_str("}\n");
        }
        for (index, entry) in &self.extra_types {
            writeln!(text, "{EXTRA_TYPE_NODE} {index} {{").unwrap();
            write_tile_type(&mut text, entry, "    ");
            text.push_str("}\n");
        }
        text
    }
}

fn write_row(text: &mut String, category: u32, group: u32, row: &RowExtra) {
    write!(text, "    {ROW_NODE} {CATEGORY}={category}").unwrap();
    if group != 0 {
        write!(text, " {GROUP}={group}").unwrap();
    }
    if let Some(mask) = row.mask {
        write!(text, " {MASK}={mask:#X}").unwrap();
    }
    if let Some(tooltip) = row.tooltip {
        write!(text, " {TOOLTIP}={tooltip}").unwrap();
    }
    if row.lists.iter().all(Option::is_none) {
        text.push('\n');
        return;
    }
    text.push_str(" {\n");
    for (list, recipe) in HousingSlotList::ALL.into_iter().zip(&row.lists) {
        let Some(recipe) = recipe else { continue };
        writeln!(text, "        {} {{", list.name()).unwrap();
        for source in recipe {
            match source {
                SlotSource::Column(slot) => writeln!(text, "            {COLUMN_NODE} {slot}").unwrap(),
                SlotSource::Literal(slot) => {
                    writeln!(text, "            {SLOT_NODE} {} {:#06X}", slot.slot, slot.id).unwrap();
                }
            }
        }
        text.push_str("        }\n");
    }
    text.push_str("    }\n");
}

fn parse_document(text: &str) -> eyre::Result<HousingExtra> {
    let document = uot_kdl::parse_ast_line_span(EXTRA_FILE, text).map_err(|error| strict::describe_error(text, &error))?;
    strict::check_document(&document, SCHEMA)?;
    let mut extra = HousingExtra::default();
    let mut seen_version = false;
    let mut type_positions = BTreeSet::new();
    for node in &document.nodes {
        reject_type_name(node)?;
        match &**node.node_name {
            VERSION_NODE => {
                if seen_version {
                    return Err(error_at(node.node_name.span(), "duplicate version"));
                }
                let [version] = arguments::<1>(node)?;
                if value_u32(version, VERSION_NODE)? != VERSION {
                    return Err(error_at(version.literal.span(), format!("expected version {VERSION}")));
                }
                seen_version = true;
            }
            TABLE_ORDER_NODE => {
                if extra.table_order.is_some() {
                    return Err(error_at(node.node_name.span(), "duplicate table-order"));
                }
                let mut seen = BTreeSet::new();
                let order = node.arguments.iter().map(|value| {
                    let tile_type = value_u32(value, "tile type")?;
                    require_classic_table(value.literal.span(), tile_type)?;
                    if !seen.insert(tile_type) {
                        return Err(error_at(value.literal.span(), format!("duplicate tile type {tile_type}")));
                    }
                    Ok(tile_type)
                }).collect::<eyre::Result<_>>()?;
                extra.table_order = Some(order);
            }
            TABLE_NODE => {
                let [value] = arguments::<1>(node)?;
                let tile_type = value_u32(value, "tile type")?;
                require_classic_table(value.literal.span(), tile_type)?;
                if extra.tables.insert(tile_type, parse_table(node)?).is_some() {
                    return Err(error_at(value.literal.span(), format!("duplicate table {tile_type}")));
                }
            }
            EXTRA_TYPE_NODE => {
                let index = parse_index(node, &mut type_positions)?;
                extra.extra_types.push((index, parse_tile_type(only_child(node)?)?));
            }
            _ => unreachable!("checked against SCHEMA"),
        }
    }
    if !seen_version {
        eyre::bail!("line 1, column 1: missing `{VERSION_NODE} {VERSION}`");
    }
    Ok(extra)
}

fn require_classic_table(span: &LineSpan, tile_type: u32) -> eyre::Result<()> {
    if housing_tile_type_name(tile_type).is_none() {
        return Err(error_at(span, format!("tile type {tile_type} has no Classic table, use `{EXTRA_TYPE_NODE}`")));
    }
    Ok(())
}

fn parse_table(node: &Node<LineSpan>) -> eyre::Result<TableExtra> {
    let mut table = TableExtra::default();
    let mut piece_positions = BTreeSet::new();
    for child in node.children() {
        reject_type_name(child)?;
        match &**child.node_name {
            ROW_NODE => {
                let (key, row) = parse_row(child)?;
                if table.rows.insert(key, row).is_some() {
                    return Err(error_at(child.node_name.span(), format!("duplicate row category={} group={}", key.0, key.1)));
                }
            }
            EXTRA_PIECE_NODE => {
                let index = parse_index(child, &mut piece_positions)?;
                table.extra_pieces.push((index, parse_piece(only_child(child)?)?));
            }
            _ => unreachable!("checked against SCHEMA"),
        }
    }
    Ok(table)
}

fn parse_row(node: &Node<LineSpan>) -> eyre::Result<((u32, u32), RowExtra)> {
    arguments::<0>(node)?;
    let optional = |name| property(node, name).map(|value| value_u32(value, name)).transpose();
    let category = value_u32(required_property(node, CATEGORY)?, CATEGORY)?;
    let group = optional(GROUP)?.unwrap_or(0);
    let mut row = RowExtra { tooltip: optional(TOOLTIP)?, mask: optional(MASK)?, ..RowExtra::default() };
    for list in node.children() {
        reject_type_name(list)?;
        arguments::<0>(list)?;
        let name: &str = &list.node_name;
        let index = HousingSlotList::ALL.iter().position(|kind| kind.name() == name)
            .expect("checked against SCHEMA");
        if row.lists[index].is_some() {
            return Err(error_at(list.node_name.span(), format!("duplicate `{name}` recipe")));
        }
        row.lists[index] = Some(parse_recipe(list)?);
    }
    Ok(((category, group), row))
}

fn parse_recipe(node: &Node<LineSpan>) -> eyre::Result<Vec<SlotSource>> {
    let mut columns = BTreeSet::new();
    node.children().map(|entry| {
        reject_type_name(entry)?;
        match &**entry.node_name {
            COLUMN_NODE => {
                let [value] = arguments::<1>(entry)?;
                let slot = value_u32(value, "slot")?;
                if !columns.insert(slot) {
                    return Err(error_at(value.literal.span(), format!("duplicate column for slot {slot}")));
                }
                Ok(SlotSource::Column(slot))
            }
            SLOT_NODE => {
                let [slot, id] = arguments::<2>(entry)?;
                Ok(SlotSource::Literal(HousingSlot { slot: value_u32(slot, "slot")?, id: value_u32(id, "ID")? }))
            }
            _ => unreachable!("checked against SCHEMA"),
        }
    }).collect()
}

fn parse_index(node: &Node<LineSpan>, seen: &mut BTreeSet<usize>) -> eyre::Result<usize> {
    let [value] = arguments::<1>(node)?;
    let index = value_u32(value, "position")? as usize;
    if !seen.insert(index) {
        return Err(error_at(value.literal.span(), format!("duplicate position {index}")));
    }
    Ok(index)
}

fn only_child(node: &Node<LineSpan>) -> eyre::Result<&SpannedNode<LineSpan>> {
    let mut children = node.children();
    let child = children.next().ok_or_else(|| error_at(node.node_name.span(), "expected one child"))?;
    if let Some(extra) = children.next() {
        return Err(error_at(extra.node_name.span(), "expected only one child"));
    }
    Ok(child)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidecar_keeps_literal_slots_and_table_positions() -> eyre::Result<()> {
        let text = "\
version 1
table-order 7 1
table 7 {
    row category=25 group=1 mask=0 tooltip=1021826 {
        solid {
            slot 2 17340
            column 2
        }
    }
    extra-piece 3 {
        piece category=4 group=2 mask=0x40
    }
}
extra-type 2 {
    tile-type 8
}
";
        let extra = HousingExtra::from_kdl_str(text)?;
        assert_eq!(extra.table_order.as_deref(), Some([7, 1].as_slice()));
        let table = &extra.tables[&7];
        let row = &table.rows[&(25, 1)];
        assert_eq!(row.mask, Some(0));
        assert_eq!(row.lists[0].as_deref(), Some([
            SlotSource::Literal(HousingSlot { slot: 2, id: 17340 }), SlotSource::Column(2),
        ].as_slice()));
        assert_eq!((table.extra_pieces[0].0, table.extra_pieces[0].1.group), (3, 2));
        assert_eq!((extra.extra_types[0].0, extra.extra_types[0].1.tile_type), (2, 8));
        assert_eq!(HousingExtra::from_kdl_str(&extra.to_kdl_string())?, extra);
        Ok(())
    }

    #[test]
    fn sidecar_reports_schema_and_duplicate_column_errors() {
        let bad_property = "version 1\ntable 1 { row category=0 tooltips=42; }\n";
        let duplicate_column = "version 1\ntable 1 { row category=0 { solid { column 1; column 1; }; }; }\n";
        for (text, expected) in [(bad_property, "unknown property `tooltips`"), (duplicate_column, "duplicate column for slot 1")] {
            let error = HousingExtra::from_kdl_str(text).unwrap_err().to_string();
            assert!(error.starts_with("housing-extra.kdl: line 2, column "), "{error}");
            assert!(error.contains(expected), "{error}");
        }
    }
}
