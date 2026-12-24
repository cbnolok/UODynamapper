//! Caves drawn over the map ("Caves: Drawn Over the Map", `world_rendering.caves`): the cave floors buried under the
//! land show through it, as the old MapRenderer painted them, while only the z-view (`z_view.rs`) shows them by default
//! and only with the player inside.
//!
//! The rule, found on map 0 (`CAVE_MIN_BURY_DEPTH`, `WALK_STEP_Z`):
//! - a cell is a candidate when its highest floor static top (`surface_top`: Surface, neither a roof nor impassable;
//!   z plus its height, half of it for a Bridge) is at least `CAVE_MIN_BURY_DEPTH` below the cell's own land z;
//! - the candidates flood into components through their eight neighbours, two floors at most `WALK_STEP_Z` apart;
//! - a component shows when one of its cells has a neighbour, not a candidate, whose walkable ground (its land, or a
//!   floor static top that is not buried) is at most `WALK_STEP_Z` from the cell's floor: a cave mouth.
//!
//! Basements stay hidden: their floors are reached by stairs, whose steps are more than a walking step apart, and a
//! sealed buried floor has no mouth at all. On map 0 the rule shows 12930 cells, among them the Minoc mine (470) and the
//! caves north of Britain (899), and keeps the Britain basements and the Buccaneer's Den tunnels hidden: the tunnels reach the open
//! only through house basements by stairs.
//!
//! The caves are found from the view outward (`CaveFinder`, a job on the background pool when the view changes): the
//! candidates in the package chunks under the land in view are flooded, each component until it closes, reading the
//! package chunks it reaches, and the rule decides it; every component met is kept, the hidden ones too, so none is
//! flooded twice, and the shown ones merged are the caves drawn (`CaveMap::merged`). The land chunks and the package
//! chunks share their 32-cell grid, so the package chunks of the cells the land in view reads reach 24 cells past
//! them: every component with a cell in view or next to one has a candidate there, and the caves drawn in view are
//! those of the whole map. A component none of whose package chunks has been in view for `IDLE_WORLD_DATA_TIMEOUT` is
//! dropped, as the rest of the world data, and found again on return.
//!
//! Drawn over the map: the land of a shown cell is lowered to the cave floor (`CaveMap::floor_z`), so the land over
//! the cave opens into a pit whose sides are the land around it, its statics at or above the cave ceiling (floor +
//! `CAVE_CEILING_HEADROOM`, the z-view's cut for a player standing there) are not drawn, and its statics below the
//! ceiling, with the buried statics of the cells around it (the cave walls), are drawn in front of the land and
//! statics around the cave (`CaveStatic::Lifted`, art/depth.wesl `cave_lifted_depth`): in the slanted view the land in
//! front of a cave rises over it. A light in a shown cell is covered as the z-view covers it for a player there
//! (`CavesRes::light_view`).
//!
//! The player's cave (`PlayerCave`): with "Show Only the Player's Floor" on and the player on a buried floor, the cave
//! is drawn whole in every style, in place of both z-view rules' cave cut and of the caves drawn over the map:
//! - the cave is the buried floors reached from the player's floor through the eight neighbours, a step at most
//!   `WALK_STEP_Z` apart, each within `CAVE_LEVEL_HEIGHT` of the player's floor (one level), as far as
//!   `PLAYER_CAVE_REACH_CHUNKS` package chunks around the player's;
//! - on a cave cell the statics within `CAVE_LEVEL_HEIGHT` of its floors are drawn, its floor and what stands on it;
//!   the hill over it and the levels above and below are not;
//! - around the cave, up to `CAVE_WALL_REACH` cells away, the statics buried under their cell's land (`CAVE_MIN_BURY_DEPTH`,
//!   not the rocks and logs lying a little under it outside, nor water) are its rock walls, drawn
//!   up to the land over them with no cut, down to `CAVE_WALL_DROP_PER_CELL` per cell away under its floor, the walls
//!   lower the farther back as the slanted view stacks them; the buried floors there are other tunnels, not drawn, nor
//!   what stands under the cave's floor on them or next to them, a level up from them at most (a tunnel below's walls);
//! - the cave is drawn in front of what is outside it (`CaveStatic::Lifted`), and outside it, as
//!   `world_rendering.cave_surroundings` says (`CaveSurroundings`), the land and the statics not buried are drawn under
//!   ClassicUO's cut and darkened, or nothing is, as the KR client shows a cave; buried statics outside it are not drawn;
//! - a light shows when its static is drawn, darkened with it outside the cave (`CavesRes::light_view`);
//! - the cave's mouth is its own: where its floor walks out onto the land of a cell next to it, at most `WALK_STEP_Z`
//!   from the floor (an exit), the land rising from there over the floor is the rock framing the opening, drawn whole,
//!   in front of the cave's floor behind it and not darkened (`PlayerCave::owns_land`: the land quads with a corner on
//!   a buried cell of the cave sharing a side with an exit; a cave exit frame there never blends, tile_atlas.rs
//!   `cell_terrain_flags`), the floor under that land not drawn,
//!   and what stands on an exit at the cave's level, the cave entrance art of the KR client's arches, is the cave's
//!   (`CaveStatic::Lifted`). Its black opening, the black land and the black of that frame (all of an Enhanced or
//!   Kingdom Reborn frame, the opening painted in a Classic texmap's), is see-through: what lies behind it, the cave's
//!   floor or the land outside, shows darkened through it (terrain/cave_mouth_veil.rs).
//!   Where a built ceiling covers the rim, a floor static on the land's face over the cave's floor, the opening is a
//!   room's doorway, not a mouth: its land is not the cave's.

use crate::app::background::{background_pool, Priority, Task, TaskPoll};
use crate::settings::Settings;
use crate::console_logger::{self, LogAbout, LogSev};
use crate::world::maps::{package_chunk_cell, read_package_chunk_land_z, PACKAGE_CHUNK_CELL_DIM};
use crate::render::assets::tile_atlas::AtlasCells;
use crate::render::terrain::draw_mesh::PendingTextureBake;
use crate::world::block_change_log::{map_block_cells, BlockChangeLog};
use crate::render::terrain::{LCMesh, CHUNK_STORAGE_BLOCKS_DIM, MAP_STORAGE_BLOCK_TILE_DIM};
use crate::world::player::Player;
use crate::world::z_view::{CLIENT_BAND_HEIGHT, NO_Z_VIEW_LIMIT};
use crate::world::z_view::{PLAYER_CEILING_MIN_RISE, PLAYER_VIEW_HEADROOM};
use crate::render::scene::{SceneStateData, VisibleLandChunkTargets};
use crate::world::statics::{read_package_chunk_statics, StaticsStoreRes};
use crate::world::{IDLE_WORLD_DATA_CHECK_INTERVAL, IDLE_WORLD_DATA_TIMEOUT};
use crate::content::{MapPlanesRes, TileMetaPackageRes};
use bevy::prelude::*;
use color_eyre::eyre;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use udd_assets::tilemeta::TileMetaPackage;
use udd_container::UddpReader;
use uocf::enhanced::tileart::TaeFlag;
use uocf::world_z::clamp_world_z;

/// How the caves buried under the land show. Kept in the app-written world rendering settings as
/// `world_rendering.caves`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaveView {
    /// Under the land, as the client draws them: the z-view shows a cave with the player inside.
    #[default]
    HiddenUntilEntered,
    /// Through the land, the caves connected to a mouth (module docs).
    DrawnOverMap,
}

impl CaveView {
    pub const ALL: [Self; 2] = [Self::HiddenUntilEntered, Self::DrawnOverMap];

    pub fn label(self) -> &'static str {
        match self {
            Self::HiddenUntilEntered => "Hidden Until Entered",
            Self::DrawnOverMap => "Drawn Over the Map",
        }
    }
}

/// What shows around the player's cave (`PlayerCave`). Kept in the app-written world rendering settings as
/// `world_rendering.cave_surroundings`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaveSurroundings {
    /// The land and the statics outside the cave under ClassicUO's cut (the player's z + `PLAYER_VIEW_HEADROOM`),
    /// darkened and partly desaturated (art/depth.wesl `cave_outside_tone`), their lights with them.
    #[default]
    Dimmed,
    /// Nothing outside the cave, as the KR client shows a cave.
    Black,
}

impl CaveSurroundings {
    pub const ALL: [Self; 2] = [Self::Dimmed, Self::Black];

    pub fn label(self) -> &'static str {
        match self {
            Self::Dimmed => "Dimmed",
            Self::Black => "Black",
        }
    }
}

/// How far land must rise over a floor to bury it, in z units: the z-view's cave test, land `PLAYER_VIEW_HEADROOM`
/// over the player.
pub const CAVE_MIN_BURY_DEPTH: i32 = PLAYER_VIEW_HEADROOM;
/// How far in z a walker steps from a cell to the next: the servers' and ClassicUO's `StepHeight`. Dynamapper's player
/// moves free, so no movement constant holds it. On map 0 the house stairs into the Buccaneer's Den tunnels are 5 to
/// 7 apart, so a step of 5 would show the basements; 2 shows every mountain cave found.
pub const WALK_STEP_Z: i32 = 2;
/// The cave ceiling over a shown floor: the z-view's cap for a player under a mountain (`PLAYER_VIEW_HEADROOM`).
pub const CAVE_CEILING_HEADROOM: i32 = PLAYER_VIEW_HEADROOM;
/// One level of the player's cave, in z units: its floors lie within this of the player's floor, and on a cave cell
/// the statics within this of its floors are the cave's. The KR client's 20-z height layer (`CLIENT_BAND_HEIGHT`).
/// The Minoc mine's upper gallery (map 1, 2586,457) is 60 over the main one, the crossing tunnels of the crypt
/// under the meadow at 1008,800 are 40 apart.
pub const CAVE_LEVEL_HEIGHT: i32 = CLIENT_BAND_HEIGHT;
/// How far from the player's cave, in cells, its rock walls stand. On the Minoc mine they reach 7.
pub const CAVE_WALL_REACH: i32 = 8;
/// How far under the cave's floor a rock wall may stand, in z units for each cell it stands away from the cave: a
/// cell's 44 screen pixels at 4 pixels a z unit. A cave's rock face is a stack of walls, each lower one farther back,
/// which the slanted view draws over the same place: on the Minoc mine the walls at z 0 stand next to the floor at 0,
/// those at -20 one or two cells back, at -40 two or three, at -60 five to seven.
pub const CAVE_WALL_DROP_PER_CELL: i32 = 11;
/// The cells added to a wall's distance from the cave for its depth (`CAVE_WALL_DROP_PER_CELL`): the walls at -40 two
/// cells back stay.
const CAVE_WALL_DROP_SLACK_CELLS: i32 = 2;
/// How far the player's cave is found around the player's package chunk, in chunks each way: the chunks read and the
/// bound of the flood, held to the chunk grid so the cave found stays while the player walks in a chunk. Seven chunks,
/// 224 cells, across: the view at the farthest zoom.
pub const PLAYER_CAVE_REACH_CHUNKS: i32 = 3;
/// `CavesRes::land_outside_dimming` with `CaveSurroundings::Dimmed`: the land takes the tone of what is outside the
/// player's cave fully. That tone, darkened to `CAVE_OUTSIDE_SHADE` of its brightness and keeping
/// `CAVE_OUTSIDE_SATURATION` of its colour, is art/depth.wesl's `cave_outside_tone`, the one place it is set: the land
/// (`SceneUniform::land_outside_dimming`), the statics and water (`STATIC_FLAG_CAVE_OUTSIDE`) take it in every style,
/// and their lights (`light_clip_tag`) its colour: the light buffer they draw into multiplies the darkened scene.
const LAND_OUTSIDE_DIMMED: f32 = 1.0;

/// The eight neighbours of a cell.
const NEIGHBOURS: [(i32, i32); 8] = [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)];
/// The four neighbours sharing a side with a cell.
const SIDES: [(i32, i32); 4] = [(0, -1), (-1, 0), (1, 0), (0, 1)];
/// A block's cells, `MAP_STORAGE_BLOCK_TILE_DIM` squared, one bit each in a `u64`.
const BLOCK_CELLS: usize = (MAP_STORAGE_BLOCK_TILE_DIM * MAP_STORAGE_BLOCK_TILE_DIM) as usize;
/// The cells of a package chunk.
const CHUNK_CELLS: usize = (PACKAGE_CHUNK_CELL_DIM * PACKAGE_CHUNK_CELL_DIM) as usize;
/// Surface statics no one stands on: roofs, and the impassable ones items are put on (tables, counters).
const NOT_A_FLOOR_FLAGS: u64 = TaeFlag::Roof.bits() | TaeFlag::Impassable.bits();
/// The tile flags and height a mobile is read with by the caves' static rules (`CavesRes::mobile_view`), and a placed
/// light (`CavesRes::light_view`): no floor, no water, nothing the rules single out.
pub(crate) const MOBILE_TILE_FLAGS: u64 = 0;
pub(crate) const MOBILE_TILE_HEIGHT: i8 = 0;
/// `ItemSurfaces` entry of a graphic that is no floor.
const NOT_A_FLOOR: i16 = i16::MIN;

/// The top a walker stands on of a static with tile flags `flags` and height `height` at `z`: Surface statics that are
/// neither roofs nor impassable, a Bridge at half its height (the servers' stair rule). `None` for the others.
pub fn surface_top(flags: u64, height: i8, z: i16) -> Option<i32> {
    if flags & TaeFlag::Surface.bits() == 0 || flags & NOT_A_FLOOR_FLAGS != 0 {
        return None;
    }
    let height = i32::from(height);
    let stood_height = if flags & TaeFlag::Bridge.bits() != 0 { height / 2 } else { height };
    Some(i32::from(z) + stood_height)
}

/// The cave floor of a cell with land z `land_z` and the Surface tops `tops` (`surface_top`): the highest top, when it
/// is at least `CAVE_MIN_BURY_DEPTH` below the land.
pub fn cave_floor(land_z: i32, tops: &[i32]) -> Option<i32> {
    let floor = *tops.iter().max()?;
    (land_z - floor >= CAVE_MIN_BURY_DEPTH).then_some(floor)
}

/// Whether a static with tile flags `flags` and height `height` at `z` is a cave's floor (`surface_top`) at least
/// `CAVE_MIN_BURY_DEPTH` under its cell's land, `land_z` giving the land z, read only for a floor.
pub fn is_buried_floor(flags: u64, height: i8, z: i16, land_z: impl FnOnce() -> Option<i32>) -> bool {
    surface_top(flags, height, z).is_some_and(|top| land_z().is_some_and(|land_z| land_z - top >= CAVE_MIN_BURY_DEPTH))
}

/// The cells the rule reads.
pub trait CaveCells {
    /// The land z of a cell; `None` off the map.
    fn land_z(&self, x: i32, y: i32) -> Option<i32>;
    /// The tops of the cell's floor statics (`surface_top`).
    fn surface_tops(&self, x: i32, y: i32) -> &[i32];
}

/// Cells read on demand, a package chunk at a time (`PackageCells`): a flood reads the cells around a cell before it
/// looks at them.
trait CaveCellReader: CaveCells {
    /// Reads the cell (`x`, `y`) and its eight neighbours, unless read.
    fn read_around(&mut self, x: i32, y: i32) -> eyre::Result<()>;
}

/// The floor of the cell (`x`, `y`) when it is a candidate (`cave_floor`).
fn candidate_floor(cells: &impl CaveCells, x: i32, y: i32) -> Option<i32> {
    cells.land_z(x, y).and_then(|land_z| cave_floor(land_z, cells.surface_tops(x, y)))
}

