//! The mirror of the store's mobiles (`world::placed`, `PlacedKind::Mobile`): an entity for each mobile of the map in
//! view whose cell lies near the land in view, drawn as any mobile is. The store holds the mobiles of every map and
//! source; whenever its revision, the map or the land chunks in view change, the mirror spawns the entities of the
//! mobiles that came near the view, despawns those of the mobiles that left it or were removed, and updates in place
//! those of the mobiles moved or changed. A mobile far from the view is data alone until the view comes near again.

use std::collections::{BTreeMap, HashMap};

use bevy::prelude::*;

use crate::prelude::*;
use crate::render::assets::tile_atlas::AtlasCells;
use crate::render::scene::{SceneStateData, VisibleLandChunkTarget, VisibleLandChunkTargets};
use crate::render::terrain::TILE_NUM_PER_CHUNK_DIM;
use crate::world::mobile_motion::MobileMotion;
use crate::world::placed::{PlacedId, PlacedKind, PlacedObject, PlacedObjects, PlacedObjectsRes};
use super::ceiling::MobileCeilingCache;
use super::draw::{MobileAppearance, MobileHeldClip, MobileShownLayers};
use super::ground::MobileGroundCache;
use super::pace::MobileCycleClock;
use super::{MobileClipChoice, MobileOnMap};

/// How far past the land chunks in view the mobiles are mirrored, in chunks of `TILE_NUM_PER_CHUNK_DIM` cells: a
/// mobile just out of view keeps its entity, so one at the edge is not spawned again at every step of the view.
pub const MOBILE_MIRROR_MARGIN_CHUNKS: u32 = 1;

/// A mobile mirrored from the store, by its id there.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlacedMobile(pub PlacedId);

/// The entity of a mobile mirrored, and the object it shows.
#[derive(Clone, Copy, Debug)]
struct Mirrored {
    entity: Entity,
    object: PlacedObject,
}

/// The mobiles mirrored, by their id in the store, and what the mirror last followed.
#[derive(Resource, Default)]
pub struct MobileMirror {
    mirrored: HashMap<PlacedId, Mirrored>,
    /// The store's revision, the map and the land chunks in view the mirror last followed; none before it first ran.
    followed: Option<(u64, u32, Vec<VisibleLandChunkTarget>)>,
}

impl MobileMirror {
    /// How many mobiles are mirrored (`status.mobiles.mirrored`).
    pub fn len(&self) -> usize {
        self.mirrored.len()
    }
}

/// The cells of the land chunk `target` and of `margin_chunks` chunks more on every side, from the map's first cell on:
/// with `MOBILE_MIRROR_MARGIN_CHUNKS`, the cells near it.
fn chunk_cells(target: &VisibleLandChunkTarget, margin_chunks: u32) -> AtlasCells {
    let margin = UVec2::splat(margin_chunks * TILE_NUM_PER_CHUNK_DIM);
    let first = UVec2::new(target.gx, target.gy) * TILE_NUM_PER_CHUNK_DIM;
    let last = first + UVec2::splat(target.scale * TILE_NUM_PER_CHUNK_DIM) - UVec2::ONE;
    AtlasCells::new(first.saturating_sub(margin), last + margin)
}

/// Whether the cell `cell` of the map `map_id` lies on the land chunks in view `view`, not in the margin past them.
pub(super) fn in_view(view: &[VisibleLandChunkTarget], map_id: u32, cell: UVec2) -> bool {
    view.iter().any(|target| target.map_id == map_id && chunk_cells(target, 0).contains(cell))
}

/// The objects without tiles of `placed` that are `wanted`, on the map `map_id` near the land chunks in view `view`
/// (`chunk_cells` with `margin_chunks`), by id.
pub(crate) fn tileless_near_view(placed: &PlacedObjects, map_id: u32, view: &[VisibleLandChunkTarget],
    margin_chunks: u32, wanted: impl Fn(&PlacedKind) -> bool) -> BTreeMap<PlacedId, PlacedObject> {
    view.iter().filter(|target| target.map_id == map_id)
        .flat_map(|target| placed.tileless_in(map_id, chunk_cells(target, margin_chunks)))
        .filter(|(_, object)| wanted(&object.kind))
        .map(|(id, object)| (id, *object))
        .collect()
}

