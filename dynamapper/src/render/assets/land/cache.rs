//! GPU texture array LRU cache supporting two texture sizes
//! Each texture_id can be either small or big and is mapped accordingly


use super::routing::{
    land_id_of_row, LandRouteRequest, LandRowMap, LandRoutes, LandTileAvailability, LandTileRoute, MissingLandIds,
    LAND_ROUTE_ROW_COUNT, LAND_ROUTE_TILE_COUNT,
};
use super::texture_array;
use crate::{
    content::land_routes::{AreaRoutes, LandRoute},
    settings::LandTextureSource,
    console_logger::{self, LogAbout, LogSev},
};
use bevy::prelude::*;
// use bevy::render::render_resource::*;
use bevy::render::extract_resource::ExtractResource;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{
    Buffer as RenderBuffer, BufferDescriptor, BufferUsages, CommandEncoderDescriptor,
};
use bevy::render::renderer::RenderDevice;
use bevy::render::renderer::RenderQueue;
use bevy::render::texture::GpuImage;
use bevy::render::Extract;
use crate::app::background::{background_pool, Priority};
use std::{
    collections::VecDeque,
    sync::Arc,
    time::{Duration, Instant},
};
use udd_assets::bc7::{TextureUploadLayout, VramTextureFormat};
use uocf::classic::land_texture::LandTextureSize;

#[derive(Resource, Clone, ExtractResource)]
#[extract_app(bevy::render::RenderApp)]
pub struct TextureArrayImageHandles {
    pub small: Handle<Image>,
    pub big: Handle<Image>,
}

#[derive(Clone)]
pub struct TextureArrayUpload {
    pub generation: u64,
    pub size: LandTextureSize,
    pub layer: u32,
    pub bytes: std::sync::Arc<[u8]>,
    pub upload_layout: TextureUploadLayout,
}

#[derive(Resource, Default)]
pub struct RenderTextureArrayUploads(pub Vec<TextureArrayUpload>);

const CACHE_EVICT_AFTER: Duration = Duration::from_secs(300);
const FALLBACK_BLACK_LAYER: u32 = 0;
/// Number of textures to process per task in `precache_textures_parallel`.
/// Larger batches reduce task scheduling overhead and channel sends.
const PRECACHE_BATCH_SIZE: usize = 256;

#[derive(Clone, Copy, Debug)]
pub struct LandTextureEntry {
    pub layer: u32,
    pub last_touch: Instant,
}

/// A single TextureArray data (we use one for each size)
pub struct LandTextureArrayWrapper {
    pub image_handle: Handle<Image>,
    pub active_layers: u32,
    pub max_layers: u32,
    pub requested_resize_to: Option<u32>,
    pub last_requested_resize_logged: Option<u32>,
    free_layers: Vec<u32>,
    lru: VecDeque<u16>, // texture_id queue
    /// Timestamp of the last time usage was above `RESOURCE_SHRINK_THRESHOLD`.
    pub last_high_usage_instant: Instant,
}
impl LandTextureArrayWrapper {
    fn new(image_handle: Handle<Image>, initial_layers: u32, max_layers: u32) -> Self {
        Self {
            image_handle,
            active_layers: initial_layers,
            max_layers,
            requested_resize_to: None,
            last_requested_resize_logged: None,
            // Reserve layer 0 as a permanent black fallback tile.
            free_layers: (1..initial_layers).rev().collect(),
            lru: VecDeque::default(),
            last_high_usage_instant: Instant::now(),
        }
    }

    /// Number of layers currently in use (allocated – free).
    pub fn used_layers(&self) -> u32 {
        self.active_layers - self.free_layers.len() as u32
    }
}

#[derive(Resource)]
pub struct LandTextureCache {
    preferred_source: LandTextureSource,
    upload_generation: u64,
    pub small: LandTextureArrayWrapper,
    pub big: LandTextureArrayWrapper,
    pub entry_by_id: Vec<Option<(LandTextureSize, LandTextureEntry)>>,
    pub pinned_visible_bits: Vec<u64>,
    pub visible_hint_count: usize,
    pub pending_uploads: Vec<TextureArrayUpload>,
    pub upload_receiver: std::sync::Mutex<std::sync::mpsc::Receiver<TextureArrayUpload>>,
    pub upload_sender: std::sync::mpsc::Sender<TextureArrayUpload>,

    // Optional UDDP sources
    pub tex_art_cc: Option<Arc<udd_assets::tex_art_cc::TexArtCcPackage>>,
    pub tex_land_cc: Option<Arc<udd_assets::tex_land_cc::TexLandCcPackage>>,
    pub tex_art_ec: Option<Arc<udd_assets::tex_art_ec::TexArtEcPackage>>,
    pub tex_land_ec: Option<Arc<udd_assets::tex_land_ec::TexLandEcPackage>>,
    /// The Kingdom Reborn land of tex_land_ec.uddp, in the EC land layout; drawn in place of `tex_land_ec` under the Kingdom Reborn land source.
    pub tex_land_kr: Option<Arc<udd_assets::tex_land_ec::TexLandEcPackage>>,

    /// What the Classic source holds per land id, fixed at setup: its texmap (`tex_land_cc` slot id) and its land art.
    classic_land: ClassicLandIndex,
    /// The source each lookup row draws from under the preferred source ([`Self::resolve_routes`]): each land id,
    /// and the area rows of [`Self::area_land_ids`].
    routes: LandRoutes,
    /// The route file's land routes, by land id, in front of the chain, outside the route profile's areas and inside
    /// them; their source is the preferred one where the file names none. `outside` is empty when the file routes no
    /// land id there, `inside` `None` when the areas route no land id otherwise.
    land_routes: AreaRoutes<Vec<Option<LandRoute>>>,
    /// The land ids the areas route otherwise than outside them, each with an area row (`routing::LandRowMap`);
    /// `None` when there is none.
    area_land_ids: Option<Arc<[bool]>>,
    /// The generation of the row maps [`Self::land_rows`] gives, counted up whenever [`Self::set_land_routes`]
    /// changes them: the lookup rows kept with each map block are found again under another
    /// (`world::maps::MapPlane::block_land_rows`).
    land_rows_generation: u64,
    /// The revision of the route file and profile [`Self::land_routes`] comes from (`route_file::RouteFileRes`).
    pub land_routes_revision: u64,
    /// Land ids drawn with the missing-texture pattern that the log has named since the routes were resolved.
    pub missing_land_ids: MissingLandIds,
    /// Where the runtime packages were looked for, named by the missing-package notice.
    pub udd_folder: std::path::PathBuf,
    /// The in-window notices of a missing selected land package and of land routes not drawn as written, shown once
    /// the world is on screen.
    pub pending_land_notices: Vec<String>,
    /// The land page atlas the land material binds, its pages loaded as the land drawn needs them (page_atlas.rs).
    pub land_pages: Option<super::page_atlas::LandPageAtlas>,
    /// The atlas of a source switch, loading the pages of the land in view before it replaces `land_pages`
    /// (land.rs `sys_advance_land_page_switch`).
    pub incoming_land_pages: Option<super::page_atlas::LandPageAtlas>,
}

