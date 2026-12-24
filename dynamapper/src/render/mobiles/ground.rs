//! The ground around a mobile, where the art shader finds the cell each pixel below its anchor lies on
//! (art/mobile_ground.wesl `mobile_ground_hit`, art/depth.wesl `mobile_fragment_view_z`): the land as drawn and the
//! Background floors and carpets, each a rise over the mobile's z up to `MOBILE_GROUND_REACH_Z`, and the statics
//! standing on each cell at a priority z under the mobile's.
//!
//! A pixel's line of sight meets the ground where the ground is drawn: on flat ground at the mobile's z where it
//! reaches that z, on a carpet a z higher or on land rising in front as soon as it reaches them. Taken on a plane over
//! the base instead, the pixel lay a little nearer everywhere: no seam of the land or a rug in front over the legs, but
//! the foot of a post or a trunk in front under a hoof on flat ground. Read where the ground is, neither happens.
//!
//! The pixel lies on that cell at the mobile's priority z (z + 1), over the flat items there and under what stands
//! there at the mobile's z. A Background static with height, a post or a tree, stands at its own z (ClassicUO's
//! priority: z - 1 + 1), under the mobile's: on its cell the pixel lies at that priority instead, tie level 0, under
//! the static (tie levels 1 and up). Without it the post cut the hoof behind it in two: the pixels meeting the ground
//! on the mobile's own cell kept the card's depth, a row behind the post, those meeting it on the post's cell lay over
//! it (the daemon at 1458,1622 west of the Britain post, 4f47f8df). So does a static standing however far under the
//! mobile's z whose top reaches over it, a tower's top rising out of a pit in front of a dragon's claws (Ter Mur,
//! 1003,3840: 31 z under the dragon's), unless a floor or the land of its cell at the mobile's level is drawn over it
//! there: then the pixel lies on that surface, over what pokes through it from below.
//!
//! The cells read reach as far as the mobile's frames do below their anchor (`MobileGroundWindow`): 16 along x and y
//! for most bodies, up to 32 for the largest. Their codes go to the GPU in the mobiles' ground words, a buffer beside
//! their instances, which carry only where theirs start (`MobileGroundHeader`).
//!
//! The ground is read when the mobile's cell, z or map changes, the cells its frames reach do, or the map data, the
//! caves drawn on those cells, the z-view's limit on the land or the statics' art source does.

use std::collections::HashMap;
use bevy::prelude::*;
use bytemuck::{Pod, Zeroable};
use crate::content::{MapPlanesRes, TileMetaPackageRes};
use crate::render::assets::tile_atlas::AtlasCells;
use crate::render::scene::{SceneStateData, VisibleLandChunkTargets};
use crate::render::statics::static_placement::{resolve_priority_z_units, CC_TILE_PIXEL_WIDTH, CC_WORLD_Y_PER_PIXEL};
use crate::render::statics::static_source::StaticArtSourceState;
use crate::settings::{ClientTextureSource, Settings};
use crate::world::caves::CavesRes;
use crate::world::coords::{scale_bevy_units_to_uo_z, UO_Z_TO_WORLD_SCALE};
use crate::world::mobile_motion::DIRECTION_COUNT;
use crate::world::placed::PlacedObjectsRes;
use crate::world::statics::StaticsStoreRes;
use crate::world::z_view::{average_land_z, visit_region_statics, PackageLand, ZViewLimit};
use uocf::enhanced::tileart::TaeFlag;
use super::clips::{AnimPackages, AnimSource};
use super::draw::{mobile_depth_cell, MobileAppearance};
use super::placement::CELL_CENTRE_ABOVE_NEAR_VERTEX_PX;
use super::upscales::package_of;
use super::{MobileAnimPackages, MobileClipChoice, MobileOnMap};

/// The cells the ground reads at least, from the mobile's along x and y: from `MOBILE_GROUND_FIRST_CELL_OFFSET` behind
/// it to `MOBILE_GROUND_LAST_CELL_OFFSET` in front, as far as a frame's pixels 120 below its anchor and 120 to either
/// side reach the ground. A larger frame reads as far as its pixels reach (`MobileGroundWindow::reaching`). Past the
/// cells read the ground lies flat at the mobile's z.
const MOBILE_GROUND_FIRST_CELL_OFFSET: i32 = -5;
const MOBILE_GROUND_LAST_CELL_OFFSET: i32 = 10;
/// The cells along a side of the ground read for a frame no larger than that.
pub const MOBILE_GROUND_DIM: i32 = MOBILE_GROUND_LAST_CELL_OFFSET - MOBILE_GROUND_FIRST_CELL_OFFSET + 1;
/// The farthest cells read behind the mobile and in front of it along x and y: past those the largest bodies' frames
/// reach (the stygian dragon 826's, the largest, from 9 cells behind to 15 in front, margins included), the nearest
/// cells kept for a larger frame. At most 32 cells along a side, a ground of at most 384 words.
const MOBILE_GROUND_MOST_CELLS_BEHIND: i32 = 10;
const MOBILE_GROUND_MOST_CELLS_IN_FRONT: i32 = 21;
// The largest ground, its cells and their far corners, lies on at most 2 x 2 package chunks
// (`PACKAGE_LAND_CHUNKS_PER_READER`).
const _: () = assert!(MOBILE_GROUND_MOST_CELLS_BEHIND + MOBILE_GROUND_MOST_CELLS_IN_FRONT + 1
    <= crate::world::maps::PACKAGE_CHUNK_CELL_DIM as i32);
/// How many cells past those a frame's pixels meet flat ground on a larger frame's ground reaches, on either side: the
/// far corners of the cells, and the longer lines of sight of the perspective camera.
const MOBILE_GROUND_WINDOW_MARGIN_CELLS: i32 = 2;
/// The screen pixels a z rises by.
const SCREEN_PX_PER_Z: f32 = UO_Z_TO_WORLD_SCALE / CC_WORLD_Y_PER_PIXEL;
/// How high over the mobile's z the ground is read (art/depth.wesl `MOBILE_GROUND_REACH_Z`): higher land is read as
/// this high, higher floors not at all; either covers the pixels whatever the cell they lie on.
pub const MOBILE_GROUND_REACH_Z: i32 = 2;
/// The bits of a cell's code and of its standing code, and how many of each a word holds (`MobileGround::words`).
const GROUND_CELL_BITS: usize = 4;
const GROUND_CELLS_PER_WORD: usize = u32::BITS as usize / GROUND_CELL_BITS;
const GROUND_STANDING_BITS: usize = 8;
const GROUND_STANDING_PER_WORD: usize = u32::BITS as usize / GROUND_STANDING_BITS;
/// How far under the mobile's z the priority z of a static standing on a cell is read (`ground_standing_code`): as far
/// as one stands. Its priority z is at least its z (ClassicUO's: Background z - 1, with height + 1), and its top, at most
/// `u8::MAX` over its z, reaches over the mobile's z, so it lies at most 254 under it: + 1, the largest code of 8 bits.
const MOBILE_GROUND_STANDING_DEPTH: i32 = (1 << GROUND_STANDING_BITS) - 2;
/// The priority z of a Background floor and of the land over their z (ClassicUO's; art/depth.wesl
/// `LAND_PRIORITY_Z_OFFSET`, of the land's average z): the surfaces drawn over a static standing on their cell at a
/// lower priority z.
const FLOOR_PRIORITY_Z_OFFSET: i32 = -1;
const LAND_PRIORITY_Z_OFFSET: i32 = -2;
/// The land code of a cell whose land is not drawn, and where a cell's floors sit in its code (`ground_cell_code`).
const GROUND_LAND_HIDDEN: u32 = 3;
const GROUND_FLOOR_SHIFT: usize = 2;
/// `MobileGroundHeader::flags`: the ground is read; the floors' art reaches past their cells.
const GROUND_PRESENT: u32 = 1;
const GROUND_FLOORS_OVERHANG: u32 = 2;
/// The statics that are ground: the floors, carpets and cave floors, lying flat (of height 0).
const FLOOR_FLAGS: u64 = TaeFlag::Background.bits() | TaeFlag::Surface.bits();
const NEVER_DRAWN_FLAGS: u64 = TaeFlag::NoDraw.bits();