/// The mobiles of `placed` on the map `map_id` near the land chunks in view `view`, by id.
fn mobiles_near_view(placed: &PlacedObjects, map_id: u32, view: &[VisibleLandChunkTarget])
    -> BTreeMap<PlacedId, PlacedObject> {
    tileless_near_view(placed, map_id, view, MOBILE_MIRROR_MARGIN_CHUNKS,
        |kind| matches!(kind, PlacedKind::Mobile { .. }))
}

/// What the mirror changes to show the mobiles near the view, each list in id order.
#[derive(Debug, Default, PartialEq, Eq)]
struct MirrorChanges {
    /// Near and not mirrored yet.
    spawn: Vec<(PlacedId, PlacedObject)>,
    /// Near and mirrored as another object: moved or changed.
    update: Vec<(PlacedId, PlacedObject)>,
    /// Mirrored and no longer near, or no longer in the store.
    despawn: Vec<PlacedId>,
}

/// The changes that make the mobiles `mirrored` the mobiles `near` the view.
fn mirror_changes(near: &BTreeMap<PlacedId, PlacedObject>, mirrored: &HashMap<PlacedId, Mirrored>) -> MirrorChanges {
    let mut changes = MirrorChanges::default();
    for (&id, &object) in near {
        match mirrored.get(&id) {
            None => changes.spawn.push((id, object)),
            Some(shown) if shown.object != object => changes.update.push((id, object)),
            Some(_) => {}
        }
    }
    changes.despawn = mirrored.keys().filter(|id| !near.contains_key(id)).copied().collect();
    changes.despawn.sort_unstable();
    changes
}

/// The components of the mirrored mobile `object`, `id` in the store: drawn as the player's mobile is, on its map
/// only, standing, held at its point of its standing clip (its clock never runs), so every capture of it shows the
/// same frame. None for another kind.
fn mirrored_mobile(id: PlacedId, object: &PlacedObject) -> Option<impl Bundle> {
    let PlacedKind::Mobile { body, facing, mount, clip_secs } = object.kind else {
        return None;
    };
    let appearance = MobileAppearance { body: u32::from(body), mount_body: (mount != 0).then_some(u32::from(mount)) };
    Some((PlacedMobile(id), MobileOnMap { map_id: u32::from(object.map_id) },
        Transform::from_translation(UOVec4::new(object.x, object.y, object.z, 0).to_bevy_vec3_ignore_map()),
        MobileMotion::standing(facing, clip_secs.get()), appearance, MobileHeldClip, MobileClipChoice::default(),
        MobileCycleClock::default(), MobileShownLayers::default(), MobileCeilingCache::default(),
        MobileGroundCache::default()))
}