/// What the Classic source holds for each land id. Classic land draws its texmap: the tiledata texture id, or the
/// land id itself when that is 0 (the Classic client's `TexID == 0` case). Land without a texmap draws its land art,
/// as `LandView.Draw` does in the Classic client.
#[derive(Clone, Debug, Default)]
pub struct ClassicLandIndex {
    texmap_ids: Vec<Option<u32>>,
    art: Vec<bool>,
    /// Per texmap id, whether a land id drawing it is a built surface ([`is_built_land_name`]).
    built_texmaps: Vec<bool>,
}

/// The tiledata names of the land built rather than grown: floors, flagstones, brick. Their texmaps lay out patterns
/// (borders, tile grids, planks) that end exactly at the cell's edge, so the optional Classic terrain transitions leave
/// them hard, as the Enhanced Client keeps its floors (docs/agent_notes/terrain_transition_controls.md). Cobblestone
/// roads have no pattern to break and fade into the ground beside them.
const BUILT_LAND_NAMES: &[&str] = &["brick", "flagstone", "marble", "planks", "sand stone", "stone", "stone_paver",
    "tile", "wooden floor"];
/// The prefix of the tiledata names of the same land drawn worn ("decimated_dirt").
const DECIMATED_LAND_NAME_PREFIX: &str = "decimated_";
/// The length of a tiledata name field: a name this long may have been cut short ("decimated_cobbleston").
const TILEDATA_NAME_LENGTH: usize = 20;

/// Whether the land tiledata name `name` is a built surface's ([`BUILT_LAND_NAMES`]), worn or not, its end cut by the
/// name field or not.
pub fn is_built_land_name(name: &str) -> bool {
    let base = name.strip_prefix(DECIMATED_LAND_NAME_PREFIX).unwrap_or(name);
    let cut = name.len() >= TILEDATA_NAME_LENGTH;
    !base.is_empty() && BUILT_LAND_NAMES.iter().any(|built| {
        built.eq_ignore_ascii_case(base) || (cut && built.len() > base.len()
            && built.as_bytes()[..base.len()].eq_ignore_ascii_case(base.as_bytes()))
    })
}

impl ClassicLandIndex {
    pub fn new(
        tilemeta: Option<&udd_assets::tilemeta::TileMetaPackage>,
        tex_land_cc: Option<&udd_assets::tex_land_cc::TexLandCcPackage>,
        tex_art_cc: Option<&udd_assets::tex_art_cc::TexArtCcPackage>,
    ) -> Self {
        let texmap_ids: Vec<Option<u32>> = (0..LAND_ROUTE_TILE_COUNT as u32).map(|id| {
            let texture_id = tilemeta.and_then(|meta| meta.land_tiles().get(id as usize))
                .map(|tile| u32::from(tile.texture_id)).filter(|&texture_id| texture_id != 0).unwrap_or(id);
            tex_land_cc?.present_slot(texture_id).map(|_| texture_id)
        }).collect();
        let art = (0..LAND_ROUTE_TILE_COUNT as u32).map(|id| tex_art_cc.and_then(|art| art.present_slot(id))
            .is_some_and(|slot| slot.is_land() && slot.width != 0 && slot.height != 0)).collect();
        let mut built_texmaps = vec![false; LAND_ROUTE_TILE_COUNT];
        for (tile, texmap_id) in tilemeta.map_or(&[][..], |meta| meta.land_tiles()).iter().zip(&texmap_ids) {
            if let Some(built) = texmap_id.and_then(|id| built_texmaps.get_mut(id as usize)) {
                *built |= is_built_land_name(tile.name_ascii());
            }
        }
        Self { texmap_ids, art, built_texmaps }
    }

    /// Whether the texmap `texmap_id` is drawn for a built surface's land ([`is_built_land_name`]).
    pub fn texmap_is_built(&self, texmap_id: u32) -> bool {
        self.built_texmaps.get(texmap_id as usize).copied().unwrap_or(false)
    }

    /// The `tex_land_cc` slot id `land_id` draws, if it has a texmap.
    pub fn texmap_id(&self, land_id: u32) -> Option<u32> {
        self.texmap_ids.get(land_id as usize).copied().flatten()
    }

    pub fn has_art(&self, land_id: u32) -> bool {
        self.art.get(land_id as usize).copied().unwrap_or(false)
    }
}

/// Whether an EC-layout land package draws `land_id`: its definition resolves to a runtime slot with texels.
pub fn enhanced_land_has_tile(package: &udd_assets::tex_land_ec::TexLandEcPackage, land_id: u32) -> bool {
    package.resolve_effective_runtime_slot_id(land_id).and_then(|slot| package.present_slot(slot))
        .is_some_and(|slot| slot.width > 0 && slot.height > 0)
}

pub fn sys_drain_texture_upload_tasks(mut cache: ResMut<LandTextureCache>) {
    let mut batch = Vec::new();
    {
        let receiver = cache.upload_receiver.lock().unwrap();
        while let Ok(upload) = receiver.try_recv() {
            if upload.generation == cache.upload_generation {
                batch.push(upload);
            }
        }
    }
    cache.pending_uploads.extend(batch);
}

fn prepare_texture_upload_bytes(
    raw_rgba8: std::sync::Arc<[u8]>,
    texture_size: LandTextureSize,
) -> (std::sync::Arc<[u8]>, TextureUploadLayout) {
    let upload_layout =
        VramTextureFormat::Rgba8UnormSrgb.upload_layout(texture_array::texture_extent(texture_size));
    (raw_rgba8, upload_layout)
}

