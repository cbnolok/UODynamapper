// ShaderType (from `encase`) generates internal `check()` functions per field for
// alignment validation at compile time — these appear as "function `check` is never used".
#![allow(dead_code)]

//use crate::console_logger::{self, LogAbout, LogSev};
use bevy::platform::hash::FixedHasher;
use bevy::prelude::*;
use bevy::render::render_resource::ShaderType;
use std::hash::{BuildHasher, Hasher};
use std::ops::RangeInclusive;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

/// Runtime terrain upload limits copied from developer-facing worldmap settings.
///
/// The same resource is used in both worlds:
/// - Main world: caps how much terrain preparation work `draw_mesh` can schedule.
/// - Render world: caps how many atlas writes can be flushed in a single Queue pass.
///
/// Keeping the values in one explicit resource makes the upload path easier to inspect
/// and avoids hiding frame-pacing behavior behind scattered constants.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq, ExtractResource)]
#[extract_app(bevy::render::RenderApp)]
pub struct LandUploadBudget {
    pub prepare_max_blocks_per_frame: usize,
    pub upload_max_ops_per_frame: usize,
    pub upload_max_bytes_per_frame: usize,
}

impl Default for LandUploadBudget {
    fn default() -> Self {
        Self {
            prepare_max_blocks_per_frame: 32_768,
            upload_max_ops_per_frame: 8,
            upload_max_bytes_per_frame: 16 * 1024 * 1024,
        }
    }
}

impl LandUploadBudget {
    pub fn from_settings(settings: &crate::settings::Settings) -> Self {
        let land_streaming = &settings.world_rendering.land_streaming;
        Self {
            prepare_max_blocks_per_frame: land_streaming.prepare_max_blocks_per_frame,
            upload_max_ops_per_frame: land_streaming.upload_max_ops_per_frame,
            upload_max_bytes_per_frame: land_streaming.upload_max_bytes_per_frame,
        }
    }

    pub fn effective_prepare_max_blocks_per_frame(&self) -> usize {
        if self.prepare_max_blocks_per_frame == 0 {
            usize::MAX
        } else {
            self.prepare_max_blocks_per_frame
        }
    }

    pub fn effective_upload_max_ops_per_frame(&self) -> usize {
        if self.upload_max_ops_per_frame == 0 {
            usize::MAX
        } else {
            self.upload_max_ops_per_frame
        }
    }

    pub fn effective_upload_max_bytes_per_frame(&self) -> usize {
        if self.upload_max_bytes_per_frame == 0 {
            usize::MAX
        } else {
            self.upload_max_bytes_per_frame
        }
    }
}

#[derive(Default)]
struct LandUploadTelemetryShared {
    dirty_block_updates: AtomicU32,
    queued_ops: AtomicU32,
    queued_bytes: AtomicU64,
    submitted_ops: AtomicU32,
    submitted_bytes: AtomicU64,
    pending_ops: AtomicU32,
    pending_bytes: AtomicU64,
    submitted_metadata_revision: AtomicU64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LandUploadTelemetrySnapshot {
    pub dirty_block_updates: u32,
    pub queued_ops: u32,
    pub queued_bytes: u64,
    pub submitted_ops: u32,
    pub submitted_bytes: u64,
    pub pending_ops: u32,
    pub pending_bytes: u64,
    /// Last CPU metadata revision fully issued to the render queue.
    pub submitted_metadata_revision: u64,
}

/// Shared telemetry for the land metadata-atlas upload path.
///
/// The main world populates the queued counters after dirty regions are gathered, while the
/// render world updates the submitted and backlog counters after applying the per-frame caps.
/// We store the counters in an `Arc` so both worlds see the same numbers without introducing
/// a bespoke cross-world messaging path.
#[derive(Resource, Clone, Default, ExtractResource)]
#[extract_app(bevy::render::RenderApp)]
pub struct LandUploadTelemetry {
    shared: Arc<LandUploadTelemetryShared>,
}

impl LandUploadTelemetry {
    pub fn snapshot(&self) -> LandUploadTelemetrySnapshot {
        LandUploadTelemetrySnapshot {
            dirty_block_updates: self.shared.dirty_block_updates.load(Ordering::Relaxed),
            queued_ops: self.shared.queued_ops.load(Ordering::Relaxed),
            queued_bytes: self.shared.queued_bytes.load(Ordering::Relaxed),
            submitted_ops: self.shared.submitted_ops.load(Ordering::Relaxed),
            submitted_bytes: self.shared.submitted_bytes.load(Ordering::Relaxed),
            pending_ops: self.shared.pending_ops.load(Ordering::Relaxed),
            pending_bytes: self.shared.pending_bytes.load(Ordering::Relaxed),
            submitted_metadata_revision: self.shared.submitted_metadata_revision.load(Ordering::Acquire),
        }
    }

    pub fn record_stage(&self, dirty_block_updates: u32, queued_ops: u32, queued_bytes: u64) {
        self.shared
            .dirty_block_updates
            .store(dirty_block_updates, Ordering::Relaxed);
        self.shared.queued_ops.store(queued_ops, Ordering::Relaxed);
        self.shared
            .queued_bytes
            .store(queued_bytes, Ordering::Relaxed);
    }

    pub fn record_metadata_submission(&self, revision: u64) {
        self.shared.submitted_metadata_revision.store(revision, Ordering::Release);
    }

    pub fn record_submit(
        &self,
        submitted_ops: u32,
        submitted_bytes: u64,
        pending_ops: u32,
        pending_bytes: u64,
    ) {
        self.shared
            .submitted_ops
            .store(submitted_ops, Ordering::Relaxed);
        self.shared
            .submitted_bytes
            .store(submitted_bytes, Ordering::Relaxed);
        self.shared
            .pending_ops
            .store(pending_ops, Ordering::Relaxed);
        self.shared
            .pending_bytes
            .store(pending_bytes, Ordering::Relaxed);
    }
}

/// A simple RGBA-like 16-bit unsigned integer pair used for packing tile metadata.
/// This matches the target texture format (Rg16Uint) in the shader.
#[derive(Debug, Clone, Copy, PartialEq, Eq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct Rg16u {
    pub r: u16,
    pub g: u16,
}

// The old repo `policy "smooth"` (bit 0) had no client basis and no shader
// reader; edge softness comes from the TerrainDefinition `coverage_exponent` (coverage params,
// land/coverage.wesl). The old repo `policy "follow-center"` (bit 1) had no client basis either;
// water scrolls by the material's tweaks (UOWaterTerrainLayer::Draw, ec_liquid.wesl).
/// A cell's flag, not a land tile's: the land of the player's cave's mouth (caves.rs `PlayerCave::owns_land`), drawn
/// over the z-view's land cut and not darkened as outside the cave.
pub const TERRAIN_SHADER_FLAG_PLAYER_CAVE: u16 = 1 << 0;
/// Black land (`is_black_land`), and on a cell of the player's cave's mouth a cave exit frame, whatever its source
/// (`cell_terrain_flags`): drawn alone, its edge clean, no neighbour's texture
/// blended into it nor it into a neighbour (land/transitions.wesl, land/cc_transitions.wesl; nor in the EC coverage,
/// `EcTerrainParams::for_tile` for black land, land/coverage.wesl and coverage/cache.rs for the cell's flag).
pub const TERRAIN_SHADER_FLAG_NEVER_BLENDS: u16 = 1 << 1;
/// EC liquid terrain: the TerrainDefinition material is the water layer class (`UOWaterTerrainLayer`). The
/// EC wetness flag; the `is_wet` bit carries the classic IsWet tiledata flag in classic mode only.
pub const TERRAIN_SHADER_FLAG_REVIEWED_LIQUID: u16 = 1 << 2;

/// Texture source modes of a tile (G bits 10-12, `Rg16u::pack`), mirrored in land/atlas.wesl. The payload (R) is
/// the texmap array layer, the land id or the texmap id, as each mode says.
/// Classic texmap in the small texmap array; payload: array layer.
pub const LAND_SOURCE_CC_SMALL: u32 = 0;
/// Classic texmap in the big texmap array; payload: array layer.
pub const LAND_SOURCE_CC_BIG: u32 = 1;
/// EC-layout terrain on the land page atlas; payload: land id.
pub const LAND_SOURCE_EC_ATLAS: u32 = 2;
/// No source has the id: the missing-texture pattern.
pub const LAND_SOURCE_MISSING: u32 = 3;
/// Classic texmap on the land page atlas; payload: texmap id.
pub const LAND_SOURCE_CC_ATLAS: u32 = 4;
/// Classic land art of land without a texmap; payload: land id.
pub const LAND_SOURCE_CLASSIC_ART: u32 = 5;
/// Classic land the Classic client does not draw (`LAND_NODRAW_ID`): the fragment is discarded; no payload.
pub const LAND_SOURCE_NODRAW: u32 = 6;
/// The land id the Classic client 7.0.102.3 never draws from its texmap or land art (tiledata "NODRAW";
/// `FUN_0044c180` and `FUN_0044fa70` skip it unless a debug flag is set). Ids 0 and 1 are drawn.
pub const LAND_NODRAW_ID: u32 = 2;
/// The land ids whose Classic texmaps are pure black: the black openings of the cave mouths (0x1AE, 0x1DB) and the
/// void (`VOID_LAND_ID`), also the black beside a dungeon's walls.
const BLACK_LAND_IDS: [u32; 3] = [0x1AE, 0x1DB, uocf::classic::maps::world::VOID_LAND_ID as u32];

/// Whether the land id drawn (a route's target) is black land, which never blends with its neighbours
/// (`TERRAIN_SHADER_FLAG_NEVER_BLENDS`): a cave mouth's opening keeps a clean edge, no dirt or rock texture fading
/// into its black nor its black into them.
pub fn is_black_land(land_id: u32) -> bool {
    BLACK_LAND_IDS.contains(&land_id)
}

/// The cave exit frames: land ids whose Classic texmaps are rock around a black opening, which the Enhanced Client
/// and Kingdom Reborn draw all black (their materials 44 and 45 "cave exit", 154 "rock hole"). The Minoc mine's mouth
/// (map 1, 2556,500) is framed by 0x1D3-0x1DA.
const CAVE_EXIT_FRAME_LAND_IDS: [RangeInclusive<u32>; 4] = [0x1D3..=0x1DA, 0x7EC..=0x7F1, 0x834..=0x839, 0x8C1..=0x8C6];

/// Whether the land id (a route's target) is a cave exit frame (`CAVE_EXIT_FRAME_LAND_IDS`).
pub fn is_cave_exit_frame(land_id: u32) -> bool {
    CAVE_EXIT_FRAME_LAND_IDS.iter().any(|frames| frames.contains(&land_id))
}

