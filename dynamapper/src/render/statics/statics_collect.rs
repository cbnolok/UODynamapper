use crate::settings::ClientTextureSource;
use crate::console_logger::{self, LogAbout, LogSev};
use crate::render::view::camera::{PlayerCamera, RenderZoom};
use crate::render::terrain::{
    CHUNK_STORAGE_BLOCKS_DIM, MAP_STORAGE_BLOCK_TILE_DIM, mesh_material::LandCoverMask,
};
use crate::render::assets::tile_atlas::{
    AtlasCells, LandCells, LandSnapshot, Rg16u, TERRAIN_SHADER_FLAG_REVIEWED_LIQUID, TileAtlas,
};
use crate::world::caves::{is_buried_floor, CaveMap, CaveStatic, CavesRes, PlayerCave};
use crate::world::effect_request::{EffectDisplay, EffectFrameArt};
use crate::world::placed::{PlacedId, PlacedObjects, PlacedObjectsRes, PlacedTile};
use crate::world::z_view::{PackageLand, ZViewCut, ZViewLimit, average_land_z};
use crate::render::scene::SceneStateData;
use crate::world::statics::{LazyStaticsStore, StaticsStoreRes};
use super::static_chunk_builder::{StaticBuildShared, StaticChunkBuilder, StaticChunkJob};
use crate::render::assets::art::{
    ART_LAYER_MASK, ART_STATS_NONE, ArtPageAtlasSet, GroundArtPageAtlas, ResolvedArtSprite, SpriteArtPageAtlas,
};
use crate::render::assets::art::{ArtPageGeometry, ArtPageKey, ArtPageSources};
use crate::render::assets::ec_item_surface::KR_ITEM_RECORD_BASE;
use crate::content::{
    MapPlanesRes, TexArtCcPackageRes, TexArtEcPackageRes, TexLandEcPackageRes, TileMetaPackageRes, TexAuxEcPackageRes,
};
use crate::prelude::*;
use crate::render::effects::items::EffectItems;
use crate::render::effects::world::EffectAnchor;
use crate::render::mobiles::ground::{LAND_PRIORITY_Z_OFFSET, MOBILE_GROUND_REACH_Z};
use super::client_grunge::{client_grunge_fades, STATIC_FLAG_CLIENT_GRUNGE, STATIC_FLAG_CLIENT_GRUNGE_FADES};
use super::item_frames::{
    AnimatedItem, AnimatedItemFrame, ITEM_RECORD_MASK, ItemFrame, StaticAnimation, enhanced_frame_shift,
    enhanced_art_is_blank, item_record_bits, shown_by_effect_alone, static_animation,
};
use super::static_batches::STATIC_FLAG_CC_WATER_FILL;
use super::static_batch_bounds::{StaticBandBounds, StaticBatchBounds};
use bevy::prelude::*;
use bevy::platform::collections::HashSet;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use super::static_placement::{
    ART_QUAD_CORNERS, CC_FLAT_QUAD_FORWARD_XZ, CC_TILE_PIXEL_WIDTH, FLAT_QUAD_BILLBOARD, FLAT_QUAD_CC_FLAT,
    FLAT_QUAD_EC_CAMERA, FLAT_QUAD_EC_SURFACE,
    GROUND_ART_Y_BIAS, GroundQuadBounds, PRIORITY_Z_STEPS_PER_ROW, STATIC_BILLBOARD_RIGHT_XZ, StaticBillboardBounds,
    StaticDepthClass,
    apply_static_world_anchor_translation, assign_sprite_tie_levels, cc_ground_diamond, cc_static_tile_renders_flat,
    cc_static_uses_flat_geometry, cc_surface_like_flat_quad_center_offsets, cell_depth_anchor, depth_class_y_bias,
    ec_static_camera_quad, floor_tile,
    resolve_cc_surface_like_flat_quad_bounds, resolve_priority_z_units, resolve_static_billboard_bounds,
    resolve_static_depth_class, resolve_surface_like_ground_quad_bounds, sprite_depth_anchor, static_depth_key,
    surface_like_static_world_anchor,
};
use super::static_source::{
    KrStaticPackages, KrStaticSources, STILL_LAVA, SeenThrough, StaticArtSourceState, StaticLandStyle,
    StaticSurfaceLikeResolutionCache, StaticVisualKind, classic_static_visual_kind, drawn_tile_data, effect_picture,
    fall_of, is_fall_piece_or_liquid_tile, land_grade_flag, liquid_under_effect, liquid_under_stand_in,
    resolve_effective_art_source, shown_item, stand_in_light, static_tile_renders_wet, static_visual_kind,
    static_visual_renders_wet, surface_like_ground_material_payload, valid_texture_repetition,
};
use super::static_batches::{
    CLIENT_SHADOW_FLAG_CASTS, CLIENT_SHADOW_FLAG_WALL, GroundTileInstance, RenderStaticChunkBatches,
    RenderStaticInstances, RenderStaticLandInstances, STATIC_FLAG_CAP_MEETS_FLOOR, STATIC_FLAG_COVERED,
    STATIC_FLAG_FLAT_ART, STATIC_FLAG_LAND_GRADE, STATIC_HUE_FLAG_EC_SPRITE, SpriteInstance, StaticBatchBand,
    StaticChunkBatch, StaticChunkBatchKey, StaticPickTile, SpriteInstanceBits, StaticRenderTile, cave_instance_flags,
    static_hue_payload, static_sprite_opacity,
};
use super::static_chunk_cache::{
    CachedStaticChunk, CachedStaticChunkStats, PlacedReadCells, StaticAssembly, StaticCut, StaticAtlasRetrySignature,
    StaticChunkCacheConfig, StaticChunkRenderCache, aggregate_cached_visible_static_stats,
    should_skip_unchanged_incomplete_static_retry, static_atlas_retry_signature,
};
use super::static_cover::{chunk_covers, covered_land_cells, covered_statics};
use super::static_surface::{BLEND_BY_OWN_ALPHA, SWAMP_PIECE_REACH_Z};

/// Tileart flags that cast no shadow: the client tests 0x10004200 (Surface, Roof and its bit 14, which is EC's
/// Rotated; our tilemeta keeps EC's 64-bit layout, where bit 14 is the classic ArticleA) and EC adds NoShadow.
const CLIENT_SHADOW_EXCLUDED_FLAGS: u64 = uocf::enhanced::tileart::TaeFlag::Surface.bits()
    | uocf::enhanced::tileart::TaeFlag::Roof.bits()
    | uocf::enhanced::tileart::TaeFlag::Rotated.bits()
    | uocf::enhanced::tileart::TaeFlag::NoShadow.bits();
/// The client's ground under a caster (0x00587770) takes a Surface or Bridge top at most this far above the caster.
const CLIENT_SHADOW_GROUND_REACH_Z: i32 = 4;
/// The largest 8-bit channel value, which a packed local light channel spans (`unpack4x8unorm` in the shaders).
const LOCAL_LIGHT_CHANNEL_MAX: f32 = u8::MAX as f32;
/// Bits per packed local light channel.
const LOCAL_LIGHT_CHANNEL_BITS: u32 = u8::BITS;
/// The side of a radar dot's card, in world units: one cell.
const RADAR_DOT_SIZE: f32 = 1.0;
/// How far an upright radar dot reaches above its one-unit card, in z: the rise of a roof from one cell to the next.
/// The dot of the cell in front of another stands one card lower on screen, and a roof falling toward the camera
/// takes it this much lower again, so without the reach the rows of a roof's dots left slits that showed the floors,
/// walls and land under the roof as stripes from zoom 20 out (Minoc, 2542,488). A roof whose art is measured now
/// keeps its art's opaque box instead (art_stats.wesl); the reach still closes up the dots a floor tile and the other
/// cell dots give, whose rows without it stop a pixel short and show the walls under a floor's edge.
const RADAR_DOT_ROOF_STEP_Z: f32 = 3.0;
/// How far, in z, drawn liquid may lie from a tile of Classic liquid and still be what the tile lies on
/// (`lies_on_drawn_liquid`): on the clients' maps the liquid land under such a tile is at most this far off it.
const DRAWN_LIQUID_REACH_Z: i32 = 1;
/// The opaque pieces that make up the pools of swamp in the dungeons: its water, whole or mixed with its plants.
const OPAQUE_SWAMP_PIECES: std::ops::RangeInclusive<u16> = 0x3258..=0x326F;
/// The pieces of lava without a height, whole or painted with the rock of a shore beside them. Those of a shore are
/// pictures of their own, not drawn from the liquid of the land.
const FLAT_LAVA_PIECES: std::ops::RangeInclusive<u16> = 0x12EE..=0x134D;
/// How far under liquid land the foot of a fall is still of that liquid, in z, and not of a cave below it.
const SUNK_FOOT_Z: i32 = 8;
/// The most z between two pieces of a fall that follow each other: a foot and the crest or the wall of the next step
/// below it, a wall and the piece on top of it. Most steps are 10 z.
const FALL_STEP_REACH_Z: i32 = 13;
/// How high the stirred water before a fall stands over the pieces of that fall at most, in z: its own height.
const STIRRED_WATER_HEIGHT_Z: i32 = 3;
/// How high the top of a low fall is, in z. Its drops begin a little past the edge of the pool behind it, those of a
/// higher top at that edge.
const LOW_TOP_HEIGHT_Z: i32 = 5;
/// How far over a low top the pool lies at most whose edge it hangs on, in z. A top farther down is a ledge of a cliff,
/// with rock between it and the pool (map 5 at 317,1701).
const LOW_TOP_REACH_Z: i32 = LOW_TOP_HEIGHT_Z + 2;
/// How far the land blends one ground into another, in cells: a mask between the centres of two cells, spread by one
/// cell more (land/coverage.wesl).
const LAND_BLEND_REACH: UVec2 = UVec2::splat(2);
/// How far up the painted walls of a fall reach, in z, to the piece above (udd-conv `stand_in_repair`).
const FALL_WALL_RISE_Z: i32 = 10;
/// The least gap between a wall of a fall and the piece above it that another wall closes, in z: over a painted wall,
/// and over one whose effect plays. Where the drops of two walls lie over each other the water is brighter, in a band
/// across the whole fall: worse than the faint line of 1 z (map 0 at 6271,1783), better than the bare bar of 2 z.
const PAINTED_WALL_GAP_Z: i32 = 1;
const PLAYED_WALL_GAP_Z: i32 = 2;
/// How far over a wall's foot the piece at the same z in the cell diagonally behind it begins on the screen, in z: that
/// cell lies 44 pixels higher there, and a z is 4 pixels.
const CELL_BEHIND_RISE_Z: i16 = 11;
/// How far above a piece of a fall the pictures of its fall may stand that its effect plays over, in z: in its own row
/// of cells the wall and the crest above it, in the row before it the piece beside it (`over_fall_pictures`).
const FALL_PICTURE_ABOVE_Z: i32 = 15;
const FALL_PICTURE_BESIDE_Z: i32 = 2;
/// From a cell to those on its left and right on the screen: they lie in its row, neither before it nor behind it.
const CELLS_BESIDE: [IVec2; 2] = [IVec2::new(-1, 1), IVec2::new(1, -1)];
/// A painted picture that stands in for an effect fades into the land by its own alpha and is graded as the land is. It
/// is shaded evenly, as flat art: a foot and a top of its own would show at every step of a fall.
const STAND_IN_FLAGS: u32 = BLEND_BY_OWN_ALPHA | STATIC_FLAG_LAND_GRADE | STATIC_FLAG_FLAT_ART;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StaticArtCollectPath {
    CompleteFastPath,
    IncompleteWaitFastPath,
    SlowRebuild,
}

impl StaticArtCollectPath {
    fn label(self) -> &'static str {
        match self {
            Self::CompleteFastPath => "complete_fast_path",
            Self::IncompleteWaitFastPath => "incomplete_wait_fast_path",
            Self::SlowRebuild => "slow_rebuild",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StaticArtCollectPathCounters {
    pub complete_fast_path: u64,
    pub incomplete_wait_fast_path: u64,
    pub slow_rebuild: u64,
    pub copied_sprite_instances: u64,
    pub copied_ground_instances: u64,
}

fn record_static_collect_path(
    debug_state: &mut StaticArtCollectDebugState,
    path: StaticArtCollectPath,
    copied_sprite_instances: usize,
    copied_ground_instances: usize,
) {
    match path {
        StaticArtCollectPath::CompleteFastPath => {
            debug_state.path_counters.complete_fast_path =
                debug_state.path_counters.complete_fast_path.saturating_add(1);
        }
        StaticArtCollectPath::IncompleteWaitFastPath => {
            debug_state.path_counters.incomplete_wait_fast_path = debug_state
                .path_counters
                .incomplete_wait_fast_path
                .saturating_add(1);
        }
        StaticArtCollectPath::SlowRebuild => {
            debug_state.path_counters.slow_rebuild =
                debug_state.path_counters.slow_rebuild.saturating_add(1);
        }
    }
    debug_state.path_counters.copied_sprite_instances = debug_state
        .path_counters
        .copied_sprite_instances
        .saturating_add(copied_sprite_instances as u64);
    debug_state.path_counters.copied_ground_instances = debug_state
        .path_counters
        .copied_ground_instances
        .saturating_add(copied_ground_instances as u64);
}

fn log_static_collect_stats(
    debug_state: &mut StaticArtCollectDebugState,
    stats: StaticArtCollectStats,
) {
    if debug_state.last != Some(stats) {
        console_logger::one(
            LogSev::DebugVerbose,
            LogAbout::RenderWorldArt,
            &format!(
                "static art collect (1/2): map={} dot_mode={} chunks={} blocks={} tiles={} ground_land_tiles={}",
                stats.map_id,
                stats.dot_mode,
                stats.visible_chunks,
                stats.visited_blocks,
                stats.source_tiles,
                stats.ground_land_tiles,
            ),
        );
        console_logger::one(
            LogSev::DebugVerbose,
            LogAbout::RenderWorldArt,
            &format!(
                "static art collect (2/2):unique_pages={} resident_pages={} pending_pages={} capacity={} atlas_hits={} atlas_misses={} emitted={}",
                stats.unique_requested_pages,
                stats.resident_pages,
                stats.pending_pages,
                stats.atlas_capacity_pages,
                stats.atlas_hits,
                stats.atlas_misses,
                stats.emitted_instances,
            ),
        );
        console_logger::one(
            LogSev::DebugVerbose,
            LogAbout::RenderWorldArt,
            &format!(
                "static art collect (3/3):path={} copied_sprite={} copied_ground={} path_counts complete={} incomplete_wait={} slow={} total_copied_sprite={} total_copied_ground={}",
                stats.path.label(),
                stats.copied_sprite_instances,
                stats.copied_ground_instances,
                debug_state.path_counters.complete_fast_path,
                debug_state.path_counters.incomplete_wait_fast_path,
                debug_state.path_counters.slow_rebuild,
                debug_state.path_counters.copied_sprite_instances,
                debug_state.path_counters.copied_ground_instances,
            ),
        );
        debug_state.last = Some(stats);
    }
}

/// A static's local light packed for the GPU as RGBA8, as the art shaders read it back (`unpack4x8unorm`: red in the
/// low byte).
fn pack_local_light_rgba(rgba: [f32; 4]) -> u32 {
    rgba.iter().rev().fold(0, |packed, channel| {
        (packed << LOCAL_LIGHT_CHANNEL_BITS) | (channel.clamp(0.0, 1.0) * LOCAL_LIGHT_CHANNEL_MAX).round() as u32
    })
}

/// The static local lights at a quad's four corners (`SpriteInstance::local_light_corners`), each packed RGBA8.
/// `corner_world` gives the world point (x, z, y) of the unit quad's corner (x, z), as the art shaders lay the quad
/// out. The shaders interpolate the corners across the quad, so a light falls off smoothly over a floor or a roof
/// made of many statics, as it does over the land, and an upright static brightens towards the light. Lighting each
/// static evenly, with the strongest of a few samples, drew a block per tile.
fn static_local_light_corners(
    lights: &super::static_lights::RenderStaticLightInstances,
    map_id: u32,
    corner_world: impl Fn(f32, f32) -> (f32, f32, f32),
) -> [u32; 4] {
    ART_QUAD_CORNERS.map(|(corner_x, corner_z)| {
        let (world_x, world_z, world_y) = corner_world(corner_x, corner_z);
        pack_local_light_rgba(static_local_light_rgba(lights, map_id, world_x, world_z, world_y))
    })
}

/// The local light at one point, the same at every corner: the dot mode's statics.
fn static_art_point_local_light_corners(
    enabled: bool,
    lights: &super::static_lights::RenderStaticLightInstances,
    map_id: u32,
    world_x: f32,
    world_z: f32,
    world_y: f32,
) -> [u32; 4] {
    if enabled {
        [pack_local_light_rgba(static_local_light_rgba(lights, map_id, world_x, world_z, world_y)); 4]
    } else {
        [0; 4]
    }
}

fn static_local_light_rgba(
    lights: &super::static_lights::RenderStaticLightInstances,
    map_id: u32,
    world_x: f32,
    world_z: f32,
    world_y: f32,
) -> [f32; 4] {
    let mut intensity = 0.0f32;
    let mut rgb = [0.0f32; 3];
    for light in lights.0.iter().filter(|light| light.key.map_id == map_id && light.lights_around()) {
        let radius = light.width_world.max(light.height_world).max(1.0) * 0.62 + 1.25;
        let dx = world_x - light.world_x;
        let dz = world_z - light.world_z;
        let dy = (world_y - light.world_y).abs() * 1.8;
        let distance = (dx * dx + dz * dz + dy * dy).sqrt();
        if distance >= radius {
            continue;
        }

        let falloff = 1.0 - distance / radius;
        let area_scale = (light.width_world * light.height_world).sqrt().clamp(1.0, 5.0) / 5.0;
        let contribution = falloff * falloff * (0.45 + area_scale * 0.55);
        intensity += contribution;
        rgb[0] += light.color_rgb[0] * contribution;
        rgb[1] += light.color_rgb[1] * contribution;
        rgb[2] += light.color_rgb[2] * contribution;
    }

    let intensity = intensity.clamp(0.0, 1.0);
    [
        rgb[0].clamp(0.0, 1.0),
        rgb[1].clamp(0.0, 1.0),
        rgb[2].clamp(0.0, 1.0),
        intensity,
    ]
}

/// The local lights at an upright billboard's corners, laid out as main.wesl does: x along the billboard's right, its
/// top (`local_max_y`) at corner z 0. A card showing the ground diamond of flat Classic art (`flat_art`) takes them at
/// the ground points its corners show, down the view ray at its base height, so the light runs on across neighbouring
/// floor or roof tiles as over the flat statics.
pub(crate) fn static_art_billboard_local_light_corners(
    enabled: bool,
    lights: &super::static_lights::RenderStaticLightInstances,
    map_id: u32,
    world_x: f32,
    world_z: f32,
    base_world_y: f32,
    bounds: StaticBillboardBounds,
    flat_art: bool,
) -> [u32; 4] {
    if !enabled {
        return [0; 4];
    }
    let view_ray = PlayerCamera::BASE_OFFSET_FROM_PLAYER;
    static_local_light_corners(lights, map_id, |corner_x, corner_z| {
        let local_x = bounds.local_min_x + (bounds.local_max_x - bounds.local_min_x) * corner_x;
        let local_y = bounds.local_max_y - (bounds.local_max_y - bounds.local_min_y) * corner_z;
        let (sample_x, sample_z, sample_y) =
            static_billboard_sample_world(world_x, world_z, base_world_y, local_x, local_y);
        if flat_art {
            let ground = Vec3::new(sample_x, sample_y, sample_z) - view_ray * (local_y / view_ray.y);
            (ground.x, ground.z, ground.y)
        } else {
            (sample_x, sample_z, sample_y)
        }
    })
}

fn static_billboard_sample_world(
    world_x: f32,
    world_z: f32,
    base_world_y: f32,
    local_x: f32,
    local_y: f32,
) -> (f32, f32, f32) {
    (
        world_x + local_x * STATIC_BILLBOARD_RIGHT_XZ.x,
        world_z + local_x * STATIC_BILLBOARD_RIGHT_XZ.y,
        base_world_y + local_y,
    )
}

/// The local lights at the corners of a quad lying flat along the world axes: the ground pipeline's statics and the
/// EC item surfaces (main.wesl's `flat_quad` 2 and 3).
fn static_art_ground_local_light_corners(
    enabled: bool,
    lights: &super::static_lights::RenderStaticLightInstances,
    map_id: u32,
    world_x: f32,
    world_z: f32,
    base_world_y: f32,
    bounds: GroundQuadBounds,
) -> [u32; 4] {
    if !enabled {
        return [0; 4];
    }
    static_local_light_corners(lights, map_id, |corner_x, corner_z| {
        (
            world_x + bounds.local_min_x + (bounds.local_max_x - bounds.local_min_x) * corner_x,
            world_z + bounds.local_min_z + (bounds.local_max_z - bounds.local_min_z) * corner_z,
            base_world_y,
        )
    })
}

/// The local lights at the corners of a CC flat static, laid out as main.wesl lays `flat_quad` 1: x along the
/// billboard's right, z along `CC_FLAT_QUAD_FORWARD_XZ`, around its centre.
fn static_art_cc_flat_local_light_corners(
    enabled: bool,
    lights: &super::static_lights::RenderStaticLightInstances,
    map_id: u32,
    center_world_x: f32,
    center_world_z: f32,
    base_world_y: f32,
    bounds: GroundQuadBounds,
) -> [u32; 4] {
    if !enabled {
        return [0; 4];
    }
    static_local_light_corners(lights, map_id, |corner_x, corner_z| {
        let local_x = bounds.local_min_x + (bounds.local_max_x - bounds.local_min_x) * corner_x;
        let local_z = bounds.local_min_z + (bounds.local_max_z - bounds.local_min_z) * corner_z;
        let world = Vec2::new(center_world_x, center_world_z)
            + STATIC_BILLBOARD_RIGHT_XZ * local_x
            + CC_FLAT_QUAD_FORWARD_XZ * local_z;
        (world.x, world.y, base_world_y)
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct StaticArtCollectStats {
    pub path: StaticArtCollectPath,
    pub map_id: u32,
    pub dot_mode: bool,
    pub visible_chunks: usize,
    pub visited_blocks: usize,
    pub source_tiles: usize,
    pub ground_land_tiles: usize,
    pub unique_requested_pages: usize,
    pub resident_pages: usize,
    pub pending_pages: usize,
    pub atlas_capacity_pages: usize,
    pub atlas_hits: usize,
    pub atlas_misses: usize,
    pub emitted_instances: usize,
    pub copied_sprite_instances: usize,
    pub copied_ground_instances: usize,
    /// The visible chunks still building (`StaticCollectCacheDecision::pending_chunk_builds`).
    pub pending_chunk_builds: usize,
}

#[derive(Resource, Default)]
pub struct StaticArtCollectDebugState {
    pub last: Option<StaticArtCollectStats>,
    pub path_counters: StaticArtCollectPathCounters,
    /// The cached chunks built again so far because the land they read changed (`invalidate_changed_land`).
    pub land_invalidated_chunks: u64,
    /// The cached chunks built again so far because the caves of the cells they read changed
    /// (`invalidate_changed_caves`).
    pub caves_invalidated_chunks: u64,
    /// The cached chunks built again so far because the placed objects of the cells they read changed
    /// (`invalidate_changed_placed`).
    pub placed_invalidated_chunks: u64,
}

#[derive(Clone, Copy)]
pub(super) struct StaticCollectFrameConfig {
    map_id: u32,
    art_source: Option<ClientTextureSource>,
    /// `StaticArtSourceState::land_style`.
    land_style: StaticLandStyle,
    /// `StaticArtSourceState`'s: how the effects of the statics are drawn, and the art of their frames
    /// (`collected_effect_picture`).
    effect_display: EffectDisplay,
    effect_frames: EffectFrameArt,
    is_dot_mode: bool,
    static_art_local_lights: bool,
    show_hidden_multi_parts: bool,
    height_scale: f32,
    statics_revision: u64,
    z_view: ZViewCut,
    /// `CavesRes::revision`: the caves the chunks are built from, whose changes rebuild the chunks that read the cells
    /// changed (`StaticChunkRenderCache::invalidate_changed_caves`).
    pub(super) caves_revision: u64,
    terrain_sources_revision: u64,
}

#[derive(Clone, Copy)]
struct StaticCollectResources<'a> {
    tex_art_cc: Option<&'a TexArtCcPackageRes>,
    tex_art_ec: Option<&'a TexArtEcPackageRes>,
    tex_land_ec: Option<&'a TexLandEcPackageRes>,
    tilemeta: Option<&'a TileMetaPackageRes>,
    tex_aux_ec: Option<&'a TexAuxEcPackageRes>,
    static_lights: &'a super::static_lights::RenderStaticLightInstances,
    /// The drawn land (`LandSnapshot`), which the tile atlas holds.
    land: &'a dyn LandCells,
    /// The EC terrain parameters of the land drawn, per atlas payload (`EcTerrainBases::params`).
    terrain: Option<&'a [Option<crate::render::terrain::coverage::EcTerrainParams>]>,
    /// The caves drawn over the map, if any.
    caves: Option<&'a CaveMap>,
    /// The player's cave, with the player in one.
    player_cave: Option<&'a PlayerCave>,
    /// The Kingdom Reborn packages, when the land is Kingdom Reborn's (`StaticLandStyle::KingdomReborn`).
    kingdom_reborn: Option<KrStaticSources<'a>>,
    /// The effects the statics play (`StaticArtSourceState::effect_items`); none in dot mode.
    effect_items: Option<&'a EffectItems>,
}

impl<'a> StaticCollectResources<'a> {
    fn tex_art_cc_package(self) -> Option<&'a udd_assets::tex_art_cc::TexArtCcPackage> {
        self.tex_art_cc.map(|package| package.0.as_ref())
    }

    fn tex_art_ec_package(self) -> Option<&'a udd_assets::tex_art_ec::TexArtEcPackage> {
        self.tex_art_ec.map(|package| package.0.as_ref())
    }

    fn tex_land_ec_package(self) -> Option<&'a udd_assets::tex_land_ec::TexLandEcPackage> {
        self.tex_land_ec.map(|package| package.0.as_ref())
    }

    fn tilemeta_package(self) -> Option<&'a udd_assets::tilemeta::TileMetaPackage> {
        self.tilemeta.map(|package| package.0.as_ref())
    }

    /// The tile data of the statics drawn from `art` (`TileMetaPackageRes::for_art`).
    fn tilemeta_package_for_art(self, art: Option<ClientTextureSource>)
        -> Option<&'a udd_assets::tilemeta::TileMetaPackage> {
        self.tilemeta.map(|package| package.for_art(art).as_ref())
    }
}

#[derive(Clone, Copy)]
struct StaticTileRenderInfo<'a> {
    tile: StaticRenderTile,
    tilemeta: Option<&'a udd_assets::tilemeta::TileMetaItemTile>,
    world_x: f32,
    world_z: f32,
    depth_class: StaticDepthClass,
    is_wet_flags: u32,
    /// The light the art's colour is multiplied by (`stand_in_light`).
    light: [f32; 3],
    base_world_y: f32,
    client_shadow_flags: u32,
    /// The tile's height in UO z units above the client's ground below it (`client_shadow_ground_z`).
    client_shadow_height: f32,
    /// `STATIC_FLAG_CLIENT_GRUNGE` when the KR client grunges the item, with `STATIC_FLAG_CLIENT_GRUNGE_FADES` when it
    /// is architecture, else 0 (`client_grunge_flags`): or'ed into the sprite's flags.
    client_grunge_flags: u32,
}

#[derive(Default)]
struct StaticChunkBuildState {
    sprite_instances: Vec<SpriteInstance>,
    ground_instances: Vec<GroundTileInstance>,
    pick_tiles: Vec<StaticPickTile>,
    /// What the z-view's cut reads of each of the `pick_tiles`, which assembling the chunk tests.
    cuts: Vec<StaticCut>,
    /// The tiledata height of each of the `pick_tiles`, which tells what holds up a cover (`chunk_covers`).
    heights: Vec<i8>,
    sprite_pick_indices: Vec<(f64, usize)>,
    ground_pick_indices: Vec<(f64, usize)>,
    /// The art pages of the sprites and of the ground instances: an instance's `layer` holds its page's slot here
    /// (`art_page_slot`) until the chunk is assembled into the outputs, which binds the pages to atlas layers.
    sprite_pages: Vec<ArtPageKey>,
    ground_pages: Vec<ArtPageKey>,
    /// The animated items met so far, by record; `None` for one whose statics stay still (`resolve_animated_item`).
    animated_items: BTreeMap<u32, Option<Arc<AnimatedItem>>>,
    /// The statics that play an effect, each with its cut (`emit_effect_anchor`).
    effect_anchors: Vec<(EffectAnchor, StaticCut)>,
    stats: CachedStaticChunkStats,
    /// The land the roofs under KR's cut are counted from (`ZViewCut::roof_layer`), and the client shadow's ground: the
    /// map package's, which every cell has whether or not its land is loaded.
    own_land: PackageLand,
    /// The cells of the tile atlas, the land as drawn, the chunk read, so a change of them rebuilds the chunk.
    land_cells: Option<AtlasCells>,
    /// The cells whose caves the chunk read (`CaveMap::static_view`, `PlayerCave::static_view`), so a change of their
    /// caves rebuilds the chunk.
    cave_cells: Option<AtlasCells>,
    /// The cells whose placed tiles the chunk read (`chunk_placed_cells`), so a change of them rebuilds the chunk.
    placed_cells: PlacedReadCells,
}

/// The `layer` of an instance on no art page (dot mode), which assembling keeps as layer 0.
const NO_ART_PAGE_SLOT: u32 = 0;

/// The slot of `page` in a chunk's `pages`, from 1 (`NO_ART_PAGE_SLOT` is no page), which it joins when new.
fn art_page_slot(pages: &mut Vec<ArtPageKey>, page: ArtPageKey) -> u32 {
    let index = pages.iter().position(|&known| known == page).unwrap_or_else(|| {
        pages.push(page);
        assert!(pages.len() <= ART_LAYER_MASK as usize, "a chunk's page slots fit the bits of an atlas layer");
        pages.len() - 1
    });
    index as u32 + 1
}

impl StaticChunkBuildState {
    /// Records a read of the tile atlas's `cells`.
    fn read_land(&mut self, cells: AtlasCells) {
        self.land_cells = Some(self.land_cells.map_or(cells, |read| read.union(cells)));
    }

    /// Records a read of the caves of the cell (`x`, `y`).
    fn read_caves(&mut self, x: i32, y: i32) {
        if let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y)) {
            let cell = AtlasCells::new(UVec2::new(x, y), UVec2::new(x, y));
            self.cave_cells = Some(self.cave_cells.map_or(cell, |read| read.union(cell)));
        }
    }
}

#[derive(Default)]
struct StaticCollectSlowStats {
    visited_blocks: usize,
    source_tiles: usize,
    ground_land_tiles: usize,
    atlas_hits: usize,
    atlas_misses: usize,
    unique_requested_pages: HashSet<ArtPageKey>,
    copied_sprite_instances: usize,
    copied_ground_instances: usize,
    /// The atlases' mapping revisions before the assembly (`StaticAssembly::signature`).
    mapping_revisions_before: (u64, u64),
}

impl StaticCollectSlowStats {
    fn absorb_cached_chunk(&mut self, chunk: &CachedStaticChunk) {
        self.visited_blocks += chunk.stats.visited_blocks;
        self.source_tiles += chunk.stats.source_tiles;
        self.ground_land_tiles += chunk.stats.ground_land_tiles;
        self.unique_requested_pages.extend(chunk.sprite_pages.iter().chain(&chunk.ground_pages).copied());
    }
}

#[derive(Clone, Copy)]
struct StaticCollectCacheDecision {
    visible_set_unchanged: bool,
    all_visible_chunks_complete: bool,
    skip_unchanged_incomplete_retry: bool,
    /// The visible chunks not built yet, or built for an earlier generation or land (`StaticChunkRenderCache::is_current`).
    pending_chunk_builds: usize,
}

/// The resources of a build, read from `shared` and the drawn land `land`.
fn shared_resources<'a>(shared: &'a StaticBuildShared, land: &'a dyn LandCells) -> StaticCollectResources<'a> {
    StaticCollectResources {
        tex_art_cc: shared.tex_art_cc.as_ref(),
        tex_art_ec: shared.tex_art_ec.as_ref(),
        tex_land_ec: shared.tex_land_ec.as_ref(),
        tilemeta: shared.tilemeta.as_ref(),
        tex_aux_ec: shared.tex_aux_ec.as_ref(),
        static_lights: &shared.static_lights,
        land,
        terrain: shared.terrain.as_deref(),
        caves: shared.caves.as_deref(),
        player_cave: shared.player_cave.as_deref(),
        kingdom_reborn: shared.kingdom_reborn.as_ref().map(|kr| kr.sources()),
        effect_items: shared.effect_items.as_deref(),
    }
}

/// `static_art_local_light_signature` is the lights' `static_light_signature` with the local lights on.
fn static_chunk_cache_config(
    frame: StaticCollectFrameConfig,
    static_art_local_light_signature: Option<u64>,
    art_pages: (ArtPageGeometry, ArtPageGeometry),
) -> StaticChunkCacheConfig {
    StaticChunkCacheConfig {
        map_id: frame.map_id,
        dot_mode: frame.is_dot_mode,
        art_source: frame.art_source,
        land_style: frame.land_style,
        effect_display: frame.effect_display,
        effect_frames: frame.effect_frames,
        art_pages,
        static_art_local_light_signature,
        show_hidden_multi_parts: frame.show_hidden_multi_parts,
        statics_revision: frame.statics_revision,
        terrain_sources_revision: frame.terrain_sources_revision,
    }
}

/// The chunks whose land is drawn: `sys_draw_spawned_land_chunks` gives a chunk its mesh in the frame it writes the
/// chunk's land to the tile atlas, which the statics read (`StaticChunkBuildState::land_cells`). A chunk collected
/// before that would be built twice, the second time when its land arrives (`invalidate_changed_land`).
fn collect_visible_static_chunk_keys(
    map_id: u32,
    chunks_q: &Query<&crate::render::terrain::LCMesh, With<Mesh3d>>,
) -> Vec<StaticChunkBatchKey> {
    let mut visible_chunk_keys = chunks_q
        .iter()
        .filter(|chunk| chunk.parent_map_id == map_id)
        .map(|chunk| StaticChunkBatchKey {
            map_id,
            gx: chunk.gx,
            gy: chunk.gy,
            scale: chunk.scale,
        })
        .collect::<Vec<_>>();
    visible_chunk_keys.sort_by_key(|key| (key.gy, key.gx, key.scale));
    visible_chunk_keys
}

fn evaluate_static_collect_cache_decision(
    cache: &StaticChunkRenderCache,
    visible_chunk_keys: &[StaticChunkBatchKey],
    config_changed: bool,
    z_view: ZViewCut,
    atlas_retry_signature: StaticAtlasRetrySignature,
) -> StaticCollectCacheDecision {
    // A change of the z-view's cut assembles the chunks again, without the statics it hides, and so do chunks built.
    let visible_set_unchanged = !config_changed && !cache.chunks_arrived
        && cache.last_visible_chunk_keys == visible_chunk_keys
        && cache.last_assembly.is_some_and(|assembly| assembly.z_view == z_view);
    let pending_chunk_builds = visible_chunk_keys.iter().filter(|chunk_key| !cache.is_current(chunk_key)).count();
    // Complete: every chunk is built, the last assembly drew every instance, and the atlases kept the pages it bound.
    let all_visible_chunks_complete = pending_chunk_builds == 0
        && cache.last_assembly.is_some_and(|assembly| assembly.atlas_misses == 0
            && assembly.signature.sprite_mapping_revision == atlas_retry_signature.sprite_mapping_revision
            && assembly.signature.ground_mapping_revision == atlas_retry_signature.ground_mapping_revision);
    let skip_unchanged_incomplete_retry = should_skip_unchanged_incomplete_static_retry(
        cache,
        visible_set_unchanged,
        all_visible_chunks_complete,
        atlas_retry_signature,
    );

    StaticCollectCacheDecision {
        visible_set_unchanged,
        all_visible_chunks_complete,
        skip_unchanged_incomplete_retry,
        pending_chunk_builds,
    }
}

fn try_finish_cached_visible_static_collect(
    frame: StaticCollectFrameConfig,
    visible_chunk_keys: &[StaticChunkBatchKey],
    visible_tick: u64,
    decision: StaticCollectCacheDecision,
    sprite_atlas: &SpriteArtPageAtlas,
    ground_atlas: &GroundArtPageAtlas,
    sprite_output: &RenderStaticInstances,
    ground_output: &RenderStaticLandInstances,
    cache: &mut StaticChunkRenderCache,
    debug_state: &mut StaticArtCollectDebugState,
) -> bool {
    let use_cached_path = (decision.visible_set_unchanged && decision.all_visible_chunks_complete)
        || decision.skip_unchanged_incomplete_retry;
    if !use_cached_path {
        return false;
    }

    let (aggregate, unique_requested_pages) = aggregate_cached_visible_static_stats(cache, visible_chunk_keys, visible_tick);
    let (atlas_hits, atlas_misses) = cache.last_assembly
        .map_or((0, 0), |assembly| (assembly.atlas_hits, assembly.atlas_misses));
    let path = if decision.skip_unchanged_incomplete_retry {
        StaticArtCollectPath::IncompleteWaitFastPath
    } else {
        StaticArtCollectPath::CompleteFastPath
    };
    record_static_collect_path(debug_state, path, 0, 0);
    log_static_collect_stats(
        debug_state,
        StaticArtCollectStats {
            path,
            map_id: frame.map_id,
            dot_mode: frame.is_dot_mode,
            visible_chunks: visible_chunk_keys.len(),
            visited_blocks: aggregate.visited_blocks,
            source_tiles: aggregate.source_tiles,
            ground_land_tiles: aggregate.ground_land_tiles,
            unique_requested_pages,
            resident_pages: sprite_atlas.resident_page_count() + ground_atlas.resident_page_count(),
            pending_pages: sprite_atlas.pending_page_count() + ground_atlas.pending_page_count(),
            atlas_capacity_pages: sprite_atlas.active_layers() as usize
                + ground_atlas.active_layers() as usize,
            atlas_hits,
            atlas_misses,
            emitted_instances: sprite_output.0.len() + ground_output.0.len(),
            copied_sprite_instances: 0,
            copied_ground_instances: 0,
            pending_chunk_builds: decision.pending_chunk_builds,
        },
    );
    true
}

fn clear_static_collect_outputs(
    sprite_output: &mut RenderStaticInstances,
    ground_output: &mut RenderStaticLandInstances,
    batches: &mut RenderStaticChunkBatches,
) {
    sprite_output.0.clear();
    ground_output.0.clear();
    batches.sprite.clear();
    batches.ground.clear();
    batches.sprite_bands.clear();
    batches.ground_bands.clear();
}

fn reuse_cached_static_chunk(
    cache: &mut StaticChunkRenderCache,
    chunk_key: StaticChunkBatchKey,
    visible_tick: u64,
) -> bool {
    if let Some(chunk) = cache.chunks.get_mut(&chunk_key) {
        chunk.last_visible_tick = visible_tick;
        true
    } else {
        false
    }
}

/// Assembles the visible chunks built so far into the outputs (`append_cached_static_chunk_outputs`), and the cells
/// whose land a cover the z view draws covers into `land_cells` (`covered_land_cells`).
fn collect_visible_static_chunks_slow(
    visible_chunk_keys: &[StaticChunkBatchKey],
    visible_tick: u64,
    frame: StaticCollectFrameConfig,
    sources: ArtPageSources<'_>,
    sprite_atlas: &mut SpriteArtPageAtlas,
    ground_atlas: &mut GroundArtPageAtlas,
    sprite_output: &mut RenderStaticInstances,
    ground_output: &mut RenderStaticLandInstances,
    batches: &mut RenderStaticChunkBatches,
    cache: &mut StaticChunkRenderCache,
    land_cells: &mut Vec<(i32, i32)>,
) -> StaticCollectSlowStats {
    let mut slow_stats = StaticCollectSlowStats {
        mapping_revisions_before: (sprite_atlas.0.mapping_revision(), ground_atlas.0.mapping_revision()),
        ..default()
    };
    cache.assembled_picks.iter_mut().for_each(HashMap::clear);
    let mut animated_items = HashMap::new();
    cache.effect_anchors.clear();

    for chunk_key in visible_chunk_keys.iter().copied() {
        if !reuse_cached_static_chunk(cache, chunk_key, visible_tick) {
            continue;
        }
        let Some(chunk) = cache.chunks.get(&chunk_key) else {
            continue;
        };

        slow_stats.absorb_cached_chunk(chunk);
        animated_items.extend(chunk.animated_items.iter().map(|item| (item.record, item.clone())));
        cache.effect_anchors.extend(chunk.effect_anchors.iter().filter(|(_, cut)| !cut.hides(&frame.z_view))
            .map(|&(anchor, _)| anchor));
        covered_land_cells(&chunk.covers.land, &chunk.cuts, &frame.z_view, land_cells);
        append_cached_static_chunk_outputs(
            chunk_key,
            chunk,
            &frame.z_view,
            (&mut *sprite_atlas, &mut *ground_atlas),
            sources,
            (sprite_output, ground_output),
            batches,
            &mut cache.assembled_picks,
            &mut slow_stats,
        );
    }
    cache.animated_items.set(animated_items);

    // Assign after assembling every visible chunk: restarting at each chunk
    // leaves opaque coplanar sprites dependent on GPU batch submission order.
    assign_sprite_tie_levels(&mut sprite_output.0);
    slow_stats
}

/// Builds the chunk `chunk_key` off the main thread (`StaticChunkJob`): from its statics in `statics_store`, the placed
/// tiles `placed` (`chunk_placed_cells`), its multis' parts among them, the drawn land `land` and its map's land
/// `own_land`.
pub(super) fn build_static_chunk(
    chunk_key: StaticChunkBatchKey,
    frame: StaticCollectFrameConfig,
    shared: &StaticBuildShared,
    land: &LandSnapshot,
    placed: &[PlacedTile],
    own_land: PackageLand,
    statics_store: &mut LazyStaticsStore,
    surface_resolution_cache: &mut StaticSurfaceLikeResolutionCache,
) -> CachedStaticChunk {
    let resources = shared_resources(shared, land);
    let (sprite_atlas, ground_atlas) = (&shared.art_pages.0, &shared.art_pages.1);
    let mut build = StaticChunkBuildState { own_land, placed_cells: chunk_placed_cells(chunk_key), ..default() };
    // The placed tiles by block, each block's in arrival order.
    let mut placed_blocks: HashMap<(u32, u32), Vec<&PlacedTile>> = HashMap::new();
    for tile in placed {
        placed_blocks.entry(tile.block()).or_default().push(tile);
    }
    let placed_in = |block: (u32, u32)| placed_blocks.get(&block).map_or(&[][..], Vec::as_slice);
    let start_gx = chunk_key.gx * CHUNK_STORAGE_BLOCKS_DIM;
    let start_gy = chunk_key.gy * CHUNK_STORAGE_BLOCKS_DIM;
    let end_gx = start_gx + chunk_key.scale * CHUNK_STORAGE_BLOCKS_DIM;
    let end_gy = start_gy + chunk_key.scale * CHUNK_STORAGE_BLOCKS_DIM;

    for gy in start_gy..end_gy {
        for gx in start_gx..end_gx {
            build.stats.visited_blocks += 1;
            // The floors of the blocks west and north of this one, in the farther row of its edge walls
            // (`wall_cap_meets_floor_flag`).
            let mut neighbour_surface_tops = Vec::new();
            for (nx, ny) in [(gx.checked_sub(1), Some(gy)), (Some(gx), gy.checked_sub(1))] {
                let (Some(nx), Some(ny)) = (nx, ny) else {
                    continue;
                };
                let statics = statics_store.block_tiles(nx, ny).unwrap_or_default();
                neighbour_surface_tops.extend(client_shadow_surface_tops(
                    statics.iter().map(|tile| static_cell_tile(nx, ny, *tile))
                        .chain(placed_in((nx, ny)).iter().map(|tile| placed_render_tile(tile))),
                    resources.tilemeta_package_for_art(frame.art_source),
                ));
            }
            let block_placed = placed_in((gx, gy));
            // The statics of the blocks around this one, but for the one past its last corner: they hold the cells
            // before, behind and beside the pieces of a fall at its ends (`stands_in_liquid`, `walls_up_to_next_piece`,
            // `over_fall_pictures`) and those around a swamp tile (`joins_a_swamp_pool`). Their placed tiles are not
            // read (`chunk_placed_cells`).
            let mut statics_beside = Vec::new();
            if statics_store.block_tiles(gx, gy).unwrap_or_default().iter().map(|tile| tile.graphic)
                .chain(block_placed.iter().map(|tile| tile.graphic)).any(is_fall_piece_or_liquid_tile) {
                let (left, above) = (gx.checked_sub(1), gy.checked_sub(1));
                let (right, below) = (Some(gx + 1), Some(gy + 1));
                let around = [(left, Some(gy)), (Some(gx), above), (left, above), (right, Some(gy)), (Some(gx), below),
                    (right, above), (left, below)];
                for (nx, ny) in around.into_iter().filter_map(|(x, y)| x.zip(y)) {
                    statics_beside.extend(statics_store.block_tiles(nx, ny).unwrap_or_default().iter()
                        .map(|tile| static_cell_tile(nx, ny, *tile)));
                }
            }
            // A block whose statics cannot be read still draws its placed tiles.
            let tiles = statics_store.block_tiles(gx, gy).unwrap_or_default();

            build.stats.source_tiles += tiles.len() + block_placed.len();
            let block_surface_tops = client_shadow_surface_tops(
                tiles.iter().map(|tile| static_cell_tile(gx, gy, *tile))
                    .chain(block_placed.iter().map(|tile| placed_render_tile(tile))),
                resources.tilemeta_package_for_art(frame.art_source),
            );

            // The multis' parts, then the statics, then the placed items, as `block_objects` gives them: of equals on a
            // cell and priority z, the tie levels draw a part behind the statics and an item in front
            // (`assign_sprite_tie_levels`), and of two placed tiles the one placed or moved last on top. Every static
            // draws as itself, whatever its graphic: map statics are never multis (`world::multis`).
            let placed_tile = |tile: &&PlacedTile| (placed_render_tile(tile), Some(tile.owner));
            let ordered = block_placed.iter().filter(|tile| tile.part.is_some()).map(placed_tile)
                .chain(tiles.iter().map(|tile| (static_cell_tile(gx, gy, *tile), None)))
                .chain(block_placed.iter().filter(|tile| tile.part.is_none()).map(placed_tile));
            for (render_tile, owner) in ordered {
                let block_statics = || tiles.iter().map(|tile| static_cell_tile(gx, gy, *tile));
                let nearby_statics = || block_statics().chain(statics_beside.iter().copied());
                let nearby_tiles = || nearby_statics().chain(block_placed.iter().map(|tile| placed_render_tile(tile)));
                // Few statics are a piece of a fall or a tile of liquid: the others need not be asked for their liquid.
                let piece = Some(render_tile).filter(|tile| is_fall_piece_or_liquid_tile(tile.graphic));
                let liquid_over_top = piece.and_then(|piece| liquid_over_top(piece, nearby_tiles, frame, resources,
                    surface_resolution_cache, &mut build));
                let over_pictures = piece.and_then(|piece| over_fall_pictures(piece, nearby_tiles, frame, resources,
                    surface_resolution_cache));
                // Before any static is left out for the liquid it lies on: its effect plays over that liquid.
                emit_effect_anchor(render_tile, liquid_over_top, over_pictures, frame, resources,
                    surface_resolution_cache, &mut build);
                // The liquid below shows instead of a map static of liquid (`lies_on_drawn_liquid`), and that above
                // instead of the foot of a fall just under it.
                if owner.is_none()
                    && ((is_effect_liquid_tile(render_tile, frame, resources, surface_resolution_cache)
                            || is_pictured_liquid_tile(render_tile, frame, resources, surface_resolution_cache)
                                && !joins_a_swamp_pool(render_tile, nearby_statics()))
                        && lies_on_drawn_liquid(render_tile, block_statics(), frame, resources,
                            surface_resolution_cache, &mut build)
                        || piece.is_some_and(|foot|
                            is_sunk_foot(foot, frame, resources, surface_resolution_cache, &mut build))) {
                    continue;
                }
                let liquid = piece.and_then(|piece| still_liquid_under(piece, nearby_tiles, frame, resources,
                    surface_resolution_cache, &mut build));
                let [wall_top, played_wall_top] = piece.map_or([None; 2], |piece| walls_up_to_next_piece(piece,
                    nearby_tiles(), frame, resources, surface_resolution_cache));
                if let Some(wall_top) = played_wall_top {
                    emit_effect_anchor(wall_top, None, over_pictures, frame, resources, surface_resolution_cache,
                        &mut build);
                }
                let first_pick = build.pick_tiles.len();
                for drawn in liquid.into_iter().chain(liquid_over_top).chain([render_tile]).chain(wall_top) {
                    emit_static_render_tile_on_surfaces(
                        drawn,
                        owner,
                        &[&block_surface_tops, &neighbour_surface_tops],
                        frame,
                        resources,
                        sprite_atlas,
                        ground_atlas,
                        surface_resolution_cache,
                        &mut build,
                    );
                }
                // The liquid is picked as the static it lies under: the map has no other there.
                for pick in &mut build.pick_tiles[first_pick..] {
                    pick.tile.graphic = render_tile.graphic;
                }
            }
        }
    }

    // Classic art under Enhanced land draws the item surfaces that continue the land too (`static_continues_land`).
    let draws_enhanced_surfaces = match frame.art_source {
        Some(ClientTextureSource::Ec) => true,
        Some(ClientTextureSource::Cc) => frame.land_style.is_enhanced(),
        None => false,
    };
    if !frame.is_dot_mode && draws_enhanced_surfaces {
        if let (Some(tilemeta), Some(art)) = (resources.tilemeta_package(), resources.tex_art_ec_package()) {
            if let Some(cells) = super::static_surface::apply_boundary_coverage(
                &mut build.sprite_instances, chunk_key, frame.height_scale,
                statics_store, tilemeta, art, resources.kingdom_reborn.map(|kr| (kr.tilemeta, kr.art.as_ref())),
                resources.land, resources.terrain,
            ) {
                build.read_land(cells);
            }
        }
    }
    // The collection marks it visible as it takes it (`StaticChunkRenderCache::insert_built`).
    finish_rebuilt_static_chunk(build, frame.map_id, 0)
}

/// The cells along each side of a chunk of scale 1.
pub(super) const CHUNK_CELLS_DIM: u32 = CHUNK_STORAGE_BLOCKS_DIM * MAP_STORAGE_BLOCK_TILE_DIM;

/// The cells whose placed tiles the chunk `key` reads (`PlacedObjects::tiles_in`): its own with the strip one block
/// wide west of them, and the strip north of its own, whose Surface and Bridge tops the statics on its edges stand on
/// (`build_static_chunk`). Two sets, since nothing reads the block diagonally north-west of the chunk: a change there
/// rebuilds only the chunks that read it.
fn chunk_placed_cells(key: StaticChunkBatchKey) -> PlacedReadCells {
    let first = UVec2::new(key.gx, key.gy) * CHUNK_CELLS_DIM;
    let last = (UVec2::new(key.gx, key.gy) + key.scale) * CHUNK_CELLS_DIM - UVec2::ONE;
    let own_and_west =
        AtlasCells::new(UVec2::new(first.x.saturating_sub(MAP_STORAGE_BLOCK_TILE_DIM), first.y), last);
    let north = first.y.checked_sub(MAP_STORAGE_BLOCK_TILE_DIM)
        .map(|north_y| AtlasCells::new(UVec2::new(first.x, north_y), UVec2::new(last.x, first.y - 1)));
    [Some(own_and_west), north]
}

/// Copies of the placed tiles the chunk `key` reads (`chunk_placed_cells`), each block's in arrival order: the hidden
/// parts of multis only with `show_hidden_parts` (`PlacedTile::shown`).
fn chunk_placed_tiles(placed: &PlacedObjects, key: StaticChunkBatchKey, show_hidden_parts: bool) -> Vec<PlacedTile> {
    chunk_placed_cells(key).into_iter().flatten().flat_map(|cells| placed.tiles_in(key.map_id, cells))
        .filter(|tile| tile.shown(show_hidden_parts)).collect()
}

/// The cells of the drawn land the build of the chunk `key` may read: its own and those within `LAND_BLEND_REACH` of
/// them. A tile of liquid reads as far as other land blends into its own (`is_amid_liquid_land`), and the effect of a
/// fall's piece the corners of the cells beside it, up to two cells past its own (`effect_place`). A ground patch reads
/// its neighbours' land (`apply_boundary_coverage`), a Classic dry diamond the cells east and south
/// (`cc_static_uses_flat_geometry`).
fn chunk_land_cells(key: StaticChunkBatchKey) -> AtlasCells {
    let first = UVec2::new(key.gx, key.gy) * CHUNK_CELLS_DIM;
    let last = (UVec2::new(key.gx, key.gy) + key.scale) * CHUNK_CELLS_DIM - UVec2::ONE;
    AtlasCells::new(first.saturating_sub(LAND_BLEND_REACH), last + LAND_BLEND_REACH)
}

/// The build of the chunk `key` for the cache's `generation`, with copies of the cells of `tile_atlas` it reads, its
/// placed tiles (`placed`) and the land of its map (`map_planes`).
fn static_chunk_job(
    key: StaticChunkBatchKey,
    generation: u64,
    frame: StaticCollectFrameConfig,
    shared: &std::sync::Arc<StaticBuildShared>,
    tile_atlas: &TileAtlas,
    placed: &PlacedObjects,
    map_planes: Option<&MapPlanesRes>,
) -> StaticChunkJob {
    StaticChunkJob {
        key,
        generation,
        land_revision: tile_atlas.content_revision,
        frame,
        shared: shared.clone(),
        land: LandSnapshot::new(tile_atlas, chunk_land_cells(key)),
        placed: chunk_placed_tiles(placed, key, frame.show_hidden_multi_parts),
        placed_revision: placed.revision(),
        own_land: PackageLand::opened(map_planes, key.map_id),
        store: None,
    }
}

/// Emits `render_tile` over the ground it stands on (`client_shadow_ground_z`): the highest of the `surface_tops` on its
/// cell within its reach, or the land. The `surface_tops` of the cells west and north of it tell whether a floor lies
/// on its top in the farther row (`wall_cap_meets_floor_flag`). `owner` is the placed object it is a tile of, if any.
fn emit_static_render_tile_on_surfaces(
    render_tile: StaticRenderTile,
    owner: Option<PlacedId>,
    surface_tops: &[&[((i32, i32), i32)]],
    frame: StaticCollectFrameConfig,
    resources: StaticCollectResources<'_>,
    sprite_atlas: &ArtPageGeometry,
    ground_atlas: &ArtPageGeometry,
    surface_resolution_cache: &mut StaticSurfaceLikeResolutionCache,
    build: &mut StaticChunkBuildState,
) {
    let cell = (render_tile.world_x as i32, render_tile.world_z as i32);
    let all_surface_tops = surface_tops;
    let surface_tops = surface_tops.iter().flat_map(|tops| tops.iter()).filter(|top| top.0 == cell).map(|top| top.1);
    let land_z = build.own_land.land_z(None, frame.map_id, cell.0, cell.1)
        .and_then(|land_z| i16::try_from(land_z).ok());
    let ground_z = client_shadow_ground_z(render_tile.z, land_z, surface_tops);
    let farther_cells = [(cell.0 - 1, cell.1), (cell.0, cell.1 - 1)];
    let farther_floor_at = |top_z: i32| all_surface_tops.iter().flat_map(|tops| tops.iter())
        .any(|top| top.1 == top_z && farther_cells.contains(&top.0));
    emit_static_render_tile(
        render_tile,
        owner,
        ground_z,
        farther_floor_at,
        frame,
        resources,
        sprite_atlas,
        ground_atlas,
        surface_resolution_cache,
        build,
    );
}

/// The z of the land that covers a floor buried under it on the cell (`x`, `y`) (`caves::is_buried_floor`): the cell's
/// own corner's `land_z`, where the renderer draws that land. Land never drawn (`LandCells::land_is_nodraw`, the
/// Classic client's NoDraw land) covers nothing, nor does land the z-view's cut leaves out (`StaticCut::hides`).
fn covering_land_z(land_z: Option<i32>, land: &dyn LandCells, x: i32, y: i32) -> Option<i32> {
    let nodraw = || matches!((u32::try_from(x), u32::try_from(y)), (Ok(x), Ok(y)) if land.land_is_nodraw(x, y));
    land_z.filter(|_| !nodraw())
}

/// `static_visual_kind` of `graphic` in `frame`, with the frames of `effect_picture`: `None` without art.
fn frame_visual_kind(
    frame: StaticCollectFrameConfig,
    effect_picture: Option<EffectFrameArt>,
    graphic: u16,
    resources: StaticCollectResources<'_>,
    surface_resolution_cache: &mut StaticSurfaceLikeResolutionCache,
) -> Option<StaticVisualKind> {
    Some(static_visual_kind(frame.art_source?, frame.land_style, effect_picture, graphic,
        resources.tilemeta_package(), resources.tex_art_cc_package(), resources.tex_art_ec_package(),
        resources.tex_land_ec_package(), resources.kingdom_reborn, surface_resolution_cache))
}

/// `effect_picture` of `tile` in `frame`.
fn collected_effect_picture(
    tile: StaticRenderTile,
    frame: StaticCollectFrameConfig,
    resources: StaticCollectResources<'_>,
) -> Option<EffectFrameArt> {
    effect_picture(frame.effect_display, frame.effect_frames, resources.effect_items, tile.graphic, tile.hue)
}

/// How `tile` is drawn in `frame`: `None` without art.
fn collected_visual_kind(
    frame: StaticCollectFrameConfig,
    tile: StaticRenderTile,
    resources: StaticCollectResources<'_>,
    surface_resolution_cache: &mut StaticSurfaceLikeResolutionCache,
) -> Option<StaticVisualKind> {
    let effect_picture = collected_effect_picture(tile, frame, resources);
    frame_visual_kind(frame, effect_picture, tile.graphic, resources, surface_resolution_cache)
}

/// Whether `tile` is a whole tile of liquid that stands in for an effect (`stands_in_for_effect`): an item the Enhanced
/// Client shows by an effect alone drawn from its Classic art, Wet and of a tile's size. The other effect items (a lone
/// bubble, a waterfall) leave the liquid below them in view, and so does a painted picture, which blends into it
/// (`BLEND_BY_OWN_ALPHA`).
fn is_effect_liquid_tile(
    tile: StaticRenderTile,
    frame: StaticCollectFrameConfig,
    resources: StaticCollectResources<'_>,
    surface_resolution_cache: &mut StaticSurfaceLikeResolutionCache,
) -> bool {
    if collected_effect_picture(tile, frame, resources).is_none() || !is_classic_liquid_tile(tile.graphic, resources) {
        return false;
    }
    let drawn = collected_visual_kind(frame, tile, resources, surface_resolution_cache);
    matches!(drawn, Some(StaticVisualKind::CcRegular { .. }))
        && stands_in_for_effect(tile, drawn, frame, resources, surface_resolution_cache)
}

/// Whether the Classic art of `graphic` is a whole tile of liquid: Wet and of a tile's size.
fn is_classic_liquid_tile(graphic: u16, resources: StaticCollectResources<'_>) -> bool {
    let classic_tile = resources.tilemeta_package_for_art(Some(ClientTextureSource::Cc))
        .and_then(|package| package.item_tile(u32::from(graphic)));
    let StaticVisualKind::CcRegular { art_id, .. } = classic_static_visual_kind(graphic, classic_tile) else {
        return false;
    };
    cc_static_tile_renders_flat(classic_tile)
        && resources.tex_art_cc_package().and_then(|art| art.present_slot(art_id)).is_some_and(|slot|
            slot.logical_width() == CC_TILE_PIXEL_WIDTH && slot.logical_height() == CC_TILE_PIXEL_WIDTH)
}

/// Whether `tile` is a whole tile of liquid drawn from an Enhanced picture of its own, laid on the ground
/// (Rotated): the swamp 0x3241 and 0x3236, and the further frames of the whole tiles of swamp. The items drawn from the
/// land's liquid are none, nor those the water shader draws, which are the stains of blood too.
fn is_pictured_liquid_tile(
    tile: StaticRenderTile,
    frame: StaticCollectFrameConfig,
    resources: StaticCollectResources<'_>,
    surface_resolution_cache: &mut StaticSurfaceLikeResolutionCache,
) -> bool {
    let graphic = tile.graphic;
    let enhanced = resources.tilemeta_package();
    if !ec_static_camera_quad(enhanced.and_then(|package| package.item_tile(graphic.into())))
        || !is_classic_liquid_tile(graphic, resources) {
        return false;
    }
    let drawn = collected_visual_kind(frame, tile, resources, surface_resolution_cache);
    let (package, _) = drawn_tile_data(drawn, graphic, enhanced, None, resources.kingdom_reborn);
    matches!(drawn, Some(StaticVisualKind::EcSurface { .. } | StaticVisualKind::EcRegular { .. }))
        && !package.is_some_and(|package| package.uses_water_shader(graphic.into()))
}

/// Whether an opaque piece of swamp lies on one of the four sides of `tile`, near enough in z to close up with it
/// (`SWAMP_PIECE_REACH_Z`), among the `statics` of its block and of the blocks beside it: the two are parts of one
/// pool, which would have a hole without the tile.
fn joins_a_swamp_pool(tile: StaticRenderTile, mut statics: impl Iterator<Item = StaticRenderTile>) -> bool {
    statics.any(|other| OPAQUE_SWAMP_PIECES.contains(&other.graphic)
        && (other.z - tile.z).abs() <= SWAMP_PIECE_REACH_Z
        && (other.world_x - tile.world_x).abs() + (other.world_z - tile.world_z).abs() == 1.0)
}

/// Whether the effect of `tile` plays, over the frames it shows or in their place.
fn plays_effect(tile: StaticRenderTile, resources: StaticCollectResources<'_>) -> bool {
    resources.effect_items.is_some_and(|effects| effects.draws(tile.graphic, tile.hue))
}

/// Whether `tile` plays its effect in place of its frames. What lies under and around a static goes by its frames
/// where they show, so that they look the same with the effect over them.
fn plays_effect_alone(
    tile: StaticRenderTile,
    frame: StaticCollectFrameConfig,
    resources: StaticCollectResources<'_>,
) -> bool {
    !frame.effect_display.shows_frames() && plays_effect(tile, resources)
}

/// What `tile` is seen through to, and how, when it plays its effect or shows a painted picture in its place
/// (`liquid_under_effect`, `liquid_under_stand_in`).
fn seen_through_to(
    tile: StaticRenderTile,
    frame: StaticCollectFrameConfig,
    resources: StaticCollectResources<'_>,
    surface_resolution_cache: &mut StaticSurfaceLikeResolutionCache,
) -> Option<(u16, SeenThrough)> {
    if plays_effect_alone(tile, frame, resources) {
        return liquid_under_effect(tile.graphic);
    }
    liquid_under_stand_in(tile.graphic).filter(|_|
        matches!(collected_visual_kind(frame, tile, resources, surface_resolution_cache),
            Some(StaticVisualKind::EffectStandIn { .. })))
}

/// The static of still liquid drawn under `tile`: that which it is seen through to (`seen_through_to`). The ripples of
/// a pool have it wherever the style draws no liquid. The foot of a fall and the stirred water before it have it unless
/// the way ahead is open and dry (`stands_in_liquid`), and on liquid land that other land is blended into; their
/// effects have none over a pool up to `STIRRED_WATER_HEIGHT_Z` below them. The top of a fall has that of the pool it
/// falls into (`liquid_before_top_z`). `statics` gives those of the tile's block and, for a fall's pieces, of the
/// blocks beside it.
fn still_liquid_under<Statics: Iterator<Item = StaticRenderTile>>(
    tile: StaticRenderTile,
    statics: impl Fn() -> Statics,
    frame: StaticCollectFrameConfig,
    resources: StaticCollectResources<'_>,
    surface_resolution_cache: &mut StaticSurfaceLikeResolutionCache,
    build: &mut StaticChunkBuildState,
) -> Option<StaticRenderTile> {
    let (liquid, kind) = seen_through_to(tile, frame, resources, surface_resolution_cache)?;
    if lies_on_liquid_static(tile, statics(), frame, resources, surface_resolution_cache) {
        return None;
    }
    let is_on_liquid_land = lies_on_liquid_land(tile, resources, build);
    // Still liquid takes the dye of the tile, which the land's liquid has not: it would show on it as a strip of
    // another colour (map 1 at 6332,468).
    let is_dyed_on_liquid_land = tile.hue != 0 && liquid_land_z(tile, resources, build).is_some();
    // The foam and the last drops of a fall lie on a pool a little below its foot. Still liquid at the height of the
    // foot would hide those drops and the rocks there, and end over the shore in a hard corner (map 5 at 506,1776).
    let sunk = StaticRenderTile { z: tile.z - (STIRRED_WATER_HEIGHT_Z - DRAWN_LIQUID_REACH_Z) as i16, ..tile };
    let z = match kind {
        SeenThrough::Ripples | SeenThrough::Crest(_) if is_on_liquid_land => None,
        SeenThrough::Ripples => Some(tile.z),
        SeenThrough::Crest(way) =>
            liquid_before_top_z(tile, way, statics(), frame, resources, surface_resolution_cache, build),
        _ if is_dyed_on_liquid_land => None,
        // The rock blended into the land is a dark hole in the foam of a waterfall's foot. In that of a lava fall it
        // glows, and still lava would end in a hard corner on the rock beside it (map 2 at 862,509).
        _ if is_on_liquid_land =>
            (liquid != STILL_LAVA && !is_amid_liquid_land(tile, resources, build)).then_some(tile.z),
        _ if plays_effect_alone(tile, frame, resources)
            && lies_on_drawn_liquid(sunk, statics(), frame, resources, surface_resolution_cache, build) => None,
        SeenThrough::Foot(way) | SeenThrough::StirredWater(way) =>
            stands_in_liquid(tile, way, statics, frame, resources, surface_resolution_cache, build).then_some(tile.z),
    };
    z.map(|z| StaticRenderTile { graphic: liquid, z, ..tile })
}

/// Whether `tile`, the foot of a fall that faces `way` or the stirred water before it, stands in its liquid: it does
/// unless the way ahead is open and dry, on a ledge or on dry land, where still liquid would show as a dark diamond.
/// The liquid runs on where there is liquid ahead, a piece of a lava shore too (map 0 at 6667,129), or where the next
/// step of the fall begins, ahead or down from the tile's own cell; and water stays where something stands ahead that
/// holds it in, as the wall of a basin does. Before a lava foot that is a boulder and no basin: still lava showed there
/// at night as a dark patch in the bright foot (map 2 at 972,489). Stirred water is itself the water ahead of the fall
/// behind it. The next step of a fall whose effects play counts only where the liquid runs on at its height, over the
/// top of the step (map 2 at 1762,39) or in the step's own pool: the rock shows through those effects, and still water
/// above the next step would end in a hard corner on the cliff (map 5 at 939,483).
fn stands_in_liquid<Statics: Iterator<Item = StaticRenderTile>>(
    tile: StaticRenderTile,
    way: IVec2,
    statics: impl Fn() -> Statics,
    frame: StaticCollectFrameConfig,
    resources: StaticCollectResources<'_>,
    surface_resolution_cache: &mut StaticSurfaceLikeResolutionCache,
    build: &mut StaticChunkBuildState,
) -> bool {
    let beside = |step: IVec2| StaticRenderTile {
        world_x: tile.world_x + step.x as f32,
        world_z: tile.world_z + step.y as f32,
        ..tile
    };
    let is_on = |cell: StaticRenderTile, other: &StaticRenderTile|
        (other.world_x, other.world_z) == (cell.world_x, cell.world_z);
    let is_piece_within = |other: &StaticRenderTile, down_to: i32| fall_of(other.graphic).is_some()
        && (-DRAWN_LIQUID_REACH_Z..=down_to).contains(&(i32::from(tile.z) - i32::from(other.z)));
    let tilemeta = resources.tilemeta_package();
    let top_z = |other: &StaticRenderTile| other.z
        + tilemeta.and_then(|meta| meta.item_tile(other.graphic.into())).map_or(0, |meta| i16::from(meta.height));
    let rises = |other: &StaticRenderTile| other.z <= tile.z && top_z(other) > tile.z;
    let plays = plays_effect_alone(tile, frame, resources);
    let is_next_step = |other: &StaticRenderTile| if plays {
        let liquid_z = if liquid_under_stand_in(other.graphic).is_some() { other.z } else { top_z(other) };
        fall_of(other.graphic).is_some() && is_at_height_of(tile, liquid_z.into())
    } else {
        is_piece_within(other, FALL_STEP_REACH_Z)
    };
    let is_lava = |other: &StaticRenderTile|
        FLAT_LAVA_PIECES.contains(&other.graphic) && is_at_height_of(tile, other.z.into());
    let is_wall = |graphic| fall_of(graphic).is_some_and(|fall| fall.walls.contains(&graphic));
    let (ahead, behind) = (beside(way), beside(-way));
    let liquid = liquid_under_stand_in(tile.graphic);
    let is_stirred = matches!(liquid, Some((_, SeenThrough::StirredWater(_))));
    let is_water = !matches!(liquid, Some((STILL_LAVA, _)));
    statics().any(|other| is_on(ahead, &other)
                && (is_next_step(&other) || is_water && rises(&other) || is_lava(&other))
            || is_on(tile, &other) && is_next_step(&other) && is_wall(other.graphic)
            || is_stirred && is_on(behind, &other) && is_piece_within(&other, STIRRED_WATER_HEIGHT_Z))
        || [Some(ahead), is_stirred.then_some(behind)].into_iter().flatten().any(|cell|
            lies_on_drawn_liquid(cell, statics(), frame, resources, surface_resolution_cache, build))
}

/// The height of the pool that `tile`, the top of a fall that faces `way`, falls into without a wall, as in a canal or
/// between two tiers (map 3 at 383,1943, map 2 at 577,454), though not above `tile`. None where that pool lies lower: a
/// longer fall begins there.
fn liquid_before_top_z(
    tile: StaticRenderTile,
    way: IVec2,
    statics: impl Iterator<Item = StaticRenderTile>,
    frame: StaticCollectFrameConfig,
    resources: StaticCollectResources<'_>,
    surface_resolution_cache: &mut StaticSurfaceLikeResolutionCache,
    build: &mut StaticChunkBuildState,
) -> Option<i16> {
    let heights = -DRAWN_LIQUID_REACH_Z..=STIRRED_WATER_HEIGHT_Z;
    pool_z(tile, way, heights, statics, frame, resources, surface_resolution_cache, build).map(|z| z.min(tile.z))
}

/// The still liquid over the top of a low fall `tile` whose effect plays: the pool behind it runs on, at its own
/// height, under the drops, which begin past its edge (`LOW_TOP_HEIGHT_Z`). Without it the ground of the cell lies bare
/// in a strip across the whole fall (map 2 at 577,454, map 1 at 1320,531). None where the cell's own land or another
/// static on it is that pool, or where the pool has a wall to its edge, over which the drops fall (map 1 at 3701,2216).
fn liquid_over_top<Statics: Iterator<Item = StaticRenderTile>>(
    tile: StaticRenderTile,
    statics: impl Fn() -> Statics,
    frame: StaticCollectFrameConfig,
    resources: StaticCollectResources<'_>,
    surface_resolution_cache: &mut StaticSurfaceLikeResolutionCache,
    build: &mut StaticChunkBuildState,
) -> Option<StaticRenderTile> {
    use uocf::enhanced::tileart::TaeFlag;
    let (graphic, SeenThrough::Crest(way)) = seen_through_to(tile, frame, resources, surface_resolution_cache)? else {
        return None;
    };
    let tilemeta = resources.tilemeta_package()?;
    let meta = |tile: StaticRenderTile| tilemeta.item_tile(tile.graphic.into());
    if i32::from(meta(tile)?.height) > LOW_TOP_HEIGHT_Z {
        return None;
    }
    let heights = DRAWN_LIQUID_REACH_Z + 1..=LOW_TOP_REACH_Z;
    let z = pool_z(tile, -way, heights, statics(), frame, resources, surface_resolution_cache, build)?;
    let behind = (tile.world_x - way.x as f32, tile.world_z - way.y as f32);
    let is_walled = statics().any(|other| (other.world_x, other.world_z) == behind && (tile.z..=z).contains(&other.z)
        && meta(other).is_some_and(|meta| meta.flags & TaeFlag::Wall.bits() != 0));
    let liquid = StaticRenderTile { graphic, z, ..tile };
    (!is_walled && !lies_on_drawn_liquid(liquid, statics(), frame, resources, surface_resolution_cache, build))
        .then_some(liquid)
}

/// The height of the pool on the cell `step` from that of `tile`, the highest within these `heights` over `tile`: of
/// its drawn liquid, or of the foot or the stirred water of a fall there, which stand in theirs.
fn pool_z(
    tile: StaticRenderTile,
    step: IVec2,
    heights: std::ops::RangeInclusive<i32>,
    statics: impl Iterator<Item = StaticRenderTile>,
    frame: StaticCollectFrameConfig,
    resources: StaticCollectResources<'_>,
    surface_resolution_cache: &mut StaticSurfaceLikeResolutionCache,
    build: &mut StaticChunkBuildState,
) -> Option<i16> {
    let (world_x, world_z) = (tile.world_x + step.x as f32, tile.world_z + step.y as f32);
    let is_within = |z: i32| heights.contains(&(z - i32::from(tile.z)));
    let land_z = liquid_land_z(StaticRenderTile { world_x, world_z, ..tile }, resources, build);
    statics
        .filter(|&other| (other.world_x, other.world_z) == (world_x, world_z)
            && is_within(other.z.into())
            && (liquid_under_stand_in(other.graphic).is_some() || lies_on_liquid_static(other, std::iter::once(other),
                frame, resources, surface_resolution_cache)))
        .map(|other| other.z)
        .chain(land_z.filter(|&z| is_within(z)).map(|z| z as i16))
        .max()
}

/// The wall of a fall `tile` once more, on top of itself, where the next piece of the fall above it begins higher than
/// the wall reaches, in its cell or, on the screen, in the cell behind it: the walls are painted for steps of
/// `FALL_WALL_RISE_Z`, and the maps have some a little higher, across which a dark line showed (map 5 at 929,469, map 0
/// at 6271,1783). It ends right under that piece, so that where nothing stands above a wall, no water rises over the
/// rock. Given as the wall whose picture shows and the one whose effect plays, over a higher gap (`PLAYED_WALL_GAP_Z`).
fn walls_up_to_next_piece(
    tile: StaticRenderTile,
    statics: impl Iterator<Item = StaticRenderTile>,
    frame: StaticCollectFrameConfig,
    resources: StaticCollectResources<'_>,
    surface_resolution_cache: &mut StaticSurfaceLikeResolutionCache,
) -> [Option<StaticRenderTile>; 2] {
    let Some(fall) = fall_of(tile.graphic).filter(|fall| fall.walls.contains(&tile.graphic)) else {
        return [None; 2];
    };
    let next_z = statics.filter(|other| fall.pieces.contains(&other.graphic)).filter_map(|other| {
        let is_on = |x: f32, z: f32| (other.world_x, other.world_z) == (x, z);
        if is_on(tile.world_x, tile.world_z) {
            (other.z > tile.z).then_some(other.z)
        } else if is_on(tile.world_x - 1.0, tile.world_z - 1.0) {
            (other.z >= tile.z).then_some(other.z + CELL_BEHIND_RISE_Z)
        } else {
            None
        }
    }).min();
    let Some(next_z) = next_z else { return [None; 2] };
    let wall_over = |least_gap: i32| (FALL_WALL_RISE_Z + least_gap..=FALL_STEP_REACH_Z)
        .contains(&(i32::from(next_z) - i32::from(tile.z)))
        .then(|| StaticRenderTile { z: next_z - FALL_WALL_RISE_Z as i16, ..tile });
    let played = wall_over(PLAYED_WALL_GAP_Z).filter(|_| plays_effect(tile, resources));
    if plays_effect_alone(tile, frame, resources) {
        return [played; 2];
    }
    let is_painted = matches!(collected_visual_kind(frame, tile, resources, surface_resolution_cache),
        Some(StaticVisualKind::EffectStandIn { .. }));
    [wall_over(PAINTED_WALL_GAP_Z).filter(|_| is_painted), played]
}

/// Whether `tile` is the foot of a fall, or the water before it, on a cell whose liquid land hides it: its four corners
/// all lie just above it, so that only the spikes of its painted spray would stand out of that liquid, or it rises from
/// the foot so steeply that it faces away from the viewer, and the foot lies behind it (map 5 at 903,535). Of a foot
/// that plays its effect the still liquid is left out so; for the effect itself see `effect_place`.
fn is_sunk_foot(
    tile: StaticRenderTile,
    frame: StaticCollectFrameConfig,
    resources: StaticCollectResources<'_>,
    surface_resolution_cache: &mut StaticSurfaceLikeResolutionCache,
    build: &mut StaticChunkBuildState,
) -> bool {
    if liquid_under_stand_in(tile.graphic).is_none()
        || seen_through_to(tile, frame, resources, surface_resolution_cache).is_none()
        || liquid_land_z(tile, resources, build).is_none() {
        return false;
    }
    let Some(corners) = land_corners_z(cell_of(tile), resources, build) else { return false };
    (DRAWN_LIQUID_REACH_Z + 1..=SUNK_FOOT_Z).contains(&(lowest_z(corners) - i32::from(tile.z)))
        || lies_behind_slope(tile, corners)
}

/// Whether the land of its cell, whose corners are at `corners` (`land_corners_z`), rises so steeply from `tile` toward
/// the viewer that it faces away.
fn lies_behind_slope(tile: StaticRenderTile, corners: [i32; 4]) -> bool {
    let [_, _, nearest, _] = corners;
    let lowest = lowest_z(corners);
    nearest - lowest >= CELL_BEHIND_RISE_Z.into() && is_at_height_of(tile, lowest)
}

fn lowest_z(corners: [i32; 4]) -> i32 {
    let [own, others @ ..] = corners;
    others.into_iter().fold(own, i32::min)
}

fn cell_of(tile: StaticRenderTile) -> UVec2 {
    UVec2::new(tile.world_x as u32, tile.world_z as u32)
}

/// The z of the corners of the land of `cell`: its own, then those east, south-east and south, or its own for one that
/// is not held.
fn land_corners_z(
    cell: UVec2,
    resources: StaticCollectResources<'_>,
    build: &mut StaticChunkBuildState,
) -> Option<[i32; 4]> {
    build.read_land(AtlasCells::new(cell, cell + UVec2::ONE));
    let corner_z = |corner: UVec2| {
        let UVec2 { x, y } = cell + corner;
        resources.land.read_cell(x, y).map(|land| i32::from(land.land_z()))
    };
    let own = corner_z(UVec2::ZERO)?;
    Some([UVec2::ZERO, UVec2::X, UVec2::ONE, UVec2::Y].map(|corner| corner_z(corner).unwrap_or(own)))
}

/// Whether `drawn`, how `tile` is drawn, is the picture that stands in for the effect the Enhanced Client shows alone
/// (`collected_effect_picture`), an Enhanced one or the Classic art: without it the static would be drawn another way.
/// The Classic art of an item that has a picture of its own beside its effect stands in for none.
fn stands_in_for_effect(
    tile: StaticRenderTile,
    drawn: Option<StaticVisualKind>,
    frame: StaticCollectFrameConfig,
    resources: StaticCollectResources<'_>,
    surface_resolution_cache: &mut StaticSurfaceLikeResolutionCache,
) -> bool {
    let mut kind = |picture| frame_visual_kind(frame, picture, tile.graphic, resources, surface_resolution_cache);
    collected_effect_picture(tile, frame, resources).is_some()
        && matches!(drawn, Some(StaticVisualKind::CcRegular { .. } | StaticVisualKind::EffectStandIn { .. }))
        && kind(None) != kind(Some(EffectFrameArt::Enhanced))
}

/// Whether the style draws liquid on the cell of `tile` at its height: Enhanced or Kingdom Reborn liquid land
/// (`lies_on_liquid_land`), or a static drawn from that land's liquid among `statics` (`lies_on_liquid_static`). A
/// whole tile of liquid is left out there: it would show as a diamond of another colour on the seamless liquid, where
/// the client shows its effect over that liquid (`is_effect_liquid_tile`) or the tile itself
/// (`is_pictured_liquid_tile`). Elsewhere it is the pool, and is drawn.
fn lies_on_drawn_liquid(
    tile: StaticRenderTile,
    statics: impl Iterator<Item = StaticRenderTile>,
    frame: StaticCollectFrameConfig,
    resources: StaticCollectResources<'_>,
    surface_resolution_cache: &mut StaticSurfaceLikeResolutionCache,
    build: &mut StaticChunkBuildState,
) -> bool {
    lies_on_liquid_land(tile, resources, build)
        || lies_on_liquid_static(tile, statics, frame, resources, surface_resolution_cache)
}

/// Whether `other_z` is the height of `tile`, within `DRAWN_LIQUID_REACH_Z`.
fn is_at_height_of(tile: StaticRenderTile, other_z: i32) -> bool {
    (other_z - i32::from(tile.z)).abs() <= DRAWN_LIQUID_REACH_Z
}

/// Whether one of the `statics` on the cell of `tile`, at its height, is drawn from the liquid of the Enhanced or
/// Kingdom Reborn land.
fn lies_on_liquid_static(
    tile: StaticRenderTile,
    mut statics: impl Iterator<Item = StaticRenderTile>,
    frame: StaticCollectFrameConfig,
    resources: StaticCollectResources<'_>,
    surface_resolution_cache: &mut StaticSurfaceLikeResolutionCache,
) -> bool {
    statics.any(|other| (other.world_x, other.world_z) == (tile.world_x, tile.world_z)
        && is_at_height_of(tile, other.z.into())
        && matches!(collected_visual_kind(frame, other, resources, surface_resolution_cache),
            Some(StaticVisualKind::TexLandEc { resolution }) if resolution.liquid_payload.is_some()))
}

/// Whether the land of the cell of `tile` is drawn as Enhanced or Kingdom Reborn liquid, at its height.
fn lies_on_liquid_land(
    tile: StaticRenderTile,
    resources: StaticCollectResources<'_>,
    build: &mut StaticChunkBuildState,
) -> bool {
    liquid_land_z(tile, resources, build).is_some_and(|land_z| is_at_height_of(tile, land_z))
}

/// Whether the land of the cells around that of `tile` is liquid too, as far as the land blends one ground into
/// another. Where one is not, its rock or sand lies in the liquid of the cell, and shows through the stirred water of a
/// fall (map 5 at 1175,1069).
fn is_amid_liquid_land(
    tile: StaticRenderTile,
    resources: StaticCollectResources<'_>,
    build: &mut StaticChunkBuildState,
) -> bool {
    let cell = UVec2::new(tile.world_x as u32, tile.world_z as u32);
    let around = AtlasCells::new(cell.saturating_sub(LAND_BLEND_REACH), cell + LAND_BLEND_REACH);
    build.read_land(around);
    (around.min.y..=around.max.y).all(|y| (around.min.x..=around.max.x).all(|x|
        resources.land.read_cell(x, y).is_some_and(is_liquid_land)))
}

/// Whether the style draws the land `land` as Enhanced or Kingdom Reborn liquid.
fn is_liquid_land(land: Rg16u) -> bool {
    land.terrain_flags() & TERRAIN_SHADER_FLAG_REVIEWED_LIQUID != 0
}

/// The height of the land of the cell of `tile`, if the style draws it as Enhanced or Kingdom Reborn liquid.
fn liquid_land_z(
    tile: StaticRenderTile,
    resources: StaticCollectResources<'_>,
    build: &mut StaticChunkBuildState,
) -> Option<i32> {
    let cell = UVec2::new(tile.world_x as u32, tile.world_z as u32);
    // The land's arriving or changing rebuilds the chunk.
    build.read_land(AtlasCells::new(cell, cell));
    let land = resources.land.read_cell(cell.x, cell.y)?;
    is_liquid_land(land).then(|| land.land_z().into())
}

/// How a static that stands in the world is seen, its picture aside: what goes for its effect too.
struct StaticView<'a> {
    /// The tile data of the art it is drawn from, and their package (`drawn_tile_data`).
    tilemeta_package: Option<&'a udd_assets::tilemeta::TileMetaPackage>,
    tilemeta: Option<&'a udd_assets::tilemeta::TileMetaItemTile>,
    cut: StaticCut,
    /// `cave_instance_flags`.
    cave_flags: u32,
}

/// The `StaticView` of `tile`, drawn as `visual_kind`; `None` for a NoDraw static and for one a cave hides.
fn resolve_static_view<'a>(
    tile: StaticRenderTile,
    visual_kind: Option<StaticVisualKind>,
    frame: StaticCollectFrameConfig,
    resources: StaticCollectResources<'a>,
    surface_resolution_cache: &mut StaticSurfaceLikeResolutionCache,
    build: &mut StaticChunkBuildState,
) -> Option<StaticView<'a>> {
    let (tilemeta_package, tilemeta) =
        drawn_tile_data(visual_kind, tile.graphic, resources.tilemeta_package(),
            resources.tilemeta_package_for_art(Some(ClientTextureSource::Cc)), resources.kingdom_reborn);
    if visual_kind.is_some() && tilemeta.is_some_and(|meta| meta.is_nodraw()) {
        return None;
    }
    let (cell_x, cell_y) = (tile.world_x as i32, tile.world_z as i32);
    let flags = tilemeta.map_or(0, |meta| meta.flags);
    // What the caves do to the static follows from its cell's caves alone, with or without caves: their arriving or
    // changing there rebuilds the chunk. The player's cave reads the cells next to it too, but a change of it changes
    // them with it (`PlayerCave::changed_blocks`).
    build.read_caves(cell_x, cell_y);
    // In the player's cave, and outside it (caves.rs): the cave's statics are drawn whole, whatever the z-view limit.
    let player_cave = resources.player_cave.map(|cave| {
        let land_z = || build.own_land.land_z(None, frame.map_id, cell_x, cell_y);
        cave.static_view(cell_x, cell_y, tile.z, flags, tilemeta.map_or(0, |meta| meta.height), land_z)
    });
    // Above the player's floor, with the z-view limit on, the static is left out when the chunk is assembled, and
    // picking skips it too (`StaticCut`). A roof under KR's cut reads its own cell's land.
    let own_land_z = (flags & uocf::enhanced::tileart::TaeFlag::Roof.bits() != 0)
        .then(|| build.own_land.averaged_land_z(None, frame.map_id, cell_x, cell_y))
        .flatten();
    // Over a cave drawn over the map, and in it (caves.rs).
    let cave = player_cave.unwrap_or_else(|| resources.caves.map_or(CaveStatic::Outside, |caves|
        caves.static_view(cell_x, cell_y, tile.z)));
    if cave == CaveStatic::Hidden {
        return None;
    }
    // Outside the caves, a cave's floor under its cell's land, where that land is drawn, is covered, as the Classic
    // client draws a cell's land after the floors under it: its art, standing upright at one depth, would show through
    // the lower part of a steep land, as teeth along a cave mouth's black opening.
    let mut covering_land_z = || {
        // The NoDraw test reads the drawn land: its arriving or changing rebuilds the chunk.
        if let (Ok(x), Ok(y)) = (u32::try_from(cell_x), u32::try_from(cell_y)) {
            build.read_land(AtlasCells::new(UVec2::new(x, y), UVec2::new(x, y)));
        }
        covering_land_z(build.own_land.land_z(None, frame.map_id, cell_x, cell_y),
            resources.land, cell_x, cell_y)
    };
    // Read only for a floor, as a read of the drawn land rebuilds the chunk when that land changes.
    let mut covering = None;
    let buried = player_cave.is_none() && cave == CaveStatic::Outside
        && is_buried_floor(flags, tilemeta.map_or(0, |meta| meta.height), tile.z, || {
            covering = covering_land_z();
            covering
        });
    let buried_by_land_z = covering.filter(|_| buried);
    let stands_in_for_effect =
        stands_in_for_effect(tile, visual_kind, frame, resources, surface_resolution_cache);
    let cut = StaticCut {
        flags,
        z: tile.z,
        own_land_z,
        uncut: player_cave == Some(CaveStatic::Lifted),
        x: cell_x,
        y: cell_y,
        buried_by_land_z,
        stands_in_for_effect,
    };
    Some(StaticView { tilemeta_package, tilemeta, cut, cave_flags: cave_instance_flags(cave, player_cave.is_some()) })
}

/// Adds the anchor of the effect that `tile` plays, if it plays one (`EffectItems::draws`) that is seen there
/// (`effect_place`). The effect of the top of a fall plays over the `liquid_over_top` too, and that of any piece over
/// the pictures up to the priority z `over_pictures` (`over_fall_pictures`). The Enhanced Client leaves the effect of a
/// HoverOver item out with its picture.
fn emit_effect_anchor(
    tile: StaticRenderTile,
    liquid_over_top: Option<StaticRenderTile>,
    over_pictures: Option<f32>,
    frame: StaticCollectFrameConfig,
    resources: StaticCollectResources<'_>,
    surface_resolution_cache: &mut StaticSurfaceLikeResolutionCache,
    build: &mut StaticChunkBuildState,
) {
    if !plays_effect(tile, resources) {
        return;
    }
    let visual_kind = collected_visual_kind(frame, tile, resources, surface_resolution_cache);
    let Some(view) = resolve_static_view(tile, visual_kind, frame, resources, surface_resolution_cache, build)
        .filter(|view| view.cut.flags & uocf::enhanced::tileart::TaeFlag::HoverOver.bits() == 0)
    else {
        return;
    };
    let Some((priority_z, ground_z)) = effect_place(tile, view.tilemeta, resources, build) else { return };
    let priority_z = liquid_over_top.map_or(priority_z, |liquid|
        priority_z.max(resolve_priority_z_units(liquid.z, view.tilemeta)));
    let priority_z = over_pictures.map_or(priority_z, |over_pictures| priority_z.max(over_pictures));
    let anchor = EffectAnchor {
        graphic: tile.graphic,
        hue: tile.hue,
        cell: [tile.world_x as u16, tile.world_z as u16],
        base_world_y: f32::from(tile.z) * frame.height_scale,
        depth_anchor: apply_static_world_anchor_translation(tile.world_x, tile.world_z).into(),
        priority_z,
        ground_world_y: ground_z as f32 * frame.height_scale,
        cave_flags: view.cave_flags,
    };
    build.effect_anchors.push((anchor, view.cut));
}

/// The priority z, counted from its own row, that the effect of `piece` needs to play over the pictures of its fall
/// around it, where both show: a fall is a stack of pieces, and the picture of the one above hides the top of the water
/// below it, in a dark band, and that of the crest beside it, one row nearer, the edge of its drops. No picture of the
/// row before it counts where another static stands before the piece, or the drops would lie over a rock on the crest
/// (map 5 at 501,1775). `None` for the foot of a fall, whose foam would lie on the rocks before it, and for what is no
/// fall: their effects play over their own picture alone.
fn over_fall_pictures<Statics: Iterator<Item = StaticRenderTile>>(
    piece: StaticRenderTile,
    nearby_statics: impl Fn() -> Statics,
    frame: StaticCollectFrameConfig,
    resources: StaticCollectResources<'_>,
    surface_resolution_cache: &mut StaticSurfaceLikeResolutionCache,
) -> Option<f32> {
    let fall = fall_of(piece.graphic).filter(|fall| piece.graphic <= *fall.walls.end())?;
    if !frame.effect_display.shows_frames() || !plays_effect(piece, resources) {
        return None;
    }
    let mut tile_data = |tile: StaticRenderTile| {
        let kind = collected_visual_kind(frame, tile, resources, surface_resolution_cache);
        let cc_art = resources.tilemeta_package_for_art(Some(ClientTextureSource::Cc));
        drawn_tile_data(kind, tile.graphic, resources.tilemeta_package(), cc_art, resources.kingdom_reborn).1
    };
    let steps_to = |other: &StaticRenderTile|
        ((other.world_x - piece.world_x) as i32, (other.world_z - piece.world_z) as i32);
    let rise_of = |other: &StaticRenderTile| i32::from(other.z) - i32::from(piece.z);
    let height = tile_data(piece).map_or(0, |tile| i32::from(tile.height));
    let is_covered = nearby_statics().filter(|other| !fall.pieces.contains(&other.graphic)
        && matches!(steps_to(other), (0, 0) | (1, 0) | (0, 1)) && (1..height).contains(&rise_of(other)))
        .any(|other| tile_data(other).is_some_and(|tile| tile.height != 0 && !tile.is_nodraw()));
    nearby_statics().filter(|other| fall.pieces.contains(&other.graphic)).filter_map(|other| {
        let (row, reach) = match steps_to(&other) {
            (0, 0) | (1, -1) | (-1, 1) => (0.0, FALL_PICTURE_ABOVE_Z),
            (1, 0) | (0, 1) if !is_covered => (1.0, FALL_PICTURE_BESIDE_Z),
            _ => return None,
        };
        (rise_of(&other) <= reach).then(|| resolve_priority_z_units(other.z, tile_data(other))
            + row * PRIORITY_Z_STEPS_PER_ROW as f32)
    }).reduce(f32::max)
}

/// The priority z of the effect of `tile` and the z of the ground it spreads over: those of its picture, or of the land
/// of its cell where the item stands in it. A cell's land has one priority z, that of its middle, and the piece of a
/// fall lies before the cliff of its own cell, however far up that reaches, and before the cliffs beside it, which it
/// reaches over. An item that lies under its land altogether is hidden with its effect, but for the foot of a fall just
/// under its liquid, whose foam lies on that liquid in the client too. Land that rises a little toward the viewer, up
/// to `MOBILE_GROUND_REACH_Z`, stays under the effect as it does under a mobile. `None` for a foot in liquid behind the
/// slope of its own cell, where the client strews the foam across the open water.
fn effect_place(
    tile: StaticRenderTile,
    tilemeta: Option<&udd_assets::tilemeta::TileMetaItemTile>,
    resources: StaticCollectResources<'_>,
    build: &mut StaticChunkBuildState,
) -> Option<(f32, i32)> {
    let (priority_z, z, cell) = (resolve_priority_z_units(tile.z, tilemeta), i32::from(tile.z), cell_of(tile));
    let Some(corners) = land_corners_z(cell, resources, build) else {
        return Some((priority_z, z));
    };
    let is_foot_in_liquid =
        liquid_under_stand_in(tile.graphic).is_some() && liquid_land_z(tile, resources, build).is_some();
    if is_foot_in_liquid && lies_behind_slope(tile, corners) {
        return None;
    }
    let reach = if is_foot_in_liquid { SUNK_FOOT_Z } else { tilemeta.map_or(0, |tile| i32::from(tile.height)) };
    let lowest = lowest_z(corners);
    if lowest > z + reach {
        return Some((priority_z, z));
    }
    let land_priority_z =
        |[top, right, bottom, left]: [i32; 4]| average_land_z(top, right, bottom, left) + LAND_PRIORITY_Z_OFFSET;
    let mut priority_z = priority_z.max(land_priority_z(corners) as f32);
    if fall_of(tile.graphic).is_some() {
        for beside in CELLS_BESIDE.iter().filter_map(|step| cell.checked_add_signed(*step)) {
            let land = land_corners_z(beside, resources, build).filter(|land| lowest_z(*land) <= z + reach);
            priority_z = land.map_or(priority_z, |land| priority_z.max(land_priority_z(land) as f32));
        }
    }
    let [_, _, bottom, _] = corners;
    let ground_z = z.max(lowest);
    let ground_z = if bottom <= ground_z + MOBILE_GROUND_REACH_Z { ground_z.max(bottom) } else { ground_z };
    Some((priority_z, ground_z))
}

/// Emits `render_tile`, of the placed object `owner` if any, standing over the ground at `ground_z`.
fn emit_static_render_tile(
    render_tile: StaticRenderTile,
    owner: Option<PlacedId>,
    ground_z: i32,
    farther_floor_at: impl Fn(i32) -> bool,
    frame: StaticCollectFrameConfig,
    resources: StaticCollectResources<'_>,
    sprite_atlas: &ArtPageGeometry,
    ground_atlas: &ArtPageGeometry,
    surface_resolution_cache: &mut StaticSurfaceLikeResolutionCache,
    build: &mut StaticChunkBuildState,
) {
    // Whatever item's picture it shows, it is picked as itself.
    let picked_tile = render_tile;
    let render_tile = StaticRenderTile { graphic: shown_item(render_tile.graphic, frame.art_source), ..render_tile };
    let enhanced_package = resources.tilemeta_package();
    let graphic = u32::from(render_tile.graphic);
    let enhanced_tilemeta = enhanced_package.and_then(|meta| meta.item_tile(graphic));
    let visual_kind = collected_visual_kind(frame, render_tile, resources, surface_resolution_cache);
    // In dot mode a liquid keeps its art and material, as at street level; another static is a radar dot, or is not
    // drawn when it has none (`radar_dot_color`).
    let liquid = |kind: &StaticVisualKind| (enhanced_tilemeta.is_some_and(|meta| meta.is_wet())
        || enhanced_package.is_some_and(|package| package.uses_water_shader(graphic))
        || resources.kingdom_reborn.is_some_and(|kr| kr.tilemeta.uses_water_shader(graphic))) && match kind {
        StaticVisualKind::TexLandEc { resolution } => resolution.liquid_payload.is_some(),
        StaticVisualKind::CcRegular { .. } | StaticVisualKind::EcSurface { .. } => {
            let (package, meta) = drawn_tile_data(Some(*kind), render_tile.graphic, enhanced_package,
                resources.tilemeta_package_for_art(Some(ClientTextureSource::Cc)), resources.kingdom_reborn);
            static_visual_renders_wet(*kind, meta, package, graphic)
        }
        // The picture itself renders dry; its Classic art would stay too.
        StaticVisualKind::EffectStandIn { .. } => true,
        _ => false,
    };
    let radar_dot = if frame.is_dot_mode && !visual_kind.as_ref().is_some_and(liquid) {
        let Some(color) = radar_dot_color(enhanced_tilemeta) else {
            return;
        };
        Some(color)
    } else {
        None
    };
    let Some(view) = resolve_static_view(render_tile, visual_kind, frame, resources, surface_resolution_cache, build)
    else {
        return;
    };
    let StaticView { tilemeta_package, tilemeta, cut, cave_flags } = view;
    let flags = cut.flags;
    // A static drawn from the Kingdom Reborn packages renders wet by its Kingdom Reborn material.
    let renders_wet = visual_kind.map_or_else(|| static_tile_renders_wet(tilemeta, tilemeta_package,
        u32::from(render_tile.graphic), frame.art_source), |kind|
        static_visual_renders_wet(kind, tilemeta, tilemeta_package, u32::from(render_tile.graphic)));
    let info = StaticTileRenderInfo {
        tile: render_tile,
        tilemeta,
        world_x: render_tile.world_x,
        world_z: render_tile.world_z,
        depth_class: resolve_static_depth_class(tilemeta, renders_wet),
        is_wet_flags: u32::from(renders_wet) | cave_flags
            | super::light_scene::static_light_class_flags(tilemeta.map_or(0, |meta| meta.flags),
                tilemeta.map_or(0, |meta| meta.height))
            | wall_cap_meets_floor_flag(flags, render_tile.z, tilemeta.map_or(0, |meta| meta.height), farther_floor_at)
            | visual_kind.map_or(0, |kind| land_grade_flag(kind, render_tile.graphic, flags, enhanced_package,
                enhanced_tilemeta, resources.tex_art_ec_package(), resources.tex_land_ec_package(),
                surface_resolution_cache))
            | if matches!(visual_kind, Some(StaticVisualKind::EffectStandIn { .. })) { STAND_IN_FLAGS } else { 0 },
        light: stand_in_light(visual_kind, frame.land_style, render_tile.graphic),
        base_world_y: (render_tile.z as f32) * frame.height_scale,
        // The effect it stands in for casts no shadow: neither the KR client's, a copy of its own picture of the item
        // and not of this one, nor a projected one (art/projected_shadow.wesl reads the same flags).
        client_shadow_flags: if cut.stands_in_for_effect { 0 } else { client_shadow_flags(tilemeta) },
        client_shadow_height: (i32::from(render_tile.z) - ground_z) as f32,
        client_grunge_flags: client_grunge_flags(tilemeta_package, render_tile.graphic, flags),
    };

    let before = (build.sprite_instances.len(), build.ground_instances.len());
    if let Some(visual_kind) = visual_kind {
        emit_art_static_tile(
            info,
            frame,
            resources,
            visual_kind,
            radar_dot,
            sprite_atlas,
            ground_atlas,
            surface_resolution_cache,
            build,
        );
    }
    if let Some(color) = radar_dot && before == (build.sprite_instances.len(), build.ground_instances.len()) {
        emit_dot_static_tile(info, frame, resources, color, build);
    }
    // Every instance has its pick tile and its cut, the dots' too.
    if before != (build.sprite_instances.len(), build.ground_instances.len()) {
        let index = build.pick_tiles.len();
        build.pick_tiles.push(StaticPickTile { tile: picked_tile, is_wet: info.is_wet_flags & 1 != 0, owner });
        build.cuts.push(cut);
        build.heights.push(tilemeta.map_or(0, |meta| meta.height));
        if before.0 < build.sprite_instances.len() {
            let inst = build.sprite_instances.last().unwrap();
            build.sprite_pick_indices.push((static_depth_key(inst.tile_x, inst.tile_y,
                inst.priority_z_units), index));
        } else {
            let inst = build.ground_instances.last().unwrap();
            build.ground_pick_indices.push((static_depth_key(inst.tile_x, inst.tile_y,
                inst.priority_z_units), index));
        }
    }
}

/// `STATIC_FLAG_CAP_MEETS_FLOOR` for a wall to the light scene (`static_light_class_flags` of its tile `flags`), at `z`
/// and `height` tall, whose top a floor lies on in the farther row (`farther_floor_at` of the top's z, a Surface's or
/// Bridge's top in the cell west or north of it): the castles' wall-walks. Else 0: a wall under a roof, or under
/// another wall stacked on it, keeps its cap in its row, in front of what stands on its top there.
fn wall_cap_meets_floor_flag(flags: u64, z: i16, height: i8, farther_floor_at: impl Fn(i32) -> bool) -> u32 {
    let light_class = super::light_scene::static_light_class_flags(flags, height);
    if light_class & super::light_scene::STATIC_FLAG_LIGHT_WALL == 0 || height <= 0
        || !farther_floor_at(i32::from(z) + i32::from(height)) {
        return 0;
    }
    STATIC_FLAG_CAP_MEETS_FLOOR
}

/// A packed static's cell as a render tile, for the ground lookup.
fn static_cell_tile(block_x: u32, block_y: u32, tile: uocf::classic::statics::PackedStaticTile) -> StaticRenderTile {
    StaticRenderTile {
        graphic: tile.graphic,
        world_x: (block_x * MAP_STORAGE_BLOCK_TILE_DIM + u32::from(tile.x_offset())) as f32,
        world_z: (block_y * MAP_STORAGE_BLOCK_TILE_DIM + u32::from(tile.y_offset())) as f32,
        z: tile.z(),
        hue: tile.hue,
    }
}

/// A placed tile as a render tile (`world::placed`).
fn placed_render_tile(tile: &PlacedTile) -> StaticRenderTile {
    StaticRenderTile { graphic: tile.graphic, world_x: f32::from(tile.x), world_z: f32::from(tile.y), z: tile.z,
        hue: tile.hue }
}

/// The tops of the Surface and Bridge tiles among `tiles`, by cell.
fn client_shadow_surface_tops(
    tiles: impl Iterator<Item = StaticRenderTile>,
    tilemeta: Option<&udd_assets::tilemeta::TileMetaPackage>,
) -> Vec<((i32, i32), i32)> {
    use uocf::enhanced::tileart::TaeFlag;
    let Some(tilemeta) = tilemeta else {
        return Vec::new();
    };
    let ground_flags = TaeFlag::Surface.bits() | TaeFlag::Bridge.bits();
    tiles
        .filter_map(|tile| {
            let meta = tilemeta.item_tile(u32::from(tile.graphic))?;
            (meta.flags & ground_flags != 0).then(|| {
                ((tile.world_x as i32, tile.world_z as i32), i32::from(tile.z) + i32::from(meta.height))
            })
        })
        .collect()
}

/// The land z of a cell, its own corner's, read from the map package through `land` (`PackageLand`), which holds every
/// cell whether or not its map block is loaded, or was evicted: the lights read the same land however it loaded.
/// `None` off the map, or while the map is not open.
pub(crate) fn static_land_z(land: &std::cell::RefCell<PackageLand>, map_planes: Option<&MapPlanesRes>, map_id: u32,
    cell: (i32, i32)) -> Option<i16> {
    let land_z = land.borrow_mut().land_z(map_planes, map_id, cell.0, cell.1)?;
    i16::try_from(land_z).ok()
}

/// The client's ground under a shadow caster at `z` (0x00587770): the land z capped at `z`, or the top of a Surface or
/// Bridge in the cell at most `CLIENT_SHADOW_GROUND_REACH_Z` above `z`, whichever is higher. While the land's block is
/// not loaded, the land counts as level with the caster (a caster on the ground, h = 0).
fn client_shadow_ground_z(z: i16, land_z: Option<i16>, surface_tops: impl Iterator<Item = i32>) -> i32 {
    let z = i32::from(z);
    let land = land_z.map_or(z, |land| i32::from(land).min(z));
    surface_tops
        .filter(|top| *top <= z + CLIENT_SHADOW_GROUND_REACH_Z)
        .fold(land, i32::max)
}

/// `STATIC_FLAG_CLIENT_GRUNGE` when the KR client grunges `graphic`, by item id whatever art draws it, with
/// `STATIC_FLAG_CLIENT_GRUNGE_FADES` when its tile data `flags` make it architecture, whose grunge fades out past the
/// client's view even when the shader keeps the plants' full grunge (`client_grunge_fades`); else 0.
fn client_grunge_flags(tilemeta: Option<&udd_assets::tilemeta::TileMetaPackage>, graphic: u16, flags: u64) -> u32 {
    if tilemeta.is_some_and(|package| package.item_has_client_grunge(u32::from(graphic))) {
        STATIC_FLAG_CLIENT_GRUNGE | if client_grunge_fades(flags) { STATIC_FLAG_CLIENT_GRUNGE_FADES } else { 0 }
    } else {
        0
    }
}

/// `SpriteInstance::client_grunge_anchor` of a tile: the KR client's base point, the EC billboard anchor.
fn client_grunge_anchor(tile: StaticRenderTile) -> [f32; 2] {
    let (world_x, world_z) = apply_static_world_anchor_translation(tile.world_x, tile.world_z);
    [world_x, world_z]
}

/// `SpriteInstance::client_shadow_flags` for a tile: whether the KR client casts its shadow, and through the wall
/// branch.
fn client_shadow_flags(tilemeta: Option<&udd_assets::tilemeta::TileMetaItemTile>) -> u32 {
    use uocf::enhanced::tileart::TaeFlag;
    let Some(meta) = tilemeta else {
        return 0;
    };
    if meta.flags & CLIENT_SHADOW_EXCLUDED_FLAGS != 0 {
        return 0;
    }
    let wall = if meta.flags & TaeFlag::Wall.bits() != 0 { CLIENT_SHADOW_FLAG_WALL } else { 0 };
    CLIENT_SHADOW_FLAG_CASTS | wall
}

/// Whether a static has a radar dot. As on the clients' radars and in the map tools, a NoDraw or HoverOver item (the
/// markers of spawn points, glows and hover spots, which ClassicUO's `CanBeDrawn` lists by id) has none, nor has one
/// whose radar colour is black, the colour the radar files give the art they leave out.
fn has_radar_dot(meta: &udd_assets::tilemeta::TileMetaItemTile) -> bool {
    use uocf::enhanced::tileart::TaeFlag;
    const NO_RADAR_DOT_FLAGS: u64 = TaeFlag::NoDraw.bits() | TaeFlag::HoverOver.bits();
    meta.flags & NO_RADAR_DOT_FLAGS == 0 && meta.radar_color[..3] != [0; 3]
}

/// The colour of a static's radar dot (`SpriteInstance::color_rgba`), from its Enhanced tile data (`meta`) whatever
/// art draws it; `None` when it has no dot (`has_radar_dot`).
fn radar_dot_color(meta: Option<&udd_assets::tilemeta::TileMetaItemTile>) -> Option<[f32; 4]> {
    let color = meta.filter(|meta| has_radar_dot(meta))?.radar_color;
    Some([
        color[0] as f32 / 255.0,
        color[1] as f32 / 255.0,
        color[2] as f32 / 255.0,
        1.0,
    ])
}

/// The radar dot of a static whose art does not stand upright (`emit_art_radar_dot`), or that has no art: its cell's.
fn emit_dot_static_tile(
    info: StaticTileRenderInfo<'_>,
    frame: StaticCollectFrameConfig,
    resources: StaticCollectResources<'_>,
    color_rgba: [f32; 4],
    build: &mut StaticChunkBuildState,
) {
    let local_light_corners = static_art_point_local_light_corners(
        frame.static_art_local_lights,
        resources.static_lights,
        frame.map_id,
        info.world_x,
        info.world_z,
        info.base_world_y,
    );
    let priority_z_units =
        resolve_priority_z_units(info.tile.z, info.tilemeta);
    let bias = depth_class_y_bias(info.depth_class);
    let encoded_depth_class = info.depth_class.encoded();
    let world_y = info.base_world_y + bias;
    // Use the same cell depth as the terrain, so radar dots sort by height within the cell.
    // Liquid statics cover the cell itself, like the terrain underneath them.
    let (tile_x, tile_y) = cell_depth_anchor(info.world_x, info.world_z);
    let flat_quad = if info.is_wet_flags & 1 != 0 { FLAT_QUAD_EC_SURFACE } else { 0 };
    // An upright dot reaches a roof step higher, so the dots of a sloping roof close up; a liquid dot keeps its cell.
    let dot_height = if flat_quad == 0 {
        RADAR_DOT_SIZE + RADAR_DOT_ROOF_STEP_Z * UO_Z_TO_WORLD_SCALE
    } else {
        RADAR_DOT_SIZE
    };

    build.sprite_instances.push(SpriteInstance {
        world_x: info.world_x,
        world_z: info.world_z,
        world_y,
        layer: NO_ART_PAGE_SLOT,
        packed: SpriteInstanceBits { depth_class: encoded_depth_class, flat_quad, ..default() }.pack(),
        base_world_y: info.base_world_y,
        uv_min: [0.0, 0.0],
        uv_max: [0.0, 0.0],
        local_min: [0.0, 0.0],
        local_max: [RADAR_DOT_SIZE, dot_height],
        tile_x,
        tile_y,
        priority_z_units,
        is_wet_flags: info.is_wet_flags,
        texture_stretch: 0.0,
        material_item_id: 0,
        client_shadow_height: 0.0,
        art_stats: ART_STATS_NONE,
        client_grunge_anchor: [0.0; 2],
        local_light_corners,
        color_rgba,
    });
}

/// The radar dot of a static drawn with the upright art `resolved`: in the art's card, at the art's depth, as at street
/// level, so the dots of a roof hide what lies under it. The vertex shader shrinks the card to the part the art's
/// opaque texels fill (art/art_stats.wesl). Untextured (`uv_max` zero), unhued, casting no shadow.
fn emit_art_radar_dot(
    info: StaticTileRenderInfo<'_>,
    resolved: ResolvedArtSprite,
    (anchored_world_x, anchored_world_z, world_y): (f32, f32, f32),
    encoded_depth_class: u32,
    priority_z_units: f32,
    color_rgba: [f32; 4],
    build: &mut StaticChunkBuildState,
) {
    let bounds = resolve_static_billboard_bounds(resolved.source_pixel_ratio, resolved.offset_x, resolved.offset_y,
        resolved.logical_width, resolved.logical_height);
    let (tile_x, tile_y) = sprite_depth_anchor(FLAT_QUAD_BILLBOARD, anchored_world_x, anchored_world_z);
    let layer = art_page_slot(&mut build.sprite_pages, resolved.page);
    build.sprite_instances.push(SpriteInstance {
        world_x: anchored_world_x,
        world_z: anchored_world_z,
        world_y,
        layer,
        packed: SpriteInstanceBits { depth_class: encoded_depth_class, ..default() }.pack(),
        base_world_y: info.base_world_y,
        local_min: [bounds.local_min_x, bounds.local_min_y],
        local_max: [bounds.local_max_x, bounds.local_max_y],
        tile_x,
        tile_y,
        priority_z_units,
        is_wet_flags: info.is_wet_flags,
        art_stats: resolved.stats,
        color_rgba,
        ..bytemuck::Zeroable::zeroed()
    });
}

/// The static's art (`visual_kind`), or in dot mode its radar dot of colour `radar_dot` (`emit_art_radar_dot`) when
/// its art stands upright; else nothing, which leaves its dot to its cell (`emit_dot_static_tile`).
fn emit_art_static_tile(
    info: StaticTileRenderInfo<'_>,
    frame: StaticCollectFrameConfig,
    resources: StaticCollectResources<'_>,
    visual_kind: StaticVisualKind,
    radar_dot: Option<[f32; 4]>,
    sprite_atlas: &ArtPageGeometry,
    ground_atlas: &ArtPageGeometry,
    surface_resolution_cache: &mut StaticSurfaceLikeResolutionCache,
    build: &mut StaticChunkBuildState,
) {
    let bias = if matches!(visual_kind, StaticVisualKind::TexLandEc { .. }) {
        GROUND_ART_Y_BIAS
    } else {
        depth_class_y_bias(info.depth_class)
    };
    let encoded_depth_class = info.depth_class.encoded();
    let priority_z_units =
        resolve_priority_z_units(info.tile.z, info.tilemeta);
    let world_y = info.base_world_y + bias;
    let material_item_id = visual_kind.material_item_id(info.tile.graphic);
    let Some((billboard_source, resolved_sprite, texture_stretch)) = resolve_art_static_sprite(
        visual_kind,
        resources,
        sprite_atlas,
        ground_atlas,
    ) else {
        return;
    };

    // CC water/shoreline statics (placed as items) must lie flat like the terrain water
    // beneath them, not stand up as billboards. They stay in the sprite pipeline but render a
    // flat XZ quad (see emit_cc_surface_like_flat_static_instance / main.wesl).
    // Gate on IsWet only (cc_static_tile_renders_flat), NOT the broad static_tile_is_surface_like:
    // the latter also matches non-water "surface-like" tiles (floors, elevated roofs) which are
    // upright CC sprite art and must stay billboards. See cc_static_tile_renders_flat.
    // Separately admit tile-sized dry diamonds only on a resident, level map cell.
    let cc_surface_like_flat = matches!(billboard_source, ClientTextureSource::Cc)
        && resolved_sprite.as_ref().is_some_and(|sprite| {
            let cell = UVec2::new(info.world_x as u32, info.world_z as u32);
            build.read_land(AtlasCells::new(cell, cell + UVec2::ONE));
            cc_static_uses_flat_geometry(info.tilemeta, sprite.logical_width, sprite.logical_height,
                info.world_x, info.world_z, info.tile.z, resources.land)
        });

    let (anchored_world_x, anchored_world_z) = if cc_surface_like_flat {
        // Flat ground quad: no upright-billboard centering translation (mirrors TexLandEc).
        (info.world_x, info.world_z)
    } else {
        surface_like_static_world_anchor(visual_kind, info.world_x, info.world_z)
    };

    if let Some(color) = radar_dot {
        // A ground art, an item surface, a flat or a wet one, and the missing art, measured by none, dot their cells; so
        // does a floor tile, whose dots then tile its floor as at street level (its art's own would not meet).
        let upright = !cc_surface_like_flat && info.is_wet_flags & 1 == 0
            && !matches!(visual_kind, StaticVisualKind::EcSurface { .. }) && !floor_tile(info.tilemeta);
        if let Some(resolved) = resolved_sprite.filter(|resolved| upright && resolved.stats != ART_STATS_NONE) {
            emit_art_radar_dot(info, resolved, (anchored_world_x, anchored_world_z, world_y), encoded_depth_class,
                priority_z_units, color, build);
        }
    } else if let Some(resolved) = resolved_sprite {
        let (hue_id, hue_flags) = static_hue_payload(info.tile.hue);
        if matches!(visual_kind, StaticVisualKind::TexLandEc { .. }) {
            emit_ground_static_instance(
                info,
                frame,
                resources,
                resolved,
                anchored_world_x,
                anchored_world_z,
                world_y,
                encoded_depth_class,
                priority_z_units,
                texture_stretch,
                match visual_kind { StaticVisualKind::TexLandEc { resolution } => resolution.liquid_payload, _ => None },
                material_item_id,
                hue_id,
                hue_flags,
                build,
            );
        } else if cc_surface_like_flat {
            emit_cc_surface_like_flat_static_instance(
                info,
                frame,
                resources,
                resolved,
                anchored_world_x,
                anchored_world_z,
                world_y,
                encoded_depth_class,
                priority_z_units,
                hue_id,
                hue_flags,
                build,
            );
        } else {
            emit_billboard_static_instance(
                info,
                frame,
                resources,
                resolved,
                billboard_source,
                matches!(visual_kind, StaticVisualKind::EcSurface { .. }),
                texture_stretch,
                material_item_id,
                anchored_world_x,
                anchored_world_z,
                world_y,
                encoded_depth_class,
                priority_z_units,
                hue_id,
                hue_flags,
                build,
            );
        }
        // The sprite just emitted names the animation it plays.
        if let Some(animation) = static_animation(visual_kind, info.tile.graphic, cc_surface_like_flat, info.tilemeta,
            resources.tilemeta_package()) {
            let item = build.animated_items.entry(animation.record).or_insert_with(|| {
                resolve_animated_item(animation, visual_kind, resolved, cc_surface_like_flat, frame, resources,
                    sprite_atlas, ground_atlas, surface_resolution_cache).map(Arc::new)
            });
            if let (Some(item), Some(instance)) = (item, build.sprite_instances.last_mut()) {
                instance.layer |= item_record_bits(item.record);
            }
        }
    }
}

/// The `animation` of an item whose statics are drawn as `visual_kind` from the art `base`, laid `flat` or not: each
/// frame drawn as a static of the frame's item is (`emit_art_static_tile`), on the anchor of the item's own; an
/// Enhanced one in the item's place when it has its size (`enhanced_frame_shift`). `None` for one whose statics stay
/// still, as a frame has no art or is drawn in another way than the item, or an effect alone shows it.
fn resolve_animated_item(
    animation: StaticAnimation<'_>,
    visual_kind: StaticVisualKind,
    base: ResolvedArtSprite,
    flat: bool,
    frame: StaticCollectFrameConfig,
    resources: StaticCollectResources<'_>,
    sprite_atlas: &ArtPageGeometry,
    ground_atlas: &ArtPageGeometry,
    surface_resolution_cache: &mut StaticSurfaceLikeResolutionCache,
) -> Option<AnimatedItem> {
    let enhanced_art = resources.tex_art_ec_package();
    // The slot of a frame's Enhanced picture.
    let slot = |item: u32| match visual_kind {
        StaticVisualKind::CcRegular { .. } => None,
        StaticVisualKind::EffectStandIn { .. } => enhanced_art?.effect_stand_in(item),
        _ => Some(item),
    };
    let window = |item: u32| Some(enhanced_art?.sprite_geometry(slot(item)?)?.descriptor.world_window);
    let blank = |item: u32| enhanced_art.zip(slot(item)).is_some_and(|(art, slot)| enhanced_art_is_blank(art, slot));
    if shown_by_effect_alone(animation.item, animation.frames, blank) {
        return None;
    }
    let frames = animation.frames.iter().map(|&item| {
        let graphic = u16::try_from(item).ok()?;
        let kind = match visual_kind {
            StaticVisualKind::CcRegular { .. } => {
                let package = resources.tilemeta_package_for_art(Some(ClientTextureSource::Cc));
                classic_static_visual_kind(graphic, package.and_then(|package| package.item_tile(item)))
            }
            StaticVisualKind::EffectStandIn { .. } => StaticVisualKind::EffectStandIn { slot: slot(item)? },
            // The item plays the Enhanced art of its frames, also of one that is an effect item where it is placed.
            _ => frame_visual_kind(frame, None, graphic, resources, surface_resolution_cache)?,
        };
        if std::mem::discriminant(&kind) != std::mem::discriminant(&visual_kind) || kind.is_kingdom_reborn() {
            return None;
        }
        let (_, resolved, texture_stretch) = resolve_art_static_sprite(kind, resources, sprite_atlas, ground_atlas)?;
        let mut resolved = resolved?;
        if let (Some(own), Some(frame)) = (window(animation.item), window(item)) {
            let [x, y] = enhanced_frame_shift(own, frame);
            resolved.offset_x += x;
            resolved.offset_y += y;
        }
        let (local_min, local_max) = if flat {
            // The instance keeps the item's centre: the frame's lies this far from it along the quad's own axis.
            let centre = |height: f32| Vec2::from(cc_surface_like_flat_quad_center_offsets(height))
                .dot(CC_FLAT_QUAD_FORWARD_XZ);
            let shift = centre(resolved.logical_height) - centre(base.logical_height);
            let bounds = resolve_cc_surface_like_flat_quad_bounds(resolved.logical_width, resolved.logical_height);
            ([bounds.local_min_x, bounds.local_min_z + shift], [bounds.local_max_x, bounds.local_max_z + shift])
        } else {
            let bounds = billboard_bounds(&resolved, matches!(kind, StaticVisualKind::EcSurface { .. }));
            ([bounds.local_min_x, bounds.local_min_y], [bounds.local_max_x, bounds.local_max_y])
        };
        Some(AnimatedItemFrame {
            page: resolved.page,
            shown: ItemFrame {
                layer: 0,
                art_stats: resolved.stats,
                // A flat sprite reads no item material (`emit_cc_surface_like_flat_static_instance`).
                material_item_id: if flat { 0 } else { kind.material_item_id(graphic) },
                texture_stretch,
                uv_min: resolved.uv_min.to_array(),
                uv_max: resolved.uv_max.to_array(),
                local_min,
                local_max,
            },
        })
    }).collect::<Option<Vec<_>>>()?;
    Some(AnimatedItem { record: animation.record, clock: animation.clock, frames })
}

fn resolve_art_static_sprite(
    visual_kind: StaticVisualKind,
    resources: StaticCollectResources<'_>,
    sprite_atlas: &ArtPageGeometry,
    ground_atlas: &ArtPageGeometry,
) -> Option<(ClientTextureSource, Option<ResolvedArtSprite>, f32)> {
    match visual_kind {
        StaticVisualKind::CcRegular {
            art_id,
            fallback_art_id,
        } => {
            let tex_art_cc = &resources.tex_art_cc?.0;
            let resolved_sprite = if tex_art_cc.present_slot(art_id as u32).is_some() {
                sprite_atlas.sprite_cc(tex_art_cc, art_id)
            } else if fallback_art_id != art_id {
                sprite_atlas.sprite_cc(tex_art_cc, fallback_art_id)
            } else {
                None
            };

            Some((ClientTextureSource::Cc, resolved_sprite, 0.0))
        }
        StaticVisualKind::TexLandEc { resolution } => {
            let (tex_land_ec, page_key): (_, fn(u32) -> ArtPageKey) = if resolution.kingdom_reborn {
                (resources.kingdom_reborn?.land, ArtPageKey::KrTerrain)
            } else {
                (&resources.tex_land_ec?.0, ArtPageKey::Terrain)
            };

            Some((
                ClientTextureSource::Ec,
                ground_atlas.sprite_tex_land_ec_pages(tex_land_ec, resolution.runtime_slot_id, page_key),
                resolution.texture_repetition,
            ))
        }
        StaticVisualKind::EcRegular { art_id } | StaticVisualKind::EcSurface { art_id } => {
            let (tex_art_ec, tilemeta_package, art_id, page_key): (_, _, _, fn(u32) -> ArtPageKey) =
                if art_id >= KR_ITEM_RECORD_BASE {
                    // The Kingdom Reborn records, drawn from the Kingdom Reborn art or the Enhanced art it leaves them to.
                    let kr = resources.kingdom_reborn?;
                    let art_id = art_id - KR_ITEM_RECORD_BASE;
                    match kr.art_slot(resources.tex_art_ec_package(), art_id) {
                        Some((art, _)) if !std::ptr::eq(art, kr.art.as_ref()) =>
                            (&resources.tex_art_ec?.0, Some(kr.tilemeta), art_id, ArtPageKey::Enhanced),
                        _ => (kr.art, Some(kr.tilemeta), art_id, ArtPageKey::KrEnhanced),
                    }
                } else {
                    (&resources.tex_art_ec?.0, resources.tilemeta_package(), art_id, ArtPageKey::Enhanced)
                };

            let texture_stretch = if matches!(visual_kind, StaticVisualKind::EcSurface { .. }) {
                tilemeta_package
                    .and_then(|package| package.item_texture_refs(art_id).iter()
                        .find(|texture_ref| texture_ref.is_world_art() && texture_ref.is_primary_selected()))
                    .map(|texture_ref| valid_texture_repetition(texture_ref.texture_stretch))
                    .unwrap_or(0.0)
            } else {
                0.0
            };
            Some((ClientTextureSource::Ec, sprite_atlas.sprite_ec_pages(tex_art_ec, art_id, page_key), texture_stretch))
        }
        StaticVisualKind::EffectStandIn { slot } => {
            let tex_art_ec = &resources.tex_art_ec?.0;
            Some((ClientTextureSource::Ec, sprite_atlas.sprite_ec_pages(tex_art_ec, slot, ArtPageKey::Enhanced), 0.0))
        }
        StaticVisualKind::Missing => {
            Some((ClientTextureSource::Ec, sprite_atlas.sprite_missing(&resources.tex_aux_ec?.0), 0.0))
        }
    }
}

fn emit_ground_static_instance(
    info: StaticTileRenderInfo<'_>,
    frame: StaticCollectFrameConfig,
    resources: StaticCollectResources<'_>,
    resolved: ResolvedArtSprite,
    anchored_world_x: f32,
    anchored_world_z: f32,
    world_y: f32,
    encoded_depth_class: u32,
    priority_z_units: f32,
    texture_stretch: f32,
    liquid_payload: Option<u32>,
    material_item_id: u32,
    hue_id: u32,
    hue_flags: u32,
    build: &mut StaticChunkBuildState,
) {
    build.stats.ground_land_tiles += 1;
    let bounds = resolve_surface_like_ground_quad_bounds();
    let local_light_corners = static_art_ground_local_light_corners(
        frame.static_art_local_lights,
        resources.static_lights,
        frame.map_id,
        anchored_world_x,
        anchored_world_z,
        info.base_world_y,
        bounds,
    );
    let (material_payload, material_flags) =
        surface_like_ground_material_payload(liquid_payload);
    let (tile_x, tile_y) = cell_depth_anchor(anchored_world_x, anchored_world_z);
    let layer = art_page_slot(&mut build.ground_pages, resolved.page);
    build.ground_instances.push(GroundTileInstance {
        world_x: anchored_world_x,
        world_z: anchored_world_z,
        world_y,
        layer,
        depth_class: encoded_depth_class,
        base_world_y: info.base_world_y,
        uv_min: [resolved.uv_min.x, resolved.uv_min.y],
        uv_max: [resolved.uv_max.x, resolved.uv_max.y],
        local_min: [bounds.local_min_x, bounds.local_min_z],
        local_max: [bounds.local_max_x, bounds.local_max_z],
        tile_x,
        tile_y,
        priority_z_units,
        sort_bias_ordinal: 0,
        is_wet_flags: info.is_wet_flags | info.client_grunge_flags,
        texture_stretch,
        hue_id,
        hue_flags,
        material_payload,
        material_flags,
        material_item_id,
        _pad_material: 0,
        client_grunge_anchor: client_grunge_anchor(info.tile),
        local_light_corners,
        color_rgba: [1.0, 1.0, 1.0, 1.0],
    });
}

/// The quad of an upright sprite from its anchor, or of an Enhanced `ec_surface`, its cell.
fn billboard_bounds(resolved: &ResolvedArtSprite, ec_surface: bool) -> StaticBillboardBounds {
    if ec_surface {
        StaticBillboardBounds {
            local_min_x: 0.0,
            local_min_y: 0.0,
            local_max_x: 1.0,
            local_max_y: 1.0,
        }
    } else {
        resolve_static_billboard_bounds(
            resolved.source_pixel_ratio,
            resolved.offset_x,
            resolved.offset_y,
            resolved.logical_width,
            resolved.logical_height,
        )
    }
}

fn emit_billboard_static_instance(
    info: StaticTileRenderInfo<'_>,
    frame: StaticCollectFrameConfig,
    resources: StaticCollectResources<'_>,
    resolved: ResolvedArtSprite,
    billboard_source: ClientTextureSource,
    ec_surface: bool,
    texture_stretch: f32,
    material_item_id: u32,
    anchored_world_x: f32,
    anchored_world_z: f32,
    world_y: f32,
    encoded_depth_class: u32,
    priority_z_units: f32,
    hue_id: u32,
    hue_flags: u32,
    build: &mut StaticChunkBuildState,
) {
    let bounds = billboard_bounds(&resolved, ec_surface);
    let flat_art = !ec_surface
        && billboard_source == ClientTextureSource::Cc
        && cc_ground_diamond(info.tilemeta, resolved.logical_width, resolved.logical_height);
    let local_light_corners = if ec_surface {
        static_art_ground_local_light_corners(
            frame.static_art_local_lights,
            resources.static_lights,
            frame.map_id,
            anchored_world_x,
            anchored_world_z,
            info.base_world_y,
            resolve_surface_like_ground_quad_bounds(),
        )
    } else {
        static_art_billboard_local_light_corners(
            frame.static_art_local_lights,
            resources.static_lights,
            frame.map_id,
            anchored_world_x,
            anchored_world_z,
            info.base_world_y,
            bounds,
            flat_art,
        )
    };
    let flat_quad = if ec_surface {
        if ec_static_camera_quad(info.tilemeta) { FLAT_QUAD_EC_CAMERA } else { FLAT_QUAD_EC_SURFACE }
    } else {
        0
    };
    let (tile_x, tile_y) = sprite_depth_anchor(flat_quad, anchored_world_x, anchored_world_z);

    let layer = art_page_slot(&mut build.sprite_pages, resolved.page);
    build.sprite_instances.push(SpriteInstance {
        world_x: anchored_world_x,
        world_z: anchored_world_z,
        world_y,
        layer,
        packed: SpriteInstanceBits {
            hue_id,
            sort_bias_ordinal: 0,
            depth_class: encoded_depth_class,
            flat_quad,
            hue_flags: hue_flags
                | if billboard_source == ClientTextureSource::Ec { STATIC_HUE_FLAG_EC_SPRITE } else { 0 },
            client_shadow_flags: info.client_shadow_flags,
        }.pack(),
        base_world_y: info.base_world_y,
        uv_min: [resolved.uv_min.x, resolved.uv_min.y],
        uv_max: [resolved.uv_max.x, resolved.uv_max.y],
        local_min: [bounds.local_min_x, bounds.local_min_y],
        local_max: [bounds.local_max_x, bounds.local_max_y],
        tile_x,
        tile_y,
        priority_z_units,
        is_wet_flags: info.is_wet_flags | info.client_grunge_flags | if flat_art { STATIC_FLAG_FLAT_ART } else { 0 },
        texture_stretch,
        material_item_id,
        client_shadow_height: info.client_shadow_height,
        art_stats: resolved.stats,
        client_grunge_anchor: client_grunge_anchor(info.tile),
        local_light_corners,
        color_rgba: [info.light[0], info.light[1], info.light[2],
            static_sprite_opacity(info.tilemeta, resolved.legacy_art && !ec_surface)],
    });
}

/// Emit a CC surface-like static (shoreline water) as a flat XZ-plane quad within the
/// sprite pipeline, instead of an upright billboard, so the tile lies flat and seams with
/// the terrain water beneath it while still sampling the CC sprite atlas and keeping the
/// `is_wet` water animation. Unlike the EC ground path (plain square texmap on a plain 0..1
/// cell), the CC sprite has the isometric diamond baked into its pixels, so the quad is sized
/// from the sprite's real pixel dimensions and centered (see
/// `resolve_cc_surface_like_flat_quad_bounds`) and laid out on the diagonal
/// `BILLBOARD_RIGHT_XZ` / `FLAT_QUAD_FORWARD_XZ` basis in main.wesl. The `flat_quad` flag
/// drives that flat vertex transform and the `is_ground_art` shading branch in main.wesl.
fn emit_cc_surface_like_flat_static_instance(
    info: StaticTileRenderInfo<'_>,
    frame: StaticCollectFrameConfig,
    resources: StaticCollectResources<'_>,
    resolved: ResolvedArtSprite,
    anchored_world_x: f32,
    anchored_world_z: f32,
    world_y: f32,
    encoded_depth_class: u32,
    priority_z_units: f32,
    hue_id: u32,
    hue_flags: u32,
    build: &mut StaticChunkBuildState,
) {
    // The six opaque water diamonds share the Classic sea's art family.
    // Adjacent foam graphics have their own authored shape and are filtered.
    const CLASSIC_WATER_FILLS: std::ops::RangeInclusive<u16> = 0x1797..=0x179C;
    let water_fill = if frame.is_dot_mode && CLASSIC_WATER_FILLS.contains(&info.tile.graphic) {
        STATIC_FLAG_CC_WATER_FILL
    } else {
        0
    };
    let bounds = resolve_cc_surface_like_flat_quad_bounds(
        resolved.logical_width,
        resolved.logical_height,
    );
    // Anchor the flat diamond feet-first by the sprite's real pixel height (see
    // `cc_surface_like_flat_quad_center_offsets`): for the 44px plain-water sprites this lands
    // exactly on the cell center, so the diagonal basis in main.wesl maps the baked diamond's
    // edge vertices onto the cell corners as before; taller wave sprites extend further
    // up-screen from the same feet anchor instead of being wrongly re-centered. The draw
    // order's anchor (tile_x/tile_y below) is the cell's (`cell_depth_anchor`), as the EC
    // ground path's.
    let (center_offset_x, center_offset_z) =
        cc_surface_like_flat_quad_center_offsets(resolved.logical_height);
    let centered_world_x = anchored_world_x + center_offset_x;
    let centered_world_z = anchored_world_z + center_offset_z;
    let local_light_corners = static_art_cc_flat_local_light_corners(
        frame.static_art_local_lights,
        resources.static_lights,
        frame.map_id,
        centered_world_x,
        centered_world_z,
        info.base_world_y,
        bounds,
    );
    let (tile_x, tile_y) = sprite_depth_anchor(FLAT_QUAD_CC_FLAT, anchored_world_x, anchored_world_z);

    let layer = art_page_slot(&mut build.sprite_pages, resolved.page);
    build.sprite_instances.push(SpriteInstance {
        world_x: centered_world_x,
        world_z: centered_world_z,
        world_y,
        layer,
        packed: SpriteInstanceBits {
            hue_id,
            sort_bias_ordinal: 0,
            depth_class: encoded_depth_class,
            flat_quad: FLAT_QUAD_CC_FLAT,
            hue_flags,
            client_shadow_flags: info.client_shadow_flags,
        }.pack(),
        base_world_y: info.base_world_y,
        uv_min: [resolved.uv_min.x, resolved.uv_min.y],
        uv_max: [resolved.uv_max.x, resolved.uv_max.y],
        local_min: [bounds.local_min_x, bounds.local_min_z],
        local_max: [bounds.local_max_x, bounds.local_max_z],
        tile_x,
        tile_y,
        priority_z_units,
        is_wet_flags: info.is_wet_flags | info.client_grunge_flags | water_fill,
        texture_stretch: 0.0,
        material_item_id: 0,
        client_shadow_height: info.client_shadow_height,
        art_stats: resolved.stats,
        client_grunge_anchor: client_grunge_anchor(info.tile),
        local_light_corners,
        color_rgba: [1.0, 1.0, 1.0, static_sprite_opacity(info.tilemeta, resolved.legacy_art)],
    });
}

/// The cached chunk of `build`, of the map `map_id`.
fn finish_rebuilt_static_chunk(
    mut build: StaticChunkBuildState,
    map_id: u32,
    visible_tick: u64,
) -> CachedStaticChunk {
    sort_static_chunk_instances(&mut build.sprite_instances, &mut build.ground_instances);
    let own_land = &mut build.own_land;
    let covers = chunk_covers(&build.cuts, &build.heights, |x, y| own_land.highest_land_z(None, map_id, x, y));
    // Match the stable instance sort, including equal-depth emission order.
    let sorted_indices = |mut indices: Vec<(f64, usize)>| {
        indices.sort_by(|a, b| a.0.total_cmp(&b.0));
        indices.into_iter().map(|(_, index)| index).collect()
    };

    let animated_items: Vec<_> = build.animated_items.into_values().flatten().collect();

    CachedStaticChunk {
        sprite_bands: StaticBatchBounds::sprite_bands(&build.sprite_instances, &animated_items),
        ground_bands: StaticBatchBounds::ground_bands(&build.ground_instances),
        sprite_instances: build.sprite_instances,
        ground_instances: build.ground_instances,
        pick_tiles: build.pick_tiles,
        covers,
        cuts: build.cuts,
        sprite_pick_indices: sorted_indices(build.sprite_pick_indices),
        ground_pick_indices: sorted_indices(build.ground_pick_indices),
        sprite_pages: build.sprite_pages,
        ground_pages: build.ground_pages,
        animated_items,
        effect_anchors: build.effect_anchors,
        stats: build.stats,
        last_visible_tick: visible_tick,
        land_cells: build.land_cells,
        cave_cells: build.cave_cells,
        placed_cells: build.placed_cells,
        generation: 0,
        stale: false,
    }
}

fn sort_static_chunk_instances(
    sprite_instances: &mut [SpriteInstance],
    ground_instances: &mut [GroundTileInstance],
) {
    sprite_instances.sort_by(|a, b| {
        static_depth_key(a.tile_x, a.tile_y, a.priority_z_units)
            .total_cmp(&static_depth_key(b.tile_x, b.tile_y, b.priority_z_units))
    });
    ground_instances.sort_by(|a, b| {
        static_depth_key(a.tile_x, a.tile_y, a.priority_z_units)
            .total_cmp(&static_depth_key(b.tile_x, b.tile_y, b.priority_z_units))
    });
}

/// The packages the statics' art pages are read from.
fn art_page_sources(resources: StaticCollectResources<'_>) -> ArtPageSources<'_> {
    ArtPageSources {
        classic: resources.tex_art_cc.map(|res| &res.0),
        enhanced: resources.tex_art_ec.map(|res| &res.0),
        kr_enhanced: resources.kingdom_reborn.map(|kr| kr.art),
        terrain: resources.tex_land_ec.map(|res| &res.0),
        kr_terrain: resources.kingdom_reborn.map(|kr| kr.land),
        missing: resources.tex_aux_ec.map(|res| &res.0),
    }
}

/// The atlas layer of each page slot of a chunk (`art_page_slot`), `None` for a page not yet resident.
fn bind_chunk_pages(pages: &[ArtPageKey], atlas: &mut ArtPageAtlasSet, sources: ArtPageSources<'_>) -> Vec<Option<u32>> {
    std::iter::once(Some(0)).chain(pages.iter().map(|&page| atlas.bind_page(page, sources))).collect()
}

/// Appends the `instances` `drawn` (by index) to `output`, their page slots replaced by the layers `layers` binds them
/// to, the animations named beside the slots kept (`item_frames::item_record_bits`), and `STATIC_FLAG_COVERED` added to
/// the `flags` of those `covered` (by index). Returns the indices of the instances appended when some were left out, by
/// `drawn` or for want of their pages (`None` when none were), and how many lacked their pages.
fn append_drawn_instances<T: Copy>(
    instances: &[T],
    layers: &[Option<u32>],
    (layer, flags): (fn(&mut T) -> &mut u32, fn(&mut T) -> &mut u32),
    drawn: impl Fn(usize) -> bool,
    covered: impl Fn(usize) -> bool,
    output: &mut Vec<T>,
) -> (Option<Vec<u32>>, usize) {
    let mut kept: Option<Vec<u32>> = None;
    let mut unbound = 0;
    for (index, instance) in instances.iter().enumerate() {
        let mut instance = *instance;
        let slot = layer(&mut instance);
        let bound = layers[(*slot & ART_LAYER_MASK) as usize];
        match bound.filter(|_| drawn(index)) {
            Some(bound) => {
                *slot = bound | (*slot & ITEM_RECORD_MASK);
                if covered(index) {
                    *flags(&mut instance) |= STATIC_FLAG_COVERED;
                }
                output.push(instance);
                if let Some(kept) = &mut kept {
                    kept.push(index as u32);
                }
            }
            None => {
                unbound += usize::from(bound.is_none());
                kept.get_or_insert_with(|| (0..index as u32).collect());
            }
        }
    }
    (kept, unbound)
}

/// Appends the bands of the chunk `key` whose instances were appended from `start` (`append_drawn_instances`): its
/// bands `cached`, of the chunk's instances, cut to the instances `kept` when not all were.
fn append_static_batch_bands(key: StaticChunkBatchKey, start: u32, cached: &[StaticBandBounds], kept: Option<&[u32]>,
    bands: &mut Vec<StaticBatchBand>) {
    let (mut band_start, mut band_first) = (start, 0);
    for (band, cached) in (0..).zip(cached) {
        let count = match kept {
            None => cached.end - band_first,
            Some(kept) => (kept.partition_point(|&index| index < cached.end)
                - kept.partition_point(|&index| index < band_first)) as u32,
        };
        if count > 0 {
            bands.push(StaticBatchBand { key, band, start: band_start, count, bounds: cached.bounds });
        }
        band_start += count;
        band_first = cached.end;
    }
}

/// Appends the chunk's instances to the outputs, on the atlas layers of their pages, but those `z_view` cuts: an
/// instance whose page is not resident yet is left out, its page requested, until an assembly after the page arrives.
/// The instances under a cover `z_view` draws are marked (`covered_statics`).
fn append_cached_static_chunk_outputs(
    chunk_key: StaticChunkBatchKey,
    chunk: &CachedStaticChunk,
    z_view: &ZViewCut,
    (sprite_atlas, ground_atlas): (&mut SpriteArtPageAtlas, &mut GroundArtPageAtlas),
    sources: ArtPageSources<'_>,
    (sprite_output, ground_output): (&mut RenderStaticInstances, &mut RenderStaticLandInstances),
    batches: &mut RenderStaticChunkBatches,
    assembled_picks: &mut [HashMap<StaticChunkBatchKey, Vec<u32>>; 2],
    slow_stats: &mut StaticCollectSlowStats,
) {
    let covered = covered_statics(&chunk.covers.statics, &chunk.cuts, z_view);
    let is_covered = |pick: usize| covered.as_ref().is_some_and(|covered| covered[pick]);
    if !chunk.sprite_instances.is_empty() {
        let start = sprite_output.0.len() as u32;
        let layers = bind_chunk_pages(&chunk.sprite_pages, sprite_atlas, sources);
        let drawn = |index: usize| !chunk.cuts[chunk.sprite_pick_indices[index]].hides(z_view);
        let (kept, unbound) = append_drawn_instances(&chunk.sprite_instances, &layers,
            (|instance| &mut instance.layer, |instance| &mut instance.is_wet_flags), drawn,
            |index| is_covered(chunk.sprite_pick_indices[index]), &mut sprite_output.0);
        let count = sprite_output.0.len() as u32 - start;
        slow_stats.copied_sprite_instances += count as usize;
        slow_stats.atlas_hits += count as usize;
        slow_stats.atlas_misses += unbound;
        if count > 0 {
            batches.sprite.push(StaticChunkBatch { key: chunk_key, start, count });
            append_static_batch_bands(chunk_key, start, &chunk.sprite_bands, kept.as_deref(),
                &mut batches.sprite_bands);
        }
        if let Some(kept) = kept {
            assembled_picks[0].insert(chunk_key, kept);
        }
    }

    if !chunk.ground_instances.is_empty() {
        let start = ground_output.0.len() as u32;
        let layers = bind_chunk_pages(&chunk.ground_pages, ground_atlas, sources);
        let drawn = |index: usize| !chunk.cuts[chunk.ground_pick_indices[index]].hides(z_view);
        let (kept, unbound) = append_drawn_instances(&chunk.ground_instances, &layers,
            (|instance| &mut instance.layer, |instance| &mut instance.is_wet_flags), drawn,
            |index| is_covered(chunk.ground_pick_indices[index]), &mut ground_output.0);
        let count = ground_output.0.len() as u32 - start;
        slow_stats.copied_ground_instances += count as usize;
        slow_stats.atlas_hits += count as usize;
        slow_stats.atlas_misses += unbound;
        if count > 0 {
            batches.ground.push(StaticChunkBatch { key: chunk_key, start, count });
            append_static_batch_bands(chunk_key, start, &chunk.ground_bands, kept.as_deref(),
                &mut batches.ground_bands);
        }
        if let Some(kept) = kept {
            assembled_picks[1].insert(chunk_key, kept);
        }
    }
}

fn finish_static_collect_slow_path(
    frame: StaticCollectFrameConfig,
    visible_chunk_keys: Vec<StaticChunkBatchKey>,
    visible_tick: u64,
    slow_stats: StaticCollectSlowStats,
    pending_chunk_builds: usize,
    sprite_atlas: &SpriteArtPageAtlas,
    ground_atlas: &GroundArtPageAtlas,
    sprite_output: &RenderStaticInstances,
    ground_output: &RenderStaticLandInstances,
    cache: &mut StaticChunkRenderCache,
    debug_state: &mut StaticArtCollectDebugState,
) {
    let (sprite_mapping_revision, ground_mapping_revision) = slow_stats.mapping_revisions_before;
    cache.last_assembly = Some(StaticAssembly {
        signature: StaticAtlasRetrySignature {
            sprite_mapping_revision,
            ground_mapping_revision,
            ..static_atlas_retry_signature(sprite_atlas, ground_atlas)
        },
        atlas_hits: slow_stats.atlas_hits,
        atlas_misses: slow_stats.atlas_misses,
        z_view: frame.z_view,
    });
    cache.chunks_arrived = false;
    cache.prune_stale(visible_tick);
    let visible_chunks = visible_chunk_keys.len();
    cache.last_visible_chunk_keys = visible_chunk_keys;
    cache.assembled_page_count = None;

    let path = StaticArtCollectPath::SlowRebuild;
    record_static_collect_path(
        debug_state,
        path,
        slow_stats.copied_sprite_instances,
        slow_stats.copied_ground_instances,
    );
    log_static_collect_stats(
        debug_state,
        StaticArtCollectStats {
            path,
            map_id: frame.map_id,
            dot_mode: frame.is_dot_mode,
            visible_chunks,
            visited_blocks: slow_stats.visited_blocks,
            source_tiles: slow_stats.source_tiles,
            ground_land_tiles: slow_stats.ground_land_tiles,
            unique_requested_pages: slow_stats.unique_requested_pages.len(),
            resident_pages: sprite_atlas.resident_page_count() + ground_atlas.resident_page_count(),
            pending_pages: sprite_atlas.pending_page_count() + ground_atlas.pending_page_count(),
            atlas_capacity_pages: sprite_atlas.active_layers() as usize
                + ground_atlas.active_layers() as usize,
            atlas_hits: slow_stats.atlas_hits,
            atlas_misses: slow_stats.atlas_misses,
            emitted_instances: sprite_output.0.len() + ground_output.0.len(),
            copied_sprite_instances: slow_stats.copied_sprite_instances,
            copied_ground_instances: slow_stats.copied_ground_instances,
            pending_chunk_builds,
        },
    );
}

pub fn sys_collect_visible_statics(
    statics_res: Res<StaticsStoreRes>,
    packages: (Option<Res<TexArtCcPackageRes>>, Option<Res<TexArtEcPackageRes>>,
        Option<Res<TexLandEcPackageRes>>, Option<Res<TileMetaPackageRes>>, Option<Res<TexAuxEcPackageRes>>,
        KrStaticPackages),
    mut sprite_atlas: ResMut<SpriteArtPageAtlas>,
    mut ground_atlas: ResMut<GroundArtPageAtlas>,
    settings: Res<crate::settings::Settings>,
    scene_state: Res<SceneStateData>,
    view_cuts: (Res<ZViewLimit>, Res<CavesRes>),
    zoom: Res<RenderZoom>,
    placed: Res<PlacedObjectsRes>,
    map_planes: Option<Res<MapPlanesRes>>,
    mut outputs: (
        ResMut<RenderStaticInstances>,
        ResMut<RenderStaticLandInstances>,
        ResMut<RenderStaticChunkBatches>,
        ResMut<StaticChunkRenderCache>,
        ResMut<StaticChunkBuilder>,
        ResMut<LandCoverMask>,
    ),
    mut debug_state: ResMut<StaticArtCollectDebugState>,
    source_state: Res<StaticArtSourceState>,
    static_lights: Res<super::static_lights::RenderStaticLightInstances>,
    // The land chunks drawn are the chunks whose statics are drawn (`collect_visible_static_chunk_keys`).
    terrain: (
        Query<&crate::render::terrain::LCMesh, With<Mesh3d>>,
        Res<TileAtlas>,
        Option<Res<crate::render::terrain::coverage::EcTerrainBases>>,
    ),
) {
    let (tex_art_cc_res, tex_art_ec_res, tex_land_ec_res, tilemeta_res, tex_aux_ec_res, kr_packages) = packages;
    let (chunks_q, tile_atlas, terrain_bases) = terrain;
    let (z_view, caves) = view_cuts;
    if !settings.world_rendering.enable_statics {
        let (sprite_output, ground_output, batches, cache, _, land_cover) = &mut outputs;
        // Cleared once: clearing them on every frame would flag them changed, and upload them, on every frame.
        if !(sprite_output.0.is_empty() && ground_output.0.is_empty() && batches.sprite.is_empty()
            && batches.ground.is_empty())
        {
            clear_static_collect_outputs(sprite_output, ground_output, batches);
        }
        land_cover.set_if_neq(LandCoverMask::default());
        // Re-enabling must rebuild the output lists, even if the visible chunks
        // and their cached instances are unchanged.
        cache.last_visible_chunk_keys.clear();
        cache.assembled_page_count = None;
        cache.last_assembly = None;
        cache.animated_items.set(HashMap::new());
        cache.effect_anchors.clear();
        debug_state.last = None;
        return;
    }

    let map_id = scene_state.map_id;
    let requested_art_source = settings.graphics.art_texture_source;
    let art_source = resolve_effective_art_source(
        requested_art_source,
        tex_art_cc_res.as_ref(),
        tex_art_ec_res.as_ref(),
        tex_land_ec_res.as_ref(),
        tilemeta_res.as_ref(),
    )
    .or(source_state.active_source);

    let is_dot_mode = zoom.0 >= super::RADAR_DOT_MIN_ZOOM;
    // Height conversion factor from UO units to our world Y units.
    // The old arbitrary value was roughly 1 unit = 0.1 world units.
    // The land shader uses the same calibrated UO_Z_TO_WORLD_SCALE.
    let height_scale = UO_Z_TO_WORLD_SCALE;
    let effect_items = source_state.effect_items.as_ref().filter(|_| !is_dot_mode);
    let frame = StaticCollectFrameConfig {
        map_id,
        art_source,
        land_style: source_state.land_style,
        effect_display: if is_dot_mode { EffectDisplay::Frames } else { source_state.effect_display() },
        effect_frames: source_state.effect_frames,
        is_dot_mode,
        static_art_local_lights: settings.world_rendering.enable_static_art_local_lights,
        show_hidden_multi_parts: settings.world_rendering.show_hidden_multi_parts,
        height_scale,
        // A change of what the blocks give (the item routes, the shown statics) rebuilds the cached chunks.
        statics_revision: statics_res.0.get(map_id as usize).and_then(|store| store.as_ref())
            .map_or(0, |store| store.lock().statics_revision()),
        z_view: z_view.0,
        caves_revision: caves.revision(),
        terrain_sources_revision: terrain_bases.as_ref().map_or(0, |bases| bases.sources_revision()),
    };
    let (sprite_output, ground_output, batches, cache, builder, land_cover) = &mut outputs;
    let static_art_local_light_signature = frame.static_art_local_lights
        .then(|| builder.light_signature(frame.map_id, &static_lights, static_lights.is_changed()));
    let art_pages = (sprite_atlas.geometry(), ground_atlas.geometry());
    let (active_caves, player_cave) = caves.shared();
    let shared = std::sync::Arc::new(StaticBuildShared {
        tex_art_cc: tex_art_cc_res.as_deref().cloned(),
        tex_art_ec: tex_art_ec_res.as_deref().cloned(),
        tex_land_ec: tex_land_ec_res.as_deref().cloned(),
        tilemeta: tilemeta_res.as_deref().cloned(),
        tex_aux_ec: tex_aux_ec_res.as_deref().cloned(),
        kingdom_reborn: kr_packages.shared().filter(|_| frame.land_style == StaticLandStyle::KingdomReborn),
        effect_items: effect_items.cloned(),
        static_lights: builder.lights(static_art_local_light_signature, &static_lights),
        terrain: builder.terrain(terrain_bases.as_deref()),
        caves: active_caves,
        player_cave,
        art_pages,
    });
    let cache_config = static_chunk_cache_config(frame, static_art_local_light_signature, art_pages);
    let visible_tick = cache.begin_frame();
    let config_changed = cache.sync_config(cache_config);
    debug_state.land_invalidated_chunks += cache.invalidate_changed_land(&tile_atlas) as u64;
    debug_state.caves_invalidated_chunks += cache.invalidate_changed_caves(&caves) as u64;
    debug_state.placed_invalidated_chunks += cache.invalidate_changed_placed(&placed.0) as u64;

    let visible_chunk_keys = collect_visible_static_chunk_keys(map_id, &chunks_q);
    let statics_store = statics_res.0.get(map_id as usize).and_then(|x| x.as_ref());
    if let Some(statics_store) = statics_store {
        let generation = cache.generation();
        builder.send(cache, &visible_chunk_keys, statics_store, frame.statics_revision, |key| static_chunk_job(
            key, generation, frame, &shared, &tile_atlas, &placed.0, map_planes.as_deref()));
    }
    builder.receive(cache, (&tile_atlas, &caves, &placed.0), visible_tick);

    let atlas_retry_signature = static_atlas_retry_signature(&sprite_atlas, &ground_atlas);
    let cache_decision = evaluate_static_collect_cache_decision(
        cache,
        &visible_chunk_keys,
        config_changed,
        frame.z_view,
        atlas_retry_signature,
    );
    if try_finish_cached_visible_static_collect(
        frame,
        &visible_chunk_keys,
        visible_tick,
        cache_decision,
        &sprite_atlas,
        &ground_atlas,
        sprite_output,
        ground_output,
        cache,
        &mut debug_state,
    ) {
        return;
    }

    clear_static_collect_outputs(sprite_output, ground_output, batches);
    if statics_store.is_none() {
        cache.animated_items.set(HashMap::new());
        cache.effect_anchors.clear();
        land_cover.set_if_neq(LandCoverMask::default());
        return;
    }
    let mut land_cells = Vec::new();
    let slow_stats = collect_visible_static_chunks_slow(
        &visible_chunk_keys,
        visible_tick,
        frame,
        art_page_sources(shared_resources(&shared, &*tile_atlas)),
        &mut sprite_atlas,
        &mut ground_atlas,
        sprite_output,
        ground_output,
        batches,
        cache,
        &mut land_cells,
    );
    land_cover.set_if_neq(LandCoverMask::from_cells(&land_cells));
    finish_static_collect_slow_path(
        frame,
        visible_chunk_keys,
        visible_tick,
        slow_stats,
        cache_decision.pending_chunk_builds,
        &sprite_atlas,
        &ground_atlas,
        sprite_output,
        ground_output,
        cache,
        &mut debug_state,
    );
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::settings::LandTextureSource;
    use bytemuck::Zeroable;
    use super::super::static_placement::*;
    use super::super::static_source::*;
    use super::super::static_batches::*;
    use super::super::static_chunk_cache::*;

    fn approx_eq(left: f32, right: f32) {
        assert!((left - right).abs() < 1.0e-6, "left={left} right={right}");
    }

    fn item_tile_with_flags(
        flags: u64,
        visual_kind: udd_assets::tilemeta::TileMetaItemVisualKind,
    ) -> udd_assets::tilemeta::TileMetaItemTile {
        let mut tile = udd_assets::tilemeta::TileMetaItemTile::zeroed();
        tile.flags = flags;
        tile.set_visual_kind(visual_kind);
        tile
    }

    /// A tilemeta package of `items`, with no light, and the tilemeta overrides `record` when given.
    pub(crate) fn tilemeta_package(items: &[udd_assets::tilemeta::TileMetaItemTile],
        record: Option<&udd_assets::tilemeta::TileMetaOverridesRecord>) -> udd_assets::tilemeta::TileMetaPackage {
        animated_tilemeta_package(items, record, &Default::default(), &[])
    }

    /// `tilemeta_package`, with the `animations` of its items and the tileart records of those with an effect.
    fn animated_tilemeta_package(items: &[udd_assets::tilemeta::TileMetaItemTile],
        record: Option<&udd_assets::tilemeta::TileMetaOverridesRecord>,
        animations: &udd_assets::tilemeta::TileMetaItemAnimations, effect_items: &[u16])
        -> udd_assets::tilemeta::TileMetaPackage {
        use uocf::enhanced::effect_definition::{EffectDefinition, SoundEffect};
        use uocf::enhanced::tileart::{TILEART_RECORD_VERSION, TILEART_SHADER_BLOCK_COUNT, TileArtEntry};
        use udd_assets::tilemeta::*;
        let refs = encode_item_texture_refs(&[]);
        let lights = encode_item_lights(&[]);
        let definitions = TileMetaItemDefinitions::default().to_bytes().unwrap();
        let effect = EffectDefinition::Sound(SoundEffect { sound_id: 1, value_08: 1.0 });
        let effects = TileArtEntry { version: TILEART_RECORD_VERSION, effects: vec![effect],
            texture_vector: vec![Default::default(); TILEART_SHADER_BLOCK_COUNT], ..Default::default() };
        let effects = effects.to_bytes().unwrap();
        let tileart = TileMetaTileArtRecords::new(effect_items.iter()
            .map(|&item| (item.into(), Some(item.into()), effects.as_slice()))).unwrap().to_bytes();
        let classic_paperdoll = TileMetaClassicPaperdoll::default().to_bytes();
        let animations = animations.to_bytes();
        let record = record.map(TileMetaOverridesRecord::to_bytes);
        let mut builder = udd_container::UddpBuilder::new(udd_container::LookupMode::VirtualPathHash);
        for (path, data) in [
            (TILEMETA_LAND_ENTRY_PATH, b"".as_slice()),
            (TILEMETA_ITEM_ENTRY_PATH, bytemuck::cast_slice(items)),
            (TILEMETA_ITEM_TEXTURE_REF_INDEX_ENTRY_PATH, b"".as_slice()),
            (TILEMETA_ITEM_TEXTURE_REF_ENTRY_PATH, refs.as_slice()),
            (TILEMETA_ITEM_MATERIAL_ENTRY_PATH, b"{}".as_slice()),
            (TILEMETA_ITEM_DEFINITION_ENTRY_PATH, definitions.as_slice()),
            (TILEMETA_ITEM_LIGHT_ENTRY_PATH, lights.as_slice()),
            (TILEMETA_TILEART_RECORD_ENTRY_PATH, tileart.as_slice()),
            (TILEMETA_CLASSIC_PAPERDOLL_ENTRY_PATH, classic_paperdoll.as_slice()),
            (TILEMETA_ITEM_ANIMATION_ENTRY_PATH, animations.as_slice()),
        ].into_iter().chain(record.as_deref().map(|record| (TILEMETA_OVERRIDES_ENTRY_PATH, record))) {
            builder.add_file(udd_container::AddFileRequest {
                data_type: udd_container::DataType::Metadata as u8,
                compression: udd_container::CompressionFlag::ZstdNoDict,
                width: 0, height: 0, virtual_path: Some(path), path_hash64: None, id: None, data,
            }).unwrap();
        }
        TileMetaPackage::from_uddp_package(udd_container::UddpReader::open(builder.build().unwrap()).unwrap()).unwrap()
    }

    /// The tilemeta overrides were measured against the Enhanced and Kingdom Reborn art: a static drawn with Classic
    /// art is drawn by the clients' flags, one drawn with Enhanced art, or as a dot, by the overridden ones.
    #[test]
    fn statics_drawn_with_classic_art_keep_the_clients_tile_data() {
        const SWAMP: u16 = 0x3236;
        let mut items = (0..=u32::from(SWAMP))
            .map(|tile_id| udd_assets::tilemeta::TileMetaItemTile { tile_id, ..Zeroable::zeroed() })
            .collect::<Vec<_>>();
        items[usize::from(SWAMP)].flags = TILE_FLAG_SURFACE;
        let record = udd_assets::tilemeta::TileMetaOverridesRecord { digest: 1,
            original_flags: vec![(u32::from(SWAMP), 0)], original_lights: Vec::new() };
        let tables = TileMetaPackageRes::new(std::sync::Arc::new(tilemeta_package(&items, Some(&record)))).unwrap();
        let surface = |kind| drawn_tile_data(kind, SWAMP, Some(tables.0.as_ref()),
            Some(tables.for_art(Some(ClientTextureSource::Cc)).as_ref()), None)
            .1.map(|item| item.flags & TILE_FLAG_SURFACE != 0);
        assert_eq!(surface(Some(classic_static_visual_kind(SWAMP, None))), Some(false));
        for kind in [Some(StaticVisualKind::EcSurface { art_id: u32::from(SWAMP) }),
            Some(StaticVisualKind::EcRegular { art_id: u32::from(SWAMP) }), Some(StaticVisualKind::Missing), None] {
            assert_eq!(surface(kind), Some(true), "{kind:?}");
        }
        for art in [Some(ClientTextureSource::Ec), None] {
            assert!(std::sync::Arc::ptr_eq(tables.for_art(art), &tables.0));
        }
        // A package built without the overrides has one set of tables.
        let plain = TileMetaPackageRes::new(std::sync::Arc::new(tilemeta_package(&items, None))).unwrap();
        assert!(std::sync::Arc::ptr_eq(plain.for_art(Some(ClientTextureSource::Cc)), &plain.0));
    }

    /// The timing of the tests' animations.
    const FRAME_TICKS: u8 = 3;
    const FRAME_SECONDS: f32 = 0.25;

    /// The animations of the items `classic` and `enhanced`, each with the item ids it draws in turn; one of a single
    /// frame is given an interval too, and one listed in `still` an interval of 0.
    fn item_animations(classic: &[(u16, &[u16])], enhanced: &[(u16, &[u16])], still: &[u16])
        -> udd_assets::tilemeta::TileMetaItemAnimations {
        use uocf::classic::animdata::{ANIMDATA_FRAME_COUNT, AnimDataEntry};
        use uocf::enhanced::animation_definition::{AnimationDefinition, DefinitionFrame, FrameSet};
        let classic = classic.iter().map(|&(id, items)| {
            let mut frames = [0; ANIMDATA_FRAME_COUNT];
            for (offset, &item) in frames.iter_mut().zip(items) {
                *offset = i8::try_from(i32::from(item) - i32::from(id)).unwrap();
            }
            AnimDataEntry { id: id.into(), chunk_header: 0, frames, unknown: 0, frame_count: items.len() as u8,
                frame_interval: if still.contains(&id) { 0 } else { FRAME_TICKS }, frame_start: 0 }
        }).collect::<Vec<_>>();
        let enhanced = enhanced.iter().map(|&(id, items)| {
            let frames = items.iter()
                .map(|&item| DefinitionFrame { tile_id: item.into(), effects: Vec::new() })
                .collect();
            let frame_interval = if still.contains(&id) { 0.0 } else { FRAME_SECONDS };
            (u32::from(id), AnimationDefinition { stored_id: id.into(), start_set: 0, second_set: 0, value: 0.0,
                sets: [(0, FrameSet { next: None, frame_interval, frames })].into() })
        }).collect::<Vec<_>>();
        udd_assets::tilemeta::TileMetaItemAnimations::from_client_records(&classic,
            enhanced.iter().map(|(id, definition)| (*id, definition))).unwrap()
    }

    /// The client whose art draws a static decides whether it animates: the Classic one by the item's Animation flag,
    /// the Enhanced one by its tileart, whatever that flag says. Each has records of its own in the table.
    #[test]
    fn the_client_of_the_art_decides_which_statics_animate() {
        /// Flagged as animated, for the Enhanced Client a blank picture under an effect.
        const WATERFALL: u16 = 0x3517;
        const FIRE: u16 = 0x0DE3;
        const TORCH: u16 = 0x0A12;
        const STOPPED: u16 = 0x0A20;
        const ONE_FRAME: u16 = 0x0A30;
        let mut items = (0..=u32::from(WATERFALL))
            .map(|tile_id| udd_assets::tilemeta::TileMetaItemTile { tile_id, ..Zeroable::zeroed() })
            .collect::<Vec<_>>();
        for item in [WATERFALL, FIRE, STOPPED, ONE_FRAME] {
            items[usize::from(item)].flags = TILE_FLAG_ANIMATION;
        }
        for item in [FIRE, TORCH, STOPPED, ONE_FRAME] {
            items[usize::from(item)].ec_art_flags = udd_assets::tilemeta::TILEMETA_ITEM_EC_ART_FLAG_ANIMATED;
        }
        let frames = |item: u16| [item, item + 1, item + 2];
        let (waterfall, fire, torch, stopped) = (frames(WATERFALL), frames(FIRE), frames(TORCH), frames(STOPPED));
        let animations = item_animations(
            &[(TORCH, &torch), (STOPPED, &stopped), (ONE_FRAME, &[ONE_FRAME]), (FIRE, &fire), (WATERFALL, &waterfall)],
            &[(TORCH, &torch), (STOPPED, &stopped), (ONE_FRAME, &[ONE_FRAME]), (FIRE, &fire), (WATERFALL, &waterfall)],
            &[STOPPED]);
        let package = animated_tilemeta_package(&items, None, &animations, &[]);
        let record = |kind, graphic, flat| static_animation(kind, graphic, flat, package.item_tile(graphic.into()),
            Some(&package)).map(|animation| {
                assert_eq!(animation.frames, frames(graphic).map(u32::from), "{graphic:#x}");
                animation.record
            });
        let classic = |graphic, flat| record(classic_static_visual_kind(graphic, None), graphic, flat);
        let enhanced = |graphic: u16| record(StaticVisualKind::EcRegular { art_id: graphic.into() }, graphic, false);

        // Two records of each of the five Classic animations, upright and flat; then the Enhanced ones.
        assert_eq!([classic(FIRE, false), classic(FIRE, true)], [Some(6), Some(7)]);
        assert_eq!([classic(WATERFALL, false), classic(WATERFALL, true)], [Some(8), Some(9)]);
        assert_eq!([enhanced(TORCH), enhanced(FIRE)], [Some(10), Some(13)]);
        assert_eq!(record(StaticVisualKind::EcSurface { art_id: FIRE.into() }, FIRE, false), Some(13));

        assert_eq!(enhanced(WATERFALL), None);
        assert_eq!(classic(TORCH, false), None, "not flagged as animated");
        for still in [STOPPED, ONE_FRAME] {
            assert_eq!((classic(still, false), enhanced(still)), (None, None), "{still:#x}");
        }
        for kind in [StaticVisualKind::EcRegular { art_id: KR_ITEM_RECORD_BASE + u32::from(FIRE) },
            StaticVisualKind::TexLandEc { resolution: test_surface_like_resolution() }, StaticVisualKind::Missing] {
            assert_eq!(record(kind, FIRE, false), None, "{kind:?}");
        }
        assert!(static_animation(classic_static_visual_kind(FIRE, None), FIRE, false, None, Some(&package)).is_none());
        assert!(static_animation(classic_static_visual_kind(FIRE, None), FIRE, false, package.item_tile(FIRE.into()),
            None).is_none());
    }

    /// A slot as the art packages of both clients store it: its art id and page; its number on the page, flags, place,
    /// size and upscale; its draw offset.
    type SlotRow = ([u32; 2], [u16; 8], [i16; 2]);

    /// An art package of `slots`, each present one on a page of its own, with the `magics` and `version` of its page
    /// and slot manifests, and the sprite geometry of an Enhanced one.
    fn art_package(magics: [[u8; 4]; 2], version: u32, slots: &[SlotRow], sprite_geometry: Option<&[u8]>)
        -> udd_container::UddpReader {
        use udd_assets::tex_art_cc::*;
        const NO_GUTTER: u32 = 0;
        let [mut pages, mut manifest] = magics.map(|magic| {
            let words = [version, TEST_PAGE_SIZE, TEST_PAGE_SIZE, NO_GUTTER];
            [magic.as_slice(), bytemuck::cast_slice(&words)].concat()
        });
        let packing = AtlasPackingMode::MaximumPacking as u8;
        let mut page_records: Vec<[u32; 4]> = slots.iter().filter(|([_, page], ..)| *page != MISSING_PAGE_INDEX)
            .map(|&([_, page], [_, _, _, _, width, height, ..], _)| [page, 1, width.into(), height.into()])
            .collect();
        page_records.sort_unstable();
        pages.extend([PagePixelFormat::Rgba8888 as u8, packing]);
        pages.extend((page_records.len() as u32).to_le_bytes());
        pages.extend_from_slice(bytemuck::cast_slice(&page_records));
        manifest.push(packing);
        manifest.extend((slots.len() as u32).to_le_bytes());
        for (ids, fields, draw_offset) in slots {
            manifest.extend(bytemuck::bytes_of(ids));
            manifest.extend(bytemuck::bytes_of(fields));
            manifest.extend(bytemuck::bytes_of(draw_offset));
        }
        let mut builder = udd_container::UddpBuilder::new(udd_container::LookupMode::VirtualPathHash);
        for (path, data) in [(PAGE_MANIFEST_ENTRY_PATH, pages.as_slice()), (SLOT_MANIFEST_ENTRY_PATH, &manifest)]
            .into_iter().chain(sprite_geometry.map(|data| (udd_assets::tex_art_ec::SPRITE_GEOMETRY_ENTRY_PATH, data))) {
            builder.add_file(udd_container::AddFileRequest {
                data_type: udd_container::DataType::Metadata as u8,
                compression: udd_container::CompressionFlag::ZstdNoDict,
                width: 0, height: 0, virtual_path: Some(path), path_hash64: None, id: None, data,
            }).unwrap();
        }
        udd_container::UddpReader::open(builder.build().unwrap()).unwrap()
    }

    /// The row of a static's slot on `page`, of the size `[width, height]`.
    fn slot_row(art_id: u32, page: u32, [width, height]: [u16; 2], draw_offset: [i16; 2]) -> SlotRow {
        use udd_assets::tex_art_cc::{SLOT_FLAG_PRESENT, SLOT_FLAG_STATIC};
        const NO_UPSCALE: u16 = 1;
        ([art_id, page], [0, SLOT_FLAG_PRESENT | SLOT_FLAG_STATIC, 0, 0, width, height, NO_UPSCALE, 0], draw_offset)
    }

    /// `rows` of a slot table, by their art ids, with the absent slots between them.
    fn slot_table(rows: impl IntoIterator<Item = SlotRow>) -> Vec<SlotRow> {
        let mut slots = Vec::new();
        for row in rows {
            let index = row.0[0] as usize;
            for absent in slots.len()..=index {
                slots.push(([absent as u32, udd_assets::tex_art_cc::MISSING_PAGE_INDEX], [0; 8], [0; 2]));
            }
            slots[index] = row;
        }
        slots
    }

    /// A Classic art package of `sprites` (graphic, width and height), each on a page of its own.
    fn classic_art_package(sprites: &[(u16, [u16; 2])]) -> TexArtCcPackageRes {
        use udd_assets::tex_art_cc::*;
        let slots = slot_table((0..).zip(sprites).map(|(page, &(graphic, size))|
            slot_row(CLASSIC_STATIC_ART_ID_OFFSET + u32::from(graphic), page, size, [0; 2])));
        let magics = [PAGE_MANIFEST_MAGIC, SLOT_MANIFEST_MAGIC];
        let package = art_package(magics, TEX_ART_CC_METADATA_VERSION, &slots, None);
        TexArtCcPackageRes(TexArtCcPackage::from_uddp_package(package).unwrap().into())
    }

    /// An Enhanced art package of `sprites` (graphic, texture, width and height), then of the `stand_ins` for an effect
    /// (graphic, width and height, draw offset), each on a page of its own.
    fn enhanced_art_package(sprites: &[(u16, u32, [u16; 2])], stand_ins: &[(u16, [u16; 2], [i16; 2])])
        -> TexArtEcPackageRes {
        use udd_assets::tex_art_ec::*;
        let mut slots = Vec::new();
        let mut geometry = std::collections::BTreeMap::new();
        let mut add = |slot: u32, graphic: u16, texture_id, size: [u16; 2], offset: [i16; 2], stands_in_for| {
            slots.push(slot_row(slot, geometry.len() as u32, size, offset));
            let [[width, height], [x, y]] = [size.map(i32::from), offset.map(i32::from)];
            geometry.insert(slot, TexArtEcSpriteGeometry {
                texture_id,
                descriptor: uocf::enhanced::tile_database::ArtSpriteDescriptor {
                    source_tile_id: graphic.into(), world_art_scale: 1.0, legacy_art_scale: LEGACY_PIXEL_UNIT,
                    world_window: [0, 0, width - 1, height - 1, x, y], legacy_window: [0; 6],
                },
                stands_in_for,
            });
        };
        for &(graphic, texture_id, size) in sprites {
            add(graphic.into(), graphic, texture_id, size, [0; 2], None);
        }
        for (slot, &(graphic, size, offset)) in (TEX_ART_EC_ITEM_SLOTS..).zip(stand_ins) {
            add(slot, graphic, graphic.into(), size, offset, Some(graphic.into()));
        }
        let package = art_package([PAGE_MANIFEST_MAGIC, SLOT_MANIFEST_MAGIC], TEX_ART_EC_METADATA_VERSION,
            &slot_table(slots), Some(&serde_json::to_vec(&geometry).unwrap()));
        TexArtEcPackageRes(TexArtEcPackage::from_uddp_package(package).unwrap().into())
    }

    const TEST_PAGE_SIZE: u32 = 256;

    /// What `static_visual_kind` shows for an effect: nothing where that plays, or its frames of either art.
    const EFFECT_PICTURES: [Option<EffectFrameArt>; 3] = [None, CLASSIC_FRAMES, PAINTED_FRAMES];
    const CLASSIC_FRAMES: Option<EffectFrameArt> = Some(EffectFrameArt::Classic);
    const PAINTED_FRAMES: Option<EffectFrameArt> = Some(EffectFrameArt::Enhanced);

    /// The frame of a view of map 0 drawn with the art and the land of `source`.
    fn frame_config(source: ClientTextureSource) -> StaticCollectFrameConfig {
        let land_style = match source {
            ClientTextureSource::Cc => StaticLandStyle::Classic,
            ClientTextureSource::Ec => StaticLandStyle::Enhanced,
        };
        StaticCollectFrameConfig { map_id: 0, art_source: Some(source), land_style,
            effect_display: EffectDisplay::Particles, effect_frames: EffectFrameArt::Enhanced, is_dot_mode: false,
            static_art_local_lights: false, show_hidden_multi_parts: false,
            height_scale: crate::world::coords::UO_Z_TO_WORLD_SCALE, statics_revision: 0, z_view: ZViewCut::NONE,
            caves_revision: 0, terrain_sources_revision: 0 }
    }

    /// A static of `graphic` without a hue, on the map's first cell.
    fn tile_of(graphic: u16) -> StaticRenderTile {
        StaticRenderTile { graphic, world_x: 0.0, world_z: 0.0, z: 0, hue: 0 }
    }

    /// The chunk of a static of each of the `graphics`, on one cell, drawn with the Classic art `art`.
    fn classic_chunk(graphics: &[u16], art: &TexArtCcPackageRes, tilemeta: &TileMetaPackageRes) -> CachedStaticChunk {
        let land = TileAtlas::new(Default::default(), 0);
        let resources = StaticCollectResources { tex_art_cc: Some(art), tex_art_ec: None, tex_land_ec: None,
            tilemeta: Some(tilemeta), tex_aux_ec: None, static_lights: &Default::default(), land: &land, terrain: None,
            caves: None, player_cave: None, kingdom_reborn: None, effect_items: None };
        chunk_of(graphics, ClientTextureSource::Cc, resources, TEST_PAGE_SIZE)
    }

    /// The chunk of a static of each of the `graphics`, on one cell, drawn from `source`, with atlas pages of
    /// `page_size`.
    fn chunk_of(graphics: &[u16], source: ClientTextureSource, resources: StaticCollectResources<'_>, page_size: u32)
        -> CachedStaticChunk {
        chunk_in(graphics, frame_config(source), resources, page_size)
    }

    /// `chunk_of` in the `frame`.
    fn chunk_in(graphics: &[u16], frame: StaticCollectFrameConfig, resources: StaticCollectResources<'_>,
        page_size: u32) -> CachedStaticChunk {
        let pages = ArtPageGeometry { page_sizes: [UVec2::splat(page_size); 2] };
        let mut build = StaticChunkBuildState::default();
        for &graphic in graphics {
            emit_static_render_tile(StaticRenderTile { graphic, world_x: 21.0, world_z: 34.0, z: 5, hue: 33 }, None, 0,
                |_| false, frame, resources, &pages, &pages, &mut Default::default(), &mut build);
        }
        finish_rebuilt_static_chunk(build, 0, 0)
    }

    /// An animated static names its animation, and the chunk keeps its frames: each lies, corner by corner, where a
    /// static of the frame's own item would lie on its cell, standing up or laid flat, and shows its art. A static
    /// whose animation has a frame without art stays still.
    #[test]
    fn a_frame_lies_where_a_static_of_its_item_would() {
        const FIRE: u16 = 10;
        const BROKEN: u16 = 20;
        // Of other sizes, odd ones too, whose halves the clients round down.
        const SPRITES: [(u16, [u16; 2]); 5] =
            [(FIRE, [44, 44]), (FIRE + 1, [51, 87]), (FIRE + 2, [30, 21]), (BROKEN, [44, 60]), (BROKEN + 2, [44, 61])];
        const FRAMES: [u16; 3] = [FIRE + 1, FIRE, FIRE + 2];
        let art = classic_art_package(&SPRITES);
        let animations = item_animations(&[(FIRE, &FRAMES), (BROKEN, &[BROKEN, BROKEN + 1, BROKEN + 2])], &[], &[]);
        for (placed, flat_quad, record) in [(0, FLAT_QUAD_BILLBOARD, 0), (TILE_FLAG_WET, FLAT_QUAD_CC_FLAT, 1)] {
            let mut items = (0..=u32::from(BROKEN) + 2)
                .map(|tile_id| udd_assets::tilemeta::TileMetaItemTile { tile_id, flags: placed, ..Zeroable::zeroed() })
                .collect::<Vec<_>>();
            for item in [FIRE, BROKEN] {
                items[usize::from(item)].flags |= TILE_FLAG_ANIMATION;
            }
            let tables = |package| TileMetaPackageRes::new(std::sync::Arc::new(package)).unwrap();
            let tilemeta = tables(animated_tilemeta_package(&items, None, &animations, &[]));
            // The same items, none of which animates.
            let still = tables(tilemeta_package(&items, None));
            let chunk = classic_chunk(&[FIRE], &art, &tilemeta);
            let [instance] = chunk.sprite_instances[..] else { panic!("one static, one instance") };
            assert_eq!(instance.flat_quad(), flat_quad);
            assert_eq!(instance.layer, item_record_bits(record) | 1);
            assert_eq!(chunk.sprite_pages, [ArtPageKey::Classic(0)], "the frames bind their pages apart");
            let [item] = &chunk.animated_items[..] else { panic!("one animated item") };
            assert_eq!((item.record, item.frames.len()), (record, FRAMES.len()));
            let bands = |items| StaticBatchBounds::sprite_bands(&chunk.sprite_instances, items);
            assert_eq!(chunk.sprite_bands, bands(&chunk.animated_items));
            assert_ne!(chunk.sprite_bands, bands(&[]), "the boxes hold the frames, larger than the item's own art");

            for (frame, graphic) in item.frames.iter().zip(FRAMES) {
                let own = classic_chunk(&[graphic], &art, &still);
                let own_instance = own.sprite_instances[0];
                assert_eq!(own_instance.layer & !ART_LAYER_MASK, 0, "a still static names no animation");
                assert_eq!([frame.page], own.sprite_pages[..]);
                let shown = SpriteInstance { local_min: frame.shown.local_min, local_max: frame.shown.local_max,
                    ..instance };
                let corners = |instance: &SpriteInstance| ART_QUAD_CORNERS.map(|(x, z)| {
                    Vec3::new(instance.world_x, instance.world_y, instance.world_z) + static_quad_corner_offset(
                        instance.flat_quad(), instance.local_min.into(), instance.local_max.into(), Vec2::new(x, z))
                });
                for (corner, own_corner) in corners(&shown).into_iter().zip(corners(&own_instance)) {
                    assert!(corner.abs_diff_eq(own_corner, 1.0e-5), "{graphic}: {corner} not at {own_corner}");
                }
                assert_eq!((frame.shown.uv_min, frame.shown.uv_max, frame.shown.art_stats),
                    (own_instance.uv_min, own_instance.uv_max, own_instance.art_stats));
                assert_eq!((frame.shown.material_item_id, frame.shown.texture_stretch),
                    (own_instance.material_item_id, own_instance.texture_stretch));
            }

            let broken = classic_chunk(&[BROKEN], &art, &tilemeta);
            assert_eq!(broken.sprite_instances[0].layer & !ART_LAYER_MASK, 0);
            assert!(broken.animated_items.is_empty());
        }
    }

    /// Items the Enhanced Client shows by an effect alone are drawn as the painted pictures that stand in for the
    /// effect, for all their frames or for none, and play them though that client keeps the items still; without the
    /// pictures as their Classic art; without the setting as their own art. So is a frame the map places by itself,
    /// which that client draws from its own picture. An own picture that only backs the effect counts as none.
    #[test]
    fn an_effect_item_shows_and_plays_its_stand_ins_or_its_classic_art() {
        use udd_assets::tex_art_ec::{BLANK_WORLD_ART_TEXTURE, EFFECT_BACKING_WORLD_ART_TEXTURES,
            TEX_ART_EC_ITEM_SLOTS};
        const MOONGATE: u16 = 0x0F6C;
        const LAVA_FALL: u16 = 0x1A47;
        const FIRE: u16 = 0x19AB;
        const WATERFALL: u16 = 0x34F3;
        const TORCH: u16 = 0x0A12;
        const EFFECT_ITEMS: [u16; 4] = [MOONGATE, FIRE, LAVA_FALL, WATERFALL];
        const BLANK_SIZE: [u16; 2] = [8, 8];
        const CLASSIC_SIZE: [u16; 2] = [44, 60];
        let frames = |item: u16| [item, item + 1];
        let pictured: Vec<u16> = [TORCH, MOONGATE, FIRE, LAVA_FALL, WATERFALL].into_iter().flat_map(frames).collect();
        let classic_art = classic_art_package(&pictured.iter().map(|&item| (item, CLASSIC_SIZE)).collect::<Vec<_>>());
        const PLACED_FRAME: u16 = WATERFALL + 1;
        let sprites: Vec<(u16, u32, [u16; 2])> = pictured.iter().map(|&item| match item {
            _ if item == PLACED_FRAME || frames(TORCH).contains(&item) => (item, item.into(), CLASSIC_SIZE),
            _ if frames(MOONGATE).contains(&item) => (item, EFFECT_BACKING_WORLD_ART_TEXTURES[0], CLASSIC_SIZE),
            _ => (item, BLANK_WORLD_ART_TEXTURE, BLANK_SIZE),
        }).collect();
        // The frames of the lava fall have one size, but records two texels apart.
        let art = enhanced_art_package(&sprites, &[(LAVA_FALL, [64, 90], [2, 0]), (LAVA_FALL + 1, [64, 90], [0, 0]),
            (WATERFALL, [70, 90], [0, 0]), (WATERFALL + 1, [70, 90], [0, 0])]);
        let bare_art = enhanced_art_package(&sprites, &[]);
        let mut items = (0..=u32::from(WATERFALL) + 1)
            .map(|tile_id| udd_assets::tilemeta::TileMetaItemTile { tile_id, ..Zeroable::zeroed() })
            .collect::<Vec<_>>();
        for item in EFFECT_ITEMS {
            items[usize::from(item)].flags = TILE_FLAG_ANIMATION;
        }
        let played = [TORCH, MOONGATE, FIRE, LAVA_FALL, WATERFALL].map(|item| (item, frames(item)));
        let played = played.each_ref().map(|(item, frames)| (*item, frames.as_slice()));
        let animations = item_animations(&played, &played, &[]);
        let tilemeta = TileMetaPackageRes::new(Arc::new(
            animated_tilemeta_package(&items, None, &animations, &EFFECT_ITEMS))).unwrap();

        let kind = |source, land_style, picture, art: &TexArtEcPackageRes, graphic| static_visual_kind(source,
            land_style, picture, graphic, Some(&tilemeta.0), Some(&classic_art.0), Some(&art.0), None, None,
            &mut Default::default());
        let enhanced = |picture, art, graphic|
            kind(ClientTextureSource::Ec, StaticLandStyle::Enhanced, picture, art, graphic);
        let classic = |graphic: u16| classic_static_visual_kind(graphic, tilemeta.0.item_tile(graphic.into()));
        let painted = StaticVisualKind::EffectStandIn { slot: TEX_ART_EC_ITEM_SLOTS };
        assert_eq!(enhanced(PAINTED_FRAMES, &art, LAVA_FALL), painted);
        for item in [FIRE, MOONGATE] {
            assert_eq!(enhanced(PAINTED_FRAMES, &art, item), classic(item), "{item:#x} has no picture");
        }
        for (item, place) in [(WATERFALL, 2), (PLACED_FRAME, 3)] {
            assert_eq!(enhanced(PAINTED_FRAMES, &art, item), StaticVisualKind::EffectStandIn {
                slot: TEX_ART_EC_ITEM_SLOTS + place }, "{item:#x}");
        }
        assert_eq!(enhanced(None, &art, PLACED_FRAME), StaticVisualKind::EcRegular { art_id: PLACED_FRAME.into() });
        assert_eq!(enhanced(CLASSIC_FRAMES, &art, PLACED_FRAME), classic(PLACED_FRAME));
        for item in EFFECT_ITEMS {
            assert_eq!(enhanced(PAINTED_FRAMES, &bare_art, item), classic(item), "a package without the pictures");
            assert_eq!(enhanced(CLASSIC_FRAMES, &art, item), classic(item));
            assert_eq!(enhanced(None, &art, item), StaticVisualKind::EcRegular { art_id: item.into() });
            for picture in EFFECT_PICTURES {
                assert_eq!(kind(ClientTextureSource::Cc, StaticLandStyle::Classic, picture, &art, item), classic(item));
            }
        }
        for picture in EFFECT_PICTURES {
            assert_eq!(enhanced(picture, &art, TORCH), StaticVisualKind::EcRegular { art_id: TORCH.into() });
        }

        // The frames of a requested effect.
        let requested = |item, art: &TexArtEcPackageRes| painted_effect_pictures(&frames(item).map(u32::from), &art.0);
        assert_eq!(requested(LAVA_FALL, &art), Some(vec![TEX_ART_EC_ITEM_SLOTS, TEX_ART_EC_ITEM_SLOTS + 1]));
        assert_eq!(requested(TORCH, &bare_art), Some(frames(TORCH).map(u32::from).to_vec()), "their own pictures");
        for item in [FIRE, MOONGATE] {
            assert_eq!(requested(item, &art), None, "{item:#x} has no picture");
        }
        assert_eq!(requested(WATERFALL, &bare_art), None, "only one of its frames has a picture");

        let land = TileAtlas::new(Default::default(), 0);
        let resources = StaticCollectResources { tex_art_cc: Some(&classic_art), tex_art_ec: Some(&art),
            tex_land_ec: None, tilemeta: Some(&tilemeta), tex_aux_ec: None, static_lights: &Default::default(),
            land: &land, terrain: None, caves: None, player_cave: None, kingdom_reborn: None, effect_items: None };
        let chunk = |graphic, effect_display| chunk_in(&[graphic], StaticCollectFrameConfig { effect_display,
            ..frame_config(ClientTextureSource::Ec) }, resources, TEST_PAGE_SIZE);
        let shown = chunk(LAVA_FALL, EffectDisplay::Frames);
        let [instance] = shown.sprite_instances[..] else { panic!("one static, one instance") };
        assert_eq!(instance.bits().client_shadow_flags, 0, "an effect casts no shadow");
        assert_eq!(instance.is_wet_flags & STAND_IN_FLAGS, STAND_IN_FLAGS, "it blends into the land");
        // Its light over Kingdom Reborn land is its own, that of a Classic picture is not.
        let light = |graphic, land_style| {
            let frame = StaticCollectFrameConfig { effect_display: EffectDisplay::Frames, land_style,
                ..frame_config(ClientTextureSource::Ec) };
            let [red, green, blue, _] =
                chunk_in(&[graphic], frame, resources, TEST_PAGE_SIZE).sprite_instances[0].color_rgba;
            [red, green, blue]
        };
        const AS_PAINTED: [f32; 3] = [1.0; 3];
        for item in [LAVA_FALL, WATERFALL] {
            assert_ne!(light(item, StaticLandStyle::KingdomReborn), AS_PAINTED, "{item:#x}");
            assert_eq!(light(item, StaticLandStyle::Enhanced), AS_PAINTED, "{item:#x}");
        }
        assert_eq!(light(FIRE, StaticLandStyle::KingdomReborn), AS_PAINTED);
        let [fall] = &shown.animated_items[..] else { panic!("it plays its frames") };
        assert_eq!(instance.layer & !ART_LAYER_MASK, item_record_bits(fall.record));
        let first_page = sprites.len() as u32;
        assert_eq!(shown.sprite_pages, [ArtPageKey::Enhanced(first_page)]);
        for (frame, (page, item)) in fall.frames.iter().zip((first_page..).zip(frames(LAVA_FALL))) {
            assert_eq!(frame.page, ArtPageKey::Enhanced(page));
            assert_eq!(frame.shown.material_item_id, u32::from(item));
            assert_eq!((frame.shown.local_min, frame.shown.local_max), (instance.local_min, instance.local_max),
                "no frame hops");
        }
        assert_eq!(fall.frames.len(), frames(LAVA_FALL).len());
        for item in [FIRE, MOONGATE] {
            let [ref played] = chunk(item, EffectDisplay::Frames).animated_items[..] else {
                panic!("{item:#x} plays its frames")
            };
            assert!(played.frames.iter().all(|frame| matches!(frame.page, ArtPageKey::Classic(_))), "{item:#x}");
        }
        for item in EFFECT_ITEMS {
            assert!(chunk(item, EffectDisplay::Particles).animated_items.is_empty(), "{item:#x} stays still");
        }

        // Far out, where the other statics are radar dots, a liquid keeps its picture.
        for (flags, pages) in [(0, vec![]), (TILE_FLAG_WET, vec![ArtPageKey::Enhanced(first_page)])] {
            items[usize::from(LAVA_FALL)].flags = TILE_FLAG_ANIMATION | flags;
            let tilemeta = TileMetaPackageRes::new(Arc::new(
                animated_tilemeta_package(&items, None, &animations, &EFFECT_ITEMS))).unwrap();
            let frame = StaticCollectFrameConfig { effect_display: EffectDisplay::Frames, is_dot_mode: true,
                ..frame_config(ClientTextureSource::Ec) };
            let far = chunk_in(&[LAVA_FALL], frame,
                StaticCollectResources { tilemeta: Some(&tilemeta), ..resources }, TEST_PAGE_SIZE);
            assert_eq!(far.sprite_pages, pages, "{flags:#x}");
        }
    }

    /// With the Classic frames, an item that is animated beside its effect in the Enhanced art shows its Classic art,
    /// and still covers the floor and casts its shadow; one whose picture stands still there keeps it, and so does an
    /// animated one without an effect, or with one that the Enhanced Client leaves out.
    #[test]
    fn an_item_animated_beside_its_effect_has_classic_frames_too() {
        use udd_assets::tilemeta::TILEMETA_ITEM_EC_ART_FLAG_ANIMATED;
        const BRAZIER: u16 = 1;
        const ROCKS: u16 = 2;
        const WATER_WHEEL: u16 = 3;
        const SPARKLE: u16 = 4;
        const PICTURED: [u16; 4] = [BRAZIER, ROCKS, WATER_WHEEL, SPARKLE];
        const HOVER_OVER: u64 = uocf::enhanced::tileart::TaeFlag::HoverOver.bits();
        const SIZE: [u16; 2] = [44, 60];
        let tilemeta = {
            let items = (0..).take(PICTURED.len() + 1).map(|tile_id| udd_assets::tilemeta::TileMetaItemTile { tile_id,
                ec_art_flags: if tile_id == u32::from(ROCKS) { 0 } else { TILEMETA_ITEM_EC_ART_FLAG_ANIMATED },
                flags: if tile_id == u32::from(SPARKLE) { HOVER_OVER } else { 0 },
                ..Zeroable::zeroed() }).collect::<Vec<_>>();
            animated_tilemeta_package(&items, None, &Default::default(), &[BRAZIER, ROCKS, SPARKLE])
        };
        let tilemeta = TileMetaPackageRes::new(Arc::new(tilemeta)).unwrap();
        let classic_art = classic_art_package(&PICTURED.map(|item| (item, SIZE)));
        let art = enhanced_art_package(&PICTURED.map(|item| (item, item.into(), SIZE)), &[]);
        let land = TileAtlas::new(Default::default(), 0);
        let resources = StaticCollectResources { tex_art_cc: Some(&classic_art), tex_art_ec: Some(&art),
            tex_land_ec: None, tilemeta: Some(&tilemeta), tex_aux_ec: None, static_lights: &Default::default(),
            land: &land, terrain: None, caves: None, player_cave: None, kingdom_reborn: None, effect_items: None };
        for item in PICTURED {
            for effect_frames in EffectFrameArt::ALL {
                let frame = StaticCollectFrameConfig { effect_display: EffectDisplay::Frames, effect_frames,
                    ..frame_config(ClientTextureSource::Ec) };
                let cache = &mut StaticSurfaceLikeResolutionCache::default();
                let drawn = collected_visual_kind(frame, tile_of(item), resources, cache);
                let is_classic = matches!(drawn, Some(StaticVisualKind::CcRegular { .. }));
                assert_eq!(is_classic, item == BRAZIER && effect_frames == EffectFrameArt::Classic, "{item}");
                assert!(!stands_in_for_effect(tile_of(item), drawn, frame, resources, cache), "{item}");
            }
        }
    }

    /// An assembly has in view the animated items of the chunks it draws, those of a chunk left behind no more.
    #[test]
    fn an_assembly_has_the_animated_items_of_its_chunks_in_view() {
        use super::super::item_frames::FrameClock;
        let key = |gx| StaticChunkBatchKey { map_id: 0, gx, gy: 0, scale: 1 };
        let mut cache = StaticChunkRenderCache::default();
        for record in [1, 2] {
            let item = AnimatedItem { record, clock: FrameClock::Enhanced { interval: 1.0 }, frames: Vec::new() };
            cache.chunks.insert(key(record), CachedStaticChunk { animated_items: vec![Arc::new(item)],
                ..Default::default() });
        }
        for (visible, records) in [(vec![key(1)], vec![1]), (vec![key(2)], vec![2]), (vec![], vec![])] {
            collect_visible_static_chunks_slow(&visible, 0, frame_config(ClientTextureSource::Cc),
                ArtPageSources::default(), &mut SpriteArtPageAtlas(ArtPageAtlasSet::blank_for_tests()),
                &mut GroundArtPageAtlas(ArtPageAtlasSet::blank_for_tests()), &mut RenderStaticInstances::default(),
                &mut RenderStaticLandInstances::default(), &mut RenderStaticChunkBatches::default(), &mut cache,
                &mut Vec::new());
            assert_eq!(cache.animated_items.records(), records);
        }
    }

    /// The Enhanced items of the clients: the frames of one size share the item's place, those of others keep their
    /// own, a blank frame among pictures is played, and an item an effect alone shows stays still.
    #[test]
    #[ignore = "requires current canonical packages in DYNAMAPPER_TEST_PACKAGES"]
    fn canonical_enhanced_items_play_in_their_place() {
        const SKULL_CANDLE: u16 = 0x1854;
        const TORCH: u16 = 0x0A0C;
        const LAVA_FALL: u16 = 0x1A47;
        /// It dissolves into a blank picture, and back.
        const HEAD: u16 = 0x1EE1;
        const HEAD_FRAMES: usize = 17;
        const FIELD_OF_FIRE: u16 = 0x398C;
        let root = std::path::PathBuf::from(std::env::var_os("DYNAMAPPER_TEST_PACKAGES")
            .expect("set DYNAMAPPER_TEST_PACKAGES to the matching current package directory"));
        let classic_art = TexArtCcPackageRes(Arc::new(
            udd_assets::tex_art_cc::TexArtCcPackage::load(root.join("tex_art_cc.uddp")).unwrap()));
        let art = TexArtEcPackageRes(Arc::new(
            udd_assets::tex_art_ec::TexArtEcPackage::load(root.join("tex_art_ec.uddp")).unwrap()));
        let land_art = TexLandEcPackageRes(Arc::new(
            udd_assets::tex_land_ec::TexLandEcPackage::load(root.join("tex_land_ec.uddp")).unwrap()));
        let tilemeta = TileMetaPackageRes::new(Arc::new(
            udd_assets::tilemeta::TileMetaPackage::load(root.join("tilemeta.uddp")).unwrap())).unwrap();
        let land = TileAtlas::new(Default::default(), 0);
        let resources = StaticCollectResources { tex_art_cc: Some(&classic_art), tex_art_ec: Some(&art),
            tex_land_ec: Some(&land_art), tilemeta: Some(&tilemeta), tex_aux_ec: None,
            static_lights: &Default::default(), land: &land, terrain: None, caves: None, player_cave: None,
            kingdom_reborn: None, effect_items: None };
        let page_size = art.0.atlas_width().max(land_art.0.atlas_width()).max(classic_art.0.atlas_width());
        let chunk = |graphic| chunk_of(&[graphic], ClientTextureSource::Ec, resources, page_size);
        let played = |graphic| {
            let chunk = chunk(graphic);
            let [item] = &chunk.animated_items[..] else { panic!("{graphic:#x} does not animate") };
            assert_eq!(chunk.sprite_instances[0].layer & !ART_LAYER_MASK, item_record_bits(item.record));
            (chunk.sprite_instances[0], item.frames.clone())
        };

        // Its frames' art is trimmed alike, so they are drawn on the very place of the item's own.
        let (candle, frames) = played(SKULL_CANDLE);
        for frame in frames {
            assert_eq!((frame.shown.local_min, frame.shown.local_max), (candle.local_min, candle.local_max));
        }
        for frame in played(TORCH).1 {
            let own = chunk(u16::try_from(frame.shown.material_item_id).unwrap()).sprite_instances[0];
            assert_eq!((frame.shown.local_min, frame.shown.local_max), (own.local_min, own.local_max));
        }
        assert_eq!(played(HEAD).1.len(), HEAD_FRAMES);
        for still in [LAVA_FALL, FIELD_OF_FIRE] {
            let chunk = chunk(still);
            assert!(chunk.animated_items.is_empty(), "{still:#x}");
            assert_eq!(chunk.sprite_instances[0].layer & !ART_LAYER_MASK, 0, "{still:#x}");
        }

        // In Classic art the field plays its Classic frames, whatever the Enhanced ones hold.
        let classic = chunk_of(&[FIELD_OF_FIRE], ClientTextureSource::Cc, resources, page_size);
        assert_eq!(classic.animated_items.len(), 1);
        // Each static finds its own frames among its chunk's.
        let mixed = chunk_of(&[SKULL_CANDLE, TORCH], ClientTextureSource::Ec, resources, page_size);
        for instance in &mixed.sprite_instances {
            assert!(!super::super::item_frames::played_frames(instance.layer, &mixed.animated_items).is_empty());
        }
    }

    /// The swamp tile 0x3236 shows the picture of 0x3241 in Enhanced art, and is picked as itself; in Classic art, and
    /// its further frames, each its own.
    #[test]
    fn the_teal_swamp_tile_shows_the_picture_of_the_other_in_enhanced_art() {
        const TEAL: u16 = 0x3236;
        const SWAMP: u16 = 0x3241;
        const TILE_SIZE: [u16; 2] = [44, 44];
        let sprites = [TEAL, TEAL + 1, SWAMP].map(|item| (item, item.into(), TILE_SIZE));
        let art = enhanced_art_package(&sprites, &[]);
        let classic_art = classic_art_package(&sprites.map(|(item, _, size)| (item, size)));
        let items = (0..=u32::from(SWAMP))
            .map(|tile_id| udd_assets::tilemeta::TileMetaItemTile { tile_id, ..Zeroable::zeroed() })
            .collect::<Vec<_>>();
        let tilemeta = TileMetaPackageRes::new(Arc::new(
            animated_tilemeta_package(&items, None, &Default::default(), &[]))).unwrap();
        let land = TileAtlas::new(Default::default(), 0);
        let resources = StaticCollectResources { tex_art_cc: Some(&classic_art), tex_art_ec: Some(&art),
            tex_land_ec: None, tilemeta: Some(&tilemeta), tex_aux_ec: None, static_lights: &Default::default(),
            land: &land, terrain: None, caves: None, player_cave: None, kingdom_reborn: None, effect_items: None };
        for (item, source, shown) in [(TEAL, ClientTextureSource::Ec, SWAMP), (SWAMP, ClientTextureSource::Ec, SWAMP),
            (TEAL + 1, ClientTextureSource::Ec, TEAL + 1), (TEAL, ClientTextureSource::Cc, TEAL)] {
            let chunk = chunk_of(&[item], source, resources, TEST_PAGE_SIZE);
            let [pick] = &chunk.pick_tiles[..] else { panic!("{item:#x}: one static, one pick") };
            assert_eq!(pick.tile.graphic, item);
            // Each picture is on the page of its place in `sprites`.
            let page = sprites.iter().position(|&(sprite, ..)| sprite == shown).unwrap() as u32;
            let expected = match source {
                ClientTextureSource::Ec => ArtPageKey::Enhanced(page),
                ClientTextureSource::Cc => ArtPageKey::Classic(page),
            };
            assert_eq!(chunk.sprite_pages, [expected], "{item:#x} {source:?}");
        }
    }

    /// Why 0x3236 alone, of the swamp tiles 0x3236-0x323F, shows the picture of 0x3241 (`shown_item`): the Enhanced
    /// records give each a picture of its own, and Kingdom Reborn's give the first the picture of 0x3241, laid out
    /// alike, but the others, its further frames, those of the further frames of 0x3241.
    #[test]
    #[ignore = "requires current canonical packages in DYNAMAPPER_TEST_PACKAGES"]
    fn canonical_kingdom_reborn_gives_one_teal_swamp_tile_the_picture_of_the_other() {
        const TEAL: u32 = 0x3236;
        const SWAMP: u32 = 0x3241;
        const FRAMES: u32 = 10;
        let root = std::path::PathBuf::from(std::env::var_os("DYNAMAPPER_TEST_PACKAGES")
            .expect("set DYNAMAPPER_TEST_PACKAGES to the matching current package directory"));
        let enhanced = udd_assets::tilemeta::TileMetaPackage::load(root.join("tilemeta.uddp")).unwrap();
        let kr = enhanced.kr_tilemeta().unwrap().expect("the Kingdom Reborn tile data");
        // The texture a record draws, and how often it repeats.
        let picture = |package: &udd_assets::tilemeta::TileMetaPackage, item: u32| package.item_texture_refs(item)
            .iter().find(|texture_ref| texture_ref.is_world_art() && texture_ref.is_primary_selected())
            .map(|texture_ref| (texture_ref.texture_id, texture_ref.texture_stretch, texture_ref.uv_set))
            .expect("a picture");
        for frame in 0..FRAMES {
            assert_ne!(picture(&enhanced, TEAL + frame).0, picture(&enhanced, SWAMP).0, "frame {frame}");
            assert_eq!(picture(&kr, TEAL + frame), picture(&kr, SWAMP + frame), "frame {frame}");
            assert_eq!(picture(&kr, TEAL + frame) == picture(&kr, SWAMP), frame == 0, "frame {frame}");
        }
        assert_eq!(picture(&kr, TEAL), picture(&enhanced, SWAMP));
    }

    /// Shown as frames, no item with an effect is left with an Enhanced picture that shows nothing by itself, blank or
    /// too faint: `enhanced_art_is_blank` knows all of those. An item the client hides may be blank.
    #[test]
    #[ignore = "requires current canonical packages in DYNAMAPPER_TEST_PACKAGES"]
    fn canonical_effect_items_show_a_picture_without_their_effect() {
        const RGBA_BYTES: usize = 4;
        const ALPHA: usize = 3;
        const OPAQUE_ALPHA: u8 = 128;
        let root = std::path::PathBuf::from(std::env::var_os("DYNAMAPPER_TEST_PACKAGES")
            .expect("set DYNAMAPPER_TEST_PACKAGES to the matching current package directory"));
        let classic_art = udd_assets::tex_art_cc::TexArtCcPackage::load(root.join("tex_art_cc.uddp")).unwrap();
        let art = udd_assets::tex_art_ec::TexArtEcPackage::load(root.join("tex_art_ec.uddp")).unwrap();
        let land_art = udd_assets::tex_land_ec::TexLandEcPackage::load(root.join("tex_land_ec.uddp")).unwrap();
        let tilemeta = udd_assets::tilemeta::TileMetaPackage::load(root.join("tilemeta.uddp")).unwrap();
        let has_effect = |graphic: u16| tilemeta.tileart_records().parse(graphic.into())
            .is_some_and(|record| record.is_ok_and(|record| !record.effects.is_empty()));
        let hidden = |graphic: u16| tilemeta.item_tile(graphic.into())
            .is_some_and(|tile| tile.flags & uocf::enhanced::tileart::TaeFlag::HoverOver.bits() != 0);
        let mut pages = HashMap::new();
        let mut has_opaque_texel = |slot: u32| {
            let slot = art.present_slot(slot).expect("a picture");
            let page_width = art.pages()[slot.page_index as usize].used_width as usize;
            let page = pages.entry(slot.page_index).or_insert_with(|| art.read_page_rgba(slot.page_index).unwrap());
            page.chunks_exact(page_width * RGBA_BYTES).skip(slot.y.into()).take(slot.height.into())
                .flat_map(|row| row.chunks_exact(RGBA_BYTES).skip(slot.x.into()).take(slot.width.into()))
                .any(|texel| texel[ALPHA] >= OPAQUE_ALPHA)
        };
        let mut cache = StaticSurfaceLikeResolutionCache::default();
        for frame_art in EffectFrameArt::ALL {
            let nothing_shown: Vec<u16> = (0..=u16::MAX).filter(|&graphic| has_effect(graphic) && !hidden(graphic))
                .filter(|&graphic| {
                    match static_visual_kind(ClientTextureSource::Ec, StaticLandStyle::Enhanced, Some(frame_art),
                        graphic, Some(&tilemeta), Some(&classic_art), Some(&art), Some(&land_art), None, &mut cache) {
                        StaticVisualKind::EcRegular { art_id: slot } | StaticVisualKind::EcSurface { art_id: slot }
                            | StaticVisualKind::EffectStandIn { slot } => !has_opaque_texel(slot),
                        _ => false,
                    }
                }).collect();
            assert!(nothing_shown.is_empty(), "{frame_art:?}: {nothing_shown:x?}");
        }
    }

    /// Shown as frames, the items the Enhanced Client shows by an effect alone are drawn as the painted pictures that
    /// stand in for it, where the package has them, or from their Classic art, as in Classic art mode, and play their
    /// frames. With the Classic frames they are all drawn from that art, and so are the items that are animated beside
    /// their effect. Every other item is drawn as itself.
    #[test]
    #[ignore = "requires current canonical packages in DYNAMAPPER_TEST_PACKAGES"]
    fn canonical_items_an_effect_alone_shows_take_sprites() {
        const WATERFALL: u16 = 0x3517;
        const LAVA_FALL: u16 = 0x1A47;
        const FIRE: u16 = 0x19AB;
        const FIELD_OF_FIRE: u16 = 0x398C;
        /// Its own picture only backs its effect.
        const MOONGATE: u16 = 0x0F6C;
        const SWAMP: u16 = 0x3213;
        /// Its blank art is an item surface.
        const LAVA_BUBBLE: u16 = 0x3459;
        /// Blank in the Enhanced Client, a land liquid in Kingdom Reborn.
        const LAVA: u16 = 0x343B;
        const RIPPLES: u16 = 0x34D1;
        /// The items whose Classic art is a whole tile of liquid, swamp, lava and ripples, but for those with a painted
        /// picture, which blends into the liquid below it.
        const EFFECT_LIQUID_TILES: [u16; 8] = [0x2B5C, 0x320D, 0x321A, 0x3220, 0x3226, LAVA, 0x3447, RIPPLES];
        /// Water the Enhanced styles draw as they draw their water land.
        const WATER: u16 = 0x179A;
        /// Blank without an effect: half a tree, a sail, a frame of the fire, a light source.
        const NOTHING_TO_SHOW: [u16; 4] = [0x39ED, 0x3E6A, 0x19AC, 0x1647];
        /// Blank with an effect the client leaves out too.
        const HOVER_OVER_SPARKLE: u16 = 0x5683;
        /// Its effect burns on a picture.
        const WALL_TORCH: u16 = 0x0A07;
        /// With their frames, which have pictures of their own that the map also places.
        const EFFECT_ITEMS: usize = 309;
        /// Animated beside their effects.
        const ITEMS_BESIDE_EFFECTS: usize = 49;
        /// A tile of swamp with an Enhanced picture of its own (`is_pictured_liquid_tile`), in the pool below.
        const PICTURED_SWAMP: u16 = 0x3236;
        /// The chunk at 2112,96 of Ilshenar, with a part of the dungeon pool of 0x3220 and 0x3226 on dry land.
        const POOL_MAP: u32 = 2;
        const POOL_MAP_CELLS: UVec2 = UVec2::new(2304, 1600);
        const POOL_CHUNK: StaticChunkBatchKey = StaticChunkBatchKey { map_id: POOL_MAP, gx: 66, gy: 3, scale: 1 };
        const POOL_Z: i16 = -32;
        const POOL_TILES: usize = 20;
        let root = std::path::PathBuf::from(std::env::var_os("DYNAMAPPER_TEST_PACKAGES")
            .expect("set DYNAMAPPER_TEST_PACKAGES to the matching current package directory"));
        let classic_art = TexArtCcPackageRes(Arc::new(
            udd_assets::tex_art_cc::TexArtCcPackage::load(root.join("tex_art_cc.uddp")).unwrap()));
        let art = TexArtEcPackageRes(Arc::new(
            udd_assets::tex_art_ec::TexArtEcPackage::load(root.join("tex_art_ec.uddp")).unwrap()));
        let land_art = TexLandEcPackageRes(Arc::new(
            udd_assets::tex_land_ec::TexLandEcPackage::load(root.join("tex_land_ec.uddp")).unwrap()));
        let tilemeta = TileMetaPackageRes::new(Arc::new(
            udd_assets::tilemeta::TileMetaPackage::load(root.join("tilemeta.uddp")).unwrap())).unwrap();
        let kr_tilemeta = Arc::new(tilemeta.0.kr_tilemeta().unwrap().expect("the Kingdom Reborn tile data"));
        let kr_art = Arc::new(art.0.kr_overlay(udd_assets::AtlasCacheOptions::disabled()).unwrap()
            .expect("the Kingdom Reborn art"));
        let kr_land = Arc::new(land_art.0.kr_land(udd_container::UddpReaderOptions::disabled(),
            udd_assets::AtlasCacheOptions::disabled()).unwrap().expect("the Kingdom Reborn land"));
        let kr = KrStaticSources { tilemeta: &kr_tilemeta, art: &kr_art, land: &kr_land };

        let changed = |source, land_style, frame_art| {
            let mut cache = StaticSurfaceLikeResolutionCache::default();
            (0..=u16::MAX).filter(|&graphic| {
                let mut kind = |effect_picture| static_visual_kind(source, land_style, effect_picture, graphic,
                    Some(&tilemeta.0), Some(&classic_art.0), Some(&art.0), Some(&land_art.0),
                    (land_style == StaticLandStyle::KingdomReborn).then_some(kr), &mut cache);
                let (own, shown) = (kind(None), kind(Some(frame_art)));
                if own != shown {
                    match shown {
                        StaticVisualKind::EffectStandIn { slot } if frame_art == EffectFrameArt::Enhanced =>
                            assert_eq!(art.0.effect_stand_in(graphic.into()), Some(slot), "{graphic:#x}"),
                        _ => assert_eq!(shown,
                            classic_static_visual_kind(graphic, tilemeta.0.item_tile(graphic.into()))),
                    }
                } else if let StaticVisualKind::EcRegular { .. } | StaticVisualKind::EcSurface { .. } = own
                    && own.is_kingdom_reborn() {
                    // `StaticVisualKind::is_enhanced_item_art` relies on it.
                    let (package, slot) = kr.art_slot(Some(&art.0), graphic.into()).expect("drawn from it");
                    let record = kr_tilemeta.tileart_records().parse(graphic.into()).expect("drawn by it").unwrap();
                    assert!(!enhanced_art_is_blank(package, slot.art_id) || record.effects.is_empty(), "{graphic:#x}");
                }
                own != shown
            }).collect::<Vec<_>>()
        };
        let items = changed(ClientTextureSource::Ec, StaticLandStyle::Enhanced, EffectFrameArt::Enhanced);
        assert_eq!(items.len(), EFFECT_ITEMS, "or does the package have no stand-ins?");
        for item in [WATERFALL, LAVA_FALL, FIRE, FIELD_OF_FIRE, MOONGATE, SWAMP, LAVA_BUBBLE, LAVA] {
            assert!(items.contains(&item), "{item:#x}");
        }
        for item in NOTHING_TO_SHOW.into_iter().chain([HOVER_OVER_SPARKLE, WALL_TORCH]) {
            assert!(!items.contains(&item), "{item:#x}");
        }
        // The Classic frames change these too: braziers, wall torches, fountains, forges.
        let classic_items = changed(ClientTextureSource::Ec, StaticLandStyle::Enhanced, EffectFrameArt::Classic);
        assert!(items.iter().all(|item| classic_items.contains(item)));
        let beside_effects: Vec<u16> = classic_items.iter().copied().filter(|item| !items.contains(item)).collect();
        assert_eq!(beside_effects.len(), ITEMS_BESIDE_EFFECTS, "{beside_effects:x?}");
        assert!(beside_effects.contains(&WALL_TORCH));
        for (frame_art, items) in [(EffectFrameArt::Enhanced, &items), (EffectFrameArt::Classic, &classic_items)] {
            assert_eq!(changed(ClientTextureSource::Ec, StaticLandStyle::Classic, frame_art), *items);
            let over_kr_land: Vec<u16> = items.iter().copied().filter(|&item| item != LAVA).collect();
            assert_eq!(changed(ClientTextureSource::Ec, StaticLandStyle::KingdomReborn, frame_art), over_kr_land);
            for land_style in [StaticLandStyle::Classic, StaticLandStyle::Enhanced, StaticLandStyle::KingdomReborn] {
                assert!(changed(ClientTextureSource::Cc, land_style, frame_art).is_empty(), "{land_style:?}");
            }
        }

        let land = TileAtlas::new(Default::default(), 0);
        let resources = StaticCollectResources { tex_art_cc: Some(&classic_art), tex_art_ec: Some(&art),
            tex_land_ec: Some(&land_art), tilemeta: Some(&tilemeta), tex_aux_ec: None,
            static_lights: &Default::default(), land: &land, terrain: None, caves: None, player_cave: None,
            kingdom_reborn: None, effect_items: None };
        let page_size = art.0.atlas_width().max(land_art.0.atlas_width()).max(classic_art.0.atlas_width());
        let chunk = |graphic, source, effect_frames| chunk_in(&[graphic], StaticCollectFrameConfig {
            effect_display: EffectDisplay::Frames, effect_frames, ..frame_config(source) }, resources, page_size);
        // Every frame of an item is a picture that stands in for its effect, or none is.
        for &item in &items {
            let kind = static_visual_kind(ClientTextureSource::Ec, StaticLandStyle::Enhanced, PAINTED_FRAMES, item,
                Some(&tilemeta.0), Some(&classic_art.0), Some(&art.0), Some(&land_art.0), None,
                &mut Default::default());
            if !matches!(kind, StaticVisualKind::EffectStandIn { .. }) { continue; }
            let shown = chunk(item, ClientTextureSource::Ec, EffectFrameArt::Enhanced);
            let page_of = |item: u32| {
                let slot = art.0.effect_stand_in(item).and_then(|slot| art.0.present_slot(slot)).expect("a picture");
                ArtPageKey::Enhanced(slot.page_index)
            };
            let [instance] = shown.sprite_instances[..] else { panic!("{item:#x}: one static, one instance") };
            assert_eq!(instance.bits().client_shadow_flags, 0, "{item:#x}");
            assert_eq!(instance.is_wet_flags & STAND_IN_FLAGS, STAND_IN_FLAGS, "{item:#x}");
            assert_eq!(shown.sprite_pages, [page_of(item.into())], "{item:#x}");
            let frames = static_animation(kind, item, false, tilemeta.0.item_tile(item.into()), Some(&tilemeta.0))
                .map_or(&[][..], |animation| animation.frames);
            let played = shown.animated_items.iter().flat_map(|item| &item.frames);
            assert!(played.map(|frame| (frame.shown.material_item_id, frame.page))
                .eq(frames.iter().map(|&frame| (frame, page_of(frame)))), "{item:#x}");
            // A mask of the dyed parts would be cut for the blank art (`hue_mask`): the dye colours the whole picture.
            const DYE_MASK_STAGE: u8 = 2;
            for frame in frames.iter().copied().chain([item.into()]) {
                let refs = tilemeta.0.item_texture_refs(frame);
                assert!(refs.iter().all(|r| r.item_index != DYE_MASK_STAGE), "{frame:#x}");
            }
        }
        let as_classic = [FIRE, FIELD_OF_FIRE, MOONGATE].map(|item| (item, EffectFrameArt::Enhanced, true));
        let classic_frames = [(FIRE, true), (LAVA_FALL, true), (WATERFALL, true), (WALL_TORCH, false)]
            .map(|(item, stands_in)| (item, EffectFrameArt::Classic, stands_in));
        for (item, frame_art, stands_in) in as_classic.into_iter().chain(classic_frames) {
            let shown = chunk(item, ClientTextureSource::Ec, frame_art);
            let classic = chunk(item, ClientTextureSource::Cc, frame_art);
            // But for the shadow: an effect casts none.
            let [mut expected] = classic.sprite_instances[..] else { panic!("{item:#x}: one static, one instance") };
            if stands_in {
                expected.packed = SpriteInstanceBits { client_shadow_flags: 0, ..expected.bits() }.pack();
            }
            assert_eq!(shown.sprite_instances, [expected], "{item:#x}");
            assert_eq!(shown.sprite_pages, classic.sprite_pages, "{item:#x}");
            assert_eq!(shown.animated_items, classic.animated_items, "{item:#x}");
            assert_eq!(shown.animated_items.len(), 1, "{item:#x} plays its Classic frames");
        }
        // The whole tiles of liquid among them, and what they lie on: the Enhanced water of a static at their height.
        let liquid_tiles = |frame: StaticCollectFrameConfig, resources| {
            let mut cache = StaticSurfaceLikeResolutionCache::default();
            (0..=u16::MAX).filter(|&graphic| is_effect_liquid_tile(tile_of(graphic), frame, resources, &mut cache))
                .collect::<Vec<_>>()
        };
        let enhanced = StaticCollectFrameConfig { effect_display: EffectDisplay::Frames,
            ..frame_config(ClientTextureSource::Ec) };
        assert_eq!(liquid_tiles(enhanced, resources), EFFECT_LIQUID_TILES);
        // Their Classic pictures are whole tiles too.
        let classic_frames = StaticCollectFrameConfig { effect_frames: EffectFrameArt::Classic, ..enhanced };
        let classic_tiles = liquid_tiles(classic_frames, resources);
        assert!(EFFECT_LIQUID_TILES.iter().all(|item| classic_tiles.contains(item)));
        assert!(classic_tiles.iter().all(|item| items.contains(item)), "{classic_tiles:x?}");
        assert!(EFFECT_LIQUID_TILES.into_iter().all(|item| liquid_under_effect(item).is_some()));
        let over_kr_land: Vec<u16> = EFFECT_LIQUID_TILES.into_iter().filter(|&item| item != LAVA).collect();
        assert_eq!(liquid_tiles(StaticCollectFrameConfig { land_style: StaticLandStyle::KingdomReborn, ..enhanced },
            StaticCollectResources { kingdom_reborn: Some(kr), ..resources }), over_kr_land);
        assert!(liquid_tiles(frame_config(ClientTextureSource::Ec), resources).is_empty());
        assert!(liquid_tiles(StaticCollectFrameConfig { effect_display: EffectDisplay::Frames,
            ..frame_config(ClientTextureSource::Cc) }, resources).is_empty());
        let ripples = StaticRenderTile { graphic: RIPPLES, world_x: 21.0, world_z: 34.0, z: 5, hue: 0 };
        let lies_on = |statics: &[StaticRenderTile]| lies_on_drawn_liquid(ripples, statics.iter().copied(), enhanced,
            resources, &mut Default::default(), &mut Default::default());
        let water = StaticRenderTile { graphic: WATER, ..ripples };
        assert!(lies_on(&[ripples, water]));
        assert!(!lies_on(&[ripples, ripples]));
        assert!(!lies_on(&[ripples, StaticRenderTile { z: ripples.z + DRAWN_LIQUID_REACH_Z as i16 + 1, ..water }]));
        assert!(!lies_on(&[ripples, StaticRenderTile { world_x: ripples.world_x + 1.0, ..water }]));

        // A chunk leaves them out, drawn and picked, over liquid land; over dry land they are the pool it draws.
        let pages = ArtPageGeometry { page_sizes: [UVec2::splat(page_size); 2] };
        let shared = StaticBuildShared { tex_art_cc: Some(classic_art.clone()), tex_art_ec: Some(art.clone()),
            tex_land_ec: Some(land_art.clone()), tilemeta: Some(tilemeta.clone()), tex_aux_ec: None,
            kingdom_reborn: None, static_lights: Default::default(), terrain: None, caves: None, player_cave: None,
            effect_items: None, art_pages: (pages, pages) };
        let mut statics = LazyStaticsStore::new(&root.join("statics2.uddp"), POOL_MAP, POOL_MAP_CELLS.x,
            POOL_MAP_CELLS.y).unwrap();
        let mut pool_tiles = |land_flags| {
            use crate::render::assets::tile_atlas::{AtlasParams, LAND_SOURCE_EC_ATLAS, Rg16u};
            const LAND_ID: u16 = 3;
            let mut land = TileAtlas::new(AtlasParams { page_texels: POOL_MAP_CELLS, max_layers: 1, world_pages_x: 1,
                ..Default::default() }, 1);
            let (layer, _) = land.ensure_layer_for_page(IVec2::ZERO);
            land.cpu_mirror[layer as usize] = Some(vec![Rg16u::pack(LAND_ID, POOL_Z, LAND_SOURCE_EC_ATLAS as u16,
                false, land_flags); POOL_MAP_CELLS.element_product() as usize]);
            let land = LandSnapshot::new(&land, AtlasCells::new(UVec2::ZERO, POOL_MAP_CELLS - UVec2::ONE));
            let chunk = build_static_chunk(POOL_CHUNK, enhanced, &shared, &land, &[],
                PackageLand::default(), &mut statics, &mut Default::default());
            assert_eq!(chunk.sprite_instances.len(), chunk.sprite_pick_indices.len());
            let is_pool = |tile: &&StaticPickTile| EFFECT_LIQUID_TILES.contains(&tile.tile.graphic)
                || tile.tile.graphic == PICTURED_SWAMP;
            (chunk.pick_tiles.iter().filter(is_pool).count(), chunk.pick_tiles.len())
        };
        let (dry_pool, dry_statics) = pool_tiles(0);
        assert_eq!(dry_pool, POOL_TILES);
        assert_eq!(pool_tiles(TERRAIN_SHADER_FLAG_REVIEWED_LIQUID), (0, dry_statics - POOL_TILES));

        // The items that keep their Enhanced art play the same frames, those that are effect items themselves too.
        let mut playing = 0;
        for animation in tilemeta.0.item_animations().enhanced_animations() {
            let Ok(graphic) = u16::try_from(animation.tile_id) else { continue; };
            if items.binary_search(&graphic).is_err() {
                let own = chunk_in(&[graphic], frame_config(ClientTextureSource::Ec), resources, page_size);
                let shown = chunk(graphic, ClientTextureSource::Ec, EffectFrameArt::Enhanced);
                assert_eq!(own.animated_items, shown.animated_items, "{graphic:#x}");
                playing += own.animated_items.len();
            }
        }
        assert!(playing > 0);
    }

    /// A NoDraw or HoverOver item, or one with a black radar colour, has no radar dot (0x21BB "nodraw" lacks the flag).
    #[test]
    fn markers_and_black_radar_colours_have_no_radar_dot() {
        use uocf::enhanced::tileart::TaeFlag;
        const GREY: [u8; 4] = [128, 128, 128, 255];
        let item = |flags: u64, radar_color| udd_assets::tilemeta::TileMetaItemTile { flags, radar_color,
            ..Zeroable::zeroed() };
        assert!(has_radar_dot(&item(0, GREY)));
        assert!(!has_radar_dot(&item(TaeFlag::NoDraw.bits(), GREY)));
        assert!(!has_radar_dot(&item(TaeFlag::HoverOver.bits(), GREY)));
        assert!(!has_radar_dot(&item(0, [0, 0, 0, 255])));
    }

    /// Pins an open item (STYLE_RULES §7), not a rule: the z-view and the caves read the overridden Enhanced tables
    /// whatever the art source, so with Classic art a swamp piece the clients' tables leave without Surface is still a
    /// floor to them. When the item is settled, this test changes with it.
    #[test]
    fn the_world_analyses_read_the_overridden_tables_whatever_the_art() {
        const SWAMP: u16 = 0x3236;
        const SWAMP_Z: i16 = 0;
        let mut items = (0..=u32::from(SWAMP))
            .map(|tile_id| udd_assets::tilemeta::TileMetaItemTile { tile_id, ..Zeroable::zeroed() })
            .collect::<Vec<_>>();
        items[usize::from(SWAMP)].flags = TILE_FLAG_SURFACE;
        let record = udd_assets::tilemeta::TileMetaOverridesRecord { digest: 1,
            original_flags: vec![(u32::from(SWAMP), 0)], original_lights: Vec::new() };
        let tables = TileMetaPackageRes::new(std::sync::Arc::new(tilemeta_package(&items, Some(&record)))).unwrap();
        let floor = |tables: &udd_assets::tilemeta::TileMetaPackage| {
            let item = &tables.item_tiles()[usize::from(SWAMP)];
            crate::world::caves::surface_top(item.flags, item.height, SWAMP_Z)
        };
        for art in [Some(ClientTextureSource::Ec), None] {
            assert!(std::sync::Arc::ptr_eq(tables.for_world_analyses(), tables.for_art(art)));
        }
        assert!(!std::sync::Arc::ptr_eq(tables.for_world_analyses(), tables.for_art(Some(ClientTextureSource::Cc))));
        assert_eq!(floor(tables.for_art(Some(ClientTextureSource::Cc))), None, "drawn with Classic art: no floor");
        assert_eq!(floor(tables.for_world_analyses()), Some(i32::from(SWAMP_Z)), "the z-view and caves: a floor");
    }

    #[test]
    fn the_client_shadow_ground_is_the_land_or_a_surface_within_reach() {
        const CASTER_Z: i16 = 20;
        // The land below: the caster is that far above it.
        assert_eq!(client_shadow_ground_z(CASTER_Z, Some(5), std::iter::empty()), 5);
        // Land above the caster is capped at the caster: h = 0.
        assert_eq!(client_shadow_ground_z(CASTER_Z, Some(30), std::iter::empty()), 20);
        // A surface top up to 4 above the caster counts; one higher does not.
        assert_eq!(client_shadow_ground_z(CASTER_Z, Some(5), [24].into_iter()), 24);
        assert_eq!(client_shadow_ground_z(CASTER_Z, Some(5), [25].into_iter()), 5);
        assert_eq!(client_shadow_ground_z(CASTER_Z, Some(5), [10, 18, 2].into_iter()), 18);
        // While the land block is not loaded the caster stands on the ground.
        assert_eq!(client_shadow_ground_z(CASTER_Z, None, std::iter::empty()), 20);
    }

    #[test]
    fn only_a_wall_with_a_floor_on_its_top_in_the_farther_row_moves_its_cap() {
        use uocf::enhanced::tileart::TaeFlag;
        // Britain castle's wall-walk (1321,1618): a wall at z 72, 22 tall, under cobblestones at z 94 in (1320,1618).
        const WALL_Z: i16 = 72;
        const WALL_HEIGHT: i8 = 22;
        const TOP_Z: i32 = WALL_Z as i32 + WALL_HEIGHT as i32;
        let wall = TaeFlag::Wall.bits();
        let floor_on_top = |top_z: i32| top_z == TOP_Z;
        assert_eq!(wall_cap_meets_floor_flag(wall, WALL_Z, WALL_HEIGHT, floor_on_top), STATIC_FLAG_CAP_MEETS_FLOOR);
        // A wall under a roof or under another wall stacked on it: no floor at its top.
        assert_eq!(wall_cap_meets_floor_flag(wall, WALL_Z, WALL_HEIGHT, |_| false), 0);
        // Not walls to the light scene, or with no top.
        assert_eq!(wall_cap_meets_floor_flag(wall | TaeFlag::Roof.bits(), WALL_Z, WALL_HEIGHT, floor_on_top), 0);
        assert_eq!(wall_cap_meets_floor_flag(TaeFlag::Impassable.bits(), WALL_Z, WALL_HEIGHT, floor_on_top), 0);
        assert_eq!(wall_cap_meets_floor_flag(wall, TOP_Z as i16, 0, floor_on_top), 0);
    }

    #[test]
    fn the_client_shadow_casters_follow_the_tileart_flags() {
        use udd_assets::tilemeta::TileMetaItemVisualKind;
        use uocf::enhanced::tileart::TaeFlag;
        let casts = |flags: u64| client_shadow_flags(Some(&item_tile_with_flags(flags, TileMetaItemVisualKind::RegularArt)));
        assert_eq!(casts(0), CLIENT_SHADOW_FLAG_CASTS);
        assert_eq!(casts(TaeFlag::Foliage.bits()), CLIENT_SHADOW_FLAG_CASTS);
        assert_eq!(casts(TaeFlag::Wall.bits()), CLIENT_SHADOW_FLAG_CASTS | CLIENT_SHADOW_FLAG_WALL);
        for excluded in [TaeFlag::Surface, TaeFlag::Roof, TaeFlag::Rotated, TaeFlag::NoShadow] {
            assert_eq!(casts(excluded.bits() | TaeFlag::Wall.bits()), 0);
        }
        // Bit 14 is the classic ArticleA in our tilemeta, not KR's Rotated: it still casts.
        assert_eq!(casts(TaeFlag::ArticleA.bits()), CLIENT_SHADOW_FLAG_CASTS);
        assert_eq!(client_shadow_flags(None), 0);
    }

    fn texture_ref_with_role(
        texture_id: u32,
        role: udd_assets::tilemeta::EcMaterialStableRole,
        flags: u8,
    ) -> udd_assets::tilemeta::TileMetaItemTextureRef {
        udd_assets::tilemeta::TileMetaItemTextureRef {
            texture_id,
            texture_type: udd_assets::tilemeta::EcMaterialLogicalFamily::WorldArt as u8,
            stable_role: role as u8,
            flags,
            ..udd_assets::tilemeta::TileMetaItemTextureRef::zeroed()
        }
    }

    fn test_surface_like_resolution() -> SurfaceLikeTexLandEcResolution {
        SurfaceLikeTexLandEcResolution {
            runtime_slot_id: 42,
            texture_repetition: 1.0,
            liquid_payload: None,
            kingdom_reborn: false,
        }
    }

    #[test]
    fn surface_like_resolution_cache_stores_hits_and_misses() {
        let mut cache = StaticSurfaceLikeResolutionCache::default();
        let hit_key = StaticSurfaceLikeResolutionCacheKey {
            art_source: static_surface_like_resolution_art_source_tag(ClientTextureSource::Ec),
            tile_id: 7,
        };
        let miss_key = StaticSurfaceLikeResolutionCacheKey {
            art_source: static_surface_like_resolution_art_source_tag(ClientTextureSource::Ec),
            tile_id: 8,
        };
        let resolution = test_surface_like_resolution();
        let mut hit_resolves = 0;
        let mut miss_resolves = 0;

        assert_eq!(
            cache.get_or_insert_with(hit_key, || {
                hit_resolves += 1;
                Some(resolution)
            }),
            Some(resolution)
        );
        assert_eq!(cache.get_or_insert_with(hit_key, || None), Some(resolution));
        assert_eq!(hit_resolves, 1);

        assert_eq!(
            cache.get_or_insert_with(miss_key, || {
                miss_resolves += 1;
                None
            }),
            None
        );
        assert_eq!(
            cache.get_or_insert_with(miss_key, || Some(resolution)),
            None
        );
        assert_eq!(miss_resolves, 1);
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn classic_billboard_offsets_use_the_calibrated_pixel_scale() {
        let bounds = resolve_static_billboard_bounds(1.0, 11, 7, 44.0, 88.0);

        approx_eq(bounds.local_min_x, 11.0 * CC_WORLD_XZ_PER_PIXEL);
        approx_eq(bounds.local_max_x, (11.0 + 44.0) * CC_WORLD_XZ_PER_PIXEL);
        approx_eq(bounds.local_min_y, -(7.0 * CC_WORLD_Y_PER_PIXEL));
        approx_eq(bounds.local_max_y, (88.0 - 7.0) * CC_WORLD_Y_PER_PIXEL);
    }

    #[test]
    fn upright_art_projects_square_pixels_and_four_pixels_per_z_unit() {
        let vertical_projection = (2.0f32 / 3.0).sqrt()
            * crate::render::view::camera::ORTHO_WIDTH_SCALE_FACTOR;
        for ratio in [1.0, 2.0 / 3.0, 0.8 / 1.5, 1.2 / 1.5] {
            approx_eq(static_world_y_per_pixel(ratio) * vertical_projection,
                static_world_xz_per_pixel(ratio));
        }
        approx_eq(UO_Z_TO_WORLD_SCALE / CC_WORLD_Y_PER_PIXEL, 4.0);
    }

    #[test]
    fn enhanced_billboard_bounds_normalize_to_classic_world_footprint() {
        let cc_bounds = resolve_static_billboard_bounds(1.0, 0, 0, 44.0, 44.0);
        let ec_bounds = resolve_static_billboard_bounds(2.0 / 3.0, 0, 0, 66.0, 66.0);

        approx_eq(
            ec_bounds.local_max_x - ec_bounds.local_min_x,
            cc_bounds.local_max_x - cc_bounds.local_min_x,
        );
        approx_eq(
            ec_bounds.local_max_y - ec_bounds.local_min_y,
            cc_bounds.local_max_y - cc_bounds.local_min_y,
        );
    }

    #[test]
    fn enhanced_billboard_offsets_use_enhanced_pixel_ratio() {
        let bounds = resolve_static_billboard_bounds(2.0 / 3.0, 66, 33, 66.0, 66.0);

        approx_eq(bounds.local_min_x, ISO_TILE_SCREEN_DIAGONAL_WORLD_UNITS);
        approx_eq(bounds.local_min_y, -(22.0 * CC_WORLD_Y_PER_PIXEL));
    }

    /// The clients' WorldArt rule (UOSA 0x00459b00/0x004598d0, UOKR 0x00442430/0x004422b0), in Classic pixels from the
    /// tile's south vertex: the sprite's left edge at `-22 + x_off * s / 1.5`, its bottom at `y_off * s / 1.5`. A
    /// Classic sprite stands centred on the south vertex. Measured over 7015 scale-1 items, the two silhouettes then
    /// coincide within a pixel (docs/agent_notes/ec_sprite_descriptor_geometry.md).
    #[test]
    fn enhanced_sprites_stand_where_the_clients_place_world_art() {
        // Pixel quantities tens of pixels large carry a few ulps of f32 error.
        const PIXEL_EPSILON: f32 = 1.0e-4;
        let approx_eq = |left: f32, right: f32| assert!((left - right).abs() < PIXEL_EPSILON, "left={left} right={right}");
        let screen_right_pixels = |world_x: f32, world_z: f32| (Vec2::new(world_x, world_z)
            .dot(STATIC_BILLBOARD_RIGHT_XZ)) / CC_WORLD_XZ_PER_PIXEL;
        let screen_forward = |world_x: f32, world_z: f32| world_x + world_z;
        let (ec_x, ec_z) = apply_static_world_anchor_translation(0.0, 0.0);
        let (cc_x, cc_z) = apply_cc_static_world_anchor_translation(0.0, 0.0);
        // The Enhanced base point is the west vertex's column on the south vertex's row.
        approx_eq(screen_right_pixels(ec_x, ec_z) - screen_right_pixels(cc_x, cc_z), -CC_TILE_PIXEL_WIDTH / 2.0);
        approx_eq(screen_forward(ec_x, ec_z), screen_forward(cc_x, cc_z));
        // A log wall's KR art (x_off 22, y_off 0, 46 x 104 at scale 1) against a scale-0.8 item's (x_off 7, y_off -24).
        for (scale, x_off, y_off) in [(1.0f32, 22, 0), (0.8, 7, -24)] {
            let ratio = scale / udd_assets::tex_art_ec::LEGACY_PIXEL_UNIT;
            let bounds = resolve_static_billboard_bounds(ratio, x_off, y_off, 46.0, 104.0);
            let left_pixels = screen_right_pixels(ec_x, ec_z) - screen_right_pixels(cc_x, cc_z)
                + bounds.local_min_x / CC_WORLD_XZ_PER_PIXEL;
            approx_eq(left_pixels, -CC_TILE_PIXEL_WIDTH / 2.0 + x_off as f32 * ratio);
            approx_eq(-bounds.local_min_y / CC_WORLD_Y_PER_PIXEL, y_off as f32 * ratio);
        }
    }

    #[test]
    fn surface_like_ground_quad_bounds_keep_full_tile_coverage() {
        let bounds = resolve_surface_like_ground_quad_bounds();

        approx_eq(bounds.local_min_x, 0.0);
        approx_eq(bounds.local_max_x, 1.0);
        approx_eq(bounds.local_min_z, 0.0);
        approx_eq(bounds.local_max_z, 1.0);
    }

    #[test]
    fn surface_like_land_art_keeps_raw_world_anchor() {
        let anchor = surface_like_static_world_anchor(
            StaticVisualKind::TexLandEc {
                resolution: test_surface_like_resolution(),
            },
            10.0,
            20.0,
        );

        approx_eq(anchor.0, 10.0);
        approx_eq(anchor.1, 20.0);
    }

    #[test]
    fn dry_cc_picking_and_rendering_require_all_four_resident_level_corners() {
        use crate::render::assets::tile_atlas::{AtlasParams, Rg16u};
        let mut tile = item_tile_with_flags(TILE_FLAG_BACKGROUND | TILE_FLAG_SURFACE,
            udd_assets::tilemeta::TileMetaItemVisualKind::RegularArt);
        tile.height = 0;
        let mut atlas = TileAtlas::new(AtlasParams { page_texels: UVec2::splat(2),
            max_layers: 1, world_pages_x: 1, ..Default::default() }, 1);
        let flat = |tile: &_, atlas: &_| cc_static_uses_flat_geometry(Some(tile), 44.0, 44.0, 0.0, 0.0, -7, atlas);
        assert!(!flat(&tile, &atlas));
        let (layer, _) = atlas.ensure_layer_for_page(IVec2::ZERO);
        atlas.cpu_mirror[layer as usize] = Some(vec![Rg16u::pack(3, -7, 2, false, 0); 4]);
        assert!(flat(&tile, &atlas));
        atlas.cpu_mirror[layer as usize].as_mut().unwrap()[3] = Rg16u::pack(3, -6, 2, false, 0);
        assert!(!flat(&tile, &atlas));
        atlas.cpu_mirror[layer as usize].as_mut().unwrap()[3] = Rg16u::pack(3, -7, 3, false, 0);
        assert!(!flat(&tile, &atlas));
        tile.flags |= TILE_FLAG_WET;
        assert!(flat(&tile, &atlas));
    }

    /// A floor buried under its cell's land is covered only by land the renderer draws: not by land over the z-view's
    /// cut, nor by NoDraw land, whose fragments are discarded.
    #[test]
    fn only_drawn_land_covers_a_buried_floor() {
        use crate::world::caves::CAVE_MIN_BURY_DEPTH;
        use crate::render::assets::tile_atlas::{AtlasParams, Rg16u, LAND_SOURCE_CC_ATLAS,
            LAND_SOURCE_NODRAW, LAND_NODRAW_ID};
        use crate::world::z_view::NO_Z_VIEW_LIMIT;
        use uocf::enhanced::tileart::TaeFlag;
        const DRAWN_LAND_ID: u16 = 3;
        let floor = TaeFlag::Surface.bits();
        let land_z = CAVE_MIN_BURY_DEPTH;
        let mut atlas = TileAtlas::new(AtlasParams { page_texels: UVec2::splat(2),
            max_layers: 1, world_pages_x: 1, ..Default::default() }, 1);
        let (layer, _) = atlas.ensure_layer_for_page(IVec2::ZERO);
        let drawn = Rg16u::pack(DRAWN_LAND_ID, land_z as i16, LAND_SOURCE_CC_ATLAS as u16, false, 0);
        let nodraw = Rg16u::pack(LAND_NODRAW_ID as u16, land_z as i16, LAND_SOURCE_NODRAW as u16, false, 0);
        atlas.cpu_mirror[layer as usize] = Some(vec![drawn, nodraw, drawn, drawn]);
        // Hidden at assembly, the z-view's cut leaving the land over `max_ground_z` out (`StaticCut::hides`).
        let buried = |atlas: &TileAtlas, max_ground_z: i32, x: i32| {
            let covering = covering_land_z(Some(land_z), atlas, x, 0);
            let buried_by_land_z = covering.filter(|_| is_buried_floor(floor, 0, 0, || covering));
            StaticCut { buried_by_land_z, ..Default::default() }.hides(&ZViewCut { max_ground_z, ..ZViewCut::NONE })
        };
        assert!(buried(&atlas, NO_Z_VIEW_LIMIT, 0));
        assert!(!buried(&atlas, NO_Z_VIEW_LIMIT, 1));
        assert!(!buried(&atlas, land_z - 1, 0));
        // A cell the atlas does not hold yet is taken as drawn; the chunk is built again once it does
        // (`StaticChunkCacheConfig::land_metadata_revision`).
        assert!(buried(&TileAtlas::new(AtlasParams::default(), 1), NO_Z_VIEW_LIMIT, 1));
    }

    /// A tile of Classic liquid lies on the Enhanced or Kingdom Reborn liquid land of its cell when that is at its
    /// height; not on dry land, nor on Classic water, which it matches. The chunk is built again when that land
    /// changes.
    #[test]
    fn a_tile_of_classic_liquid_lies_on_the_liquid_land_at_its_height() {
        use crate::render::assets::tile_atlas::{AtlasParams, LAND_SOURCE_CC_ATLAS, LAND_SOURCE_EC_ATLAS, Rg16u};
        const LAND_ID: u16 = 3;
        const LAND_Z: i16 = -7;
        let land = |source: u32, classic_wet, flags| Rg16u::pack(LAND_ID, LAND_Z, source as u16, classic_wet, flags);
        let mut atlas = TileAtlas::new(AtlasParams { page_texels: UVec2::splat(2),
            max_layers: 1, world_pages_x: 1, ..Default::default() }, 1);
        let (layer, _) = atlas.ensure_layer_for_page(IVec2::ZERO);
        let liquid = land(LAND_SOURCE_EC_ATLAS, false, TERRAIN_SHADER_FLAG_REVIEWED_LIQUID);
        atlas.cpu_mirror[layer as usize] = Some(vec![liquid, land(LAND_SOURCE_EC_ATLAS, false, 0),
            land(LAND_SOURCE_CC_ATLAS, true, 0), liquid]);
        let resources = StaticCollectResources { tex_art_cc: None, tex_art_ec: None, tex_land_ec: None, tilemeta: None,
            tex_aux_ec: None, static_lights: &Default::default(), land: &atlas, terrain: None, caves: None,
            player_cave: None, kingdom_reborn: None, effect_items: None };
        let mut build = StaticChunkBuildState::default();
        let mut lies_on = |x: f32, y: f32, z: i16| {
            let tile = StaticRenderTile { graphic: 0x3213, world_x: x, world_z: y, z, hue: 0 };
            lies_on_drawn_liquid(tile, std::iter::once(tile), frame_config(ClientTextureSource::Ec), resources,
                &mut Default::default(), &mut build)
        };
        let reach = DRAWN_LIQUID_REACH_Z as i16;
        assert!(lies_on(0.0, 0.0, LAND_Z) && lies_on(0.0, 0.0, LAND_Z + reach) && lies_on(0.0, 0.0, LAND_Z - reach));
        assert!(!lies_on(0.0, 0.0, LAND_Z + reach + 1) && !lies_on(0.0, 0.0, LAND_Z - reach - 1));
        assert!(!lies_on(1.0, 0.0, LAND_Z), "dry land");
        assert!(!lies_on(0.0, 1.0, LAND_Z), "Classic water");
        assert_eq!(build.land_cells, Some(AtlasCells::new(UVec2::ZERO, UVec2::ONE)));
    }

    /// Over Kingdom Reborn land the pictures painted for Enhanced liquid, the falls and the bursts, are darkened to its
    /// own; the bubbles, as the client has them, are not.
    #[test]
    fn stand_ins_painted_for_enhanced_liquid_match_that_of_kingdom_reborn_land() {
        const UNLIT: [f32; 3] = [1.0; 3];
        const LAST_FRAME: u16 = 3;
        let light = |graphic, land_style| stand_in_light(Some(StaticVisualKind::EffectStandIn { slot: 0 }), land_style,
            graphic);
        let over_kr = |graphic| light(graphic, StaticLandStyle::KingdomReborn);
        for (fall, burst) in [(0x34F3, 0x352D), (0x1A4C, 0x1A71)] {
            assert_ne!(over_kr(fall), UNLIT, "{fall:#x}");
            assert_eq!((over_kr(burst), over_kr(burst + LAST_FRAME)), (over_kr(fall), over_kr(fall)), "{burst:#x}");
            assert_eq!(light(fall, StaticLandStyle::Enhanced), UNLIT, "{fall:#x}");
        }
        for bubbles in [0x1A75, 0x322C, 0x3459] {
            assert_eq!(over_kr(bubbles), UNLIT, "{bubbles:#x}");
        }
    }

    const RIPPLES: u16 = 0x3213;
    const LOW_CREST: u16 = 0x34ED;
    const CREST: u16 = 0x34F3;
    const WALL: u16 = 0x34F9;
    const FOOT: u16 = 0x34FF;
    const STIRRED: u16 = 0x3505;
    const CREST_FACING_Y: u16 = 0x350B;
    const FOOT_FACING_Y: u16 = 0x351D;
    const STIRRED_FACING_Y: u16 = 0x3523;
    const LAVA_FOOT: u16 = 0x1A3B;
    const LAVA_FOOT_FACING_Y: u16 = 0x1A69;
    /// Its picture is a whole tile of water.
    const WHIRLPOOL: u16 = 0x34B5;
    /// The items the tests of the stand-ins and of the effects place.
    const EFFECT_ITEMS: [u16; 12] = [LAVA_FOOT, LAVA_FOOT_FACING_Y, RIPPLES, WHIRLPOOL, LOW_CREST, CREST, WALL, FOOT,
        STIRRED, CREST_FACING_Y, FOOT_FACING_Y, STIRRED_FACING_Y];
    const CREST_HEIGHT: i8 = 10;
    /// A piece of lava painted with a shore.
    const LAVA_SHORE: u16 = 0x1330;
    /// The wall of a basin and its height.
    const BASIN_WALL: u16 = 0x01E9;
    const BASIN_WALL_HEIGHT: i8 = 3;

    fn still_liquid_of(item: u16) -> u16 {
        liquid_under_effect(item).expect("it is seen through").0
    }

    /// The packages of `EFFECT_ITEMS` and of the still liquids under them.
    fn stand_in_packages() -> StaticBuildShared {
        const SIZE: [u16; 2] = [44, 44];
        let mut sprites = EFFECT_ITEMS.map(|item| (item, udd_assets::tex_art_ec::BLANK_WORLD_ART_TEXTURE, [8, 8]))
            .to_vec();
        sprites.extend([RIPPLES, FOOT, LAVA_FOOT].map(still_liquid_of).map(|item| (item, item.into(), SIZE)));
        let art = enhanced_art_package(&sprites, &EFFECT_ITEMS.map(|item| (item, SIZE, [0; 2])));
        let classic_art = classic_art_package(&sprites.iter().map(|&(item, ..)| (item, SIZE)).collect::<Vec<_>>());
        let height = |tile_id: u32| match tile_id as u16 {
            BASIN_WALL => BASIN_WALL_HEIGHT,
            LOW_CREST | CREST_FACING_Y => LOW_TOP_HEIGHT_Z as i8,
            CREST => CREST_HEIGHT,
            _ => 0,
        };
        let wall = uocf::enhanced::tileart::TaeFlag::Wall.bits();
        let flags = |tile_id: u32| if tile_id == u32::from(BASIN_WALL) { wall } else { 0 };
        let items = (0..=u32::from(STIRRED_FACING_Y)).map(|tile_id| udd_assets::tilemeta::TileMetaItemTile {
            tile_id, height: height(tile_id), flags: flags(tile_id), ..Zeroable::zeroed() }).collect::<Vec<_>>();
        let tilemeta = animated_tilemeta_package(&items, None, &Default::default(), &EFFECT_ITEMS);
        let pages = ArtPageGeometry { page_sizes: [UVec2::splat(TEST_PAGE_SIZE); 2] };
        StaticBuildShared { tex_art_cc: Some(classic_art), tex_art_ec: Some(art), tex_land_ec: None,
            tilemeta: Some(TileMetaPackageRes::new(Arc::new(tilemeta)).unwrap()), tex_aux_ec: None,
            kingdom_reborn: None, static_lights: Default::default(), terrain: None, caves: None, player_cave: None,
            effect_items: None, art_pages: (pages, pages) }
    }

    /// The effects of `graphics`, each of one part.
    fn effects_of(graphics: &[u16]) -> Arc<EffectItems> {
        let part = crate::render::effects::items::ItemPart { variant: 0, offset: Vec2::ZERO };
        Arc::new(EffectItems::of(graphics.iter().map(|&graphic| (graphic, vec![part]))))
    }

    /// An item that an effect shows gives up its painted stand-in for an effect that draws something lasting, and only
    /// for that: not in dot mode, nor where frames show beside the effects.
    #[test]
    fn an_item_keeps_its_picture_unless_its_effect_lasts() {
        let shared = StaticBuildShared { effect_items: Some(effects_of(&[CREST])), ..stand_in_packages() };
        let land = LandSnapshot::new(&TileAtlas::new(Default::default(), 0), AtlasCells::new(UVec2::ZERO, UVec2::ZERO));
        let frame = frame_config(ClientTextureSource::Ec);
        let shown = |graphic, hue, frame, shared: &StaticBuildShared| {
            let tile = StaticRenderTile { graphic, world_x: 21.0, world_z: 34.0, z: 5, hue };
            let kind = collected_visual_kind(frame, tile, shared_resources(shared, &land), &mut Default::default());
            matches!(kind, Some(StaticVisualKind::EffectStandIn { .. }))
        };
        assert!(!shown(CREST, 0, frame, &shared));
        assert!(shown(WALL, 0, frame, &shared), "its effect draws nothing that lasts");
        let both = StaticCollectFrameConfig { effect_display: EffectDisplay::Both, ..frame };
        assert!(shown(CREST, 0, both, &shared), "under its effect");
        let frames = StaticCollectFrameConfig { effect_display: EffectDisplay::Frames, ..frame };
        assert!(shown(CREST, 0, frames, &stand_in_packages()), "as in dot mode");
    }

    /// The effect of a static is there when the static is: under the z-view's cut, by the caves and by its tile flags;
    /// but it plays also over the drawn liquid that its item is left out for.
    #[test]
    fn an_anchor_goes_with_its_static() {
        use crate::render::assets::tile_atlas::{AtlasParams, LAND_SOURCE_EC_ATLAS, Rg16u};
        use uocf::enhanced::tileart::TaeFlag;
        const LAMP: u16 = 1;
        const NODRAW: u16 = 2;
        const HOVER_OVER: u16 = 3;
        const SWAMP: u16 = 4;
        const Z: i16 = 5;
        const CELL: [u16; 2] = [3, 4];
        const LAND_ID: u16 = 3;
        const CAVE_FLOOR_Z: i32 = -40;
        struct NoLand;
        impl crate::world::caves::CaveCells for NoLand {
            fn land_z(&self, _: i32, _: i32) -> Option<i32> { None }
            fn surface_tops(&self, _: i32, _: i32) -> &[i32] { &[] }
        }
        let sprites = [LAMP, NODRAW, HOVER_OVER, SWAMP].map(|item| (item, item.into(), [44, 44]));
        let items = [0, 0, TaeFlag::NoDraw.bits(), TaeFlag::HoverOver.bits(), TILE_FLAG_WET | EC_CAMERA_QUAD_FLAG];
        let items = (0..).zip(items).map(|(tile_id, flags)| udd_assets::tilemeta::TileMetaItemTile { tile_id, flags,
            ..Zeroable::zeroed() }).collect::<Vec<_>>();
        let pages = ArtPageGeometry { page_sizes: [UVec2::splat(TEST_PAGE_SIZE); 2] };
        let mut shared = StaticBuildShared {
            tex_art_cc: Some(classic_art_package(&sprites.map(|(item, _, size)| (item, size)))),
            tex_art_ec: Some(enhanced_art_package(&sprites, &[])), tex_land_ec: None,
            tilemeta: Some(TileMetaPackageRes::new(Arc::new(tilemeta_package(&items, None))).unwrap()),
            tex_aux_ec: None, kingdom_reborn: None, static_lights: Default::default(), terrain: None, caves: None,
            player_cave: None, effect_items: Some(effects_of(&[LAMP, NODRAW, HOVER_OVER, SWAMP])),
            art_pages: (pages, pages) };
        let mut atlas = TileAtlas::new(AtlasParams { page_texels: UVec2::splat(CHUNK_CELLS_DIM), max_layers: 1,
            world_pages_x: 1, ..Default::default() }, 1);
        let (layer, _) = atlas.ensure_layer_for_page(IVec2::ZERO);
        let liquid = Rg16u::pack(LAND_ID, Z, LAND_SOURCE_EC_ATLAS as u16, false, TERRAIN_SHADER_FLAG_REVIEWED_LIQUID);
        atlas.cpu_mirror[layer as usize] = Some(vec![liquid; (CHUNK_CELLS_DIM * CHUNK_CELLS_DIM) as usize]);
        let land = LandSnapshot::new(&atlas, AtlasCells::new(UVec2::ZERO, UVec2::splat(CHUNK_CELLS_DIM - 1)));
        let chunk = |graphic, shared: &StaticBuildShared| {
            let key = StaticChunkBatchKey { map_id: 0, gx: 0, gy: 0, scale: 1 };
            let tile = uocf::classic::statics::StaticTile { graphic, x_offset: CELL[0] as u8, y_offset: CELL[1] as u8,
                z: Z, hue: 0 };
            build_static_chunk(key, frame_config(ClientTextureSource::Ec), shared, &land, &[], PackageLand::default(),
                &mut crate::world::statics::tests::store_of_statics(&[tile]), &mut Default::default())
        };

        let lamp = chunk(LAMP, &shared);
        let [(anchor, cut)] = lamp.effect_anchors[..] else { panic!("one effect") };
        assert_eq!((anchor.graphic, anchor.cell, lamp.pick_tiles.len()), (LAMP, CELL, 1));
        assert_eq!(anchor.base_world_y, f32::from(Z) * UO_Z_TO_WORLD_SCALE);
        let [sprite] = lamp.sprite_instances[..] else { panic!("one sprite") };
        assert_eq!((anchor.depth_anchor, anchor.priority_z), ([sprite.tile_x, sprite.tile_y], sprite.priority_z_units));
        for max_z in [i32::from(Z), i32::from(Z) + 1] {
            let view = ZViewCut { max_z, ..ZViewCut::NONE };
            assert_eq!(cut.hides(&view), lamp.cuts[0].hides(&view));
            assert_eq!(cut.hides(&view), max_z == i32::from(Z));
        }

        for left_out in [NODRAW, HOVER_OVER] {
            assert!(chunk(left_out, &shared).effect_anchors.is_empty(), "{left_out}");
        }
        let swamp = chunk(SWAMP, &shared);
        assert_eq!((swamp.effect_anchors.len(), swamp.pick_tiles.len()), (1, 0), "over liquid land");
        let floor = HashMap::from([((CELL[0].into(), CELL[1].into()), CAVE_FLOOR_Z)]);
        shared.caves = Some(Arc::new(CaveMap::new(&floor, &NoLand)));
        let hidden = chunk(LAMP, &shared);
        assert_eq!((hidden.effect_anchors.len(), hidden.pick_tiles.len()), (0, 0), "over a cave");
    }

    /// The piece of a fall lies over the cliff of its own cell, and a foot just under its liquid on that liquid. An
    /// item over its land and one wholly under it keep their own places, land that rises little toward the viewer
    /// stays under the effect, and a foot behind the slope of its cell plays none.
    #[test]
    fn an_effect_lies_over_the_slope_of_its_cell() {
        use crate::render::assets::tile_atlas::{LAND_SOURCE_EC_ATLAS, Rg16u};
        const LAND_ID: u16 = 3;
        const TORCH: u16 = 0x0A07;
        /// The cell the item stands on.
        const CELL: UVec2 = UVec2::ONE;
        /// The z of that cell and of those east, south and south-east of it, that of all others, and whether they are
        /// liquid.
        #[derive(Debug)]
        struct Land([[i16; 2]; 2], i16, bool);
        impl LandCells for Land {
            fn read_cell(&self, x: u32, y: u32) -> Option<Rg16u> {
                let corner = UVec2::new(x, y).checked_sub(CELL).filter(|corner| corner.max_element() <= 1);
                let z = corner.map_or(self.1, |corner| self.0[corner.y as usize][corner.x as usize]);
                let liquid = if self.2 { TERRAIN_SHADER_FLAG_REVIEWED_LIQUID } else { 0 };
                Some(Rg16u::pack(LAND_ID, z, LAND_SOURCE_EC_ATLAS as u16, false, liquid))
            }
        }
        const CLIFF: Land = Land([[40, 40], [-5, -5]], -5, false);
        const CLIFF_PRIORITY_Z: f32 = 15.0;
        const LEVEL: Land = Land([[40, 40], [40, 40]], 40, false);
        const LEVEL_PRIORITY_Z: f32 = 38.0;
        const POOL: Land = Land([[40, 40], [40, 40]], 40, true);
        const RISING_POOL: Land = Land([[40, 40], [40, 40 + CELL_BEHIND_RISE_Z]], 40, true);
        const LOWEST_FOOT_Z: i16 = 40 - SUNK_FOOT_Z as i16;
        const LOW_BANK: Land = Land([[40, 40], [40, 40 + MOBILE_GROUND_REACH_Z as i16]], 40, false);
        const HIGH_BANK: Land = Land([[40, 40], [40, 41 + MOBILE_GROUND_REACH_Z as i16]], 40, false);
        const BETWEEN_CLIFFS: Land = Land([[-5, -5], [-5, -5]], 40, false);
        const BETWEEN_PLATEAUS: Land = Land([[-5, 40], [40, -5]], 40, false);
        let shared = stand_in_packages();
        let place = |graphic, z, land: &Land| {
            let tile = StaticRenderTile { graphic, world_x: CELL.x as f32, world_z: CELL.y as f32, z, hue: 0 };
            let mut build = StaticChunkBuildState::default();
            (effect_place(tile, None, shared_resources(&shared, land), &mut build), build.land_cells)
        };
        for (graphic, land, z, expected) in [
            (WALL, CLIFF, -5, Some((CLIFF_PRIORITY_Z, -5))),
            (WALL, CLIFF, 14, Some((CLIFF_PRIORITY_Z, 14))),
            (WALL, CLIFF, 30, Some((30.0, 30))),
            (WALL, CLIFF, -6, Some((-6.0, -6))),
            (WALL, LEVEL, 39, Some((39.0, 39))),
            (WALL, LEVEL, 40, Some((40.0, 40))),
            (WALL, LOW_BANK, 40, Some((40.0, 40 + MOBILE_GROUND_REACH_Z))),
            (WALL, HIGH_BANK, 40, Some((40.0, 40))),
            (FOOT, LEVEL, 39, Some((39.0, 39))),
            (FOOT, POOL, 39, Some((39.0, 40))),
            (FOOT, POOL, LOWEST_FOOT_Z, Some((LEVEL_PRIORITY_Z, 40))),
            (FOOT, POOL, LOWEST_FOOT_Z - 1, Some((f32::from(LOWEST_FOOT_Z - 1), i32::from(LOWEST_FOOT_Z - 1)))),
            (FOOT, RISING_POOL, 40, None),
            (WALL, RISING_POOL, 40, Some((40.0, 40))),
            (WALL, BETWEEN_CLIFFS, -5, Some((LEVEL_PRIORITY_Z, -5))),
            (WALL, BETWEEN_PLATEAUS, -5, Some((-5.0, -5))),
            (TORCH, BETWEEN_CLIFFS, -5, Some((-5.0, -5))),
        ] {
            assert_eq!(place(graphic, z, &land).0, expected, "{graphic:#x} at {z} on {land:?}");
        }
        let (_, read) = place(TORCH, -5, &BETWEEN_CLIFFS);
        assert_eq!(read, Some(AtlasCells::new(CELL, CELL + UVec2::ONE)));
        let (_, read) = place(WALL, -5, &BETWEEN_CLIFFS);
        assert_eq!(read, Some(AtlasCells::new(UVec2::ZERO, CELL + UVec2::splat(2))));
    }

    /// The items play their effects in Enhanced art alone, and not with `EffectDisplay::Frames`.
    #[test]
    fn classic_art_draws_no_effects() {
        let mut settings = crate::settings::bundled_settings().world_rendering;
        let mut plays = |present: bool, source, display, loaded: bool| {
            let effects = effects_of(&[CREST]);
            let ready = || loaded.then(|| effects.clone());
            settings.effect_display = display;
            played_effects(present.then_some(&effects), settings.effect_style(source).display, ready).is_some()
        };
        let enhanced = Some(ClientTextureSource::Ec);
        for display in [EffectDisplay::Particles, EffectDisplay::Both] {
            assert!(!plays(false, enhanced, display, false), "not loaded yet");
            assert!(plays(false, enhanced, display, true));
            assert!(plays(true, enhanced, display, false), "the pass is not ready for a moment");
        }
        for present in [false, true] {
            assert!(!plays(present, enhanced, EffectDisplay::Frames, true));
            assert!(!plays(present, Some(ClientTextureSource::Cc), EffectDisplay::Both, true));
            assert!(!plays(present, None, EffectDisplay::Both, true));
        }
    }

    /// The chunk of the placed `tiles` (graphic, cell, z), each its own object (`owner_of`), over `land` and the
    /// statics of `store`.
    fn chunk_of_placed(tiles: &[(u16, [u16; 2], i16)], source: ClientTextureSource, effect_display: EffectDisplay,
        shared: &StaticBuildShared, land: &LandSnapshot, store: &mut LazyStaticsStore) -> CachedStaticChunk {
        let frame = StaticCollectFrameConfig { effect_display, ..frame_config(source) };
        chunk_of_placed_in(tiles, frame, shared, land, store)
    }

    fn chunk_of_placed_in(tiles: &[(u16, [u16; 2], i16)], frame: StaticCollectFrameConfig, shared: &StaticBuildShared,
        land: &LandSnapshot, store: &mut LazyStaticsStore) -> CachedStaticChunk {
        let key = StaticChunkBatchKey { map_id: 0, gx: 0, gy: 0, scale: 1 };
        let placed: Vec<_> = tiles.iter().enumerate().map(|(index, &(graphic, [x, y], z))|
            PlacedTile { owner: owner_of(index), x, y, z, graphic, hue: 0, part: None }).collect();
        build_static_chunk(key, frame, shared, land, &placed, PackageLand::default(), store, &mut Default::default())
    }

    fn owner_of(index: usize) -> PlacedId {
        PlacedId::new(index as u64 + 1).unwrap()
    }

    /// Under a picture that stands in for an effect and is seen through, and under the effect itself, still liquid is
    /// drawn where the style draws none on the cell, and is picked as that item; not under an item that shows neither,
    /// nor in Classic art. Liquid land near other land has some of that land in it. The foot of a fall and stirred
    /// water with no fall behind it have none where the way ahead is open and dry, nor has the foot of a lava fall
    /// before a rise; just under liquid land a foot is not drawn. Under the effect of a foot there is none over the
    /// next step of the fall, and under that of a top there is the pool it falls into.
    #[test]
    fn still_liquid_lies_under_what_is_seen_through_where_none_is_drawn() {
        use crate::render::assets::tile_atlas::{AtlasParams, LAND_SOURCE_EC_ATLAS, Rg16u};
        use uocf::classic::maps::statics::StaticTile;
        const LAND_ID: u16 = 3;
        const PAGE_CELLS: u32 = 64;
        /// The land is dry between these columns.
        const DRY_XS: std::ops::Range<u16> = 14..28;
        /// The land falls between this row and the next, by `FALL_Z`.
        const FALL_Y: u16 = 40;
        const FALL_Z: i16 = 6;
        /// Between this row and the next it rises, so that it faces away from the viewer.
        const RISE_Y: u16 = 50;
        let shared = stand_in_packages();
        let with_effects = StaticBuildShared { effect_items: Some(effects_of(&EFFECT_ITEMS)), ..stand_in_packages() };
        let mut atlas = TileAtlas::new(AtlasParams { page_texels: UVec2::splat(PAGE_CELLS), max_layers: 1,
            world_pages_x: 1, ..Default::default() }, 1);
        let (layer, _) = atlas.ensure_layer_for_page(IVec2::ZERO);
        atlas.cpu_mirror[layer as usize] = Some((0..PAGE_CELLS * PAGE_CELLS).map(|cell| {
            let is_dry = DRY_XS.contains(&((cell % PAGE_CELLS) as u16));
            let flags = if is_dry { 0 } else { TERRAIN_SHADER_FLAG_REVIEWED_LIQUID };
            let z = match cell / PAGE_CELLS {
                y if y > RISE_Y.into() => CELL_BEHIND_RISE_Z - FALL_Z,
                y if y > FALL_Y.into() => -FALL_Z,
                _ => 0,
            };
            Rg16u::pack(LAND_ID, z, LAND_SOURCE_EC_ATLAS as u16, false, flags)
        }).collect());
        let land = LandSnapshot::new(&atlas, AtlasCells::new(UVec2::ZERO, UVec2::splat(PAGE_CELLS - 1)));
        // Crests of the map, just outside a block at both its ends.
        const BLOCK_START: u16 = 16;
        const BLOCK_END: u16 = BLOCK_START + MAP_STORAGE_BLOCK_TILE_DIM as u16 - 1;
        const CREST_Y: u16 = 18;
        let mut store = crate::world::statics::tests::store_of_statics(&[BLOCK_START - 1, BLOCK_END + 1].map(|x|
            StaticTile { graphic: CREST, x_offset: x as u8, y_offset: CREST_Y as u8, z: -10, hue: 0 }));
        // The items drawn for the first of the placed `tiles`, each with the item it is picked as.
        let mut drawn = |tiles: &[(u16, [u16; 2], i16)], source, effect_display, shared: &StaticBuildShared| {
            let chunk = chunk_of_placed(tiles, source, effect_display, shared, &land, &mut store);
            chunk.sprite_instances.iter().zip(&chunk.sprite_pick_indices)
                .map(|(instance, &index)| (instance.material_item_id, &chunk.pick_tiles[index]))
                .filter(|(_, pick)| pick.owner == Some(owner_of(0)))
                .map(|(item, pick)| (item, pick.tile.graphic)).collect::<Vec<_>>()
        };
        let pool = |item: u16| [still_liquid_of(item), item].map(|drawn| (u32::from(drawn), item)).to_vec();
        const Y: u16 = 9;
        let near_dry_x = DRY_XS.start - LAND_BLEND_REACH.x as u16;
        let [amid_liquid, near_dry_land, on_dry_land] = [9, near_dry_x, 25].map(|x| [x, Y]);
        let dry_ripples = [(RIPPLES, on_dry_land, 0)];
        assert_eq!(drawn(&dry_ripples, ClientTextureSource::Ec, EffectDisplay::Particles, &shared).len(), 1);
        assert_eq!(drawn(&dry_ripples, ClientTextureSource::Cc, EffectDisplay::Frames, &shared).len(), 1);

        const X: u16 = 20;
        for (tiles, has_liquid, place) in [
            (&[(RIPPLES, on_dry_land, 0)][..], true, "on dry land"),
            (&[(RIPPLES, amid_liquid, 0)], false, "on liquid land"),
            (&[(RIPPLES, near_dry_land, 0)], false, "on liquid land near other land"),
            (&[(STIRRED, amid_liquid, 0)], false, "on liquid land"),
            (&[(STIRRED, near_dry_land, 0)], true, "on liquid land near other land"),
            (&[(FOOT, near_dry_land, 0)], true, "on liquid land near other land"),
            (&[(STIRRED, [X, Y], 0)], false, "alone"),
            (&[(STIRRED, [X, Y], 0), (FOOT, [X - 1, Y], 0)], true, "before a foot"),
            (&[(STIRRED, [X, Y], 2), (CREST, [X - 1, Y], 0)], true, "before a crest"),
            (&[(STIRRED, [X, Y], 9), (WALL, [X - 1, Y], 0)], false, "high before a wall"),
            (&[(STIRRED, [X, Y], 0), (BASIN_WALL, [X + 1, Y], 0)], true, "before the wall of a basin"),
            (&[(STIRRED, [BLOCK_START, CREST_Y], -10)], true, "before a crest in another block"),
            (&[(FOOT, [X, Y], 0)], false, "alone"),
            (&[(FOOT, [X, Y], 0), (FOOT, [X, Y + 1], 0)], false, "in a row of feet"),
            (&[(FOOT, [X, Y], 0), (CREST, [X - 1, Y], 0)], false, "before its own crest"),
            (&[(FOOT, [DRY_XS.end - 1, Y], 0)], true, "before liquid land"),
            (&[(FOOT, [X, Y], 0), (STIRRED, [X + 1, Y], 0)], true, "with water ahead"),
            (&[(FOOT, [X, Y], 10), (CREST, [X + 1, Y], 0)], true, "over the next crest"),
            (&[(FOOT, [X, Y], 20), (CREST, [X + 1, Y], 0)], false, "far over a crest"),
            (&[(FOOT, [X, Y], 12), (WALL, [X, Y], 0)], true, "over the next wall in its cell"),
            (&[(FOOT, [X, Y], 5), (CREST, [X, Y], 0)], false, "over a crest in its cell"),
            (&[(FOOT, [X, Y], 0), (BASIN_WALL, [X + 1, Y], 0)], true, "before the wall of a basin"),
            (&[(FOOT, [X, Y], 0), (BASIN_WALL, [X + 1, Y], -i16::from(BASIN_WALL_HEIGHT))], false, "over a wall"),
            (&[(FOOT, [BLOCK_END, Y], 0)], false, "at the end of a block"),
            (&[(FOOT, [BLOCK_END, CREST_Y], 0)], true, "over the next crest, in another block"),
            (&[(FOOT_FACING_Y, [X, Y], 0), (STIRRED_FACING_Y, [X, Y + 1], 0)], true, "facing the other way"),
            (&[(FOOT_FACING_Y, [X, Y], 0), (STIRRED, [X + 1, Y], 0)], false, "facing the other way, beside water"),
            (&[(LAVA_FOOT, [X, Y], 0)], false, "alone"),
            (&[(LAVA_FOOT, near_dry_land, 0)], false, "on liquid land near other land"),
            (&[(LAVA_FOOT, [DRY_XS.end - 1, Y], 0)], true, "before liquid land"),
            (&[(LAVA_FOOT, [X, Y], 0), (LAVA_SHORE, [X + 1, Y], 0)], true, "before a lava shore"),
            (&[(LAVA_FOOT, [X, Y], 2), (LAVA_SHORE, [X + 1, Y], 0)], false, "over a lava shore"),
            (&[(LAVA_FOOT_FACING_Y, [X, Y], 0), (LAVA_SHORE, [X, Y + 1], 0)], true, "facing the other way"),
            // Boulders rise before a foot at map 2, 972,489 and 972,493.
            (&[(LAVA_FOOT, [X, Y], 0), (BASIN_WALL, [X + 1, Y], 0)], false, "before a rise"),
        ] {
            let item = tiles[0].0;
            let expected = if has_liquid { pool(item) } else { vec![(item.into(), item)] };
            // The effects over the pictures change none of them.
            for (display, shared) in [(EffectDisplay::Frames, &shared), (EffectDisplay::Both, &with_effects)] {
                let drawn = drawn(tiles, ClientTextureSource::Ec, display, shared);
                assert_eq!(drawn, expected, "{item:#x} {place}, {display:?}");
            }
        }

        const LOWEST: i16 = -(DRAWN_LIQUID_REACH_Z as i16);
        const HIGHEST: i16 = STIRRED_WATER_HEIGHT_Z as i16;
        let after_near = [near_dry_x + 1, Y];
        for (tiles, has_liquid, place) in [
            (&[(RIPPLES, on_dry_land, 0)][..], true, "on dry land"),
            (&[(RIPPLES, amid_liquid, 0)], false, "on liquid land"),
            (&[(WHIRLPOOL, on_dry_land, 0)], true, "on dry land"),
            (&[(WHIRLPOOL, amid_liquid, 0)], false, "on liquid land"),
            (&[(STIRRED, [X, Y], 0), (FOOT, [X - 1, Y], 0)], true, "before a foot"),
            (&[(FOOT, near_dry_land, 0)], true, "on liquid land near other land"),
            (&[(FOOT, near_dry_land, HIGHEST), (STIRRED, after_near, HIGHEST)], false, "just over liquid land"),
            (&[(FOOT, near_dry_land, HIGHEST + 1), (STIRRED, after_near, HIGHEST + 1)], true, "over liquid land"),
            (&[(FOOT, [X, Y], 0)], false, "alone"),
            (&[(FOOT, [X, Y], 0), (STIRRED, [X + 1, Y], 0)], true, "with water ahead"),
            (&[(FOOT, [X, Y], 0), (BASIN_WALL, [X + 1, Y], 0)], true, "before the wall of a basin"),
            (&[(FOOT, [X, Y], CREST_HEIGHT.into()), (CREST, [X + 1, Y], 0)], true, "at the top of the next crest"),
            (&[(FOOT, [X, Y], 12), (CREST, [X + 1, Y], 0)], false, "over the next crest"),
            (&[(FOOT, [X, Y], 12), (WALL, [X, Y], 0)], false, "over the next wall in its cell"),
            (&[(CREST, [X, Y], 0)], false, "alone"),
            (&[(CREST, [X, Y], 0), (WALL, [X + 1, Y], 0)], false, "before the wall of a longer fall"),
            (&[(CREST, [X, Y], 0), (STIRRED, [X + 1, Y], 0)], true, "before stirred water"),
            (&[(CREST, [X, Y], 0), (STIRRED, [X, Y + 1], 0)], false, "beside stirred water"),
            (&[(CREST, [DRY_XS.end - 1, Y], 0)], true, "before liquid land"),
            (&[(CREST, amid_liquid, 0)], false, "on liquid land"),
        ] {
            let item = tiles[0].0;
            let expected = if has_liquid { pool(item) } else { vec![(item.into(), item)] };
            let drawn = drawn(tiles, ClientTextureSource::Ec, EffectDisplay::Particles, &with_effects);
            assert_eq!(drawn, expected, "{item:#x} {place}");
        }
        // The water under a top is that of the pool it falls into.
        for (z, expected) in [(LOWEST - 1, None), (LOWEST, Some(LOWEST)), (HIGHEST, Some(0)), (HIGHEST + 1, None)] {
            let crest = StaticRenderTile { graphic: CREST, world_x: X.into(), world_z: Y.into(), z: 0, hue: 0 };
            let pool = StaticRenderTile { graphic: STIRRED, world_x: crest.world_x + 1.0, z, ..crest };
            let liquid = still_liquid_under(crest, || std::iter::once(pool), frame_config(ClientTextureSource::Ec),
                shared_resources(&with_effects, &land), &mut Default::default(), &mut Default::default());
            assert_eq!(liquid.map(|liquid| liquid.z), expected, "a pool at {z}");
        }

        let resources = shared_resources(&shared, &land);
        let frame = StaticCollectFrameConfig { effect_display: EffectDisplay::Frames,
            ..frame_config(ClientTextureSource::Ec) };
        // On liquid land still water would show the dye of the foot (map 1 at 6332,468), which that land has not.
        const DYE: u16 = 5;
        let still_liquid = |hue, [x, y]: [u16; 2]| still_liquid_under(
            StaticRenderTile { graphic: FOOT, world_x: x.into(), world_z: y.into(), z: 0, hue },
            std::iter::empty, frame, resources, &mut Default::default(), &mut Default::default())
            .map(|liquid| (liquid.graphic, liquid.hue));
        let before_liquid_land = [DRY_XS.end - 1, Y];
        for (hue, cell, expected) in [
            (0, near_dry_land, Some(0)),
            (DYE, near_dry_land, None),
            (0, before_liquid_land, Some(0)),
            (DYE, before_liquid_land, Some(DYE)),
        ] {
            assert_eq!(still_liquid(hue, cell), expected.map(|dye| (still_liquid_of(FOOT), dye)), "{hue} {cell:?}");
        }
        let sunk = |x: u16, y: u16, z| is_sunk_foot(
            StaticRenderTile { graphic: FOOT, world_x: x.into(), world_z: y.into(), z, hue: 0 }, frame,
            resources, &mut Default::default(), &mut Default::default());
        assert!(sunk(0, 0, -2) && sunk(0, 0, -(SUNK_FOOT_Z as i16)));
        assert!(!sunk(0, 0, -(DRAWN_LIQUID_REACH_Z as i16)), "drawn at the height of the liquid");
        assert!(!sunk(0, 0, -(SUNK_FOOT_Z as i16) - 1), "far below");
        assert!(!sunk(DRY_XS.start, 0, -2), "dry land");
        assert!(!sunk(0, FALL_Y, -FALL_Z), "where the liquid falls to it");
        assert!(sunk(0, RISE_Y, -FALL_Z), "behind rising liquid");
        assert!(!sunk(DRY_XS.start, RISE_Y, -FALL_Z), "behind dry land");
        assert!(!sunk(0, RISE_Y, -FALL_Z - SUNK_FOOT_Z as i16 - 1), "far below rising liquid");
    }

    /// Enhanced land at z 0 on a square of `side` cells, liquid on those `is_liquid` takes.
    fn land_with_liquid(side: u32, is_liquid: impl Fn(u32, u32) -> bool) -> TileAtlas {
        use crate::render::assets::tile_atlas::{AtlasParams, LAND_SOURCE_EC_ATLAS, Rg16u};
        const LAND_ID: u16 = 3;
        let mut atlas = TileAtlas::new(AtlasParams { page_texels: UVec2::splat(side), max_layers: 1, world_pages_x: 1,
            ..Default::default() }, 1);
        let (layer, _) = atlas.ensure_layer_for_page(IVec2::ZERO);
        atlas.cpu_mirror[layer as usize] = Some((0..side * side).map(|cell| {
            let flags = if is_liquid(cell % side, cell / side) { TERRAIN_SHADER_FLAG_REVIEWED_LIQUID } else { 0 };
            Rg16u::pack(LAND_ID, 0, LAND_SOURCE_EC_ATLAS as u16, false, flags)
        }).collect());
        atlas
    }

    /// The pool behind the top of a low fall runs on over it at its own height, under its effect, unless it lies too
    /// far over or under that top, has a wall to its edge or is the cell's own land. The top has the still liquid of
    /// the pool it falls into too.
    #[test]
    fn the_pool_behind_a_low_fall_runs_on_over_its_top() {
        const DRY_X: u16 = 14;
        const X: u16 = 20;
        const Y: u16 = 9;
        const TOP: i16 = LOW_TOP_HEIGHT_Z as i16;
        const HIGHEST: i16 = LOW_TOP_REACH_Z as i16;
        const LOWEST: i16 = DRAWN_LIQUID_REACH_Z as i16 + 1;
        const BEHIND: [u16; 2] = [X - 1, Y];
        let with_effects = StaticBuildShared { effect_items: Some(effects_of(&EFFECT_ITEMS)), ..stand_in_packages() };
        let atlas = land_with_liquid(CHUNK_CELLS_DIM, |x, _| x < DRY_X.into());
        let land = LandSnapshot::new(&atlas, AtlasCells::new(UVec2::ZERO, UVec2::splat(CHUNK_CELLS_DIM - 1)));
        let mut store = crate::world::statics::tests::store_of_statics(&[]);
        // The heights of the still liquid drawn for the first of the placed `tiles`, and the priority z of its effect
        // over its own z.
        let mut drawn = |tiles: &[(u16, [u16; 2], i16)], shared: &StaticBuildShared| {
            let display = if shared.effect_items.is_none() { EffectDisplay::Frames } else { EffectDisplay::Particles };
            let chunk = chunk_of_placed(tiles, ClientTextureSource::Ec, display, shared, &land, &mut store);
            let liquids = chunk.sprite_instances.iter().zip(&chunk.sprite_pick_indices)
                .filter(|&(instance, &index)| chunk.pick_tiles[index].owner == Some(owner_of(0))
                    && instance.material_item_id != u32::from(tiles[0].0))
                .map(|(_, &index)| chunk.pick_tiles[index].tile.z).collect::<Vec<_>>();
            let (_, [x, y], z) = tiles[0];
            let priority_z = chunk.effect_anchors.iter().find(|(anchor, _)| anchor.cell == [x, y])
                .map(|(anchor, _)| anchor.priority_z - resolve_priority_z_units(z, None));
            (liquids, priority_z)
        };
        // Of an item with a height, over its z.
        const ITEM_PRIORITY_Z: i16 = 1;
        for (tiles, liquids, place) in [
            (&[(LOW_CREST, [X, Y], 0)][..], &[][..], "alone"),
            (&[(LOW_CREST, [X, Y], 0), (STIRRED, BEHIND, TOP)], &[TOP], "before stirred water"),
            (&[(LOW_CREST, [X, Y], 0), (FOOT, BEHIND, TOP)], &[TOP], "before the foot of another fall"),
            (&[(LOW_CREST, [X, Y], 0), (STIRRED, BEHIND, TOP), (STIRRED, [X + 1, Y], 0)], &[0, TOP],
                "between two pools"),
            (&[(LOW_CREST, [X, Y], 0), (STIRRED, BEHIND, HIGHEST)], &[HIGHEST], "under a pool"),
            (&[(LOW_CREST, [X, Y], 0), (STIRRED, BEHIND, HIGHEST + 1)], &[], "far under a pool"),
            (&[(LOW_CREST, [X, Y], 0), (STIRRED, BEHIND, LOWEST)], &[LOWEST], "over a pool"),
            (&[(LOW_CREST, [X, Y], 0), (STIRRED, BEHIND, LOWEST - 1)], &[], "far over a pool"),
            (&[(LOW_CREST, [X, Y], 0), (STIRRED, BEHIND, LOWEST), (FOOT, BEHIND, TOP)], &[TOP], "before two pools"),
            (&[(CREST, [X, Y], 0), (STIRRED, BEHIND, TOP)], &[], "high, before stirred water"),
            (&[(LOW_CREST, [X, Y], 0), (STIRRED, BEHIND, TOP), (BASIN_WALL, BEHIND, 0)], &[], "before a walled pool"),
            (&[(LOW_CREST, [X, Y], 0), (STIRRED, BEHIND, TOP), (BASIN_WALL, BEHIND, -1)], &[TOP], "over a wall"),
            (&[(LOW_CREST, [X, Y], 0), (LOW_CREST, BEHIND, TOP)], &[], "under another top"),
            (&[(CREST_FACING_Y, [X, Y], 0), (STIRRED_FACING_Y, [X, Y - 1], TOP)], &[TOP], "facing the other way"),
            (&[(CREST_FACING_Y, [X, Y], 0), (STIRRED, BEHIND, TOP)], &[], "facing the other way, beside a pool"),
            (&[(LOW_CREST, [DRY_X, Y], -TOP)], &[0], "before liquid land"),
        ] {
            let highest = liquids.iter().fold(tiles[0].2, |z, &liquid| z.max(liquid)) - tiles[0].2;
            let expected = (liquids.to_vec(), Some(f32::from(highest + ITEM_PRIORITY_Z)));
            assert_eq!(drawn(tiles, &with_effects), expected, "a fall's top {place}");
        }
        let (liquids, _) = drawn(&[(LOW_CREST, [DRY_X - 1, Y], -TOP)], &with_effects);
        assert!(liquids.is_empty(), "in liquid land as high as its top");
        let picture = drawn(&[(LOW_CREST, [X, Y], 0), (STIRRED, BEHIND, TOP)], &stand_in_packages());
        assert_eq!(picture, (vec![], None), "its picture covers the cell");
    }

    /// The copy of the land that a chunk is built from holds all that its statics read: those on its edges are drawn as
    /// they are over the whole land.
    #[test]
    fn a_chunk_reads_no_land_outside_its_copy() {
        const CHUNK: u32 = 1;
        const FIRST: u16 = CHUNK_CELLS_DIM as u16;
        const LAST: u16 = 2 * CHUNK_CELLS_DIM as u16 - 1;
        const LAND_CELLS: u32 = 3 * CHUNK_CELLS_DIM;
        let effect_items = Some(effects_of(&EFFECT_ITEMS));
        let shared = Arc::new(StaticBuildShared { effect_items, ..stand_in_packages() });
        let atlas = land_with_liquid(LAND_CELLS, |_, _| true);
        let key = StaticChunkBatchKey { map_id: 0, gx: CHUNK, gy: CHUNK, scale: 1 };
        let frame = frame_config(ClientTextureSource::Ec);
        let copied = static_chunk_job(key, 0, frame, &shared, &atlas, &PlacedObjects::default(), None).land;
        let whole = LandSnapshot::new(&atlas, AtlasCells::new(UVec2::ZERO, UVec2::splat(LAND_CELLS - 1)));
        for graphic in [CREST, FOOT, RIPPLES] {
            for [x, y] in [[FIRST, FIRST], [LAST, FIRST], [FIRST, LAST], [LAST, LAST]] {
                let tile = PlacedTile { owner: owner_of(0), x, y, z: 0, graphic, hue: 0, part: None };
                let [on_copy, on_whole] = [&copied, &whole].map(|land| build_static_chunk(key, frame, &shared, land,
                    &[tile], PackageLand::default(), &mut crate::world::statics::tests::store_of_statics(&[]),
                    &mut Default::default()));
                let place = format!("{graphic:#x} at {x},{y}");
                let read = on_copy.land_cells.unwrap();
                let held = chunk_land_cells(key);
                assert!(held.contains(read.min) && held.contains(read.max), "{place} reads {read:?} of {held:?}");
                assert_eq!(on_copy.sprite_instances.len(), on_whole.sprite_instances.len(), "{place}");
            }
        }
    }

    /// Where the next piece of a fall stands a little higher over a wall than the wall reaches, in its cell or in the
    /// one diagonally behind it, the wall is drawn once more right under that piece; where nothing of the fall stands
    /// over it, no water rises over the rock.
    #[test]
    fn a_wall_reaches_up_to_the_piece_above_it() {
        const CELL: [u16; 2] = [20, 9];
        const BESIDE: [u16; 2] = [21, 9];
        const BEHIND: [u16; 2] = [19, 8];
        const RISE: i16 = FALL_WALL_RISE_Z as i16;
        const REACH: i16 = FALL_STEP_REACH_Z as i16;
        let shared = stand_in_packages();
        let land = LandSnapshot::new(&TileAtlas::new(Default::default(), 1), AtlasCells::new(UVec2::ZERO, UVec2::ONE));
        // A wall of the map at the last corner of a block.
        const CORNER: u16 = MAP_STORAGE_BLOCK_TILE_DIM as u16 - 1;
        let mut store = crate::world::statics::tests::store_of_statics(&[uocf::classic::maps::statics::StaticTile {
            graphic: WALL, x_offset: CORNER as u8, y_offset: CORNER as u8, z: 0, hue: 0 }]);
        // The heights of the walls drawn for a wall placed on `cell` at 0 among the `others`.
        let mut drawn = |cell, others: &[(u16, [u16; 2], i16)], source| -> Vec<i16> {
            let tiles: Vec<_> = std::iter::once((WALL, cell, 0)).chain(others.iter().copied()).collect();
            let chunk = chunk_of_placed(&tiles, source, EffectDisplay::Frames, &shared, &land, &mut store);
            chunk.pick_tiles.iter().filter(|pick| pick.owner == Some(owner_of(0)))
                .inspect(|pick| assert_eq!(pick.tile.graphic, WALL)).map(|pick| pick.tile.z).collect()
        };
        for (others, source, expected, place) in [
            (&[][..], ClientTextureSource::Ec, &[0][..], "alone"),
            (&[(CREST, CELL, RISE)], ClientTextureSource::Ec, &[0], "right under a crest"),
            (&[(CREST, CELL, RISE + 1)], ClientTextureSource::Ec, &[0, 1], "1 z under a crest"),
            (&[(FOOT, CELL, REACH)], ClientTextureSource::Ec, &[0, REACH - RISE], "under a foot"),
            (&[(WALL, CELL, REACH)], ClientTextureSource::Ec, &[0, REACH - RISE], "under a wall"),
            (&[(CREST, CELL, REACH + 1)], ClientTextureSource::Ec, &[0], "far under a crest"),
            (&[(WALL, CELL, RISE), (CREST, CELL, REACH)], ClientTextureSource::Ec, &[0], "under the next wall"),
            (&[(CREST, BESIDE, REACH)], ClientTextureSource::Ec, &[0], "beside a crest"),
            (&[(WALL, BEHIND, 0)], ClientTextureSource::Ec, &[0, CELL_BEHIND_RISE_Z - RISE], "before a wall"),
            (&[(WALL, BEHIND, 0), (CREST, CELL, RISE)], ClientTextureSource::Ec, &[0], "before a wall, under a crest"),
            (&[(WALL, BEHIND, -1)], ClientTextureSource::Ec, &[0], "before a lower wall"),
            (&[(WALL, BEHIND, REACH)], ClientTextureSource::Ec, &[0], "before a wall far above it"),
            (&[(CREST_FACING_Y, CELL, REACH)], ClientTextureSource::Ec, &[0], "under a crest facing the other way"),
            (&[(CREST, CELL, REACH)], ClientTextureSource::Cc, &[0], "in Classic art"),
        ] {
            assert_eq!(drawn(CELL, others, source), expected, "{place}");
        }
        assert_eq!(drawn([CORNER + 1; 2], &[], ClientTextureSource::Ec), [0, CELL_BEHIND_RISE_Z - RISE],
            "before a wall in another block");

        // The gap that another effect closes is higher than the one another picture does, also where both show.
        let with_effects = StaticBuildShared { effect_items: Some(effects_of(&[WALL])), ..stand_in_packages() };
        for (crest_z, played, pictures) in [(RISE + 1, &[0_i16][..], &[0, 1][..]), (RISE + 2, &[0, 2], &[0, 2]),
            (REACH + 1, &[0], &[0])] {
            for (effect_display, effect_frames, pictures) in [
                (EffectDisplay::Particles, EffectFrameArt::Enhanced, None),
                (EffectDisplay::Both, EffectFrameArt::Enhanced, Some(pictures)),
                (EffectDisplay::Both, EffectFrameArt::Classic, Some(&[0][..])),
            ] {
                let frame = StaticCollectFrameConfig { effect_display, effect_frames,
                    ..frame_config(ClientTextureSource::Ec) };
                let chunk = chunk_of_placed_in(&[(WALL, CELL, 0), (CREST, CELL, crest_z)], frame, &with_effects, &land,
                    &mut store);
                let place = format!("under a crest at {crest_z}, {effect_display:?} {effect_frames:?}");
                let anchors: Vec<_> = chunk.effect_anchors.iter().filter(|(anchor, _)| anchor.graphic == WALL
                    && anchor.cell == CELL).map(|(anchor, _)| anchor.base_world_y).collect();
                let played: Vec<_> = played.iter().map(|&z| f32::from(z) * UO_Z_TO_WORLD_SCALE).collect();
                assert_eq!(anchors, played, "the effects {place}");
                if let Some(pictures) = pictures {
                    let drawn: Vec<_> = chunk.pick_tiles.iter().filter(|pick| pick.owner == Some(owner_of(0)))
                        .map(|pick| pick.tile.z).collect();
                    assert_eq!(drawn, pictures, "the pictures {place}");
                }
            }
        }
    }

    /// Where the frames show too, the effect of a crest or a wall plays over the pictures of its fall right above and
    /// beside it, in blocks beside its own too. It plays over none of the row before it past a static that stands
    /// there, and that of a foot over none at all.
    #[test]
    fn an_effect_plays_over_the_pictures_of_its_fall() {
        use crate::world::statics::tests::store_of_statics;
        use uocf::classic::statics::StaticTile;
        const X: u16 = 20;
        const Y: u16 = 9;
        const CELL: [u16; 2] = [X, Y];
        const RIGHT: [u16; 2] = [X + 1, Y - 1];
        const LEFT: [u16; 2] = [X - 1, Y + 1];
        const BEFORE: [[u16; 2]; 2] = [[X + 1, Y], [X, Y + 1]];
        const BEHIND: [u16; 2] = [X - 1, Y];
        const TWO_ROWS_BEFORE: [u16; 2] = [X + 1, Y + 1];
        const ROW: f32 = PRIORITY_Z_STEPS_PER_ROW as f32;
        const RISE: i16 = FALL_WALL_RISE_Z as i16;
        const ABOVE: i16 = FALL_PICTURE_ABOVE_Z as i16;
        const BESIDE: i16 = FALL_PICTURE_BESIDE_Z as i16;
        // The crest has a height, which is one step of the priority z, and the wall has none.
        const OWN_CREST: f32 = 1.0;
        const OWN_WALL: f32 = 0.0;
        let shared = StaticBuildShared { effect_items: Some(effects_of(&EFFECT_ITEMS)), ..stand_in_packages() };
        let land = LandSnapshot::new(&TileAtlas::new(Default::default(), 1), AtlasCells::new(UVec2::ZERO, UVec2::ONE));
        // Crests of the map, each at a corner of its block, and the cell beside it in the block across that corner.
        const CORNERS: [([u16; 2], [u16; 2]); 2] = [([8, 7], [7, 8]), ([15, 16], [16, 15])];
        let mut store = store_of_statics(&CORNERS.map(|([x, y], _)|
            StaticTile { graphic: CREST, x_offset: x as u8, y_offset: y as u8, z: RISE, hue: 0 }));
        // The priority z of each effect of the first of the placed `tiles`.
        let mut priorities = |tiles: &[(u16, [u16; 2], i16)], effect_display| -> Vec<f32> {
            let chunk = chunk_of_placed(tiles, ClientTextureSource::Ec, effect_display, &shared, &land, &mut store);
            let (graphic, cell, _) = tiles[0];
            chunk.effect_anchors.iter().filter(|(anchor, _)| (anchor.graphic, anchor.cell) == (graphic, cell))
                .map(|(anchor, _)| anchor.priority_z).collect()
        };
        for (place, tiles, expected) in [
            ("alone", &[(CREST, CELL, 0)][..], OWN_CREST),
            ("under a crest", &[(WALL, CELL, 0), (CREST, CELL, RISE)], f32::from(RISE) + OWN_CREST),
            ("under the highest crest", &[(WALL, CELL, 0), (CREST, CELL, ABOVE)], f32::from(ABOVE) + OWN_CREST),
            ("far under a crest", &[(WALL, CELL, 0), (CREST, CELL, ABOVE + 1)], OWN_WALL),
            ("between two walls", &[(CREST, CELL, 0), (WALL, LEFT, RISE), (WALL, RIGHT, RISE - 1)], f32::from(RISE)),
            ("beside a crest", &[(CREST, CELL, 0), (CREST, BEFORE[0], 0)], ROW + OWN_CREST),
            ("on its other side", &[(CREST, CELL, 0), (CREST, BEFORE[1], BESIDE)], ROW + f32::from(BESIDE) + OWN_CREST),
            ("beside a higher one", &[(CREST, CELL, 0), (CREST, BEFORE[1], BESIDE + 1)], OWN_CREST),
            ("before a crest", &[(CREST, CELL, 0), (CREST, BEHIND, 0)], OWN_CREST),
            ("two rows behind a crest", &[(CREST, CELL, 0), (CREST, TWO_ROWS_BEFORE, 0)], OWN_CREST),
            ("beside another fall", &[(CREST, CELL, 0), (CREST_FACING_Y, BEFORE[0], 0)], OWN_CREST),
            ("with a rock on it", &[(CREST, CELL, 0), (CREST, BEFORE[0], 0), (BASIN_WALL, CELL, 1)], OWN_CREST),
            ("behind a rock", &[(CREST, CELL, 0), (CREST, BEFORE[0], 0), (BASIN_WALL, BEFORE[1], 1)], OWN_CREST),
            ("over a rock", &[(CREST, CELL, 0), (CREST, BEFORE[0], 0), (BASIN_WALL, CELL, 0)], ROW + OWN_CREST),
            ("under a rock", &[(CREST, CELL, 0), (CREST, BEFORE[0], 0), (BASIN_WALL, CELL, CREST_HEIGHT.into())],
                ROW + OWN_CREST),
            ("a foot under a wall", &[(FOOT, CELL, 0), (WALL, CELL, RISE)], 0.0),
        ] {
            assert_eq!(priorities(tiles, EffectDisplay::Both), [expected], "{place}");
            let own = if tiles[0].0 == CREST { OWN_CREST } else { 0.0 };
            assert_eq!(priorities(tiles, EffectDisplay::Particles), [own], "{place}, without the frames");
        }
        for (_, beside) in CORNERS {
            assert_eq!(priorities(&[(WALL, beside, 0)], EffectDisplay::Both), [f32::from(RISE) + OWN_CREST],
                "beside a crest of another block");
        }
        let gap = &[(WALL, CELL, 0), (CREST, CELL, RISE + PLAYED_WALL_GAP_Z as i16)];
        assert_eq!(priorities(gap, EffectDisplay::Both), [f32::from(gap[1].2) + OWN_CREST; 2], "with a wall more");
    }

    /// A whole tile of swamp of the map drawn from its own Enhanced picture is left out on drawn liquid at its height,
    /// however the effects are drawn. It stays on dry land, in Classic art, as a placed
    /// item, and where a piece of a swamp pool lies on one of its four sides, in another block too.
    #[test]
    fn a_pictured_swamp_tile_is_left_out_on_drawn_liquid_unless_it_joins_a_pool() {
        use crate::render::assets::tile_atlas::{AtlasParams, LAND_SOURCE_EC_ATLAS, Rg16u};
        use crate::world::statics::tests::{store_of_chunks, store_of_statics};
        use uocf::classic::statics::StaticTile;
        const SWAMP: u16 = 0x3241;
        const POOL_PIECE: u16 = 0x326A;
        const TILE_SIZE: [u16; 2] = [44, 44];
        const LAND_ID: u16 = 3;
        const PAGE_CELLS: u32 = 64;
        const DRY_FROM_X: u8 = 28;
        const REACH_Z: i16 = DRAWN_LIQUID_REACH_Z as i16;
        /// The first cell of a block, on liquid land: the cells west and north of it are in others.
        const X: u8 = 16;
        const Y: u8 = 24;
        let sprites = [SWAMP, POOL_PIECE].map(|item| (item, item.into(), TILE_SIZE));
        let mut items = (0..=u32::from(POOL_PIECE))
            .map(|tile_id| udd_assets::tilemeta::TileMetaItemTile { tile_id, ..Zeroable::zeroed() })
            .collect::<Vec<_>>();
        items[usize::from(SWAMP)].flags = TILE_FLAG_WET | EC_CAMERA_QUAD_FLAG;
        let pages = ArtPageGeometry { page_sizes: [UVec2::splat(TEST_PAGE_SIZE); 2] };
        let shared = StaticBuildShared {
            tex_art_cc: Some(classic_art_package(&sprites.map(|(item, _, size)| (item, size)))),
            tex_art_ec: Some(enhanced_art_package(&sprites, &[])), tex_land_ec: None,
            tilemeta: Some(TileMetaPackageRes::new(Arc::new(tilemeta_package(&items, None))).unwrap()),
            tex_aux_ec: None, kingdom_reborn: None, static_lights: Default::default(), terrain: None, caves: None,
            player_cave: None, effect_items: None, art_pages: (pages, pages) };
        let mut atlas = TileAtlas::new(AtlasParams { page_texels: UVec2::splat(PAGE_CELLS), max_layers: 1,
            world_pages_x: 1, ..Default::default() }, 1);
        let (layer, _) = atlas.ensure_layer_for_page(IVec2::ZERO);
        atlas.cpu_mirror[layer as usize] = Some((0..PAGE_CELLS * PAGE_CELLS).map(|cell| {
            let is_dry = cell % PAGE_CELLS >= DRY_FROM_X.into();
            let flags = if is_dry { 0 } else { TERRAIN_SHADER_FLAG_REVIEWED_LIQUID };
            Rg16u::pack(LAND_ID, 0, LAND_SOURCE_EC_ATLAS as u16, false, flags)
        }).collect());
        let land = LandSnapshot::new(&atlas, AtlasCells::new(UVec2::ZERO, UVec2::splat(PAGE_CELLS - 1)));
        // Whether the chunk draws a swamp tile, of the map's `statics` or `placed`.
        let draws_it = |frame, placed: &[PlacedTile], mut statics: LazyStaticsStore| {
            let key = StaticChunkBatchKey { map_id: 0, gx: 0, gy: 0, scale: 1 };
            let chunk = build_static_chunk(key, frame, &shared, &land, placed, PackageLand::default(), &mut statics,
                &mut Default::default());
            chunk.pick_tiles.iter().any(|pick| pick.tile.graphic == SWAMP)
        };
        // The same with the `tiles` (graphic, cell, z) as the map's.
        let is_drawn = |tiles: &[(u16, [u8; 2], i16)], frame| {
            let tiles: Vec<_> = tiles.iter().map(|&(graphic, [x_offset, y_offset], z)|
                StaticTile { graphic, x_offset, y_offset, z, hue: 0 }).collect();
            draws_it(frame, &[], store_of_statics(&tiles))
        };
        let enhanced = frame_config(ClientTextureSource::Ec);
        for effect_display in EffectDisplay::ALL {
            let frame = StaticCollectFrameConfig { effect_display, ..enhanced };
            for (tiles, expected, place) in [
                (&[(SWAMP, [X, Y], 0)][..], false, "alone"),
                (&[(SWAMP, [X, Y], REACH_Z)], false, "just over the liquid"),
                (&[(SWAMP, [X, Y], REACH_Z + 1)], true, "over the liquid"),
                (&[(SWAMP, [DRY_FROM_X, Y], 0)], true, "on dry land"),
                (&[(SWAMP, [X, Y], 0), (POOL_PIECE, [X + 1, Y], 0)], true, "with a pool east of it"),
                (&[(SWAMP, [X, Y], 0), (POOL_PIECE, [X, Y + 1], 0)], true, "with a pool south of it"),
                (&[(SWAMP, [X, Y], 0), (POOL_PIECE, [X - 1, Y], 0)], true, "with a pool west of it"),
                (&[(SWAMP, [X, Y], 0), (POOL_PIECE, [X, Y - 1], 0)], true, "with a pool north of it"),
                (&[(SWAMP, [X, Y], 0), (POOL_PIECE, [X + 1, Y + 1], 0)], false, "with a pool at its corner"),
                (&[(SWAMP, [X, Y], 0), (POOL_PIECE, [X + 1, Y], 1)], true, "with a pool 1 z higher"),
                (&[(SWAMP, [X, Y], 0), (POOL_PIECE, [X + 1, Y], -1)], true, "with a pool 1 z lower"),
                (&[(SWAMP, [X, Y], 0), (POOL_PIECE, [X + 1, Y], 2)], false, "with a pool 2 z higher"),
                (&[(SWAMP, [0, 0], 0)], false, "at the map's corner"),
            ] {
                assert_eq!(is_drawn(tiles, frame), expected, "{place}, {effect_display:?}");
            }
        }
        assert!(is_drawn(&[(SWAMP, [X, Y], 0)], frame_config(ClientTextureSource::Cc)));
        let placed = PlacedTile { owner: crate::world::placed::PlacedId::new(1).unwrap(), x: X.into(), y: Y.into(), z: 0,
            graphic: SWAMP, hue: 0, part: None };
        assert!(draws_it(enhanced, &[placed], store_of_chunks(1)));
    }

    /// Of the canonical items and maps: the tiles of liquid with an Enhanced picture of their own, and where one of the
    /// map is left out on liquid land and where it stays.
    #[test]
    #[ignore = "requires current canonical packages in DYNAMAPPER_TEST_PACKAGES"]
    fn canonical_swamp_tiles_are_left_out_on_liquid_land_but_in_a_pool() {
        use crate::render::assets::tile_atlas::{AtlasParams, LAND_SOURCE_EC_ATLAS, Rg16u};
        const SWAMP: u16 = 0x3241;
        const TEAL_SWAMP: u16 = 0x3236;
        const BLOOD: u16 = 0x1CD9;
        /// The map of a static, how many cells it has, the static, its cell and z, and whether it is drawn on liquid.
        const PLACES: [(u32, [u32; 2], u16, [u32; 2], i16, bool); 7] = [
            (4, [1448, 1448], SWAMP, [269, 1125], 10, false),
            (0, [7168, 4096], TEAL_SWAMP, [5190, 697], 0, true),
            (1, [7168, 4096], TEAL_SWAMP, [5190, 697], 0, true),
            (5, [1280, 4096], SWAMP, [1023, 1017], -42, true),
            (5, [1280, 4096], SWAMP, [1105, 3138], -43, true),
            (2, [2304, 1600], BLOOD, [1724, 1223], -1, true),
            (4, [1448, 1448], SWAMP, [270, 1126], 10, false),
        ];
        const LAND_ID: u16 = 3;
        const PAGE_CELLS: u32 = 512;
        const PAGES_X: u32 = 16;
        let root = std::path::PathBuf::from(std::env::var_os("DYNAMAPPER_TEST_PACKAGES")
            .expect("set DYNAMAPPER_TEST_PACKAGES to the matching current package directory"));
        let classic_art = TexArtCcPackageRes(Arc::new(
            udd_assets::tex_art_cc::TexArtCcPackage::load(root.join("tex_art_cc.uddp")).unwrap()));
        let art = TexArtEcPackageRes(Arc::new(
            udd_assets::tex_art_ec::TexArtEcPackage::load(root.join("tex_art_ec.uddp")).unwrap()));
        let land_art = TexLandEcPackageRes(Arc::new(
            udd_assets::tex_land_ec::TexLandEcPackage::load(root.join("tex_land_ec.uddp")).unwrap()));
        let tilemeta = TileMetaPackageRes::new(Arc::new(
            udd_assets::tilemeta::TileMetaPackage::load(root.join("tilemeta.uddp")).unwrap())).unwrap();
        let page_size = art.0.atlas_width().max(land_art.0.atlas_width()).max(classic_art.0.atlas_width());
        let pages = ArtPageGeometry { page_sizes: [UVec2::splat(page_size); 2] };
        let shared = StaticBuildShared { tex_art_cc: Some(classic_art), tex_art_ec: Some(art),
            tex_land_ec: Some(land_art), tilemeta: Some(tilemeta), tex_aux_ec: None, kingdom_reborn: None,
            static_lights: Default::default(), terrain: None, caves: None, player_cave: None,
            effect_items: None, art_pages: (pages, pages) };
        for (map_id, [width, height], graphic, [x, y], z, drawn_on_liquid) in PLACES {
            let mut statics = LazyStaticsStore::new(&root.join(format!("statics{map_id}.uddp")), map_id, width,
                height).unwrap();
            let mut atlas = TileAtlas::new(AtlasParams { page_texels: UVec2::splat(PAGE_CELLS), max_layers: 1,
                world_pages_x: PAGES_X, ..Default::default() }, 1);
            let (layer, _) = atlas.ensure_layer_for_page(IVec2::new(x as i32, y as i32) / PAGE_CELLS as i32);
            atlas.cpu_mirror[layer as usize] = Some(vec![Rg16u::pack(LAND_ID, z, LAND_SOURCE_EC_ATLAS as u16, false,
                TERRAIN_SHADER_FLAG_REVIEWED_LIQUID); (PAGE_CELLS * PAGE_CELLS) as usize]);
            let cell = UVec2::new(x, y);
            let land = LandSnapshot::new(&atlas, AtlasCells::new(cell, cell));
            let key = StaticChunkBatchKey { map_id, gx: x / CHUNK_CELLS_DIM, gy: y / CHUNK_CELLS_DIM, scale: 1 };
            for effect_display in EffectDisplay::ALL {
                let mut is_drawn = |source| {
                    let frame = StaticCollectFrameConfig { map_id, effect_display, ..frame_config(source) };
                    let chunk = build_static_chunk(key, frame, &shared, &land, &[], PackageLand::default(),
                        &mut statics, &mut Default::default());
                    chunk.pick_tiles.iter().any(|pick| pick.tile.graphic == graphic
                        && (pick.tile.world_x, pick.tile.world_z, pick.tile.z) == (x as f32, y as f32, z))
                };
                assert!(is_drawn(ClientTextureSource::Cc), "{graphic:#x} at {x},{y} on map {map_id}: no such static");
                assert_eq!(is_drawn(ClientTextureSource::Ec), drawn_on_liquid, "{graphic:#x} at {x},{y} on map {map_id}");
            }
        }
        let land = TileAtlas::new(Default::default(), 0);
        let land = LandSnapshot::new(&land, AtlasCells::new(UVec2::ZERO, UVec2::ZERO));
        let resources = shared_resources(&shared, &land);
        // But for the blank ones, whole tiles of swamp alone: these two, their further frames and those of the others.
        for effect_display in EffectDisplay::ALL {
            let frame = StaticCollectFrameConfig { effect_display, ..frame_config(ClientTextureSource::Ec) };
            let mut cache = StaticSurfaceLikeResolutionCache::default();
            let tiles: Vec<_> = (0..=u16::MAX)
                .filter(|&graphic| is_pictured_liquid_tile(tile_of(graphic), frame, resources, &mut cache)
                    && !enhanced_art_is_blank(resources.tex_art_ec_package().unwrap(), graphic.into()))
                .collect();
            assert!(tiles.iter().all(|tile| SWAMP_TILES.contains(tile)), "{effect_display:?}: {tiles:x?}");
            assert!([TEAL_SWAMP, SWAMP].iter().all(|tile| tiles.contains(tile)), "{effect_display:?}");
        }
    }

    #[test]
    fn cc_flat_quad_center_offsets_track_sprite_height() {
        // 44px plain water: exactly the cell center — the previously verified placement.
        let (x, z) = cc_surface_like_flat_quad_center_offsets(44.0);
        approx_eq(x, 0.5);
        approx_eq(z, 0.5);

        // 88px (two-cell breaking-wave scale): feet stay at the near vertex, so the center
        // pulls back to the cell origin instead of being wrongly re-centered on the cell.
        let (x, z) = cc_surface_like_flat_quad_center_offsets(88.0);
        approx_eq(x, 0.0);
        approx_eq(z, 0.0);
    }

    #[test]
    fn regular_static_art_keeps_sprite_world_anchor() {
        let anchor = surface_like_static_world_anchor(
            StaticVisualKind::CcRegular {
                art_id: 42,
                fallback_art_id: 42,
            },
            10.0,
            20.0,
        );

        approx_eq(anchor.0, 10.0 + CC_STATIC_TILE_TRANSLATION_X);
        approx_eq(anchor.1, 20.0 + CC_STATIC_TILE_TRANSLATION_Z);
    }

    #[test]
    fn cc_visual_kind_prefers_owner_slot_with_texture_fallback() {
        let mut tile = item_tile_with_flags(
            0,
            udd_assets::tilemeta::TileMetaItemVisualKind::RegularArt,
        );
        tile.cc_texture_id = 99;

        let visual_kind =
            resolve_static_visual_kind(ClientTextureSource::Cc, 7, None, Some(&tile), None, None);

        assert_eq!(
            visual_kind,
            StaticVisualKind::CcRegular {
                art_id: 0x4007,
                fallback_art_id: 0x4063,
            }
        );
    }

    #[test]
    fn classic_fallback_preserves_high_graphics_and_actual_source_wetness() {
        let tile = item_tile_with_flags(TILE_FLAG_WET | uocf::enhanced::tileart::TaeFlag::Translucent.bits(),
            udd_assets::tilemeta::TileMetaItemVisualKind::RegularArt);
        let classic = classic_static_visual_kind(60_000, Some(&tile));
        assert!(matches!(classic, StaticVisualKind::CcRegular { art_id: 76_384, .. }));
        assert_eq!(surface_like_static_world_anchor(classic, 10.0, 20.0), (11.0, 21.0));
        assert!(static_visual_renders_wet(classic, Some(&tile), None, 60_000));
        assert!(!static_visual_renders_wet(StaticVisualKind::Missing, Some(&tile), None, 60_000));
        assert_eq!(resolve_static_visual_kind_cached(ClientTextureSource::Ec, StaticLandStyle::Unknown, 60_000,
            None, Some(&tile), None, None, None, &mut StaticSurfaceLikeResolutionCache::default()),
            StaticVisualKind::Missing);
    }

    #[test]
    #[ignore = "requires current canonical packages in DYNAMAPPER_TEST_PACKAGES"]
    fn canonical_art_inventory_uses_kr_then_classic_then_missing() {
        let root = std::path::PathBuf::from(std::env::var_os("DYNAMAPPER_TEST_PACKAGES")
            .expect("set DYNAMAPPER_TEST_PACKAGES to the matching current package directory"));
        let cc = udd_assets::tex_art_cc::TexArtCcPackage::load(root.join("tex_art_cc.uddp")).unwrap();
        let ec = udd_assets::tex_art_ec::TexArtEcPackage::load(root.join("tex_art_ec.uddp")).unwrap();
        let land = udd_assets::tex_land_ec::TexLandEcPackage::load(root.join("tex_land_ec.uddp")).unwrap();
        let meta = udd_assets::tilemeta::TileMetaPackage::load(root.join("tilemeta.uddp")).unwrap();
        let mut cache = StaticSurfaceLikeResolutionCache::default();
        let (mut world, mut classic) = (0, 0);
        for tile in meta.item_tiles().iter().filter(|t| !t.is_nodraw()) {
            let Ok(graphic) = u16::try_from(tile.tile_id) else { continue; };
            let selected = resolve_static_visual_kind_cached(ClientTextureSource::Ec, StaticLandStyle::Unknown, graphic,
                Some(&meta), Some(tile), Some(&cc), Some(&ec), Some(&land), &mut cache);
            if ec.present_slot(tile.tile_id).is_some() {
                assert!(!matches!(selected, StaticVisualKind::CcRegular { .. } | StaticVisualKind::Missing));
                world += 1;
            } else {
                let owner = tile.tile_id + CLASSIC_STATIC_ART_ID_OFFSET;
                let alias = tile.cc_texture_id.saturating_add(CLASSIC_STATIC_ART_ID_OFFSET);
                if cc.present_slot(owner).is_some() || cc.present_slot(alias).is_some() {
                    assert_eq!(selected, classic_static_visual_kind(graphic, Some(tile)));
                    classic += 1;
                } else { assert_eq!(selected, StaticVisualKind::Missing); }
            }
        }
        assert!(world > 0 && classic > 0,
            "inventory did not exercise both artwork sources: KR={world}, Classic={classic}");
    }

    #[test]
    fn statics_continue_the_land_when_enhanced_draws_them_from_the_terrain_and_they_are_not_built_floors() {
        let liquid = SurfaceLikeTexLandEcResolution { liquid_payload: Some(7), ..test_surface_like_resolution() };
        let liquid = StaticVisualKind::TexLandEc { resolution: liquid };
        let surface = StaticVisualKind::EcSurface { art_id: 0x1782 };
        let dry_land = StaticVisualKind::TexLandEc { resolution: test_surface_like_resolution() };
        let nature = item_tile_with_flags(TILE_FLAG_SURFACE, udd_assets::tilemeta::TileMetaItemVisualKind::RegularArt);
        let floor = item_tile_with_flags(TILE_FLAG_BACKGROUND | TILE_FLAG_SURFACE | TILE_FLAG_NO_SHOOT,
            udd_assets::tilemeta::TileMetaItemVisualKind::RegularArt);
        // A land liquid always continues the land, whatever else.
        assert!(static_continues_land(liquid, Some(&floor), false));
        // A surface continues it when it draws a terrain texture, unless it is a built floor.
        for kind in [surface, dry_land] {
            assert!(static_continues_land(kind, Some(&nature), true), "{kind:?}");
            assert!(!static_continues_land(kind, Some(&nature), false), "{kind:?}");
            assert!(!static_continues_land(kind, Some(&floor), true), "{kind:?}");
        }
        for other in [StaticVisualKind::EcRegular { art_id: 0x1797 }, StaticVisualKind::Missing,
            classic_static_visual_kind(0x1797, Some(&nature))] {
            assert!(!static_continues_land(other, Some(&nature), true), "{other:?}");
        }
    }

    #[test]
    fn kingdom_reborn_kinds_read_the_kingdom_reborn_records() {
        const GRASS: u16 = 0x1782;
        let surface = StaticVisualKind::EcSurface { art_id: u32::from(GRASS) };
        assert!(!surface.is_kingdom_reborn());
        assert_eq!(surface.material_item_id(GRASS), u32::from(GRASS));
        let kr = surface.kingdom_reborn();
        assert_eq!(kr, StaticVisualKind::EcSurface { art_id: u32::from(GRASS) + KR_ITEM_RECORD_BASE });
        assert!(kr.is_kingdom_reborn());
        assert_eq!(kr.material_item_id(GRASS), u32::from(GRASS) + KR_ITEM_RECORD_BASE);
        let liquid = StaticVisualKind::TexLandEc { resolution: test_surface_like_resolution() }.kingdom_reborn();
        assert!(liquid.is_kingdom_reborn());
        assert_eq!(liquid.material_item_id(GRASS), u32::from(GRASS) + KR_ITEM_RECORD_BASE);
        let classic = classic_static_visual_kind(GRASS, None);
        assert_eq!(classic.kingdom_reborn(), classic);
        assert!(!classic.is_kingdom_reborn());
    }

    /// The still water and lava under the stand-ins draw the liquid of the land and nothing else, the Enhanced and the
    /// Kingdom Reborn, and lie under the foot of a fall; the water lies over a floor at its height.
    #[test]
    #[ignore = "requires current canonical packages in DYNAMAPPER_TEST_PACKAGES"]
    fn canonical_still_liquid_is_that_of_the_land_and_lies_under_the_foot() {
        const PAVER: u32 = 0x0524;
        /// The feet of a waterfall and of a lava fall, and the land of their liquid.
        const FEET: [(u16, u32); 2] = [(FOOT, 0x00A8), (LAVA_FOOT, 0x01F4)];
        /// The position of the picture that an item lays over the land's liquid, as the crust of the lava 0x3296.
        const OVERLAY_POSITION: u8 = 3;
        let root = std::path::PathBuf::from(std::env::var_os("DYNAMAPPER_TEST_PACKAGES")
            .expect("set DYNAMAPPER_TEST_PACKAGES to the matching current package directory"));
        let ec = udd_assets::tex_art_ec::TexArtEcPackage::load(root.join("tex_art_ec.uddp")).unwrap();
        let land = udd_assets::tex_land_ec::TexLandEcPackage::load(root.join("tex_land_ec.uddp")).unwrap();
        let meta = udd_assets::tilemeta::TileMetaPackage::load(root.join("tilemeta.uddp")).unwrap();
        let kr_meta = meta.kr_tilemeta().unwrap().expect("the Kingdom Reborn tile data");
        let kr_art = Arc::new(ec.kr_overlay(udd_assets::AtlasCacheOptions::disabled()).unwrap()
            .expect("the Kingdom Reborn art"));
        let kr_land = Arc::new(land.kr_land(udd_container::UddpReaderOptions::disabled(),
            udd_assets::AtlasCacheOptions::disabled()).unwrap().expect("the Kingdom Reborn land"));
        let kr = KrStaticSources { tilemeta: &kr_meta, art: &kr_art, land: &kr_land };
        for (style, kr) in [(StaticLandStyle::Enhanced, None), (StaticLandStyle::KingdomReborn, Some(kr))] {
            let mut cache = StaticSurfaceLikeResolutionCache::default();
            let mut kind = |graphic| static_visual_kind(ClientTextureSource::Ec, style, PAINTED_FRAMES, graphic,
                Some(&meta), None, Some(&ec), Some(&land), kr, &mut cache);
            for (foot, liquid) in FEET {
                let still = kind(still_liquid_of(foot));
                assert!(matches!(still, StaticVisualKind::TexLandEc { resolution }
                    if resolution.liquid_payload == Some(liquid)), "{foot:#x} {style:?} {still:?}");
            }
        }
        for meta in [&meta, &kr_meta] {
            assert!(FEET.iter().flat_map(|&(foot, _)| meta.item_texture_refs(still_liquid_of(foot).into()))
                .all(|texture| texture.item_index != OVERLAY_POSITION));
        }
        let priority_z = |graphic: u32| resolve_priority_z_units(0, meta.item_tile(graphic));
        // Of an upright sprite and a flat tile of the same priority the sprite is in front.
        for (foot, _) in FEET {
            assert!(priority_z(still_liquid_of(foot).into()) <= priority_z(foot.into()), "{foot:#x}");
        }
        assert!(priority_z(still_liquid_of(FOOT).into()) > priority_z(PAVER));
    }

    /// Under the Kingdom Reborn land the statics that continue it are drawn from the Kingdom Reborn packages, and the
    /// others keep their kind. Prints the Kingdom Reborn kinds that differ from the Enhanced ones.
    #[test]
    #[ignore = "requires current canonical packages in DYNAMAPPER_TEST_PACKAGES"]
    fn canonical_statics_that_continue_the_kingdom_reborn_land_take_its_items() {
        const GRASS: u16 = 0x1782;
        const ACID: u16 = 0x2E02;
        const KR_SPRITE_WATER: u16 = 0x34D2;
        const TABLE: u16 = 0x0B90;
        const KR_ONLY_ROTATED_SURFACE: u16 = 0x3236;
        let root = std::path::PathBuf::from(std::env::var_os("DYNAMAPPER_TEST_PACKAGES")
            .expect("set DYNAMAPPER_TEST_PACKAGES to the matching current package directory"));
        let ec = udd_assets::tex_art_ec::TexArtEcPackage::load(root.join("tex_art_ec.uddp")).unwrap();
        let land = udd_assets::tex_land_ec::TexLandEcPackage::load(root.join("tex_land_ec.uddp")).unwrap();
        let meta = udd_assets::tilemeta::TileMetaPackage::load(root.join("tilemeta.uddp")).unwrap();
        let kr_meta = meta.kr_tilemeta().unwrap().expect("the Kingdom Reborn tile data");
        let kr_art = std::sync::Arc::new(ec.kr_overlay(udd_assets::AtlasCacheOptions::disabled()).unwrap().expect("the Kingdom Reborn art"));
        let kr_land = std::sync::Arc::new(land.kr_land(udd_container::UddpReaderOptions::disabled(), udd_assets::AtlasCacheOptions::disabled())
            .unwrap().expect("the Kingdom Reborn land"));
        let kr = KrStaticSources { tilemeta: &kr_meta, art: &kr_art, land: &kr_land };
        let mut cache = StaticSurfaceLikeResolutionCache::default();
        let mut resolve = |graphic: u16| kingdom_reborn_static_visual_kind(graphic, Some(&meta),
            meta.item_tile(u32::from(graphic)), Some(&ec), Some(&land), kr, &mut cache);
        let base = |graphic: u16| u32::from(graphic) + KR_ITEM_RECORD_BASE;
        assert_eq!(resolve(GRASS), Some(StaticVisualKind::EcSurface { art_id: base(GRASS) }));
        assert!(matches!(resolve(ACID), Some(StaticVisualKind::TexLandEc { resolution })
            if resolution.kingdom_reborn && resolution.liquid_payload.is_some()), "{:?}", resolve(ACID));
        // A water sprite in Kingdom Reborn, a land liquid in the Enhanced Client.
        assert_eq!(resolve(KR_SPRITE_WATER), Some(StaticVisualKind::EcRegular { art_id: base(KR_SPRITE_WATER) }));
        assert_eq!(resolve(TABLE), None);
        // Drawn from the Kingdom Reborn packages, by Kingdom Reborn's tile data: this surface is Rotated (a camera
        // quad) in KR's tileart, and in the Enhanced one by the tilemeta overrides, not in the clients' Enhanced
        // tables Classic art is drawn by; the KR water sprite is not Rotated in KR's.
        let clients = meta.without_overrides().unwrap().expect("the tilemeta overrides");
        let rotated = |data: (Option<&udd_assets::tilemeta::TileMetaPackage>,
            Option<&udd_assets::tilemeta::TileMetaItemTile>)| ec_static_camera_quad(data.1);
        let drawn = |kind, graphic, kr| drawn_tile_data(kind, graphic, Some(&meta), Some(&clients), kr);
        assert!(rotated(drawn(resolve(KR_ONLY_ROTATED_SURFACE), KR_ONLY_ROTATED_SURFACE, Some(kr))));
        assert!(rotated(drawn(resolve(KR_ONLY_ROTATED_SURFACE), KR_ONLY_ROTATED_SURFACE, None)));
        assert!(!rotated(drawn(Some(classic_static_visual_kind(KR_ONLY_ROTATED_SURFACE, None)), KR_ONLY_ROTATED_SURFACE,
            None)));
        assert!(!rotated(drawn(resolve(KR_SPRITE_WATER), KR_SPRITE_WATER, Some(kr))));
        assert!(rotated(drawn(resolve(KR_SPRITE_WATER), KR_SPRITE_WATER, None)));
        // A static that does not continue the land keeps the Enhanced tile data under the Kingdom Reborn land.
        assert!(std::ptr::eq(drawn(resolve(TABLE), TABLE, Some(kr)).0.unwrap(), &meta));
        let mut kinds = std::collections::BTreeMap::<String, Vec<String>>::new();
        let mut enhanced_cache = StaticSurfaceLikeResolutionCache::default();
        for tile in meta.item_tiles().iter().filter(|t| !t.is_nodraw()) {
            let Ok(graphic) = u16::try_from(tile.tile_id) else { continue; };
            let Some(kind) = resolve(graphic) else { continue; };
            assert!(kind.is_kingdom_reborn(), "{graphic:#x}");
            let name = match kind {
                StaticVisualKind::EcRegular { .. } => "sprite",
                StaticVisualKind::EcSurface { .. } => "surface",
                StaticVisualKind::TexLandEc { resolution } if resolution.liquid_payload.is_some() => "liquid",
                StaticVisualKind::TexLandEc { .. } => "land",
                StaticVisualKind::CcRegular { .. } | StaticVisualKind::EffectStandIn { .. }
                | StaticVisualKind::Missing => "other",
            };
            kinds.entry(name.to_string()).or_default().push(format!("{graphic:#06x}"));
            let enhanced_continues = enhanced_static_visual_kind(graphic, Some(&meta), Some(tile), Some(&ec),
                Some(&land), &mut enhanced_cache).is_some_and(|kind| static_continues_land(kind, Some(tile),
                    enhanced_cache.landlike_item_texture(graphic, Some(&meta), Some(&land))));
            if !enhanced_continues {
                kinds.entry("by the Kingdom Reborn data only".to_string()).or_default().push(format!("{graphic:#06x}"));
            }
        }
        for (name, graphics) in kinds {
            println!("{name}: {} {}", graphics.len(), graphics.join(" "));
        }
    }

    #[test]
    fn land_style_follows_the_land_atlas() {
        assert_eq!(StaticLandStyle::of_land_atlas(LandTextureSource::Cc), StaticLandStyle::Classic);
        assert_eq!(StaticLandStyle::of_land_atlas(LandTextureSource::Ec), StaticLandStyle::Enhanced);
        assert_eq!(StaticLandStyle::of_land_atlas(LandTextureSource::Kr), StaticLandStyle::KingdomReborn);
        assert!(StaticLandStyle::KingdomReborn.is_enhanced() && StaticLandStyle::Enhanced.is_enhanced());
        assert!(!StaticLandStyle::Classic.is_enhanced() && !StaticLandStyle::Unknown.is_enhanced());
    }

    #[test]
    fn classic_art_keeps_its_art_without_enhanced_land() {
        let tile = item_tile_with_flags(TILE_FLAG_WET, udd_assets::tilemeta::TileMetaItemVisualKind::RegularArt);
        for style in [StaticLandStyle::Unknown, StaticLandStyle::Classic, StaticLandStyle::Enhanced] {
            // Without the Enhanced packages Classic art draws its art under any land.
            assert_eq!(resolve_static_visual_kind_cached(ClientTextureSource::Cc, style, 0x1797, None, Some(&tile),
                None, None, None, &mut StaticSurfaceLikeResolutionCache::default()),
                classic_static_visual_kind(0x1797, Some(&tile)), "{style:?}");
        }
    }

    /// The statics that continue the land take its style under the mixed sources, and the matched sources draw as
    /// before. Prints the set by Enhanced kind.
    #[test]
    #[ignore = "requires current canonical packages in DYNAMAPPER_TEST_PACKAGES"]
    fn canonical_statics_that_continue_the_land_take_its_style() {
        const LANDLIKE: [(u16, &str); 7] = [(0x1797, "river water"), (0x179F, "river foam"), (0x2E02, "acid"),
            (0x12EE, "lava liquid"), (0x1782, "grass"), (0x3209, "swamp"), (0x329C, "lava field")];
        const BUILT_FLOORS: [(u16, &str); 3] = [(0x0515, "cobblestones"), (0x051D, "stone pavers"),
            (0x04A9, "wooden boards")];
        let root = std::path::PathBuf::from(std::env::var_os("DYNAMAPPER_TEST_PACKAGES")
            .expect("set DYNAMAPPER_TEST_PACKAGES to the matching current package directory"));
        let cc = udd_assets::tex_art_cc::TexArtCcPackage::load(root.join("tex_art_cc.uddp")).unwrap();
        let ec = udd_assets::tex_art_ec::TexArtEcPackage::load(root.join("tex_art_ec.uddp")).unwrap();
        let land = udd_assets::tex_land_ec::TexLandEcPackage::load(root.join("tex_land_ec.uddp")).unwrap();
        let meta = udd_assets::tilemeta::TileMetaPackage::load(root.join("tilemeta.uddp")).unwrap();
        let mut cache = StaticSurfaceLikeResolutionCache::default();
        let mut landlike = Vec::new();
        let (mut liquids, mut surfaces) = (0, 0);
        for tile in meta.item_tiles().iter().filter(|t| !t.is_nodraw()) {
            let Ok(graphic) = u16::try_from(tile.tile_id) else { continue; };
            let mut resolve = |art, style| resolve_static_visual_kind_cached(art, style, graphic, Some(&meta),
                Some(tile), Some(&cc), Some(&ec), Some(&land), &mut cache);
            let (enhanced, classic) = (resolve(ClientTextureSource::Ec, StaticLandStyle::Unknown),
                resolve(ClientTextureSource::Cc, StaticLandStyle::Unknown));
            // Matched sources draw as before.
            assert_eq!(resolve(ClientTextureSource::Ec, StaticLandStyle::Enhanced), enhanced, "{graphic:#x}");
            assert_eq!(resolve(ClientTextureSource::Cc, StaticLandStyle::Classic), classic, "{graphic:#x}");
            let (enhanced_art_classic_land, classic_art_enhanced_land) = (
                resolve(ClientTextureSource::Ec, StaticLandStyle::Classic),
                resolve(ClientTextureSource::Cc, StaticLandStyle::Enhanced));
            let continues = ec.present_slot(tile.tile_id).is_some() && static_continues_land(enhanced, Some(tile),
                cache.landlike_item_texture(graphic, Some(&meta), Some(&land)));
            if continues {
                landlike.push(graphic);
                match enhanced {
                    StaticVisualKind::TexLandEc { .. } => liquids += 1,
                    _ => surfaces += 1,
                }
                assert_eq!(classic_art_enhanced_land, enhanced, "{graphic:#x}");
                let has_classic = present_classic_static_visual_kind(graphic, Some(tile), Some(&cc)).is_some();
                assert_eq!(enhanced_art_classic_land, if has_classic { classic } else { enhanced }, "{graphic:#x}");
            } else {
                assert_eq!(classic_art_enhanced_land, classic, "{graphic:#x}");
                assert_eq!(enhanced_art_classic_land, enhanced, "{graphic:#x}");
            }
            // They and the foliage take the land's grading under either art source; the other statics keep their own
            // colour.
            let foliage = tile.flags & TILE_FLAG_FOLIAGE != 0;
            let land_grade = if continues || foliage { STATIC_FLAG_LAND_GRADE } else { 0 };
            for kind in [enhanced, classic] {
                assert_eq!(land_grade_flag(kind, graphic, tile.flags, Some(&meta), Some(tile), Some(&ec), Some(&land),
                    &mut cache),
                    land_grade, "{graphic:#x}");
            }
        }
        println!("statics that continue the land: {} ({liquids} land liquids, {surfaces} terrain-textured surfaces)",
            landlike.len());
        for (graphic, name) in LANDLIKE {
            assert!(landlike.contains(&graphic), "{name} {graphic:#x} does not continue the land");
        }
        for (graphic, name) in BUILT_FLOORS {
            assert!(!landlike.contains(&graphic), "{name} {graphic:#x} is a built floor");
        }
    }

    #[test]
    fn gpu_pick_owner_order_matches_sorted_sprite_and_ground_instances() {
        let owner = |graphic, z| StaticPickTile { tile: StaticRenderTile {
            graphic, world_x: 10.0, world_z: 20.0, z, hue: 33 }, is_wet: false, owner: None };
        let mut build = StaticChunkBuildState::default();
        build.pick_tiles = vec![owner(18910, -5), owner(2901, 0), owner(6044, -5)];
        let mut front = SpriteInstance::zeroed();
        front.tile_x = 2.0;
        let mut back = front;
        back.tile_x = 1.0;
        build.sprite_instances = vec![front, back];
        build.sprite_pick_indices = vec![(static_depth_key(2.0, 0.0, 0.0), 0),
            (static_depth_key(1.0, 0.0, 0.0), 1)];
        build.ground_instances = vec![GroundTileInstance::zeroed()];
        build.ground_pick_indices = vec![(0.0, 2)];
        let chunk = finish_rebuilt_static_chunk(build, 0, 1);
        let key = StaticChunkBatchKey { map_id: 0, gx: 1, gy: 2, scale: 1 };
        let mut cache = StaticChunkRenderCache::default();
        cache.chunks.insert(key, chunk);
        let batch = StaticChunkBatch { key, start: 0, count: 2 };
        let batches = RenderStaticChunkBatches { sprite: vec![batch],
            ground: vec![StaticChunkBatch { count: 1, ..batch }], ..Default::default() };
        let targets = cache.gpu_pick_targets(&batches);
        assert_eq!(targets, [vec![owner(2901, 0), owner(18910, -5)], vec![owner(6044, -5)]]);
        assert_eq!(cache.chunks[&key].sprite_instances[0].tile_x, 1.0);
    }

    #[test]
    fn wet_surface_like_tiles_keep_surface_depth_and_land_redirection() {
        let tile = item_tile_with_flags(
            TILE_FLAG_WET,
            udd_assets::tilemeta::TileMetaItemVisualKind::SurfaceLike,
        );

        assert!(static_tile_is_surface_like(Some(&tile), tile.is_wet()));
        assert!(static_tile_uses_tex_land_ec_surface_path(Some(&tile), tile.is_wet()));
    }

    #[test]
    fn cc_flat_render_gate_targets_wet_water_not_surface_floors() {
        // Real "slate roof": SURFACE | Background, authored SurfaceLike, NOT wet, elevated.
        // It is surface-like (would enter the EC land path) but must stay a CC billboard.
        let roof = item_tile_with_flags(
            TILE_FLAG_SURFACE | TILE_FLAG_BACKGROUND,
            udd_assets::tilemeta::TileMetaItemVisualKind::SurfaceLike,
        );
        assert!(static_tile_is_surface_like(Some(&roof), roof.is_wet()));
        assert!(!cc_static_tile_renders_flat(Some(&roof)));

        // Real shoreline water / "wave" statics carry IsWet -> lie flat.
        let water = item_tile_with_flags(
            TILE_FLAG_WET | TILE_FLAG_BACKGROUND,
            udd_assets::tilemeta::TileMetaItemVisualKind::SurfaceLike,
        );
        assert!(cc_static_tile_renders_flat(Some(&water)));

        assert!(!cc_static_tile_renders_flat(None));
    }

    #[test]
    fn cc_ground_diamond_requires_tile_sized_dry_background_without_volume() {
        let mut tile = item_tile_with_flags(TILE_FLAG_BACKGROUND | TILE_FLAG_SURFACE,
            udd_assets::tilemeta::TileMetaItemVisualKind::SurfaceLike);
        assert!(cc_ground_diamond(Some(&tile), 44.0, 44.0));
        assert!(!cc_ground_diamond(Some(&tile), 44.0, 88.0));
        assert!(!cc_ground_diamond(Some(&tile), 43.0, 44.0));
        // A floor tile of any art size (the radar dots', `emit_art_static_tile`).
        assert!(floor_tile(Some(&tile)));
        for excluded in [TILE_FLAG_ROOF, TILE_FLAG_BRIDGE, TILE_FLAG_FOLIAGE, TILE_FLAG_WET] {
            tile.flags = TILE_FLAG_BACKGROUND | TILE_FLAG_SURFACE | excluded;
            assert!(!cc_ground_diamond(Some(&tile), 44.0, 44.0));
            assert!(!floor_tile(Some(&tile)));
        }
        tile.flags = TILE_FLAG_BACKGROUND | TILE_FLAG_SURFACE;
        tile.height = 1;
        assert!(!cc_ground_diamond(Some(&tile), 44.0, 44.0));
        // A dock's planks stand 1 high.
        assert!(floor_tile(Some(&tile)));
        assert!(!cc_ground_diamond(None, 44.0, 44.0));
        assert!(!floor_tile(None));
    }

    #[test]
    fn wet_surface_like_ground_payload_does_not_force_ec_water_material() {
        let (material_payload, material_flags) = surface_like_ground_material_payload(None);

        assert_eq!(material_flags, 0);
        assert_eq!(material_payload, 0);
    }

    #[test]
    fn non_wet_surface_like_tiles_still_use_land_redirection() {
        let tile =
            item_tile_with_flags(0, udd_assets::tilemeta::TileMetaItemVisualKind::SurfaceLike);

        assert!(static_tile_uses_tex_land_ec_surface_path(Some(&tile), tile.is_wet()));
    }

    #[test]
    fn valid_texture_repetition_rejects_invalid_values() {
        assert_eq!(valid_texture_repetition(4.0), 4.0);
        assert_eq!(valid_texture_repetition(0.0), 1.0);
        assert_eq!(valid_texture_repetition(f32::NAN), 1.0);
    }

    #[test]
    fn walkable_sprite_art_takes_precedence_over_terrain_id_collisions() {
        let resolution = test_surface_like_resolution();
        for tile_graphic in [1874, 1993, 2880] {
            assert_eq!(
                resolve_ec_static_visual_kind(tile_graphic, true, false, Some(resolution)),
                StaticVisualKind::EcRegular { art_id: u32::from(tile_graphic) },
            );
        }
    }

    #[test]
    fn source_matched_liquid_shares_terrain_material_without_replacing_sprite_art() {
        let resolution = SurfaceLikeTexLandEcResolution {
            liquid_payload: Some(168),
            ..test_surface_like_resolution()
        };
        assert_eq!(
            resolve_ec_static_visual_kind(6038, false, true, Some(resolution)),
            StaticVisualKind::TexLandEc { resolution },
        );
        assert_eq!(surface_like_ground_material_payload(resolution.liquid_payload), (168, 1));
        assert_eq!(
            resolve_ec_static_visual_kind(6038, true, true, Some(resolution)),
            StaticVisualKind::EcRegular { art_id: 6038 },
        );
    }

    #[test]
    fn tileart_water_support_slot_uses_visible_terrain_material() {
        let primary = texture_ref_with_role(
            1000013,
            udd_assets::tilemeta::EcMaterialStableRole::BlendAlpha,
            udd_assets::tilemeta::TILEMETA_ITEM_TEXTURE_FLAG_PRIMARY_SELECTED,
        );
        let resolution = SurfaceLikeTexLandEcResolution {
            liquid_payload: Some(168),
            ..test_surface_like_resolution()
        };
        assert_eq!(
            resolve_ec_static_visual_kind(6038, false, tileart_surface_has_visible_primary(&[primary]), Some(resolution)),
            StaticVisualKind::TexLandEc { resolution },
        );
        // Without a terrain liquid the item draws its own art.
        assert_eq!(
            resolve_ec_static_visual_kind(6038, false, tileart_surface_has_visible_primary(&[primary]), None),
            StaticVisualKind::EcRegular { art_id: 6038 },
        );
        let base = texture_ref_with_role(200, udd_assets::tilemeta::EcMaterialStableRole::Base, 0);
        assert!(!tileart_surface_has_visible_primary(&[primary, base]));
        assert!(tileart_surface_has_visible_primary(&[base]));
        assert!(tileart_surface_has_visible_primary(&[]));
    }

    #[test]
    fn tileart_owned_surfaces_render_without_a_terrain_texture_copy() {
        assert_eq!(
            resolve_ec_static_visual_kind(1169, false, true, None),
            StaticVisualKind::EcSurface { art_id: 1169 },
        );
        assert_eq!(
            surface_like_static_world_anchor(StaticVisualKind::EcSurface { art_id: 1169 }, 10.0, 20.0),
            (10.0, 20.0),
        );
    }

    #[test]
    fn ec_camera_quad_uses_the_authored_flag_instead_of_wet_classification() {
        let solid = item_tile_with_flags(EC_CAMERA_QUAD_FLAG,
            udd_assets::tilemeta::TileMetaItemVisualKind::SurfaceLike);
        let wet = item_tile_with_flags(TILE_FLAG_WET,
            udd_assets::tilemeta::TileMetaItemVisualKind::SurfaceLike);
        assert!(ec_static_camera_quad(Some(&solid)));
        assert!(!ec_static_camera_quad(Some(&wet)));
        assert!(!ec_static_camera_quad(None));
    }

    #[test]
    fn without_an_ec_material_the_classic_wet_flag_picks_the_wet_render_path() {
        const ART_ID: u32 = 0x1797;
        let wet = item_tile_with_flags(TILE_FLAG_WET, udd_assets::tilemeta::TileMetaItemVisualKind::RegularArt);
        let dry = item_tile_with_flags(0, udd_assets::tilemeta::TileMetaItemVisualKind::RegularArt);
        for source in [None, Some(ClientTextureSource::Cc), Some(ClientTextureSource::Ec)] {
            assert!(static_tile_renders_wet(Some(&wet), None, ART_ID, source));
            assert!(!static_tile_renders_wet(Some(&dry), None, ART_ID, source));
            assert!(!static_tile_renders_wet(None, None, ART_ID, source));
        }
    }

    #[test]
    fn legacy_translucency_follows_original_foliage_and_source_dispatch() {
        use uocf::enhanced::tileart::TaeFlag;
        let tile = |flags| item_tile_with_flags(flags, udd_assets::tilemeta::TileMetaItemVisualKind::RegularArt);
        let wave = tile((TaeFlag::Translucent | TaeFlag::Wet).bits());
        let foliage = tile((TaeFlag::Translucent | TaeFlag::Foliage).bits());
        let surface = tile((TaeFlag::Translucent | TaeFlag::Surface).bits());
        let partial = tile((TaeFlag::Translucent | TaeFlag::PartialHue).bits());
        assert_eq!(TaeFlag::Foliage.bits(), 0x20000);
        assert_eq!(TaeFlag::Surface.bits(), 0x200);
        assert_eq!(static_sprite_opacity(Some(&wave), true), 0.75);
        assert_eq!(static_sprite_opacity(Some(&foliage), true), 0.25);
        assert_eq!(static_sprite_opacity(Some(&surface), true), 0.75);
        assert_eq!(static_sprite_opacity(Some(&partial), true), 0.75);
        assert_eq!(static_sprite_opacity(Some(&wave), false), 1.0);
        assert_eq!(static_sprite_opacity(Some(&tile(TaeFlag::Wet.bits())), true), 1.0);
        assert_eq!(static_sprite_opacity(Some(&tile(TaeFlag::Transparent.bits())), true), 1.0);
        assert_eq!(static_sprite_opacity(None, true), 1.0);
    }

    /// The cursor's inspector lists every static of a cell and says which of the map's are not drawn.
    #[test]
    fn a_map_static_is_drawn_if_the_chunk_in_view_of_its_cell_has_it() {
        const SWAMP: u16 = 0x3241;
        let key = StaticChunkBatchKey { map_id: 0, gx: 1, gy: 2, scale: 1 };
        let tile = StaticRenderTile { graphic: SWAMP, world_x: CHUNK_CELLS_DIM as f32,
            world_z: (2 * CHUNK_CELLS_DIM) as f32, z: 0, hue: 0 };
        let mut cache = StaticChunkRenderCache::default();
        cache.chunks.insert(key, CachedStaticChunk {
            pick_tiles: vec![StaticPickTile { tile, is_wet: false, owner: None }], ..Default::default() });
        assert!(!cache.draws_map_static(tile), "out of view");
        cache.last_visible_chunk_keys = vec![key];
        assert!(cache.draws_map_static(tile));
        assert!(!cache.draws_map_static(StaticRenderTile { z: 1, ..tile }), "left out");
        assert!(!cache.draws_map_static(StaticRenderTile { world_x: 0.0, ..tile }), "in another chunk");
        cache.chunks.get_mut(&key).unwrap().pick_tiles[0].owner = Some(owner_of(0));
        assert!(!cache.draws_map_static(tile), "a placed item alike");
    }

    #[test]
    fn picking_uses_only_current_batches_and_preserves_expanded_tile_data() {
        let visible = StaticChunkBatchKey { map_id: 0, gx: 2, gy: 3, scale: 1 };
        let other = StaticChunkBatchKey { gx: 20, ..visible };
        let expanded = StaticPickTile { tile: StaticRenderTile { graphic: 3240,
            world_x: 1046.0, world_z: 2253.0, z: -7, hue: 22 }, is_wet: false, owner: None };
        let mut cache = StaticChunkRenderCache::default();
        for key in [visible, other] {
            cache.chunks.insert(key, CachedStaticChunk { pick_tiles: vec![expanded],
                sprite_pick_indices: vec![0], ..Default::default() });
        }
        let mut batches = RenderStaticChunkBatches { sprite: vec![StaticChunkBatch {
            key: visible, start: 0, count: 1 }], ..Default::default() };
        assert_eq!(cache.gpu_pick_targets(&batches), [vec![expanded], Vec::new()]);
        batches.sprite.clear();
        assert_eq!(cache.gpu_pick_targets(&batches), [Vec::new(), Vec::new()]);
        batches.sprite.push(StaticChunkBatch { key: visible, start: 1, count: 1 });
        assert!(cache.gpu_pick_targets(&batches)[0].is_empty(), "invalid GPU indices must not select another object");
    }

    #[test]
    fn disabling_statics_clears_draw_batches_and_invalidates_output_reuse() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        let mut settings = crate::settings::load_from_files().expect("settings load");
        settings.world_rendering.enable_statics = false;
        let key = StaticChunkBatchKey { map_id: 0, gx: 1, gy: 2, scale: 1 };
        let batch = StaticChunkBatch { key, start: 0, count: 1 };
        let band = StaticBatchBand { key, band: 0, start: 0, count: 1, bounds: Default::default() };
        let mut cache = StaticChunkRenderCache::default();
        cache.last_visible_chunk_keys.push(key);
        cache.chunks.insert(key, CachedStaticChunk::default());
        world.insert_resource(settings);
        world.insert_resource(StaticsStoreRes(Vec::new()));
        world.insert_resource(SceneStateData { map_id: 0 });
        world.init_resource::<ZViewLimit>();
        world.init_resource::<CavesRes>();
        world.init_resource::<PlacedObjectsRes>();
        world.insert_resource(TileAtlas::new(Default::default(), 0));
        world.insert_resource(RenderZoom::default());
        world.insert_resource(SpriteArtPageAtlas(ArtPageAtlasSet::blank_for_tests()));
        world.insert_resource(GroundArtPageAtlas(ArtPageAtlasSet::blank_for_tests()));
        world.insert_resource(RenderStaticInstances(vec![SpriteInstance::zeroed()]));
        world.insert_resource(RenderStaticLandInstances(vec![GroundTileInstance::zeroed()]));
        world.insert_resource(RenderStaticChunkBatches { sprite: vec![batch], ground: vec![batch],
            sprite_bands: vec![band], ground_bands: vec![band] });
        world.insert_resource(cache);
        world.insert_resource(super::super::static_chunk_builder::StaticChunkBuilder::inline());
        world.init_resource::<StaticArtCollectDebugState>();
        world.init_resource::<StaticArtSourceState>();
        world.init_resource::<super::super::static_lights::RenderStaticLightInstances>();
        world.insert_resource(LandCoverMask::from_cells(&[(10, 10)]));
        world.run_system_once(sys_collect_visible_statics).unwrap();
        assert!(world.resource::<RenderStaticInstances>().0.is_empty());
        assert_eq!(*world.resource::<LandCoverMask>(), LandCoverMask::default());
        assert!(world.resource::<RenderStaticLandInstances>().0.is_empty());
        let batches = world.resource::<RenderStaticChunkBatches>();
        assert!(batches.sprite.is_empty() && batches.ground.is_empty());
        assert!(batches.sprite_bands.is_empty() && batches.ground_bands.is_empty());
        let cache = world.resource::<StaticChunkRenderCache>();
        assert!(cache.last_visible_chunk_keys.is_empty());
        assert!(cache.chunks.contains_key(&key), "decoded chunks remain reusable after enabling");
    }

    #[test]
    fn static_hue_payload_encodes_nonzero_hues() {
        assert_eq!(static_hue_payload(1), (1, STATIC_HUE_FLAG_APPLY));
        assert_eq!(static_hue_payload(0), (0, 0));
        assert_eq!(static_hue_payload(0x8001), (1, STATIC_HUE_FLAG_APPLY));
        assert_eq!(static_hue_payload(0x8000), (0, 0));
    }

    #[test]
    fn non_surface_like_ec_tiles_stay_on_regular_art_path() {
        let visual_kind = resolve_ec_static_visual_kind(196, false, false, None);

        assert_eq!(visual_kind, StaticVisualKind::EcRegular { art_id: 196 },);
    }

    #[test]
    fn statics_of_every_graphic_collect_as_themselves() {
        // Graphics from 0x4000 up are ordinary items in the map statics (thousands on maps 0, 1 and 5), never multis.
        for graphic in [7, 0x4000, 0x4007, 0xFFFF] {
            let source_tile = uocf::classic::statics::PackedStaticTile::new(graphic, 3, 4, 5, 9);

            assert_eq!(
                static_cell_tile(2, 3, source_tile),
                StaticRenderTile {
                    graphic,
                    world_x: 19.0,
                    world_z: 28.0,
                    z: 5,
                    hue: 9,
                },
            );
        }
    }

    #[test]
    fn depth_class_defaults_to_regular_without_metadata() {
        assert_eq!(resolve_static_depth_class(None, false), StaticDepthClass::Regular);
    }

    #[test]
    fn depth_class_promotes_surface_like_floor_tiles() {
        let tile =
            item_tile_with_flags(0, udd_assets::tilemeta::TileMetaItemVisualKind::SurfaceLike);

        assert_eq!(
            resolve_static_depth_class(Some(&tile), tile.is_wet()),
            StaticDepthClass::SurfaceLikeFloor,
        );
    }

    #[test]
    fn bridge_stone_and_stairs_retain_volume_depth_and_height_priority() {
        // Installed bridge fixture: stone 1872 and stair pieces 1874/1895. ClassicUO's +1 for a non-zero height.
        for (flags, height, priority) in [
            (0x04002600, 10, 16.0),
            (0x80002600, 5, 16.0),
            (0x2600, 5, 16.0),
        ] {
            let mut tile = item_tile_with_flags(
                flags,
                udd_assets::tilemeta::TileMetaItemVisualKind::SurfaceLike,
            );
            tile.height = height;
            assert!(static_tile_is_surface_like(Some(&tile), tile.is_wet()));
            let class = resolve_static_depth_class(Some(&tile), tile.is_wet());
            assert_eq!(class, StaticDepthClass::Regular);
            assert_eq!(resolve_priority_z_units(15, Some(&tile)), priority);
        }
    }

    #[test]
    fn depth_class_gives_roof_priority_over_surface_like_hint() {
        let tile = item_tile_with_flags(
            TILE_FLAG_ROOF,
            udd_assets::tilemeta::TileMetaItemVisualKind::SurfaceLike,
        );

        assert_eq!(
            resolve_static_depth_class(Some(&tile), tile.is_wet()),
            StaticDepthClass::Roof
        );
    }

    #[test]
    fn depth_class_gives_background_priority_over_roof_and_foliage() {
        let tile = item_tile_with_flags(
            TILE_FLAG_BACKGROUND | TILE_FLAG_ROOF | TILE_FLAG_FOLIAGE,
            udd_assets::tilemeta::TileMetaItemVisualKind::RegularArt,
        );

        assert_eq!(
            resolve_static_depth_class(Some(&tile), tile.is_wet()),
            StaticDepthClass::Background,
        );
    }

    #[test]
    fn depth_class_gives_roof_priority_over_foliage() {
        let tile = item_tile_with_flags(
            TILE_FLAG_ROOF | TILE_FLAG_FOLIAGE,
            udd_assets::tilemeta::TileMetaItemVisualKind::RegularArt,
        );

        assert_eq!(
            resolve_static_depth_class(Some(&tile), tile.is_wet()),
            StaticDepthClass::Roof
        );
    }

    #[test]
    fn depth_class_separates_background_and_foliage_tiles() {
        let background = item_tile_with_flags(
            TILE_FLAG_BACKGROUND,
            udd_assets::tilemeta::TileMetaItemVisualKind::RegularArt,
        );
        let foliage = item_tile_with_flags(
            TILE_FLAG_FOLIAGE,
            udd_assets::tilemeta::TileMetaItemVisualKind::RegularArt,
        );

        assert_eq!(
            resolve_static_depth_class(Some(&background), background.is_wet()),
            StaticDepthClass::Background,
        );
        assert_eq!(
            resolve_static_depth_class(Some(&foliage), foliage.is_wet()),
            StaticDepthClass::Foliage,
        );
    }

    #[test]
    fn depth_class_y_bias_keeps_surface_like_tiles_on_ground_bias() {
        assert_eq!(
            depth_class_y_bias(StaticDepthClass::SurfaceLikeFloor),
            GROUND_ART_Y_BIAS,
        );
    }

    #[test]
    fn depth_class_y_bias_keeps_non_surface_tiles_on_static_bias() {
        assert_eq!(
            depth_class_y_bias(StaticDepthClass::Regular),
            STATIC_ART_Y_BIAS,
        );
        assert_eq!(
            depth_class_y_bias(StaticDepthClass::Background),
            STATIC_ART_Y_BIAS,
        );
        assert_eq!(
            depth_class_y_bias(StaticDepthClass::Foliage),
            STATIC_ART_Y_BIAS,
        );
        assert_eq!(
            depth_class_y_bias(StaticDepthClass::Roof),
            STATIC_ART_Y_BIAS,
        );
    }

    #[test]
    fn depth_class_encoding_is_stable() {
        assert_eq!(StaticDepthClass::Regular.encoded(), 0);
        assert_eq!(StaticDepthClass::Background.encoded(), 1);
        assert_eq!(StaticDepthClass::Foliage.encoded(), 2);
        assert_eq!(StaticDepthClass::Roof.encoded(), 3);
        assert_eq!(StaticDepthClass::SurfaceLikeFloor.encoded(), 4);
    }

    #[test]
    fn priority_z_is_classicuo_z_with_its_adjustments() {
        let regular = |flags, height| {
            let mut tile = item_tile_with_flags(flags, udd_assets::tilemeta::TileMetaItemVisualKind::RegularArt);
            tile.height = height;
            resolve_priority_z_units(7, Some(&tile))
        };
        assert_eq!(resolve_priority_z_units(7, None), 7.0);
        // A flat item keeps its z: no default height of 10.
        assert_eq!(regular(0, 0), 7.0);
        // Any height adds one, not the height: a 20 z wall and a 1 z rug at one z tie on the z.
        assert_eq!(regular(0, 20), 8.0);
        assert_eq!(regular(0, 1), 8.0);
        assert_eq!(regular(TILE_FLAG_BACKGROUND, 0), 6.0);
        assert_eq!(regular(TILE_FLAG_BACKGROUND, 20), 7.0);
        // Bridge is not halved, Surface takes nothing.
        assert_eq!(regular(TILE_FLAG_BRIDGE, 12), 8.0);
        assert_eq!(regular(TILE_FLAG_SURFACE, 6), 8.0);
        assert_eq!(regular(TILE_FLAG_MULTI_MOVABLE, 0), 8.0);
    }

    #[test]
    fn surface_like_tables_keep_classicuo_priority() {
        // A table (Surface, height 6) at z 7 on a floor (Background | Surface, height 0) at z 7: the table in front.
        let mut table = item_tile_with_flags(TILE_FLAG_SURFACE, udd_assets::tilemeta::TileMetaItemVisualKind::SurfaceLike);
        table.height = 6;
        let floor = item_tile_with_flags(TILE_FLAG_BACKGROUND | TILE_FLAG_SURFACE,
            udd_assets::tilemeta::TileMetaItemVisualKind::SurfaceLike);
        assert_eq!(resolve_priority_z_units(7, Some(&table)), 8.0);
        assert_eq!(resolve_priority_z_units(7, Some(&floor)), 6.0);
    }

    // The highest and lowest priority z: UO z 127 with + 1 height and + 1 MultiMovable, land at -128 - 2.
    const TEST_PRIORITY_Z_MAX: f64 = 129.0;
    const TEST_PRIORITY_Z_MIN: f64 = -130.0;
    const TEST_TIE_LEVEL_MAX: u32 = 8;

    #[test]
    fn a_nearer_row_beats_any_priority_z() {
        for row in [0.0, 2.0, 4000.0, 11_262.0] {
            let far_highest = logical_draw_distance(row, TEST_PRIORITY_Z_MAX, TEST_TIE_LEVEL_MAX);
            let near_lowest = logical_draw_distance(row + 1.0, TEST_PRIORITY_Z_MIN, FLAT_TIE_LEVEL);
            assert!(near_lowest > far_highest, "row {row}: {near_lowest} <= {far_highest}");
        }
        // The keys of upright sprites (anchors one row apart) at the extremes.
        assert!(static_depth_key(101.0, 201.0, -128.0) > static_depth_key(100.0, 201.0, 128.0));
    }

    #[test]
    fn within_a_row_priority_z_then_tie_level_decide() {
        let row = 3000.0;
        assert!(logical_draw_distance(row, 8.0, FLAT_TIE_LEVEL) > logical_draw_distance(row, 7.0, TEST_TIE_LEVEL_MAX));
        assert!(logical_draw_distance(row, 7.0, 2) > logical_draw_distance(row, 7.0, 1));
        // Land at z 7 (priority 5) under a floor at z 7 (Background, 6) under a table at z 7 (8).
        assert!(logical_draw_distance(row, 6.0, FLAT_TIE_LEVEL) > logical_draw_distance(row, 5.0, FLAT_TIE_LEVEL));
        assert!(logical_draw_distance(row, 8.0, SPRITE_FIRST_TIE_LEVEL) > logical_draw_distance(row, 6.0, 0));
    }

    fn tie_level_test_sprite(tile_x: f32, tile_y: f32, priority_z_units: f32) -> SpriteInstance {
        SpriteInstance { tile_x, tile_y, priority_z_units, ..SpriteInstance::zeroed() }
    }

    #[test]
    fn later_statics_of_one_cell_and_priority_z_draw_nearer() {
        let mut instances = vec![
            tie_level_test_sprite(10.0, 20.0, 15.0),
            tie_level_test_sprite(10.0, 20.0, 15.0),
            tie_level_test_sprite(10.0, 20.0, 16.0),
            tie_level_test_sprite(10.0, 20.0, 15.0),
            tie_level_test_sprite(10.0, 20.0, 15.0),
            tie_level_test_sprite(10.0, 20.0, 15.0),
        ];
        assign_sprite_tie_levels(&mut instances);
        let levels: Vec<u32> = instances.iter().map(|instance| instance.sort_bias_ordinal()).collect();
        // Even x: levels 1, 3, 5, 7, the fifth sharing the last.
        assert_eq!(levels, [1, 3, 1, 5, 7, 7]);
        assert!(levels.iter().all(|level| (SPRITE_FIRST_TIE_LEVEL..=TEST_TIE_LEVEL_MAX).contains(level)));
    }

    #[test]
    fn equal_statics_of_neighbouring_cells_differ_by_x_parity_across_chunks() {
        // Bridge planks at raw (2820,991) and (2819,992) occupy adjacent 32-cell chunks: whichever batch draws first,
        // the odd cell's plank is the nearer.
        let plank = SpriteInstance {
            packed: SpriteInstanceBits { depth_class: StaticDepthClass::Background.encoded(), ..default() }.pack(),
            ..tie_level_test_sprite(2820.5, 992.5, 21.0) };
        let mut instances = [plank,
            SpriteInstance { tile_x: 2821.5, ..plank },
            SpriteInstance { tile_x: 2819.5, tile_y: 993.5, ..plank },
            SpriteInstance { tile_x: 2820.5, tile_y: 993.5, ..plank }];
        assign_sprite_tie_levels(&mut instances);
        assert_eq!(instances.map(|instance| instance.sort_bias_ordinal()), [1, 2, 2, 1]);
        // Reassembling cached chunks must not accumulate the previous levels.
        assign_sprite_tie_levels(&mut instances);
        assert_eq!(instances.map(|instance| instance.sort_bias_ordinal()), [1, 2, 2, 1]);
    }

    #[test]
    fn ec_camera_quads_take_the_ec_art_anchor_row() {
        let (x, z) = (10.0, 20.0);
        let (tile_x, tile_y) = sprite_depth_anchor(FLAT_QUAD_EC_CAMERA, x, z);
        assert_eq!((tile_x, tile_y), apply_static_world_anchor_translation(x, z));
        // Ahead of every land fragment of its own cell at its land's priority z (z - 2 under a static at z - 1).
        let land_front = logical_draw_distance(f64::from(x + z) + 2.0, 13.0, FLAT_TIE_LEVEL);
        assert!(static_depth_key(tile_x, tile_y, 14.0) > land_front);
        assert_eq!(sprite_depth_anchor(0, x, z), (x, z));
    }

    #[test]
    fn a_cells_surfaces_share_its_anchor_row_ahead_of_its_land() {
        let (x, z) = (10.0, 20.0);
        let anchor = cell_depth_anchor(x, z);
        assert_eq!(anchor, (x + 1.0, z + 1.0));
        for flat_quad in [FLAT_QUAD_CC_FLAT, FLAT_QUAD_EC_SURFACE] {
            assert_eq!(sprite_depth_anchor(flat_quad, x, z), anchor);
        }
        // A Background floor at the land's z (priority z - 1) over its own land (z - 2), and under the next row's land
        // however low.
        let floor = static_depth_key(anchor.0, anchor.1, 14.0);
        assert!(floor > static_depth_key(anchor.0, anchor.1, 13.0));
        let (next_x, next_z) = cell_depth_anchor(x + 1.0, z);
        assert!(static_depth_key(next_x, next_z, TEST_PRIORITY_Z_MIN as f32) > floor);
    }

    #[test]
    fn flat_quads_keep_tie_level_zero() {
        let flat = |flat_quad| SpriteInstance { packed: SpriteInstanceBits { flat_quad, ..default() }.pack(),
            ..tie_level_test_sprite(1.0, 2.0, 3.0) };
        let mut instances = [flat(FLAT_QUAD_CC_FLAT), flat(FLAT_QUAD_EC_SURFACE),
            tie_level_test_sprite(1.0, 2.0, 3.0)];
        assign_sprite_tie_levels(&mut instances);
        assert_eq!(instances.map(|instance| instance.sort_bias_ordinal()), [FLAT_TIE_LEVEL, FLAT_TIE_LEVEL, 2]);
    }

    #[test]
    fn sprite_instance_stride_stays_16_byte_aligned() {
        assert_eq!(std::mem::size_of::<SpriteInstance>(), 128);
    }

    #[test]
    fn ground_instance_stride_stays_16_byte_aligned() {
        assert_eq!(std::mem::size_of::<GroundTileInstance>(), 144);
    }

    /// A change of the settings starts a generation: the chunks built for the last one draw until built again.
    #[test]
    fn static_chunk_cache_builds_again_when_config_changes() {
        let key = StaticChunkBatchKey { map_id: 1, gx: 0, gy: 0, scale: 1 };
        let atlas = TileAtlas::new(Default::default(), 0);
        let caves = CavesRes::default();
        let placed = PlacedObjects::default();
        let mut cache = StaticChunkRenderCache::default();
        cache.sync_config(StaticChunkCacheConfig {
            art_pages: Default::default(),
            map_id: 1,
            dot_mode: false,
            art_source: Some(ClientTextureSource::Cc),
            land_style: StaticLandStyle::Unknown,
            effect_display: EffectDisplay::Frames,
            effect_frames: EffectFrameArt::Enhanced,
            static_art_local_light_signature: None,
            show_hidden_multi_parts: false,
            statics_revision: 0,
            terrain_sources_revision: 0,
        });
        cache.insert_built(key, CachedStaticChunk::default(), (atlas.content_revision, 0, 0),
            (&atlas, &caves, &placed), 1);
        assert!(cache.is_current(&key));

        assert!(cache.sync_config(StaticChunkCacheConfig {
            art_pages: Default::default(),
            map_id: 1,
            dot_mode: false,
            art_source: Some(ClientTextureSource::Cc),
            land_style: StaticLandStyle::Unknown,
            effect_display: EffectDisplay::Frames,
            effect_frames: EffectFrameArt::Enhanced,
            static_art_local_light_signature: None,
            show_hidden_multi_parts: false,
            statics_revision: 1,
            terrain_sources_revision: 0,
        }));

        assert!(cache.chunks.contains_key(&key) && !cache.is_current(&key));
        cache.insert_built(key, CachedStaticChunk::default(), (atlas.content_revision, 0, 0),
            (&atlas, &caves, &placed), 2);
        assert!(cache.is_current(&key));
        let config = |effect_display, effect_frames| static_chunk_cache_config(
            StaticCollectFrameConfig { effect_display, effect_frames, ..frame_config(ClientTextureSource::Ec) }, None,
            Default::default());
        let configs = EffectDisplay::ALL.map(|display| EffectFrameArt::ALL.map(|art| config(display, art))).concat();
        for (index, config) in configs.iter().enumerate() {
            assert!(!configs[..index].contains(config), "each choice of how the effects are drawn builds them again");
        }
        // Under another art, it goes at once.
        assert!(cache.sync_config(StaticChunkCacheConfig {
            art_pages: Default::default(),
            map_id: 1,
            dot_mode: false,
            art_source: Some(ClientTextureSource::Ec),
            land_style: StaticLandStyle::Unknown,
            effect_display: EffectDisplay::Frames,
            effect_frames: EffectFrameArt::Enhanced,
            static_art_local_light_signature: None,
            show_hidden_multi_parts: false,
            statics_revision: 1,
            terrain_sources_revision: 0,
        }));
        assert!(cache.chunks.is_empty());
    }

    #[test]
    fn static_chunk_cache_ignores_static_light_changes_when_local_lights_disabled() {
        let mut cache = StaticChunkRenderCache::default();
        cache.sync_config(StaticChunkCacheConfig {
            art_pages: Default::default(),
            map_id: 1,
            dot_mode: false,
            art_source: Some(ClientTextureSource::Cc),
            land_style: StaticLandStyle::Unknown,
            effect_display: EffectDisplay::Frames,
            effect_frames: EffectFrameArt::Enhanced,
            static_art_local_light_signature: None,
            show_hidden_multi_parts: false,
            statics_revision: 0,
            terrain_sources_revision: 0,
        });

        let key = StaticChunkBatchKey { map_id: 1, gx: 0, gy: 0, scale: 1 };
        let atlas = TileAtlas::new(Default::default(), 0);
        let caves = CavesRes::default();
        let placed = PlacedObjects::default();
        cache.insert_built(key, CachedStaticChunk::default(), (atlas.content_revision, 0, 0),
            (&atlas, &caves, &placed), 1);

        assert!(!cache.sync_config(StaticChunkCacheConfig {
            art_pages: Default::default(),
            map_id: 1,
            dot_mode: false,
            art_source: Some(ClientTextureSource::Cc),
            land_style: StaticLandStyle::Unknown,
            effect_display: EffectDisplay::Frames,
            effect_frames: EffectFrameArt::Enhanced,
            static_art_local_light_signature: None,
            show_hidden_multi_parts: false,
            statics_revision: 0,
            terrain_sources_revision: 0,
        }));

        assert!(cache.is_current(&key));
    }

    #[test]
    fn static_chunk_cache_tracks_static_light_changes_when_local_lights_enabled() {
        let mut cache = StaticChunkRenderCache::default();
        cache.sync_config(StaticChunkCacheConfig {
            art_pages: Default::default(),
            map_id: 1,
            dot_mode: false,
            art_source: Some(ClientTextureSource::Cc),
            land_style: StaticLandStyle::Unknown,
            effect_display: EffectDisplay::Frames,
            effect_frames: EffectFrameArt::Enhanced,
            static_art_local_light_signature: Some(0),
            show_hidden_multi_parts: false,
            statics_revision: 0,
            terrain_sources_revision: 0,
        });
        let key = StaticChunkBatchKey { map_id: 1, gx: 0, gy: 0, scale: 1 };
        let atlas = TileAtlas::new(Default::default(), 0);
        let caves = CavesRes::default();
        let placed = PlacedObjects::default();
        cache.insert_built(key, CachedStaticChunk::default(), (atlas.content_revision, 0, 0),
            (&atlas, &caves, &placed), 1);

        assert!(cache.sync_config(StaticChunkCacheConfig {
            art_pages: Default::default(),
            map_id: 1,
            dot_mode: false,
            art_source: Some(ClientTextureSource::Cc),
            land_style: StaticLandStyle::Unknown,
            effect_display: EffectDisplay::Frames,
            effect_frames: EffectFrameArt::Enhanced,
            static_art_local_light_signature: Some(1),
            show_hidden_multi_parts: false,
            statics_revision: 0,
            terrain_sources_revision: 0,
        }));

        assert!(!cache.is_current(&key));
    }

    #[test]
    fn unchanged_incomplete_static_retry_waits_for_atlas_state_change() {
        let chunk_key = StaticChunkBatchKey {
            map_id: 1,
            gx: 0,
            gy: 0,
            scale: 1,
        };
        let retry_signature = StaticAtlasRetrySignature {
            sprite_mapping_revision: 0,
            ground_mapping_revision: 0,
            sprite_resident_pages: 1,
            ground_resident_pages: 0,
            sprite_pending_pages: 1,
            ground_pending_pages: 0,
            sprite_active_layers: 4,
            ground_active_layers: 4,
        };
        let mut cache = StaticChunkRenderCache::default();
        cache.chunks.insert(chunk_key, CachedStaticChunk::default());
        cache.last_visible_chunk_keys = vec![chunk_key];
        cache.last_assembly = Some(StaticAssembly { signature: retry_signature, atlas_hits: 0, atlas_misses: 1,
            z_view: ZViewCut::NONE });

        assert!(should_skip_unchanged_incomplete_static_retry(
            &cache,
            true,
            false,
            retry_signature,
        ));

        let changed_retry_signature = StaticAtlasRetrySignature {
            sprite_pending_pages: 0,
            ..retry_signature
        };
        assert!(!should_skip_unchanged_incomplete_static_retry(
            &cache,
            true,
            false,
            changed_retry_signature,
        ));
    }

    /// An assembly that drew everything is complete until the atlas moves a page, or the z-view's cut changes: then the
    /// chunks assemble again, without being rebuilt.
    #[test]
    fn an_atlas_page_moving_assembles_the_chunks_again() {
        let chunk_key = StaticChunkBatchKey { map_id: 1, gx: 0, gy: 0, scale: 1 };
        let signature = StaticAtlasRetrySignature {
            sprite_mapping_revision: 3,
            ground_mapping_revision: 0,
            sprite_resident_pages: 1,
            ground_resident_pages: 0,
            sprite_pending_pages: 0,
            ground_pending_pages: 0,
            sprite_active_layers: 4,
            ground_active_layers: 4,
        };
        let mut cache = StaticChunkRenderCache::default();
        cache.chunks.insert(chunk_key, CachedStaticChunk::default());
        cache.last_visible_chunk_keys = vec![chunk_key];
        cache.last_assembly = Some(StaticAssembly { signature, atlas_hits: 1, atlas_misses: 0, z_view: ZViewCut::NONE });

        let decide = |signature, z_view| evaluate_static_collect_cache_decision(&cache, &[chunk_key], false, z_view,
            signature);
        let decision = decide(signature, ZViewCut::NONE);
        assert!(decision.visible_set_unchanged && decision.all_visible_chunks_complete);
        let moved = StaticAtlasRetrySignature { sprite_mapping_revision: 4, ..signature };
        let decision = decide(moved, ZViewCut::NONE);
        assert!(!decision.all_visible_chunks_complete && !decision.skip_unchanged_incomplete_retry);
        // So does a change of the z-view's cut.
        let decision = decide(signature, ZViewCut { max_z: 20, ..ZViewCut::NONE });
        assert!(!decision.visible_set_unchanged && !decision.skip_unchanged_incomplete_retry);
        assert_eq!(cache.chunks.len(), 1);
    }

    /// Assembling replaces the page slots with the pages' layers, leaves out the instances of pages not resident and
    /// those cut, marks those under a cover, and says which instances it kept, which picking follows. An instance keeps
    /// the animation it names.
    #[test]
    fn assembly_binds_page_slots_and_leaves_out_unresident_pages_and_cut_statics() {
        let instance = |layer, tile_x| SpriteInstance { layer, tile_x, ..SpriteInstance::zeroed() };
        let animated = item_record_bits(6);
        let instances = [instance(NO_ART_PAGE_SLOT, 0.0), instance(1, 1.0), instance(2 | animated, 2.0),
            instance(1, 3.0)];
        fn layer(instance: &mut SpriteInstance) -> &mut u32 { &mut instance.layer }
        fn flags(instance: &mut SpriteInstance) -> &mut u32 { &mut instance.is_wet_flags }
        let mut output = vec![instance(9, -1.0)];
        assert_eq!(append_drawn_instances(&instances, &[Some(0), Some(7), Some(5)], (layer, flags), |_| true,
            |index| index == 2, &mut output), (None, 0));
        assert_eq!(output.iter().map(|i| i.layer).collect::<Vec<_>>(), [9, 0, 7, 5 | animated, 7]);
        assert_eq!(output.iter().map(|i| i.is_wet_flags).collect::<Vec<_>>(), [0, 0, 0, STATIC_FLAG_COVERED, 0]);

        let mut output = Vec::new();
        let (kept, unbound) = append_drawn_instances(&instances, &[Some(0), Some(7), None], (layer, flags), |_| true,
            |_| false, &mut output);
        assert_eq!((kept.clone(), unbound), (Some(vec![0, 1, 3]), 1));
        assert_eq!(output.iter().map(|i| (i.layer, i.tile_x)).collect::<Vec<_>>(), [(0, 0.0), (7, 1.0), (7, 3.0)]);
        let mut cut_output = Vec::new();
        assert_eq!(append_drawn_instances(&instances, &[Some(0), Some(7), Some(5)], (layer, flags), |index| index != 0,
            |_| false, &mut cut_output), (Some(vec![1, 2, 3]), 0));

        let key = StaticChunkBatchKey { map_id: 0, gx: 0, gy: 0, scale: 1 };
        let pick = |graphic| StaticPickTile { tile: StaticRenderTile { graphic, world_x: 0.0, world_z: 0.0, z: 0,
            hue: 0 }, is_wet: false, owner: None };
        let mut cache = StaticChunkRenderCache::default();
        cache.chunks.insert(key, CachedStaticChunk { pick_tiles: (0..4).map(pick).collect(),
            sprite_pick_indices: vec![3, 2, 1, 0], ..Default::default() });
        cache.assembled_picks[0].insert(key, kept.unwrap());
        let batches = RenderStaticChunkBatches { sprite: vec![StaticChunkBatch { key, start: 0, count: 3 }],
            ..Default::default() };
        assert_eq!(cache.gpu_pick_targets(&batches)[0], [pick(3), pick(2), pick(0)]);
    }

    #[test]
    fn static_collect_path_counters_accumulate_paths_and_copies() {
        let mut debug_state = StaticArtCollectDebugState::default();

        record_static_collect_path(
            &mut debug_state,
            StaticArtCollectPath::CompleteFastPath,
            0,
            0,
        );
        record_static_collect_path(
            &mut debug_state,
            StaticArtCollectPath::IncompleteWaitFastPath,
            0,
            0,
        );
        record_static_collect_path(
            &mut debug_state,
            StaticArtCollectPath::SlowRebuild,
            11,
            7,
        );

        assert_eq!(debug_state.path_counters.complete_fast_path, 1);
        assert_eq!(debug_state.path_counters.incomplete_wait_fast_path, 1);
        assert_eq!(debug_state.path_counters.slow_rebuild, 1);
        assert_eq!(debug_state.path_counters.copied_sprite_instances, 11);
        assert_eq!(debug_state.path_counters.copied_ground_instances, 7);
    }

    fn test_static_light(
        hue_id: u16,
        color_rgb: [f32; 3],
    ) -> super::super::static_lights::StaticLightInstance {
        test_static_light_at(hue_id, color_rgb, 10.5, 20.5, 0.0)
    }

    fn test_static_light_at(
        hue_id: u16,
        color_rgb: [f32; 3],
        world_x: f32,
        world_z: f32,
        world_y: f32,
    ) -> super::super::static_lights::StaticLightInstance {
        super::super::static_lights::StaticLightInstance {
            key: super::super::static_lights::StaticLightKey {
                map_id: 1,
                tile_x: 10,
                tile_y: 20,
                z: 0,
                graphic: 100,
                light_id: 5,
                hue_id,
                placed: None,
            },
            light_id: 5,
            hue_id,
            color_rgb,
            intensity: crate::world::placed::NEUTRAL_LIGHT_INTENSITY,
            world_x,
            world_z,
            world_y,
            width_world: 2.0,
            height_world: 2.0,
            ceiling: None,
            cave_outside: false,
            dark: false,
        }
    }

    #[test]
    fn static_light_signature_changes_when_light_color_changes() {
        let warm = super::super::static_lights::RenderStaticLightInstances(vec![
            test_static_light(0, [1.0, 0.72, 0.42]),
        ]);
        let blue = super::super::static_lights::RenderStaticLightInstances(vec![
            test_static_light(0, [0.25, 0.5, 1.0]),
        ]);

        assert_ne!(static_light_signature(&warm, 1), static_light_signature(&blue, 1));
    }

    #[test]
    fn static_light_signature_changes_when_light_hue_changes() {
        let first = super::super::static_lights::RenderStaticLightInstances(vec![
            test_static_light(10, [1.0, 0.72, 0.42]),
        ]);
        let second = super::super::static_lights::RenderStaticLightInstances(vec![
            test_static_light(11, [1.0, 0.72, 0.42]),
        ]);

        assert_ne!(static_light_signature(&first, 1), static_light_signature(&second, 1));
    }

    /// The builder keeps a map's light signature while the lights stay unchanged, and works it out again when they or
    /// the map change.
    #[test]
    fn the_light_signature_is_kept_while_the_lights_hold() {
        const OTHER_MAP: u32 = 2;
        let warm = super::super::static_lights::RenderStaticLightInstances(vec![test_static_light(0, [1.0, 0.72, 0.42])]);
        let blue = super::super::static_lights::RenderStaticLightInstances(vec![test_static_light(0, [0.25, 0.5, 1.0])]);
        let mut builder = StaticChunkBuilder::inline();
        assert_eq!(builder.light_signature(1, &warm, true), static_light_signature(&warm, 1));
        // Unchanged lights: the kept signature, even given others.
        assert_eq!(builder.light_signature(1, &blue, false), static_light_signature(&warm, 1));
        assert_eq!(builder.light_signature(1, &blue, true), static_light_signature(&blue, 1));
        assert_eq!(builder.light_signature(OTHER_MAP, &blue, false), static_light_signature(&blue, OTHER_MAP));
    }

    /// The builder sends the same terrain parameters while their revision holds, and new ones after `set_sources` or
    /// from bases made anew.
    #[test]
    fn the_terrain_parameters_are_sent_again_when_their_revision_changes() {
        use crate::render::terrain::coverage::{EcTerrainBases, EcTerrainSources};
        let mut images = Assets::default();
        let mut bases = EcTerrainBases::new(&mut images, UVec2::ONE, EcTerrainSources::none());
        let mut builder = StaticChunkBuilder::inline();
        let first = builder.terrain(Some(&bases)).unwrap();
        assert!(std::sync::Arc::ptr_eq(&first, &builder.terrain(Some(&bases)).unwrap()));
        bases.set_sources(EcTerrainSources::none());
        let second = builder.terrain(Some(&bases)).unwrap();
        assert!(!std::sync::Arc::ptr_eq(&first, &second));
        let made_anew = EcTerrainBases::new(&mut images, UVec2::ONE, EcTerrainSources::none());
        assert!(!std::sync::Arc::ptr_eq(&second, &builder.terrain(Some(&made_anew)).unwrap()));
        assert!(builder.terrain(None).is_none());
    }

    fn unpack_local_light(packed: u32) -> [f32; 4] {
        std::array::from_fn(|channel| {
            ((packed >> (channel as u32 * LOCAL_LIGHT_CHANNEL_BITS)) & u32::from(u8::MAX)) as f32 / LOCAL_LIGHT_CHANNEL_MAX
        })
    }

    #[test]
    fn local_light_packs_red_in_the_low_byte() {
        assert_eq!(pack_local_light_rgba([1.0, 0.0, 0.0, 0.0]), 0x0000_00ff);
        assert_eq!(pack_local_light_rgba([0.0, 0.0, 0.0, 1.0]), 0xff00_0000);
        assert_eq!(pack_local_light_rgba([2.0, -1.0, 0.5, 0.0]), 0x0080_00ff);
    }

    #[test]
    fn static_art_local_light_sampling_requires_opt_in() {
        let lights = super::super::static_lights::RenderStaticLightInstances(vec![
            test_static_light_at(0, [1.0, 0.72, 0.42], 0.0, 0.0, 0.0),
        ]);

        assert_eq!(static_art_point_local_light_corners(false, &lights, 1, 0.0, 0.0, 0.0), [0; 4]);
        let lit = static_art_point_local_light_corners(true, &lights, 1, 0.0, 0.0, 0.0);
        assert!(unpack_local_light(lit[0])[3] > 0.0);
        assert!(lit.iter().all(|corner| *corner == lit[0]), "a dot is lit evenly");
    }

    /// A dark light lights no static: its place is lit by nothing.
    #[test]
    fn a_dark_light_lights_no_static() {
        let dark = super::super::static_lights::StaticLightInstance {
            dark: true,
            ..test_static_light_at(0, [1.0, 0.72, 0.42], 0.0, 0.0, 0.0)
        };
        let lights = super::super::static_lights::RenderStaticLightInstances(vec![dark]);
        assert_eq!(static_art_point_local_light_corners(true, &lights, 1, 0.0, 0.0, 0.0), [0; 4]);
    }

    #[test]
    fn billboard_local_light_corners_follow_the_quad_layout() {
        let bounds = StaticBillboardBounds {
            local_min_x: -4.0,
            local_max_x: 4.0,
            local_min_y: 0.0,
            local_max_y: 0.0,
        };
        // A light at the billboard's right end lights its right corners (x 1) only.
        let right = static_billboard_sample_world(0.0, 0.0, 0.0, bounds.local_max_x, 0.0);
        let lights = super::super::static_lights::RenderStaticLightInstances(vec![
            test_static_light_at(0, [1.0, 0.72, 0.42], right.0, right.1, right.2),
        ]);

        let corners = static_art_billboard_local_light_corners(true, &lights, 1, 0.0, 0.0, 0.0, bounds, false)
            .map(|corner| unpack_local_light(corner)[3]);
        assert_eq!(corners[0], 0.0);
        assert_eq!(corners[2], 0.0);
        assert!(corners[1] > 0.0 && corners[3] > 0.0);
    }

    #[test]
    fn flat_art_cards_take_their_corner_lights_on_the_ground_they_show() {
        let bounds = StaticBillboardBounds {
            local_min_x: 0.0,
            local_max_x: 0.0,
            local_min_y: 0.0,
            local_max_y: 4.0,
        };
        // The card's top shows the ground its height further back along the view ray.
        let view_ray = PlayerCamera::BASE_OFFSET_FROM_PLAYER;
        let shown = -view_ray * (bounds.local_max_y / view_ray.y);
        let lights = super::super::static_lights::RenderStaticLightInstances(vec![
            test_static_light_at(0, [1.0, 0.72, 0.42], shown.x, shown.z, 0.0),
        ]);
        let corners = |flat_art| {
            static_art_billboard_local_light_corners(true, &lights, 1, 0.0, 0.0, 0.0, bounds, flat_art)
                .map(|corner| unpack_local_light(corner)[3])
        };

        let flat = corners(true);
        assert!(flat[0] > 0.0 && flat[1] > 0.0, "the top corners show the lit ground");
        assert_eq!([flat[2], flat[3]], [0.0; 2]);
        assert_eq!(corners(false), [0.0; 4], "an upright card's top stands above its base, away from the light");
    }

    #[test]
    fn neighbouring_flat_statics_share_their_corner_lights() {
        let bounds = resolve_surface_like_ground_quad_bounds();
        let lights = super::super::static_lights::RenderStaticLightInstances(vec![
            test_static_light_at(0, [1.0, 0.72, 0.42], 1.3, 0.4, 0.0),
        ]);
        let west = static_art_ground_local_light_corners(true, &lights, 1, 0.0, 0.0, 0.0, bounds);
        let east = static_art_ground_local_light_corners(true, &lights, 1, 1.0, 0.0, 0.0, bounds);

        // The west tile's east edge (corners x 1) is the east tile's west edge (corners x 0): no seam between them.
        assert!(unpack_local_light(west[1])[3] > 0.0);
        assert_eq!(west[1], east[0]);
        assert_eq!(west[3], east[2]);
        assert_ne!(west[0], west[1], "the light falls off across a tile");
    }

    #[test]
    fn cc_flat_local_light_corners_lie_on_the_diagonal_basis() {
        let bounds = GroundQuadBounds {
            local_min_x: -1.0,
            local_max_x: 1.0,
            local_min_z: -1.0,
            local_max_z: 1.0,
        };
        // Corner (1, 0): right along the billboard axis, back (up-screen) along the flat forward axis.
        let corner = STATIC_BILLBOARD_RIGHT_XZ * bounds.local_max_x + CC_FLAT_QUAD_FORWARD_XZ * bounds.local_min_z;
        let lights = super::super::static_lights::RenderStaticLightInstances(vec![
            test_static_light_at(0, [1.0, 0.72, 0.42], corner.x, corner.y, 0.0),
        ]);

        let corners = static_art_cc_flat_local_light_corners(true, &lights, 1, 0.0, 0.0, 0.0, bounds)
            .map(|corner| unpack_local_light(corner)[3]);
        assert!(corners[1] > corners[0] && corners[1] > corners[2] && corners[1] > corners[3]);
    }

    /// The chunks that read changed land are stale: they draw until built again. A chunk built from land that changed
    /// before it arrived is stale from the start.
    #[test]
    fn static_chunk_cache_rebuilds_only_the_chunks_that_read_changed_land() {
        use crate::render::assets::tile_atlas::{AtlasParams, Rg16u};
        let mut atlas = TileAtlas::new(AtlasParams { page_texels: UVec2::splat(64), max_layers: 1, world_pages_x: 1,
            ..Default::default() }, 1);
        let (layer, _) = atlas.ensure_layer_for_page(IVec2::ZERO);
        let caves = CavesRes::default();
        let placed = PlacedObjects::default();
        let key = |gx| StaticChunkBatchKey { map_id: 1, gx, gy: 0, scale: 1 };
        let read = |min: (u32, u32), max: (u32, u32)| CachedStaticChunk {
            land_cells: Some(AtlasCells::new(UVec2::new(min.0, min.1), UVec2::new(max.0, max.1))),
            ..Default::default()
        };
        let stale = |cache: &StaticChunkRenderCache| {
            let mut stale = cache.chunks.iter().filter(|(_, chunk)| chunk.stale).map(|(key, _)| key.gx)
                .collect::<Vec<_>>();
            stale.sort();
            stale
        };
        let mut cache = StaticChunkRenderCache::default();
        // The first check has nothing to compare with.
        assert_eq!(cache.invalidate_changed_land(&atlas), 0);
        // The chunk at x 0..31 read the cells up to x 32, one cell into its east neighbour's land (a Classic ground
        // diamond on its last column); the chunk at x 32..63 read its own; the third read no land.
        let built_at = atlas.content_revision;
        cache.insert_built(key(0), read((0, 0), (32, 31)), (built_at, 0, 0), (&atlas, &caves, &placed), 1);
        cache.insert_built(key(1), read((32, 0), (63, 31)), (built_at, 0, 0), (&atlas, &caves, &placed), 1);
        cache.insert_built(key(2), CachedStaticChunk::default(), (built_at, 0, 0), (&atlas, &caves, &placed), 1);
        assert_eq!(cache.invalidate_changed_land(&atlas), 0);
        // The east neighbour's land loads after both: both read it, and draw until built again.
        atlas.enqueue_rg16u_block(layer, UVec2::new(32, 8), UVec2::splat(8), &[Rg16u::pack(3, 0, 4, false, 0); 64]);
        assert_eq!(cache.invalidate_changed_land(&atlas), 2);
        assert_eq!(stale(&cache), [0, 1]);
        assert_eq!(cache.chunks.len(), 3);
        // Built again; then land only the second read.
        let built_at = atlas.content_revision;
        cache.insert_built(key(0), read((0, 0), (32, 31)), (built_at, 0, 0), (&atlas, &caves, &placed), 1);
        cache.insert_built(key(1), read((32, 0), (63, 31)), (built_at, 0, 0), (&atlas, &caves, &placed), 1);
        atlas.enqueue_rg16u_block(layer, UVec2::new(40, 8), UVec2::splat(8), &[Rg16u::pack(3, 0, 4, false, 0); 64]);
        assert_eq!(cache.invalidate_changed_land(&atlas), 1);
        assert_eq!(stale(&cache), [1]);
        // Nothing changed: nothing more.
        assert_eq!(cache.invalidate_changed_land(&atlas), 0);
        // Built from the land before that change, it arrives stale.
        cache.insert_built(key(1), read((32, 0), (63, 31)), (built_at, 0, 0), (&atlas, &caves, &placed), 1);
        assert_eq!(stale(&cache), [1]);
        // Every cell changed: every chunk that read land is stale.
        atlas.clear_all_mappings();
        assert_eq!(cache.invalidate_changed_land(&atlas), 1);
        assert_eq!(stale(&cache), [0, 1]);
    }

    /// A store of placed objects whose map 0 is open, `PLACED_TEST_MAP_CELLS` cells square, of the client files' band,
    /// with tiledata of one item.
    fn placed_store() -> PlacedObjects {
        crate::world::placed::tests::store_of_map(PLACED_TEST_MAP_CELLS, 1)
    }

    const PLACED_TEST_MAP_CELLS: u32 = 96;

    /// The item 0 on map 0 at the cell `x`, `y` and z 0, hued `hue`.
    fn placed_item(x: u16, y: u16, hue: u16) -> crate::world::placed::PlacedObject {
        crate::world::placed::PlacedObject { hue, ..crate::world::placed::tests::item(0, x, y, 0, 0) }
    }

    /// A placed item draws as a static of its block, after the block's map statics, and its pick tile names it; two on
    /// one cell and z draw in the order they arrived, the later on top.
    #[test]
    fn placed_items_draw_after_their_blocks_statics_in_arrival_order() {
        // The test store's statics: the item 0 at z 0 on the first cell of each block (`store_of_chunks`).
        const CELL: (u16, u16) = (8, 8);
        const SPRITE_SIZE: [u16; 2] = [44, 44];
        let items = [udd_assets::tilemeta::TileMetaItemTile::zeroed()];
        let pages = ArtPageGeometry { page_sizes: [UVec2::splat(TEST_PAGE_SIZE); 2] };
        let shared = StaticBuildShared { tex_art_cc: Some(classic_art_package(&[(0, SPRITE_SIZE)])), tex_art_ec: None,
            tex_land_ec: None,
            tilemeta: Some(TileMetaPackageRes::new(Arc::new(tilemeta_package(&items, None))).unwrap()),
            tex_aux_ec: None, kingdom_reborn: None, static_lights: Default::default(), terrain: None, caves: None,
            player_cave: None, effect_items: None, art_pages: (pages, pages) };
        let mut placed = placed_store();
        let first = placed.place(placed_item(CELL.0, CELL.1, 1)).unwrap();
        let second = placed.place(placed_item(CELL.0, CELL.1, 2)).unwrap();
        let key = StaticChunkBatchKey { map_id: 0, gx: 0, gy: 0, scale: 1 };
        let cells = chunk_placed_cells(key)[0].unwrap();
        let land = LandSnapshot::new(&TileAtlas::new(Default::default(), 0), cells);
        let chunk = build_static_chunk(key, frame_config(ClientTextureSource::Cc), &shared, &land,
            &chunk_placed_tiles(&placed, key, false), PackageLand::default(),
            &mut crate::world::statics::tests::store_of_chunks(1), &mut Default::default());

        let blocks = CHUNK_STORAGE_BLOCKS_DIM * CHUNK_STORAGE_BLOCKS_DIM;
        assert_eq!(chunk.pick_tiles.len(), blocks as usize + 2, "each block's static, and the placed items");
        let on_cell = |tile: &&StaticPickTile| (tile.tile.world_x, tile.tile.world_z) == (8.0, 8.0);
        let emitted =
            chunk.pick_tiles.iter().filter(on_cell).map(|tile| (tile.owner, tile.tile.hue)).collect::<Vec<_>>();
        assert_eq!(emitted, [(None, 0), (Some(first), 1), (Some(second), 2)]);
        let drawn = chunk.sprite_pick_indices.iter().map(|&index| &chunk.pick_tiles[index]).filter(on_cell)
            .map(|tile| tile.owner).collect::<Vec<_>>();
        assert_eq!(drawn, [None, Some(first), Some(second)], "the instances keep the order on one cell and z");
    }

    /// Of equals on a cell and priority z, a multi's part draws behind the block's map static and a placed item in
    /// front, as in ClassicUO: the chunk emits them in that order and the tie levels rank them so, below the levels
    /// the mobiles take (render/mobiles/draw.rs). A part the client does not draw is left out unless asked for.
    #[test]
    fn a_multis_part_draws_behind_its_cells_statics_and_a_placed_item_in_front() {
        use crate::world::multis::MultiPart;
        use crate::world::placed::tests::{definitions, multi, store_of_map_with, HOUSE};
        // The test store's statics: the item 0 at z 0 on the first cell of each block (`store_of_chunks`).
        const CELL: (u16, u16) = (8, 8);
        const SPRITE_SIZE: [u16; 2] = [44, 44];
        let items = [udd_assets::tilemeta::TileMetaItemTile::zeroed()];
        let pages = ArtPageGeometry { page_sizes: [UVec2::splat(TEST_PAGE_SIZE); 2] };
        let shared = StaticBuildShared { tex_art_cc: Some(classic_art_package(&[(0, SPRITE_SIZE)])), tex_art_ec: None,
            tex_land_ec: None,
            tilemeta: Some(TileMetaPackageRes::new(Arc::new(tilemeta_package(&items, None))).unwrap()),
            tex_aux_ec: None, kingdom_reborn: None, static_lights: Default::default(), terrain: None, caves: None,
            player_cave: None, effect_items: None, art_pages: (pages, pages) };
        let parts = vec![MultiPart { item_id: 0, x: 0, y: 0, z: 0, drawn: true },
            MultiPart { item_id: 0, x: 0, y: 0, z: 0, drawn: false }];
        let mut placed = store_of_map_with(PLACED_TEST_MAP_CELLS, 1, Some(definitions(parts)));
        let item = placed.place(placed_item(CELL.0, CELL.1, 1)).unwrap();
        // Placed after the item, the multi's part still draws before it.
        let house = crate::world::placed::PlacedObject { hue: 2, ..multi(0, CELL.0, CELL.1, 0, HOUSE) };
        let house = placed.place(house).unwrap();
        let key = StaticChunkBatchKey { map_id: 0, gx: 0, gy: 0, scale: 1 };
        let land = LandSnapshot::new(&TileAtlas::new(Default::default(), 0), chunk_placed_cells(key)[0].unwrap());
        let build = |show_hidden| {
            let frame = StaticCollectFrameConfig { show_hidden_multi_parts: show_hidden,
                ..frame_config(ClientTextureSource::Cc) };
            build_static_chunk(key, frame, &shared, &land, &chunk_placed_tiles(&placed, key, show_hidden),
                PackageLand::default(), &mut crate::world::statics::tests::store_of_chunks(1), &mut Default::default())
        };
        let on_cell = |tile: &StaticPickTile| (tile.tile.world_x, tile.tile.world_z) == (8.0, 8.0);
        let drawn = |chunk: &CachedStaticChunk| chunk.sprite_pick_indices.iter().map(|&index| &chunk.pick_tiles[index])
            .filter(|tile| on_cell(tile)).map(|tile| (tile.owner, tile.tile.hue)).collect::<Vec<_>>();
        let mut chunk = build(false);
        assert_eq!(drawn(&chunk), [(Some(house), 2), (None, 0), (Some(item), 1)]);
        assert_eq!(drawn(&build(true)), [(Some(house), 2), (Some(house), 2), (None, 0), (Some(item), 1)]);
        // Their tie levels: one rank apart, in that order, each the rank's second level as the instances' anchor x is
        // odd (`cell_depth_anchor`).
        assign_sprite_tie_levels(&mut chunk.sprite_instances);
        let levels = chunk.sprite_instances.iter().zip(&chunk.sprite_pick_indices)
            .filter(|&(_, &index)| on_cell(&chunk.pick_tiles[index])).map(|(instance, _)| instance.sort_bias_ordinal())
            .collect::<Vec<_>>();
        assert_eq!(levels, [2, 4, 6]);
    }

    /// The chunks that read the placed tiles of changed cells are stale: a chunk reads its own cells and the block west
    /// and north of them, but not the block diagonally north-west (`chunk_placed_cells`), on its own map. A chunk built
    /// from the store before a change arrives stale.
    #[test]
    fn static_chunk_cache_rebuilds_only_the_chunks_that_read_changed_placed_cells() {
        let atlas = TileAtlas::new(Default::default(), 0);
        let land_revision = atlas.content_revision;
        let caves = CavesRes::default();
        let mut placed = placed_store();
        let key = |map_id, gx| StaticChunkBatchKey { map_id, gx, gy: 0, scale: 1 };
        let read = |key| CachedStaticChunk { placed_cells: chunk_placed_cells(key), ..Default::default() };
        let stale = |cache: &StaticChunkRenderCache| {
            let mut stale = cache.chunks.iter().filter(|(_, chunk)| chunk.stale)
                .map(|(key, _)| (key.map_id, key.gx, key.gy)).collect::<Vec<_>>();
            stale.sort();
            stale
        };
        let mut cache = StaticChunkRenderCache::default();
        // The first check has nothing to compare with.
        assert_eq!(cache.invalidate_changed_placed(&placed), 0);
        // Map 0's chunks at x 0..31, 32..63 and 64..95, and one of map 1 over the same cells as the second.
        let built_at = placed.revision();
        for key in [key(0, 0), key(0, 1), key(0, 2), key(1, 1)] {
            cache.insert_built(key, read(key), (land_revision, 0, built_at), (&atlas, &caves, &placed), 1);
        }
        assert_eq!(cache.invalidate_changed_placed(&placed), 0);
        // An item on the block at x 40..47: only map 0's second chunk read it.
        let item = placed.place(placed_item(40, 0, 0)).unwrap();
        assert_eq!(cache.invalidate_changed_placed(&placed), 1);
        assert_eq!(stale(&cache), [(0, 1, 0)]);
        // Nothing changed: nothing more.
        assert_eq!(cache.invalidate_changed_placed(&placed), 0);
        // Built from the store before that change, it arrives stale; built from it after, it is current.
        cache.insert_built(key(0, 1), read(key(0, 1)), (land_revision, 0, built_at), (&atlas, &caves, &placed), 1);
        assert_eq!(stale(&cache), [(0, 1, 0)]);
        cache.insert_built(key(0, 1), read(key(0, 1)), (land_revision, 0, placed.revision()), (&atlas, &caves, &placed),
            1);
        assert!(stale(&cache).is_empty());
        // Moved to the block at x 56..63, the second chunk's last and west of the third: both read it.
        placed.move_to(item, 0, 60, 0, 0).unwrap();
        assert_eq!(cache.invalidate_changed_placed(&placed), 2);
        assert_eq!(stale(&cache), [(0, 1, 0), (0, 2, 0)]);

        // A row of chunks south of the first: an item on the first chunk's last block, at x and y 24..31, is read by
        // its own chunk, the chunk east of it (the west strip) and the chunk south of it (the north strip), but not by
        // the chunk south-east, whose diagonal it is.
        let south = |gx| StaticChunkBatchKey { gy: 1, ..key(0, gx) };
        let revision = placed.revision();
        for key in [key(0, 0), key(0, 1), key(0, 2), south(0), south(1)] {
            cache.insert_built(key, read(key), (land_revision, 0, revision), (&atlas, &caves, &placed), 1);
        }
        assert_eq!(cache.invalidate_changed_placed(&placed), 0);
        placed.place(placed_item(28, 28, 0)).unwrap();
        assert_eq!(cache.invalidate_changed_placed(&placed), 3);
        assert_eq!(stale(&cache), [(0, 0, 0), (0, 0, 1), (0, 1, 0)]);
        // The first row has no north strip.
        assert_eq!(chunk_placed_cells(key(0, 1))[1], None);
    }

    /// The chunks that read the caves of changed cells are stale: they draw until built again. A chunk built from caves
    /// that changed before it arrived is stale from the start; a change of every cell, the player entering a cave, makes
    /// every chunk that read caves stale.
    #[test]
    fn static_chunk_cache_rebuilds_only_the_chunks_that_read_changed_caves() {
        use std::collections::HashSet;
        let atlas = TileAtlas::new(Default::default(), 0);
        let land_revision = atlas.content_revision;
        let mut caves = CavesRes::default();
        let placed = PlacedObjects::default();
        let key = |gx| StaticChunkBatchKey { map_id: 1, gx, gy: 0, scale: 1 };
        let read = |min: (u32, u32), max: (u32, u32)| CachedStaticChunk {
            cave_cells: Some(AtlasCells::new(UVec2::new(min.0, min.1), UVec2::new(max.0, max.1))),
            ..Default::default()
        };
        let stale = |cache: &StaticChunkRenderCache| {
            let mut stale = cache.chunks.iter().filter(|(_, chunk)| chunk.stale).map(|(key, _)| key.gx)
                .collect::<Vec<_>>();
            stale.sort();
            stale
        };
        let mut cache = StaticChunkRenderCache::default();
        // The first check has nothing to compare with.
        assert_eq!(cache.invalidate_changed_caves(&caves), 0);
        // The chunks at x 0..31 and 32..63 read their own cells' caves; the third has no statics.
        let built_at = caves.revision();
        cache.insert_built(key(0), read((0, 0), (31, 31)), (land_revision, built_at, 0), (&atlas, &caves, &placed), 1);
        cache.insert_built(key(1), read((32, 0), (63, 31)), (land_revision, built_at, 0), (&atlas, &caves, &placed), 1);
        cache.insert_built(key(2), CachedStaticChunk::default(), (land_revision, built_at, 0),
            (&atlas, &caves, &placed), 1);
        assert_eq!(cache.invalidate_changed_caves(&caves), 0);
        // A cave found over the 8x8 block at x 40..47: only the second chunk read it.
        caves.record_change_for_tests(Some(HashSet::from([(5, 1)])));
        assert_eq!(cache.invalidate_changed_caves(&caves), 1);
        assert_eq!(stale(&cache), [1]);
        // Nothing changed: nothing more.
        assert_eq!(cache.invalidate_changed_caves(&caves), 0);
        // Built from the caves before that change, it arrives stale; built from them after, it is current.
        cache.insert_built(key(1), read((32, 0), (63, 31)), (land_revision, built_at, 0), (&atlas, &caves, &placed), 1);
        assert_eq!(stale(&cache), [1]);
        cache.insert_built(key(1), read((32, 0), (63, 31)), (land_revision, caves.revision(), 0),
            (&atlas, &caves, &placed), 1);
        assert!(stale(&cache).is_empty());
        // Every cell changed: every chunk that read caves is stale.
        caves.record_change_for_tests(None);
        assert_eq!(cache.invalidate_changed_caves(&caves), 2);
        assert_eq!(stale(&cache), [0, 1]);
    }

    #[test]
    fn static_chunk_cache_prunes_after_hysteresis_window() {
        let mut cache = StaticChunkRenderCache::default();
        cache.chunks.insert(
            StaticChunkBatchKey {
                map_id: 1,
                gx: 0,
                gy: 0,
                scale: 1,
            },
            CachedStaticChunk {
                last_visible_tick: 1,
                ..Default::default()
            },
        );

        cache.prune_stale(1 + STATIC_CHUNK_CACHE_HYSTERESIS_TICKS + 1);

        assert!(cache.chunks.is_empty());
    }
}
