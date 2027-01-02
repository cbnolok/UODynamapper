//! The effects played by request (`world::effect_request`), and those the store of placed objects has (`mirror`): what
//! each shows is loaded in the background, then its particles, or the pictures of its Classic form (`frames`), run here
//! from their start to their end, on a cell, on a mobile or in flight. They are drawn with the effects of the map
//! (`world`).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use effect_player::clock::{self, EffectClock};
use effect_player::flatten::{EffectBox, FlatSpan};
use effect_player::textures::TextureLayers;
use effect_player::variant::{OneShot, PreparedVariant, WARM_UP_MS};

use super::frame::{EFFECT_COPY_HAS_CEILING, EffectCopy, EffectFrame};
use super::frames::{EffectFrames, FrameSources, FrameSourcesParam, PicturePose};
use super::items::part_offset;
use super::load::{EffectAssetsState, effect_style};
use super::pass::EffectsDrawReady;
use super::world::{CELL_TO_UPRIGHT_PLANE, DrawnPart, EffectId, EffectView, upright_offset};
use crate::app::background::{Priority, Task, TaskPoll, background_pool};
use crate::content::MapPlanesRes;
use crate::prelude::*;
use crate::render::mobiles::ceiling::{CeilingFinder, MobileCeilingCache};
use crate::render::mobiles::draw::{MOBILE_PRIORITY_Z_OFFSET, mobile_cave_flags, mobile_depth_cell};
use crate::render::mobiles::mirror::PlacedMobile;
use crate::render::scene::SceneStateData;
use crate::render::statics::static_placement::apply_cc_static_world_anchor_translation;
use crate::render::statics::static_source::StaticArtSourceState;
use crate::render::terrain::mesh_material::cave_lift_z;
use crate::render::view::camera::{DrawnCameraShift, PlayerCamera};
use crate::world::caves::CavesRes;
use crate::world::coords::{scale_bevy_units_to_uo_z, scale_uo_z_to_bevy_units};
use crate::world::effect_package::EffectPackage;
use crate::world::effect_request::{
    EffectEnd, EffectKind, EffectObject, EffectRequest, EffectShow, EffectStyle, EntryRef, Flight, FrameClock,
    FrameForm, resolve_request, screen_effect_units,
};
use crate::world::maps::map_z_band;
use crate::world::placed::{PlacedId, PlacedObjectsRes};
use crate::world::player::Player;
use crate::world::z_view::{ZViewCut, ZViewLimit};

/// How many requested effects play at once: past it the oldest goes.
pub(crate) const MAX_ACTIVE_EFFECTS: usize = 64;
/// The age at which a fixed effect stands still (`Hold::Still`): most show themselves by then. What begins later stands
/// still as long after its beginning.
const STILL_AGE: Duration = Duration::from_millis(500);
/// The first step of an effect held at its start, which shows nothing before it.
const FIRST_STEP: Duration = Duration::from_millis(1);
/// What of a long flight runs before the age it is held at: the particles from before are gone.
const HELD_FLIGHT_RUN: Duration = Duration::from_millis(WARM_UP_MS as u64);

/// An effect asked for; no two of a session are the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EffectHandle(pub u64);

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct PlayOptions {
    /// Shows it still, until it is cleared. Equal requests give equal pictures.
    pub hold: Option<Hold>,
    /// How long after it is loaded it starts.
    pub delay: Duration,
    pub loop_end: LoopEnd,
}

/// The age at which an effect is held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hold {
    /// This one. The delay and a flight count, and so does what follows the flight.
    At(Duration),
    /// A fixed effect at `STILL_AGE`, or at half its time when that is less; a flight halfway.
    Still,
}

/// When a fixed effect that shows again and again what it shows ends, if its request has no duration.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum LoopEnd {
    /// As its request says (`EffectRequest::frames_limit`, `EffectRequest::particles_limit`): particles that loop go on
    /// until they are cleared, but for those of an item, which end with one pass of its frames, as these do.
    #[default]
    AsRequested,
    /// Never. One that ends by itself ends as its request says, but one that shows nothing stays, so that it is not
    /// started again and again.
    Never,
    /// As its request says, and what would go on until it is cleared after this time.
    After(Duration),
    /// The same after one pass of its frames.
    OnePass,
}

/// The effects that play, or are to.
#[derive(Resource, Default)]
pub(crate) struct ActiveEffects {
    /// The oldest first.
    effects: Vec<ActiveEffect>,
    last_handle: u64,
    /// What they draw in this frame, for `world::sys_update_effects`.
    pub(super) drawn: Vec<DrawnPart>,
}

/// Who has an effect play.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum EffectOwner {
    /// Who asked for it: a script, a spell, the Effects window.
    Request,
    /// The store of placed objects, for this one of its objects.
    Placed(PlacedId),
}

struct ActiveEffect {
    owner: EffectOwner,
    handle: EffectHandle,
    request: EffectRequest,
    options: PlayOptions,
    state: EffectState,
}

enum EffectState {
    /// For the map it plays on to be drawn, for the pass or for the effects package.
    Waiting,
    Loading(EffectStyle, Task<Vec<StageScript>>),
    Playing(EffectStyle, Run),
}

/// A request with what it shows, loaded: a flight has a second one for what follows it.
struct StageScript {
    request: EffectRequest,
    frames: Option<EffectFrames>,
    /// When these stop (`EffectRequest::frames_limit`), and when the particles that loop do.
    frames_limit: Option<Duration>,
    particles_limit: Option<Duration>,
    /// The particles, and where each stands from the effect's place, right and up along the plane of upright art.
    parts: Vec<(PreparedVariant, Vec2)>,
}

impl StageScript {
    /// Changes its limits, which are those of its request, as `loop_end` says; `clock` is that of its frames.
    fn end_loops(&mut self, loop_end: LoopEnd, clock: &FrameClock) {
        let is_fixed = matches!(self.request.kind, EffectKind::AtCell | EffectKind::OnObject);
        if !is_fixed || self.request.duration != 0 {
            return;
        }
        match loop_end {
            LoopEnd::AsRequested => {}
            LoopEnd::Never => {
                let particles_loop = self.parts.iter().any(|(prepared, _)| prepared.is_looping());
                if particles_loop {
                    self.particles_limit = None;
                }
                if (particles_loop || self.parts.is_empty()) && !clock.plays_once() {
                    self.frames_limit = None;
                }
            }
            LoopEnd::After(time) => self.particles_limit = self.particles_limit.or(Some(time)),
            LoopEnd::OnePass => self.particles_limit = self.particles_limit.or(Some(clock.pass())),
        }
    }

    fn shows_nothing(&self) -> bool {
        self.frames.is_none() && self.parts.is_empty()
    }
}

impl ActiveEffects {
    /// Plays `request` as soon as it is loaded.
    pub(crate) fn play(&mut self, request: EffectRequest, options: PlayOptions) -> EffectHandle {
        if self.len() == MAX_ACTIVE_EFFECTS
            && let Some(oldest) = self.effects.iter().position(|effect| effect.owner == EffectOwner::Request)
        {
            self.effects.remove(oldest);
        }
        self.start(EffectOwner::Request, request, options)
    }

    /// Plays `request` for the placed object `id` as soon as it is loaded. The caller keeps to its own limits.
    pub(super) fn play_placed(&mut self, id: PlacedId, request: EffectRequest, options: PlayOptions) {
        self.start(EffectOwner::Placed(id), request, options);
    }

    fn start(&mut self, owner: EffectOwner, request: EffectRequest, options: PlayOptions) -> EffectHandle {
        self.last_handle += 1;
        let handle = EffectHandle(self.last_handle);
        let state = EffectState::Waiting;
        self.effects.push(ActiveEffect { owner, handle, request, options, state });
        handle
    }

    /// Takes a requested effect away at once; whether it was there.
    pub(crate) fn remove(&mut self, handle: EffectHandle) -> bool {
        self.take_away(|effect| effect.owner == EffectOwner::Request && effect.handle == handle) > 0
    }

    /// Takes all requested effects away; how many there were.
    pub(crate) fn clear(&mut self) -> usize {
        self.take_away(|effect| effect.owner == EffectOwner::Request)
    }

    /// Takes away at once what plays for the placed object `id`.
    pub(super) fn remove_placed(&mut self, id: PlacedId) {
        self.take_away(|effect| effect.owner == EffectOwner::Placed(id));
    }