/// The ground around a mobile as its instances carry it (art/art_bindings.wesl `MobileGroundHeader`): the first of its
/// `dim` x `dim` cells, the z its rises count from, its flags, and the words of the mobiles' ground words
/// (art/art_bindings.wesl `mobile_ground_words`) where its cells' codes (`ground_cell_code`, 8 a word) and the codes of
/// what stands on them (`ground_standing_code`, 4 a word) start, each along x then y. All zero, it is not read: the
/// shader takes flat ground at the base.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct MobileGroundHeader {
    pub first_cell: [i32; 2],
    pub base_z: f32,
    pub flags: u32,
    pub dim: u32,
    pub cells: u32,
    pub standing: u32,
    pub _pad: u32,
}

/// The ground around a mobile (`read_mobile_ground`): its header, whose `cells` and `standing` count from the first of
/// its `words`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MobileGround {
    pub header: MobileGroundHeader,
    pub words: Vec<u32>,
}

impl MobileGround {
    /// The header of this ground, its words appended to `words`, the mobiles' ground words of a frame: the default for a
    /// ground not read, which takes none.
    pub fn place(&self, words: &mut Vec<u32>) -> MobileGroundHeader {
        if self.header.flags & GROUND_PRESENT == 0 {
            return MobileGroundHeader::default();
        }
        let start = words.len() as u32;
        words.extend_from_slice(&self.words);
        MobileGroundHeader { cells: self.header.cells + start, standing: self.header.standing + start, ..self.header }
    }
}

/// A cell's code: the land's rise over the base at the cell's top corner in bits 0 and 1, clamped to 0 to
/// `MOBILE_GROUND_REACH_Z`, or `GROUND_LAND_HIDDEN` where the cell's land is not drawn; in bits 2 and 3 the highest
/// rise of its floors within reach, + 1, or 0 for none.
fn ground_cell_code(land_rise: Option<i32>, floor_rise: Option<i32>) -> u32 {
    let land = land_rise.map_or(GROUND_LAND_HIDDEN, |rise| rise.clamp(0, MOBILE_GROUND_REACH_Z) as u32);
    let floors = floor_rise.map_or(0, |rise| rise as u32 + 1);
    land | floors << GROUND_FLOOR_SHIFT
}

/// A cell's standing code: how far under the mobile's z lies the lowest priority z of the statics standing on it
/// (0 to `MOBILE_GROUND_STANDING_DEPTH`), + 1, or 0 for none.
fn ground_standing_code(deepest_drop: Option<i32>) -> u32 {
    deepest_drop.map_or(0, |drop| drop as u32 + 1)
}

/// How far a mobile's frames reach around its anchor, in screen pixels (x right, y down).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameReach {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

impl FrameReach {
    fn union(self, other: Self) -> Self {
        Self { left: self.left.min(other.left), right: self.right.max(other.right), top: self.top.min(other.top),
            bottom: self.bottom.max(other.bottom) }
    }

    /// The reach with the anchor moved by `offset_px` (x right, y down): a layer's offset.
    fn moved(self, (x, y): (f32, f32)) -> Self {
        Self { left: self.left + x, right: self.right + x, top: self.top + y, bottom: self.bottom + y }
    }
}

/// The cells of the ground read around a mobile: `dim` along x and y from `first` off the mobile's cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MobileGroundWindow {
    pub first: i32,
    pub dim: i32,
}

impl Default for MobileGroundWindow {
    fn default() -> Self {
        Self { first: MOBILE_GROUND_FIRST_CELL_OFFSET, dim: MOBILE_GROUND_DIM }
    }
}

impl MobileGroundWindow {
    /// The cells read for frames reaching `reach`: as far as the pixels below the anchor meet flat ground at the
    /// mobile's z, their lines of sight from `MOBILE_GROUND_REACH_Z` over it down, and `MOBILE_GROUND_WINDOW_MARGIN_CELLS`
    /// past that; never fewer than the default's, nor farther than `MOBILE_GROUND_MOST_CELLS_BEHIND` and
    /// `MOBILE_GROUND_MOST_CELLS_IN_FRONT`. The pixels above the anchor meet it behind the mobile, where they keep their
    /// card's depth.
    pub fn reaching(reach: Option<FrameReach>) -> Self {
        let (mut first, mut last) = (MOBILE_GROUND_FIRST_CELL_OFFSET, MOBILE_GROUND_LAST_CELL_OFFSET);
        if let Some(reach) = reach.filter(|reach| reach.bottom > 0.0) {
            // A pixel `right` px right of the anchor and `below` px below it meets flat ground on the cell
            // cell(right + below), cell(below - right) off the mobile's, the anchor on its centre.
            let cell = |along: f32| ((along + CELL_CENTRE_ABOVE_NEAR_VERTEX_PX) / CC_TILE_PIXEL_WIDTH).floor() as i32;
            let top = reach.top.max(0.0);
            let bottom = reach.bottom + MOBILE_GROUND_REACH_Z as f32 * SCREEN_PX_PER_Z;
            let lowest = cell(reach.left + top).min(cell(top - reach.right));
            let highest = cell(reach.right + bottom).max(cell(bottom - reach.left));
            first = first.min(lowest - MOBILE_GROUND_WINDOW_MARGIN_CELLS).max(-MOBILE_GROUND_MOST_CELLS_BEHIND);
            // The far corners of the highest cells, which their land reads, too.
            last = last.max(highest + 1 + MOBILE_GROUND_WINDOW_MARGIN_CELLS).min(MOBILE_GROUND_MOST_CELLS_IN_FRONT);
        }
        Self { first, dim: last - first + 1 }
    }
}

