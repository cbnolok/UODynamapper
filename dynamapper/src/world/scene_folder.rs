//! A scene folder (docs/scene_files.md): up to six map files, `map0.kdl` to `map5.kdl`, all read at once and each read
//! again when it is saved. A file's objects go into the placed store as `PlacedSource::Scene`, by a diff against the
//! rows that file applied last (`SceneFolderRes::apply_map`): an edited row changes only its object, and every other
//! object keeps its id and its place, also one the control channel moved. Each file stands alone: an error in one
//! keeps what that map showed and leaves the others loaded. A file's base hides its map's statics or shows them
//! (`LazyStaticsStore::set_statics_shown`).
//!
//! The UI, the control channel and `--scene` share the plain methods here. The last folder loaded is the session's
//! (`SectSessionState::scene_folder`): set by a load, cleared by an unload, and loaded again at the next start
//! unless `--scene` names another or a webmap export runs.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use bevy::prelude::*;

use crate::console_logger::{self, LogAbout, LogSev};
use crate::settings::Settings;
use crate::world::placed::{PlacedBatchError, PlacedChange, PlacedContext, PlacedError, PlacedId, PlacedObject,
    PlacedObjects, PlacedObjectsRes, PlacedSource};
use crate::world::scene_file::{self, SceneBase, SceneMap, SCENE_MAP_FILE_COUNT};
use crate::world::statics::StaticsStoreRes;

/// How often the loaded folder's map files are checked for a save.
pub const SCENE_FILE_CHECK_INTERVAL: Duration = Duration::from_secs(1);
/// Why a webmap export loads no scene: its tiles would hold objects that nothing records.
pub const SCENE_EXPORT_REFUSAL: &str =
    "--scene cannot be used with DYNAMAPPER_EXPORT_JOB: a webmap export draws the map files alone";

/// The file of the map `map` in a scene folder.
pub fn map_file_name(map: usize) -> String {
    format!("map{map}.kdl")
}

/// A map file's modification time and length when it was read.
type FileStamp = (SystemTime, u64);

/// The stamp of the file `path`; `None` when there is no file there.
fn stamp_of(path: &Path) -> Option<FileStamp> {
    let metadata = std::fs::metadata(path).ok().filter(std::fs::Metadata::is_file)?;
    Some((metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH), metadata.len()))
}

/// What became of a map file since it was read, by its stamps then and now: the time and the length both count, so
/// two saves within one check are both seen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FileChange {
    Unchanged,
    Saved,
    Vanished,
    Appeared,
}

fn file_change(last: Option<FileStamp>, now: Option<FileStamp>) -> FileChange {
    match (last, now) {
        (None, None) => FileChange::Unchanged,
        (Some(_), None) => FileChange::Vanished,
        (None, Some(_)) => FileChange::Appeared,
        (Some(last), Some(now)) if last == now => FileChange::Unchanged,
        (Some(_), Some(_)) => FileChange::Saved,
    }
}

/// What the UI and `--scene` ask of the folder, done once the map data is open (`sys_apply_scene_requests`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SceneRequest {
    Load(PathBuf),
    /// Every map file read again, saved or not.
    Reload,
    Unload,
}

/// A map file of the loaded folder.
#[derive(Default)]
pub struct SceneMapState {
    /// The file's stamp when it was last read; `None`: no file.
    stamp: Option<FileStamp>,
    /// The objects the file gave when it was last applied, as it gives them, and the ids they were placed under: an
    /// object moved or removed by another source keeps its row here.
    applied: HashMap<PlacedObject, Vec<PlacedId>>,
    base: SceneBase,
    /// How many objects the file gave when it was last applied.
    objects: usize,
    /// Why the file's last save was not applied; the map keeps what it showed.
    error: Option<String>,
}

impl SceneMapState {
    /// Whether the folder holds this map's file.
    pub fn present(&self) -> bool {
        self.stamp.is_some()
    }

    pub fn objects(&self) -> usize {
        self.objects
    }

