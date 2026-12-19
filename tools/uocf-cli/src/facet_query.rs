//! `facet list-area`, `facet count-statics` and `facet find-cells`: which land and statics a place of a facet holds, how often
//! each graphic is placed, and which cells hold a static in a given relation to another one or to the land. The facet
//! is read as `facet convert` reads its source (a Classic client folder or files, with the difs its client applies, or an
//! Enhanced Client or Kingdom Reborn package); the tile heights, names and flags come from `tiledata.mul`.
//!
//! Only the records go to stdout, one line each (a JSON object with `--json`); what was read and the totals go to stderr.

use std::collections::{HashMap, HashSet};
use std::io::{self, BufWriter, ErrorKind, Write};
use std::path::{Path, PathBuf};

use clap::Args;
use color_eyre::eyre::{self, WrapErr};
use serde_json::{json, Value};
use uocf::classic::facet_sources::ClassicFacetSources;
use uocf::classic::map::{MapBlock, MapSizeCells};
use uocf::classic::tiledata::TileData;
use uocf::classic::world::{CellRect, ClassicWorld};
use uocf::enhanced::facet_package::EcFacetPackage;
use uocf::enhanced::facet_sector::{square_index, SECTOR_SIDE};
use uocf::enhanced::tileart::TaeFlag;
use uocf::facet_convert::{classic_files, dif_options, SOURCE_MAP_FORMATS};
use uocf::utils::path::find_file_ignoring_case;

use crate::facet::{open_facet, parse_list, parse_number, CliMapEdition};
use crate::facet_convert::{source_size, DifMode};

const TILEDATA_NAME: &str = "tiledata.mul";
/// Separates the two ends of a range.
const RANGE_SEPARATOR: &str = "..";
const RECT_FIELDS: usize = 4;
const POINT_FIELDS: usize = 2;
/// How the dif message names the option that applies them all.
const BAKE_DIFS_HINT: &str = "pass --difs bake";

/// An inclusive range of numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NumberRange {
    min: i64,
    max: i64,
}

impl NumberRange {
    fn contains(self, value: impl Into<i64>) -> bool {
        (self.min..=self.max).contains(&value.into())
    }
}

/// Parses `N`, `MIN..MAX`, `MIN..` or `..MAX`, decimal or `0x` hexadecimal, both ends included.
fn parse_range(text: &str) -> Result<NumberRange, String> {
    let number = |text: &str| parse_number::<i64>(text).map_err(|error| format!("{error:#}"));
    let range = match text.split_once(RANGE_SEPARATOR) {
        None => {
            let value = number(text)?;
            NumberRange { min: value, max: value }
        }
        Some((min, max)) => NumberRange {
            min: if min.is_empty() { i64::MIN } else { number(min)? },
            max: if max.is_empty() { i64::MAX } else { number(max)? },
        },
    };
    if range.min > range.max {
        return Err(format!("{text}: the range is empty, its first end is above the last"));
    }
    Ok(range)
}

/// The named tile flags, one bit each, from the lowest. The names are the tileart's, whose flags have the layout of
/// `tiledata.mul`'s.
fn flag_names() -> impl Iterator<Item = (&'static str, u64)> {
    TaeFlag::all().iter_names().map(|(name, flag)| (name, flag.bits())).filter(|(_, bits)| bits.is_power_of_two())
}

fn parse_flag(text: &str) -> Result<u64, String> {
    let text = text.trim();
    flag_names().find(|(name, _)| name.eq_ignore_ascii_case(text)).map(|(_, bits)| bits).ok_or_else(|| {
        format!("unknown tile flag {text:?}; the flags are {}", flag_names().map(|(name, _)| name).collect::<Vec<_>>().join(", "))
    })
}

fn parse_rect(text: &str) -> Result<CellRect, String> {
    let [x0, y0, x1, y1] = parse_cells::<RECT_FIELDS>(text)?;
    if x0 > x1 || y0 > y1 {
        return Err(format!("{text}: the first corner must be the one with the lowest x and y"));
    }
    Ok(CellRect { x0, y0, x1, y1 })
}

fn parse_point(text: &str) -> Result<(u32, u32), String> {
    parse_cells::<POINT_FIELDS>(text).map(|[x, y]| (x, y))
}

fn parse_cells<const N: usize>(text: &str) -> Result<[u32; N], String> {
    let values = parse_list::<N>(text).map_err(|error| format!("{error:#}"))?;
    if values.iter().any(|&value| u32::try_from(value).is_err()) {
        return Err(format!("{text}: not cells of a map"));
    }
    Ok(values.map(|value| value as u32))
}

