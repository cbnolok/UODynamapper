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
//! camera's position by hand adds `DrawnCameraShift`: the player's drawing (mobiles/draw.rs), which keeps the player
//! where the follow puts it on the screen, and the fog's and the night map's focus.
//!
//! The perspective camera is drawn as it is, and the export, which owns the camera, is never snapped.
use super::PlayerCamera;
use crate::settings::Settings;
use bevy::camera::CameraProjection;
use bevy::math::{DAffine3, DVec2, DVec3};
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

/// The snap of an orthographic camera at `transform` with `projection` in a viewport `viewport_px` physical pixels
/// wide and tall: the viewport origin that brings the world's origin onto a pixel corner, each axis left as it is
/// within `WHOLE_PIXEL_TOLERANCE_PX`. `None` for an empty viewport, or a camera looking along the ground.
///
/// The world's origin is the anchor every frame agrees on, so each point of the map keeps its place on the pixel grid
/// from frame to frame at any zoom, and where a tile's corners lie whole pixels apart, as at zoom 1 in a window of
/// scale factor 1, all of them land on whole pixels. Its pixel is computed in f64 from the camera's own rotation and position and Bevy's
/// matrix of the centred projection, the f32 values the GPU's view takes, provided the rotation holds while the camera
/// moves (`super::follow_pose`). Their rounding leaves the map off whole pixels by an offset that holds while the
/// camera moves and grows with its distance from the origin: about a hundredth of a pixel at Britain, three hundredths
/// at the far end of the largest map, under two steps of the shaders' rounding.
pub(crate) fn whole_pixel_snap(transform: &Transform, projection: &OrthographicProjection, viewport_px: UVec2)
    -> Option<WholePixelSnap> {
    if viewport_px.min_element() == 0 {
        return None;
    }
    let mut centred = projection.clone();
    centred.viewport_origin = CENTRED_VIEWPORT_ORIGIN;
    let size = viewport_px.as_vec2();
    centred.update(size.x, size.y);
    let clip_from_view = centred.get_clip_from_view().as_dmat4();
    let world_from_view = DAffine3::from_scale_rotation_translation(transform.scale.as_dvec3(),
        transform.rotation.as_dquat(), transform.translation.as_dvec3());
    let origin = clip_from_view.project_point3(world_from_view.inverse().transform_point3(DVec3::ZERO));
    let half_viewport = viewport_px.as_dvec2() * 0.5;
    // From the viewport's bottom left corner, y up.
    let pixel = (origin.truncate() + DVec2::ONE) * half_viewport;
    let residual = (pixel - pixel.round())
        .map(|offset| if offset.abs() <= WHOLE_PIXEL_TOLERANCE_PX { 0.0 } else { offset });
    // The camera moved by the residual, in view units, moves the world back by it, onto the grid.
    let pixels_per_view_unit = DVec2::new(clip_from_view.x_axis.x, clip_from_view.y_axis.y) * half_viewport;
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
        .and_then(|window| whole_pixel_snap(transform, orthographic, window.physical_size()))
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
    use super::super::{follow_pose, tests::follow_orthographic_projection};
    use bevy::window::WindowResolution;
    use udd_assets::map_metadata::MapZBounds;

    /// A window in logical pixels, as the tests of camera.rs take it.
    const TEST_VIEWPORT: Vec2 = Vec2::new(1900.0, 1000.0);
    const TEST_ZOOMS: [f32; 3] = [1.0, 1.5, 0.75];
    const TEST_SCALE_FACTORS: [f32; 2] = [1.0, 1.25];
    /// A player between cells and heights, away from the map's origin, and a step and a half further, as a frame later.
    const TEST_PLAYER: Vec3 = Vec3::new(1496.37, 0.83, 1702.61);
    const TEST_STEP: Vec3 = Vec3::new(1.37, 0.0, -0.45);
    /// A player on a cell's corner at height 0, near the map's origin: the follow view of zoom 1 already puts the map
    /// on whole pixels, and the f32 rounding leaves the world's origin within `WHOLE_PIXEL_TOLERANCE_PX` of them.
    const WHOLE_PIXEL_PLAYER: Vec3 = Vec3::new(100.0, 0.0, 200.0);
    /// The cells around the player whose corners are checked.
    const CHECKED_CELLS_REACH: i32 = 3;
    /// How far off whole pixels, or off its place on them in another frame, a point may land: the f32 rounding of the
    /// rotation and the projection (`whole_pixel_snap`) at the test player, within two steps of the shaders' rounding.
    const PIXEL_TOLERANCE_PX: f64 = 1.0 / 32.0;

    /// The follow view of the player at `player` at zoom `zoom`, in a window of `TEST_VIEWPORT` at `scale_factor`:
    /// its transform, projection and physical size.
    fn follow_view(player: Vec3, zoom: f32, scale_factor: f32) -> (Transform, OrthographicProjection, UVec2) {
        let Projection::Orthographic(projection) =
            follow_orthographic_projection(TEST_VIEWPORT, zoom, MapZBounds::CLIENT_FILES) else { unreachable!() };
        let physical = (TEST_VIEWPORT * scale_factor).round().as_uvec2();
        (follow_pose(player, PlayerCamera::BASE_OFFSET_FROM_PLAYER), projection, physical)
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
        let rotation = follow_pose(TEST_PLAYER, PlayerCamera::BASE_OFFSET_FROM_PLAYER).rotation;
        for player in [TEST_PLAYER + TEST_STEP, Vec3::new(7000.13, 9.7, 4000.77), Vec3::new(0.5, -3.1, 0.25)] {
            assert_eq!(follow_pose(player, PlayerCamera::BASE_OFFSET_FROM_PLAYER).rotation, rotation, "{player}");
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
                    let snap = whole_pixel_snap(&transform, &projection, viewport).unwrap();
                    let drawn = snapped(projection.clone(), snap);
                    let origin = pixel_of(Vec3::ZERO, &transform, &drawn, viewport);
                    assert!(off_whole_pixels(origin) < PIXEL_TOLERANCE_PX, "zoom {zoom} x{scale_factor}: {origin}");
                    let player_drawn = player + Vec3::new(snap.ground_shift.x, 0.0, snap.ground_shift.y);
                    let player_at = pixel_of(player, &transform, &projection, viewport);
                    let player_drawn_at = pixel_of(player_drawn, &transform, &drawn, viewport);
                    assert!((player_drawn_at - player_at).abs().max_element() < PIXEL_TOLERANCE_PX,
                        "zoom {zoom} x{scale_factor}: player at {player_at}, drawn at {player_drawn_at}");
                    (transform, drawn, viewport)
                });
                for corner in corners_around(TEST_PLAYER) {
                    let [first, second] = frames.each_ref()
                        .map(|(transform, drawn, viewport)| pixel_of(corner, transform, drawn, *viewport));
                    let phase = |pixel: DVec2| pixel - pixel.round();
                    assert!((phase(first) - phase(second)).abs().max_element() < PIXEL_TOLERANCE_PX,
                        "zoom {zoom} x{scale_factor}: corner {corner} at {first}, then {second}");
                    if zoom == 1.0 && scale_factor == 1.0 {
                        assert!(off_whole_pixels(first) < PIXEL_TOLERANCE_PX, "{corner} at {first}");
                    }
                }
            }
        }
    }

    /// A view whose map is on whole pixels already keeps its projection and draws the player where it stands.
    #[test]
    fn a_view_on_whole_pixels_is_left_as_it_is() {
        const WHOLE_PIXEL_ZOOMS: [f32; 2] = [1.0, 2.0];
        for zoom in WHOLE_PIXEL_ZOOMS {
            let (transform, projection, viewport) = follow_view(WHOLE_PIXEL_PLAYER, zoom, 1.0);
            assert_eq!(whole_pixel_snap(&transform, &projection, viewport), Some(WholePixelSnap::default()), "{zoom}");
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
        let expected = whole_pixel_snap(&transform, &projection, viewport).unwrap();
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
