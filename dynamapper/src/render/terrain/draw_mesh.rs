#![allow(unused_parens, unused)]

use super::DrawLandChunkMeshPlugin;
use crate::prelude::*;
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::NoAutoAabb;
use bevy::{
    asset::RenderAssetUsages,
    //camera::visibility::NoFrustumCulling,
    ecs::system::SystemParam,
    mesh::{Indices, MeshVertexAttribute},
    pbr::{ExtendedMaterial, MaterialExtension},
    prelude::*,
    render::render_resource::{AsBindGroup, PrimitiveTopology, ShaderType},
    shader::ShaderRef,
};
use bytemuck::Zeroable;
use std::sync::Arc;
use std::time::Instant;
use uocf::classic::{
    land_texture::LandTextureSize,
    map::{MapBlock, MapBlockRelPos},
};

use super::chunk_loader;

use super::{
    mesh_material::*, LCMesh, LandUploadBudget, CHUNK_STORAGE_BLOCKS_DIM,
    MAP_STORAGE_BLOCK_TILE_DIM, MAP_STORAGE_BLOCK_TILE_TOTAL, TILE_NUM_PER_CHUNK_DIM,
};
use crate::world::maps::{MapPlane, MapPlaneMetadata};
use crate::{
    content::{MapPlanesRes, TexMap2DRes, TileMetaPackageRes},
    render::scene::SceneStateData,
    world::player::Player,
    world::maps::WorldGeoData,
    render::view::camera::PlayerCamera,
    render::assets::land::cache::*,
    render::assets::land::routing::land_id_of_row,
    prelude::*,
};

// ---- Shared Mesh Resource and Setup ----
//
// Design rationale — Two-Level Mesh Selection (Scale + LOD)
// =========================================================
//
// The terrain renderer uses a two-level dispatch for choosing the mesh
// assigned to each chunk entity:
//
//   1. **Chunk Scale** (`scale_from_zoom` → `mesh_for_scale`):  From zoom 5,
//      several 32×32-tile chunks are merged into a single "super-chunk"
//      entity (64×64, 128×128, ... up to 1024×1024 tiles).  Each wide mesh keeps
//      the same 33×33 grid (1089 vertices) but increases the step between
//      samples so the mesh covers a larger world area.  This is the *primary*
//      mechanism for reducing draw-call and entity pressure as the camera zooms out.
//
//   2. **LOD within Scale=1** (`lod_from_zoom` → `mesh_for_lod`):  When scale
//      is 1 (zoom < 5), the standard 32×32-tile chunk uses one of two detail
//      levels: High (step 1, 1089 verts) below zoom 4, Medium (step 2, 289 verts)
//      from zoom 4. A third, Low (step 4 from zoom 10), was removed on 2026-12-09:
//      scale 1 ends at zoom 5, so no chunk ever drew it.
//      `sys_update_existing_chunk_mesh_lod` live-swaps the `Mesh3d` handle on
//      every existing entity whose handle is not the zoom's LOD — no geometry
//      rebuild, just a handle reassignment.  It runs in every frame whose zoom
//      changed, before the frame's new chunks are built, and checks every chunk
//      on every run, so no chunk keeps the LOD of the views before.
//
// Analysis:
//
//   For real-time interactive rendering, the LOD variation at scale=1 saves
//   negligible GPU work, since modern GPUs process millions of vertices per
//   millisecond: the land's cost is its pixels.
//
//   Offline exports choose their chunk scale from the zoom as the view does
//   (scene.rs), so a far export draws wide chunks too.  The pre-built mesh
//   assets cost trivial VRAM (7 meshes, ≤ 1089 verts each), so the complexity
//   cost is purely code-side.
//
//   Wide meshes (scale ≥ 2) are always 1089 verts because at those zoom levels
//   the world area already guarantees low screen-space density.  LOD swaps
//   only reassign the scale-1 chunks whose handle differs (after a zoom
//   boundary crossing of `lod_from_zoom`, or a chunk built from the LOD before
//   it); the rest of a run is one comparison per chunk, in the frames whose
//   zoom changed only, so the per-frame overhead is near-zero and an idle
//   frame runs nothing.
//

