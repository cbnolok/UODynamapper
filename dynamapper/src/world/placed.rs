//! The store of placed objects: what the sources put on the maps besides the map files' statics, whatever the source
//! (the control socket now; scene files, the server's packets and the user's drag-and-drop with their steps). Every
//! source changes the store through one API that checks each object the same way (`PlacedContext::check`), and every
//! reader sees only the objects' tiles (`PlacedTile`), by the 8x8 map block of their own cell, each block's in arrival
//! order, with a change log per map (`BlockChangeLog`) so a cache rebuilds only what read the blocks changed.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::num::NonZeroU64;

use bevy::prelude::*;
use udd_assets::map_metadata::MapZBounds;
use uocf::classic::map::MapSizeCells;

use crate::content::{MapPlanesRes, TileMetaPackageRes, MAX_MAP_INDEX};
use crate::render::assets::tile_atlas::AtlasCells;
use crate::render::terrain::MAP_STORAGE_BLOCK_TILE_DIM;
use crate::world::block_change_log::BlockChangeLog;
use crate::world::statics::{LazyStaticsStore, StaticsStoreRes};

/// A placed object's identity. Local sources take ids from `LOCAL_ID_BASE` up; the range below it is kept for server
/// serials (a u32, never 0), which the network phase will use as they are, so local and server objects never clash.
/// No id is 0, so an `Option<PlacedId>` (a pick tile's owner, for every static drawn) takes no more room than an id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PlacedId(NonZeroU64);

impl PlacedId {
    /// The id numbered `raw`; none for 0, which no object has.
    pub const fn new(raw: u64) -> Option<Self> {
        match NonZeroU64::new(raw) {
            Some(raw) => Some(Self(raw)),
            None => None,
        }
    }

    /// Its number, as the control channel's replies give it.
    pub const fn get(self) -> u64 {
        self.0.get()
    }
}

/// The first local id: above every server serial (a u32).
pub const LOCAL_ID_BASE: u64 = 1 << u32::BITS;
/// The highest id a JSON number (an f64) carries exactly, for the control channel's replies.
pub const MAX_PLACED_ID: u64 = (1 << f64::MANTISSA_DIGITS) - 1;

/// Who placed an object. It never changes. The server (packets) and the user (drag-and-drop) join with their phases.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PlacedSource {
    /// The control socket's `place_item`.
    Control,
    /// A scene folder's map files (`world::scene_folder`).
    Scene,
}

impl fmt::Display for PlacedSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            PlacedSource::Control => "control",
            PlacedSource::Scene => "scene",
        })
    }
}

/// An object placed on a map.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PlacedObject {
    pub source: PlacedSource,
    pub map_id: u8,
    pub x: u16,
    pub y: u16,
    pub z: i16,
    pub hue: u16,
    pub flags: ObjectFlags,
    pub kind: PlacedKind,
}

/// What an object is. Each later kind joins with its phase, with one more arm in the expansion (`PlacedObject::tiles`)
/// and the check (`PlacedContext::check`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PlacedKind {
    /// An item, drawn as a static of its graphic. The server phase adds its amount and light here.
    Item { graphic: u16 },
}

/// The protocol's world-object flags byte (0x1A / 0xF3 / 0x78), as ClassicUO reads it (EntityFlags.cs): 0x20 Movable,
/// 0x80 Hidden, the other bits mobile states. Every bit is kept; only Hidden draws differently.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ObjectFlags(pub u8);

impl ObjectFlags {
    pub const HIDDEN: u8 = 0x80;

    pub fn hidden(self) -> bool {
        self.0 & Self::HIDDEN != 0
    }
}

/// The hue ClassicUO draws a hidden item with (ItemView.cs), until it is selected.
pub const HIDDEN_ITEM_HUE: u16 = 0x038E;

/// What the static readers see of a placed object: one per item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlacedTile {
    pub owner: PlacedId,
    /// Its own cell.
    pub x: u16,
    pub y: u16,
    pub z: i16,
    pub graphic: u16,
    /// `HIDDEN_ITEM_HUE` for a hidden object.
    pub hue: u16,
}

impl PlacedTile {
    /// The 8x8 map block of its own cell, which indexes it.
    pub fn block(&self) -> (u32, u32) {
        cell_block(self.x, self.y)
    }
}

/// The 8x8 map block of the cell (`x`, `y`).
fn cell_block(x: u16, y: u16) -> (u32, u32) {
    (u32::from(x) / MAP_STORAGE_BLOCK_TILE_DIM, u32::from(y) / MAP_STORAGE_BLOCK_TILE_DIM)
}

impl PlacedObject {
    /// Its tiles, under the id `owner`: an item's one tile at its own cell. A hidden object's tiles are drawn in
    /// `HIDDEN_ITEM_HUE`, for every reader alike.
    fn tiles(&self, owner: PlacedId) -> impl Iterator<Item = PlacedTile> {
        let hue = if self.flags.hidden() { HIDDEN_ITEM_HUE } else { self.hue };
        match self.kind {
            PlacedKind::Item { graphic } =>
                std::iter::once(PlacedTile { owner, x: self.x, y: self.y, z: self.z, graphic, hue }),
        }
    }
}

