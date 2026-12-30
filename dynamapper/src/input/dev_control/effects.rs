//! The control channel's requested effects (`render::effects::requests`): `play_effect`, `cast_spell` and
//! `clear_effects`. The numbers of `play_effect` are those of the packets 0x70, 0xC0 and 0xC7
//! (`world::effect_request`).

use std::time::Duration;

use bevy::{ecs::system::SystemParam, prelude::*};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::prelude::*;
use crate::render::effects::load::{EffectAssetsState, effect_style};
use crate::render::effects::requests::{ActiveEffects, EffectHandle, PlayOptions};
use crate::render::statics::static_source::StaticArtSourceState;
use crate::world::effect_request::{EffectEnd, EffectObject, EffectRequest, EffectShow, resolve_request};
use crate::world::maps::WorldGeoData;
use crate::world::placed::{PlacedKind, PlacedObjects};
use crate::world::spells::{Spells, spell_requests};
use crate::world::teleport::check_cell;

/// The oldest age an effect can be held at: it is run there within one frame.
const MAX_HOLD_SECS: f32 = 60.0;
/// The bits of a packet's explode byte.
const EXPLODES_BIT: u8 = 1;
const RETURNS_BIT: u8 = 2;

/// `play_effect`: the fields of a request. A flight goes from `source` to `target`, every other effect plays at
/// `target` and has no `source`. With `hold_secs` it is shown at that age, still, until it is cleared.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PlayEffect {
    kind: Kind,
    source: Option<End>,
    target: End,
    #[serde(default)]
    item: u16,
    #[serde(default)]
    speed: u8,
    #[serde(default)]
    duration: u8,
    #[serde(default)]
    fixed_direction: bool,
    #[serde(default)]
    explode: u8,
    #[serde(default)]
    hue: u16,
    #[serde(default)]
    render_mode: u8,
    #[serde(default)]
    effect: u16,
    #[serde(default)]
    explode_effect: u16,
    hold_secs: Option<f32>,
}

/// `cast_spell`: a spell of the table (`world::spells`) by its id. The player casts it without a `source`, and at
/// the caster without a `target`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CastSpell {
    spell: u16,
    source: Option<End>,
    target: Option<End>,
    hold_secs: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Moving,
    Lightning,
    /// At a cell; at the present one of an object.
    At,
    /// On an object, which it follows.
    On,
}

/// An end of an effect: `"player"`, a placed mobile or a cell of the player's map.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(untagged, expecting = "an end is \"player\", {\"id\"} of a placed mobile or {\"x\", \"y\", \"z\"}")]
enum End {
    Player(PlayerWord),
    Placed(PlacedEnd),
    Cell(CellEnd),
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum PlayerWord {
    Player,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlacedEnd {
    id: u64,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CellEnd {
    x: u16,
    y: u16,
    z: i16,
}

/// Where the ends of the commands are looked up.
pub(super) struct EffectPlaces<'a> {
    pub player: UOVec4,
    pub world: &'a WorldGeoData,
    pub placed: &'a PlacedObjects,
}

impl EffectPlaces<'_> {
    fn end(&self, end: End) -> Result<EffectEnd, String> {
        let UOVec4 { x, y, z, m: map_id } = self.player;
        match end {
            End::Player(PlayerWord::Player) => Ok(EffectEnd { object: Some(EffectObject::Player), x, y, z }),
            End::Placed(PlacedEnd { id }) => {
                let placed_id = super::placed::placed_id(id)?;
                let object = self.placed.get(placed_id)
                    .filter(|object| object.map_id == map_id && matches!(object.kind, PlacedKind::Mobile { .. }))
                    .ok_or_else(|| format!("{id} is no mobile placed on map {map_id}"))?;
                let (x, y, z) = (object.x, object.y, object.z);
                Ok(EffectEnd { object: Some(EffectObject::Placed(placed_id)), x, y, z })
            }
            End::Cell(CellEnd { x, y, z }) => {
                check_cell(UOVec4::new(x, y, z, map_id), self.world)?;
                Ok(EffectEnd { object: None, x, y, z })
            }
        }
    }
}

impl PlayEffect {
    fn request(&self, places: &EffectPlaces) -> Result<EffectRequest, String> {
        let map_id = places.player.m;
        let target = places.end(self.target)?;
        let base = match (self.kind, self.source) {
            (Kind::Moving, Some(source)) => {
                EffectRequest::moving(map_id, self.item, self.speed, places.end(source)?, target)
            }
            (Kind::Moving, None) => return Err("a moving effect needs a source".into()),
            (_, Some(_)) => return Err("only a moving effect has a source".into()),
            (Kind::Lightning, None) => EffectRequest { item: self.item, ..EffectRequest::lightning(map_id, target) },
            (Kind::At, None) => EffectRequest::fixed(map_id, self.item, EffectEnd { object: None, ..target }),
            (Kind::On, None) if target.object.is_none() => {
                return Err("an effect of the kind \"on\" needs an object as its target".into());
            }
            (Kind::On, None) => EffectRequest::fixed(map_id, self.item, target),
        };
        if self.explode & !(EXPLODES_BIT | RETURNS_BIT) != 0 {
            return Err(format!("explode {} is not 0 to 3", self.explode));
        }
        Ok(EffectRequest {
            duration: self.duration,
            fixed_direction: self.fixed_direction,
            explodes: self.explode & EXPLODES_BIT != 0,
            returns: self.explode & RETURNS_BIT != 0,
            hue: self.hue,
            render_mode: self.render_mode,
            effect: self.effect,
            explode_effect: self.explode_effect,
            ..base
        })
    }
}

fn hold(secs: Option<f32>) -> Result<Option<Duration>, String> {
    match secs {
        Some(secs) if !(0.0..=MAX_HOLD_SECS).contains(&secs) => {
            Err(format!("hold_secs {secs} is outside 0..={MAX_HOLD_SECS}"))
        }
        // An `f32` of 0.35 is a little less, which would show what comes before the age asked for.
        secs => Ok(secs.map(|secs| Duration::from_millis((f64::from(secs) * 1000.0).round() as u64))),
    }
}

#[derive(SystemParam)]
pub(super) struct ControlEffects<'w> {
    active: ResMut<'w, ActiveEffects>,
    spells: Res<'w, Spells>,
    assets: Res<'w, EffectAssetsState>,
    source_state: Res<'w, StaticArtSourceState>,
}