#[derive(Resource, Clone)]
pub struct LandMeshHandles {
    /// 32×32 tile mesh (step=1, 1089 verts) for zoom < 4.
    pub high: Handle<Mesh>,
    /// 32×32 tile mesh (step=2, 289 verts) for zoom 4–5.
    pub medium: Handle<Mesh>,
    /// 64×64 tile mesh (step=2, 1089 verts), scale 2, for zoom 5–10.
    pub wide16: Handle<Mesh>,
    /// 128×128 tile mesh (step=4, 1089 verts), scale 4, for zoom 10–20.
    pub wide32: Handle<Mesh>,
    /// 256×256 tile mesh (step=8, 1089 verts), scale 8, for zoom 20–35.
    pub wide64: Handle<Mesh>,
    /// 512×512 tile mesh (step=16, 1089 verts), scale 16, for zoom 35–50.
    pub wide128: Handle<Mesh>,
    /// 1024×1024 tile mesh (step=32, 1089 verts), scale 32, for zoom ≥ 50.
    pub wide256: Handle<Mesh>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LandMeshLod {
    #[default]
    High,
    Medium,
}

impl LandMeshHandles {
    /// The actual assigned mesh decides cursor topology, including delayed LOD
    /// swaps. Keep these dimensions paired with setup_base_mesh::setup_land_mesh.
    pub(crate) fn grid(&self, mesh: &Mesh3d) -> Option<(u32, u32)> {
        [(&self.high, 32, 1), (&self.medium, 32, 2),
            (&self.wide16, 64, 2), (&self.wide32, 128, 4), (&self.wide64, 256, 8),
            (&self.wide128, 512, 16), (&self.wide256, 1024, 32)]
            .into_iter().find(|(handle, _, _)| handle.id() == mesh.0.id()).map(|(_, span, step)| (span, step))
    }
}

/// Automatic LOD selection based on camera zoom level.
/// At higher zoom (more zoomed out), fewer vertices are needed because each
/// chunk covers fewer screen pixels.
///
/// Only effective at scale=1 (zoom < 5, `scale_from_zoom`).  For real-time
/// interactive use the vertex savings are negligible.
fn lod_from_zoom(zoom: f32) -> LandMeshLod {
    if zoom >= MEDIUM_LOD_MIN_ZOOM {
        LandMeshLod::Medium // 289 verts, step=2
    } else {
        LandMeshLod::High // 1089 verts, step=1  — full detail up close
    }
}

/// The zoom from which a scale-1 chunk draws the Medium LOD (`lod_from_zoom`).
const MEDIUM_LOD_MIN_ZOOM: f32 = 4.0;

fn mesh_for_lod(handles: &LandMeshHandles, lod: LandMeshLod) -> Handle<Mesh> {
    match lod {
        LandMeshLod::High => handles.high.clone(),
        LandMeshLod::Medium => handles.medium.clone(),
    }
}

/// Active chunk scale: how many 32×32-tile chunks each entity covers per dimension.
/// 1 = standard (32×32 tiles), 2 = wide (64×64), 4 = extra-wide (128×128), 8 = ultra (256×256), up to 32 (1024×1024).
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunkScale(pub u32);
impl Default for ChunkScale {
    fn default() -> Self {
        Self(1)
    }
}

/// Choose chunk scale from zoom level.  Higher zoom → larger chunks → fewer entities.
///  - zoom <  5  → scale 1  (standard 32×32,     entity count ×1)
///  - zoom 5–10  → scale 2  (wide 64×64,         entity count ÷4)
///  - zoom 10–20 → scale 4  (extra-wide 128×128, entity count ÷16)
///  - zoom 20–35 → scale 8  (ultra 256×256,      entity count ÷64)
///  - zoom 35–50 → scale 16 (huge 512×512,       entity count ÷256)
///  - zoom ≥ 50  → scale 32 (massive 1024×1024,  entity count ÷1024)
pub fn scale_from_zoom(zoom: f32) -> u32 {
    if zoom >= 50.0 {
        32
    } else if zoom >= 35.0 {
        16
    } else if zoom >= 20.0 {
        8
    } else if zoom >= 10.0 {
        4
    } else if zoom >= 5.0 {
        2
    } else {
        1
    }
}

/// Select the correct mesh handle for a given chunk scale and LOD.
///
/// Top-level dispatch: wide meshes for scale ≥ 2 (the same 1089 verts covering a
/// larger world area), or LOD-variable meshes for scale=1.  See the block
/// comment above `LandMeshHandles` for the full design rationale.
fn mesh_for_scale(handles: &LandMeshHandles, scale: u32, lod: LandMeshLod) -> Handle<Mesh> {
    match scale {
        32 => handles.wide256.clone(),
        16 => handles.wide128.clone(),
        8 => handles.wide64.clone(),
        4 => handles.wide32.clone(),
        2 => handles.wide16.clone(),
        _ => mesh_for_lod(handles, lod),
    }
}

/// The mesh a land chunk of `scale` is built with at `zoom`: its scale's wide mesh, or at scale 1 the zoom's LOD, read
/// from the zoom of the frame that builds it, never from a value kept since an earlier frame.
fn chunk_mesh(handles: &LandMeshHandles, scale: u32, zoom: f32) -> Handle<Mesh> {
    mesh_for_scale(handles, scale, lod_from_zoom(zoom))
}

/// The mesh every land chunk draws once the view at `zoom` has settled: the wide mesh of the zoom's chunk scale, or
/// at scale 1 the zoom's LOD. A chunk with another mesh is left from the views before, until the scale handoff
/// despawns it or the LOD swap re-meshes it.
pub(crate) fn settled_land_mesh(handles: &LandMeshHandles, zoom: f32) -> AssetId<Mesh> {
    chunk_mesh(handles, scale_from_zoom(zoom), zoom).id()
}

use crate::render::assets::tile_atlas::{
    Rg16u, TileAtlas, TERRAIN_SHADER_FLAG_NEVER_BLENDS, TERRAIN_SHADER_FLAG_REVIEWED_LIQUID, cell_terrain_flags,
    is_black_land, is_cave_exit_frame,
};

#[derive(Component)]
pub struct PendingTextureBake;

#[derive(Resource)]
pub struct SharedLandMaterial(pub Handle<LandCustomMeshMaterial>);

#[derive(Resource)]
pub struct LandMeshScratch {
    blocks_to_draw: Vec<MapBlockRelPos>,
    block_seen_bits: Vec<u64>,
    /// Fixed-size bitset (8 KB) — one bit per possible tile ID.
    missing_tile_bits: [u64; LandTextureCache::TILE_BITSET_SIZE],
    ids: Vec<u16>,
    texture_lookup_cache: Vec<u32>,
    land_shader_flags_cache: Vec<u16>,
    /// By lookup row: whether it draws a cave exit frame, from any source (tile_atlas.rs `cell_terrain_flags`).
    cave_exit_frame_rows: Vec<bool>,
    /// Reusable bitmask for deduplicating uncached block coordinates.
    dedup_bits: Vec<u64>,
}
impl Default for LandMeshScratch {
    fn default() -> Self {
        Self {
            blocks_to_draw: Vec::new(),
            block_seen_bits: Vec::new(),
            missing_tile_bits: [0u64; LandTextureCache::TILE_BITSET_SIZE],
            ids: Vec::new(),
            texture_lookup_cache: vec![u32::MAX; LandTextureCache::MAX_TILE_ID],
            land_shader_flags_cache: vec![0; LandTextureCache::MAX_TILE_ID],
            cave_exit_frame_rows: vec![false; LandTextureCache::MAX_TILE_ID],
            dedup_bits: Vec::new(),
        }
    }
}

/// When the LOD swap runs (`sys_update_existing_chunk_mesh_lod`): in game, in the frames whose zoom changed, and in
/// the first frame in game. The zoom's change is read only in game (`and_then`), so a zoom written before, as the
/// settings' at startup, still counts. An idle frame runs nothing.
pub(super) fn lod_swap_due() -> impl SystemCondition<()> {
    in_state(AppState::InGame).and_then(resource_changed::<crate::render::view::camera::RenderZoom>)
}

/// Gives every scale-1 land chunk the mesh of the zoom's LOD, in the frame the zoom changes, before the chunks of the
/// frame are built (terrain.rs). Every run checks every chunk, not only the runs that change the LOD: a chunk built
/// from the LOD before a change, or while a wide scale was in force, kept it until the next change, so the LOD drawn
/// depended on the views before (up to 10 % of a harness capture, and coarse land at zoom 1; 2026-12-08). The chunk
/// scale in force does not gate it: a scale-1 chunk kept through a handoff to a wide scale takes the zoom's LOD too,
/// so the swap's result depends on the zoom alone and a change of the zoom is its only trigger.
pub fn sys_update_existing_chunk_mesh_lod(
    render_zoom: Res<crate::render::view::camera::RenderZoom>,
    land_mesh_handles_r: Res<LandMeshHandles>,
    // The LOD of the last run, for the log only: every chunk is built and swapped from the zoom itself.
    mut current_lod: Local<LandMeshLod>,
    mut chunk_mesh_q: Query<(&LCMesh, &mut Mesh3d)>,
) {
    let next_lod = lod_from_zoom(render_zoom.0);
    if *current_lod != next_lod {
        log_system_add_update::<DrawLandChunkMeshPlugin>(fname!());

        console_logger::one(
            LogSev::Debug,
            LogAbout::RenderWorldLand,
            &format!(
                "Land mesh LOD changed: {:?} -> {:?} (zoom={:.2})",
                *current_lod, next_lod, render_zoom.0
            ),
        );
        *current_lod = next_lod;
    }

    // Only a chunk with another handle is written, so an unchanged chunk keeps its Mesh3d unchanged (the cave mouth
    // veil follows Changed<Mesh3d>).
    let next_mesh = mesh_for_lod(&land_mesh_handles_r, next_lod);
    for (chunk_mesh, mut mesh3d) in chunk_mesh_q.iter_mut() {
        if chunk_mesh.scale != 1 || mesh3d.0.id() == next_mesh.id() {
            continue;
        }
        mesh3d.0 = next_mesh.clone();
    }
}

// ---- HELPER TRAITS / UTILS

// Allow easy [f32; 3] conversion from glam::Vec3 (for shaders/Bevy mesh attributes).
trait _Arrayable {
    fn to_array(&self) -> [f32; 3];
}
impl _Arrayable for Vec3 {
    fn to_array(&self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }
}

// ----

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
struct LandChunkConstructionData {
    entity: Option<Entity>,
    chunk_origin_chunk_units_x: u32,
    chunk_origin_chunk_units_z: u32,
    chunk_scale: u32,
    has_mesh: bool,
}

/// Local state for the background chunk-data loader.
#[derive(Default)]
pub struct DrawMeshLocals {
    loader: Option<chunk_loader::ChunkLoader>,
    pending: bool,
    /// Expanded block coordinates needed for a pending background load.
    /// Kept alive so we can skip re-expanded on the poll frame.
    pending_blocks: Vec<MapBlockRelPos>,
    /// Track the last observed scale to detect scale changes and clear pinned textures.
    last_scale: u32,
}

/// Small wrapper for the frame-pacing resources used by land chunk drawing.
///
/// `sys_draw_spawned_land_chunks` already needs a large number of ECS parameters, and Bevy
/// has a hard limit on how many can be passed directly to one system function. Grouping the
/// pacing-related resources keeps the call site readable and makes the scheduler-facing budget
/// controls explicit in one place.
#[derive(SystemParam)]
pub struct LandFramePacing<'w> {
    pub upload_budget: Res<'w, LandUploadBudget>,
    pub settings: Res<'w, crate::settings::Settings>,
    pub time: Res<'w, Time<Real>>,
    /// Optional tile metadata (tilemeta.uddp); used to determine the IsWet flag per tile.
    /// Optional because the package may not have been converted/loaded yet.
    pub tilemeta: Option<Res<'w, TileMetaPackageRes>>,
    pub terrain_bases: ResMut<'w, crate::render::terrain::coverage::EcTerrainBases>,
    pub images: ResMut<'w, Assets<Image>>,
    /// The caves drawn over the map, whose land is lowered to their floors (`CaveMap::floor_z`).
    pub caves: Res<'w, crate::world::caves::CavesRes>,
}