/// A static with height around a mobile (`read_mobile_ground`): its cell, its priority z (static_placement.rs
/// `resolve_priority_z_units`, ClassicUO's) and the z of its top, its z and its height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StandingStatic {
    pub x: i32,
    pub y: i32,
    pub priority_z: i32,
    pub top_z: i32,
}

/// The ground around the mobile on the cell (`x`, `y`) at `z`, the cells of `window`: `land_z` the z of a cell's top
/// corner as drawn, `None` where its land is not; `floors` the cell and z of each floor around; `standing` the statics
/// with height around, of which those count whose top reaches over `z` and whose priority z is not over it, unless a
/// floor or the land of their cell within `MOBILE_GROUND_REACH_Z` of `z` is drawn over them (its priority z over
/// theirs); `floors_overhang` whether the floors' art reaches past their cells.
#[allow(clippy::too_many_arguments)]
pub fn read_mobile_ground(x: i32, y: i32, z: i32, window: MobileGroundWindow,
    mut land_z: impl FnMut(i32, i32) -> Option<i32>, floors: impl IntoIterator<Item = (i32, i32, i32)>,
    standing: impl IntoIterator<Item = StandingStatic>, floors_overhang: bool) -> MobileGround {
    let first = IVec2::new(x, y) + IVec2::splat(window.first);
    let dim = window.dim.max(0) as usize;
    let slot_of = |cell_x: i32, cell_y: i32| {
        let local = IVec2::new(cell_x, cell_y) - first;
        (local.min_element() >= 0 && local.max_element() < window.dim).then(|| local.y as usize * dim + local.x as usize)
    };
    // The land's z at the top corner of each cell, and past the last row and column, the far corners of their cells.
    let corners = dim + 1;
    let corner_z: Vec<Option<i32>> = (0..corners * corners)
        .map(|index| land_z(first.x + (index % corners) as i32, first.y + (index / corners) as i32)).collect();
    let mut floor_rises = vec![None; dim * dim];
    // The priority z of the highest floor of each cell within reach of the mobile's level, over it or under it.
    let mut level_floors = vec![None; dim * dim];
    for (floor_x, floor_y, floor_z) in floors {
        let Some(slot) = slot_of(floor_x, floor_y) else { continue };
        let rise = floor_z - z;
        if (0..=MOBILE_GROUND_REACH_Z).contains(&rise) {
            floor_rises[slot] = floor_rises[slot].max(Some(rise));
        }
        if rise.abs() <= MOBILE_GROUND_REACH_Z {
            level_floors[slot] = level_floors[slot].max(Some(floor_z + FLOOR_PRIORITY_Z_OFFSET));
        }
    }
    // The highest priority z of the surfaces drawn on a cell at the mobile's level: its floors there, and its land
    // (ClassicUO's average of its corners, a corner not drawn at the cell's own z) when that lies there.
    let level_surface = |slot: usize| {
        let (local_x, local_y) = (slot % dim, slot / dim);
        let corner = |dx: usize, dy: usize| corner_z[(local_y + dy) * corners + local_x + dx];
        let land = corner(0, 0).map(|top| {
            let or_top = |corner_z: Option<i32>| corner_z.unwrap_or(top);
            average_land_z(top, or_top(corner(1, 0)), or_top(corner(1, 1)), or_top(corner(0, 1)))
        }).filter(|average| (average - z).abs() <= MOBILE_GROUND_REACH_Z);
        level_floors[slot].max(land.map(|average| average + LAND_PRIORITY_Z_OFFSET))
    };
    let mut standing_drops = vec![None; dim * dim];
    for item in standing {
        let drop = z - item.priority_z;
        let Some(slot) = slot_of(item.x, item.y).filter(|&slot| item.top_z > z
            && (0..=MOBILE_GROUND_STANDING_DEPTH).contains(&drop)
            && level_surface(slot).is_none_or(|surface| surface <= item.priority_z)) else {
            continue;
        };
        standing_drops[slot] = standing_drops[slot].max(Some(drop));
    }
    let cell_words = (dim * dim).div_ceil(GROUND_CELLS_PER_WORD);
    let mut words = vec![0; cell_words + (dim * dim).div_ceil(GROUND_STANDING_PER_WORD)];
    for (index, (floor_rise, standing_drop)) in floor_rises.into_iter().zip(standing_drops).enumerate() {
        let land_rise = corner_z[index / dim * corners + index % dim].map(|land| land - z);
        words[index / GROUND_CELLS_PER_WORD] |=
            ground_cell_code(land_rise, floor_rise) << (index % GROUND_CELLS_PER_WORD * GROUND_CELL_BITS);
        words[cell_words + index / GROUND_STANDING_PER_WORD] |=
            ground_standing_code(standing_drop) << (index % GROUND_STANDING_PER_WORD * GROUND_STANDING_BITS);
    }
    let flags = GROUND_PRESENT | if floors_overhang { GROUND_FLOORS_OVERHANG } else { 0 };
    MobileGround {
        header: MobileGroundHeader { first_cell: first.to_array(), base_z: z as f32, flags, dim: dim as u32, cells: 0,
            standing: cell_words as u32, _pad: 0 },
        words,
    }
}

/// The ground around a mobile, read when what it is read from changes (`sys_update_mobile_grounds`).
#[derive(Component, Clone, Debug, Default)]
pub struct MobileGroundCache {
    inputs: Option<MobileGroundInputs>,
    /// The `CavesRes::revision` of the caves it read, those of its window's cells (`MobileGroundInputs::read_cells`).
    caves_revision: u64,
    /// The `PlacedObjects::revision` of the placed items it read, those of the same cells.
    placed_revision: u64,
    pub ground: MobileGround,
}

/// What a mobile's ground was read from, besides the caves and the placed items: the map, the cell the mobile is
/// ordered from and its z, the cells its frames reach, the hidden multi parts shown, the z-view's limit on the land and
/// whether the floors' art reaches past their cells.
#[derive(Clone, Copy, Debug, PartialEq)]
struct MobileGroundInputs {
    map_id: u32,
    x: i32,
    y: i32,
    z: i32,
    window: MobileGroundWindow,
    show_hidden_multi_parts: bool,
    land_max_z: f32,
    floors_overhang: bool,
    /// What the map's statics store gives (`LazyStaticsStore::statics_revision`).
    statics_revision: u64,
}

impl MobileGroundInputs {
    /// The cells whose caves the ground reads, its window's land corners (`read_mobile_ground`), which hold the cells
    /// of the statics and placed items it reads (`sys_update_mobile_grounds`).
    fn read_cells(&self) -> AtlasCells {
        let first = IVec2::new(self.x, self.y) + IVec2::splat(self.window.first);
        let last = first + IVec2::splat(self.window.dim.max(0));
        AtlasCells::new(first.max(IVec2::ZERO).as_uvec2(), last.max(IVec2::ZERO).as_uvec2())
    }
}