/// What the store checks objects against, set once the map packages, the statics stores and the tile data are open
/// (`sys_sync_placed_context`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlacedContext {
    /// By map id, `MAX_MAP_INDEX` + 1 of them.
    pub maps: Vec<PlacedMapSlot>,
    /// How many items the tile data holds: the graphics an item can have.
    pub item_count: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacedMapSlot {
    /// No map package: the map is not open.
    NoMap,
    /// The map package opened but its statics package did not, so the map has no statics store. Every reader of the
    /// placed objects goes through the map's statics store, so nothing placed there would be drawn or walked on.
    NoStatics,
    Open(PlacedMapBounds),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlacedMapBounds {
    /// `MapPlane::size_cells`.
    pub size: MapSizeCells,
    /// The renderer's z band on the map (`MapPlane::z_band`): the client files' -128..=127 on the shipped maps, wider
    /// on a 10-bit map.
    pub z_band: MapZBounds,
}

impl PlacedContext {
    /// The context of the maps open: `NoMap` where `planes` has no plane, `NoStatics` where `statics` has no store,
    /// else the plane's size and z band; and the items of the tile data the world analyses read.
    pub fn of_world(planes: &MapPlanesRes, statics: &StaticsStoreRes, tilemeta: &TileMetaPackageRes) -> Self {
        let maps = (0..=MAX_MAP_INDEX as usize).map(|map| match planes.0.get(map).and_then(Option::as_ref) {
            None => PlacedMapSlot::NoMap,
            Some(_) if statics.0.get(map).is_none_or(Option::is_none) => PlacedMapSlot::NoStatics,
            Some(plane) => PlacedMapSlot::Open(PlacedMapBounds { size: plane.size_cells(), z_band: plane.z_band() }),
        }).collect();
        let item_count = u32::try_from(tilemeta.for_world_analyses().item_tiles().len()).unwrap_or(u32::MAX);
        Self { maps, item_count }
    }

    /// Whether `object` can be placed: its map is open with its statics, its tile lies inside the map and inside the
    /// map's z band, and its graphic is one of the tile data's items. The flags may be any byte.
    pub fn check(&self, object: &PlacedObject) -> Result<(), PlacedError> {
        let map_id = object.map_id;
        let bounds = self.map_bounds(map_id)?;
        let MapSizeCells { width, height } = bounds.size;
        let (x, y) = (object.x, object.y);
        if u32::from(x) >= width || u32::from(y) >= height {
            return Err(PlacedError::OutsideMap { x: i32::from(x), y: i32::from(y), width, height });
        }
        let band = bounds.z_band;
        if !(band.min..=band.max).contains(&object.z) {
            return Err(PlacedError::ZOutsideBand { z: i32::from(object.z), map_id, band });
        }
        match object.kind {
            PlacedKind::Item { graphic } if u32::from(graphic) >= self.item_count =>
                Err(PlacedError::UnknownGraphic { graphic, item_count: self.item_count }),
            PlacedKind::Item { .. } => Ok(()),
        }
    }

    /// The size and z band of the map `map_id`, when it is open with its statics.
    pub fn map_bounds(&self, map_id: u8) -> Result<&PlacedMapBounds, PlacedError> {
        if u32::from(map_id) > MAX_MAP_INDEX {
            return Err(PlacedError::NoSuchMap(map_id));
        }
        match self.maps.get(usize::from(map_id)) {
            Some(PlacedMapSlot::Open(bounds)) => Ok(bounds),
            Some(PlacedMapSlot::NoStatics) => Err(PlacedError::NoStatics(map_id)),
            Some(PlacedMapSlot::NoMap) | None => Err(PlacedError::MapNotOpen(map_id)),
        }
    }
}

/// Why a change of the store was refused; the store is left as it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacedError {
    /// No context yet (`PlacedObjects::set_context`).
    NotReady,
    /// A map id past `MAX_MAP_INDEX`.
    NoSuchMap(u8),
    MapNotOpen(u8),
    NoStatics(u8),
    /// A cell, as a scene file's row gives it: its x or y may lie before the map.
    OutsideMap { x: i32, y: i32, width: u32, height: u32 },
    ZOutsideBand { z: i32, map_id: u8, band: MapZBounds },
    UnknownGraphic { graphic: u16, item_count: u32 },
    /// The number as the caller gave it, 0 included; also an id removed earlier in the same batch.
    UnknownId(u64),
    IdsExhausted,
}

impl fmt::Display for PlacedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            PlacedError::NotReady => write!(f, "the map data is still loading"),
            PlacedError::NoSuchMap(map) => write!(f, "map {map} does not exist: map ids run from 0 to {MAX_MAP_INDEX}"),
            PlacedError::MapNotOpen(map) => write!(f, "map {map} is not open: its map package is missing"),
            PlacedError::NoStatics(map) =>
                write!(f, "map {map} has no statics package, so placed objects cannot be drawn there"),
            PlacedError::OutsideMap { x, y, width, height } =>
                write!(f, "cell {x},{y} is outside the map's {width}x{height} cells"),
            PlacedError::ZOutsideBand { z, map_id, band } =>
                write!(f, "z {z} is outside map {map_id}'s {}..={}", band.min, band.max),
            PlacedError::UnknownGraphic { graphic, item_count } =>
                write!(f, "item {graphic:#06X} is past tiledata's {item_count:#06X} items"),
            PlacedError::UnknownId(id) => write!(f, "no placed object has the id {id}"),
            PlacedError::IdsExhausted => write!(f, "no local ids are left for placed objects"),
        }
    }
}