/// The terrain flags of a cell drawing land whose tile flags are `tile_flags`: `cave_exit_frame` when the land is a
/// cave exit frame, from any source, `player_cave_mouth` when the cell's land is the player's cave's mouth (caves.rs
/// `PlayerCave::owns_land`). The mouth's land takes `TERRAIN_SHADER_FLAG_PLAYER_CAVE`; a frame there never blends, so
/// in the player's cave the dirt below a steep frame, as at the Minoc mine's mouth, does not stretch up its black, and
/// the cave mouth veil draws it (terrain/cave_mouth_veil.rs), its black see-through. Elsewhere the frame blends, the black
/// of the opening fading softly into the rock around it as seen from outside.
pub fn cell_terrain_flags(tile_flags: u16, cave_exit_frame: bool, player_cave_mouth: bool) -> u16 {
    if !player_cave_mouth {
        return tile_flags;
    }
    let never_blends = if cave_exit_frame { TERRAIN_SHADER_FLAG_NEVER_BLENDS } else { 0 };
    tile_flags | TERRAIN_SHADER_FLAG_PLAYER_CAVE | never_blends
}
/// Where `Rg16u::pack` stores the land z in G: its low `WORLD_Z_BITS` bits, two's complement, holding the world's z
/// range (`LAND_ATLAS_Z_MIN` to `LAND_ATLAS_Z_MAX`). land/atlas.wesl sign-extends it with one `extractBits`.
const LAND_ATLAS_Z_BITS: u32 = uocf::world_z::WORLD_Z_BITS;
const LAND_ATLAS_Z_MASK: u16 = (1 << LAND_ATLAS_Z_BITS) - 1;
/// The land z range the atlas holds: `pack` clamps to it.
pub const LAND_ATLAS_Z_MIN: i16 = uocf::world_z::WORLD_Z_MIN;
pub const LAND_ATLAS_Z_MAX: i16 = uocf::world_z::WORLD_Z_MAX;
/// Where `Rg16u::pack` stores the texture source mode (`tex_size_bits`) in G: the 3 bits above the z.
const TEX_SOURCE_SHIFT: u16 = LAND_ATLAS_Z_BITS as u16;
const TEX_SOURCE_MASK: u16 = 0x07;
/// Where `Rg16u::pack` stores the land flags (`TERRAIN_SHADER_FLAG_*`) in G: its top 3 bits.
const TERRAIN_FLAGS_SHIFT: u16 = TEX_SOURCE_SHIFT + TEX_SOURCE_MASK.count_ones() as u16;
const TERRAIN_FLAGS_MASK: u16 = 0x07;
/// Where `Rg16u::pack` stores the payload in R: its low 15 bits, below the is_wet bit. Every land row fits
/// (`LAND_ROUTE_ROW_COUNT`).
const LAND_ATLAS_PAYLOAD_MASK: u16 = 0x7FFF;
const LAND_ATLAS_WET_BIT: u16 = !LAND_ATLAS_PAYLOAD_MASK;
const _: () = {
    assert!(TERRAIN_FLAGS_SHIFT + TERRAIN_FLAGS_MASK.count_ones() as u16 == u16::BITS as u16);
    assert!(LAND_SOURCE_NODRAW <= TEX_SOURCE_MASK as u32);
    assert!(crate::render::assets::land::routing::LAND_ROUTE_ROW_COUNT <= LAND_ATLAS_PAYLOAD_MASK as usize + 1);
};

impl Rg16u {
    /// Packs tile ID, height (Z), texture source mode, land flags, and is_wet into Rg16u.
    ///
    /// Layout (mirrored in atlas.wesl):
    ///   G bits 0-9:   `z`, two's complement (`WORLD_Z_BITS`), clamped to the world's z
    ///   G bits 10-12: `tex_size_bits` (texture source mode, `LAND_SOURCE_*`: 0=cc-small, 1=cc-big, 2=ec-atlas,
    ///                 3=missing, 4=cc-atlas, 5=classic land art, 6=not drawn)
    ///   G bits 13-15: `land_flags` (EC reviewed land policy/liquid hints, and the player's cave's mouth)
    ///   R bits 0-14:  `tile_id`, the payload
    ///   R bit 15:     `is_wet` (classic mode: the IsWet tiledata flag → animated water effect)
    ///
    /// This packing must be manually unrolled in the WGSL shader logic.
    pub fn pack(
        tile_id: u16,
        z: i16,
        tex_size_bits: u16,
        is_wet: bool,
        land_flags: u16,
    ) -> Self {
        debug_assert!(tile_id <= LAND_ATLAS_PAYLOAD_MASK, "payload {tile_id:#x} over the atlas's 15 bits");
        debug_assert!(tex_size_bits <= TEX_SOURCE_MASK, "source mode {tex_size_bits} over the atlas's 3 bits");
        let z_bits = z.clamp(LAND_ATLAS_Z_MIN, LAND_ATLAS_Z_MAX) as u16 & LAND_ATLAS_Z_MASK;
        let source = (tex_size_bits & TEX_SOURCE_MASK) << TEX_SOURCE_SHIFT;
        let flags = (land_flags & TERRAIN_FLAGS_MASK) << TERRAIN_FLAGS_SHIFT;
        let wet_bit = if is_wet { LAND_ATLAS_WET_BIT } else { 0 };
        Self { r: (tile_id & LAND_ATLAS_PAYLOAD_MASK) | wet_bit, g: z_bits | source | flags }
    }

    /// The land z `pack` stored.
    pub fn land_z(self) -> i16 {
        // Sign-extends the field: its top bit moves to the i16's sign bit and back.
        const UNUSED_BITS: u32 = i16::BITS - LAND_ATLAS_Z_BITS;
        ((self.g << UNUSED_BITS) as i16) >> UNUSED_BITS
    }

    /// The payload `pack` stored: the texmap array layer, the land row or the texmap id, as the source mode says.
    pub fn payload(self) -> u16 {
        self.r & LAND_ATLAS_PAYLOAD_MASK
    }

    /// The is_wet flag `pack` stored.
    pub fn is_wet(self) -> bool {
        self.r & LAND_ATLAS_WET_BIT != 0
    }

    /// The texture source mode (`LAND_SOURCE_*`) `pack` stored.
    pub fn texture_source(self) -> u32 {
        u32::from((self.g >> TEX_SOURCE_SHIFT) & TEX_SOURCE_MASK)
    }

    /// The land flags (`TERRAIN_SHADER_FLAG_*`) `pack` stored.
    pub fn terrain_flags(self) -> u16 {
        (self.g >> TERRAIN_FLAGS_SHIFT) & TERRAIN_FLAGS_MASK
    }
}

/// The page table's vectors (`AtlasParams::page_to_layer`), as land/land_bindings.wesl declares them.
pub const PAGE_TABLE_VECTORS: usize = 64;
/// The page table's entries a vector, one a page.
const PAGE_TABLE_LANES: u32 = 4;
/// The pages the page table has an entry for, row-major, `AtlasParams::world_pages_x` a row (land/atlas.wesl).
const PAGE_TABLE_ENTRIES: u32 = PAGE_TABLE_VECTORS as u32 * PAGE_TABLE_LANES;
/// A page table entry of a page the atlas maps no layer to.
const NO_LAYER: u32 = u32::MAX;

/// Uniform parameters passed to the land shader to resolve world coordinates into atlas samples.
/// This struct must be kept in sync with the shader's `AtlasParams` (including std140/std430 alignment).
#[repr(C, align(16))]
#[derive(Debug, Clone, Copy, ShaderType, PartialEq)]
pub struct AtlasParams {
    /// Dimension of a single page in texels.
    pub page_texels: UVec2,
    /// Number of tiles per page (e.g., 8x8 or 2048x2048).
    pub tiles_per_page: UVec2,
    /// Maximum number of physical layers available in the texture array.
    pub max_layers: u32,
    /// Number of world pages along the X axis, used for flat index calculation.
    pub world_pages_x: u32,
    /// The size in cells of the map the land writes (`TileAtlas::begin_map`), where the land's mesh ends
    /// (land/main.wesl `vertex`); `UVec2::MAX` until the land begins one, no cell past its edge.
    pub map_cells: UVec2,
    /// A flattened array mapping page indices to physical layer indices.
    /// Each u32 stores the layer index, or u32::MAX if not mapped.
    pub page_to_layer: [bevy::math::UVec4; PAGE_TABLE_VECTORS], // Stores mapping for up to 256 pages!
}

impl Default for AtlasParams {
    fn default() -> Self {
        Self {
            page_texels: UVec2::ZERO,
            tiles_per_page: UVec2::ZERO,
            max_layers: 0,
            world_pages_x: 0,
            map_cells: UVec2::MAX,
            page_to_layer: [bevy::math::UVec4::splat(NO_LAYER); PAGE_TABLE_VECTORS],
        }
    }
}

use bevy::render::extract_resource::ExtractResource;

#[derive(Resource, Clone, ExtractResource)]
#[extract_app(bevy::render::RenderApp)]
pub struct TileAtlasImageHandle(pub Handle<Image>);

#[derive(Clone)]
pub struct AtlasUpload {
    pub layer: u32,
    pub offset: UVec2,
    pub size: UVec2,
    pub data: Vec<u8>,
}

#[derive(Default, Clone, Copy, Debug)]
pub struct LayerDirtyRegion {
    pub min_x: u32,
    pub min_y: u32,
    pub max_x: u32,
    pub max_y: u32,
}

impl LayerDirtyRegion {
    pub fn from_offset_size(offset: UVec2, size: UVec2) -> Self {
        Self {
            min_x: offset.x,
            min_y: offset.y,
            max_x: offset.x + size.x,
            max_y: offset.y + size.y,
        }
    }

    pub fn width(&self) -> u32 {
        self.max_x.saturating_sub(self.min_x)
    }

    pub fn height(&self) -> u32 {
        self.max_y.saturating_sub(self.min_y)
    }

    pub fn area(&self) -> u32 {
        self.width().saturating_mul(self.height())
    }

    pub fn merged(&self, other: &Self) -> Self {
        Self {
            min_x: self.min_x.min(other.min_x),
            min_y: self.min_y.min(other.min_y),
            max_x: self.max_x.max(other.max_x),
            max_y: self.max_y.max(other.max_y),
        }
    }

    pub fn touches_or_overlaps(&self, other: &Self) -> bool {
        self.min_x <= other.max_x
            && self.max_x >= other.min_x
            && self.min_y <= other.max_y
            && self.max_y >= other.min_y
    }

    pub fn should_merge(&self, other: &Self) -> bool {
        if !self.touches_or_overlaps(other) {
            return false;
        }

        // Merge when the combined bounding box does not introduce a gap.
        // This keeps straightforward horizontal/vertical adjacency collapsed
        // without turning distant L-shaped edits into oversized uploads.
        let merged = self.merged(other);
        merged.area() <= self.area().saturating_add(other.area())
    }
}

