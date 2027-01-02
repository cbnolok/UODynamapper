use crate::settings::{AntiAliasingMode, SectGraphics, Settings};
use crate::world::player::Player;
use crate::render::scene::RecomputeVisibleChunksEvent;
use super::footprint::{camera_ground_footprint, FreeCameraFootprint};
use crate::render::terrain::draw_mesh::scale_from_zoom;
use crate::export::ExportJob;
use crate::app::system_sets::*;
use crate::input::camera_input::{sys_camera_zoom, sys_free_camera_movement};
use crate::prelude::*;
use crate::util_lib::math::Between;
use bevy::anti_alias::{fxaa::Fxaa, smaa::Smaa};
use bevy::camera::{CameraMainTextureUsages, CameraOutputMode, CameraUpdateSystems, ScalingMode};
use bevy::light::cluster::{ClusterConfig, GlobalClusterSettings};
use bevy::math::DVec2;
use bevy::prelude::*;
use bevy::render::render_resource::{BlendState, TextureUsages};
use bevy::ui::IsDefaultUiCamera;
use bevy::window::Window;
use udd_assets::map_metadata::MapZBounds;

pub const UO_TILE_PIXEL_SIZE: f32 = 44.0;

/* PUBLIC CONSTANTS: ZOOM */
pub const DEFAULT_ZOOM: f32 = 1.0;
pub const MIN_ZOOM: f32 = 0.25;
pub const MAX_ZOOM: f32 = 50.0;
pub(crate) mod perspective;
pub(crate) mod whole_pixels;
pub(crate) use whole_pixels::{sys_snap_camera_to_whole_pixels, DrawnCameraShift};

#[derive(Resource, Default)]
pub struct UiCameraResource(pub Option<Entity>);

/* RENDERING MAGIC CONSTANTS */
/// The orthographic camera's depth range, in view z from the camera: from ORTHO_NEAR behind it to ORTHO_FAR in front.
/// Only a view that reaches past them widens it (`orthographic_depth_range`); every other keeps them exactly.
const ORTHO_NEAR: f32 = -1000.0;
const ORTHO_FAR: f32 = 1000.0;
/// How much farther along the line of sight the isometric view shows the ground at a point of the screen one view unit
/// higher: the view's up axis (-1, 2, -1) / sqrt 6 rises 2 / sqrt 6 a unit, its back axis (1, 1, 1) / sqrt 3 rises
/// 1 / sqrt 3, so level ground one view unit up the screen lies sqrt 2 units farther.
const ORTHO_SIGHT_DEPTH_PER_VIEW_HEIGHT: f32 = std::f32::consts::SQRT_2;
/// How much nearer along the line of sight the isometric view shows a point one world unit higher at the same point of
/// the screen: sqrt 3 (from the two rises above).
const ORTHO_SIGHT_DEPTH_PER_WORLD_HEIGHT: f32 = 1.7320508;

/// sqrt(3) makes the two ground diagonals project to equal lengths at the
/// isometric pitch. The former trial-and-error value 1.79 stretched the grid.
pub(crate) const ORTHO_WIDTH_SCALE_FACTOR: f32 = 1.7320508;

/// Factor to correct the rendered tile size to our desired size.
/// Due to the orthographic projection, pixel size is not 1:1 but it will be distorted.
pub const TILE_SIZE_FACTOR: f32 = {
    // Correct the isometric diagonal's size exactly; the old measured width
    // of 62 approximated 44*sqrt(2), leaving a small horizontal scale error.
    const MEASURED_TILE_PIXEL_SIZE: f32 = UO_TILE_PIXEL_SIZE * std::f32::consts::SQRT_2;
    // The pixel width and height of a diamond tile at neutral zoom (UO standard).
    const DESIRED_TILE_PIXEL_SIZE: f32 = UO_TILE_PIXEL_SIZE;
    MEASURED_TILE_PIXEL_SIZE / DESIRED_TILE_PIXEL_SIZE
};

pub(crate) const ORTHO_SIZE_FACTOR: f32 = {
    const DESIRED_TILE_PIXEL_SIZE: f32 = UO_TILE_PIXEL_SIZE;
    // Calculate correction factor to scale down the rendered size via the projection settings.
    DESIRED_TILE_PIXEL_SIZE / TILE_SIZE_FACTOR
};

/// ORTHO_SIZE_FACTOR and ORTHO_WIDTH_SCALE_FACTOR without their f32 rounding: 44 / sqrt 2 and sqrt 3, for
/// `orthographic_pixels_per_view_unit`.
const ORTHO_SIZE_FACTOR_EXACT: f64 = UO_TILE_PIXEL_SIZE as f64 / std::f64::consts::SQRT_2;
const ORTHO_WIDTH_SCALE_FACTOR_EXACT: f64 = 1.732_050_807_568_877_2;

/// The physical pixels a view unit spans across and up the screen in the orthographic projection
/// `sys_update_camera_projection_to_view` sets, of scale `zoom`, in a window of scale factor `scale_factor`: from
/// the definitions of its factors, without the f32 rounding of its matrix, which a point projected from the camera's
/// distance to the map's origin takes to hundredths of a pixel (`whole_pixels::whole_pixel_snap`). At zoom 1 and scale
/// factor 1 a cell's corners lie 22 px apart either way.
pub(crate) fn orthographic_pixels_per_view_unit(zoom: f32, scale_factor: f32) -> DVec2 {
    DVec2::new(1.0, ORTHO_WIDTH_SCALE_FACTOR_EXACT) * ORTHO_SIZE_FACTOR_EXACT * f64::from(scale_factor)
        / f64::from(zoom)
}

