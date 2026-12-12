//! The statics under cover: those a floor or roof drawn over them in their cell keeps out of the sun. The styles whose
//! `covered_sun` is below 1 scale the sun's direct light on them by it (art/shading.wesl `apply_art_surface_shading`),
//! so the floor of a room seen through a doorway, a window or an arrow slit is not lit as the roof over it is. No
//! client does this; it is Dynamapper's look.
//!
//! What covers is the light cover's floor or roof (`light_cover::covers_as_floor`): a Surface or Roof of the cell, not
//! see-through, at least `LIGHT_COVER_MIN_RISE` above the static. Walls are never under cover, as their faces show
//! outside. A cover that a static of the cell holds up, reaching from below to its z, is not a ceiling but part of a
//! pile: the blocks of a stone foundation under the stairs or pavers laid on it, a floor on the wall it rests on, a
//! crate stack. The chunk keeps each static's covers (`static_covers`) and its assembly marks the statics whose cover
//! the z-view's cut draws (`covered_statics`), so a roof the cut hides covers nothing.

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

/// The statics of a chunk under a cover in their cell, each with every cover over it: `cuts` the chunk's statics,
/// `heights` their tiledata heights.
pub(super) fn static_covers(cuts: &[StaticCut], heights: &[i8]) -> Vec<StaticCover> {
    let mut order: Vec<u32> = (0..cuts.len() as u32).collect();
    order.sort_unstable_by_key(|&index| (cuts[index as usize].y, cuts[index as usize].x));
    let mut covers = Vec::new();
    for cell in order.chunk_by(|&a, &b| (cuts[a as usize].x, cuts[a as usize].y) == (cuts[b as usize].x, cuts[b as usize].y)) {
        if cell.len() < 2 {
            continue;
        }
        let held_up = |cover: u32| {
            let z = cuts[cover as usize].z;
            cell.iter().any(|&other| other != cover
                && cuts[other as usize].z < z && z <= cuts[other as usize].z + i16::from(heights[other as usize]))
        };
        for &cover in cell {
            let cut = &cuts[cover as usize];
            let item = CoverStatic { flags: cut.flags, z: cut.z };
            let mut under = cell.iter().copied().filter(|&covered| cuts[covered as usize].flags & TaeFlag::Wall.bits() == 0
                && covers_as_floor(&item, cuts[covered as usize].z, NO_Z_VIEW_LIMIT)).peekable();
            if under.peek().is_some() && !held_up(cover) {
                covers.extend(under.map(|covered| StaticCover { covered, cover }));
            }
        }
    }
    covers
}

/// Whether each of a chunk's statics, by its index in `cuts`, is under a cover that `z_view` draws (`static_covers`);
/// `None` when none is.
pub(super) fn covered_statics(covers: &[StaticCover], cuts: &[StaticCut], z_view: &ZViewCut) -> Option<Vec<bool>> {
    let mut covered: Option<Vec<bool>> = None;
    for pair in covers {
        if !cuts[pair.cover as usize].hides(z_view) {
            covered.get_or_insert_with(|| vec![false; cuts.len()])[pair.covered as usize] = true;
        }
    }
    covered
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

    /// The covered statics of `statics`, (x, y, flags, z, height), under `z_view`, by index.
    fn covered(statics: &[(i32, i32, u64, i16, i8)], z_view: &ZViewCut) -> Vec<usize> {
        let cuts: Vec<StaticCut> = statics.iter().map(|&(x, y, flags, z, _)| cut(x, y, flags, z)).collect();
        let heights: Vec<i8> = statics.iter().map(|static_| static_.4).collect();
        let covers = static_covers(&cuts, &heights);
        covered_statics(&covers, &cuts, z_view).map_or_else(Vec::new, |covered|
            covered.iter().enumerate().filter(|(_, covered)| **covered).map(|(index, _)| index).collect())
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
}
