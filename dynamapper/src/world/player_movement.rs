use crate::render::view::camera::{PlayerCamera, UiCameraResource};
use crate::world::player::Player;
use crate::world::maps::WorldGeoData;
use crate::render::scene::RecomputeVisibleChunksEvent;
use crate::app::system_sets::*;
use crate::input::{InjectedPointer, effective_cursor_position};
use crate::prelude::*;
use crate::world::coords::UOVec4;
use crate::world::mobile_motion::{direction_of_step, step_secs, MobileMotion, Movement};
use crate::world::placed::PlacedObjectsRes;
use crate::world::statics::StaticsStoreRes;
use crate::world::walk_z::{body_step, nearest_floor_z, MapWalkCells};
use crate::content::{MapPlanesRes, TileMetaPackageRes};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use udd_assets::map_metadata::MapZBounds;
use uocf::world_z::clamp_world_z;

/// Base delay between tiles at speed multiplier 1.0 (20 steps per second).
const BASE_MOVE_COOLDOWN: f32 = 0.05;

/// The movement speed multiplier the preferences offer (`SectInput::movement_speed_multiplier`); a saved value
/// outside it moves at its nearest end.
pub const MOVEMENT_SPEED_MULTIPLIER_RANGE: std::ops::RangeInclusive<f32> = 0.1..=500.0;

pub struct PlayerMovementPlugin {
    pub registered_by: &'static str,
}
impl_tracked_plugin!(PlayerMovementPlugin);
impl Plugin for PlayerMovementPlugin {
    fn build(&self, app: &mut App) {
        log_plugin_build(self);
        app.insert_resource(MoveCooldown(Timer::from_seconds(
            BASE_MOVE_COOLDOWN,
            TimerMode::Repeating,
        )))
        .insert_resource(MoveDirection::default())
        .add_systems(
            Update,
            (
                sys_player_input,
                sys_player_move,
                sys_smooth_player_transform,
            )
                .chain()
                .in_set(MovementSystems::MovementActions)
                .run_if(not(|s: Res<Settings>| s.app.window.free_camera)),
        );
    }
}

#[derive(Resource, Default)]
pub struct MoveCooldown(Timer);

#[derive(Debug, Resource)]
pub struct MoveDirection {
    pub dir: Option<IVec2>,
    pub vertical_dir: i32,
    pub speed_multiplier: f32,
    /// The run key is held, or the cursor is far: a drawn body runs.
    pub run: bool,
}
impl Default for MoveDirection {
    fn default() -> Self {
        Self {
            dir: None,
            vertical_dir: 0,
            speed_multiplier: 1.0,
            run: false,
        }
    }
}

/// The cells a drawn body slides at most to its position; farther, it is placed there at once.
const MAX_SLIDE_CELLS: f32 = 2.0;

/// The mouse's speed multiplier from which a drawn body runs (`parse_mouse_movement`).
const MOUSE_RUN_SPEED_MULTIPLIER: f32 = 2.0;

/// Whether the player is drawn as a body, and whether it rides: then it moves at the client's pace
/// (`mobile_motion::step_secs`) times the movement speed, instead of the free speed of the marker.
pub(crate) fn drawn_body(settings: &Settings) -> Option<bool> {
    let world = &settings.core.world;
    (world.player_body != 0 && !world.hide_player).then_some(world.player_mount_body != 0)
}

