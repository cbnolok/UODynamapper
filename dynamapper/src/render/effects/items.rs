//! What the items of the map play: the parts of their effects that never end. They are run warm before any item plays
//! one. So it is known which of them draw something, and an item gives up its picture only for an effect that does;
//! and an effect that comes into view has no start to wait for.

use std::collections::HashMap;

use bevy::prelude::*;
use effect_player::flatten::EFFECT_UNIT_WORLD_Y;
use effect_player::resolve::{EffectPart, ResolveContext, VariantKey, resolve};
use effect_player::variant::{LoopingVariant, PreparedVariant};
use udd_assets::EffectsEcPackage;

use crate::prelude::*;
use crate::render::statics::static_batches::STATIC_HUE_ID_MASK;

/// Two pieces of the lava falls whose records name files that no client has, each with the piece whose effect it plays:
/// the wall below it, which looks the same, and the other end of the foot, as with the falls that face the other way.
/// The client has holes there, and the stand-in pictures would shine out of the duller effects around them.
const LAVA_WITHOUT_EFFECT: [(u16, u16); 2] = [(0x1A1E, 0x1A23), (0x1A6D, 0x1A65)];

/// A part of the effect of an item.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ItemPart {
    /// Its simulations, by index in `PlacedEffects::variants`.
    pub variant: usize,
    /// From the item's anchor right along the plane of upright art and up, in world units.
    pub offset: Vec2,
}

/// The items whose effect draws something that never ends, by graphic, each with the parts that do.
#[derive(Debug, Default)]
pub(crate) struct EffectItems(HashMap<u16, Vec<ItemPart>>);

impl EffectItems {
    /// What an item of `graphic` and `hue` plays; nothing where it keeps its picture. One with a hue does: the effects
    /// are drawn in their own colours alone.
    pub(crate) fn parts(&self, graphic: u16, hue: u16) -> &[ItemPart] {
        let parts = self.0.get(&graphic).filter(|_| hue & STATIC_HUE_ID_MASK == 0);
        parts.map_or(&[], Vec::as_slice)
    }

    /// Whether an item of `graphic` and `hue` plays an effect, in place of the picture that stands in for it.
    pub(crate) fn draws(&self, graphic: u16, hue: u16) -> bool {
        !self.parts(graphic, hue).is_empty()
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    #[cfg(test)]
    pub(crate) fn of(items: impl IntoIterator<Item = (u16, Vec<ItemPart>)>) -> Self {
        Self(items.into_iter().collect())
    }
}

/// A variant of an item's effect, tried out.
#[derive(Clone, Copy)]
enum TriedVariant {
    /// The index of its simulations.
    Plays(usize),
    /// It never draws anything, in the client neither.
    DrawsNothing,
    /// It does not load: its items keep their pictures.
    CannotPlay,
}

/// The effects of the items in `package`, and the warm simulations of their parts.
pub(super) fn load_items(package: &EffectsEcPackage) -> (EffectItems, Vec<LoopingVariant>) {
    let context = ResolveContext { standing_item: true, ..ResolveContext::default() };
    let (mut variants, mut tried) = (Vec::new(), HashMap::new());
    let mut items = HashMap::new();
    for record in package.tileart() {
        let Ok(graphic) = u16::try_from(record.tile_id) else { continue };
        let parts = resolve(package, package.list(record.list_first, record.list_count), &context);
        let parts = parts.iter().filter(|part| part.variant.looping);
        let parts = parts.map(|part| (part, *tried.entry(part.variant).or_insert_with(|| {
            try_variant(package, part.variant, &mut variants)
        })));
        if let Some(parts) = item_parts(parts) {
            items.insert(graphic, parts);
        }
    }
    for (graphic, like) in LAVA_WITHOUT_EFFECT {
        if let Some(parts) = items.get(&like).cloned() {
            items.entry(graphic).or_insert(parts);
        }
    }
    (EffectItems(items), variants)
}

/// The parts of an item that draw something; `None` without one, or when one that would cannot be played.
fn item_parts<'a>(parts: impl Iterator<Item = (&'a EffectPart, TriedVariant)>) -> Option<Vec<ItemPart>> {
    let mut playing = Vec::new();
    for (part, tried) in parts {
        match tried {
            TriedVariant::Plays(variant) => {
                playing.push(ItemPart { variant, offset: part_offset(part) });
            }
            TriedVariant::DrawsNothing => {}
            TriedVariant::CannotPlay => return None,
        }
    }
    (!playing.is_empty()).then_some(playing)
}