fn coalesce_dirty_regions(regions: &mut Vec<LayerDirtyRegion>) {
    let mut i = 0usize;
    while i < regions.len() {
        let mut merged_any = false;
        let mut j = i + 1;
        while j < regions.len() {
            if regions[i].should_merge(&regions[j]) {
                let merged = regions[i].merged(&regions[j]);
                regions[i] = merged;
                regions.swap_remove(j);
                merged_any = true;
            } else {
                j += 1;
            }
        }

        if !merged_any {
            i += 1;
        }
    }
}

/// How many changed cell rectangles `TileAtlas::changed_cells_after` keeps: a consumer further behind treats every
/// cell as changed. A frame of land loading writes one rectangle per 8x8 block, far fewer than this.
const CHANGED_CELLS_LOG_CAPACITY: usize = 8192;
/// The side of the blocks of cells whose writes the atlas tracks (`TileAtlas::fingerprint`): the land writes a map block
/// at a time (draw_mesh.rs).
const WRITTEN_BLOCK_SIDE: u32 = crate::render::terrain::MAP_STORAGE_BLOCK_TILE_DIM;
/// A cell the land never wrote, as a new layer holds it on the GPU and in its mirror: land source
/// `LAND_SOURCE_CC_SMALL`, payload 0, z 0, no flag. A page's cells past the map's edge hold it (`TileAtlas::begin_map`).
const UNWRITTEN_CELL: Rg16u = Rg16u { r: 0, g: 0 };

/// The key of `page` in `TileAtlas::page_to_layer`.
fn page_key(page: IVec2) -> u64 {
    (page.x as u32 as u64) | ((page.y as u32 as u64) << 32)
}

/// A rectangle of world cells, both corners included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AtlasCells {
    pub min: UVec2,
    pub max: UVec2,
}

impl AtlasCells {
    /// The cells from `min` to `max`, both included.
    pub fn new(min: UVec2, max: UVec2) -> Self {
        Self { min: min.min(max), max: min.max(max) }
    }

    /// The `size` cells from `origin`; `size` is at least one cell along each axis.
    fn from_origin_size(origin: UVec2, size: UVec2) -> Self {
        Self::new(origin, origin + size.max(UVec2::ONE) - UVec2::ONE)
    }

    /// These cells grown to hold `other` too.
    pub fn union(self, other: Self) -> Self {
        Self { min: self.min.min(other.min), max: self.max.max(other.max) }
    }

    pub fn intersects(&self, other: &Self) -> bool {
        self.min.cmple(other.max).all() && other.min.cmple(self.max).all()
    }

    /// Whether `cell` is one of these cells.
    pub fn contains(&self, cell: UVec2) -> bool {
        self.min.cmple(cell).all() && cell.cmple(self.max).all()
    }
}

/// The drawn land's cells as the tile atlas holds them: the atlas itself, or a copy of some of its cells
/// (`LandSnapshot`).
pub(crate) trait LandCells {
    /// The cell (`x`, `y`); `None` while it is not held.
    fn read_cell(&self, x: u32, y: u32) -> Option<Rg16u>;

    /// Whether the land of the cell (`x`, `y`) is land the renderer does not draw, as the Classic client does not
    /// (`LAND_SOURCE_NODRAW`); false while the cell is not held.
    fn land_is_nodraw(&self, x: u32, y: u32) -> bool {
        self.read_cell(x, y).is_some_and(|cell| cell.texture_source() == LAND_SOURCE_NODRAW)
    }
}

impl LandCells for TileAtlas {
    fn read_cell(&self, x: u32, y: u32) -> Option<Rg16u> {
        TileAtlas::read_cell(self, x, y)
    }
}

/// Some cells of the tile atlas, copied for a reader off the main thread; a cell outside them is not held.
#[derive(Clone, Debug)]
pub(crate) struct LandSnapshot {
    cells: AtlasCells,
    texels: Vec<Option<Rg16u>>,
}

impl LandSnapshot {
    pub(crate) fn new(atlas: &TileAtlas, cells: AtlasCells) -> Self {
        let texels = (cells.min.y..=cells.max.y)
            .flat_map(|y| (cells.min.x..=cells.max.x).map(move |x| atlas.read_cell(x, y)))
            .collect();
        Self { cells, texels }
    }
}

impl LandCells for LandSnapshot {
    fn read_cell(&self, x: u32, y: u32) -> Option<Rg16u> {
        let AtlasCells { min, max } = self.cells;
        if x < min.x || y < min.y || x > max.x || y > max.y {
            return None;
        }
        self.texels[((y - min.y) * (max.x - min.x + 1) + x - min.x) as usize]
    }
}

/// Resource managing the paged metadata atlas.
/// It maintains a CPU-side cache and tracks pending uploads to the GPU.
#[derive(Resource)]
pub struct TileAtlas {
    /// Parameters shared with the GPU.
    pub params: AtlasParams,
    /// LRU Cache: Maps logical Page Coordinate (packed u64) to physical Layer Index (u32).
    /// Using a small Vec with linear search is faster than HashMap for the typical number of layers.
    /// mapping: page_u64 -> layer_idx. Sorted by page_u64 for binary search.
    page_to_layer: Vec<(u64, u32)>,
    /// Reverse mapping for eviction logic. Indexed by layer.
    layer_to_page: Vec<IVec2>,
    /// Tracks the 'last used' tick for each layer for LRU eviction. Indexed by layer.
    layer_access_tick: Vec<u64>,
    /// Monotonically increasing counter for LRU tracking.
    current_tick: u64,

    /// CPU mirror of mapped layer data. Indexed by layer.
    pub cpu_mirror: Vec<Option<Vec<Rg16u>>>,
    /// Invalidates CPU consumers whose cached geometry depends on map data.
    pub content_revision: u64,
    /// The world cells whose `read_cell` may have changed, each with the `content_revision` it changed at, oldest first
    /// (`changed_cells_after`), at most `CHANGED_CELLS_LOG_CAPACITY` of them.
    changed_cells: std::collections::VecDeque<(u64, AtlasCells)>,
    /// The revision `changed_cells` holds every change after: an older one dropped out of the log, or
    /// `clear_all_mappings` changed every cell.
    changed_cells_since: u64,
    /// Per layer, for each block of WRITTEN_BLOCK_SIDE x WRITTEN_BLOCK_SIDE cells of its page, row-major (none until
    /// the layer is written), a hash of its cells, never 0: taken by a write that covers the block whole, whether or not
    /// it changes it, and again by any write that changes it; 0, not written, when the layer takes another page, after
    /// `forget_writes` and after `clear_all_mappings` (`fingerprint`).
    written: Vec<Vec<u64>>,
    /// Bumped when a block becomes written: a reader waiting for cells the atlas doesn't hold yet looks again.
    pub written_revision: u64,
    /// The map the land writes (`begin_map`).
    map: Option<u32>,
    /// Tracks modified regions per layer.
    ///
    /// We keep multiple rectangles and coalesce only overlapping or edge-sharing ones so the
    /// uploader avoids sending one oversized bounding box for sparse edits on the same layer.
    pub dirty_regions: Vec<Vec<LayerDirtyRegion>>,
    /// Number of changed 8x8 block writes accumulated since the last staging pass.
    pub pending_dirty_write_count: u32,
    /// Staging buffer swapped into place by the clear system so that
    /// the extract system can take ownership without cloning.
    extract_staging: Vec<AtlasUpload>,
    extract_revision: u64,
    extract_image: Option<bevy::asset::AssetId<Image>>,

    /// When set, `sys_apply_tile_atlas_expansion` will create a new GPU image
    /// with this many layers, then clear all page mappings so they are
    /// re-populated by the mesh renderer on subsequent frames.
    pub requested_expansion: Option<u32>,
    /// Hard upper limit for atlas layers (from `TILE_ATLAS_MAX_LAYERS`).
    pub max_layers_limit: u32,
    /// Timestamp of the last time the atlas was at high utilisation (> 75%).
    /// Used by the shrink heuristic to avoid premature downsizing.
    pub last_high_usage_instant: std::time::Instant,
}

impl TileAtlas {
    pub(crate) fn read_cell(&self, x: u32, y: u32) -> Option<Rg16u> {
        self.page_row(x, y).and_then(|cells| cells.first().copied())
    }

    /// The layer the atlas maps the page of cell (`x`, `y`) to; none when it maps none.
    fn layer_of(&self, x: u32, y: u32) -> Option<u32> {
        let p = &self.params;
        if p.page_texels.x == 0 || p.page_texels.y == 0 { return None; }
        let index = self.page_index(UVec2::new(x, y) / p.page_texels)?;
        Some(p.page_to_layer[(index / PAGE_TABLE_LANES) as usize][(index % PAGE_TABLE_LANES) as usize])
            .filter(|&layer| layer != NO_LAYER)
    }

    /// The page table's entry of `page`; none for a page it has none for, past `world_pages_x` along x (whose entry
    /// would be the next row's) or past its last entry.
    fn page_index(&self, page: UVec2) -> Option<u32> {
        let pages_x = self.params.world_pages_x;
        let index = u64::from(page.y) * u64::from(pages_x) + u64::from(page.x);
        (page.x < pages_x && index < u64::from(PAGE_TABLE_ENTRIES)).then_some(index as u32)
    }

    /// Points the page table's entry of `page`, if it has one, at `layer` (`NO_LAYER`: none).
    fn set_page_table(&mut self, page: IVec2, layer: u32) {
        if let Some(index) = self.page_index(page.as_uvec2()) {
            self.params.page_to_layer[(index / PAGE_TABLE_LANES) as usize][(index % PAGE_TABLE_LANES) as usize] = layer;
        }
    }

    /// The mirrored cells of row `y` from `x` to the end of its page; none when the atlas maps no layer there.
    fn page_row(&self, x: u32, y: u32) -> Option<&[Rg16u]> {
        let p = &self.params;
        let data = self.cpu_mirror.get(self.layer_of(x, y)? as usize)?.as_ref()?;
        let row = ((y % p.page_texels.y) * p.page_texels.x) as usize;
        data.get(row + (x % p.page_texels.x) as usize..data.len().min(row + p.page_texels.x as usize))
    }

    /// A page's blocks along x, and its blocks in all (`written`).
    fn page_blocks(&self) -> (u32, usize) {
        let blocks = (self.params.page_texels + UVec2::splat(WRITTEN_BLOCK_SIDE - 1)) / WRITTEN_BLOCK_SIDE;
        (blocks.x, blocks.element_product() as usize)
    }