// Reads WASD and Mouse "intent" and stores it
fn sys_player_input(
    keyboard_input: Res<ButtonInput<KeyCode>>,
    mouse_input: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    injected_pointer: Option<Res<InjectedPointer>>,
    camera_q: Query<(&Camera, &GlobalTransform), With<PlayerCamera>>,
    player_q: Query<&Transform, With<Player>>,
    mut move_dir: ResMut<MoveDirection>,
    mut egui_contexts: bevy_egui::EguiContexts,
    egui_ui_camera: Res<UiCameraResource>,
    settings: Res<Settings>,
) {
    // Keep movement and mouse cursor input separate. The keys typed into a text field move nothing, wherever the
    // pointer is.
    let mut keyboard_taken = false;
    if let Ok(ctx) = egui_contexts.ctx_mut() {
        if ctx.egui_wants_pointer_input() {
            move_dir.dir = None;
            move_dir.vertical_dir = 0;
            return;
        }
        keyboard_taken |= ctx.egui_wants_keyboard_input();
    }
    if let Some(ui_cam) = egui_ui_camera.0 {
        if let Ok(ctx) = egui_contexts.ctx_for_entity_mut(ui_cam) {
            if ctx.egui_wants_pointer_input() {
                move_dir.dir = None;
                move_dir.vertical_dir = 0;
                return;
            }
            keyboard_taken |= ctx.egui_wants_keyboard_input();
        }
    }

    // Mouse-driven movement still works even if movement keys are held.
    if let Some((mouse_dir, mouse_speed)) =
        parse_mouse_movement(&mouse_input, &windows, &camera_q, &player_q, injected_pointer.as_deref())
    {
        move_dir.dir = Some(mouse_dir);
        move_dir.speed_multiplier = mouse_speed;
        move_dir.run = mouse_speed >= MOUSE_RUN_SPEED_MULTIPLIER;
    } else if keyboard_taken {
        move_dir.dir = None;
        move_dir.speed_multiplier = 1.0;
        move_dir.run = false;
    } else {
        // Fallback to WASD.
        move_dir.dir = parse_wasd_movement(&keyboard_input);
        move_dir.speed_multiplier = 1.0;
        move_dir.run = keyboard_input.pressed(settings.keybindings.run);
    }

    move_dir.vertical_dir = if keyboard_taken { 0 } else { parse_vertical_movement(&keyboard_input, &settings) };
}

fn advance_horizontal_position(current_pos: UOVec4, dir: IVec2, max_x: u32, max_y: u32) -> UOVec4 {
    let next_x =
        (i32::from(current_pos.x) + dir.x).clamp(0, (max_x.saturating_sub(1)) as i32) as u16;
    let next_y =
        (i32::from(current_pos.y) + dir.y).clamp(0, (max_y.saturating_sub(1)) as i32) as u16;
    UOVec4::new(next_x, next_y, current_pos.z, current_pos.m)
}

fn advance_vertical_position(current_pos: UOVec4, vertical_dir: i32) -> UOVec4 {
    let next_z = clamp_world_z(i32::from(current_pos.z) + vertical_dir);
    UOVec4::new(current_pos.x, current_pos.y, next_z, current_pos.m)
}

fn parse_wasd_movement(keyboard_input: &Res<ButtonInput<KeyCode>>) -> Option<IVec2> {
    let mut dir = IVec2::ZERO;
    if keyboard_input.pressed(KeyCode::KeyW) {
        dir.y -= 1;
    }
    if keyboard_input.pressed(KeyCode::KeyS) {
        dir.y += 1;
    }
    if keyboard_input.pressed(KeyCode::KeyA) {
        dir.x -= 1;
    }
    if keyboard_input.pressed(KeyCode::KeyD) {
        dir.x += 1;
    }

    if dir != IVec2::ZERO {
        Some(dir)
    } else {
        None
    }
}

