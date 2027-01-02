//! The orthographic camera drawn on whole screen pixels (`world_rendering.whole_pixel_camera`).
//!
//! The camera follows the player continuously, so the map moves over the screen by fractions of a pixel, and the art,
//! whose texels the shaders put on the screen's pixels, shimmers as a texel falls on another pixel from one frame to
//! the next. After every system that moves the camera or changes its projection, `sys_snap_camera_to_whole_pixels`
//! moves the view drawn this frame by less than a pixel, so the world's origin, and with it every point of the map,
//! keeps its place on the pixel grid. It moves it through the projection's viewport origin and leaves the camera's
//! transform alone: the follow and the free camera keep moving from the pose they set. Bevy computes the camera's
//! matrices from the projection, so what draws, culls or picks through them sees the drawn view: the GPU's view, the
//! frusta, `viewport_to_world`, and the light buffer's camera, which copies the projection. What is placed from the
//! camera's position by hand adds `DrawnCameraShift`: the player's drawing (mobiles/draw.rs) and that of the effects on
//! it (effects/requests.rs), which keep the player where the follow puts it on the screen (not with the free camera,
//! which does not follow it), and the fog's and the night map's focus.
//!
//! The perspective camera is drawn as it is, and the export, which owns the camera, is never snapped.
use super::{follow_pose, orthographic_pixels_per_view_unit, PlayerCamera};
use crate::settings::Settings;
use bevy::math::{DAffine3, DMat3, DQuat, DVec2, DVec3};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;

/// Bevy's viewport origin, the camera at the view's centre: the projection of a view not snapped.
const CENTRED_VIEWPORT_ORIGIN: Vec2 = Vec2::splat(0.5);
/// How far from whole pixels the world's origin may land and count as on them, in pixels: half the step the shaders
/// round screen positions to (world/projection.wesl `SCREEN_SNAP_SUBPIXELS`, 64 a pixel). A view this close keeps its
/// projection exactly.
const WHOLE_PIXEL_TOLERANCE_PX: f64 = 1.0 / 128.0;
/// The least vertical share of the line of sight for which the drawn view's shift is told as a shift of the ground
/// (`DrawnCameraShift`): below it the camera looks along the ground, which no shift of the ground moves alike, and the
/// view is not snapped.
const MIN_SIGHT_VERTICAL_SHARE: f64 = 1.0e-3;

/// How far the view drawn this frame stands from the camera's transform, as the shift of the ground that moves the
/// picture alike: x along world x, y along world z, zero while the view is not snapped. What is drawn at the player,
/// or placed from the camera's position, is moved as much.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq)]
pub struct DrawnCameraShift(pub Vec2);

impl DrawnCameraShift {
    /// The world x and z of a camera at `transform` in its drawn view: the fog's and the night map's focus.
    pub fn drawn_focus(self, transform: &Transform) -> DVec2 {
        transform.translation.xz().as_dvec2() + self.0.as_dvec2()
    }

    /// How far what is drawn at the player moves: to where the follow puts the player on the screen. The free camera
    /// does not follow it, so with that one it stays on its place on the ground.
    pub fn of_player(self, free_camera: bool) -> Vec2 {
        if free_camera { Vec2::ZERO } else { self.0 }
    }
}

/// One frame's snap of the orthographic camera: its projection's viewport origin, and the shift of the ground that
/// moves the picture as much (`DrawnCameraShift`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct WholePixelSnap {
    pub viewport_origin: Vec2,
    pub ground_shift: Vec2,
}

impl Default for WholePixelSnap {
    fn default() -> Self {
        Self { viewport_origin: CENTRED_VIEWPORT_ORIGIN, ground_shift: Vec2::ZERO }
    }
}

