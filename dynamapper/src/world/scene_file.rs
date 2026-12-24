//! A scene's map file, `map0.kdl` to `map5.kdl` in a scene folder (`world::scene_folder`): the items, multis,
//! mobiles and lights a scene places on one map and the base they stand on. The file is hand-written KDL read strictly
//! (`uot_kdl::strict`): every error names its line and column, and the objects are checked against the maps as every
//! source's are (`PlacedContext`), with the same messages. The format for users is docs/scene_files.md.

use color_eyre::eyre;
use uot_kdl::ast::{Node, SpannedNode, Value};
use uot_kdl::span::LineSpan;
use uot_kdl::strict;
use uocf::classic::map::MapSizeCells;

use crate::content::MAX_MAP_INDEX;
use crate::world::placed::{ClipSecs, LightIntensity, LightSpriteScale, ObjectFlags, PlacedContext, PlacedError,
    PlacedKind, PlacedMapBounds, PlacedObject, PlacedSource, MAX_PLACED_TILES_PER_MAP};

/// The most cells one `fill` covers: a 64 x 64 floor.
pub const MAX_FILL_CELLS: u32 = 4096;
/// The most tiles one `stack` makes.
pub const MAX_STACK_TILES: u32 = 256;
/// The most objects one map file places, after expansion: a guard against a run of mistyped fills.
pub const MAX_SCENE_OBJECTS_PER_MAP: usize = 65_536;
/// The most map files a scene holds: map0.kdl to map<MAX_MAP_INDEX>.kdl.
pub const SCENE_MAP_FILE_COUNT: usize = MAX_MAP_INDEX as usize + 1;

const BASE_NODE: &str = "base";
const ITEMS_NODE: &str = "items";
const MULTIS_NODE: &str = "multis";
const MOBILES_NODE: &str = "mobiles";
const LIGHTS_NODE: &str = "lights";
/// The top-level nodes, each at most once.
const SECTIONS: [&str; 5] = [BASE_NODE, ITEMS_NODE, MULTIS_NODE, MOBILES_NODE, LIGHTS_NODE];
const ROW_NODE: &str = "-";
const FILL_NODE: &str = "fill";
const STACK_NODE: &str = "stack";
const AT_NODE: &str = "at";
const ITEM_ROWS: [&str; 4] = [ROW_NODE, FILL_NODE, STACK_NODE, AT_NODE];
const ITEM_AT_ROWS: [&str; 3] = [ROW_NODE, FILL_NODE, STACK_NODE];
const MULTI_ROWS: [&str; 2] = [ROW_NODE, AT_NODE];
const MULTI_AT_ROWS: [&str; 1] = [ROW_NODE];
const MOBILE_ROWS: [&str; 2] = MULTI_ROWS;
const MOBILE_AT_ROWS: [&str; 1] = MULTI_AT_ROWS;
const LIGHT_ROWS: [&str; 2] = MULTI_ROWS;
const LIGHT_AT_ROWS: [&str; 1] = MULTI_AT_ROWS;
/// A light row's properties: its sprite's texture and scale, its light id's (`LightIdSprites.kdl`) when left off.
const TEXTURE_PROPERTY: &str = "texture";
const SCALE_PROPERTY: &str = "scale";
const LIGHT_PROPERTIES: [&str; 2] = [TEXTURE_PROPERTY, SCALE_PROPERTY];

/// The values an item row may leave off from its end: the hue, then the flags.
const ROW_OPTIONAL_VALUES: usize = 2;
/// The value a multi row may leave off: the hue.
const MULTI_ROW_OPTIONAL_VALUES: usize = 1;
/// The values a mobile row may leave off from its end: the hue, then the mount, then the facing.
const MOBILE_ROW_OPTIONAL_VALUES: usize = 3;
/// The values a light row may leave off from its end: the intensity, then the hue.
const LIGHT_ROW_OPTIONAL_VALUES: usize = 2;
/// The values before them: `-` id x y z, `fill` id x1 y1 x2 y2 z, `stack` id x y z1 z2 step.
const ROW_VALUES: usize = 4;
const FILL_VALUES: usize = 6;
const STACK_VALUES: usize = 6;
/// An `at`'s corner: x y z.
const AT_VALUES: usize = 3;

/// What a scene's objects stand on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SceneBase {
    /// The land, the map's statics and the scene.
    #[default]
    World,
    /// The land and the scene: the map's statics are hidden from every reader (`LazyStaticsStore::set_statics_shown`).
    Land,
}

impl SceneBase {
    const WORLD: &str = "world";
    const LAND: &str = "land";
    /// Reserved for a later base without the map's land.
    const FLAT: &str = "flat";

    /// Its name in the file.
    pub fn name(self) -> &'static str {
        match self {
            SceneBase::World => Self::WORLD,
            SceneBase::Land => Self::LAND,
        }
    }
}

/// A map file decoded: its base and its objects, in file order (`PlacedSource::Scene`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneMap {
    pub base: SceneBase,
    pub objects: Vec<PlacedObject>,
}

/// Decodes the map file `source_name` of the map `map_id`, its objects checked against `context`: the first error,
/// with the file, the line and the column of the value at fault (the node's name when no value is).
pub fn decode(source_name: &str, text: &str, map_id: u8, context: &PlacedContext) -> eyre::Result<SceneMap> {
    let document = uot_kdl::parse_ast_line_span(source_name, text)
        .map_err(|error| strict::in_file(source_name, strict::describe_error(text, &error)))?;
    let bounds = *context.map_bounds(map_id).map_err(|error| strict::in_file(source_name, eyre::eyre!("{error}")))?;
    let mut decoder = Decoder { map_id, bounds, context, scene: SceneMap::default(), tiles: 0 };
    decoder.sections(&document.nodes).map_err(|error| strict::in_file(source_name, error))?;
    Ok(decoder.scene)
}

/// The corner an `at` block's rows count from, and the line it is on, for the errors.
struct Corner {
    x: i64,
    y: i64,
    z: i64,
    line: usize,
}

struct Decoder<'a> {
    map_id: u8,
    bounds: PlacedMapBounds,
    context: &'a PlacedContext,
    scene: SceneMap,
    /// The tiles the objects of `scene` expand to (`PlacedObject::tile_count`).
    tiles: usize,
}