    fn take_away(&mut self, goes: impl Fn(&ActiveEffect) -> bool) -> usize {
        let count = self.effects.len();
        self.effects.retain(|effect| !goes(effect));
        count - self.effects.len()
    }

    /// How many requested effects there are.
    pub(super) fn len(&self) -> usize {
        self.effects.iter().filter(|effect| effect.owner == EffectOwner::Request).count()
    }

    /// Whether the placed object `id` may start once more: fewer than `most` of its starts play, and none is still to
    /// be loaded, so that those that waited do not all begin at once.
    pub(super) fn placed_has_room(&self, id: PlacedId, most: usize) -> bool {
        let starts = || self.effects.iter().filter(|effect| effect.owner == EffectOwner::Placed(id));
        starts().count() < most && starts().all(ActiveEffect::is_loaded)
    }

    /// How many are not loaded yet.
    pub(super) fn waiting(&self) -> usize {
        self.effects.iter().filter(|effect| !effect.is_loaded()).count()
    }

    /// Whether one that is not loaded yet may play particles of the effects package.
    pub(super) fn want_package(&self, style: EffectStyle) -> bool {
        self.effects.iter()
            .any(|effect| matches!(effect.state, EffectState::Waiting) && may_show_particles(&effect.request, style))
    }

    /// Takes away the effects of other maps than `map_id`, and starts those over that are drawn otherwise in `style`.
    /// Of the starts of a placed object only the newest is kept: they would all begin at once.
    fn keep_to(&mut self, map_id: u8, style: EffectStyle) {
        self.effects.retain(|effect| effect.request.map_id == map_id);
        let starts_over = |effect: &ActiveEffect| match effect.state {
            EffectState::Loading(old, _) | EffectState::Playing(old, _) => old != style,
            EffectState::Waiting => false,
        };
        if !self.effects.iter().any(starts_over) {
            return;
        }
        // The newest of each owner comes last, and stays in the map.
        let newest: HashMap<EffectOwner, EffectHandle> =
            self.effects.iter().map(|effect| (effect.owner, effect.handle)).collect();
        self.effects.retain_mut(|effect| {
            if !starts_over(effect) {
                return true;
            }
            effect.state = EffectState::Waiting;
            effect.owner == EffectOwner::Request || newest[&effect.owner] == effect.handle
        });
    }

    /// Loads what the waiting effects show in `style`, those that `may_start`, and starts the ones loaded.
    fn load(
        &mut self,
        style: EffectStyle,
        may_start: impl Fn(&EffectRequest) -> bool,
        package: Option<&Arc<EffectPackage>>,
        frame_sources: &FrameSources,
    ) {
        for effect in &mut self.effects {
            let seed = if effect.options.hold.is_some() { 0 } else { effect.handle.0 as u32 };
            match &mut effect.state {
                EffectState::Waiting if may_start(&effect.request) => {
                    let (request, loop_end) = (effect.request, effect.options.loop_end);
                    let (package, frame_sources) = (package.cloned(), frame_sources.clone());
                    let job = move || load_script(&request, loop_end, style, seed, package.as_deref(), &frame_sources);
                    let task = background_pool().spawn(Priority::Visible, "requested effect", job);
                    effect.state = EffectState::Loading(style, task);
                }
                EffectState::Loading(style, task) => {
                    // A load that panicked has been logged; its effect plays nothing.
                    let script = match task.poll() {
                        TaskPoll::Pending => continue,
                        TaskPoll::Ready(script) => script,
                        TaskPoll::Failed => Vec::new(),
                    };
                    let run = Run::new(script, &effect.request, effect.options.loop_end, *style, seed);
                    effect.state = EffectState::Playing(*style, run);
                }
                _ => {}
            }
        }
    }

    /// Lets the `steps` pass, in milliseconds, with the objects where `feet_of` has them, and lets go of what is over.
    fn step(&mut self, steps: &[u32], feet_of: &dyn Fn(EffectObject) -> Option<Vec3>) {
        self.effects.retain_mut(|effect| {
            if effect.options.hold.is_none() {
                return effect.step(steps, feet_of);
            }
            effect.hold(feet_of);
            true
        });
    }

    /// Adds what the effects draw at present to `frame` and `drawn`, but for those `z_view` hides and the pictures out
    /// of the `view`; `copy_of` orders the copies of a stage (`Stage::copy`). What plays on the player is drawn
    /// `player_shift` further on the ground, as the player is (`DrawnCameraShift::of_player`), and ordered where it
    /// stands.
    fn draw(
        &mut self,
        textures: &TextureLayers,
        frame: &mut EffectFrame,
        view: &EffectView,
        z_view: &ZViewCut,
        player_shift: Vec2,
        mut copy_of: impl FnMut(&mut Stage) -> EffectCopy,
    ) {
        for effect in &mut self.effects {
            let EffectState::Playing(_, run) = &mut effect.state else { continue };
            let EffectHandle(handle) = effect.handle;
            let effect_id = match effect.owner {
                EffectOwner::Request => EffectId::Requested(handle),
                EffectOwner::Placed(id) => EffectId::Row(id, handle),
            };
            for stage in run.stages.iter_mut().filter(|stage| !stage.is_hidden(z_view)) {
                let copy = copy_of(stage);
                let shift = if stage.is_on_player() { player_shift } else { Vec2::ZERO };
                let picture = stage.flatten_picture(view, frame);
                let particles = stage.shots.iter().filter_map(|(shot, offset)| {
                    let span = shot.flatten(textures, &mut frame.flat)?;
                    Some((stage.position + CELL_TO_UPRIGHT_PLANE + upright_offset(*offset), span))
                });
                self.drawn.extend(picture.into_iter().chain(particles).map(|(anchor, span)| DrawnPart {
                    copy: EffectCopy { anchor: (anchor + Vec3::new(shift.x, 0.0, shift.y)).to_array(), ..copy },
                    span,
                    effect: effect_id,
                }));
            }
        }
    }
}

impl ActiveEffect {
    fn is_loaded(&self) -> bool {
        matches!(self.state, EffectState::Playing(..))
    }

    /// Whether it goes on after the `steps`.
    fn step(&mut self, steps: &[u32], feet_of: &dyn Fn(EffectObject) -> Option<Vec3>) -> bool {
        let EffectState::Playing(_, run) = &mut self.state else { return true };
        run.follow(feet_of);
        for &step_ms in steps {
            run.age += Duration::from_millis(step_ms.into());
            // Of the step that the delay ends in, what is after it.
            let started_ms = run.age.saturating_sub(self.options.delay).as_millis() as u32;
            if started_ms > 0 {
                run.step(step_ms.min(started_ms));
            }
        }
        !run.is_over()
    }

    /// Runs it to the age it is held at when it has just been loaded.
    fn hold(&mut self, feet_of: &dyn Fn(EffectObject) -> Option<Vec3>) {
        let EffectState::Playing(_, run) = &mut self.state else { return };
        run.follow(feet_of);
        if run.stepped {
            return;
        }
        run.stepped = true;
        let age = match self.options.hold {
            Some(Hold::At(age)) => age.checked_sub(self.options.delay),
            Some(Hold::Still) => Some(run.still_age()),
            None => None,
        };
        let Some(age) = age else { return };
        let left = run.skip_flight(age.max(FIRST_STEP));
        clock::steps(left.as_millis() as u32).for_each(|step_ms| run.step(step_ms));
    }
}

/// When what begins at `begin`, and is over at `end` if it ever is, is held still: half of its time, or less.
fn still_after(begin: Duration, end: Option<Duration>) -> Duration {
    begin + end.map_or(STILL_AGE, |end| STILL_AGE.min((end - begin) / 2))
}

/// What an effect plays, a stage after the other: a flight, then what follows it while the last particles of the flight
/// are still there.
struct Run {
    /// The time since it was loaded, the delay among it: the parts of a spell that wait for the same package keep their
    /// distance in time. A held effect has none.
    age: Duration,
    style: EffectStyle,
    seed: u32,
    /// The stages to come, the next one last.
    to_come: Vec<StageScript>,
    /// The ends of the stage begun last, or of the first one until it begins.
    source: FollowedEnd,
    target: FollowedEnd,
    /// The stages begun, but for those that are over.
    stages: Vec<Stage>,
    /// It has been run to the age it is held at.
    stepped: bool,
    /// It shows nothing and is never over (`LoopEnd::Never`).
    stays: bool,
}