fn parse_mouse_movement(
    mouse_input: &Res<ButtonInput<MouseButton>>,
    windows: &Query<&Window, With<PrimaryWindow>>,
    camera_q: &Query<(&Camera, &GlobalTransform), With<PlayerCamera>>,
    player_q: &Query<&Transform, With<Player>>,
    injected_pointer: Option<&InjectedPointer>,
) -> Option<(IVec2, f32)> {
    if !mouse_input.pressed(MouseButton::Right) {
        return None;
    }

    let window = windows.single().ok()?;
    let cursor_pos = effective_cursor_position(window, injected_pointer)?;
    let (camera, camera_transform) = camera_q.single().ok()?;
    let player_transform = player_q.single().ok()?;

    let ray = camera
        .viewport_to_world(camera_transform, cursor_pos)
        .ok()?;

    // Find intersection with the player's current ground plane (Y-level)
    let ground_y = player_transform.translation.y;
    if ray.direction.y.abs() <= 0.0001 {
        return None;
    }

    let t = (ground_y - ray.origin.y) / ray.direction.y;
    let world_pos = ray.origin + ray.direction * t;

    let diff = world_pos - player_transform.translation;
    let diff_xz = Vec2::new(diff.x, diff.z);

    // Use Chebyshev distance for "tiles" distance (max of X or Z difference)
    let dist = diff_xz.abs().max_element();

    // Deadzone: stop if too close to target to prevent overshooting/vibrating.
    // In UO, you generally stop when you are "on" the tile.
    if dist <= 0.8 {
        return None;
    }

    let angle = diff_xz.y.atan2(diff_xz.x);
    let octant = (angle / (std::f32::consts::PI / 4.0)).round() as i32;
    let snapped_dir = match octant {
        0 => IVec2::new(1, 0),
        1 => IVec2::new(1, 1),
        2 => IVec2::new(0, 1),
        3 => IVec2::new(-1, 1),
        4 | -4 => IVec2::new(-1, 0),
        -3 => IVec2::new(-1, -1),
        -2 => IVec2::new(0, -1),
        -1 => IVec2::new(1, -1),
        _ => IVec2::ZERO,
    };

    if snapped_dir == IVec2::ZERO {
        return None;
    }

    // UO Speed logic: >= 3 tiles away = Run (2x speed)
    let speed_multiplier = if dist >= 3.0 { MOUSE_RUN_SPEED_MULTIPLIER } else { 1.0 };
    Some((snapped_dir, speed_multiplier))
}

fn parse_vertical_movement(keyboard_input: &Res<ButtonInput<KeyCode>>, settings: &Settings) -> i32 {
    let mut v_dir = 0;
    if keyboard_input.pressed(settings.keybindings.increase_z) {
        v_dir += 1;
    }
    if keyboard_input.pressed(settings.keybindings.decrease_z) {
        v_dir -= 1;
    }
    v_dir
}

/// The player's movement speed multiplier from the settings, within `MOVEMENT_SPEED_MULTIPLIER_RANGE`.
fn movement_speed(settings: &Settings) -> f32 {
    settings.app.input.movement_speed_multiplier
        .clamp(*MOVEMENT_SPEED_MULTIPLIER_RANGE.start(), *MOVEMENT_SPEED_MULTIPLIER_RANGE.end())
}

/// The time between two steps of the player at movement speed `speed`: a drawn body (`drawn_body`, whether it rides)
/// steps at the client's pace for walking or running, the marker at the base pace times the input's own speed
/// (`MoveDirection::speed_multiplier`).
fn step_interval(body: Option<bool>, run: bool, speed: f32, input_speed: f32) -> std::time::Duration {
    let secs = match body {
        Some(mounted) => step_secs(if run { Movement::Run } else { Movement::Walk }, mounted) / speed,
        None => BASE_MOVE_COOLDOWN / (speed * input_speed),
    };
    std::time::Duration::from_secs_f32(secs)
}