/// The facet read.
#[derive(Args, Debug)]
pub struct SourceArgs {
    /// Classic client folder (mapN.mul or mapNLegacyMUL.uop, staidxN.mul, staticsN.mul, the dif files, tiledata.mul;
    /// client.exe for the size and the dif usage).
    #[arg(long, conflicts_with_all = ["map", "uop"], required_unless_present_any = ["map", "uop"])]
    client_dir: Option<PathBuf>,
    /// Classic map (mapN.mul or mapNLegacyMUL.uop, or its x edition), with --staidx and --statics.
    #[arg(long, requires_all = ["staidx", "statics"], conflicts_with = "uop")]
    map: Option<PathBuf>,
    /// Classic staidxN.mul read with --map.
    #[arg(long)]
    staidx: Option<PathBuf>,
    /// Classic staticsN.mul read with --map.
    #[arg(long)]
    statics: Option<PathBuf>,
    /// Facet package (facetN.uop or facetNx.uop; Enhanced Client or Kingdom Reborn, detected). Needs --tiledata.
    #[arg(long, requires = "tiledata", conflicts_with_all = ["map_edition", "difs", "size"])]
    uop: Option<PathBuf>,
    /// The tiledata.mul that gives the heights, names and flags (default: the one next to the Classic map).
    #[arg(long)]
    tiledata: Option<PathBuf>,
    /// Facet index: 0 Felucca, 1 Trammel, 2 Ilshenar, 3 Malas, 4 Tokuno, 5 Ter Mur (the base index for an x edition).
    #[arg(long)]
    facet: u8,
    /// Classic edition read from --client-dir.
    #[arg(long = "map-edition", value_enum, default_value_t = CliMapEdition::Standard, conflicts_with = "map")]
    map_edition: CliMapEdition,
    /// Classic difs.
    #[arg(long, value_enum, default_value_t = DifMode::Auto)]
    difs: DifMode,
    /// Classic map size WxH, for a map no client.exe size table describes (default: the folder's client.exe size
    /// table, else the size the map file holds for the facet's height).
    #[arg(long)]
    size: Option<String>,
}

/// The cells looked at: the whole facet unless told otherwise.
#[derive(Args, Debug)]
pub struct AreaArgs {
    /// Only the cells of this rectangle, both corners included.
    #[arg(long, value_name = "X0,Y0,X1,Y1", value_parser = parse_rect, allow_hyphen_values = true)]
    rect: Option<CellRect>,
    /// Sort by the distance from this cell: the larger of the x and y differences.
    #[arg(long, value_name = "X,Y", value_parser = parse_point, allow_hyphen_values = true)]
    near: Option<(u32, u32)>,
    /// Only the cells up to this distance from --near.
    #[arg(long, value_name = "CELLS", requires = "near", conflicts_with = "rect")]
    radius: Option<u32>,
}

/// Which statics: the ones that pass every option given.
#[derive(Args, Debug)]
pub struct StaticArgs {
    /// Graphics, comma-separated ids or ranges: 0x013A or 0x0B00..0x0B05.
    #[arg(long, value_name = "IDS", value_delimiter = ',', value_parser = parse_range)]
    graphic: Vec<NumberRange>,
    /// Tile flags the static must have, all of them: Roof or Background,Surface.
    #[arg(long, value_name = "FLAGS", value_delimiter = ',', value_parser = parse_flag)]
    flag: Vec<u64>,
    /// Tile flags the static must not have, none of them.
    #[arg(long, value_name = "FLAGS", value_delimiter = ',', value_parser = parse_flag)]
    without_flag: Vec<u64>,
    /// Text the tile name holds, in any case.
    #[arg(long, value_name = "TEXT")]
    name: Option<String>,
    /// Text the tile name must not hold, in any case (nodraw leaves out the tiles that are never drawn).
    #[arg(long, value_name = "TEXT")]
    not_name: Option<String>,
    /// The z of the static's base: 20, 20..40, 20.. or ..-5.
    #[arg(long, value_name = "RANGE", value_parser = parse_range, allow_hyphen_values = true)]
    z: Option<NumberRange>,
    /// The tile height (not halved for a Bridge).
    #[arg(long, value_name = "RANGE", value_parser = parse_range, allow_hyphen_values = true)]
    height: Option<NumberRange>,
}