/// How far the frames of each body reach from each source (`body_frame_reach`), as read: forgotten when the packages
/// change.
#[derive(Default)]
pub struct BodyFrameReaches(HashMap<(AnimSource, u32), Option<FrameReach>>);

/// How far every frame `source`'s package stores of server `body` reaches around its anchor, every action and facing,
/// a mirrored one turned about its anchor (placement.rs `mobile_card_bounds`), from its records: none without frames.
fn body_frame_reach(packages: &AnimPackages, source: AnimSource, body: u32) -> Option<FrameReach> {
    let package = package_of(packages, source)?;
    package.body_actions(body).into_iter()
        .flat_map(|action| (0..DIRECTION_COUNT).filter_map(move |direction| package.clip_extents(body, action, direction)))
        .flat_map(|clip| {
            let mirrored = clip.mirrored;
            clip.frames.into_iter().map(move |frame| {
                let (width, height) = (f32::from(frame.width), f32::from(frame.height));
                let (anchor_x, anchor_y) = (frame.anchor_x as f32, frame.anchor_y as f32);
                let (left, right) = if mirrored { (anchor_x - width, anchor_x) } else { (-anchor_x, width - anchor_x) };
                FrameReach { left, right, top: -anchor_y, bottom: height - anchor_y }
            })
        })
        .reduce(FrameReach::union)
}

/// How far the frames of a mobile of `appearance` reach, its body's and its mount's at their offsets in `choice`:
/// none before its clips are chosen.
fn mobile_frame_reach(reaches: &mut BodyFrameReaches, packages: &AnimPackages, appearance: &MobileAppearance,
    choice: &MobileClipChoice) -> Option<FrameReach> {
    let source = choice.source?;
    let mut reach = |body: u32, offset_px: (f32, f32)| reaches.0.entry((source, body))
        .or_insert_with(|| body_frame_reach(packages, source, body)).map(|reach| reach.moved(offset_px));
    let body = reach(appearance.body, choice.body_offset_px);
    let mount = appearance.mount_body.and_then(|mount| reach(mount, choice.mount_offset_px));
    match (body, mount) {
        (Some(body), Some(mount)) => Some(body.union(mount)),
        (body, mount) => body.or(mount),
    }
}

/// Reads the ground around each mobile whose cell, z, map or reach of its frames changed, or the caves or placed items
/// of whose cells did, or all when the map data, the z-view's limit on the land or the statics' art source did. The
/// floors' art reaches past their cells with the Enhanced art, whose floors are camera quads larger than their cells
/// (art/mobile_ground.wesl `MOBILE_GROUND_FLOOR_OVERHANG`).
#[allow(clippy::too_many_arguments)]
pub fn sys_update_mobile_grounds(
    settings: Res<Settings>,
    scene_state: Res<SceneStateData>,
    statics_res: Res<StaticsStoreRes>,
    tilemeta_res: Option<Res<TileMetaPackageRes>>,
    placed: Res<PlacedObjectsRes>,
    map_planes: Option<Res<MapPlanesRes>>,
    (caves, z_view, art_source): (Res<CavesRes>, Res<ZViewLimit>, Option<Res<StaticArtSourceState>>),
    packages: Res<MobileAnimPackages>,
    mut mobiles_q: Query<(&Transform, &MobileAppearance, &MobileClipChoice, &mut MobileGroundCache,
        Option<&MobileOnMap>)>,
    visible_land: Res<VisibleLandChunkTargets>,
    (mut land, mut reaches): (Local<PackageLand>, Local<BodyFrameReaches>),
) {
    let Some(tilemeta) = tilemeta_res else { return };
    let map_id = scene_state.map_id;
    let Some(statics_store) = statics_res.0.get(map_id as usize).and_then(Option::as_ref) else { return };
    if packages.is_changed() {
        reaches.0.clear();
    }
    land.begin_frame(visible_land.package_chunks(map_id), mobiles_q.iter().count());
    let data_changed = statics_res.is_changed() || tilemeta.is_changed();
    let show_hidden_multi_parts = settings.world_rendering.show_hidden_multi_parts;
    let floors_overhang = art_source.is_some_and(|state| state.active_source == Some(ClientTextureSource::Ec));
    let land_max_z = z_view.0.land_max_z();
    let placed = &placed.0;
    let statics_revision = statics_res.statics_revision(map_id);
    for (transform, appearance, choice, mut cache, on_map) in &mut mobiles_q {
        // A mobile of another map is not drawn: its ground is read once back on its map.
        if !MobileOnMap::on(on_map, map_id) {
            continue;
        }
        let (x, y) = mobile_depth_cell(transform.translation.x, transform.translation.z);
        let window = MobileGroundWindow::reaching(mobile_frame_reach(&mut reaches, &packages.0, appearance, choice));
        let inputs = MobileGroundInputs { map_id, x: x as i32, y: y as i32,
            z: scale_bevy_units_to_uo_z(transform.translation.y).round() as i32, window, show_hidden_multi_parts,
            land_max_z, floors_overhang, statics_revision };
        let caves_changed = cache.caves_revision != caves.revision()
            && caves.changed_after(cache.caves_revision, inputs.read_cells());
        // The revisions of one map's log alone compare: a change of map changes the inputs.
        let placed_changed = cache.placed_revision != placed.revision()
            && placed.changed_after(map_id, cache.placed_revision, inputs.read_cells());
        if !data_changed && !caves_changed && !placed_changed && cache.inputs == Some(inputs) {
            if (cache.caves_revision, cache.placed_revision) != (caves.revision(), placed.revision()) {
                let cache = cache.bypass_change_detection();
                (cache.caves_revision, cache.placed_revision) = (caves.revision(), placed.revision());
            }
            continue;
        }
        let tilemeta = tilemeta.for_world_analyses();
        let (mut floors, mut standing) = (Vec::new(), Vec::new());
        // The region about the window's centre covers it, a cell more along each side when it is even.
        let half = window.dim / 2;
        let center = (inputs.x + window.first + half, inputs.y + window.first + half);
        visit_region_statics(&mut statics_store.lock(), placed, show_hidden_multi_parts, map_id, center, half,
            |x, y, graphic, z| {
                let Some(meta) = tilemeta.item_tile(u32::from(graphic)) else { return };
                if meta.flags & NEVER_DRAWN_FLAGS != 0 {
                    return;
                }
                if meta.height == 0 && meta.flags & FLOOR_FLAGS == FLOOR_FLAGS {
                    floors.push((x, y, i32::from(z)));
                } else if meta.height != 0 {
                    standing.push(StandingStatic { x, y, priority_z: resolve_priority_z_units(z, Some(meta)) as i32,
                        top_z: i32::from(z) + i32::from(meta.height) });
                }
            });
        let active_caves = caves.active();
        let land_z = |cell_x: i32, cell_y: i32| {
            let cave_floor = active_caves.zip(u32::try_from(cell_x).ok().zip(u32::try_from(cell_y).ok()))
                .and_then(|(caves, (cell_x, cell_y))| caves.floor_z(cell_x, cell_y)).map(i32::from);
            cave_floor.or_else(|| land.land_z(map_planes.as_deref(), map_id, cell_x, cell_y))
                .filter(|&land_z| land_z as f32 <= land_max_z)
        };
        cache.ground = read_mobile_ground(inputs.x, inputs.y, inputs.z, window, land_z, floors, standing,
            floors_overhang);
        cache.inputs = Some(inputs);
        cache.caves_revision = caves.revision();
        cache.placed_revision = placed.revision();
    }
}

