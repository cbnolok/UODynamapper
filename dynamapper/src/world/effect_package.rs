//! The effects package as the requests ask for its effects ([`EffectPackage`]): which particles an entry plays, and
//! whether any of them are seen. Of the entries of the client's files some name no file that it has, some play nothing
//! for the hue of their item, and some have particles that never draw anything, or only in flight.

use std::collections::HashMap;
use std::time::Duration;

use effect_player::resolve::{EffectPart, ResolveContext, VariantKey, resolve};
use effect_player::variant::PreparedVariant;
use parking_lot::Mutex;
use udd_assets::EffectsEcPackage;

use super::effect_request::EntryRef;
use crate::console_logger::{self, LogAbout, LogSev};

/// The effects package, and what was found out about its effects.
pub struct EffectPackage {
    pub tables: EffectsEcPackage,
    /// When each variant asked for first draws something, where it stands and in flight
    /// (`PreparedVariant::first_drawn`): each is tried out once.
    first_drawn: Mutex<HashMap<(VariantKey, bool), Option<Duration>>>,
}

impl EffectPackage {
    pub fn new(tables: EffectsEcPackage) -> Self {
        Self { tables, first_drawn: Mutex::default() }
    }

    /// The parts that one play of `entry` has with the `hue`; none when the package lacks it.
    pub fn parts(&self, entry: EntryRef, hue: u32) -> Vec<EffectPart> {
        let roots = match entry {
            EntryRef::Collection(id) => self.tables.collection_roots(id),
            EntryRef::Item(graphic) => self.tables.tileart_roots(graphic.into()),
        };
        resolve(&self.tables, roots.unwrap_or_default(), &ResolveContext { hue, ..ResolveContext::default() })
    }

    /// Loads `variant`. The log says why it cannot be drawn.
    pub fn prepare(&self, variant: VariantKey) -> Option<PreparedVariant> {
        PreparedVariant::load(&self.tables, variant).inspect_err(|error| {
            console_logger::one(LogSev::Warn, LogAbout::RenderWorldArt, &format!(
                "The effect {} is not drawn: {error:#}", self.tables.system_name(variant.system)));
        }).ok()
    }

    /// Whether anything of `entry` with the `hue` is drawn, where it stands or when it `flies`, before its `time` is
    /// over, if it has one: that ends a flight and what loops.
    pub fn draws(&self, entry: EntryRef, hue: u32, flies: bool, time: Option<Duration>) -> bool {
        self.parts(entry, hue).iter().any(|part| {
            let time = time.filter(|_| flies || part.variant.looping);
            self.first_drawn(part.variant, flies).is_some_and(|first| time.is_none_or(|time| first < time))
        })
    }

    /// Whether what `entry` with the `hue` draws in flight only repeats the flying item, as the streak of an arrow:
    /// beside the item's frames it looks like a second one. It draws nothing where the item stands, and no part of it
    /// is the flying item itself ([`EffectPart::projectile_only`]).
    pub fn only_repeats_flying_item(&self, entry: EntryRef, hue: u32) -> bool {
        !self.draws(entry, hue, false, None) && !self.parts(entry, hue).iter().any(|part| part.projectile_only)
    }

