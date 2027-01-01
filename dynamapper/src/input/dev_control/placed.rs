//! The control channel's placed objects (`world::placed`): `place_item`, `place_multi`, `spawn_mobile`,
//! `place_light`, `place_effect`, `move`, `remove`, `clear_mobiles` and `clear_placed`, and the scene folder
//! (`world::scene_folder`): `load_scene` and `unload_scene`. They go through the store's API that every source
//! shares, so they are checked as a scene file's objects are, with the same messages.

use std::path::Path;

use bevy::{ecs::system::SystemParam, prelude::*};
use serde::Deserialize;
use serde_json::{Value, json};
use crate::world::placed::{EffectInterval, ObjectFlags, PlacedCounts, PlacedEffect, PlacedError, PlacedFlight,
    PlacedId, PlacedKind, PlacedObject, PlacedObjects, PlacedObjectsRes, PlacedSource};
use crate::world::scene_folder::SceneFolderRes;
use crate::world::statics::StaticsStoreRes;

/// `place_effect`: an effect at the cell `x`, `y` and `z`, the animated item `effect` or the particle effect
/// `parteffect` or both, hued `hue` (the hue drawn, 0 for none), for `duration` ticks (0 for none given), its frames
/// blended as `render_mode` says. It starts every `every` seconds, or without it when it is over. With `flight` its
/// item flies from the cell.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PlaceEffect {
    x: u16,
    y: u16,
    z: i16,
    #[serde(default)]
    effect: u16,
    #[serde(default)]
    parteffect: u16,
    #[serde(default)]
    hue: u16,
    #[serde(default)]
    duration: u8,
    #[serde(default)]
    render_mode: u8,
    every: Option<f32>,
    flight: Option<PlaceFlight>,
    pub(super) map: Option<u8>,
}

/// The way of a `place_effect` that flies: the cell and z it ends at, and the `speed` of the packets. With
/// `explode_parteffect` an explosion follows, with this particle effect (0 for the explosion's own).
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlaceFlight {
    x: u16,
    y: u16,
    z: i16,
    speed: u8,
    explode_parteffect: Option<u16>,
}

impl PlaceEffect {
    /// The object to place on the map `map`.
    pub(super) fn object(&self, map: u8) -> PlacedObject {
        let flight = self.flight.map(|PlaceFlight { x, y, z, speed, explode_parteffect }| PlacedFlight {
            to: [i32::from(x) - i32::from(self.x), i32::from(y) - i32::from(self.y), i32::from(z) - i32::from(self.z)],
            speed,
            explode_parteffect,
        });
        let effect = PlacedEffect {
            effect: self.effect,
            parteffect: self.parteffect,
            duration: self.duration,
            render_mode: self.render_mode,
            every: self.every.map(EffectInterval::new),
            flight,
        };
        control_object(PlacedKind::Effect(effect), (self.x, self.y, self.z, map), self.hue, 0)
    }
}

#[derive(SystemParam)]
pub(super) struct ControlPlaced<'w> {
    placed: ResMut<'w, PlacedObjectsRes>,
    scene: ResMut<'w, SceneFolderRes>,
    statics: Option<Res<'w, StaticsStoreRes>>,
}

impl ControlPlaced<'_> {
    pub(super) fn objects(&mut self) -> &mut PlacedObjects {
        &mut self.placed.0
    }

    /// `status.placed`: how many objects are placed, in all and of each kind, and the store's revision, which a change
    /// moves on.
    pub(super) fn status(&self) -> Value {
        placed_status(&self.placed.0)
    }

    /// `status.scene`: the folder loaded, the errors of its map files, and each map file with its objects and base
    /// or its error, as `load_scene` replies; a save that changes only a base shows here.
    pub(super) fn scene_status(&self) -> Value {
        json!({"folder": self.scene.folder().map(|folder| folder.display().to_string()), "errors": self.scene.errors(),
            "maps": scene_maps(&self.scene)})
    }

    /// Loads the scene folder `folder` at once, in place of the one loaded.
    pub(super) fn load_scene(&mut self, folder: &Path) -> Result<Value, String> {
        let Self { placed, scene, statics } = self;
        load_scene(scene, &mut placed.0, statics.as_deref(), folder)
    }

    /// Unloads the scene folder.
    pub(super) fn unload_scene(&mut self) -> Value {
        let Self { placed, scene, statics } = self;
        scene.unload(&mut placed.0, statics.as_deref());
        json!({"ok": true})
    }
}

