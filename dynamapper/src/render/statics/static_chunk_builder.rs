//! The builds of the static chunks, off the main thread: a lane of the background pool (`StaticChunkBuilder`) builds each chunk
//! from a copy of what it reads (`StaticChunkJob`), while the chunks built before keep drawing, and the collection
//! takes the chunks into its cache as they come back (`StaticChunkBuilder::receive`). A chunk entering the view draws
//! once built; a chunk whose settings or land changed draws as it was until built again.

use std::collections::{HashMap, HashSet};
use std::ops::RangeInclusive;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use bevy::prelude::*;
use parking_lot::Mutex;
use crate::app::background::{background_pool, Lane, Priority};
use crate::console_logger::{self, LogAbout, LogSev};
use crate::content::{TexArtCcPackageRes, TexArtEcPackageRes, TexAuxEcPackageRes, TexLandEcPackageRes, TileMetaPackageRes};
use crate::render::assets::art::ArtPageGeometry;
use crate::render::assets::tile_atlas::{LandSnapshot, TileAtlas};
use crate::render::scene::{SceneStateData, VisibleLandChunkTargets};
use crate::render::terrain::coverage::{EcTerrainBases, EcTerrainParams};
use crate::world::caves::{CaveMap, CavesRes, PlayerCave};
use crate::world::multis::{MultiPart, PlacedMulti};
use crate::world::placed::{PlacedObjects, PlacedTile};
use crate::world::statics::{LazyStaticsStore, StaticsStoreRes};
use crate::world::IDLE_WORLD_DATA_TIMEOUT;
use crate::world::z_view::PackageLand;
use super::static_batches::StaticChunkBatchKey;
use super::static_chunk_cache::{static_light_signature, CachedStaticChunk, StaticChunkRenderCache};
use super::static_lights::RenderStaticLightInstances;
use super::static_source::{KrStaticShared, StaticSurfaceLikeResolutionCache};
use super::statics_collect::{StaticCollectFrameConfig, build_static_chunk};

/// The builds sent to the lane and not back yet, at most: the others wait in the collection, which sends the chunks
/// nearest the view's centre first, so few builds are spent on chunks the view has left.
const MAX_STATIC_CHUNK_BUILDS_IN_FLIGHT: usize = 8;

/// What the builds read besides each chunk's statics, land and multis, shared by the builds sent together.
pub(super) struct StaticBuildShared {
    pub(super) tex_art_cc: Option<TexArtCcPackageRes>,
    pub(super) tex_art_ec: Option<TexArtEcPackageRes>,
    pub(super) tex_land_ec: Option<TexLandEcPackageRes>,
    pub(super) tilemeta: Option<TileMetaPackageRes>,
    pub(super) tex_aux_ec: Option<TexAuxEcPackageRes>,
    /// The Kingdom Reborn packages, when the land is Kingdom Reborn's.
    pub(super) kingdom_reborn: Option<KrStaticShared>,
    /// The lights the statics' local lights read: none while those are off.
    pub(super) static_lights: Arc<RenderStaticLightInstances>,
    /// The land's EC terrain parameters (`EcTerrainBases::params`).
    pub(super) terrain: Option<Arc<[Option<EcTerrainParams>]>>,
    pub(super) caves: Option<Arc<CaveMap>>,
    pub(super) player_cave: Option<Arc<PlayerCave>>,
    /// The sprite and the ground atlases' pages, which place the instances on them.
    pub(super) art_pages: (ArtPageGeometry, ArtPageGeometry),
}

/// The multis placed in a chunk, with the parts drawn.
pub(super) type ChunkMultis = Vec<(PlacedMulti, Vec<MultiPart>)>;

/// The build of a chunk, with copies of what it reads.
pub(super) struct StaticChunkJob {
    pub(super) key: StaticChunkBatchKey,
    /// The cache's generation (`StaticChunkRenderCache::generation`) the chunk is built for.
    pub(super) generation: u64,
    /// The tile atlas's `content_revision` the land was copied at.
    pub(super) land_revision: u64,
    pub(super) frame: StaticCollectFrameConfig,
    pub(super) shared: Arc<StaticBuildShared>,
    /// The cells of the tile atlas the build reads.
    pub(super) land: LandSnapshot,
    pub(super) multis: ChunkMultis,
    /// The placed tiles the build reads (`statics_collect::chunk_placed_cells`), and the `PlacedObjects::revision` they
    /// were copied at.
    pub(super) placed: Vec<PlacedTile>,
    pub(super) placed_revision: u64,
    /// The map package's land of the chunk's map.
    pub(super) own_land: PackageLand,
    /// The statics store of the chunk's map, when the builder's is of another map or other item routes.
    pub(super) store: Option<LazyStaticsStore>,
}

