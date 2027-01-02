//! What the items of the map play: the parts of their effects that never end. They are run warm before any item plays
//! one. So it is known which of them draw something, and an item gives up its picture only for an effect that does;
//! and an effect that comes into view has no start to wait for.

use std::collections::HashMap;

use bevy::prelude::*;
use effect_player::flatten::EFFECT_UNIT_WORLD_Y;
use effect_player::resolve::{EffectPart, ResolveContext, VariantKey, hue_cases, resolve};
use effect_player::variant::{LoopingVariant, PreparedVariant};
use udd_assets::EffectsEcPackage;

use crate::prelude::*;
use crate::render::statics::static_batches::STATIC_HUE_ID_MASK;
use crate::world::effect_request::LAVA_WITHOUT_EFFECT;

/// A part of the effect of an item.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ItemPart {
    /// Its simulations, by index in `PlacedEffects::variants`.
    pub variant: usize,
    /// From the item's anchor right along the plane of upright art and up, in world units.
    pub offset: Vec2,
}

/// The parts of an item's effect that draw something that never ends.
#[derive(Clone, Debug, Default)]
struct PartsByHue {
    /// For each hue that the effect has a case for: the blood and the acid of a waterfall that is dyed so.
    cases: Vec<(u32, Vec<ItemPart>)>,
    /// With any other hue: nothing for an effect with cases, in all of the client's files. An effect without cases
    /// plays in its own colours whatever the hue, as in the client.
    otherwise: Vec<ItemPart>,
}

impl PartsByHue {
    fn of(&self, hue: u16) -> &[ItemPart] {
        let hue = u32::from(hue & STATIC_HUE_ID_MASK);
        self.cases.iter().find(|(case, _)| *case == hue).map_or(&self.otherwise, |(_, parts)| parts)
    }

    fn draws(&self) -> bool {
        self.cases.iter().map(|(_, parts)| parts).chain([&self.otherwise]).any(|parts| !parts.is_empty())
    }
}

/// The items whose effect draws something that never ends, by graphic.
#[derive(Debug, Default)]
pub(crate) struct EffectItems(HashMap<u16, PartsByHue>);

impl EffectItems {
    /// What an item of `graphic` and `hue` plays; nothing where it keeps its picture. The client shows nothing at all
    /// for a hue that the item's effect has no case for.
    pub(crate) fn parts(&self, graphic: u16, hue: u16) -> &[ItemPart] {
        self.0.get(&graphic).map_or(&[], |parts| parts.of(hue))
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
        Self(items.into_iter()
            .map(|(graphic, otherwise)| (graphic, PartsByHue { otherwise, ..default() }))
            .collect())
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
    let without_hue = ResolveContext { standing_item: true, ..ResolveContext::default() };
    let (mut variants, mut tried) = (Vec::new(), HashMap::new());
    let mut items = HashMap::new();
    for record in package.tileart() {
        let Ok(graphic) = u16::try_from(record.tile_id) else { continue };
        let roots = package.list(record.list_first, record.list_count);
        let mut parts_with = |hue| {
            let parts = resolve(package, roots, &ResolveContext { hue, ..without_hue });
            let parts = parts.iter().filter(|part| part.variant.looping);
            item_parts(parts.map(|part| (part, *tried.entry(part.variant).or_insert_with(|| {
                try_variant(package, part.variant, &mut variants)
            }))))
        };
        let cases = hue_cases(package, roots, &without_hue);
        let parts = PartsByHue {
            cases: cases.iter().map(|&hue| (hue, parts_with(hue))).collect(),
            otherwise: (without_hue.hue..).find(|hue| !cases.contains(hue)).map(parts_with).unwrap_or_default(),
        };
        if parts.draws() {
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

/// The parts of an item that draw something; none when one that would cannot be played.
fn item_parts<'a>(parts: impl Iterator<Item = (&'a EffectPart, TriedVariant)>) -> Vec<ItemPart> {
    let mut playing = Vec::new();
    for (part, tried) in parts {
        match tried {
            TriedVariant::Plays(variant) => {
                playing.push(ItemPart { variant, offset: part_offset(part) });
            }
            TriedVariant::DrawsNothing => {}
            TriedVariant::CannotPlay => return Vec::new(),
        }
    }
    playing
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
                "The items with the effect {} show their frames: {error:#}", package.system_name(key.system)));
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
    use effect_player::test_package::{CASE_HUE, TestPackage, ids, open};