/// Main system: finds visible land map chunks and ensures their mesh is generated and rendered.
pub fn sys_draw_spawned_land_chunks(
    mut commands: Commands,
    mut cache_r: ResMut<LandTextureCache>,
    mut tile_atlas_r: ResMut<TileAtlas>,
    mut land_mesh_scratch_r: ResMut<LandMeshScratch>,
    mut map_planes_r: ResMut<MapPlanesRes>,
    texmap_2d_r: Res<TexMap2DRes>,
    scene_state_data_r: Res<SceneStateData>,
    world_geo_data_r: Res<WorldGeoData>,
    camera_q: Query<(&Camera, &GlobalTransform), With<PlayerCamera>>,
    mut chunk_q: Query<
        (Entity, &mut LCMesh, Has<Mesh3d>),
        Or<(Without<Mesh3d>, With<PendingTextureBake>)>,
    >,
    land_mesh_handles_r: Res<LandMeshHandles>,
    render_zoom: Res<crate::render::view::camera::RenderZoom>,
    shared_land_material_r: Res<SharedLandMaterial>,
    mut frame_pacing: LandFramePacing,
    mut system_diagnostics: ResMut<crate::diagnostics::WorldmapSystemDiagnostics>,
    mut locals: Local<DrawMeshLocals>,
) {
    // NOTE: Briefly-used variables (map_meta, targets, uncached_blocks) are
    // scoped or dropped early to reduce peak memory and improve clarity.

    let _timer = crate::diagnostics::scoped_worldmap_timer(
        &mut system_diagnostics,
        crate::diagnostics::WorldmapTimedSystem::ChunkDraw,
    );
    let _trace_span = crate::tracy_span!("worldmap::chunk_draw");

    let now = frame_pacing
        .time
        .last_update()
        .unwrap_or_else(Instant::now);
    let current_map_id = scene_state_data_r.map_id;
    // Before any write of the map: the atlas's pages hold another map's cells until written (`TileAtlas::fingerprint`),
    // and past its edge as a fresh atlas holds them (`TileAtlas::begin_map`).
    if let Some(map_meta) = world_geo_data_r.maps.get(&current_map_id) {
        tile_atlas_r.begin_map(current_map_id, UVec2::new(map_meta.width, map_meta.height));
    }

    // ── Initialize the background loader (once) ─────────────────────
    if locals.loader.is_none() {
        locals.loader = Some(chunk_loader::ChunkLoader::new());
    }

    // ── Detect scale / map changes ─────────────────────────────────
    // When all chunks are despawned (scale or map switch), clear the
    // accumulated texture pins so the LRU can reclaim layers.
    {
        // Grab the current scale from any chunk in the query, or 0 if empty.
        let current_scale = chunk_q.iter().next().map_or(0, |(_, lc, _)| lc.scale);
        if current_scale != 0 && current_scale != locals.last_scale {
            locals.last_scale = current_scale;
        }
    }

    // ── Poll for completed background load sub-batches ───────────────
    // The loader now sends results in sub-batches.  Drain all available
    // results each frame so deferred targets become ready progressively.
    if locals.pending {
        let results = locals.loader.as_ref().unwrap().drain_results();
        for result in results {
            // Each result goes to the map it was read from: a request sent before a teleport to another map hands its
            // blocks back after it.
            map_planes_r
                .0
                .get_mut(result.map_id as usize)
                .and_then(|opt| opt.as_mut())
                .expect("Requested map plane metadata is uncached?")
                .insert_preloaded_blocks(result.loaded_blocks);
            if result.is_final {
                locals.pending = false;
            }
        }
        // If still loading, DON'T return — process any chunks we CAN render.
    }

    let mut scratch = land_mesh_scratch_r;
    let mut targets: Vec<LandChunkConstructionData> = {
        let _span = crate::tracy_span!("worldmap::chunk_draw_collect_targets");
        chunk_q
            .iter()
            .map(|(entity, chunk_data, has_mesh)| LandChunkConstructionData {
                entity: Some(entity),
                chunk_origin_chunk_units_x: chunk_data.gx,
                chunk_origin_chunk_units_z: chunk_data.gy,
                chunk_scale: chunk_data.scale,
                has_mesh,
            })
            .collect()
    };

    if targets.is_empty() {
        return;
    }
    // Cleared only on frames with targets: about 456 KB, which an idle frame would zero for nothing.
    scratch.blocks_to_draw.clear();
    scratch.texture_lookup_cache.fill(u32::MAX);
    scratch.land_shader_flags_cache.fill(0);
    scratch.cave_exit_frame_rows.fill(false);
    scratch.missing_tile_bits.fill(0);
    scratch.ids.clear();

    let current_camera_chunk = camera_q
        .single()
        .ok()
        .map(|(_, camera_tf)| chunk_of_world_position(camera_tf.translation()))
        .unwrap_or((0, 0));
    sort_construction_targets(&mut targets, current_camera_chunk);

    // Expand each primary chunk target into all required base-block coordinates.
    // For scale>1 super-chunks this includes all scale×scale sub-blocks.
    // Border ring is NOT needed here — the shader samples from the atlas which
    // is populated per-block; edge stitching is handled by enqueuing +1 border
    // blocks to the atlas in the rendering loop below.
    // Scope map_meta — only needed to derive max_chunk dimensions.
    let (max_chunk_x, max_chunk_y) = {
        let map_meta = world_geo_data_r
            .maps
            .get(&current_map_id)
            .expect("Requested metadata for uncached map");
        (
            (map_meta.width / MAP_STORAGE_BLOCK_TILE_DIM) as i32,
            (map_meta.height / MAP_STORAGE_BLOCK_TILE_DIM) as i32,
        )
    };

    // ── Partition targets: ready (all blocks cached) vs deferred ────────
    // Chunks whose data is already in the MapPlane cache render immediately.
    // Chunks with missing blocks are deferred and their blocks dispatched to
    // the background loader.
    let mut ready_targets: Vec<LandChunkConstructionData> = Vec::with_capacity(targets.len());
    let mut uncached_blocks: Vec<MapBlockRelPos> = Vec::new();

    {
        let _span = crate::tracy_span!("worldmap::chunk_draw_partition_targets");
        let plane_ref = map_planes_r
            .0
            .get(current_map_id as usize)
            .and_then(|opt| opt.as_ref())
            .expect("Requested map plane not found in MapPlanesRes");

        for target in &targets {
            let gx = target.chunk_origin_chunk_units_x;
            let gy = target.chunk_origin_chunk_units_z;
            let scale = target.chunk_scale as i32;
            let chunk_block_origin_x = gx as i32 * CHUNK_STORAGE_BLOCKS_DIM as i32;
            let chunk_block_origin_y = gy as i32 * CHUNK_STORAGE_BLOCKS_DIM as i32;
            let chunk_block_span = scale * CHUNK_STORAGE_BLOCKS_DIM as i32;

            let mut all_cached = true;

            let mut skip_core_loop = false;
            if let Ok((_, mut lc, _)) = chunk_q.get_mut(target.entity.unwrap()) {
                if lc.last_blocks_loaded_version == Some(plane_ref.blocks_loaded_version) {
                    all_cached = false;
                    skip_core_loop = true;
                }
            }

            if !skip_core_loop {
                for bx in chunk_block_origin_x..(chunk_block_origin_x + chunk_block_span) {
                    for bz in chunk_block_origin_y..(chunk_block_origin_y + chunk_block_span) {
                        if bx < 0 || bx >= max_chunk_x || bz < 0 || bz >= max_chunk_y {
                            continue;
                        }
                        let pos = MapBlockRelPos {
                            x: bx as u32,
                            y: bz as u32,
                        };
                        if !plane_ref.is_block_cached(&pos) {
                            all_cached = false;
                            if !locals.pending {
                                uncached_blocks.push(pos);
                            } else {
                                break;
                            }
                        }
                    }
                    if !all_cached && locals.pending {
                        break;
                    }
                }
            }

            // Also dispatch border ring blocks to the loader (but don't
            // gate readiness on them).
            if !locals.pending {
                for bx in (chunk_block_origin_x - 1)..=(chunk_block_origin_x + chunk_block_span) {
                    for bz in (chunk_block_origin_y - 1)..=(chunk_block_origin_y + chunk_block_span)
                    {
                        if bx >= chunk_block_origin_x
                            && bx < chunk_block_origin_x + chunk_block_span
                            && bz >= chunk_block_origin_y
                            && bz < chunk_block_origin_y + chunk_block_span
                        {
                            continue;
                        }
                        if bx < 0 || bx >= max_chunk_x || bz < 0 || bz >= max_chunk_y {
                            continue;
                        }
                        let pos = MapBlockRelPos {
                            x: bx as u32,
                            y: bz as u32,
                        };
                        if !plane_ref.is_block_cached(&pos) {
                            uncached_blocks.push(pos);
                        }
                    }
                }
            }

            if all_cached {
                ready_targets.push(*target);
            } else if let Ok((_, mut lc, _)) = chunk_q.get_mut(target.entity.unwrap()) {
                lc.last_blocks_loaded_version = Some(plane_ref.blocks_loaded_version);
            }
        }
    }

    // Dispatch uncached blocks to background loader (if any and not already pending).
    if !uncached_blocks.is_empty() && !locals.pending {
        let _span = crate::tracy_span!("worldmap::chunk_draw_dispatch_uncached");
        // Deduplicate while preserving the priority order produced by the
        // camera-distance sort above. This keeps nearby chunks at the front
        // of the background-loading queue after teleports.
        // OPTIMIZATION: Reusable bitmask from scratch provides O(1) membership
        // testing with zero heap allocation after the first frame.
        let dedup_len =
            (((max_chunk_x * max_chunk_y) as usize) >> LandTextureCache::TILE_ID_WORD_SHIFT) + 1;
        scratch.dedup_bits.resize(dedup_len, 0);
        scratch.dedup_bits.fill(0);
        let dedup_bits = &mut scratch.dedup_bits;
        uncached_blocks.retain(|pos| {
            let idx = (pos.x * max_chunk_y as u32) + pos.y;
            let word = (idx >> (LandTextureCache::TILE_ID_WORD_SHIFT as u32)) as usize; // idx / 64
            if word >= dedup_bits.len() {
                return true;
            }
            let bit = (idx as usize & LandTextureCache::TILE_ID_BIT_MASK); // idx % 64
            if (dedup_bits[word] & (1 << bit)) == 0 {
                dedup_bits[word] |= 1 << bit;
                true
            } else {
                false
            }
        });

        let plane_ref: &MapPlane = map_planes_r
            .0
            .get(current_map_id as usize)
            .and_then(|opt| opt.as_ref())
            .expect("Requested map plane metadata is uncached?");

        locals
            .loader
            .as_ref()
            .unwrap()
            .send_request(chunk_loader::LoadRequest {
                map_id: current_map_id,
                map_package: plane_ref.package(),
                size_blocks_height: plane_ref.size_blocks.height,
                blocks_to_load: uncached_blocks,
                land_rows: cache_r.land_rows(current_map_id),
                land_rows_generation: cache_r.land_rows_generation(),
            });
        locals.pending = true;
    }
    drop(targets); // No longer needed — only ready_targets used from here.

    // ── Per-frame chunk budget ─────────────────────────────────────────
    // Cap the amount of atlas-enqueue + texture-precache + mesh work we
    // do in a single frame.  Without this, zooming out to scale 32 with
    // hundreds of ready chunks causes a multi-millisecond stall.
    // Closest-to-camera chunks are processed first; the remainder will
    // naturally re-appear in chunk_q next frame (they still lack Mesh3d).
    //
    // Budget unit = "equivalent base blocks" ≈ (scale + 2)² per chunk
    // (sub-blocks + border ring that the atlas-enqueue loop iterates).
    //
    // The budget comes from a shared resource instead of a hardcoded constant so we can
    // tune terrain pacing from config and keep the main-world preparation budget aligned
    // with the render-world upload budget.
    let max_atlas_blocks_per_frame = frame_pacing
        .upload_budget
        .effective_prepare_max_blocks_per_frame();

    {
        let mut remaining = max_atlas_blocks_per_frame;
        let mut count = 0usize;
        for t in ready_targets.iter() {
            let cost = ((t.chunk_scale * CHUNK_STORAGE_BLOCKS_DIM + 2) as usize).pow(2);
            if count > 0 && remaining < cost {
                break;
            }
            remaining = remaining.saturating_sub(cost);
            count += 1;
        }
        ready_targets.truncate(count);
    }

    if ready_targets.is_empty() {
        return;
    }

    // ── Build blocks_to_draw for the ready targets only ─────────────────
    {
        let _span = crate::tracy_span!("worldmap::chunk_draw_build_blocks_to_draw");
        let seen_bits_len = (((max_chunk_x as usize) * (max_chunk_y as usize))
            >> LandTextureCache::TILE_ID_WORD_SHIFT)
            + 1;
        // Cleared whole: on another map's first frame a resize alone kept the bits the old map's last frame set, so
        // blocks were left out of `blocks_to_draw` and the land ids only they hold missed the lookup, their cells
        // packed as no-draw until the chunk was written again.
        scratch.block_seen_bits.clear();
        scratch.block_seen_bits.resize(seen_bits_len, 0);

        for target in &ready_targets {
            let gx = target.chunk_origin_chunk_units_x;
            let gy = target.chunk_origin_chunk_units_z;
            let scale = target.chunk_scale as i32;
            let chunk_block_origin_x = gx as i32 * CHUNK_STORAGE_BLOCKS_DIM as i32;
            let chunk_block_origin_y = gy as i32 * CHUNK_STORAGE_BLOCKS_DIM as i32;
            let chunk_block_span = scale * CHUNK_STORAGE_BLOCKS_DIM as i32;

            // All sub-blocks inside the super-chunk + 1-block border for atlas edge data.
            for bx in (chunk_block_origin_x - 1)..=(chunk_block_origin_x + chunk_block_span) {
                for bz in (chunk_block_origin_y - 1)..=(chunk_block_origin_y + chunk_block_span) {
                    if bx >= 0 && bx < max_chunk_x && bz >= 0 && bz < max_chunk_y {
                        let idx = (bx as usize * max_chunk_y as usize) + bz as usize;
                        let word = idx >> 6; // / 64
                        let bit = idx & 63; // % 64
                        let mask = 1u64 << bit;
                        if (scratch.block_seen_bits[word] & mask) == 0 {
                            scratch.block_seen_bits[word] |= mask;
                            scratch.blocks_to_draw.push(MapBlockRelPos {
                                x: bx as u32,
                                y: bz as u32,
                            });
                        }
                    }
                }
            }
        }
    }

    let mut blocks_to_draw = std::mem::take(&mut scratch.blocks_to_draw);
    let LandMeshScratch {
        missing_tile_bits,
        texture_lookup_cache,
        land_shader_flags_cache,
        cave_exit_frame_rows,
        ids,
        ..
    } = &mut *scratch;

    // Each cell draws a lookup row: its land id, or inside the route profile's areas the area row of a land id the
    // profile routes otherwise there (routing.rs). `ids` and the caches below are by row.
    let land_rows = cache_r.land_rows(current_map_id);
    let land_rows = &land_rows;

    // ── Collect missing_tile_bits from visible blocks (parallel plane read) ──
    {
        let _span = crate::tracy_span!("worldmap::chunk_draw_collect_missing_tiles");
        let plane_ref = map_planes_r
            .0
            .get(current_map_id as usize)
            .and_then(|opt| opt.as_ref())
            .expect("Requested map plane metadata is uncached?");

        // Divide blocks_to_draw into sub-arrays for parallel map-reduce
        let pool = bevy::tasks::ComputeTaskPool::get();
        let chunk_size = (blocks_to_draw.len() / pool.thread_num()).max(256);

        let thread_bitmasks = pool.scope(|s| {
            for batch in blocks_to_draw.chunks(chunk_size) {
                s.spawn(async move {
                    let mut local_bits = [0u64; LandTextureCache::TILE_BITSET_SIZE];
                    for &block_coords in batch {
                        if let Some(block_ref) = plane_ref.block_no_update(block_coords) {
                            for (index, cell) in block_ref.cells.iter().enumerate() {
                                let (x, y) = cell_tile(block_coords.x, block_coords.y, index);
                                let cell_id = land_rows.row(cell.id, x, y) as usize;
                                let word = cell_id >> LandTextureCache::TILE_ID_WORD_SHIFT;
                                let bit = cell_id & LandTextureCache::TILE_ID_BIT_MASK;
                                local_bits[word] |= 1u64 << bit;
                            }
                        }
                    }
                    local_bits
                });
            }
        });

        // Reduce locally into the master bitmask
        // TODO (Architectural Review): The reduced loop does exactly 1024 * n_threads iterations.
        // For ~12 threads, that's 12,000 u64 integer OR operations, which is fundamentally
        // instant. This map-reduce pattern perfectly matches the workload characteristics.
        for local_bits in thread_bitmasks {
            for (i, &word) in local_bits.iter().enumerate() {
                missing_tile_bits[i] |= word;
            }
        }
    }

    for (word_idx, &word) in missing_tile_bits.iter().enumerate() {
        let mut bits = word;
        while bits != 0 {
            let bit = bits.trailing_zeros() as usize;
            let id = (word_idx << LandTextureCache::TILE_ID_WORD_SHIFT) + bit;
            ids.push(id as u16);
            // Textures are pinned by land id.
            let land_id = land_id_of_row(id as u32) as usize;
            let (land_word, land_bit) = (land_id >> LandTextureCache::TILE_ID_WORD_SHIFT,
                land_id & LandTextureCache::TILE_ID_BIT_MASK);
            if land_word < cache_r.pinned_visible_bits.len() {
                cache_r.pinned_visible_bits[land_word] |= 1u64 << land_bit;
            }
            bits &= bits - 1;
        }
    }

    // The land page atlas holds the pages of the rows drawn, else the chunks wait for them (page_atlas.rs).
    let page_rows: Vec<u32> = ids.iter().filter_map(|&id| cache_r.land_page_row(u32::from(id))).collect();
    if !cache_r.request_land_pages(page_rows, now) {
        blocks_to_draw.clear();
        scratch.blocks_to_draw = blocks_to_draw;
        return;
    }

    // `ids` contains textures dynamically required. Pinned tracking continues async.
    {
        use crate::render::assets::tile_atlas::{
            LAND_NODRAW_ID, LAND_SOURCE_CC_ATLAS, LAND_SOURCE_CC_BIG, LAND_SOURCE_CC_SMALL, LAND_SOURCE_CLASSIC_ART,
            LAND_SOURCE_EC_ATLAS, LAND_SOURCE_MISSING, LAND_SOURCE_NODRAW,
        };
        use crate::render::assets::land::routing::LandTileRoute;
        // Each id draws from its route (routing.rs): the land page atlas holds the first loaded source of the selected
        // source's chain, plus the other EC-layout package's pages for the ids routed to it. Under an EC-layout atlas,
        // the ids routed to Classic texmaps draw from the texmap arrays. An id draws the texmap, art or EC lookup row
        // of the land id its route names (`classic_target`); an EC lookup row is written from that id already.
        let enhanced_atlas = cache_r.routes().atlas().uses_enhanced_land();

        let _span = crate::tracy_span!("worldmap::chunk_draw_precache_textures");
        if enhanced_atlas {
            // Classic texmaps are keyed by texmap id (the tiledata texture id, or the land id when that is 0).
            let texmap_ids = ids.iter()
                .filter(|&&id| cache_r.routes().route(u32::from(id)) == LandTileRoute::ClassicTexmap)
                .filter_map(|&id| cache_r.classic_land().texmap_id(cache_r.classic_target(u32::from(id))))
                .filter_map(|texmap_id| u16::try_from(texmap_id).ok())
                .collect::<Vec<_>>();
            if !texmap_ids.is_empty() {
                cache_r.precache_textures_parallel(&texmap_ids, texmap_2d_r.0.clone(), now);
            }
        }

        let mut missing_land_ids = Vec::new();
        // Pre-populate lookup cache sequentially so background threads don't need mutable cache access.
        for &id in &*ids {
            let land_id = u32::from(id);
            let route = cache_r.routes().route(land_id);
            let classic_route = matches!(route, LandTileRoute::ClassicTexmap | LandTileRoute::ClassicArt);
            texture_lookup_cache[id as usize] = match route {
                // As the Classic client, Classic land never draws the no-draw id, whichever id is routed to it.
                _ if classic_route && cache_r.classic_target(land_id) == LAND_NODRAW_ID => LAND_SOURCE_NODRAW,
                LandTileRoute::Enhanced(_) => (land_id << 4) | LAND_SOURCE_EC_ATLAS,
                LandTileRoute::ClassicTexmap => {
                    let texmap_id = cache_r.classic_land().texmap_id(cache_r.classic_target(land_id))
                        .expect("routed to its texmap");
                    if enhanced_atlas {
                        let (size, layer) = cache_r.get_texture_size_layer(&texmap_2d_r.0, texmap_id as u16, now);
                        let mode = match size {
                            LandTextureSize::Small => LAND_SOURCE_CC_SMALL,
                            LandTextureSize::Big => LAND_SOURCE_CC_BIG,
                        };
                        (layer << 4) | mode
                    } else {
                        (texmap_id << 4) | LAND_SOURCE_CC_ATLAS
                    }
                }
                LandTileRoute::ClassicArt => (cache_r.classic_target(land_id) << 4) | LAND_SOURCE_CLASSIC_ART,
                LandTileRoute::Missing => {
                    missing_land_ids.push(land_id_of_row(land_id));
                    LAND_SOURCE_MISSING
                }
            };

            let enhanced = cache_r.routed_enhanced_land(land_id);
            land_shader_flags_cache[id as usize] = enhanced
                .map(|(package, target)| ec_land_shader_flags(package, target))
                .unwrap_or(0);
            // Black land, whatever its source, never blends with its neighbours; nor, on the player's cave's mouth, do
            // the cave exit frames, whatever their source (`cell_terrain_flags`).
            let target = cache_r.routes().target(land_id).id;
            if is_black_land(target) {
                land_shader_flags_cache[id as usize] |= TERRAIN_SHADER_FLAG_NEVER_BLENDS;
            }
            cave_exit_frame_rows[id as usize] = is_cave_exit_frame(target);
        }
        if let Some(warning) = cache_r.missing_land_ids.report(missing_land_ids) {
            console_logger::one(LogSev::Warn, LogAbout::RenderWorldLand, &warning);
        }
    }

    let build_time_start = Instant::now();

    // ---- Build wet-bits lookup for the parallel tile pack loop ----
    // One bool per land tile ID: true when the tile has the IsWet tiledata flag.
    // We use a flat Vec<u8> (0 or 1) for cache-friendly reads inside the closure.
    // The data comes from TileMetaPackageRes (tilemeta.uddp), which is always optional
    // because the package may not have been converted yet.
    // Classic land only: EC terrain is wet when its TerrainDefinition material is the water layer
    // class (`TERRAIN_SHADER_FLAG_REVIEWED_LIQUID`, set by `coverage::ec_land_shader_flags`). An id an EC-layout
    // source routes to Classic land is Classic land, wet when the land id its route names is.
    //
    // Bit mask constant matching tiledata.mul / map_cc_flags_to_tilemeta().
    const TILEMETA_FLAG_WET: u64 = 0x80;
    let wet_bits: Vec<u8> = frame_pacing
        .tilemeta
        .as_ref()
        .map(|meta| {
            let land_tiles = meta.0.land_tiles();
            (0..LandTextureCache::MAX_TILE_ID)
                .map(|id| {
                    let target = cache_r.routes().target(id as u32);
                    let classic_land = !matches!(target.route,
                        crate::render::assets::land::routing::LandTileRoute::Enhanced(_));
                    land_tiles.get(target.id as usize).filter(|_| classic_land).map_or(0u8, |t| {
                        if t.flags & TILEMETA_FLAG_WET != 0 {
                            1
                        } else {
                            0
                        }
                    })
                })
                .collect()
        })
        .unwrap_or_else(|| vec![0u8; LandTextureCache::MAX_TILE_ID]);

    // Borrow the plane immutably for the enqueue loop
    let plane_ref = map_planes_r
        .0
        .get(current_map_id as usize)
        .and_then(|opt| opt.as_ref())
        .expect("Requested map plane metadata is uncached?");

    let player_cave = frame_pacing.caves.player();
    let cave_exit_frame_rows: &[bool] = cave_exit_frame_rows;
    // The cell's terrain flags: its land tile's, and those of the player's cave's mouth (`cell_terrain_flags`).
    let cell_flags = |row: u16, x: u32, y: u32| cell_terrain_flags(
        land_shader_flags_cache[row as usize],
        cave_exit_frame_rows[row as usize],
        player_cave.is_some_and(|cave| cave.owns_land(x as i32, y as i32)),
    );

    if cache_r.routes().atlas().uses_enhanced_land() {
        let bases = &mut frame_pacing.terrain_bases;
        bases.begin_map(current_map_id);
        let mut payloads = Vec::with_capacity((TILE_NUM_PER_CHUNK_DIM * TILE_NUM_PER_CHUNK_DIM) as usize);
        for target in &ready_targets {
            for gx in target.chunk_origin_chunk_units_x..target.chunk_origin_chunk_units_x + target.chunk_scale {
                for gy in target.chunk_origin_chunk_units_z..target.chunk_origin_chunk_units_z + target.chunk_scale {
                    payloads.clear();
                    let mut complete = true;
                    for bx in gx * CHUNK_STORAGE_BLOCKS_DIM..((gx + 1) * CHUNK_STORAGE_BLOCKS_DIM).min(max_chunk_x as u32) {
                        for by in gy * CHUNK_STORAGE_BLOCKS_DIM..((gy + 1) * CHUNK_STORAGE_BLOCKS_DIM).min(max_chunk_y as u32) {
                            if let Some(block) = plane_ref.block_no_update(MapBlockRelPos { x: bx, y: by }) {
                                // A cell that never blends takes no part in the coverage, nor in the chunk's layers.
                                payloads.extend(block.cells.iter().enumerate().filter_map(|(index, cell)| {
                                    let (x, y) = cell_tile(bx, by, index);
                                    let row = land_rows.row(cell.id, x, y);
                                    (cell_flags(row, x, y) & TERRAIN_SHADER_FLAG_NEVER_BLENDS == 0).then_some(row)
                                }));
                            } else {
                                complete = false;
                            }
                        }
                    }
                    if complete {
                        let limits = crate::render::terrain::coverage::layer_limits(payloads.iter().copied(), &bases.params);
                        bases.set(UVec2::new(gx, gy), limits.unwrap_or([u16::MAX; 2]));
                    }
                }
            }
        }
        frame_pacing.terrain_bases.flush(&mut frame_pacing.images);
    }

    // Struct to hold packed payloads from background threads
    struct PackedChunk {
        bx: u32,
        bz: u32,
        has_fallback: bool,
        texels: [Rg16u; MAP_STORAGE_BLOCK_TILE_TOTAL],
    }
    struct SuperChunkResult {
        target_idx: usize,
        sub_chunks: Vec<PackedChunk>,
    }

    // Process blocks in parallel using Bevy's ComputeTaskPool
    let pool: &bevy::tasks::ComputeTaskPool = bevy::tasks::ComputeTaskPool::get();
    let caves = frame_pacing.caves.active();
    let thread_results: Vec<SuperChunkResult> = {
        let _span = crate::tracy_span!("worldmap::chunk_draw_build_chunk_payloads");
        pool.scope(|s| {
            for (target_idx, chunk_data) in ready_targets.iter().enumerate() {
                // Because the lookup caches are populated and read-only, we can share raw
                // pointers to their data safely across async tasks.
                let lookup_ptr = texture_lookup_cache.as_ptr() as usize;
                let wet_ptr = wet_bits.as_ptr() as usize;

                s.spawn(async move {
                    let gx = chunk_data.chunk_origin_chunk_units_x as i32;
                    let gy = chunk_data.chunk_origin_chunk_units_z as i32;
                    let scale = chunk_data.chunk_scale as i32;
                    let chunk_block_origin_x = gx * CHUNK_STORAGE_BLOCKS_DIM as i32;
                    let chunk_block_origin_y = gy * CHUNK_STORAGE_BLOCKS_DIM as i32;
                    let chunk_block_span = scale * CHUNK_STORAGE_BLOCKS_DIM as i32;

                    let mut sub_chunks = Vec::with_capacity(
                        ((chunk_block_span + 2) * (chunk_block_span + 2)) as usize,
                    );

                    // Re-hydrate the raw pointers back to slices safely (reads only)
                    let lookup_slice = unsafe {
                        std::slice::from_raw_parts(
                            lookup_ptr as *const u32,
                            LandTextureCache::MAX_TILE_ID,
                        )
                    };
                    // wet_bits: one u8 per land tile ID (0 = dry, 1 = IsWet)
                    let wet_slice = unsafe {
                        std::slice::from_raw_parts(
                            wet_ptr as *const u8,
                            LandTextureCache::MAX_TILE_ID,
                        )
                    };

                    for bx in (chunk_block_origin_x - 1)..=(chunk_block_origin_x + chunk_block_span)
                    {
                        for bz in
                            (chunk_block_origin_y - 1)..=(chunk_block_origin_y + chunk_block_span)
                        {
                            if bx < 0 || bx >= max_chunk_x || bz < 0 || bz >= max_chunk_y {
                                continue;
                            }

                            let chunk_rel_coords = MapBlockRelPos {
                                x: bx as u32,
                                y: bz as u32,
                            };
                            let Some(block) = plane_ref.block_no_update(chunk_rel_coords) else {
                                continue;
                            };

                            let mut texels_local = [Rg16u::zeroed(); MAP_STORAGE_BLOCK_TILE_TOTAL];
                            let mut has_fallback = false;

                            for (texel_count, cell) in block.cells.iter().enumerate() {
                                let (x, y) = cell_tile(bx as u32, bz as u32, texel_count);
                                let row = land_rows.row(cell.id, x, y);
                                let packed = lookup_slice[row as usize];
                                // ids were pre-populated, this should never be u32::MAX theoretically.
                                debug_assert!(
                                    packed != u32::MAX,
                                    "Missing lookup cache for {}",
                                    row
                                );

                                let mode = packed & 0xF;
                                let payload = packed >> 4;
                                if mode < 2 && payload == 0 {
                                    has_fallback = true;
                                }
                                // Look up whether this land tile has the IsWet flag.
                                let is_wet =
                                    wet_slice.get(row as usize).copied().unwrap_or(0) != 0;
                                // The land of the player's cave's mouth is drawn whole and not darkened, and a black
                                // cave exit frame there never blends.
                                let land_flags = cell_flags(row, x, y);
                                // The land over a cave drawn over the map opens down to the cave floor.
                                let z = caves.and_then(|caves| caves.floor_z(x, y)).unwrap_or(cell.z);
                                texels_local[texel_count] = Rg16u::pack(
                                    payload as u16,
                                    z,
                                    mode as u16,
                                    is_wet,
                                    land_flags,
                                );
                            }

                            sub_chunks.push(PackedChunk {
                                bx: bx as u32,
                                bz: bz as u32,
                                has_fallback,
                                texels: texels_local,
                            });
                        }
                    }

                    SuperChunkResult {
                        target_idx,
                        sub_chunks,
                    }
                });
            }
        })
    };

    // Back on the main thread, sequentially enqueue to TileAtlas which mutates it safely.
    {
        let _span = crate::tracy_span!("worldmap::chunk_draw_enqueue_tile_atlas");
        for res in thread_results {
            let chunk_data = &ready_targets[res.target_idx];
            let mut overall_has_fallback = false;

            let page_w = tile_atlas_r.params.page_texels.x;
            let page_h = tile_atlas_r.params.page_texels.y;

            for sub in res.sub_chunks {
                let chunk_origin_tile_units_x = sub.bx * MAP_STORAGE_BLOCK_TILE_DIM;
                let chunk_origin_tile_units_z = sub.bz * MAP_STORAGE_BLOCK_TILE_DIM;

                let page_x = chunk_origin_tile_units_x >> page_w.trailing_zeros();
                let page_y = chunk_origin_tile_units_z >> page_h.trailing_zeros();

                let off_x_in_page = chunk_origin_tile_units_x & (page_w - 1);
                let off_y_in_page = chunk_origin_tile_units_z & (page_h - 1);

                let (layer, _) = tile_atlas_r
                    .ensure_layer_for_page(bevy::prelude::IVec2::new(page_x as i32, page_y as i32));

                tile_atlas_r.enqueue_rg16u_block(
                    layer,
                    bevy::prelude::UVec2::new(off_x_in_page, off_y_in_page),
                    bevy::prelude::UVec2::new(
                        MAP_STORAGE_BLOCK_TILE_DIM,
                        MAP_STORAGE_BLOCK_TILE_DIM,
                    ),
                    sub.texels.as_slice(),
                );

                if sub.has_fallback {
                    overall_has_fallback = true;
                }
            }

            if let Some(entity) = chunk_data.entity {
                if let Ok(mut entity_cmds) = commands.get_entity(entity) {
                    if overall_has_fallback {
                        entity_cmds.insert(PendingTextureBake);
                    } else {
                        entity_cmds.remove::<PendingTextureBake>();
                    }

                    if !chunk_data.has_mesh {
                        draw_land_chunk(
                            &mut commands,
                            chunk_data,
                            &land_mesh_handles_r,
                            render_zoom.0,
                            &shared_land_material_r,
                            chunk_data.chunk_scale,
                        );
                    }
                }
            }
        }
    }
    // NLL ends the `plane_ref` borrow after the loop above, so
    // the mutable borrow below is valid without an explicit drop.

    // ── Deferred last_accessed touch ───────────────────────────────────
    // Touch all blocks that were accessed this frame. This is separated from
    // the enqueue loop to allow immutable plane borrowing during rendering.
    {
        let _span = crate::tracy_span!("worldmap::chunk_draw_touch_accessed_blocks");
        let plane_mut = map_planes_r
            .0
            .get_mut(current_map_id as usize)
            .and_then(|opt| opt.as_mut())
            .expect("Requested map plane metadata is uncached?");

        for block_coords in blocks_to_draw.iter().copied() {
            // block() updates last_accessed; ignore the return value.
            let _ = plane_mut.block(block_coords);
        }
    }

    let build_time: u128 = build_time_start.elapsed().as_micros();
    if build_time > 1000 {
        console_logger::one(
            LogSev::Diagnostics,
            LogAbout::Performance,
            &format!(
                "Perf: chunk rendering preloader took {build_time} µs for {} chunks.",
                ready_targets.len()
            ),
        );
    }

    // Return the blocks_to_draw Vec to scratch so its capacity is reused next frame.
    blocks_to_draw.clear();
    scratch.blocks_to_draw = blocks_to_draw;
}

