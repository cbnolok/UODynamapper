//! The roof or upper floor over a mobile, under which the art shader orders the pixels of a tall body poking through
//! it (art/depth.wesl `mobile_fragment_view_z`): a dragon in a house shows its head through the roof otherwise, the
//! card standing at the mobile's depth and the roof tiles behind it ordered farther. With
//! `world_rendering.clip_mobiles_under_roofs` (`clips_under_roofs`) a mobile with a static of that ceiling drawn on
//! its own cell leaves out its pixels above the ceiling's plane (art/main.wesl): the ceiling covers those that lie under
//! it, and a daemon's wing tips no longer show over the ridge or past the gable of the roof it stands under. A mobile
//! behind a porch's roof, whose ceiling is on the next cell alone, keeps them: its body rises over the roof in front.
//! So does a mobile under an eave or a porch's front row, whose ceiling the player's rule does not find: the roof's
//! tiles cover what lies under them, and its body in front of the wall below shows. The Classic clients clip nothing.
//!
//! The ceiling is the player's (z_view.rs `ceiling_over`, ClassicUO's `GameScene.UpdateMaxDrawZ`): a floor on the
//! mobile's cell more than `PLAYER_CEILING_MIN_RISE` above it, or a roof on the cell (x+1, y+1), which caps at the
//! lowest z of its roof; or a roof on the mobile's own cell that much above it, which that rule skips, where it caps
//! lower (`own_cell_roof`): under an eave or a porch's front row the next cell holds no roof, and the player's rule
//! finds none. Its plane is raised to the mobile's z + `PLAYER_VIEW_HEADROOM`, as the player's cut is. It is
//! found when the mobile's cell, z or map changes, or the map data or the placed items around it do, and handed to the
//! shader only while the z-view's cut draws the static that found it: with the player in the same building the roof
//! goes, and the mobile draws whole.
//!
//! The clip reads the statics on the mobile's cell at the ceiling's z or above, found with it (`found_ceiling`), for
//! the player's ceiling alone; each frame it takes the ceiling while the z-view's cut draws one of them
//! (`MobileCeilingCache::place`).

use bevy::{ecs::system::SystemParam, prelude::*};
use bytemuck::{Pod, Zeroable};
use crate::content::{MapPlanesRes, TileMetaPackageRes};
use crate::render::scene::{SceneStateData, VisibleLandChunkTargets};
use crate::settings::{SectWorldRendering, Settings};
use crate::world::coords::scale_bevy_units_to_uo_z;
use crate::world::placed::PlacedObjectsRes;
use crate::world::statics::StaticsStoreRes;
use crate::world::z_view::{ceiling_over, region_cells, Ceiling, PackageLand, ZViewCells, ZViewCut, ZViewRegion,
    CEILING_SKIP_FLAGS, NO_Z_VIEW_LIMIT, PLAYER_CEILING_MIN_RISE, PLAYER_VIEW_HEADROOM, Z_VIEW_REGION_RADIUS};
use uocf::enhanced::tileart::TaeFlag;
use super::draw::mobile_depth_cell;
use super::MobileOnMap;

/// How far around a mobile's cell the map is read first, in cells: its own and the cell (x+1, y+1), the two the
/// ceiling is found on. A roof found there is followed to its lowest z over the player's region
/// (`Z_VIEW_REGION_RADIUS`).
const MOBILE_CEILING_PROBE_RADIUS: i32 = 1;

/// The roof or upper floor drawn over a mobile, as the art sprite shader reads it (art/art_bindings.wesl
/// `MobileCeiling`, art/depth.wesl `mobile_fragment_view_z`): the z of its plane, when `present` is not 0. The mobile's
/// pixels above it are ordered under it there, so the roof tiles cover a head poking through them; with `clip` not 0
/// they are left out (art/main.wesl, `MobileCeilingCache::place`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct MobileCeiling {
    pub z: f32,
    pub present: u32,
    pub clip: u32,
    pub _pad: u32,
}