fn sys_player_move(
    time: Res<Time>,
    mut cooldown: ResMut<MoveCooldown>,
    move_dir: Res<MoveDirection>,
    mut query: Query<(&mut Transform, &mut Player, Option<&mut MobileMotion>)>,
    settings: Res<Settings>,
    mut chunk_recompute_writer: MessageWriter<RecomputeVisibleChunksEvent>,
    world_geo_data: Res<WorldGeoData>,
    ground: GroundData,
) {
    let body = drawn_body(&settings);
    let speed = movement_speed(&settings);
    let interval = step_interval(body, move_dir.run, speed, move_dir.speed_multiplier);
    if cooldown.0.duration() != interval {
        cooldown.0.set_duration(interval);
    }
    cooldown.0.tick(time.delta());
    // Every step the frame's time holds: one a frame would cap the speed at the frame rate.
    let steps = cooldown.0.times_finished_this_tick();

    // Only move if cooldown finished and a direction is pressed
    if steps > 0 {
        let smooth_movement = settings.app.input.smooth_movement;
        if let Some(dir) = move_dir.dir {
            for (mut transform, mut player, mut motion) in query.iter_mut() {
                for _ in 0..steps {
                    let current_pos = player
                        .current_pos
                        .unwrap_or_else(|| UOVec4::new(0, 0, 0, 0));
                    // A drawn body follows the ground, turns beside a corner it cannot cut and stops where the client
                    // blocks the step, facing it, as the client walks.
                    let (dir, ground_z) = match body.map_or(BodyStep::Unknown, |_| ground.step(current_pos, dir)) {
                        BodyStep::Walk(dir, z) => (dir, Some(z)),
                        BodyStep::Blocked => {
                            if let (Some(motion), Some(facing)) = (motion.as_deref_mut(), direction_of_step(dir)) {
                                motion.facing = facing;
                            }
                            break;
                        }
                        BodyStep::Unknown => (dir, None),
                    };
                    if let (Some(motion), Some(mounted)) = (motion.as_deref_mut(), body) {
                        motion.step(dir, move_dir.run, mounted, speed);
                    }
                    // Sync the UO coordinate state
                    let (max_x, max_y) =
                        if let Some(meta) = world_geo_data.maps.get(&(current_pos.m as u32)) {
                            (meta.width, meta.height)
                        } else {
                            (u16::MAX as u32, u16::MAX as u32)
                        };
                    let mut next_pos = advance_horizontal_position(current_pos, dir, max_x, max_y);
                    if let Some(z) = ground_z {
                        next_pos.z = z;
                    }
                    // Drawn where it is: a step against the map's edge goes nowhere.
                    if !smooth_movement {
                        transform.translation = next_pos.to_bevy_vec3_ignore_map();
                    }
                    let old_map = player.current_pos.map(|p| p.m);
                    player.current_pos = Some(next_pos);
                    if old_map != Some(next_pos.m) {
                        chunk_recompute_writer.write(RecomputeVisibleChunksEvent {});
                    }
                }
            }
            // NOTE: Do NOT call cooldown.0.reset() for a Repeating timer if we want to preserve
            // the fractional 'overflow' of the timer when the multiplier is high.
            // Repeating timers automatically wrap around.
        }

        if move_dir.vertical_dir != 0 {
            for (mut transform, mut player, _) in query.iter_mut() {
                let current_pos = player
                    .current_pos
                    .unwrap_or_else(|| UOVec4::new(0, 0, 0, 0));
                let next_pos = advance_vertical_position(current_pos, move_dir.vertical_dir);
                // Drawn where it is: a step past the height limit goes nowhere.
                if !smooth_movement {
                    transform.translation = next_pos.to_bevy_vec3_ignore_map();
                }
                let old_map = player.current_pos.map(|p| p.m);
                player.current_pos = Some(next_pos);
                if old_map != Some(next_pos.m) {
                    chunk_recompute_writer.write(RecomputeVisibleChunksEvent {});
                }
            }
        }
    }
}

/// The map data a drawn body walks on, the placed items among it.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct GroundData<'w> {
    map_planes: Option<Res<'w, MapPlanesRes>>,
    statics: Option<Res<'w, StaticsStoreRes>>,
    placed: Res<'w, PlacedObjectsRes>,
    tilemeta: Option<Res<'w, TileMetaPackageRes>>,
}

/// A drawn body's next step.
enum BodyStep {
    /// The step it takes and its z.
    Walk(IVec2, i16),
    /// The client blocks it: the body turns towards it and stays.
    Blocked,
    /// The map's data is not there: the step goes as asked, at the body's z.
    Unknown,
}