/// Whether a walker on a floor at `floor` steps onto the cell (`x`, `y`), not a candidate: its land, or a Surface top
/// that is not buried, is at most `WALK_STEP_Z` away.
fn walk_reaches(cells: &impl CaveCells, x: i32, y: i32, floor: i32) -> bool {
    let Some(land_z) = cells.land_z(x, y) else {
        return false;
    };
    (land_z - floor).abs() <= WALK_STEP_Z
        || cells.surface_tops(x, y).iter()
            .any(|&top| land_z - top < CAVE_MIN_BURY_DEPTH && (top - floor).abs() <= WALK_STEP_Z)
}

/// A component of candidates (`flood_cave_component`).
struct CaveComponent {
    /// Its cells, with their floors.
    floors: HashMap<(i32, i32), i32>,
    /// Whether it shows: one of its cells has a neighbour, not a candidate, a walking step from its floor (a mouth).
    has_mouth: bool,
}

/// The component of the candidate `start`, its floor at `floor`: the candidates reached through the eight neighbours,
/// floors at most `WALK_STEP_Z` apart, the cells around each read before the flood looks at them, so `cells` then
/// holds every cell of the component and their neighbours.
fn flood_cave_component(cells: &mut impl CaveCellReader, start: (i32, i32), floor: i32)
    -> eyre::Result<CaveComponent> {
    let mut floors = HashMap::from([(start, floor)]);
    let mut stack = vec![start];
    let mut has_mouth = false;
    while let Some(cell) = stack.pop() {
        cells.read_around(cell.0, cell.1)?;
        let floor = floors[&cell];
        for (dx, dy) in NEIGHBOURS {
            let next = (cell.0 + dx, cell.1 + dy);
            match candidate_floor(cells, next.0, next.1) {
                Some(next_floor) => {
                    if (next_floor - floor).abs() <= WALK_STEP_Z && !floors.contains_key(&next) {
                        floors.insert(next, next_floor);
                        stack.push(next);
                    }
                }
                None => has_mouth = has_mouth || walk_reaches(cells, next.0, next.1, floor),
            }
        }
    }
    Ok(CaveComponent { floors, has_mouth })
}

/// What a shown cave, or the player's (`PlayerCave::static_view`), does to a static.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaveStatic {
    /// Drawn as without caves; outside the player's cave, darkened with `CaveSurroundings::Dimmed`.
    Outside,
    /// Over a shown cave floor, at or above its ceiling, or not the player's cave's: not drawn.
    Hidden,
    /// In a shown cave, or a buried wall around one: drawn in front of what is around the cave.
    Lifted,
}

/// The shown caves of one block.
#[derive(Clone, Debug, PartialEq)]
struct CaveBlock {
    /// The shown cells.
    inside: u64,
    /// The cells around them.
    ring: u64,
    /// Inside, the ceiling: statics below it are lifted, the others hidden. On the ring, the statics below it are
    /// lifted: the highest adjacent ceiling, lowered to the buried statics (`CAVE_MIN_BURY_DEPTH` under the land).
    below_z: [i16; BLOCK_CELLS],
}

/// The shown caves of a map.
#[derive(Default, Debug, PartialEq)]
pub struct CaveMap {
    blocks: HashMap<(u32, u32), CaveBlock>,
    inside_cells: usize,
}

impl CaveMap {
    /// The map of the shown floors `shown`, components with a mouth (`flood_cave_component`); `cells` must hold their
    /// neighbours.
    pub fn new(shown: &HashMap<(i32, i32), i32>, cells: &impl CaveCells) -> Self {
        let mut map = Self { blocks: HashMap::new(), inside_cells: shown.len() };
        for (&(x, y), &floor) in shown {
            let ceiling = floor + CAVE_CEILING_HEADROOM;
            map.mark(x, y, true, ceiling);
            for (dx, dy) in NEIGHBOURS {
                let (next_x, next_y) = (x + dx, y + dy);
                if shown.contains_key(&(next_x, next_y)) {
                    continue;
                }
                if let Some(land_z) = cells.land_z(next_x, next_y) {
                    map.mark(next_x, next_y, false, ceiling.min(land_z - CAVE_MIN_BURY_DEPTH + 1));
                }
            }
        }
        map
    }

    /// The map of the components of `parts`, each the map of one component (`new`): the map of all their floors, as
    /// a cell inside one is inside whatever the rings, and a cell on rings only takes the highest of their limits.
    fn merged<'a>(parts: impl IntoIterator<Item = &'a CaveMap>) -> Self {
        let mut map = Self::default();
        for part in parts {
            map.inside_cells += part.inside_cells;
            for (&(block_x, block_y), block) in &part.blocks {
                for index in 0..BLOCK_CELLS {
                    let bit = 1u64 << index;
                    if (block.inside | block.ring) & bit == 0 {
                        continue;
                    }
                    let x = block_x * MAP_STORAGE_BLOCK_TILE_DIM + index as u32 % MAP_STORAGE_BLOCK_TILE_DIM;
                    let y = block_y * MAP_STORAGE_BLOCK_TILE_DIM + index as u32 / MAP_STORAGE_BLOCK_TILE_DIM;
                    map.mark(x as i32, y as i32, block.inside & bit != 0, i32::from(block.below_z[index]));
                }
            }
        }
        map
    }

    fn mark(&mut self, x: i32, y: i32, inside: bool, below_z: i32) {
        let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y)) else {
            return;
        };
        let (block, bit, index) = Self::locate(x, y);
        let block = self.blocks.entry(block).or_insert(CaveBlock { inside: 0, ring: 0, below_z: [i16::MIN; BLOCK_CELLS] });
        let below_z = below_z.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
        if inside {
            block.inside |= bit;
            block.ring &= !bit;
            block.below_z[index] = below_z;
        } else if block.inside & bit == 0 {
            block.ring |= bit;
            block.below_z[index] = block.below_z[index].max(below_z);
        }
    }

    fn locate(x: u32, y: u32) -> ((u32, u32), u64, usize) {
        let index = ((y % MAP_STORAGE_BLOCK_TILE_DIM) * MAP_STORAGE_BLOCK_TILE_DIM + x % MAP_STORAGE_BLOCK_TILE_DIM) as usize;
        ((x / MAP_STORAGE_BLOCK_TILE_DIM, y / MAP_STORAGE_BLOCK_TILE_DIM), 1 << index, index)
    }

    /// (inside, `CaveBlock::below_z`) of a cell inside or around a shown cave.
    fn cell(&self, x: u32, y: u32) -> Option<(bool, i32)> {
        let (block, bit, index) = Self::locate(x, y);
        let block = self.blocks.get(&block)?;
        if (block.inside | block.ring) & bit == 0 {
            return None;
        }
        Some((block.inside & bit != 0, i32::from(block.below_z[index])))
    }

    /// How many cells show.
    pub fn inside_cells(&self) -> usize {
        self.inside_cells
    }

    /// The blocks whose caves differ between `a` and `b`, `None` holding none: `floor_z`, `static_view` and
    /// `light_max_z` read a cell's own block only.
    fn changed_blocks(a: Option<&CaveMap>, b: Option<&CaveMap>) -> HashSet<(u32, u32)> {
        let mut changed = HashSet::new();
        for (from, to) in [(a, b), (b, a)] {
            let Some(from) = from else { continue };
            changed.extend(from.blocks.iter()
                .filter(|&(key, block)| to.and_then(|to| to.blocks.get(key)) != Some(block))
                .map(|(&key, _)| key));
        }
        changed
    }

    /// The z the land of the cell is drawn at when it covers a shown cave: the cave floor.
    pub fn floor_z(&self, x: u32, y: u32) -> Option<i16> {
        match self.cell(x, y)? {
            (true, ceiling) => Some(clamp_world_z(ceiling - CAVE_CEILING_HEADROOM)),
            _ => None,
        }
    }

    /// What the caves do to a static at `z` on the cell (`x`, `y`).
    pub fn static_view(&self, x: i32, y: i32, z: i16) -> CaveStatic {
        let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y)) else {
            return CaveStatic::Outside;
        };
        match self.cell(x, y) {
            Some((_, below_z)) if i32::from(z) < below_z => CaveStatic::Lifted,
            Some((true, _)) => CaveStatic::Hidden,
            _ => CaveStatic::Outside,
        }
    }

    /// The z limit of the light cover (lighting/light_cover.rs) for a light on the cell (`x`, `y`) under the view's limit
    /// `max_z`: a shown cell caps it at its ceiling, as the z-view does for a player standing on its floor.
    pub fn light_max_z(&self, x: u32, y: u32, max_z: i32) -> i32 {
        match self.cell(x, y) {
            Some((true, ceiling)) => max_z.min(ceiling),
            _ => max_z,
        }
    }
}

/// The buried floor tops of the cell (`x`, `y`): those at least `CAVE_MIN_BURY_DEPTH` under its land.
fn buried_tops(cells: &impl CaveCells, x: i32, y: i32) -> impl Iterator<Item = i32> + '_ {
    let land_z = cells.land_z(x, y);
    cells.surface_tops(x, y).iter().copied().filter(move |&top| land_z.is_some_and(|land_z| land_z - top >= CAVE_MIN_BURY_DEPTH))
}

/// The floor the player at `z` on (`x`, `y`) stands on in a cave: the highest buried floor top at most `WALK_STEP_Z`
/// above the player and less than `CAVE_LEVEL_HEIGHT` below. `None` out of a cave.
pub fn player_cave_floor(cells: &impl CaveCells, x: i32, y: i32, z: i32) -> Option<i32> {
    buried_tops(cells, x, y).filter(|&top| top <= z + WALK_STEP_Z && z - top < CAVE_LEVEL_HEIGHT).max()
}

/// The cells of the player's cave, with the lowest and highest of their floors: the buried floors reached from
/// `floor`, the player's on (`x`, `y`) (`player_cave_floor`), through the eight neighbours, each step at most
/// `WALK_STEP_Z`, each floor within `CAVE_LEVEL_HEIGHT` of `floor`, on the cells `in_reach` allows.
pub fn player_cave_cells(cells: &impl CaveCells, x: i32, y: i32, floor: i32, in_reach: impl Fn(i32, i32) -> bool)
    -> HashMap<(i32, i32), (i32, i32)> {
    let mut found: HashMap<(i32, i32), (i32, i32)> = HashMap::new();
    let mut visited = HashSet::from([(x, y, floor)]);
    let mut stack = vec![(x, y, floor)];
    while let Some((cell_x, cell_y, cell_floor)) = stack.pop() {
        let range = found.entry((cell_x, cell_y)).or_insert((cell_floor, cell_floor));
        *range = (range.0.min(cell_floor), range.1.max(cell_floor));
        for (dx, dy) in NEIGHBOURS {
            let (next_x, next_y) = (cell_x + dx, cell_y + dy);
            if !in_reach(next_x, next_y) {
                continue;
            }
            for top in buried_tops(cells, next_x, next_y) {
                if (top - cell_floor).abs() <= WALK_STEP_Z && (top - floor).abs() < CAVE_LEVEL_HEIGHT
                    && visited.insert((next_x, next_y, top)) {
                    stack.push((next_x, next_y, top));
                }
            }
        }
    }
    found
}

/// A cell of the player's cave or around it (`PlayerCave`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PlayerCaveCell {
    /// How far from the cave, in cells: 0 inside it, up to `CAVE_WALL_REACH` around it.
    distance: u8,
    /// The lowest and highest floor z of the cave there, or around it of the nearest cave cells.
    low: i16,
    high: i16,
    /// The cell's land z.
    land_z: i16,
}

/// The player's cave (module docs): its cells and those around it up to `CAVE_WALL_REACH`, and what shows outside it.
#[derive(Debug, PartialEq, Eq)]
pub struct PlayerCave {
    /// The floor the player stands on.
    floor_z: i32,
    cells: HashMap<(i32, i32), PlayerCaveCell>,
    /// The buried floors of other tunnels on the cells of `cells`: those of the cells around the cave, and those of its
    /// cells not its own.
    other_floors: HashMap<(i32, i32), Box<[i16]>>,
    /// How many cells are the cave's.
    inside_cells: usize,
    surroundings: CaveSurroundings,
    /// The cells next to the cave whose land its floor walks out onto (`exits`).
    exits: HashSet<(i32, i32)>,
    /// The cells whose land is the cave's mouth (`owns_land`).
    mouth_land: HashSet<(i32, i32)>,
}

impl PlayerCave {
    /// The cave of the cells `inside` (`player_cave_cells`) from the player's floor `floor_z`, the cells around it read
    /// from `cells` where `in_reach` allows.
    pub fn new(inside: &HashMap<(i32, i32), (i32, i32)>, floor_z: i32, cells: &impl CaveCells,
        in_reach: impl Fn(i32, i32) -> bool, surroundings: CaveSurroundings) -> Self {
        let to_i16 = |z: i32| z.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
        let mut found = HashMap::with_capacity(inside.len());
        let mut layer = Vec::with_capacity(inside.len());
        for (&cell, &(low, high)) in inside {
            let land_z = cells.land_z(cell.0, cell.1).unwrap_or(high);
            found.insert(cell, PlayerCaveCell { distance: 0, low: to_i16(low), high: to_i16(high), land_z: to_i16(land_z) });
            layer.push(cell);
        }
        // The rings around the cave, one cell farther each, each cell taking the floors of the nearest ring's cells.
        for distance in 1..=CAVE_WALL_REACH as u8 {
            let mut next_layer = Vec::new();
            for &(x, y) in &layer {
                let from = found[&(x, y)];
                for (dx, dy) in NEIGHBOURS {
                    let next = (x + dx, y + dy);
                    let Some(land_z) = cells.land_z(next.0, next.1).filter(|_| in_reach(next.0, next.1)) else {
                        continue;
                    };
                    match found.get_mut(&next) {
                        Some(cell) if cell.distance == distance => {
                            cell.low = cell.low.min(from.low);
                            cell.high = cell.high.max(from.high);
                        }
                        Some(_) => {}
                        None => {
                            found.insert(next, PlayerCaveCell { distance, low: from.low, high: from.high, land_z: to_i16(land_z) });
                            next_layer.push(next);
                        }
                    }
                }
            }
            layer = next_layer;
        }
        let other_floors = found.iter().filter_map(|(&(x, y), cell)| {
            let own = |top: i32| cell.distance == 0 && i32::from(cell.low) <= top && top <= i32::from(cell.high);
            let tops = buried_tops(cells, x, y).filter(|&top| !own(top)).map(to_i16).collect::<Box<[i16]>>();
            (!tops.is_empty()).then_some(((x, y), tops))
        }).collect();
        let exits = Self::exits(&found);
        let mouth_land = Self::mouth_land(&found, &exits, cells);
        Self { floor_z, cells: found, other_floors, inside_cells: inside.len(), surroundings, exits, mouth_land }
    }

    /// The exits of the cave among `cells`: the cells next to it whose land is at most `WALK_STEP_Z` from the floors
    /// next to them, the land its floor walks out onto at a mouth.
    fn exits(cells: &HashMap<(i32, i32), PlayerCaveCell>) -> HashSet<(i32, i32)> {
        cells.iter().filter(|(_, cell)| {
            let (low, high, land_z) = (i32::from(cell.low), i32::from(cell.high), i32::from(cell.land_z));
            cell.distance == 1 && low - WALK_STEP_Z <= land_z && land_z <= high + WALK_STEP_Z
        }).map(|(&cell, _)| cell).collect()
    }