/// One change of a batch (`PlacedObjects::apply`).
#[derive(Clone, Copy, Debug)]
pub enum PlacedChange {
    /// A new object, under a new local id.
    Place(PlacedObject),
    /// An object to another place, any kind, any source: it goes last among its new cell's equals.
    MoveTo { id: PlacedId, map_id: u8, x: u16, y: u16, z: i16 },
    Remove(PlacedId),
}

/// The change of a batch that failed, by its index, and why; the batch changed nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlacedBatchError {
    pub index: usize,
    pub error: PlacedError,
}

impl fmt::Display for PlacedBatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "change {}: {}", self.index, self.error)
    }
}

/// The placed tiles of a map, by block, and the blocks changed.
#[derive(Default)]
struct PlacedMap {
    /// By the 8x8 block of each tile's own cell; each list in arrival order: a place or a move appends, a remove keeps
    /// the others' order, as ClassicUO re-inserts an object after its cell's equals whenever its position is set.
    blocks: HashMap<(u32, u32), Vec<PlacedTile>>,
    changes: BlockChangeLog,
}

/// The placed objects of every map.
pub struct PlacedObjects {
    objects: HashMap<PlacedId, PlacedObject>,
    /// By map id, `MAX_MAP_INDEX` + 1 of them.
    maps: Vec<PlacedMap>,
    context: Option<PlacedContext>,
    /// One counter for every map's change log: one batch is one revision.
    revision: u64,
    /// The next local id; never reused.
    next_local: u64,
}

impl Default for PlacedObjects {
    fn default() -> Self {
        Self {
            objects: HashMap::new(),
            maps: (0..=MAX_MAP_INDEX).map(|_| PlacedMap::default()).collect(),
            context: None,
            revision: 0,
            next_local: LOCAL_ID_BASE,
        }
    }
}

impl PlacedObjects {
    pub fn set_context(&mut self, context: PlacedContext) {
        self.context = Some(context);
    }

    pub fn context(&self) -> Option<&PlacedContext> {
        self.context.as_ref()
    }

    /// Checks every change against the store as the changes before it leave it, then applies them all with one
    /// revision and one log record per map of the blocks touched. On an error nothing changes. Returns the new ids of
    /// the `Place` changes, in order.
    pub fn apply(&mut self, changes: Vec<PlacedChange>) -> Result<Vec<PlacedId>, PlacedBatchError> {
        self.check_batch(&changes)?;
        Ok(self.commit(changes))
    }

    pub fn place(&mut self, object: PlacedObject) -> Result<PlacedId, PlacedError> {
        let placed = self.apply(vec![PlacedChange::Place(object)]).map_err(|failed| failed.error)?;
        Ok(placed[0])
    }

    pub fn move_to(&mut self, id: PlacedId, map_id: u8, x: u16, y: u16, z: i16) -> Result<(), PlacedError> {
        self.apply(vec![PlacedChange::MoveTo { id, map_id, x, y, z }]).map_err(|failed| failed.error)?;
        Ok(())
    }

    pub fn remove(&mut self, id: PlacedId) -> Result<(), PlacedError> {
        self.apply(vec![PlacedChange::Remove(id)]).map_err(|failed| failed.error)?;
        Ok(())
    }

    /// Removes every object of `source` in one batch; returns how many.
    pub fn remove_source(&mut self, source: PlacedSource) -> usize {
        let mut ids = self.objects.iter().filter(|(_, object)| object.source == source).map(|(id, _)| *id)
            .collect::<Vec<_>>();
        ids.sort_unstable();
        let removed = ids.len();
        self.commit(ids.into_iter().map(PlacedChange::Remove).collect());
        removed
    }

    pub fn get(&self, id: PlacedId) -> Option<&PlacedObject> {
        self.objects.get(&id)
    }

    pub fn len(&self) -> usize {
        self.objects.len()
    }

    /// Moves on at every batch that changed something, on any map.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Whether the placed tiles of any of the cells `read` of the map `map_id` may have changed after `revision`
    /// (`BlockChangeLog::changed_after`, whose answers hold only for revisions read on the same map).
    pub fn changed_after(&self, map_id: u32, revision: u64, read: AtlasCells) -> bool {
        self.map(map_id).is_some_and(|map| map.changes.changed_after(revision, read))
    }

    /// The placed tiles of the cell (`x`, `y`) of the map `map_id`, in arrival order.
    pub fn cell_tiles(&self, map_id: u32, x: u16, y: u16) -> impl Iterator<Item = &PlacedTile> {
        let (block_x, block_y) = cell_block(x, y);
        self.block_tiles(map_id, block_x, block_y).iter().filter(move |tile| (tile.x, tile.y) == (x, y))
    }

    /// The placed tiles of the block (`block_x`, `block_y`) of the map `map_id`, in arrival order.
    fn block_tiles(&self, map_id: u32, block_x: u32, block_y: u32) -> &[PlacedTile] {
        self.map(map_id).and_then(|map| map.blocks.get(&(block_x, block_y))).map_or(&[], Vec::as_slice)
    }

