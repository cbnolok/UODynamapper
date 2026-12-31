//! The spells and what each shows when it is cast, `runtime_specs/effects/Spells.kdl`: no client file has such a
//! table, the servers choose the effects. The file is hand-written and read strictly (`uot_kdl::strict`): every error
//! names its line. It is read at startup; a user copy under the cache dir takes the bundled file's place
//! (`settings::runtime_specs`).

use std::collections::BTreeMap;
use std::time::Duration;

use bevy::prelude::Resource;
use color_eyre::eyre;
use uot_kdl::ast::Node;
use uot_kdl::span::LineSpan;
use uot_kdl::strict::{self, NodeSchema};

use super::effect_request::{EffectEnd, EffectRequest, hue_drawn};
use crate::settings::runtime_specs::SpecFiles;

/// The folder of the file under `runtime_specs`, and its name.
pub const SPELLS_SPECS_FOLDER: &str = "effects";
pub const SPELLS_FILE_NAME: &str = "Spells.kdl";
/// What the log calls the file.
const SPELLS_WHAT: &str = "the spells' effects";

const SPELL_NODE: &str = "spell";
const SCHOOL_PROPERTY: &str = "school";
const TARGET_PROPERTY: &str = "target";
const HANDS_NODE: &str = "hands";
const ON_NODE: &str = "on";
const AT_NODE: &str = "at";
const TO_NODE: &str = "to";
const BOLT_NODE: &str = "bolt";
const DURATION_PROPERTY: &str = "duration";
const PARTEFFECT_PROPERTY: &str = "parteffect";
const SPEED_PROPERTY: &str = "speed";
const EXPLODE_PARTEFFECT_PROPERTY: &str = "explode-parteffect";
const HUE_PROPERTY: &str = "hue";
const MODE_PROPERTY: &str = "mode";

const FIXED_PROPERTIES: &[&str] = &[DURATION_PROPERTY, PARTEFFECT_PROPERTY, HUE_PROPERTY, MODE_PROPERTY];
pub const SPELLS_SCHEMA: &[NodeSchema] = &[NodeSchema {
    name: SPELL_NODE,
    properties: &[SCHOOL_PROPERTY, TARGET_PROPERTY],
    children: &[
        NodeSchema::leaf(HANDS_NODE, &[]),
        NodeSchema::leaf(ON_NODE, FIXED_PROPERTIES),
        NodeSchema::leaf(AT_NODE, FIXED_PROPERTIES),
        NodeSchema::leaf(TO_NODE, &[SPEED_PROPERTY, EXPLODE_PARTEFFECT_PROPERTY, HUE_PROPERTY, MODE_PROPERTY]),
        NodeSchema::leaf(BOLT_NODE, &[]),
    ],
}];

/// The time from the casting hands to the rest of a spell. Ours: the hands are seen by then, and may go on after it.
pub const SPELL_CAST_DELAY: Duration = Duration::from_secs(1);

/// What a spell is cast on, where its steps play.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpellTarget {
    Caster,
    Mobile,
    Cell,
}

/// The names of the targets in the file.
const SPELL_TARGETS: [(&str, SpellTarget); 3] =
    [("caster", SpellTarget::Caster), ("mobile", SpellTarget::Mobile), ("cell", SpellTarget::Cell)];

/// One effect of a spell. The numbers are those of an [`EffectRequest`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpellStep {
    /// On the caster, while it casts.
    Hands { parteffect: u16 },
    /// On the target, following it.
    On(StepLook),
    /// Where the target stands.
    At(StepLook),
    /// Flies from the caster to the target, and explodes there when it names a particle effect for it. The hue is as in
    /// `StepLook`.
    To { effect: u16, speed: u8, explode_parteffect: Option<u16>, hue: u16, mode: u8 },
    /// A lightning on the target.
    Bolt,
}

/// An effect that does not fly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StepLook {
    pub effect: u16,
    pub duration: u8,
    pub parteffect: u16,
    /// The one drawn (`hue_drawn`), 0 for none.
    pub hue: u16,
    pub mode: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spell {
    /// The client's number of it.
    pub id: u16,
    pub name: String,
    pub school: String,
    pub target: SpellTarget,
    pub steps: Vec<SpellStep>,
}

/// The spells in the file's order.
#[derive(Resource, Clone, Debug, Default, PartialEq, Eq)]
pub struct Spells(pub Vec<Spell>);

