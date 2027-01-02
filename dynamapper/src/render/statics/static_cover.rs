//! The statics and the land under cover: those a floor or roof drawn over them in their cell keeps out of the sun. The
//! styles whose `covered_sun` is below 1 scale the sun's direct light on them by it (art/shading.wesl
//! `apply_art_surface_shading`, land/main.wesl `land_sun_share`), so the floor of a room seen through a doorway, a
//! window or an arrow slit is not lit as the roof over it is, nor the ground under the eaves of a roof or a balcony.
//! No client does this; it is Dynamapper's look.
//!
//! What covers is the light cover's floor or roof (`light_cover::covers_as_floor`): a Surface or Roof of the cell, not
//! see-through, at least `LIGHT_COVER_MIN_RISE` above the static or the top of the cell's land. Walls are never under
//! cover, as their faces show outside. A cover that a static of the cell holds up, reaching from below to its z, is not
//! a ceiling but part of a pile: the blocks of a stone foundation under the stairs or pavers laid on it, a floor on the
//! wall it rests on, a crate stack. Nor is the picture that stands in for an effect: the lava bubble 0x3459 is a Surface
//! in the Enhanced tile data, and left a dark tile on the lava under it (map 2, 979,493). The chunk keeps each static's
//! covers and the covers of its cells' land (`chunk_covers`), and its assembly marks the statics and the land cells whose
//! cover the z-view's cut draws (`covered_statics`, `covered_land_cells`), so a roof the cut hides covers nothing.

use crate::render::lighting::light_cover::{covers_as_floor, CoverStatic};
use crate::world::z_view::{ZViewCut, NO_Z_VIEW_LIMIT};
use super::static_chunk_cache::StaticCut;
use uocf::enhanced::tileart::TaeFlag;

/// A static of a chunk under a cover, both by their index in the chunk's cuts (`CachedStaticChunk::cuts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct StaticCover {
    pub(super) covered: u32,
    pub(super) cover: u32,
}

/// What the statics of a chunk cover (`chunk_covers`), by their index in the chunk's cuts.
#[derive(Clone, Debug, Default)]
pub(super) struct ChunkCovers {
    /// Each static under a cover in its cell, with every cover over it.
    pub(super) statics: Vec<StaticCover>,
    /// The statics that cover their cell's land.
    pub(super) land: Vec<u32>,
}

/// The tile flags a cover has one of (`covers_as_floor`): a cell's land is read only for a static with them.
const COVER_FLAGS: u64 = TaeFlag::Surface.bits() | TaeFlag::Roof.bits();

/// What the statics of a chunk cover in their cells: `cuts` the chunk's statics, `heights` their tiledata heights and
/// `land_z` the top of a cell's land (the map package's, `PackageLand::highest_land_z`), read once for each cell with a
/// floor or roof. A cover clears the whole land quad of its cell: a cell whose land climbs to a bridge or a pier
/// beside it, a bank rising to the deck, is not under the deck, which covers at most the land's lowest corner.
pub(super) fn chunk_covers(cuts: &[StaticCut], heights: &[i8], mut land_z: impl FnMut(i32, i32) -> Option<i32>)
    -> ChunkCovers {
    let mut order: Vec<u32> = (0..cuts.len() as u32).collect();
    order.sort_unstable_by_key(|&index| (cuts[index as usize].y, cuts[index as usize].x));
    let mut covers = ChunkCovers::default();
    for cell in order.chunk_by(|&a, &b| (cuts[a as usize].x, cuts[a as usize].y) == (cuts[b as usize].x, cuts[b as usize].y)) {
        let held_up = |cover: u32| {
            let z = cuts[cover as usize].z;
            cell.iter().any(|&other| other != cover
                && cuts[other as usize].z < z && z <= cuts[other as usize].z + i16::from(heights[other as usize]))
        };
        let (x, y) = (cuts[cell[0] as usize].x, cuts[cell[0] as usize].y);
        let mut cell_land_z: Option<Option<i16>> = None;
        for &cover in cell {
            let cut = &cuts[cover as usize];
            if cut.stands_in_for_effect {
                continue;
            }
            let item = CoverStatic { flags: cut.flags, z: cut.z };
            let mut under = cell.iter().copied().filter(|&covered| cuts[covered as usize].flags & TaeFlag::Wall.bits() == 0
                && covers_as_floor(&item, cuts[covered as usize].z, NO_Z_VIEW_LIMIT)).peekable();
            let over_land = item.flags & COVER_FLAGS != 0 && cell_land_z
                .get_or_insert_with(|| land_z(x, y).and_then(|z| i16::try_from(z).ok()))
                .is_some_and(|land_z| covers_as_floor(&item, land_z, NO_Z_VIEW_LIMIT));
            if (under.peek().is_some() || over_land) && !held_up(cover) {
                covers.statics.extend(under.map(|covered| StaticCover { covered, cover }));
                if over_land {
                    covers.land.push(cover);
                }
            }
        }
    }
    covers
}