    /// A hash of `cells` as the atlas holds them, once it holds them as the land writes them now: their pages mapped,
    /// and each of their blocks written whole since its page took its layer, since the mappings were cleared and since
    /// the land last began a map or another land source (`forget_writes`); none until then. It hashes the blocks'
    /// hashes, one lookup a block, no cell read: cells written again as they were, into another layer or after a
    /// resize, hash the same.
    pub(crate) fn fingerprint(&self, cells: AtlasCells) -> Option<u64> {
        let (blocks_x, _) = self.page_blocks();
        let page_texels = self.params.page_texels.max(UVec2::ONE);
        let (min, max) = (cells.min / WRITTEN_BLOCK_SIDE, cells.max / WRITTEN_BLOCK_SIDE);
        let mut hasher = FixedHasher.build_hasher();
        for y in min.y..=max.y {
            for x in min.x..=max.x {
                let cell = UVec2::new(x, y) * WRITTEN_BLOCK_SIDE;
                let layer = self.layer_of(cell.x, cell.y)?;
                let block = (cell % page_texels) / WRITTEN_BLOCK_SIDE;
                let hash = *self.written.get(layer as usize)?.get((block.y * blocks_x + block.x) as usize)?;
                if hash == 0 { return None; }
                hasher.write_u64(hash);
            }
        }
        Some(hasher.finish())
    }

    /// Hashes the blocks of `layer` that `size` cells from `offset` cover whole, and those of them it `changed` that it
    /// covers in part and that were written whole before, from the mirror.
    fn mark_written(&mut self, layer: usize, offset: UVec2, size: UVec2, changed: bool) {
        let (blocks_x, blocks) = self.page_blocks();
        let page_width = self.params.page_texels.x as usize;
        let side = WRITTEN_BLOCK_SIDE as usize;
        let Some(mirror) = self.cpu_mirror[layer].as_ref() else { return; };
        let hashes = &mut self.written[layer];
        if hashes.is_empty() { hashes.resize(blocks, 0); }
        let (first, end) = (offset / WRITTEN_BLOCK_SIDE, (offset + size + UVec2::splat(WRITTEN_BLOCK_SIDE - 1))
            / WRITTEN_BLOCK_SIDE);
        let mut newly = false;
        for y in first.y..end.y {
            for x in first.x..end.x {
                let origin = UVec2::new(x, y) * WRITTEN_BLOCK_SIDE;
                let whole = origin.cmpge(offset).all() && (origin + WRITTEN_BLOCK_SIDE).cmple(offset + size).all();
                let hash = &mut hashes[(y * blocks_x + x) as usize];
                let rehash = if whole { changed || *hash == 0 } else { changed && *hash != 0 };
                if !rehash { continue; }
                let mut hasher = FixedHasher.build_hasher();
                for row in 0..side {
                    let start = (origin.y as usize + row) * page_width + origin.x as usize;
                    for cell in &mirror[start..start + side] {
                        hasher.write_u32(u32::from(cell.r) | u32::from(cell.g) << u16::BITS);
                    }
                }
                newly |= *hash == 0;
                // Never 0, which says not written.
                *hash = hasher.finish() | 1;
            }
        }
        if newly { self.written_revision = self.written_revision.wrapping_add(1); }
    }

    /// Takes no block as written: the land is to write every cell again, for another map or another land source, and
    /// those it hasn't yet hold what it wrote before.
    pub(crate) fn forget_writes(&mut self) {
        for hashes in &mut self.written { hashes.clear(); }
    }

    /// The land begins to write `map`, of `map_cells` cells: if it wrote another one, no block is taken as written
    /// (`forget_writes`). The page mappings stay, keyed by their page alone, and hold the other map's cells until
    /// written; past the new map's edge, where the land writes none, the atlas holds them as a fresh one would: a page
    /// wholly past it unmapped, and the cells of one it crosses unwritten (`clear_cells_outside_map`).
    pub(crate) fn begin_map(&mut self, map: u32, map_cells: UVec2) {
        if self.map == Some(map) && self.params.map_cells == map_cells { return; }
        if self.map != Some(map) { self.forget_writes(); }
        self.map = Some(map);
        self.params.map_cells = map_cells;
        let mapped: Vec<u32> = self.page_to_layer.iter().map(|&(_, layer)| layer).collect();
        for layer in mapped {
            let page = self.layer_to_page[layer as usize];
            if (page.as_uvec2() * self.params.page_texels).cmplt(map_cells).all() {
                self.clear_cells_outside_map(layer);
            } else {
                // Its layer keeps the cells, mirror and GPU alike, for the next page it takes.
                self.unmap_layer(layer);
                self.record_changed_cells(self.page_cells(page));
            }
        }
    }

    /// Takes the page of `layer` off the mappings and returns it.
    fn unmap_layer(&mut self, layer: u32) -> IVec2 {
        let page = self.layer_to_page[layer as usize];
        if let Ok(pos) = self.page_to_layer.binary_search_by_key(&page_key(page), |(p, _)| *p) {
            self.page_to_layer.remove(pos);
        }
        self.set_page_table(page, NO_LAYER);
        page
    }

    /// Sets the cells of `layer`'s page past the map's edge (`begin_map`) unwritten, as a fresh atlas holds them, in
    /// the mirror and, uploaded, on the GPU: a layer that held another page, or the page for a larger map, holds
    /// those cells in them. The land writes whole map blocks, and a map's size is whole blocks: the cells are whole
    /// blocks, none of them written since the layer took the page or the land began the map.
    fn clear_cells_outside_map(&mut self, layer: u32) {
        let page_texels = self.params.page_texels;
        let origin = self.layer_to_page[layer as usize].as_uvec2() * page_texels;
        let inside = self.params.map_cells.saturating_sub(origin).min(page_texels);
        if inside == page_texels { return; }
        // Without a mirror the layer holds no cell, on the GPU either.
        let Some(mirror) = self.cpu_mirror[layer as usize].as_mut() else { return; };
        // The cells east of the edge in the rows within it, and the rows south of it whole.
        let strips = [(UVec2::new(inside.x, 0), UVec2::new(page_texels.x - inside.x, inside.y)),
            (UVec2::new(0, inside.y), UVec2::new(page_texels.x, page_texels.y - inside.y))];
        let mut cleared = Vec::new();
        for (offset, size) in strips {
            let mut changed = false;
            for y in offset.y..offset.y + size.y {
                let start = (y * page_texels.x + offset.x) as usize;
                let row = &mut mirror[start..start + size.x as usize];
                if row.iter().any(|cell| *cell != UNWRITTEN_CELL) {
                    row.fill(UNWRITTEN_CELL);
                    changed = true;
                }
            }
            if changed { cleared.push((offset, size)); }
        }
        for (offset, size) in cleared {
            self.record_changed_cells(AtlasCells::from_origin_size(origin + offset, size));
            self.pending_dirty_write_count = self.pending_dirty_write_count.saturating_add(1);
            let regions = &mut self.dirty_regions[layer as usize];
            regions.push(LayerDirtyRegion::from_offset_size(offset, size));
            coalesce_dirty_regions(regions);
        }
    }

    /// The cells whose `read_cell` may have changed after `content_revision` was `revision`, so a consumer that read cells
    /// at that revision rebuilds only what read them; `None` when every cell may have changed (the log no longer
    /// reaches back to `revision`, or the mappings were cleared since).
    pub(crate) fn changed_cells_after(&self, revision: u64) -> Option<impl Iterator<Item = AtlasCells> + '_> {
        (revision >= self.changed_cells_since).then(|| self.changed_cells.iter()
            .skip_while(move |(changed, _)| *changed <= revision).map(|(_, cells)| *cells))
    }

    /// Bumps `content_revision` for a change of `cells`.
    fn record_changed_cells(&mut self, cells: AtlasCells) {
        self.content_revision = self.content_revision.wrapping_add(1);
        if self.changed_cells.len() == CHANGED_CELLS_LOG_CAPACITY {
            if let Some((dropped, _)) = self.changed_cells.pop_front() {
                self.changed_cells_since = dropped;
            }
        }
        self.changed_cells.push_back((self.content_revision, cells));
    }

    /// The world cells of `page`.
    fn page_cells(&self, page: IVec2) -> AtlasCells {
        AtlasCells::from_origin_size(page.as_uvec2() * self.params.page_texels, self.params.page_texels)
    }

    pub(crate) fn has_pending_uploads(&self) -> bool {
        self.pending_dirty_write_count != 0 || !self.extract_staging.is_empty()
    }

    pub fn new(params: AtlasParams, max_layers_limit: u32) -> Self {
        let max_layers = params.max_layers as usize;
        Self {
            params,
            page_to_layer: Vec::with_capacity(max_layers),
            layer_to_page: vec![IVec2::ZERO; max_layers],
            layer_access_tick: vec![0; max_layers],
            current_tick: 0,
            cpu_mirror: vec![None; max_layers],
            content_revision: 0,
            changed_cells: std::collections::VecDeque::new(),
            changed_cells_since: 0,
            written: vec![Vec::new(); max_layers],
            written_revision: 0,
            map: None,
            dirty_regions: vec![Vec::new(); max_layers],
            pending_dirty_write_count: 0,
            extract_staging: Vec::new(),
            extract_revision: 0,
            extract_image: None,
            requested_expansion: None,
            max_layers_limit,
            last_high_usage_instant: std::time::Instant::now(),
        }
    }

    /// Assigns or retrieves a physical layer index for a given logical world page.
    /// If no layers are free, it evicts the least recently used (LRU) page.
    /// Returns the layer index and the optionally evicted page coordinate.
    pub fn ensure_layer_for_page(&mut self, page: IVec2) -> (u32, Option<IVec2>) {
        self.current_tick += 1;
        let page_u64 = page_key(page);

        // If it's already in the cache, return it
        if let Ok(pos) = self
            .page_to_layer
            .binary_search_by_key(&page_u64, |(p, _)| *p)
        {
            let layer = self.page_to_layer[pos].1;
            self.layer_access_tick[layer as usize] = self.current_tick;
            return (layer, None);
        }

        // Need to allocate a new layer
        let mut evicted_page = None;
        let layer = if let Some(layer) = self.free_layer() {
            // Unused layer available
            layer
        } else {
            // All layers occupied — request expansion so the next frame has
            // more headroom, then evict the LRU page for this frame.
            if self.params.max_layers < self.max_layers_limit {
                let target = (self.params.max_layers * 2).min(self.max_layers_limit);
                if self.requested_expansion.is_none_or(|r| target > r) {
                    self.requested_expansion = Some(target);
                }
            }

            // Evict least recently used layer
            let (lru_layer, _) = self
                .layer_access_tick
                .iter()
                .enumerate()
                .min_by_key(|&(_, tick)| tick)
                .expect("At least one layer must exist");
            let lru_layer = lru_layer as u32;

            evicted_page = Some(self.unmap_layer(lru_layer));
            lru_layer
        };

        // Insert new entry and keep sorted
        let insert_pos = self
            .page_to_layer
            .binary_search_by_key(&page_u64, |(p, _)| *p)
            .unwrap_err();
        self.page_to_layer.insert(insert_pos, (page_u64, layer));
        // The layer still holds the evicted page's cells until the new page's are written.
        self.record_changed_cells(self.page_cells(page));
        if let Some(old_page) = evicted_page {
            self.record_changed_cells(self.page_cells(old_page));
        }
        self.written[layer as usize].clear();
        self.layer_to_page[layer as usize] = page;
        self.layer_access_tick[layer as usize] = self.current_tick;
        self.set_page_table(page, layer);
        // The land writes none of the page's cells past the map's edge, which the layer holds from its last page.
        self.clear_cells_outside_map(layer);

        // Track high utilisation for the shrink heuristic.
        let usage_ratio = self.page_to_layer.len() as f32 / self.params.max_layers.max(1) as f32;
        if usage_ratio > 0.75 {
            self.last_high_usage_instant = std::time::Instant::now();
        }

        (layer, evicted_page)
    }

    pub fn enqueue_rg16u_block(
        &mut self,
        layer: u32,
        offset: UVec2,
        size: UVec2,
        texels: &[Rg16u],
    ) {
        let page_width = self.params.page_texels.x;
        let layer_idx = layer as usize;

        if self.cpu_mirror[layer_idx].is_none() {
            self.cpu_mirror[layer_idx] = Some(vec![
                UNWRITTEN_CELL;
                (page_width * self.params.page_texels.y)
                    as usize
            ]);
        }
        let mirror = self.cpu_mirror[layer_idx].as_mut().unwrap();

        // Compare before writing: skip the GPU upload if the data is unchanged.
        // PendingTextureBake chunks re-enqueue every frame until all textures
        // are resident; without this check each re-enqueue marks the region
        // dirty and triggers a redundant write_texture to the GPU.
        let mut any_changed = false;
        for y in 0..size.y {
            let src_start = (y * size.x) as usize;
            let src_end = src_start + size.x as usize;
            let dst_start = ((offset.y + y) * page_width + offset.x) as usize;
            let dst_end = dst_start + size.x as usize;
            if mirror[dst_start..dst_end] != texels[src_start..src_end] {
                mirror[dst_start..dst_end].copy_from_slice(&texels[src_start..src_end]);
                any_changed = true;
            }
        }
        self.mark_written(layer_idx, offset, size, any_changed);

        if !any_changed {
            return;
        }
        let page = self.layer_to_page[layer_idx].as_uvec2();
        self.record_changed_cells(AtlasCells::from_origin_size(page * self.params.page_texels + offset, size));

        self.pending_dirty_write_count = self.pending_dirty_write_count.saturating_add(1);

        let regions = &mut self.dirty_regions[layer_idx];
        regions.push(LayerDirtyRegion::from_offset_size(offset, size));
        coalesce_dirty_regions(regions);
    }

    /// The lowest layer the atlas maps no page to, if any. `begin_map` can unmap any of them.
    fn free_layer(&self) -> Option<u32> {
        (0..self.params.max_layers).find(|layer| self.page_to_layer.iter().all(|&(_, mapped)| mapped != *layer))
    }

    /// Number of currently mapped pages.
    pub fn mapped_page_count(&self) -> u32 {
        self.page_to_layer.len() as u32
    }

    /// Clears all page ↔ layer associations and resets the LRU state.
    /// Called after the atlas GPU image is replaced so mappings are rebuilt
    /// by the mesh renderer.
    pub fn clear_all_mappings(&mut self) {
        self.content_revision = self.content_revision.wrapping_add(1);
        self.changed_cells.clear();
        self.changed_cells_since = self.content_revision;
        self.page_to_layer.clear();
        self.layer_to_page.fill(IVec2::ZERO);
        self.layer_access_tick.fill(0);
        self.current_tick = 0;
        self.params.page_to_layer = [bevy::math::UVec4::splat(NO_LAYER); PAGE_TABLE_VECTORS];
        self.cpu_mirror.fill(None);
        self.forget_writes();
        for regions in &mut self.dirty_regions {
            regions.clear();
        }
        self.pending_dirty_write_count = 0;
    }

    /// Applies a new layer count after the GPU image has been replaced.
    pub fn apply_resize(&mut self, new_max_layers: u32) {
        self.params.max_layers = new_max_layers;
        self.requested_expansion = None;

        let new_len = new_max_layers as usize;
        self.layer_to_page.resize(new_len, IVec2::ZERO);
        self.layer_access_tick.resize(new_len, 0);
        self.cpu_mirror.resize(new_len, None);
        self.written.resize_with(new_len, Vec::new);
        self.dirty_regions.resize_with(new_len, Vec::new);

        self.clear_all_mappings();
    }
}