impl Run {
    fn new(
        mut script: Vec<StageScript>,
        request: &EffectRequest,
        loop_end: LoopEnd,
        style: EffectStyle,
        seed: u32,
    ) -> Self {
        script.reverse();
        let stays = loop_end == LoopEnd::Never && script.iter().all(StageScript::shows_nothing);
        let (source, target) = (FollowedEnd::new(request.source), FollowedEnd::new(request.target));
        let (age, stages) = (Duration::ZERO, Vec::new());
        Self { age, style, seed, to_come: script, source, target, stages, stepped: false, stays }
    }

    /// How long the flight takes that it starts with, of one that has not begun; `None` when it starts with none.
    fn flight_time(&self) -> Option<Duration> {
        let (request, target) = (&self.to_come.last()?.request, self.target.aim());
        (request.kind == EffectKind::Moving)
            .then(|| Flight::new(request.speed, self.style, self.source.aim(), target).time_left(target))
    }

    /// Begins the flight that it starts with where that is `HELD_FLIGHT_RUN` before the `age`, if it still flies then;
    /// the time that is left to the age.
    fn skip_flight(&mut self, age: Duration) -> Duration {
        let skipped = age.saturating_sub(HELD_FLIGHT_RUN);
        if skipped.is_zero() || self.flight_time().is_none_or(|time| time <= skipped) {
            return age;
        }
        self.begin_next();
        if let Some(stage) = self.stages.last_mut() {
            stage.fly_on(skipped, &self.source, &self.target);
        }
        age - skipped
    }

    /// The age that `Hold::Still` means, of one that has not begun.
    fn still_age(&self) -> Duration {
        let Some(first) = self.to_come.last() else { return Duration::ZERO };
        let flight_time = self.flight_time();
        // Of what it has: the limit of frames it does not have is that of one tick.
        let frames_limit = first.frames_limit.filter(|_| first.frames.is_some());
        let particles_limit = first.particles_limit.filter(|_| !first.parts.is_empty());
        let end = flight_time.or_else(|| frames_limit.into_iter().chain(particles_limit).min());
        let age = flight_time.map_or_else(|| still_after(Duration::ZERO, end), |time| time / 2);
        // The particles of a few begin later than that.
        let first_drawn = first.parts.iter().filter_map(|(part, _)| part.first_drawn(flight_time.is_some())).min();
        first_drawn
            .filter(|&begin| begin >= age && end.is_none_or(|end| begin < end))
            .map_or(age, |begin| still_after(begin, end))
    }

    /// Follows the objects it plays on.
    fn follow(&mut self, feet_of: &dyn Fn(EffectObject) -> Option<Vec3>) {
        self.source.follow(feet_of);
        self.target.follow(feet_of);
        if let Some(stage) = self.stages.last_mut() {
            stage.follow(&self.source, &self.target);
        }
    }

    fn step(&mut self, step_ms: u32) {
        if self.stages.is_empty() {
            self.begin_next();
        }
        let mut index = 0;
        while let Some(stage) = self.stages.get_mut(index) {
            let ended = stage.step(step_ms, &self.source, &self.target);
            if ended && !self.to_come.is_empty() {
                // What follows a flight starts where it ended, also when the object there is gone by then. It takes
                // this step too, so that no picture is without either.
                std::mem::swap(&mut self.source, &mut self.target);
                self.source.outlive_object();
                self.begin_next();
            }
            index += 1;
        }
        self.stages.retain(|stage| !stage.is_over());
    }

    fn begin_next(&mut self) {
        if let Some(script) = self.to_come.pop() {
            self.stages.push(Stage::begin(script, &self.source, &self.target, self.style, self.seed));
        }
    }

    fn is_over(&self) -> bool {
        self.stages.is_empty() && self.to_come.is_empty() && !self.stays
    }
}

/// An end of an effect, and where its object was last seen.
struct FollowedEnd {
    /// `None` for a cell, and for what is left of an object that is gone (`outlive_object`).
    object: Option<EffectObject>,
    /// `EffectEnd::aim_height`, also when the object is gone.
    aim_height: f32,
    /// The feet of the object, or the corner of the cell.
    feet: Vec3,
    /// It has an object, which is no more.
    gone: bool,
}

impl FollowedEnd {
    fn new(end: EffectEnd) -> Self {
        Self { object: end.object, aim_height: end.aim_height(), feet: end.cell_corner(), gone: false }
    }

    fn follow(&mut self, feet_of: &dyn Fn(EffectObject) -> Option<Vec3>) {
        if let Some(object) = self.object {
            let feet = feet_of(object);
            self.gone = feet.is_none();
            self.feet = feet.unwrap_or(self.feet);
        }
    }

    /// Makes a place of it, where its object was last seen, if that is gone.
    fn outlive_object(&mut self) {
        if self.gone {
            self.object = None;
            self.gone = false;
        }
    }

    /// Where a flight starts or ends.
    fn aim(&self) -> Vec3 {
        self.feet + Vec3::Y * self.aim_height
    }
}

/// A request that has begun.
struct Stage {
    request: EffectRequest,
    /// `None` for a fixed effect.
    flight: Option<Flight>,
    /// Its flight has arrived, or its object is gone: nothing new comes out of it, and it stays where it is.
    ended: bool,
    /// Where it began, and where it is.
    start: Vec3,
    position: Vec3,
    /// The feet of its object, the corner of its cell, or the ground under its flight as its ends have it.
    feet: Vec3,
    /// The time since it began, for its pictures, which show until it reaches the limit (`StageScript`).
    age: Duration,
    frames_limit: Option<Duration>,
    frames: Option<EffectFrames>,
    /// The simulations, and where each stands from `position` (`StageScript::parts`).
    shots: Vec<(OneShot, Vec2)>,
    /// The roof or the upper floor over it, under which it is drawn as a mobile is.
    ceiling: MobileCeilingCache,
}

impl Stage {
    fn begin(
        script: StageScript,
        source: &FollowedEnd,
        target: &FollowedEnd,
        style: EffectStyle,
        seed: u32,
    ) -> Self {
        let StageScript { request, frames, frames_limit, particles_limit, parts } = script;
        let shots = parts.iter().map(|(prepared, offset)| (OneShot::start(prepared, seed, particles_limit), *offset));
        let mut stage = Self {
            request,
            flight: (request.kind == EffectKind::Moving)
                .then(|| Flight::new(request.speed, style, source.aim(), target.aim())),
            ended: false,
            start: Vec3::ZERO,
            position: Vec3::ZERO,
            feet: Vec3::ZERO,
            age: Duration::ZERO,
            frames_limit,
            frames,
            shots: shots.collect(),
            ceiling: MobileCeilingCache::default(),
        };
        stage.follow(source, target);
        stage.start = stage.position;
        stage
    }

    /// Goes where its object, or its flight, is.
    fn follow(&mut self, source: &FollowedEnd, target: &FollowedEnd) {
        if self.ended {
            return;
        }
        let Some(flight) = &self.flight else {
            self.feet = source.feet;
            self.position = source.feet + Vec3::Y * self.request.stand_height();
            return;
        };
        self.position = flight.position();
        let (flown, left) = (self.position.distance(source.aim()), self.position.distance(target.aim()));
        let share = flown / (flown + left).max(f32::EPSILON);
        self.feet = self.position - Vec3::Y * source.aim_height.lerp(target.aim_height, share);
    }

    /// Moves a flight on by `elapsed` that has just begun, as if its particles began where it is then.
    fn fly_on(&mut self, elapsed: Duration, source: &FollowedEnd, target: &FollowedEnd) {
        if let Some(flight) = &mut self.flight {
            flight.step(elapsed, target.aim());
        }
        self.age += elapsed;
        self.follow(source, target);
        self.start = self.position;
    }

    /// Whether it ended with this step, as its flight arrived or its object is gone.
    fn step(&mut self, step_ms: u32, source: &FollowedEnd, target: &FollowedEnd) -> bool {
        let elapsed = Duration::from_millis(step_ms.into());
        self.age += elapsed;
        let ends = !self.ended && match &mut self.flight {
            Some(flight) => flight.step(elapsed, target.aim()),
            None => source.gone,
        };
        self.follow(source, target);
        let moved = screen_effect_units(self.position - self.start);
        for (shot, _) in &mut self.shots {
            shot.step(step_ms, moved);
            if ends {
                shot.stop();
            }
        }
        self.ended |= ends;
        ends
    }

    fn is_over(&self) -> bool {
        let flies = self.flight.is_some() && !self.ended;
        !flies && !self.shows_pictures() && self.shots.iter().all(|(shot, _)| shot.is_over())
    }

