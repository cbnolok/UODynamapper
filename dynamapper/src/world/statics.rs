use bevy::prelude::*;
use color_eyre::eyre;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use uocf::classic::statics::{PackedStaticTile, StaticTile};
use uocf::world_z::{is_world_z, WORLD_Z_MAX, WORLD_Z_MIN};
use udd_assets::map_metadata::read_statics_package_metadata;
use udd_container::UddpReader;

use crate::console_logger::{self, LogAbout, LogSev};
use crate::content::land_routes::{AreaRoutes, MapRouteAreas};

const PACKAGE_CHUNK_BLOCK_DIM: u32 = 4;
const PACKAGE_CHUNK_TILE_DIM: u8 = 32;
/// The blocks of a package chunk.
const PACKAGE_CHUNK_BLOCKS: usize = (PACKAGE_CHUNK_BLOCK_DIM * PACKAGE_CHUNK_BLOCK_DIM) as usize;

#[derive(Resource)]
pub struct StaticsStoreRes(pub Vec<Option<Mutex<LazyStaticsStore>>>);

impl StaticsStoreRes {
    /// The `LazyStaticsStore::statics_revision` of the map `map_id`'s store; 0 without one.
    pub fn statics_revision(&self, map_id: u32) -> u64 {
        self.0.get(map_id as usize).and_then(Option::as_ref).map_or(0, |store| store.lock().statics_revision())
    }
}

/// The statics of a package chunk read into a store, block after block.
struct LoadedStaticsChunk {
    tiles: Box<[PackedStaticTile]>,
    /// Where the statics of each block start in `tiles`, by block slot (`block_slot`), and where the last block's end.
    block_starts: [u32; PACKAGE_CHUNK_BLOCKS + 1],
    /// When a block of the chunk was last read, or the chunk touched (`LazyStaticsStore::touch_blocks`).
    last_accessed: Instant,
}

impl LoadedStaticsChunk {
    fn block(&self, slot: usize) -> &[PackedStaticTile] {
        &self.tiles[self.block_starts[slot] as usize..self.block_starts[slot + 1] as usize]
    }
}

pub struct LazyStaticsStore {
    package: Arc<UddpReader>,
    map_id: u32,
    block_width: u32,
    block_height: u32,
    package_chunk_height: u32,
    /// The package chunks read, by package chunk index (`package_chunk_index`), until idle long enough (`evict_idle`):
    /// a pointer each, so a map not visited costs little.
    chunks: Vec<Option<Box<LoadedStaticsChunk>>>,
    /// How many of `chunks` are read.
    loaded_chunks: usize,
    /// The item each static graphic draws (the route file's `item` routes) inside the route profile's areas and
    /// outside them, applied as a chunk loads by each static's position; `None` draws every graphic as it is.
    item_routes: Option<Arc<AreaRoutes<Vec<u16>>>>,
    /// The route profile's areas on this store's map.
    item_route_areas: MapRouteAreas,
    /// Whether `block_tiles` gives the map's statics; a scene's `land` base hides them from every reader.
    statics_shown: bool,
    /// Counts the changes of what `block_tiles` gives (`item_routes`, `statics_shown`), so the caches built from the
    /// blocks are rebuilt.
    statics_revision: u64,
    /// The package chunks that could not be read, by package chunk index, with the error: shared with the forks, so
    /// each is logged once and not read again.
    unreadable_chunks: Arc<Mutex<HashMap<u32, String>>>,
}