/// art/mobile_ground.wesl `mobile_ground_hit` in the isometric camera, whose line of sight runs along (1, 1, 1) toward
/// it, for the tests of the mobiles' depth (draw.rs).
#[cfg(test)]
pub(super) mod mirror {
    use super::*;
    use crate::util_lib::wesl_source::{wesl_const, wesl_f32_const};
    use crate::world::coords::scale_uo_z_to_bevy_units;

    pub const DEPTH_WESL: &str = include_str!("../../../assets/shaders/world/art/depth.wesl");
    pub const GROUND_WESL: &str = include_str!("../../../assets/shaders/world/art/mobile_ground.wesl");
    const ISOMETRIC_SIGHT: Vec3 = Vec3::ONE;
    /// The half diagonal of an Enhanced camera quad and of its cell's diamond (ec_item_quad.wesl), and the overhang of
    /// the quad they give.
    const EC_CAMERA_QUAD_HALF_DIAGONAL: f32 = 0.7671049;
    const CELL_HALF_DIAGONAL: f32 = 0.707105;
    pub const FLOOR_OVERHANG: f32 = (EC_CAMERA_QUAD_HALF_DIAGONAL / CELL_HALF_DIAGONAL - 1.0) * 0.5;
    const MAX_CELLS: usize = 8;
    const FIELD_MASK: u32 = 3;

    pub fn reach_z() -> f32 {
        wesl_f32_const(DEPTH_WESL, "MOBILE_GROUND_REACH_Z")
    }

    pub fn tie_z() -> f32 {
        wesl_f32_const(DEPTH_WESL, "MOBILE_GROUND_TIE_Z")
    }

    /// The constants the shader shares with this file.
    pub fn check_shader_constants() {
        assert_eq!(reach_z(), MOBILE_GROUND_REACH_Z as f32);
        assert_eq!(wesl_f32_const(DEPTH_WESL, "LAND_PRIORITY_Z_OFFSET"), LAND_PRIORITY_Z_OFFSET as f32);
        assert_eq!(wesl_const(GROUND_WESL, "MOBILE_GROUND_FLOOR_OVERHANG"),
            format!("({EC_CAMERA_QUAD_HALF_DIAGONAL} / {CELL_HALF_DIAGONAL} - 1.0) * 0.5"));
        assert_eq!(wesl_const(GROUND_WESL, "MOBILE_GROUND_LAND_HIDDEN"), format!("{GROUND_LAND_HIDDEN}u"));
        assert_eq!(wesl_const(GROUND_WESL, "MOBILE_GROUND_FLOOR_SHIFT"), format!("{GROUND_FLOOR_SHIFT}u"));
        assert_eq!(wesl_const(GROUND_WESL, "MOBILE_GROUND_PRESENT"), format!("{GROUND_PRESENT}u"));
        assert_eq!(wesl_const(GROUND_WESL, "MOBILE_GROUND_FLOORS_OVERHANG"), format!("{GROUND_FLOORS_OVERHANG}u"));
        assert_eq!(wesl_const(GROUND_WESL, "MOBILE_GROUND_CELL_BITS"), format!("{GROUND_CELL_BITS}u"));
        assert_eq!(wesl_const(GROUND_WESL, "MOBILE_GROUND_CELLS_PER_WORD"), format!("{GROUND_CELLS_PER_WORD}u"));
        assert_eq!(wesl_const(GROUND_WESL, "MOBILE_GROUND_STANDING_BITS"), format!("{GROUND_STANDING_BITS}u"));
        assert_eq!(wesl_const(GROUND_WESL, "MOBILE_GROUND_STANDING_PER_WORD"),
            format!("{GROUND_STANDING_PER_WORD}u"));
    }

    fn plane_hit(point: Vec3, plane_y: f32) -> Vec2 {
        let hit = point + ISOMETRIC_SIGHT * (plane_y - point.y);
        Vec2::new(hit.x, hit.z)
    }

    /// art/mobile_ground.wesl `mobile_window_code`: the code `bits` wide of the cell `cell` among the `dim` x `dim`
    /// cells from `first_cell` whose codes start at the word `start` of `words`: 0 outside them.
    pub fn window_code(words: &[u32], first_cell: IVec2, dim: u32, start: u32, cell: IVec2, bits: usize) -> u32 {
        let local = cell - first_cell;
        let dim = dim as i32;
        if local.min_element() < 0 || local.max_element() >= dim {
            return 0;
        }
        let (index, per_word) = ((local.y * dim + local.x) as usize, u32::BITS as usize / bits);
        words[start as usize + index / per_word] >> (index % per_word * bits) & ((1 << bits) - 1)
    }

    /// The code `bits` wide of the cell `cell` among those from the word `start` of `ground`: 0 outside it.
    fn packed(ground: &MobileGround, start: u32, cell: IVec2, bits: usize) -> u32 {
        window_code(&ground.words, IVec2::from_array(ground.header.first_cell), ground.header.dim, start, cell, bits)
    }

    pub fn code(ground: &MobileGround, cell: IVec2) -> u32 {
        packed(ground, ground.header.cells, cell, GROUND_CELL_BITS)
    }

    pub fn standing_code(ground: &MobileGround, cell: IVec2) -> u32 {
        packed(ground, ground.header.standing, cell, GROUND_STANDING_BITS)
    }

    /// art/mobile_ground.wesl `mobile_ground_priority_z`: the priority z a pixel of a mobile of priority z
    /// `priority_z` takes on the cell whose corner is `cell`.
    pub fn pixel_priority_z(ground: &MobileGround, (x, y): (f32, f32), priority_z: f32) -> f32 {
        match standing_code(ground, IVec2::new(x as i32, y as i32)) {
            0 => priority_z,
            standing => priority_z.min(ground.header.base_z - (standing - 1) as f32),
        }
    }

    fn corner_rise(ground: &MobileGround, cell: IVec2) -> f32 {
        ((code(ground, cell) & FIELD_MASK) as f32).min(reach_z())
    }

    fn land_rise(ground: &MobileGround, cell: IVec2, point: Vec2) -> f32 {
        let [top, right, left, bottom] = [IVec2::ZERO, IVec2::X, IVec2::Y, IVec2::ONE]
            .map(|corner| corner_rise(ground, cell + corner));
        let inside = (point - cell.as_vec2()).clamp(Vec2::ZERO, Vec2::ONE);
        let near = top + (right - top) * inside.x;
        let far = left + (bottom - left) * inside.x;
        near + (far - near) * inside.y
    }