/// Whether each of a chunk's statics, by its index in `cuts`, is under a cover that `z_view` draws
/// (`ChunkCovers::statics`); `None` when none is.
pub(super) fn covered_statics(covers: &[StaticCover], cuts: &[StaticCut], z_view: &ZViewCut) -> Option<Vec<bool>> {
    let mut covered: Option<Vec<bool>> = None;
    for pair in covers {
        if !cuts[pair.cover as usize].hides(z_view) {
            covered.get_or_insert_with(|| vec![false; cuts.len()])[pair.covered as usize] = true;
        }
    }
    covered
}

/// Appends to `cells` the cells of a chunk whose land a cover that `z_view` draws covers (`ChunkCovers::land`), a cell
/// as often as it has such covers.
pub(super) fn covered_land_cells(land: &[u32], cuts: &[StaticCut], z_view: &ZViewCut, cells: &mut Vec<(i32, i32)>) {
    cells.extend(land.iter().map(|&cover| &cuts[cover as usize]).filter(|cut| !cut.hides(z_view))
        .map(|cut| (cut.x, cut.y)));
}

#[cfg(test)]
mod tests {
    use super::*;

    const FLOOR: u64 = TaeFlag::Surface.bits() | TaeFlag::Background.bits();
    const ROOF: u64 = TaeFlag::Roof.bits();
    const WALL: u64 = TaeFlag::Wall.bits() | TaeFlag::Impassable.bits();
    const BLOCK: u64 = TaeFlag::Surface.bits() | TaeFlag::Bridge.bits();
    const ITEM: u64 = 0;

    fn cut(x: i32, y: i32, flags: u64, z: i16) -> StaticCut {
        StaticCut { flags, z, x, y, ..Default::default() }
    }

    /// The covers of `statics`, (x, y, flags, z, height), over the land z `land_z` of every cell.
    fn covers_over_land(statics: &[(i32, i32, u64, i16, i8)], land_z: Option<i32>) -> (Vec<StaticCut>, ChunkCovers) {
        let cuts: Vec<StaticCut> = statics.iter().map(|&(x, y, flags, z, _)| cut(x, y, flags, z)).collect();
        let heights: Vec<i8> = statics.iter().map(|static_| static_.4).collect();
        let covers = chunk_covers(&cuts, &heights, |_, _| land_z);
        (cuts, covers)
    }

    /// The covered statics of `statics`, (x, y, flags, z, height), under `z_view`, by index.
    fn covered(statics: &[(i32, i32, u64, i16, i8)], z_view: &ZViewCut) -> Vec<usize> {
        let (cuts, covers) = covers_over_land(statics, None);
        covered_statics(&covers.statics, &cuts, z_view).map_or_else(Vec::new, |covered|
            covered.iter().enumerate().filter(|(_, covered)| **covered).map(|(index, _)| index).collect())
    }

    /// The cells of `statics`, (x, y, flags, z, height), whose land at `land_z` a cover drawn under `z_view` covers.
    fn covered_land(statics: &[(i32, i32, u64, i16, i8)], land_z: i32, z_view: &ZViewCut) -> Vec<(i32, i32)> {
        let (cuts, covers) = covers_over_land(statics, Some(land_z));
        let mut cells = Vec::new();
        covered_land_cells(&covers.land, &cuts, z_view, &mut cells);
        cells.sort_unstable();
        cells.dedup();
        cells
    }

    #[test]
    fn a_floor_and_what_stands_on_it_under_a_roof_are_covered() {
        let statics = [(10, 10, FLOOR, 0, 0), (10, 10, ITEM, 0, 4), (10, 10, ROOF, 20, 3), (11, 10, FLOOR, 0, 0)];
        assert_eq!(covered(&statics, &ZViewCut::NONE), [0, 1]);
    }

    #[test]
    fn the_wooden_fort_slit_rows_are_covered() {
        // Map 0 around 1545,1750: the upper floor's boards 0x04B6 at z35 under the roof's 0x04A9 at z55, one row in; the
        // stairs 0x073A at z15 under the roof; the wall cell with the lower wall 0x0007 (z15, 20 high), the half wall
        // 0x0012 (z35, 10 high) and the battlement 0x0016 (z55, 5 high), its boards 0x04AE at z35 and z55; and a full
        // wall cell, 0x0007 at z15 and z35, whose wall holds up the boards on its top at z55.
        let statics = [
            (1545, 1750, FLOOR, 35, 0), (1545, 1750, FLOOR, 55, 0),
            (1545, 1745, BLOCK, 15, 5), (1545, 1745, FLOOR, 55, 0),
            (1545, 1751, WALL, 15, 20), (1545, 1751, WALL, 35, 10), (1545, 1751, FLOOR, 35, 0),
            (1545, 1751, WALL, 55, 5), (1545, 1751, FLOOR, 55, 0),
            (1540, 1751, WALL, 15, 20), (1540, 1751, WALL, 35, 20), (1540, 1751, FLOOR, 35, 0),
            (1540, 1751, FLOOR, 55, 0),
        ];
        assert_eq!(covered(&statics, &ZViewCut::NONE), [0, 2, 6]);
    }