    fn shows_pictures(&self) -> bool {
        self.frames.is_some() && !self.ended && self.frames_limit.is_none_or(|limit| self.age < limit)
    }

    /// Adds the picture it shows at present to `frame` if it is in the `view`; its triangles and their anchor.
    fn flatten_picture(&self, view: &EffectView, frame: &mut EffectFrame) -> Option<(Vec3, FlatSpan)> {
        let frames = self.frames.as_ref().filter(|_| self.shows_pictures())?;
        let (anchor, pose) = match &self.flight {
            Some(flight) => {
                (self.position + CELL_TO_UPRIGHT_PLANE, PicturePose::Flying(flight.screen_direction().into()))
            }
            // Where Classic statics stand.
            None => {
                let (x, z) = apply_cc_static_world_anchor_translation(self.feet.x, self.feet.z);
                (Vec3::new(x, self.feet.y, z), PicturePose::Standing)
            }
        };
        let in_view = |bounds: EffectBox| view.pixels(anchor, bounds).is_some();
        Some((anchor, frames.flatten(self.age, pose, in_view, frame)?))
    }

    /// Whether it plays on the player; a flight from or to the player does not.
    fn is_on_player(&self) -> bool {
        self.flight.is_none() && self.request.source.object == Some(EffectObject::Player)
    }

    /// Whether it is on a floor that the view leaves out, or flies over one. The mobiles there are drawn, and what
    /// plays on them or flies from or to one is too.
    fn is_hidden(&self, view: &ZViewCut) -> bool {
        let EffectRequest { source, target, .. } = self.request;
        if source.object.is_some() || self.flight.is_some() && target.object.is_some() {
            return false;
        }
        let (cell_x, cell_z) = mobile_depth_cell(self.feet.x, self.feet.z);
        self.feet_z() as i32 >= view.max_z_at(cell_x as i32, cell_z as i32)
    }

    /// The z of its feet, as the map counts it.
    fn feet_z(&self) -> f32 {
        scale_bevy_units_to_uo_z(self.feet.y).round()
    }

    /// What orders its copies among the rest of the world: it goes with a mobile at its feet. Their anchor is still to
    /// be set.
    fn copy(&self, view: &ZViewCut, caves: &CavesRes, cave_lift_z: f32) -> EffectCopy {
        let (cell_x, cell_z) = mobile_depth_cell(self.feet.x, self.feet.z);
        let (x, z) = apply_cc_static_world_anchor_translation(cell_x, cell_z);
        let priority_z = self.feet_z() + MOBILE_PRIORITY_Z_OFFSET;
        let ceiling_z = self.ceiling.drawn_plane_z(view).map(|z| z as f32);
        EffectCopy {
            anchor: [0.0; 3],
            flags: mobile_cave_flags(caves, self.feet) | if ceiling_z.is_some() { EFFECT_COPY_HAS_CEILING } else { 0 },
            place: [x, z, priority_z, self.feet.y],
            // The effect is drawn in a plane nearer to the viewer and higher than its place, and so is the ceiling.
            ceiling: ceiling_z.map_or([0.0; 2], |z| [scale_uo_z_to_bevy_units(z) + CELL_TO_UPRIGHT_PLANE.y, z]),
            cave_lift_z,
        }
    }
}

/// `request` and what follows its flight.
fn stages(request: &EffectRequest, style: EffectStyle) -> impl Iterator<Item = EffectRequest> {
    std::iter::successors(Some(*request), move |request| request.after_flight(style))
}

/// Whether any stage of `request` may play particles of the effects package.
fn may_show_particles(request: &EffectRequest, style: EffectStyle) -> bool {
    stages(request, style).any(|stage| stage.may_show_particles(style))
}

/// Loads what the stages of `request` play in `style`; `seed` picks the pictures of a lightning.
fn load_script(
    request: &EffectRequest,
    loop_end: LoopEnd,
    style: EffectStyle,
    seed: u32,
    package: Option<&EffectPackage>,
    sources: &FrameSources,
) -> Vec<StageScript> {
    let load_stage = |request: EffectRequest| {
        let EffectShow { frames, particles } = resolve_request(&request, style, package);
        let parts = particles.zip(package)
            .map_or_else(Vec::new, |(entry, package)| load_parts(package, entry, request.particle_hue(entry)));
        let frames = frames.map(|form| match form {
            FrameForm::Item(item) => sources.item_frames(item, &request, style.frame_art),
            FrameForm::Lightning => sources.lightning(seed),
        });
        let clock = sources.clock(request.effect);
        let frames_limit = request.frames_limit(clock.pass());
        let particles_limit = particles.and_then(|entry| request.particles_limit(entry, clock.pass()));
        let mut script = StageScript { request, frames, frames_limit, particles_limit, parts };
        script.end_loops(loop_end, &clock);
        script
    };
    stages(request, style).map(load_stage).collect()
}

/// The particles of `entry`, each with its place (`StageScript::parts`). One that does not load is left out.
fn load_parts(package: &EffectPackage, entry: EntryRef, hue: u32) -> Vec<(PreparedVariant, Vec2)> {
    package.parts(entry, hue).iter()
        .filter_map(|part| Some((package.prepare(part.variant)?, part_offset(part))))
        .collect()
}

/// Where the mobiles are that effects play on.
#[derive(SystemParam)]
pub(super) struct EffectObjects<'w, 's> {
    player: Query<'w, 's, (&'static Player, &'static Transform)>,
    mirrored: Query<'w, 's, (&'static PlacedMobile, &'static Transform)>,
    placed: Res<'w, PlacedObjectsRes>,
    drawn_camera: Query<'w, 's, &'static DrawnCameraShift, With<PlayerCamera>>,
}

impl EffectObjects<'_, '_> {
    /// The map the player is on, the one that is drawn or is about to be.
    fn map_id(&self) -> Option<u8> {
        Some(self.player.single().ok()?.0.current_pos?.m)
    }

    /// How far the player is drawn from its place on the ground.
    fn player_shift(&self, settings: &Settings) -> Vec2 {
        self.drawn_camera.single().map_or(Vec2::ZERO, |shift| shift.of_player(settings.app.window.free_camera))
    }

    /// Where the feet of `object` are drawn on the map `map_id`; `None` when it is not on it. A placed mobile far from
    /// the view is not drawn, and is at its cell.
    fn feet(&self, map_id: u8, object: EffectObject) -> Option<Vec3> {
        match object {
            EffectObject::Player => Some(self.player.single().ok()?.1.translation),
            EffectObject::Placed(id) => {
                let placed = self.placed.0.get(id).filter(|placed| placed.map_id == map_id)?;
                let drawn = self.mirrored.iter().find(|(mobile, _)| mobile.0 == id);
                Some(drawn.map_or_else(
                    || UOVec3::new(placed.x, placed.y, placed.z).to_vec3(),
                    |(_, at)| at.translation,
                ))
            }
        }
    }
}

/// Loads, moves and steps the effects of both owners, and adds their triangles to the frame that
/// `world::sys_update_effects` lays out next.
pub(super) fn sys_update_requests(
    time: Res<Time>,
    settings: Res<Settings>,
    source_state: Res<StaticArtSourceState>,
    scene: Res<SceneStateData>,
    frame_sources: FrameSourcesParam,
    map_planes: Option<Res<MapPlanesRes>>,
    caves: Res<CavesRes>,
    z_view: Res<ZViewLimit>,
    assets: Res<EffectAssetsState>,
    draw_ready: Res<EffectsDrawReady>,
    objects: EffectObjects,
    cameras: Query<(&Camera, &Transform), With<PlayerCamera>>,
    mut ceilings: CeilingFinder,
    mut active: ResMut<ActiveEffects>,
    mut frame: ResMut<EffectFrame>,
    mut clock: Local<EffectClock>,
) {
    active.drawn.clear();
    // The clock goes on while there is nothing to play, so that the first step after is as long as its frame.
    let steps: Vec<u32> = clock.tick(time.delta()).collect();
    if active.effects.is_empty() {
        return;
    }
    let (Some(style), Some(map_id)) = (effect_style(&settings, &source_state), objects.map_id()) else { return };
    active.keep_to(map_id, style);
    frame.wanted = true;

    let ready = match &*assets {
        EffectAssetsState::Ready(assets) => Some(assets),
        _ => None,
    };
    let package_known = ready.is_some() || assets.plays_none();
    let may_start = |request: &EffectRequest| {
        scene.map_id == u32::from(map_id) && draw_ready.get() && (package_known || !may_show_particles(request, style))
    };
    active.load(style, may_start, ready.map(|assets| &assets.package), &frame_sources.get());
    active.step(&steps, &|object| objects.feet(map_id, object));

    let Some(view) = EffectView::of(&cameras) else { return };
    // Without the package no particles play, which are all that needs textures.
    let no_textures = TextureLayers::default();
    let textures = ready.map_or(&no_textures, |assets| &assets.textures);
    let cave_lift_z = cave_lift_z(map_z_band(map_planes.as_deref(), map_id.into()));
    ceilings.begin_frame(active.effects.len());
    let player_shift = objects.player_shift(&settings);
    active.draw(textures, &mut frame, &view, &z_view.0, player_shift, |stage| {
        ceilings.update(&mut stage.ceiling, stage.feet);
        stage.copy(&z_view.0, &caves, cave_lift_z)
    });
}