fn draw_land_chunk(
    commands: &mut Commands,
    chunk_data_ref: &LandChunkConstructionData,
    land_mesh_handles_r: &Res<LandMeshHandles>,
    zoom: f32,
    shared_land_material_r: &Res<SharedLandMaterial>,
    chunk_scale: u32,
) {
    let chunk_mesh_handle: Handle<Mesh> = chunk_mesh(land_mesh_handles_r, chunk_scale, zoom);
    let chunk_material_handle: Handle<LandCustomMeshMaterial> = shared_land_material_r.0.clone();

    // Compute chunk origin (in tile units) for the transform.
    let chunk_origin_tile_units_x =
        chunk_data_ref.chunk_origin_chunk_units_x * TILE_NUM_PER_CHUNK_DIM;
    let chunk_origin_tile_units_z =
        chunk_data_ref.chunk_origin_chunk_units_z * TILE_NUM_PER_CHUNK_DIM;

    // Scale-aware AABB.
    let tile_span = (TILE_NUM_PER_CHUNK_DIM * chunk_scale) as f32;
    let aabb = Aabb::from_min_max(
        Vec3::new(-1.0, -13.0, -1.0),
        Vec3::new(tile_span + 1.0, 13.0, tile_span + 1.0),
    );

    // 7) Attach to entity
    if let Ok(mut entity_commands) = commands.get_entity(chunk_data_ref.entity.unwrap()) {
        entity_commands.insert((
            Mesh3d(chunk_mesh_handle),
            MeshMaterial3d(chunk_material_handle),
            Transform::from_xyz(
                chunk_origin_tile_units_x as f32,
                0.0,
                chunk_origin_tile_units_z as f32,
            ),
            // --------------------------------------------------------------------------
            // MANUAL AABB & FRUSTUM CULLING
            // --------------------------------------------------------------------------
            // Vertex shader displaces Y by up to ±12.8m.  Without a manual AABB that
            // covers this range, Bevy would compute bounds from the flat mesh and cull
            // chunks whose displaced peaks/valleys are still visible.
            //
            // The AABB XZ span scales with chunk_scale:
            //   scale 1 → 8 tiles, scale 2 → 16, scale 4 → 32.
            NoAutoAabb,
            aabb,
        ));
    } else {
        console_logger::one(
            LogSev::Error,
            LogAbout::RenderWorldLand,
            "Skipping drawing of invalid/unspawned entity at stage 'build_indexed_chunk_mesh'.",
        );
    }
}