/// Load a land tile straight from the CC **art** package (`tex_art_cc`) — the 44x44 land art
/// baked into `art.mul` — as an alternative source to the `tex_land_cc` texmaps the default
/// land path uses.
///
/// INTENTIONALLY NOT WIRED IN: the live loader
/// (`try_load_tile_from_packages_with_sources`) never calls this, so CC land always resolves
/// through `tex_land_cc`. Keeping the art-based path dark keeps land-texture debugging simple;
/// a user-facing switch will select it later. It is implemented fully so that switch only has to
/// call it. Assumptions the future caller should revisit before enabling:
/// - `texture_id` is treated as a CC **art** slot id (`art_id`), not a texmap id — the two id
///   spaces differ, so the switch must feed the land-art graphic id, not the tiledata texmap id.
/// - The art tile (typically 44x44, larger when upscaled at pack time) is copied top-left into a
///   zeroed texmap-sized buffer (Small 64x64 when it fits, else Big 128x128), matching the
///   `resize_rgba_nearest` convention used for the aux atlas. It is neither centered nor scaled
///   onto the cell diamond, which the stretched land mesh will eventually want.
#[allow(dead_code)] // Kept for the land-art switch above.
fn try_load_cc_land_tile(
    texture_id: u16,
    cc: Option<&Arc<udd_assets::tex_art_cc::TexArtCcPackage>>,
) -> Option<(LandTextureSize, Arc<[u8]>, TextureUploadLayout)> {
    let cc = cc?;
    let slot = *cc.present_slot(texture_id as u32)?;
    if !slot.is_land() {
        return None;
    }
    let (src_w, src_h) = (u32::from(slot.width), u32::from(slot.height));
    if src_w == 0 || src_h == 0 {
        return None;
    }

    // Decode the slot's own RGBA sub-rect (handles both RGBA8888 and BC7 pages).
    let tile_rgba = cc.get_pixel_data(texture_id as u32)?;

    // Choose the smallest texmap size the art tile fits into (clamp oversize art to Big), then
    // copy it top-left into a zeroed buffer — the same crop/pad convention as resize_rgba_nearest.
    let size = if src_w <= LandTextureSize::SMALL_X && src_h <= LandTextureSize::SMALL_Y {
        LandTextureSize::Small
    } else {
        LandTextureSize::Big
    };
    let (dst_w, dst_h) = size.dimensions();
    let (copy_w, copy_h) = (src_w.min(dst_w), src_h.min(dst_h));
    let mut dst = vec![0u8; (dst_w * dst_h * 4) as usize];
    for row in 0..copy_h {
        let src_start = (row * src_w * 4) as usize;
        let dst_start = (row * dst_w * 4) as usize;
        let width_bytes = (copy_w * 4) as usize;
        dst[dst_start..dst_start + width_bytes]
            .copy_from_slice(&tile_rgba[src_start..src_start + width_bytes]);
    }

    let (bytes, layout) = prepare_texture_upload_bytes(Arc::from(dst), size);
    Some((size, bytes, layout))
}

fn try_load_tile_from_packages_with_sources(
    texture_id: u16,
    _preferred_source: LandTextureSource,
    _tex_art_cc: Option<&Arc<udd_assets::tex_art_cc::TexArtCcPackage>>,
    tex_land_cc: Option<&Arc<udd_assets::tex_land_cc::TexLandCcPackage>>,
    _tex_land_ec: Option<&Arc<udd_assets::tex_land_ec::TexLandEcPackage>>,
) -> Option<(LandTextureSize, Arc<[u8]>, TextureUploadLayout)> {
    if let Some(pkg) = tex_land_cc {
        if let Some(size) = pkg.get_texture_size(texture_id as u32) {
            if let Some(raw_rgba8) = pkg.get_pixel_data_arc(texture_id as u32) {
                let (bytes, layout) = prepare_texture_upload_bytes(raw_rgba8, size);
                return Some((size, bytes, layout));
            }
        }
    }
    None
}

impl LandTextureCache {
    pub const MAX_TILE_ID: usize = 65536;
    /// Shift by 6 is equivalent to division by 64 (the number of bits in a `u64`).
    pub const TILE_ID_WORD_SHIFT: u8 = 6;
    /// Masking with 63 (0x3F) is equivalent to modulo 64.
    pub const TILE_ID_BIT_MASK: usize = 63;
    pub const TILE_BITSET_SIZE: usize = Self::MAX_TILE_ID >> Self::TILE_ID_WORD_SHIFT;
    // Preload mode must use a stable group order so layer assignment stays deterministic
    // across bookkeeping, upload scheduling, and any future debugging tools.
    pub fn new(
        small_tex_image_handle: Handle<Image>,
        big_tex_image_handle: Handle<Image>,
        small_initial_layers: u32,
        big_initial_layers: u32,
        preferred_source: LandTextureSource,
    ) -> Self {
        let (upload_sender, upload_receiver) = std::sync::mpsc::channel();
        Self {
            preferred_source,
            upload_generation: 0,
            small: LandTextureArrayWrapper::new(
                small_tex_image_handle,
                small_initial_layers,
                texture_array::TEXARRAY_SMALL_MAX_TILE_LAYERS,
            ),
            big: LandTextureArrayWrapper::new(
                big_tex_image_handle,
                big_initial_layers,
                texture_array::TEXARRAY_BIG_MAX_TILE_LAYERS,
            ),
            entry_by_id: vec![None; Self::MAX_TILE_ID],
            pinned_visible_bits: vec![0u64; Self::TILE_BITSET_SIZE],
            visible_hint_count: 0,
            pending_uploads: Vec::new(),
            upload_receiver: std::sync::Mutex::new(upload_receiver),
            upload_sender,
            tex_art_cc: None,
            tex_land_cc: None,
            tex_art_ec: None,
            tex_land_ec: None,
            tex_land_kr: None,
            classic_land: ClassicLandIndex::default(),
            routes: LandRoutes::resolve(preferred_source, |_| false, |_| LandTileAvailability::default(), |_| None,
                |_, _| None),
            land_routes: AreaRoutes::default(),
            area_land_ids: None,
            land_rows_generation: 0,
            land_routes_revision: 0,
            missing_land_ids: MissingLandIds::default(),
            udd_folder: std::path::PathBuf::new(),
            pending_land_notices: Vec::new(),
            land_pages: None,
            incoming_land_pages: None,
        }
    }

    pub fn preferred_source(&self) -> LandTextureSource {
        self.preferred_source
    }