use bevy::render::render_asset::RenderAssets;
use bevy::render::renderer::RenderQueue;
use bevy::render::texture::GpuImage;
use bevy::render::Extract;

/// Middle-man resource that holds uploaded data during the transition from Main world to Render world.
/// Pending writes and the latest CPU revision captured with their snapshot.
#[derive(Resource, Default)]
pub struct RenderAtlasUploads {
    pending: Vec<AtlasUpload>,
    revision: Option<u64>,
    image: Option<bevy::asset::AssetId<Image>>,
}

impl RenderAtlasUploads {
    fn capture(&mut self, atlas: &TileAtlas, image: bevy::asset::AssetId<Image>) {
        if self.image != Some(image) {
            // A resized atlas has new layers. Never send its predecessor's
            // rectangles to the replacement, including this frame's staging.
            self.pending.clear();
            self.revision = None;
            self.image = Some(image);
        }
        if atlas.extract_image != Some(image) { return; }
        // First stages the previous Update's writes. The current CPU revision
        // may already include newer writes that have not been staged yet.
        self.revision = Some(atlas.extract_revision);
        self.pending.extend_from_slice(&atlas.extract_staging);
    }
}

/// System that extracts pending uploads from the `TileAtlas` resource in the Main world
/// and moves them into the `RenderAtlasUploads` resource in the Render world.
pub fn sys_extract_atlas_uploads(
    tile_atlas: Extract<Res<TileAtlas>>,
    atlas_image: Extract<Res<TileAtlasImageHandle>>,
    mut render_uploads: ResMut<RenderAtlasUploads>,
    diagnostics: Res<crate::diagnostics::WorldmapCrossAppDiagnostics>,
) {
    let _trace_span = crate::tracy_span!("worldmap::atlas_extract_uploads");
    let _timer = crate::diagnostics::scoped_worldmap_cross_app_timer(
        &diagnostics,
        crate::diagnostics::WorldmapCrossAppTimedSystem::AtlasExtract,
    );
    render_uploads.capture(&tile_atlas, (**atlas_image).0.id());
}

pub fn sys_clear_atlas_uploads(
    mut tile_atlas: ResMut<TileAtlas>,
    atlas_image: Res<TileAtlasImageHandle>,
    telemetry: Res<LandUploadTelemetry>,
    diagnostics: Res<crate::diagnostics::WorldmapCrossAppDiagnostics>,
) {
    let _trace_span = crate::tracy_span!("worldmap::atlas_stage_uploads");
    let _timer = crate::diagnostics::scoped_worldmap_cross_app_timer(
        &diagnostics,
        crate::diagnostics::WorldmapCrossAppTimedSystem::AtlasStage,
    );

    tile_atlas.extract_revision = tile_atlas.content_revision;
    tile_atlas.extract_image = Some(atlas_image.0.id());
    let TileAtlas {
        params,
        cpu_mirror,
        dirty_regions,
        pending_dirty_write_count,
        extract_staging,
        ..
    } = &mut *tile_atlas;

    let mut extracted_uploads = std::mem::take(extract_staging);
    extracted_uploads.clear();

    let page_width = params.page_texels.x;
    let dirty_block_updates = *pending_dirty_write_count;
    let mut queued_bytes = 0u64;

    for (layer, regions) in dirty_regions.iter_mut().enumerate() {
        if regions.is_empty() {
            continue;
        }
        let layer = layer as u32;

        coalesce_dirty_regions(regions);

        let mirror = cpu_mirror[layer as usize].as_ref().unwrap();

        for region in regions.iter() {
            let width = region.max_x.saturating_sub(region.min_x);
            let height = region.max_y.saturating_sub(region.min_y);
            if width == 0 || height == 0 {
                continue;
            }

            let size_bytes = (width * height * 4) as usize;
            let mut data = Vec::with_capacity(size_bytes);

            for y in region.min_y..region.max_y {
                let start = (y * page_width + region.min_x) as usize;
                let end = start + width as usize;
                let row_slice: &[u8] = bytemuck::cast_slice(&mirror[start..end]);
                data.extend_from_slice(row_slice);
            }

            queued_bytes = queued_bytes.saturating_add(data.len() as u64);
            extracted_uploads.push(AtlasUpload {
                layer,
                offset: UVec2::new(region.min_x, region.min_y),
                size: UVec2::new(width, height),
                data,
            });
        }

        regions.clear();
    }

    *pending_dirty_write_count = 0;
    *extract_staging = extracted_uploads;
    telemetry.record_stage(
        dirty_block_updates,
        extract_staging.len() as u32,
        queued_bytes,
    );
}

/// System running in the Render world that drains `RenderAtlasUploads` and issues
/// `write_texture` commands to the GPU queue to update the metadata atlas.
pub fn sys_render_upload_tile_atlas(
    mut uploads: ResMut<RenderAtlasUploads>,
    atlas_handle: Res<TileAtlasImageHandle>,
    upload_budget: Res<LandUploadBudget>,
    telemetry: Res<LandUploadTelemetry>,
    diagnostics: Res<crate::diagnostics::WorldmapCrossAppDiagnostics>,
    gpu_images: Res<RenderAssets<GpuImage>>,
    render_queue: Res<RenderQueue>,
) {
    let _trace_span = crate::tracy_span!("worldmap::atlas_render_uploads");
    let _timer = crate::diagnostics::scoped_worldmap_cross_app_timer(
        &diagnostics,
        crate::diagnostics::WorldmapCrossAppTimedSystem::AtlasUpload,
    );

    let gpu_image = gpu_images.get(&atlas_handle.0)
        .filter(|_| uploads.image == Some(atlas_handle.0.id()));
    let Some(gpu_image) = gpu_image else {
        // Asset preparation may lag extraction. Retain the queued data and do
        // not publish its revision until every write can actually be issued.
        let bytes = uploads.pending.iter().map(|upload| upload.data.len() as u64).sum();
        telemetry.record_submit(0, 0, uploads.pending.len() as u32, bytes);
        return;
    };
    if uploads.pending.is_empty() {
        telemetry.record_submit(0, 0, 0, 0);
        if let Some(revision) = uploads.revision { telemetry.record_metadata_submission(revision); }
        return;
    }

    use bevy::render::render_resource::{Extent3d, Origin3d, TexelCopyBufferLayout, TexelCopyTextureInfo};

    // Apply explicit per-frame upload caps so metadata-atlas updates can spill over to
    // later frames instead of forcing a single large Queue pass after zoom-outs or teleports.
    //
    // We deliberately allow the first upload through even if it exceeds the byte limit.
    // That avoids deadlocking on a single large dirty region when the configured budget is
    // lower than the size of that region.
    let max_ops = upload_budget.effective_upload_max_ops_per_frame();
    let max_bytes = upload_budget.effective_upload_max_bytes_per_frame();
    let mut submitted_ops = 0usize;
    let mut submitted_bytes = 0usize;
    let mut submitted_uploads = 0usize;

    for upload in uploads.pending.iter() {
        let upload_bytes = upload.data.len();
        let ops_would_overflow = submitted_ops >= max_ops;
        let bytes_would_overflow = submitted_bytes.saturating_add(upload_bytes) > max_bytes;

        if submitted_uploads > 0 && (ops_would_overflow || bytes_would_overflow) {
            break;
        }

        let destination = TexelCopyTextureInfo {
            texture: &*gpu_image.texture,
            mip_level: 0,
            origin: Origin3d {
                x: upload.offset.x,
                y: upload.offset.y,
                z: upload.layer,
            },
            aspect: bevy::render::render_resource::TextureAspect::All,
        };

        let data_layout = TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(upload.size.x * 4),
            rows_per_image: Some(upload.size.y),
        };

        let extent = Extent3d {
            width: upload.size.x,
            height: upload.size.y,
            depth_or_array_layers: 1,
        };

        render_queue.write_texture(destination, &upload.data, data_layout, extent);

        submitted_ops += 1;
        submitted_bytes = submitted_bytes.saturating_add(upload_bytes);
        submitted_uploads += 1;
    }

    if submitted_uploads > 0 {
        uploads.pending.drain(0..submitted_uploads);
    }
    if uploads.pending.is_empty() {
        if let Some(revision) = uploads.revision { telemetry.record_metadata_submission(revision); }
    }

    let pending_bytes = uploads
        .pending
        .iter()
        .fold(0u64, |acc, upload| acc.saturating_add(upload.data.len() as u64));
    telemetry.record_submit(
        submitted_ops as u32,
        submitted_bytes as u64,
        uploads.pending.len() as u32,
        pending_bytes,
    );
}