impl LazyStaticsStore {
    pub fn new(package_path: &Path, map_id: u32, width: u32, height: u32) -> eyre::Result<Self> {
        let package_path = package_path.canonicalize()?;
        let package =
            Arc::new(UddpReader::load(&package_path).map_err(|error| eyre::eyre!("{error}"))?);
        let block_width = width / 8;
        let block_height = height / 8;
        let package_chunk_width = block_width.div_ceil(PACKAGE_CHUNK_BLOCK_DIM);
        let package_chunk_height = block_height.div_ceil(PACKAGE_CHUNK_BLOCK_DIM);
        let num_package_chunks = (package_chunk_width * package_chunk_height) as usize;
        let metadata = read_statics_package_metadata(&package).map_err(|error| eyre::eyre!("{error}"))?;
        eyre::ensure!(
            metadata.map_id == map_id,
            "statics package is for map {}, expected map {map_id}",
            metadata.map_id
        );
        eyre::ensure!(
            metadata.chunk_count as usize == num_package_chunks,
            "statics package has {} chunks, map {map_id} needs {num_package_chunks}",
            metadata.chunk_count
        );
        Ok(Self {
            package,
            map_id,
            block_width,
            block_height,
            package_chunk_height,
            chunks: std::iter::repeat_with(|| None).take(num_package_chunks).collect(),
            loaded_chunks: 0,
            item_routes: None,
            item_route_areas: MapRouteAreas::default(),
            statics_shown: true,
            statics_revision: 0,
            unreadable_chunks: Arc::default(),
        })
    }

    /// Routes the static graphics through `item_routes` from now on: when they change, the blocks read so far are
    /// dropped and read again. Multis are not routed, as the Classic client does not switch them.
    pub fn set_item_routes(&mut self, item_routes: Option<Arc<AreaRoutes<Vec<u16>>>>) {
        if self.item_routes.as_deref() == item_routes.as_deref() {
            return;
        }
        self.item_route_areas = item_routes.as_ref().map(|routes| routes.areas.on_map(self.map_id)).unwrap_or_default();
        self.item_routes = item_routes;
        self.statics_revision += 1;
        self.chunks.fill_with(|| None);
        self.loaded_chunks = 0;
    }

    /// A store of the same package read through the same item routes and showing its statics alike, with no block read
    /// yet: a reader on another thread keeps its own.
    pub fn fork(&self) -> Self {
        Self {
            package: self.package.clone(),
            map_id: self.map_id,
            block_width: self.block_width,
            block_height: self.block_height,
            package_chunk_height: self.package_chunk_height,
            chunks: std::iter::repeat_with(|| None).take(self.chunks.len()).collect(),
            loaded_chunks: 0,
            item_routes: self.item_routes.clone(),
            item_route_areas: self.item_route_areas.clone(),
            statics_shown: self.statics_shown,
            statics_revision: self.statics_revision,
            unreadable_chunks: Arc::clone(&self.unreadable_chunks),
        }
    }

    pub fn statics_revision(&self) -> u64 {
        self.statics_revision
    }

    /// Shows or hides the map's statics from every reader of `block_tiles` (a scene's base, `world::scene_folder`);
    /// a change counts a revision. The blocks read stay: hidden, they are not given.
    pub fn set_statics_shown(&mut self, shown: bool) {
        if self.statics_shown != shown {
            self.statics_shown = shown;
            self.statics_revision += 1;
        }
    }

    pub fn statics_shown(&self) -> bool {
        self.statics_shown
    }

    /// The statics package, for readers that scan it apart from the store (caves.rs).
    pub fn package(&self) -> Arc<UddpReader> {
        self.package.clone()
    }

    fn package_chunk_index(&self, block_x: u32, block_y: u32) -> u32 {
        (block_x / PACKAGE_CHUNK_BLOCK_DIM) * self.package_chunk_height
            + (block_y / PACKAGE_CHUNK_BLOCK_DIM)
    }

    /// The statics of the block (`block_x`, `block_y`), none past the map's edges or while they are hidden
    /// (`set_statics_shown`). A package chunk that cannot be read is an error, logged the first time and given again
    /// without reading it.
    pub fn block_tiles(&mut self, block_x: u32, block_y: u32) -> eyre::Result<&[PackedStaticTile]> {
        if !self.statics_shown || block_x >= self.block_width || block_y >= self.block_height {
            return Ok(&[]);
        }
        let chunk_index = self.package_chunk_index(block_x, block_y) as usize;
        if self.chunks[chunk_index].is_none() {
            self.read_package_chunk(block_x, block_y)?;
        }
        let chunk = self.chunks[chunk_index].as_deref_mut().expect("the chunk read above");
        chunk.last_accessed = Instant::now();
        Ok(chunk.block(block_slot(block_x % PACKAGE_CHUNK_BLOCK_DIM, block_y % PACKAGE_CHUNK_BLOCK_DIM)))
    }

