//! The roof or upper floor over a mobile, under which the art shader orders the pixels of a tall body poking through
//! it (art/depth.wesl `mobile_fragment_view_z`): a dragon in a house shows its head through the roof otherwise, the
//! card standing at the mobile's depth and the roof tiles behind it ordered farther. With
//! `world_rendering.clip_mobiles_under_roofs` the pixels above the ceiling whose line of sight meets its plane on a
//! cell where none of it is drawn, past its eaves, are left out (art/mobile_ground.wesl `mobile_ceiling_clips`): a
//! daemon's wing tips no longer show over the ridge of the roof it stands under. The Classic clients clip nothing.
//!
//! The ceiling is the player's (z_view.rs `ceiling_over`, ClassicUO's `GameScene.UpdateMaxDrawZ`): a floor on the
//! mobile's cell more than `PLAYER_CEILING_MIN_RISE` above it, or a roof on the cell (x+1, y+1), which caps at the
//! lowest z of its roof; its plane is raised to the mobile's z + `PLAYER_VIEW_HEADROOM`, as the player's cut is. It is
//! found when the mobile's cell, z or map changes, or the map data or the placed items around it do, and handed to the
//! shader only while the z-view's cut draws the static that found it: with the player in the same building the roof
//! goes, and the mobile draws whole.
//!
//! The clip reads the ceiling's statics found with it, those at its z or above within `MOBILE_CEILING_CELL_RADIUS` of
//! the mobile's cell (`found_ceiling`); each frame marks the cells where the z-view's cut draws one of them
//! (`MobileCeilingCache::place`).

use bevy::prelude::*;
use bytemuck::{Pod, Zeroable};
use crate::content::{MapPlanesRes, TileMetaPackageRes};
use crate::render::scene::{SceneStateData, VisibleLandChunkTargets};
use crate::settings::Settings;
use crate::world::coords::scale_bevy_units_to_uo_z;
use crate::world::placed::PlacedObjectsRes;
use crate::world::statics::StaticsStoreRes;
use crate::world::z_view::{ceiling_over, region_cells, Ceiling, PackageLand, ZViewCells, ZViewCut, ZViewRegion,
    NO_Z_VIEW_LIMIT, PLAYER_VIEW_HEADROOM, Z_VIEW_REGION_RADIUS};
use uocf::enhanced::tileart::TaeFlag;
use super::draw::mobile_depth_cell;
use super::MobileOnMap;

/// How far around a mobile's cell the map is read first, in cells: its own and the cell (x+1, y+1), the two the
/// ceiling is found on. A roof found there is followed to its lowest z over the player's region
/// (`Z_VIEW_REGION_RADIUS`).
const MOBILE_CEILING_PROBE_RADIUS: i32 = 1;
/// How far around a mobile's cell, in cells along x and y, the clip reads the statics of its ceiling
/// (`found_ceiling`): a pixel meets the ceiling's plane within it while its height over the plane and its distance to
/// either side of the anchor add up to less than about 460 screen pixels, 10.5 cells of 44. A pixel meeting the plane
/// past it is left out, as over a cell where nothing of the ceiling is drawn.
const MOBILE_CEILING_CELL_RADIUS: i32 = 10;
const _: () = assert!(MOBILE_CEILING_CELL_RADIUS <= Z_VIEW_REGION_RADIUS);
/// The cells along a side of the clip's window.
const MOBILE_CEILING_WINDOW_DIM: i32 = 2 * MOBILE_CEILING_CELL_RADIUS + 1;
/// The bits of a cell of the clip's window, set where the ceiling is drawn, and how many a word holds
/// (art/mobile_ground.wesl).
const CEILING_CELL_BITS: usize = 1;
const CEILING_CELLS_PER_WORD: usize = u32::BITS as usize / CEILING_CELL_BITS;