impl Spells {
    /// Reads the file at startup: the bundled file is required, a missing or invalid one stops the app; a user copy
    /// that does not read leaves it in force, with a warning.
    pub fn load() -> Self {
        let loaded = SpecFiles::of(SPELLS_SPECS_FOLDER, SPELLS_FILE_NAME)
            .load(Self::decode)
            .unwrap_or_else(|error| crate::settings::exit_on_startup_config_error(&error));
        loaded.report(SPELLS_WHAT);
        loaded.value
    }

    pub fn decode(source_name: &str, text: &str) -> eyre::Result<Self> {
        let document = uot_kdl::parse_ast_line_span(source_name, text)
            .map_err(|error| strict::in_file(source_name, strict::describe_error(text, &error)))?;
        let decode_spells = || {
            strict::check_document(&document, SPELLS_SCHEMA)?;
            let mut lines = BTreeMap::new();
            let mut spells = Vec::with_capacity(document.nodes.len());
            for node in &document.nodes {
                let spell = decode_spell(node)?;
                let span = node.node_name.span();
                if let Some(earlier) = lines.insert(spell.id, span.0.line + 1) {
                    return Err(strict::error_at(span,
                        format!("spell {} is listed already, on line {earlier}", spell.id)));
                }
                spells.push(spell);
            }
            Ok(Self(spells))
        };
        decode_spells().map_err(|error| strict::in_file(source_name, error))
    }

    pub fn get(&self, id: u16) -> Option<&Spell> {
        self.0.iter().find(|spell| spell.id == id)
    }
}

fn decode_spell(node: &Node<LineSpan>) -> eyre::Result<Spell> {
    let [id, name] = strict::arguments(node)?;
    let target_value = strict::required_property(node, TARGET_PROPERTY)?;
    let target_name = strict::value_string(target_value, TARGET_PROPERTY)?;
    let target = SPELL_TARGETS.iter().find(|(name, _)| *name == target_name).map(|(_, target)| *target);
    Ok(Spell {
        id: strict::value_u16(id, "the spell's id")?,
        name: strict::value_string(name, "the spell's name")?,
        school: strict::value_string(strict::required_property(node, SCHOOL_PROPERTY)?, SCHOOL_PROPERTY)?,
        target: target.ok_or_else(|| {
            let names = SPELL_TARGETS.map(|(name, _)| name).join(", ");
            strict::error_at(target_value.literal.span(),
                format!("{TARGET_PROPERTY}: \"{target_name}\" is not one of {names}"))
        })?,
        steps: node.children().map(|step| decode_step(step)).collect::<eyre::Result<_>>()?,
    })
}

/// `node` is one of the children in [`SPELLS_SCHEMA`].
fn decode_step(node: &Node<LineSpan>) -> eyre::Result<SpellStep> {
    // The number a property gives, and 0 when it is left out.
    let u8_or_0 = |name| strict::property(node, name).map_or(Ok(0), |value| strict::value_u8(value, name));
    let u16_or_0 = |name| strict::property(node, name).map_or(Ok(0), |value| strict::value_u16(value, name));
    let hue = || eyre::Ok(hue_drawn(u16_or_0(HUE_PROPERTY)?));
    let first_number = |what| {
        let [number] = strict::arguments(node)?;
        strict::value_u16(number, what)
    };
    let look = || {
        eyre::Ok(StepLook {
            effect: first_number("the effect")?,
            duration: u8_or_0(DURATION_PROPERTY)?,
            parteffect: u16_or_0(PARTEFFECT_PROPERTY)?,
            hue: hue()?,
            mode: u8_or_0(MODE_PROPERTY)?,
        })
    };
    let name: &str = &node.node_name;
    Ok(match name {
        HANDS_NODE => SpellStep::Hands { parteffect: first_number("the particle effect")? },
        ON_NODE => SpellStep::On(look()?),
        AT_NODE => SpellStep::At(look()?),
        TO_NODE => SpellStep::To {
            effect: first_number("the effect")?,
            speed: strict::value_u8(strict::required_property(node, SPEED_PROPERTY)?, SPEED_PROPERTY)?,
            explode_parteffect: strict::property(node, EXPLODE_PARTEFFECT_PROPERTY)
                .map(|value| strict::value_u16(value, EXPLODE_PARTEFFECT_PROPERTY))
                .transpose()?,
            hue: hue()?,
            mode: u8_or_0(MODE_PROPERTY)?,
        },
        BOLT_NODE => {
            let [] = strict::arguments(node)?;
            SpellStep::Bolt
        }
        _ => unreachable!("`{name}` is not in the schema"),
    })
}

