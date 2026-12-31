//! The mirror of the store's effects (`world::placed`, `PlacedKind::Effect`): those near the land in view play, as
//! requests do (`requests`), again and again. A row, as an effect of the store is called here, starts when it comes
//! near the view; from then on it starts anew at each of its intervals, or without one as soon as it is over. A row
//! that is far from the view, on another map, changed or removed is taken away at once. While the items stand still
//! (`world_rendering.animate_static_items`), so do the rows.

use std::collections::BTreeMap;
use std::time::Duration;

use bevy::prelude::*;

use super::requests::{ActiveEffects, Hold, LoopEnd, PlayOptions};
use crate::prelude::*;
use crate::render::mobiles::mirror::tileless_near_view;
use crate::render::scene::{SceneStateData, VisibleLandChunkTarget, VisibleLandChunkTargets};
use crate::render::view::footprint::FreeCameraFootprint;
use crate::world::effect_request::EffectRequest;
use crate::world::placed::{
    EFFECT_INTERVAL_SECS, PlacedEffect, PlacedId, PlacedKind, PlacedObject, PlacedObjects, PlacedObjectsRes,
};
use crate::world::player::Player;

/// How far past the land chunks in view the rows play, in chunks of `TILE_NUM_PER_CHUNK_DIM` cells, so that one at the
/// edge does not start again at every step of the view.
const PLACED_EFFECT_MARGIN_CHUNKS: u32 = 1;
/// How many rows play at once: those nearest to the middle of the view.
const MAX_PLACED_EFFECTS: usize = 64;
/// How many starts of a row play at once: past it the next ones are left out.
const MAX_STARTS_OF_ONE_ROW: usize = 4;

/// A row that plays.
struct Row {
    object: PlacedObject,
    request: EffectRequest,
    loop_end: LoopEnd,
    /// From one start to the next; `None` when it starts again as soon as it is over.
    every: Option<Duration>,
    /// The time from which it may start again.
    next_start: Duration,
}

impl Row {
    /// That of `object`, to start at the time `now`; `None` when it is no effect.
    fn new(object: PlacedObject, now: Duration) -> Option<Self> {
        let PlacedKind::Effect(PlacedEffect { every, flight, .. }) = object.kind else { return None };
        let every = every.map(|every| Duration::from_secs_f32(every.get()));
        let loop_end = match (every, flight) {
            (Some(every), _) => LoopEnd::After(every),
            (None, Some(_)) => LoopEnd::OnePass,
            (None, None) => LoopEnd::Never,
        };
        Some(Self { object, request: EffectRequest::of_placed(&object)?, loop_end, every, next_start: now })
    }
}

/// The rows that play.
#[derive(Resource, Default)]
pub(super) struct EffectMirror {
    rows: BTreeMap<PlacedId, Row>,
    /// What the rows were last chosen by: the store's revision, the map and the land chunks in view. `None` before the
    /// mirror first ran.
    followed: Option<(u64, Option<u32>, Vec<VisibleLandChunkTarget>)>,
    /// Whether the rows stand still.
    still: bool,
}

impl EffectMirror {
    /// How many rows play.
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Makes the rows those of `near`, by id: the others, and those that are another object now, are taken away; the
    /// new ones are to start at the time `now`.
    fn choose(&mut self, near: &BTreeMap<PlacedId, PlacedObject>, now: Duration, active: &mut ActiveEffects) {
        self.rows.retain(|id, row| {
            let stays = near.get(id) == Some(&row.object);
            if !stays {
                active.remove_placed(*id);
            }
            stays
        });
        for (&id, &object) in near {
            if !self.rows.contains_key(&id)
                && let Some(row) = Row::new(object, now)
            {
                self.rows.insert(id, row);
            }
        }
    }