/// The other static the cell must hold too, and how it lies to the first.
#[derive(Args, Debug)]
pub struct OtherArgs {
    /// Graphics of the other static, as --graphic.
    #[arg(long, value_name = "IDS", value_delimiter = ',', value_parser = parse_range)]
    other_graphic: Vec<NumberRange>,
    /// Tile flags the other static must have, all of them.
    #[arg(long, value_name = "FLAGS", value_delimiter = ',', value_parser = parse_flag)]
    other_flag: Vec<u64>,
    /// Tile flags the other static must not have, none of them.
    #[arg(long, value_name = "FLAGS", value_delimiter = ',', value_parser = parse_flag)]
    other_without_flag: Vec<u64>,
    /// Text the other static's tile name holds, in any case.
    #[arg(long, value_name = "TEXT")]
    other_name: Option<String>,
    /// Text the other static's tile name must not hold, in any case.
    #[arg(long, value_name = "TEXT")]
    other_not_name: Option<String>,
    /// The z of the other static's base.
    #[arg(long, value_name = "RANGE", value_parser = parse_range, allow_hyphen_values = true)]
    other_z: Option<NumberRange>,
    /// The other static's tile height.
    #[arg(long, value_name = "RANGE", value_parser = parse_range, allow_hyphen_values = true)]
    other_height: Option<NumberRange>,
    /// The other static's z less the static's: 1.. is above its base, ..-1 below it.
    #[arg(long, value_name = "RANGE", value_parser = parse_range, allow_hyphen_values = true)]
    other_dz: Option<NumberRange>,
    /// The other static's z lies inside the static: above its base and below its top (z + height).
    #[arg(long)]
    other_inside: bool,
    /// The land's z less the static's: 1.. is a static whose base lies under the land, ..-20 one 20 or more over it.
    #[arg(long, value_name = "RANGE", value_parser = parse_range, allow_hyphen_values = true)]
    land_dz: Option<NumberRange>,
}

/// How many records are printed, and how.
#[derive(Args, Debug)]
pub struct OutputArgs {
    /// Print only the first N.
    #[arg(long, value_name = "N")]
    limit: Option<usize>,
    /// Print a JSON object a line.
    #[arg(long)]
    json: bool,
}

/// The shared option of the two commands that list statics.
#[derive(Args, Debug)]
pub struct SpreadArgs {
    /// Print only the first static of each SIDE x SIDE square of the map, to get places apart from each other.
    #[arg(long, value_name = "SIDE", value_parser = clap::value_parser!(u32).range(1..))]
    one_per: Option<u32>,
}

#[derive(Args, Debug)]
pub struct ListAreaArgs {
    #[command(flatten)]
    source: SourceArgs,
    #[command(flatten)]
    area: AreaArgs,
    #[command(flatten)]
    filter: StaticArgs,
    /// List the land of every cell too, whatever the filters (needs --rect or --radius).
    #[arg(long, conflicts_with = "one_per")]
    land: bool,
    #[command(flatten)]
    spread: SpreadArgs,
    #[command(flatten)]
    output: OutputArgs,
}

#[derive(Args, Debug)]
pub struct CountStaticsArgs {
    #[command(flatten)]
    source: SourceArgs,
    #[command(flatten)]
    area: AreaArgs,
    #[command(flatten)]
    filter: StaticArgs,
    /// Count by SIDE x SIDE square of the map instead of by graphic, to find where the most statics are.
    #[arg(long, value_name = "SIDE", value_parser = clap::value_parser!(u32).range(1..))]
    squares: Option<u32>,
    #[command(flatten)]
    output: OutputArgs,
}

#[derive(Args, Debug)]
pub struct FindCellsArgs {
    #[command(flatten)]
    source: SourceArgs,
    #[command(flatten)]
    area: AreaArgs,
    #[command(flatten)]
    filter: StaticArgs,
    #[command(flatten)]
    other: OtherArgs,
    #[command(flatten)]
    spread: SpreadArgs,
    #[command(flatten)]
    output: OutputArgs,
}

/// A static of a cell.
#[derive(Clone, Copy, Debug)]
struct PlacedStatic {
    graphic: u32,
    z: i16,
    hue: u32,
}

struct Cell<'a> {
    x: u32,
    y: u32,
    /// The Classic land id, also in a Kingdom Reborn package.
    land: u16,
    land_z: i16,
    /// In the order of the file.
    statics: &'a [PlacedStatic],
}

/// What a tile is, from `tiledata.mul`; a graphic it does not have is nameless, flat and without flags.
struct Tile<'a> {
    name: &'a str,
    height: u8,
    flags: u64,
}

impl Tile<'_> {
    fn flag_names(&self) -> Vec<&'static str> {
        flag_names().filter(|(_, bits)| self.flags & bits != 0).map(|(name, _)| name).collect()
    }
}

