use bevy::ecs::resource::Resource;
use bytemuck::{Pod, Zeroable};
use color_eyre::eyre::{self, WrapErr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use udd_assets::map_metadata::{decode_map_cell_z, decode_map_package_metadata, MapPackageMetadata, MapZBounds};
use uocf::classic::map::{MapBlock, MapBlockRelPos, MapCell, MapSizeBlocks, MapSizeCells};
use uocf::classic::maps::world::{VOID_LAND_ID, VOID_LAND_Z};
use udd_container::{unpack_type, DataType, FileKey, FileRecord, UddpReader};

const PACKAGE_CHUNK_BLOCK_DIM: u32 = 4;
const PACKAGE_CHUNK_TILE_DIM: usize = 32;
const PACKAGE_CHUNK_TEXEL_COUNT: usize = PACKAGE_CHUNK_TILE_DIM * PACKAGE_CHUNK_TILE_DIM;

#[derive(Resource, Default)]
pub struct MapPlaneMetadata {
    pub id: u8,
    pub width: u32,
    pub height: u32,
}

/// The catalog of the loaded maps: each plane's size in tiles, by map id.
#[derive(Resource, Default)]
pub struct WorldGeoData {
    pub maps: indexmap::IndexMap<u32, MapPlaneMetadata, nohash_hasher::BuildNoHashHasher<u32>>,
}

/// Fills the catalog from the loaded map planes, once, at startup.
pub(crate) fn sys_populate_world_geo_data(
    map_planes_res: Option<bevy::prelude::Res<crate::content::MapPlanesRes>>,
    mut world_geo_data_res: bevy::prelude::ResMut<WorldGeoData>,
) {
    crate::util_lib::tracked_plugin::log_system_add_startup::<crate::render::scene::world::WorldPlugin>(
        crate::app::system_sets::StartupSystems::SetupSceneStage1,
        crate::fname!(),
    );
    let Some(map_planes_res) = map_planes_res else {
        return;
    };
    if world_geo_data_res.maps.is_empty() {
        for (id, plane) in map_planes_res.0.iter().enumerate() {
            // MapPlanesRes now contains Option<MapPlane> indexed by map ID.
            let Some(plane) = plane else { continue; };
            let id = id as u32;
            world_geo_data_res.maps.insert(id, MapPlaneMetadata {
                id: id as u8,
                width: plane.size_blocks.width * 8,
                height: plane.size_blocks.height * 8,
            });
            crate::console_logger::one(
                crate::console_logger::LogSev::Info,
                crate::console_logger::LogAbout::RenderWorldLand,
                &format!("Populated WorldGeoData for map {id} ({}x{} tiles).", plane.size_blocks.width * 8, plane.size_blocks.height * 8),
            );
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PackedMapTexel {
    tile_id: u16,
    packed_meta: u16,
}

pub struct MapPlane {
    pub index: u32,
    pub size_blocks: MapSizeBlocks,
    /// The z band the renderer covers on the map (`runtime_z_band`).
    z_band: MapZBounds,
    package: Arc<UddpReader>,
    /// Each block's place in `cached_blocks_arena`, `u32::MAX` for none, by block index; it and `cached_blocks_bitmask`
    /// are allocated by the first block loaded and freed when the last goes, so a map not visited costs little.
    cached_block_indices: Vec<u32>,
    cached_blocks_arena: Vec<CachedBlock>,
    cached_blocks_free_list: Vec<u32>,
    cached_blocks_bitmask: Vec<u64>,
    /// Bumped for every block inserted, not by `evict_idle_blocks` (`LCMesh::last_blocks_loaded_version` says why).
    pub blocks_loaded_version: u64,
}

pub struct CachedBlock {
    pub block: MapBlock,
    pub last_accessed: Instant,
    /// The land lookup rows the block's cells draw ([`MapPlane::block_land_rows`]), found where it was decoded
    /// (`render::terrain::chunk_loader`); `None` until asked for when it came without them.
    land_rows: Option<BlockLandRows>,
}

/// The distinct land lookup rows a block's cells draw (`render::assets::land::routing::LandRowMap`), found under the
/// row map of `generation` (`LandTextureCache::land_rows_generation`). Kept with the block: a loaded block's cells
/// never change, and a block evicted and loaded again comes with those of its new cells or none.
pub struct BlockLandRows {
    generation: u64,
    rows: Box<[u16]>,
}

impl BlockLandRows {
    pub fn new(generation: u64, rows: Box<[u16]>) -> Self {
        Self { generation, rows }
    }
}

impl MapPlane {
    pub fn load(
        package_path: PathBuf,
        map_index: u32,
    ) -> eyre::Result<Self> {
        let package_path = package_path
            .canonicalize()
            .wrap_err_with(|| format!("Check map{map_index}.uddp path"))?;
        let package = Arc::new(
            UddpReader::load(&package_path)
                .map_err(|error| eyre::eyre!("{error}"))
                .wrap_err_with(|| format!("Open map{map_index}.uddp"))?,
        );

        let records = package.records();
        let package_metadata = read_map_package_metadata(&package, map_index, &records)?;
        let total_blocks = package_metadata.chunk_count;
        let map_size_tiles = validate_map_size(MapSizeCells {
            width: package_metadata.width_tiles,
            height: package_metadata.height_tiles,
        })?;
        let size_blocks = MapSizeBlocks {
            width: map_size_tiles.width / MapBlock::CELLS_PER_ROW,
            height: map_size_tiles.height / MapBlock::CELLS_PER_COLUMN,
        };
        let expected_chunks = size_blocks.width.div_ceil(PACKAGE_CHUNK_BLOCK_DIM)
            * size_blocks.height.div_ceil(PACKAGE_CHUNK_BLOCK_DIM);
        if total_blocks != expected_chunks {
            return Err(eyre::eyre!(
                "Malformed map package: expected {expected_chunks} chunks for map {map_index}, found {total_blocks}"
            ));
        }

        Ok(Self {
            index: map_index,
            size_blocks,
            z_band: runtime_z_band(package_metadata.z_bounds()),
            package,
            cached_block_indices: Vec::new(),
            cached_blocks_arena: Vec::new(),
            cached_blocks_free_list: Vec::new(),
            cached_blocks_bitmask: Vec::new(),
            blocks_loaded_version: 0,
        })
    }

    /// The z band the renderer covers on the map (`runtime_z_band`).
    pub fn z_band(&self) -> MapZBounds {
        self.z_band
    }

    pub fn size_cells(&self) -> MapSizeCells {
        MapSizeCells {
            width: self.size_blocks.width * MapBlock::CELLS_PER_ROW,
            height: self.size_blocks.height * MapBlock::CELLS_PER_COLUMN,
        }
    }

    pub fn package(&self) -> Arc<UddpReader> {
        self.package.clone()
    }

    /// The place in `cached_blocks_arena` of the block at `pos`, if it is loaded.
    fn arena_index(&self, pos: MapBlockRelPos) -> Option<usize> {
        if pos.x >= self.size_blocks.width || pos.y >= self.size_blocks.height {
            return None;
        }
        let idx = (pos.x * self.size_blocks.height) + pos.y;
        let arena_idx = self.cached_block_indices.get(idx as usize).copied().unwrap_or(u32::MAX);
        (arena_idx != u32::MAX).then_some(arena_idx as usize)
    }

    pub fn block(&mut self, pos: MapBlockRelPos) -> Option<&MapBlock> {
        let arena_idx = self.arena_index(pos)?;
        let cached = &mut self.cached_blocks_arena[arena_idx];
        cached.last_accessed = Instant::now();
        Some(&cached.block)
    }

    pub fn block_no_update(&self, pos: MapBlockRelPos) -> Option<&MapBlock> {
        self.arena_index(pos).map(|arena_idx| &self.cached_blocks_arena[arena_idx].block)
    }

    /// The distinct land lookup rows the cells of the block at `pos` draw under the row map of `generation`, if the
    /// block is loaded: those kept with it or, kept under another generation or not yet found, those `find` reads
    /// from its cells, kept in their place. Touches the block at `now`, as [`Self::block`] does.
    pub fn block_land_rows(
        &mut self,
        pos: MapBlockRelPos,
        generation: u64,
        now: Instant,
        find: impl FnOnce(&MapBlock) -> Box<[u16]>,
    ) -> Option<&[u16]> {
        let arena_idx = self.arena_index(pos)?;
        let cached = &mut self.cached_blocks_arena[arena_idx];
        cached.last_accessed = now;
        if cached.land_rows.as_ref().is_none_or(|kept| kept.generation != generation) {
            cached.land_rows = Some(BlockLandRows { generation, rows: find(&cached.block) });
        }
        cached.land_rows.as_ref().map(|kept| &*kept.rows)
    }

    pub fn evict_idle_blocks(&mut self, timeout: Duration) -> usize {
        let now = Instant::now();
        let mut evicted = 0;

        for word_idx in 0..self.cached_blocks_bitmask.len() {
            let mut bits = self.cached_blocks_bitmask[word_idx];
            let mut cleared_bits = 0u64;
            while bits != 0 {
                let bit = bits.trailing_zeros() as usize;
                let idx = (word_idx * 64 + bit) as u32;
                if idx >= self.size_blocks.width * self.size_blocks.height {
                    bits &= bits - 1;
                    continue;
                }

                let arena_idx = self.cached_block_indices[idx as usize];
                if arena_idx != u32::MAX {
                    let cached = &self.cached_blocks_arena[arena_idx as usize];
                    if now.duration_since(cached.last_accessed) > timeout {
                        self.cached_blocks_free_list.push(arena_idx);
                        self.cached_block_indices[idx as usize] = u32::MAX;
                        evicted += 1;
                        cleared_bits |= 1u64 << bit;
                    }
                }
                bits &= bits - 1;
            }
            if cleared_bits != 0 {
                self.cached_blocks_bitmask[word_idx] &= !cleared_bits;
            }
        }

        // A plane left with no block, the map a teleport left, gives its blocks' memory back: the arena otherwise
        // keeps the most blocks it ever held.
        if evicted > 0 && self.cached_blocks_free_list.len() == self.cached_blocks_arena.len() {
            self.cached_blocks_arena = Vec::new();
            self.cached_blocks_free_list = Vec::new();
            self.cached_block_indices = Vec::new();
            self.cached_blocks_bitmask = Vec::new();
        }

        evicted
    }

    #[inline(always)]
    pub fn is_block_cached(&self, pos: &MapBlockRelPos) -> bool {
        let idx = (pos.x * self.size_blocks.height) + pos.y;
        let word_idx = (idx >> 6) as usize;
        if word_idx >= self.cached_blocks_bitmask.len() {
            return false;
        }
        let bit_idx = (idx & 63) as usize;
        (self.cached_blocks_bitmask[word_idx] & (1u64 << bit_idx)) != 0
    }

    /// Inserts the blocks not loaded yet, each with the land lookup rows its cells draw if they were found.
    pub fn insert_preloaded_blocks(&mut self, blocks: Vec<(MapBlock, Option<BlockLandRows>)>) {
        let now = Instant::now();
        let height = self.size_blocks.height;
        if self.cached_block_indices.is_empty() && !blocks.is_empty() {
            let block_count = (self.size_blocks.width * height) as usize;
            self.cached_block_indices = vec![u32::MAX; block_count];
            self.cached_blocks_bitmask = vec![0; block_count.div_ceil(64)];
        }
        for (block, land_rows) in blocks {
            let pos = &block.internal_coords;
            let idx = (pos.x * height) + pos.y;
            let arena_idx = self.cached_block_indices[idx as usize];
            if arena_idx == u32::MAX {
                let new_arena_idx = if let Some(free_idx) = self.cached_blocks_free_list.pop() {
                    self.cached_blocks_arena[free_idx as usize] = CachedBlock {
                        block,
                        last_accessed: now,
                        land_rows,
                    };
                    free_idx
                } else {
                    let next_idx = self.cached_blocks_arena.len() as u32;
                    self.cached_blocks_arena.push(CachedBlock {
                        block,
                        last_accessed: now,
                        land_rows,
                    });
                    next_idx
                };
                self.cached_block_indices[idx as usize] = new_arena_idx;

                let word_idx = (idx / 64) as usize;
                let bit_idx = (idx % 64) as usize;
                if word_idx < self.cached_blocks_bitmask.len() {
                    self.cached_blocks_bitmask[word_idx] |= 1u64 << bit_idx;
                }
                self.blocks_loaded_version += 1;
            }
        }
    }
}

#[cfg(test)]
impl MapPlane {
    /// A plane of `size_blocks` blocks, none loaded, over a package of one chunk whose cells all draw the land id
    /// `tile_id` at z 0: the blocks of its first `PACKAGE_CHUNK_BLOCK_DIM` x `PACKAGE_CHUNK_BLOCK_DIM` load from it.
    pub(crate) fn with_one_chunk(index: u32, size_blocks: MapSizeBlocks, tile_id: u16) -> Self {
        use udd_assets::map_metadata::encode_map_cell_z;
        use udd_container::{AddFileRequest, CompressionFlag, LookupMode, UddpBuilder};
        let texels = vec![PackedMapTexel { tile_id, packed_meta: encode_map_cell_z(0) }; PACKAGE_CHUNK_TEXEL_COUNT];
        let mut builder = UddpBuilder::new(LookupMode::DenseId);
        builder.add_file(AddFileRequest {
            data_type: DataType::Map as u8, compression: CompressionFlag::None, width: 0, height: 0,
            virtual_path: None, path_hash64: None, id: None, data: bytemuck::cast_slice(&texels),
        }).unwrap();
        Self {
            index, size_blocks, z_band: MapZBounds::CLIENT_FILES,
            package: Arc::new(UddpReader::open(builder.build().unwrap()).unwrap()), cached_block_indices: Vec::new(),
            cached_blocks_arena: Vec::new(), cached_blocks_free_list: Vec::new(),
            cached_blocks_bitmask: Vec::new(), blocks_loaded_version: 0,
        }
    }
}

/// The blocks read from a map package (`load_blocks_from_package`).
pub struct LoadedMapBlocks {
    /// One for each position asked for, in their order; a block that cannot be read is void (`void_map_block`).
    pub blocks: Vec<MapBlock>,
    /// The package chunks with a block that cannot be read, each once, with the first error.
    pub unreadable_chunks: Vec<(u32, eyre::Report)>,
}

/// The blocks at `positions` of the map package; one that cannot be read is void, so the land draws on around it and
/// does not ask for it again.
pub fn load_blocks_from_package(
    package: &UddpReader,
    positions: &[MapBlockRelPos],
    size_blocks_height: u32,
) -> LoadedMapBlocks {
    let package_height_chunks = size_blocks_height.div_ceil(PACKAGE_CHUNK_BLOCK_DIM);
    // A package chunk holds PACKAGE_CHUNK_BLOCK_DIM x PACKAGE_CHUNK_BLOCK_DIM blocks: each is decompressed once.
    let mut chunks = std::collections::HashMap::new();
    let mut loaded = LoadedMapBlocks { blocks: Vec::with_capacity(positions.len()), unreadable_chunks: Vec::new() };
    for &pos in positions {
        let package_index = (pos.x / PACKAGE_CHUNK_BLOCK_DIM) * package_height_chunks
            + (pos.y / PACKAGE_CHUNK_BLOCK_DIM);
        let bytes = chunks.entry(package_index).or_insert_with(|| package
            .read_file_by_dense_id(package_index)
            .map_err(|error| eyre::eyre!("{error}")));
        let block = match bytes {
            Ok(bytes) => decode_map_block_from_chunk(bytes, pos),
            Err(error) => Err(eyre::eyre!("{error:#}")),
        };
        loaded.blocks.push(block.unwrap_or_else(|error| {
            if loaded.unreadable_chunks.iter().all(|(index, _)| *index != package_index) {
                loaded.unreadable_chunks.push((package_index, error));
            }
            void_map_block(pos)
        }));
    }
    loaded
}

/// The block at `pos` with void land (`VOID_LAND_ID` at `VOID_LAND_Z`), what the shipped maps hold where they have
/// nothing: the land of a block that cannot be read.
fn void_map_block(pos: MapBlockRelPos) -> MapBlock {
    MapBlock {
        internal_coords: pos,
        cells: [MapCell { id: VOID_LAND_ID, z: VOID_LAND_Z }; MapBlock::CELLS_PER_BLOCK as usize],
    }
}

/// The side of a package chunk in cells; a chunk holds `PACKAGE_CHUNK_BLOCK_DIM` x `PACKAGE_CHUNK_BLOCK_DIM` blocks.
pub const PACKAGE_CHUNK_CELL_DIM: u32 = PACKAGE_CHUNK_TILE_DIM as u32;

/// The package chunk of the cell (`x`, `y`) on a map `width` x `height` cells, and the cell's index in it (row by row,
/// as `read_package_chunk_land_z` gives them); `None` off the map.
pub fn package_chunk_cell(width: u32, height: u32, x: i32, y: i32) -> Option<(u32, usize)> {
    let (x, y) = (u32::try_from(x).ok()?, u32::try_from(y).ok()?);
    if x >= width || y >= height {
        return None;
    }
    let chunk_columns = height.div_ceil(PACKAGE_CHUNK_CELL_DIM);
    let chunk = (x / PACKAGE_CHUNK_CELL_DIM) * chunk_columns + y / PACKAGE_CHUNK_CELL_DIM;
    Some((chunk, ((y % PACKAGE_CHUNK_CELL_DIM) * PACKAGE_CHUNK_CELL_DIM + x % PACKAGE_CHUNK_CELL_DIM) as usize))
}

/// The land z of every cell of the package chunk `chunk_index` (chunks run down each column of chunks first), row by
/// row: `PACKAGE_CHUNK_CELL_DIM` x `PACKAGE_CHUNK_CELL_DIM` values.
pub fn read_package_chunk_land_z(package: &UddpReader, chunk_index: u32) -> eyre::Result<Vec<i16>> {
    Ok(read_package_chunk_land(package, chunk_index)?.into_iter().map(|(_, z)| z).collect())
}

/// The land tile and z of every cell of the package chunk `chunk_index`, in the order of `read_package_chunk_land_z`.
pub fn read_package_chunk_land(package: &UddpReader, chunk_index: u32) -> eyre::Result<Vec<(u16, i16)>> {
    const TEXEL_BYTES: usize = std::mem::size_of::<PackedMapTexel>();
    let bytes = package.read_file_by_dense_id_cow(chunk_index).map_err(|error| eyre::eyre!("{error}"))
        .wrap_err_with(|| format!("read map chunk {chunk_index}"))?;
    if bytes.len() != PACKAGE_CHUNK_TEXEL_COUNT * TEXEL_BYTES {
        return Err(eyre::eyre!("invalid packed map chunk size {}", bytes.len()));
    }
    // A borrowed chunk may be unaligned: the texels are read from their bytes.
    bytes.chunks_exact(TEXEL_BYTES).map(|texel| {
        let texel: PackedMapTexel = bytemuck::pod_read_unaligned(texel);
        let z = decode_map_cell_z(texel.packed_meta).map_err(|error| eyre::eyre!("map chunk {chunk_index}: {error}"))?;
        Ok((texel.tile_id, z))
    }).collect()
}

/// The z band the renderer covers on a map whose package declares the z bounds `bounds`: the client files' range,
/// widened to them, so a map within that range is drawn, picked and streamed as before the 10-bit z.
pub fn runtime_z_band(bounds: MapZBounds) -> MapZBounds {
    let mut band = MapZBounds::CLIENT_FILES;
    band.include(bounds.min);
    band.include(bounds.max);
    band
}

/// The z band of the map `map_id` (`MapPlane::z_band`): the client files' range while its data is not loaded.
pub fn map_z_band(planes: Option<&crate::content::MapPlanesRes>, map_id: u32) -> MapZBounds {
    planes.and_then(|planes| planes.0.get(map_id as usize)?.as_ref()).map_or(MapZBounds::CLIENT_FILES, MapPlane::z_band)
}

fn read_map_package_metadata(
    package: &UddpReader,
    map_index: u32,
    records: &[FileRecord],
) -> eyre::Result<MapPackageMetadata> {
    let record = records
        .last()
        .ok_or_else(|| eyre::eyre!("map package has no records"))?;
    if unpack_type(record.locator.meta32) != DataType::Metadata as u8 {
        return Err(eyre::eyre!("map package is missing its final metadata record"));
    }

    let FileKey::Id(id) = record.key else {
        return Err(eyre::eyre!("map package metadata record is not dense-id addressed"));
    };
    let expected_id = records.len().saturating_sub(1) as u32;
    if id != expected_id {
        return Err(eyre::eyre!(
            "map package metadata record id {id} does not match expected final id {expected_id}"
        ));
    }

    let bytes = package
        .read_file_by_dense_id(id)
        .map_err(|error| eyre::eyre!("{error}"))
        .wrap_err("read map package metadata")?;
    let metadata = decode_map_package_metadata(&bytes)
        .map_err(|error| eyre::eyre!("invalid map package metadata: {error}"))?;
    if metadata.map_id != map_index {
        return Err(eyre::eyre!(
            "map package metadata is for map {}, expected map {}",
            metadata.map_id,
            map_index
        ));
    }
    if metadata.chunk_count == 0 {
        return Err(eyre::eyre!("map package metadata has zero chunks"));
    }
    if metadata.chunk_count + 1 != records.len() as u32 {
        return Err(eyre::eyre!(
            "map package metadata declares {} chunks, but package has {} records",
            metadata.chunk_count,
            records.len()
        ));
    }

    Ok(metadata)
}

fn validate_map_size(size: MapSizeCells) -> eyre::Result<MapSizeCells> {
    if size.width % MapBlock::CELLS_PER_ROW != 0 || size.height % MapBlock::CELLS_PER_COLUMN != 0 {
        Err(eyre::eyre!("Invalid map package dimensions"))
    } else {
        Ok(size)
    }
}

fn decode_map_block_from_chunk(bytes: &[u8], block_pos: MapBlockRelPos) -> eyre::Result<MapBlock> {
    let texels: &[PackedMapTexel] = bytemuck::try_cast_slice(bytes)
        .map_err(|_| eyre::eyre!("invalid packed map chunk size {}", bytes.len()))?;
    if texels.len() != PACKAGE_CHUNK_TEXEL_COUNT {
        return Err(eyre::eyre!(
            "invalid packed map texel count {} for block {},{}",
            texels.len(),
            block_pos.x,
            block_pos.y
        ));
    }

    let mut cells = [MapCell::default(); MapBlock::CELLS_PER_BLOCK as usize];
    let chunk_local_block_x = (block_pos.x % PACKAGE_CHUNK_BLOCK_DIM) as usize;
    let chunk_local_block_y = (block_pos.y % PACKAGE_CHUNK_BLOCK_DIM) as usize;
    let base_x = chunk_local_block_x * 8;
    let base_y = chunk_local_block_y * 8;

    for local_y in 0..8usize {
        for local_x in 0..8usize {
            let chunk_index = (base_y + local_y) * PACKAGE_CHUNK_TILE_DIM + (base_x + local_x);
            let texel = texels[chunk_index];
            let z = decode_map_cell_z(texel.packed_meta)
                .map_err(|error| eyre::eyre!("map block {},{}: {error}", block_pos.x, block_pos.y))?;
            cells[(local_y * 8) + local_x] = MapCell { id: texel.tile_id, z };
        }
    }

    Ok(MapBlock {
        internal_coords: block_pos,
        cells,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use udd_container::{AddFileRequest, CompressionFlag, LookupMode, UddpBuilder};

    /// The tile id each cell of the test map carries: its own coordinates.
    fn tile_id(x: u32, y: u32) -> u16 {
        (x * 256 + y) as u16
    }

    /// A package chunk that cannot be read gives void blocks, and is named once; the blocks of the others load.
    #[test]
    fn blocks_of_an_unreadable_chunk_are_void() {
        const CHUNKS: u32 = 2;
        const DAMAGED: u32 = 1;
        // Shorter than a chunk's texels.
        const DAMAGED_BYTES: [u8; 3] = [1, 2, 3];
        let texels = vec![PackedMapTexel { tile_id: 3, packed_meta: 128 }; PACKAGE_CHUNK_TEXEL_COUNT];
        let mut builder = UddpBuilder::new(LookupMode::DenseId);
        for chunk in 0..CHUNKS * CHUNKS {
            let data = if chunk == DAMAGED { DAMAGED_BYTES.as_slice() } else { bytemuck::cast_slice(&texels) };
            builder.add_file(AddFileRequest {
                data_type: DataType::Metadata as u8, compression: CompressionFlag::ZstdNoDict,
                width: 0, height: 0, virtual_path: None, path_hash64: None, id: None, data,
            }).unwrap();
        }
        let package = UddpReader::open(builder.build().unwrap()).unwrap();
        // Chunk 1 is the second of the first column of chunks: blocks 0..4 x 4..8.
        let positions = [(0, 4), (0, 0), (3, 7)].map(|(x, y)| MapBlockRelPos { x, y });
        let loaded = load_blocks_from_package(&package, &positions, CHUNKS * PACKAGE_CHUNK_BLOCK_DIM);
        assert_eq!(loaded.unreadable_chunks.iter().map(|(chunk, _)| *chunk).collect::<Vec<_>>(), [DAMAGED]);
        let ids = loaded.blocks.iter().map(|block| (block.internal_coords.x, block.internal_coords.y, block.cells[0].id))
            .collect::<Vec<_>>();
        assert_eq!(ids, [(0, 4, VOID_LAND_ID), (0, 0, 3), (3, 7, VOID_LAND_ID)]);
        assert!(loaded.blocks[2].cells.iter().all(|cell| (cell.id, cell.z) == (VOID_LAND_ID, VOID_LAND_Z)));
    }

    #[test]
    fn blocks_load_from_shared_chunks_in_any_order() {
        const CHUNKS: u32 = 2;
        let size_blocks_height = CHUNKS * PACKAGE_CHUNK_BLOCK_DIM;
        let chunk_cells = PACKAGE_CHUNK_TILE_DIM as u32;
        let mut builder = UddpBuilder::new(LookupMode::DenseId);
        // Chunks run down each column of chunks first.
        let chunks = (0..CHUNKS).flat_map(|column| (0..CHUNKS).map(move |row| (column, row))).map(|(column, row)| {
            (0..PACKAGE_CHUNK_TEXEL_COUNT as u32).map(|index| PackedMapTexel {
                tile_id: tile_id(column * chunk_cells + index % chunk_cells, row * chunk_cells + index / chunk_cells),
                packed_meta: 128 + (index % 7) as u16,
            }).collect::<Vec<_>>()
        }).collect::<Vec<_>>();
        for texels in &chunks {
            builder.add_file(AddFileRequest {
                data_type: DataType::Metadata as u8, compression: CompressionFlag::ZstdNoDict,
                width: 0, height: 0, virtual_path: None, path_hash64: None, id: None, data: bytemuck::cast_slice(texels),
            }).unwrap();
        }
        let package = UddpReader::open(builder.build().unwrap()).unwrap();

        // Blocks of different chunks interleaved, one block twice.
        let positions = [(0, 0), (5, 1), (1, 0), (2, 7), (7, 7), (0, 0), (4, 4)]
            .map(|(x, y)| MapBlockRelPos { x, y });
        let LoadedMapBlocks { blocks, unreadable_chunks } = load_blocks_from_package(&package, &positions,
            size_blocks_height);
        assert!(unreadable_chunks.is_empty());
        assert_eq!(blocks.len(), positions.len());
        for (block, position) in blocks.iter().zip(positions) {
            assert_eq!((block.internal_coords.x, block.internal_coords.y), (position.x, position.y));
            for (index, cell) in block.cells.iter().enumerate() {
                let (x, y) = (position.x * 8 + index as u32 % 8, position.y * 8 + index as u32 / 8);
                assert_eq!(cell.id, tile_id(x, y), "block {},{} cell {index}", position.x, position.y);
            }
        }
    }

    /// A chunk's cells read every z of the world's range, those of the client files from their old bytes; one
    /// outside the range is an error, not a wrapped z.
    #[test]
    fn chunk_cells_read_the_world_z_range() {
        use udd_assets::map_metadata::encode_map_cell_z;
        use uocf::world_z::{WORLD_Z_MAX, WORLD_Z_MIN};
        const ZS: [i16; 6] = [WORLD_Z_MIN, -129, -128, 127, 128, WORLD_Z_MAX];
        let package = |texels: Vec<PackedMapTexel>| {
            let mut builder = UddpBuilder::new(LookupMode::DenseId);
            builder.add_file(AddFileRequest {
                data_type: DataType::Map as u8, compression: CompressionFlag::None, width: 0, height: 0,
                virtual_path: None, path_hash64: None, id: None, data: bytemuck::cast_slice(&texels),
            }).unwrap();
            UddpReader::open(builder.build().unwrap()).unwrap()
        };
        let zs = (0..PACKAGE_CHUNK_TEXEL_COUNT).map(|index| ZS[index % ZS.len()]).collect::<Vec<_>>();
        let texels = zs.iter().map(|&z| PackedMapTexel { tile_id: 3, packed_meta: encode_map_cell_z(z) }).collect();
        assert_eq!(read_package_chunk_land_z(&package(texels), 0).unwrap(), zs);
        assert_eq!(encode_map_cell_z(-128), 0, "the old biased byte");
        let mut texels = vec![PackedMapTexel { tile_id: 3, packed_meta: 0 }; PACKAGE_CHUNK_TEXEL_COUNT];
        texels[5].packed_meta = encode_map_cell_z(WORLD_Z_MAX) + 1;
        assert!(read_package_chunk_land_z(&package(texels), 0).is_err());
    }

    /// A plane whose blocks all idle out, as the map a teleport left does, gives their memory back and loads blocks
    /// again afterwards.
    #[test]
    fn a_plane_whose_blocks_all_idle_out_frees_them() {
        // Past the blocks' insertion, so a zero timeout finds them idle.
        const IDLE: Duration = Duration::from_millis(2);
        let side = PACKAGE_CHUNK_BLOCK_DIM;
        let mut plane = MapPlane::with_one_chunk(3, MapSizeBlocks { width: side, height: side }, 3);
        let package = plane.package();
        let positions = [(0, 0), (1, 2), (side - 1, side - 1)].map(|(x, y)| MapBlockRelPos { x, y });
        assert!(plane.block(positions[0]).is_none() && !plane.is_block_cached(&positions[0]), "a plane not visited");
        let without_rows = |loaded: LoadedMapBlocks| -> Vec<(MapBlock, Option<BlockLandRows>)> {
            assert!(loaded.unreadable_chunks.is_empty());
            loaded.blocks.into_iter().map(|block| (block, None)).collect()
        };
        plane.insert_preloaded_blocks(without_rows(load_blocks_from_package(&package, &positions, side)));
        assert_eq!(plane.evict_idle_blocks(Duration::MAX), 0);
        assert_eq!(plane.cached_blocks_arena.len(), positions.len(), "a plane still holding blocks keeps them");

        std::thread::sleep(IDLE);
        assert_eq!(plane.evict_idle_blocks(Duration::ZERO), positions.len());
        assert_eq!((plane.cached_blocks_arena.capacity(), plane.cached_blocks_free_list.capacity()), (0, 0));
        assert_eq!((plane.cached_block_indices.capacity(), plane.cached_blocks_bitmask.capacity()), (0, 0));
        assert!(positions.iter().all(|position| !plane.is_block_cached(position) && plane.block(*position).is_none()));

        plane.insert_preloaded_blocks(without_rows(load_blocks_from_package(&package, &positions[1..], side)));
        assert!(!plane.is_block_cached(&positions[0]));
        for position in &positions[1..] {
            let block = plane.block(*position).expect("a block loaded again");
            assert_eq!((block.internal_coords.x, block.internal_coords.y), (position.x, position.y));
        }
    }

    /// A map within the client files' range keeps their band; a wider one widens it to its own bounds.
    #[test]
    fn the_z_band_covers_the_client_files_and_the_maps_bounds() {
        use uocf::world_z::{CLIENT_FILE_Z_MAX, CLIENT_FILE_Z_MIN, WORLD_Z_MAX};
        assert_eq!(runtime_z_band(MapZBounds { min: -3, max: 90 }), MapZBounds::CLIENT_FILES);
        assert_eq!(runtime_z_band(MapZBounds { min: -400, max: 20 }), MapZBounds { min: -400, max: CLIENT_FILE_Z_MAX });
        assert_eq!(runtime_z_band(MapZBounds { min: 0, max: WORLD_Z_MAX }),
            MapZBounds { min: CLIENT_FILE_Z_MIN, max: WORLD_Z_MAX });
    }
}