/// The orthographic camera's depth range, near and far, for a view `view_height` view units tall (its
/// `ScalingMode::Fixed` height times its scale, the zoom) on a map of the z band `z_band`: ORTHO_NEAR and ORTHO_FAR
/// exactly while they hold what the view shows, as far either way as it reaches past them.
///
/// The camera sits `PlayerCamera::BASE_OFFSET_FROM_PLAYER` from the player, at the view's centre. The view's top and
/// bottom edges show the ground at the player's height half the view's height times ORTHO_SIGHT_DEPTH_PER_VIEW_HEIGHT
/// beyond and before the player. Everything else it shows lies within the heights the camera can show
/// (`perspective::shown_heights`: the lowest land, the tallest sprite on the highest), and the logical points the depth
/// takes (art/depth.wesl) near height 0: at most that span of heights from the player's, each world unit of it
/// ORTHO_SIGHT_DEPTH_PER_WORLD_HEIGHT along the line of sight. The range reaches as far either way, the camera's
/// distance from the player included, which only the far end needs.
///
/// The near end must also hold the land's vertices past the bottom edge: a land triangle with a vertex past the near
/// plane is clipped whole, its part on the screen too (land/main.wesl `vertex`), and the far zooms' land quads, 32
/// cells a side at zoom 50 (terrain/draw_mesh.rs `mesh_for_scale`), reach up to 2 x 32 / sqrt 3 units nearer than the
/// ground shown along the bottom edge. With the highest land there under a player on the lowest, they need 68.4 of the
/// 72.1 units the range reaches past the ground at the player's height on a map within the client files' z, and leave
/// the same 3.6 units to spare on any z band. The range holds them only because it takes the camera's distance and the
/// sprite tops on the near side too, so it cannot be narrowed to the points the view shows.
///
/// A cave's fragments, moved nearer by its lift (art/depth.wesl `cave_lift`), can pass the near end along the bottom
/// edge: a logical depth is clamped to the range (`projected_view_z_depth`), so they still draw over the land they show
/// through, but every clamped fragment takes the near depth, and among themselves they fall back to the draw order.
/// The perspective camera's range takes in the lift (perspective/depth.rs `needed_range`); this one leaves it
/// out on purpose, so that more views keep ORTHO_NEAR and ORTHO_FAR. At worst, a cave static 591 px tall on the highest
/// land along the bottom edge with the player on the lowest, they pass the near end by about 10 units on a map within
/// the client files' z and about 110 on one of the full 10-bit z band.
///
/// On a map within the client files' z the range widens from zoom 50 in a window about 1,415 px tall, to 1,182 units
/// either way in 2880 x 1692.
pub(crate) fn orthographic_depth_range(view_height: f32, z_band: MapZBounds) -> (f32, f32) {
    let (low, high) = perspective::shown_heights(z_band);
    let ground = 0.5 * view_height * ORTHO_SIGHT_DEPTH_PER_VIEW_HEIGHT;
    let heights = (high.max(0.0) - low.min(0.0)) * ORTHO_SIGHT_DEPTH_PER_WORLD_HEIGHT;
    let reach = ground + heights + PlayerCamera::BASE_OFFSET_FROM_PLAYER.length();
    (ORTHO_NEAR.min(-reach), ORTHO_FAR.max(reach))
}

#[derive(Resource, Clone, Copy, Debug)]
pub struct RenderZoom(pub f32);

impl Default for RenderZoom {
    fn default() -> Self {
        RenderZoom(DEFAULT_ZOOM)
    }
}
impl RenderZoom {
    pub fn write_val(&mut self, val: f32) {
        self.0 = val.clamp(MIN_ZOOM, MAX_ZOOM);
    }
}

#[derive(Component, Clone, Copy, Debug, Default)]
#[component(clone_behavior = Ignore)]
#[require(DrawnCameraShift)]
pub struct PlayerCamera;
impl PlayerCamera {
    pub const BASE_OFFSET_FROM_PLAYER: Vec3 = Vec3::new(5.0, 5.0, 5.0);

    pub fn perspective_offset(window_height: f32, zoom: f32) -> Vec3 {
        // The orbit distance matches the orthographic framing, with the art view's pitch.
        // The lens supplies vertical stretch instead of changing the camera pose.
        Vec3::ONE.normalize() * perspective::orbit_distance(window_height, zoom)
    }
}

pub struct CameraPlugin {
    pub registered_by: &'static str,
}
impl_tracked_plugin!(CameraPlugin);

impl Plugin for CameraPlugin {
    fn build(&self, app: &mut App) {
        log_plugin_build(self);
        disable_light_clustering(app);
        app.init_resource::<UiCameraResource>()
            .insert_resource(RenderZoom::default())
            .add_systems(
                Startup,
                sys_setup_cam.in_set(StartupSystems::SetupSceneStage1),
            )
            .add_systems(
                Update,
                sys_apply_world_camera_graphics_settings
                    .run_if(resource_changed::<Settings>)
                    .in_set(MovementSystems::UpdateCamera), // or some appropriate set
            )
            // In export mode the export job owns the world camera: its target, projection and placement.
            .add_systems(
                Update,
                sys_update_camera_projection_to_view.run_if(not(resource_exists::<ExportJob>)),
            )
            .add_systems(
                Update,
                (
                    sys_camera_zoom,
                    sys_camera_follow_player
                        .run_if(not(|s: Res<Settings>| s.app.window.free_camera)),
                    sys_free_camera_movement.run_if(|s: Res<Settings>| s.app.window.free_camera),
                    sys_stream_free_camera_view
                        .after(sys_camera_zoom)
                        .after(sys_free_camera_movement)
                        .after(sys_update_camera_projection_to_view),
                )
                    .run_if(not(resource_exists::<ExportJob>))
                    .in_set(MovementSystems::UpdateCamera),
            )
            // The view drawn this frame, once the camera's pose and projection are set.
            .add_systems(
                Update,
                sys_snap_camera_to_whole_pixels
                    .after(sys_camera_zoom)
                    .after(sys_camera_follow_player)
                    .after(sys_free_camera_movement)
                    .after(sys_update_camera_projection_to_view)
                    .run_if(not(resource_exists::<ExportJob>))
                    .in_set(MovementSystems::UpdateCamera),
            )
            // After the camera's pose and before its matrices, which the light buffer's camera copies.
            .add_systems(
                PostUpdate,
                perspective::sys_fit_perspective_depth
                    .run_if(not(resource_exists::<ExportJob>))
                    .before(CameraUpdateSystems),
            );
    }
}

/// Nothing draws with Bevy's clustered lights: there are no point or spot lights, light probes or clustered decals.
/// Every 3D camera, the ones spawned later included (the light buffer's), gets `ClusterConfig::None`, so Bevy's
/// clustering skips it each frame. GPU clustering goes off first: its path builds a zero-sized texture for a view
/// without clusters, which wgpu refuses.
fn disable_light_clustering(app: &mut App) {
    app.register_required_components_with::<Camera3d, ClusterConfig>(|| ClusterConfig::None)
        .add_systems(Startup, sys_disable_gpu_light_clustering);
}