/// Sort construction targets so the closest primary chunks (near the camera)
/// are processed first, expanding outward.  This ensures the centre of the
/// viewport fills in first within the per-frame budget.
///
/// After an incremental walk, only a thin strip of newly-spawned edge/corner
/// chunks enters the `Without<Mesh3d>` query, and they easily fit within the
/// budget — so the sort order rarely matters for walking.  After a full
/// respawn (teleport / scale change) we want the player's surroundings
/// rendered before distant edges.
/// The map tile of the cell `index` of the block `block_x`, `block_y`: its cells run row by row.
#[inline]
pub(crate) fn cell_tile(block_x: u32, block_y: u32, index: usize) -> (u32, u32) {
    let (local_x, local_y) = (index as u32 % MAP_STORAGE_BLOCK_TILE_DIM, index as u32 / MAP_STORAGE_BLOCK_TILE_DIM);
    (block_x * MAP_STORAGE_BLOCK_TILE_DIM + local_x, block_y * MAP_STORAGE_BLOCK_TILE_DIM + local_y)
}

/// The chunk of a world position, in the construction targets' units: chunks of `TILE_NUM_PER_CHUNK_DIM` tiles, as
/// the chunk sync orders its spawns.
fn chunk_of_world_position(translation: Vec3) -> (i32, i32) {
    (
        (translation.x.floor() as i32).div_euclid(TILE_NUM_PER_CHUNK_DIM as i32),
        (translation.z.floor() as i32).div_euclid(TILE_NUM_PER_CHUNK_DIM as i32),
    )
}

