//! The items that animate among the statics (torches, fountains, the Classic waterfalls): which statics play their
//! frames, the clock the clients choose the frame by, and the table the art shaders read the frame shown from.
//!
//! A static's instance is built from its own art and stays as built: its `layer` names the record of its item's
//! animation (`item_record_bits`), and the shaders (art/item_frames.wesl) draw it with the frame that record of
//! `ITEM_FRAMES_BUFFER` holds, or as it is while the record holds none. A change of frame writes one small buffer: no
//! chunk is built or assembled again, and no material prepared. The statics of an item change together, as in the
//! clients, whose rules are in docs/client_research/ghidra-item-animation.

use std::collections::HashMap;
use std::sync::Arc;

use bevy::prelude::*;
use bevy::render::storage::ShaderBuffer;
use bytemuck::{Pod, Zeroable};
use udd_assets::tex_art_ec::{TexArtEcPackage, BLANK_WORLD_ART_TEXTURE, EFFECT_BACKING_WORLD_ART_TEXTURES};
use udd_assets::tilemeta::item_animations::{TileMetaClassicItemAnimation, TileMetaEnhancedItemAnimation};
use udd_assets::tilemeta::{TileMetaItemTile, TileMetaPackage};

use super::static_chunk_cache::{StaticAtlasRetrySignature, StaticChunkRenderCache, static_atlas_retry_signature};
use super::static_source::{StaticVisualKind, TILE_FLAG_ANIMATION};
use crate::content::{TexArtCcPackageRes, TexArtEcPackageRes};
use crate::render::assets::art::{
    ART_LAYER_BITS, ART_LAYER_ENHANCED_ATLAS_BIT, ART_STATS_NONE, ArtPageKey, ArtPageSources, GroundArtPageAtlas,
    SpriteArtPageAtlas,
};

/// The Classic client's animation ticks.
const CLASSIC_TICKS_PER_SECOND: f64 = 10.0;

/// The records of an `animdata.mul` animation in the table: of its statics standing up, then of those laid flat
/// (`cc_static_uses_flat_geometry`), whose quads differ. An `AnimationDefinition.uop` animation takes one, after them.
const CLASSIC_ITEM_RECORDS: u32 = 2;

// `SpriteInstance::layer` holds the record of the static's animation + 1, 0 for none, between the number of the atlas
// layer (`ART_LAYER_BITS`) and `ART_LAYER_ENHANCED_ATLAS_BIT`. Kept in sync with art/item_frames.wesl.
const ITEM_RECORD_SHIFT: u32 = ART_LAYER_BITS;
const ITEM_RECORD_BITS: u32 = 19;
/// The bits of `SpriteInstance::layer` that name the record, which assembling a chunk keeps.
pub(super) const ITEM_RECORD_MASK: u32 = ((1 << ITEM_RECORD_BITS) - 1) << ITEM_RECORD_SHIFT;
const _: () = assert!(ITEM_RECORD_SHIFT + ITEM_RECORD_BITS == ART_LAYER_ENHANCED_ATLAS_BIT.trailing_zeros());
/// The item graphics, which have 16 bits: a package holds at most one animation of each per client
/// (`TileMetaItemAnimations` refuses others), so its records fit the bits.
const ITEM_GRAPHICS: u32 = u16::MAX as u32 + 1;
const _: () = assert!(ITEM_GRAPHICS * (CLASSIC_ITEM_RECORDS + 1) < 1 << ITEM_RECORD_BITS);

/// The bits of `SpriteInstance::layer` naming the `record`.
pub(super) fn item_record_bits(record: u32) -> u32 {
    (record + 1) << ITEM_RECORD_SHIFT
}

/// The record a `SpriteInstance::layer` names, if any.
fn item_record(layer: u32) -> Option<u32> {
    ((layer & ITEM_RECORD_MASK) >> ITEM_RECORD_SHIFT).checked_sub(1)
}

/// The `ItemFrame::layer` of a record that holds no frame: its statics are drawn as they are. Kept in sync with
/// art/item_frames.wesl.
const ITEM_FRAME_AS_IS: u32 = u32::MAX;