/// The roof or upper floor drawn over a mobile, as the art sprite shader reads it (art/art_bindings.wesl
/// `MobileCeiling`, art/depth.wesl `mobile_fragment_view_z`): the z of its plane, when `present` is not 0. The mobile's
/// pixels above it are ordered under it there, so the roof tiles cover a head poking through them. With the clip on,
/// `dim` is not 0: the first of the `dim` x `dim` cells about the mobile and the word of the mobiles' ground words
/// where their bits start, set where the ceiling is drawn (art/mobile_ground.wesl `mobile_ceiling_clips`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct MobileCeiling {
    pub z: f32,
    pub present: u32,
    pub first_cell: [i32; 2],
    pub dim: u32,
    pub cells: u32,
    pub _pad: [u32; 2],
}

/// The ceiling over a mobile, found when what it is found from changes (`sys_update_mobile_ceilings`).
#[derive(Component, Clone, Debug, Default)]
pub struct MobileCeilingCache {
    inputs: Option<MobileCeilingInputs>,
    /// The `PlacedObjects::revision` of the placed items it read, those within `Z_VIEW_REGION_RADIUS` of its cell.
    placed_revision: u64,
    found: Option<FoundCeiling>,
}

/// What a mobile's ceiling was found from: the map, the cell the mobile is ordered from and its z, the hidden multi
/// parts shown and what the map's statics store gives (`LazyStaticsStore::statics_revision`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MobileCeilingInputs {
    map_id: u32,
    x: i32,
    y: i32,
    z: i32,
    show_hidden_multi_parts: bool,
    statics_revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FoundCeiling {
    ceiling: Ceiling,
    /// The z of the plane the mobile's pixels above it are ordered under.
    plane_z: i32,
    /// The averaged land z of the cell of a roof that found it, which KR's cut counts the roof's layer from.
    own_land_z: Option<i32>,
    /// The first of the cells the clip reads, `MOBILE_CEILING_WINDOW_DIM` along x and y about the mobile's.
    first_cell: IVec2,
    /// The statics of the ceiling on those cells.
    statics: Vec<CeilingStatic>,
}

/// A static of the ceiling over a mobile, at the ceiling's z or above (`found_ceiling`): its cell, tile flags and z,
/// and for a roof the averaged land z of its cell, which KR's cut counts its layer from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CeilingStatic {
    x: i32,
    y: i32,
    flags: u64,
    z: i16,
    own_land_z: Option<i32>,
}

impl CeilingStatic {
    /// Whether `cut` hides it, on the cells it cuts (`ZViewCut::hides_static_over_land`).
    fn hidden_by(&self, cut: &ZViewCut) -> bool {
        cut.cuts_cell(self.x, self.y) && cut.hides_static_over_land(self.flags, self.z, || self.own_land_z)
    }
}

impl MobileCeilingCache {
    /// The z of the ceiling's plane, while `cut` draws the static that found it.
    pub fn drawn_plane_z(&self, cut: &ZViewCut) -> Option<i32> {
        self.drawn(cut).map(|found| found.plane_z)
    }

    fn drawn(&self, cut: &ZViewCut) -> Option<&FoundCeiling> {
        self.found.as_ref().filter(|found| !found.ceiling.hidden_by(cut, found.own_land_z))
    }

    /// The ceiling as the mobile's instances carry it, while `cut` draws the static that found it (`drawn_plane_z`):
    /// with `clip`, the cells of its window on which `cut` draws a static of it are marked, a bit each along x then y,
    /// in words appended to `words`, the mobiles' ground words of a frame.
    pub fn place(&self, cut: &ZViewCut, clip: bool, words: &mut Vec<u32>) -> MobileCeiling {
        let Some(found) = self.drawn(cut) else { return MobileCeiling::default() };
        let ceiling = MobileCeiling { z: found.plane_z as f32, present: 1, ..default() };
        if !clip {
            return ceiling;
        }
        let (start, dim) = (words.len(), MOBILE_CEILING_WINDOW_DIM as usize);
        words.resize(start + (dim * dim).div_ceil(CEILING_CELLS_PER_WORD), 0);
        for item in found.statics.iter().filter(|item| !item.hidden_by(cut)) {
            let local = IVec2::new(item.x, item.y) - found.first_cell;
            let index = local.y as usize * dim + local.x as usize;
            words[start + index / CEILING_CELLS_PER_WORD] |= 1 << (index % CEILING_CELLS_PER_WORD * CEILING_CELL_BITS);
        }
        MobileCeiling { first_cell: found.first_cell.to_array(), dim: dim as u32, cells: start as u32, ..ceiling }
    }
}

