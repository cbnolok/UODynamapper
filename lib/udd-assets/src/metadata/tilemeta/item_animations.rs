//! `metadata/item_animations.bin`: the frame lists of the items that animate, of the Classic client (`animdata.mul`)
//! and of the Enhanced Client (`AnimationDefinition.uop`), each with the timing its file gives.
//!
//! Little-endian: the magic `TMIA`, `u32` `TILEMETA_FORMAT_VERSION`, then `u32` counts of the Classic records, the
//! Enhanced records and the frame ids; then the [`TileMetaClassicItemAnimation`]s and the
//! [`TileMetaEnhancedItemAnimation`]s (each ascending by item) and the frame ids (`u32` item ids, as they are drawn
//! in turn), each record's `first_frame..first_frame + frame_count`. Equal lists are stored once, for both clients.
//!
//! The records keep the numbers of the files, and an interval of 0 exists in both clients. Every active `animdata.mul` record is kept, also of the items `tiledata.mul` does not flag
//! as animated: the flags are in the item table. Left out of an `AnimationDefinition.uop` entry are its start and
//! second set keys, its `value` and its set's `next`, the same in every entry of the client (0, 0, 0.0 and none), and
//! its stored id, the item's own but in three entries.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use color_eyre::eyre::{self, WrapErr};
use uocf::classic::animdata::{AnimDataEntry, ANIMDATA_FRAME_COUNT};
use uocf::enhanced::animation_definition::AnimationDefinition;

use super::TILEMETA_FORMAT_VERSION;
use crate::common::{ensure_manifest_version, read_pod_vec};

/// The frame lists of animated items ([`TileMetaItemAnimations`]). Required; the table of a client is empty when the
/// folder the package was built from lacks its file, and the Enhanced one in the Kingdom Reborn section.
pub const TILEMETA_ITEM_ANIMATION_ENTRY_PATH: &str = "metadata/item_animations.bin";
/// Magic of the `TILEMETA_ITEM_ANIMATION_ENTRY_PATH` header.
pub const TILEMETA_ITEM_ANIMATION_MAGIC: [u8; 4] = *b"TMIA";
/// The `u32` words after the magic: the version and three counts.
const HEADER_WORDS: usize = 4;
const U32_BYTES: usize = std::mem::size_of::<u32>();
const HEADER_SIZE: usize = TILEMETA_ITEM_ANIMATION_MAGIC.len() + HEADER_WORDS * U32_BYTES;

/// An active `animdata.mul` record: `frame_count` frames (1 to `ANIMDATA_FRAME_COUNT`) from `first_frame` on, and the
/// record's other bytes as the file has them. The Classic client changes the frame at the ticks (100 ms each) where
/// `(phase + tick) % frame_interval` is 0, and never with an interval of 0; docs/client_research/ghidra-item-animation.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct TileMetaClassicItemAnimation {
    pub tile_id: u32,
    pub first_frame: u32,
    pub frame_count: u8,
    /// The ticks each frame stays.
    pub frame_interval: u8,
    /// How many ticks the item's changes come early.
    pub phase: u8,
    /// The frame the client counts from: mostly the one that is the item's own picture.
    pub start_index: u8,
}

const CLASSIC_RECORD_SIZE: usize = 12;
const _: () = assert!(std::mem::size_of::<TileMetaClassicItemAnimation>() == CLASSIC_RECORD_SIZE);

/// An `AnimationDefinition.uop` entry: `frame_count` frames from `first_frame` on, each shown `frame_interval` seconds.
/// `tile_id` is the item the entry is named after, the one the client looks it up by.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Pod, Zeroable)]
pub struct TileMetaEnhancedItemAnimation {
    pub tile_id: u32,
    pub first_frame: u32,
    pub frame_count: u32,
    pub frame_interval: f32,
}

const ENHANCED_RECORD_SIZE: usize = 16;
const _: () = assert!(std::mem::size_of::<TileMetaEnhancedItemAnimation>() == ENHANCED_RECORD_SIZE);

/// The tables of `TILEMETA_ITEM_ANIMATION_ENTRY_PATH`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TileMetaItemAnimations {
    classic: Vec<TileMetaClassicItemAnimation>,
    enhanced: Vec<TileMetaEnhancedItemAnimation>,
    frames: Vec<u32>,
}

/// The frame ids so far and where each list of them starts, to store equal lists once.
#[derive(Default)]
struct FrameLists {
    frames: Vec<u32>,
    first_frames: HashMap<Vec<u32>, u32>,
}