/// The ceiling over a mobile, found when what it is found from changes (`CeilingFinder::update`).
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
    /// The statics on the mobile's cell at the ceiling's z or above, but see-through ones: the ceiling over the mobile
    /// itself, while one of them is drawn (`MobileCeilingCache::place`). None for a roof the player's rule skips
    /// (`own_cell_roof`), which clips nothing.
    over_mobile: Vec<CeilingStatic>,
}

/// A static on a mobile's cell at the z of the ceiling over it or above (`found_ceiling`): its cell, tile flags and z,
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
    /// with `clip` (`clips_under_roofs`) it clips the mobile while `cut` draws a static of it on the mobile's own
    /// cell. A roof on the next cell alone, the one in front of a mobile behind a porch, orders its pixels but clips
    /// none, and so does a roof on the mobile's own cell that the player's rule skips, under an eave or a porch's front
    /// row.
    pub fn place(&self, cut: &ZViewCut, clip: bool) -> MobileCeiling {
        let Some(found) = self.drawn(cut) else { return MobileCeiling::default() };
        let over_mobile = clip && found.over_mobile.iter().any(|item| !item.hidden_by(cut));
        MobileCeiling { z: found.plane_z as f32, present: 1, clip: u32::from(over_mobile), _pad: 0 }
    }
}

/// Whether the mobiles under a drawn roof or upper floor are clipped to it (`MobileCeilingCache::place`): with
/// `world_rendering.clip_mobiles_under_roofs`, while the statics are drawn. With `enable_statics` off no roof is on
/// screen, though the z-view's cut, which never reads that setting, counts it drawn.
pub fn clips_under_roofs(world: &SectWorldRendering) -> bool {
    world.clip_mobiles_under_roofs && world.enable_statics
}

/// The ceiling over a mobile on (`x`, `y`) at `z` and the z of its plane: the player's (`players_ceiling`), or the roof
/// on its own cell that rule skips (`own_cell_roof`) where that caps lower; the cap raised to the mobile's z +
/// `PLAYER_VIEW_HEADROOM`, as the player's cut is (a floor at z + 15 lies under it).
pub fn mobile_ceiling(x: i32, y: i32, z: i32, cells: &impl ZViewCells) -> Option<(Ceiling, i32)> {
    players_ceiling(x, y, z, cells).into_iter().chain(own_cell_roof(x, y, z, cells))
        .min_by_key(|ceiling| ceiling.z)
        .map(|ceiling| (ceiling, ceiling.z.max(z + PLAYER_VIEW_HEADROOM)))
}

/// The ceiling the player's rule finds over a body on (`x`, `y`) at `z` (`ceiling_over`).
fn players_ceiling(x: i32, y: i32, z: i32, cells: &impl ZViewCells) -> Option<Ceiling> {
    ceiling_over(x, y, z, cells, true, NO_Z_VIEW_LIMIT)
}

/// The lowest roof on (`x`, `y`) more than `PLAYER_CEILING_MIN_RISE` above `z`, neither walkable nor see-through,
/// capping at its own z: the roof over a body on that cell, which the player's rule skips (`ceiling_over` takes a
/// roof on the body's own cell only as a floor). Under an eave it is the only roof the mobile has over it.
fn own_cell_roof(x: i32, y: i32, z: i32, cells: &impl ZViewCells) -> Option<Ceiling> {
    let ceiling_min = z + PLAYER_CEILING_MIN_RISE;
    cells.objects(x, y).iter()
        .filter(|&&(flags, object_z)| i32::from(object_z) > ceiling_min && flags & TaeFlag::Roof.bits() != 0
            && flags & (CEILING_SKIP_FLAGS | TaeFlag::Surface.bits()) == 0)
        .min_by_key(|&&(_, object_z)| object_z)
        .map(|&(flags, object_z)| Ceiling { z: i32::from(object_z), x, y, flags, object_z })
}

