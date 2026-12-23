//! The control channel's placed objects (`world::placed`): `place_item`, `move`, `remove` and `clear_placed`, and
//! the scene folder (`world::scene_folder`): `load_scene` and `unload_scene`. They go through the store's API that
//! every source shares, so they are checked as a scene file's objects are, with the same messages.

use std::path::Path;

use bevy::{ecs::system::SystemParam, prelude::*};
use serde_json::{Value, json};
use crate::world::placed::{ObjectFlags, PlacedError, PlacedId, PlacedKind, PlacedObject, PlacedObjects,
    PlacedObjectsRes, PlacedSource};
use crate::world::scene_folder::SceneFolderRes;
use crate::world::statics::StaticsStoreRes;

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

    /// `status.placed`: how many objects are placed, and the store's revision, which a change moves on.
    pub(super) fn status(&self) -> Value {
        json!({"objects": self.placed.0.len(), "revision": self.placed.0.revision()})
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

/// The item `graphic` the control channel places at `x`, `y`, `z` of the map `map`, hued `hue`, with the protocol's
/// `flags` byte.
pub(super) fn control_item(graphic: u16, (x, y, z, map): (u16, u16, i16, u8), hue: u16, flags: u8) -> PlacedObject {
    PlacedObject { source: PlacedSource::Control, map_id: map, x, y, z, hue, flags: ObjectFlags(flags),
        kind: PlacedKind::Item { graphic } }
}

/// Places `object`; the reply gives its id.
pub(super) fn place_item(placed: &mut PlacedObjects, object: PlacedObject) -> Result<Value, String> {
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
fn placed_id(id: u64) -> Result<PlacedId, String> {
    PlacedId::new(id).ok_or_else(|| PlacedError::UnknownId(id).to_string())
}

/// Removes every object the control channel placed, in one batch; the reply says how many.
pub(super) fn clear_placed(placed: &mut PlacedObjects) -> Value {
    json!({"ok": true, "removed": placed.remove_source(PlacedSource::Control)})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::placed::{PlacedContext, PlacedMapBounds, PlacedMapSlot, LOCAL_ID_BASE};
    use udd_assets::map_metadata::MapZBounds;
    use uocf::classic::map::MapSizeCells;

    const MAP_WIDTH: u32 = 6144;
    const MAP_HEIGHT: u32 = 4096;
    const ITEM_COUNT: u32 = 0x4000;

    /// A store whose map 0 is open, of the client files' band.
    fn store() -> PlacedObjects {
        let mut placed = PlacedObjects::default();
        let open = PlacedMapSlot::Open(PlacedMapBounds { size: MapSizeCells { width: MAP_WIDTH, height: MAP_HEIGHT },
            z_band: MapZBounds::CLIENT_FILES });
        placed.set_context(PlacedContext { maps: vec![open], item_count: ITEM_COUNT, multis: None });
        placed
    }

    #[test]
    fn place_item_replies_with_the_id_or_the_stores_message() {
        let mut placed = store();
        assert_eq!(place_item(&mut placed, control_item(0x0EED, (10, 20, 0, 0), 0x0021, 0x80)),
            Ok(json!({"ok": true, "id": LOCAL_ID_BASE})));
        assert_eq!(place_item(&mut placed, control_item(0x0EED, (10, 20, 128, 0), 0, 0)),
            Err("z 128 is outside map 0's -128..=127".to_string()));
        assert_eq!(placed.len(), 1);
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
        place_item(&mut placed, control_item(0x0EED, (10, 20, 0, 0), 0, 0)).unwrap();
        assert_eq!(move_object(&mut placed, LOCAL_ID_BASE, (1, 2, 3, None)), Ok(json!({"ok": true})));
        let id = PlacedId::new(LOCAL_ID_BASE).unwrap();
        assert_eq!(placed.get(id).map(|object| (object.map_id, object.x, object.y, object.z)), Some((0, 1, 2, 3)));
        assert_eq!(move_object(&mut placed, LOCAL_ID_BASE, (1, 2, 3, Some(1))),
            Err("map 1 is not open: its map package is missing".to_string()));
        assert_eq!(remove(&mut placed, LOCAL_ID_BASE), Ok(json!({"ok": true})));
        place_item(&mut placed, control_item(0x0EED, (10, 20, 0, 0), 0, 0)).unwrap();
        assert_eq!(clear_placed(&mut placed), json!({"ok": true, "removed": 1}));
    }
}