    /// The EC-layout land package the land page atlas holds: tex_land_ec.uddp or its Kingdom Reborn land, the first loaded
    /// one of the preferred source's chain; `None` under the Classic source or when neither is loaded.
    pub fn atlas_enhanced_land(&self) -> Option<&Arc<udd_assets::tex_land_ec::TexLandEcPackage>> {
        self.enhanced_land_for(self.routes.atlas())
    }

    /// The other EC-layout land package some ids are drawn from, whose pages join the land page atlas; `None` when
    /// the atlas package draws every EC-layout id.
    pub fn secondary_enhanced_land(&self) -> Option<(LandTextureSource, &Arc<udd_assets::tex_land_ec::TexLandEcPackage>)> {
        let atlas = self.routes.atlas();
        LandTextureSource::ALL.into_iter()
            .filter(|&source| source.uses_enhanced_land() && source != atlas)
            .find(|&source| self.ids_drawn_from(LandTileRoute::Enhanced(source)).next().is_some())
            .and_then(|source| Some((source, self.enhanced_land_for(source)?)))
    }

    /// The lookup rows drawn through `route`, with the land id each draws there.
    pub fn ids_drawn_from(&self, route: LandTileRoute) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.routes.ids_drawn_from(route).map(|(row, target)| (row, target.id))
    }

    /// The EC-layout land package `land_id` (a lookup row) is drawn from, if it is routed to one, and the land id it
    /// draws there.
    pub fn routed_enhanced_land(&self, land_id: u32) -> Option<(&Arc<udd_assets::tex_land_ec::TexLandEcPackage>, u32)> {
        let target = self.routes.target(land_id);
        match target.route {
            LandTileRoute::Enhanced(source) => Some((self.enhanced_land_for(source)?, target.id)),
            _ => None,
        }
    }

    /// The land page lookup row that lookup row `row` draws from: `row` under an EC-layout route, its texmap's under a
    /// Classic texmap route and the Classic atlas; `None` for a row drawn from elsewhere (the texmap arrays, the Classic
    /// land art) or not drawn, as `draw_mesh` packs it.
    pub fn land_page_row(&self, row: u32) -> Option<u32> {
        match self.routes.route(row) {
            LandTileRoute::Enhanced(_) => Some(row),
            LandTileRoute::ClassicTexmap if !self.routes.atlas().uses_enhanced_land() => {
                let target = self.classic_target(row);
                if target == crate::render::assets::tile_atlas::LAND_NODRAW_ID {
                    return None;
                }
                self.classic_land.texmap_id(target)
            }
            _ => None,
        }
    }

    /// Whether the land page atlas holds the pages lookup rows `rows` draw (`land_page_row`), which it starts loading
    /// otherwise; never during a source switch, whose chunks wait for the new atlas.
    pub fn request_land_pages(&mut self, rows: impl IntoIterator<Item = u32>, now: std::time::Instant) -> bool {
        if self.incoming_land_pages.is_some() {
            return false;
        }
        self.land_pages.as_mut().is_none_or(|atlas| atlas.request_rows(rows, now))
    }

    /// The land page atlases: the one bound and the one a source switch loads.
    pub fn land_page_atlases(&self) -> Vec<&super::page_atlas::LandPageAtlas> {
        self.land_pages.iter().chain(&self.incoming_land_pages).collect()
    }

    /// The land id whose Classic texmap or art `land_id` (a lookup row) draws: its route's target.
    pub fn classic_target(&self, land_id: u32) -> u32 {
        self.routes.target(land_id).id
    }

    /// Takes the route file's land routes of `revision`; returns whether they differ from the routes taken before.
    pub fn set_land_routes(&mut self, mut land_routes: AreaRoutes<Vec<Option<LandRoute>>>, revision: u64) -> bool {
        self.land_routes_revision = revision;
        // No route at all reads as the empty table, which `new` starts with.
        if land_routes.outside.iter().all(Option::is_none) {
            land_routes.outside = Vec::new();
        }
        let changed = land_routes != self.land_routes;
        if changed {
            // The row maps read the areas and the ids routed otherwise inside them, which change only here.
            self.land_rows_generation += 1;
            self.area_land_ids = land_routes.inside.as_ref().map(|inside| {
                (0..LAND_ROUTE_TILE_COUNT).map(|id| {
                    inside.get(id).copied().flatten() != land_routes.outside.get(id).copied().flatten()
                }).collect::<Arc<[bool]>>()
            }).filter(|ids| ids.iter().any(|&differs| differs));
        }
        self.land_routes = land_routes;
        changed
    }

    /// The generation of the row maps [`Self::land_rows`] gives ([`Self::set_land_routes`] counts it up).
    pub fn land_rows_generation(&self) -> u64 {
        self.land_rows_generation
    }

    /// Which lookup row each cell of the map `map` draws (`routing::LandRowMap`).
    pub fn land_rows(&self, map: u32) -> LandRowMap {
        match &self.area_land_ids {
            Some(area_land_ids) => LandRowMap::new(Some(area_land_ids.clone()), self.land_routes.areas.on_map(map)),
            None => LandRowMap::default(),
        }
    }

    /// Whether the package of a land source is loaded.
    pub fn land_source_loaded(&self, source: LandTextureSource) -> bool {
        match source {
            LandTextureSource::Cc => self.tex_land_cc.is_some(),
            LandTextureSource::Ec | LandTextureSource::Kr => self.enhanced_land_for(source).is_some(),
        }
    }

    pub fn routes(&self) -> &LandRoutes {
        &self.routes
    }

    pub fn classic_land(&self) -> &ClassicLandIndex {
        &self.classic_land
    }

    pub fn set_classic_land(&mut self, classic_land: ClassicLandIndex) {
        self.classic_land = classic_land;
    }

    /// Routes every land id under the preferred source, the route file's routes in front of the chain, and forgets
    /// the missing ids already reported; returns the warnings to log: the rerouting summary, if any id is drawn from
    /// another source, and the routes not drawn as written.
    pub fn resolve_routes(&mut self) -> Vec<String> {
        let selected = self.preferred_source;
        // A terrain definition's first land id, per source, found once per definition.
        let terrain_land_ids = std::cell::RefCell::new(std::collections::HashMap::new());
        // The route a lookup row asks for: an area row's from inside the areas.
        let request = |row: u32| {
            let routes = match &self.land_routes.inside {
                Some(inside) if row as usize >= LAND_ROUTE_TILE_COUNT => inside,
                _ => &self.land_routes.outside,
            };
            routes.get(land_id_of_row(row) as usize).copied().flatten()
        };
        let row_count = if self.area_land_ids.is_some() { LAND_ROUTE_ROW_COUNT } else { LAND_ROUTE_TILE_COUNT };
        let routes = LandRoutes::resolve_rows(
            selected,
            |source| self.land_source_loaded(source),
            |id| LandTileAvailability {
                ec: self.tex_land_ec.as_deref().is_some_and(|package| enhanced_land_has_tile(package, id)),
                kr: self.tex_land_kr.as_deref().is_some_and(|package| enhanced_land_has_tile(package, id)),
                classic_texmap: self.classic_land.texmap_id(id).is_some(),
                classic_art: self.classic_land.has_art(id),
            },
            |row| request(row).map(|route| LandRouteRequest {
                source: route.source.unwrap_or(selected),
                target: route.target,
                line: route.line,
            }),
            |source, terrain| *terrain_land_ids.borrow_mut().entry((source as usize, terrain)).or_insert_with(|| {
                let package = self.enhanced_land_for(source)?;
                (0..LAND_ROUTE_TILE_COUNT as u32).find(|&id| {
                    package.resolve_material_decision(id).material_id == Some(terrain)
                        && enhanced_land_has_tile(package, id)
                })
            }),
            row_count,
        );
        self.routes = routes;
        self.missing_land_ids.clear();
        self.routes.summary().into_iter().chain(self.routes.route_report()).collect()
    }

    /// The EC-layout land package `source` draws, as [`Self::enhanced_land`] does for the preferred source.
    pub fn enhanced_land_for(&self, source: LandTextureSource) -> Option<&Arc<udd_assets::tex_land_ec::TexLandEcPackage>> {
        match source {
            LandTextureSource::Cc => None,
            LandTextureSource::Ec => self.tex_land_ec.as_ref(),
            LandTextureSource::Kr => self.tex_land_kr.as_ref(),
        }
    }

    pub fn set_preferred_source(&mut self, source: LandTextureSource) -> bool {
        if self.preferred_source == source {
            return false;
        }

        self.preferred_source = source;
        true
    }

    pub fn invalidate_all_cached_textures(&mut self) {
        self.entry_by_id.fill(None);
        self.pinned_visible_bits.fill(0);
        self.visible_hint_count = 0;

        for array in [&mut self.small, &mut self.big] {
            array.free_layers.clear();
            for layer in (1..array.active_layers).rev() {
                array.free_layers.push(layer);
            }
            array.lru.clear();
            array.requested_resize_to = None;
            array.last_requested_resize_logged = None;
            array.last_high_usage_instant = Instant::now();
        }
    }

    pub fn try_load_tile_from_packages(
        &self,
        texture_id: u16,
    ) -> Option<(LandTextureSize, Arc<[u8]>, TextureUploadLayout)> {
        try_load_tile_from_packages_with_sources(
            texture_id,
            self.preferred_source,
            self.tex_art_cc.as_ref(),
            self.tex_land_cc.as_ref(),
            self.tex_land_ec.as_ref(),
        )
    }

    /// Clears all pinned texture IDs.  Call when the entire chunk set is
    /// invalidated (scale change, map switch) so stale pins don’t prevent
    /// the LRU from reclaiming layers that are no longer atlas-referenced.
    pub fn clear_pinned_textures(&mut self) {
        self.pinned_visible_bits.fill(0);
    }

    /// Gets the layer for a single texture. If not resident, it will be loaded, causing an async GPU upload.
    pub fn get_texture_size_layer(
        &mut self,
        texmap_2d: &Arc<udd_assets::tex_land_cc::TexLandCcPackage>,
        texture_id: u16,
        now: Instant,
    ) -> (LandTextureSize, u32) {
        // If texture is already resident, just return its info.
        if let Some(entry) = &mut self.entry_by_id[texture_id as usize] {
            entry.1.last_touch = now;
            return (entry.0, entry.1.layer);
        }

        // Not resident: load metadata and attempt to allocate a cache layer.
        let package_source = self.try_load_tile_from_packages(texture_id);
        let texture_size = if let Some((size, _, _)) = &package_source {
            *size
        } else {
            texture_array::get_texmap_size_only(texture_id, texmap_2d)
        };

        let Some(layer) = self.allocate_layer(texture_size) else {
            // Expansion requested but not applied yet: render with black fallback layer.
            return (texture_size, FALLBACK_BLACK_LAYER);
        };

        // Clone the Arc only on the slow (cache-miss) path.
        let texmap_2d_arc = texmap_2d.clone();
        let sender = self.upload_sender.clone();
        let generation = self.upload_generation;

        let task = background_pool().spawn(Priority::Visible, "land texture", move || {
            let (tile_bytes, upload_layout) = if let Some((_, bytes, layout)) = package_source {
                (bytes, layout)
            } else {
                // Not in packages, fall back to TexMap2D (Classic .mul)
                let (_, raw_rgba8) =
                    texture_array::get_texmap_raw_data(texture_id, &texmap_2d_arc, now);
                prepare_texture_upload_bytes(raw_rgba8, texture_size)
            };

            let _ = sender.send(TextureArrayUpload {
                generation,
                layer,
                size: texture_size,
                bytes: tile_bytes,
                upload_layout,
            });
        });
        task.detach();

        // Update bookkeeping and return.
        self.update_bookkeeping(texture_id, texture_size, layer, now);
        (texture_size, layer)
    }

    /// Optimized batch pre-caching.
    /// Used during large scene loads to avoid main-thread stalls.
    pub fn precache_textures_parallel(
        &mut self,
        texture_ids: &[u16],
        texmap_2d: Arc<udd_assets::tex_land_cc::TexLandCcPackage>,
        now: Instant,
    ) {
        let generation = self.upload_generation;

        let mut to_upload: Vec<(u16, LandTextureSize, u32)> = Vec::new();
        let mut skipped_due_to_pressure = 0usize;

        for &id in texture_ids {
            if self.entry_by_id[id as usize].is_none() {
                let size = super::texture_array::get_texmap_size_only(id, &texmap_2d);
                let Some(layer) = self.allocate_layer(size) else {
                    skipped_due_to_pressure += 1;
                    continue;
                };

                self.update_bookkeeping(id, size, layer, now);
                to_upload.push((id, size, layer));
            }
        }

        if to_upload.is_empty() {
            return;
        }

        console_logger::one(
            LogSev::Info,
            LogAbout::Performance,
            &format!(
                "Pre-caching {} textures...",
                to_upload.len()
            ),
        );

        // Spawn one task per PRECACHE_BATCH_SIZE textures rather than one task per texture.
        // Reduces scheduling and allocation overhead by ~100x (100 spawns → 1).
        for chunk in to_upload.chunks(PRECACHE_BATCH_SIZE) {
            let chunk: Vec<(u16, LandTextureSize, u32)> = chunk.to_vec();
            let texmap_2d_arc = texmap_2d.clone();
            let sender = self.upload_sender.clone();
            let task = background_pool().spawn(Priority::Ahead, "land texture precache", move || {
                for (id, size, layer) in chunk {
                    let (_, rgba8) =
                        super::texture_array::get_texmap_raw_data(id, &texmap_2d_arc, now);
                    let (tile_bytes, upload_layout) = prepare_texture_upload_bytes(rgba8, size);
                    let _ = sender.send(TextureArrayUpload {
                        generation,
                        layer,
                        size,
                        bytes: tile_bytes,
                        upload_layout,
                    });
                }
            });
            task.detach();
        }

        if skipped_due_to_pressure > 0 {
            console_logger::one(
                LogSev::Warn,
                LogAbout::Performance,
                &format!(
                    "Skipped precache for {} textures this frame due to cache pressure (expansion pending).",
                    skipped_due_to_pressure
                ),
            );
        }
    }

    /// Allocates a layer for a new texture, handling LRU eviction if the array is full.
    fn allocate_layer(&mut self, texture_size: LandTextureSize) -> Option<u32> {
        let array = match texture_size {
            LandTextureSize::Small => &mut self.small,
            LandTextureSize::Big => &mut self.big,
        };

        if let Some(l) = array.free_layers.pop() {
            // Track high usage for shrink heuristic.
            let usage = array.used_layers() as f32 / array.active_layers.max(1) as f32;
            if usage > texture_array::RESOURCE_SHRINK_THRESHOLD {
                array.last_high_usage_instant = Instant::now();
            }
            return Some(l);
        }

        // 1) Prefer evicting oldest NON-visible texture.
        let lru_len = array.lru.len();
        for _ in 0..lru_len {
            let Some(oldest) = array.lru.pop_front() else {
                break;
            };
            let Some(val) = &self.entry_by_id[oldest as usize] else {
                continue;
            };

            if val.0 != texture_size {
                array.lru.push_back(oldest);
                continue;
            }

            let word = (oldest as usize) >> 6;
            let bit = (oldest as usize) & 63;
            if (self.pinned_visible_bits[word] & (1u64 << bit)) != 0 {
                array.lru.push_back(oldest);
                continue;
            }

            let victim_entry = self.entry_by_id[oldest as usize].take().unwrap();
            return Some(victim_entry.1.layer);
        }

        // 2) No evictable non-visible texture found: request GPU array expansion.
        let desired = ((self.visible_hint_count as f32) * 1.5).ceil() as u32;
        let geometric_target = array.active_layers.saturating_mul(2).min(array.max_layers);
        let exact_target = desired
            .max(array.active_layers.saturating_add(1))
            .next_power_of_two()
            .min(array.max_layers);
        let target_layers = geometric_target.max(exact_target).min(array.max_layers);
        if target_layers > array.active_layers {
            let previous_request = array.requested_resize_to;
            array.requested_resize_to =
                Some(previous_request.unwrap_or(target_layers).max(target_layers));

            if array.last_requested_resize_logged != Some(target_layers) {
                array.last_requested_resize_logged = Some(target_layers);
                console_logger::one(
                    LogSev::Info,
                    LogAbout::Performance,
                    &format!(
                        "Texture cache pressure ({:?}): expanding texarray {} -> {} layers (hinted: {}, desired={}).",
                        texture_size,
                        array.active_layers,
                        target_layers,
                        self.visible_hint_count,
                        desired
                    ),
                );
            }
        }

        // 3) No eviction fallback here: caller can skip/black-fallback until expansion is applied.
        None
    }

    pub fn take_resize_requests(&mut self) -> (Option<u32>, Option<u32>) {
        let small = self.small.requested_resize_to.take();
        let big = self.big.requested_resize_to.take();
        (small, big)
    }

    pub fn apply_array_resize(
        &mut self,
        size: LandTextureSize,
        new_handle: Handle<Image>,
        new_layers: u32,
    ) {
        let array = match size {
            LandTextureSize::Small => &mut self.small,
            LandTextureSize::Big => &mut self.big,
        };
        if new_layers == array.active_layers {
            return;
        }

        let old_layers = array.active_layers;
        array.image_handle = new_handle;
        array.active_layers = new_layers;
        array.last_requested_resize_logged = None;

        if new_layers > old_layers {
            // Growing: add newly available layers to the free list.
            for layer in (old_layers..new_layers).rev() {
                array.free_layers.push(layer);
            }
        } else {
            // Shrinking: evict entries whose layer index exceeds the new size,
            // rebuild the free list, and purge the LRU queue.
            let evicted: Vec<u16> = self
                .entry_by_id
                .iter()
                .enumerate()
                .filter_map(|(id, entry)| {
                    if let Some((s, e)) = entry {
                        if *s == size && e.layer >= new_layers {
                            Some(id as u16)
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                })
                .collect();
            for id in &evicted {
                self.entry_by_id[*id as usize] = None;
            }

            // Rebuild the free list from layers not occupied by surviving entries.
            // Using a bitmask instead of HashSet for higher performance and less allocation.
            let mut occupied_bitset = vec![0u64; (new_layers as usize >> 6) + 1];
            for (s, e) in self.entry_by_id.iter().flatten() {
                if *s == size {
                    let word = e.layer as usize >> 6;
                    let bit = e.layer as usize & 63;
                    if word < occupied_bitset.len() {
                        occupied_bitset[word] |= 1 << bit;
                    }
                }
            }
            let arr = match size {
                LandTextureSize::Small => &mut self.small,
                LandTextureSize::Big => &mut self.big,
            };
            arr.free_layers.clear();
            // Layer 0 is reserved as fallback black.
            for l in (1..new_layers).rev() {
                let word = l as usize >> 6;
                let bit = l as usize & 63;
                if (occupied_bitset[word] & (1 << bit)) == 0 {
                    arr.free_layers.push(l);
                }
            }

            // Purge LRU queue of evicted entries.
            arr.lru.retain(|id| !evicted.contains(id));
            // Reset high-usage timestamp so we don't immediately re-shrink.
            arr.last_high_usage_instant = Instant::now();
        }
    }

    pub fn enqueue_reupload_for_size(
        &mut self,
        size: LandTextureSize,
        texmap_2d: Arc<udd_assets::tex_land_cc::TexLandCcPackage>,
        now: Instant,
    ) {
        let generation = self.upload_generation;
        let ids_to_restore: Vec<(u16, u32)> = self
            .entry_by_id
            .iter()
            .enumerate()
            .filter_map(|(id, entry)| {
                let (e_size, e_data) = entry.as_ref()?;
                if *e_size == size {
                    Some((id as u16, e_data.layer))
                } else {
                    None
                }
            })
            .collect();

        for chunk in ids_to_restore.chunks(PRECACHE_BATCH_SIZE) {
            let chunk: Vec<(u16, u32)> = chunk.to_vec();
            let texmap_2d_arc = texmap_2d.clone();
            let sender = self.upload_sender.clone();

            let task = background_pool().spawn(Priority::Visible, "land texture restore", move || {
                for (texture_id, layer) in chunk {
                    let (_, raw_rgba8) =
                        texture_array::get_texmap_raw_data(texture_id, &texmap_2d_arc, now);
                    let (tile_bytes, upload_layout) =
                        prepare_texture_upload_bytes(raw_rgba8, size);
                    let _ = sender.send(TextureArrayUpload {
                        generation,
                        layer,
                        size,
                        bytes: tile_bytes,
                        upload_layout,
                    });
                }
            });
            task.detach();
        }
    }

    pub fn reupload_all_resident_textures(
        &self,
        texmap_2d: Arc<udd_assets::tex_land_cc::TexLandCcPackage>,
        now: Instant,
    ) {
        let generation = self.upload_generation;
        let preferred_source = self.preferred_source;
        let tex_art_cc = self.tex_art_cc.clone();
        let tex_land_ec = self.tex_land_ec.clone();
        let ids_to_restore: Vec<(u16, LandTextureSize, u32)> = self
            .entry_by_id
            .iter()
            .enumerate()
            .filter_map(|(id, entry)| {
                let (size, data) = entry.as_ref()?;
                Some((id as u16, *size, data.layer))
            })
            .collect();

        for chunk in ids_to_restore.chunks(PRECACHE_BATCH_SIZE) {
            let chunk: Vec<(u16, LandTextureSize, u32)> = chunk.to_vec();
            let texmap_2d_arc = texmap_2d.clone();
            let sender = self.upload_sender.clone();
            let tex_art_cc = tex_art_cc.clone();
            let tex_land_ec = tex_land_ec.clone();

            let task = background_pool().spawn(Priority::Visible, "land texture restore", move || {
                for (texture_id, size, layer) in chunk {
                    let (tile_bytes, upload_layout) = if let Some((_, bytes, layout)) =
                        try_load_tile_from_packages_with_sources(
                            texture_id,
                            preferred_source,
                            tex_art_cc.as_ref(),
                            Some(&texmap_2d_arc),
                            tex_land_ec.as_ref(),
                        ) {
                        (bytes, layout)
                    } else {
                        let (_, raw_rgba8) =
                            texture_array::get_texmap_raw_data(texture_id, &texmap_2d_arc, now);
                        prepare_texture_upload_bytes(raw_rgba8, size)
                    };

                    let _ = sender.send(TextureArrayUpload {
                        generation,
                        layer,
                        size,
                        bytes: tile_bytes,
                        upload_layout,
                    });
                }
            });
            task.detach();
        }
    }

    /// Updates the cache's internal maps after a texture has been uploaded.
    fn update_bookkeeping(
        &mut self,
        texture_id: u16,
        texture_size: LandTextureSize,
        layer: u32,
        now: Instant,
    ) {
        let array = match texture_size {
            LandTextureSize::Small => &mut self.small,
            LandTextureSize::Big => &mut self.big,
        };

        self.entry_by_id[texture_id as usize] = Some((
            texture_size,
            LandTextureEntry {
                layer,
                last_touch: now,
            },
        ));
        array.lru.push_back(texture_id);
    }

    pub fn evict_idle_textures(&mut self, now: Instant) -> usize {
        let mut evicted_count = 0;
        let mut to_remove = Vec::new();

        for id in 0..self.entry_by_id.len() {
            if let Some((size, entry)) = &self.entry_by_id[id] {
                let word = id >> 6;
                let bit = id & 63;
                let is_pinned = (self.pinned_visible_bits[word] & (1u64 << bit)) != 0;

                if is_pinned {
                    self.entry_by_id[id].as_mut().unwrap().1.last_touch = now;
                } else if now - entry.last_touch >= CACHE_EVICT_AFTER {
                    to_remove.push((id as u16, *size, *entry));
                }
            }
        }

        for (id, size, entry) in to_remove {
            self.entry_by_id[id as usize] = None;
            self.free_layer_for_entry(size, entry);
            evicted_count += 1;
        }

        evicted_count
    }

    fn free_layer_for_entry(&mut self, texture_size: LandTextureSize, entry: LandTextureEntry) {
        let array = match texture_size {
            LandTextureSize::Small => &mut self.small,
            LandTextureSize::Big => &mut self.big,
        };
        array.free_layers.push(entry.layer);
        // Note: we don't bother scouring the LRU VecDeque for the ID.
        // allocate_layer handles stale/missing entries in its loop.
    }

    /// Returns a requested shrink target for each texture array if usage has
    /// been well below capacity for longer than `RESOURCE_SHRINK_TIMEOUT_SECS`.
    /// The caller is responsible for creating the new GPU image and calling
    /// `apply_array_resize` + `enqueue_reupload_for_size`.
    pub fn check_shrink_opportunity(&self, now: Instant) -> (Option<u32>, Option<u32>) {
        let timeout = Duration::from_secs(texture_array::RESOURCE_SHRINK_TIMEOUT_SECS);

        let check = |arr: &LandTextureArrayWrapper, initial: u32| -> Option<u32> {
            let used = arr.used_layers();
            let usage_ratio = used as f32 / arr.active_layers.max(1) as f32;
            if usage_ratio >= texture_array::RESOURCE_SHRINK_THRESHOLD {
                return None; // still busy
            }
            if now.duration_since(arr.last_high_usage_instant) < timeout {
                return None; // haven't been idle long enough
            }
            // Target: next power-of-two above (used * 1.5), but not below initial.
            let target = ((used as f32 * 1.5).ceil() as u32)
                .next_power_of_two()
                .max(initial)
                .min(arr.active_layers); // never grow
            if target < arr.active_layers {
                Some(target)
            } else {
                None
            }
        };

        let small = check(
            &self.small,
            texture_array::TEXARRAY_SMALL_INITIAL_TILE_LAYERS,
        );
        let big = check(&self.big, texture_array::TEXARRAY_BIG_INITIAL_TILE_LAYERS);
        (small, big)
    }
}

pub fn sys_extract_texture_array_uploads(
    cache: Extract<Res<LandTextureCache>>,
    mut render_uploads: ResMut<RenderTextureArrayUploads>,
    diagnostics: Res<crate::diagnostics::WorldmapCrossAppDiagnostics>,
) {
    let _trace_span = crate::tracy_span!("worldmap::texarray_extract_uploads");
    let _timer = crate::diagnostics::scoped_worldmap_cross_app_timer(
        &diagnostics,
        crate::diagnostics::WorldmapCrossAppTimedSystem::TextureArrayExtract,
    );

    if !cache.pending_uploads.is_empty() {
        // Since bytes is Arc<Vec<u8>>, cloning is now O(1) and ultra-light.
        render_uploads
            .0
            .extend(cache.pending_uploads.iter().cloned());
    }
}

pub fn sys_clear_texture_array_uploads(mut cache: ResMut<LandTextureCache>) {
    cache.pending_uploads.clear();
}
#[derive(Default)]
pub struct PersistentStaging {
    pub buffer: Option<RenderBuffer>,
    pub capacity: usize,
    pub scratch_bytes: Vec<u8>,
}

pub fn sys_render_upload_texture_array(
    mut uploads: ResMut<RenderTextureArrayUploads>,
    handles: Res<TextureArrayImageHandles>,
    gpu_images: Res<RenderAssets<GpuImage>>,
    render_queue: Res<RenderQueue>,
    render_device: Res<RenderDevice>,
    diagnostics: Res<crate::diagnostics::WorldmapCrossAppDiagnostics>,
    mut staging: Local<PersistentStaging>,
) {
    let _trace_span = crate::tracy_span!("worldmap::texarray_render_uploads");
    let _timer = crate::diagnostics::scoped_worldmap_cross_app_timer(
        &diagnostics,
        crate::diagnostics::WorldmapCrossAppTimedSystem::TextureArrayUpload,
    );

    if uploads.0.is_empty() {
        return;
    }

    let small_gpu = gpu_images.get(&handles.small);
    let big_gpu = gpu_images.get(&handles.big);

    if small_gpu.is_none() && big_gpu.is_none() {
        uploads.0.clear();
        return;
    }

    let mut required_capacity = 0;
    for upload in &uploads.0 {
        let row_bytes = upload.upload_layout.bytes_per_row as usize;
        let padded_row_bytes = (row_bytes + 255) & !255;
        let rows = upload.upload_layout.rows_per_image as usize;
        required_capacity += padded_row_bytes * rows;
    }

    if staging.capacity < required_capacity {
        let new_cap = required_capacity.next_power_of_two().max(4 * 1024 * 1024);
        staging.buffer = Some(render_device.create_buffer(&BufferDescriptor {
            label: Some("Persistent Texture Staging Buffer"),
            size: new_cap as u64,
            usage: BufferUsages::COPY_SRC | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }));
        staging.capacity = new_cap;
    }

    staging.scratch_bytes.clear();
    let scratch_capacity = staging.scratch_bytes.capacity();
    if scratch_capacity < required_capacity {
        staging
            .scratch_bytes
            .reserve(required_capacity - scratch_capacity);
    }

    for upload in &uploads.0 {
        let row_bytes = upload.upload_layout.bytes_per_row as usize;
        let padded_row_bytes = (row_bytes + 255) & !255;
        let rows = upload.upload_layout.rows_per_image as usize;

        for r in 0..rows {
            let src_start = r * row_bytes;
            let src_end = src_start + row_bytes;
            staging
                .scratch_bytes
                .extend_from_slice(&upload.bytes[src_start..src_end]);
            let padded_len = staging.scratch_bytes.len() + (padded_row_bytes - row_bytes);
            staging.scratch_bytes.resize(padded_len, 0);
        }
    }

    render_queue.write_buffer(staging.buffer.as_ref().unwrap(), 0, &staging.scratch_bytes);

    let mut encoder = render_device.create_command_encoder(&CommandEncoderDescriptor {
        label: Some("Batched Texture Uploads Encoder"),
    });

    let mut current_offset = 0;

    use bevy::render::render_resource::{
        Extent3d, Origin3d, TexelCopyBufferInfo, TexelCopyBufferLayout, TexelCopyTextureInfo,
        TextureAspect,
    };

    for upload in uploads.0.drain(..) {
        let gpu_image = match upload.size {
            LandTextureSize::Small => small_gpu,
            LandTextureSize::Big => big_gpu,
        };
        let Some(gpu_image) = gpu_image else {
            continue;
        };

        let (width, height) = upload.size.dimensions();
        let row_bytes = upload.upload_layout.bytes_per_row as usize;
        let padded_row_bytes = (row_bytes + 255) & !255;
        let rows = upload.upload_layout.rows_per_image as usize;

        let offset = current_offset as u64;
        current_offset += padded_row_bytes * rows;

        encoder.copy_buffer_to_texture(
            TexelCopyBufferInfo {
                buffer: staging.buffer.as_ref().unwrap(),
                layout: TexelCopyBufferLayout {
                    offset,
                    bytes_per_row: Some(padded_row_bytes as u32),
                    rows_per_image: Some(upload.upload_layout.rows_per_image),
                },
            },
            TexelCopyTextureInfo {
                texture: &*gpu_image.texture,
                mip_level: 0,
                origin: Origin3d {
                    x: 0,
                    y: 0,
                    z: upload.layer,
                },
                aspect: TextureAspect::All,
            },
            Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
    }

    render_queue.submit(Some(encoder.finish()));
}