    /// Starts the rows whose turn it is at the time `now`, all of them anew when `still` is not what it was. One that
    /// stands still starts once.
    fn start(&mut self, now: Duration, still: bool, active: &mut ActiveEffects) {
        if std::mem::replace(&mut self.still, still) != still {
            for (&id, row) in &mut self.rows {
                active.remove_placed(id);
                row.next_start = now;
            }
        }
        for (&id, row) in self.rows.iter_mut().filter(|(_, row)| row.next_start <= now) {
            let every = row.every.filter(|_| !still);
            let has_room = active.placed_has_room(id, if every.is_some() { MAX_STARTS_OF_ONE_ROW } else { 1 });
            if has_room {
                let hold = still.then_some(Hold::Still);
                active.play_placed(id, row.request, PlayOptions { hold, loop_end: row.loop_end, ..default() });
            }
            match every {
                // The starts there was no room for, and those missed in a time without frames, are left out.
                Some(every) => {
                    let next_start = row.next_start + every;
                    row.next_start = if next_start > now { next_start } else { now + every };
                }
                None if has_room => row.next_start = now + Duration::from_secs_f32(*EFFECT_INTERVAL_SECS.start()),
                None => {}
            }
        }
    }
}

/// The effects of `placed` on the map `map_id` near the land chunks in view `view`, by id: at most
/// `MAX_PLACED_EFFECTS`, those nearest to the cell `middle`, of equally near ones those placed first. A flight counts
/// by the cell it starts from.
fn effects_near_view(placed: &PlacedObjects, map_id: u32, view: &[VisibleLandChunkTarget], middle: UVec2)
    -> BTreeMap<PlacedId, PlacedObject> {
    let is_effect = |kind: &PlacedKind| matches!(kind, PlacedKind::Effect(_));
    let near = tileless_near_view(placed, map_id, view, PLACED_EFFECT_MARGIN_CHUNKS, is_effect);
    if near.len() <= MAX_PLACED_EFFECTS {
        return near;
    }
    let mut nearest_first: Vec<_> = near.into_iter().collect();
    nearest_first.sort_by_key(|(_, object)| {
        UVec2::new(object.x.into(), object.y.into()).as_ivec2().distance_squared(middle.as_ivec2())
    });
    nearest_first.into_iter().take(MAX_PLACED_EFFECTS).collect()
}

