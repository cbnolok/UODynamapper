//! A bounded log of the 8x8 map blocks whose contents changed, each with the revision it changed at, so a cache built
//! from those contents rebuilds only what read the cells that changed (`BlockChangeLog::changed_after`). The owner
//! keeps the revision counter: the caves keep their own, and the placed objects keep one for all their maps.

use std::collections::{HashSet, VecDeque};

use bevy::math::UVec2;

use crate::render::assets::tile_atlas::AtlasCells;
use crate::render::terrain::MAP_STORAGE_BLOCK_TILE_DIM;

/// How many changed rectangles of cells a `BlockChangeLog` keeps, one per 8x8 map block: a reader further behind takes
/// every cell as changed. A cave component found or dropped changes the blocks of its cells and the ring around them,
/// tens of blocks for the Minoc mine or the caves north of Britain.
pub const BLOCK_CHANGE_LOG_CAPACITY: usize = 4096;

/// The cells whose contents changed, by 8x8 map block, each with the revision of its owner it changed at.
#[derive(Default)]
pub struct BlockChangeLog {
    /// Oldest first, at most `BLOCK_CHANGE_LOG_CAPACITY` of them.
    changes: VecDeque<(u64, AtlasCells)>,
    /// The revision `changes` holds every change after: an older one dropped out of the log, or changed every cell.
    changes_since: u64,
}

impl BlockChangeLog {
    /// Whether any of the cells `read` may have changed after `revision`, so a cache built from them then rebuilds
    /// only what read the cells changed: every cell may have when the log no longer reaches back to `revision`, or a
    /// change touched every cell.
    ///
    /// The owner's revision counter may be shared by several logs (`PlacedObjects` keeps one for every map): a log then
    /// answers only for revisions its reader took while reading the same log. Readers keep that by keying on the map
    /// id and rebuilding in full on a map switch; do not count on answers across maps.
    pub fn changed_after(&self, revision: u64, read: AtlasCells) -> bool {
        if revision < self.changes_since {
            return true;
        }
        let first = self.changes.partition_point(|&(changed, _)| changed <= revision);
        self.changes.range(first..).any(|(_, cells)| cells.intersects(&read))
    }

    /// Records a change at `revision` of the 8x8 map blocks `blocks`, one entry per block; of every cell for `None` or
    /// for more blocks than the log holds. No block, no entry.
    pub fn record(&mut self, revision: u64, blocks: Option<&HashSet<(u32, u32)>>) {
        let Some(blocks) = blocks.filter(|blocks| blocks.len() <= BLOCK_CHANGE_LOG_CAPACITY) else {
            self.changes.clear();
            self.changes_since = revision;
            return;
        };
        for &(block_x, block_y) in blocks {
            if self.changes.len() == BLOCK_CHANGE_LOG_CAPACITY {
                if let Some((dropped, _)) = self.changes.pop_front() {
                    self.changes_since = dropped;
                }
            }
            self.changes.push_back((revision, map_block_cells(block_x, block_y)));
        }
    }

    /// How many changes it holds.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.changes.len()
    }
}

/// The cells of the 8x8 map block (`block_x`, `block_y`).
pub fn map_block_cells(block_x: u32, block_y: u32) -> AtlasCells {
    let min = UVec2::new(block_x, block_y) * MAP_STORAGE_BLOCK_TILE_DIM;
    AtlasCells::new(min, min + UVec2::splat(MAP_STORAGE_BLOCK_TILE_DIM - 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cells(min: (u32, u32), max: (u32, u32)) -> AtlasCells {
        AtlasCells::new(UVec2::new(min.0, min.1), UVec2::new(max.0, max.1))
    }

    #[test]
    fn a_recorded_block_names_its_cells_and_no_far_ones() {
        let mut log = BlockChangeLog::default();
        assert!(!log.changed_after(0, map_block_cells(0, 0)));
        log.record(1, Some(&HashSet::from([(1, 0)])));
        assert!(log.changed_after(0, cells((15, 7), (15, 7))));
        assert!(!log.changed_after(0, cells((16, 0), (20, 7))));
        assert!(!log.changed_after(1, map_block_cells(1, 0)), "a reader at the change's revision has seen it");
    }

    #[test]
    fn no_block_records_nothing_and_none_records_every_cell() {
        let mut log = BlockChangeLog::default();
        log.record(1, Some(&HashSet::new()));
        assert!(log.changes.is_empty());
        assert!(!log.changed_after(0, map_block_cells(9, 9)));
        log.record(2, None);
        assert!(log.changed_after(1, map_block_cells(9, 9)));
        assert!(!log.changed_after(2, map_block_cells(9, 9)));
    }

    #[test]
    fn past_the_capacity_the_oldest_entry_drops_and_older_readers_see_every_cell() {
        let mut log = BlockChangeLog::default();
        let full: HashSet<_> = (0..BLOCK_CHANGE_LOG_CAPACITY as u32).map(|x| (x, 0)).collect();
        log.record(1, Some(&full));
        assert!(log.changed_after(0, map_block_cells(0, 0)));
        assert!(!log.changed_after(0, map_block_cells(0, 1)));
        log.record(2, Some(&HashSet::from([(0, 5)])));
        assert_eq!(log.changes.len(), BLOCK_CHANGE_LOG_CAPACITY);
        assert_eq!(log.changes_since, 1);
        assert!(log.changed_after(0, map_block_cells(0, 1)), "the log no longer reaches back");
        assert!(!log.changed_after(1, map_block_cells(0, 1)));
        assert!(log.changed_after(1, map_block_cells(0, 5)));
        // A change of more blocks than the log holds changes every cell.
        let over: HashSet<_> = (0..=BLOCK_CHANGE_LOG_CAPACITY as u32).map(|x| (x, 0)).collect();
        log.record(3, Some(&over));
        assert!(log.changes.is_empty());
        assert!(log.changed_after(2, map_block_cells(0, 9)));
        assert!(!log.changed_after(3, map_block_cells(0, 9)));
    }
}