    /// Marks as read now the package chunks read that hold blocks of `blocks_x` x `blocks_y` (block units, which may
    /// reach past the map's edges): the view's, which `evict_idle` then keeps however long ago they were read.
    pub fn touch_blocks(&mut self, blocks_x: RangeInclusive<i32>, blocks_y: RangeInclusive<i32>) {
        if self.loaded_chunks == 0 {
            return;
        }
        // The package chunks of the blocks within the map.
        let chunks_of = |blocks: RangeInclusive<i32>, map_blocks: u32| {
            let first = (*blocks.start()).max(0);
            let last = (*blocks.end()).min(map_blocks as i32 - 1);
            (first <= last).then(|| first as u32 / PACKAGE_CHUNK_BLOCK_DIM..=last as u32 / PACKAGE_CHUNK_BLOCK_DIM)
        };
        let (Some(chunks_x), Some(chunks_y)) =
            (chunks_of(blocks_x, self.block_width), chunks_of(blocks_y, self.block_height)) else { return };
        let now = Instant::now();
        for chunk_x in chunks_x {
            for chunk_y in chunks_y.clone() {
                let index = (chunk_x * self.package_chunk_height + chunk_y) as usize;
                if let Some(chunk) = self.chunks[index].as_deref_mut() {
                    chunk.last_accessed = now;
                }
            }
        }
    }

    /// Drops the package chunks no block of which was read, nor touched, for longer than `timeout`; they are read
    /// again when next asked for. Returns how many it dropped.
    pub fn evict_idle(&mut self, timeout: Duration) -> usize {
        if self.loaded_chunks == 0 {
            return 0;
        }
        let now = Instant::now();
        let mut evicted = 0;
        for slot in &mut self.chunks {
            if slot.as_ref().is_some_and(|chunk| now.duration_since(chunk.last_accessed) > timeout) {
                *slot = None;
                evicted += 1;
            }
        }
        self.loaded_chunks -= evicted;
        evicted
    }

    /// How many package chunks the store holds.
    pub fn loaded_chunks(&self) -> usize {
        self.loaded_chunks
    }

    /// Reads the package chunk of the block (`block_x`, `block_y`) into the store, unless it could not be read before.
    fn read_package_chunk(&mut self, block_x: u32, block_y: u32) -> eyre::Result<()> {
        let chunk_index = self.package_chunk_index(block_x, block_y);
        if let Some(error) = self.unreadable_chunks.lock().get(&chunk_index) {
            return Err(eyre::eyre!("{error}"));
        }
        let error = match self.load_package_chunk(block_x, block_y) {
            Ok(chunk) => {
                self.chunks[chunk_index as usize] = Some(Box::new(chunk));
                self.loaded_chunks += 1;
                return Ok(());
            }
            Err(error) => format!("{error:#}"),
        };
        if self.unreadable_chunks.lock().insert(chunk_index, error.clone()).is_none() {
            let dim = u32::from(PACKAGE_CHUNK_TILE_DIM);
            let (x, y) = ((block_x / PACKAGE_CHUNK_BLOCK_DIM) * dim, (block_y / PACKAGE_CHUNK_BLOCK_DIM) * dim);
            console_logger::one(LogSev::Error, LogAbout::RenderWorldArt, &format!(
                "The statics of map {} from {x}, {y} to {}, {} are left out: package chunk {chunk_index} cannot be read: \
                {error}", self.map_id, x + dim - 1, y + dim - 1));
        }
        Err(eyre::eyre!("{error}"))
    }