/// The ceiling over a mobile on (`x`, `y`) at `z`, as over the player (`ceiling_over`), and the z of its plane: the cap
/// raised to the mobile's z + `PLAYER_VIEW_HEADROOM`, as the player's cut is (a floor at z + 15 lies under it).
pub fn mobile_ceiling(x: i32, y: i32, z: i32, cells: &impl ZViewCells) -> Option<(Ceiling, i32)> {
    ceiling_over(x, y, z, cells, true, NO_Z_VIEW_LIMIT)
        .map(|ceiling| (ceiling, ceiling.z.max(z + PLAYER_VIEW_HEADROOM)))
}

/// The ceiling over a mobile on (`x`, `y`) at `z` (`mobile_ceiling`) with the statics of it the clip reads, from
/// `cells`: those at the ceiling's z or above within `MOBILE_CEILING_CELL_RADIUS` of the mobile's cell, `land_z` giving
/// the averaged land z of a roof's cell.
fn found_ceiling(x: i32, y: i32, z: i32, cells: &impl ZViewCells, mut land_z: impl FnMut(i32, i32) -> Option<i32>)
    -> Option<FoundCeiling> {
    let (ceiling, plane_z) = mobile_ceiling(x, y, z, cells)?;
    let mut roof_land_z = |flags: u64, x, y| (flags & TaeFlag::Roof.bits() != 0).then(|| land_z(x, y)).flatten();
    let first_cell = IVec2::new(x, y) - IVec2::splat(MOBILE_CEILING_CELL_RADIUS);
    let mut statics = Vec::new();
    for cell_y in first_cell.y..first_cell.y + MOBILE_CEILING_WINDOW_DIM {
        for cell_x in first_cell.x..first_cell.x + MOBILE_CEILING_WINDOW_DIM {
            for &(flags, object_z) in cells.objects(cell_x, cell_y) {
                if i32::from(object_z) >= ceiling.z {
                    statics.push(CeilingStatic { x: cell_x, y: cell_y, flags, z: object_z,
                        own_land_z: roof_land_z(flags, cell_x, cell_y) });
                }
            }
        }
    }
    let own_land_z = roof_land_z(ceiling.flags, ceiling.x, ceiling.y);
    Some(FoundCeiling { ceiling, plane_z, own_land_z, first_cell, statics })
}