enum FacetData {
    Classic(ClassicWorld),
    Package(EcFacetPackage),
}

/// The facet and its tiles.
struct Facet {
    data: FacetData,
    tiledata: TileData,
}

impl Facet {
    fn open(args: &SourceArgs) -> eyre::Result<Self> {
        let (data, dir) = match (&args.uop, &args.client_dir, &args.map) {
            (Some(uop), ..) => {
                let package = open_facet(uop, args.facet)?;
                let (geometry, dialect) = (package.geometry(), package.dialect());
                eprintln!("Reading facet {} ({dialect:?}, {}x{}) from {}.", args.facet, geometry.width, geometry.height, uop.display());
                (FacetData::Package(package), None)
            }
            (None, Some(dir), _) => {
                let difs = dif_options(args.difs.into(), dir, u32::from(args.facet), BAKE_DIFS_HINT, &mut print_note);
                let dirs = std::slice::from_ref(dir);
                let sources =
                    ClassicFacetSources::resolve(dirs, u32::from(args.facet), &SOURCE_MAP_FORMATS, difs, args.map_edition.into())?;
                (load_classic(args, &sources, dir)?, Some(dir.clone()))
            }
            (None, None, Some(map)) => {
                let dir = map.parent().map(Path::to_path_buf).unwrap_or_default();
                let difs = dif_options(args.difs.into(), &dir, u32::from(args.facet), BAKE_DIFS_HINT, &mut print_note);
                let sources = classic_files(
                    u32::from(args.facet),
                    map,
                    args.staidx.as_ref().expect("clap requires --staidx with --map"),
                    args.statics.as_ref().expect("clap requires --statics with --map"),
                    difs,
                );
                (load_classic(args, &sources, &dir)?, Some(dir))
            }
            (None, None, None) => unreachable!("clap requires --client-dir, --map or --uop"),
        };
        let tiledata = match (&args.tiledata, dir) {
            (Some(path), _) => path.clone(),
            (None, Some(dir)) => find_file_ignoring_case(&dir, TILEDATA_NAME)
                .ok_or_else(|| eyre::eyre!("{} has no {TILEDATA_NAME}; pass --tiledata", dir.display()))?,
            (None, None) => unreachable!("clap requires --tiledata with --uop"),
        };
        let tiledata = TileData::load(tiledata.clone()).wrap_err_with(|| format!("load {}", tiledata.display()))?;
        Ok(Self { data, tiledata })
    }

    fn size(&self) -> MapSizeCells {
        match &self.data {
            FacetData::Classic(world) => world.size_cells(),
            FacetData::Package(package) => {
                let geometry = package.geometry();
                MapSizeCells { width: geometry.width, height: geometry.height }
            }
        }
    }

    fn item(&self, graphic: u32) -> Tile<'_> {
        match self.tiledata.item_tiles().get(graphic as usize) {
            Some(tile) => {
                Tile { name: tile.name_ascii(), height: tile.height_raw() as u8, flags: tile.flags.internal_flags }
            }
            None => Tile { name: "", height: 0, flags: 0 },
        }
    }

    fn land(&self, id: u16) -> Tile<'_> {
        match self.tiledata.land_tiles().get(usize::from(id)) {
            Some(tile) => Tile { name: tile.name_ascii(), height: 0, flags: tile.flags.internal_flags },
            None => Tile { name: "", height: 0, flags: 0 },
        }
    }

    /// The cells `args` asks for; fails when they are not cells of the facet.
    fn area(&self, args: &AreaArgs) -> eyre::Result<CellRect> {
        let size = self.size();
        let (last_x, last_y) = (size.width - 1, size.height - 1);
        let outside = |what: &str| {
            eyre::eyre!("{what} is outside the {}x{} map, whose cells go from 0,0 to {last_x},{last_y}", size.width, size.height)
        };
        if let Some((x, y)) = args.near {
            if x > last_x || y > last_y {
                return Err(outside(&format!("--near {x},{y}")));
            }
            if let Some(radius) = args.radius {
                return Ok(CellRect {
                    x0: x.saturating_sub(radius),
                    y0: y.saturating_sub(radius),
                    x1: x.saturating_add(radius).min(last_x),
                    y1: y.saturating_add(radius).min(last_y),
                });
            }
        }
        match args.rect {
            Some(rect) if rect.x1 > last_x || rect.y1 > last_y => {
                Err(outside(&format!("--rect {},{},{},{}", rect.x0, rect.y0, rect.x1, rect.y1)))
            }
            Some(rect) => Ok(rect),
            None => Ok(CellRect { x0: 0, y0: 0, x1: last_x, y1: last_y }),
        }
    }

    /// Calls `visit` for every cell of `area`, block by block.
    fn for_each_cell(&self, area: CellRect, mut visit: impl FnMut(Cell)) -> eyre::Result<()> {
        match &self.data {
            FacetData::Classic(world) => visit_classic(world, area, &mut visit),
            FacetData::Package(package) => return visit_package(package, area, &mut visit),
        }
        Ok(())
    }
}