/// The ceiling over a mobile on (`x`, `y`) at `z` (`mobile_ceiling`) with the statics on its cell the clip reads, from
/// `cells`: those at the ceiling's z or above but see-through ones (`CEILING_SKIP_FLAGS`), and none when the player's
/// rule does not find the ceiling, `land_z` giving the averaged land z of a roof's cell.
fn found_ceiling(x: i32, y: i32, z: i32, cells: &impl ZViewCells, mut land_z: impl FnMut(i32, i32) -> Option<i32>)
    -> Option<FoundCeiling> {
    let (ceiling, plane_z) = mobile_ceiling(x, y, z, cells)?;
    let mut roof_land_z = |flags: u64, x, y| (flags & TaeFlag::Roof.bits() != 0).then(|| land_z(x, y)).flatten();
    // A roof on the mobile's cell that the player's rule skips covers the edge of a roof, an eave or a porch's front
    // row: clipped to it, the body in front of the wall below would be cut flat at its height.
    let over_mobile = if players_ceiling(x, y, z, cells) == Some(ceiling) {
        cells.objects(x, y).iter()
            .filter(|&&(flags, object_z)| i32::from(object_z) >= ceiling.z && flags & CEILING_SKIP_FLAGS == 0)
            .map(|&(flags, object_z)| CeilingStatic { x, y, flags, z: object_z, own_land_z: roof_land_z(flags, x, y) })
            .collect()
    } else {
        Vec::new()
    };
    let own_land_z = roof_land_z(ceiling.flags, ceiling.x, ceiling.y);
    Some(FoundCeiling { ceiling, plane_z, own_land_z, over_mobile })
}

/// What the ceilings over mobiles, and over the effects that play on them, are found in.
#[derive(SystemParam)]
pub struct CeilingFinder<'w, 's> {
    settings: Res<'w, Settings>,
    scene_state: Res<'w, SceneStateData>,
    statics_res: Res<'w, StaticsStoreRes>,
    tilemeta_res: Option<Res<'w, TileMetaPackageRes>>,
    placed: Res<'w, PlacedObjectsRes>,
    map_planes: Option<Res<'w, MapPlanesRes>>,
    visible_land: Res<'w, VisibleLandChunkTargets>,
    land: Local<'s, PackageLand>,
}

impl CeilingFinder<'_, '_> {
    /// Begins a frame in which at most `count` ceilings are looked for.
    pub fn begin_frame(&mut self, count: usize) {
        self.land.begin_frame(self.visible_land.package_chunks(self.scene_state.map_id), count);
    }

    /// Finds the ceiling over what stands at `translation` on the scene's map again, if its cell or z changed since
    /// `cache` was found, or the placed items around the cell or the map data did.
    pub fn update(&mut self, cache: &mut MobileCeilingCache, translation: Vec3) {
        let Some(tilemeta) = &self.tilemeta_res else { return };
        let map_id = self.scene_state.map_id;
        let Some(statics_store) = self.statics_res.0.get(map_id as usize).and_then(Option::as_ref) else { return };
        let show_hidden_multi_parts = self.settings.world_rendering.show_hidden_multi_parts;
        let placed = &self.placed.0;
        let (x, y) = mobile_depth_cell(translation.x, translation.z);
        let inputs = MobileCeilingInputs { map_id, x: x as i32, y: y as i32,
            z: scale_bevy_units_to_uo_z(translation.y).round() as i32, show_hidden_multi_parts,
            statics_revision: self.statics_res.statics_revision(map_id) };
        // The revisions of one map's log alone compare: a change of map changes the inputs.
        let placed_changed = cache.placed_revision != placed.revision() && placed.changed_after(map_id,
            cache.placed_revision, region_cells((inputs.x, inputs.y), Z_VIEW_REGION_RADIUS));
        cache.placed_revision = placed.revision();
        let data_changed = self.statics_res.is_changed() || tilemeta.is_changed();
        if !data_changed && !placed_changed && cache.inputs == Some(inputs) {
            return;
        }
        let read = |radius| ZViewRegion::read(&mut statics_store.lock(), tilemeta.for_world_analyses(),
            placed, show_hidden_multi_parts, map_id, (inputs.x, inputs.y), radius);
        let land_z = |x, y| self.land.averaged_land_z(self.map_planes.as_deref(), map_id, x, y);
        let mut region = read(MOBILE_CEILING_PROBE_RADIUS);
        // A roof on the next cell is followed to its lowest z over the player's region, to weigh against the roof
        // on the mobile's own cell too.
        if players_ceiling(inputs.x, inputs.y, inputs.z, &region)
            .is_some_and(|ceiling| (ceiling.x, ceiling.y) != (inputs.x, inputs.y)) {
            region = read(Z_VIEW_REGION_RADIUS);
        }
        cache.found = found_ceiling(inputs.x, inputs.y, inputs.z, &region, land_z);
        cache.inputs = Some(inputs);
    }
}