#[cfg(test)]
mod upload_tests {
    use super::*;

    fn cells(min: (u32, u32), max: (u32, u32)) -> AtlasCells {
        AtlasCells::new(UVec2::new(min.0, min.1), UVec2::new(max.0, max.1))
    }

    fn changed_after(atlas: &TileAtlas, revision: u64) -> Option<Vec<AtlasCells>> {
        atlas.changed_cells_after(revision).map(Iterator::collect)
    }

    /// A cell keeps its land z, clamped to the atlas's range, beside the payload, the source mode, the flags and the
    /// wet flag.
    #[test]
    fn a_cell_keeps_its_land_z() {
        for z in LAND_ATLAS_Z_MIN..=LAND_ATLAS_Z_MAX {
            for (payload, source, flags, wet) in
                [(LAND_ATLAS_PAYLOAD_MASK, LAND_SOURCE_NODRAW, TERRAIN_FLAGS_MASK, true), (0, 0, 0, false)]
            {
                let cell = Rg16u::pack(payload, z, source as u16, wet, flags);
                assert_eq!(
                    (cell.land_z(), cell.payload(), cell.texture_source(), cell.terrain_flags(), cell.is_wet()),
                    (z, payload, source, flags, wet)
                );
            }
        }
        assert_eq!(LAND_ATLAS_Z_MIN, uocf::world_z::WORLD_Z_MIN);
        assert_eq!(LAND_ATLAS_Z_MAX, uocf::world_z::WORLD_Z_MAX);
        assert_eq!(Rg16u::pack(3, LAND_ATLAS_Z_MAX + 1, 0, false, 0).land_z(), LAND_ATLAS_Z_MAX);
        assert_eq!(Rg16u::pack(3, LAND_ATLAS_Z_MIN - 1, 0, false, 0).land_z(), LAND_ATLAS_Z_MIN);
    }

    /// A snapshot reads its cells as the atlas does, and holds no cell outside them.
    #[test]
    fn a_land_snapshot_reads_its_cells_as_the_atlas() {
        let mut atlas = TileAtlas::new(AtlasParams { page_texels: UVec2::splat(16), max_layers: 1, world_pages_x: 1,
            ..Default::default() }, 1);
        let (layer, _) = atlas.ensure_layer_for_page(IVec2::ZERO);
        let texels = (0..64).map(|z| Rg16u::pack(3, z - 32, 2, false, 0)).collect::<Vec<_>>();
        atlas.enqueue_rg16u_block(layer, UVec2::new(4, 4), UVec2::splat(8), &texels);
        let snapshot = LandSnapshot::new(&atlas, AtlasCells::new(UVec2::new(3, 5), UVec2::new(9, 20)));
        for y in 0..24 {
            for x in 0..16 {
                let inside = (3..=9).contains(&x) && (5..=20).contains(&y);
                let expected = if inside { atlas.read_cell(x, y) } else { None };
                assert_eq!(LandCells::read_cell(&snapshot, x, y), expected, "({x}, {y})");
            }
        }
    }

    /// The atlas fingerprints cells once their blocks were each written whole since their page took its layer, unchanged
    /// or not; a page that takes another's layer, cleared mappings, and the land beginning another map or forgetting its
    /// writes hold none until written again. The same cells hash the same wherever and whenever written, and a changed
    /// cell changes their fingerprint.
    #[test]
    fn the_atlas_fingerprints_the_cells_of_blocks_written_whole_since_their_page_took_its_layer() {
        const PAGE: u32 = 16;
        const BLOCK: u32 = WRITTEN_BLOCK_SIDE;
        const TILE: u16 = 3;
        const OTHER_TILE: u16 = 4;
        let mut atlas = TileAtlas::new(AtlasParams { page_texels: UVec2::splat(PAGE), max_layers: 1, world_pages_x: 2,
            ..Default::default() }, 1);
        let block = |x: u32, y: u32| AtlasCells::new(UVec2::new(x, y) * BLOCK, UVec2::new(x + 1, y + 1) * BLOCK - 1);
        let page = |x: u32| AtlasCells::new(UVec2::new(x * PAGE, 0), UVec2::new((x + 1) * PAGE - 1, PAGE - 1));
        let write = |atlas: &mut TileAtlas, layer, offset: UVec2, size: UVec2, tile: u16| {
            let texels = vec![Rg16u::pack(tile, 0, 2, false, 0); size.element_product() as usize];
            atlas.enqueue_rg16u_block(layer, offset, size, &texels);
        };
        let held = |atlas: &TileAtlas, cells| atlas.fingerprint(cells).is_some();
        assert!(!held(&atlas, block(0, 0)));
        let (layer, _) = atlas.ensure_layer_for_page(IVec2::ZERO);
        assert!(!held(&atlas, block(0, 0)));
        // A write of part of a block holds none of it.
        write(&mut atlas, layer, UVec2::ONE, UVec2::splat(BLOCK), TILE);
        assert!(!held(&atlas, block(0, 0)) && !held(&atlas, AtlasCells::new(UVec2::ONE, UVec2::ONE)));
        // A whole block's write, the same cells again, holds it.
        let revision = atlas.written_revision;
        write(&mut atlas, layer, UVec2::ZERO, UVec2::splat(BLOCK), TILE);
        assert_ne!(atlas.written_revision, revision);
        assert!(held(&atlas, block(0, 0)) && held(&atlas, AtlasCells::new(UVec2::ONE, UVec2::splat(BLOCK - 1))));
        assert!(!held(&atlas, AtlasCells::new(UVec2::ZERO, UVec2::new(BLOCK, 0))));
        let (revision, first) = (atlas.written_revision, atlas.fingerprint(block(0, 0)));
        write(&mut atlas, layer, UVec2::ZERO, UVec2::splat(BLOCK), TILE);
        assert_eq!((atlas.written_revision, atlas.fingerprint(block(0, 0))), (revision, first));
        write(&mut atlas, layer, UVec2::ZERO, UVec2::splat(PAGE), TILE);
        let whole = atlas.fingerprint(page(0));
        assert!(whole.is_some());
        // A write of part of a block held that changes a cell changes its fingerprint, and one back undoes it.
        write(&mut atlas, layer, UVec2::ONE, UVec2::ONE, OTHER_TILE);
        assert!(held(&atlas, block(0, 0)) && atlas.fingerprint(block(0, 0)) != first);
        write(&mut atlas, layer, UVec2::ONE, UVec2::ONE, TILE);
        assert_eq!(atlas.fingerprint(block(0, 0)), first);
        // A page of the map unmapped, and one that takes the layer: neither is held.
        assert!(!held(&atlas, AtlasCells::new(UVec2::new(PAGE, 0), UVec2::new(PAGE, 0))));
        let (other, _) = atlas.ensure_layer_for_page(IVec2::X);
        assert_eq!(other, layer);
        assert!(!held(&atlas, page(0)) && !held(&atlas, block(2, 0)));
        // The same cells in the other page hash the same.
        write(&mut atlas, layer, UVec2::ZERO, UVec2::splat(PAGE), TILE);
        assert_eq!(atlas.fingerprint(page(1)), whole);
        // The land beginning a map forgets its writes when it is another, as does another land source.
        atlas.begin_map(0, UVec2::MAX);
        assert!(!held(&atlas, block(2, 0)));
        write(&mut atlas, layer, UVec2::ZERO, UVec2::splat(PAGE), TILE);
        atlas.begin_map(0, UVec2::MAX);
        assert!(held(&atlas, block(2, 0)));
        atlas.forget_writes();
        assert!(!held(&atlas, block(2, 0)));
        write(&mut atlas, layer, UVec2::ZERO, UVec2::splat(PAGE), TILE);
        atlas.clear_all_mappings();
        assert!(!held(&atlas, block(2, 0)));
        let (layer, _) = atlas.ensure_layer_for_page(IVec2::X);
        assert!(!held(&atlas, block(2, 0)));
        // Written again as they were after the mappings were cleared, as after a resize, the cells hash as before.
        write(&mut atlas, layer, UVec2::ZERO, UVec2::splat(PAGE), TILE);
        assert_eq!(atlas.fingerprint(page(1)), whole);
    }

    #[test]
    fn the_atlas_names_the_cells_changed_since_a_revision() {
        let mut atlas = TileAtlas::new(AtlasParams { page_texels: UVec2::splat(16), max_layers: 1, world_pages_x: 4,
            ..Default::default() }, 1);
        let start = atlas.content_revision;
        // Mapping a page changes its cells: they read the layer's former contents until written.
        let (layer, _) = atlas.ensure_layer_for_page(IVec2::new(1, 0));
        assert_eq!(changed_after(&atlas, start), Some(vec![cells((16, 0), (31, 15))]));
        let mapped = atlas.content_revision;
        atlas.enqueue_rg16u_block(layer, UVec2::new(8, 0), UVec2::splat(8), &[Rg16u::pack(3, 0, 4, false, 0); 64]);
        assert_eq!(changed_after(&atlas, mapped), Some(vec![cells((24, 0), (31, 7))]));
        // An identical write changes nothing.
        let written = atlas.content_revision;
        atlas.enqueue_rg16u_block(layer, UVec2::new(8, 0), UVec2::splat(8), &[Rg16u::pack(3, 0, 4, false, 0); 64]);
        assert_eq!(changed_after(&atlas, written), Some(Vec::new()));
        assert_eq!(changed_after(&atlas, start).map(|changed| changed.len()), Some(2));
        // Evicting the page for another changes both.
        atlas.ensure_layer_for_page(IVec2::new(0, 1));
        assert_eq!(changed_after(&atlas, written), Some(vec![cells((0, 16), (15, 31)), cells((16, 0), (31, 15))]));
        // Cleared mappings change every cell, for whoever read before.
        let before_clear = atlas.content_revision;
        atlas.clear_all_mappings();
        assert_eq!(changed_after(&atlas, before_clear), None);
        assert_eq!(changed_after(&atlas, atlas.content_revision), Some(Vec::new()));
    }