/// `PbrPlugin` inserts the settings once the renderer exists; the render world copies them when they change.
fn sys_disable_gpu_light_clustering(settings: Option<ResMut<GlobalClusterSettings>>) {
    if let Some(mut settings) = settings {
        settings.gpu_clustering = None;
    }
}

/// The uses of the main texture that the world camera and the UI camera share: Bevy gives two cameras of a target one
/// texture only when their uses are the same. The particle effects are copied back into it (render/effects/pass.rs).
fn shared_main_texture_usages() -> CameraMainTextureUsages {
    CameraMainTextureUsages::default().with(TextureUsages::COPY_DST)
}

fn sys_setup_cam(
    mut commands: Commands,
    windows: Query<&Window>,
    render_zoom: Res<RenderZoom>,
    settings: Res<Settings>,
) {
    log_system_add_startup::<CameraPlugin>(StartupSystems::SetupSceneStage1, fname!());
    let main_window = windows.single().unwrap();
    let window_width = main_window.resolution.width();
    let window_height = main_window.resolution.height() / ORTHO_WIDTH_SCALE_FACTOR;
    let zoom = render_zoom.0;
    assert!(zoom.between(MIN_ZOOM, MAX_ZOOM));

    // Compute the orthographic width/height (world units) so that visible tiles fill the window at tile size/zoom.
    // How many world units can fit horizontally & vertically?
    let ortho_width = window_width / ORTHO_SIZE_FACTOR;
    let ortho_height = window_height / ORTHO_SIZE_FACTOR;
    //println!("Ortographic camera width={ortho_width}, height={ortho_height}");
    // The map is not known yet: sys_update_camera_projection_to_view fits the depth range to its z band.
    let (ortho_near, ortho_far) = orthographic_depth_range(ortho_height * zoom, MapZBounds::CLIENT_FILES);

    // Find player start position for focus (if needed).
    let start_p = settings.session_state.world.last_p;
    let player_start_pos: Vec3 = start_p.to_bevy_vec3_ignore_map();

    let projection = if settings.app.window.perspective_camera {
        perspective::projection()
    } else {
        Projection::Orthographic(OrthographicProjection {
            // NOTE: You control zoom by adjusting .scale (or by adjusting orthographic width/height).
            scale: 1.0 * zoom,
            scaling_mode: ScalingMode::Fixed {
                width: ortho_width,
                height: ortho_height,
            },
            near: ortho_near,
            far: ortho_far,
            ..OrthographicProjection::default_3d()
        })
    };

    let offset = if settings.app.window.perspective_camera {
        PlayerCamera::perspective_offset(main_window.resolution.height(), zoom)
    } else {
        PlayerCamera::BASE_OFFSET_FROM_PLAYER
    };

    // Setup world camera - order 0 to render the 3D world FIRST
    let world_cam = commands
        .spawn((
            PlayerCamera,
            Camera3d::default(),
            // Disable Bevy's fullscreen tonemapping pass: the land shader already
            // performs its own Reinhard tonemapping, and the default
            // Tonemapping::ReinhardLuminance adds a redundant resolution-dependent
            // fullscreen blit every frame.
            //bevy::core_pipeline::tonemapping::Tonemapping::None,
            // Depth prepass: writes depth in a cheap pass (vertex-only, no custom
            // fragment work) so the main pass benefits from hardware early-z
            // rejection of occluded fragments behind terrain elevation.
            //bevy::core_pipeline::prepass::DepthPrepass,
            Camera {
                order: 0, // Render world first
                // The UI camera draws on the same main texture and writes it to the window.
                output_mode: CameraOutputMode::Skip,
                ..default()
            },
            shared_main_texture_usages(),
            projection,
            Transform::from_translation(player_start_pos + offset)
                .looking_at(player_start_pos, Vec3::Y),
            GlobalTransform::default(),
        ))
        .id();

    // Setup dedicated UI camera - order 1 to render UI ON TOP of the 3D world
    // Camera2d MUST be used for Bevy UI to work, regardless of order
    let ui_cam = commands
        .spawn((
            Camera2d,
            Camera {
                order: 10,                           // Render UI after world (on top)
                clear_color: ClearColorConfig::None, // Don't clear, just overlay
                // The only write to the window, the world with the UI over it (the world camera skips its own), so
                // this camera must stay active. Bevy would alpha-blend it, not being the window's first camera.
                output_mode: CameraOutputMode::Write {
                    blend_state: Some(BlendState::REPLACE),
                    clear_color: ClearColorConfig::Default,
                },
                ..default()
            },
            shared_main_texture_usages(),
            IsDefaultUiCamera,
            // Explicitly attach the egui context and its pass schedule to avoid
            // relying on insertion hooks/order nuances.
            bevy_egui::PrimaryEguiContext,
            //bevy_egui::EguiContext::default(),
            //EguiMultipassSchedule::new(EguiPrimaryContextPass),
        ))
        .id();

    commands.insert_resource(UiCameraResource(Some(ui_cam)));

    apply_world_camera_graphics_settings(
        &mut commands,
        world_cam,
        Some(ui_cam),
        &settings.graphics,
    );

    console_logger::one(LogSev::Debug, LogAbout::Camera, "Spawned.");
}

//------------------------------------
// Graphic Settings Updates
//------------------------------------

// Anti-aliasing in this scene ended up being much less straightforward than
// Bevy's public API suggests, so keep the reasoning here close to the code.
//
// What we learned while debugging the black-screen regressions:
//
// 1. Post-process AA (FXAA/SMAA) must be treated separately from MSAA.
//    In practice, Bevy expects FXAA/SMAA to be enabled by attaching their
//    dedicated components to the 3D camera, while classic MSAA is controlled
//    through the camera's `Msaa` component.
//
// 2. Forcing `Hdr` on this camera was a dead end here.
//    We tried it because some internal Bevy post-process code paths are easier
//    to reason about in HDR, but in this project it caused severe regressions:
//    our custom land shader already performs its own tonemapping step, while
//    Bevy's 3D pipeline also expects to tonemap HDR views for StandardMaterial.
//    That combination produced black output / double-processing depending on
//    the exact camera state.
//
// 3. Disabling Bevy tonemapping globally was also wrong.
//    Even when that looked like a plausible fix for the custom shader, it broke
//    Bevy's StandardMaterial path (the player cube and other stock 3D content).
//    The result was another black-screen branch.  So this file must NOT try to
//    outsmart Bevy by overriding HDR/tonemapping policy per camera.
//
// 4. The final reliable rule was: keep both cameras on the same MSAA sample
//    count when they render to the same target, and only attach FXAA/SMAA to
//    the world camera.
//    The UI camera should not run post-process AA itself, but it still needs a
//    matching `Msaa` component so Bevy does not end up composing views that use
//    incompatible sample counts on the same window target.
//
// 5. Camera-side AA selection is intentionally limited to component wiring.
//    If FXAA/SMAA ever appear to do nothing, also verify the application-level
//    anti-alias plugin/bootstrap in the app setup.  This function only manages
//    per-camera state and deliberately avoids wider render-pipeline overrides.

