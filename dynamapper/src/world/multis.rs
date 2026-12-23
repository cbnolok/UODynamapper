//! Multis: their definitions (`multis.uddp`, packed from `MultiCollection.uop` or `multi.mul`), and the multis placed
//! in the world by their multi id (`PlacedMultisRes`), which the renderer, the z-view limit and the light cover expand
//! into parts.
//!
//! Map statics are never multis, whatever their graphic. `statics*.mul` (and the converted statics packages) hold
//! plain items, and since the High Seas and Stygian Abyss tiledata item ids run up to 0xFFFF, so the maps hold
//! ordinary items at 0x4000 and above (map 0: 3706, map 1: 9469, map 5: 168922). The emulators read the statics the
//! same way: ServUO's `TileMatrix.ReadStaticBlock` (Server/TileMatrix.cs) and ModernUO's read every entry as an item
//! with no 0x4000 test, keep the multis as separate world objects, and ModernUO's TileData.cs caps item ids at
//! `MaxItemValue` 0xFFFF. 0x4000 marked a multi only in the legacy 0x1A WorldItem packet, whose graphic field is an
//! item id cut to 14 bits or a multi id or'ed with 0x4000 (ServUO's `WorldItem`, Server/Network/Packets.cs; ClassicUO's
//! `PacketHandlers.UpdateItem`: `if (graphic >= 0x4000) type = 2`); the 0xF3 packet that ServUO and ModernUO send
//! instead carries a type byte, 2 for a multi. Dynamapper supports neither that convention nor the 0x1A packet, now or
//! later: 0x4000 divides nothing between items and multis here. A multi is drawn only from a source that names it as
//! one, through `PlacedMultisRes`.

use bevy::prelude::*;
use std::ops::Range;
use std::sync::Arc;
use udd_assets::multis::MultiDefinition;
use uocf::world_z::clamp_world_z;

/// A part of a multi definition, at its offset from the multi's anchor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MultiPart {
    pub item_id: u16,
    pub x: i16,
    pub y: i16,
    pub z: i16,
    /// Whether the client draws it (`MultiDefinitionPart::is_drawn`): Classic parts without `MULTI_PART_VISIBLE_FLAG`
    /// and UOP `not_drawn` parts are never drawn, and the clients make no world object of them. The readers show them
    /// only with "Show Hidden Multi Parts".
    pub drawn: bool,
}

/// The multi definitions, by multi id: what the placed store expands its multis with (`PlacedContext::multis`).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct MultiDefinitions {
    /// By multi id; empty for an id without parts.
    parts: Vec<Vec<MultiPart>>,
}

impl MultiDefinitions {
    /// The definitions of any source, such as `multis.uddp` (`MultisPackage::definitions`). An id past `u16::MAX`,
    /// which no source can name (an object's graphic is a u16 in the protocol and in the store), is left out.
    pub fn from_definitions(definitions: &[MultiDefinition]) -> Self {
        Self::from_parts(definitions.iter().filter_map(|definition| {
            let multi_id = u16::try_from(definition.multi_id).ok()?;
            let parts = definition.parts.iter().map(|part| MultiPart { item_id: part.item_id, x: part.x, y: part.y,
                z: part.z, drawn: part.is_drawn() }).collect();
            Some((multi_id, parts))
        }))
    }

    /// The definitions of `multis`, each a multi id and its parts.
    pub fn from_parts(multis: impl IntoIterator<Item = (u16, Vec<MultiPart>)>) -> Self {
        let mut parts: Vec<Vec<MultiPart>> = Vec::new();
        for (multi_id, multi_parts) in multis {
            let slot = usize::from(multi_id);
            if parts.len() <= slot {
                parts.resize_with(slot + 1, Vec::new);
            }
            parts[slot] = multi_parts;
        }
        Self { parts }
    }

    /// The parts of the multi `multi_id`, drawn or not, in their source's order; none for an id without parts.
    pub fn parts(&self, multi_id: u16) -> Option<&[MultiPart]> {
        self.parts.get(usize::from(multi_id)).map(Vec::as_slice).filter(|parts| !parts.is_empty())
    }

    /// The parts of the multi `multi_id` the readers show: the drawn ones, or all with `show_hidden`.
    pub fn shown_parts(&self, multi_id: u16, show_hidden: bool) -> impl Iterator<Item = &MultiPart> {
        self.parts(multi_id).unwrap_or_default().iter().filter(move |part| part.drawn || show_hidden)
    }

    /// How many multis have parts the client draws.
    pub fn drawn_count(&self) -> usize {
        self.parts.iter().filter(|parts| parts.iter().any(|part| part.drawn)).count()
    }
}

/// The multi definitions of `multis.uddp`, loaded once with the content; absent without the package. Shared with the
/// placed store's context, never copied.
#[derive(Resource, Clone, Debug, Default)]
pub struct MultiDefinitionsRes(pub Arc<MultiDefinitions>);

/// A multi placed in the world by its multi id, anchored on the cell (`x`, `y`) at `z`: its parts lie at their offsets
/// from the anchor, their z added to the anchor's (`expanded_multi_part_z`), all with the multi's hue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlacedMulti {
    pub multi_id: u16,
    pub x: u32,
    pub y: u32,
    pub z: i16,
    pub hue: u16,
}