/// Keeps the ceilings over the mobiles. A mobile of another map is not drawn: its ceiling is found once back on its
/// map.
pub fn sys_update_mobile_ceilings(
    mut finder: CeilingFinder,
    mut mobiles_q: Query<(&Transform, &mut MobileCeilingCache, Option<&MobileOnMap>)>,
) {
    finder.begin_frame(mobiles_q.iter().count());
    let map_id = finder.scene_state.map_id;
    for (transform, mut cache, on_map) in &mut mobiles_q {
        if MobileOnMap::on(on_map, map_id) {
            finder.update(&mut cache, transform.translation);
        }
    }
}

/// art/main.wesl's clip of a mobile under its ceiling, and the ceiling over a mobile among a few statics, for the tests
/// of the clip (draw.rs).
#[cfg(test)]
pub(super) mod mirror {
    use super::*;
    use std::collections::HashMap;
    use crate::world::coords::scale_uo_z_to_bevy_units;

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

    /// Whether the pixel at `point` on a mobile's card is left out under `ceiling`: above its plane, with the clip.
    pub fn clips(point: Vec3, ceiling: &MobileCeiling) -> bool {
        ceiling.clip != 0 && point.y > scale_uo_z_to_bevy_units(ceiling.z)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::mirror::{ceiling_among, Cells};
    use crate::world::z_view::compute_z_view_cut;

    const FLOOR: u64 = TaeFlag::Surface.bits() | TaeFlag::Background.bits();
    const ROOF: u64 = TaeFlag::Roof.bits();
    const FOLIAGE: u64 = TaeFlag::Foliage.bits();
    const TRANSPARENT_ROOF: u64 = TaeFlag::Roof.bits() | TaeFlag::Transparent.bits();
    /// The z of an eave (`eave`), how much its roof rises a cell westwards up to the ridge, and how many cells.
    const EAVE_Z: i16 = 27;
    const ROOF_RISE: i16 = 3;
    const RIDGE_CELLS: i32 = 3;
    /// A porch's roof, and a house's roof over the cell in front of it.
    const PORCH_Z: i16 = 20;
    const HOUSE_ROOF_Z: i16 = 40;

    /// A roof whose eave is on (`x`, `y`) and the cells north and south of it, rising westwards to the ridge: none is
    /// on the cell (x+1, y+1).
    fn eave(x: i32, y: i32) -> Cells {
        let mut eave = Cells::default();
        for cell_x in x - RIDGE_CELLS..=x {
            for cell_y in y - RIDGE_CELLS..=y + RIDGE_CELLS {
                eave = eave.with(cell_x, cell_y, ROOF, EAVE_Z + ROOF_RISE * (x - cell_x) as i16);
            }
        }
        eave
    }

    fn cache(found: Option<(Ceiling, i32)>) -> MobileCeilingCache {
        MobileCeilingCache { inputs: None, placed_revision: 0, found: found.map(|(ceiling, plane_z)| FoundCeiling {
            ceiling, plane_z, own_land_z: None, over_mobile: Vec::new() }) }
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

    /// Under an eave the roof is on the mobile's own cell and on none in front, where the player's rule looks for one:
    /// the lowest roof on the mobile's cell more than 14 above it is its ceiling, at its own z, while the player's cut
    /// there hides nothing. A lower roof on its cell beats the player's ceiling (a porch's roof under a house's), a
    /// higher one leaves it (in a house, the roof in front caps at the eaves). A walkable roof is the player's rule's
    /// own; a see-through one, or one no higher than 14, is none.
    #[test]
    fn a_roof_on_the_mobiles_own_cell_is_its_ceiling() {
        const LOW_ROOF_Z: i16 = 14;
        let (x, y) = (10, 10);
        let eave = eave(x, y);
        assert_eq!(players_ceiling(x, y, 0, &eave), None, "the player's rule finds none");
        let (roof, plane_z) = mobile_ceiling(x, y, 0, &eave).unwrap();
        assert_eq!((roof.x, roof.y, roof.z, plane_z), (x, y, i32::from(EAVE_Z), i32::from(EAVE_Z)));
        assert_eq!(compute_z_view_cut(x, y, 0, Some(0), &eave), ZViewCut::NONE, "the player under the eave");
        let porch = Cells::default().with(x, y, ROOF, PORCH_Z).with(x + 1, y + 1, ROOF, HOUSE_ROOF_Z);
        assert_eq!(mobile_ceiling(x, y, 0, &porch).map(|(ceiling, _)| (ceiling.x, ceiling.z)),
            Some((x, i32::from(PORCH_Z))), "the porch's roof under the house's");
        // In the house the next cell's roof caps at the eaves, under the roof on the mobile's cell.
        let (inside, _) = mobile_ceiling(x - 1, y, 0, &eave).unwrap();
        assert_eq!((inside.x, inside.y, inside.z), (x, y + 1, i32::from(EAVE_Z)), "the player's ceiling");
        let walkable = Cells::default().with(x, y, ROOF | FLOOR, PORCH_Z);
        assert_eq!(mobile_ceiling(x, y, 0, &walkable), players_ceiling(x, y, 0, &walkable)
            .map(|ceiling| (ceiling, i32::from(PORCH_Z))));
        assert!(players_ceiling(x, y, 0, &walkable).is_some());
        for (flags, z, what) in [(TRANSPARENT_ROOF, PORCH_Z, "see-through"), (ROOF, LOW_ROOF_Z, "no higher than 14")] {
            assert_eq!(mobile_ceiling(x, y, 0, &Cells::default().with(x, y, flags, z)), None, "{what}");
        }
    }

    /// A roof on the mobile's cell that the player's rule skips orders the pixels above its plane but clips none, with
    /// the clip on: under an eave or a porch's front row, which have no roof in front, and under a porch's roof below
    /// the house's in front. In the house the player's ceiling, the roof in front capping at the eaves, still clips.
    #[test]
    fn a_roof_the_players_rule_skips_clips_none() {
        let (x, y) = (10, 10);
        let ordered = |z: i16| MobileCeiling { z: f32::from(z), present: 1, clip: 0, _pad: 0 };
        let placed = |x, y, cells: &Cells| ceiling_among(x, y, 0, cells).place(&ZViewCut::NONE, true);
        assert_eq!(placed(x, y, &eave(x, y)), ordered(EAVE_Z), "under the eave");
        // The porch's two rows, the mobile on the front one: the cell (x+1, y+1) is in the open.
        let porch = (x - 1..=x + 1).flat_map(|cell_x| [(cell_x, y - 1), (cell_x, y)])
            .fold(Cells::default(), |cells, (cell_x, cell_y)| cells.with(cell_x, cell_y, ROOF, PORCH_Z));
        assert_eq!(placed(x, y, &porch), ordered(PORCH_Z), "on the porch's front row");
        let under_house = Cells::default().with(x, y, ROOF, PORCH_Z).with(x + 1, y + 1, ROOF, HOUSE_ROOF_Z);
        assert_eq!(placed(x, y, &under_house), ordered(PORCH_Z), "the porch's roof under the house's");
        assert_eq!(placed(x - 1, y, &eave(x, y)), MobileCeiling { clip: 1, ..ordered(EAVE_Z) }, "in the house");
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

    /// With the clip, a ceiling with a static on the mobile's own cell clips the mobile while the z-view's cut draws that
    /// static; on the next cell alone, the roof in front of a mobile behind a porch, it orders the pixels above it but
    /// clips none, and so does a see-through static on the mobile's cell. Without the clip, or with the ceiling hidden,
    /// none is clipped.
    #[test]
    fn the_clip_takes_a_ceiling_drawn_on_the_mobiles_cell() {
        const ROOF_Z: i16 = 30;
        // A higher roof over the mobile's cell, and where the cut below hides it.
        const TOWER_ROOF_Z: i16 = 50;
        const TOWER_CUT_Z: i32 = 40;
        let mut house = Cells::default();
        for (x, y) in (8..=12).flat_map(|x| (8..=12).map(move |y| (x, y))) {
            house = house.with(x, y, ROOF, ROOF_Z);
        }
        let clipped = MobileCeiling { z: f32::from(ROOF_Z), present: 1, clip: 1, _pad: 0 };
        let ordered = MobileCeiling { clip: 0, ..clipped };
        let mobile = ceiling_among(10, 10, 0, &house);
        assert_eq!(mobile.place(&ZViewCut::NONE, true), clipped);
        assert_eq!(mobile.place(&ZViewCut::NONE, false), ordered, "the clip off");
        assert_eq!(ceiling_among(7, 7, 0, &house).place(&ZViewCut::NONE, true), ordered, "behind the roof");
        let leaves = Cells::default().with(11, 11, ROOF, ROOF_Z).with(10, 10, FOLIAGE, ROOF_Z);
        assert_eq!(ceiling_among(10, 10, 0, &leaves).place(&ZViewCut::NONE, true), ordered, "under leaves");
        let tower = Cells::default().with(11, 11, ROOF, ROOF_Z).with(10, 10, ROOF, TOWER_ROOF_Z);
        let under_tower = ceiling_among(10, 10, 0, &tower);
        assert_eq!(under_tower.place(&ZViewCut::NONE, true), clipped);
        let tower_cut = ZViewCut { max_z: TOWER_CUT_Z, ..ZViewCut::NONE };
        assert_eq!(under_tower.place(&tower_cut, true), ordered, "the roof over the mobile cut away");
        let inside = compute_z_view_cut(9, 9, 0, Some(0), &house);
        assert!(inside.hide_roofs);
        assert_eq!(mobile.place(&inside, true), MobileCeiling::default(), "the player inside");
        assert_eq!(ceiling_among(10, 10, 0, &Cells::default()).place(&ZViewCut::NONE, true), MobileCeiling::default(),
            "in the open");
    }

    /// KR's cut hides a roof by its layer over the land of its own cell: the roof on the mobile's cell keeps the land z
    /// of its own, so over lower land, whose layer is higher, it goes and clips nothing, while the roof on the next cell
    /// that found the ceiling stays.
    #[test]
    fn the_clip_reads_the_roofs_layer_over_its_own_land() {
        use crate::world::z_view::{kr_light_layer, kr_roof_is_hidden};
        const ROOF_Z: i16 = 30;
        const HIGH_LAND_Z: i32 = 30;
        const LOW_LAND_Z: i32 = 0;
        const X: i32 = 10;
        const Y: i32 = 10;
        let house = Cells::default().with(X, Y, ROOF, ROOF_Z).with(X + 1, Y + 1, ROOF, ROOF_Z);
        let player_layer = kr_light_layer(ROOF_Z, HIGH_LAND_Z as i16);
        assert!(kr_roof_is_hidden(ROOF_Z, LOW_LAND_Z, player_layer)
            && !kr_roof_is_hidden(ROOF_Z, HIGH_LAND_Z, player_layer));
        let kr = ZViewCut { roof_layer: Some(player_layer), ..ZViewCut::NONE };
        let placed = |mobile_land_z: i32| {
            let land_z = move |x, _| Some(if x == X { mobile_land_z } else { HIGH_LAND_Z });
            let placed = MobileCeilingCache { found: found_ceiling(X, Y, 0, &house, land_z), ..default() }
                .place(&kr, true);
            (placed.present, placed.clip)
        };
        assert_eq!(placed(HIGH_LAND_Z), (1, 1));
        assert_eq!(placed(LOW_LAND_Z), (1, 0), "the roof over lower land goes");
    }

    /// The clip follows its setting while the statics are drawn, and never without them: no roof is on screen then.
    #[test]
    fn the_clip_needs_the_statics_drawn() {
        let mut world = crate::settings::bundled_settings().world_rendering;
        world.enable_statics = true;
        world.clip_mobiles_under_roofs = true;
        assert!(clips_under_roofs(&world));
        world.enable_statics = false;
        assert!(!clips_under_roofs(&world), "the statics off");
        world.enable_statics = true;
        world.clip_mobiles_under_roofs = false;
        assert!(!clips_under_roofs(&world), "the clip off");
    }
}