/// The snap of an orthographic camera at `transform` with `projection`, the one `sys_update_camera_projection_to_view`
/// sets, in a viewport `viewport_px` physical pixels wide and tall of a window of scale factor `scale_factor`: the
/// viewport origin that brings the world's origin onto a pixel corner, each axis left as it is within
/// `WHOLE_PIXEL_TOLERANCE_PX`. `None` for an empty viewport, or a camera looking along the ground.
///
/// The world's origin is the anchor every frame agrees on, so each point of the map keeps its place on the pixel grid
/// from frame to frame at any zoom, and where a tile's corners lie whole pixels apart, as at zoom 1 in a window of
/// scale factor 1, all of them land on whole pixels. The shaders project each point from its offset to the camera
/// (world/projection.wesl), so the f32 rounding of the view's rotation and projection moves the map near the camera by
/// no more than a ten-thousandth of a pixel. The origin can lie a million pixels from the camera, where that rounding
/// comes to hundredths of a pixel, so its pixel is computed in f64 from the camera's f32 position, which the
/// shaders subtract as it is, and from the rotation and scale without their rounding: the follow camera's
/// (`exact_follow_rotation`) and `orthographic_pixels_per_view_unit`. A camera turned from the follow rotation (the free
/// camera's keys can turn it) takes its own f32 rotation, and with it an offset of up to a few hundredths of a pixel
/// that holds while it moves without turning.
pub(crate) fn whole_pixel_snap(transform: &Transform, projection: &OrthographicProjection, viewport_px: UVec2,
    scale_factor: f32) -> Option<WholePixelSnap> {
    if viewport_px.min_element() == 0 {
        return None;
    }
    let follow_rotation = follow_pose(Vec3::ZERO, PlayerCamera::BASE_OFFSET_FROM_PLAYER, false).rotation;
    let rotation =
        if transform.rotation == follow_rotation { exact_follow_rotation() } else { transform.rotation.as_dquat() };
    let world_from_view = DAffine3::from_scale_rotation_translation(transform.scale.as_dvec3(), rotation,
        transform.translation.as_dvec3());
    let origin = world_from_view.inverse().transform_point3(DVec3::ZERO);
    let pixels_per_view_unit = orthographic_pixels_per_view_unit(projection.scale, scale_factor);
    // From the viewport's bottom left corner, y up, in the centred view.
    let pixel = viewport_px.as_dvec2() * 0.5 + origin.truncate() * pixels_per_view_unit;
    let residual = (pixel - pixel.round())
        .map(|offset| if offset.abs() <= WHOLE_PIXEL_TOLERANCE_PX { 0.0 } else { offset });
    // The camera moved by the residual, in view units, moves the world back by it, onto the grid.
    let world_shift = world_from_view.transform_vector3((residual / pixels_per_view_unit).extend(0.0));
    // The same picture from a shift of the ground alone: less its part along the line of sight.
    let sight = world_from_view.transform_vector3(DVec3::Z);
    if sight.y.abs() < MIN_SIGHT_VERTICAL_SHARE * sight.length() {
        return None;
    }
    let ground_shift = world_shift - sight * (world_shift.y / sight.y);
    Some(WholePixelSnap {
        viewport_origin: (CENTRED_VIEWPORT_ORIGIN.as_dvec2() - residual / viewport_px.as_dvec2()).as_vec2(),
        ground_shift: ground_shift.xz().as_vec2(),
    })
}

/// The orthographic follow camera's rotation (`super::follow_pose`) without the f32 rounding of its quaternion: looking
/// along -`PlayerCamera::BASE_OFFSET_FROM_PLAYER` with world y up, built as `Transform::looking_to` builds it.
fn exact_follow_rotation() -> DQuat {
    let back = PlayerCamera::BASE_OFFSET_FROM_PLAYER.as_dvec3().normalize();
    let right = DVec3::Y.cross(back).normalize();
    DQuat::from_mat3(&DMat3::from_cols(right, back.cross(right), back))
}