#[cfg(test)]
pub(super) mod tests {
    use effect_player::flatten::FlatFrame;
    use effect_player::test_package::ids;

    use super::super::frames::tests::one_picture;
    use super::super::tests::{TEST_FOCUS, TEST_WINDOW, TEST_ZOOMS, test_cameras};
    use super::super::world_tests::view_of;
    use super::*;
    use crate::world::effect_package::tests::effect_package;
    use crate::world::effect_request::{EFFECT_TICK, EffectDisplay, EffectFrameArt, LIGHTNING_TICKS};

    pub(in crate::render::effects) const MAP: u8 = 0;
    const PARTICLES: EffectStyle = EffectStyle::new(true, EffectDisplay::Particles, EffectFrameArt::Enhanced);
    const BOTH: EffectStyle = EffectStyle { display: EffectDisplay::Both, ..PARTICLES };
    const CLASSIC: EffectStyle = EffectStyle::new(false, EffectDisplay::Frames, EffectFrameArt::Classic);
    const PLAYER: EffectEnd = EffectEnd { object: Some(EffectObject::Player), x: 1410, y: 1690, z: 5 };
    const CELL: EffectEnd = EffectEnd { object: None, x: 1420, y: 1690, z: 0 };
    /// An item and a collection effect of the test package, which loop, the effect as packets call it.
    pub(in crate::render::effects) const ITEM: u16 = ids::TILE as u16;
    pub(in crate::render::effects) const EFFECT: u16 = ids::PLAIN as u16 + 1;
    const STEP_MS: u32 = 16;
    /// By then the effect draws something.
    const FIRST_SPARK_MS: u64 = 400;
    /// Long enough for the last particles of a stopped effect.
    const DRAIN_STEPS: usize = 2_000;

    /// The effects, the package they load from and where the player is.
    pub(in crate::render::effects) struct Scene {
        pub active: ActiveEffects,
        package: Arc<EffectPackage>,
        textures: TextureLayers,
        style: EffectStyle,
        player: Option<Vec3>,
        player_shift: Vec2,
    }

    impl Scene {
        pub fn new() -> Self {
            let package = Arc::new(effect_package());
            let textures = TextureLayers::load(&package.tables).unwrap().0;
            let player = Some(PLAYER.cell_corner());
            Self { active: ActiveEffects::default(), package, textures, style: PARTICLES, player,
                player_shift: Vec2::ZERO }
        }

        fn play(&mut self, request: EffectRequest, options: PlayOptions) -> EffectHandle {
            let handle = self.active.play(request, options);
            self.load();
            handle
        }

        pub fn load(&mut self) {
            while self.active.waiting() > 0 {
                self.active.load(self.style, |_| true, Some(&self.package), &FrameSources::default());
                std::thread::yield_now();
            }
        }

        pub fn step(&mut self, step_ms: u32) {
            let player = self.player;
            self.active.step(&[step_ms], &|_| player);
        }

        /// Plays `request`, which has one stage, with a picture for its frames, of which the test has no art.
        fn play_with_picture(&mut self, request: EffectRequest, options: PlayOptions) {
            self.play(request, options);
            let effect = self.active.effects.last_mut().unwrap();
            let EffectState::Playing(_, run) = &mut effect.state else { panic!("it is loaded") };
            let [script] = &mut run.to_come[..] else { panic!("it has one stage") };
            assert!(script.frames.is_some());
            script.frames = Some(one_picture());
        }

        /// The triangles drawn at present, and the parts.
        fn drawn(&mut self, z_view: &ZViewCut) -> (FlatFrame, Vec<DrawnPart>) {
            let everything = EffectView {
                // Every point is in the middle of the view.
                clip_from_world: Mat4::from_diagonal(Vec4::W),
                backward: Vec3::Z.as_dvec3(),
                viewport: Rect::from_corners(Vec2::ZERO, TEST_WINDOW),
            };
            let (frame, parts) = self.drawn_in(&everything, z_view);
            (frame.flat, parts)
        }

        fn drawn_in(&mut self, view: &EffectView, z_view: &ZViewCut) -> (EffectFrame, Vec<DrawnPart>) {
            let mut frame = EffectFrame::default();
            self.active.drawn.clear();
            self.active.draw(&self.textures, &mut frame, view, z_view, self.player_shift, |stage| {
                stage.copy(z_view, &CavesRes::default(), 0.0)
            });
            (frame, std::mem::take(&mut self.active.drawn))
        }

        fn draws(&mut self) -> bool {
            !self.drawn(&ZViewCut::NONE).1.is_empty()
        }

        fn stages(&self) -> &[Stage] {
            match self.active.effects.first().map(|effect| &effect.state) {
                Some(EffectState::Playing(_, run)) => &run.stages,
                _ => &[],
            }
        }

        /// The ages of the starts of the placed object `id`, the oldest first, and whether each is held.
        pub fn placed_ages(&self, id: PlacedId) -> Vec<(Duration, bool)> {
            let starts = self.active.effects.iter().filter(|effect| effect.owner == EffectOwner::Placed(id));
            starts.map(|effect| match &effect.state {
                EffectState::Playing(_, run) => (run.age, effect.options.hold.is_some()),
                _ => (Duration::ZERO, effect.options.hold.is_some()),
            }).collect()
        }

        /// Steps until all effects are over; how long that took.
        fn run_out(&mut self) -> Duration {
            for steps in 0..DRAIN_STEPS as u32 {
                if self.active.len() == 0 {
                    return Duration::from_millis(u64::from(steps * STEP_MS));
                }
                self.step(STEP_MS);
            }
            panic!("the effects do not end");
        }
    }

    fn held(age_ms: u64) -> PlayOptions {
        PlayOptions { hold: Some(Hold::At(Duration::from_millis(age_ms))), ..default() }
    }

    fn effect_on(end: EffectEnd) -> EffectRequest {
        EffectRequest { parteffect: EFFECT, ..EffectRequest::fixed(MAP, 0, end) }
    }

    #[test]
    fn the_oldest_effect_goes_past_the_limit() {
        let mut active = ActiveEffects::default();
        let handles: Vec<_> = (0..=MAX_ACTIVE_EFFECTS).map(|_| active.play(effect_on(CELL), default())).collect();
        assert_eq!(active.len(), MAX_ACTIVE_EFFECTS);
        assert!(!active.remove(handles[0]) && active.remove(handles[1]) && active.remove(handles[MAX_ACTIVE_EFFECTS]));
        assert_eq!((active.clear(), active.len()), (MAX_ACTIVE_EFFECTS - 2, 0));
    }

    /// The effects of the store have their own owner: neither the limit of the requested ones nor what takes these away
    /// reaches them.
    #[test]
    fn requests_and_placed_effects_do_not_reach_each_other() {
        let [id, other] = [1, 2].map(|raw| PlacedId::new(raw).unwrap());
        let mut active = ActiveEffects::default();
        [id, other, other].into_iter().for_each(|id| active.play_placed(id, effect_on(CELL), default()));
        let handles: Vec<_> = (0..=MAX_ACTIVE_EFFECTS).map(|_| active.play(effect_on(CELL), default())).collect();
        assert_eq!((active.len(), active.effects.len()), (MAX_ACTIVE_EFFECTS, MAX_ACTIVE_EFFECTS + 3));
        assert!(!active.remove(handles[0]), "the oldest requested one went");
        assert!(!active.remove(active.effects[0].handle));
        assert_eq!((active.clear(), active.len(), active.waiting()), (MAX_ACTIVE_EFFECTS, 0, 3));
        active.remove_placed(other);
        assert_eq!(active.effects.iter().map(|effect| effect.owner).collect::<Vec<_>>(), [EffectOwner::Placed(id)]);
    }