/// What was read and the totals, apart from the records.
fn print_note(line: String) {
    eprintln!("{line}");
}

fn load_classic(args: &SourceArgs, sources: &ClassicFacetSources, dir: &Path) -> eyre::Result<FacetData> {
    let (world, map_difs, static_difs) =
        ClassicWorld::load(sources, source_size(args.size.as_deref(), dir, u32::from(args.facet))?)?;
    if let Some(warning) = sources.base_facet_warning() {
        print_note(warning);
    }
    let size = world.size_cells();
    let difs = match (map_difs.is_some(), static_difs.is_some()) {
        (false, false) => "no difs",
        (true, false) => "map difs",
        (false, true) => "static difs",
        (true, true) => "map and static difs",
    };
    print_note(format!(
        "Reading Classic facet {} ({} edition, {}x{}, {difs} applied) from {}.",
        args.facet,
        sources.edition,
        size.width,
        size.height,
        sources.map.path.display()
    ));
    Ok(FacetData::Classic(world))
}

fn contains(area: CellRect, x: u32, y: u32) -> bool {
    (area.x0..=area.x1).contains(&x) && (area.y0..=area.y1).contains(&y)
}

fn visit_classic(world: &ClassicWorld, area: CellRect, visit: &mut impl FnMut(Cell)) {
    let height_blocks = world.map.size_blocks().height;
    let mut statics = Vec::new();
    for block_x in area.x0 / MapBlock::CELLS_PER_ROW..=area.x1 / MapBlock::CELLS_PER_ROW {
        for block_y in area.y0 / MapBlock::CELLS_PER_COLUMN..=area.y1 / MapBlock::CELLS_PER_COLUMN {
            let block = (block_x * height_blocks + block_y) as usize;
            let records = world.statics.block(block);
            for (index, &(land, land_z)) in world.map.block_cells(block).iter().enumerate() {
                let (cell_x, cell_y) = (index as u32 % MapBlock::CELLS_PER_ROW, index as u32 / MapBlock::CELLS_PER_ROW);
                let (x, y) = (block_x * MapBlock::CELLS_PER_ROW + cell_x, block_y * MapBlock::CELLS_PER_COLUMN + cell_y);
                if !contains(area, x, y) {
                    continue;
                }
                statics.clear();
                statics.extend(
                    records
                        .iter()
                        .filter(|record| u32::from(record.x) == cell_x && u32::from(record.y) == cell_y)
                        .map(|record| PlacedStatic { graphic: record.graphic.into(), z: record.z, hue: record.hue.into() }),
                );
                visit(Cell { x, y, land, land_z, statics: &statics });
            }
        }
    }
}

/// A sector the package does not have is a hole: its cells are passed over, with a note.
fn visit_package(package: &EcFacetPackage, area: CellRect, visit: &mut impl FnMut(Cell)) -> eyre::Result<()> {
    let geometry = package.geometry();
    let mut statics = Vec::new();
    for sector_x in area.x0 / SECTOR_SIDE..=area.x1 / SECTOR_SIDE {
        for sector_y in area.y0 / SECTOR_SIDE..=area.y1 / SECTOR_SIDE {
            let (origin_x, origin_y) = (sector_x * SECTOR_SIDE, sector_y * SECTOR_SIDE);
            let sector = geometry.sector_of(origin_x, origin_y);
            let Some(decoded) = package.read_sector_from_package(sector)? else {
                print_note(format!("note: the package has no sector {sector}: no cell from {origin_x},{origin_y} on."));
                continue;
            };
            for local_x in 0..SECTOR_SIDE {
                for local_y in 0..SECTOR_SIDE {
                    let (x, y) = (origin_x + local_x, origin_y + local_y);
                    if !contains(area, x, y) {
                        continue;
                    }
                    let tile = &decoded.tiles[square_index(local_x, local_y)];
                    statics.clear();
                    statics.extend(
                        tile.statics.iter().map(|item| PlacedStatic { graphic: item.graphic_id, z: item.z.into(), hue: item.hue }),
                    );
                    visit(Cell { x, y, land: tile.classic_land_id(), land_z: tile.z.into(), statics: &statics });
                }
            }
        }
    }
    Ok(())
}