/// Where `part` stands from the effect's anchor, right along the plane of upright art and up, in world units.
pub(super) fn part_offset(part: &EffectPart) -> Vec2 {
    Vec2::from(part.view_offset()) * Vec2::new(1.0, EFFECT_UNIT_WORLD_Y)
}

/// Runs the variant `key` warm, and adds it to the `variants` if it draws something.
fn try_variant(package: &EffectsEcPackage, key: VariantKey, variants: &mut Vec<LoopingVariant>) -> TriedVariant {
    let prepared = match PreparedVariant::load(package, key) {
        Ok(prepared) => prepared,
        Err(error) => {
            console_logger::one(LogSev::Warn, LogAbout::RenderWorldArt, &format!(
                "The items with the effect {} are drawn as sprites: {error:#}", package.system_name(key.system)));
            return TriedVariant::CannotPlay;
        }
    };
    let variant = LoopingVariant::warm_up(&prepared);
    if variant.reach().is_none() {
        return TriedVariant::DrawsNothing;
    }
    variants.push(variant);
    TriedVariant::Plays(variants.len() - 1)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use effect_player::test_package::{CASE_HUE, TestPackage, ids, open};
    use udd_assets::effects_ec::EFFECTS_EC_PACKAGE_FILE_NAME;

    use super::*;

    const TILE: u16 = ids::TILE as u16;

    /// The item of the test package names a script with meshes, which is for a projectile only, and the sparks.
    #[test]
    fn an_item_without_a_hue_plays_the_parts_that_stand_on_it() {
        let (package, _) = open(TestPackage::standard());
        let (items, variants) = load_items(&package);
        assert_eq!(items.parts(TILE, 0), [ItemPart { variant: 0, offset: Vec2::ZERO }]);
        assert_eq!((items.len(), variants.len()), (1, 1));
        assert!(!items.draws(TILE, CASE_HUE as u16) && !items.draws(TILE + 1, 0));
        assert!(items.draws(TILE, !STATIC_HUE_ID_MASK), "the flag of a hue is none");
        let (package, _) = open(TestPackage { corrupt_spark: true, ..TestPackage::standard() });
        assert!(!load_items(&package).0.draws(TILE, 0), "the sparks do not load");
    }

    #[test]
    fn an_item_plays_nothing_when_a_part_cannot_play_or_none_draws() {
        let (package, _) = open(TestPackage::standard());
        let entry = package.collection().iter().find(|record| record.collection_id == ids::PLAIN).unwrap();
        let part = resolve(&package, package.list(entry.list_first, entry.list_count), &default())[0];
        let parts = |tried: &[TriedVariant]| {
            item_parts(tried.iter().map(|&tried| (&part, tried)))
                .map(|parts| parts.iter().map(|part| part.variant).collect::<Vec<_>>())
        };
        use TriedVariant::*;
        assert_eq!(parts(&[Plays(3), DrawsNothing, Plays(5)]), Some(vec![3, 5]));
        assert_eq!(parts(&[Plays(3), CannotPlay]), None);
        assert_eq!(parts(&[DrawsNothing]), None);
        assert_eq!(parts(&[]), None);
    }

    /// The items of the client that play an effect.
    #[test]
    #[ignore = "requires UDD_PACKAGE_DIR with effects_ec.uddp"]
    fn placed_items_that_draw() {
        let folder = PathBuf::from(std::env::var_os("UDD_PACKAGE_DIR").expect("set UDD_PACKAGE_DIR"));
        let package = EffectsEcPackage::load(folder.join(EFFECTS_EC_PACKAGE_FILE_NAME)).unwrap();
        let (items, variants) = load_items(&package);
        assert_eq!((items.len(), variants.len()), (250, 132));
        for (graphic, like) in LAVA_WITHOUT_EFFECT {
            assert_eq!(items.parts(graphic, 0), items.parts(like, 0));
        }
    }
}