    use super::*;
    use crate::world::effect_package::tests::client_effect_package;
    use crate::world::effect_request::{
        EffectDisplay, EffectEnd, EffectFrameArt, EffectRequest, EffectStyle, resolve_request,
    };

    const TILE: u16 = ids::TILE as u16;
    const DYED_TILE: u16 = ids::DYED_TILE as u16;

    /// The item of the test package names a script with meshes, which is for a projectile only, and the sparks.
    #[test]
    fn an_item_plays_the_parts_that_stand_on_it() {
        let (package, _) = open(TestPackage::standard());
        let (items, variants) = load_items(&package);
        assert_eq!(items.parts(TILE, 0), [ItemPart { variant: 0, offset: Vec2::ZERO }]);
        assert_eq!((items.len(), variants.len()), (2, 1));
        assert!(!items.draws(TILE - 1, 0));
        let (package, _) = open(TestPackage { corrupt_spark: true, ..TestPackage::standard() });
        assert!(!load_items(&package).0.draws(TILE, 0), "the sparks do not load");
    }

    /// The other item of the test package has a case for no hue, the sparks, and one for `CASE_HUE`, the sparks twice.
    #[test]
    fn the_hue_of_an_item_picks_its_effect_or_leaves_it_its_picture() {
        let (package, _) = open(TestPackage::standard());
        let (items, _) = load_items(&package);
        let variants = |graphic, hue| items.parts(graphic, hue).iter().map(|part| part.variant).collect::<Vec<_>>();
        assert_eq!((variants(DYED_TILE, 0), variants(DYED_TILE, CASE_HUE as u16)), (vec![0], vec![0, 0]));
        assert!(!items.draws(DYED_TILE, CASE_HUE as u16 + 1), "it has no case for the hue");
        assert_eq!(variants(DYED_TILE, CASE_HUE as u16 | !STATIC_HUE_ID_MASK), [0, 0], "the flag of a hue is none");
        assert_eq!(variants(TILE, CASE_HUE as u16), variants(TILE, 0), "it has no cases");
    }

    #[test]
    fn an_item_plays_nothing_when_a_part_cannot_play_or_none_draws() {
        let (package, _) = open(TestPackage::standard());
        let entry = package.collection().iter().find(|record| record.collection_id == ids::PLAIN).unwrap();
        let part = resolve(&package, package.list(entry.list_first, entry.list_count), &default())[0];
        let parts = |tried: &[TriedVariant]| {
            item_parts(tried.iter().map(|&tried| (&part, tried)))
                .iter().map(|part| part.variant).collect::<Vec<_>>()
        };
        use TriedVariant::*;
        assert_eq!(parts(&[Plays(3), DrawsNothing, Plays(5)]), [3, 5]);
        assert!(parts(&[Plays(3), CannotPlay]).is_empty());
        assert!(parts(&[DrawsNothing]).is_empty());
        assert!(parts(&[]).is_empty());
    }

    /// The items of the client that play an effect.
    #[test]
    #[ignore = "requires UDD_PACKAGE_DIR with effects_ec.uddp"]
    fn placed_items_that_draw() {
        let package = client_effect_package();
        let (items, variants) = load_items(&package.tables);
        assert_eq!((items.len(), variants.len()), (250, 169));
        for (graphic, like) in LAVA_WITHOUT_EFFECT {
            assert_eq!(items.parts(graphic, 0), items.parts(like, 0));
        }
        // The top of a waterfall: water, blood twice, swamp twice and acid; and a hue that has no case.
        const CREST: u16 = 0x34ED;
        assert!([0, 32, 33, 52, 152, 355].iter().all(|&hue| items.draws(CREST, hue)));
        const HUE_WITHOUT_CASE: u16 = 61;
        assert!(!items.draws(CREST, HUE_WITHOUT_CASE));

        // A request for an item shows particles wherever the placed item does.
        let style = EffectStyle::new(true, EffectDisplay::Particles, EffectFrameArt::Enhanced);
        for hue in [0, HUE_WITHOUT_CASE] {
            for &graphic in items.0.keys().filter(|&&graphic| items.draws(graphic, hue)) {
                let request = EffectRequest { hue, ..EffectRequest::fixed(0, graphic, EffectEnd::default()) };
                let particles = resolve_request(&request, style, Some(&package)).particles;
                assert!(particles.is_some(), "{graphic:#06X} with the hue {hue}");
            }
        }
    }
}