/// The statics that pass every condition given.
#[derive(Default)]
struct StaticFilter {
    graphics: Vec<NumberRange>,
    flags: u64,
    without_flags: u64,
    /// Lower case, as `not_name`.
    name: Option<String>,
    not_name: Option<String>,
    z: Option<NumberRange>,
    height: Option<NumberRange>,
}

impl StaticFilter {
    fn is_empty(&self) -> bool {
        self.graphics.is_empty()
            && self.flags == 0
            && self.without_flags == 0
            && self.name.is_none()
            && self.not_name.is_none()
            && self.z.is_none()
            && self.height.is_none()
    }

    fn matches(&self, facet: &Facet, item: &PlacedStatic) -> bool {
        if !self.graphics.is_empty() && !self.graphics.iter().any(|range| range.contains(item.graphic)) {
            return false;
        }
        if self.z.is_some_and(|range| !range.contains(item.z)) {
            return false;
        }
        let tile = facet.item(item.graphic);
        let holds = |text: &String| tile.name.to_ascii_lowercase().contains(text.as_str());
        tile.flags & self.flags == self.flags
            && tile.flags & self.without_flags == 0
            && self.height.is_none_or(|range| range.contains(tile.height))
            && self.name.as_ref().is_none_or(holds)
            && !self.not_name.as_ref().is_some_and(holds)
    }
}

fn all_bits(flags: &[u64]) -> u64 {
    flags.iter().fold(0, |all, bits| all | bits)
}

impl From<&StaticArgs> for StaticFilter {
    fn from(args: &StaticArgs) -> Self {
        Self {
            graphics: args.graphic.clone(),
            flags: all_bits(&args.flag),
            without_flags: all_bits(&args.without_flag),
            name: args.name.as_ref().map(|name| name.to_ascii_lowercase()),
            not_name: args.not_name.as_ref().map(|name| name.to_ascii_lowercase()),
            z: args.z,
            height: args.height,
        }
    }
}

impl From<&OtherArgs> for StaticFilter {
    fn from(args: &OtherArgs) -> Self {
        Self {
            graphics: args.other_graphic.clone(),
            flags: all_bits(&args.other_flag),
            without_flags: all_bits(&args.other_without_flag),
            name: args.other_name.as_ref().map(|name| name.to_ascii_lowercase()),
            not_name: args.other_not_name.as_ref().map(|name| name.to_ascii_lowercase()),
            z: args.other_z,
            height: args.other_height,
        }
    }
}

/// A record of `facet list-area` and `facet find-cells`.
struct Row {
    x: u32,
    y: u32,
    land_z: i16,
    kind: RowKind,
}

enum RowKind {
    Land(u16),
    /// A static, and the others of its cell that `facet find-cells` found with it.
    Static { item: PlacedStatic, others: Vec<PlacedStatic> },
}

impl Row {
    fn distance(&self, (x, y): (u32, u32)) -> u32 {
        self.x.abs_diff(x).max(self.y.abs_diff(y))
    }

    /// Nearest first, then cell by cell: the land, the statics by z.
    fn sort_key(&self, near: Option<(u32, u32)>) -> (u32, u32, u32, Option<i16>) {
        let z = match &self.kind {
            RowKind::Land(_) => None,
            RowKind::Static { item, .. } => Some(item.z),
        };
        (near.map_or(0, |near| self.distance(near)), self.x, self.y, z)
    }

    fn text(&self, facet: &Facet, near: Option<(u32, u32)>) -> String {
        let distance = near.map(|near| format!("  distance {}", self.distance(near))).unwrap_or_default();
        match &self.kind {
            RowKind::Land(id) => {
                let tile = facet.land(*id);
                format!(
                    "{},{} land z {:4}  0x{id:04X} {:20} {}{distance}",
                    self.x,
                    self.y,
                    self.land_z,
                    tile.name,
                    tile.flag_names().join("|")
                )
            }
            RowKind::Static { item, others } => {
                let mut text =
                    format!("{},{} z {:4} {}  land z {}{distance}", self.x, self.y, item.z, item_text(facet, item), self.land_z);
                for other in others {
                    let dz = other.z - item.z;
                    text.push_str(&format!("\n    with z {:4} {}  dz {dz:+}", other.z, item_text(facet, other)));
                }
                text
            }
        }
    }