/// `status.placed` of `placed`.
fn placed_status(placed: &PlacedObjects) -> Value {
    let PlacedCounts { items, multis, mobiles, lights, effects } = placed.counts();
    json!({"objects": placed.len(), "items": items, "multis": multis, "mobiles": mobiles, "lights": lights,
        "effects": effects, "revision": placed.revision()})
}

/// Loads the scene folder `folder`; the reply gives each map file of it, with its objects and base, or its error.
fn load_scene(scene: &mut SceneFolderRes, placed: &mut PlacedObjects, statics: Option<&StaticsStoreRes>, folder: &Path)
    -> Result<Value, String> {
    scene.load(folder, placed, statics)?;
    Ok(json!({"ok": true, "maps": scene_maps(scene)}))
}

/// Each map file of the scene folder loaded, with its objects and base, or its error.
fn scene_maps(scene: &SceneFolderRes) -> Vec<Value> {
    let maps = scene.maps().iter().enumerate().filter(|(_, map)| map.present()).map(|(map_id, map)| match map.error() {
        Some(error) => json!({"map": map_id, "error": error}),
        None => json!({"map": map_id, "objects": map.objects(), "base": map.base().name()}),
    });
    maps.collect()
}

/// The object of the kind `kind` the control channel places at `x`, `y`, `z` of the map `map`, hued `hue`, with the
/// protocol's `flags` byte: an item (`place_item`), a multi (`place_multi`, flags 0), a mobile (`spawn_mobile`,
/// flags 0), a light (`place_light`, flags 0) or an effect (`place_effect`, flags 0).
pub(super) fn control_object(kind: PlacedKind, (x, y, z, map): (u16, u16, i16, u8), hue: u16, flags: u8)
    -> PlacedObject {
    PlacedObject { source: PlacedSource::Control, map_id: map, x, y, z, hue, flags: ObjectFlags(flags), kind }
}

/// Places `object`, of any kind; the reply gives its id.
pub(super) fn place(placed: &mut PlacedObjects, object: PlacedObject) -> Result<Value, String> {
    let id = placed.place(object).map_err(|error| error.to_string())?;
    Ok(json!({"ok": true, "id": id.get()}))
}

/// Moves the object `id`, of any kind and source, to `x`, `y`, `z` of the map `map`, its own when `None`: it goes on
/// top of its cell's equals, even where it was.
pub(super) fn move_object(placed: &mut PlacedObjects, id: u64, (x, y, z, map): (u16, u16, i16, Option<u8>))
    -> Result<Value, String> {
    let id = placed_id(id)?;
    // An unknown id keeps no map: the store refuses it as unknown.
    let map = map.or_else(|| placed.get(id).map(|object| object.map_id)).unwrap_or_default();
    placed.move_to(id, map, x, y, z).map_err(|error| error.to_string())?;
    Ok(json!({"ok": true}))
}

/// Removes the object `id`, of any kind and source.
pub(super) fn remove(placed: &mut PlacedObjects, id: u64) -> Result<Value, String> {
    placed.remove(placed_id(id)?).map_err(|error| error.to_string())?;
    Ok(json!({"ok": true}))
}

/// The id numbered `id`; 0, which no object has, is refused as any unknown id is.
pub(super) fn placed_id(id: u64) -> Result<PlacedId, String> {
    PlacedId::new(id).ok_or_else(|| PlacedError::UnknownId(id).to_string())
}

/// Removes every object the control channel placed, mobiles too, in one batch; the reply says how many.
pub(super) fn clear_placed(placed: &mut PlacedObjects) -> Value {
    json!({"ok": true, "removed": placed.remove_source(PlacedSource::Control)})
}