    /// Copies of the placed tiles of the `cells` of the map `map_id`, for the readers off the main thread: block by
    /// block, each block's in arrival order.
    pub fn tiles_in(&self, map_id: u32, cells: AtlasCells) -> Vec<PlacedTile> {
        let Some(map) = self.map(map_id) else {
            return Vec::new();
        };
        let (min, max) = (cells.min / MAP_STORAGE_BLOCK_TILE_DIM, cells.max / MAP_STORAGE_BLOCK_TILE_DIM);
        let in_cells = |tile: &&PlacedTile| cells.contains(UVec2::new(u32::from(tile.x), u32::from(tile.y)));
        let mut tiles = Vec::new();
        // The blocks of the cells or the blocks held, whichever are fewer: a far zoom's chunk covers thousands.
        let blocks_in_cells = u64::from(max.x - min.x + 1) * u64::from(max.y - min.y + 1);
        if blocks_in_cells <= map.blocks.len() as u64 {
            for block_y in min.y..=max.y {
                for block_x in min.x..=max.x {
                    if let Some(list) = map.blocks.get(&(block_x, block_y)) {
                        tiles.extend(list.iter().filter(in_cells));
                    }
                }
            }
        } else {
            let held = |&(block, _): &(&(u32, u32), _)| (min.x..=max.x).contains(&block.0)
                && (min.y..=max.y).contains(&block.1);
            for (_, list) in map.blocks.iter().filter(held) {
                tiles.extend(list.iter().filter(in_cells));
            }
        }
        tiles
    }

    fn map(&self, map_id: u32) -> Option<&PlacedMap> {
        self.maps.get(usize::try_from(map_id).ok()?)
    }

    /// The object `id`, unless the batch checked so far removed it (`removed`).
    fn held(&self, id: PlacedId, removed: &HashSet<PlacedId>) -> Result<&PlacedObject, PlacedError> {
        self.objects.get(&id).filter(|_| !removed.contains(&id)).ok_or(PlacedError::UnknownId(id.get()))
    }

    fn check_object(&self, object: &PlacedObject) -> Result<(), PlacedError> {
        self.context.as_ref().ok_or(PlacedError::NotReady)?.check(object)
    }

    /// Checks each of the `changes` against the store as the changes before it leave it.
    fn check_batch(&self, changes: &[PlacedChange]) -> Result<(), PlacedBatchError> {
        let mut removed = HashSet::new();
        let mut next_local = self.next_local;
        for (index, change) in changes.iter().enumerate() {
            let failed = |error| PlacedBatchError { index, error };
            match *change {
                PlacedChange::Place(object) => {
                    self.check_object(&object).map_err(failed)?;
                    if next_local > MAX_PLACED_ID {
                        return Err(failed(PlacedError::IdsExhausted));
                    }
                    next_local += 1;
                }
                PlacedChange::MoveTo { id, map_id, x, y, z } => {
                    let object = *self.held(id, &removed).map_err(failed)?;
                    self.check_object(&PlacedObject { map_id, x, y, z, ..object }).map_err(failed)?;
                }
                PlacedChange::Remove(id) => {
                    self.held(id, &removed).map_err(failed)?;
                    removed.insert(id);
                }
            }
        }
        Ok(())
    }

    /// Applies the checked `changes`, with one revision and one record per map of the blocks they touched; an empty
    /// batch keeps the revision. Returns the new ids of the `Place` changes, in order.
    fn commit(&mut self, changes: Vec<PlacedChange>) -> Vec<PlacedId> {
        if changes.is_empty() {
            return Vec::new();
        }
        let mut touched = vec![HashSet::new(); self.maps.len()];
        let mut placed = Vec::new();
        for change in changes {
            match change {
                PlacedChange::Place(object) => {
                    let id = PlacedId::new(self.next_local).expect("local ids start above 0");
                    self.next_local += 1;
                    self.insert(id, object, &mut touched);
                    placed.push(id);
                }
                PlacedChange::MoveTo { id, map_id, x, y, z } => {
                    if let Some(object) = self.take(id, &mut touched) {
                        self.insert(id, PlacedObject { map_id, x, y, z, ..object }, &mut touched);
                    }
                }
                PlacedChange::Remove(id) => {
                    self.take(id, &mut touched);
                }
            }
        }
        self.revision += 1;
        for (map, blocks) in self.maps.iter_mut().zip(&touched) {
            map.changes.record(self.revision, Some(blocks));
        }
        placed
    }

    /// Adds `object` under `id`, its tiles last in their blocks, which join `touched`.
    fn insert(&mut self, id: PlacedId, object: PlacedObject, touched: &mut [HashSet<(u32, u32)>]) {
        let map = usize::from(object.map_id);
        for tile in object.tiles(id) {
            self.maps[map].blocks.entry(tile.block()).or_default().push(tile);
            touched[map].insert(tile.block());
        }
        self.objects.insert(id, object);
    }

    /// Takes the object `id` out, and its tiles out of their blocks, which join `touched`; the other tiles keep their
    /// order.
    fn take(&mut self, id: PlacedId, touched: &mut [HashSet<(u32, u32)>]) -> Option<PlacedObject> {
        let object = self.objects.remove(&id)?;
        let map = usize::from(object.map_id);
        for tile in object.tiles(id) {
            let blocks = &mut self.maps[map].blocks;
            if let Some(list) = blocks.get_mut(&tile.block()) {
                list.retain(|kept| kept.owner != id);
                if list.is_empty() {
                    blocks.remove(&tile.block());
                }
            }
            touched[map].insert(tile.block());
        }
        Some(object)
    }
}