/// The steps of `spell` as requests, each with the time it waits: the hands play at once, the rest follows them after
/// [`SPELL_CAST_DELAY`], or at once when there are none. A spell on the caster takes no notice of `target`.
pub fn spell_requests(
    spell: &Spell,
    map_id: u8,
    caster: EffectEnd,
    target: EffectEnd,
) -> Vec<(Duration, EffectRequest)> {
    let target = if spell.target == SpellTarget::Caster { caster } else { target };
    let has_hands = spell.steps.iter().any(|step| matches!(step, SpellStep::Hands { .. }));
    let delay = if has_hands { SPELL_CAST_DELAY } else { Duration::ZERO };
    let fixed = |look: StepLook, end| EffectRequest {
        duration: look.duration,
        parteffect: look.parteffect,
        hue: look.hue,
        render_mode: look.mode,
        ..EffectRequest::fixed(map_id, look.effect, end)
    };
    spell.steps.iter().map(|step| match *step {
        SpellStep::Hands { parteffect } => {
            (Duration::ZERO, EffectRequest { parteffect, ..EffectRequest::fixed(map_id, 0, caster) })
        }
        SpellStep::On(look) => (delay, fixed(look, target)),
        SpellStep::At(look) => (delay, fixed(look, EffectEnd { object: None, ..target })),
        SpellStep::To { effect, speed, explode_parteffect, hue, mode } => (delay, EffectRequest {
            explodes: explode_parteffect.is_some(),
            explode_parteffect: explode_parteffect.unwrap_or(0),
            hue,
            render_mode: mode,
            ..EffectRequest::moving(map_id, effect, speed, caster, target)
        }),
        SpellStep::Bolt => (delay, EffectRequest::lightning(map_id, target)),
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::effect_request::{
        EffectDisplay, EffectFrameArt, EffectKind, EffectObject, EffectStyle, EntryRef, resolve_request,
    };
    use crate::render::statics::static_source::CLASSIC_STATIC_ART_ID_OFFSET;
    use effect_player::flatten::{EffectBox, FlatFrame};
    use effect_player::resolve::{EffectPart, ResolveContext, resolve};
    use effect_player::textures::TextureLayers;
    use effect_player::variant::{OneShot, PreparedVariant};
    use udd_assets::EffectsEcPackage;
    use udd_assets::tex_art_cc::TexArtCcPackage;
    use udd_assets::tilemeta::TileMetaPackage;

    const FILE: &str = "Spells.kdl";
    const BUNDLED: &str = include_str!("../../assets/runtime_specs/effects/Spells.kdl");

    const MAP: u8 = 1;
    const CASTER: EffectEnd = EffectEnd { object: Some(EffectObject::Player), x: 1420, y: 1690, z: 0 };
    const CELL: EffectEnd = EffectEnd { object: None, x: 1426, y: 1690, z: 0 };
    const PARTICLES: EffectStyle = EffectStyle::new(true, EffectDisplay::Particles, EffectFrameArt::Enhanced);

    fn decode(text: &str) -> Spells {
        Spells::decode(FILE, text).unwrap_or_else(|error| panic!("{error:#}"))
    }

    /// The requests of the only spell of `text`, cast by the player on a cell.
    fn requests(text: &str) -> Vec<(Duration, EffectRequest)> {
        spell_requests(&decode(text).0[0], MAP, CASTER, CELL)
    }

    /// The error starts with the file and the line, and says what is wrong.
    fn assert_error(text: &str, line: usize, needle: &str) {
        let error = format!("{:#}", Spells::decode(FILE, text).expect_err("the file should not read"));
        assert!(error.starts_with(&format!("{FILE}: line {line}, column ")), "{error}");
        assert!(error.contains(needle), "{error}");
    }

    #[test]
    fn a_spell_reads_with_its_steps() {
        let spells = decode("spell 18 \"Fireball\" school=\"Magery\" target=\"mobile\" {\n    hands 9041\n    \
            to 0x36D4 speed=7 explode-parteffect=4019 hue=32 mode=3\n    \
            at 0x3709 duration=30 parteffect=5052\n    bolt\n}\n");
        let look = StepLook { effect: 0x3709, duration: 30, parteffect: 5052, hue: 0, mode: 0 };
        assert_eq!(spells.0, [Spell {
            id: 18,
            name: "Fireball".to_owned(),
            school: "Magery".to_owned(),
            target: SpellTarget::Mobile,
            steps: vec![
                SpellStep::Hands { parteffect: 9041 },
                SpellStep::To { effect: 0x36D4, speed: 7, explode_parteffect: Some(4019), hue: 33, mode: 3 },
                SpellStep::At(look),
                SpellStep::Bolt,
            ],
        }]);
        assert_eq!(spells.get(18), spells.0.first());
        assert_eq!(spells.get(19), None);
    }

    #[test]
    fn the_hands_play_first_and_the_rest_after_them() {
        let steps = requests("spell 1 \"A\" school=\"S\" target=\"mobile\" { hands 9041; to 5 speed=7; bolt; }");
        let hands = EffectRequest { parteffect: 9041, ..EffectRequest::fixed(MAP, 0, CASTER) };
        assert_eq!(steps, [
            (Duration::ZERO, hands),
            (SPELL_CAST_DELAY, EffectRequest::moving(MAP, 5, 7, CASTER, CELL)),
            (SPELL_CAST_DELAY, EffectRequest::lightning(MAP, CELL)),
        ]);
        let steps = requests("spell 1 \"A\" school=\"S\" target=\"mobile\" { to 5 speed=7 explode-parteffect=9; }");
        let explodes = EffectRequest {
            explodes: true,
            explode_parteffect: 9,
            ..EffectRequest::moving(MAP, 5, 7, CASTER, CELL)
        };
        assert_eq!(steps, [(Duration::ZERO, explodes)]);
    }

    #[test]
    fn steps_play_on_the_target_or_at_its_cell() {
        let steps = requests("spell 1 \"A\" school=\"S\" target=\"caster\" { on 5 duration=9 hue=2; at 5 mode=3; }");
        let on = EffectRequest { duration: 9, hue: 3, ..EffectRequest::fixed(MAP, 5, CASTER) };
        let feet = EffectEnd { object: None, ..CASTER };
        let at = EffectRequest { render_mode: 3, ..EffectRequest::fixed(MAP, 5, feet) };
        assert_eq!(steps.iter().map(|(_, request)| *request).collect::<Vec<_>>(), [on, at]);
    }

    #[test]
    fn every_spell_reads() {
        let spells = decode(BUNDLED);
        for (school, ids) in [("Magery", 1..=64), ("Necromancy", 101..=117), ("Chivalry", 201..=210)] {
            let listed = spells.0.iter().filter(|spell| spell.school == school).map(|spell| spell.id);
            assert_eq!(listed.collect::<Vec<_>>(), ids.collect::<Vec<_>>(), "{school}");
        }
        for spell in &spells.0 {
            assert!(!spell_requests(spell, MAP, CASTER, CELL).is_empty(), "{}", spell.name);
        }
    }

    /// The size `parts` get in their first seconds, the larger of width and height in effect units. Those of a request
    /// that flies move, as some particles draw nothing at rest.
    fn drawn_size(effects: &EffectsEcPackage, parts: &[EffectPart], flies: bool) -> f32 {
        const STEP_MS: u32 = 25;
        const STEPS: u32 = 80;
        let way_per_step = if flies { 0.25 } else { 0.0 };
        let (no_textures, mut flat) = (TextureLayers::default(), FlatFrame::default());
        let mut size = 0.0_f32;
        for part in parts {
            let mut effect = OneShot::start(&PreparedVariant::load(effects, part.variant).unwrap(), 0, None);
            for step in 1..=STEPS {
                effect.step(STEP_MS, [way_per_step * step as f32, 0.0]);
                flat.clear();
                if let Some(span) = effect.flatten(&no_textures, &mut flat) {
                    let EffectBox { min, max } = span.bounds;
                    size = size.max(max[0] - min[0]).max(max[1] - min[1]);
                }
            }
        }
        size
    }

    /// Against the packages: every effect a row names is in the package, can be seen and ends, and every item has a
    /// Classic picture or particles.
    #[test]
    #[ignore = "requires current canonical packages in UDD_PACKAGE_DIR"]
    fn every_spell_is_in_the_packages() {
        /// About 31 screen pixels, the length of a cell's edge. The letters over a sleeper are just larger. The package
        /// has smaller entries, such as 4043 and 9971, which nobody sees on a mobile.
        const MIN_SEEN_SIZE: f32 = 1.0;
        let root = std::path::PathBuf::from(std::env::var_os("UDD_PACKAGE_DIR")
            .expect("set UDD_PACKAGE_DIR to the matching current package directory"));
        let effects = EffectsEcPackage::load(root.join("effects_ec.uddp")).unwrap();
        let tilemeta = TileMetaPackage::load(root.join("tilemeta.uddp")).unwrap();
        let art = TexArtCcPackage::load(root.join("tex_art_cc.uddp")).unwrap();
        let animations = tilemeta.item_animations();
        let has_picture = |item: u32| {
            let still = [item];
            let animation = animations.classic_animation(item);
            let frames = animation.map_or(&still[..], |record| animations.classic_frames(record));
            frames.iter().all(|&frame| art.present_slot(CLASSIC_STATIC_ART_ID_OFFSET + frame).is_some())
        };

        let mut wrong = Vec::new();
        for spell in &decode(BUNDLED).0 {
            for (_, request) in spell_requests(spell, MAP, CASTER, CELL) {
                let explosion = request.after_flight(PARTICLES);
                for request in std::iter::once(request).chain(explosion) {
                    let particles = resolve_request(&request, PARTICLES, Some(&effects)).particles;
                    let roots = match particles {
                        Some(EntryRef::Collection(id)) => effects.collection_roots(id),
                        Some(EntryRef::Item(item)) => effects.tileart_roots(item.into()),
                        None => None,
                    };
                    let parts = resolve(&effects, roots.unwrap_or_default(), &ResolveContext::default());
                    let mut check = |right: bool, what: &str| if !right {
                        wrong.push(format!("spell {} {}: {what}: {request:?}", spell.id, spell.name));
                    };
                    let is_collection = matches!(particles, Some(EntryRef::Collection(_)));
                    let names_effect = request.parteffect != 0 || request.kind == EffectKind::Lightning;
                    check(is_collection == names_effect, "its effect is missing");
                    let flies = request.kind == EffectKind::Moving;
                    check(particles.is_none() || drawn_size(&effects, &parts, flies) >= MIN_SEEN_SIZE,
                        "its effect cannot be seen");
                    check(!is_collection || request.duration != 0 || !parts.iter().any(|part| part.variant.looping),
                        "its effect never ends");
                    let item = u32::from(request.effect);
                    check(item == 0 || has_picture(item) || effects.tileart_roots(item).is_some(),
                        "its item has neither a picture nor particles");
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn errors_name_the_line() {
        let spell = |steps: &str| format!("spell 1 \"A\" school=\"S\" target=\"cell\" {{\n{steps}\n}}\n");
        assert_error("light 1\n", 1, "unknown node `light` at the top level: expected `spell`");
        assert_error("spell 1 school=\"S\" target=\"cell\"\n", 1, "`spell` takes 2 arguments, found 1");
        assert_error("spell 1 \"A\" target=\"cell\"\n", 1, "`spell`: missing school=");
        assert_error("spell 1 \"A\" school=\"S\"\n", 1, "`spell`: missing target=");
        assert_error("spell 1 \"A\" school=\"S\" target=\"foe\"\n", 1, "\"foe\" is not one of caster, mobile, cell");
        assert_error(&spell("fly 5"), 2, "unknown node `fly` in `spell`");
        assert_error(&spell("on 5 speed=1"), 2, "unknown property `speed` of `on`");
        assert_error(&spell("bolt\nto 5"), 3, "`to`: missing speed=");
        assert_error(&spell("on 5 duration=256"), 2, "duration: not a u8");
        assert_error(&spell("on 70000"), 2, "the effect: not a u16");
        assert_error(&spell("on 5 effect=5030"), 2, "unknown property `effect` of `on`");
        assert_error(&spell("bolt 5"), 2, "`bolt` takes 0 arguments, found 1");
        assert_error(&(spell("bolt") + &spell("bolt")), 4, "spell 1 is listed already, on line 1");
    }
}
