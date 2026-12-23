//! Multis: their definitions (`multis.uddp`, packed from `MultiCollection.uop` or `multi.mul`), which the store of
//! placed objects expands each placed multi with (`PlacedKind::Multi`): a tile per part, which every reader sees as it
//! sees a placed item's.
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
//! one, through the placed store (`world::placed`).

use bevy::prelude::*;
use std::sync::Arc;
use udd_assets::multis::MultiDefinition;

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

#[cfg(test)]
mod tests {
    use super::*;
    use udd_assets::multis::{MultiDefinitionPart, MULTI_PART_VISIBLE_FLAG};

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
}