fn sort_construction_targets(chunks: &mut [LandChunkConstructionData], camera_chunk: (i32, i32)) {
    let cx = camera_chunk.0;
    let cy = camera_chunk.1;
    chunks.sort_unstable_by_key(|target| {
        let dx = target.chunk_origin_chunk_units_x as i32 - cx;
        let dy = target.chunk_origin_chunk_units_z as i32 - cy;
        let chebyshev = dx.abs().max(dy.abs());
        let manhattan = dx.abs() + dy.abs();
        // Filler targets (entity: None) always come last.
        // Among primary chunks: nearest to camera first → centre fills first.
        (target.entity.is_none() as u8, chebyshev, manhattan)
    });
}

fn ec_land_shader_flags(
    package: &udd_assets::tex_land_ec::TexLandEcPackage,
    tile_id: u32,
) -> u16 {
    crate::render::terrain::coverage::ec_land_shader_flags(package, tile_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The chunk under the camera is built first: the camera's chunk is counted in the targets' 32-tile chunks, not
    /// in 8-tile blocks, which put it four times farther out.
    #[test]
    fn construction_starts_at_the_chunk_under_the_camera() {
        let target = |gx, gy| LandChunkConstructionData {
            entity: Some(Entity::PLACEHOLDER),
            chunk_origin_chunk_units_x: gx,
            chunk_origin_chunk_units_z: gy,
            chunk_scale: 1,
            has_mesh: false,
        };
        let camera = Vec3::new(100.5, 40.0, 200.5);
        let mut targets = [target(0, 0), target(12, 25), target(3, 6)];
        sort_construction_targets(&mut targets, chunk_of_world_position(camera));
        assert_eq!(chunk_of_world_position(camera), (3, 6));
        assert_eq!((targets[0].chunk_origin_chunk_units_x, targets[0].chunk_origin_chunk_units_z), (3, 6));
    }

    /// A run of the LOD swap leaves every scale-1 chunk with the zoom's LOD even when its last run had the same LOD:
    /// chunks built from an older LOD (in the frame of a change, or while a wide scale was in force) kept it until the
    /// next change, so a capture's land depended on the views before it (2026-12-08). Wide chunks keep their scale's
    /// mesh. The chunk scale in force does not matter: at a zoom of a wide scale, a scale-1 chunk kept through the
    /// handoff takes the zoom's LOD too. A chunk built at the zoom takes the same mesh as the swapped ones.
    #[test]
    fn the_lod_swap_gives_every_scale_one_chunk_the_zooms_lod() {
        use crate::render::view::camera::RenderZoom;
        use bevy::ecs::system::RunSystemOnce;
        const WIDE_SCALE: u32 = 2;
        let mut meshes = Assets::<Mesh>::default();
        let mut mesh = || meshes.add(Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD));
        let handles = LandMeshHandles { high: mesh(), medium: mesh(), wide16: mesh(), wide32: mesh(),
            wide64: mesh(), wide128: mesh(), wide256: mesh() };
        let lods = [LandMeshLod::High, LandMeshLod::Medium];
        let chunk = |scale| LCMesh { parent_map_id: 0, gx: 0, gy: 0, scale, last_blocks_loaded_version: None };
        // Each LOD's zoom at the time of writing, and a zoom of a wide scale; the expected mesh follows lod_from_zoom
        // whatever its thresholds.
        const WIDE_ZOOM: f32 = 12.0;
        for zoom in [1.0, 4.0, WIDE_ZOOM] {
            let lod = lod_from_zoom(zoom);
            let mut world = World::new();
            world.insert_resource(RenderZoom(zoom));
            let chunks: Vec<Entity> = lods.iter()
                .map(|&built| world.spawn((chunk(1), Mesh3d(mesh_for_lod(&handles, built)))).id())
                .collect();
            let wide_mesh = mesh_for_scale(&handles, WIDE_SCALE, lod);
            let wide = world.spawn((chunk(WIDE_SCALE), Mesh3d(wide_mesh.clone()))).id();
            let want = mesh_for_lod(&handles, lod);
            world.insert_resource(handles.clone());
            world.run_system_once(sys_update_existing_chunk_mesh_lod).unwrap();
            for entity in chunks {
                assert_eq!(world.get::<Mesh3d>(entity).unwrap().0, want, "zoom {zoom}");
            }
            assert_eq!(world.get::<Mesh3d>(wide).unwrap().0, wide_mesh, "zoom {zoom}");
            world.insert_resource(SharedLandMaterial(Handle::default()));
            let built = world.spawn(chunk(1)).id();
            let data = LandChunkConstructionData { entity: Some(built), chunk_origin_chunk_units_x: 0,
                chunk_origin_chunk_units_z: 0, chunk_scale: 1, has_mesh: false };
            world.run_system_once(move |mut commands: Commands, handles: Res<LandMeshHandles>,
                material: Res<SharedLandMaterial>| draw_land_chunk(&mut commands, &data, &handles, zoom, &material, 1))
                .unwrap();
            assert_eq!(world.get::<Mesh3d>(built).unwrap().0, want, "zoom {zoom}");
        }
    }

    /// The LOD swap runs in the frame the zoom changes and in the first frame in game, never in an idle frame, and a
    /// zoom written before the game starts still reaches it.
    #[test]
    fn the_lod_swap_runs_in_the_frames_whose_zoom_changed() {
        use crate::render::view::camera::RenderZoom;
        const STARTUP_ZOOM: f32 = 4.5;
        const NEXT_ZOOM: f32 = 1.0;
        #[derive(Resource, Default)]
        struct Runs(u32);
        let mut world = World::new();
        world.init_resource::<Runs>();
        world.insert_resource(State::new(AppState::StartupSetup));
        world.insert_resource(RenderZoom(STARTUP_ZOOM));
        let mut schedule = Schedule::default();
        schedule.add_systems((|mut runs: ResMut<Runs>| runs.0 += 1).run_if(lod_swap_due()));
        let mut runs_after_frame = |world: &mut World| {
            schedule.run(world);
            world.resource::<Runs>().0
        };
        assert_eq!(runs_after_frame(&mut world), 0, "a frame before the game");
        world.insert_resource(State::new(AppState::InGame));
        assert_eq!(runs_after_frame(&mut world), 1, "the first frame in game, the startup zoom");
        assert_eq!(runs_after_frame(&mut world), 1, "an idle frame");
        world.resource_mut::<RenderZoom>().0 = NEXT_ZOOM;
        assert_eq!(runs_after_frame(&mut world), 2, "the frame of a zoom change");
        assert_eq!(runs_after_frame(&mut world), 2, "an idle frame");
    }
}