/// A record of the table: what the frame shown replaces of its statics' instances, the fields of `SpriteInstance` of
/// these names. The rest stays the placed item's: its place in the draw order, hue, opacity, flags and lights. Kept in
/// sync with art/art_bindings.wesl.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct ItemFrame {
    pub(super) layer: u32,
    pub(super) art_stats: u32,
    pub(super) material_item_id: u32,
    pub(super) texture_stretch: f32,
    pub(super) uv_min: [f32; 2],
    pub(super) uv_max: [f32; 2],
    pub(crate) local_min: [f32; 2],
    pub(crate) local_max: [f32; 2],
}

const WGSL_ITEM_FRAME_SIZE: usize = 48;
const _: () = assert!(std::mem::size_of::<ItemFrame>() == WGSL_ITEM_FRAME_SIZE);

impl ItemFrame {
    const AS_IS: Self = Self {
        layer: ITEM_FRAME_AS_IS,
        art_stats: ART_STATS_NONE,
        material_item_id: 0,
        texture_stretch: 0.0,
        uv_min: [0.0; 2],
        uv_max: [0.0; 2],
        local_min: [0.0; 2],
        local_max: [0.0; 2],
    };
}

/// When an animation changes its frame, on one clock for every static.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum FrameClock {
    /// The Classic client's: at the ticks where `(phase + tick) % interval` is 0, counting from the frame
    /// `start_index`.
    Classic { interval: u64, phase: u64, start_index: u64 },
    /// The Enhanced Client's: each frame stays `interval` seconds, from the first on.
    Enhanced { interval: f64 },
}

impl FrameClock {
    /// `None` for an interval of 0, with which the client never changes the frame.
    fn classic(animation: &TileMetaClassicItemAnimation) -> Option<Self> {
        (animation.frame_interval != 0).then(|| Self::Classic {
            interval: animation.frame_interval.into(),
            phase: animation.phase.into(),
            start_index: animation.start_index.into(),
        })
    }

    /// `None` for an interval of 0, as `Self::classic`.
    fn enhanced(animation: &TileMetaEnhancedItemAnimation) -> Option<Self> {
        (animation.frame_interval > 0.0).then(|| Self::Enhanced { interval: animation.frame_interval.into() })
    }

    /// How many times the frame changed from the clock's start to `seconds`.
    fn changes(self, seconds: f64) -> u64 {
        match self {
            Self::Classic { interval, phase, .. } => {
                let tick = (seconds * CLASSIC_TICKS_PER_SECOND) as u64;
                (tick + phase) / interval - phase / interval
            }
            Self::Enhanced { interval } => (seconds / interval) as u64,
        }
    }

    /// The frame shown at `seconds`, of `count`.
    fn frame(self, seconds: f64, count: usize) -> usize {
        let start_index = match self {
            Self::Classic { start_index, .. } => start_index,
            Self::Enhanced { .. } => 0,
        };
        ((start_index + self.changes(seconds)) % count as u64) as usize
    }

    /// When the frame shown at `seconds` changes.
    fn next_change(self, seconds: f64) -> f64 {
        let changes = self.changes(seconds) + 1;
        match self {
            Self::Classic { interval, phase, .. } =>
                ((changes + phase / interval) * interval - phase) as f64 / CLASSIC_TICKS_PER_SECOND,
            Self::Enhanced { interval } => changes as f64 * interval,
        }
    }
}

/// The animation a static plays (`static_animation`): its item, its record in the table, its clock and the items it
/// draws.
pub(crate) struct StaticAnimation<'a> {
    pub(super) item: u32,
    pub(crate) record: u32,
    pub(super) clock: FrameClock,
    pub(super) frames: &'a [u32],
}

/// The records of `package`'s animations in the table.
fn item_record_count(package: &TileMetaPackage) -> usize {
    let animations = package.item_animations();
    animations.classic_animations().len() * CLASSIC_ITEM_RECORDS as usize + animations.enhanced_animations().len()
}