    /// The land of the cave's mouth (module docs) among `cells`: the cells whose land quad (its corners the cell and
    /// its neighbours at +x, +y and both) has a corner on a rim, a buried cell of the cave sharing a side with one of
    /// the `exits`: the face over the opening and the frame's land beside it. The rock beside the opening, a cell of
    /// the ring next to an exit or a cave cell touching one at a corner only, frames nothing: its quads are the hill's
    /// flank, which lifted stood over the cut as a slab beside the opening. A rim under a built ceiling, a floor static
    /// more than `PLAYER_CEILING_MIN_RISE` over the cave's floor that the land does not bury, is a doorway into a room
    /// set in the hill, not a mouth: its land is no frame, it stood as a slab of rock in the room (the pentagram room
    /// under its stone roof at map 1, 1362,883).
    fn mouth_land(cells: &HashMap<(i32, i32), PlayerCaveCell>, exits: &HashSet<(i32, i32)>, map: &impl CaveCells)
        -> HashSet<(i32, i32)> {
        let mut mouth = HashSet::new();
        for (&(x, y), cell) in cells {
            let (high, land_z) = (i32::from(cell.high), i32::from(cell.land_z));
            let buried = land_z - high >= CAVE_MIN_BURY_DEPTH;
            if cell.distance != 0 || !buried || !SIDES.iter().any(|&(dx, dy)| exits.contains(&(x + dx, y + dy))) {
                continue;
            }
            let built_ceiling = map.surface_tops(x, y).iter()
                .any(|&top| top > high + PLAYER_CEILING_MIN_RISE && land_z - top < CAVE_MIN_BURY_DEPTH);
            if built_ceiling {
                continue;
            }
            for quad in [(x, y), (x - 1, y), (x, y - 1), (x - 1, y - 1)] {
                if cells.contains_key(&quad) {
                    mouth.insert(quad);
                }
            }
        }
        mouth
    }

    pub fn floor_z(&self) -> i32 {
        self.floor_z
    }

    /// How many cells are the cave's.
    pub fn inside_cells(&self) -> usize {
        self.inside_cells
    }

    pub fn surroundings(&self) -> CaveSurroundings {
        self.surroundings
    }

    /// Whether the land of the cell (`x`, `y`) is the cave's mouth (module docs): drawn whole, over the z-view's cut
    /// and in the black surroundings, and not darkened.
    pub fn owns_land(&self, x: i32, y: i32) -> bool {
        self.mouth_land.contains(&(x, y))
    }

    /// Whether the cave has a mouth whose land it draws (`owns_land`).
    pub fn has_mouth_land(&self) -> bool {
        !self.mouth_land.is_empty()
    }

    /// The cells whose land is the cave's mouth (`owns_land`).
    pub fn mouth_land_cells(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        self.mouth_land.iter().copied()
    }

    /// The blocks where what the cave does to the statics, the lights and the land (`static_view`, `light_max_z`,
    /// `owns_land`) may differ from what `other` does: `None` where it may differ everywhere, outside the caves drawn
    /// in other surroundings. A cell that neither cave holds is drawn by its own land alone. Only the floor
    /// (`floor_z`) is not read there.
    fn changed_blocks(&self, other: &PlayerCave) -> Option<HashSet<(u32, u32)>> {
        if self.surroundings != other.surroundings {
            return None;
        }
        let mut cells = HashSet::new();
        for (a, b) in [(self, other), (other, self)] {
            cells.extend(a.cells.iter().filter(|&(cell, value)| b.cells.get(cell) != Some(value))
                .map(|(&cell, _)| cell));
            cells.extend(a.exits.difference(&b.exits).copied());
            cells.extend(a.mouth_land.difference(&b.mouth_land).copied());
            // A static reads the other floors of its cell's neighbours too.
            for (&(x, y), tops) in &a.other_floors {
                if b.other_floors.get(&(x, y)) != Some(tops) {
                    cells.insert((x, y));
                    cells.extend(NEIGHBOURS.iter().map(|&(dx, dy)| (x + dx, y + dy)));
                }
            }
        }
        Some(cells.into_iter()
            .filter_map(|(x, y)| Some((u32::try_from(x).ok()?, u32::try_from(y).ok()?)))
            .map(|(x, y)| (x / MAP_STORAGE_BLOCK_TILE_DIM, y / MAP_STORAGE_BLOCK_TILE_DIM))
            .collect())
    }

    /// What the cave does to a static at `z` with tile flags `flags` and height `height` on the cell (`x`, `y`),
    /// `land_z` giving the cell's land z where the cave did not read it: `Lifted`, the cave's; `Outside`, drawn as
    /// outside the cave (`CaveSurroundings::Dimmed`); `Hidden`, not drawn.
    pub fn static_view(&self, x: i32, y: i32, z: i16, flags: u64, height: i8, land_z: impl FnOnce() -> Option<i32>)
        -> CaveStatic {
        let static_z = z;
        let z = i32::from(z);
        let outside = match self.surroundings {
            CaveSurroundings::Dimmed => CaveStatic::Outside,
            CaveSurroundings::Black => CaveStatic::Hidden,
        };
        let buried = |land_z: i32| land_z - z >= CAVE_MIN_BURY_DEPTH;
        let Some(cell) = self.cells.get(&(x, y)) else {
            return if land_z().is_some_and(buried) { CaveStatic::Hidden } else { outside };
        };
        let (low, high, land_z) = (i32::from(cell.low), i32::from(cell.high), i32::from(cell.land_z));
        let distance = i32::from(cell.distance);
        // Under the mouth's land, drawn whole in front of it, the cave's floor is covered, as in the KR client: its art,
        // standing upright at one depth, would show through the steep land as teeth along the opening's bottom edge.
        if self.mouth_land.contains(&(x, y)) && is_buried_floor(flags, height, static_z, || Some(land_z)) {
            return CaveStatic::Hidden;
        }
        if distance == 0 {
            return if low - CAVE_LEVEL_HEIGHT <= z && z < high + CAVE_LEVEL_HEIGHT { CaveStatic::Lifted } else { CaveStatic::Hidden };
        }
        // On an exit, what stands at the cave's level, not water, frames its mouth with the land (`owns_land`): the
        // cave entrance art standing in the opening.
        let rock = flags & TaeFlag::Wet.bits() == 0;
        if rock && self.exits.contains(&(x, y)) && low - CAVE_LEVEL_HEIGHT <= z && z < high + CAVE_LEVEL_HEIGHT {
            return CaveStatic::Lifted;
        }
        // Around the cave: a buried floor is another tunnel's, and what stands on one under the cave's floor, or next to
        // one, a level up from it at most: the walls and the bones of a tunnel below.
        if is_buried_floor(flags, height, static_z, || Some(land_z)) {
            return CaveStatic::Hidden;
        }
        let other_level = |cell: (i32, i32)| self.other_floors.get(&cell).is_some_and(|tops|
            tops.iter().any(|&top| i32::from(top) <= z && z < i32::from(top) + CAVE_LEVEL_HEIGHT));
        if z < low && (other_level((x, y)) || NEIGHBOURS.iter().any(|&(dx, dy)| other_level((x + dx, y + dy)))) {
            return CaveStatic::Hidden;
        }
        let wall_bottom = low - CAVE_WALL_DROP_PER_CELL * (distance + CAVE_WALL_DROP_SLACK_CELLS);
        // Buried, as the rock walls are: the rocks and logs lying on the land outside, a little under it, are not lifted,
        // nor the water under a shore's lip: rock is never wet.
        if rock && buried(land_z) && z < high + CAVE_LEVEL_HEIGHT && z >= wall_bottom {
            CaveStatic::Lifted
        } else if buried(land_z) {
            CaveStatic::Hidden
        } else {
            outside
        }
    }

    /// The z limit of the light cover (lighting/light_cover.rs) of a light the cave draws (`CaveStatic::Lifted`) on the cell
    /// (`x`, `y`): over its floors' level, what is not drawn covers nothing.
    fn light_max_z(&self, x: i32, y: i32) -> i32 {
        self.cells.get(&(x, y)).map_or(NO_Z_VIEW_LIMIT, |cell| i32::from(cell.high) + CAVE_LEVEL_HEIGHT)
    }
}

/// How a light shows (`CavesRes::light_view`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaveLight {
    /// The z limit of its cover (lighting/light_cover.rs).
    pub max_z: i32,
    /// Outside the player's cave, darkened with what is around it (`CaveSurroundings::Dimmed`).
    pub outside: bool,
}

/// The floor top over its z (`surface_top`) of each item graphic, `NOT_A_FLOOR` for the others.
struct ItemSurfaces(Vec<i16>);

impl ItemSurfaces {
    fn new(tilemeta: &TileMetaPackage) -> Self {
        Self(tilemeta.item_tiles().iter()
            .map(|item| surface_top(item.flags, item.height, 0).map_or(NOT_A_FLOOR, |top| top as i16))
            .collect())
    }

    fn top(&self, graphic: u16, z: i16) -> Option<i32> {
        let rise = *self.0.get(usize::from(graphic))?;
        (rise != NOT_A_FLOOR).then(|| i32::from(z) + i32::from(rise))
    }
}

/// The cells of one package chunk: land z and Surface tops, the tops of cell `i` in `tops[starts[i]..starts[i + 1]]`.
struct ChunkCells {
    land_z: Vec<i16>,
    starts: Vec<u32>,
    tops: Vec<i32>,
}

impl ChunkCells {
    fn read(map: &UddpReader, statics: &UddpReader, surfaces: &ItemSurfaces, chunk_index: u32) -> eyre::Result<Self> {
        let land_z = read_package_chunk_land_z(map, chunk_index)?;
        let mut cell_tops = read_package_chunk_statics(statics, chunk_index)?
            .into_iter()
            .filter_map(|tile| {
                let cell = usize::from(tile.y_offset) * PACKAGE_CHUNK_CELL_DIM as usize + usize::from(tile.x_offset);
                Some((cell, surfaces.top(tile.graphic, tile.z)?)).filter(|(cell, _)| *cell < CHUNK_CELLS)
            })
            .collect::<Vec<_>>();
        cell_tops.sort_unstable();
        let mut starts = vec![0u32; CHUNK_CELLS + 1];
        for &(cell, _) in &cell_tops {
            starts[cell + 1] += 1;
        }
        for index in 0..CHUNK_CELLS {
            starts[index + 1] += starts[index];
        }
        Ok(Self { land_z, starts, tops: cell_tops.into_iter().map(|(_, top)| top).collect() })
    }

    fn tops(&self, cell: usize) -> &[i32] {
        &self.tops[self.starts[cell] as usize..self.starts[cell + 1] as usize]
    }

    /// The candidates of the chunk (`cave_floor`) with their floors, its first cell at `origin` on a map `width` by
    /// `height` cells.
    fn candidates(&self, origin: (i32, i32), width: i32, height: i32) -> impl Iterator<Item = ((i32, i32), i32)> + '_ {
        let dim = PACKAGE_CHUNK_CELL_DIM as usize;
        (0..CHUNK_CELLS).filter_map(move |cell| {
            let (x, y) = (origin.0 + (cell % dim) as i32, origin.1 + (cell / dim) as i32);
            let floor = cave_floor(i32::from(self.land_z[cell]), self.tops(cell))?;
            (x < width && y < height).then_some(((x, y), floor))
        })
    }
}

/// The package chunks of a map read so far, as `CaveCells`.
struct MapChunks {
    width: i32,
    height: i32,
    chunks: HashMap<u32, ChunkCells>,
}

impl MapChunks {
    /// The chunk of the cell (`x`, `y`) and the cell's index in it; `None` off the map.
    fn locate(&self, x: i32, y: i32) -> Option<(u32, usize)> {
        package_chunk_cell(self.width as u32, self.height as u32, x, y)
    }

    /// The first cell of the chunk `chunk`.
    fn chunk_origin(&self, chunk: u32) -> (i32, i32) {
        let dim = PACKAGE_CHUNK_CELL_DIM;
        let height_chunks = (self.height as u32).div_ceil(dim);
        (((chunk / height_chunks) * dim) as i32, ((chunk % height_chunks) * dim) as i32)
    }
}

impl CaveCells for MapChunks {
    fn land_z(&self, x: i32, y: i32) -> Option<i32> {
        let (chunk, cell) = self.locate(x, y)?;
        Some(i32::from(*self.chunks.get(&chunk)?.land_z.get(cell)?))
    }

    fn surface_tops(&self, x: i32, y: i32) -> &[i32] {
        self.locate(x, y).and_then(|(chunk, cell)| Some(self.chunks.get(&chunk)?.tops(cell))).unwrap_or(&[])
    }
}

/// Finds the player's cave on a map, keeping the package chunks it read around the player.
pub struct PlayerCaveFinder {
    map_id: u32,
    map: Arc<UddpReader>,
    statics: Arc<UddpReader>,
    surfaces: ItemSurfaces,
    chunks: MapChunks,
}

impl PlayerCaveFinder {
    fn new(map_id: u32, width: u32, height: u32, map: Arc<UddpReader>, statics: Arc<UddpReader>, tilemeta: &TileMetaPackage)
        -> Self {
        let chunks = MapChunks { width: width as i32, height: height as i32, chunks: HashMap::new() };
        Self { map_id, map, statics, surfaces: ItemSurfaces::new(tilemeta), chunks }
    }

    /// The package chunk (column, row) of the cell (`x`, `y`).
    fn chunk_of(x: i32, y: i32) -> (i32, i32) {
        let dim = PACKAGE_CHUNK_CELL_DIM as i32;
        (x.div_euclid(dim), y.div_euclid(dim))
    }

    /// Reads the chunk (column, row) unless read or off the map.
    fn load(&mut self, (column, row): (i32, i32)) -> eyre::Result<()> {
        let dim = PACKAGE_CHUNK_CELL_DIM as i32;
        let Some((chunk, _)) = self.chunks.locate(column * dim, row * dim) else {
            return Ok(());
        };
        if !self.chunks.chunks.contains_key(&chunk) {
            let cells = ChunkCells::read(&self.map, &self.statics, &self.surfaces, chunk)?;
            self.chunks.chunks.insert(chunk, cells);
        }
        Ok(())
    }

    /// The cave of the player at `z` on (`x`, `y`) (module docs); `None` out of one.
    fn find(&mut self, x: i32, y: i32, z: i32, surroundings: CaveSurroundings) -> eyre::Result<Option<PlayerCave>> {
        let centre = Self::chunk_of(x, y);
        self.load(centre)?;
        let Some(floor) = player_cave_floor(&self.chunks, x, y, z) else {
            return Ok(None);
        };
        let reach = PLAYER_CAVE_REACH_CHUNKS;
        let in_reach = |x: i32, y: i32| {
            let (column, row) = Self::chunk_of(x, y);
            (column - centre.0).abs() <= reach && (row - centre.1).abs() <= reach
        };
        for row in centre.1 - reach..=centre.1 + reach {
            for column in centre.0 - reach..=centre.0 + reach {
                self.load((column, row))?;
            }
        }
        // The chunks out of reach go; those just out stay for the next steps.
        let height_chunks = (self.chunks.height as u32).div_ceil(PACKAGE_CHUNK_CELL_DIM) as i32;
        self.chunks.chunks.retain(|&chunk, _| {
            let (column, row) = (chunk as i32 / height_chunks, chunk as i32 % height_chunks);
            (column - centre.0).abs() <= reach + 1 && (row - centre.1).abs() <= reach + 1
        });
        let inside = player_cave_cells(&self.chunks, x, y, floor, in_reach);
        Ok(Some(PlayerCave::new(&inside, floor, &self.chunks, in_reach, surroundings)))
    }
}

/// What a map's caves are read from: its map and statics packages, and the floor tops of the item graphics.
struct CavePackages {
    map: Arc<UddpReader>,
    statics: Arc<UddpReader>,
    surfaces: ItemSurfaces,
}

impl CavePackages {
    fn read(&self, chunk: u32) -> eyre::Result<ChunkCells> {
        ChunkCells::read(&self.map, &self.statics, &self.surfaces, chunk)
    }
}

/// The package chunks a cave job read (`CaveFinder::update`), as cells read on demand.
struct PackageCells<'a> {
    packages: &'a CavePackages,
    chunks: MapChunks,
    /// How many chunks it read.
    read: usize,
}