    fn load_package_chunk(&self, block_x: u32, block_y: u32) -> eyre::Result<LoadedStaticsChunk> {
        // The chunk's first tile, which the statics' offsets count from.
        let chunk_tile_x = (block_x / PACKAGE_CHUNK_BLOCK_DIM) * u32::from(PACKAGE_CHUNK_TILE_DIM);
        let chunk_tile_y = (block_y / PACKAGE_CHUNK_BLOCK_DIM) * u32::from(PACKAGE_CHUNK_TILE_DIM);
        let package_chunk_index = self.package_chunk_index(block_x, block_y);

        let mut per_block_tiles: [Vec<PackedStaticTile>; PACKAGE_CHUNK_BLOCKS] = Default::default();

        for tile in read_package_chunk_statics(&self.package, package_chunk_index)? {
            if tile.x_offset >= PACKAGE_CHUNK_TILE_DIM || tile.y_offset >= PACKAGE_CHUNK_TILE_DIM {
                return Err(eyre::eyre!(
                    "invalid statics chunk local offset ({}, {})",
                    tile.x_offset,
                    tile.y_offset
                ));
            }

            let slot = block_slot(u32::from(tile.x_offset / 8), u32::from(tile.y_offset / 8));
            let graphic = route_static_graphic(self.item_routes.as_deref(), &self.item_route_areas, tile.graphic,
                chunk_tile_x + u32::from(tile.x_offset), chunk_tile_y + u32::from(tile.y_offset));
            per_block_tiles[slot].push(PackedStaticTile::new(graphic, tile.x_offset, tile.y_offset, tile.z, tile.hue));
        }

        let mut tiles = Vec::with_capacity(per_block_tiles.iter().map(Vec::len).sum());
        let mut block_starts = [0; PACKAGE_CHUNK_BLOCKS + 1];
        for (slot, block) in per_block_tiles.iter().enumerate() {
            tiles.extend_from_slice(block);
            block_starts[slot + 1] = tiles.len() as u32;
        }
        Ok(LoadedStaticsChunk { tiles: tiles.into_boxed_slice(), block_starts, last_accessed: Instant::now() })
    }
}

/// The slot in its package chunk of the block (`local_x`, `local_y`) of the chunk.
fn block_slot(local_x: u32, local_y: u32) -> usize {
    (local_x * PACKAGE_CHUNK_BLOCK_DIM + local_y) as usize
}

/// The statics of the package chunk `chunk_index`, unrouted, with offsets from the chunk's first cell. The map
/// package numbers its chunks the same way (`maps::read_package_chunk_land_z`).
pub fn read_package_chunk_statics(package: &UddpReader, chunk_index: u32) -> eyre::Result<Vec<StaticTile>> {
    const TILE_BYTES: usize = std::mem::size_of::<StaticTile>();
    let bytes = package.read_file_by_dense_id_cow(chunk_index).map_err(|error| eyre::eyre!("{error}"))?;
    if bytes.len() % TILE_BYTES != 0 {
        return Err(eyre::eyre!("invalid statics chunk size {}", bytes.len()));
    }
    // A borrowed chunk may be unaligned: the statics are read from their bytes.
    Ok(statics_within_world_z(chunk_index, bytes.chunks_exact(TILE_BYTES).map(bytemuck::pod_read_unaligned)))
}

/// The statics `tiles` of the package chunk `chunk_index` whose z lies within the world's range (`uocf::world_z`):
/// the others are left out, with a warning, and the rest of the chunk loads.
fn statics_within_world_z(chunk_index: u32, tiles: impl IntoIterator<Item = StaticTile>) -> Vec<StaticTile> {
    let (kept, left_out): (Vec<_>, Vec<_>) = tiles.into_iter().partition(|tile| is_world_z(tile.z.into()));
    if let Some(first) = left_out.first() {
        console_logger::one(LogSev::Warn, LogAbout::RenderWorldArt, &format!(
            "Statics chunk {chunk_index}: left out {} statics with a z outside the world's range \
             {WORLD_Z_MIN}..={WORLD_Z_MAX}, the first {:#06x} at z {}.", left_out.len(), first.graphic, first.z));
    }
    kept
}