/// One object of a map block as the readers of the map's statics on the main thread see it (`block_objects`): a map
/// static or a placed tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockObject {
    pub x: u32,
    pub y: u32,
    pub z: i16,
    pub graphic: u16,
    pub hue: u16,
}

/// The objects of the block (`block_x`, `block_y`) of the map `map_id`: its statics from `statics`, then its placed
/// tiles in arrival order, as the static chunks draw them. A block whose statics cannot be read gives its placed tiles
/// alone.
pub fn block_objects<'a>(
    statics: &'a mut LazyStaticsStore,
    placed: &'a PlacedObjects,
    map_id: u32,
    block_x: u32,
    block_y: u32,
) -> impl Iterator<Item = BlockObject> + 'a {
    let (first_x, first_y) = (block_x * MAP_STORAGE_BLOCK_TILE_DIM, block_y * MAP_STORAGE_BLOCK_TILE_DIM);
    let map_statics = statics.block_tiles(block_x, block_y).unwrap_or_default();
    map_statics.iter()
        .map(move |tile| BlockObject { x: first_x + u32::from(tile.x_offset()), y: first_y + u32::from(tile.y_offset()),
            z: tile.z(), graphic: tile.graphic, hue: tile.hue })
        .chain(placed.block_tiles(map_id, block_x, block_y).iter().map(|tile| BlockObject { x: u32::from(tile.x),
            y: u32::from(tile.y), z: tile.z, graphic: tile.graphic, hue: tile.hue }))
}

/// The placed objects of the world, which every source changes and every static reader reads.
#[derive(Resource, Default)]
pub struct PlacedObjectsRes(pub PlacedObjects);