    fn json(&self, facet: &Facet, near: Option<(u32, u32)>) -> Value {
        let mut value = match &self.kind {
            RowKind::Land(id) => {
                let tile = facet.land(*id);
                json!({ "kind": "land", "z": self.land_z, "land": id, "name": tile.name, "flags": tile.flag_names() })
            }
            RowKind::Static { item, others } => {
                let mut value = item_json(facet, item);
                value["kind"] = json!("static");
                value["land_z"] = json!(self.land_z);
                if !others.is_empty() {
                    value["others"] = others.iter().map(|other| item_json(facet, other)).collect();
                }
                value
            }
        };
        value["x"] = json!(self.x);
        value["y"] = json!(self.y);
        if let Some(near) = near {
            value["distance"] = json!(self.distance(near));
        }
        value
    }
}

fn item_text(facet: &Facet, item: &PlacedStatic) -> String {
    let tile = facet.item(item.graphic);
    let hue = if item.hue == 0 { String::new() } else { format!("  hue {}", item.hue) };
    format!("0x{:04X} h {:2} {:20} {}{hue}", item.graphic, tile.height, tile.name, tile.flag_names().join("|"))
}

fn item_json(facet: &Facet, item: &PlacedStatic) -> Value {
    let tile = facet.item(item.graphic);
    json!({
        "z": item.z,
        "graphic": item.graphic,
        "hue": item.hue,
        "height": tile.height,
        "name": tile.name,
        "flags": tile.flag_names(),
    })
}

/// Prints the first records on stdout, as many as `output` allows. A reader that closes the pipe early (`head`) is no
/// error.
fn print_records<T>(
    records: &[T],
    output: &OutputArgs,
    text: impl Fn(&T) -> String,
    json: impl Fn(&T) -> Value,
) -> eyre::Result<()> {
    let mut out = BufWriter::new(io::stdout().lock());
    let mut print = || -> io::Result<()> {
        for record in records.iter().take(output.limit.unwrap_or(usize::MAX)) {
            if output.json {
                writeln!(out, "{}", json(record))?;
            } else {
                writeln!(out, "{}", text(record))?;
            }
        }
        out.flush()
    };
    match print() {
        Err(error) if error.kind() != ErrorKind::BrokenPipe => Err(error).wrap_err("write the records"),
        _ => Ok(()),
    }
}

fn print_rows(facet: &Facet, mut rows: Vec<Row>, near: Option<(u32, u32)>, one_per: Option<u32>, output: &OutputArgs) -> eyre::Result<()> {
    let statics = rows.iter().filter(|row| matches!(row.kind, RowKind::Static { .. }));
    let found = statics.clone().count();
    let cells = statics.map(|row| (row.x, row.y)).collect::<HashSet<_>>().len();
    rows.sort_by_key(|row| row.sort_key(near));
    if let Some(side) = one_per {
        let mut squares = HashSet::new();
        rows.retain(|row| squares.insert((row.x / side, row.y / side)));
    }
    print_records(&rows, output, |row| row.text(facet, near), |row| row.json(facet, near))?;
    let shown = rows.len().min(output.limit.unwrap_or(usize::MAX));
    print_note(format!("{found} statics found in {cells} cells; {shown} records printed."));
    Ok(())
}

/// Keeps stdout for the records: the terminal logger writes there too. What the readers' warnings say (the facet built
/// from another one's files, the difs applied) is in the notes of [`load_classic`].
fn silence_log() {
    log::set_max_level(log::LevelFilter::Off);
}

pub fn run_list_area(args: ListAreaArgs) -> eyre::Result<()> {
    silence_log();
    let filter = StaticFilter::from(&args.filter);
    let bounded = args.area.rect.is_some() || args.area.radius.is_some();
    if args.land && !bounded {
        eyre::bail!("--land needs --rect, or --near with --radius");
    }
    if !bounded && filter.is_empty() {
        eyre::bail!("say which statics: --rect, --near with --radius, or a filter such as --graphic, --flag or --name");
    }
    let facet = Facet::open(&args.source)?;
    let mut rows = Vec::new();
    facet.for_each_cell(facet.area(&args.area)?, |cell| {
        let row = |kind| Row { x: cell.x, y: cell.y, land_z: cell.land_z, kind };
        if args.land {
            rows.push(row(RowKind::Land(cell.land)));
        }
        let found = cell.statics.iter().filter(|item| filter.matches(&facet, item));
        rows.extend(found.map(|&item| row(RowKind::Static { item, others: Vec::new() })));
    })?;
    print_rows(&facet, rows, args.area.near, args.spread.one_per, &args.output)
}