    #[test]
    fn a_placed_effect_starts_once_more_when_the_last_start_is_loaded() {
        let id = PlacedId::new(1).unwrap();
        let mut scene = Scene::new();
        assert!(scene.active.placed_has_room(id, 1));
        for starts in 1..=3 {
            scene.active.play_placed(id, effect_on(CELL), default());
            assert!(!scene.active.placed_has_room(id, 3), "it is not loaded");
            scene.load();
            assert_eq!(scene.active.placed_has_room(id, 3), starts < 3);
        }
        assert!(scene.active.placed_has_room(PlacedId::new(2).unwrap(), 1), "another object");
    }

    /// When the frames and the particles that loop stop, for each `LoopEnd`. Without a record the frames of an item
    /// take a tick.
    #[test]
    fn a_loop_ends_as_it_is_told_unless_its_request_has_a_duration() {
        const AFTER: Duration = Duration::from_secs(3);
        const TICKS: u8 = 20;
        let (pass, sent) = (Some(EFFECT_TICK), Some(EFFECT_TICK * u32::from(TICKS)));
        let limits = |style, request, loop_end| {
            let package = effect_package();
            let script = load_script(&request, loop_end, style, 0, Some(&package), &FrameSources::default());
            let last = script.last().unwrap();
            (last.frames_limit, last.particles_limit)
        };
        let item = EffectRequest::fixed(MAP, ITEM, CELL);
        let item_effect = EffectRequest { effect: ITEM, ..effect_on(CELL) };
        let missing = EffectRequest { parteffect: u16::MAX, ..item };
        let explosion = EffectRequest { explodes: true, explode_parteffect: EFFECT,
            ..EffectRequest::moving(MAP, ITEM, 5, PLAYER, CELL) };
        let [never, after, one_pass] = [LoopEnd::Never, LoopEnd::After(AFTER), LoopEnd::OnePass];
        for (style, request, loop_end, frames, particles) in [
            (PARTICLES, item, LoopEnd::AsRequested, pass, pass),
            (PARTICLES, item, never, None, None),
            (PARTICLES, item, after, pass, pass),
            (PARTICLES, item, one_pass, pass, pass),
            (BOTH, item_effect, LoopEnd::AsRequested, pass, None),
            (BOTH, item_effect, never, None, None),
            (BOTH, item_effect, after, pass, Some(AFTER)),
            (BOTH, item_effect, one_pass, pass, pass),
            // Its frames alone, in Classic art or as the package lacks the number.
            (CLASSIC, item, never, None, None),
            (PARTICLES, missing, never, None, None),
            (BOTH, explosion, LoopEnd::AsRequested, pass, None),
            (BOTH, explosion, after, pass, Some(AFTER)),
            (BOTH, explosion, one_pass, pass, pass),
        ] {
            assert_eq!(limits(style, request, loop_end), (frames, particles), "{request:?}, {loop_end:?}");
            let sent_too = EffectRequest { duration: TICKS, ..request };
            if request.kind != EffectKind::Moving && particles.is_some() {
                assert_eq!(limits(style, sent_too, loop_end), (sent, sent), "{request:?}, {loop_end:?}");
            }
        }

        // Frames that end by themselves are not held at their last one.
        let once = FrameClock::new(None, true);
        let mut script =
            StageScript { request: item, frames: None, frames_limit: pass, particles_limit: None, parts: Vec::new() };
        script.end_loops(never, &once);
        assert_eq!(script.frames_limit, pass);
    }

    #[test]
    fn an_effect_without_end_stays_also_when_it_shows_nothing() {
        let nothing = EffectRequest { parteffect: u16::MAX, ..EffectRequest::fixed(MAP, 0, CELL) };
        for (request, shows) in [(EffectRequest::fixed(MAP, ITEM, CELL), true), (nothing, false)] {
            let mut scene = Scene::new();
            scene.play(request, PlayOptions { loop_end: LoopEnd::Never, ..default() });
            (0..DRAIN_STEPS).for_each(|_| scene.step(STEP_MS));
            assert_eq!((scene.active.len(), scene.draws()), (1, shows), "{request:?}");
            scene.play(request, default());
            scene.active.effects.remove(0);
            scene.run_out();
        }
    }

    /// A fixed effect at `STILL_AGE`, or at half its time; a flight halfway.
    #[test]
    fn a_still_effect_is_held_where_it_shows_itself() {
        let still = PlayOptions { hold: Some(Hold::Still), loop_end: LoopEnd::Never, ..default() };
        let brief = EffectRequest { duration: 4, ..effect_on(CELL) };
        let briefer = EffectRequest { duration: 2, ..brief };
        for (request, loop_end, age) in [
            (effect_on(CELL), LoopEnd::Never, STILL_AGE),
            // As one that ends by itself.
            (effect_on(CELL), LoopEnd::AsRequested, STILL_AGE),
            (brief, LoopEnd::Never, EFFECT_TICK * 2),
        ] {
            let mut scene = Scene::new();
            scene.play(request, PlayOptions { loop_end, ..still });
            (0..100).for_each(|_| scene.step(STEP_MS));
            assert_eq!(scene.stages()[0].age, age, "{request:?}, {loop_end:?}");
            assert!(scene.draws(), "{request:?}, {loop_end:?}");
        }
        // Half its time is before its first spark.
        let mut scene = Scene::new();
        scene.play(briefer, still);
        scene.step(STEP_MS);
        let age = scene.stages()[0].age;
        assert!(scene.draws() && age > EFFECT_TICK && age < EFFECT_TICK * 2, "{age:?}");
        let start = EffectEnd { x: CELL.x - 10, ..CELL };
        for style in [PARTICLES, CLASSIC] {
            let mut scene = Scene { style, ..Scene::new() };
            scene.play(EffectRequest::moving(MAP, ITEM, 5, start, CELL), still);
            (0..100).for_each(|_| scene.step(STEP_MS));
            let [stage] = scene.stages() else { panic!("it flies") };
            let flown = stage.position.distance(start.cell_corner()) / start.cell_corner().distance(CELL.cell_corner());
            assert!(!stage.ended && (0.4..0.6).contains(&flown), "{style:?}: {flown}");
        }
    }

    /// A flight across the map is held halfway without a step for all the time before.
    #[test]
    fn a_long_flight_is_held_halfway_after_a_short_run() {
        const CELLS: [u16; 2] = [200, 3_200];
        let start = EffectEnd { x: 100, ..CELL };
        for cells in CELLS {
            let end = EffectEnd { x: start.x + cells, ..start };
            let package = effect_package();
            let request = EffectRequest::moving(MAP, ITEM, 1, start, end);
            let script = load_script(&request, LoopEnd::Never, PARTICLES, 0, Some(&package), &FrameSources::default());
            let mut run = Run::new(script, &request, LoopEnd::Never, PARTICLES, 0);
            let age = run.still_age();
            let left = run.skip_flight(age);
            assert!(left <= HELD_FLIGHT_RUN, "{cells} cells: {left:?} of {age:?}");
            clock::steps(left.as_millis() as u32).for_each(|step_ms| run.step(step_ms));
            let [stage] = &run.stages[..] else { panic!("it flies") };
            let flown = stage.position.distance(start.cell_corner()) / f32::from(cells);
            assert!((flown - 0.5).abs() < 1e-2 && !stage.ended, "{cells} cells: {flown}");
            let mut flat = FlatFrame::default();
            assert!(stage.shots.iter().any(|(shot, _)| shot.flatten(&TextureLayers::default(), &mut flat).is_some()));
        }
    }

    #[test]
    fn a_held_effect_stands_still_and_is_the_same_every_time() {
        let picture = |age_ms: u64, steps: usize| {
            let mut scene = Scene::new();
            // The number of the request makes no difference to a held one.
            scene.active.play(effect_on(CELL), default());
            scene.active.clear();
            scene.play(effect_on(CELL), held(age_ms));
            (0..steps).for_each(|_| scene.step(STEP_MS));
            let (flat, parts) = scene.drawn(&ZViewCut::NONE);
            assert!(!parts.is_empty(), "{age_ms} ms");
            (flat.vertices, flat.indices)
        };
        assert!(picture(FIRST_SPARK_MS, 1) == picture(FIRST_SPARK_MS, 100));
        assert!(picture(FIRST_SPARK_MS, 1) != picture(2 * FIRST_SPARK_MS, 1));
    }