/// Finds the ceiling over each mobile whose cell, z or map changed, or the placed items around whose cell did, or all
/// when the map data did.
pub fn sys_update_mobile_ceilings(
    settings: Res<Settings>,
    scene_state: Res<SceneStateData>,
    statics_res: Res<StaticsStoreRes>,
    tilemeta_res: Option<Res<TileMetaPackageRes>>,
    placed: Res<PlacedObjectsRes>,
    map_planes: Option<Res<MapPlanesRes>>,
    mut mobiles_q: Query<(&Transform, &mut MobileCeilingCache, Option<&MobileOnMap>)>,
    visible_land: Res<VisibleLandChunkTargets>,
    mut land: Local<PackageLand>,
) {
    let Some(tilemeta) = tilemeta_res else { return };
    let map_id = scene_state.map_id;
    let Some(statics_store) = statics_res.0.get(map_id as usize).and_then(Option::as_ref) else { return };
    land.begin_frame(visible_land.package_chunks(map_id), mobiles_q.iter().count());
    let data_changed = statics_res.is_changed() || tilemeta.is_changed();
    let show_hidden_multi_parts = settings.world_rendering.show_hidden_multi_parts;
    let placed = &placed.0;
    let statics_revision = statics_res.statics_revision(map_id);
    for (transform, mut cache, on_map) in &mut mobiles_q {
        // A mobile of another map is not drawn: its ceiling is found once back on its map.
        if !MobileOnMap::on(on_map, map_id) {
            continue;
        }
        let (x, y) = mobile_depth_cell(transform.translation.x, transform.translation.z);
        let inputs = MobileCeilingInputs { map_id, x: x as i32, y: y as i32,
            z: scale_bevy_units_to_uo_z(transform.translation.y).round() as i32, show_hidden_multi_parts,
            statics_revision };
        // The revisions of one map's log alone compare: a change of map changes the inputs.
        let placed_changed = cache.placed_revision != placed.revision() && placed.changed_after(map_id,
            cache.placed_revision, region_cells((inputs.x, inputs.y), Z_VIEW_REGION_RADIUS));
        if !data_changed && !placed_changed && cache.inputs == Some(inputs) {
            if cache.placed_revision != placed.revision() {
                cache.bypass_change_detection().placed_revision = placed.revision();
            }
            continue;
        }
        let read = |radius| ZViewRegion::read(&mut statics_store.lock(), tilemeta.for_world_analyses(),
            placed, show_hidden_multi_parts, map_id, (inputs.x, inputs.y), radius);
        let land_z = |x, y| land.averaged_land_z(map_planes.as_deref(), map_id, x, y);
        // Once a ceiling is found the region is read wider, for the statics of it the clip reads, and a roof on the
        // next cell is followed to its lowest z over the player's region.
        cache.found = mobile_ceiling(inputs.x, inputs.y, inputs.z, &read(MOBILE_CEILING_PROBE_RADIUS))
            .and_then(|(probed, _)| {
                let on_own_cell = (probed.x, probed.y) == (inputs.x, inputs.y);
                let radius = if on_own_cell { MOBILE_CEILING_CELL_RADIUS } else { Z_VIEW_REGION_RADIUS };
                found_ceiling(inputs.x, inputs.y, inputs.z, &read(radius), land_z)
            });
        cache.inputs = Some(inputs);
        cache.placed_revision = placed.revision();
    }
}

/// art/mobile_ground.wesl `mobile_ceiling_clips` in the isometric camera, whose line of sight runs along (1, 1, 1)
/// toward it, and the ceiling over a mobile among a few statics, for the tests of the clip (draw.rs).
#[cfg(test)]
pub(super) mod mirror {
    use super::*;
    use std::collections::HashMap;
    use crate::util_lib::wesl_source::wesl_const;
    use crate::world::coords::scale_uo_z_to_bevy_units;
    use super::super::ground::mirror::{window_code, GROUND_WESL};

    /// The statics of a few cells, as (tile flags, z).
    #[derive(Default)]
    pub struct Cells(HashMap<(i32, i32), Vec<(u64, i16)>>);

    impl Cells {
        pub fn with(mut self, x: i32, y: i32, flags: u64, z: i16) -> Self {
            self.0.entry((x, y)).or_default().push((flags, z));
            self
        }
    }

    impl ZViewCells for Cells {
        fn objects(&self, x: i32, y: i32) -> &[(u64, i16)] {
            self.0.get(&(x, y)).map_or(&[], Vec::as_slice)
        }
    }

    /// The ceiling over a mobile on (`x`, `y`) at `z` among `cells` (`found_ceiling`), over land at 0.
    pub fn ceiling_among(x: i32, y: i32, z: i32, cells: &Cells) -> MobileCeilingCache {
        MobileCeilingCache { found: found_ceiling(x, y, z, cells, |_, _| Some(0)), ..default() }
    }