struct StaticChunkBuilt {
    key: StaticChunkBatchKey,
    generation: u64,
    land_revision: u64,
    /// The `CavesRes::revision` of the caves the chunk was built from (`StaticCollectFrameConfig::caves_revision`).
    caves_revision: u64,
    /// The `PlacedObjects::revision` of the placed tiles the chunk was built from (`StaticChunkJob::placed_revision`).
    placed_revision: u64,
    chunk: CachedStaticChunk,
}

/// What builds the chunks keeps from build to build, in the lane or, in the tests, on the collection's thread.
#[derive(Default)]
struct StaticChunkWorker {
    /// The statics stores, by map (`LazyStaticsStore::fork`).
    stores: HashMap<u32, LazyStaticsStore>,
    surface_resolution_cache: StaticSurfaceLikeResolutionCache,
    /// The generation the resolution cache was filled at: a later one may read other packages, and empties it.
    generation: u64,
}

impl StaticChunkWorker {
    fn build(&mut self, job: StaticChunkJob) -> StaticChunkBuilt {
        let StaticChunkJob {
            key, generation, land_revision, frame, shared, land, multis, placed, placed_revision, own_land, store,
        } = job;
        if let Some(store) = store {
            self.stores.insert(key.map_id, store);
        }
        if generation != self.generation {
            self.surface_resolution_cache = default();
            self.generation = generation;
        }
        let store = self.stores.get_mut(&key.map_id).expect("the first build of a map's chunks brings its store");
        let chunk = build_static_chunk(key, frame, &shared, &land, (&multis, &placed), own_land, store,
            &mut self.surface_resolution_cache);
        let caves_revision = frame.caves_revision;
        StaticChunkBuilt { key, generation, land_revision, caves_revision, placed_revision, chunk }
    }

    /// Drops the package chunks its stores hold idle past `timeout`, but those of the blocks in view (`view`, on the
    /// map `map_id`), which a build may read again; returns how many it dropped.
    fn evict_idle(&mut self, map_id: u32, view: &[BlockRanges], timeout: Duration) -> usize {
        if let Some(store) = self.stores.get_mut(&map_id) {
            for (blocks_x, blocks_y) in view {
                store.touch_blocks(blocks_x.clone(), blocks_y.clone());
            }
        }
        self.stores.values_mut().map(|store| store.evict_idle(timeout)).sum()
    }
}

/// Map blocks, as x and y ranges in block units (`VisibleLandChunkTargets::read_blocks`).
pub(super) type BlockRanges = (RangeInclusive<i32>, RangeInclusive<i32>);

/// Drops the statics idle past `IDLE_WORLD_DATA_TIMEOUT` on every map, but those in view, as the map blocks are: the
/// package chunks the world's stores (`StaticsStoreRes`) and the builds' stores read, and the chunks built that the
/// view left (`StaticChunkRenderCache::prune_idle`). The view's statics are marked read first, as a still view may not
/// read them for longer than the timeout; the others are read again when wanted, the same as before.
pub(super) fn sys_evict_idle_statics(
    statics_res: Res<StaticsStoreRes>,
    scene_state: Res<SceneStateData>,
    visible_land: Res<VisibleLandChunkTargets>,
    mut builder: ResMut<StaticChunkBuilder>,
    mut cache: ResMut<StaticChunkRenderCache>,
) {
    let started = Instant::now();
    let map_id = scene_state.map_id;
    let view = visible_land.read_blocks(map_id);
    let mut evicted = 0;
    // Locked, not taken mutably: a change of the resource tells its readers that the statics changed.
    for (store_map, store) in statics_res.0.iter().enumerate() {
        let Some(store) = store else { continue };
        let mut store = store.lock();
        if store_map as u32 == map_id {
            for (blocks_x, blocks_y) in &view {
                store.touch_blocks(blocks_x.clone(), blocks_y.clone());
            }
        }
        evicted += store.evict_idle(IDLE_WORLD_DATA_TIMEOUT);
    }
    let pruned = cache.prune_idle();
    if evicted + pruned > 0 {
        crate::app::allocator::note_world_data_freed();
        console_logger::one(LogSev::Info, LogAbout::Performance, &format!(
            "Evicted {evicted} idle statics chunks from the statics stores and {pruned} static chunks out of view from \
            the render cache in {} µs.", started.elapsed().as_micros()));
    }
    builder.evict_idle(map_id, view, IDLE_WORLD_DATA_TIMEOUT);
}