impl FrameLists {
    /// The first frame of `list`, stored now unless an equal list is.
    fn first_frame(&mut self, list: Vec<u32>) -> eyre::Result<u32> {
        if let Some(&first_frame) = self.first_frames.get(&list) {
            return Ok(first_frame);
        }
        let first_frame = u32::try_from(self.frames.len())?;
        self.frames.extend_from_slice(&list);
        self.first_frames.insert(list, first_frame);
        Ok(first_frame)
    }
}

/// Whether `id` is an item graphic, which the clients number with 16 bits.
fn is_item_id(id: u32) -> bool {
    u16::try_from(id).is_ok()
}

/// The item ids an `animdata.mul` record draws in turn; `None` for a record that says more frames than it has room
/// for, or whose item or a frame is not an item id.
pub fn classic_item_frames(entry: &AnimDataEntry) -> Option<Vec<u32>> {
    let frame = |index| u32::try_from(entry.frame_tile_id(index)?).ok().filter(|&id| is_item_id(id));
    is_item_id(entry.id).then(|| (0..usize::from(entry.frame_count)).map(frame).collect())?
}

impl TileMetaItemAnimations {
    /// The tables from the clients' records, each ascending by item: active `animdata.mul` records
    /// ([`classic_item_frames`] of each must be some), and `AnimationDefinition.uop` entries with the item their name
    /// gives. Refuses an entry the layout would lose something of: one with several frame sets or a frame effect.
    pub fn from_client_records<'a>(
        classic: impl IntoIterator<Item = &'a AnimDataEntry>,
        enhanced: impl IntoIterator<Item = (u32, &'a AnimationDefinition)>,
    ) -> eyre::Result<Self> {
        let mut lists = FrameLists::default();
        let classic = classic
            .into_iter()
            .map(|entry| {
                let frames = classic_item_frames(entry)
                    .ok_or_else(|| eyre::eyre!("animdata.mul record {}: not a list of item ids", entry.id))?;
                Ok(TileMetaClassicItemAnimation {
                    tile_id: entry.id,
                    first_frame: lists.first_frame(frames)?,
                    frame_count: entry.frame_count,
                    frame_interval: entry.frame_interval,
                    phase: entry.frame_start,
                    start_index: entry.unknown,
                })
            })
            .collect::<eyre::Result<_>>()?;
        let enhanced = enhanced
            .into_iter()
            .map(|(tile_id, definition)| {
                let mut sets = definition.sets.values();
                let (Some(set), None) = (sets.next(), sets.next()) else {
                    eyre::bail!("AnimationDefinition.uop entry {tile_id}: {} frame sets, expected one", definition.sets.len());
                };
                eyre::ensure!(set.frames.iter().all(|frame| frame.effects.is_empty()),
                    "AnimationDefinition.uop entry {tile_id}: a frame has effects, which the package has no place for");
                if let Some(frame) = set.frames.iter().find(|frame| !is_item_id(frame.tile_id)) {
                    eyre::bail!("AnimationDefinition.uop entry {tile_id}: frame {} is no item id", frame.tile_id);
                }
                Ok(TileMetaEnhancedItemAnimation {
                    tile_id,
                    first_frame: lists.first_frame(set.frames.iter().map(|frame| frame.tile_id).collect())?,
                    frame_count: u32::try_from(set.frames.len())?,
                    frame_interval: set.frame_interval,
                })
            })
            .collect::<eyre::Result<_>>()?;
        let tables = Self { classic, enhanced, frames: lists.frames };
        tables.check().wrap_err("animated items of the client files")?;
        Ok(tables)
    }

    /// The `animdata.mul` records, ascending by item.
    pub fn classic_animations(&self) -> &[TileMetaClassicItemAnimation] {
        &self.classic
    }

    /// The `AnimationDefinition.uop` records, ascending by item.
    pub fn enhanced_animations(&self) -> &[TileMetaEnhancedItemAnimation] {
        &self.enhanced
    }

    /// The `animdata.mul` record of `tile_id`, if it is active.
    pub fn classic_animation(&self, tile_id: u32) -> Option<&TileMetaClassicItemAnimation> {
        self.classic.binary_search_by_key(&tile_id, |record| record.tile_id).ok().map(|index| &self.classic[index])
    }