    /// The constants the shader shares with this file.
    pub fn check_shader_constants() {
        assert_eq!(wesl_const(GROUND_WESL, "MOBILE_CEILING_CELL_BITS"), format!("{CEILING_CELL_BITS}u"));
        assert_eq!(wesl_const(GROUND_WESL, "MOBILE_CEILING_CELLS_PER_WORD"), format!("{CEILING_CELLS_PER_WORD}u"));
    }

    /// Whether the pixel at `point` on a mobile's card is left out under `ceiling`, placed in `words`.
    pub fn clips(point: Vec3, ceiling: &MobileCeiling, words: &[u32]) -> bool {
        let plane_y = scale_uo_z_to_bevy_units(ceiling.z);
        if ceiling.present == 0 || ceiling.dim == 0 || point.y <= plane_y {
            return false;
        }
        let hit = point + Vec3::ONE * (plane_y - point.y);
        let cell = IVec2::new(hit.x.floor() as i32, hit.z.floor() as i32);
        window_code(words, IVec2::from_array(ceiling.first_cell), ceiling.dim, ceiling.cells, cell, CEILING_CELL_BITS)
            == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::mirror::{ceiling_among, Cells};
    use super::super::ground::mirror::window_code;
    use crate::world::z_view::compute_z_view_cut;

    const FLOOR: u64 = TaeFlag::Surface.bits() | TaeFlag::Background.bits();
    const ROOF: u64 = TaeFlag::Roof.bits();
    const FOLIAGE: u64 = TaeFlag::Foliage.bits();
    const TRANSPARENT_ROOF: u64 = TaeFlag::Roof.bits() | TaeFlag::Transparent.bits();

    fn cache(found: Option<(Ceiling, i32)>) -> MobileCeilingCache {
        MobileCeilingCache { inputs: None, placed_revision: 0, found: found.map(|(ceiling, plane_z)| FoundCeiling {
            ceiling, plane_z, own_land_z: None, first_cell: IVec2::ZERO, statics: Vec::new() }) }
    }

    /// The ceiling over a mobile is the one the player's rule finds: a floor above on its cell, the lowest of the roof
    /// on the next cell, and nothing in the open or under foliage and see-through roofs.
    #[test]
    fn a_mobile_takes_the_players_ceiling() {
        let room = Cells::default().with(10, 10, FLOOR, 20).with(10, 10, FLOOR, 40).with(11, 11, ROOF, 60)
            .with(12, 12, ROOF, 66);
        let (floor, plane_z) = mobile_ceiling(10, 10, 20, &room).unwrap();
        assert_eq!((floor.z, floor.x, floor.y, plane_z), (40, 10, 10, 40), "the storey above");
        let (roof, plane_z) = mobile_ceiling(10, 10, 40, &room).unwrap();
        assert_eq!((roof.z, roof.x, roof.y, plane_z), (60, 11, 11, 60), "the roof on the next cell");
        assert_eq!(compute_z_view_cut(10, 10, 40, Some(0), &room).max_z, 60, "as the player's cut");
        // The roof's lowest z, its eaves, under the tile on the next cell.
        let eaves = Cells::default().with(11, 11, ROOF, 70).with(12, 11, ROOF, 66).with(13, 11, ROOF, 62);
        assert_eq!(mobile_ceiling(10, 10, 40, &eaves).map(|(ceiling, plane_z)| (ceiling.z, plane_z)), Some((62, 62)));
        assert_eq!(mobile_ceiling(10, 10, 0, &Cells::default()), None, "in the open");
        let skipped = Cells::default().with(10, 10, FOLIAGE, 30).with(11, 11, TRANSPARENT_ROOF, 30);
        assert_eq!(mobile_ceiling(10, 10, 0, &skipped), None, "under a tree's crown and a see-through roof");
        assert_eq!(mobile_ceiling(10, 10, 0, &Cells::default().with(10, 10, FLOOR, 14)), None, "no higher than 14");
    }

    /// A low cap is raised to the mobile's z + 16, as the player's cut is: a floor at z + 15 lies under the plane.
    #[test]
    fn a_low_ceiling_plane_is_raised_to_the_headroom() {
        let cells = Cells::default().with(10, 10, FLOOR, 15);
        let (floor, plane_z) = mobile_ceiling(10, 10, 0, &cells).unwrap();
        assert_eq!((floor.z, plane_z), (15, PLAYER_VIEW_HEADROOM));
    }

    /// The ceiling is handed to the shader only while the player's cut draws it: in the open the roof over a mobile in
    /// a house is drawn; with the player under the same roof, or on the floor below the storey over the mobile, it is
    /// not, and the mobile draws whole.
    #[test]
    fn only_a_drawn_ceiling_orders_the_pixels_above_it() {
        let house = Cells::default().with(10, 10, FLOOR, 20).with(11, 11, ROOF, 45).with(5, 5, FLOOR, 20)
            .with(6, 6, ROOF, 45);
        let mobile = cache(mobile_ceiling(10, 10, 20, &house));
        assert_eq!(mobile.drawn_plane_z(&ZViewCut::NONE), Some(45), "the player outside, without the z-view");
        let outside = compute_z_view_cut(0, 0, 0, Some(0), &house);
        assert_eq!(mobile.drawn_plane_z(&outside), Some(45), "the player outside");
        let inside = compute_z_view_cut(5, 5, 20, Some(0), &house);
        assert!(inside.hide_roofs);
        assert_eq!(mobile.drawn_plane_z(&inside), None, "the player under the roof: the roofs go");
        let storeys = Cells::default().with(10, 10, FLOOR, 0).with(10, 10, FLOOR, 20).with(5, 5, FLOOR, 0)
            .with(5, 5, FLOOR, 20);
        let downstairs = cache(mobile_ceiling(10, 10, 0, &storeys));
        assert_eq!(downstairs.drawn_plane_z(&ZViewCut::NONE), Some(20));
        assert_eq!(downstairs.drawn_plane_z(&compute_z_view_cut(5, 5, 0, Some(0), &storeys)), None,
            "the player downstairs too: the storey above goes");
        assert_eq!(cache(None).drawn_plane_z(&ZViewCut::NONE), None);
    }

    /// With the clip, a ceiling placed in a frame's words marks the cells of its window where the z-view's cut draws a
    /// static of it, after the words already there; without, it takes none, and the plane alone goes to the shader. A
    /// ceiling the cut hides goes as none, and a static of it the cut hides leaves its cell unmarked.
    #[test]
    fn the_clip_marks_the_cells_where_the_ceiling_is_drawn() {
        const ROOF_Z: i16 = 30;
        // A second, higher roof beside the house, and where the cut below hides it.
        const TOWER_ROOF_Z: i16 = 50;
        const TOWER_CUT_Z: i32 = 40;
        const WORDS_BEFORE: [u32; 2] = [7, 7];
        mirror::check_shader_constants();
        let mut house = Cells::default().with(5, 5, FLOOR, 0);
        for (x, y) in (8..=12).flat_map(|x| (8..=12).map(move |y| (x, y))) {
            house = house.with(x, y, ROOF, ROOF_Z);
        }
        let house = house.with(13, 9, ROOF, TOWER_ROOF_Z).with(3, 3, FLOOR, ROOF_Z);
        let mobile = ceiling_among(10, 10, 0, &house);
        let mut words = WORDS_BEFORE.to_vec();
        let placed = mobile.place(&ZViewCut::NONE, true, &mut words);
        let side = MOBILE_CEILING_WINDOW_DIM as u32;
        assert_eq!(placed, MobileCeiling { z: f32::from(ROOF_Z), present: 1, first_cell: [0, 0], dim: side,
            cells: WORDS_BEFORE.len() as u32, _pad: [0; 2] });
        assert_eq!(words.len(), WORDS_BEFORE.len() + (side * side).div_ceil(u32::BITS) as usize);
        assert_eq!(words[..WORDS_BEFORE.len()], WORDS_BEFORE);
        let marked = |placed: MobileCeiling, words: &[u32], x, y| window_code(words,
            IVec2::from_array(placed.first_cell), placed.dim, placed.cells, IVec2::new(x, y), CEILING_CELL_BITS) == 1;
        assert!(marked(placed, &words, 8, 8) && marked(placed, &words, 12, 12) && marked(placed, &words, 13, 9));
        assert!(marked(placed, &words, 3, 3), "what else stands at the ceiling's z or above");
        assert!(!marked(placed, &words, 13, 13) && !marked(placed, &words, 7, 10), "past the eaves");
        assert!(!marked(placed, &words, 5, 5), "under the ceiling's z");
        let mut without = WORDS_BEFORE.to_vec();
        assert_eq!(mobile.place(&ZViewCut::NONE, false, &mut without),
            MobileCeiling { z: f32::from(ROOF_Z), present: 1, ..default() });
        assert_eq!(without, WORDS_BEFORE, "the clip off");
        let tower_cut = ZViewCut { max_z: TOWER_CUT_Z, ..ZViewCut::NONE };
        let mut cut_words = vec![];
        let cut = mobile.place(&tower_cut, true, &mut cut_words);
        assert!(marked(cut, &cut_words, 10, 10) && !marked(cut, &cut_words, 13, 9), "the higher roof cut away");
        let inside = compute_z_view_cut(9, 9, 0, Some(0), &house);
        assert!(inside.hide_roofs);
        let mut hidden_words = vec![];
        assert_eq!(mobile.place(&inside, true, &mut hidden_words), MobileCeiling::default(), "the player inside");
        assert!(hidden_words.is_empty());
        assert_eq!(ceiling_among(10, 10, 0, &Cells::default()).place(&ZViewCut::NONE, true, &mut hidden_words),
            MobileCeiling::default(), "in the open");
        assert!(hidden_words.is_empty());
    }

    /// KR's cut hides a roof by its layer over the land of its own cell: each static of the ceiling keeps the land z
    /// of its own, so a roof's cells over lower land, whose layer is higher, are left unmarked.
    #[test]
    fn the_clip_reads_each_roofs_layer_over_its_own_land() {
        use crate::world::z_view::{kr_light_layer, kr_roof_is_hidden};
        const ROOF_Z: i16 = 30;
        const HIGH_LAND_Z: i32 = 30;
        const LOW_LAND_Z: i32 = 0;
        const LOW_LAND_X: i32 = 9;
        let house = Cells::default().with(11, 11, ROOF, ROOF_Z).with(12, 12, ROOF, ROOF_Z)
            .with(LOW_LAND_X, 9, ROOF, ROOF_Z);
        let land_z = |x, _| Some(if x == LOW_LAND_X { LOW_LAND_Z } else { HIGH_LAND_Z });
        let mobile = MobileCeilingCache { found: found_ceiling(10, 10, 0, &house, land_z), ..default() };
        let player_layer = kr_light_layer(ROOF_Z, HIGH_LAND_Z as i16);
        assert!(kr_roof_is_hidden(ROOF_Z, LOW_LAND_Z, player_layer)
            && !kr_roof_is_hidden(ROOF_Z, HIGH_LAND_Z, player_layer));
        let kr = ZViewCut { roof_layer: Some(player_layer), ..ZViewCut::NONE };
        let mut words = vec![];
        let placed = mobile.place(&kr, true, &mut words);
        assert_eq!(placed.present, 1, "the roof over the mobile stays");
        let marked = |x, y| window_code(&words, IVec2::from_array(placed.first_cell), placed.dim, placed.cells,
            IVec2::new(x, y), CEILING_CELL_BITS) == 1;
        assert!(marked(11, 11) && marked(12, 12));
        assert!(!marked(LOW_LAND_X, 9), "the roof over lower land goes");
    }
}