impl GroundData<'_> {
    /// The step of a drawn body at `pos` towards `dir`, as the client walks it (`body_step`).
    fn step(&self, pos: UOVec4, dir: IVec2) -> BodyStep {
        self.walk(pos, dir).unwrap_or(BodyStep::Unknown)
    }

    fn walk(&self, pos: UOVec4, dir: IVec2) -> Option<BodyStep> {
        let direction = direction_of_step(dir)?;
        let (x, y, z) = (i32::from(pos.x), i32::from(pos.y), i32::from(pos.z));
        self.with_cells(pos.m, |cells| match body_step(cells, x, y, z, direction) {
            Some((to_x, to_y, to_z)) => BodyStep::Walk(IVec2::new(to_x - x, to_y - y), uo_z(to_z)),
            None => BodyStep::Blocked,
        })
    }

    /// The floor of the cell of `pos` nearest its z (`nearest_floor_z`): its land or the top of a static a walker
    /// stands on. `None` without the map's data or with neither.
    pub(crate) fn nearest_floor(&self, pos: UOVec4) -> Option<i16> {
        let (x, y, z) = (i32::from(pos.x), i32::from(pos.y), i32::from(pos.z));
        self.with_cells(pos.m, |cells| nearest_floor_z(cells, x, y, z).map(uo_z)).flatten()
    }

    /// The z band of the map `map` (`MapPlane::z_band`): the client files' range without its data.
    pub(crate) fn z_band(&self, map: u8) -> MapZBounds {
        self.map_planes.as_ref().and_then(|planes| planes.0.get(usize::from(map))?.as_ref())
            .map_or(MapZBounds::CLIENT_FILES, |plane| plane.z_band())
    }

    /// `read` on the walk's cells of the map `map`; `None` without its data.
    fn with_cells<T>(&self, map: u8, read: impl FnOnce(&mut MapWalkCells<'_>) -> T) -> Option<T> {
        let (map_id, map) = (u32::from(map), usize::from(map));
        let plane = self.map_planes.as_ref()?.0.get(map)?.as_ref()?;
        let mut statics = self.statics.as_ref()?.0.get(map)?.as_ref()?.lock();
        let tilemeta = &self.tilemeta.as_ref()?.0;
        let mut cells = MapWalkCells::new(plane.package(), plane.size_cells(), plane.z_band(), &mut statics,
            &self.placed.0, map_id, tilemeta);
        Some(read(&mut cells))
    }
}

/// A walk's z as a UO position's.
fn uo_z(z: i32) -> i16 {
    clamp_world_z(z)
}

fn sys_smooth_player_transform(
    time: Res<Time>,
    settings: Res<Settings>,
    move_dir: Res<MoveDirection>,
    mut query: Query<(&mut Transform, &Player, Option<&mut MobileMotion>)>,
) {
    let Ok((mut transform, player, motion)) = query.single_mut() else {
        return;
    };
    // A drawn body's step time: it crosses a cell in it at an even pace, as the client slides a walking mobile.
    let body_step_secs = match (motion, drawn_body(&settings)) {
        (Some(mut motion), Some(mounted)) => {
            motion.tick(time.delta_secs(), settings.world_rendering.mobile_stop, move_dir.dir.is_some());
            Some(motion.step_secs(mounted))
        }
        _ => None,
    };
    if !settings.app.input.smooth_movement {
        return;
    }

    let Some(current_pos) = player.current_pos else {
        return;
    };

    let target = current_pos.to_bevy_vec3_ignore_map();
    let delta = target - transform.translation;
    if delta.length_squared() <= 0.000_001 {
        transform.translation = target;
        return;
    }

    if let Some(step_secs) = body_step_secs {
        // More than a step away (a teleport, a map change): there at once.
        if delta.x.abs() > MAX_SLIDE_CELLS || delta.z.abs() > MAX_SLIDE_CELLS {
            transform.translation = target;
            return;
        }
        let max_cells = time.delta_secs() / step_secs.max(f32::EPSILON);
        transform.translation = slide_towards(transform.translation, target, max_cells);
        return;
    }

    let smoothing = (time.delta_secs() * 14.0).clamp(0.0, 1.0);
    transform.translation = transform.translation.lerp(target, smoothing);
}