    fn leaves(start: Vec2, span: Vec2, corner: Vec2, grown: f32) -> Vec2 {
        let along = |axis: usize| {
            if span[axis] == 0.0 {
                return 1.0;
            }
            let edge = if span[axis] > 0.0 { corner[axis] + 1.0 + grown } else { corner[axis] - grown };
            (edge - start[axis]) / span[axis]
        };
        Vec2::new(along(0), along(1))
    }

    fn line_rise(t: f32) -> f32 {
        reach_z() + (tie_z() - reach_z()) * t.clamp(0.0, 1.0)
    }

    /// The cell where the line of sight through `point` meets `ground`.
    pub fn ground_hit_cell(point: Vec3, ground: &MobileGround) -> (f32, f32) {
        let base_y = scale_uo_z_to_bevy_units(ground.header.base_z);
        let far = plane_hit(point, base_y + scale_uo_z_to_bevy_units(tie_z()));
        let start = plane_hit(point, base_y + scale_uo_z_to_bevy_units(reach_z()));
        let span = far - start;
        let overhang = if ground.header.flags & GROUND_FLOORS_OVERHANG != 0 { FLOOR_OVERHANG } else { 0.0 };
        let mut cell = start.floor().as_ivec2();
        for _ in 0..MAX_CELLS {
            let corner = cell.as_vec2();
            let code = code(ground, cell);
            let leaving = leaves(start, span, corner, 0.0);
            let t = leaving.min_element().clamp(0.0, 1.0);
            let (land, floors) = (code & FIELD_MASK, code >> GROUND_FLOOR_SHIFT & FIELD_MASK);
            let mut meets = land != GROUND_LAND_HIDDEN
                && line_rise(t) <= land_rise(ground, cell, start + span * t) + tie_z();
            if floors != 0 {
                meets |= line_rise(leaves(start, span, corner, overhang).min_element())
                    <= (floors - 1) as f32 + tie_z();
            }
            if meets {
                return (corner.x, corner.y);
            }
            if t >= 1.0 {
                break;
            }
            let step = span.signum().as_ivec2();
            cell += IVec2::new(if leaving.x <= t { step.x } else { 0 }, if leaving.y <= t { step.y } else { 0 });
        }
        (far.x.floor(), far.y.floor())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const X: i32 = 1473;
    const Y: i32 = 1722;
    const Z: i32 = 10;

    #[test]
    fn the_shader_reads_the_ground_as_this_file_packs_it() {
        mirror::check_shader_constants();
        // first_cell, base_z, flags, dim, the words where the cells' and the standing codes start, and a pad.
        const WGSL_MOBILE_GROUND_HEADER_SIZE: usize = 32;
        assert_eq!(std::mem::size_of::<MobileGroundHeader>(), WGSL_MOBILE_GROUND_HEADER_SIZE);
        // 8 cells a word and 4 standing codes: 32 words and 64 for the 16 x 16 cells most mobiles read.
        const DEFAULT_GROUND_WORDS: usize = 96;
        let ground = read_mobile_ground(X, Y, Z, MobileGroundWindow::default(), |_, _| Some(Z), [], [], false);
        assert_eq!((ground.header.dim, ground.header.cells, ground.header.standing), (MOBILE_GROUND_DIM as u32, 0, 32));
        assert_eq!(ground.words.len(), DEFAULT_GROUND_WORDS);
        // The deepest a static stands under the mobile: Background (priority z at its z), of the greatest height, its
        // top a z over the mobile's. Its code is the largest that fits.
        let deepest = i32::from(u8::MAX) - 1;
        assert_eq!(deepest, MOBILE_GROUND_STANDING_DEPTH);
        assert_eq!(ground_standing_code(Some(deepest)), (1 << GROUND_STANDING_BITS) - 1);
    }

    /// The land rises over the mobile's z as far as the ground is read and no lower than it; land not drawn is read as
    /// none. The highest floor within reach is the cell's, a floor over it or under the mobile none.
    #[test]
    fn the_ground_holds_the_land_and_the_floors_within_reach() {
        const HIDDEN_X: i32 = X + 3;
        let land_z = |x: i32, y: i32| (x != HIDDEN_X).then_some(Z + (x - X) + (y - Y));
        let floors = [(X + 1, Y, Z + 1), (X + 1, Y, Z), (X + 2, Y, Z + 3), (X, Y + 1, Z - 1), (X, Y + 2, Z + 2)];
        let ground = read_mobile_ground(X, Y, Z, MobileGroundWindow::default(), land_z, floors, [], false);
        assert_eq!(ground.header.first_cell,
            [X + MOBILE_GROUND_FIRST_CELL_OFFSET, Y + MOBILE_GROUND_FIRST_CELL_OFFSET]);
        assert_eq!((ground.header.base_z, ground.header.flags), (Z as f32, GROUND_PRESENT));
        let floor = |rise: u32| (rise + 1) << GROUND_FLOOR_SHIFT;
        let code = |x, y| mirror::code(&ground, IVec2::new(x, y));
        assert_eq!(code(X, Y), 0, "flat land at the mobile's z");
        assert_eq!(code(X - 1, Y), 0, "land below it");
        assert_eq!(code(X + 1, Y), 1 | floor(1), "a carpet over the boards");
        assert_eq!(code(X + 2, Y), 2, "land past reach, a floor over it");
        assert_eq!(code(HIDDEN_X, Y), GROUND_LAND_HIDDEN);
        assert_eq!(code(X, Y + 1), 1, "a floor under the mobile");
        assert_eq!(code(X, Y + 2), 2 | floor(2));
        let overhanging = read_mobile_ground(X, Y, Z, MobileGroundWindow::default(), land_z, [], [], true);
        assert!(overhanging.header.flags & GROUND_FLOORS_OVERHANG != 0);
        assert!(ground.words[ground.header.standing as usize..].iter().all(|&word| word == 0));
    }

    /// The land at the mobile's z, but in the pits on the cells `pits`, all four of whose corners lie at `pit_z`.
    fn land_with_pits(pits: &[(i32, i32)], pit_z: i32) -> impl Fn(i32, i32) -> Option<i32> + '_ {
        move |x, y| {
            let in_pit = pits.iter()
                .any(|&(pit_x, pit_y)| (pit_x..=pit_x + 1).contains(&x) && (pit_y..=pit_y + 1).contains(&y));
            Some(if in_pit { pit_z } else { Z })
        }
    }