/// Keeps the mirror in step with the store's mobiles near the view (see the module), when the store's revision, the
/// map or the land chunks in view have changed. A changed mobile takes all its components again, as the player's
/// mobile does when its appearance changes.
pub fn sys_mirror_placed_mobiles(
    mut commands: Commands,
    placed: Res<PlacedObjectsRes>,
    scene_state: Res<SceneStateData>,
    view: Res<VisibleLandChunkTargets>,
    mut mirror: ResMut<MobileMirror>,
) {
    let (revision, map_id) = (placed.0.revision(), scene_state.map_id);
    if mirror.followed.as_ref().is_some_and(|(followed_revision, followed_map, followed_view)|
        (*followed_revision, *followed_map) == (revision, map_id) && *followed_view == view.targets) {
        return;
    }
    mirror.followed = Some((revision, map_id, view.targets.clone()));
    let changes = mirror_changes(&mobiles_near_view(&placed.0, map_id, &view.targets), &mirror.mirrored);
    if changes == MirrorChanges::default() {
        return;
    }
    for id in &changes.despawn {
        if let Some(gone) = mirror.mirrored.remove(id) {
            commands.entity(gone.entity).try_despawn();
        }
    }
    for &(id, object) in &changes.update {
        if let (Some(shown), Some(bundle)) = (mirror.mirrored.get_mut(&id), mirrored_mobile(id, &object)) {
            commands.entity(shown.entity).try_insert(bundle);
            shown.object = object;
        }
    }
    for &(id, object) in &changes.spawn {
        if let Some(bundle) = mirrored_mobile(id, &object) {
            let entity = commands.spawn(bundle).id();
            mirror.mirrored.insert(id, Mirrored { entity, object });
        }
    }
    console_logger::one(LogSev::Debug, LogAbout::Renderer, &format!("Mobile mirror: {} spawned, {} updated, {} \
        despawned; {} mobiles of the store mirrored near the view on map {map_id}.", changes.spawn.len(),
        changes.update.len(), changes.despawn.len(), mirror.len()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;
    use crate::world::placed::tests::{item, mobile, store_of_map};
    use crate::world::placed::{ClipSecs, PlacedChange};

    const MAP_SIDE: u32 = 4096;
    const ITEM_COUNT: u32 = 0x4000;
    const CHUNK: u16 = TILE_NUM_PER_CHUNK_DIM as u16;
    const MARGIN: u16 = (MOBILE_MIRROR_MARGIN_CHUNKS * TILE_NUM_PER_CHUNK_DIM) as u16;
    const BODY: u16 = 400;

    /// The land chunk of scale `scale` from the chunk (`gx`, `gy`) of map 0.
    fn chunk(gx: u32, gy: u32, scale: u32) -> VisibleLandChunkTarget {
        VisibleLandChunkTarget { map_id: 0, gx, gy, scale }
    }

    fn ids(near: &BTreeMap<PlacedId, PlacedObject>) -> Vec<PlacedId> {
        near.keys().copied().collect()
    }

    /// The mobiles near the view are those of its map on the cells of its chunks or of their margin, any chunk's
    /// scale, the margin stopping at the map's first cell.
    #[test]
    fn the_mobiles_near_the_view_are_its_maps_on_its_chunks_and_their_margin() {
        let mut placed = store_of_map(MAP_SIDE, ITEM_COUNT);
        // The chunk (3, 4) of scale 2 covers the cells 96..=159 and 128..=191.
        let (first_x, first_y, last_x, last_y) = (3 * CHUNK, 4 * CHUNK, 5 * CHUNK - 1, 6 * CHUNK - 1);
        let [inside, west_margin, south_east_margin] = [(first_x, first_y), (first_x - MARGIN, last_y),
            (last_x + MARGIN, last_y + MARGIN)].map(|(x, y)| placed.place(mobile(0, x, y, 0, BODY)).unwrap());
        let [_past_west, _past_south] = [(first_x - MARGIN - 1, first_y), (last_x, last_y + MARGIN + 1)]
            .map(|(x, y)| placed.place(mobile(0, x, y, 0, BODY)).unwrap());
        placed.place(item(0, first_x, first_y, 0, 1)).unwrap();
        let view = [chunk(3, 4, 2)];
        assert_eq!(ids(&mobiles_near_view(&placed, 0, &view)), [inside, west_margin, south_east_margin]);
        assert!(mobiles_near_view(&placed, 1, &view).is_empty(), "the view's chunks are of map 0");
        assert!(mobiles_near_view(&placed, 0, &[]).is_empty());

        // The first chunk's margin stops at the map's first cell.
        let corner = placed.place(mobile(0, 0, 0, 0, BODY)).unwrap();
        assert_eq!(ids(&mobiles_near_view(&placed, 0, &[chunk(0, 0, 1)])), [corner]);
        // Two chunks near the same mobile give it once.
        assert_eq!(ids(&mobiles_near_view(&placed, 0, &[chunk(3, 4, 1), chunk(4, 4, 1)])), [inside, west_margin]);
    }

    /// A cell is in view on its map's chunks alone, of any scale, not in their margin.
    #[test]
    fn a_cell_is_in_view_on_the_chunks_not_their_margin() {
        let view = [chunk(3, 4, 2)];
        let cell = |x: u16, y: u16| UVec2::new(u32::from(x), u32::from(y));
        assert!(in_view(&view, 0, cell(3 * CHUNK, 4 * CHUNK)) && in_view(&view, 0, cell(5 * CHUNK - 1, 6 * CHUNK - 1)));
        assert!(!in_view(&view, 0, cell(3 * CHUNK - 1, 4 * CHUNK)), "the margin west");
        assert!(!in_view(&view, 0, cell(5 * CHUNK - 1, 6 * CHUNK)), "the margin south");
        assert!(!in_view(&view, 1, cell(3 * CHUNK, 4 * CHUNK)), "another map");
    }

    /// The mirror spawns the mobiles near and not mirrored, despawns those mirrored and no longer near, and updates
    /// those mirrored as another object, each in id order.
    #[test]
    fn the_changes_spawn_what_came_near_despawn_what_left_and_update_what_changed() {
        let id = |raw| PlacedId::new(raw).unwrap();
        let shown = |object| Mirrored { entity: Entity::PLACEHOLDER, object };
        let (kept, moved, left, gone, came) = (id(1), id(2), id(3), id(4), id(5));
        let walker = mobile(0, 10, 10, 0, BODY);
        let mirrored = HashMap::from([(kept, shown(walker)), (moved, shown(walker)), (gone, shown(walker)),
            (left, shown(walker))]);
        let stepped = PlacedObject { x: 11, ..walker };
        let near = BTreeMap::from([(came, walker), (kept, walker), (moved, stepped)]);
        assert_eq!(mirror_changes(&near, &mirrored),
            MirrorChanges { spawn: vec![(came, walker)], update: vec![(moved, stepped)], despawn: vec![left, gone] });
        assert_eq!(mirror_changes(&BTreeMap::new(), &HashMap::new()), MirrorChanges::default());
    }

    /// The store of the world `world`.
    fn store(world: &mut World) -> &mut PlacedObjects {
        &mut world.resource_mut::<PlacedObjectsRes>().into_inner().0
    }

    /// The mobiles mirrored in `world`, by id.
    fn mirrored(world: &mut World) -> Vec<(PlacedId, Entity)> {
        let mut found = world.query::<(Entity, &PlacedMobile)>().iter(world).map(|(entity, mobile)| (mobile.0, entity))
            .collect::<Vec<_>>();
        found.sort_unstable();
        found
    }

    fn sync(world: &mut World) {
        world.run_system_once(sys_mirror_placed_mobiles).unwrap();
    }

    /// Through the system: a mobile is mirrored while near the view and on its map, moved in place, despawned when
    /// moved away or removed and mirrored again by a new entity when it comes back; one placed turned, mounted and
    /// held later is mirrored so.
    #[test]
    fn the_mirror_follows_the_store_the_map_and_the_view() {
        let mut world = World::new();
        let mut placed = store_of_map(MAP_SIDE, ITEM_COUNT);
        let [walker, rider] = [(100, 100), (110, 120)].map(|(x, y)| placed.place(mobile(0, x, y, 5, BODY)).unwrap());
        world.insert_resource(PlacedObjectsRes(placed));
        world.insert_resource(SceneStateData { map_id: 0 });
        world.insert_resource(VisibleLandChunkTargets { targets: vec![chunk(3, 3, 1)] });
        world.init_resource::<MobileMirror>();
        sync(&mut world);
        let first = mirrored(&mut world);
        assert_eq!(first.iter().map(|(id, _)| *id).collect::<Vec<_>>(), [walker, rider]);
        let (walker_entity, rider_entity) = (first[0].1, first[1].1);
        let translation = |world: &World, entity| world.get::<Transform>(entity).unwrap().translation;
        assert_eq!(translation(&world, rider_entity), UOVec4::new(110, 120, 5, 0).to_bevy_vec3_ignore_map());
        assert!(world.get::<MobileHeldClip>(rider_entity).is_some());
        assert_eq!(world.get::<MobileOnMap>(rider_entity).map(|on_map| on_map.map_id), Some(0));

        // Moved within the view: the same entity, at its new place.
        store(&mut world).move_to(walker, 0, 101, 100, 0).unwrap();
        sync(&mut world);
        assert_eq!(mirrored(&mut world), first);
        assert_eq!(translation(&world, walker_entity), UOVec4::new(101, 100, 0, 0).to_bevy_vec3_ignore_map());

        // Far away, then back: despawned, then mirrored by a new entity.
        store(&mut world).move_to(walker, 0, 2000, 2000, 0).unwrap();
        sync(&mut world);
        assert_eq!(mirrored(&mut world), [(rider, rider_entity)]);
        assert!(world.get_entity(walker_entity).is_err());
        store(&mut world).move_to(walker, 0, 100, 100, 0).unwrap();
        sync(&mut world);
        let back = mirrored(&mut world);
        assert_eq!(back.len(), 2);
        assert_ne!(back[0].1, walker_entity);

        // Removed: despawned. Placed turned, mounted and held later: mirrored so.
        let pose = PlacedKind::Mobile { body: BODY, facing: 3, mount: 200, clip_secs: ClipSecs::new(0.25) };
        let turned = PlacedObject { kind: pose, ..mobile(0, 105, 105, 0, BODY) };
        let changes = vec![PlacedChange::Remove(rider), PlacedChange::Place(turned)];
        let turned = store(&mut world).apply(changes).unwrap()[0];
        sync(&mut world);
        let now = mirrored(&mut world);
        assert_eq!(now.iter().map(|(id, _)| *id).collect::<Vec<_>>(), [walker, turned]);
        assert!(world.get_entity(rider_entity).is_err());
        let motion = *world.get::<MobileMotion>(now[1].1).unwrap();
        assert_eq!((motion.facing, motion.clip_secs()), (3, 0.25));
        assert_eq!(world.get::<MobileAppearance>(now[1].1).unwrap().mount_body, Some(200));

        // The view leaves: every mobile despawned. On another map, none of map 0 is mirrored.
        world.resource_mut::<VisibleLandChunkTargets>().targets = vec![chunk(60, 60, 1)];
        sync(&mut world);
        assert!(mirrored(&mut world).is_empty() && world.resource::<MobileMirror>().len() == 0);
        world.resource_mut::<VisibleLandChunkTargets>().targets = vec![chunk(3, 3, 1)];
        world.resource_mut::<SceneStateData>().map_id = 1;
        sync(&mut world);
        assert!(mirrored(&mut world).is_empty());
        world.resource_mut::<SceneStateData>().map_id = 0;
        sync(&mut world);
        assert_eq!(mirrored(&mut world).len(), 2);
    }

    /// While neither the store's revision, the map nor the view changes, the mirror does not look at the store: a
    /// mobile it forgot behind its back is mirrored again only once one of them changes.
    #[test]
    fn the_mirror_looks_at_the_store_only_when_what_it_follows_changes() {
        let mut world = World::new();
        let mut placed = store_of_map(MAP_SIDE, ITEM_COUNT);
        placed.place(mobile(0, 100, 100, 5, BODY)).unwrap();
        world.insert_resource(PlacedObjectsRes(placed));
        world.insert_resource(SceneStateData { map_id: 0 });
        world.insert_resource(VisibleLandChunkTargets { targets: vec![chunk(3, 3, 1)] });
        world.init_resource::<MobileMirror>();
        sync(&mut world);
        let first = mirrored(&mut world);
        assert_eq!(first.len(), 1);
        // A look at the store would spawn the forgotten mobile again.
        world.resource_mut::<MobileMirror>().mirrored.clear();
        sync(&mut world);
        assert_eq!(mirrored(&mut world), first, "nothing changed: no look");
        // A new revision, here of an item: it looks, and mirrors the mobile by a second entity.
        store(&mut world).place(item(0, 100, 100, 0, 1)).unwrap();
        sync(&mut world);
        assert_eq!(mirrored(&mut world).len(), 2);
    }
}