/// A drawn body's slide from `from` towards `target` by at most `max_cells` along each map axis. Its height follows
/// the slide evenly, as the client raises or lowers a stepping mobile over its step (ClassicUO `Mobile.ProcessSteps`,
/// `Offset.Z`): a body stepping up a stair or a slope neither floats over its cell nor sinks into the next one.
/// A change of height alone is made at once.
fn slide_towards(from: Vec3, target: Vec3, max_cells: f32) -> Vec3 {
    let towards = |from: f32, to: f32| from + (to - from).clamp(-max_cells, max_cells);
    let (x, z) = (towards(from.x, target.x), towards(from.z, target.z));
    let cells_left = |x: f32, z: f32| (target.x - x).abs().max((target.z - z).abs());
    let (before, after) = (cells_left(from.x, from.z), cells_left(x, z));
    let y = if before > 0.0 { target.y - (target.y - from.y) * (after / before) } else { target.y };
    Vec3::new(x, y, z)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::mobile_motion::{STEP_SECS_MOUNTED_RUN, STEP_SECS_WALK};
    use std::time::Duration;

    /// The keys typed into a text field move nothing, the pointer over the world: W held moves the player only once
    /// the field gives the keyboard back.
    #[test]
    fn keys_typed_into_a_text_field_do_not_move_the_player() {
        use bevy_egui::{EguiContext, PrimaryEguiContext, egui};
        let mut app = App::new();
        app.insert_resource(crate::settings::bundled_settings())
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<MoveDirection>()
            .init_resource::<UiCameraResource>()
            .init_resource::<bevy_egui::EguiUserTextures>()
            .add_systems(Update, sys_player_input);
        let context = app.world_mut().spawn((PrimaryEguiContext, EguiContext::default())).id();
        let field = egui::Id::new("text field");
        let focus = |app: &mut App, focused: bool| {
            let mut egui_context = app.world_mut().get_mut::<EguiContext>(context).unwrap();
            egui_context.get_mut().memory_mut(|memory| if focused { memory.request_focus(field) } else {
                memory.surrender_focus(field)
            });
        };
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyW);
        focus(&mut app, true);
        app.update();
        assert_eq!(app.world().resource::<MoveDirection>().dir, None);
        focus(&mut app, false);
        app.update();
        assert_eq!(app.world().resource::<MoveDirection>().dir, Some(IVec2::new(0, -1)));
    }

    /// With Smooth Movement off the player is drawn where it is: steps past the map's edge and the height limit move
    /// neither its position nor its drawing.
    #[test]
    fn without_smooth_movement_the_player_is_drawn_where_it_stops() {
        use crate::world::maps::{MapPlaneMetadata, WorldGeoData};
        const MAP_CELLS: u32 = 8;
        const STEPS: u32 = 3;
        let mut settings = crate::settings::bundled_settings();
        settings.app.input.smooth_movement = false;
        // No body: the steps go as asked, with no ground to stop them.
        settings.core.world.hide_player = true;
        let interval = step_interval(None, false, movement_speed(&settings), 1.0);
        let mut world_geo_data = WorldGeoData::default();
        world_geo_data.maps.insert(0, MapPlaneMetadata { id: 0, width: MAP_CELLS, height: MAP_CELLS });
        // On the map's east edge, at the top height, walking east and up.
        let start = UOVec4::new((MAP_CELLS - 1) as u16, 3, clamp_world_z(i32::MAX), 0);
        let mut app = App::new();
        app.insert_resource(settings)
            .insert_resource(world_geo_data)
            .insert_resource(MoveCooldown(Timer::new(interval, TimerMode::Repeating)))
            .insert_resource(MoveDirection { dir: Some(IVec2::X), vertical_dir: 1, ..default() })
            .init_resource::<Time>()
            .init_resource::<PlacedObjectsRes>()
            .add_message::<RecomputeVisibleChunksEvent>()
            .add_systems(Update, sys_player_move);
        let drawn_at = Transform::from_translation(start.to_bevy_vec3_ignore_map());
        let player = app.world_mut().spawn((Player { current_pos: Some(start), prev_rendered_pos: None }, drawn_at)).id();
        for _ in 0..STEPS {
            app.world_mut().resource_mut::<Time>().advance_by(interval);
            app.update();
        }
        assert!(app.world().get::<Player>(player).unwrap().current_pos == Some(start));
        assert_eq!(app.world().get::<Transform>(player).unwrap().translation, start.to_bevy_vec3_ignore_map());
    }

    #[test]
    fn the_movement_speed_divides_every_step_time() {
        const SPEED: f32 = 4.0;
        const MOUSE_SPEED: f32 = MOUSE_RUN_SPEED_MULTIPLIER;
        let secs = |interval: Duration| interval.as_secs_f32();
        assert!((secs(step_interval(None, false, SPEED, 1.0)) - BASE_MOVE_COOLDOWN / SPEED).abs() < 1e-6);
        assert!((secs(step_interval(None, false, SPEED, MOUSE_SPEED)) - BASE_MOVE_COOLDOWN / (SPEED * MOUSE_SPEED)).abs()
            < 1e-6);
        // A drawn body walks and runs at the client's pace times the speed, on foot or riding.
        assert!((secs(step_interval(Some(false), false, SPEED, 1.0)) - STEP_SECS_WALK / SPEED).abs() < 1e-6);
        assert!((secs(step_interval(Some(true), true, SPEED, 1.0)) - STEP_SECS_MOUNTED_RUN / SPEED).abs() < 1e-6);
    }

    /// A frame takes every step its time holds: at one step a frame, the speed stopped at the frame rate.
    #[test]
    fn a_frame_takes_every_step_its_time_holds() {
        const FRAMES_PER_SEC: u32 = 30;
        const SPEED: f32 = 4.0;
        let interval = step_interval(None, false, SPEED, 1.0);
        let mut cooldown = Timer::new(interval, TimerMode::Repeating);
        let frame = Duration::from_secs(1) / FRAMES_PER_SEC;
        let steps: u32 = (0..FRAMES_PER_SEC).map(|_| cooldown.tick(frame).times_finished_this_tick()).sum();
        let expected = (SPEED / BASE_MOVE_COOLDOWN).round() as u32;
        assert!(steps + 1 >= expected && steps <= expected, "{steps} steps in a second, expected {expected}");
        assert!(steps > FRAMES_PER_SEC);
    }

    #[test]
    fn a_saved_movement_speed_out_of_range_moves_at_its_nearest_end() {
        let mut settings = crate::settings::bundled_settings();
        settings.app.input.movement_speed_multiplier = 0.0;
        assert_eq!(movement_speed(&settings), *MOVEMENT_SPEED_MULTIPLIER_RANGE.start());
        settings.app.input.movement_speed_multiplier = f32::MAX;
        assert_eq!(movement_speed(&settings), *MOVEMENT_SPEED_MULTIPLIER_RANGE.end());
    }

    #[test]
    fn a_stepping_body_rises_with_its_slide() {
        let rise = crate::world::coords::scale_uo_z_to_bevy_units(10.0);
        let (from, target) = (Vec3::ZERO, Vec3::new(1.0, rise, 0.0));
        let quarter = slide_towards(from, target, 0.25);
        assert!((quarter.x - 0.25).abs() < 1e-6 && (quarter.y - rise * 0.25).abs() < 1e-6, "{quarter}");
        let half = slide_towards(quarter, target, 0.25);
        assert!((half.y - rise * 0.5).abs() < 1e-6, "{half}");
        assert_eq!(slide_towards(half, target, 1.0), target);
        // A diagonal step: the height follows the longer axis.
        let diagonal = slide_towards(from, Vec3::new(1.0, rise, 1.0), 0.5);
        assert!((diagonal.y - rise * 0.5).abs() < 1e-6, "{diagonal}");
        // A height change alone: at once.
        assert_eq!(slide_towards(target, target + Vec3::Y, 0.25), target + Vec3::Y);
    }
}