fn sys_apply_world_camera_graphics_settings(
    mut commands: Commands,
    camera_q: Query<Entity, With<PlayerCamera>>,
    ui_camera: Res<UiCameraResource>,
    settings: Res<Settings>,
    mut applied_mode: Local<Option<AntiAliasingMode>>,
) {
    log_system_add_update::<CameraPlugin>(fname!());
    // Settings change for unrelated reasons, the player's position among them on every step: re-insert the
    // cameras' AA components only when the mode itself changes.
    if *applied_mode == Some(settings.graphics.anti_aliasing) {
        return;
    }
    if let Some(camera_entity) = camera_q.iter().next() {
        *applied_mode = Some(settings.graphics.anti_aliasing);
        apply_world_camera_graphics_settings(
            &mut commands,
            camera_entity,
            ui_camera.0,
            &settings.graphics,
        );
    }
}

fn apply_world_camera_graphics_settings(
    commands: &mut Commands,
    world_camera: Entity,
    ui_camera: Option<Entity>,
    graphics: &SectGraphics,
) {
    // FXAA/SMAA are post-process techniques, so they run with MSAA disabled.
    // True MSAA modes keep the selected sample count instead.
    let msaa = match graphics.anti_aliasing {
        AntiAliasingMode::Off | AntiAliasingMode::Fxaa | AntiAliasingMode::Smaa => Msaa::Off,
        AntiAliasingMode::Msaa2x => Msaa::Sample2,
        AntiAliasingMode::Msaa4x => Msaa::Sample4,
    };

    // Keep the UI camera aligned with the world camera sample count.
    // During debugging we hit a black-screen failure mode when only the 3D
    // camera changed `Msaa` while the UI camera kept Bevy's default sampling
    // path on the same window target.
    if let Some(ui_camera) = ui_camera {
        commands.entity(ui_camera).insert(msaa);
    }

    let mut entity_commands = commands.entity(world_camera);
    entity_commands.insert(msaa);

    // Only the world camera gets the post-process AA components.
    // The UI camera keeps its normal rendering path and just mirrors MSAA.
    //
    // Do not add `Hdr`, remove `Hdr`, or override `Tonemapping` here.
    // Those experiments were exactly what caused the earlier regressions.
    match graphics.anti_aliasing {
        AntiAliasingMode::Off => {
            entity_commands.remove::<Fxaa>().remove::<Smaa>();
        }
        AntiAliasingMode::Fxaa => {
            entity_commands.insert(Fxaa::default()).remove::<Smaa>();
        }
        AntiAliasingMode::Smaa => {
            entity_commands.remove::<Fxaa>().insert(Smaa::default());
        }
        AntiAliasingMode::Msaa2x => {
            entity_commands.remove::<Fxaa>().remove::<Smaa>();
        }
        AntiAliasingMode::Msaa4x => {
            entity_commands.remove::<Fxaa>().remove::<Smaa>();
        }
    }
}

//------------------------------------
// World light
//------------------------------------

fn sys_update_camera_projection_to_view(
    mut camera_q: Query<&mut Projection, With<PlayerCamera>>,
    windows: Query<&Window>,
    render_zoom: Res<RenderZoom>,
    mut chunk_recompute_writer: MessageWriter<RecomputeVisibleChunksEvent>,
    settings: Res<Settings>,
    scene_state: Res<crate::render::scene::SceneStateData>,
    map_planes: Option<Res<crate::content::MapPlanesRes>>,
) {
    let main_window = windows.single().unwrap();
    let window_width = main_window.resolution.width();
    let window_height = main_window.resolution.height() / ORTHO_WIDTH_SCALE_FACTOR;
    let zoom = render_zoom.0;
    assert!(zoom.between(MIN_ZOOM, MAX_ZOOM));

    // Compute the orthographic width/height (world units) so that visible tiles fill the window at tile size/zoom.
    // How many world units can fit horizontally & vertically?
    let ortho_width = window_width / ORTHO_SIZE_FACTOR;
    let ortho_height = window_height / ORTHO_SIZE_FACTOR;

    let mut proj = camera_q.single_mut().unwrap();
    let is_perspective = settings.app.window.perspective_camera;

    let mut projection_changed = false;

    // Toggle logic
    let transition_to_persp = is_perspective && matches!(*proj, Projection::Orthographic(_));
    let transition_to_ortho = !is_perspective && proj.is_perspective();

    if transition_to_persp {
        *proj = perspective::projection();
        projection_changed = true;
    } else if transition_to_ortho {
        // Its scaling, scale and depth range are set below.
        *proj = Projection::Orthographic(OrthographicProjection::default_3d());
        projection_changed = true;
    }

    match *proj {
        Projection::Orthographic(ref mut ortho) => {
            match ortho.scaling_mode {
                ScalingMode::Fixed { width, height } => {
                    if (width - ortho_width).abs() > f32::EPSILON
                        || (height - ortho_height).abs() > f32::EPSILON
                    {
                        ortho.scaling_mode = ScalingMode::Fixed {
                            width: ortho_width,
                            height: ortho_height,
                        };
                        projection_changed = true;
                    }
                }
                _ => {
                    ortho.scaling_mode = ScalingMode::Fixed {
                        width: ortho_width,
                        height: ortho_height,
                    };
                    projection_changed = true;
                }
            }

            if (ortho.scale - zoom).abs() > f32::EPSILON {
                ortho.scale = 1.0 * zoom;
                projection_changed = true;
            }

            let z_band = crate::world::maps::map_z_band(map_planes.as_deref(), scene_state.map_id);
            let depth_range = orthographic_depth_range(ortho_height * zoom, z_band);
            if (ortho.near, ortho.far) != depth_range {
                (ortho.near, ortho.far) = depth_range;
                projection_changed = true;
            }
        }
        _ => {}
    }

    if projection_changed {
        chunk_recompute_writer.write(RecomputeVisibleChunksEvent {});
    }
}