    fn first_drawn(&self, variant: VariantKey, flies: bool) -> Option<Duration> {
        let known = self.first_drawn.lock().get(&(variant, flies)).copied();
        known.unwrap_or_else(|| {
            let first = self.prepare(variant).and_then(|prepared| prepared.first_drawn(flies));
            self.first_drawn.lock().insert((variant, flies), first);
            first
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use effect_player::test_package::{TestPackage, open};
    use udd_assets::effects_ec::EFFECTS_EC_PACKAGE_FILE_NAME;

    use super::*;
    use crate::world::effect_request::{
        EffectDisplay, EffectEnd, EffectFrameArt, EffectRequest, EffectShow, EffectStyle, resolve_request,
    };

    pub(crate) fn effect_package() -> EffectPackage {
        EffectPackage::new(Arc::into_inner(open(TestPackage::standard()).0).unwrap())
    }

    /// The package of the client, for the ignored tests.
    pub(crate) fn client_effect_package() -> EffectPackage {
        let folder = PathBuf::from(std::env::var_os("UDD_PACKAGE_DIR").expect("set UDD_PACKAGE_DIR"));
        EffectPackage::new(EffectsEcPackage::load(folder.join(EFFECTS_EC_PACKAGE_FILE_NAME)).unwrap())
    }

    /// The items of the client whose particles nobody sees show their frames, as an arrow and a bolt in flight do, and
    /// a lava fall without an effect plays that of its neighbour.
    #[test]
    #[ignore = "requires UDD_PACKAGE_DIR with effects_ec.uddp"]
    fn items_of_the_client_show_particles_or_frames() {
        const MAP: u8 = 1;
        const SPEED: u8 = 1;
        const PARTICLES: EffectStyle = EffectStyle::new(true, EffectDisplay::Particles, EffectFrameArt::Enhanced);
        const CELL: EffectEnd = EffectEnd { object: None, x: 2111, y: 790, z: 0 };
        const FAR: EffectEnd = EffectEnd { x: CELL.x + 8, ..CELL };
        const CREST: u16 = 0x34ED;
        const HUE_WITHOUT_CASE: u16 = 61;
        const ARROW: u16 = 0x0F42;
        const BOLT: u16 = 0x1BFE;
        const CUPIDS_ARROW: u16 = 0x4F7A;
        const EAGLE: u16 = 0x407A;
        const FIREBALL: u16 = 0x36D4;
        let package = client_effect_package();
        let show = |request| resolve_request(&request, PARTICLES, Some(&package));
        let stands = |item, hue| show(EffectRequest { hue, ..EffectRequest::fixed(MAP, item, CELL) });
        let flies = |item, hue| show(EffectRequest { hue, ..EffectRequest::moving(MAP, item, SPEED, CELL, FAR) });
        let plays = |item| EffectShow { frames: None, particles: Some(EntryRef::Item(item)) };
        assert_eq!([stands(CREST, 0), stands(0x1A1E, 0), stands(0x1A6D, 0)], [CREST, 0x1A23, 0x1A65].map(plays));
        assert_eq!([EAGLE, FIREBALL].map(|item| flies(item, 0)), [EAGLE, FIREBALL].map(plays));
        for show in [stands(CREST, HUE_WITHOUT_CASE), stands(0x0A28, 0), stands(ARROW, 0), flies(ARROW, 0)] {
            assert!(show.frames.is_some() && show.particles.is_none(), "{show:?}");
        }

        // The package has records of mobiles too, numbered above all items.
        let records = package.tables.tileart().iter();
        let items: Vec<u16> = records.filter_map(|record| u16::try_from(record.tile_id).ok()).collect();
        let frames = |show: &dyn Fn(u16, u16) -> EffectShow, hue| {
            items.iter().filter(|&&item| show(item, hue).particles.is_none()).count()
        };
        let [standing, flying] = [&stands as &dyn Fn(u16, u16) -> EffectShow, &flies]
            .map(|show| [0, HUE_WITHOUT_CASE].map(|hue| frames(show, hue)));
        assert_eq!((items.len(), standing, flying), (319, [31, 54], [31, 54]));
        for hue in [0, HUE_WITHOUT_CASE.into()] {
            let only_repeats = |&item: &u16| {
                let entry = EntryRef::Item(item);
                package.draws(entry, hue, true, None) && package.only_repeats_flying_item(entry, hue)
            };
            let repeated: Vec<u16> = items.iter().copied().filter(only_repeats).collect();
            assert_eq!(repeated, [ARROW, BOLT, CUPIDS_ARROW], "hue {hue}");
        }
    }
}