impl CaveCells for PackageCells<'_> {
    fn land_z(&self, x: i32, y: i32) -> Option<i32> {
        self.chunks.land_z(x, y)
    }

    fn surface_tops(&self, x: i32, y: i32) -> &[i32] {
        self.chunks.surface_tops(x, y)
    }
}

impl CaveCellReader for PackageCells<'_> {
    fn read_around(&mut self, x: i32, y: i32) -> eyre::Result<()> {
        for (dx, dy) in std::iter::once((0, 0)).chain(NEIGHBOURS) {
            let Some((chunk, _)) = self.chunks.locate(x + dx, y + dy) else {
                continue;
            };
            if !self.chunks.chunks.contains_key(&chunk) {
                self.chunks.chunks.insert(chunk, self.packages.read(chunk)?);
                self.read += 1;
            }
        }
        Ok(())
    }
}

/// A component found (`CaveFinder`).
struct FoundCave {
    /// Its cells.
    cells: Box<[(i32, i32)]>,
    /// The package chunks of its cells and of their neighbours: those its flood read, and those that keep it while one
    /// is in view.
    chunks: Box<[u32]>,
    /// Its caves when it shows (`CaveMap::new`): its cells and the ring around them.
    shown: Option<CaveMap>,
    /// When one of its `chunks` was last in view.
    last_seen: Instant,
}

/// What a cave job did (`CaveFinder::update`).
#[derive(Clone, Copy, Debug, Default)]
struct CaveUpdate {
    /// The package chunks it read.
    chunks_read: usize,
    /// The components it found, and how many of them show.
    found: usize,
    found_shown: usize,
    /// The components it dropped, out of view for `IDLE_WORLD_DATA_TIMEOUT`, and how many of them showed.
    dropped: usize,
    dropped_shown: usize,
    /// How long it took.
    elapsed: Duration,
}

/// The caves of a map found from the view outward (module docs): every component met in view, shown or hidden, with
/// what it read, so none is flooded twice while kept.
struct CaveFinder {
    map_id: u32,
    width: i32,
    height: i32,
    packages: CavePackages,
    /// The components found, by id.
    caves: HashMap<u32, FoundCave>,
    next_id: u32,
    /// The component of each cell of `caves`.
    owners: HashMap<(i32, i32), u32>,
    /// The package chunks whose candidates all lie in `caves`, each with when it was last in view.
    resolved: HashMap<u32, Instant>,
    /// The shown caves of `caves`: the caves drawn over the map.
    drawn: Arc<CaveMap>,
}

impl CaveFinder {
    fn new(map_id: u32, width: u32, height: u32, map: Arc<UddpReader>, statics: Arc<UddpReader>,
        tilemeta: &TileMetaPackage) -> Self {
        Self {
            map_id,
            width: width as i32,
            height: height as i32,
            packages: CavePackages { map, statics, surfaces: ItemSurfaces::new(tilemeta) },
            caves: HashMap::new(),
            next_id: 0,
            owners: HashMap::new(),
            resolved: HashMap::new(),
            drawn: Arc::new(CaveMap::default()),
        }
    }

    /// The package chunks of the cells the land in view `targets` reads on the finder's map
    /// (`VisibleLandChunkTargets::read_blocks`): those are the cells the caves are drawn on, and every component with a
    /// cell next to one has a candidate in them.
    fn view_chunks(&self, targets: &VisibleLandChunkTargets) -> HashSet<u32> {
        let (block, dim) = (MAP_STORAGE_BLOCK_TILE_DIM as i32, PACKAGE_CHUNK_CELL_DIM as i32);
        let cells = |blocks: &std::ops::RangeInclusive<i32>, size: i32|
            (blocks.start() * block).max(0)..=((blocks.end() + 1) * block - 1).min(size - 1);
        let mut chunks = HashSet::new();
        for (blocks_x, blocks_y) in targets.read_blocks(self.map_id) {
            let (xs, ys) = (cells(&blocks_x, self.width), cells(&blocks_y, self.height));
            for column in xs.start() / dim..=xs.end() / dim {
                for row in ys.start() / dim..=ys.end() / dim {
                    if let Some((chunk, _)) = package_chunk_cell(self.width as u32, self.height as u32, column * dim,
                        row * dim) {
                        chunks.insert(chunk);
                    }
                }
            }
        }
        chunks
    }

    /// Looks from the view `targets` at `now`: keeps the components and chunks in view, drops those out of it for
    /// `IDLE_WORLD_DATA_TIMEOUT`, then reads the chunks in view not read yet, in parallel, and floods the component of
    /// each candidate there not found yet, reading the chunks it reaches. `drawn` follows the shown components.
    fn update(&mut self, targets: &VisibleLandChunkTargets, now: Instant) -> eyre::Result<CaveUpdate> {
        let started = Instant::now();
        let view = self.view_chunks(targets);
        let mut update = CaveUpdate::default();
        for chunk in &view {
            if let Some(seen) = self.resolved.get_mut(chunk) {
                *seen = now;
            }
        }
        for cave in self.caves.values_mut() {
            if cave.chunks.iter().any(|chunk| view.contains(chunk)) {
                cave.last_seen = now;
            }
        }
        let idle = |seen: Instant| now.saturating_duration_since(seen) >= IDLE_WORLD_DATA_TIMEOUT;
        let dropped = self.caves.iter().filter(|(_, cave)| idle(cave.last_seen)).map(|(&id, _)| id).collect::<Vec<_>>();
        for id in dropped {
            let cave = self.caves.remove(&id).expect("a cave found");
            for cell in &cave.cells {
                self.owners.remove(cell);
            }
            // Its chunks are read again when back in view.
            for chunk in &cave.chunks {
                self.resolved.remove(chunk);
            }
            update.dropped += 1;
            update.dropped_shown += usize::from(cave.shown.is_some());
        }
        self.resolved.retain(|_, seen| !idle(*seen));

        let unread = view.into_iter().filter(|chunk| !self.resolved.contains_key(chunk)).collect::<Vec<_>>();
        // The chunks in view not read yet, read in parallel: the floods start from their candidates not found yet.
        let reads = unread.iter().map(|_| OnceLock::new()).collect::<Vec<OnceLock<eyre::Result<ChunkCells>>>>();
        let packages = &self.packages;
        background_pool().for_each_index(unread.len(), &|index| {
            let _ = reads[index].set(packages.read(unread[index]));
        });
        let mut cells = PackageCells {
            packages,
            chunks: MapChunks { width: self.width, height: self.height, chunks: HashMap::new() },
            read: unread.len(),
        };
        let mut starts = Vec::new();
        for (&chunk, read) in unread.iter().zip(reads) {
            let read = read.into_inner().expect("a chunk read")?;
            let origin = cells.chunks.chunk_origin(chunk);
            starts.extend(read.candidates(origin, self.width, self.height).filter(|(cell, _)| !self.owners.contains_key(cell)));
            cells.chunks.chunks.insert(chunk, read);
        }
        for (start, floor) in starts {
            // Found by the flood of an earlier start.
            if self.owners.contains_key(&start) {
                continue;
            }
            let component = flood_cave_component(&mut cells, start, floor)?;
            let mut chunks = HashSet::new();
            for &(x, y) in component.floors.keys() {
                for (dx, dy) in std::iter::once((0, 0)).chain(NEIGHBOURS) {
                    chunks.extend(cells.chunks.locate(x + dx, y + dy).map(|(chunk, _)| chunk));
                }
            }
            let id = self.next_id;
            self.next_id += 1;
            self.owners.extend(component.floors.keys().map(|&cell| (cell, id)));
            let shown = component.has_mouth.then(|| CaveMap::new(&component.floors, &cells));
            update.found += 1;
            update.found_shown += usize::from(shown.is_some());
            self.caves.insert(id, FoundCave {
                cells: component.floors.into_keys().collect(),
                chunks: chunks.into_iter().collect(),
                shown,
                last_seen: now,
            });
        }
        // The chunks in view now hold no candidate not found, nor do those the floods read whose candidates they all
        // found: none of them is read again while kept.
        for chunk in unread {
            self.resolved.insert(chunk, now);
        }
        for (&chunk, read) in &cells.chunks.chunks {
            let origin = cells.chunks.chunk_origin(chunk);
            if !self.resolved.contains_key(&chunk)
                && read.candidates(origin, self.width, self.height).all(|(cell, _)| self.owners.contains_key(&cell)) {
                self.resolved.insert(chunk, now);
            }
        }
        update.chunks_read = cells.read;
        update.elapsed = started.elapsed();
        if update.found_shown + update.dropped_shown > 0 {
            self.drawn = Arc::new(CaveMap::merged(self.caves.values().filter_map(|cave| cave.shown.as_ref())));
        }
        Ok(update)
    }
}

/// The caves found on a map (`CavesRes::maps`).
struct MapCaves {
    /// Its finder; `None` while a job has it (`CavesRes::finding`), and after a job failed: the map's caves are not
    /// drawn then.
    finder: Option<CaveFinder>,
    /// Its finder's caves as of its last job (`CaveFinder::drawn`), `None` while none shows.
    drawn: Option<Arc<CaveMap>>,
    /// The view its finder last looked from, and when.
    view: VisibleLandChunkTargets,
    looked_at: Instant,
    /// When it was last the map drawn with its caves found.
    shown_at: Instant,
}