/// The animation of a static of `graphic` drawn as `kind`, laid `flat` or not (`cc_static_uses_flat_geometry`), by the
/// tile data it is drawn by (`drawn`), from the tables of `package`; `None` for one that stays still.
///
/// The client whose art it is decides: with Classic art, the item is flagged as animated and `animdata.mul` has it;
/// with Enhanced art, its tileart holds a tile animation (`ec_animated`, not the `flags`, which the two clients'
/// share) and `AnimationDefinition.uop` has it. The Enhanced Client draws a waterfall (0x3517) as a still, blank
/// picture under an effect; the pictures that stand in for the effect play its frames there, which the client plays in
/// Classic-style art only. Land textures, Kingdom Reborn's art and the missing texture stay still.
pub(crate) fn static_animation<'a>(
    kind: StaticVisualKind,
    graphic: u16,
    flat: bool,
    drawn: Option<&TileMetaItemTile>,
    package: Option<&'a TileMetaPackage>,
) -> Option<StaticAnimation<'a>> {
    let animations = package?.item_animations();
    let (classic, enhanced) = (animations.classic_animations(), animations.enhanced_animations());
    let graphic = u32::from(graphic);
    let animation = match kind {
        StaticVisualKind::CcRegular { .. } if drawn?.flags & TILE_FLAG_ANIMATION != 0 => {
            let index = classic.binary_search_by_key(&graphic, |animation| animation.tile_id).ok()?;
            StaticAnimation {
                item: graphic,
                record: index as u32 * CLASSIC_ITEM_RECORDS + u32::from(flat),
                clock: FrameClock::classic(&classic[index])?,
                frames: animations.classic_frames(&classic[index]),
            }
        }
        StaticVisualKind::EcRegular { .. } | StaticVisualKind::EcSurface { .. } | StaticVisualKind::EffectStandIn { .. }
            if matches!(kind, StaticVisualKind::EffectStandIn { .. })
                || !kind.is_kingdom_reborn() && drawn?.ec_animated() => {
            let index = enhanced.binary_search_by_key(&graphic, |animation| animation.tile_id).ok()?;
            StaticAnimation {
                item: graphic,
                record: classic.len() as u32 * CLASSIC_ITEM_RECORDS + index as u32,
                clock: FrameClock::enhanced(&enhanced[index])?,
                frames: animations.enhanced_frames(&enhanced[index]),
            }
        }
        _ => return None,
    };
    (animation.frames.len() > 1).then_some(animation)
}

/// Whether the Enhanced art of `item` shows nothing without its effect: it is the blank picture, or one that only backs
/// an effect, too faint to see by itself.
pub(super) fn enhanced_art_is_blank(tex_art_ec: &TexArtEcPackage, item: u32) -> bool {
    tex_art_ec.sprite_geometry(item).is_some_and(|geometry| geometry.texture_id == BLANK_WORLD_ART_TEXTURE
        || EFFECT_BACKING_WORLD_ART_TEXTURES.contains(&geometry.texture_id))
}

/// Whether an effect alone shows the Enhanced `item`, `blank` telling which pictures are: its own is (the lava fall
/// 0x1A47), or most of its `frames` are (the field of fire 0x398C). It stays still, as its few pictures would flicker,
/// or cover the land the effect is drawn on: the client plays the lava fall's in Classic-style art only. A blank frame
/// among pictures is played (the head 0x1EE1 dissolves into it).
pub(super) fn shown_by_effect_alone(item: u32, frames: &[u32], blank: impl Fn(u32) -> bool) -> bool {
    let blanks = frames.iter().filter(|&&frame| blank(frame)).count();
    blank(item) || blanks > frames.len() - blanks
}

/// How far a frame moves from where a static of its own item would lie, by the tileart windows
/// (`ArtSpriteDescriptor::world_window`) of the animated item, `own`, and of the frame's. The Enhanced Client draws all
/// frames in one quad on the item's place, so a frame of the item's size lies where the item's art does, whatever its
/// own offset says (the skull candles, 0x1854, would hop by two pixels). One of another size keeps its own offset, by
/// which the pictures line up (the torches, 0x0A0C).
pub(super) fn enhanced_frame_shift(own: [i32; 6], frame: [i32; 6]) -> [i16; 2] {
    let size = |[left, top, right, bottom, ..]: [i32; 6]| [right - left, bottom - top];
    if size(own) != size(frame) {
        return [0; 2];
    }
    let [.., own_x, own_y] = own;
    let [.., frame_x, frame_y] = frame;
    [(own_x - frame_x) as i16, (own_y - frame_y) as i16]
}