    /// A static with height standing on a cell at a priority z under the mobile's (ClassicUO's: a Background one at
    /// its z, another a z over it) with its top over the mobile's z orders the pixels lying on that cell at its
    /// priority z, the lowest of them: the Britain post (0x1296, Background, 15 high) on flat land at the mobile's z,
    /// a tree on land a z lower, the Gargoyle Tower Toppe (0x412f, 40 high) rising 8 z over a dragon's feet out of the
    /// pit in front of it (Ter Mur, 1003,3840), 31 under its priority z. One standing at the mobile's priority z or over
    /// it, one whose top stays at the mobile's z or under it, and one past the depth read, leave them at the mobile's.
    #[test]
    fn the_ground_holds_what_stands_under_the_mobiles_priority() {
        const POST_HEIGHT: i32 = 15;
        const TOPPE_Z: i32 = Z - 32;
        const TOPPE_HEIGHT: i32 = 40;
        let at = |x: i32, priority_z: i32, top_z: i32| StandingStatic { x, y: Y + 1, priority_z, top_z };
        let standing = [
            at(X + 1, Z, Z + POST_HEIGHT),
            at(X + 2, Z - 1, Z - 1 + POST_HEIGHT), at(X + 2, Z, Z + POST_HEIGHT),
            at(X + 3, Z + 1, Z + POST_HEIGHT),
            at(X + 4, Z - 2, Z),
            at(X + 5, Z - MOBILE_GROUND_STANDING_DEPTH - 1, Z + POST_HEIGHT),
            at(X + 6, Z - MOBILE_GROUND_STANDING_DEPTH, Z + 1),
            at(X + 7, TOPPE_Z + 1, TOPPE_Z + TOPPE_HEIGHT),
        ];
        // The deepest two stand in pits, the others on land at the mobile's z.
        let land_z = land_with_pits(&[(X + 6, Y + 1), (X + 7, Y + 1)], TOPPE_Z);
        let ground = read_mobile_ground(X, Y, Z, MobileGroundWindow::default(), land_z, [], standing, false);
        let mobile_priority_z = Z as f32 + 1.0;
        let priority = |x: i32| mirror::pixel_priority_z(&ground, (x as f32, (Y + 1) as f32), mobile_priority_z);
        assert_eq!(priority(X), mobile_priority_z, "nothing stands there");
        assert_eq!(priority(X + 1), Z as f32, "the post");
        assert_eq!(priority(X + 2), (Z - 1) as f32, "the lowest of two");
        assert_eq!(priority(X + 3), mobile_priority_z, "at the mobile's priority z it covers already");
        assert_eq!(priority(X + 4), mobile_priority_z, "its top at the mobile's z");
        assert_eq!(priority(X + 5), mobile_priority_z, "past the depth read");
        assert_eq!(priority(X + 6), (Z - MOBILE_GROUND_STANDING_DEPTH) as f32, "as deep as read");
        assert_eq!(priority(X + 7), (TOPPE_Z + 1) as f32, "the toppe out of the pit");
        assert_eq!(mirror::code(&ground, IVec2::new(X + 1, Y + 1)), 0, "no land or floor code");
    }

    /// A static standing under the mobile's level whose top pokes through a floor or the land at that level, on its
    /// cell, lies under that surface, drawn over it: the pixels lying there lie on the surface at the mobile's priority
    /// z, over what shows of the static, as in the clients (a stone under the paver at 40,366 in Ter Mur). A floor or
    /// land at the static's own priority z or under it, drawn under it, or far from the mobile's level, leaves it over
    /// the pixels: so does the land a post stands on at the mobile's z.
    #[test]
    fn a_surface_drawn_over_a_sunk_static_leaves_the_pixels_over_it() {
        const POST_HEIGHT: i32 = 15;
        const PILLAR_Z: i32 = Z - 20;
        const PILLAR_HEIGHT: i32 = 25;
        const FAR_FLOOR_Z: i32 = Z - 10;
        const UNDER_FLOOR_Z: i32 = Z - MOBILE_GROUND_REACH_Z;
        const UNDER_FLOOR_PRIORITY_Z: i32 = UNDER_FLOOR_Z + FLOOR_PRIORITY_Z_OFFSET;
        const LAND_PRIORITY_Z: i32 = Z + LAND_PRIORITY_Z_OFFSET;
        // A pillar (with height, not Background: its priority z a z over its z), poking 5 z through the level; the
        // cases two cells apart, so that the pits' corners stay theirs.
        let pillar = |x: i32| StandingStatic { x, y: Y + 1, priority_z: PILLAR_Z + 1, top_z: PILLAR_Z + PILLAR_HEIGHT };
        let at = |x: i32, priority_z: i32| StandingStatic { x, y: Y + 1, priority_z, top_z: Z + POST_HEIGHT };
        let standing = [pillar(X - 4), pillar(X - 2), pillar(X), pillar(X + 2), pillar(X + 4), at(X + 6, Z),
            at(X + 8, UNDER_FLOOR_PRIORITY_Z), at(X + 10, LAND_PRIORITY_Z)];
        let floors = [(X - 4, Y + 1, Z), (X - 2, Y + 1, UNDER_FLOOR_Z), (X + 4, Y + 1, FAR_FLOOR_Z),
            (X + 8, Y + 1, UNDER_FLOOR_Z)];
        let pits = [X - 4, X - 2, X + 2, X + 4, X + 8].map(|x| (x, Y + 1));
        let ground = read_mobile_ground(X, Y, Z, MobileGroundWindow::default(), land_with_pits(&pits, PILLAR_Z), floors,
            standing, false);
        let mobile_priority_z = Z as f32 + 1.0;
        let priority = |x: i32| mirror::pixel_priority_z(&ground, (x as f32, (Y + 1) as f32), mobile_priority_z);
        assert_eq!(priority(X - 4), mobile_priority_z, "the floor at the mobile's z covers the pillar");
        assert_eq!(priority(X - 2), mobile_priority_z, "a floor a reach under it does");
        assert_eq!(priority(X), mobile_priority_z, "the land at the mobile's z does");
        assert_eq!(priority(X + 2), (PILLAR_Z + 1) as f32, "in a pit, nothing does");
        assert_eq!(priority(X + 4), (PILLAR_Z + 1) as f32, "a floor far under the mobile's level leaves it");
        assert_eq!(priority(X + 6), Z as f32, "the land a post stands on is drawn under it");
        assert_eq!(priority(X + 8), UNDER_FLOOR_PRIORITY_Z as f32, "a floor at its priority z is drawn under it");
        assert_eq!(priority(X + 10), LAND_PRIORITY_Z as f32, "so is the land at its priority z");
    }