impl ControlEffects<'_> {
    /// The reply gives the effect's `id`, and a `note` when what it asks for is not drawn, or not all of it.
    pub(super) fn play(
        &mut self,
        command: &PlayEffect,
        places: &EffectPlaces,
        settings: Option<&Settings>,
    ) -> Result<Value, String> {
        let request = command.request(places)?;
        let options = PlayOptions { hold: hold(command.hold_secs)?, ..default() };
        let EffectHandle(id) = self.active.play(request, options);
        let mut reply = json!({"ok": true, "id": id});
        if let Some(note) = settings.and_then(|settings| self.note(&request, settings)) {
            reply["note"] = note.into();
        }
        Ok(reply)
    }

    /// The reply gives the spell's `name` and the `ids` of its effects.
    pub(super) fn cast(&mut self, command: &CastSpell, places: &EffectPlaces) -> Result<Value, String> {
        let spell = self.spells.get(command.spell).ok_or_else(|| format!("no spell {}", command.spell))?;
        let source = places.end(command.source.unwrap_or(End::Player(PlayerWord::Player)))?;
        let target = command.target.map_or(Ok(source), |target| places.end(target))?;
        let hold = hold(command.hold_secs)?;
        let ids: Vec<u64> = spell_requests(spell, places.player.m, source, target).into_iter()
            .map(|(delay, request)| self.active.play(request, PlayOptions { hold, delay }).0)
            .collect();
        Ok(json!({"ok": true, "name": spell.name, "ids": ids}))
    }

    /// Takes away the effect `id`, or all of them; the reply says how many were still there.
    pub(super) fn clear(&mut self, id: Option<u64>) -> Value {
        let removed = match id {
            Some(id) => usize::from(self.active.remove(EffectHandle(id))),
            None => self.active.clear(),
        };
        json!({"ok": true, "removed": removed})
    }

    /// What is missing of `request` as the world is drawn now; nothing while the package that says so still loads.
    fn note(&self, request: &EffectRequest, settings: &Settings) -> Option<&'static str> {
        let style = effect_style(settings, &self.source_state)?;
        let package = match &*self.assets {
            EffectAssetsState::Ready(assets) => Some(&*assets.package),
            EffectAssetsState::Missing => None,
            _ if request.may_show_particles(style) => return None,
            _ => None,
        };
        match resolve_request(request, style, package) {
            EffectShow::Nothing => Some("it shows nothing in this style"),
            EffectShow::Shown { frames: Some(_), particles: Some(_) } => {
                Some("its particles play alone, without the frames of the item")
            }
            EffectShow::Shown { .. } | EffectShow::LightningGumps => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::placed::{control_object, tests::store};
    use super::*;
    use crate::input::dev_control::ControlCommand;
    use crate::world::effect_request::{EFFECT_TICK, EffectKind};
    use crate::world::maps::MapPlaneMetadata;
    use crate::world::placed::{ClipSecs, PlacedId};

    const MAP: u8 = 0;
    const PLAYER: UOVec4 = UOVec4::new(1410, 1690, 5, MAP);

    /// A mobile and an item on the player's map.
    fn placed() -> (PlacedObjects, [PlacedId; 2]) {
        let mobile = PlacedKind::Mobile { body: 9, facing: 0, mount: 0, clip_secs: ClipSecs::default() };
        let mut placed = store();
        let ids = [mobile, PlacedKind::Item { graphic: 3821 }]
            .map(|kind| placed.place(control_object(kind, (1420, 1691, 7, MAP), 0, 0)).unwrap());
        (placed, ids)
    }

    fn request(command: Value, placed: &PlacedObjects) -> Result<EffectRequest, String> {
        let command: PlayEffect = serde_json::from_value(command).map_err(|error| error.to_string())?;
        hold(command.hold_secs)?;
        let mut world = WorldGeoData::default();
        world.maps.insert(MAP.into(), MapPlaneMetadata { id: MAP.into(), width: 7168, height: 4096 });
        command.request(&EffectPlaces { player: PLAYER, world: &world, placed })
    }

    #[test]
    fn the_commands_are_typed_and_refuse_unknown_fields() {
        let read = |command| serde_json::from_value::<ControlCommand>(command);
        let play = read(json!({"command": "play_effect", "kind": "at", "target": "player", "hold_secs": 0.5}));
        assert!(matches!(play, Ok(ControlCommand::PlayEffect(PlayEffect { hold_secs: Some(0.5), .. }))));
        let cast = read(json!({"command": "cast_spell", "spell": 18, "target": {"id": 7}}));
        assert!(matches!(cast, Ok(ControlCommand::CastSpell(CastSpell { spell: 18, source: None, .. }))));
        assert!(matches!(read(json!({"command": "clear_effects"})), Ok(ControlCommand::ClearEffects { id: None })));
        for command in [
            json!({"command": "play_effect", "kind": "at", "target": "player", "hold": 0.5}),
            json!({"command": "cast_spell", "spell": 18, "effect": 4019}),
            json!({"command": "cast_spell"}),
            json!({"command": "clear_effects", "all": true}),
        ] {
            assert!(read(command.clone()).is_err(), "{command}");
        }
    }

    #[test]
    fn the_ends_are_the_player_a_placed_mobile_or_a_cell() {
        let (placed, [mobile, ..]) = placed();
        let player = EffectEnd { object: Some(EffectObject::Player), x: 1410, y: 1690, z: 5 };
        let on_player = request(json!({"kind": "on", "item": 14089, "duration": 30, "target": "player"}), &placed);
        assert_eq!(on_player, Ok(EffectRequest { duration: 30, ..EffectRequest::fixed(MAP, 14089, player) }));
        let at_player = request(json!({"kind": "at", "effect": 5005, "target": "player"}), &placed).unwrap();
        assert_eq!((at_player.kind, at_player.source.object), (EffectKind::AtCell, None));

        let flight = request(json!({"kind": "moving", "item": 14036, "speed": 7, "explode": 3, "explode_effect": 4019,
            "source": {"x": 1420, "y": 1690, "z": -3}, "target": {"id": mobile.get()}}), &placed);
        let from = EffectEnd { object: None, x: 1420, y: 1690, z: -3 };
        let to = EffectEnd { object: Some(EffectObject::Placed(mobile)), x: 1420, y: 1691, z: 7 };
        let expected = EffectRequest::moving(MAP, 14036, 7, from, to);
        assert_eq!(flight, Ok(EffectRequest { explodes: true, returns: true, explode_effect: 4019, ..expected }));
        let lightning = request(json!({"kind": "lightning", "target": {"id": mobile.get()}}), &placed);
        assert_eq!(lightning, Ok(EffectRequest::lightning(MAP, to)));
    }

    #[test]
    fn an_age_in_decimals_is_that_age() {
        for tick in 0..=100 {
            let secs: f32 = format!("{:.2}", f64::from(tick) * 0.05).parse().unwrap();
            assert_eq!(hold(Some(secs)), Ok(Some(EFFECT_TICK * tick)), "{secs}");
        }
        assert_eq!(hold(None), Ok(None));
    }

    #[test]
    fn what_cannot_be_played_is_refused() {
        let (placed, [mobile, item]) = placed();
        for command in [
            json!({"kind": "on", "target": {"x": 1420, "y": 1690, "z": 0}}),
            json!({"kind": "on", "target": {"id": item.get()}}),
            json!({"kind": "on", "target": {"id": 0}}),
            json!({"kind": "on", "target": "caster"}),
            json!({"kind": "on", "target": "player", "source": "player"}),
            json!({"kind": "on"}),
            json!({"kind": "at", "target": {"x": 7168, "y": 1690, "z": 0}}),
            json!({"kind": "at", "target": {"x": 1420, "y": 1690}}),
            json!({"kind": "at", "target": "player", "item": 70000}),
            json!({"kind": "at", "target": "player", "looping": true}),
            json!({"kind": "at", "target": "player", "hold_secs": -0.1}),
            json!({"kind": "at", "target": "player", "hold_secs": 61.0}),
            json!({"kind": "moving", "target": "player"}),
            json!({"kind": "moving", "source": "player", "target": "player", "explode": 4}),
            json!({"kind": "falling", "target": "player"}),
        ] {
            assert!(request(command.clone(), &placed).is_err(), "{command}");
        }
        let elsewhere = UOVec4 { m: MAP + 1, ..PLAYER };
        let places = EffectPlaces { player: elsewhere, world: &WorldGeoData::default(), placed: &placed };
        assert!(places.end(End::Placed(PlacedEnd { id: mobile.get() })).is_err());
    }
}