/// A section of objects: the rows it takes, and those an `at` inside it takes.
#[derive(Clone, Copy)]
enum Section {
    Items,
    Multis,
    Mobiles,
    Lights,
}

impl Section {
    fn name(self) -> &'static str {
        match self {
            Section::Items => ITEMS_NODE,
            Section::Multis => MULTIS_NODE,
            Section::Mobiles => MOBILES_NODE,
            Section::Lights => LIGHTS_NODE,
        }
    }

    fn rows(self) -> &'static [&'static str] {
        match self {
            Section::Items => &ITEM_ROWS,
            Section::Multis => &MULTI_ROWS,
            Section::Mobiles => &MOBILE_ROWS,
            Section::Lights => &LIGHT_ROWS,
        }
    }

    fn at_rows(self) -> &'static [&'static str] {
        match self {
            Section::Items => &ITEM_AT_ROWS,
            Section::Multis => &MULTI_AT_ROWS,
            Section::Mobiles => &MOBILE_AT_ROWS,
            Section::Lights => &LIGHT_AT_ROWS,
        }
    }

    /// The properties the row `row` takes: a light's `-` row its sprite's, every other row none.
    fn properties(self, row: &str) -> &'static [&'static str] {
        match (self, row) {
            (Section::Lights, ROW_NODE) => &LIGHT_PROPERTIES,
            _ => &[],
        }
    }
}

/// The 1-based line of `node`.
fn line_of(node: &Node<LineSpan>) -> usize {
    node.node_name.span().0.line + 1
}

/// Refuses type annotations on `node`, and properties but `properties`.
fn plain(node: &Node<LineSpan>, properties: &[&str]) -> eyre::Result<()> {
    let values = node.arguments.iter().chain(node.properties.values());
    let mut annotations = node.type_name.iter().chain(values.filter_map(|value| value.type_name.as_ref()));
    if let Some(type_name) = annotations.next() {
        return Err(strict::error_at(type_name.span(), "type annotations are not read"));
    }
    strict::check_properties(node, properties)
}

/// The base a `base` node names.
fn base(node: &Node<LineSpan>) -> eyre::Result<SceneBase> {
    strict::reject_children(node)?;
    let [value] = strict::arguments::<1>(node)?;
    let span = value.literal.span();
    match strict::value_string(value, BASE_NODE)?.as_str() {
        SceneBase::WORLD => Ok(SceneBase::World),
        SceneBase::LAND => Ok(SceneBase::Land),
        SceneBase::FLAT => Err(strict::error_at(span, format!(
            "`base \"{}\"` is not available yet; use \"{}\" or \"{}\"",
            SceneBase::FLAT, SceneBase::WORLD, SceneBase::LAND))),
        other => Err(strict::error_at(span, format!("base: expected \"{}\" or \"{}\", found \"{other}\"",
            SceneBase::WORLD, SceneBase::LAND))),
    }
}

/// How `offset` reads after an `at`'s corner: "plus 4" or "minus 4".
fn signed_offset(offset: i64) -> String {
    if offset < 0 { format!("minus {}", -offset) } else { format!("plus {offset}") }
}