pub fn run_count_statics(args: CountStaticsArgs) -> eyre::Result<()> {
    silence_log();
    if args.area.near.is_some() && args.area.radius.is_none() {
        eyre::bail!("--near needs --radius here: the counts have no distance to sort by");
    }
    let filter = StaticFilter::from(&args.filter);
    let facet = Facet::open(&args.source)?;
    let area = facet.area(&args.area)?;
    match args.squares {
        None => {
            let mut counts: HashMap<u32, u64> = HashMap::new();
            facet.for_each_cell(area, |cell| {
                for item in cell.statics.iter().filter(|item| filter.matches(&facet, item)) {
                    *counts.entry(item.graphic).or_default() += 1;
                }
            })?;
            let counts = most_first(counts);
            print_records(
                &counts,
                &args.output,
                |&(graphic, count)| {
                    let tile = facet.item(graphic);
                    format!("{count:8} 0x{graphic:04X} h {:2} {:20} {}", tile.height, tile.name, tile.flag_names().join("|"))
                },
                |&(graphic, count)| {
                    let tile = facet.item(graphic);
                    json!({ "count": count, "graphic": graphic, "height": tile.height, "name": tile.name, "flags": tile.flag_names() })
                },
            )?;
            print_count_total(&counts, "graphics");
        }
        Some(side) => {
            let mut counts: HashMap<(u32, u32), u64> = HashMap::new();
            facet.for_each_cell(area, |cell| {
                let found = cell.statics.iter().filter(|item| filter.matches(&facet, item)).count();
                if found > 0 {
                    *counts.entry((cell.x / side, cell.y / side)).or_default() += found as u64;
                }
            })?;
            let counts = most_first(counts);
            let size = facet.size();
            let corners = |(x, y): (u32, u32)| {
                let last = |square: u32, length: u32| (square * side).saturating_add(side - 1).min(length - 1);
                [x * side, y * side, last(x, size.width), last(y, size.height)]
            };
            print_records(
                &counts,
                &args.output,
                |&(square, count)| {
                    let [x0, y0, x1, y1] = corners(square);
                    format!("{count:8} --rect {x0},{y0},{x1},{y1}")
                },
                |&(square, count)| json!({ "count": count, "rect": corners(square) }),
            )?;
            print_count_total(&counts, "squares");
        }
    }
    Ok(())
}

/// The counts from the largest, equal ones in the order of what they count.
fn most_first<K: Ord + Copy>(counts: HashMap<K, u64>) -> Vec<(K, u64)> {
    let mut counts: Vec<(K, u64)> = counts.into_iter().collect();
    counts.sort_by_key(|&(key, count)| (std::cmp::Reverse(count), key));
    counts
}

fn print_count_total<K>(counts: &[(K, u64)], of: &str) {
    print_note(format!("{} statics counted, {} {of}.", counts.iter().map(|(_, count)| count).sum::<u64>(), counts.len()));
}

pub fn run_find_cells(args: FindCellsArgs) -> eyre::Result<()> {
    silence_log();
    let filter = StaticFilter::from(&args.filter);
    let other_filter = StaticFilter::from(&args.other);
    let OtherArgs { other_dz, other_inside, land_dz, .. } = args.other;
    let wants_other = !other_filter.is_empty() || other_dz.is_some() || other_inside;
    if !wants_other && land_dz.is_none() {
        eyre::bail!(
            "say what the static is related to: another static (--other-flag, --other-dz, --other-inside, ...) or the land \
             (--land-dz); facet list-area finds statics by themselves"
        );
    }
    let facet = Facet::open(&args.source)?;
    let mut rows = Vec::new();
    facet.for_each_cell(facet.area(&args.area)?, |cell| {
        for (index, item) in cell.statics.iter().enumerate() {
            if !filter.matches(&facet, item) || land_dz.is_some_and(|range| !range.contains(cell.land_z - item.z)) {
                continue;
            }
            let height = i16::from(facet.item(item.graphic).height);
            let is_other = |other: &PlacedStatic| {
                let dz = other.z - item.z;
                other_dz.is_none_or(|range| range.contains(dz))
                    && (!other_inside || (dz > 0 && dz < height))
                    && other_filter.matches(&facet, other)
            };
            let others: Vec<PlacedStatic> = if wants_other {
                let rest = cell.statics.iter().enumerate().filter(|(position, _)| *position != index);
                rest.map(|(_, other)| *other).filter(is_other).collect()
            } else {
                Vec::new()
            };
            if !wants_other || !others.is_empty() {
                rows.push(Row { x: cell.x, y: cell.y, land_z: cell.land_z, kind: RowKind::Static { item: *item, others } });
            }
        }
    })?;
    print_rows(&facet, rows, args.area.near, args.spread.one_per, &args.output)
}