/// Snaps the world camera's drawn view to whole pixels while `whole_pixel_camera` is on (`whole_pixel_snap`), and
/// centres it again while it is off or the camera is the perspective one. The camera's transform is left as it is.
pub(crate) fn sys_snap_camera_to_whole_pixels(
    settings: Res<Settings>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut cameras: Query<(&Transform, &mut Projection, &mut DrawnCameraShift), With<PlayerCamera>>,
) {
    let Ok((transform, mut projection, mut shift)) = cameras.single_mut() else { return };
    // The perspective projection has no viewport origin.
    let Projection::Orthographic(orthographic) = &*projection else {
        shift.set_if_neq(DrawnCameraShift::default());
        return;
    };
    let snap = windows.single().ok()
        .filter(|_| settings.world_rendering.whole_pixel_camera)
        .and_then(|window| whole_pixel_snap(transform, orthographic, window.physical_size(), window.scale_factor()))
        .unwrap_or_default();
    // Compared through a shared borrow first: a mutable one marks the projection changed even when equal.
    if orthographic.viewport_origin != snap.viewport_origin
        && let Projection::Orthographic(orthographic) = &mut *projection {
        orthographic.viewport_origin = snap.viewport_origin;
    }
    shift.set_if_neq(DrawnCameraShift(snap.ground_shift));
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{tests::follow_orthographic_projection, UO_TILE_PIXEL_SIZE};
    use crate::world::coords::UOVec3;
    use bevy::camera::CameraProjection;
    use bevy::window::WindowResolution;
    use udd_assets::map_metadata::MapZBounds;

    /// A window in logical pixels, as the tests of camera.rs take it.
    const TEST_VIEWPORT: Vec2 = Vec2::new(1900.0, 1000.0);
    const TEST_ZOOMS: [f32; 3] = [1.0, 1.5, 0.75];
    const TEST_SCALE_FACTORS: [f32; 2] = [1.0, 1.25];
    /// A player between cells and heights, away from the map's origin, and a step and a half further, as a frame later.
    const TEST_PLAYER: Vec3 = Vec3::new(1496.37, 0.83, 1702.61);
    const TEST_STEP: Vec3 = Vec3::new(1.37, 0.0, -0.45);
    /// Players on a cell: near the map's origin at height 0, and far from it at heights 0 and 30. The follow view of
    /// zooms 0.5, 1 and 2 puts the map on whole pixels already wherever they stand.
    const WHOLE_PIXEL_PLAYERS: [UOVec3; 3] =
        [UOVec3::new(100, 200, 0), UOVec3::new(5317, 742, 0), UOVec3::new(4622, 3560, 30)];
    /// The cells around the player whose corners are checked.
    const CHECKED_CELLS_REACH: i32 = 3;
    /// How far off whole pixels the world's origin may land, projected through the f32 rotation and projection from
    /// the test player's camera: their rounding over that distance (`whole_pixel_snap`), within two steps of the
    /// shaders' rounding. A point near the camera lands within `WHOLE_PIXEL_TOLERANCE_PX` of its place.
    const ORIGIN_TOLERANCE_PX: f64 = 1.0 / 32.0;

    /// The follow view of the player at `player` at zoom `zoom`, in a window of `TEST_VIEWPORT` at `scale_factor`:
    /// its transform, projection and physical size.
    fn follow_view(player: Vec3, zoom: f32, scale_factor: f32) -> (Transform, OrthographicProjection, UVec2) {
        let Projection::Orthographic(projection) =
            follow_orthographic_projection(TEST_VIEWPORT, zoom, MapZBounds::CLIENT_FILES) else { unreachable!() };
        let physical = (TEST_VIEWPORT * scale_factor).round().as_uvec2();
        (follow_pose(player, PlayerCamera::BASE_OFFSET_FROM_PLAYER, false), projection, physical)
    }

    /// The pixel of `world`, from the viewport's bottom left corner, in the view of a camera at `transform` with
    /// `projection` (as snapped) in `viewport_px`: from its position relative to the camera, as the shaders take it.
    fn pixel_of(world: Vec3, transform: &Transform, projection: &OrthographicProjection, viewport_px: UVec2) -> DVec2 {
        let mut projection = projection.clone();
        let size = viewport_px.as_vec2();
        projection.update(size.x, size.y);
        let relative = world.as_dvec3() - transform.translation.as_dvec3();
        let view = transform.rotation.as_dquat().inverse() * relative;
        let clip = projection.get_clip_from_view().as_dmat4().project_point3(view);
        (clip.truncate() + DVec2::ONE) * viewport_px.as_dvec2() * 0.5
    }

    fn snapped(mut projection: OrthographicProjection, snap: WholePixelSnap) -> OrthographicProjection {
        projection.viewport_origin = snap.viewport_origin;
        projection
    }

    /// The corners of the cells around `player`, at height 0.
    fn corners_around(player: Vec3) -> impl Iterator<Item = Vec3> {
        let (x, z) = (player.x.floor() as i32, player.z.floor() as i32);
        let reach = -CHECKED_CELLS_REACH..=CHECKED_CELLS_REACH;
        reach.clone().flat_map(move |dx| reach.clone().map(move |dz| Vec3::new((x + dx) as f32, 0.0, (z + dz) as f32)))
    }

    fn off_whole_pixels(pixel: DVec2) -> f64 {
        (pixel - pixel.round()).abs().max_element()
    }

    /// The follow camera turns alike wherever the player is, which the snap's anchor needs.
    #[test]
    fn the_follow_pose_keeps_its_rotation_as_the_player_moves() {
        let rotation = follow_pose(TEST_PLAYER, PlayerCamera::BASE_OFFSET_FROM_PLAYER, false).rotation;
        for player in [TEST_PLAYER + TEST_STEP, Vec3::new(7000.13, 9.7, 4000.77), Vec3::new(0.5, -3.1, 0.25)] {
            assert_eq!(follow_pose(player, PlayerCamera::BASE_OFFSET_FROM_PLAYER, false).rotation, rotation,
                "{player}");
        }
    }

    /// At each zoom and scale factor the snapped view puts the world's origin on whole pixels, keeps every corner
    /// near the player on its place on the pixel grid a frame later, on whole pixels at zoom 1 and scale factor 1
    /// (22 px a step; 27.5 at scale factor 1.25), and draws the player, moved by the ground shift, where the view not
    /// snapped does.
    #[test]
    fn snapped_views_keep_the_map_on_the_pixel_grid() {
        for zoom in TEST_ZOOMS {
            for scale_factor in TEST_SCALE_FACTORS {
                let frames = [TEST_PLAYER, TEST_PLAYER + TEST_STEP].map(|player| {
                    let (transform, projection, viewport) = follow_view(player, zoom, scale_factor);
                    let snap = whole_pixel_snap(&transform, &projection, viewport, scale_factor).unwrap();
                    let drawn = snapped(projection.clone(), snap);
                    let origin = pixel_of(Vec3::ZERO, &transform, &drawn, viewport);
                    assert!(off_whole_pixels(origin) < ORIGIN_TOLERANCE_PX, "zoom {zoom} x{scale_factor}: {origin}");
                    let player_drawn = player + Vec3::new(snap.ground_shift.x, 0.0, snap.ground_shift.y);
                    let player_at = pixel_of(player, &transform, &projection, viewport);
                    let player_drawn_at = pixel_of(player_drawn, &transform, &drawn, viewport);
                    assert!((player_drawn_at - player_at).abs().max_element() < WHOLE_PIXEL_TOLERANCE_PX,
                        "zoom {zoom} x{scale_factor}: player at {player_at}, drawn at {player_drawn_at}");
                    (transform, drawn, viewport)
                });
                for corner in corners_around(TEST_PLAYER) {
                    let [first, second] = frames.each_ref()
                        .map(|(transform, drawn, viewport)| pixel_of(corner, transform, drawn, *viewport));
                    assert!(off_whole_pixels(first - second) < WHOLE_PIXEL_TOLERANCE_PX,
                        "zoom {zoom} x{scale_factor}: corner {corner} at {first}, then {second}");
                    if zoom == 1.0 && scale_factor == 1.0 {
                        assert!(off_whole_pixels(first) < WHOLE_PIXEL_TOLERANCE_PX, "{corner} at {first}");
                    }
                }
            }
        }
    }

    /// A view whose map is on whole pixels already keeps its projection and draws the player where it stands, far
    /// from the map's origin too, where the f32 rounding of the camera's rotation and projection, taken over the
    /// camera's distance from the origin, moved it by about a hundredth of a pixel.
    #[test]
    fn a_view_on_whole_pixels_is_left_as_it_is() {
        const WHOLE_PIXEL_ZOOMS: [f32; 3] = [1.0, 2.0, 0.5];
        for player in WHOLE_PIXEL_PLAYERS {
            for zoom in WHOLE_PIXEL_ZOOMS {
                let (transform, projection, viewport) = follow_view(player.to_vec3(), zoom, 1.0);
                assert_eq!(whole_pixel_snap(&transform, &projection, viewport, 1.0), Some(WholePixelSnap::default()),
                    "{} {} {} at zoom {zoom}", player.x, player.y, player.z);
            }
        }
    }

    /// The anchor's rotation and pixel scale are the follow camera's f32 rotation and Bevy's f32 matrix of the follow
    /// projection, within their rounding, at each zoom and scale factor; together they put a cell's corners 22 px apart
    /// either way at zoom 1 and scale factor 1.
    #[test]
    fn the_anchors_rotation_and_scale_are_the_follow_views_without_their_rounding() {
        // The f32 values' relative rounding, a few units of f32 epsilon.
        const F32_ROUNDING: f64 = 1.0e-6;
        const CELL_STEP_TOLERANCE_PX: f64 = 1.0e-9;
        let follow_rotation =
            follow_pose(TEST_PLAYER, PlayerCamera::BASE_OFFSET_FROM_PLAYER, false).rotation.as_dquat();
        for axis in [DVec3::X, DVec3::Y, DVec3::Z] {
            let turned = [exact_follow_rotation(), follow_rotation].map(|rotation| rotation * axis);
            assert!(turned[0].distance(turned[1]) < F32_ROUNDING, "{axis}: {turned:?}");
        }
        for zoom in TEST_ZOOMS {
            for scale_factor in TEST_SCALE_FACTORS {
                let (_, mut projection, viewport) = follow_view(TEST_PLAYER, zoom, scale_factor);
                let size = viewport.as_vec2();
                projection.update(size.x, size.y);
                let clip_from_view = projection.get_clip_from_view().as_dmat4();
                let matrix_scale = DVec2::new(clip_from_view.x_axis.x, clip_from_view.y_axis.y) * viewport.as_dvec2() * 0.5;
                let exact = orthographic_pixels_per_view_unit(zoom, scale_factor);
                assert!((matrix_scale / exact - DVec2::ONE).abs().max_element() < F32_ROUNDING,
                    "zoom {zoom} x{scale_factor}: {matrix_scale} against {exact}");
            }
        }
        let view_from_world = exact_follow_rotation().inverse();
        let pixels_per_view_unit = orthographic_pixels_per_view_unit(1.0, 1.0);
        for step in [DVec3::X, DVec3::Z] {
            let pixels = (view_from_world * step).truncate() * pixels_per_view_unit;
            let half_tile = DVec2::splat(f64::from(UO_TILE_PIXEL_SIZE) / 2.0);
            assert!((pixels.abs() - half_tile).abs().max_element() < CELL_STEP_TOLERANCE_PX, "{step}: {pixels}");
        }
    }

    /// The system snaps the projection and leaves the camera's transform, the pose the follow moves from; turned off,
    /// it centres the view again.
    #[test]
    fn the_snap_leaves_the_followed_transform_and_turns_off() {
        const ZOOM: f32 = 1.5;
        const SCALE_FACTOR: f32 = 1.25;
        let (transform, projection, viewport) = follow_view(TEST_PLAYER, ZOOM, SCALE_FACTOR);
        let mut app = App::new();
        app.insert_resource(crate::settings::bundled_settings())
            .add_systems(Update, sys_snap_camera_to_whole_pixels);
        app.world_mut().spawn((PrimaryWindow, Window {
            resolution: WindowResolution::new(viewport.x, viewport.y).with_scale_factor_override(SCALE_FACTOR),
            ..default()
        }));
        let camera = app.world_mut().spawn((PlayerCamera, transform, Projection::Orthographic(projection.clone()))).id();
        assert!(app.world().resource::<Settings>().world_rendering.whole_pixel_camera, "on by default");

        app.update();
        let expected = whole_pixel_snap(&transform, &projection, viewport, SCALE_FACTOR).unwrap();
        assert_ne!(expected, WholePixelSnap::default());
        let state = |app: &App| {
            let entity = app.world().entity(camera);
            let Some(Projection::Orthographic(projection)) = entity.get::<Projection>() else { panic!("orthographic") };
            (*entity.get::<Transform>().unwrap(), projection.viewport_origin, *entity.get::<DrawnCameraShift>().unwrap())
        };
        assert_eq!(state(&app), (transform, expected.viewport_origin, DrawnCameraShift(expected.ground_shift)));

        app.world_mut().resource_mut::<Settings>().world_rendering.whole_pixel_camera = false;
        app.update();
        assert_eq!(state(&app), (transform, CENTRED_VIEWPORT_ORIGIN, DrawnCameraShift::default()));
    }
}