/// The graphic a static at the tile `x`, `y` draws under `item_routes`: their inside table where `areas` (the
/// route profile's areas on its map) contain the tile, else their outside table. Every static is an item, whatever its
/// graphic (map statics are never multis: `world::multis`).
fn route_static_graphic(item_routes: Option<&AreaRoutes<Vec<u16>>>, areas: &MapRouteAreas, graphic: u16, x: u32, y: u32)
    -> u16 {
    let Some(routes) = item_routes else { return graphic };
    let table = match &routes.inside {
        Some(inside) if areas.contains(x, y) => inside,
        _ => &routes.outside,
    };
    table.get(usize::from(graphic)).copied().unwrap_or(graphic)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn routes_of(text: &str, profile: &str) -> AreaRoutes<Vec<u16>> {
        crate::content::land_routes::LandRoutesFile::decode("LandRoutes.kdl", text)
            .unwrap_or_else(|error| panic!("{error:#}")).item_routes_by_area(Some(profile)).unwrap()
    }

    /// A store of `side` x `side` package chunks, each with a static on every block (its first cell) whose graphic is
    /// the chunk's index.
    pub(crate) fn store_of_chunks(side: u32) -> LazyStaticsStore {
        store_of_chunks_but(side, None)
    }

    /// A store of one package chunk, with these statics.
    pub(crate) fn store_of_statics(statics: &[StaticTile]) -> LazyStaticsStore {
        store_of_chunks_but(1, Some((0, bytemuck::cast_slice(statics))))
    }

    /// `store_of_chunks`, but with the bytes of one chunk (its index first) replaced.
    fn store_of_chunks_but(side: u32, replaced: Option<(u32, &[u8])>) -> LazyStaticsStore {
        use udd_container::{AddFileRequest, CompressionFlag, DataType, LookupMode, UddpBuilder};
        let mut builder = UddpBuilder::new(LookupMode::DenseId);
        let block_cells = PACKAGE_CHUNK_TILE_DIM / PACKAGE_CHUNK_BLOCK_DIM as u8;
        for chunk in 0..side * side {
            let tiles = (0..PACKAGE_CHUNK_BLOCK_DIM as u8).flat_map(|x| (0..PACKAGE_CHUNK_BLOCK_DIM as u8).map(move |y|
                StaticTile { graphic: chunk as u16, x_offset: x * block_cells, y_offset: y * block_cells, z: 0,
                    hue: 0 }))
                .collect::<Vec<_>>();
            let data = match replaced {
                Some((index, bytes)) if index == chunk => bytes,
                _ => bytemuck::cast_slice(&tiles),
            };
            builder.add_file(AddFileRequest {
                data_type: DataType::Static as u8, compression: CompressionFlag::None, width: 0, height: 0,
                virtual_path: None, path_hash64: None, id: None, data,
            }).unwrap();
        }
        LazyStaticsStore {
            package: Arc::new(UddpReader::open(builder.build().unwrap()).unwrap()), map_id: 0,
            block_width: side * PACKAGE_CHUNK_BLOCK_DIM, block_height: side * PACKAGE_CHUNK_BLOCK_DIM,
            package_chunk_height: side, chunks: std::iter::repeat_with(|| None).take((side * side) as usize).collect(),
            loaded_chunks: 0, item_routes: None, item_route_areas: MapRouteAreas::default(), statics_shown: true,
            statics_revision: 0, unreadable_chunks: Arc::default(),
        }
    }

    /// A package chunk that cannot be read is an error for each of its blocks, remembered for the forks too, so it is
    /// not read again; the chunks around it read as before.
    #[test]
    fn an_unreadable_statics_chunk_is_remembered() {
        const DAMAGED: u32 = 1;
        // Shorter than a static.
        const DAMAGED_BYTES: [u8; 3] = [1, 2, 3];
        let mut store = store_of_chunks_but(2, Some((DAMAGED, &DAMAGED_BYTES)));
        // Chunk 1 is the second of the first column of chunks.
        let damaged_block = (0, PACKAGE_CHUNK_BLOCK_DIM);
        assert!(store.block_tiles(damaged_block.0, damaged_block.1).is_err());
        assert!(store.block_tiles(damaged_block.0 + 1, damaged_block.1 + 1).is_err(), "another block of the chunk");
        assert_eq!((store.loaded_chunks(), store.unreadable_chunks.lock().len()), (0, 1));
        let mut fork = store.fork();
        assert!(fork.block_tiles(damaged_block.0, damaged_block.1).is_err());
        assert_eq!(fork.unreadable_chunks.lock().keys().copied().collect::<Vec<_>>(), [DAMAGED]);
        assert_eq!((graphics(&mut store, 0, 0), graphics(&mut fork, PACKAGE_CHUNK_BLOCK_DIM, 0)), (vec![0], vec![2]));
    }

    /// A package chunk without statics is an empty entry of the package: its blocks have none, which is no error.
    #[test]
    fn a_package_chunk_without_statics_is_empty() {
        const EMPTY: u32 = 1;
        let mut store = store_of_chunks_but(2, Some((EMPTY, &[])));
        // Chunk 1 is the second of the first column of chunks.
        assert!(graphics(&mut store, 0, PACKAGE_CHUNK_BLOCK_DIM).is_empty());
        assert!(store.unreadable_chunks.lock().is_empty());
        assert_eq!(graphics(&mut store, 0, 0), [0]);
    }

    fn graphics(store: &mut LazyStaticsStore, block_x: u32, block_y: u32) -> Vec<u16> {
        store.block_tiles(block_x, block_y).unwrap().iter().map(|tile| tile.graphic).collect()
    }

    /// The package chunks idle past the timeout are dropped, but those touched as the view's, and read again when
    /// asked for; a touch past the map's edges reaches the chunks within it.
    #[test]
    fn idle_statics_chunks_are_dropped_and_read_again() {
        // How far the chunks are aged: the test never takes half of it between a touch and the eviction.
        const AGE: Duration = Duration::from_secs(120);
        let mut store = store_of_chunks(2);
        let last_block = 2 * PACKAGE_CHUNK_BLOCK_DIM - 1;
        assert_eq!((graphics(&mut store, 0, 0), graphics(&mut store, last_block, 1)), (vec![0], vec![2]));
        assert_eq!(graphics(&mut store, 1, last_block), vec![1]);
        assert_eq!(store.block_tiles(last_block + 1, 0).unwrap().len(), 0, "past the map's edge");
        assert_eq!((store.evict_idle(AGE), store.loaded_chunks()), (0, 3));

        let age = |store: &mut LazyStaticsStore| store.chunks.iter_mut().flatten()
            .for_each(|chunk| chunk.last_accessed -= AGE);
        age(&mut store);
        // The view: the first chunk's blocks and a ring past the map's west and north edges.
        store.touch_blocks(-1..=1, -1..=1);
        // Wholly past the map's edges: nothing.
        store.touch_blocks(-3..=-1, 0..=1);
        store.touch_blocks(0..=1, last_block as i32 + 1..=last_block as i32 + 3);
        assert_eq!((store.evict_idle(AGE / 2), store.loaded_chunks()), (2, 1));
        assert!(store.chunks[0].is_some() && store.chunks.iter().skip(1).all(Option::is_none));
        assert_eq!(graphics(&mut store, last_block, 1), vec![2]);
        assert_eq!(store.loaded_chunks(), 2);

        // A touch reaching past the map's east edge touches the chunk within it.
        age(&mut store);
        store.touch_blocks(last_block as i32..=last_block as i32 + 1, 0..=0);
        assert_eq!((store.evict_idle(AGE / 2), store.loaded_chunks()), (1, 1));
        assert!(store.chunks[2].is_some());
    }

    /// Hidden statics give no block, for the forks too, and each change of the flag counts a revision; shown again,
    /// the blocks give their statics as before.
    #[test]
    fn hidden_statics_give_no_block() {
        let mut store = store_of_chunks(1);
        assert_eq!(graphics(&mut store, 0, 0), vec![0]);
        store.set_statics_shown(false);
        store.set_statics_shown(false);
        assert_eq!((store.statics_shown(), store.statics_revision()), (false, 1));
        assert!(graphics(&mut store, 0, 0).is_empty());
        let mut fork = store.fork();
        assert!(!fork.statics_shown() && graphics(&mut fork, 0, 0).is_empty());
        store.set_statics_shown(true);
        assert_eq!((graphics(&mut store, 0, 0), store.statics_revision()), (vec![0], 2));
    }

    /// A static whose z lies outside the world's range is left out of its chunk, the others kept in their order.
    #[test]
    fn statics_outside_the_world_z_are_left_out() {
        let tile = |graphic, z| StaticTile { graphic, x_offset: 1, y_offset: 2, z, hue: 0 };
        let tiles = [tile(1, WORLD_Z_MIN), tile(2, WORLD_Z_MAX + 1), tile(3, WORLD_Z_MAX), tile(4, i16::MIN), tile(5, 0)];
        let kept = statics_within_world_z(7, tiles);
        assert_eq!(kept.iter().map(|tile| tile.graphic).collect::<Vec<_>>(), [1, 3, 5]);
    }

    #[test]
    fn item_routes_switch_statics_of_every_graphic() {
        let routes = routes_of("profile \"a\" {\n    item 0x0CA7 id=0x0C84\n    item 0x4000 id=1\n    item 0xFFFF id=2\n}\n", "a");
        let everywhere = MapRouteAreas::default();
        assert_eq!(route_static_graphic(Some(&routes), &everywhere, 0x0CA7, 0, 0), 0x0C84);
        assert_eq!(route_static_graphic(Some(&routes), &everywhere, 0x0CA8, 0, 0), 0x0CA8);
        // Statics at 0x4000 and above are items too, not multis.
        assert_eq!(route_static_graphic(Some(&routes), &everywhere, 0x4000, 0, 0), 1);
        assert_eq!(route_static_graphic(Some(&routes), &everywhere, 0xFFFF, 0, 0), 2);
        assert_eq!(route_static_graphic(None, &everywhere, 0x0CA7, 0, 0), 0x0CA7);
    }

    /// Each static takes the profile's route by its own tile: inside the areas of its map, and outside the holes.
    #[test]
    fn item_routes_follow_each_static_position() {
        let routes = routes_of(
            "routes {\n    item 0x0C45 id=0x0C46\n}\nprofile \"desolation\" {\n    \
             apply-in x1=0 y1=0 x2=0x17FF y2=0xFFFF\n    skip-in x1=100 y1=100 x2=109 y2=109 map=1\n    \
             item 0x0C37 id=0x1BAE\n}\n", "desolation");
        let graphic = |map, graphic, x, y| route_static_graphic(Some(&routes), &routes.areas.on_map(map), graphic, x, y);
        for map in [0, 1, 5] {
            assert_eq!(graphic(map, 0x0C37, 0x17FF, 0x0FFF), 0x1BAE);
            assert_eq!(graphic(map, 0x0C37, 0x1800, 0x0FFF), 0x0C37);
            // The `routes` block applies on both sides.
            assert_eq!((graphic(map, 0x0C45, 0x17FF, 0), graphic(map, 0x0C45, 0x1800, 0)), (0x0C46, 0x0C46));
        }
        // The hole of map 1.
        assert_eq!((graphic(1, 0x0C37, 100, 100), graphic(1, 0x0C37, 109, 110)), (0x0C37, 0x1BAE));
        assert_eq!(graphic(0, 0x0C37, 100, 100), 0x1BAE);
    }
}