/// Chooses the rows again when the store, the map or the land chunks in view have changed, and starts those whose turn
/// it is.
pub(super) fn sys_mirror_placed_effects(
    time: Res<Time>,
    settings: Res<Settings>,
    placed: Res<PlacedObjectsRes>,
    scene: Res<SceneStateData>,
    view: Res<VisibleLandChunkTargets>,
    player: Query<&Player>,
    free_camera: Option<Res<FreeCameraFootprint>>,
    mut mirror: ResMut<EffectMirror>,
    mut active: ResMut<ActiveEffects>,
) {
    let Some(player_cell) = player.single().ok().and_then(|player| player.current_pos) else { return };
    // None plays while the player's map is not the one that is drawn.
    let map_id = Some(u32::from(player_cell.m)).filter(|&map_id| map_id == scene.map_id);
    let (now, revision) = (time.elapsed(), placed.0.revision());
    let is_followed = mirror.followed.as_ref().is_some_and(|(followed_revision, followed_map, followed_view)| {
        (*followed_revision, *followed_map) == (revision, map_id) && *followed_view == view.targets
    });
    if !is_followed {
        let player_cell = UVec2::new(player_cell.x.into(), player_cell.y.into());
        let middle = free_camera.map_or(player_cell, |footprint| footprint.0.middle());
        let near = map_id.map_or_else(BTreeMap::new, |id| effects_near_view(&placed.0, id, &view.targets, middle));
        mirror.choose(&near, now, &mut active);
        mirror.followed = Some((revision, map_id, view.targets.clone()));
    }
    mirror.start(now, !settings.world_rendering.animate_static_items, &mut active);
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::super::requests::tests::{EFFECT, ITEM, MAP, Scene};
    use super::*;
    use crate::render::terrain::TILE_NUM_PER_CHUNK_DIM;
    use crate::settings::bundled_settings;
    use crate::world::coords::UOVec4;
    use crate::world::placed::tests::{item, placed_effect, store_of_map};
    use crate::world::placed::{EffectInterval, PlacedFlight};

    const MAP_SIDE: u32 = 4096;
    const ITEM_COUNT: u32 = 0x4000;
    const CHUNK: u16 = TILE_NUM_PER_CHUNK_DIM as u16;
    const MARGIN: u16 = PLACED_EFFECT_MARGIN_CHUNKS as u16 * CHUNK;
    /// A particle effect that loops.
    const LOOPING: PlacedEffect =
        PlacedEffect { effect: 0, parteffect: EFFECT, duration: 0, render_mode: 0, every: None, flight: None };
    /// One that is over soon.
    const BRIEF: PlacedEffect = PlacedEffect { duration: 4, ..LOOPING };

    /// The land chunk from the chunk (`gx`, `gy`) of the map.
    fn chunk(gx: u32, gy: u32) -> VisibleLandChunkTarget {
        VisibleLandChunkTarget { map_id: MAP.into(), gx, gy, scale: 1 }
    }

    fn every(secs: f32, effect: PlacedEffect) -> PlacedEffect {
        PlacedEffect { every: Some(EffectInterval::new(secs)), ..effect }
    }

    /// The rows near the view are the effects of its map on the cells of its chunks or of their margin, a flight by
    /// the cell it starts from.
    #[test]
    fn the_rows_are_the_effects_near_the_view() {
        let mut placed = store_of_map(MAP_SIDE, ITEM_COUNT);
        let (first, last) = (3 * CHUNK, 4 * CHUNK - 1);
        let flies = |x: i32| PlacedFlight { to: [x, 0, 0], speed: 7, explode_parteffect: None };
        let away = PlacedEffect { effect: ITEM, flight: Some(flies(500)), ..default() };
        let here = PlacedEffect { effect: ITEM, flight: Some(flies(-500)), ..default() };
        let near = [(first, LOOPING), (first - MARGIN, LOOPING), (last + MARGIN, LOOPING), (last, away)]
            .map(|(x, effect)| placed.place(placed_effect(MAP, x, first, 0, effect)).unwrap());
        for (x, effect) in [(first - MARGIN - 1, LOOPING), (last + MARGIN + 1, LOOPING), (last + 500, here)] {
            placed.place(placed_effect(MAP, x, first, 0, effect)).unwrap();
        }
        placed.place(item(MAP, first, first, 0, 1)).unwrap();
        let rows = |map_id, view: &[VisibleLandChunkTarget]| {
            effects_near_view(&placed, map_id, view, UVec2::ZERO).into_keys().collect::<Vec<_>>()
        };
        assert_eq!(rows(MAP.into(), &[chunk(3, 3)]), near);
        assert!(rows(1, &[chunk(3, 3)]).is_empty() && rows(MAP.into(), &[]).is_empty());
    }

    /// Of more rows than may play those nearest to the middle of the view do, and of equally near ones the first.
    #[test]
    fn at_most_the_nearest_rows_play() {
        let mut placed = store_of_map(MAP_SIDE, ITEM_COUNT);
        let mut place = |x| placed.place(placed_effect(MAP, x, 10, 0, LOOPING)).unwrap();
        let far = place(31);
        let nearest: Vec<_> = (0..MAX_PLACED_EFFECTS - 2).map(|_| place(10)).collect();
        let [west, _east, _east_too] = [8, 12, 12].map(&mut place);
        let nearer = place(11);
        let rows = |middle| effects_near_view(&placed, MAP.into(), &[chunk(0, 0)], middle);
        let expected: BTreeMap<_, _> = nearest.iter().chain([&west, &nearer])
            .map(|&id| (id, *placed.get(id).unwrap())).collect();
        assert_eq!(rows(UVec2::new(10, 10)), expected);
        assert!(rows(UVec2::new(40, 10)).contains_key(&far));
    }

    /// Runs the mirror of the row `object` for a time, in steps.
    struct Play {
        scene: Scene,
        mirror: EffectMirror,
        now: Duration,
        still: bool,
    }

    const STEP_MS: u32 = 50;
    const ID: u64 = 1;

    impl Play {
        fn new(effect: PlacedEffect) -> Self {
            let mut play = Self { scene: Scene::new(), mirror: default(), now: Duration::ZERO, still: false };
            play.choose(&[(ID, effect)]);
            play
        }

        fn choose(&mut self, rows: &[(u64, PlacedEffect)]) {
            let near = rows.iter()
                .map(|&(raw, effect)| (PlacedId::new(raw).unwrap(), placed_effect(MAP, 10, 10, 0, effect))).collect();
            self.mirror.choose(&near, self.now, &mut self.scene.active);
        }

        fn step(&mut self) {
            self.mirror.start(self.now, self.still, &mut self.scene.active);
            self.scene.load();
            self.scene.step(STEP_MS);
            self.now += Duration::from_millis(STEP_MS.into());
        }

        /// The ages of what plays for the row after `time_ms` more, in milliseconds, the oldest first.
        fn after(&mut self, time_ms: u32) -> Vec<u128> {
            (0..time_ms / STEP_MS).for_each(|_| self.step());
            self.ages(ID)
        }

        fn ages(&self, raw: u64) -> Vec<u128> {
            let id = PlacedId::new(raw).unwrap();
            self.scene.placed_ages(id).into_iter().map(|(age, _)| age.as_millis()).collect()
        }
    }

    #[test]
    fn a_row_without_an_interval_plays_on_or_starts_again_when_it_is_over() {
        assert_eq!(Play::new(LOOPING).after(20_000), [20_000]);

        let mut brief = Play::new(BRIEF);
        let mut begins = Vec::new();
        for _ in 0..100 {
            if brief.after(STEP_MS) == [u128::from(STEP_MS)] {
                begins.push(brief.now);
            }
        }
        assert!(begins.len() > 2, "{begins:?}");
        let shortest = Duration::from_secs_f32(*EFFECT_INTERVAL_SECS.start());
        assert!(begins.windows(2).all(|pair| pair[1] - pair[0] >= shortest), "{begins:?}");
    }

    /// A start plays to its end beside the next ones, at most `MAX_STARTS_OF_ONE_ROW` of them.
    #[test]
    fn a_row_with_an_interval_starts_at_each() {
        // It loops for its interval, then its last particles go while the next start plays.
        let mut play = Play::new(every(1.0, LOOPING));
        assert_eq!(play.after(1000), [1000]);
        assert_eq!(play.after(500), [1500, 500]);
        let mut brief = Play::new(every(5.0, BRIEF));
        assert_eq!(brief.after(4900), [], "it is over, and its next start is to come");
        assert_eq!(brief.after(200), [100]);
        // 20 s long, asked for every second.
        let mut long = Play::new(every(1.0, PlacedEffect { duration: u8::MAX, ..LOOPING }));
        assert_eq!(long.after(10_000), [10_000, 9000, 8000, 7000]);
        assert_eq!(long.scene.placed_ages(PlacedId::new(ID).unwrap()).len(), MAX_STARTS_OF_ONE_ROW);
    }

    /// The starts that a time without frames has missed do not come all at once after it.
    #[test]
    fn missed_starts_are_left_out() {
        let mut play = Play::new(every(1.0, BRIEF));
        play.after(100);
        play.now += Duration::from_secs(100);
        assert_eq!(play.after(STEP_MS).last(), Some(&STEP_MS.into()));
        assert!(play.after(800).iter().all(|&age| age > 800), "the next one is to come");
    }

    #[test]
    fn a_row_changed_or_gone_is_taken_away_and_the_others_play_on() {
        let mut play = Play::new(LOOPING);
        play.choose(&[(ID, LOOPING), (2, every(1.0, LOOPING))]);
        play.after(1500);
        assert_eq!((play.ages(ID), play.ages(2), play.mirror.len()), (vec![1500], vec![1500, 500], 2));
        play.choose(&[(ID, LOOPING), (2, every(3.0, LOOPING)), (3, LOOPING)]);
        assert_eq!((play.ages(ID), play.ages(2)), (vec![1500], vec![]));
        play.after(500);
        assert_eq!((play.ages(ID), play.ages(2), play.ages(3)), (vec![2000], vec![500], vec![500]));
        play.choose(&[(ID, LOOPING)]);
        assert_eq!((play.ages(ID), play.ages(2), play.ages(3), play.mirror.len()), (vec![2000], vec![], vec![], 1));
    }

    /// While the items stand still, a row is one start held at one age, whatever its interval.
    #[test]
    fn a_row_stands_still_with_the_items() {
        for effect in [LOOPING, BRIEF, every(0.5, LOOPING)] {
            let mut play = Play::new(effect);
            play.after(1000);
            play.still = true;
            play.after(5000);
            let id = PlacedId::new(ID).unwrap();
            assert_eq!(play.scene.placed_ages(id), [(Duration::ZERO, true)], "{effect:?}");
            play.still = false;
            play.step();
            assert_eq!(play.scene.placed_ages(id), [(Duration::from_millis(STEP_MS.into()), false)], "{effect:?}");
        }
    }

    /// Through the system: the rows follow the view, the store and the player's map, and those chosen stay while
    /// nothing of these changes.
    #[test]
    fn the_mirror_follows_the_store_the_map_and_the_view() {
        let mut placed = store_of_map(MAP_SIDE, ITEM_COUNT);
        let [near, far] = [10, 2000].map(|x| placed.place(placed_effect(MAP, x, 10, 0, LOOPING)).unwrap());
        let mut world = World::new();
        world.insert_resource(bundled_settings());
        world.insert_resource(PlacedObjectsRes(placed));
        world.insert_resource(SceneStateData { map_id: MAP.into() });
        world.insert_resource(VisibleLandChunkTargets { targets: vec![chunk(0, 0)] });
        world.init_resource::<Time>();
        world.init_resource::<EffectMirror>();
        world.init_resource::<ActiveEffects>();
        let cell = |map| Some(UOVec4::new(10, 10, 0, map));
        let player = world.spawn(Player { current_pos: cell(MAP), prev_rendered_pos: None }).id();
        let rows = |world: &mut World| {
            world.run_system_once(sys_mirror_placed_effects).unwrap();
            let rows: Vec<_> = world.resource::<EffectMirror>().rows.keys().copied().collect();
            assert_eq!(world.resource::<ActiveEffects>().waiting(), rows.len(), "each has started once");
            rows
        };
        assert_eq!(rows(&mut world), [near]);
        assert_eq!(rows(&mut world), [near]);
        world.resource_mut::<VisibleLandChunkTargets>().targets = vec![chunk(2000 / u32::from(CHUNK), 0)];
        assert_eq!(rows(&mut world), [far]);
        world.resource_mut::<PlacedObjectsRes>().0.remove(far).unwrap();
        assert_eq!(rows(&mut world), []);
        world.resource_mut::<VisibleLandChunkTargets>().targets = vec![chunk(0, 0)];
        assert_eq!(rows(&mut world), [near]);
        // On the way to another map.
        world.get_mut::<Player>(player).unwrap().current_pos = cell(MAP + 1);
        assert_eq!(rows(&mut world), []);
        world.get_mut::<Player>(player).unwrap().current_pos = cell(MAP);
        assert_eq!(rows(&mut world), [near]);
    }
}