    /// The `AnimationDefinition.uop` record of `tile_id`; the Enhanced Client draws an item without one as it stands.
    pub fn enhanced_animation(&self, tile_id: u32) -> Option<&TileMetaEnhancedItemAnimation> {
        self.enhanced.binary_search_by_key(&tile_id, |record| record.tile_id).ok().map(|index| &self.enhanced[index])
    }

    /// The item ids a record of [`Self::classic_animations`] draws in turn.
    pub fn classic_frames(&self, record: &TileMetaClassicItemAnimation) -> &[u32] {
        self.frame_range(record.first_frame, u32::from(record.frame_count)).expect("a record of these tables")
    }

    /// The item ids a record of [`Self::enhanced_animations`] draws in turn.
    pub fn enhanced_frames(&self, record: &TileMetaEnhancedItemAnimation) -> &[u32] {
        self.frame_range(record.first_frame, record.frame_count).expect("a record of these tables")
    }

    /// The frame ids of every list, one after another; equal lists are here once.
    pub fn frame_ids(&self) -> &[u32] {
        &self.frames
    }

    fn frame_range(&self, first_frame: u32, frame_count: u32) -> Option<&[u32]> {
        let start = first_frame as usize;
        self.frames.get(start..start.checked_add(frame_count as usize)?)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let count = |len: usize| u32::try_from(len).expect("item animation table fits u32");
        let mut bytes = Vec::with_capacity(HEADER_SIZE);
        bytes.extend_from_slice(&TILEMETA_ITEM_ANIMATION_MAGIC);
        for word in [
            TILEMETA_FORMAT_VERSION,
            count(self.classic.len()),
            count(self.enhanced.len()),
            count(self.frames.len()),
        ] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        bytes.extend_from_slice(bytemuck::cast_slice(&self.classic));
        bytes.extend_from_slice(bytemuck::cast_slice(&self.enhanced));
        bytes.extend_from_slice(bytemuck::cast_slice(&self.frames));
        bytes
    }

    /// Reads the entry, refusing another magic or version, sizes that do not add up, unsorted records, frames out of
    /// range, ids that are no item's and intervals no clock can use.
    pub fn from_bytes(bytes: &[u8]) -> eyre::Result<Self> {
        let path = TILEMETA_ITEM_ANIMATION_ENTRY_PATH;
        eyre::ensure!(bytes.len() >= HEADER_SIZE && bytes.starts_with(&TILEMETA_ITEM_ANIMATION_MAGIC),
            "{path}: no TMIA header; repack with the current udd-cli");
        let word = |index: usize| {
            let start = TILEMETA_ITEM_ANIMATION_MAGIC.len() + index * U32_BYTES;
            u32::from_le_bytes(bytes[start..start + U32_BYTES].try_into().expect("slice length checked")) as usize
        };
        ensure_manifest_version(path, word(0) as u32, TILEMETA_FORMAT_VERSION)?;
        let mut rest = &bytes[HEADER_SIZE..];
        let mut take = |len: usize, size: usize| -> eyre::Result<&[u8]> {
            let len = len.checked_mul(size).filter(|&len| len <= rest.len())
                .ok_or_else(|| eyre::eyre!("{path}: truncated"))?;
            let (taken, remaining) = rest.split_at(len);
            rest = remaining;
            Ok(taken)
        };
        let tables = Self {
            classic: read_pod_vec(take(word(1), CLASSIC_RECORD_SIZE)?, path)?,
            enhanced: read_pod_vec(take(word(2), ENHANCED_RECORD_SIZE)?, path)?,
            frames: read_pod_vec(take(word(3), U32_BYTES)?, path)?,
        };
        eyre::ensure!(rest.is_empty(), "{path}: {} trailing bytes", rest.len());
        tables.check().wrap_err(path)?;
        Ok(tables)
    }