    /// The ground reads the 16 cells about the mobile for a frame no larger than a man's, and as far as a larger
    /// frame's pixels below the anchor meet the ground for the largest, past the default and no farther than the most
    /// read: a static on a cell a wide frame's wing tip lies on is read with the wide frame's window and not without.
    #[test]
    fn the_ground_reaches_as_far_as_the_frames() {
        const MAN: FrameReach = FrameReach { left: -30.0, right: 30.0, top: -90.0, bottom: 10.0 };
        // Reaching 300 px right of its anchor 180 below it: on flat ground that pixel lies 11 cells along x, 3 back
        // along y.
        const WIDE: FrameReach = FrameReach { left: -300.0, right: 300.0, top: -250.0, bottom: 180.0 };
        const HUGE: FrameReach = FrameReach { left: -2000.0, right: 2000.0, top: -2000.0, bottom: 2000.0 };
        const ABOVE_THE_ANCHOR: FrameReach = FrameReach { left: -400.0, right: 400.0, top: -400.0, bottom: -1.0 };
        assert_eq!(MobileGroundWindow::reaching(None), MobileGroundWindow::default());
        assert_eq!(MobileGroundWindow::reaching(Some(MAN)), MobileGroundWindow::default());
        assert_eq!(MobileGroundWindow::reaching(Some(ABOVE_THE_ANCHOR)), MobileGroundWindow::default());
        let wide = MobileGroundWindow::reaching(Some(WIDE));
        assert!(wide.first < MOBILE_GROUND_FIRST_CELL_OFFSET && wide.first + wide.dim - 1 > MOBILE_GROUND_LAST_CELL_OFFSET,
            "{wide:?}");
        const MOST_CELLS_ALONG_A_SIDE: i32 = 32;
        let huge = MobileGroundWindow::reaching(Some(HUGE));
        assert_eq!((huge.first, huge.first + huge.dim - 1),
            (-MOBILE_GROUND_MOST_CELLS_BEHIND, MOBILE_GROUND_MOST_CELLS_IN_FRONT), "the nearest kept");
        assert_eq!(huge.dim, MOST_CELLS_ALONG_A_SIDE);
        assert_eq!(MobileGroundWindow::reaching(Some(MAN.moved((0.0, 200.0)))).first, MOBILE_GROUND_FIRST_CELL_OFFSET);
        assert!(MobileGroundWindow::reaching(Some(MAN.moved((0.0, 400.0)))).dim > MOBILE_GROUND_DIM);
        const TIP_CELL: (i32, i32) = (11, -3);
        let tree = [StandingStatic { x: X + TIP_CELL.0, y: Y + TIP_CELL.1, priority_z: Z, top_z: Z + 20 }];
        let read = |window| read_mobile_ground(X, Y, Z, window, |_, _| Some(Z), [], tree, false);
        let tip = IVec2::new(X + TIP_CELL.0, Y + TIP_CELL.1);
        assert_eq!(mirror::standing_code(&read(wide), tip), ground_standing_code(Some(0)));
        assert_eq!(mirror::standing_code(&read(MobileGroundWindow::default()), tip), 0);
        let words = |window: MobileGroundWindow| {
            let cells = (window.dim * window.dim) as usize;
            cells.div_ceil(GROUND_CELLS_PER_WORD) + cells.div_ceil(GROUND_STANDING_PER_WORD)
        };
        assert_eq!(read(wide).words.len(), words(wide));
    }

    /// The grounds of a frame's mobiles go one after another into its ground words, each header pointing at its own;
    /// a ground not read takes none.
    #[test]
    fn each_mobiles_ground_points_at_its_own_words() {
        // Trees at the land's priority z or over it, under the mobile's.
        const LOWER_TREE_DROP: i32 = -LAND_PRIORITY_Z_OFFSET;
        let tree = |z: i32| [StandingStatic { x: X + 1, y: Y + 1, priority_z: z, top_z: z + 20 }];
        let near = read_mobile_ground(X, Y, Z, MobileGroundWindow::default(), |_, _| Some(Z), [], tree(Z), false);
        let deep = read_mobile_ground(X, Y, Z, MobileGroundWindow::default(), |_, _| Some(Z), [],
            tree(Z - LOWER_TREE_DROP), false);
        let mut words = vec![];
        assert_eq!(MobileGround::default().place(&mut words), MobileGroundHeader::default());
        let placed = [near.place(&mut words), deep.place(&mut words)];
        assert_eq!(words.len(), near.words.len() + deep.words.len());
        for (header, ground, drop) in [(placed[0], &near, 0), (placed[1], &deep, LOWER_TREE_DROP)] {
            let ground_in_words = MobileGround { header, words: words.clone() };
            assert_eq!(mirror::standing_code(&ground_in_words, IVec2::new(X + 1, Y + 1)), ground_standing_code(Some(drop)));
            assert_eq!(mirror::code(&ground_in_words, IVec2::new(X, Y)), mirror::code(ground, IVec2::new(X, Y)));
        }
    }

    /// art/mobile_ground.wesl passes naga's validation, as the GPU's shader module creation runs it: no art shader is
    /// composed in a test. Its imports are stood in for: the structs and constants as written, `sight_plane_hit` by a
    /// function of the same signature, the ground words by a storage buffer, and a fragment entry point reads a ground
    /// header and a ceiling from others.
    #[test]
    fn the_ground_shader_validates() {
        use wgpu::naga;
        const BINDINGS_WESL: &str = include_str!("../../../assets/shaders/world/art/art_bindings.wesl");
        const STANDINS: &str = "
const HEIGHT_SCALE: f32 = 1.0;
const MOBILE_GROUND_REACH_Z: f32 = 2.0;
const MOBILE_GROUND_TIE_Z: f32 = 0.0625;
fn sight_plane_hit(point: vec3<f32>, plane_y: f32) -> vec4<f32> { return vec4<f32>(point.x, plane_y, point.z, 1.0); }
@group(0) @binding(0) var<storage, read> grounds: array<MobileGroundHeader>;
@group(0) @binding(1) var<storage, read> mobile_ground_words: array<u32>;
@group(0) @binding(2) var<storage, read> ceilings: array<MobileCeiling>;
@fragment fn fragment(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    if (mobile_ceiling_clips(position.xyz, ceilings[u32(position.y)])) {
        discard;
    }
    return mobile_ground_hit(position.xyz, 0.0, position.w, grounds[u32(position.x)]);
}
";
        let structure = |name: &str| BINDINGS_WESL.split(&format!("struct {name} {{")).nth(1)
            .and_then(|rest| rest.split_once('}')).map(|(fields, _)| format!("struct {name} {{{fields}}}\n"))
            .unwrap_or_else(|| panic!("{name} in art_bindings.wesl"));
        let structures = structure("MobileGroundHeader") + &structure("MobileCeiling");
        // An import statement may run over several lines.
        let mut in_import = false;
        let ground: String = mirror::GROUND_WESL.lines()
            .filter(|line| {
                let skipped = in_import || line.starts_with("import ");
                in_import = skipped && !line.trim_end().ends_with(';');
                !skipped
            })
            .map(|line| format!("{line}\n")).collect();
        let wgsl = format!("{structures}{STANDINS}{ground}");
        let module = naga::front::wgsl::parse_str(&wgsl).unwrap_or_else(|error| panic!("{}", error.emit_to_string(&wgsl)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module).unwrap_or_else(|error| panic!("{}", error.emit_to_string(&wgsl)));
    }
}