/// A build's chunk, or the panic it ended in, which `receive` raises on the main thread.
type BuildOutcome = Result<StaticChunkBuilt, Box<dyn std::any::Any + Send>>;

enum StaticChunkRunner {
    Lane {
        lane: Lane<StaticChunkWorker>,
        built_sender: mpsc::Sender<BuildOutcome>,
        built: Mutex<mpsc::Receiver<BuildOutcome>>,
    },
    /// Builds as the jobs are sent, for the tests.
    #[cfg(test)]
    Inline { worker: Mutex<StaticChunkWorker>, built: Vec<StaticChunkBuilt> },
}

/// Builds the static chunks on a lane of the background pool, one at a time, in the order sent.
#[derive(Resource)]
pub struct StaticChunkBuilder {
    runner: StaticChunkRunner,
    /// The chunks sent and not back yet.
    in_flight: HashSet<StaticChunkBatchKey>,
    /// The item routes revision of the store sent for each map.
    sent_stores: HashMap<u32, u64>,
    /// The lights sent, by their signature (`static_light_signature`), and the empty lights.
    lights: Option<(u64, Arc<RenderStaticLightInstances>)>,
    no_lights: Arc<RenderStaticLightInstances>,
    /// The signature of the lights of a map, kept while the lights stay unchanged (`light_signature`).
    light_signature: Option<(u32, u64)>,
    /// The terrain parameters sent, by their `EcTerrainBases::sources_revision`.
    terrain: Option<(u64, Arc<[Option<EcTerrainParams>]>)>,
}

impl StaticChunkBuilder {
    pub fn spawn() -> Self {
        let (built_sender, built) = mpsc::channel();
        let lane = Lane::new("static chunk build", StaticChunkWorker::default());
        Self::with_runner(StaticChunkRunner::Lane { lane, built_sender, built: Mutex::new(built) })
    }

    #[cfg(test)]
    pub(super) fn inline() -> Self {
        Self::with_runner(StaticChunkRunner::Inline { worker: default(), built: Vec::new() })
    }

    fn with_runner(runner: StaticChunkRunner) -> Self {
        Self {
            runner,
            in_flight: HashSet::new(),
            sent_stores: HashMap::new(),
            lights: None,
            no_lights: default(),
            light_signature: None,
            terrain: None,
        }
    }

    /// The lights of the signature `signature` (`static_light_signature`), the same as sent before while it holds;
    /// none without one, the local lights off.
    pub(super) fn lights(&mut self, signature: Option<u64>, lights: &RenderStaticLightInstances)
        -> Arc<RenderStaticLightInstances> {
        let Some(signature) = signature else {
            return self.no_lights.clone();
        };
        match &self.lights {
            Some((sent, lights)) if *sent == signature => lights.clone(),
            _ => self.lights.insert((signature, Arc::new(lights.clone()))).1.clone(),
        }
    }

    /// The signature of the lights of the map `map_id` (`static_light_signature`), worked out again only when the map
    /// or the lights changed (`lights_changed`), which the collection would otherwise do every frame.
    pub(super) fn light_signature(&mut self, map_id: u32, lights: &RenderStaticLightInstances, lights_changed: bool)
        -> u64 {
        match self.light_signature {
            Some((map, signature)) if map == map_id && !lights_changed => signature,
            _ => self.light_signature.insert((map_id, static_light_signature(lights, map_id))).1,
        }
    }

    /// The terrain parameters of `bases`, the same as sent before while their revision holds.
    pub(super) fn terrain(&mut self, bases: Option<&EcTerrainBases>) -> Option<Arc<[Option<EcTerrainParams>]>> {
        let bases = bases?;
        let revision = bases.sources_revision();
        if self.terrain.as_ref().is_none_or(|(sent, _)| *sent != revision) {
            self.terrain = Some((revision, Arc::from(bases.params.as_slice())));
        }
        self.terrain.as_ref().map(|(_, params)| params.clone())
    }