/// Whether `a` and `b` are the same caves, or both none.
fn same_caves(a: &Option<Arc<CaveMap>>, b: &Option<Arc<CaveMap>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// The cells whose caves packing the land chunk `chunk` reads: its blocks and the ring of blocks around them, whose
/// cells it packs too (draw_mesh.rs).
fn land_chunk_cave_cells(chunk: &LCMesh) -> AtlasCells {
    let blocks = |chunk_units: u32| chunk_units * CHUNK_STORAGE_BLOCKS_DIM;
    let first = UVec2::new(blocks(chunk.gx), blocks(chunk.gy)).saturating_sub(UVec2::ONE);
    let last = UVec2::new(blocks(chunk.gx + chunk.scale), blocks(chunk.gy + chunk.scale));
    map_block_cells(first.x, first.y).union(map_block_cells(last.x, last.y))
}

/// Packs again the land chunks among `chunks` whose caves changed after `revision` (`land_chunk_cave_cells`).
fn bake_changed_land(commands: &mut Commands, chunks: &Query<(Entity, &LCMesh)>, caves: &CavesRes, revision: u64) {
    for (entity, chunk) in chunks {
        if caves.changed_after(revision, land_chunk_cave_cells(chunk)) {
            commands.entity(entity).insert(PendingTextureBake);
        }
    }
}

/// A cave job's finder handed back with what it did (`CaveFinder::update`).
type CaveJob = (CaveFinder, eyre::Result<CaveUpdate>);

/// The shown caves while `world_rendering.caves` draws them over the map, and the player's cave.
#[derive(Resource, Default)]
pub struct CavesRes {
    /// The caves of the current map drawn now; `None` while hidden, before its first are found, or while the player
    /// is in a cave (`player`).
    active: Option<Arc<CaveMap>>,
    /// The player's cave, with "Show Only the Player's Floor" on and the player in one.
    player: Option<Arc<PlayerCave>>,
    /// Counts the changes of `active` and `player`, so the caches built from them rebuild what read the cells changed
    /// (`changed_after`).
    revision: u64,
    /// The cells whose caves changed, by 8x8 map block, each with the `revision` it changed at (`changed_after`).
    changes: BlockChangeLog,
    /// The caves found so far, by map: those of a map not drawn with its caves for `IDLE_WORLD_DATA_TIMEOUT` go.
    maps: HashMap<u32, MapCaves>,
    /// The map whose finder a background job has, and the job.
    finding: Option<(u32, Task<CaveJob>)>,
}

impl CavesRes {
    /// Takes the finder back from a cave job on the map `map_id` that ended with `outcome`. The caves it found or
    /// dropped are drawn from `sys_update_caves`, which changes `revision` for the cells they hold: what it dropped had
    /// been out of view for `IDLE_WORLD_DATA_TIMEOUT`, so no cache in view rebuilds for it.
    fn take_job(&mut self, map_id: u32, outcome: TaskPoll<CaveJob>) {
        let Some(map) = self.maps.get_mut(&map_id) else {
            return;
        };
        let error = match outcome {
            TaskPoll::Ready((finder, Ok(update))) => {
                if update.found_shown + update.dropped_shown > 0 {
                    map.drawn = Some(finder.drawn.clone()).filter(|drawn| drawn.inside_cells() > 0);
                }
                if update.found + update.dropped > 0 {
                    console_logger::one(LogSev::Info, LogAbout::RenderWorldLand, &format!(
                        "Caves of map {map_id}: found {} ({} shown) reading {} package chunks, dropped {} ({} shown) \
                        out of view, in {} µs ({} µs since asked); {} cells drawn over the map.", update.found,
                        update.found_shown, update.chunks_read, update.dropped, update.dropped_shown,
                        update.elapsed.as_micros(), map.looked_at.elapsed().as_micros(),
                        map.drawn.as_ref().map_or(0, |drawn| drawn.inside_cells())));
                }
                map.finder = Some(finder);
                return;
            }
            TaskPoll::Ready((_, Err(error))) => format!("{error:#}"),
            TaskPoll::Pending | TaskPoll::Failed => "the cave job panicked".to_owned(),
        };
        console_logger::one(LogSev::Warn, LogAbout::RenderWorldLand,
            &format!("Caves of map {map_id} are not drawn over the map: {error}"));
        map.drawn = None;
    }

    pub fn active(&self) -> Option<&CaveMap> {
        self.active.as_deref()
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Whether the caves of any of the cells `read` may have changed since `revision` was `revision`, so a cache built
    /// from them then rebuilds only what read the cells changed: every cell may have when the log no longer reaches
    /// back to `revision`, or a change touched every cell (the player entering or leaving a cave).
    pub fn changed_after(&self, revision: u64, read: AtlasCells) -> bool {
        self.changes.changed_after(revision, read)
    }

    /// `record_change`, for the tests of the caches built from the caves.
    #[cfg(test)]
    pub(crate) fn record_change_for_tests(&mut self, blocks: Option<HashSet<(u32, u32)>>) {
        self.record_change(blocks);
    }

    /// Changes `revision` for a change of the caves of the 8x8 map blocks `blocks`, of every cell for `None`. A change
    /// of no block keeps it.
    fn record_change(&mut self, blocks: Option<HashSet<(u32, u32)>>) {
        if blocks.as_ref().is_some_and(HashSet::is_empty) {
            return;
        }
        self.revision += 1;
        self.changes.record(self.revision, blocks.as_ref());
    }

    pub fn player(&self) -> Option<&PlayerCave> {
        self.player.as_deref()
    }

    /// Forgets the caves found on the map `map_id`, and drops a job finding them (dropping its task cancels it), while
    /// a scene's base hides its statics (`LazyStaticsStore::statics_shown`): no finder is built then, the drawn caves
    /// switch to none (`switch_active`), and they are found again once the statics show. The finders read the statics
    /// package as it is, so the caves found under the map's statics would keep lowering the land with none left there.
    fn forget_hidden_statics(&mut self, map_id: u32, statics_shown: bool) {
        if statics_shown {
            return;
        }
        if self.finding.as_ref().is_some_and(|(job_map, _)| *job_map == map_id) {
            self.finding = None;
        }
        if self.maps.remove(&map_id).is_some() {
            console_logger::one(LogSev::Info, LogAbout::RenderWorldLand,
                &format!("Caves of map {map_id}: dropped, its statics are hidden."));
        }
    }

    /// Draws the caves `next` over the map in place of those drawn, recording the blocks they change; returns the
    /// revision before, for the land chunks to pack again (`bake_changed_land`), or `None` for the same caves.
    fn switch_active(&mut self, next: Option<Arc<CaveMap>>) -> Option<u64> {
        if same_caves(&self.active, &next) {
            return None;
        }
        let changed = CaveMap::changed_blocks(self.active(), next.as_deref());
        let seen = self.revision;
        self.active = next;
        self.record_change(Some(changed));
        Some(seen)
    }

    /// The caves drawn over the map and the player's cave (`active`, `player`), for a reader off the main thread.
    pub fn shared(&self) -> (Option<Arc<CaveMap>>, Option<Arc<PlayerCave>>) {
        (self.active.clone(), self.player.clone())
    }

    /// How a light on the static at `z` with tile flags `flags` and height `height` on the cell (`x`, `y`) shows under
    /// the view's limit `max_z`, `land_z` giving the cell's land z: `None` when the player's cave hides its static
    /// (`PlayerCave::static_view`); else the cover limit, `max_z` or the caves' (`CaveMap::light_max_z`,
    /// `PlayerCave::light_max_z`), and whether it is darkened outside the player's cave.
    pub fn light_view(&self, x: u32, y: u32, z: i16, flags: u64, height: i8, land_z: impl FnOnce() -> Option<i32>,
        max_z: i32) -> Option<CaveLight> {
        let Some(cave) = self.player() else {
            let max_z = self.active().map_or(max_z, |caves| caves.light_max_z(x, y, max_z));
            return Some(CaveLight { max_z, outside: false });
        };
        let (x, y) = (x as i32, y as i32);
        match cave.static_view(x, y, z, flags, height, land_z) {
            CaveStatic::Lifted => Some(CaveLight { max_z: cave.light_max_z(x, y), outside: false }),
            CaveStatic::Outside => Some(CaveLight { max_z, outside: true }),
            CaveStatic::Hidden => None,
        }
    }

    /// What the caves do to a mobile standing at `z` on the cell (`x`, `y`): what they do to a static there that is
    /// neither a floor nor water (`PlayerCave::static_view`, `CaveMap::static_view`). On a cave's floor the mobile is
    /// `Lifted` with the floor it stands on: that floor is drawn in front of what is around the cave, and covered a
    /// mobile left behind it whole.
    pub fn mobile_view(&self, x: i32, y: i32, z: i16) -> CaveStatic {
        match (self.player(), self.active()) {
            (Some(cave), _) => cave.static_view(x, y, z, MOBILE_TILE_FLAGS, MOBILE_TILE_HEIGHT, || None),
            (None, Some(caves)) => caves.static_view(x, y, z),
            (None, None) => CaveStatic::Outside,
        }
    }

    /// How far the land takes the tone of what is outside the player's cave (`SceneUniform::land_outside_dimming`,
    /// `LAND_OUTSIDE_DIMMED`): all of it is outside the cave but for its mouth.
    pub fn land_outside_dimming(&self) -> f32 {
        match self.player().map(PlayerCave::surroundings) {
            Some(CaveSurroundings::Dimmed) => LAND_OUTSIDE_DIMMED,
            _ => 0.0,
        }
    }
}

/// What the player's cave was last found from: the map, the player's cell and z, `world_rendering.cave_surroundings`
/// and whether the map's statics are shown (`LazyStaticsStore::statics_shown`).
type PlayerCaveInputs = (u32, u16, u16, i16, CaveSurroundings, bool);

/// Whether the map `map_id`'s statics are shown (`LazyStaticsStore::statics_shown`); a map without a store shows none
/// to hide.
fn map_statics_shown(statics: &StaticsStoreRes, map_id: u32) -> bool {
    statics.0.get(map_id as usize).and_then(Option::as_ref).is_none_or(|store| store.lock().statics_shown())
}

/// Finds the player's cave when the player moves, with "Show Only the Player's Floor" on (module docs), and changes
/// `CavesRes::revision` for the cells it changes: every cell when the player enters or leaves a cave, as the statics
/// outside it are drawn as such (`STATIC_FLAG_CAVE_OUTSIDE`); else the blocks where the new cave does something else
/// (`PlayerCave::changed_blocks`). A cave found the same as the last one keeps it: the statics and lights built from
/// it are not rebuilt while the player walks in it. The land chunks whose cells changed are packed again when the new
/// cave or the last one has a mouth whose land it draws (`PlayerCave::owns_land`).
pub fn sys_update_player_cave(
    mut commands: Commands,
    chunks: Query<(Entity, &LCMesh)>,
    settings: Res<Settings>,
    scene_state: Res<SceneStateData>,
    player_q: Query<&Player>,
    map_planes: Option<Res<MapPlanesRes>>,
    statics_res: Res<StaticsStoreRes>,
    tilemeta_res: Option<Res<TileMetaPackageRes>>,
    mut caves: ResMut<CavesRes>,
    mut finder: Local<Option<PlayerCaveFinder>>,
    mut last_inputs: Local<Option<PlayerCaveInputs>>,
) {
    let map_id = scene_state.map_id;
    let pos = player_q.iter().find_map(|player| player.current_pos);
    let surroundings = settings.world_rendering.cave_surroundings;
    let statics_shown = map_statics_shown(&statics_res, map_id);
    let inputs = pos.filter(|_| settings.world_rendering.show_only_player_floor)
        .map(|pos| (map_id, pos.x, pos.y, pos.z, surroundings, statics_shown));
    if *last_inputs == inputs {
        return;
    }
    // A map without a finder (no statics package, or the tile data not loaded) has no player's cave, not the last
    // map's; its finder is tried again on the next frame. A map whose statics are hidden has none, without a retry.
    let mut retry = false;
    let next = match inputs {
        None | Some((.., false)) => None,
        Some((_, x, y, z, _, true)) => {
            if finder.as_ref().is_none_or(|finder| finder.map_id != map_id) {
                let plane = map_planes.as_ref().and_then(|planes| planes.0.get(map_id as usize)?.as_ref());
                let statics = statics_res.0.get(map_id as usize).and_then(|store| store.as_ref());
                *finder = match (plane, statics, tilemeta_res.as_ref()) {
                    (Some(plane), Some(statics), Some(tilemeta)) => {
                        let size = plane.size_cells();
                        Some(PlayerCaveFinder::new(map_id, size.width, size.height, plane.package(),
                            statics.lock().package(), tilemeta.for_world_analyses()))
                    }
                    _ => None,
                };
            }
            match finder.as_mut() {
                None => {
                    retry = true;
                    None
                }
                Some(finder) => {
                    let started = Instant::now();
                    match finder.find(i32::from(x), i32::from(y), i32::from(z), surroundings) {
                        Ok(cave) => {
                            if let Some(cave) = cave.as_ref().filter(|cave| caves.player.as_deref() != Some(cave)) {
                                console_logger::one(LogSev::Info, LogAbout::RenderWorldLand, &format!(
                                    "The player's cave: {} cells from floor z {}, found in {} us.",
                                    cave.inside_cells(), cave.floor_z(), started.elapsed().as_micros()));
                            }
                            cave
                        }
                        Err(error) => {
                            console_logger::one(LogSev::Warn, LogAbout::RenderWorldLand,
                                &format!("The player's cave is not drawn: {error:#}"));
                            None
                        }
                    }
                }
            }
        }
    };
    if !retry {
        *last_inputs = inputs;
    }
    if caves.player.as_deref() == next.as_ref() {
        return;
    }
    let changed = caves.player().zip(next.as_ref()).and_then(|(last, next)| last.changed_blocks(next));
    let mouth_land = |cave: Option<&PlayerCave>| cave.is_some_and(PlayerCave::has_mouth_land);
    let bake = mouth_land(caves.player()) || mouth_land(next.as_ref());
    let seen = caves.revision;
    caves.player = next.map(Arc::new);
    caves.record_change(changed);
    if bake {
        bake_changed_land(&mut commands, &chunks, &caves, seen);
    }
}

/// Finds the caves of the current map from the view in the background when the setting draws them (module docs), and
/// switches the drawn caves: the land chunks whose blocks changed (`CaveMap::changed_blocks`) are packed again to lower
/// their land (`CaveMap::floor_z`), and the statics and lights that read those cells follow `revision`
/// (`CavesRes::changed_after`). A job looks again when the view changes, and every `IDLE_WORLD_DATA_CHECK_INTERVAL`
/// for the components out of view to drop.
pub fn sys_update_caves(
    mut commands: Commands,
    settings: Res<Settings>,
    scene_state: Res<SceneStateData>,
    visible_land: Res<VisibleLandChunkTargets>,
    map_planes: Option<Res<MapPlanesRes>>,
    statics_res: Res<StaticsStoreRes>,
    tilemeta_res: Option<Res<TileMetaPackageRes>>,
    chunks: Query<(Entity, &LCMesh)>,
    mut caves: ResMut<CavesRes>,
) {
    let caves = caves.bypass_change_detection();
    if caves.finding.as_ref().is_some_and(|(_, task)| task.is_finished()) {
        let (map_id, mut task) = caves.finding.take().expect("a finished cave job");
        caves.take_job(map_id, task.poll());
    }

    let map_id = scene_state.map_id;
    let now = Instant::now();
    let finding = settings.world_rendering.caves == CaveView::DrawnOverMap;
    let statics_shown = map_statics_shown(&statics_res, map_id);
    caves.forget_hidden_statics(map_id, statics_shown);
    if let Some(map) = caves.maps.get_mut(&map_id).filter(|_| finding) {
        map.shown_at = now;
    }
    // The caves of a map left, or no longer drawn, go once out of view as long as the rest of the world data.
    let job_map = caves.finding.as_ref().map(|(job_map, _)| *job_map);
    caves.maps.retain(|&id, map| {
        let keep = Some(id) == job_map || now.duration_since(map.shown_at) < IDLE_WORLD_DATA_TIMEOUT;
        if !keep {
            console_logger::one(LogSev::Info, LogAbout::RenderWorldLand, &format!(
                "Caves of map {id}: dropped the {} components found, not drawn for {} s.",
                map.finder.as_ref().map_or(0, |finder| finder.caves.len()), IDLE_WORLD_DATA_TIMEOUT.as_secs()));
        }
        keep
    });
    if finding && statics_shown && caves.finding.is_none() {
        if !caves.maps.contains_key(&map_id) {
            let plane = map_planes.as_ref().and_then(|planes| planes.0.get(map_id as usize)?.as_ref());
            let statics = statics_res.0.get(map_id as usize).and_then(|store| store.as_ref());
            // Without the map's statics or the tile data no cave is found; tried again on the next frame.
            if let (Some(plane), Some(statics), Some(tilemeta)) = (plane, statics, tilemeta_res.as_ref()) {
                let size = plane.size_cells();
                let finder = CaveFinder::new(map_id, size.width, size.height, plane.package(), statics.lock().package(),
                    tilemeta.for_world_analyses());
                // An empty view: the first look is due once land is in view.
                caves.maps.insert(map_id, MapCaves { finder: Some(finder), drawn: None, view: default(), looked_at: now,
                    shown_at: now });
            }
        }
        if let Some(map) = caves.maps.get_mut(&map_id) {
            let due = map.view != *visible_land || now.duration_since(map.looked_at) >= IDLE_WORLD_DATA_CHECK_INTERVAL;
            if let Some(mut finder) = map.finder.take_if(|_| due) {
                let view = visible_land.clone();
                map.view = view.clone();
                map.looked_at = now;
                let task = background_pool().spawn(Priority::Visible, "caves from the view", move || {
                    let update = finder.update(&view, Instant::now());
                    (finder, update)
                });
                caves.finding = Some((map_id, task));
            }
        }
    }

    // The player's cave takes their place.
    let next = (finding && caves.player.is_none()).then(|| caves.maps.get(&map_id)?.drawn.clone()).flatten();
    if let Some(seen) = caves.switch_active(next) {
        bake_changed_land(&mut commands, &chunks, caves, seen);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::scene::VisibleLandChunkTarget;
    use crate::world::block_change_log::BLOCK_CHANGE_LOG_CAPACITY;
    use crate::render::terrain::TILE_NUM_PER_CHUNK_DIM;
    use crate::world::maps::MapPlane;
    use whole_map::cave_candidates;

    const ROCK: i32 = 60;

    /// The whole-map scan the caves were found by before `CaveFinder`, kept as the reference its caves are checked
    /// against: every package chunk read for candidates, the chunks holding them and their neighbours kept, and the
    /// candidates flooded all together.
    mod whole_map {
        use super::super::*;

        /// The candidates of the cells `x0..x1` by `y0..y1` (`cave_floor`), by cell.
        pub fn cave_candidates(cells: &impl CaveCells, x0: i32, y0: i32, x1: i32, y1: i32) -> HashMap<(i32, i32), i32> {
            let mut candidates = HashMap::new();
            for y in y0..y1 {
                for x in x0..x1 {
                    if let Some(floor) = cells.land_z(x, y).and_then(|land_z| cave_floor(land_z, cells.surface_tops(x, y))) {
                        candidates.insert((x, y), floor);
                    }
                }
            }
            candidates
        }

        /// The candidates that show: each component (eight neighbours, floors at most `WALK_STEP_Z` apart) with a
        /// mouth. `cells` must hold every candidate's neighbours.
        pub fn shown_cave_floors(cells: &impl CaveCells, candidates: &HashMap<(i32, i32), i32>)
            -> HashMap<(i32, i32), i32> {
            let mut shown = HashMap::new();
            let mut visited = HashSet::with_capacity(candidates.len());
            let mut component = Vec::new();
            let mut stack = Vec::new();
            for (&start, _) in candidates {
                if !visited.insert(start) {
                    continue;
                }
                component.clear();
                stack.push(start);
                let mut has_mouth = false;
                while let Some(cell) = stack.pop() {
                    component.push(cell);
                    let floor = candidates[&cell];
                    for (dx, dy) in NEIGHBOURS {
                        let next = (cell.0 + dx, cell.1 + dy);
                        match candidates.get(&next) {
                            Some(&next_floor) => {
                                if (next_floor - floor).abs() <= WALK_STEP_Z && visited.insert(next) {
                                    stack.push(next);
                                }
                            }
                            None => has_mouth = has_mouth || walk_reaches(cells, next.0, next.1, floor),
                        }
                    }
                }
                if has_mouth {
                    shown.extend(component.iter().map(|cell| (*cell, candidates[cell])));
                }
            }
            shown
        }

        /// The shown caves of a whole map `width` by `height` cells: every package chunk is read in parallel for
        /// candidates, then the chunks holding them and their neighbours are kept for the flood.
        pub fn find_map_caves(width: u32, height: u32, map: &UddpReader, statics: &UddpReader,
            tilemeta: &TileMetaPackage) -> eyre::Result<CaveMap> {
            let surfaces = ItemSurfaces::new(tilemeta);
            let chunk_rows = width.div_ceil(PACKAGE_CHUNK_CELL_DIM);
            let chunk_columns = height.div_ceil(PACKAGE_CHUNK_CELL_DIM);
            let chunk_count = chunk_rows * chunk_columns;
            let mut chunks = MapChunks { width: width as i32, height: height as i32, chunks: HashMap::new() };
            let threads = std::thread::available_parallelism().map_or(1, |threads| threads.get()) as u32;
            let per_thread = chunk_count.div_ceil(threads);
            let parts = std::thread::scope(|scope| {
                let workers = (0..threads).map(|thread| {
                    let surfaces = &surfaces;
                    scope.spawn(move || -> eyre::Result<Vec<(u32, ChunkCells)>> {
                        let mut kept = Vec::new();
                        for chunk in thread * per_thread..((thread + 1) * per_thread).min(chunk_count) {
                            let cells = ChunkCells::read(map, statics, surfaces, chunk)?;
                            let has_candidate = (0..CHUNK_CELLS)
                                .any(|cell| cave_floor(i32::from(cells.land_z[cell]), cells.tops(cell)).is_some());
                            if has_candidate {
                                kept.push((chunk, cells));
                            }
                        }
                        Ok(kept)
                    })
                }).collect::<Vec<_>>();
                workers.into_iter().map(|worker| worker.join().expect("cave scan thread")).collect::<Vec<_>>()
            });
            for part in parts {
                chunks.chunks.extend(part?);
            }

            let mut candidates = HashMap::new();
            for (&chunk, cells) in &chunks.chunks {
                let (origin_x, origin_y) =
                    ((chunk / chunk_columns) * PACKAGE_CHUNK_CELL_DIM, (chunk % chunk_columns) * PACKAGE_CHUNK_CELL_DIM);
                for cell in 0..CHUNK_CELLS {
                    if let Some(floor) = cave_floor(i32::from(cells.land_z[cell]), cells.tops(cell)) {
                        let x = (origin_x + cell as u32 % PACKAGE_CHUNK_CELL_DIM) as i32;
                        let y = (origin_y + cell as u32 / PACKAGE_CHUNK_CELL_DIM) as i32;
                        if x < chunks.width && y < chunks.height {
                            candidates.insert((x, y), floor);
                        }
                    }
                }
            }
            // The flood and the ring read the candidates' neighbours, which may lie in the chunks around.
            let mut missing = HashSet::new();
            for &(x, y) in candidates.keys() {
                for (dx, dy) in NEIGHBOURS {
                    if let Some((chunk, _)) = chunks.locate(x + dx, y + dy) {
                        if !chunks.chunks.contains_key(&chunk) {
                            missing.insert(chunk);
                        }
                    }
                }
            }
            for chunk in missing {
                chunks.chunks.insert(chunk, ChunkCells::read(map, statics, &surfaces, chunk)?);
            }

            let shown = shown_cave_floors(&chunks, &candidates);
            Ok(CaveMap::new(&shown, &chunks))
        }
    }

    /// Synthetic cells: rock at `ROCK` everywhere with no statics, unless set.
    #[derive(Clone, Default)]
    struct Cells(HashMap<(i32, i32), (i32, Vec<i32>)>);

    impl Cells {
        fn with(mut self, x: i32, y: i32, land_z: i32, tops: &[i32]) -> Self {
            self.0.insert((x, y), (land_z, tops.to_vec()));
            self
        }

        /// A floor at `floor` under land at `land_z` over `x0..x1` by `y0..y1`.
        fn floor(mut self, x0: i32, y0: i32, x1: i32, y1: i32, land_z: i32, floor: i32) -> Self {
            for y in y0..y1 {
                for x in x0..x1 {
                    self = self.with(x, y, land_z, &[floor]);
                }
            }
            self
        }

        /// A floor at `floor` under rock over `x0..x1` by `y0..y1`.
        fn tunnel(self, x0: i32, y0: i32, x1: i32, y1: i32, floor: i32) -> Self {
            self.floor(x0, y0, x1, y1, ROCK, floor)
        }

        /// The components with a mouth of the candidates over `-2..20` both ways, flooded one at a time.
        fn components(&self) -> Vec<CaveComponent> {
            let mut cells = self.clone();
            let mut found = HashSet::new();
            let mut components = Vec::new();
            for (start, floor) in cave_candidates(self, -2, -2, 20, 20) {
                if found.contains(&start) {
                    continue;
                }
                let component = flood_cave_component(&mut cells, start, floor).unwrap();
                found.extend(component.floors.keys().copied());
                components.extend(Some(component).filter(|component| component.has_mouth));
            }
            components
        }

        fn shown(&self) -> HashMap<(i32, i32), i32> {
            self.components().into_iter().flat_map(|component| component.floors).collect()
        }
    }

    impl CaveCells for Cells {
        fn land_z(&self, x: i32, y: i32) -> Option<i32> {
            Some(self.0.get(&(x, y)).map_or(ROCK, |cell| cell.0))
        }

        fn surface_tops(&self, x: i32, y: i32) -> &[i32] {
            self.0.get(&(x, y)).map_or(&[], |cell| cell.1.as_slice())
        }
    }

    impl CaveCellReader for Cells {
        fn read_around(&mut self, _x: i32, _y: i32) -> eyre::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn surface_tops_skip_roofs_and_impassables_and_halve_bridges() {
        let surface = TaeFlag::Surface.bits();
        assert_eq!(surface_top(surface, 4, 10), Some(14));
        assert_eq!(surface_top(surface | TaeFlag::Bridge.bits(), 5, 10), Some(12));
        assert_eq!(surface_top(surface | TaeFlag::Roof.bits(), 4, 10), None);
        assert_eq!(surface_top(surface | TaeFlag::Impassable.bits() | TaeFlag::Wet.bits(), 0, 10), None);
        assert_eq!(surface_top(TaeFlag::Wall.bits(), 20, 10), None);
    }

    /// A tunnel under rock whose end opens on grass at the floor's level shows, all of it, its floor rising a step at
    /// a time.
    #[test]
    fn cave_with_a_mouth_shows() {
        let cells = Cells::default().tunnel(2, 3, 9, 5, 0).with(5, 3, ROCK, &[2]).with(6, 3, ROCK, &[4])
            .with(1, 3, 1, &[]);
        let shown = cells.shown();
        assert_eq!(shown.len(), 14);
        assert_eq!(shown.get(&(6, 3)), Some(&4));
    }

    /// A floor under the ground reached by stairs, each step more than a walking step, stays hidden.
    #[test]
    fn basement_stays_hidden() {
        let cells = Cells::default().floor(2, 2, 6, 6, 0, -20);
        let cells = (0..10).fold(cells, |cells, x| (0..10).fold(cells, |cells, y| {
            if cells.0.contains_key(&(x, y)) { cells } else { cells.with(x, y, 0, &[]) }
        }));
        // The stairs: the top step is open ground, 7 above the floor.
        let cells = cells.with(1, 3, 0, &[-13]).with(2, 3, 0, &[-20, -18]);
        assert!(cave_candidates(&cells, 0, 0, 10, 10).len() >= 16);
        assert!(cells.shown().is_empty());
    }

    /// A buried floor with rock all around has no mouth.
    #[test]
    fn sealed_floor_stays_hidden() {
        let cells = Cells::default().tunnel(3, 3, 8, 6, 0);
        assert_eq!(cave_candidates(&cells, 0, 0, 10, 10).len(), 15);
        assert!(cells.shown().is_empty());
    }

    /// Two floors more than a walking step apart are two caves: only the one with the mouth shows.
    #[test]
    fn floors_a_step_apart_split_caves() {
        let cells = Cells::default().tunnel(2, 3, 5, 4, 0).tunnel(5, 3, 8, 4, 10).with(1, 3, 0, &[]);
        let shown = cells.shown();
        assert_eq!(shown.len(), 3);
        assert!(shown.keys().all(|&(x, _)| x < 5));
    }

    /// Inside a shown cave the land is lowered to the floor, the statics below the ceiling are lifted and the others hidden; around
    /// it only the buried statics below the ceiling are lifted; lights there are capped at the ceiling.
    #[test]
    fn cave_map_hides_and_lifts() {
        let cells = Cells::default().tunnel(2, 3, 5, 4, 0).with(1, 3, 0, &[]).with(2, 2, 20, &[]);
        let caves = CaveMap::new(&cells.shown(), &cells);
        assert_eq!(caves.inside_cells(), 3);
        assert_eq!(caves.floor_z(3, 3), Some(0));
        assert_eq!(caves.floor_z(3, 2), None);
        assert_eq!(caves.static_view(3, 3, 0), CaveStatic::Lifted);
        assert_eq!(caves.static_view(3, 3, 15), CaveStatic::Lifted);
        assert_eq!(caves.static_view(3, 3, 16), CaveStatic::Hidden);
        // Rock at `ROCK` around: a wall below the ceiling is lifted, and a static on the rock is left alone.
        assert_eq!(caves.static_view(3, 2, 5), CaveStatic::Lifted);
        assert_eq!(caves.static_view(3, 2, ROCK as i16), CaveStatic::Outside);
        // Land at 20 buries statics only below 5.
        assert_eq!(caves.static_view(2, 2, 4), CaveStatic::Lifted);
        assert_eq!(caves.static_view(2, 2, 5), CaveStatic::Outside);
        assert_eq!(caves.static_view(9, 9, 0), CaveStatic::Outside);
        assert_eq!(caves.light_max_z(3, 3, i32::MAX), CAVE_CEILING_HEADROOM);
        assert_eq!(caves.light_max_z(3, 3, 10), 10);
        assert_eq!(caves.light_max_z(3, 2, i32::MAX), i32::MAX);
    }

    /// The components flooded one at a time, their maps merged, give the map of all their floors and the floors of
    /// the whole-map scan, where the rings of one cave cross another and the rings of two caves meet: two tunnels
    /// side by side at floors a step too far apart and a third a row of rock away, each with a mouth.
    #[test]
    fn merged_components_are_the_map_of_all_their_floors() {
        let cells = Cells::default().tunnel(2, 3, 9, 4, 0).with(1, 3, 0, &[]).tunnel(2, 4, 9, 5, 10)
            .with(1, 4, 10, &[]).tunnel(2, 6, 9, 7, 4).with(1, 6, 4, &[]);
        let components = cells.components();
        assert_eq!(components.len(), 3);
        let parts = components.iter().map(|component| CaveMap::new(&component.floors, &cells)).collect::<Vec<_>>();
        assert_eq!(CaveMap::merged(&parts), CaveMap::new(&cells.shown(), &cells));
        assert_eq!(cells.shown(), whole_map::shown_cave_floors(&cells, &cave_candidates(&cells, -2, -2, 20, 20)));
    }

    /// A change of the caves drawn names the blocks whose caves differ: every cell whose land, statics or lights the
    /// caves draw otherwise lies in one, and a cave found leaves the blocks of the others out. Two tunnels with a
    /// mouth each, far enough apart that their blocks differ.
    #[test]
    fn cave_map_changes_name_the_blocks_drawn_otherwise() {
        let cells = Cells::default().tunnel(2, 3, 9, 4, 0).with(1, 3, 0, &[]).tunnel(12, 14, 18, 15, 0)
            .with(11, 14, 0, &[]);
        let components = cells.components();
        assert_eq!(components.len(), 2);
        let parts = components.iter().map(|component| CaveMap::new(&component.floors, &cells)).collect::<Vec<_>>();
        let both = CaveMap::merged(&parts);
        let (west, east) = if parts[0].floor_z(3, 3).is_some() { (&parts[0], &parts[1]) } else { (&parts[1], &parts[0]) };
        // What the caves do to a cell: its land's floor, the statics at every z, the lights' cover.
        let drawn = |caves: Option<&CaveMap>, x: u32, y: u32| (caves.and_then(|caves| caves.floor_z(x, y)),
            (-2 * ROCK..=2 * ROCK).map(|z| caves.map_or(CaveStatic::Outside, |caves| caves.static_view(x as i32,
                y as i32, z as i16))).collect::<Vec<_>>(),
            caves.map_or(i32::MAX, |caves| caves.light_max_z(x, y, i32::MAX)));
        let block = |(x, y): (u32, u32)| (x / MAP_STORAGE_BLOCK_TILE_DIM, y / MAP_STORAGE_BLOCK_TILE_DIM);
        for (from, to) in [(None, Some(west)), (Some(west), Some(&both)), (Some(&both), Some(east)), (Some(east), None)] {
            let changed = CaveMap::changed_blocks(from, to);
            let differing = (0..24).flat_map(|y| (0..24).map(move |x| (x, y)))
                .filter(|&(x, y)| drawn(from, x, y) != drawn(to, x, y)).map(block).collect::<HashSet<_>>();
            assert!(!differing.is_empty());
            assert!(differing.is_subset(&changed), "{differing:?} not all in {changed:?}");
        }
        let found = CaveMap::changed_blocks(Some(west), Some(&both));
        assert!(!found.contains(&block((3, 3))) && found.contains(&block((14, 14))), "{found:?}");
        assert!(CaveMap::changed_blocks(Some(&both), Some(&CaveMap::merged(&parts))).is_empty());
    }

    /// Hidden statics forget the map's caves, and the drawn caves switch to none, recording their blocks; shown
    /// statics, or another map's hidden, keep them.
    #[test]
    fn hidden_statics_forget_the_maps_caves() {
        const MAP: u32 = 2;
        let cells = Cells::default().tunnel(2, 3, 9, 4, 0).with(1, 3, 0, &[]);
        let drawn = Arc::new(CaveMap::new(&cells.components()[0].floors, &cells));
        let mut caves = CavesRes::default();
        let now = Instant::now();
        caves.maps.insert(MAP, MapCaves { finder: None, drawn: Some(drawn.clone()), view: default(), looked_at: now,
            shown_at: now });
        assert!(caves.switch_active(Some(drawn.clone())).is_some());
        assert!(caves.switch_active(Some(drawn)).is_none(), "the same caves");
        caves.forget_hidden_statics(MAP, true);
        caves.forget_hidden_statics(MAP + 1, false);
        assert!(caves.maps.contains_key(&MAP));
        caves.forget_hidden_statics(MAP, false);
        assert!(caves.maps.is_empty());
        let revision = caves.revision();
        assert_eq!(caves.switch_active(None), Some(revision));
        assert!(caves.active().is_none() && caves.revision() > revision);
        assert!(caves.changed_after(revision, map_block_cells(0, 0)));
    }

    /// A change of the caves names the 8x8 blocks it changed: a cache that read other cells keeps what it built; one
    /// further behind than the log reaches, or behind a change of every cell, rebuilds all.
    #[test]
    fn cave_changes_name_the_blocks_they_changed() {
        let mut caves = CavesRes::default();
        let cells = |min: (u32, u32), max: (u32, u32)| AtlasCells::new(UVec2::new(min.0, min.1), UVec2::new(max.0, max.1));
        let start = caves.revision();
        assert!(!caves.changed_after(start, map_block_cells(0, 0)));
        caves.record_change(Some(HashSet::from([(1, 0)])));
        let one = caves.revision();
        assert_eq!(one, start + 1);
        assert!(caves.changed_after(start, cells((15, 7), (15, 7))));
        assert!(!caves.changed_after(start, cells((16, 0), (20, 7))));
        assert!(!caves.changed_after(one, map_block_cells(1, 0)));
        // A change of no block is none.
        caves.record_change(Some(HashSet::new()));
        assert_eq!(caves.revision(), one);
        // A change of every cell.
        caves.record_change(None);
        assert!(caves.changed_after(one, map_block_cells(9, 9)));
        assert!(!caves.changed_after(caves.revision(), map_block_cells(9, 9)));
        // A log full of one change: a reader behind it is told which; past it, which it no longer holds, all.
        let before = caves.revision();
        caves.record_change(Some((0..BLOCK_CHANGE_LOG_CAPACITY as u32).map(|x| (x, 0)).collect()));
        let full = caves.revision();
        assert!(caves.changed_after(before, map_block_cells(0, 0)));
        assert!(!caves.changed_after(before, map_block_cells(0, 1)));
        caves.record_change(Some(HashSet::from([(0, 5)])));
        assert!(caves.changed_after(before, map_block_cells(0, 1)), "the log no longer reaches back");
        assert!(!caves.changed_after(full, map_block_cells(0, 1)));
        assert!(caves.changed_after(full, map_block_cells(0, 5)));
        // A change of more blocks than the log holds changes every cell.
        let before = caves.revision();
        caves.record_change(Some((0..=BLOCK_CHANGE_LOG_CAPACITY as u32).map(|x| (x, 0)).collect()));
        assert!(caves.changed_after(before, map_block_cells(0, 9)));
    }

    /// The packages of the map `map_id` in the folder `UDD_PATH` names, and the finder of its caves.
    fn real_map(map_id: u32) -> (MapPlane, Arc<UddpReader>, TileMetaPackage, CaveFinder) {
        let folder = std::path::PathBuf::from(std::env::var_os("UDD_PATH").expect("set UDD_PATH"));
        let plane = MapPlane::load(folder.join(format!("map{map_id}.uddp")), map_id).unwrap();
        let statics = Arc::new(UddpReader::load(&folder.join(format!("statics{map_id}.uddp"))).unwrap());
        let tilemeta = TileMetaPackage::load(folder.join("tilemeta.uddp")).unwrap();
        let size = plane.size_cells();
        let finder = CaveFinder::new(map_id, size.width, size.height, plane.package(), statics.clone(), &tilemeta);
        (plane, statics, tilemeta, finder)
    }

    /// The land in view over the cells (`x0`, `y0`) to (`x1`, `y1`) of the map `map_id`, its land chunks `scale`
    /// chunks a side.
    fn view(map_id: u32, (x0, y0): (u32, u32), (x1, y1): (u32, u32), scale: u32) -> VisibleLandChunkTargets {
        let span = TILE_NUM_PER_CHUNK_DIM * scale;
        let targets = (x0 / span..=x1 / span)
            .flat_map(|column| (y0 / span..=y1 / span)
                .map(move |row| VisibleLandChunkTarget { map_id, gx: column * scale, gy: row * scale, scale }))
            .collect();
        VisibleLandChunkTargets { targets }
    }

    /// The cells on the map the land in view `targets` reads (`VisibleLandChunkTargets::read_blocks`).
    fn view_cells(finder: &CaveFinder, targets: &VisibleLandChunkTargets) -> HashSet<(u32, u32)> {
        let block = MAP_STORAGE_BLOCK_TILE_DIM as i32;
        let mut cells = HashSet::new();
        for (blocks_x, blocks_y) in targets.read_blocks(finder.map_id) {
            for x in (blocks_x.start() * block).max(0)..((blocks_x.end() + 1) * block).min(finder.width) {
                for y in (blocks_y.start() * block).max(0)..((blocks_y.end() + 1) * block).min(finder.height) {
                    cells.insert((x as u32, y as u32));
                }
            }
        }
        cells
    }

    /// Looks from the view `targets` at `now`, prints what the look did, and checks the finder's caves against the
    /// whole map's `reference` on every cell in view; returns how many of them show.
    fn look(finder: &mut CaveFinder, reference: &CaveMap, name: &str, targets: &VisibleLandChunkTargets, now: Instant)
        -> usize {
        let update = finder.update(targets, now).unwrap();
        let mut shown = 0;
        for (x, y) in view_cells(finder, targets) {
            assert_eq!(finder.drawn.cell(x, y), reference.cell(x, y), "map {} {name}: cell {x},{y}", finder.map_id);
            shown += usize::from(finder.drawn.floor_z(x, y).is_some());
        }
        println!("map {} {name}: {shown} cells shown in view; found {} ({} shown), dropped {} ({} shown), read {} \
            package chunks in {} us; {} components kept", finder.map_id, update.found, update.found_shown,
            update.dropped, update.dropped_shown, update.chunks_read, update.elapsed.as_micros(), finder.caves.len());
        shown
    }

    /// The caves found from the view are the whole-map scan's on every cell the land in view reads, on the packages:
    /// at the Minoc mine and north of Britain, at far zoom too; over the tunnels under the Buccaneer's Den, one
    /// mouthless component of 5,898 cells; with a view edge across the 919-cell cave at 4007,301, and on a walk over it
    /// from the west; and on Malas over its 3,837-cell cave. The caves out of view for `IDLE_WORLD_DATA_TIMEOUT` are
    /// dropped, and found the same on return. Prints what each look did.
    #[test]
    #[ignore = "needs packages: set UDD_PATH to the folder of the map, statics and tilemeta packages of maps 0, 1 and \
                3, and run with --ignored --nocapture"]
    fn caves_from_the_view_are_the_whole_map_scans() {
        let places: [(u32, &[(&str, (u32, u32), (u32, u32), u32)]); 3] = [
            (1, &[
                ("Minoc mine", (2470, 420), (2650, 580), 1),
                ("Minoc mine, far", (2300, 250), (2800, 750), 4),
                ("north of Britain", (1150, 1100), (1350, 1300), 2),
                ("Buccaneer's Den tunnels", (2650, 2100), (2810, 2240), 1),
                ("Buccaneer's Den, south-west", (2480, 2220), (2560, 2290), 1),
                ("view edge across a cave", (3980, 280), (4020, 330), 1),
            ]),
            (0, &[
                ("north of Britain", (1150, 1100), (1350, 1300), 1),
                ("Buccaneer's Den tunnels", (2650, 2100), (2810, 2240), 2),
            ]),
            (3, &[("the long cave", (2000, 1600), (2090, 1680), 1)]),
        ];
        const WALK_STEP_CELLS: u32 = 16;
        const WALK_STEPS: u32 = 12;
        for (map_id, windows) in places {
            let (plane, statics, tilemeta, mut finder) = real_map(map_id);
            let size = plane.size_cells();
            let started = Instant::now();
            let reference = whole_map::find_map_caves(size.width, size.height, &plane.package(), &statics, &tilemeta)
                .unwrap();
            println!("map {map_id}: the whole-map scan shows {} cells, in {} ms", reference.inside_cells(),
                started.elapsed().as_millis());
            let mut now = Instant::now();
            let mut shown = Vec::new();
            for &(name, first, last, scale) in windows {
                now += Duration::from_secs(1);
                shown.push(look(&mut finder, &reference, name, &view(map_id, first, last, scale), now));
            }
            if map_id == 1 {
                assert!(shown[0] > 0 && shown[2] > 0);
                for step in 0..WALK_STEPS {
                    let x = 3880 + step * WALK_STEP_CELLS;
                    now += Duration::from_millis(500);
                    look(&mut finder, &reference, &format!("walk at {x},320"), &view(map_id, (x, 270), (x + 96, 370), 1),
                        now);
                }
            }
            // Nothing in view: those seen last are kept until the timeout, then dropped; found the same on return.
            let kept = finder.caves.values().filter(|cave| cave.last_seen + Duration::from_secs(1) > now).count();
            assert!(kept > 0);
            let nothing = VisibleLandChunkTargets::default();
            now += IDLE_WORLD_DATA_TIMEOUT - Duration::from_secs(1);
            assert_eq!(look(&mut finder, &reference, "nothing in view", &nothing, now), 0);
            assert_eq!(finder.caves.len(), kept);
            now += Duration::from_secs(1);
            let update = finder.update(&nothing, now).unwrap();
            assert_eq!(update.dropped, kept);
            assert!(finder.caves.is_empty() && finder.owners.is_empty() && finder.resolved.is_empty());
            assert_eq!(finder.drawn.inside_cells(), 0);
            let (name, first, last, scale) = windows[0];
            now += Duration::from_secs(1);
            assert_eq!(look(&mut finder, &reference, &format!("{name}, back"), &view(map_id, first, last, scale), now),
                shown[0]);
        }
    }

    /// The caves of map 0 the rule shows around the places it was tuned on, found from a view over each: the Minoc
    /// mine and the caves north of Britain show, the Britain basements and the Buccaneer's Den tunnels stay hidden.
    /// Prints the counts.
    #[test]
    #[ignore = "needs packages: set UDD_PATH to the folder of map0.uddp, statics0.uddp and tilemeta.uddp, and run \
                with --ignored --nocapture"]
    fn map0_caves_show_around_the_tuned_places() {
        let (_, _, _, mut finder) = real_map(0);
        let mut shown_in = |(x0, y0): (u32, u32), (x1, y1): (u32, u32)| {
            finder.update(&view(0, (x0, y0), (x1, y1), 1), Instant::now()).unwrap();
            (x0..=x1).flat_map(|x| (y0..=y1).map(move |y| (x, y))).filter(|&(x, y)| finder.drawn.floor_z(x, y).is_some())
                .count()
        };
        let places = [
            ("Minoc mine", shown_in((2400, 350), (2700, 600))),
            ("north of Britain", shown_in((1100, 1050), (1400, 1350))),
            ("Britain basements", shown_in((1300, 1500), (1700, 1800))),
            ("Buccaneer's Den", shown_in((2500, 1980), (2950, 2380))),
        ];
        for (name, count) in places {
            println!("{name}: {count}");
        }
        assert!(places[0].1 > 0 && places[1].1 > 0);
        assert_eq!((places[2].1, places[3].1), (0, 0));
    }

    /// The player's cave from (`x`, `y`) at `z` in `cells`, with no reach bound.
    fn player_cave(cells: &Cells, x: i32, y: i32, z: i32, surroundings: CaveSurroundings) -> Option<PlayerCave> {
        let floor = player_cave_floor(cells, x, y, z)?;
        let inside = player_cave_cells(cells, x, y, floor, |_, _| true);
        Some(PlayerCave::new(&inside, floor, cells, |_, _| true, surroundings))
    }

    /// The player stands in a cave on a buried floor at most a walking step over them and less than a level under
    /// them, the highest such; on an open floor, or with only floors above, they are not in one.
    #[test]
    fn the_player_stands_in_a_cave_on_a_buried_floor() {
        let cells = Cells::default().with(0, 0, ROCK, &[0, 40]).with(1, 0, 0, &[0]).with(2, 0, ROCK, &[30]);
        assert_eq!(player_cave_floor(&cells, 0, 0, 0), Some(0));
        assert_eq!(player_cave_floor(&cells, 0, 0, 12), Some(0));
        assert_eq!(player_cave_floor(&cells, 0, 0, 40), Some(40));
        assert_eq!(player_cave_floor(&cells, 0, 0, -30), None);
        assert_eq!(player_cave_floor(&cells, 1, 0, 0), None);
        assert_eq!(player_cave_floor(&cells, 2, 0, 0), None);
        assert!(player_cave(&cells, 1, 0, 0, CaveSurroundings::Dimmed).is_none());
    }

    /// The cave is the buried floors walked to from the player's, a step at a time: not a tunnel apart from it, not
    /// one past a step too high, not one at the same place a level above.
    #[test]
    fn the_players_cave_is_the_floors_walked_to() {
        let cells = Cells::default()
            .tunnel(0, 0, 6, 2, 0)
            // Rising a step at a time to 6 at x 6..8.
            .with(6, 0, ROCK, &[2]).with(7, 0, ROCK, &[4]).with(8, 0, ROCK, &[6])
            // Past a step too high.
            .with(9, 0, ROCK, &[10])
            // A tunnel apart, through rock.
            .tunnel(0, 4, 6, 5, 0)
            // The level above, over the cave's own cells.
            .with(2, 1, ROCK, &[0, 40]).with(3, 1, ROCK, &[0, 42]);
        let inside = player_cave_cells(&cells, 0, 0, 0, |_, _| true);
        assert_eq!(inside.len(), 12 + 3);
        assert_eq!(inside.get(&(8, 0)), Some(&(6, 6)));
        assert!(!inside.contains_key(&(9, 0)));
        assert!(!inside.contains_key(&(0, 4)));
        assert_eq!(inside.get(&(2, 1)), Some(&(0, 0)));
        // The reach bounds it.
        assert_eq!(player_cave_cells(&cells, 0, 0, 0, |x, _| x < 3).len(), 6);
    }

    /// The cave keeps to the player's level: a ramp rising from it stops less than `CAVE_LEVEL_HEIGHT` over the
    /// player's floor, and the floors it reached keep their lowest and highest.
    #[test]
    fn the_players_cave_keeps_to_one_level() {
        let cells = (0..20).fold(Cells::default(), |cells, x| cells.with(x, 0, ROCK, &[2 * x]))
            .with(3, 0, ROCK, &[6, 8]);
        let inside = player_cave_cells(&cells, 0, 0, 0, |_, _| true);
        let highest = inside.values().map(|&(_, high)| high).max();
        assert_eq!(highest, Some(CAVE_LEVEL_HEIGHT - WALK_STEP_Z));
        assert_eq!(inside.len(), (CAVE_LEVEL_HEIGHT / WALK_STEP_Z) as usize);
        assert_eq!(inside.get(&(3, 0)), Some(&(6, 8)));
    }

    /// On the cave's cells its floor and what stands on it are the cave's, the hill over it and the levels above and
    /// below are not.
    #[test]
    fn the_players_cave_draws_its_own_level() {
        let cells = Cells::default().tunnel(0, 0, 6, 3, 0);
        let cave = player_cave(&cells, 2, 1, 0, CaveSurroundings::Dimmed).unwrap();
        assert_eq!((cave.floor_z(), cave.inside_cells()), (0, 18));
        let view = |z: i16| cave.static_view(2, 1, z, 0, 0, || unreachable!());
        assert_eq!(view(0), CaveStatic::Lifted);
        assert_eq!(view(15), CaveStatic::Lifted);
        assert_eq!(view(-15), CaveStatic::Lifted);
        assert_eq!(view(ROCK as i16), CaveStatic::Hidden);
        assert_eq!(view(40), CaveStatic::Hidden);
        assert_eq!(view(-30), CaveStatic::Hidden);
    }

    /// Around the cave, the statics under the land are its rock walls down to `CAVE_WALL_DROP_PER_CELL` a cell away
    /// under its floor; the buried floors are other tunnels; what stands on the land over them is outside.
    #[test]
    fn the_players_cave_draws_its_rock_walls() {
        let cells = Cells::default().tunnel(0, 0, 3, 3, 0);
        let cave = player_cave(&cells, 1, 1, 0, CaveSurroundings::Dimmed).unwrap();
        let wall = TaeFlag::Wall.bits() | TaeFlag::Impassable.bits();
        let view = |x: i32, z: i16, flags: u64| cave.static_view(x, 1, z, flags, 20, || unreachable!());
        // One cell away: the walls at the floor's level and one level under it, not two.
        assert_eq!(view(3, 0, wall), CaveStatic::Lifted);
        assert_eq!(view(3, -20, wall), CaveStatic::Lifted);
        assert_eq!(view(3, -40, wall), CaveStatic::Hidden);
        // Five cells away, three levels under it.
        assert_eq!(view(7, -60, wall), CaveStatic::Lifted);
        assert_eq!(view(7, -90, wall), CaveStatic::Hidden);
        // Over the cave's level, under the land: hidden; on the land: outside.
        assert_eq!(view(3, 25, wall), CaveStatic::Hidden);
        assert_eq!(view(3, ROCK as i16, wall), CaveStatic::Outside);
        // Outside the cave's mouth, land low over its level: a rock lying a little under it is outside, not a wall.
        let mouth = player_cave(&cells.with(3, 1, 10, &[]), 1, 1, 0, CaveSurroundings::Dimmed).unwrap();
        assert_eq!(mouth.static_view(3, 1, 5, 0, 4, || unreachable!()), CaveStatic::Outside);
        // Water under a shore's lip, buried: not a wall.
        assert_eq!(view(3, 0, TaeFlag::Wet.bits()), CaveStatic::Hidden);
        // Another tunnel's floor.
        assert_eq!(view(4, -40, TaeFlag::Surface.bits()), CaveStatic::Hidden);
        // Farther than `CAVE_WALL_REACH`: buried, hidden; over the land, or the land unknown, outside.
        let far = 3 + CAVE_WALL_REACH;
        assert_eq!(cave.static_view(far, 1, 0, wall, 20, || Some(ROCK)), CaveStatic::Hidden);
        assert_eq!(cave.static_view(far, 1, ROCK as i16, wall, 20, || Some(ROCK)), CaveStatic::Outside);
        assert_eq!(cave.static_view(far, 1, 0, wall, 20, || None), CaveStatic::Outside);
    }

    /// A tunnel below the cave, beside it: its floor, its walls and what lies on it are not drawn, the cave's rock
    /// walls down to its level are.
    #[test]
    fn the_players_cave_leaves_out_the_tunnels_below() {
        let cells = Cells::default().tunnel(0, 0, 3, 3, 0).tunnel(5, 0, 8, 3, -40);
        let cave = player_cave(&cells, 1, 1, 0, CaveSurroundings::Dimmed).unwrap();
        assert_eq!(cave.inside_cells(), 9);
        let wall = TaeFlag::Wall.bits();
        let view = |x: i32, z: i16, flags: u64| cave.static_view(x, 1, z, flags, 20, || unreachable!());
        // Next to the tunnel below: its walls go; the cave's at its own floor and the course under it stay.
        assert_eq!(view(4, -40, wall), CaveStatic::Hidden);
        assert_eq!(view(4, -20, wall), CaveStatic::Lifted);
        assert_eq!(view(4, 0, wall), CaveStatic::Lifted);
        // On the tunnel below: its floor and its bones.
        assert_eq!(view(6, -40, TaeFlag::Surface.bits()), CaveStatic::Hidden);
        assert_eq!(view(6, -38, 0), CaveStatic::Hidden);
        // Without it, the wall at its level is a rock wall of the cave.
        let alone = player_cave(&Cells::default().tunnel(0, 0, 3, 3, 0), 1, 1, 0, CaveSurroundings::Dimmed).unwrap();
        assert_eq!(alone.static_view(4, 1, -40, wall, 20, || unreachable!()), CaveStatic::Lifted);
    }

    /// With `CaveSurroundings::Black` nothing outside the cave is drawn.
    #[test]
    fn black_surroundings_hide_what_is_outside_the_players_cave() {
        let cells = Cells::default().tunnel(0, 0, 3, 3, 0);
        let cave = player_cave(&cells, 1, 1, 0, CaveSurroundings::Black).unwrap();
        let wall = TaeFlag::Wall.bits();
        assert_eq!(cave.static_view(3, 1, 0, wall, 20, || unreachable!()), CaveStatic::Lifted);
        assert_eq!(cave.static_view(3, 1, ROCK as i16, wall, 20, || unreachable!()), CaveStatic::Hidden);
        assert_eq!(cave.static_view(40, 1, 0, wall, 20, || Some(0)), CaveStatic::Hidden);
    }

    /// Where the cave's floor walks out onto land at its level, the land rising from there over the floor is its
    /// mouth's, drawn whole: the face over the opening and the frame beside it, the cave's floor under it not drawn;
    /// the rock beside the opening frames nothing, it is the hill's flank. What stands at the cave's level on the exits
    /// is the cave's. A tunnel whose ground outside is a hill slope over its level has no mouth.
    #[test]
    fn the_players_cave_owns_its_mouth() {
        // A tunnel under rock over 0..3 by 0..3, opening east onto land at its floor's level over x = 3..6.
        let open = |cells: Cells| (0..3).fold(cells, |cells, y| (3..6).fold(cells, |cells, x| cells.with(x, y, 0, &[])));
        let cells = open(Cells::default().tunnel(0, 0, 3, 3, 0));
        let cave = player_cave(&cells, 1, 1, 0, CaveSurroundings::Black).unwrap();
        let mouth = (-4..8).flat_map(|y| (-4..8).map(move |x| (x, y))).filter(|&(x, y)| cave.owns_land(x, y))
            .collect::<HashSet<_>>();
        // The rims, the cave's cells sharing a side with the exits (3, 0..3): (2, 0..3). Their quads start a cell back
        // and up from them: 1..3 by -1..3.
        let expected = (-1..3).flat_map(|y| (1..3).map(move |x| (x, y))).collect::<HashSet<_>>();
        assert_eq!(mouth, expected);
        assert!(cave.has_mouth_land());
        // The rock beside the opening, (3, -1) and (3, 3), and the cave's corner cells touching an exit only at a corner
        // are no rims: the hill's flank there, (3, -1) and (2, -2), is not the mouth's.
        assert!(!cave.owns_land(3, -1) && !cave.owns_land(2, -2) && !cave.owns_land(3, 2));
        // Under the mouth's land the cave's floor is not drawn, what stands on it is; deeper in, the floor is.
        let floor = TaeFlag::Surface.bits();
        assert_eq!(cave.static_view(2, 1, 0, floor, 0, || unreachable!()), CaveStatic::Hidden);
        assert_eq!(cave.static_view(2, 1, 0, 0, 20, || unreachable!()), CaveStatic::Lifted);
        assert_eq!(cave.static_view(0, 1, 0, floor, 0, || unreachable!()), CaveStatic::Lifted);
        // On an exit, a rock at the cave's level is the cave's; one a level over it, or water, is not.
        let wall = TaeFlag::Wall.bits();
        assert_eq!(cave.static_view(3, 1, 0, wall, 20, || unreachable!()), CaveStatic::Lifted);
        assert_eq!(cave.static_view(3, 1, CAVE_LEVEL_HEIGHT as i16, wall, 20, || unreachable!()), CaveStatic::Hidden);
        assert_eq!(cave.static_view(3, 1, 0, TaeFlag::Wet.bits(), 0, || unreachable!()), CaveStatic::Hidden);
        // Two cells out, on the open land: outside.
        assert_eq!(cave.static_view(4, 1, 0, wall, 20, || unreachable!()), CaveStatic::Hidden);
        // A room set in the hill, its front under a built ceiling over the floor on the land's face: a doorway, no
        // mouth. A floor buried deeper in the hill over the rim, another tunnel's, is no ceiling of the opening.
        let roof = PLAYER_CEILING_MIN_RISE + 1;
        let tunnel = || open(Cells::default().tunnel(0, 0, 3, 3, 0));
        let room = (0..3).fold(tunnel(), |cells, y| cells.with(2, y, CAVE_MIN_BURY_DEPTH, &[0, roof]));
        assert!(!player_cave(&room, 1, 1, 0, CaveSurroundings::Black).unwrap().has_mouth_land());
        let upper = ROCK - CAVE_MIN_BURY_DEPTH;
        let tunnels = (0..3).fold(tunnel(), |cells, y| cells.with(2, y, ROCK, &[0, upper]));
        assert!(player_cave(&tunnels, 1, 1, 0, CaveSurroundings::Black).unwrap().has_mouth_land());
        // Opening onto a slope a level over the floor: no exit, no mouth.
        let slope = (0..3).fold(Cells::default().tunnel(0, 0, 3, 3, 0), |cells, y| cells.with(3, y, CAVE_MIN_BURY_DEPTH - 1, &[]));
        let cave = player_cave(&slope, 1, 1, 0, CaveSurroundings::Black).unwrap();
        assert!(!cave.has_mouth_land());
        assert_eq!(cave.static_view(3, 1, 0, wall, 20, || unreachable!()), CaveStatic::Hidden);
    }

    /// A cave's floor is buried at least `CAVE_MIN_BURY_DEPTH` under its cell's land: not a floor nearer it, not what
    /// is no floor, not under land not known (or cut away).
    #[test]
    fn floors_buried_under_their_land() {
        let floor = TaeFlag::Surface.bits();
        assert!(is_buried_floor(floor, 0, 0, || Some(CAVE_MIN_BURY_DEPTH)));
        assert!(!is_buried_floor(floor, 0, 0, || Some(CAVE_MIN_BURY_DEPTH - 1)));
        assert!(!is_buried_floor(floor, 1, 0, || Some(CAVE_MIN_BURY_DEPTH)));
        assert!(!is_buried_floor(TaeFlag::Wall.bits(), 0, 0, || unreachable!()));
        assert!(!is_buried_floor(floor, 0, 0, || None));
    }

    /// A light shows with its static: in the cave covered up to its level whatever the view's limit, outside it
    /// under the view's limit and darkened, not at all when hidden. The land is darkened with dimmed surroundings.
    #[test]
    fn lights_follow_the_players_cave() {
        let cells = Cells::default().tunnel(0, 0, 3, 3, 0);
        let mut caves = CavesRes::default();
        let max_z = 16;
        let light = |caves: &CavesRes, x: u32, z: i16| caves.light_view(x, 1, z, 0, 0, || Some(0), max_z);
        assert_eq!(light(&caves, 1, 40), Some(CaveLight { max_z, outside: false }));
        assert_eq!(caves.land_outside_dimming(), 0.0);
        caves.player = player_cave(&cells, 1, 1, 0, CaveSurroundings::Dimmed).map(Arc::new);
        assert_eq!(light(&caves, 1, 0), Some(CaveLight { max_z: CAVE_LEVEL_HEIGHT, outside: false }));
        assert_eq!(light(&caves, 1, 40), None);
        assert_eq!(light(&caves, 40, 5), Some(CaveLight { max_z, outside: true }));
        assert_eq!(caves.land_outside_dimming(), LAND_OUTSIDE_DIMMED);
        caves.player = player_cave(&cells, 1, 1, 0, CaveSurroundings::Black).map(Arc::new);
        assert_eq!(light(&caves, 40, 5), None);
        assert_eq!(caves.land_outside_dimming(), 0.0);
    }

    /// The player's cave found again names the blocks it draws otherwise: every cell whose statics, lights or land
    /// the new cave draws otherwise lies in one, and the cells the change does not reach are left out; other
    /// surroundings change every cell. A tunnel opening east onto land at its floor's level, its cave found as far as
    /// the reach allows.
    #[test]
    fn the_players_cave_found_again_names_the_blocks_drawn_otherwise() {
        const TUNNEL_END: i32 = 30;
        let cells = (0..3).fold(Cells::default().tunnel(0, 0, TUNNEL_END, 3, 0)
            .tunnel(4, 5, 12, 6, -2 * CAVE_LEVEL_HEIGHT),
            |cells, y| (TUNNEL_END..TUNNEL_END + 3).fold(cells, |cells, x| cells.with(x, y, 0, &[])));
        let cave = |reach_x: i32, surroundings| {
            let in_reach = |x: i32, _| x < reach_x;
            let inside = player_cave_cells(&cells, 1, 1, 0, in_reach);
            PlayerCave::new(&inside, 0, &cells, in_reach, surroundings)
        };
        let (near, whole) = (cave(16, CaveSurroundings::Dimmed), cave(TUNNEL_END + 8, CaveSurroundings::Dimmed));
        assert!(!near.has_mouth_land() && whole.has_mouth_land());
        let wall = TaeFlag::Wall.bits();
        let floor = TaeFlag::Surface.bits();
        let kinds = [(0, 0), (wall, 20), (floor, 0), (TaeFlag::Wet.bits(), 0)];
        let land = &cells;
        let drawn = |cave: &PlayerCave, x: i32, y: i32| (cave.owns_land(x, y), cave.light_max_z(x, y),
            kinds.iter().flat_map(|&(flags, height)| (-3 * ROCK..=2 * ROCK).map(move |z| cave.static_view(x, y,
                z as i16, flags, height, || land.land_z(x, y)))).collect::<Vec<_>>());
        let block = |(x, y): (i32, i32)| (x as u32 / MAP_STORAGE_BLOCK_TILE_DIM, y as u32 / MAP_STORAGE_BLOCK_TILE_DIM);
        let changed = near.changed_blocks(&whole).unwrap();
        let differing = (0..48).flat_map(|y| (0..48).map(move |x| (x, y)))
            .filter(|&(x, y)| drawn(&near, x, y) != drawn(&whole, x, y)).map(block).collect::<HashSet<_>>();
        assert!(!differing.is_empty());
        assert!(differing.is_subset(&changed), "{differing:?} not all in {changed:?}");
        assert!(!changed.contains(&block((1, 1))), "{changed:?}");
        assert_eq!(whole.changed_blocks(&cave(TUNNEL_END + 8, CaveSurroundings::Dimmed)), Some(HashSet::new()));
        assert_eq!(near.changed_blocks(&cave(16, CaveSurroundings::Black)), None);
    }

    /// A mobile on the floor of the player's cave, or of a cave drawn over the map, is lifted with it, as is one on its
    /// exit at its level; one out on the open land, or over a cave, is not.
    #[test]
    fn a_mobile_on_a_caves_floor_is_lifted_with_it() {
        let mut caves = CavesRes::default();
        assert_eq!(caves.mobile_view(1, 1, 0), CaveStatic::Outside);
        // A tunnel under rock over 0..3 by 0..3, opening east onto land at its floor's level over x = 3..6.
        let cells = (0..3).fold(Cells::default().tunnel(0, 0, 3, 3, 0),
            |cells, y| (3..6).fold(cells, |cells, x| cells.with(x, y, 0, &[])));
        caves.player = player_cave(&cells, 1, 1, 0, CaveSurroundings::Dimmed).map(Arc::new);
        assert_eq!(caves.mobile_view(1, 1, 0), CaveStatic::Lifted);
        assert_eq!(caves.mobile_view(3, 1, 0), CaveStatic::Lifted, "on the exit");
        assert_eq!(caves.mobile_view(5, 1, 0), CaveStatic::Outside, "out on the land");
        assert_eq!(caves.mobile_view(1, 1, ROCK as i16), CaveStatic::Hidden, "on the hill over the cave");
        caves.player = None;
        let tunnel = Cells::default().tunnel(2, 3, 5, 4, 0).with(1, 3, 0, &[]);
        caves.active = Some(Arc::new(CaveMap::new(&tunnel.shown(), &tunnel)));
        assert_eq!(caves.mobile_view(3, 3, 0), CaveStatic::Lifted);
        assert_eq!(caves.mobile_view(3, 3, ROCK as i16), CaveStatic::Hidden);
        assert_eq!(caves.mobile_view(10, 10, 0), CaveStatic::Outside);
    }

    /// The player's cave found on the packages, from the Minoc mine's entrance, deeper in, out of it, and in the
    /// crypt under the meadow at 1008,805, with the time each find takes: cold, reading the chunks, and a step on.
    /// Needs `UDD_PATH`, a folder of packages.
    #[test]
    #[ignore]
    fn players_caves_on_map_1() {
        let folder = std::path::PathBuf::from(std::env::var_os("UDD_PATH").expect("set UDD_PATH"));
        let read = |name: &str| Arc::new(UddpReader::load(&folder.join(name)).unwrap());
        let tilemeta = TileMetaPackage::load(folder.join("tilemeta.uddp")).unwrap();
        let mut finder = PlayerCaveFinder::new(1, 7168, 4096, read("map1.uddp"), read("statics1.uddp"), &tilemeta);
        let places = [("mine entrance", 2556, 496, 0), ("mine deeper", 2578, 476, 0), ("crypt", 1008, 805, -20),
            ("outside the mine", 2540, 505, 0)];
        for (name, x, y, z) in places {
            let started = Instant::now();
            let cave = finder.find(x, y, z, CaveSurroundings::Dimmed).unwrap();
            let cold = started.elapsed();
            // A step to a neighbouring cell of the cave, its chunks read: the same cave.
            let step = cave.as_ref().and_then(|cave| NEIGHBOURS.into_iter().map(|(dx, dy)| (x + dx, y + dy))
                .find(|cell| cave.cells.get(cell).is_some_and(|cell| cell.distance == 0)));
            let started = Instant::now();
            let again = step.map(|(x, y)| finder.find(x, y, z, CaveSurroundings::Dimmed).unwrap());
            println!("{name}: {:?} cells from floor {:?}, {} us cold, {} us a step on",
                cave.as_ref().map(PlayerCave::inside_cells), cave.as_ref().map(PlayerCave::floor_z),
                cold.as_micros(), started.elapsed().as_micros());
            assert!(cave.is_some() != (name == "outside the mine"));
            assert_eq!(again.flatten(), cave);
        }
    }
}