    const EDGE_PAGE: u32 = 16;
    const EDGE_TILE: u16 = 3;
    const OTHER_EDGE_TILE: u16 = 4;

    /// An atlas of `EDGE_PAGE`-cell pages, `pages_x` a row of its page table, of `layers` layers up to `limit`.
    fn edge_atlas(pages_x: u32, layers: u32, limit: u32) -> TileAtlas {
        TileAtlas::new(AtlasParams { page_texels: UVec2::splat(EDGE_PAGE), max_layers: layers, world_pages_x: pages_x,
            ..Default::default() }, limit)
    }

    fn edge_cell(tile: u16) -> Rg16u {
        Rg16u::pack(tile, 0, LAND_SOURCE_EC_ATLAS as u16, false, 0)
    }

    /// Writes the cells of a map of `map` cells, a map block at a time, as the land does.
    fn write_map(atlas: &mut TileAtlas, map: UVec2, tile: u16) {
        let block = [edge_cell(tile); (WRITTEN_BLOCK_SIDE * WRITTEN_BLOCK_SIDE) as usize];
        for y in (0..map.y).step_by(WRITTEN_BLOCK_SIDE as usize) {
            for x in (0..map.x).step_by(WRITTEN_BLOCK_SIDE as usize) {
                let cell = UVec2::new(x, y);
                let (layer, _) = atlas.ensure_layer_for_page((cell / EDGE_PAGE).as_ivec2());
                atlas.enqueue_rg16u_block(layer, cell % EDGE_PAGE, UVec2::splat(WRITTEN_BLOCK_SIDE), &block);
            }
        }
    }

    /// Takes the atlas's writes as uploaded.
    fn upload(atlas: &mut TileAtlas) {
        atlas.dirty_regions.iter_mut().for_each(Vec::clear);
        atlas.pending_dirty_write_count = 0;
    }

    /// Whether the uploads waiting for `layer` hold its page's cell (`x`, `y`).
    fn uploads_cell(atlas: &TileAtlas, layer: u32, x: u32, y: u32) -> bool {
        let (x, y) = (x % EDGE_PAGE, y % EDGE_PAGE);
        atlas.dirty_regions[layer as usize].iter()
            .any(|region| (region.min_x..region.max_x).contains(&x) && (region.min_y..region.max_y).contains(&y))
    }

    /// A map smaller than the one the land wrote before reads past its edge as in a fresh atlas: the pages wholly past
    /// it unmapped, and the cells past it of the pages it crosses unwritten, uploaded and named as changed. Once the land
    /// wrote the map, every cell reads, and the map fingerprints, as in a fresh atlas.
    #[test]
    fn a_smaller_map_reads_past_its_edge_as_in_a_fresh_atlas() {
        const PAGES_X: u32 = 4;
        const LAYERS: u32 = 4;
        // Two pages square, then a page and a half wide and half a page high: whole map blocks.
        let large = UVec2::splat(2 * EDGE_PAGE);
        let small = UVec2::new(EDGE_PAGE + EDGE_PAGE / 2, EDGE_PAGE / 2);
        let mut atlas = edge_atlas(PAGES_X, LAYERS, LAYERS);
        atlas.begin_map(0, large);
        write_map(&mut atlas, large, EDGE_TILE);
        upload(&mut atlas);
        let before = atlas.content_revision;
        atlas.begin_map(1, small);
        // The pages of the second row lie wholly past the edge.
        assert_eq!(atlas.mapped_page_count(), 2);
        let past = |x: u32, y: u32| x >= small.x || y >= small.y;
        let changed = changed_after(&atlas, before).expect("the change log reaches back");
        for y in 0..large.y {
            for x in 0..large.x {
                let read = atlas.read_cell(x, y);
                if y >= EDGE_PAGE {
                    assert_eq!(read, None, "({x}, {y})");
                } else if past(x, y) {
                    assert_eq!(read, Some(UNWRITTEN_CELL), "({x}, {y})");
                    let layer = atlas.layer_of(x, y).unwrap();
                    assert!(uploads_cell(&atlas, layer, x, y), "({x}, {y}) uploaded");
                } else {
                    // The other map's cell, until the land writes this one's.
                    assert_eq!(read, Some(edge_cell(EDGE_TILE)), "({x}, {y})");
                }
                if past(x, y) {
                    let cell = AtlasCells::new(UVec2::new(x, y), UVec2::new(x, y));
                    assert!(changed.iter().any(|cells| cells.intersects(&cell)), "({x}, {y}) changed");
                }
            }
        }
        assert!(atlas.has_pending_uploads());
        write_map(&mut atlas, small, OTHER_EDGE_TILE);
        let mut fresh = edge_atlas(PAGES_X, LAYERS, LAYERS);
        fresh.begin_map(1, small);
        write_map(&mut fresh, small, OTHER_EDGE_TILE);
        for y in 0..PAGES_X * EDGE_PAGE {
            for x in 0..PAGES_X * EDGE_PAGE {
                assert_eq!(atlas.read_cell(x, y), fresh.read_cell(x, y), "({x}, {y})");
            }
        }
        let map = AtlasCells::new(UVec2::ZERO, small - UVec2::ONE);
        assert!(atlas.fingerprint(map).is_some());
        assert_eq!(atlas.fingerprint(map), fresh.fingerprint(map));
        // The same map again changes nothing.
        let (revision, pending) = (atlas.content_revision, atlas.pending_dirty_write_count);
        atlas.begin_map(1, small);
        assert_eq!((atlas.content_revision, atlas.pending_dirty_write_count), (revision, pending));
    }

    /// A page crossing the map's edge that takes another page's layer holds none of that page's cells past the edge:
    /// they read unwritten, uploaded, as in a fresh layer; those within it hold the other page's cells until written.
    #[test]
    fn a_page_crossing_the_map_edge_holds_nothing_past_it_in_a_taken_layer() {
        let map = UVec2::new(EDGE_PAGE + EDGE_PAGE / 2, EDGE_PAGE);
        let mut atlas = edge_atlas(2, 1, 1);
        atlas.begin_map(0, map);
        let (layer, _) = atlas.ensure_layer_for_page(IVec2::ZERO);
        let page = vec![edge_cell(EDGE_TILE); (EDGE_PAGE * EDGE_PAGE) as usize];
        atlas.enqueue_rg16u_block(layer, UVec2::ZERO, UVec2::splat(EDGE_PAGE), &page);
        upload(&mut atlas);
        assert_eq!(atlas.ensure_layer_for_page(IVec2::X), (layer, Some(IVec2::ZERO)));
        for y in 0..EDGE_PAGE {
            for x in EDGE_PAGE..2 * EDGE_PAGE {
                if x >= map.x {
                    assert_eq!(atlas.read_cell(x, y), Some(UNWRITTEN_CELL), "({x}, {y})");
                    assert!(uploads_cell(&atlas, layer, x, y), "({x}, {y}) uploaded");
                } else {
                    assert_eq!(atlas.read_cell(x, y), Some(edge_cell(EDGE_TILE)), "({x}, {y})");
                }
            }
        }
    }

    /// The layers of the pages a smaller map unmapped are taken before any page is evicted.
    #[test]
    fn layers_a_smaller_map_freed_are_taken_before_any_page_is_evicted() {
        const LAYERS: u32 = 2;
        let mut atlas = edge_atlas(2, LAYERS, 2 * LAYERS);
        atlas.begin_map(0, UVec2::splat(2 * EDGE_PAGE));
        let (first, _) = atlas.ensure_layer_for_page(IVec2::ZERO);
        let (second, _) = atlas.ensure_layer_for_page(IVec2::X);
        atlas.begin_map(1, UVec2::new(EDGE_PAGE, 2 * EDGE_PAGE));
        assert_eq!(atlas.ensure_layer_for_page(IVec2::Y), (second, None));
        assert_eq!(atlas.ensure_layer_for_page(IVec2::ZERO), (first, None));
        assert_eq!(atlas.requested_expansion, None);
    }

    /// The page table has no entry for a page past its row, whose entry would be the next row's first page's, nor
    /// past its last entry: their cells read none, and no other page's cells read theirs.
    #[test]
    fn the_page_table_has_no_entry_for_a_page_past_its_row_or_its_end() {
        const PAGES_X: u32 = 2;
        let mut atlas = edge_atlas(PAGES_X, 2, 2);
        for page in [UVec2::new(PAGES_X, 0), UVec2::new(0, PAGE_TABLE_ENTRIES / PAGES_X)] {
            let (layer, _) = atlas.ensure_layer_for_page(page.as_ivec2());
            atlas.enqueue_rg16u_block(layer, UVec2::ZERO, UVec2::ONE, &[edge_cell(EDGE_TILE)]);
            assert_eq!(atlas.read_cell(page.x * EDGE_PAGE, page.y * EDGE_PAGE), None, "{page}");
        }
        assert_eq!(atlas.read_cell(0, EDGE_PAGE), None);
        assert!(atlas.params.page_to_layer.iter().all(|entries| *entries == UVec4::splat(NO_LAYER)));
    }

    #[test]
    fn a_reader_behind_the_change_log_takes_every_cell_as_changed() {
        let mut atlas = TileAtlas::new(AtlasParams { page_texels: UVec2::splat(16), max_layers: 1, world_pages_x: 1,
            ..Default::default() }, 1);
        let (layer, _) = atlas.ensure_layer_for_page(IVec2::ZERO);
        let start = atlas.content_revision;
        for value in 0..=CHANGED_CELLS_LOG_CAPACITY as u16 {
            atlas.enqueue_rg16u_block(layer, UVec2::ZERO, UVec2::ONE, &[Rg16u { r: value + 1, g: 0 }]);
        }
        assert_eq!(changed_after(&atlas, start), None);
        assert_eq!(changed_after(&atlas, atlas.content_revision - 1), Some(vec![cells((0, 0), (0, 0))]));
    }