/// Sets the store's context once the map packages, the statics stores and the tile data are open, and again when they
/// change.
pub fn sys_sync_placed_context(
    planes: Option<Res<MapPlanesRes>>,
    statics: Option<Res<StaticsStoreRes>>,
    tilemeta: Option<Res<TileMetaPackageRes>>,
    mut placed: ResMut<PlacedObjectsRes>,
) {
    let (Some(planes), Some(statics), Some(tilemeta)) = (planes, statics, tilemeta) else {
        return;
    };
    if placed.0.context().is_some() && !(planes.is_changed() || statics.is_changed() || tilemeta.is_changed()) {
        return;
    }
    let context = PlacedContext::of_world(&planes, &statics, &tilemeta);
    // Set only when it differs: the land streaming changes the map planes often.
    if placed.0.context() != Some(&context) {
        placed.0.set_context(context);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const MAP_WIDTH: u32 = 6144;
    const MAP_HEIGHT: u32 = 4096;
    const ITEM_COUNT: u32 = 0x4000;
    /// Map 3's band in the tests: a 10-bit map's.
    const WIDE_BAND: MapZBounds = MapZBounds { min: -128, max: 511 };
    const WIDE_MAP: u8 = 3;
    const BLOCK: u16 = MAP_STORAGE_BLOCK_TILE_DIM as u16;

    fn open(z_band: MapZBounds) -> PlacedMapSlot {
        PlacedMapSlot::Open(PlacedMapBounds { size: MapSizeCells { width: MAP_WIDTH, height: MAP_HEIGHT }, z_band })
    }

    /// Map 0 of the client files' band, map 1 not open, map 2 without statics, map 3 of a 10-bit map's band.
    fn context() -> PlacedContext {
        PlacedContext { maps: vec![open(MapZBounds::CLIENT_FILES), PlacedMapSlot::NoMap, PlacedMapSlot::NoStatics,
            open(WIDE_BAND)], item_count: ITEM_COUNT }
    }

    fn store() -> PlacedObjects {
        let mut store = PlacedObjects::default();
        store.set_context(context());
        store
    }

    /// A store whose map 0 alone is open, `side` cells square, of the client files' band, with tiledata of
    /// `item_count` items: for the readers' tests.
    pub(crate) fn store_of_map(side: u32, item_count: u32) -> PlacedObjects {
        let mut store = PlacedObjects::default();
        store.set_context(PlacedContext { maps: vec![PlacedMapSlot::Open(PlacedMapBounds {
            size: MapSizeCells { width: side, height: side }, z_band: MapZBounds::CLIENT_FILES })], item_count });
        store
    }

    /// The item `graphic` on the map `map_id` at (`x`, `y`, `z`), unhued, from the control socket.
    pub(crate) fn item(map_id: u8, x: u16, y: u16, z: i16, graphic: u16) -> PlacedObject {
        PlacedObject { source: PlacedSource::Control, map_id, x, y, z, hue: 0, flags: ObjectFlags::default(),
            kind: PlacedKind::Item { graphic } }
    }

    fn cell(x: u16, y: u16) -> AtlasCells {
        let cell = UVec2::new(u32::from(x), u32::from(y));
        AtlasCells::new(cell, cell)
    }

    fn owners(store: &PlacedObjects, map_id: u32, x: u16, y: u16) -> Vec<PlacedId> {
        store.cell_tiles(map_id, x, y).map(|tile| tile.owner).collect()
    }

    /// The store's state that a refused change must leave as it was.
    fn state(store: &PlacedObjects) -> (usize, u64, u64, Vec<usize>, Vec<usize>) {
        (store.len(), store.revision(), store.next_local, store.maps.iter().map(|map| map.blocks.len()).collect(),
            store.maps.iter().map(|map| map.changes.len()).collect())
    }

    #[test]
    fn local_ids_start_at_the_local_base_and_rise() {
        let mut store = store();
        let first = store.place(item(0, 10, 10, 0, 1)).unwrap();
        let second = store.place(item(0, 10, 10, 0, 1)).unwrap();
        assert_eq!((first.get(), second.get()), (LOCAL_ID_BASE, LOCAL_ID_BASE + 1));
        store.remove(second).unwrap();
        assert_eq!(store.place(item(0, 10, 10, 0, 1)).unwrap().get(), LOCAL_ID_BASE + 2, "never reused");
        assert_eq!(size_of::<Option<PlacedId>>(), size_of::<u64>(), "no id is 0");
    }

    /// A batch that runs out of local ids part way fails at the first place past the last id, and changes nothing.
    #[test]
    fn a_batch_past_the_last_local_id_changes_nothing() {
        let mut store = store();
        store.next_local = MAX_PLACED_ID - 1;
        let before = state(&store);
        let changes = (0..3).map(|x| PlacedChange::Place(item(0, 10 + x, 10, 0, 1))).collect::<Vec<_>>();
        assert_eq!(store.apply(changes.clone()),
            Err(PlacedBatchError { index: 2, error: PlacedError::IdsExhausted }));
        assert_eq!(state(&store), before);
        assert_eq!(store.cell_tiles(0, 10, 10).count(), 0);
        let ids = store.apply(changes[..2].to_vec()).unwrap();
        assert_eq!(ids.iter().map(|id| id.get()).collect::<Vec<_>>(), [MAX_PLACED_ID - 1, MAX_PLACED_ID]);
        assert_eq!(store.place(item(0, 20, 10, 0, 1)), Err(PlacedError::IdsExhausted));
    }

    #[test]
    fn place_refuses_what_it_cannot_draw_and_changes_nothing() {
        let mut waiting = PlacedObjects::default();
        assert_eq!(waiting.place(item(0, 10, 10, 0, 1)), Err(PlacedError::NotReady));
        assert_eq!(PlacedError::NotReady.to_string(), "the map data is still loading");
        assert_eq!(state(&waiting), state(&PlacedObjects::default()));

        let mut store = store();
        let before = state(&store);
        for (object, error, message) in [
            (item(1, 10, 10, 0, 1), PlacedError::MapNotOpen(1), "map 1 is not open: its map package is missing"),
            (item(6, 10, 10, 0, 1), PlacedError::NoSuchMap(6), "map 6 does not exist: map ids run from 0 to 5"),
            (item(4, 10, 10, 0, 1), PlacedError::MapNotOpen(4), "map 4 is not open: its map package is missing"),
            (item(2, 10, 10, 0, 1), PlacedError::NoStatics(2),
                "map 2 has no statics package, so placed objects cannot be drawn there"),
            (item(0, 6144, 10, 0, 1), PlacedError::OutsideMap { x: 6144, y: 10, width: MAP_WIDTH, height: MAP_HEIGHT },
                "cell 6144,10 is outside the map's 6144x4096 cells"),
            (item(0, 10, 4096, 0, 1), PlacedError::OutsideMap { x: 10, y: 4096, width: MAP_WIDTH, height: MAP_HEIGHT },
                "cell 10,4096 is outside the map's 6144x4096 cells"),
            (item(0, 10, 10, 0, 0x5000), PlacedError::UnknownGraphic { graphic: 0x5000, item_count: ITEM_COUNT },
                "item 0x5000 is past tiledata's 0x4000 items"),
        ] {
            assert_eq!(store.place(object), Err(error));
            assert_eq!(error.to_string(), message);
            assert_eq!(state(&store), before);
        }
        // The last item and any flags byte are fine.
        let flagged = PlacedObject { flags: ObjectFlags(u8::MAX), ..item(0, 6143, 4095, 0, 0x3FFF) };
        assert!(store.place(flagged).is_ok());
    }

    #[test]
    fn the_z_band_is_the_maps_own() {
        let mut store = store();
        for z in [128, -129] {
            assert_eq!(store.place(item(0, 10, 10, z, 1)),
                Err(PlacedError::ZOutsideBand { z: i32::from(z), map_id: 0, band: MapZBounds::CLIENT_FILES }));
        }
        assert_eq!(store.place(item(0, 10, 10, 128, 1)).unwrap_err().to_string(),
            "z 128 is outside map 0's -128..=127");
        assert_eq!(store.len(), 0);
        for z in [127, -128] {
            assert!(store.place(item(0, 10, 10, z, 1)).is_ok());
        }
        assert!(store.place(item(WIDE_MAP, 10, 10, 128, 1)).is_ok());
        assert!(store.place(item(WIDE_MAP, 10, 10, 511, 1)).is_ok());
        assert!(store.place(item(WIDE_MAP, 10, 10, 512, 1)).is_err());
    }

    /// A 64 x 64 fill on the block grid is one revision and 64 log entries, not 4096.
    #[test]
    fn a_batch_is_one_revision_and_one_record_per_block() {
        const FILL: u16 = 64;
        const ORIGIN: u16 = 64;
        let mut store = store();
        let changes = (ORIGIN..ORIGIN + FILL).flat_map(|y| (ORIGIN..ORIGIN + FILL)
            .map(move |x| PlacedChange::Place(item(0, x, y, 0, 1)))).collect::<Vec<_>>();
        let ids = store.apply(changes).unwrap();
        assert_eq!((ids.len(), store.len(), store.revision()), (4096, 4096, 1));
        assert_eq!(store.maps[0].changes.len(), usize::from((FILL / BLOCK) * (FILL / BLOCK)));
        assert!(store.changed_after(0, 0, cell(ORIGIN + 10, ORIGIN + 20)));
        assert!(!store.changed_after(0, 0, cell(ORIGIN + FILL, ORIGIN)), "the block east of the fill");
        assert!(!store.changed_after(0, 1, cell(ORIGIN, ORIGIN)));
        assert_eq!(store.apply(Vec::new()), Ok(Vec::new()));
        assert_eq!(store.revision(), 1, "an empty batch keeps the revision");
    }

    #[test]
    fn a_failing_batch_changes_nothing_and_names_its_change() {
        let mut store = store();
        let kept = store.place(item(0, 10, 10, 0, 1)).unwrap();
        let before = state(&store);
        let mut changes = (0..4).map(|x| PlacedChange::Place(item(0, 100 + x, 100, 0, 1))).collect::<Vec<_>>();
        changes.push(PlacedChange::Place(item(0, 100, 100, 0, 0x5000)));
        assert_eq!(store.apply(changes).unwrap_err().index, 4);
        assert_eq!(state(&store), before);
        assert_eq!(owners(&store, 0, 10, 10), [kept]);
        assert_eq!(store.cell_tiles(0, 100, 100).count(), 0);

        // Removing an id twice, or moving one the batch removed.
        for second in [PlacedChange::Remove(kept), PlacedChange::MoveTo { id: kept, map_id: 0, x: 1, y: 1, z: 0 }] {
            let failed = store.apply(vec![PlacedChange::Remove(kept), second]).unwrap_err();
            assert_eq!(failed, PlacedBatchError { index: 1, error: PlacedError::UnknownId(kept.get()) });
            assert_eq!(state(&store), before);
        }
        store.remove(kept).unwrap();
        assert_eq!(store.remove(kept), Err(PlacedError::UnknownId(kept.get())));
        assert_eq!(store.move_to(kept, 0, 1, 1, 0), Err(PlacedError::UnknownId(kept.get())));
        // A move is checked as a place is.
        let moved = store.place(item(0, 10, 10, 0, 1)).unwrap();
        assert_eq!(store.move_to(moved, 1, 10, 10, 0), Err(PlacedError::MapNotOpen(1)));
        assert_eq!(owners(&store, 0, 10, 10), [moved]);
    }

    #[test]
    fn a_move_reindexes_the_object_and_records_both_blocks() {
        let mut store = store();
        let id = store.place(item(0, 10, 10, 0, 1)).unwrap();
        let placed_at = store.revision();
        store.move_to(id, 0, 100, 200, 5).unwrap();
        assert_eq!((store.revision(), store.get(id).map(|object| (object.x, object.y, object.z))),
            (placed_at + 1, Some((100, 200, 5))));
        assert!(owners(&store, 0, 10, 10).is_empty());
        assert_eq!(owners(&store, 0, 100, 200), [id]);
        assert!(store.changed_after(0, placed_at, cell(10, 10)) && store.changed_after(0, placed_at, cell(100, 200)));
        assert!(!store.changed_after(0, placed_at, cell(50, 50)));
        assert!(store.maps[0].blocks.get(&cell_block(10, 10)).is_none(), "an emptied block goes");

        // Across maps: both maps record their block.
        let moved_at = store.revision();
        store.move_to(id, WIDE_MAP, 300, 400, 200).unwrap();
        assert!(owners(&store, 0, 100, 200).is_empty());
        assert_eq!(owners(&store, u32::from(WIDE_MAP), 300, 400), [id]);
        assert!(store.changed_after(0, moved_at, cell(100, 200)));
        assert!(store.changed_after(u32::from(WIDE_MAP), moved_at, cell(300, 400)));
        assert!(!store.changed_after(u32::from(WIDE_MAP), moved_at, cell(100, 200)));
    }

    #[test]
    fn a_remove_records_its_block() {
        let mut store = store();
        let id = store.place(item(0, 10, 10, 0, 1)).unwrap();
        let placed_at = store.revision();
        store.remove(id).unwrap();
        assert!(store.changed_after(0, placed_at, cell(10, 10)));
        assert!(store.get(id).is_none() && store.cell_tiles(0, 10, 10).next().is_none());
    }

    /// The object placed or moved last goes last among its cell's equals, even moved onto its own cell; a remove keeps
    /// the others' order.
    #[test]
    fn a_cells_tiles_keep_arrival_order() {
        let mut store = store();
        let [first, second, third] = [1, 2, 3].map(|graphic| store.place(item(0, 10, 10, 0, graphic)).unwrap());
        assert_eq!(owners(&store, 0, 10, 10), [first, second, third]);
        let before = store.revision();
        store.move_to(first, 0, 10, 10, 0).unwrap();
        assert_eq!(owners(&store, 0, 10, 10), [second, third, first]);
        assert!(store.changed_after(0, before, cell(10, 10)));
        store.remove(third).unwrap();
        assert_eq!(owners(&store, 0, 10, 10), [second, first]);
        let other = store.place(item(0, 11, 10, 0, 4)).unwrap();
        assert_eq!(owners(&store, 0, 11, 10), [other], "the cell's own only");
    }

    #[test]
    fn remove_source_removes_its_objects_in_one_revision() {
        let mut store = store();
        assert_eq!((store.remove_source(PlacedSource::Control), store.revision()), (0, 0));
        let changes = [(10, 10), (100, 100), (2000, 3000)]
            .map(|(x, y)| PlacedChange::Place(item(0, x, y, 0, 1))).to_vec();
        store.apply(changes).unwrap();
        assert_eq!(store.remove_source(PlacedSource::Control), 3);
        assert_eq!((store.len(), store.revision()), (0, 2));
        assert!(store.changed_after(0, 1, cell(2000, 3000)) && store.maps[0].blocks.is_empty());
    }

    #[test]
    fn a_hidden_object_is_drawn_in_the_hidden_hue() {
        let mut store = store();
        let hidden =
            PlacedObject { hue: 0x0021, flags: ObjectFlags(ObjectFlags::HIDDEN | 0x20), ..item(0, 10, 10, 0, 1) };
        let hued = PlacedObject { hue: 0x0021, ..item(0, 10, 10, 0, 1) };
        let [hidden_id, hued_id] = [hidden, hued].map(|object| store.place(object).unwrap());
        let hues = store.cell_tiles(0, 10, 10).map(|tile| (tile.owner, tile.hue)).collect::<Vec<_>>();
        assert_eq!(hues, [(hidden_id, HIDDEN_ITEM_HUE), (hued_id, 0x0021)]);
        assert_eq!(store.get(hidden_id).map(|object| object.hue), Some(0x0021), "the object keeps its own hue");
    }

    /// One revision counts every map's changes; each map's log answers for its own cells.
    #[test]
    fn each_map_answers_for_its_own_changes_on_one_revision() {
        let mut store = store();
        store.place(item(0, 10, 10, 0, 1)).unwrap();
        store.place(item(WIDE_MAP, 500, 500, 0, 1)).unwrap();
        assert_eq!(store.revision(), 2);
        assert!(store.changed_after(0, 0, cell(10, 10)) && !store.changed_after(0, 1, cell(10, 10)));
        assert!(store.changed_after(u32::from(WIDE_MAP), 1, cell(500, 500)));
        assert!(!store.changed_after(u32::from(WIDE_MAP), 0, cell(10, 10)));
        assert!(!store.changed_after(0, 0, cell(500, 500)));
        assert!(!store.changed_after(u32::MAX, 0, cell(10, 10)), "a map past the store's");
    }

    /// The tiles of some cells, block by block in arrival order, found from the cells' blocks or from the blocks held.
    #[test]
    fn tiles_in_copies_the_cells_tiles_in_arrival_order() {
        let mut store = store();
        let [a, b, c, far] = [(17, 17), (20, 18), (17, 17), (4000, 4000)]
            .map(|(x, y)| store.place(item(0, x, y, 0, 1)).unwrap());
        let cells = AtlasCells::new(UVec2::new(16, 16), UVec2::new(31, 31));
        let ids = |tiles: Vec<PlacedTile>| tiles.into_iter().map(|tile| tile.owner).collect::<Vec<_>>();
        // Four blocks in the cells and two held: found from the blocks held.
        let mut found = ids(store.tiles_in(0, cells));
        found.sort_unstable();
        assert_eq!(found, [a, b, c]);
        // One block in the cells: found from it, in arrival order.
        assert_eq!(ids(store.tiles_in(0, AtlasCells::new(UVec2::new(16, 16), UVec2::new(23, 23)))), [a, b, c]);
        // Cells that cut a block take its tiles in them only.
        assert_eq!(ids(store.tiles_in(0, cell(17, 17))), [a, c]);
        assert_eq!(ids(store.tiles_in(0, AtlasCells::new(UVec2::new(3990, 3990), UVec2::new(4010, 4010)))), [far]);
        assert!(store.tiles_in(1, cells).is_empty() && store.tiles_in(u32::MAX, cells).is_empty());
    }

    /// A block's objects are its statics, then its placed tiles in arrival order, each at its own cell.
    #[test]
    fn a_blocks_objects_are_its_statics_then_its_placed_tiles() {
        // The test statics: the item 0 at z 0 on the first cell of each block (`store_of_chunks`).
        let mut statics = crate::world::statics::tests::store_of_chunks(1);
        let mut store = store();
        for (x, y, graphic) in [(9, 10, 3), (BLOCK, BLOCK, 4), (2 * BLOCK, BLOCK, 5)] {
            store.place(PlacedObject { hue: graphic, ..item(0, x, y, 7, graphic) }).unwrap();
        }
        let object =
            |x: u16, y: u16, z, graphic| BlockObject { x: u32::from(x), y: u32::from(y), z, graphic, hue: graphic };
        assert_eq!(block_objects(&mut statics, &store, 0, 1, 1).collect::<Vec<_>>(),
            [object(BLOCK, BLOCK, 0, 0), object(9, 10, 7, 3), object(BLOCK, BLOCK, 7, 4)]);
        assert_eq!(block_objects(&mut statics, &store, 1, 1, 1).collect::<Vec<_>>(), [object(BLOCK, BLOCK, 0, 0)],
            "another map's placed tiles");
    }
}