    pub fn base(&self) -> SceneBase {
        self.base
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

#[derive(Resource, Default)]
pub struct SceneFolderRes {
    folder: Option<PathBuf>,
    maps: [SceneMapState; SCENE_MAP_FILE_COUNT],
    requests: Vec<SceneRequest>,
    /// Errors for the window, shown once the world is on screen (`sys_show_scene_notices`).
    pending_notices: Vec<String>,
    /// Set with an export job: every load is refused (`SCENE_EXPORT_REFUSAL`).
    export_mode: bool,
    /// The session's folder is still to be loaded (`sys_apply_scene_requests`); false when `--scene` named one.
    restore_session: bool,
    /// The session's folder for `sys_apply_scene_requests` to write: a load sets it, an unload clears it.
    session_change: Option<Option<PathBuf>>,
}

impl SceneFolderRes {
    /// The folder `--scene` named, loaded once the map data is open, else the session's; `export_mode` refuses both.
    pub fn new(start: Option<PathBuf>, export_mode: bool) -> Self {
        Self { restore_session: start.is_none(), requests: start.map(SceneRequest::Load).into_iter().collect(),
            export_mode, ..default() }
    }

    pub fn request(&mut self, request: SceneRequest) {
        self.requests.push(request);
    }

    pub fn folder(&self) -> Option<&Path> {
        self.folder.as_deref()
    }

    /// The six map files, by map.
    pub fn maps(&self) -> &[SceneMapState] {
        &self.maps
    }

    /// Each map file's error, for `status`. A refused load's is in its reply and its notice only, as it says nothing of
    /// the folder loaded.
    pub fn errors(&self) -> Vec<String> {
        self.maps.iter().filter_map(|map| map.error.clone()).collect()
    }

    pub fn has_pending_notices(&self) -> bool {
        !self.pending_notices.is_empty()
    }

    /// Unloads the scene, then loads every map file of `folder`; a folder that holds none is refused, with a notice,
    /// and leaves the scene loaded as it was. An error in a file is that file's (`SceneMapState::error`).
    pub fn load(&mut self, folder: &Path, placed: &mut PlacedObjects, statics: Option<&StaticsStoreRes>)
        -> Result<(), String> {
        let loaded = self.open(folder, placed);
        let folder = match loaded {
            Ok(folder) => folder,
            Err(error) => {
                let error = format!("The scene folder is not loaded: {error}");
                self.notify(&error);
                return Err(error);
            }
        };
        self.unload(placed, statics);
        console_logger::one(LogSev::Info, LogAbout::Settings, &format!("Scene folder {}: loading.", folder.display()));
        self.folder = Some(folder.clone());
        self.session_change = Some(Some(folder));
        self.refresh(true, placed, statics);
        Ok(())
    }

    /// The folder `folder` as it is loaded: refused in export mode, before the map data is open, or when it holds no
    /// map file.
    fn open(&self, folder: &Path, placed: &PlacedObjects) -> Result<PathBuf, String> {
        if self.export_mode {
            return Err(SCENE_EXPORT_REFUSAL.to_string());
        }
        if placed.context().is_none() {
            return Err(PlacedError::NotReady.to_string());
        }
        let folder = std::fs::canonicalize(folder)
            .map_err(|error| format!("{} cannot be read: {error}", folder.display()))?;
        if !folder.is_dir() {
            return Err(format!("{} is not a folder", folder.display()));
        }
        if (0..SCENE_MAP_FILE_COUNT).all(|map| stamp_of(&folder.join(map_file_name(map))).is_none()) {
            return Err(format!("{}: the scene folder holds none of {} to {}", folder.display(), map_file_name(0),
                map_file_name(SCENE_MAP_FILE_COUNT - 1)));
        }
        Ok(folder)
    }

    /// Removes every scene object, wherever it was moved to, and brings every base back to `world`.
    pub fn unload(&mut self, placed: &mut PlacedObjects, statics: Option<&StaticsStoreRes>) {
        let removed = placed.remove_source(PlacedSource::Scene);
        if let Some(folder) = self.folder.take() {
            console_logger::one(LogSev::Info, LogAbout::Settings,
                &format!("Scene folder {}: unloaded, {removed} objects removed.", folder.display()));
        }
        self.maps = default();
        self.session_change = Some(None);
        self.show_bases(statics);
    }

    /// Reads again the map files saved, created or deleted since they were read; every present one with `force`.
    pub fn refresh(&mut self, force: bool, placed: &mut PlacedObjects, statics: Option<&StaticsStoreRes>) {
        let (Some(folder), Some(context)) = (self.folder.clone(), placed.context().cloned()) else { return };
        for map in 0..SCENE_MAP_FILE_COUNT {
            let path = folder.join(map_file_name(map));
            let stamp = stamp_of(&path);
            match file_change(self.maps[map].stamp, stamp) {
                FileChange::Vanished => {
                    self.unload_map(map, placed, statics);
                    console_logger::one(LogSev::Info, LogAbout::Settings,
                        &format!("Scene {}: removed from the folder.", map_file_name(map)));
                }
                FileChange::Unchanged if !(force && stamp.is_some()) => {}
                _ => self.read_map(map, &path, stamp, &context, placed, statics),
            }
        }
    }

    /// Reads the map file `path` of the map `map`, stamped `stamp`, and applies it; an error keeps what the map showed.
    fn read_map(&mut self, map: usize, path: &Path, stamp: Option<FileStamp>, context: &PlacedContext,
        placed: &mut PlacedObjects, statics: Option<&StaticsStoreRes>) {
        let name = map_file_name(map);
        self.maps[map].stamp = stamp;
        let decode = |text: String| scene_file::decode(&name, &text, map as u8, context)
            .map_err(|error| format!("{error:#}"));
        let decoded = std::fs::read_to_string(path).map_err(|error| format!("{name}: {error}")).and_then(decode);
        let applied = decoded.and_then(|scene| self.apply_map(map, scene, placed, statics)
            .map_err(|error| format!("{name}: {error}")));
        let state = &mut self.maps[map];
        match applied {
            Ok(()) => {
                state.error = None;
                console_logger::one(LogSev::Info, LogAbout::Settings,
                    &format!("Scene {name}: {} objects, base {}.", state.objects, state.base.name()));
            }
            Err(error) => {
                let error = format!("Scene {error}");
                state.error = Some(error.clone());
                self.notify(&error);
            }
        }
    }

    /// Applies `scene` to the map `map` by a diff against the objects it applied last, in one batch: the objects the
    /// file gives no more are removed, the new ones placed in file order, and every other one keeps its id (and its
    /// place, when another source moved it). A failed batch changes nothing.
    pub fn apply_map(&mut self, map: usize, scene: SceneMap, placed: &mut PlacedObjects,
        statics: Option<&StaticsStoreRes>) -> Result<(), PlacedBatchError> {
        let state = &mut self.maps[map];
        // An object another source removed is placed again when its row is.
        for ids in state.applied.values_mut() {
            ids.retain(|id| placed.get(*id).is_some());
        }
        state.applied.retain(|_, ids| !ids.is_empty());
        let mut unused: HashMap<&PlacedObject, &[PlacedId]> =
            state.applied.iter().map(|(object, ids)| (object, ids.as_slice())).collect();
        let mut applied: HashMap<PlacedObject, Vec<PlacedId>> = HashMap::new();
        let mut new = Vec::new();
        for object in &scene.objects {
            match unused.get_mut(object).and_then(|ids| ids.split_first().map(|(id, rest)| { *ids = rest; *id })) {
                Some(id) => applied.entry(*object).or_default().push(id),
                None => new.push(*object),
            }
        }
        let mut gone = unused.into_values().flatten().copied().collect::<Vec<_>>();
        gone.sort_unstable_by_key(|id| id.get());
        let changes = gone.into_iter().map(PlacedChange::Remove).chain(new.iter().copied().map(PlacedChange::Place));
        let ids = placed.apply(changes.collect())?;
        for (object, id) in new.into_iter().zip(ids) {
            applied.entry(object).or_default().push(id);
        }
        state.applied = applied;
        state.objects = scene.objects.len();
        state.base = scene.base;
        self.show_base(map, statics);
        Ok(())
    }

    /// Removes the objects the map file of `map` placed, wherever they were moved to, and brings its base back to
    /// `world`.
    pub fn unload_map(&mut self, map: usize, placed: &mut PlacedObjects, statics: Option<&StaticsStoreRes>) {
        if let Err(error) = self.apply_map(map, SceneMap::default(), placed, statics) {
            // Unreachable: the diff removes only the ids the store holds.
            console_logger::one(LogSev::Warn, LogAbout::Settings,
                &format!("Scene {}: its objects were not removed: {error}", map_file_name(map)));
        }
        self.maps[map] = default();
    }

    /// Shows or hides the statics of the map `map` as its base asks.
    fn show_base(&self, map: usize, statics: Option<&StaticsStoreRes>) {
        if let Some(store) = statics.and_then(|statics| statics.0.get(map)?.as_ref()) {
            store.lock().set_statics_shown(self.maps[map].base == SceneBase::World);
        }
    }

    /// Shows or hides every map's statics as its base asks: also for statics stores opened after the scene loaded.
    fn show_bases(&self, statics: Option<&StaticsStoreRes>) {
        for map in 0..SCENE_MAP_FILE_COUNT {
            self.show_base(map, statics);
        }
    }

    /// Logs `message` and shows it in the window.
    fn notify(&mut self, message: &str) {
        console_logger::one(LogSev::Warn, LogAbout::Settings, message);
        self.pending_notices.push(message.to_string());
    }

    /// Loads the session's folder `remembered`, once: not in export mode, and a folder that is gone is forgotten.
    fn restore(&mut self, remembered: Option<&Path>) {
        self.restore_session = false;
        let Some(folder) = remembered else { return };
        if self.export_mode {
            console_logger::one(LogSev::Info, LogAbout::Settings, &format!(
                "The last session's scene folder {} is not loaded: a webmap export draws the map files alone.",
                folder.display()));
        } else if !folder.is_dir() {
            self.notify(&format!("The last session's scene folder {} is gone; it is forgotten.", folder.display()));
            self.session_change = Some(None);
        } else {
            self.requests.push(SceneRequest::Load(folder.to_path_buf()));
        }
    }

    /// Does the requests, in order.
    fn run_requests(&mut self, placed: &mut PlacedObjects, statics: Option<&StaticsStoreRes>) {
        for request in std::mem::take(&mut self.requests) {
            match request {
                // The error is the load's own, shown with it.
                SceneRequest::Load(folder) => drop(self.load(&folder, placed, statics)),
                SceneRequest::Reload if self.folder.is_none() => {
                    self.notify("No scene folder is loaded to read again.");
                }
                SceneRequest::Reload => self.refresh(true, placed, statics),
                SceneRequest::Unload => self.unload(placed, statics),
            }
        }
    }
}

/// Does the requests of `--scene`, the session and the UI once the map data is open, writes the session's folder, and
/// shows or hides the statics of stores opened again.
pub fn sys_apply_scene_requests(
    mut scene: ResMut<SceneFolderRes>,
    mut placed: ResMut<PlacedObjectsRes>,
    statics: Option<Res<StaticsStoreRes>>,
    settings: Option<ResMut<Settings>>,
) {
    if placed.0.context().is_none() {
        return;
    }
    if scene.restore_session && let Some(settings) = &settings {
        scene.restore(settings.session_state.scene_folder.as_deref());
    }
    if !scene.requests.is_empty() {
        scene.run_requests(&mut placed.0, statics.as_deref());
    }
    if scene.session_change.is_some()
        && let (Some(change), Some(mut settings)) = (scene.session_change.take(), settings)
        && settings.session_state.scene_folder != change {
        settings.session_state.scene_folder = change;
    }
    if statics.as_ref().is_some_and(|statics| statics.is_changed()) {
        scene.show_bases(statics.as_deref());
    }
}

/// Reads again the map files of the loaded folder saved, created or deleted since they were read, every
/// `SCENE_FILE_CHECK_INTERVAL`.
pub fn sys_watch_scene_folder(
    mut scene: ResMut<SceneFolderRes>,
    mut placed: ResMut<PlacedObjectsRes>,
    statics: Option<Res<StaticsStoreRes>>,
    time: Res<Time<Real>>,
    mut timer: Local<Option<Timer>>,
) {
    let timer = timer.get_or_insert_with(|| Timer::new(SCENE_FILE_CHECK_INTERVAL, TimerMode::Repeating));
    if timer.tick(time.delta()).just_finished() && scene.folder.is_some() && placed.0.context().is_some() {
        scene.refresh(false, &mut placed.0, statics.as_deref());
    }
}

/// Shows the scene's errors in the window once the world is on screen.
pub fn sys_show_scene_notices(mut scene: ResMut<SceneFolderRes>) {
    for notice in std::mem::take(&mut scene.pending_notices) {
        crate::ingame_sysmessage_logger::warning(notice);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use parking_lot::Mutex;
    use udd_assets::map_metadata::MapZBounds;
    use uocf::classic::map::MapSizeCells;
    use crate::world::multis::MultiPart;
    use crate::world::placed::tests::{definitions, HOUSE};
    use crate::render::assets::tile_atlas::AtlasCells;
    use crate::world::placed::{PlacedCounts, PlacedKind, PlacedMapBounds, PlacedMapSlot};
    use crate::world::statics::tests::store_of_chunks;

    const MAP_WIDTH: u32 = 6144;
    const MAP_HEIGHT: u32 = 4096;
    const ITEM_COUNT: u32 = 0x4000;
    /// The maps open in the tests' store: 0 and 1.
    const OPEN_MAPS: usize = 2;

    fn store() -> PlacedObjects {
        let open = PlacedMapSlot::Open(PlacedMapBounds { size: MapSizeCells { width: MAP_WIDTH, height: MAP_HEIGHT },
            z_band: MapZBounds::CLIENT_FILES });
        let mut maps = vec![PlacedMapSlot::NoMap; SCENE_MAP_FILE_COUNT];
        maps[..OPEN_MAPS].fill(open);
        let mut placed = PlacedObjects::default();
        let house = definitions(vec![MultiPart { item_id: 1, x: 0, y: 0, z: 0, drawn: true },
            MultiPart { item_id: 1, x: 1, y: 0, z: 0, drawn: true }]);
        let (light_ids, light_textures) = crate::world::placed::tests::shipped_lights();
        placed.set_context(PlacedContext { maps, item_count: ITEM_COUNT, multis: Some(house), light_ids,
            light_textures });
        placed
    }

    fn scene_of(text: &str) -> SceneMap {
        scene_file::decode("map0.kdl", text, 0, store().context().unwrap()).unwrap_or_else(|error| panic!("{error:#}"))
    }

    /// Applies the map file `text` to map 0.
    fn apply(scene: &mut SceneFolderRes, placed: &mut PlacedObjects, text: &str) {
        scene.apply_map(0, scene_of(text), placed, None).unwrap();
    }

    /// The ids of map 0's file, by the cell and z of each object as the file gives it, in their order.
    fn ids(scene: &SceneFolderRes) -> Vec<((u16, u16, i16), u64)> {
        let mut ids = scene.maps[0].applied.iter()
            .flat_map(|(object, ids)| ids.iter().map(|id| ((object.x, object.y, object.z), id.get())))
            .collect::<Vec<_>>();
        ids.sort_unstable();
        ids
    }

    const THREE: &str = "items {\n    - 1 10 10 0\n    - 1 11 10 0\n    - 1 12 10 0\n}\n";

    #[test]
    fn the_same_file_again_changes_nothing() {
        let (mut scene, mut placed) = (SceneFolderRes::default(), store());
        apply(&mut scene, &mut placed, THREE);
        let (before, revision) = (ids(&scene), placed.revision());
        apply(&mut scene, &mut placed, THREE);
        assert_eq!((ids(&scene), placed.revision(), placed.len()), (before, revision, 3));
        assert_eq!(scene.maps[0].objects(), 3);
    }

    #[test]
    fn an_edited_row_is_one_remove_and_one_place_in_one_revision() {
        let (mut scene, mut placed) = (SceneFolderRes::default(), store());
        apply(&mut scene, &mut placed, THREE);
        let (before, revision) = (ids(&scene), placed.revision());
        apply(&mut scene, &mut placed, &THREE.replace("11 10 0", "11 10 5"));
        let after = ids(&scene);
        assert_eq!(placed.revision(), revision + 1);
        assert_eq!((after[0], after[2]), (before[0], before[2]), "the other rows keep their ids");
        assert_eq!(after[1].0, (11, 10, 5));
        assert!(after[1].1 != before[1].1 && placed.get(PlacedId::new(before[1].1).unwrap()).is_none());
        assert_eq!(placed.len(), 3);
    }

    /// A multi's row is kept, removed and placed again by the same diff as an item's: a hue edited re-places that multi
    /// alone, its parts drawn in the new hue.
    #[test]
    fn an_edited_multis_row_replaces_that_multi_alone() {
        let (mut scene, mut placed) = (SceneFolderRes::default(), store());
        let text = "items {\n    - 1 10 10 0\n}\nmultis {\n    - 0x64 20 20 0\n    - 0x64 30 20 0\n}\n";
        apply(&mut scene, &mut placed, text);
        assert_eq!(placed.counts(), PlacedCounts { items: 1, multis: 2, mobiles: 0, lights: 0, effects: 0 });
        let (before, revision) = (ids(&scene), placed.revision());
        apply(&mut scene, &mut placed, &text.replace("30 20 0", "30 20 0 0x21"));
        let after = ids(&scene);
        assert_eq!(placed.revision(), revision + 1);
        assert_eq!(after[..2], before[..2], "the item and the other multi keep their ids");
        assert!(after[2].1 != before[2].1 && placed.get(PlacedId::new(before[2].1).unwrap()).is_none());
        assert_eq!(placed.get(PlacedId::new(after[2].1).unwrap()).map(|object| object.kind),
            Some(PlacedKind::Multi { multi_id: HOUSE }));
        let hues = placed.cell_tiles(0, 31, 20).map(|tile| tile.hue).collect::<Vec<_>>();
        assert_eq!(hues, [0x21]);
        apply(&mut scene, &mut placed, "items {\n    - 1 10 10 0\n}\n");
        assert_eq!(placed.counts(), PlacedCounts { items: 1, multis: 0, mobiles: 0, lights: 0, effects: 0 });
        assert_eq!(placed.cell_tiles(0, 21, 20).count(), 0);
    }

    /// A mobile's row goes through the same diff, and the store indexes it without tiles: a facing edited re-places
    /// that mobile alone.
    #[test]
    fn an_edited_mobiles_row_replaces_that_mobile_alone() {
        let (mut scene, mut placed) = (SceneFolderRes::default(), store());
        let text = "items {\n    - 1 10 10 0\n}\nmobiles {\n    - 0x190 20 20 0\n    - 0x190 30 20 0 4 0xC8\n}\n";
        apply(&mut scene, &mut placed, text);
        assert_eq!(placed.counts(), PlacedCounts { items: 1, multis: 0, mobiles: 2, lights: 0, effects: 0 });
        let (before, revision) = (ids(&scene), placed.revision());
        apply(&mut scene, &mut placed, &text.replace("30 20 0 4", "30 20 0 6"));
        let after = ids(&scene);
        assert_eq!(placed.revision(), revision + 1);
        assert_eq!(after[..2], before[..2], "the item and the other mobile keep their ids");
        assert!(after[2].1 != before[2].1 && placed.get(PlacedId::new(before[2].1).unwrap()).is_none());
        let facing = |id| match placed.get(PlacedId::new(id).unwrap()).map(|object| object.kind) {
            Some(PlacedKind::Mobile { facing, mount, .. }) => Some((facing, mount)),
            _ => None,
        };
        assert_eq!(facing(after[2].1), Some((6, 0xC8)));
        assert_eq!(placed.cell_tiles(0, 30, 20).count(), 0, "a mobile has no tiles");
        apply(&mut scene, &mut placed, "items {\n    - 1 10 10 0\n}\n");
        assert_eq!(placed.counts(), PlacedCounts { items: 1, multis: 0, mobiles: 0, lights: 0, effects: 0 });
    }

    /// A light's row goes through the same diff, and the store indexes it without tiles: an intensity or a texture
    /// edited re-places that light alone.
    #[test]
    fn an_edited_lights_row_replaces_that_light_alone() {
        let (mut scene, mut placed) = (SceneFolderRes::default(), store());
        let text = "items {\n    - 1 10 10 0\n}\nlights {\n    - 2 20 20 0\n    - 29 30 20 0 0x21 2 texture=25\n}\n";
        apply(&mut scene, &mut placed, text);
        assert_eq!(placed.counts(), PlacedCounts { items: 1, multis: 0, mobiles: 0, lights: 2, effects: 0 });
        let edits = [text.replace("0x21 2 texture=25", "0x21 3 texture=25"), text.replace("texture=25", "texture=26")];
        for edited in edits {
            let (before, revision) = (ids(&scene), placed.revision());
            apply(&mut scene, &mut placed, &edited);
            let after = ids(&scene);
            assert_eq!(placed.revision(), revision + 1, "{edited}");
            assert_eq!(after[..2], before[..2], "the item and the other light keep their ids");
            assert!(after[2].1 != before[2].1 && placed.get(PlacedId::new(before[2].1).unwrap()).is_none());
            apply(&mut scene, &mut placed, text);
        }
        let (before, revision) = (ids(&scene), placed.revision());
        apply(&mut scene, &mut placed, &text.replace("30 20 0 0x21", "30 20 0 0x22"));
        let lights = placed.lights_in(0, AtlasCells::new(UVec2::new(30, 20), UVec2::new(30, 20)));
        assert_eq!((placed.revision(), lights.len()), (revision + 1, 1));
        assert_eq!((lights[0].light_id, lights[0].hue, lights[0].texture), (29, 0x22, Some(25)));
        assert_eq!(ids(&scene)[..2], before[..2]);
        assert_eq!(placed.cell_tiles(0, 30, 20).count(), 0, "a light has no tiles");
        apply(&mut scene, &mut placed, "items {\n    - 1 10 10 0\n}\n");
        assert_eq!(placed.counts(), PlacedCounts { items: 1, multis: 0, mobiles: 0, lights: 0, effects: 0 });
    }

    /// An effect's row goes through the same diff, and the store indexes it without tiles: any of its fields edited
    /// re-places that effect alone, and the others play on.
    #[test]
    fn an_edited_effects_row_replaces_that_effect_alone() {
        let (mut scene, mut placed) = (SceneFolderRes::default(), store());
        let text = "items {\n    - 1 10 10 0\n}\neffects {\n    - 20 20 0 effect=5\n    \
            to 30 20 0 38 20 0 effect=6 speed=7 every=3 explode-parteffect=4019\n}\n";
        apply(&mut scene, &mut placed, text);
        assert_eq!(placed.counts(), PlacedCounts { items: 1, multis: 0, mobiles: 0, lights: 0, effects: 2 });
        for (old, new) in [("effect=6", "effect=7"), ("speed=7", "speed=8"), ("every=3", "every=3.5"), ("4019", "4020"),
            ("38 20 0", "38 21 0"), (" every=3", ""), ("speed=7", "speed=7 hue=0x21"), ("speed=7", "speed=7 mode=3")] {
            let (before, revision) = (ids(&scene), placed.revision());
            apply(&mut scene, &mut placed, &text.replace(old, new));
            let after = ids(&scene);
            assert_eq!(placed.revision(), revision + 1, "{old} to {new}");
            assert_eq!(after[..2], before[..2], "the item and the other effect keep their ids");
            assert!(after[2].1 != before[2].1 && placed.get(PlacedId::new(before[2].1).unwrap()).is_none());
            apply(&mut scene, &mut placed, text);
        }
        assert_eq!(placed.cell_tiles(0, 30, 20).count(), 0, "an effect has no tiles");
        scene.unload_map(0, &mut placed, None);
        assert_eq!((placed.counts(), scene.maps[0].objects()), (PlacedCounts::default(), 0));
    }

    #[test]
    fn repeated_rows_count_each() {
        let (mut scene, mut placed) = (SceneFolderRes::default(), store());
        let rows = |count| format!("items {{\n{}}}\n", "    - 1 10 10 0\n".repeat(count));
        apply(&mut scene, &mut placed, &rows(2));
        let two = ids(&scene);
        apply(&mut scene, &mut placed, &rows(1));
        assert_eq!((ids(&scene), placed.len()), (two[..1].to_vec(), 1), "the first id stays");
        apply(&mut scene, &mut placed, &rows(3));
        assert_eq!((ids(&scene)[0], placed.len()), (two[0], 3));
    }

    #[test]
    fn an_object_another_source_removed_comes_back_at_the_next_save() {
        let (mut scene, mut placed) = (SceneFolderRes::default(), store());
        apply(&mut scene, &mut placed, THREE);
        let removed = PlacedId::new(ids(&scene)[1].1).unwrap();
        placed.remove(removed).unwrap();
        apply(&mut scene, &mut placed, THREE);
        assert_eq!(placed.len(), 3);
        assert!(ids(&scene)[1].1 != removed.get() && placed.get(removed).is_none());
    }

    #[test]
    fn an_object_another_source_moved_stays_until_its_row_changes_and_goes_with_its_file() {
        let (mut scene, mut placed) = (SceneFolderRes::default(), store());
        apply(&mut scene, &mut placed, THREE);
        let moved = PlacedId::new(ids(&scene)[0].1).unwrap();
        placed.move_to(moved, 1, 500, 600, 7).unwrap();
        apply(&mut scene, &mut placed, &THREE.replace("12 10 0", "12 10 3"));
        let place =
            |placed: &PlacedObjects| placed.get(moved).map(|object| (object.map_id, object.x, object.y, object.z));
        assert_eq!(place(&placed), Some((1, 500, 600, 7)));
        apply(&mut scene, &mut placed, &THREE.replace("10 10 0", "10 10 1"));
        assert_eq!(place(&placed), None, "the file wins for its row");
        placed.move_to(PlacedId::new(ids(&scene)[0].1).unwrap(), 1, 500, 600, 7).unwrap();
        scene.unload_map(0, &mut placed, None);
        assert_eq!((placed.len(), scene.maps[0].objects(), scene.maps[0].present()), (0, 0, false));
    }

    #[test]
    fn the_base_hides_or_shows_the_maps_statics() {
        let statics = StaticsStoreRes((0..SCENE_MAP_FILE_COUNT)
            .map(|map| (map == 0).then(|| Mutex::new(store_of_chunks(1)))).collect());
        let shown = || statics.0[0].as_ref().unwrap().lock().statics_shown();
        let (mut scene, mut placed) = (SceneFolderRes::default(), store());
        scene.apply_map(0, scene_of("base \"land\"\n"), &mut placed, Some(&statics)).unwrap();
        assert!(!shown());
        assert_eq!(scene.maps[0].base(), SceneBase::Land);
        scene.apply_map(0, scene_of("base \"world\"\n"), &mut placed, Some(&statics)).unwrap();
        assert!(shown());
        scene.apply_map(0, scene_of("base \"land\"\n"), &mut placed, Some(&statics)).unwrap();
        scene.unload_map(0, &mut placed, Some(&statics));
        assert!(shown());
        scene.apply_map(0, scene_of("base \"land\"\n"), &mut placed, Some(&statics)).unwrap();
        scene.unload(&mut placed, Some(&statics));
        assert!(shown());
    }

    #[test]
    fn the_watcher_reads_a_file_saved_created_or_deleted() {
        let at = |secs| SystemTime::UNIX_EPOCH + Duration::from_secs(secs);
        assert_eq!(file_change(None, None), FileChange::Unchanged);
        assert_eq!(file_change(Some((at(1), 10)), Some((at(1), 10))), FileChange::Unchanged);
        assert_eq!(file_change(Some((at(1), 10)), Some((at(2), 10))), FileChange::Saved);
        assert_eq!(file_change(Some((at(1), 10)), Some((at(1), 11))), FileChange::Saved, "two saves in one second");
        assert_eq!(file_change(Some((at(1), 10)), None), FileChange::Vanished);
        assert_eq!(file_change(None, Some((at(1), 10))), FileChange::Appeared);
    }

    /// A new folder under the system's temporary folder, removed when dropped.
    struct TestFolder(PathBuf);

    impl TestFolder {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir()
                .join(format!("dynamapper-scene-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn write(&self, map: usize, text: &str) {
            std::fs::write(self.0.join(map_file_name(map)), text).unwrap();
        }
    }

    impl Drop for TestFolder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_folder_loads_its_files_and_follows_their_saves() {
        let folder = TestFolder::new();
        let (mut scene, mut placed) = (SceneFolderRes::default(), store());
        let none = scene.load(&folder.0, &mut placed, None).unwrap_err();
        assert!(none.ends_with("the scene folder holds none of map0.kdl to map5.kdl"), "{none}");
        folder.write(0, THREE);
        folder.write(1, "items {\n    - 1 10 10 200\n}\n");
        folder.write(2, "items {\n}\n");
        scene.load(&folder.0, &mut placed, None).unwrap();
        assert_eq!(placed.len(), 3);
        assert_eq!(scene.maps[1].error(),
            Some("Scene map1.kdl: line 2, column 15: z 200 is outside map 1's -128..=127"));
        assert_eq!(scene.maps[2].error(), Some("Scene map2.kdl: map 2 is not open: its map package is missing"));
        assert_eq!(scene.errors().len(), 2);
        assert_eq!(scene.session_change.take(), Some(Some(std::fs::canonicalize(&folder.0).unwrap())));
        // A refused load keeps the folder loaded, and its error goes to its notice, not to the status.
        scene.pending_notices.clear();
        let refused = scene.load(&folder.0.join("missing"), &mut placed, None).unwrap_err();
        assert_eq!((scene.errors().len(), placed.len(), scene.pending_notices.clone()), (2, 3, vec![refused]));
        // A broken save keeps what the map showed; a good one applies.
        let before = ids(&scene);
        folder.write(0, "items {\n    - 1 10 10\n}\n");
        scene.refresh(false, &mut placed, None);
        assert_eq!((ids(&scene), placed.len()), (before, 3));
        assert!(scene.maps[0].error().is_some_and(|error| error.contains("line 2")));
        folder.write(0, "items {\n    - 1 10 10 0\n}\n");
        scene.refresh(false, &mut placed, None);
        assert_eq!((placed.len(), scene.maps[0].error()), (1, None));
        // A deleted file takes its objects along.
        std::fs::remove_file(folder.0.join(map_file_name(0))).unwrap();
        scene.refresh(false, &mut placed, None);
        assert_eq!((placed.len(), scene.maps[0].present()), (0, false));
        scene.unload(&mut placed, None);
        assert_eq!(scene.folder(), None);
        assert_eq!(scene.session_change, Some(None));
    }

    #[test]
    fn an_export_refuses_every_scene() {
        let folder = TestFolder::new();
        folder.write(0, THREE);
        let mut placed = store();
        let mut scene = SceneFolderRes::new(Some(folder.0.clone()), true);
        let error = scene.load(&folder.0, &mut placed, None).unwrap_err();
        assert_eq!(error, format!("The scene folder is not loaded: {SCENE_EXPORT_REFUSAL}"));
        assert_eq!((placed.len(), scene.folder()), (0, None));
        // The last session's folder is not loaded either, nor forgotten.
        let mut scene = SceneFolderRes::new(None, true);
        scene.restore(Some(&folder.0));
        assert!(scene.requests.is_empty() && scene.session_change.is_none() && !scene.has_pending_notices());
    }

    #[test]
    fn the_last_sessions_folder_loads_again_unless_it_is_gone() {
        let folder = TestFolder::new();
        let mut scene = SceneFolderRes::new(None, false);
        assert!(scene.restore_session);
        scene.restore(Some(&folder.0));
        assert_eq!(scene.requests, [SceneRequest::Load(folder.0.clone())]);
        let gone = folder.0.join("gone");
        let mut scene = SceneFolderRes::new(None, false);
        scene.restore(Some(&gone));
        assert!(scene.requests.is_empty() && scene.has_pending_notices());
        assert_eq!(scene.session_change, Some(None));
        // --scene wins over the session's.
        assert!(!SceneFolderRes::new(Some(gone), false).restore_session);
    }
}