    /// Sends the builds of the `keys` not current in the cache (`StaticChunkRenderCache::is_current`) nor sent yet, nearest
    /// the centre of `keys` first, while fewer than `MAX_STATIC_CHUNK_BUILDS_IN_FLIGHT` are out. `make_job` makes a build;
    /// the first of a map, or after its item routes changed (`item_routes_revision`), brings a fork of `store`.
    pub(super) fn send(
        &mut self,
        cache: &StaticChunkRenderCache,
        keys: &[StaticChunkBatchKey],
        store: &Mutex<LazyStaticsStore>,
        item_routes_revision: u64,
        mut make_job: impl FnMut(StaticChunkBatchKey) -> StaticChunkJob,
    ) {
        let room = MAX_STATIC_CHUNK_BUILDS_IN_FLIGHT.saturating_sub(self.in_flight.len());
        let mut wanted = keys.iter().copied()
            .filter(|key| !cache.is_current(key) && !self.in_flight.contains(key))
            .collect::<Vec<_>>();
        if room == 0 || wanted.is_empty() {
            return;
        }
        let centre = |key: &StaticChunkBatchKey| Vec2::new(key.gx as f32, key.gy as f32) + Vec2::splat(key.scale as f32 / 2.0);
        let view_centre = keys.iter().map(centre).sum::<Vec2>() / keys.len() as f32;
        wanted.sort_by(|a, b| centre(a).distance_squared(view_centre).total_cmp(&centre(b).distance_squared(view_centre)));
        for key in wanted.into_iter().take(room) {
            let mut job = make_job(key);
            if self.sent_stores.insert(key.map_id, item_routes_revision) != Some(item_routes_revision) {
                job.store = Some(store.lock().fork());
            }
            self.in_flight.insert(key);
            match &mut self.runner {
                StaticChunkRunner::Lane { lane, built_sender, .. } => {
                    let built_sender = built_sender.clone();
                    lane.submit(background_pool(), Priority::Visible, move |worker| {
                        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| worker.build(job)));
                        let _ = built_sender.send(outcome);
                    });
                }
                #[cfg(test)]
                StaticChunkRunner::Inline { worker, built } => built.push(worker.get_mut().build(job)),
            }
        }
    }

    /// Drops the package chunks the builds' stores hold idle past `timeout`, but those in view (`view`, on the map
    /// `map_id`): on the lane when it has no build to run, logging how many and how long it took.
    pub(super) fn evict_idle(&mut self, map_id: u32, view: Vec<BlockRanges>, timeout: Duration) {
        let evict = move |worker: &mut StaticChunkWorker| {
            let started = Instant::now();
            let evicted = worker.evict_idle(map_id, &view, timeout);
            if evicted > 0 {
                crate::app::allocator::note_world_data_freed();
                console_logger::one(LogSev::Info, LogAbout::Performance, &format!(
                    "Evicted {evicted} idle statics chunks from the static chunk builds' stores in {} µs.",
                    started.elapsed().as_micros()));
            }
        };
        match &mut self.runner {
            StaticChunkRunner::Lane { lane, .. } => lane.submit(background_pool(), Priority::Idle, evict),
            #[cfg(test)]
            StaticChunkRunner::Inline { worker, .. } => evict(worker.get_mut()),
        }
    }

    /// Takes the chunks built into `cache`, but those built for an earlier generation (`StaticChunkRenderCache::insert_built`).
    pub(super) fn receive(&mut self, cache: &mut StaticChunkRenderCache,
        sources: (&TileAtlas, &CavesRes, &PlacedObjects), visible_tick: u64) {
        let mut take = |built: StaticChunkBuilt| {
            self.in_flight.remove(&built.key);
            if built.generation == cache.generation() {
                cache.insert_built(built.key, built.chunk,
                    (built.land_revision, built.caves_revision, built.placed_revision), sources, visible_tick);
            }
        };
        match &mut self.runner {
            // The runner holds a sender, so the channel never disconnects.
            StaticChunkRunner::Lane { built, .. } => while let Ok(outcome) = built.get_mut().try_recv() {
                match outcome {
                    Ok(chunk) => take(chunk),
                    Err(panic) => std::panic::resume_unwind(panic),
                }
            },
            #[cfg(test)]
            StaticChunkRunner::Inline { built, .. } => built.drain(..).for_each(take),
        }
    }
}