/// Removes every mobile the control channel placed, in one batch, and nothing else; the reply says how many.
pub(super) fn clear_mobiles(placed: &mut PlacedObjects) -> Value {
    let removed = placed.remove_matching(|object|
        object.source == PlacedSource::Control && matches!(object.kind, PlacedKind::Mobile { .. }));
    json!({"ok": true, "removed": removed})
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::world::multis::MultiPart;
    use crate::world::placed::tests::{definitions, HOUSE};
    use crate::world::mobile_motion::DIRECTION_COUNT;
    use crate::world::placed::{ClipSecs, LightIntensity, LightSpriteScale, PlacedContext, PlacedMapBounds,
        PlacedMapSlot, LOCAL_ID_BASE};
    use udd_assets::map_metadata::MapZBounds;
    use uocf::classic::map::MapSizeCells;

    const MAP_WIDTH: u32 = 6144;
    const MAP_HEIGHT: u32 = 4096;
    const ITEM_COUNT: u32 = 0x4000;

    /// A store whose map 0 is open, of the client files' band; the house's definitions, a part on its anchor and one
    /// 1 west.
    pub(in crate::input::dev_control) fn store() -> PlacedObjects {
        let mut placed = PlacedObjects::default();
        let open = PlacedMapSlot::Open(PlacedMapBounds { size: MapSizeCells { width: MAP_WIDTH, height: MAP_HEIGHT },
            z_band: MapZBounds::CLIENT_FILES });
        let house = definitions(vec![MultiPart { item_id: 1, x: 0, y: 0, z: 0, drawn: true },
            MultiPart { item_id: 1, x: -1, y: 0, z: 0, drawn: false }]);
        let (light_ids, light_textures) = crate::world::placed::tests::shipped_lights();
        placed.set_context(PlacedContext { maps: vec![open], item_count: ITEM_COUNT, multis: Some(house), light_ids,
            light_textures });
        placed
    }

    fn control_item(graphic: u16, place: (u16, u16, i16, u8), hue: u16, flags: u8) -> PlacedObject {
        control_object(PlacedKind::Item { graphic }, place, hue, flags)
    }

    fn control_multi(multi_id: u16, place: (u16, u16, i16, u8), hue: u16) -> PlacedObject {
        control_object(PlacedKind::Multi { multi_id }, place, hue, 0)
    }

    fn control_mobile(body: u16, facing: u8, mount: u16, clip_secs: f32, place: (u16, u16, i16, u8)) -> PlacedObject {
        control_object(PlacedKind::Mobile { body, facing, mount, clip_secs: ClipSecs::new(clip_secs) }, place, 0, 0)
    }

    /// A mobile placed through the socket is checked as a scene file's is; `clear_mobiles` removes the control
    /// channel's mobiles alone, in one revision.
    #[test]
    fn spawn_mobile_replies_with_the_id_and_clear_mobiles_removes_the_control_channels() {
        let mut placed = store();
        let at = (10, 20, 0, 0);
        assert_eq!(place(&mut placed, control_mobile(0, 0, 0, 0.0, at)), Err(PlacedError::NoBody.to_string()));
        assert_eq!(place(&mut placed, control_mobile(9, DIRECTION_COUNT, 0, 0.0, at)),
            Err(PlacedError::NotAFacing(DIRECTION_COUNT).to_string()));
        for refused in [-0.1, f32::INFINITY, f32::NAN] {
            assert!(place(&mut placed, control_mobile(9, 0, 0, refused, at)).is_err(), "{refused}");
        }
        assert_eq!(place(&mut placed, control_mobile(9, 0, 0, 0.0, (10, 20, 128, 0))),
            Err("z 128 is outside map 0's -128..=127".to_string()));
        assert_eq!(place(&mut placed, control_mobile(9, 5, 200, 0.35, at)),
            Ok(json!({"ok": true, "id": LOCAL_ID_BASE})));
        place(&mut placed, control_item(0x0EED, at, 0, 0)).unwrap();
        placed.place(PlacedObject { source: PlacedSource::Scene, ..control_mobile(9, 0, 0, 0.0, at) }).unwrap();
        assert_eq!(placed_status(&placed),
            json!({"objects": 3, "items": 1, "multis": 0, "mobiles": 2, "lights": 0, "effects": 0,
                "revision": placed.revision()}));
        let revision = placed.revision();
        assert_eq!(clear_mobiles(&mut placed), json!({"ok": true, "removed": 1}));
        assert_eq!((placed.revision(), placed.counts()),
            (revision + 1, PlacedCounts { items: 1, multis: 0, mobiles: 1, lights: 0, effects: 0 }));
        assert_eq!(clear_mobiles(&mut placed), json!({"ok": true, "removed": 0}));
        assert_eq!(clear_placed(&mut placed), json!({"ok": true, "removed": 1}), "the item; the scene's mobile stays");
    }

    #[test]
    fn place_item_replies_with_the_id_or_the_stores_message() {
        let mut placed = store();
        assert_eq!(place(&mut placed, control_item(0x0EED, (10, 20, 0, 0), 0x0021, 0x80)),
            Ok(json!({"ok": true, "id": LOCAL_ID_BASE})));
        assert_eq!(place(&mut placed, control_item(0x0EED, (10, 20, 128, 0), 0, 0)),
            Err("z 128 is outside map 0's -128..=127".to_string()));
        assert_eq!(placed.len(), 1);
    }

    /// A multi placed through the socket is checked part by part, moves and goes by its id as an item does, and
    /// `status.placed` counts each kind.
    #[test]
    fn place_multi_replies_with_the_id_and_status_counts_each_kind() {
        let mut placed = store();
        assert_eq!(place(&mut placed, control_multi(HOUSE, (0, 20, 0, 0), 0)),
            Err("multi 0x0064 has a part on the cell -1,20, outside the map's 6144x4096 cells".to_string()));
        assert_eq!(place(&mut placed, control_multi(HOUSE + 1, (10, 20, 0, 0), 0)),
            Err("multi 0x0065 has no parts in multis.uddp".to_string()));
        assert_eq!(place(&mut placed, control_multi(HOUSE, (10, 20, 0, 0), 0x0021)),
            Ok(json!({"ok": true, "id": LOCAL_ID_BASE})));
        place(&mut placed, control_item(0x0EED, (10, 20, 0, 0), 0, 0)).unwrap();
        assert_eq!(placed_status(&placed),
            json!({"objects": 2, "items": 1, "multis": 1, "mobiles": 0, "lights": 0, "effects": 0,
                "revision": placed.revision()}));
        assert_eq!(move_object(&mut placed, LOCAL_ID_BASE, (0, 2, 3, None)),
            Err("multi 0x0064 has a part on the cell -1,2, outside the map's 6144x4096 cells".to_string()));
        assert_eq!(move_object(&mut placed, LOCAL_ID_BASE, (1, 2, 3, None)), Ok(json!({"ok": true})));
        assert_eq!(placed.cell_tiles(0, 0, 2).map(|tile| tile.hue).collect::<Vec<_>>(), [0x0021]);
        assert_eq!(remove(&mut placed, LOCAL_ID_BASE), Ok(json!({"ok": true})));
        assert_eq!(placed_status(&placed)["multis"], json!(0));
    }

    fn control_light(light_id: u16, place: (u16, u16, i16, u8), hue: u16, intensity: f32, texture: Option<u16>,
        scale: Option<f32>) -> PlacedObject {
        let kind = PlacedKind::Light { light_id, intensity: LightIntensity::new(intensity), texture,
            scale: scale.map(LightSpriteScale::new) };
        control_object(kind, place, hue, 0)
    }

    /// A light placed through the socket is checked as a scene file's is, moves and goes by its id as an item does,
    /// `status.placed` counts it, and `clear_placed` removes it.
    #[test]
    fn place_light_replies_with_the_id_and_moves_and_goes_as_any_object() {
        let mut placed = store();
        let at = (10, 20, 0, 0);
        assert_eq!(place(&mut placed, control_light(43, at, 0, 1.0, None, None)),
            Err(PlacedError::UnknownLight(43).to_string()));
        assert_eq!(place(&mut placed, control_light(2, at, 0, 0.0, None, None)),
            Err(PlacedError::NotALightIntensity(LightIntensity::new(0.0)).to_string()));
        assert_eq!(place(&mut placed, control_light(2, at, 0, 1.0, Some(5), None)),
            Err(PlacedError::UnknownLightTexture(5).to_string()));
        assert_eq!(place(&mut placed, control_light(2, at, 0, 1.0, None, Some(9.0))),
            Err(PlacedError::NotALightSpriteScale(LightSpriteScale::new(9.0)).to_string()));
        assert_eq!(place(&mut placed, control_light(29, at, 0x0021, 2.0, Some(25), Some(1.5))),
            Ok(json!({"ok": true, "id": LOCAL_ID_BASE})));
        place(&mut placed, control_item(0x0EED, at, 0, 0)).unwrap();
        assert_eq!(placed_status(&placed),
            json!({"objects": 2, "items": 1, "multis": 0, "mobiles": 0, "lights": 1, "effects": 0,
                "revision": placed.revision()}));
        assert_eq!(move_object(&mut placed, LOCAL_ID_BASE, (11, 21, 5, None)), Ok(json!({"ok": true})));
        let id = PlacedId::new(LOCAL_ID_BASE).unwrap();
        assert_eq!(placed.get(id).map(|object| (object.x, object.y, object.z, object.hue)), Some((11, 21, 5, 0x0021)));
        assert_eq!(remove(&mut placed, LOCAL_ID_BASE), Ok(json!({"ok": true})));
        assert_eq!(placed_status(&placed)["lights"], json!(0));
        place(&mut placed, control_light(2, at, 0, 1.0, None, None)).unwrap();
        assert_eq!(clear_placed(&mut placed), json!({"ok": true, "removed": 2}), "the light and the item");
        assert_eq!(placed.counts(), PlacedCounts::default());
    }

    /// An effect placed through the socket is checked as a scene file's is, moves and goes by its id as an item does,
    /// `status.placed` counts it, and `clear_placed` removes it.
    #[test]
    fn place_effect_replies_with_the_id_and_moves_and_goes_as_any_object() {
        let mut placed = store();
        let object = |json: Value| serde_json::from_value::<PlaceEffect>(json).unwrap().object(0);
        let fire = json!({"x": 10, "y": 20, "z": 0, "effect": 0x19AB});
        let flight = json!({"x": 10, "y": 20, "z": 5, "effect": 0x36D4, "hue": 33, "render_mode": 3, "every": 2.5,
            "flight": {"x": 18, "y": 12, "z": 0, "speed": 7, "explode_parteffect": 4019}});
        let shown = PlacedEffect { effect: 0x19AB, ..default() };
        assert_eq!(object(fire.clone()), control_object(PlacedKind::Effect(shown), (10, 20, 0, 0), 0, 0));
        let flies = PlacedEffect { effect: 0x36D4, render_mode: 3, every: Some(EffectInterval::new(2.5)),
            flight: Some(PlacedFlight { to: [8, -8, -5], speed: 7, explode_parteffect: Some(4019) }), ..default() };
        assert_eq!(object(flight.clone()), control_object(PlacedKind::Effect(flies), (10, 20, 5, 0), 33, 0));

        for (json, error) in [
            (json!({"x": 10, "y": 20, "z": 0}), PlacedError::EffectWithoutForm),
            (json!({"x": 10, "y": 20, "z": 0, "effect": 1, "render_mode": 9}), PlacedError::NotARenderMode(9)),
            (json!({"x": 10, "y": 20, "z": 0, "effect": 1, "every": 0}),
                PlacedError::NotAnEffectInterval(EffectInterval::new(0.0))),
            (json!({"x": 10, "y": 20, "z": 0, "effect": 1, "flight": {"x": 10, "y": 20, "z": 0, "speed": 7}}),
                PlacedError::FlightWithoutWay),
        ] {
            assert_eq!(place(&mut placed, object(json)), Err(error.to_string()));
        }
        assert_eq!(place(&mut placed, object(flight)), Ok(json!({"ok": true, "id": LOCAL_ID_BASE})));
        place(&mut placed, object(fire)).unwrap();
        assert_eq!(placed_status(&placed), json!({"objects": 2, "items": 0, "multis": 0, "mobiles": 0, "lights": 0,
            "effects": 2, "revision": placed.revision()}));
        assert_eq!(move_object(&mut placed, LOCAL_ID_BASE, (6140, 20, 0, None)),
            Err("cell 6148,12 is outside the map's 6144x4096 cells".to_string()));
        assert_eq!(move_object(&mut placed, LOCAL_ID_BASE, (11, 21, 5, None)), Ok(json!({"ok": true})));
        assert_eq!(remove(&mut placed, LOCAL_ID_BASE), Ok(json!({"ok": true})));
        assert_eq!(clear_placed(&mut placed), json!({"ok": true, "removed": 1}));
        assert_eq!(placed.counts(), PlacedCounts::default());
    }

    #[test]
    fn load_scene_replies_with_each_map_file_or_the_loads_error() {
        let folder = std::env::temp_dir().join(format!("dynamapper-control-scene-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("map0.kdl"), "base \"land\"\nitems {\n    - 0x0EED 10 20 0\n}\n").unwrap();
        std::fs::write(folder.join("map3.kdl"), "items {\n}\n").unwrap();
        let (mut scene, mut placed) = (SceneFolderRes::default(), store());
        let reply = load_scene(&mut scene, &mut placed, None, &folder);
        let status_maps = scene_maps(&scene);
        let missing = load_scene(&mut scene, &mut placed, None, &folder.join("missing"));
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(reply, Ok(json!({"ok": true, "maps": [{"map": 0, "objects": 1, "base": "land"},
            {"map": 3, "error": "Scene map3.kdl: map 3 is not open: its map package is missing"}]})));
        assert_eq!(Ok(json!(status_maps)), reply.map(|reply| reply["maps"].clone()), "status.scene lists the same maps");
        assert!(missing.is_err_and(|error| error.starts_with("The scene folder is not loaded: ")));
        assert_eq!(placed.len(), 1, "a load refused keeps the scene loaded");
    }

    #[test]
    fn move_and_remove_reach_known_ids_only() {
        let mut placed = store();
        let unknown = format!("no placed object has the id {LOCAL_ID_BASE}");
        assert_eq!(move_object(&mut placed, LOCAL_ID_BASE, (1, 2, 0, None)), Err(unknown.clone()));
        assert_eq!(remove(&mut placed, LOCAL_ID_BASE), Err(unknown));
        assert_eq!(remove(&mut placed, 0), Err("no placed object has the id 0".to_string()));
        place(&mut placed, control_item(0x0EED, (10, 20, 0, 0), 0, 0)).unwrap();
        assert_eq!(move_object(&mut placed, LOCAL_ID_BASE, (1, 2, 3, None)), Ok(json!({"ok": true})));
        let id = PlacedId::new(LOCAL_ID_BASE).unwrap();
        assert_eq!(placed.get(id).map(|object| (object.map_id, object.x, object.y, object.z)), Some((0, 1, 2, 3)));
        assert_eq!(move_object(&mut placed, LOCAL_ID_BASE, (1, 2, 3, Some(1))),
            Err("map 1 is not open: its map package is missing".to_string()));
        assert_eq!(remove(&mut placed, LOCAL_ID_BASE), Ok(json!({"ok": true})));
        place(&mut placed, control_item(0x0EED, (10, 20, 0, 0), 0, 0)).unwrap();
        assert_eq!(clear_placed(&mut placed), json!({"ok": true, "removed": 1}));
    }
}