    #[test]
    fn a_roof_the_z_view_hides_covers_nothing() {
        let statics = [(10, 10, FLOOR, 0, 0), (10, 10, ROOF, 20, 3), (11, 10, FLOOR, 0, 0), (11, 10, FLOOR, 20, 0)];
        assert_eq!(covered(&statics, &ZViewCut::NONE), [0, 2]);
        let roofs_hidden = ZViewCut { hide_roofs: true, ..ZViewCut::NONE };
        assert_eq!(covered(&statics, &roofs_hidden), [2]);
        let upper_floor_hidden = ZViewCut { max_z: 20, ..ZViewCut::NONE };
        assert_eq!(covered(&statics, &upper_floor_hidden), Vec::<usize>::new());
    }

    #[test]
    fn a_wall_under_a_roof_is_not_covered() {
        let statics = [(10, 10, WALL, 0, 20), (10, 10, ROOF, 25, 3)];
        assert_eq!(covered(&statics, &ZViewCut::NONE), Vec::<usize>::new());
    }

    #[test]
    fn a_cover_held_up_from_below_covers_nothing() {
        // A stone foundation, blocks 10 high stacked at z0 and z10 under pavers at z20; crates on boards at z0, the upper
        // crate at z7 on the lower 7 high; and nothing under a floor at less than LIGHT_COVER_MIN_RISE.
        let statics = [
            (10, 10, BLOCK, 0, 10), (10, 10, BLOCK, 10, 10), (10, 10, FLOOR, 20, 0),
            (11, 10, FLOOR, 0, 0), (11, 10, BLOCK, 0, 7), (11, 10, BLOCK, 7, 7),
            (12, 10, ITEM, 0, 0), (12, 10, FLOOR, 4, 0),
        ];
        assert_eq!(covered(&statics, &ZViewCut::NONE), Vec::<usize>::new());
    }

    #[test]
    fn the_land_under_eaves_and_balconies_is_covered() {
        // Over land at z0: the thatch of a roof's eaves alone at z42 (map 1, 1504-1508,1576), a balcony's boards at
        // z20, a wall's cell whose wall holds up the boards on its top, a foundation's pavers held up by its blocks,
        // boards 4 above the land, a see-through roof, and a cell with only an item.
        let statics = [
            (10, 10, ROOF, 42, 3),
            (11, 10, FLOOR, 20, 0),
            (12, 10, WALL, 0, 20), (12, 10, FLOOR, 20, 0),
            (13, 10, BLOCK, 0, 10), (13, 10, BLOCK, 10, 10), (13, 10, FLOOR, 20, 0),
            (14, 10, FLOOR, 4, 0),
            (15, 10, ROOF | TaeFlag::Transparent.bits(), 42, 3),
            (16, 10, ITEM, 20, 5),
        ];
        assert_eq!(covered_land(&statics, 0, &ZViewCut::NONE), [(10, 10), (11, 10)]);
    }

    #[test]
    fn the_picture_that_stands_in_for_an_effect_covers_nothing() {
        // The lava bubble 0x3459, 30 z over the lava and over a floor.
        let statics = [(979, 493, FLOOR, 0, 0), (979, 493, FLOOR, 30, 0)];
        let (mut cuts, covers) = covers_over_land(&statics, Some(0));
        assert_eq!((covers.statics.len(), covers.land), (1, vec![1]));
        cuts[1].stands_in_for_effect = true;
        let covers = chunk_covers(&cuts, &[0; 2], |_, _| Some(0));
        assert_eq!((covers.statics, covers.land), (vec![], vec![]));
    }

    #[test]
    fn the_land_under_a_roof_the_z_view_hides_is_not_covered() {
        let statics = [(10, 10, ROOF, 42, 3), (11, 10, FLOOR, 20, 0)];
        let roofs_hidden = ZViewCut { hide_roofs: true, ..ZViewCut::NONE };
        assert_eq!(covered_land(&statics, 0, &roofs_hidden), [(11, 10)]);
        let upper_floor_hidden = ZViewCut { max_z: 20, ..ZViewCut::NONE };
        assert_eq!(covered_land(&statics, 0, &upper_floor_hidden), Vec::<(i32, i32)>::new());
    }

    #[test]
    fn the_land_is_read_once_for_each_cell_with_a_floor_or_roof() {
        let statics = [(10, 10, FLOOR, 0, 0), (10, 10, ROOF, 20, 3), (10, 10, ROOF, 23, 3), (11, 10, ITEM, 0, 0),
            (12, 10, WALL, 0, 20)];
        let cuts: Vec<StaticCut> = statics.iter().map(|&(x, y, flags, z, _)| cut(x, y, flags, z)).collect();
        let heights: Vec<i8> = statics.iter().map(|static_| static_.4).collect();
        let mut reads = Vec::new();
        let covers = chunk_covers(&cuts, &heights, |x, y| {
            reads.push((x, y));
            Some(0)
        });
        assert_eq!(reads, [(10, 10)]);
        assert_eq!(covers.land, [1]);
    }
}