    #[test]
    fn the_delay_counts_in_the_age_an_effect_is_held_at() {
        const DELAY_MS: u64 = 500;
        let delay = Duration::from_millis(DELAY_MS);
        for (age_ms, shows) in [(DELAY_MS - 1, false), (DELAY_MS + FIRST_SPARK_MS, true)] {
            let mut scene = Scene::new();
            scene.play(effect_on(CELL), PlayOptions { delay, ..held(age_ms) });
            scene.step(STEP_MS);
            assert_eq!(scene.draws(), shows, "{age_ms} ms");
        }
        let mut scene = Scene::new();
        scene.play(effect_on(CELL), PlayOptions { delay, ..default() });
        let mut time_ms = 0;
        while !scene.draws() {
            scene.step(STEP_MS);
            time_ms += u64::from(STEP_MS);
        }
        assert!((DELAY_MS..=DELAY_MS + FIRST_SPARK_MS + u64::from(STEP_MS)).contains(&time_ms), "{time_ms} ms");
    }

    #[test]
    fn the_time_an_effect_waits_to_load_does_not_count() {
        const DELAY: Duration = Duration::from_millis(500);
        let mut scene = Scene::new();
        scene.active.play(effect_on(CELL), PlayOptions { delay: DELAY, ..default() });
        (0..DRAIN_STEPS).for_each(|_| scene.step(STEP_MS));
        scene.load();
        scene.step(STEP_MS);
        assert!(scene.stages().is_empty(), "its delay has just begun");
    }

    #[test]
    fn an_effect_follows_its_object_until_that_is_gone() {
        let mut scene = Scene::new();
        scene.play(effect_on(PLAYER), default());
        scene.step(STEP_MS);
        let place = scene.player.unwrap() + Vec3::X * 3.0;
        scene.player = Some(place);
        scene.step(STEP_MS);
        assert_eq!(scene.stages()[0].position, place);
        assert!(scene.drawn(&ZViewCut::NONE).1.iter().all(|part| part.copy.place[3] == place.y));
        (0..200).for_each(|_| scene.step(STEP_MS));
        assert!(scene.draws(), "it loops");
        scene.player = None;
        scene.step(STEP_MS);
        assert!(scene.stages().iter().all(|stage| stage.ended && stage.position == place));
        scene.run_out();
    }

    /// The player is drawn a fraction of a pixel from its place with the camera on whole pixels: what plays on it goes
    /// along, ordered where it stands, and what plays on a cell keeps its place.
    #[test]
    fn an_effect_on_the_player_is_drawn_where_the_player_is() {
        const SHIFT: Vec2 = Vec2::new(0.25, -0.125);
        for (end, shift) in [(PLAYER, SHIFT), (CELL, Vec2::ZERO)] {
            let mut scene = Scene::new();
            scene.play(effect_on(end), held(FIRST_SPARK_MS));
            scene.step(STEP_MS);
            let on_place = scene.drawn(&ZViewCut::NONE).1;
            scene.player_shift = SHIFT;
            let shifted = scene.drawn(&ZViewCut::NONE).1;
            assert!(!on_place.is_empty() && on_place.len() == shifted.len());
            for (before, after) in on_place.iter().zip(&shifted) {
                let anchor = Vec3::from(before.copy.anchor) + Vec3::new(shift.x, 0.0, shift.y);
                assert_eq!(Vec3::from(after.copy.anchor), anchor);
                assert_eq!(after.copy.place, before.copy.place);
            }
        }
    }

    /// It is ordered as a mobile that stands there, and goes with the floor the view leaves out; one on a mobile is
    /// drawn as long as the mobile is.
    #[test]
    fn an_effect_on_a_cell_goes_with_its_floor() {
        let floor_cut = ZViewCut { max_z: i32::from(CELL.z), ..ZViewCut::NONE };
        for (end, shows) in [(CELL, false), (EffectEnd { z: CELL.z - 1, ..CELL }, true), (PLAYER, true)] {
            let mut scene = Scene::new();
            scene.play(effect_on(end), held(400));
            scene.step(STEP_MS);
            assert_eq!(!scene.drawn(&floor_cut).1.is_empty(), shows, "{end:?}");
            let feet = end.cell_corner();
            for part in scene.drawn(&ZViewCut::NONE).1 {
                assert_eq!(part.copy.place, [feet.x + 1.0, feet.z + 1.0, f32::from(end.z + 1), feet.y]);
                assert_eq!(part.copy.flags & EFFECT_COPY_HAS_CEILING, 0);
            }
        }
    }

    /// One between cells goes while it is over the floor the view leaves out, one from or to a mobile does not.
    #[test]
    fn a_flight_goes_with_the_floor_it_is_over() {
        const FLOOR_Z: i16 = 20;
        let floor_cut = ZViewCut { max_z: FLOOR_Z.into(), ..ZViewCut::NONE };
        let cell = |z| EffectEnd { z, ..CELL };
        let far = |z| EffectEnd { x: CELL.x + 10, ..cell(z) };
        for (from, to, age_ms, shows) in [
            (cell(FLOOR_Z), far(FLOOR_Z), FIRST_SPARK_MS, false),
            (cell(FLOOR_Z - 1), far(FLOOR_Z - 1), FIRST_SPARK_MS, true),
            // It comes down through the floor at half its time.
            (cell(2 * FLOOR_Z), far(0), FIRST_SPARK_MS, false),
            (cell(2 * FLOOR_Z), far(0), 2 * FIRST_SPARK_MS, true),
            (PLAYER, far(3 * FLOOR_Z), FIRST_SPARK_MS, true),
            (far(3 * FLOOR_Z), PLAYER, FIRST_SPARK_MS, true),
        ] {
            let mut scene = Scene::new();
            scene.play(EffectRequest::moving(MAP, ITEM, 1, from, to), held(age_ms));
            scene.step(STEP_MS);
            assert!(scene.draws());
            assert_eq!(!scene.drawn(&floor_cut).1.is_empty(), shows, "{from:?} to {to:?} at {age_ms} ms");
        }
    }

    #[test]
    fn a_duration_ends_an_effect_that_loops() {
        const TICKS: u8 = 20;
        let mut scene = Scene::new();
        scene.play(EffectRequest { duration: TICKS, ..effect_on(CELL) }, default());
        let limit = EFFECT_TICK * u32::from(TICKS);
        let mut time = Duration::ZERO;
        while time < limit {
            assert!(scene.active.len() == 1, "it is over after {time:?}");
            scene.step(STEP_MS);
            time += Duration::from_millis(STEP_MS.into());
        }
        scene.run_out();
    }

    /// The item flies as its particles alone, and the explosion has begun in the step the flight arrives in.
    #[test]
    fn a_flight_ends_in_its_explosion() {
        let mut scene = Scene::new();
        let flight = EffectRequest { explodes: true, explode_parteffect: EFFECT,
            ..EffectRequest::moving(MAP, ITEM, 5, PLAYER, CELL) };
        scene.play(flight, default());
        let mut exploded = false;
        for _ in 0..DRAIN_STEPS {
            scene.step(STEP_MS);
            let last = scene.stages().last().unwrap();
            assert!(!last.shots.is_empty() && last.shots.iter().all(|(shot, _)| !shot.is_over()), "a gap");
            assert!(!exploded || last.flight.is_none());
            if last.flight.is_none() {
                exploded = true;
                assert_eq!(last.position, CELL.cell_corner());
            }
        }
        assert!(exploded && scene.stages().len() == 1, "the last particles of the flight are gone");
    }

    /// What follows a flight whose target is removed on the way plays where that was last seen.
    #[test]
    fn a_flight_outlives_its_target() {
        let last_seen = PLAYER.cell_corner() + Vec3::X * 2.0;
        let flight = EffectRequest::moving(MAP, ITEM, 5, CELL, PLAYER);
        let play = |request: EffectRequest| {
            let mut scene = Scene::new();
            scene.play(request, default());
            scene.player = Some(last_seen);
            scene.step(STEP_MS);
            scene.player = None;
            while scene.stages().last().is_some_and(|stage| stage.request.source == CELL) {
                scene.step(STEP_MS);
            }
            scene
        };

        let mut scene = play(EffectRequest { explodes: true, explode_parteffect: EFFECT, ..flight });
        (0..DRAIN_STEPS).for_each(|_| scene.step(STEP_MS));
        let [explosion] = scene.stages() else { panic!("the explosion loops, the flight is over") };
        assert_eq!((explosion.feet, explosion.ended), (last_seen, false));
        assert!(scene.draws());

        let mut scene = play(EffectRequest { returns: true, ..flight });
        let back = scene.stages().last().expect("it flies back");
        assert_eq!(back.start, last_seen + Vec3::Y * PLAYER.aim_height());
        scene.run_out();
    }