/// The multis placed in the world, by map. Only a source that names its objects as multis may fill it, such as a
/// server's 0xF3 objects of type 2 or a placement file, never the map statics (see the module comment). None does
/// yet, so it stays empty and no multi is drawn. A source that changes it must also invalidate what was built from
/// it: the static chunk cache, the z-view limit and the light scans.
#[derive(Resource, Default)]
pub struct PlacedMultisRes {
    maps: Vec<Vec<PlacedMulti>>,
}

impl PlacedMultisRes {
    /// The multis placed on `map_id` whose anchors lie in the cells `x` × `y`.
    pub fn anchored_in(&self, map_id: u32, x: Range<u32>, y: Range<u32>) -> impl Iterator<Item = &PlacedMulti> {
        self.maps
            .get(map_id as usize)
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .filter(move |multi| x.contains(&multi.x) && y.contains(&multi.y))
    }

    /// Whether no map has a multi placed: Preferences then greys out "Show Hidden Multi Parts".
    pub fn is_empty(&self) -> bool {
        self.maps.iter().all(Vec::is_empty)
    }

    #[cfg(test)]
    pub fn from_maps(maps: Vec<Vec<PlacedMulti>>) -> Self {
        Self { maps }
    }
}

/// A part's z: the anchor's plus the part's offset, clamped to the world's range as a static's z.
pub fn expanded_multi_part_z(base_z: i16, part_z: i16) -> i16 {
    clamp_world_z(i32::from(base_z) + i32::from(part_z))
}

#[cfg(test)]
mod tests {
    use super::*;
    use udd_assets::multis::{MultiDefinitionPart, MULTI_PART_VISIBLE_FLAG};
    use uocf::world_z::{WORLD_Z_MAX, WORLD_Z_MIN};

    #[test]
    fn placed_multis_are_found_by_map_and_anchor() {
        let multi = |multi_id, x, y| PlacedMulti { multi_id, x, y, z: 0, hue: 0 };
        let placed = PlacedMultisRes::from_maps(vec![Vec::new(), vec![multi(1, 10, 10), multi(2, 20, 10)]]);
        let ids = |map_id, x, y| placed.anchored_in(map_id, x, y).map(|multi| multi.multi_id).collect::<Vec<_>>();
        assert_eq!(ids(1, 0..15, 0..15), [1]);
        assert_eq!(ids(1, 0..21, 10..11), [1, 2]);
        assert!(ids(0, 0..21, 0..21).is_empty());
        assert!(ids(5, 0..21, 0..21).is_empty());
        assert!(PlacedMultisRes::default().anchored_in(0, 0..u32::MAX, 0..u32::MAX).next().is_none());
    }

    #[test]
    fn placed_multis_are_empty_until_a_map_has_one() {
        assert!(PlacedMultisRes::default().is_empty());
        assert!(PlacedMultisRes::from_maps(vec![Vec::new(), Vec::new()]).is_empty());
        let multi = PlacedMulti { multi_id: 1, x: 10, y: 10, z: 0, hue: 0 };
        assert!(!PlacedMultisRes::from_maps(vec![Vec::new(), vec![multi]]).is_empty());
    }

    #[test]
    fn definitions_mark_the_parts_the_client_draws() {
        let part = |item_id, flags| {
            MultiDefinitionPart { item_id, x: 1, y: -2, z: 3, flags, flag2: 0, string_ids: Vec::new() }
        };
        let definitions = MultiDefinitions::from_definitions(&[
            MultiDefinition { multi_id: 3, parts: vec![part(1, MULTI_PART_VISIBLE_FLAG), part(2, 0)] },
            MultiDefinition { multi_id: 1, parts: Vec::new() },
            MultiDefinition { multi_id: 5, parts: vec![part(4, 0)] },
            MultiDefinition { multi_id: u32::from(u16::MAX) + 1, parts: vec![part(6, MULTI_PART_VISIBLE_FLAG)] },
        ]);

        assert_eq!(definitions.parts(0), None);
        assert_eq!(definitions.parts(1), None, "a multi without parts has no definition");
        let drawn = MultiPart { item_id: 1, x: 1, y: -2, z: 3, drawn: true };
        assert_eq!(definitions.parts(3), Some(&[drawn, MultiPart { item_id: 2, drawn: false, ..drawn }][..]));
        assert_eq!(definitions.shown_parts(3, false).collect::<Vec<_>>(), [&drawn]);
        assert_eq!(definitions.shown_parts(3, true).map(|part| part.item_id).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(definitions.shown_parts(4, true).count(), 0);
        assert_eq!(definitions.drawn_count(), 1, "multi 5 has no part the client draws");
        assert_eq!(MultiDefinitions::from_definitions(&[]).drawn_count(), 0);
    }

    #[test]
    fn expanded_z_clamps_to_static_tile_range() {
        assert_eq!(expanded_multi_part_z(120, 20), 140);
        assert_eq!(expanded_multi_part_z(WORLD_Z_MAX - 10, 20), WORLD_Z_MAX);
        assert_eq!(expanded_multi_part_z(WORLD_Z_MIN + 10, -20), WORLD_Z_MIN);
        assert_eq!(expanded_multi_part_z(10, -3), 7);
    }
}