fn sys_camera_follow_player(
    mut camera_q: Query<&mut Transform, (With<PlayerCamera>, Without<Player>)>,
    player_q: Query<&Transform, (With<Player>, Without<PlayerCamera>)>,
    mut chunk_recompute_writer: MessageWriter<RecomputeVisibleChunksEvent>,
    mut last_camera_chunk: Local<Option<(i32, i32)>>,
    settings: Res<Settings>,
    render_zoom: Res<RenderZoom>,
    windows: Query<&Window>,
) {
    let mut camera_transform = match camera_q.single_mut().ok() {
        Some(t) => t,
        None => return,
    };
    let player_transform = match player_q.single().ok() {
        Some(t) => t,
        None => return,
    };

    // The setting, not the projection, which sys_update_camera_projection_to_view may switch after this system.
    let perspective = settings.app.window.perspective_camera;
    let offset = if perspective {
        // The window is gone for the last frames of an exit.
        let Ok(window) = windows.single() else { return };
        PlayerCamera::perspective_offset(window.resolution.height(), render_zoom.0)
    } else {
        PlayerCamera::BASE_OFFSET_FROM_PLAYER
    };

    let desired_transform = follow_pose(player_transform.translation, offset, perspective);

    if *camera_transform != desired_transform {
        *camera_transform = desired_transform;

        let cam_translation = camera_transform.translation;
        let current_camera_chunk = (
            (cam_translation.x.floor() as i32)
                .div_euclid(crate::render::terrain::TILE_NUM_PER_CHUNK_DIM as i32),
            (cam_translation.z.floor() as i32)
                .div_euclid(crate::render::terrain::TILE_NUM_PER_CHUNK_DIM as i32),
        );
        if *last_camera_chunk != Some(current_camera_chunk) {
            *last_camera_chunk = Some(current_camera_chunk);
            chunk_recompute_writer.write(RecomputeVisibleChunksEvent {});
        }
    }
}

/// The follow camera's pose: `offset` from `target`, looking at it. The `perspective` camera looks from its position to
/// the target (`Transform::looking_at`): it is not snapped to whole pixels, and keeps the pictures of that pose. The
/// orthographic one looks along -`offset` (`Transform::looking_to`): the f32 difference of its position and the target
/// rounds differently at each position, so the camera turned by up to 3e-5 radians from one frame to the next, which
/// moves the picture of a far point by pixels, and the whole-pixel snap anchors to one, the world's origin
/// (`whole_pixels::whole_pixel_snap`).
pub(crate) fn follow_pose(target: Vec3, offset: Vec3, perspective: bool) -> Transform {
    let pose = Transform::from_translation(target + offset);
    if perspective { pose.looking_at(target, Vec3::Y) } else { pose.looking_to(-offset, Vec3::Y) }
}

