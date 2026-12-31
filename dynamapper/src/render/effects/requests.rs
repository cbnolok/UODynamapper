//! The effects played by request (`world::effect_request`): what each shows is loaded in the background, then its
//! particles, or the pictures of its Classic form (`frames`), run here from their start to their end, on a cell, on a
//! mobile or in flight. They are drawn with the effects of the map (`world`).

use std::sync::Arc;
use std::time::Duration;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use effect_player::clock::{self, EffectClock};
use effect_player::flatten::{EffectBox, FlatSpan};
use effect_player::resolve::{EffectPart, ResolveContext, resolve};
use effect_player::textures::TextureLayers;
use effect_player::variant::{OneShot, PreparedVariant};
use udd_assets::EffectsEcPackage;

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
use crate::render::view::camera::PlayerCamera;
use crate::world::caves::CavesRes;
use crate::world::coords::{scale_bevy_units_to_uo_z, scale_uo_z_to_bevy_units};
use crate::world::effect_request::{
    EffectEnd, EffectKind, EffectObject, EffectRequest, EffectShow, EffectStyle, EntryRef, Flight, FrameForm,
    resolve_request, screen_effect_units,
};
use crate::world::maps::map_z_band;
use crate::world::placed::PlacedObjectsRes;
use crate::world::player::Player;
use crate::world::z_view::{ZViewCut, ZViewLimit};

/// How many effects play at once: past it the oldest goes.
pub(crate) const MAX_ACTIVE_EFFECTS: usize = 64;
/// The first step of an effect held at its start, which shows nothing before it.
const FIRST_STEP_MS: u32 = 1;