    /// What the lookups rely on, checked of the records written and of the ones read.
    fn check(&self) -> eyre::Result<()> {
        eyre::ensure!(self.classic.windows(2).all(|pair| pair[0].tile_id < pair[1].tile_id),
            "Classic records not sorted");
        eyre::ensure!(self.enhanced.windows(2).all(|pair| pair[0].tile_id < pair[1].tile_id),
            "Enhanced records not sorted");
        for record in &self.classic {
            let count = usize::from(record.frame_count);
            eyre::ensure!((1..=ANIMDATA_FRAME_COUNT).contains(&count),
                "the Classic record of item {} has {count} frames, not 1 to {ANIMDATA_FRAME_COUNT}", record.tile_id);
        }
        for record in &self.enhanced {
            eyre::ensure!(record.frame_count > 0, "the Enhanced record of item {} has no frames", record.tile_id);
            eyre::ensure!(record.frame_interval.is_finite() && record.frame_interval >= 0.0,
                "the Enhanced record of item {} has frame interval {}", record.tile_id, record.frame_interval);
        }
        let classic = self.classic.iter().map(|record| (record.tile_id, record.first_frame, u32::from(record.frame_count)));
        let enhanced = self.enhanced.iter().map(|record| (record.tile_id, record.first_frame, record.frame_count));
        for (tile_id, first_frame, frame_count) in classic.chain(enhanced) {
            eyre::ensure!(self.frame_range(first_frame, frame_count).is_some(), "frames of item {tile_id} out of range");
            eyre::ensure!(is_item_id(tile_id), "record of {tile_id}, which is no item id");
        }
        if let Some(frame) = self.frames.iter().find(|&&frame| !is_item_id(frame)) {
            eyre::bail!("frame {frame} is no item id");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use uocf::enhanced::animation_definition::{DefinitionFrame, FrameSet};

    use super::*;

    const FIRE: u32 = 3555;
    const FIRE_FRAMES: [u32; 3] = [FIRE, FIRE + 1, FIRE + 2];
    const FOUNTAIN: u32 = 5946;
    const FOUNTAIN_FRAMES: [u32; 2] = [FOUNTAIN, FOUNTAIN - 1];
    /// An item whose entry stores another item's id.
    const RENAMED: u32 = 7905;
    const RENAMED_STORED_ID: u32 = 7897;
    const CLASSIC_INTERVAL: u8 = 3;
    const PHASE: u8 = 1;
    const START_INDEX: u8 = 9;
    const ENHANCED_INTERVAL: f32 = 0.1875;

    fn classic_entry(id: u32, offsets: &[i8]) -> AnimDataEntry {
        let mut frames = [0; ANIMDATA_FRAME_COUNT];
        frames[..offsets.len()].copy_from_slice(offsets);
        AnimDataEntry { id, chunk_header: 0, frames, unknown: START_INDEX, frame_count: offsets.len() as u8,
            frame_interval: CLASSIC_INTERVAL, frame_start: PHASE }
    }

    fn definition(stored_id: u32, frames: &[u32]) -> AnimationDefinition {
        let frames = frames.iter().map(|&tile_id| DefinitionFrame { tile_id, effects: Vec::new() }).collect();
        let set = FrameSet { next: None, frame_interval: ENHANCED_INTERVAL, frames };
        AnimationDefinition { stored_id, start_set: 0, second_set: 0, value: 0.0, sets: BTreeMap::from([(0, set)]) }
    }

    /// The fire animates alike in both clients, the fountain only in the Classic one, the renamed item only in the
    /// Enhanced one, with the fire's frames.
    fn tables() -> TileMetaItemAnimations {
        TileMetaItemAnimations::from_client_records(
            &[classic_entry(FIRE, &[0, 1, 2]), classic_entry(FOUNTAIN, &[0, -1])],
            [(FIRE, &definition(FIRE, &FIRE_FRAMES)), (RENAMED, &definition(RENAMED_STORED_ID, &FIRE_FRAMES))],
        )
        .unwrap()
    }

    /// Both clients' records come back with the numbers of their files, and equal lists are stored once.
    #[test]
    fn animations_round_trip_with_the_timing_of_the_files() {
        let tables = tables();
        let bytes = tables.to_bytes();
        assert_eq!(bytes.len(), HEADER_SIZE + 2 * CLASSIC_RECORD_SIZE + 2 * ENHANCED_RECORD_SIZE
            + (FIRE_FRAMES.len() + FOUNTAIN_FRAMES.len()) * U32_BYTES);
        let read = TileMetaItemAnimations::from_bytes(&bytes).unwrap();
        assert_eq!(read, tables);
        assert_eq!(read.frame_ids(), [FIRE_FRAMES.as_slice(), &FOUNTAIN_FRAMES].concat());

        let fountain = read.classic_animation(FOUNTAIN).unwrap();
        assert_eq!(read.classic_frames(fountain), FOUNTAIN_FRAMES);
        assert_eq!((fountain.frame_interval, fountain.phase, fountain.start_index),
            (CLASSIC_INTERVAL, PHASE, START_INDEX));
        assert_eq!(read.classic_frames(read.classic_animation(FIRE).unwrap()), FIRE_FRAMES);
        for item in [FIRE, RENAMED] {
            let record = read.enhanced_animation(item).unwrap();
            assert_eq!(read.enhanced_frames(record), FIRE_FRAMES);
            assert_eq!(record.frame_interval, ENHANCED_INTERVAL);
        }
        assert_eq!(read.classic_animation(RENAMED), None);
        assert_eq!(read.enhanced_animation(FOUNTAIN), None);
        assert_eq!(read.enhanced_animation(RENAMED_STORED_ID), None);
        assert_eq!((read.classic_animations().len(), read.enhanced_animations().len()), (2, 2));
    }

    #[test]
    fn damaged_animations_are_refused() {
        let bytes = tables().to_bytes();
        let error = |bytes: &[u8]| format!("{:#}", TileMetaItemAnimations::from_bytes(bytes).unwrap_err());
        assert!(error(&bytes[..bytes.len() - 1]).contains("truncated"));
        assert!(error(&[bytes.as_slice(), &[0]].concat()).contains("1 trailing bytes"));
        assert!(error(b"TMCP").contains("repack with the current udd-cli"));
        let mut other_version = bytes.clone();
        other_version[TILEMETA_ITEM_ANIMATION_MAGIC.len()..][..U32_BYTES]
            .copy_from_slice(&(TILEMETA_FORMAT_VERSION + 1).to_le_bytes());
        assert!(error(&other_version).contains("repack with the current udd-cli"));

        let damaged = |damage: fn(&mut TileMetaItemAnimations)| {
            let mut tables = tables();
            damage(&mut tables);
            error(&tables.to_bytes())
        };
        assert!(damaged(|tables| tables.classic.swap(0, 1)).contains("Classic records not sorted"));
        assert!(damaged(|tables| tables.enhanced[1].tile_id = FIRE).contains("Enhanced records not sorted"));
        assert!(damaged(|tables| tables.classic[0].frame_count = 0).contains("has 0 frames"));
        assert!(damaged(|tables| tables.classic[0].frame_count = ANIMDATA_FRAME_COUNT as u8 + 1).contains("has 65 frames"));
        assert!(damaged(|tables| tables.enhanced[0].frame_count = 0).contains("no frames"));
        assert!(damaged(|tables| tables.enhanced[0].frame_count = u32::MAX).contains("out of range"));
        assert!(damaged(|tables| tables.classic[1].first_frame += 1).contains("out of range"));
        assert!(damaged(|tables| tables.enhanced[1].tile_id = u32::MAX).contains("no item id"));
        assert!(damaged(|tables| tables.frames[0] = u32::from(u16::MAX) + 1).contains("no item id"));
        assert!(damaged(|tables| tables.enhanced[0].frame_interval = f32::NAN).contains("frame interval"));
        assert!(damaged(|tables| tables.enhanced[0].frame_interval = -ENHANCED_INTERVAL).contains("frame interval"));
    }

    /// What the layout has no place for is refused, not dropped.
    #[test]
    fn client_records_that_do_not_fit_are_refused() {
        use uocf::enhanced::effect_definition::{EffectDefinition, SoundEffect};
        let classic_error = |entry: AnimDataEntry| {
            assert_eq!(classic_item_frames(&entry), None);
            TileMetaItemAnimations::from_client_records([&entry], []).unwrap_err().to_string()
        };
        let mut too_many = classic_entry(FIRE, &[0]);
        too_many.frame_count = ANIMDATA_FRAME_COUNT as u8 + 1;
        assert!(classic_error(too_many).contains("not a list of item ids"));
        assert!(classic_error(classic_entry(0, &[0, -1])).contains("not a list of item ids"));
        assert!(classic_error(classic_entry(u32::from(u16::MAX) + 1, &[-1])).contains("not a list of item ids"));

        let enhanced_error = |definition: AnimationDefinition| {
            format!("{:#}", TileMetaItemAnimations::from_client_records([], [(FIRE, &definition)]).unwrap_err())
        };
        let mut two_sets = definition(FIRE, &FIRE_FRAMES);
        two_sets.sets.insert(1, two_sets.sets[&0].clone());
        assert!(enhanced_error(two_sets).contains("2 frame sets"));
        let mut with_effect = definition(FIRE, &FIRE_FRAMES);
        with_effect.sets.get_mut(&0).unwrap().frames[0].effects =
            vec![EffectDefinition::Sound(SoundEffect { sound_id: 1, value_08: 1.0 })];
        assert!(enhanced_error(with_effect).contains("effects"));
        assert!(enhanced_error(definition(FIRE, &[])).contains("no frames"));
    }
}