/// A frame of an animated item: its art page, and its record while shown but for the `layer` that page is bound to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct AnimatedItemFrame {
    pub(super) page: ArtPageKey,
    pub(super) shown: ItemFrame,
}

/// An animated item as the statics of a chunk draw it, resolved with the chunk.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct AnimatedItem {
    pub(super) record: u32,
    pub(super) clock: FrameClock,
    pub(super) frames: Vec<AnimatedItemFrame>,
}

/// The frames the static of an instance's `layer` plays, of its chunk's `items`, ascending by record.
pub(super) fn played_frames(layer: u32, items: &[Arc<AnimatedItem>]) -> &[AnimatedItemFrame] {
    item_record(layer)
        .and_then(|record| items.binary_search_by_key(&record, |item| item.record).ok())
        .map_or(&[], |index| &items[index].frames)
}

/// The animated items of the chunks of the last assembly, by record.
#[derive(Default)]
pub(super) struct AnimatedItemsInView {
    items: HashMap<u32, Arc<AnimatedItem>>,
    /// Counts the changes of `items`.
    revision: u64,
}

impl AnimatedItemsInView {
    pub(super) fn set(&mut self, items: HashMap<u32, Arc<AnimatedItem>>) {
        if !(self.items.is_empty() && items.is_empty()) {
            self.items = items;
            self.revision += 1;
        }
    }

    #[cfg(test)]
    pub(super) fn records(&self) -> Vec<u32> {
        self.items.keys().copied().collect()
    }
}

/// What the frames in the table were bound to their atlas layers for (`ItemFrameTable::update`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct ItemFrameBinding {
    /// The setting (`animate_static_items`).
    animate: bool,
    /// `AnimatedItemsInView::revision`.
    in_view: u64,
    /// The atlases' pages: one arriving or losing its layer binds the frames again.
    atlases: StaticAtlasRetrySignature,
}

/// The buffer of the `ItemFrame` records, which the statics' materials bind (art/item_frames.wesl).
pub(super) const ITEM_FRAMES_BUFFER: Handle<ShaderBuffer> =
    bevy::asset::uuid_handle!("a41c6d02-7be9-4c53-8f1a-6e0d92b7c3f5");
const ITEM_FRAMES_BUFFER_LABEL: &str = "item_frames";

/// The records of `ITEM_FRAMES_BUFFER`, and the animations in view that write them.
#[derive(Resource, Default)]
pub(crate) struct ItemFrameTable {
    records: Vec<ItemFrame>,
    /// The animations in view whose frames all have their pages in the atlas, with the layer of each frame. Another
    /// waits for its pages, drawn as it is.
    playing: Vec<(Arc<AnimatedItem>, Vec<u32>)>,
    bound: Option<ItemFrameBinding>,
    /// When the next frame of those playing changes (`FrameClock::next_change`).
    next_change: f64,
    /// Counts the changes of `records`.
    revision: u64,
}

impl ItemFrameTable {
    /// The table of `package`'s animations, its statics drawn as they are. Its size follows from the package alone, so
    /// Bevy writes the GPU's buffer in place (bevy_render storage.rs `prepare_asset`) and prepares no material again.
    pub(crate) fn still(package: Option<&TileMetaPackage>) -> Self {
        // A binding needs a record at least.
        let records = package.map_or(0, item_record_count).max(1);
        Self { records: vec![ItemFrame::AS_IS; records], ..default() }
    }

    pub(super) fn buffer(&self) -> ShaderBuffer {
        ShaderBuffer { label: ITEM_FRAMES_BUFFER_LABEL.into(), ..ShaderBuffer::from(self.records.clone()) }
    }