/// While the free camera is on, keeps `FreeCameraFootprint` on the tiles its view covers, and asks for a recompute
/// only when that changes: the land chunks follow the camera's view, not the player. Turning it off removes the
/// footprint, and the chunks go back to the player's.
fn sys_stream_free_camera_view(
    mut commands: Commands,
    settings: Res<Settings>,
    scene_state: Res<crate::render::scene::SceneStateData>,
    map_planes: Option<Res<crate::content::MapPlanesRes>>,
    camera_q: Query<(&Transform, &Projection), With<PlayerCamera>>,
    windows: Query<&Window>,
    render_zoom: Res<RenderZoom>,
    footprint: Option<Res<FreeCameraFootprint>>,
    mut chunk_recompute_writer: MessageWriter<RecomputeVisibleChunksEvent>,
) {
    if !settings.app.window.free_camera {
        if footprint.is_some() {
            commands.remove_resource::<FreeCameraFootprint>();
            chunk_recompute_writer.write(RecomputeVisibleChunksEvent {});
        }
        return;
    }
    let (Ok((transform, projection)), Ok(window)) = (camera_q.single(), windows.single()) else {
        return;
    };
    let zoom = render_zoom.0.clamp(MIN_ZOOM, MAX_ZOOM);
    let viewport = Vec2::new(window.width(), window.height());
    let current = FreeCameraFootprint(camera_ground_footprint(
        projection,
        transform,
        viewport,
        zoom,
        scale_from_zoom(zoom),
        crate::world::maps::map_z_band(map_planes.as_deref(), scene_state.map_id),
    ));
    if footprint.as_deref() != Some(&current) {
        commands.insert_resource(current);
        chunk_recompute_writer.write(RecomputeVisibleChunksEvent {});
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::statics::static_placement::cell_depth_anchor;
    use crate::world::coords::scale_uo_z_to_bevy_units;

    const TEST_MAP_SIZE: (u32, u32) = (7168, 4096);
    const TEST_VIEWPORT: Vec2 = Vec2::new(1900.0, 1000.0);

    /// The follow camera's projection in a window `viewport` px at zoom `zoom` on a map of the z band `z_band`, as
    /// `sys_update_camera_projection_to_view` sets it.
    pub(super) fn follow_orthographic_projection(viewport: Vec2, zoom: f32, z_band: MapZBounds) -> Projection {
        let height = viewport.y / ORTHO_WIDTH_SCALE_FACTOR / ORTHO_SIZE_FACTOR;
        let (near, far) = orthographic_depth_range(height * zoom, z_band);
        Projection::Orthographic(OrthographicProjection {
            near,
            far,
            scaling_mode: ScalingMode::Fixed { width: viewport.x / ORTHO_SIZE_FACTOR, height },
            scale: zoom,
            ..OrthographicProjection::default_3d()
        })
    }

    /// A 3D camera spawned after the start has Bevy's light clustering off, and GPU clustering is off.
    #[test]
    fn a_later_3d_camera_spawns_without_light_clustering() {
        const TEST_CAPACITY: usize = 16;
        let mut app = App::new();
        app.insert_resource(GlobalClusterSettings {
            supports_storage_buffers: true,
            clustered_decals_are_usable: false,
            gpu_clustering: Some(bevy::light::cluster::GlobalClusterGpuSettings {
                initial_z_slice_list_capacity: TEST_CAPACITY,
                initial_index_list_capacity: TEST_CAPACITY,
            }),
            max_uniform_buffer_clusterable_objects: TEST_CAPACITY,
            view_cluster_bindings_max_indices: TEST_CAPACITY,
        });
        disable_light_clustering(&mut app);
        app.update();
        let camera = app.world_mut().spawn(Camera3d::default()).id();
        assert!(matches!(app.world().get::<ClusterConfig>(camera), Some(ClusterConfig::None)));
        assert!(app.world().resource::<GlobalClusterSettings>().gpu_clustering.is_none());
    }

    /// The two cameras of the window share one main texture: Bevy gives them one only with the same uses of it and the
    /// same sample count.
    #[test]
    fn the_world_and_the_ui_camera_share_the_main_texture() {
        let mut app = App::new();
        app.insert_resource(crate::settings::bundled_settings())
            .init_resource::<RenderZoom>()
            .add_systems(Startup, sys_setup_cam);
        app.world_mut().spawn(Window::default());
        app.update();
        let mut cameras = app.world_mut().query_filtered::<(&CameraMainTextureUsages, &Msaa), With<Camera>>();
        let cameras: Vec<_> = cameras.iter(app.world()).map(|(usages, msaa)| (usages.0, *msaa)).collect();
        assert_eq!(cameras.len(), 2);
        assert_eq!(cameras[0], cameras[1]);
        assert!(cameras[0].0.contains(TextureUsages::COPY_DST), "the particle effects are copied back into it");
    }

    /// The free camera left at the follow camera's pose streams at least the chunks the follow view does.
    #[test]
    fn free_camera_footprint_covers_the_follow_view_at_the_follow_pose() {
        let focus = Vec3::new(1500.0, 0.0, 1600.0);
        for zoom in [MIN_ZOOM, 1.0, 4.0] {
            let scale = scale_from_zoom(zoom);
            let transform = Transform::from_translation(focus + PlayerCamera::BASE_OFFSET_FROM_PLAYER)
                .looking_at(focus, Vec3::Y);
            let footprint = camera_ground_footprint(
                &follow_orthographic_projection(TEST_VIEWPORT, zoom, MapZBounds::CLIENT_FILES),
                &transform,
                TEST_VIEWPORT,
                zoom,
                scale,
                MapZBounds::CLIENT_FILES,
            );
            let streamed = super::super::footprint::chunks_in_tile_rect(&footprint, TEST_MAP_SIZE.0, TEST_MAP_SIZE.1, scale);
            let followed = super::super::footprint::compute_visible_chunks(
                focus, zoom, TEST_VIEWPORT.x, TEST_VIEWPORT.y, TEST_MAP_SIZE.0, TEST_MAP_SIZE.1, scale,
            );
            let missing: Vec<_> = followed.iter().filter(|chunk| streamed.binary_search(chunk).is_err()).collect();
            assert!(missing.is_empty(), "zoom {zoom}: the free footprint misses the follow view's chunks {missing:?}");
        }
    }

    /// A free perspective camera looking at the horizon streams up to its reach, not to the map's edge, and its
    /// footprint lies on the chunk grid, so moving within a chunk asks for no recompute.
    #[test]
    fn free_camera_footprint_at_the_horizon_stops_at_the_reach() {
        let zoom = 1.0;
        let scale = scale_from_zoom(zoom);
        let mut projection = perspective::projection();
        projection.update(TEST_VIEWPORT.x, TEST_VIEWPORT.y);
        let position = Vec3::new(2000.0, 50.0, 2000.0);
        let transform = Transform::from_translation(position).looking_to(Vec3::new(1.0, 0.0, 1.0), Vec3::Y);
        let footprint = camera_ground_footprint(&projection, &transform, TEST_VIEWPORT, zoom, scale,
            MapZBounds::CLIENT_FILES);
        let span = crate::render::terrain::TILE_NUM_PER_CHUNK_DIM * scale;
        for edge in [footprint.tile_x0, footprint.tile_y0, footprint.tile_x1, footprint.tile_y1] {
            assert_eq!(edge % span, 0, "{footprint:?} is off the chunk grid");
        }
        let half_view = super::super::footprint::orthographic_ground_half_extent(zoom, TEST_VIEWPORT.x, TEST_VIEWPORT.y);
        let bound = 2.0 * (super::super::footprint::FREE_CAMERA_REACH_HALF_VIEWS * half_view
            + super::super::footprint::chunk_edge_pad_tiles(scale)
            + span as f32);
        assert!((footprint.tile_x1 - footprint.tile_x0) as f32 <= bound, "{footprint:?} wider than {bound}");
        assert!((footprint.tile_y1 - footprint.tile_y0) as f32 <= bound, "{footprint:?} taller than {bound}");
        let nudged = Transform { translation: position + Vec3::new(0.01, 0.0, 0.01), ..transform };
        assert_eq!(camera_ground_footprint(&projection, &nudged, TEST_VIEWPORT, zoom, scale, MapZBounds::CLIENT_FILES),
            footprint);
    }

    /// Settings change for reasons unrelated to AA (the player's position on every step): the cameras' AA components
    /// are inserted again only when the mode itself changes.
    #[test]
    fn camera_aa_components_are_reapplied_only_when_the_mode_changes() {
        let mut settings = crate::settings::bundled_settings();
        settings.graphics.anti_aliasing = AntiAliasingMode::Msaa4x;
        let mut app = App::new();
        let camera = app.world_mut().spawn(PlayerCamera).id();
        app.insert_resource(settings)
            .insert_resource(UiCameraResource(None))
            .add_systems(Update, sys_apply_world_camera_graphics_settings);
        app.update();
        assert_eq!(app.world().get::<Msaa>(camera), Some(&Msaa::Sample4));

        // Same mode, settings touched: nothing is inserted again.
        app.world_mut().entity_mut(camera).remove::<Msaa>();
        app.world_mut().resource_mut::<Settings>().session_state.window.zoom += 1.0;
        app.update();
        assert_eq!(app.world().get::<Msaa>(camera), None);

        app.world_mut().resource_mut::<Settings>().graphics.anti_aliasing = AntiAliasingMode::Fxaa;
        app.update();
        assert_eq!(app.world().get::<Msaa>(camera), Some(&Msaa::Off));
        assert!(app.world().get::<Fxaa>(camera).is_some());
    }

    /// Both cameras sit on the isometric diagonal (1, 1, 1) of their focus and look back along it, whatever the window
    /// and the zoom: the orthographic one at BASE_OFFSET_FROM_PLAYER, the perspective one at its orbit distance. The
    /// pixel scale of that view (the 44 x 44 diamond, 4 px per z unit) is guarded by world/coords.rs
    /// `default_camera_matches_legacy_tile_pixel_and_height_steps`, the orbit distance's by perspective.rs
    /// `orbit_distance_gives_the_focus_the_orthographic_scale_at_any_window_and_zoom`.
    #[test]
    fn both_cameras_look_along_the_isometric_diagonal() {
        const DIRECTION_TOLERANCE: f32 = 1e-6;
        const WINDOW_HEIGHTS: [f32; 3] = [600.0, 1000.0, 1692.0];
        let isometric = Vec3::ONE.normalize();
        let ortho = PlayerCamera::BASE_OFFSET_FROM_PLAYER;
        assert!((ortho.normalize() - isometric).length() < DIRECTION_TOLERANCE, "{ortho:?}");
        // The focus lies inside the orthographic depth range the depth (art/depth.wesl) is projected through.
        assert!(ortho.length() < ORTHO_FAR && -ortho.length() > ORTHO_NEAR);
        let forward = Transform::from_translation(ortho).looking_at(Vec3::ZERO, Vec3::Y).forward();
        assert!((*forward + isometric).length() < DIRECTION_TOLERANCE, "{forward:?}");
        for height in WINDOW_HEIGHTS {
            for zoom in [MIN_ZOOM, DEFAULT_ZOOM, MAX_ZOOM] {
                let offset = PlayerCamera::perspective_offset(height, zoom);
                assert!((offset.normalize() - isometric).length() < DIRECTION_TOLERANCE,
                    "window height {height}, zoom {zoom}: {offset:?}");
            }
        }
    }

    /// The perspective follow camera keeps the pose it had before the whole-pixel camera bit for bit: at its orbit
    /// offset from the player, looking at the player (`Transform::looking_at`). The orthographic one looks along
    /// -BASE_OFFSET_FROM_PLAYER (`Transform::looking_to`), the rotation the whole-pixel snap anchors to. The two
    /// rotations differ at some of these players in either camera, so the test tells them apart.
    #[test]
    fn the_perspective_follow_pose_looks_at_the_player_and_the_orthographic_one_along_its_offset() {
        // Players between cells and heights, the last one just short of x 2048 and z 4096: its camera's position, past
        // them, rounds to a coarser step, so that looking at the player turns the orthographic camera too.
        const PLAYERS: [Vec3; 5] = [Vec3::new(1496.37, 0.83, 1702.61), Vec3::new(7000.13, 9.7, 4000.77),
            Vec3::new(0.5, -3.1, 0.25), Vec3::new(2542.0, -0.5, 488.0), Vec3::new(2046.37, 0.83, 4093.61)];
        const WINDOW_HEIGHTS: [f32; 3] = [600.0, 1000.0, 1692.0];
        // Every f32 of a pose as its bits, so that 0.0 and -0.0 differ too.
        let bits = |pose: Transform| {
            [pose.translation.to_array().as_slice(), &pose.rotation.to_array(), &pose.scale.to_array()].concat()
                .into_iter().map(f32::to_bits).collect::<Vec<_>>()
        };
        let looking_at =
            |player: Vec3, offset: Vec3| Transform::from_translation(player + offset).looking_at(player, Vec3::Y);
        let looking_to =
            |player: Vec3, offset: Vec3| Transform::from_translation(player + offset).looking_to(-offset, Vec3::Y);
        // In the perspective camera and in the orthographic one.
        let mut rotations_differ = [false; 2];
        for player in PLAYERS {
            for height in WINDOW_HEIGHTS {
                for zoom in [MIN_ZOOM, DEFAULT_ZOOM, MAX_ZOOM] {
                    let offset = PlayerCamera::perspective_offset(height, zoom);
                    assert_eq!(bits(follow_pose(player, offset, true)), bits(looking_at(player, offset)),
                        "{player}, window height {height}, zoom {zoom}");
                    rotations_differ[0] |= looking_at(player, offset).rotation != looking_to(player, offset).rotation;
                }
            }
            let offset = PlayerCamera::BASE_OFFSET_FROM_PLAYER;
            assert_eq!(bits(follow_pose(player, offset, false)), bits(looking_to(player, offset)), "{player}");
            rotations_differ[1] |= looking_at(player, offset).rotation != looking_to(player, offset).rotation;
        }
        assert_eq!(rotations_differ, [true; 2], "looking at the player and along the offset turn alike everywhere");
    }

    /// A live switch of the camera takes the other camera's follow pose on the next frame, either way.
    #[test]
    fn the_follow_takes_the_switched_cameras_pose_on_the_next_frame() {
        // A player where the two poses differ in either camera, so that the check tells them apart.
        const PLAYER: Vec3 = Vec3::new(2046.37, 0.83, 4093.61);
        let mut app = App::new();
        app.insert_resource(crate::settings::bundled_settings())
            .insert_resource(RenderZoom::default())
            .add_message::<RecomputeVisibleChunksEvent>()
            .add_systems(Update, sys_camera_follow_player);
        let viewport = TEST_VIEWPORT.as_uvec2();
        app.world_mut()
            .spawn(Window { resolution: bevy::window::WindowResolution::new(viewport.x, viewport.y), ..default() });
        app.world_mut()
            .spawn((Player { current_pos: None, prev_rendered_pos: None }, Transform::from_translation(PLAYER)));
        let camera = app.world_mut().spawn((PlayerCamera, Transform::IDENTITY)).id();
        for perspective in [false, true, false] {
            app.world_mut().resource_mut::<Settings>().app.window.perspective_camera = perspective;
            app.update();
            let offset = if perspective {
                PlayerCamera::perspective_offset(TEST_VIEWPORT.y, DEFAULT_ZOOM)
            } else {
                PlayerCamera::BASE_OFFSET_FROM_PLAYER
            };
            assert_ne!(follow_pose(PLAYER, offset, perspective), follow_pose(PLAYER, offset, !perspective),
                "the poses differ, perspective {perspective}");
            assert_eq!(app.world().get::<Transform>(camera), Some(&follow_pose(PLAYER, offset, perspective)),
                "perspective {perspective}");
        }
    }

    /// The orthographic depth range is ORTHO_NEAR and ORTHO_FAR exactly while they hold the view, as in 1900 x 1000 at
    /// every zoom. At zoom 50 in 2880 x 1692, where the fixed range left 70-85 px along the top and the bottom edges
    /// empty (found 2026-12-17), the range holds what the view's corners and edge midpoints show: the lowest land, the
    /// player's height and the tallest sprite on the highest land, and the logical points the depth takes for them
    /// (art/depth.wesl), for a player on the lowest land, at height 0 and on the highest land. Its near end also holds
    /// the far zooms' land quads that cross the bottom edge, with the highest land there under a player on the lowest.
    #[test]
    fn orthographic_depth_range_holds_the_view_and_is_the_fixed_one_until_the_view_needs_more() {
        const TALL_VIEWPORT: Vec2 = Vec2::new(2880.0, 1692.0);
        const FOCUS_XZ: Vec2 = Vec2::new(1500.0, 1600.0);
        const SCREEN_EDGES_NDC: [f32; 3] = [-1.0, 0.0, 1.0];
        const BOTTOM_EDGE_NDC: f32 = -1.0;
        // Any depth on the line of sight will do: the camera is orthographic.
        const LINE_OF_SIGHT_NDC_DEPTH: f32 = 0.5;
        // Reverse z: the range ends at the near plane.
        const DEPTH_RANGE: std::ops::RangeInclusive<f32> = 0.0..=1.0;
        let band = MapZBounds::CLIENT_FILES;
        for zoom in [MIN_ZOOM, DEFAULT_ZOOM, MAX_ZOOM] {
            let Projection::Orthographic(ortho) = follow_orthographic_projection(TEST_VIEWPORT, zoom, band) else {
                unreachable!()
            };
            assert_eq!((ortho.near, ortho.far), (ORTHO_NEAR, ORTHO_FAR), "1900 x 1000, zoom {zoom}");
        }

        let (low, high) = perspective::shown_heights(band);
        // A logical height is a priority z over a row (art/depth.wesl), at its cell's anchor.
        let logical_reach = perspective::logical_height_reach(band);
        // A follow camera for a player at `player_height`: the point its line of sight through a screen point (in
        // normalized device coordinates) meets at a height, and a point's depth.
        let follow_view = |projection: &Projection, player_height: f32| {
            let focus = Vec3::new(FOCUS_XZ.x, player_height, FOCUS_XZ.y);
            let transform = Transform::from_translation(focus + PlayerCamera::BASE_OFFSET_FROM_PLAYER)
                .looking_at(focus, Vec3::Y);
            let clip_from_view = projection.get_clip_from_view();
            let view_from_world = transform.to_matrix().inverse();
            let world_from_clip = transform.to_matrix() * clip_from_view.inverse();
            let forward = *transform.forward();
            let meet = move |ndc: Vec2, height: f32| {
                let sight = world_from_clip.project_point3(ndc.extend(LINE_OF_SIGHT_NDC_DEPTH));
                sight + forward * ((height - sight.y) / forward.y)
            };
            let depth = move |point: Vec3| clip_from_view.project_point3(view_from_world.transform_point3(point)).z;
            (meet, depth)
        };
        // The depths of what the view's corners and edge midpoints show, for a player at `player_height`.
        let shown_depths = |projection: &Projection, player_height: f32| -> Vec<f32> {
            let (meet, depth) = follow_view(projection, player_height);
            let mut depths = Vec::new();
            for x in SCREEN_EDGES_NDC {
                for y in SCREEN_EDGES_NDC {
                    for height in [low, player_height, high] {
                        let point = meet(Vec2::new(x, y), height);
                        let (anchor_x, anchor_z) = cell_depth_anchor(point.x.floor(), point.z.floor());
                        let logical = [-logical_reach, logical_reach]
                            .map(|logical_height| Vec3::new(anchor_x, logical_height, anchor_z));
                        for shown in std::iter::once(point).chain(logical) {
                            depths.push(depth(shown));
                        }
                    }
                }
            }
            depths
        };

        let mut fitted = follow_orthographic_projection(TALL_VIEWPORT, MAX_ZOOM, band);
        fitted.update(TALL_VIEWPORT.x, TALL_VIEWPORT.y);
        let mut fixed = fitted.clone();
        let Projection::Orthographic(fixed_ortho) = &mut fixed else { unreachable!() };
        (fixed_ortho.near, fixed_ortho.far) = (ORTHO_NEAR, ORTHO_FAR);
        let [lowest_land, zero_height, highest_land] =
            [band.min, 0, band.max].map(|z| scale_uo_z_to_bevy_units(f32::from(z)));
        for player_height in [lowest_land, zero_height, highest_land] {
            let depths = shown_depths(&fitted, player_height);
            assert!(depths.iter().all(|depth| DEPTH_RANGE.contains(depth)),
                "2880 x 1692, zoom {MAX_ZOOM}, player at height {player_height}: {depths:?}");
        }
        // A land triangle with a vertex past the near plane is clipped whole (land/main.wesl `vertex`), and at zoom 50
        // a land quad is a chunk scale of cells a side (terrain/draw_mesh.rs `mesh_for_scale`): a quad that crosses the
        // bottom edge reaches its diagonal along x and z nearer than the ground shown there.
        let land_quad_side = scale_from_zoom(MAX_ZOOM) as f32;
        let (meet, depth) = follow_view(&fitted, lowest_land);
        for x in SCREEN_EDGES_NDC {
            let vertex = meet(Vec2::new(x, BOTTOM_EDGE_NDC), highest_land)
                + Vec3::new(land_quad_side, 0.0, land_quad_side);
            assert!(depth(vertex) <= *DEPTH_RANGE.end(), "the land quad past the bottom edge at x {x}: {vertex}");
        }
        // The view the fault was found in: the fixed range does not hold it.
        assert!(!shown_depths(&fixed, 0.0).iter().all(|depth| DEPTH_RANGE.contains(depth)));
    }
}