    /// The ground under a flight lies as far below it as its ends have it.
    #[test]
    fn a_returning_flight_comes_back_and_is_over() {
        let mut scene = Scene::new();
        let request = EffectRequest { returns: true, ..EffectRequest::moving(MAP, ITEM, 5, PLAYER, CELL) };
        scene.play(request, default());
        let mut farthest = 0.0_f32;
        while !scene.stages().last().is_some_and(|stage| stage.request.source == CELL && stage.ended) {
            scene.step(STEP_MS);
            let stage = scene.stages().last().unwrap();
            farthest = farthest.max(stage.position.distance(PLAYER.cell_corner()));
            let height = stage.position.y - stage.feet.y;
            assert!((-1e-3..=PLAYER.aim_height() + 1e-3).contains(&height), "{height}");
        }
        assert!(farthest > 9.0, "{farthest}");
        let end = scene.stages().last().unwrap();
        assert!(end.feet.distance(PLAYER.cell_corner()) < 1e-3, "{}", end.feet);
        scene.run_out();
    }

    /// Pictures without a texel, for which the clock runs as for any other.
    #[test]
    fn a_request_without_particles_is_over_with_its_frames() {
        const TICKS: u8 = 3;
        for (request, limit) in [
            (EffectRequest { duration: TICKS, ..EffectRequest::fixed(MAP, ITEM, CELL) }, TICKS),
            (EffectRequest::fixed(MAP, ITEM, CELL), 1),
            (EffectRequest::lightning(MAP, CELL), LIGHTNING_TICKS),
        ] {
            let mut scene = Scene { style: CLASSIC, ..Scene::new() };
            scene.play(request, default());
            let (limit, step) = (EFFECT_TICK * u32::from(limit), Duration::from_millis(STEP_MS.into()));
            let over = scene.run_out();
            assert!(over >= limit && over < limit + step, "{over:?} instead of {limit:?}");
        }
        let mut scene = Scene { style: CLASSIC, ..Scene::new() };
        scene.play(EffectRequest { duration: u8::MAX, ..EffectRequest::fixed(MAP, ITEM, PLAYER) }, default());
        scene.step(STEP_MS);
        assert_eq!(scene.active.len(), 1);
        scene.player = None;
        scene.step(STEP_MS);
        assert_eq!(scene.active.len(), 0, "its object is gone");
    }

    /// Both from the start of the request on, the particles over the frames, until its duration is over; the last
    /// particles outlive it.
    #[test]
    fn the_frames_and_the_particles_of_an_item_have_one_clock() {
        const TICKS: u8 = 20;
        let request = EffectRequest { duration: TICKS, ..EffectRequest::fixed(MAP, ITEM, CELL) };
        // Whether a picture is drawn, and whether particles are.
        let shown = |age: Duration| {
            let mut scene = Scene { style: BOTH, ..Scene::new() };
            scene.play_with_picture(request, PlayOptions { hold: Some(Hold::At(age)), ..default() });
            scene.step(STEP_MS);
            let (_, parts) = scene.drawn(&ZViewCut::NONE);
            // The farthest part, over which the particles are drawn.
            let is_picture = |part: &DrawnPart| part.span.depth == f32::INFINITY;
            let pictures = parts.iter().filter(|part| is_picture(part)).count();
            (pictures == 1, parts.len() > pictures)
        };
        let limit = EFFECT_TICK * u32::from(TICKS);
        let one_ms = Duration::from_millis(1);
        assert_eq!(shown(Duration::ZERO), (true, false));
        assert_eq!(shown(Duration::from_millis(FIRST_SPARK_MS)), (true, true));
        assert_eq!(shown(limit - one_ms), (true, true));
        assert_eq!(shown(limit), (false, true));

        let mut scene = Scene { style: BOTH, ..Scene::new() };
        scene.play(request, default());
        assert!(scene.run_out() > limit);
    }

    /// The frames of the item end with their pass, the effect that the request names goes on.
    #[test]
    fn a_looping_effect_outlives_the_frames_under_it() {
        let mut scene = Scene { style: BOTH, ..Scene::new() };
        scene.play(EffectRequest { effect: ITEM, ..effect_on(CELL) }, default());
        scene.step(STEP_MS);
        let [stage] = scene.stages() else { panic!("it has one stage") };
        assert!(stage.shows_pictures() && !stage.shots.is_empty());
        (0..DRAIN_STEPS).for_each(|_| scene.step(STEP_MS));
        let [stage] = scene.stages() else { panic!("it goes on") };
        assert!(!stage.shows_pictures() && !stage.is_over() && scene.draws());
    }

    #[test]
    fn a_picture_out_of_view_is_not_copied() {
        let in_view = EffectEnd { object: None, x: TEST_FOCUS.x as u16, y: TEST_FOCUS.z as u16, z: 0 };
        let farthest_view = (TEST_WINDOW.y * TEST_ZOOMS[TEST_ZOOMS.len() - 1]) as u16;
        let out_of_view = EffectEnd { y: in_view.y + farthest_view, ..in_view };
        for camera in test_cameras() {
            for (end, shows) in [(in_view, true), (out_of_view, false)] {
                let mut scene = Scene { style: CLASSIC, ..Scene::new() };
                scene.play_with_picture(EffectRequest::fixed(MAP, ITEM, end), held(0));
                scene.step(STEP_MS);
                let (frame, parts) = scene.drawn_in(&view_of(&camera), &ZViewCut::NONE);
                assert_eq!((parts.len() == 1, !frame.pictures.is_empty()), (shows, shows), "{}, {end:?}", camera.name);
            }
        }
    }

    #[test]
    fn a_request_that_shows_nothing_is_over_at_once() {
        let mut scene = Scene::new();
        scene.play(EffectRequest::fixed(MAP, 0, CELL), default());
        scene.step(STEP_MS);
        assert_eq!(scene.active.len(), 0);
    }

    #[test]
    fn effects_go_with_their_map_and_start_over_in_another_style() {
        let mut scene = Scene::new();
        scene.play(effect_on(CELL), default());
        scene.active.keep_to(MAP, PARTICLES);
        assert_eq!((scene.active.len(), scene.active.waiting()), (1, 0));
        assert!(!scene.active.want_package(PARTICLES));
        for style in [BOTH, EffectStyle { frame_art: EffectFrameArt::Classic, ..BOTH }, CLASSIC] {
            scene.active.keep_to(MAP, style);
            assert_eq!(scene.active.waiting(), 1, "{style:?}");
            scene.load();
            // It was loaded for the scene's style, not for this one.
            scene.active.keep_to(MAP, PARTICLES);
            assert_eq!(scene.active.waiting(), 0, "{style:?}");
        }
        scene.active.keep_to(MAP, CLASSIC);
        assert!(scene.active.want_package(PARTICLES) && !scene.active.want_package(CLASSIC));
        scene.active.keep_to(MAP + 1, CLASSIC);
        assert_eq!(scene.active.len(), 0);
    }

    /// The starts of a placed object that overlap do not begin anew together: the newest is left. A request stays.
    #[test]
    fn a_placed_effect_starts_over_once_in_another_style() {
        let [id, other] = [1, 2].map(|raw| PlacedId::new(raw).unwrap());
        let mut scene = Scene::new();
        for owner in [id, other, id, id] {
            scene.active.play_placed(owner, effect_on(CELL), default());
        }
        let requests = [(); 2].map(|()| scene.active.play(effect_on(CELL), default()));
        scene.load();
        let handles = |scene: &Scene| scene.active.effects.iter().map(|effect| effect.handle).collect::<Vec<_>>();
        let all = handles(&scene);
        scene.active.keep_to(MAP, PARTICLES);
        assert_eq!(handles(&scene), all, "the style is the same");
        scene.active.keep_to(MAP, BOTH);
        assert_eq!(handles(&scene), [all[1], all[3], requests[0], requests[1]]);
        assert_eq!(scene.active.waiting(), 4);
    }
}