/// An effect asked for; no two of a session are the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EffectHandle(pub u64);

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct PlayOptions {
    /// Shows it at this age, still, until it is cleared. The delay and a flight count, and so does what follows the
    /// flight. Equal requests give equal pictures.
    pub hold: Option<Duration>,
    /// How long after it is loaded it starts.
    pub delay: Duration,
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

struct ActiveEffect {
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

impl ActiveEffects {
    /// Plays `request` as soon as it is loaded.
    pub(crate) fn play(&mut self, request: EffectRequest, options: PlayOptions) -> EffectHandle {
        if self.effects.len() == MAX_ACTIVE_EFFECTS {
            self.effects.remove(0);
        }
        self.last_handle += 1;
        let handle = EffectHandle(self.last_handle);
        let state = EffectState::Waiting;
        self.effects.push(ActiveEffect { handle, request, options, state });
        handle
    }

    /// Takes the effect away at once; whether it was there.
    pub(crate) fn remove(&mut self, handle: EffectHandle) -> bool {
        let count = self.effects.len();
        self.effects.retain(|effect| effect.handle != handle);
        self.effects.len() < count
    }

    /// Takes all away; how many there were.
    pub(crate) fn clear(&mut self) -> usize {
        std::mem::take(&mut self.effects).len()
    }

    pub(super) fn len(&self) -> usize {
        self.effects.len()
    }

    /// How many are not loaded yet.
    pub(super) fn waiting(&self) -> usize {
        self.effects.iter().filter(|effect| !matches!(effect.state, EffectState::Playing(..))).count()
    }

    /// Whether one that is not loaded yet may play particles of the effects package.
    pub(super) fn want_package(&self, style: EffectStyle) -> bool {
        self.effects.iter()
            .any(|effect| matches!(effect.state, EffectState::Waiting) && may_show_particles(&effect.request, style))
    }

    /// Takes away the effects of other maps than `map_id`, and starts those over that are drawn otherwise in `style`.
    fn keep_to(&mut self, map_id: u8, style: EffectStyle) {
        self.effects.retain(|effect| effect.request.map_id == map_id);
        for effect in &mut self.effects {
            if let EffectState::Loading(old, _) | EffectState::Playing(old, _) = effect.state && old != style {
                effect.state = EffectState::Waiting;
            }
        }
    }

    /// Loads what the waiting effects show in `style`, those that `may_start`, and starts the ones loaded.
    fn load(
        &mut self,
        style: EffectStyle,
        may_start: impl Fn(&EffectRequest) -> bool,
        package: Option<&Arc<EffectsEcPackage>>,
        frame_sources: &FrameSources,
    ) {
        for effect in &mut self.effects {
            let seed = if effect.options.hold.is_some() { 0 } else { effect.handle.0 as u32 };
            match &mut effect.state {
                EffectState::Waiting if may_start(&effect.request) => {
                    let (request, package, frame_sources) = (effect.request, package.cloned(), frame_sources.clone());
                    let job = move || load_script(&request, style, seed, package.as_deref(), &frame_sources);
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
                    effect.state = EffectState::Playing(*style, Run::new(script, &effect.request, *style, seed));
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
    /// of the `view`; `copy_of` orders the copies of a stage (`Stage::copy`).
    fn draw(
        &mut self,
        textures: &TextureLayers,
        frame: &mut EffectFrame,
        view: &EffectView,
        z_view: &ZViewCut,
        mut copy_of: impl FnMut(&mut Stage) -> EffectCopy,
    ) {
        for effect in &mut self.effects {
            let EffectState::Playing(_, run) = &mut effect.state else { continue };
            for stage in run.stages.iter_mut().filter(|stage| !stage.is_hidden(z_view)) {
                let copy = copy_of(stage);
                let picture = stage.flatten_picture(view, frame);
                let particles = stage.shots.iter().filter_map(|(shot, offset)| {
                    let span = shot.flatten(textures, &mut frame.flat)?;
                    Some((stage.position + CELL_TO_UPRIGHT_PLANE + upright_offset(*offset), span))
                });
                self.drawn.extend(picture.into_iter().chain(particles).map(|(anchor, span)| DrawnPart {
                    copy: EffectCopy { anchor: anchor.to_array(), ..copy },
                    span,
                    effect: EffectId::Requested(effect.handle.0),
                }));
            }
        }
    }
}

impl ActiveEffect {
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
        let Some(age) = self.options.hold.and_then(|hold| hold.checked_sub(self.options.delay)) else { return };
        let age_ms = (age.as_millis() as u32).max(FIRST_STEP_MS);
        clock::steps(age_ms).for_each(|step_ms| run.step(step_ms));
    }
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
}

impl Run {
    fn new(mut script: Vec<StageScript>, request: &EffectRequest, style: EffectStyle, seed: u32) -> Self {
        script.reverse();
        let (source, target) = (FollowedEnd::new(request.source), FollowedEnd::new(request.target));
        let (age, stages) = (Duration::ZERO, Vec::new());
        Self { age, style, seed, to_come: script, source, target, stages, stepped: false }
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
        self.stages.is_empty() && self.to_come.is_empty()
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

    /// Whether it stands on a floor that the view leaves out. The mobiles there are drawn, and what plays on them or
    /// flies between them is too.
    fn is_hidden(&self, view: &ZViewCut) -> bool {
        let end = self.request.source;
        self.flight.is_none() && end.object.is_none() && i32::from(end.z) >= view.max_z_at(end.x.into(), end.y.into())
    }

    /// What orders its copies among the rest of the world: it goes with a mobile at its feet. Their anchor is still to
    /// be set.
    fn copy(&self, view: &ZViewCut, caves: &CavesRes, cave_lift_z: f32) -> EffectCopy {
        let (cell_x, cell_z) = mobile_depth_cell(self.feet.x, self.feet.z);
        let (x, z) = apply_cc_static_world_anchor_translation(cell_x, cell_z);
        let priority_z = scale_bevy_units_to_uo_z(self.feet.y).round() + MOBILE_PRIORITY_Z_OFFSET;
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
    style: EffectStyle,
    seed: u32,
    package: Option<&EffectsEcPackage>,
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
        let frames_pass = sources.clock(request.effect).pass();
        StageScript {
            request,
            frames,
            frames_limit: request.frames_limit(frames_pass),
            particles_limit: particles.and_then(|entry| request.particles_limit(entry, frames_pass)),
            parts,
        }
    };
    stages(request, style).map(load_stage).collect()
}

/// The particles of `entry`, each with its place (`StageScript::parts`). One that does not load is left out.
fn load_parts(package: &EffectsEcPackage, entry: EntryRef, hue: u32) -> Vec<(PreparedVariant, Vec2)> {
    let roots = match entry {
        EntryRef::Collection(id) => package.collection_roots(id),
        EntryRef::Item(graphic) => package.tileart_roots(graphic.into()),
    };
    let context = ResolveContext { hue, ..ResolveContext::default() };
    let parts = resolve(package, roots.unwrap_or_default(), &context);
    let load_part = |part: &EffectPart| match PreparedVariant::load(package, part.variant) {
        Ok(prepared) => Some((prepared, part_offset(part))),
        Err(error) => {
            console_logger::one(LogSev::Warn, LogAbout::RenderWorldArt, &format!(
                "The effect {} is not drawn: {error:#}", package.system_name(part.variant.system)));
            None
        }
    };
    parts.iter().filter_map(load_part).collect()
}

/// Where the mobiles are that effects play on.
#[derive(SystemParam)]
pub(super) struct EffectObjects<'w, 's> {
    player: Query<'w, 's, (&'static Player, &'static Transform)>,
    mirrored: Query<'w, 's, (&'static PlacedMobile, &'static Transform)>,
    placed: Res<'w, PlacedObjectsRes>,
}

impl EffectObjects<'_, '_> {
    /// The map the player is on, the one that is drawn or is about to be.
    fn map_id(&self) -> Option<u8> {
        Some(self.player.single().ok()?.0.current_pos?.m)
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

/// Loads, moves and steps the requested effects, and adds their triangles to the frame that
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
    active.draw(textures, &mut frame, &view, &z_view.0, |stage| {
        ceilings.update(&mut stage.ceiling, stage.feet);
        stage.copy(&z_view.0, &caves, cave_lift_z)
    });
}

#[cfg(test)]
mod tests {
    use effect_player::flatten::FlatFrame;
    use effect_player::test_package::{TestPackage, ids, open};

    use super::super::frames::tests::one_picture;
    use super::super::tests::{TEST_FOCUS, TEST_WINDOW, TEST_ZOOMS, test_cameras};
    use super::super::world_tests::view_of;
    use super::*;
    use crate::world::effect_request::{EFFECT_TICK, EffectDisplay, EffectFrameArt, LIGHTNING_TICKS};

    const MAP: u8 = 0;
    const PARTICLES: EffectStyle = EffectStyle::new(true, EffectDisplay::Particles, EffectFrameArt::Enhanced);
    const BOTH: EffectStyle = EffectStyle { display: EffectDisplay::Both, ..PARTICLES };
    const CLASSIC: EffectStyle = EffectStyle::new(false, EffectDisplay::Frames, EffectFrameArt::Classic);
    const PLAYER: EffectEnd = EffectEnd { object: Some(EffectObject::Player), x: 1410, y: 1690, z: 5 };
    const CELL: EffectEnd = EffectEnd { object: None, x: 1420, y: 1690, z: 0 };
    /// An item and a collection effect of the test package, which loop, the effect as packets call it.
    const ITEM: u16 = ids::TILE as u16;
    const EFFECT: u16 = ids::PLAIN as u16 + 1;
    const STEP_MS: u32 = 16;
    /// By then the effect draws something.
    const FIRST_SPARK_MS: u64 = 400;
    /// Long enough for the last particles of a stopped effect.
    const DRAIN_STEPS: usize = 2_000;

    /// The effects, the package they load from and where the player is.
    struct Scene {
        active: ActiveEffects,
        package: Arc<EffectsEcPackage>,
        textures: TextureLayers,
        style: EffectStyle,
        player: Option<Vec3>,
    }

    impl Scene {
        fn new() -> Self {
            let (package, _) = open(TestPackage::standard());
            let textures = TextureLayers::load(&package).unwrap().0;
            let player = Some(PLAYER.cell_corner());
            Self { active: ActiveEffects::default(), package, textures, style: PARTICLES, player }
        }

        fn play(&mut self, request: EffectRequest, options: PlayOptions) -> EffectHandle {
            let handle = self.active.play(request, options);
            self.load();
            handle
        }

        fn load(&mut self) {
            while self.active.waiting() > 0 {
                self.active.load(self.style, |_| true, Some(&self.package), &FrameSources::default());
                std::thread::yield_now();
            }
        }

        fn step(&mut self, step_ms: u32) {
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
            self.active.draw(&self.textures, &mut frame, view, z_view, |stage| {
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
        PlayOptions { hold: Some(Duration::from_millis(age_ms)), ..default() }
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
            scene.play_with_picture(request, PlayOptions { hold: Some(age), ..default() });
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
}