    #[test]
    fn uploads_follow_the_staged_revision_and_never_cross_image_generations() {
        let first = bevy::asset::AssetId::Uuid { uuid: bevy::asset::uuid::Uuid::from_u128(1) };
        let second = bevy::asset::AssetId::Uuid { uuid: bevy::asset::uuid::Uuid::from_u128(2) };
        let mut atlas = TileAtlas::new(AtlasParams::default(), 1);
        let upload = |value| AtlasUpload { layer: 0, offset: UVec2::ZERO, size: UVec2::ONE, data: vec![value; 4] };
        atlas.extract_image = Some(first);
        atlas.extract_revision = 3;
        atlas.content_revision = 4; // A newer Update has not reached staging.
        atlas.extract_staging.push(upload(3));
        let mut uploads = RenderAtlasUploads::default();
        uploads.capture(&atlas, first);
        assert_eq!(uploads.revision, Some(3));
        atlas.extract_revision = 4;
        atlas.extract_staging = vec![upload(4)];
        uploads.capture(&atlas, first);
        assert_eq!(uploads.revision, Some(4));
        assert_eq!(uploads.pending.len(), 2); // Keep the earlier budget backlog.
        uploads.capture(&atlas, second); // Resize between First and extraction.
        assert!(uploads.pending.is_empty());
        assert_eq!(uploads.revision, None);
        atlas.extract_image = Some(second);
        atlas.extract_revision = 5;
        atlas.extract_staging = vec![upload(5)];
        uploads.capture(&atlas, second);
        assert_eq!(uploads.revision, Some(5));
        assert_eq!(uploads.pending.len(), 1);
        assert_eq!(uploads.pending[0].data, vec![5; 4]);
    }
}

#[cfg(test)]
mod black_land_tests {
    use super::*;

    /// The cave mouth's black opening and the void never blend; the dirt and rock beside them, and the white-texmap
    /// void id 1, do.
    #[test]
    fn only_black_land_never_blends() {
        const MOUTH_ROCK_HOLE: u32 = 0x1DB;
        const MOUTH_BLACK: u32 = 0x1AE;
        const MOUTH_ROCK: u32 = 0x1DA;
        const DIRT: u32 = 0x72;
        const WHITE_VOID: u32 = 1;
        for id in [MOUTH_ROCK_HOLE, MOUTH_BLACK, uocf::classic::maps::world::VOID_LAND_ID as u32] {
            assert!(is_black_land(id), "{id:#x}");
        }
        for id in [MOUTH_ROCK, DIRT, WHITE_VOID, LAND_NODRAW_ID] {
            assert!(!is_black_land(id), "{id:#x}");
        }
    }

    /// The cave exit frames are not black land: drawn from any source, they blend outside the player's cave.
    #[test]
    fn cave_exit_frames_are_not_black_land() {
        const MINOC_MOUTH_FRAMES: [u32; 2] = [0x1D3, 0x1DA];
        const CAVE_EXITS: [u32; 2] = [0x7EC, 0x839];
        const NO_NAME_FRAMES: [u32; 2] = [0x8C1, 0x8C6];
        const MOUTH_ROCK_HOLE: u32 = 0x1DB;
        const MOUTH_DIRT: u32 = 0x74;
        const ROCK: u32 = 0x22C;
        const BEFORE_FRAMES: u32 = 0x1D2;
        for id in MINOC_MOUTH_FRAMES.into_iter().chain(CAVE_EXITS).chain(NO_NAME_FRAMES) {
            assert!(is_cave_exit_frame(id) && !is_black_land(id), "{id:#x}");
        }
        for id in [MOUTH_ROCK_HOLE, MOUTH_DIRT, ROCK, BEFORE_FRAMES, LAND_NODRAW_ID] {
            assert!(!is_cave_exit_frame(id), "{id:#x}");
        }
    }

    /// A black Enhanced or Kingdom Reborn cave exit frame never blends on the player's cave's mouth only; the frame
    /// drawn from its Classic texmap, and the land beside it there, blend; black land never blends anywhere.
    #[test]
    fn cave_exit_frames_never_blend_only_on_the_player_caves_mouth() {
        const LIQUID: u16 = TERRAIN_SHADER_FLAG_REVIEWED_LIQUID;
        const MOUTH: u16 = TERRAIN_SHADER_FLAG_PLAYER_CAVE;
        const NEVER: u16 = TERRAIN_SHADER_FLAG_NEVER_BLENDS;
        assert_eq!(cell_terrain_flags(0, true, true), MOUTH | NEVER);
        assert_eq!(cell_terrain_flags(0, true, false), 0);
        assert_eq!(cell_terrain_flags(0, false, true), MOUTH);
        assert_eq!(cell_terrain_flags(LIQUID, false, false), LIQUID);
        assert_eq!(cell_terrain_flags(NEVER, false, false), NEVER);
        assert_eq!(cell_terrain_flags(NEVER, false, true), NEVER | MOUTH);
    }
}

#[cfg(test)]
mod page_walk_gpu_tests {
    use super::*;
    use crate::render::assets::land::texture_array::{TILE_ATLAS_PAGE_TEXELS, TILE_ATLAS_WORLD_PAGES_X};
    use crate::util_lib::wesl_compute::run_wesl_compute;

    const LAYERS: u32 = 4;
    /// The input's first vector holds the parameters, the page table follows, then the tiles.
    const TABLE_FIRST: usize = 1;
    const TILES_FIRST: usize = TABLE_FIRST + PAGE_TABLE_VECTORS;
    /// A layer the result names none with.
    const NONE: f32 = -1.0;
    const LAND_BINDINGS_ATLAS: &str = "@group(3) @binding(104) var<uniform> ATLAS:";

    /// The land shaders' page walk (land/atlas.wesl atlas_tile_texel) finds the layer `TileAtlas::layer_of` finds, at
    /// the same texel: none west or north of the page table, east of its row, whose entries past the row's end would be
    /// the next row's first pages', nor south of its last row.
    #[test]
    #[ignore = "requires a Vulkan adapter; run explicitly for land atlas changes"]
    fn gpu_the_page_walk_finds_the_layers_the_atlas_maps() {
        let page = TILE_ATLAS_PAGE_TEXELS as i32;
        let pages_x = TILE_ATLAS_WORLD_PAGES_X as i32;
        let rows = (PAGE_TABLE_ENTRIES / TILE_ATLAS_WORLD_PAGES_X) as i32;
        let mut atlas = TileAtlas::new(AtlasParams { page_texels: UVec2::splat(TILE_ATLAS_PAGE_TEXELS),
            tiles_per_page: UVec2::splat(TILE_ATLAS_PAGE_TEXELS), max_layers: LAYERS,
            world_pages_x: TILE_ATLAS_WORLD_PAGES_X, ..Default::default() }, LAYERS);
        // The first page, the second row's first, the first row's last and the table's last.
        for mapped in [IVec2::ZERO, IVec2::Y, IVec2::new(pages_x - 1, 0), IVec2::new(pages_x - 1, rows - 1)] {
            atlas.ensure_layer_for_page(mapped);
        }
        let east = pages_x * page;
        let inside = [IVec2::ZERO, IVec2::splat(page - 1), IVec2::new(100, page + 5), IVec2::new(east - page + 7, 3),
            IVec2::new(east - 1, 0), IVec2::splat(rows * page - 1)];
        // East of the row, whose entries are the next row's: the second row's first page and the table's last.
        let east_of_row = [IVec2::new(east, 0), IVec2::new(east + 5, page - 1),
            IVec2::new(2 * east - 1, (rows - 2) * page)];
        let outside = [IVec2::new(-1, 0), IVec2::new(0, -1), IVec2::new(-east, 0), IVec2::new(0, rows * page)];
        let tiles: Vec<IVec2> = inside.into_iter().chain(east_of_row).chain(outside).collect();
        let mut inputs = vec![[TILE_ATLAS_PAGE_TEXELS as f32, TILE_ATLAS_WORLD_PAGES_X as f32, LAYERS as f32, 0.0]];
        inputs.extend(atlas.params.page_to_layer.iter()
            .map(|entries| entries.to_array().map(|layer| if layer == NO_LAYER { NONE } else { layer as f32 })));
        inputs.extend(tiles.iter().map(|tile| [tile.x as f32, tile.y as f32, 0.0, 0.0]));
        let land_bindings = include_str!("../../../assets/shaders/world/land/land_bindings.wesl");
        assert!(land_bindings.contains(LAND_BINDINGS_ATLAS));
        let land_bindings = land_bindings.replace(LAND_BINDINGS_ATLAS, "var<private> ATLAS:");
        let texels = run_wesl_compute(&[
            (include_str!("../../../assets/shaders/world/land/atlas.wesl"), "shaders/world/land/atlas.wesl"),
            (land_bindings.as_str(), "shaders/world/land/land_bindings.wesl"),
            (include_str!("../../../assets/shaders/world/common_bindings.wesl"), "shaders/world/common_bindings.wesl"),
            (include_str!("../../../assets/shaders/world/uo_coords.wesl"), "shaders/world/uo_coords.wesl"),
        ], &format!(r#"
import package::shaders::world::land::atlas::atlas_tile_texel;
import package::shaders::world::land::land_bindings::ATLAS;
@group(0) @binding(0) var<storage, read> cases: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read_write> result: array<vec4<f32>>;
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) index: vec3<u32>) {{
    let params = cases[0];
    ATLAS.page_texels = vec2<u32>(u32(params.x));
    ATLAS.tiles_per_page = ATLAS.page_texels;
    ATLAS.world_pages_x = u32(params.y);
    ATLAS.max_layers = u32(params.z);
    for (var vector = 0u; vector < {vectors}u; vector++) {{
        let layers = cases[{table_first}u + vector];
        ATLAS.page_to_layer[vector] = select(vec4<u32>(max(layers, vec4<f32>(0.0))), vec4<u32>({no_layer}u),
            layers < vec4<f32>(0.0));
    }}
    let tile = vec2<i32>(cases[{tiles_first}u + index.x].xy);
    let texel = atlas_tile_texel(tile.x, tile.y);
    result[index.x] = vec4<f32>(vec2<f32>(texel.xy), select(f32(texel.z), {none:?}, texel.z == {no_layer}u), 0.0);
}}
"#, vectors = PAGE_TABLE_VECTORS, table_first = TABLE_FIRST, tiles_first = TILES_FIRST, no_layer = NO_LAYER,
            none = NONE), &inputs, tiles.len(), tiles.len());
        for (tile, texel) in tiles.iter().zip(&texels) {
            let layer = tile.cmpge(IVec2::ZERO).all().then(|| atlas.layer_of(tile.x as u32, tile.y as u32)).flatten();
            let expected = match layer {
                Some(layer) => [(tile.x % page) as f32, (tile.y % page) as f32, layer as f32, 0.0],
                None => [0.0, 0.0, NONE, 0.0],
            };
            assert_eq!(*texel, expected, "tile {tile}");
        }
        // The tiles east of the row hold no layer although the pages whose entries they would read hold one.
        for tile in east_of_row {
            let next_row = tile + IVec2::new(-east, page);
            assert!(atlas.layer_of(next_row.x as u32, next_row.y as u32).is_some(), "tile {tile}");
        }
    }
}