    /// The frame the statics of `record` show, `None` while they are drawn as they are.
    pub(crate) fn shown(&self, record: u32) -> Option<&ItemFrame> {
        self.records.get(record as usize).filter(|frame| frame.layer != ITEM_FRAME_AS_IS)
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    /// The table of `package` with `record` showing a frame from `local_min` to `local_max`.
    #[cfg(test)]
    pub(crate) fn showing_for_tests(package: &TileMetaPackage, record: u32, local_min: Vec2, local_max: Vec2) -> Self {
        let mut table = Self::still(Some(package));
        table.records[record as usize] = ItemFrame { layer: 0, local_min: local_min.into(), local_max: local_max.into(),
            ..ItemFrame::AS_IS };
        table
    }

    /// Whether the records are those of `seconds` and `binding`.
    fn holds(&self, seconds: f64, binding: ItemFrameBinding) -> bool {
        seconds < self.next_change && self.bound == Some(binding)
    }

    /// Sets the records of the animations `in_view` to their frames at `seconds`, the pages of all their frames bound
    /// to atlas layers by `bind_page` when `binding` changed. Returns whether a record changed.
    fn update(
        &mut self,
        seconds: f64,
        binding: ItemFrameBinding,
        in_view: &AnimatedItemsInView,
        mut bind_page: impl FnMut(ArtPageKey) -> Option<u32>,
    ) -> bool {
        if self.bound.replace(binding) != Some(binding) {
            self.playing.clear();
            for item in in_view.items.values().filter(|_| binding.animate) {
                // Every page is asked for, also past one that has yet to arrive.
                let layers: Vec<Option<u32>> = item.frames.iter().map(|frame| bind_page(frame.page)).collect();
                if let Some(layers) = layers.into_iter().collect() {
                    self.playing.push((item.clone(), layers));
                }
            }
        }
        let mut records = vec![ItemFrame::AS_IS; self.records.len()];
        self.next_change = f64::INFINITY;
        for (item, layers) in &self.playing {
            let frame = item.clock.frame(seconds, layers.len());
            records[item.record as usize] = ItemFrame { layer: layers[frame], ..item.frames[frame].shown };
            self.next_change = self.next_change.min(item.clock.next_change(seconds));
        }
        let changed = records != self.records;
        if changed {
            self.records = records;
            self.revision += 1;
        }
        changed
    }
}

/// Keeps the table on the frames of this moment, of the animations the statics' last assembly has in view. Runs after
/// that assembly and, in `Update`, before the assets' events, so the frame that shows the instances reads the records
/// written for them. A frame where nothing changes costs a comparison.
pub(super) fn sys_write_item_frames(
    time: Res<Time>,
    settings: Res<crate::settings::Settings>,
    chunks: Res<StaticChunkRenderCache>,
    tex_art_cc: Option<Res<TexArtCcPackageRes>>,
    tex_art_ec: Option<Res<TexArtEcPackageRes>>,
    mut sprite_atlas: ResMut<SpriteArtPageAtlas>,
    ground_atlas: Res<GroundArtPageAtlas>,
    mut table: ResMut<ItemFrameTable>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
) {
    let seconds = time.elapsed_secs_f64();
    let binding = ItemFrameBinding {
        animate: settings.world_rendering.animate_static_items,
        in_view: chunks.animated_items.revision,
        atlases: static_atlas_retry_signature(&sprite_atlas, &ground_atlas),
    };
    if table.holds(seconds, binding) {
        return;
    }
    let sources = ArtPageSources {
        classic: tex_art_cc.as_ref().map(|package| &package.0),
        enhanced: tex_art_ec.as_ref().map(|package| &package.0),
        ..default()
    };
    if table.update(seconds, binding, &chunks.animated_items, |page| sprite_atlas.0.bind_page(page, sources)) {
        buffers.insert(&ITEM_FRAMES_BUFFER, table.buffer()).expect("a uuid asset id is always valid");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util_lib::wesl_source::{wesl_const, wesl_fn_body};

    const ITEM_FRAMES_WESL: &str = include_str!("../../../assets/shaders/world/art/item_frames.wesl");
    const ART_BINDINGS_WESL: &str = include_str!("../../../assets/shaders/world/art/art_bindings.wesl");
    /// A month, in seconds: a client left running.
    const LONG_RUN: f64 = 30.0 * 24.0 * 3600.0;

    fn classic(interval: u8, phase: u8, start_index: u8) -> FrameClock {
        FrameClock::classic(&TileMetaClassicItemAnimation { frame_interval: interval, phase, start_index,
            ..Zeroable::zeroed() }).unwrap()
    }

    fn enhanced(frame_interval: f32) -> FrameClock {
        FrameClock::enhanced(&TileMetaEnhancedItemAnimation { frame_interval, ..Zeroable::zeroed() }).unwrap()
    }

    fn at_tick(tick: u64) -> f64 {
        tick as f64 / CLASSIC_TICKS_PER_SECOND
    }

    /// The Classic client's own steps, a tick after another: the frame goes on when `(phase + tick) % interval` is 0,
    /// from `start_index`, and wraps after the last.
    #[test]
    fn classic_frames_follow_the_clients_ticks() {
        const TICKS: u64 = 500;
        const COUNT: usize = 7;
        for (interval, phase, start_index) in [(1, 0, 0), (3, 0, 2), (3, 1, 0), (4, 9, 6), (5, 5, 12), (255, 250, 1)] {
            let clock = classic(interval, phase, start_index);
            let mut frame = usize::from(start_index) % COUNT;
            for tick in 0..TICKS {
                if tick > 0 && (u64::from(phase) + tick) % u64::from(interval) == 0 {
                    frame = (frame + 1) % COUNT;
                }
                assert_eq!(clock.frame(at_tick(tick), COUNT), frame, "{clock:?} at tick {tick}");
                assert_eq!(clock.frame(at_tick(tick) + 0.099, COUNT), frame, "{clock:?} late in tick {tick}");
            }
        }
    }

    /// Each Enhanced frame stays its interval, from the first on, and the last is followed by the first.
    #[test]
    fn enhanced_frames_stay_their_interval() {
        const INTERVAL: f32 = 0.1875;
        const COUNT: usize = 5;
        let clock = enhanced(INTERVAL);
        for change in 0..100 {
            let start = f64::from(change) * f64::from(INTERVAL);
            for seconds in [start, start + 0.18] {
                assert_eq!(clock.frame(seconds, COUNT), change as usize % COUNT, "at {seconds} s");
            }
        }
    }

    /// With an interval of 0 the clients keep the item's own picture.
    #[test]
    fn an_interval_of_0_has_no_clock() {
        assert_eq!(FrameClock::classic(&Zeroable::zeroed()), None);
        assert_eq!(FrameClock::enhanced(&Zeroable::zeroed()), None);
    }

    /// The table sleeps until `next_change`: the frame changes then and no sooner, also after a month, when an f32
    /// clock would step a quarter of a second at a time.
    #[test]
    fn the_next_change_is_when_the_frame_changes() {
        const COUNT: usize = 1000;
        const CHANGES: usize = 50;
        const SOONER: f64 = 1.0e-6;
        for clock in [classic(1, 0, 0), classic(3, 1, 2), classic(4, 9, 0), enhanced(0.1), enhanced(0.1875)] {
            for start in [0.0, 1234.56, LONG_RUN] {
                let mut seconds = start;
                for _ in 0..CHANGES {
                    let (frame, next) = (clock.frame(seconds, COUNT), clock.next_change(seconds));
                    assert!(next > seconds, "{clock:?} at {seconds}");
                    assert_eq!(clock.frame(next - SOONER, COUNT), frame, "{clock:?} before {next}");
                    assert_eq!(clock.frame(next, COUNT), (frame + 1) % COUNT, "{clock:?} at {next}");
                    seconds = next;
                }
            }
        }
    }

    #[test]
    fn an_item_shown_by_an_effect_alone_stays_still() {
        // The item is its first frame; `true` for a blank picture.
        let still = |blank: &[bool]| {
            let frames: Vec<u32> = (0..blank.len() as u32).collect();
            shown_by_effect_alone(0, &frames, |item| blank[item as usize])
        };
        assert!(!still(&[false, false]));
        assert!(still(&[true, false, false, false, false]), "the lava fall 0x1A47");
        assert!(still(&[false, true, true, true, true, true, true, true, true, false]), "the field of fire 0x398C");
        assert!(!still(&[false, false, true, false, false]), "the dissolving head 0x1EE1");
    }

    /// With the windows of the clients' tileart: the skull candle's frames, of one size, share its place; the torch's,
    /// of two, keep theirs.
    #[test]
    fn a_frame_of_its_items_size_shares_its_place() {
        const SKULL_CANDLE: [i32; 6] = [1, 2, 14, 39, 26, -15];
        const SKULL_CANDLE_FRAME: [i32; 6] = [1, 2, 14, 39, 28, -14];
        const TORCH: [i32; 6] = [0, 0, 26, 54, 25, -17];
        const TORCH_FRAME: [i32; 6] = [0, 0, 24, 54, 27, -17];
        assert_eq!(enhanced_frame_shift(SKULL_CANDLE, SKULL_CANDLE_FRAME), [-2, -1]);
        assert_eq!(enhanced_frame_shift(SKULL_CANDLE, SKULL_CANDLE), [0, 0]);
        assert_eq!(enhanced_frame_shift(TORCH, TORCH_FRAME), [0, 0]);
    }

    #[test]
    fn a_layer_names_its_record_beside_the_atlas_layer() {
        let atlas_layer = (1 << ART_LAYER_BITS) - 1;
        for record in [0, 1, ITEM_GRAPHICS * (CLASSIC_ITEM_RECORDS + 1) - 1] {
            let layer = atlas_layer | ART_LAYER_ENHANCED_ATLAS_BIT | item_record_bits(record);
            assert_eq!(item_record(layer), Some(record));
            assert_eq!(layer & !ITEM_RECORD_MASK, atlas_layer | ART_LAYER_ENHANCED_ATLAS_BIT);
        }
        assert_eq!(item_record(atlas_layer | ART_LAYER_ENHANCED_ATLAS_BIT), None);
    }

    #[test]
    fn the_shader_reads_the_records_as_written() {
        for (name, value) in [("ITEM_RECORD_SHIFT", ITEM_RECORD_SHIFT), ("ITEM_RECORD_BITS", ITEM_RECORD_BITS)] {
            assert_eq!(wesl_const(ITEM_FRAMES_WESL, name), format!("{value}u"), "{name}");
        }
        assert_eq!(wesl_const(ITEM_FRAMES_WESL, "ITEM_FRAME_AS_IS"), format!("{ITEM_FRAME_AS_IS:#x}u"));

        // The struct's fields in their order, and each taken over by the instance.
        const FIELDS: [(&str, &str, usize); 8] = [("layer", "u32", std::mem::offset_of!(ItemFrame, layer)),
            ("art_stats", "u32", std::mem::offset_of!(ItemFrame, art_stats)),
            ("material_item_id", "u32", std::mem::offset_of!(ItemFrame, material_item_id)),
            ("texture_stretch", "f32", std::mem::offset_of!(ItemFrame, texture_stretch)),
            ("uv_min", "vec2<f32>", std::mem::offset_of!(ItemFrame, uv_min)),
            ("uv_max", "vec2<f32>", std::mem::offset_of!(ItemFrame, uv_max)),
            ("local_min", "vec2<f32>", std::mem::offset_of!(ItemFrame, local_min)),
            ("local_max", "vec2<f32>", std::mem::offset_of!(ItemFrame, local_max))];
        assert!(FIELDS.is_sorted_by_key(|(_, _, offset)| *offset));
        let (declared, _) = ART_BINDINGS_WESL.split_once("struct ItemFrame {").unwrap().1.split_once('}').unwrap();
        let declared: Vec<&str> = declared.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
        assert_eq!(declared, FIELDS.map(|(name, kind, _)| format!("{name}: {kind},")));
        let body = wesl_fn_body(ITEM_FRAMES_WESL, "static_instance");
        for (name, _, _) in FIELDS {
            assert!(body.contains(&format!("sprite.{name} = frame.{name};")), "{name}");
        }
    }

    const ITEM: u32 = 2;
    const PAGES: [ArtPageKey; 3] = [ArtPageKey::Classic(4), ArtPageKey::Classic(5), ArtPageKey::Classic(4)];

    fn item_in_view() -> AnimatedItemsInView {
        let frames = PAGES.into_iter().zip(0..).map(|(page, art_stats)|
            AnimatedItemFrame { page, shown: ItemFrame { layer: 0, art_stats, ..ItemFrame::AS_IS } }).collect();
        let mut in_view = AnimatedItemsInView::default();
        in_view.set([(ITEM, Arc::new(AnimatedItem { record: ITEM, clock: classic(2, 0, 0), frames }))].into());
        in_view
    }

    fn table() -> ItemFrameTable {
        ItemFrameTable { records: vec![ItemFrame::AS_IS; ITEM as usize + 2], ..default() }
    }

    fn binding(in_view: &AnimatedItemsInView, atlas_revision: u64) -> ItemFrameBinding {
        ItemFrameBinding { animate: true, in_view: in_view.revision, atlases: StaticAtlasRetrySignature {
            sprite_mapping_revision: atlas_revision, ground_mapping_revision: 0, sprite_resident_pages: 0,
            ground_resident_pages: 0, sprite_pending_pages: 0, ground_pending_pages: 0, sprite_active_layers: 0,
            ground_active_layers: 0 } }
    }

    fn layer_of(page: ArtPageKey) -> u32 {
        let ArtPageKey::Classic(index) = page else { panic!("{page:?}") };
        index + 10
    }

    /// An item stays as it is until the pages of all its frames are in the atlas, each asked for at once, and goes
    /// back to that when one loses its layer, when its chunks leave the view or when the setting is turned off. Its
    /// record alone changes.
    #[test]
    fn an_item_animates_once_every_page_is_resident() {
        let (mut table, in_view) = (table(), item_in_view());
        let mut asked = Vec::new();
        assert!(!table.update(0.0, binding(&in_view, 0), &in_view, |page| {
            asked.push(page);
            (page != PAGES[0]).then(|| layer_of(page))
        }));
        assert_eq!(asked, PAGES);
        assert_eq!((table.shown(ITEM), table.revision()), (None, 0));

        assert!(table.update(0.0, binding(&in_view, 1), &in_view, |page| Some(layer_of(page))));
        assert_eq!(table.shown(ITEM).map(|frame| (frame.layer, frame.art_stats)), Some((layer_of(PAGES[0]), 0)));
        assert_eq!(table.records.iter().filter(|record| **record != ItemFrame::AS_IS).count(), 1);
        assert_eq!(table.buffer().cast_slice::<ItemFrame>(), Some(table.records.as_slice()));

        let mut left_view = item_in_view();
        left_view.set(HashMap::new());
        let off = ItemFrameBinding { animate: false, ..binding(&in_view, 1) };
        let resident = |page| Some(layer_of(page));
        let one_lost = |page| (page != PAGES[1]).then(|| layer_of(page));
        let stops: [(_, _, &dyn Fn(ArtPageKey) -> Option<u32>); 3] = [(binding(&in_view, 2), &in_view, &one_lost),
            (binding(&left_view, 1), &left_view, &resident), (off, &in_view, &resident)];
        for (stops, view, bind_page) in stops {
            assert!(table.update(0.0, stops, view, bind_page), "{stops:?}");
            assert_eq!((table.shown(ITEM), table.next_change), (None, f64::INFINITY));
            assert!(table.update(0.0, binding(&in_view, 1), &in_view, |page| Some(layer_of(page))));
            assert!(table.shown(ITEM).is_some());
        }
    }

    /// Between two changes of a frame the table is left alone, and a change binds no page again.
    #[test]
    fn the_table_waits_for_the_next_change() {
        let (mut table, in_view) = (table(), item_in_view());
        let bound = binding(&in_view, 0);
        assert!(!table.holds(0.0, bound));
        table.update(0.0, bound, &in_view, |page| Some(layer_of(page)));
        assert!(table.holds(0.19, bound));
        assert!(!table.holds(0.19, binding(&in_view, 1)));
        assert!(!table.holds(0.2, bound));
        for (seconds, frame) in [(0.2, 1), (0.4, 2), (0.6, 0)] {
            assert!(table.update(seconds, bound, &in_view, |_| panic!("the pages are bound")));
            assert_eq!(table.shown(ITEM).map(|shown| (shown.layer, shown.art_stats)),
                Some((layer_of(PAGES[frame]), frame as u32)));
        }
        assert_eq!(table.revision(), 4);
        // Nothing in view animates: nothing changes until something else is in view.
        let still = AnimatedItemsInView::default();
        table.update(0.7, binding(&still, 0), &still, |_| None);
        assert!(table.holds(LONG_RUN, binding(&still, 0)));
    }
}