impl Decoder<'_> {
    fn sections(&mut self, nodes: &[SpannedNode<LineSpan>]) -> eyre::Result<()> {
        let mut given: Vec<(&str, usize)> = Vec::new();
        for node in nodes {
            let name: &str = &node.node_name;
            let Some(&section) = SECTIONS.iter().find(|section| **section == name) else {
                return Err(strict::unknown_node(node, None, &SECTIONS));
            };
            if let Some((_, line)) = given.iter().find(|(earlier, _)| *earlier == section) {
                return Err(strict::error_at(node.node_name.span(),
                    format!("`{section}` is given already, on line {line}")));
            }
            given.push((section, line_of(node)));
            plain(node, &[])?;
            match section {
                BASE_NODE => self.scene.base = base(node)?,
                ITEMS_NODE => self.objects(node, Section::Items)?,
                MULTIS_NODE => self.objects(node, Section::Multis)?,
                MOBILES_NODE => self.objects(node, Section::Mobiles)?,
                _ => self.objects(node, Section::Lights)?,
            }
        }
        Ok(())
    }

    /// A section of objects: its rows and its `at` blocks, in file order.
    fn objects(&mut self, node: &Node<LineSpan>, section: Section) -> eyre::Result<()> {
        strict::arguments::<0>(node)?;
        for row in node.children() {
            let name: &str = &row.node_name;
            if !section.rows().contains(&name) {
                return Err(strict::unknown_node(row, Some(section.name()), section.rows()));
            }
            plain(row, section.properties(name))?;
            if name == AT_NODE {
                self.at(row, section)?;
            } else {
                strict::reject_children(row)?;
                self.row(row, section, None)?;
            }
        }
        Ok(())
    }

    /// An `at` block of `section`: its corner lies inside the map and its z band, and its rows count from it.
    fn at(&mut self, node: &Node<LineSpan>, section: Section) -> eyre::Result<()> {
        let [x, y, z] = strict::arguments::<AT_VALUES>(node)?;
        let (corner_x, corner_y) = self.cell(x, y, None)?;
        let corner_z = self.z(z, None)?;
        let corner = Corner { x: i64::from(corner_x), y: i64::from(corner_y), z: i64::from(corner_z),
            line: line_of(node) };
        for row in node.children() {
            let name: &str = &row.node_name;
            if name == AT_NODE {
                return Err(strict::error_at(row.node_name.span(), "`at` blocks do not nest"));
            }
            if !section.at_rows().contains(&name) {
                return Err(strict::unknown_node(row, Some(AT_NODE), section.at_rows()));
            }
            plain(row, section.properties(name))?;
            strict::reject_children(row)?;
            self.row(row, section, Some(&corner))?;
        }
        Ok(())
    }

    /// A row of `section`, counted from `corner` inside an `at`.
    fn row(&mut self, node: &Node<LineSpan>, section: Section, corner: Option<&Corner>) -> eyre::Result<()> {
        match section {
            Section::Items => self.item_row(node, corner),
            Section::Multis => self.multi_row(node, corner),
            Section::Mobiles => self.mobile_row(node, corner),
            Section::Lights => self.light_row(node, corner),
        }
    }

    /// A light's `-` row, `light_id x y z [hue [intensity]]` with the properties `texture=` and `scale=`, its cell
    /// counted from `corner` inside an `at`: unhued, as bright as it comes and of its light id's texture and scale
    /// when they are left off. The store's checks of a light (`PlacedContext::check`) point at the intensity, the
    /// texture or the scale they refuse, else at the light id.
    fn light_row(&mut self, node: &Node<LineSpan>, corner: Option<&Corner>) -> eyre::Result<()> {
        let arguments = strict::arguments_between(node, ROW_VALUES, ROW_VALUES + LIGHT_ROW_OPTIONAL_VALUES)?;
        let id = &arguments[0];
        let light_id = strict::value_u16(id, "light_id")?;
        let (x, y) = self.cell(&arguments[1], &arguments[2], corner)?;
        let z = self.z(&arguments[3], corner)?;
        let optional = &arguments[ROW_VALUES..];
        let hue = optional.first().map_or(Ok(0), |value| strict::value_u16(value, "hue"))?;
        let intensity_value = optional.get(1);
        let intensity = intensity_value.map(|value| strict::value_f32(value, "intensity")).transpose()?
            .map_or_else(LightIntensity::default, LightIntensity::new);
        let texture_value = strict::property(node, TEXTURE_PROPERTY);
        let scale_value = strict::property(node, SCALE_PROPERTY);
        let texture = texture_value.map(|value| strict::value_u16(value, TEXTURE_PROPERTY)).transpose()?;
        let scale = scale_value.map(|value| strict::value_f32(value, SCALE_PROPERTY)).transpose()?
            .map(LightSpriteScale::new);
        let object = PlacedObject { source: PlacedSource::Scene, map_id: self.map_id, x, y, z, hue,
            flags: ObjectFlags::default(), kind: PlacedKind::Light { light_id, intensity, texture, scale } };
        self.context.check(&object).map_err(|error| {
            let at = match error {
                PlacedError::NotALightIntensity(_) => intensity_value,
                PlacedError::UnknownLightTexture(_) => texture_value,
                PlacedError::NotALightSpriteScale(_) => scale_value,
                _ => None,
            };
            strict::error_at(at.unwrap_or(id).literal.span(), error)
        })?;
        self.make_room(node, std::slice::from_ref(&object))?;
        self.scene.objects.push(object);
        Ok(())
    }

    /// A mobile's `-` row, `body x y z [facing [mount [hue]]]`, its cell counted from `corner` inside an `at`:
    /// facing north on foot when they are left off, at the start of its standing clip. The store's checks of a mobile
    /// (`PlacedContext::check`) point at the facing for a facing past north-west, else at the body.
    fn mobile_row(&mut self, node: &Node<LineSpan>, corner: Option<&Corner>) -> eyre::Result<()> {
        let arguments = strict::arguments_between(node, ROW_VALUES, ROW_VALUES + MOBILE_ROW_OPTIONAL_VALUES)?;
        let body_value = &arguments[0];
        let body = strict::value_u16(body_value, "body")?;
        let (x, y) = self.cell(&arguments[1], &arguments[2], corner)?;
        let z = self.z(&arguments[3], corner)?;
        let optional = &arguments[ROW_VALUES..];
        let facing = optional.first().map_or(Ok(0), |value| strict::value_u8(value, "facing"))?;
        let mount = optional.get(1).map_or(Ok(0), |value| strict::value_u16(value, "mount"))?;
        let hue = optional.get(2).map_or(Ok(0), |value| strict::value_u16(value, "hue"))?;
        let kind = PlacedKind::Mobile { body, facing, mount, clip_secs: ClipSecs::default() };
        let object = PlacedObject { source: PlacedSource::Scene, map_id: self.map_id, x, y, z, hue,
            flags: ObjectFlags::default(), kind };
        self.context.check(&object).map_err(|error| {
            let at = match (error, optional.first()) {
                (PlacedError::NotAFacing(_), Some(facing)) => facing,
                _ => body_value,
            };
            strict::error_at(at.literal.span(), error)
        })?;
        self.make_room(node, std::slice::from_ref(&object))?;
        self.scene.objects.push(object);
        Ok(())
    }

    /// A multi's `-` row, `multi_id x y z [hue]`, its anchor counted from `corner` inside an `at`: the definitions
    /// must hold the multi, and each of its parts must land inside the map and its z band, as the store checks them
    /// (`PlacedContext::check`); those errors point at the id.
    fn multi_row(&mut self, node: &Node<LineSpan>, corner: Option<&Corner>) -> eyre::Result<()> {
        let arguments = strict::arguments_between(node, ROW_VALUES, ROW_VALUES + MULTI_ROW_OPTIONAL_VALUES)?;
        let id = &arguments[0];
        let multi_id = strict::value_u16(id, "id")?;
        let (x, y) = self.cell(&arguments[1], &arguments[2], corner)?;
        let z = self.z(&arguments[3], corner)?;
        let hue = arguments.get(ROW_VALUES).map_or(Ok(0), |value| strict::value_u16(value, "hue"))?;
        let object = PlacedObject { source: PlacedSource::Scene, map_id: self.map_id, x, y, z, hue,
            flags: ObjectFlags::default(), kind: PlacedKind::Multi { multi_id } };
        self.context.check(&object).map_err(|error| strict::error_at(id.literal.span(), error))?;
        self.make_room(node, std::slice::from_ref(&object))?;
        self.scene.objects.push(object);
        Ok(())
    }

    /// An item's `-`, `fill` or `stack` row, its positions counted from `corner` inside an `at`, expanded into its
    /// objects.
    fn item_row(&mut self, node: &Node<LineSpan>, corner: Option<&Corner>) -> eyre::Result<()> {
        let name: &str = &node.node_name;
        let values = match name {
            ROW_NODE => ROW_VALUES,
            FILL_NODE => FILL_VALUES,
            _ => STACK_VALUES,
        };
        let arguments = strict::arguments_between(node, values, values + ROW_OPTIONAL_VALUES)?;
        let graphic = self.graphic(&arguments[0])?;
        let optional = &arguments[values..];
        let hue = optional.first().map_or(Ok(0), |value| strict::value_u16(value, "hue"))?;
        let flags = optional.get(1).map_or(Ok(0), |value| strict::value_u8(value, "flags"))?;
        let object = |x, y, z| PlacedObject { source: PlacedSource::Scene, map_id: self.map_id, x, y, z, hue,
            flags: ObjectFlags(flags), kind: PlacedKind::Item { graphic } };
        let objects: Vec<PlacedObject> = match name {
            ROW_NODE => {
                let (x, y) = self.cell(&arguments[1], &arguments[2], corner)?;
                vec![object(x, y, self.z(&arguments[3], corner)?)]
            }
            FILL_NODE => {
                let (x1, y1) = self.cell(&arguments[1], &arguments[2], corner)?;
                let (x2, y2) = self.cell(&arguments[3], &arguments[4], corner)?;
                let z = self.z(&arguments[5], corner)?;
                for (axis, first, last, value) in [("x", x1, x2, &arguments[3]), ("y", y1, y2, &arguments[4])] {
                    if last < first {
                        return Err(strict::error_at(value.literal.span(), format!(
                            "`fill` runs from {axis} {first} back to {last}: write the smaller corner first")));
                    }
                }
                let cells = (u32::from(x2 - x1) + 1) * (u32::from(y2 - y1) + 1);
                if cells > MAX_FILL_CELLS {
                    return Err(strict::error_at(node.node_name.span(),
                        format!("`fill` covers {cells} cells; the most is {MAX_FILL_CELLS}")));
                }
                (y1..=y2).flat_map(|y| (x1..=x2).map(move |x| (x, y))).map(|(x, y)| object(x, y, z)).collect()
            }
            _ => {
                let (x, y) = self.cell(&arguments[1], &arguments[2], corner)?;
                let (z1, z2) = (self.z(&arguments[3], corner)?, self.z(&arguments[4], corner)?);
                let step = strict::value_i32(&arguments[5], "step")?;
                if step < 1 {
                    return Err(strict::error_at(arguments[5].literal.span(),
                        format!("`stack` takes a step of 1 or more, found {step}")));
                }
                if z2 < z1 {
                    return Err(strict::error_at(arguments[4].literal.span(),
                        format!("`stack` runs from z {z1} back to {z2}: write the lower z first")));
                }
                let tiles = (i32::from(z2) - i32::from(z1)) / step + 1;
                if tiles as u32 > MAX_STACK_TILES {
                    return Err(strict::error_at(node.node_name.span(),
                        format!("`stack` makes {tiles} tiles; the most is {MAX_STACK_TILES}")));
                }
                (0..tiles).map(|tile| object(x, y, (i32::from(z1) + tile * step) as i16)).collect()
            }
        };
        self.make_room(node, &objects)?;
        self.scene.objects.extend(objects);
        Ok(())
    }

    /// Refuses a row whose `objects` would take the file past `MAX_SCENE_OBJECTS_PER_MAP` objects, or past the
    /// `MAX_PLACED_TILES_PER_MAP` tiles a map holds, which the store would refuse with no line to point at; else counts
    /// their tiles.
    fn make_room(&mut self, node: &Node<LineSpan>, objects: &[PlacedObject]) -> eyre::Result<()> {
        if self.scene.objects.len() + objects.len() > MAX_SCENE_OBJECTS_PER_MAP {
            return Err(strict::error_at(node.node_name.span(),
                format!("the file places more than {MAX_SCENE_OBJECTS_PER_MAP} objects, the most a map file may")));
        }
        let multis = self.context.multis.as_deref();
        let tiles = self.tiles + objects.iter().map(|object| object.tile_count(multis)).sum::<usize>();
        if tiles > MAX_PLACED_TILES_PER_MAP {
            return Err(strict::error_at(node.node_name.span(), PlacedError::TooManyTiles(self.map_id)));
        }
        self.tiles = tiles;
        Ok(())
    }

    /// An item id of the tile data.
    fn graphic(&self, value: &Value<LineSpan>) -> eyre::Result<u16> {
        let graphic = strict::value_u16(value, "id")?;
        let item_count = self.context.item_count;
        if u32::from(graphic) >= item_count {
            let error = PlacedError::UnknownGraphic { graphic, item_count };
            return Err(strict::error_at(value.literal.span(), error));
        }
        Ok(graphic)
    }

    /// The cell `x`, `y`, counted from `corner` inside an `at`: it must lie inside the map.
    fn cell(&self, x: &Value<LineSpan>, y: &Value<LineSpan>, corner: Option<&Corner>) -> eyre::Result<(u16, u16)> {
        let given = (strict::value_i32(x, "x")?, strict::value_i32(y, "y")?);
        let MapSizeCells { width, height } = self.bounds.size;
        let (from_x, from_y) = corner.map_or((0, 0), |corner| (corner.x, corner.y));
        let (cell_x, cell_y) = (from_x + i64::from(given.0), from_y + i64::from(given.1));
        let axes =
            [("x", x, cell_x, given.0, width, "width", "column"), ("y", y, cell_y, given.1, height, "height", "row")];
        for (axis, value, cell, offset, limit, side, first) in axes {
            if (0..i64::from(limit)).contains(&cell) {
                continue;
            }
            let message = match corner {
                None => PlacedError::OutsideMap { x: given.0, y: given.1, width, height }.to_string(),
                Some(corner) => {
                    let place = if cell < 0 { format!("before the map's first {first}") }
                        else { format!("past the map's {side} {limit}") };
                    format!("{axis} lands on {cell} (the `at` on line {} {}), {place}", corner.line,
                        signed_offset(i64::from(offset)))
                }
            };
            return Err(strict::error_at(value.literal.span(), message));
        }
        Ok((cell_x as u16, cell_y as u16))
    }

    /// The z `value`, counted from `corner` inside an `at`: it must lie inside the map's z band.
    fn z(&self, value: &Value<LineSpan>, corner: Option<&Corner>) -> eyre::Result<i16> {
        let given = strict::value_i32(value, "z")?;
        let z = corner.map_or(0, |corner| corner.z) + i64::from(given);
        let band = self.bounds.z_band;
        if (i64::from(band.min)..=i64::from(band.max)).contains(&z) {
            return Ok(z as i16);
        }
        let message = match corner {
            None => PlacedError::ZOutsideBand { z: given, map_id: self.map_id, band }.to_string(),
            Some(corner) => format!("z lands on {z} (the `at` on line {} {}), outside map {}'s {}..={}", corner.line,
                signed_offset(i64::from(given)), self.map_id, band.min, band.max),
        };
        Err(strict::error_at(value.literal.span(), message))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::multis::MultiPart;
    use crate::world::placed::tests::{definitions, HOUSE};
    use crate::world::placed::{PlacedMapSlot, HIDDEN_ITEM_HUE};
    use udd_assets::map_metadata::MapZBounds;

    const MAP_WIDTH: u32 = 6144;
    const MAP_HEIGHT: u32 = 4096;
    const ITEM_COUNT: u32 = 0x4000;
    /// A map whose z band reaches past the client files' (a 10-bit map).
    const WIDE_MAP: u8 = 3;
    const WIDE_BAND: MapZBounds = MapZBounds { min: -400, max: 511 };
    const FILE: &str = "scene/map0.kdl";
    /// The client files' z band, as the messages give it.
    const BAND: &str = "map 0's -128..=127";

    fn open(z_band: MapZBounds) -> PlacedMapSlot {
        PlacedMapSlot::Open(PlacedMapBounds { size: MapSizeCells { width: MAP_WIDTH, height: MAP_HEIGHT }, z_band })
    }

    /// Map 0 of the client files' band, map 1 without its statics, map 3 of a wide band; the house's definitions: a
    /// floor on the anchor, a wall 2 east and 1 south, and a part the client does not draw 1 west and 20 up.
    fn context() -> PlacedContext {
        let mut maps = vec![PlacedMapSlot::NoMap; SCENE_MAP_FILE_COUNT];
        maps[0] = open(MapZBounds::CLIENT_FILES);
        maps[1] = PlacedMapSlot::NoStatics;
        maps[usize::from(WIDE_MAP)] = open(WIDE_BAND);
        let part = |x, y, z, drawn| MultiPart { item_id: 1, x, y, z, drawn };
        let house = definitions(vec![part(0, 0, 0, true), part(2, 1, 0, true), part(-1, 0, 20, false)]);
        let (light_ids, light_textures) = crate::world::placed::tests::shipped_lights();
        PlacedContext { maps, item_count: ITEM_COUNT, multis: Some(house), light_ids, light_textures }
    }

    fn scene(text: &str) -> eyre::Result<SceneMap> {
        decode(FILE, text, 0, &context())
    }

    fn error(text: &str) -> String {
        format!("{:#}", scene(text).expect_err("an error"))
    }

    /// Asserts that map 0's file `text` fails with `message` at the 1-based `line` and `column`.
    #[track_caller]
    fn fails(text: &str, (line, column): (usize, usize), message: &str) {
        assert_eq!(error(text), format!("{FILE}: line {line}, column {column}: {message}"));
    }

    /// The items' graphic, cell and z, in order.
    fn items(text: &str) -> Vec<(u16, u16, u16, i16)> {
        scene(text).unwrap_or_else(|error| panic!("{error:#}")).objects.iter()
            .map(|object| match object.kind {
                PlacedKind::Item { graphic } => (graphic, object.x, object.y, object.z),
                kind => panic!("{kind:?} among the items"),
            })
            .collect()
    }

    /// The multis' id, anchor and hue, in order.
    fn multis(text: &str) -> Vec<(u16, (u16, u16, i16), u16)> {
        scene(text).unwrap_or_else(|error| panic!("{error:#}")).objects.iter()
            .filter_map(|object| match object.kind {
                PlacedKind::Multi { multi_id } => Some((multi_id, (object.x, object.y, object.z), object.hue)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_multis_row_takes_its_id_anchor_and_hue_and_every_part_is_checked() {
        let text = "multis {\n    - 0x64 1 200 0\n    at 100 200 10 {\n        - 0x64 1 -2 -10 0x21\n    }\n}\n";
        assert_eq!(multis(text), [(HOUSE, (1, 200, 0), 0), (HOUSE, (101, 198, 0), 0x21)]);
        let decoded = scene("multis {\n    - 0x64 1 200 0\n}\n").unwrap();
        assert_eq!(decoded.objects, [PlacedObject { source: PlacedSource::Scene, map_id: 0, x: 1, y: 200, z: 0, hue: 0,
            flags: ObjectFlags::default(), kind: PlacedKind::Multi { multi_id: HOUSE } }]);
        // Each part where it lands, the hidden one too.
        fails("multis {\n    - 0x64 0 200 0\n}\n", (2, 7),
            "multi 0x0064 has a part on the cell -1,200, outside the map's 6144x4096 cells");
        fails("multis {\n    - 0x64 6142 200 0\n}\n", (2, 7),
            "multi 0x0064 has a part on the cell 6144,201, outside the map's 6144x4096 cells");
        fails("multis {\n    - 0x64 10 10 110\n}\n", (2, 7),
            &format!("multi 0x0064 has a part at z 130, outside {BAND}"));
        fails("multis {\n    - 0x65 10 10 0\n}\n", (2, 7), "multi 0x0065 has no parts in multis.uddp");
        fails("multis {\n    - 0x64 6144 10 0\n}\n", (2, 12), "cell 6144,10 is outside the map's 6144x4096 cells");
        fails("multis {\n    - 0x64 1 2 3 0 0\n}\n", (2, 20), "`-` takes 4 to 5 arguments, found 6");
        fails("multis {\n    fill 0x64 1 2 3 4 0\n}\n", (2, 5),
            "unknown node `fill` in `multis`: expected `-` or `at`");
        fails("multis {\n    at 1 2 3 {\n        stack 0x64 0 0 0 9 3\n    }\n}\n", (3, 9),
            "unknown node `stack` in `at`: expected `-`");
        let without = PlacedContext { multis: None, ..context() };
        let error = decode(FILE, "multis {\n    - 0x64 1 200 0\n}\n", 0, &without).unwrap_err();
        assert_eq!(format!("{error:#}"), format!("{FILE}: line 2, column 7: {}", PlacedError::NoMultiDefinitions));
        assert_eq!(multis("/- multis {\n    - 0x65 1 200 0\n}\nitems {\n}\n"), []);
    }

    /// The mobiles' body, cell, z, facing, mount and hue, in order.
    fn mobiles(text: &str) -> Vec<(u16, (u16, u16, i16), u8, u16, u16)> {
        scene(text).unwrap_or_else(|error| panic!("{error:#}")).objects.iter()
            .filter_map(|object| match object.kind {
                PlacedKind::Mobile { body, facing, mount, .. } =>
                    Some((body, (object.x, object.y, object.z), facing, mount, object.hue)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_mobiles_row_takes_its_body_cell_and_z_and_may_leave_off_its_facing_mount_and_hue() {
        let text = "mobiles {
    - 0x190 10 20 0
    - 0x190 10 20 0 4
    - 0x190 10 20 0 4 0xC8
    \
            at 100 200 7 {
        - 0x191 1 -2 3 2 0 0x21
    }
}
";
        assert_eq!(mobiles(text), [(0x190, (10, 20, 0), 0, 0, 0), (0x190, (10, 20, 0), 4, 0, 0),
            (0x190, (10, 20, 0), 4, 0xC8, 0), (0x191, (101, 198, 10), 2, 0, 0x21)]);
        let decoded = scene("mobiles {
    - 0x190 10 20 0
}
").unwrap();
        assert_eq!(decoded.objects, [PlacedObject { source: PlacedSource::Scene, map_id: 0, x: 10, y: 20, z: 0,
            hue: 0, flags: ObjectFlags::default(),
            kind: PlacedKind::Mobile { body: 0x190, facing: 0, mount: 0, clip_secs: ClipSecs::default() } }]);
        assert_eq!(decoded.objects[0].tile_count(None), 0);
        fails("mobiles {
    - 0 10 20 0
}
", (2, 7), &PlacedError::NoBody.to_string());
        fails("mobiles {
    - 0x190 10 20 0 8
}
", (2, 21), &PlacedError::NotAFacing(8).to_string());
        let wide_facing = error("mobiles {
    - 0x190 10 20 0 0x100
}
");
        assert!(wide_facing.starts_with(&format!("{FILE}: line 2, column 21: facing: not a u8")), "{wide_facing}");
        fails("mobiles {
    - 0x190 6144 20 0
}
", (2, 13), "cell 6144,20 is outside the map's 6144x4096 cells");
        fails("mobiles {
    - 0x190 10 20 300
}
", (2, 19), &format!("z 300 is outside {BAND}"));
        fails("mobiles {
    - 1 2 3 4 0 0 0 0
}
", (2, 21), "`-` takes 4 to 7 arguments, found 8");
        fails("mobiles {
    fill 1 2 3 4 5 6
}
", (2, 5),
            "unknown node `fill` in `mobiles`: expected `-` or `at`");
        fails("mobiles {
}
mobiles {
}
", (3, 1), "`mobiles` is given already, on line 1");
    }

    /// The lights' id, cell, z, hue, intensity, texture and scale, in order.
    fn lights(text: &str) -> Vec<(u16, (u16, u16, i16), u16, f32, Option<u16>, Option<f32>)> {
        scene(text).unwrap_or_else(|error| panic!("{error:#}")).objects.iter()
            .filter_map(|object| match object.kind {
                PlacedKind::Light { light_id, intensity, texture, scale } => {
                    let scale = scale.map(|scale| scale.get());
                    Some((light_id, (object.x, object.y, object.z), object.hue, intensity.get(), texture, scale))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_lights_row_takes_its_id_cell_and_z_and_may_leave_off_its_hue_intensity_texture_and_scale() {
        let text = "lights {
    - 2 10 20 0
    - 2 10 20 0 0x21
    - 2 10 20 0 0x21 0.5
    - 29 10 20 0 0 2 texture=25 scale=1.5
    at 100 200 7 {
        - 1 1 -2 3 scale=3
    }
}
";
        assert_eq!(lights(text), [(2, (10, 20, 0), 0, 1.0, None, None), (2, (10, 20, 0), 0x21, 1.0, None, None),
            (2, (10, 20, 0), 0x21, 0.5, None, None), (29, (10, 20, 0), 0, 2.0, Some(25), Some(1.5)),
            (1, (101, 198, 10), 0, 1.0, None, Some(3.0))]);
        let decoded = scene("lights {\n    - 2 10 20 0\n}\n").unwrap();
        assert_eq!(decoded.objects, [PlacedObject { source: PlacedSource::Scene, map_id: 0, x: 10, y: 20, z: 0, hue: 0,
            flags: ObjectFlags::default(), kind: PlacedKind::Light { light_id: 2, intensity: LightIntensity::default(),
                texture: None, scale: None } }]);
        assert_eq!(decoded.objects[0].tile_count(None), 0);
        // The store's checks point at the value they refuse.
        fails("lights {\n    - 43 10 20 0\n}\n", (2, 7), &PlacedError::UnknownLight(43).to_string());
        fails("lights {\n    - 2 10 20 0 0 0\n}\n", (2, 19),
            &PlacedError::NotALightIntensity(LightIntensity::new(0.0)).to_string());
        fails("lights {\n    - 2 10 20 0 0 4.5\n}\n", (2, 19),
            &PlacedError::NotALightIntensity(LightIntensity::new(4.5)).to_string());
        fails("lights {\n    - 2 10 20 0 texture=5\n}\n", (2, 25), &PlacedError::UnknownLightTexture(5).to_string());
        fails("lights {\n    - 2 10 20 0 scale=0.1\n}\n", (2, 23),
            &PlacedError::NotALightSpriteScale(LightSpriteScale::new(0.1)).to_string());
        fails("lights {\n    - 2 6144 20 0\n}\n", (2, 9), "cell 6144,20 is outside the map's 6144x4096 cells");
        fails("lights {\n    - 2 10 20 300\n}\n", (2, 15), &format!("z 300 is outside {BAND}"));
        // The shape: two properties on its `-` rows alone, numbers, no `fill` or `stack`.
        fails("lights {\n    - 2 10 20 0 size=2\n}\n", (2, 17),
            "unknown property `size` of `-`: expected `texture` or `scale`");
        fails("lights {\n    - 2 10 20 0 scale=\"big\"\n}\n", (2, 23), "scale: expected a number");
        fails("lights {\n    - 2 10 20 0 texture=(u16)25\n}\n", (2, 25), "type annotations are not read");
        fails("lights {\n    - 2 10 20 0 0 1 0\n}\n", (2, 21), "`-` takes 4 to 6 arguments, found 7");
        fails("lights {\n    at 1 2 3 scale=2 {\n    }\n}\n", (2, 14), "`at` takes no properties, found `scale`");
        fails("lights {\n    fill 2 1 2 3 4 0\n}\n", (2, 5), "unknown node `fill` in `lights`: expected `-` or `at`");
        fails("items {\n    - 1 2 3 4 scale=2\n}\n", (2, 15), "`-` takes no properties, found `scale`");
        let without = PlacedContext { light_ids: None, ..context() };
        let error = decode(FILE, "lights {\n    - 2 10 20 0\n}\n", 0, &without).unwrap_err();
        assert_eq!(format!("{error:#}"), format!("{FILE}: line 2, column 7: {}", PlacedError::NoLightShapes));
    }

    #[test]
    fn a_row_takes_its_id_cell_and_z_and_may_leave_off_its_hue_and_flags() {
        let decoded = scene("items {\n    - 0x0EED 10 20 0\n    - 1 2 3 4 0x21\n    - 1 2 3 4 0x21 0x80\n}\n").unwrap();
        let object = |x, y, z, hue, flags| PlacedObject { source: PlacedSource::Scene, map_id: 0, x, y, z, hue,
            flags: ObjectFlags(flags), kind: PlacedKind::Item { graphic: 1 } };
        assert_eq!(decoded.base, SceneBase::World);
        let coins = PlacedObject { kind: PlacedKind::Item { graphic: 0x0EED }, ..object(10, 20, 0, 0, 0) };
        assert_eq!(decoded.objects[0], coins);
        assert_eq!(decoded.objects[1..], [object(2, 3, 4, 0x21, 0), object(2, 3, 4, 0x21, 0x80)]);
        assert_ne!(decoded.objects[2].hue, HIDDEN_ITEM_HUE, "the file keeps the hue; the store draws a hidden one");
        fails("items {\n    - 1 2 3\n}\n", (2, 5), "`-` takes 4 to 6 arguments, found 3");
        fails("items {\n    - 1 2 3 4 5 6 7\n}\n", (2, 19), "`-` takes 4 to 6 arguments, found 7");
        assert_eq!(items("items {\n    - 0x10 0o10 0b10 -0x8\n}\n"), [(16, 8, 2, -8)]);
    }

    #[test]
    fn the_world_checks_name_the_value_at_fault() {
        fails("items {\n    - 1 2 3 300\n}\n", (2, 13), &format!("z 300 is outside {BAND}"));
        fails("items {\n    - 1 6144 3 0\n}\n", (2, 9), "cell 6144,3 is outside the map's 6144x4096 cells");
        fails("items {\n    - 1 2 -3 0\n}\n", (2, 11), "cell 2,-3 is outside the map's 6144x4096 cells");
        fails("items {\n    - 0x4000 2 3 0\n}\n", (2, 7), "item 0x4000 is past tiledata's 0x4000 items");
        assert_eq!(error("items {\n    - 0x10000 2 3 0\n}\n").split(": ").nth(1), Some("line 2, column 7"));
        assert_eq!(format!("{:#}", decode(FILE, "", 1, &context()).unwrap_err()),
            format!("{FILE}: map 1 has no statics package, so placed objects cannot be drawn there"));
        // A negative z where the map's band allows it.
        let wide = decode(FILE, "items {\n    - 1 2 3 -300\n    - 1 2 3 400\n}\n", WIDE_MAP, &context()).unwrap();
        assert_eq!(wide.objects.iter().map(|object| object.z).collect::<Vec<_>>(), [-300, 400]);
    }

    #[test]
    fn a_fill_covers_its_corners_row_by_row() {
        assert_eq!(items("items {\n    fill 7 10 20 12 21 5\n}\n"),
            [(7, 10, 20, 5), (7, 11, 20, 5), (7, 12, 20, 5), (7, 10, 21, 5), (7, 11, 21, 5), (7, 12, 21, 5)]);
        fails("items {\n    fill 7 1405 20 1400 21 0\n}\n", (2, 20),
            "`fill` runs from x 1405 back to 1400: write the smaller corner first");
        fails("items {\n    fill 7 0 0 64 64 0\n}\n", (2, 5), "`fill` covers 4225 cells; the most is 4096");
        assert_eq!(items("items {\n    fill 7 0 0 63 63 0\n}\n").len(), MAX_FILL_CELLS as usize);
    }

    #[test]
    fn a_stack_rises_by_its_step_up_to_its_top() {
        assert_eq!(items("items {\n    stack 9 1 2 0 9 3 0x21\n}\n"),
            [(9, 1, 2, 0), (9, 1, 2, 3), (9, 1, 2, 6), (9, 1, 2, 9)]);
        fails("items {\n    stack 9 1 2 0 9 0\n}\n", (2, 21), "`stack` takes a step of 1 or more, found 0");
        fails("items {\n    stack 9 1 2 9 0 3\n}\n", (2, 19),
            "`stack` runs from z 9 back to 0: write the lower z first");
        let tall = decode(FILE, "items {\n    stack 9 1 2 -300 300 1\n}\n", WIDE_MAP, &context()).unwrap_err();
        assert_eq!(format!("{tall:#}"), format!("{FILE}: line 2, column 5: `stack` makes 601 tiles; the most is 256"));
    }

    #[test]
    fn an_at_blocks_rows_count_from_its_corner() {
        let text = "items {\n    at 100 200 10 {\n        - 1 -2 3 -4\n        fill 2 0 0 1 0 1\n        \
            stack 3 0 0 0 4 2\n    }\n}\n";
        assert_eq!(items(text), [(1, 98, 203, 6), (2, 100, 200, 11), (2, 101, 200, 11), (3, 100, 200, 10),
            (3, 100, 200, 12), (3, 100, 200, 14)]);
        assert_eq!(items("items {\n    at 1 2 3 {\n        /- - 1 0 0 0\n    }\n}\n"), []);
        fails("items {\n    at 1 2 3 {\n        at 0 0 0 {\n        }\n    }\n}\n", (3, 9), "`at` blocks do not nest");
        fails("items {\n    at 6000 2 3 {\n        - 1 145 0 0\n    }\n}\n", (3, 13),
            "x lands on 6145 (the `at` on line 2 plus 145), past the map's width 6144");
        fails("items {\n    at 1 2 3 {\n        - 1 0 -5 0\n    }\n}\n", (3, 15),
            "y lands on -3 (the `at` on line 2 minus 5), before the map's first row");
        fails("items {\n    at 1 2 120 {\n        - 1 0 0 10\n    }\n}\n", (3, 17),
            &format!("z lands on 130 (the `at` on line 2 plus 10), outside {BAND}"));
        fails("items {\n    at 1 2 200 {\n    }\n}\n", (2, 12), &format!("z 200 is outside {BAND}"));
        fails("items {\n    fill 1 0 0 1 1 0 {\n        - 1 0 0 0\n    }\n}\n", (3, 9),
            "`fill` takes no children, found `-`");
    }

    #[test]
    fn the_shape_is_checked_with_the_names_allowed() {
        fails("effects {\n}\n", (1, 1), "unknown node `effects` at the top level: expected one of `base`, `items`, \
            `multis`, `mobiles`, `lights`");
        fails("lights {\n}\nlights {\n}\n", (3, 1), "`lights` is given already, on line 1");
        fails("multis {\n}\nmultis {\n}\n", (3, 1), "`multis` is given already, on line 1");
        fails("items {\n}\nbase \"land\"\nitems {\n}\n", (4, 1), "`items` is given already, on line 1");
        fails("items {\n    - 1 2 3 4 hue=5\n}\n", (2, 15), "`-` takes no properties, found `hue`");
        fails("items {\n    - 1 2 3 (u8)4\n}\n", (2, 13), "type annotations are not read");
        fails("items {\n    - 1 2 3 \"4\"\n}\n", (2, 13), "z: expected an integer");
        fails("items {\n    pile 1 2 3 4\n}\n", (2, 5),
            "unknown node `pile` in `items`: expected one of `-`, `fill`, `stack`, `at`");
        assert_eq!(scene("base \"land\"\n").unwrap().base, SceneBase::Land);
        assert_eq!(scene("/- base \"land\"\n").unwrap(), SceneMap::default());
        fails("base \"flat\"\n", (1, 6), "`base \"flat\"` is not available yet; use \"world\" or \"land\"");
    }

    #[test]
    fn a_file_places_at_most_its_share_of_objects() {
        let fills = MAX_SCENE_OBJECTS_PER_MAP / MAX_FILL_CELLS as usize;
        let mut text = String::from("items {\n");
        for _ in 0..fills {
            text.push_str("    fill 1 0 0 63 63 0\n");
        }
        assert_eq!(items(&format!("{text}}}\n")).len(), MAX_SCENE_OBJECTS_PER_MAP);
        let message = format!("the file places more than {MAX_SCENE_OBJECTS_PER_MAP} objects, the most a map file may");
        fails(&format!("{text}    - 1 0 0 0\n}}\n"), (fills + 2, 5), &message);
        // A multi counts as one object, whatever its parts, and a light as one.
        fails(&format!("{text}}}\nmultis {{\n    - 0x64 10 10 0\n}}\n"), (fills + 4, 5), &message);
        fails(&format!("{text}}}\nlights {{\n    - 2 10 10 0\n}}\n"), (fills + 4, 5), &message);
    }

    /// The tiles the store holds per map bound a file too, a multi counting one per part: the row that crosses the
    /// bound is refused, not the whole file at apply time.
    #[test]
    fn a_file_places_at_most_the_tiles_a_map_holds() {
        let part = MultiPart { item_id: 1, x: 0, y: 0, z: 0, drawn: true };
        let half = definitions(vec![part; MAX_PLACED_TILES_PER_MAP / 2]);
        let context = PlacedContext { multis: Some(half), ..context() };
        let text = "multis {\n    - 0x64 10 10 0\n    - 0x64 10 10 0\n}\n";
        assert_eq!(decode(FILE, text, 0, &context).unwrap().objects.len(), 2);
        let over = format!("{text}items {{\n    - 1 0 0 0\n}}\n");
        let error = decode(FILE, &over, 0, &context).expect_err("one tile over");
        assert_eq!(format!("{error:#}"), format!("{FILE}: line 6, column 5: {}", PlacedError::TooManyTiles(0)));
    }

    /// The example the user docs show (docs/scene_example/map0.kdl) decodes, so it cannot rot.
    #[test]
    fn the_shipped_example_decodes() {
        const EXAMPLE: &str = include_str!("../../../docs/scene_example/map0.kdl");
        const FLOOR: usize = 36;
        const AT_FLOOR: usize = 25;
        const ITEMS: usize = 2 + FLOOR + 4 + 2 + AT_FLOOR;
        const MULTIS: usize = 2;
        const MOBILES: usize = 3;
        const LIGHTS: usize = 5;
        let decoded = scene(EXAMPLE).unwrap_or_else(|error| panic!("{error:#}"));
        assert_eq!(decoded.base, SceneBase::World);
        assert_eq!(decoded.objects.len(), ITEMS + MULTIS + MOBILES + LIGHTS);
        assert_eq!((decoded.objects[1].hue, decoded.objects[1].flags), (0x0021, ObjectFlags(0x20)));
        let last_item = decoded.objects[ITEMS - 1];
        assert_eq!((last_item.x, last_item.y, last_item.z), (1502, 1602, 10));
        assert_eq!(multis(EXAMPLE), [(HOUSE, (1520, 1620, 0), 0), (HOUSE, (1530, 1620, 0), 0x0021)]);
        assert_eq!(mobiles(EXAMPLE), [(0x0190, (1412, 1600, 0), 0, 0, 0), (0x0190, (1413, 1600, 0), 4, 0x00C8, 0),
            (0x0191, (1521, 1621, 7), 2, 0, 0x0021)]);
        assert_eq!(lights(EXAMPLE), [(1, (1414, 1600, 0), 0, 1.0, None, None),
            (1, (1416, 1600, 0), 0x0021, 1.0, None, None), (1, (1418, 1600, 0), 0, 2.0, None, None),
            (29, (1420, 1604, 0), 0, 1.0, Some(28), Some(1.5)), (2, (1521, 1622, 17), 0, 1.0, None, None)]);
    }
}
