//! The perspective camera's depth (art/depth.wesl `view_z_depth`). The draw order's logical points take their view z
//! from an origin near what the camera shows (`depth_origin`), and the scene maps it linearly onto the depth over the
//! range the camera can show (`SceneFrame::perspective_depth`): adjacent tie levels stay units in the last place
//! apart at every zoom, where the camera-relative view z and the infinite projection merged them from zoom 10 on
//! (docs/agent_notes/wide_z_range_cost/perspective_depth.py). What the hardware rasterises with its real depth (the
//! player's cube, the gizmos) goes through the lens, whose depth row is fitted to the same map at the player
//! (`DepthRow`), and every real vertex the camera shows stays inside the lens's depth range.
use bevy::prelude::*;
use bevy::render::storage::ShaderBuffer;

use super::super::{PlayerCamera, ORTHO_WIDTH_SCALE_FACTOR};
use super::IsometricPerspective;
use crate::render::statics::static_placement::CC_WORLD_Y_PER_PIXEL;
use crate::render::terrain::mesh_material::{cave_lift_z, write_scene_frame};
use crate::render::view::footprint::{ExportChunkFootprint, FreeCameraFootprint};
use crate::world::coords::{scale_uo_z_to_bevy_units, UO_Z_TO_WORLD_SCALE};
use crate::world::player::Player;
use udd_assets::map_metadata::MapZBounds;

/// How far the depth origin lies in front of the camera, in heights of the camera: art/depth.wesl
/// PERSPECTIVE_DEPTH_ORIGIN_RISE. Keep in sync with the shader.
const PERSPECTIVE_DEPTH_ORIGIN_RISE: f32 = 1.7320508;
/// The tallest sprite over its anchor, in classic pixels: static art reaches 591 (docs/agent_notes/wide_z_range_cost.md,
/// "Streaming footprint"); mobiles' frames are smaller.
const TALLEST_SPRITE_PIXELS: f32 = 591.0;
/// How far from 0 a logical height reaches at least, in world units: on a map within the client files' z the priority
/// z range, -130 to 129, spans less than one row of PRIORITY_Z_STEPS_PER_ROW (art/depth.wesl
/// `priority_height_steps`). A higher map's reaches further (`logical_height_reach`).
const LOGICAL_HEIGHT_REACH: f32 = 0.5;
/// art/depth.wesl PRIORITY_Z_STEPS_PER_ROW: a logical height is a priority z over it. Keep in sync with the shader.
const PRIORITY_Z_STEPS_PER_ROW: f32 = 264.0;
/// How far a priority z with its tie level reaches past the map's z band: the land's at z - 2, a static's up to z + 2
/// and its tie levels under one more.
const PRIORITY_Z_PAST_BAND: f32 = 3.0;
/// art/depth.wesl CAVE_LIFT_MIN_VIEW_RISE: a cave's fragments move the map's lift (`SceneUniform::cave_lift_z`) nearer
/// along the view, over the view direction's rise, at least this. Keep in sync with the shader.
const CAVE_LIFT_MIN_VIEW_RISE: f32 = 0.1;
/// How far, in view z, a logical point may lie past the point its pixel shows: its cell's anchor (art/depth.wesl
/// CELL_DEPTH_ANCHOR, up to a cell along each axis, 1.4 world units), a wall's cap moved back a row and a wall's KR
/// client shadow moved back two diagonal steps (1.2 units).
const LOGICAL_POINT_MARGIN: f32 = 3.0;
/// The range kept reaches this share of the needed range's width past it on each side, so a walk or a zoom step keeps
/// it and the scene's map, and is replaced once the needed range is this many times narrower.
const RANGE_SLACK: f32 = 1.0 / 8.0;
const RANGE_MAX_EXCESS: f32 = 1.5;
/// The lens's near plane, as a share of the view depth of the nearest point the camera can show. The nearer the plane,
/// the smaller the slice of the depth the map is left with, and the GPU rejects the land behind the statics
/// (land/main.wesl `fragment`) by a coarse depth: AMD keeps 14 bits of it. With the lens's own near plane, 0.1 in front
/// of a camera 128 units away at zoom 1, the whole view took about a thousandth of the depth and nothing was rejected
/// (2026-12-14). Half the way leaves room for the triangles that cross the screen's edge, whose corners past the plane
/// would cut them.
const NEAR_PLANE_SHARE: f32 = 0.5;
/// The bits of an f32 below its exponent.
const F32_MANTISSA_MASK: u32 = (1 << (f32::MANTISSA_DIGITS - 1)) - 1;
/// The view's corners in normalized device coordinates.
const VIEW_CORNERS: [Vec2; 4] = [Vec2::new(-1.0, -1.0), Vec2::new(1.0, -1.0), Vec2::new(-1.0, 1.0), Vec2::new(1.0, 1.0)];

/// The lens's depth row fitted to the scene's map: depth = `constant` + `numerator` / t, t the view depth (-view z from
/// the camera), in place of the infinite projection's near / t (`IsometricPerspective::get_clip_from_view`). At the
/// player it is tangent to the map, so the cube meets the land and the art where they are drawn; past the player it
/// stays above it, so every real point the map covers stays in front of the far plane; its near plane is never
/// farther than half the way to the nearest point the camera can show (`near_plane_limit`). Where the tangent would
/// reach a constant above 0 (the range runs past twice the player's distance) the constant is 0 instead, and the row meets the map at the player: a constant above 0 would put
/// the far plane behind the camera, which `Camera::viewport_to_world` and the free camera's footprint unproject.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct DepthRow {
    pub(super) constant: f32,
    pub(super) numerator: f32,
}

/// A range of view z from the depth origin: `far` to `near`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ViewZRange {
    pub(crate) far: f32,
    pub(crate) near: f32,
}

impl ViewZRange {
    fn width(&self) -> f32 {
        self.near - self.far
    }

    fn contains(&self, other: &ViewZRange) -> bool {
        self.far <= other.far && self.near >= other.near
    }

    fn widened(&self, share: f32) -> ViewZRange {
        let pad = share * self.width();
        ViewZRange { far: self.far - pad, near: self.near + pad }
    }
}

/// What the perspective camera shows: its pose, its lens and the player it follows.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PerspectiveView {
    pub(crate) world_from_view: GlobalTransform,
    /// tan(fov / 2) and the view's width over its height.
    pub(crate) tan_half_fov: f32,
    pub(crate) aspect_ratio: f32,
    /// The lens's near plane, and the farthest view depth anything is drawn at (the free camera's footprint, else the
    /// lens's far).
    pub(crate) near: f32,
    pub(crate) far: f32,
    pub(crate) player: Vec3,
    /// The z band of the map it shows (`MapPlane::z_band`): its land lies within it, so the range follows the map's
    /// own z, the client files' on a map within them.
    pub(crate) z_band: MapZBounds,
}

/// The world heights the camera can show anything between on a map of the z band `band`: the lowest land, and the
/// tallest sprite on the highest. The orthographic camera's depth range holds them too (`orthographic_depth_range`).
pub(in crate::render::view::camera) fn shown_heights(band: MapZBounds) -> (f32, f32) {
    let low = scale_uo_z_to_bevy_units(f32::from(band.min));
    let high = scale_uo_z_to_bevy_units(f32::from(band.max)) + TALLEST_SPRITE_PIXELS * CC_WORLD_Y_PER_PIXEL;
    (low, high)
}

/// How far from 0 a logical height reaches on a map of the z band `band`, in world units: its priority z over a row,
/// `LOGICAL_HEIGHT_REACH` at least, which a map within the client files' z keeps.
pub(in crate::render::view::camera) fn logical_height_reach(band: MapZBounds) -> f32 {
    let z = f32::from(band.min.unsigned_abs().max(band.max.unsigned_abs()));
    ((z + PRIORITY_Z_PAST_BAND) / PRIORITY_Z_STEPS_PER_ROW).max(LOGICAL_HEIGHT_REACH)
}

/// One frame's depth: the scene's map (`SceneFrame::perspective_depth`, depth = x view z + y) and the lens's row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DepthFit {
    pub(crate) mapping: Vec2,
    pub(super) row: DepthRow,
}

/// The view z axis of a camera at `world_from_view` as the shaders read it, the third row of the inverted matrix
/// (bevy_render's view uniform).
fn view_z_axis(world_from_view: &GlobalTransform) -> Vec3 {
    let view_from_world = world_from_view.to_matrix().inverse();
    Vec3::new(view_from_world.x_axis.z, view_from_world.y_axis.z, view_from_world.z_axis.z)
}

/// art/depth.wesl `perspective_depth_origin`: rounded alike (WGSL's round goes to even on ties).
fn depth_origin(camera_position: Vec3, view_z_axis: Vec3) -> Vec3 {
    camera_position - (view_z_axis * (camera_position.y * PERSPECTIVE_DEPTH_ORIGIN_RISE)).map(f32::round_ties_even)
}

/// The view depths along a ray from a camera at height `height`, rising `rise` per unit of view depth, at which it runs
/// between the world heights `low` and `high`, within `near..=far`.
fn slab_depths(height: f32, rise: f32, low: f32, high: f32, near: f32, far: f32) -> Option<(f32, f32)> {
    let (mut first, mut last) = (near, far);
    if rise.abs() <= f32::EPSILON {
        if !(low..=high).contains(&height) {
            return None;
        }
    } else {
        let (to_low, to_high) = ((low - height) / rise, (high - height) / rise);
        first = first.max(to_low.min(to_high));
        last = last.min(to_low.max(to_high));
    }
    (first <= last).then_some((first, last))
}

impl PerspectiveView {
    fn origin(&self) -> (Vec3, Vec3) {
        let axis = view_z_axis(&self.world_from_view);
        (depth_origin(self.world_from_view.translation(), axis), axis)
    }

    /// The rays through the view's corners that meet the heights the camera can show (`shown_heights`): how far each
    /// rises per unit of view depth, and the view depths it lies between them at.
    fn corner_depths(&self) -> impl Iterator<Item = (f32, (f32, f32))> + '_ {
        let (low, high) = shown_heights(self.z_band);
        let half_view = Vec2::new(self.tan_half_fov * self.aspect_ratio, self.tan_half_fov / ORTHO_WIDTH_SCALE_FACTOR);
        VIEW_CORNERS.into_iter().filter_map(move |corner| {
            let rise = (self.world_from_view.rotation() * (corner * half_view).extend(-1.0)).y;
            slab_depths(self.world_from_view.translation().y, rise, low, high, self.near, self.far)
                .map(|depths| (rise, depths))
        })
    }

    /// How near the fitted lens's near plane may come: NEAR_PLANE_SHARE of the way to the nearest point the camera can
    /// show, which lies on a corner ray, and never nearer than the lens's own.
    fn near_plane_limit(&self) -> f32 {
        let nearest = self.corner_depths().map(|(_, (first, _))| first).reduce(f32::min).unwrap_or(self.near);
        (NEAR_PLANE_SHARE * nearest).max(self.near)
    }

    /// The view z, from the depth origin, of everything the camera can show: the real points of the land, the art and
    /// the mobiles, which the lens rasterises, between the map's lowest land and the tallest sprite on its highest
    /// (`shown_heights`), and the logical points their pixels take (art/depth.wesl), at the cell under each point, a
    /// cave's moved nearer by its lift. Along each corner ray the points between those heights span the most; None
    /// when the view shows none.
    pub(crate) fn needed_range(&self) -> Option<ViewZRange> {
        let (origin, axis) = self.origin();
        let camera = self.world_from_view.translation();
        let camera_view_z = axis.dot(camera - origin);
        let logical_reach = logical_height_reach(self.z_band) * axis.y.abs();
        let mut range: Option<ViewZRange> = None;
        for (rise, depths) in self.corner_depths() {
            for depth in [depths.0, depths.1] {
                let real = camera_view_z - depth;
                // A logical point lies at its logical height over its pixel's point: lower by the point's height
                // less that, along the view axis.
                let logical = real - (camera.y + depth * rise) * axis.y;
                let point = ViewZRange {
                    far: real.min(logical - logical_reach),
                    near: real.max(logical + logical_reach),
                };
                range = Some(range.map_or(point, |range| ViewZRange {
                    far: range.far.min(point.far),
                    near: range.near.max(point.near),
                }));
            }
        }
        let cave_lift =
            cave_lift_z(self.z_band) * UO_Z_TO_WORLD_SCALE / axis.y.abs().max(CAVE_LIFT_MIN_VIEW_RISE);
        range.map(|range| ViewZRange {
            far: range.far - LOGICAL_POINT_MARGIN,
            near: range.near + cave_lift + LOGICAL_POINT_MARGIN,
        })
    }

    /// The scene's map over `range` (view z from the depth origin) and the lens's row fitted to it at the player's
    /// view depth, clamped into the range and in front of the near plane. The range maps onto 0 to a power of two,
    /// the highest at which the row's near plane stays at or in front of `near_plane_limit`; a power of two puts the
    /// coarsest units in the last place on the nearest half, the same share of the range at any height.
    pub(crate) fn fit(&self, range: ViewZRange) -> DepthFit {
        let (origin, axis) = self.origin();
        let camera_view_z = axis.dot(self.world_from_view.translation() - origin);
        let player_depth = axis.dot(self.world_from_view.translation() - self.player);
        let focus_depth =
            player_depth.clamp(camera_view_z - range.near, camera_view_z - range.far).max(self.near);
        let width = range.width();
        let focus_view_z = camera_view_z - focus_depth;
        // The row's near plane is numerator / (1 - constant): scale t_f^2 or less for the tangent (constant <= 0),
        // scale (focus - far) t_f for the row through the focus, the larger where it is taken.
        let behind_focus = (focus_view_z - range.far).max(focus_depth);
        let top = power_of_two_at_most((self.near_plane_limit() * width / (focus_depth * behind_focus)).min(1.0));
        let scale = top / width;
        let offset = -range.far * scale;
        let tangent_constant = scale * (camera_view_z - 2.0 * focus_depth) + offset;
        let row = if tangent_constant <= 0.0 {
            DepthRow { constant: tangent_constant, numerator: scale * focus_depth * focus_depth }
        } else {
            DepthRow { constant: 0.0, numerator: (scale * focus_view_z + offset) * focus_depth }
        };
        DepthFit { mapping: Vec2::new(scale, offset), row }
    }
}

/// The largest power of two at or under the positive normal `value`.
fn power_of_two_at_most(value: f32) -> f32 {
    f32::from_bits(value.to_bits() & !F32_MANTISSA_MASK)
}

/// The range the perspective camera's depth is mapped over, kept while it holds what the camera can show and is not
/// much wider (`RANGE_SLACK`, `RANGE_MAX_EXCESS`).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct PerspectiveDepth {
    range: Option<ViewZRange>,
}

impl PerspectiveDepth {
    /// The range to map this frame for `needed`.
    pub(crate) fn keep(&mut self, needed: ViewZRange) -> ViewZRange {
        let kept = self.range.filter(|kept| kept.contains(&needed) && kept.width() <= RANGE_MAX_EXCESS * needed.width());
        let range = kept.unwrap_or_else(|| needed.widened(RANGE_SLACK));
        self.range = Some(range);
        range
    }
}

/// The farthest view depth a camera at `camera` with view z axis `axis` sees anything of the free camera's footprint
/// at: its corners at the lowest land and the tallest sprite on the highest of the map of the z band `band`
/// (`shown_heights`).
fn footprint_far_depth(footprint: &ExportChunkFootprint, camera: Vec3, axis: Vec3, band: MapZBounds) -> f32 {
    let (low, high) = shown_heights(band);
    let heights = [low, high];
    let mut far = f32::MIN;
    for x in [footprint.tile_x0, footprint.tile_x1] {
        for z in [footprint.tile_y0, footprint.tile_y1] {
            for y in heights {
                far = far.max(axis.dot(camera - Vec3::new(x as f32, y, z as f32)));
            }
        }
    }
    far + LOGICAL_POINT_MARGIN
}

/// Keeps the perspective camera's depth on what it can show: the scene's map in the scene frame buffer, which every
/// land, art and ground material binds (`SceneFrame::perspective_depth`), and the lens's row fitted to it, each written
/// only when it changes. Runs before the camera computes its matrices (`CameraUpdateSystems`), from this frame's
/// transform; the orthographic camera keeps its projection and leaves the map unread.
pub(crate) fn sys_fit_perspective_depth(
    mut kept: Local<PerspectiveDepth>,
    mut camera_q: Query<(&Transform, &mut Projection), With<PlayerCamera>>,
    player_q: Query<&Transform, (With<Player>, Without<PlayerCamera>)>,
    windows: Query<&Window>,
    free_footprint: Option<Res<FreeCameraFootprint>>,
    (scene_state, map_planes): (Res<crate::render::scene::SceneStateData>, Option<Res<crate::content::MapPlanesRes>>),
    mut buffers: ResMut<Assets<ShaderBuffer>>,
) {
    let Ok((transform, mut projection)) = camera_q.single_mut() else { return };
    let Some(IsometricPerspective(lens, row)) = isometric_perspective(&projection) else {
        *kept = PerspectiveDepth::default();
        return;
    };
    let (fov, near, lens_far, row) = (lens.fov, lens.near, lens.far, *row);
    // The window is gone for the last frames of an exit, and has no height while minimized.
    let (Ok(window), Ok(player)) = (windows.single(), player_q.single()) else { return };
    if window.resolution.height() <= 0.0 {
        return;
    }
    // The camera has no parent: its global transform this frame is its transform's.
    let world_from_view = GlobalTransform::from(*transform);
    let z_band = crate::world::maps::map_z_band(map_planes.as_deref(), scene_state.map_id);
    let far = free_footprint.map_or(lens_far, |footprint| {
        footprint_far_depth(&footprint.0, world_from_view.translation(), view_z_axis(&world_from_view), z_band)
    });
    let view = PerspectiveView {
        world_from_view,
        tan_half_fov: (fov / 2.0).tan(),
        aspect_ratio: window.resolution.width() / window.resolution.height(),
        near,
        far,
        player: player.translation,
        z_band,
    };
    let Some(needed) = view.needed_range() else { return };
    let fit = view.fit(kept.keep(needed));
    if row != Some(fit.row)
        && let Projection::Custom(custom) = &mut *projection
        && let Some(IsometricPerspective(_, row)) = custom.get_mut::<IsometricPerspective>()
    {
        *row = Some(fit.row);
    }
    write_scene_frame(&mut buffers, |frame| frame.perspective_depth = fit.mapping);
}

/// The perspective camera's lens, None for the orthographic camera.
fn isometric_perspective(projection: &Projection) -> Option<&IsometricPerspective> {
    match projection {
        Projection::Custom(custom) => custom.get::<IsometricPerspective>(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{orbit_distance, projection};
    use crate::util_lib::wesl_source::wesl_f32_const;

    const DEPTH_WESL: &str = include_str!("../../../../../assets/shaders/world/art/depth.wesl");
    /// A 1900 x 1000 window (camera.rs passes the window's height to the orbit distance).
    const TEST_WINDOW: Vec2 = Vec2::new(1900.0, 1000.0);
    const TEST_ZOOMS: [f32; 6] = [0.25, 1.0, 4.0, 10.0, 20.0, 50.0];
    /// Britain, and the player at the lowest, the middle and the highest z of a map within the client files' z, and of
    /// one over the world's whole 10-bit z.
    const TEST_FOCUS_XZ: Vec2 = Vec2::new(1496.37, 1628.37);
    const TEST_PLAYER_Z: [f32; 3] = [-127.0, 0.0, 127.0];
    const TEST_WORLD_BAND: MapZBounds = MapZBounds { min: uocf::world_z::WORLD_Z_MIN, max: uocf::world_z::WORLD_Z_MAX };
    const TEST_WORLD_PLAYER_Z: [f32; 3] = [-511.0, 0.0, 511.0];
    /// Screen points sampled across the view on each axis, and heights through the land and art.
    const TEST_SCREEN_STEPS: usize = 9;
    const TEST_HEIGHT_STEPS: usize = 9;
    /// How far the lens's depth at the player may lie from the map's: a thousandth of a view unit, or the row's f32
    /// rounding, units in the last place of its terms, which at far zoom are coarser.
    const TEST_CUBE_DEPTH_VIEW_Z: f32 = 1e-3;
    const TEST_ROW_ROUNDING_ULPS: f32 = 2.0;

    fn follow_view(zoom: f32, player_z: f32, z_band: MapZBounds) -> (PerspectiveView, Mat4) {
        let player = Vec3::new(TEST_FOCUS_XZ.x, scale_uo_z_to_bevy_units(player_z), TEST_FOCUS_XZ.y);
        let transform = Transform::from_translation(player + Vec3::ONE.normalize() * orbit_distance(TEST_WINDOW.y, zoom))
            .looking_at(player, Vec3::Y);
        let mut lens = projection();
        lens.update(TEST_WINDOW.x, TEST_WINDOW.y);
        let Projection::Custom(custom) = &lens else { unreachable!() };
        let perspective = custom.get::<IsometricPerspective>().unwrap();
        let view = PerspectiveView {
            world_from_view: GlobalTransform::from(transform),
            tan_half_fov: (perspective.0.fov / 2.0).tan(),
            aspect_ratio: TEST_WINDOW.x / TEST_WINDOW.y,
            near: perspective.0.near,
            far: perspective.0.far,
            player,
            z_band,
        };
        (view, lens.get_clip_from_view())
    }

    fn fitted_clip_from_view(row: DepthRow) -> Mat4 {
        let mut lens = projection();
        lens.update(TEST_WINDOW.x, TEST_WINDOW.y);
        let Projection::Custom(custom) = &mut lens else { unreachable!() };
        custom.get_mut::<IsometricPerspective>().unwrap().1 = Some(row);
        lens.get_clip_from_view()
    }

    #[test]
    fn the_depth_origin_rises_as_the_shaders() {
        assert_eq!(wesl_f32_const(DEPTH_WESL, "PERSPECTIVE_DEPTH_ORIGIN_RISE"), PERSPECTIVE_DEPTH_ORIGIN_RISE);
        assert_eq!(wesl_f32_const(DEPTH_WESL, "CAVE_LIFT_MIN_VIEW_RISE"), CAVE_LIFT_MIN_VIEW_RISE);
        assert_eq!(wesl_f32_const(DEPTH_WESL, "PRIORITY_Z_STEPS_PER_ROW"), PRIORITY_Z_STEPS_PER_ROW);
        assert_eq!(logical_height_reach(MapZBounds::CLIENT_FILES), LOGICAL_HEIGHT_REACH);
    }

    /// Every point the follow camera shows, sampled over the screen and the heights of the land and the art, has its
    /// real and logical view z inside the mapped range and its real depth through the fitted lens inside 0..=1, at
    /// every zoom and player height, on a map within the client files' z and on one over the world's whole z; the
    /// lens's near plane stays at or in front of its own, and its depth meets the map at the player with the map's
    /// slope, or with a constant of 0 past twice the player's distance.
    #[test]
    fn the_follow_camera_maps_what_it_shows_and_the_lens_meets_the_map_at_the_player() {
        let cases = TEST_PLAYER_Z.map(|z| (MapZBounds::CLIENT_FILES, z))
            .into_iter()
            .chain(TEST_WORLD_PLAYER_Z.map(|z| (TEST_WORLD_BAND, z)));
        for (z_band, player_z) in cases {
            for zoom in TEST_ZOOMS {
                let (view, unfitted) = follow_view(zoom, player_z, z_band);
                let needed = view.needed_range().expect("the follow camera shows the ground");
                let range = PerspectiveDepth::default().keep(needed);
                let fit = view.fit(range);
                let clip_from_view = fitted_clip_from_view(fit.row);
                let view_from_world = view.world_from_view.to_matrix().inverse();
                let (origin, axis) = view.origin();
                let (low, high) = shown_heights(z_band);
                let world_from_clip = view.world_from_view.to_matrix() * unfitted.inverse();
                let camera = view.world_from_view.translation();
                let case = format!("zoom {zoom}, player z {player_z}, {z_band:?}, {range:?}, {fit:?}");
                for sx in 0..TEST_SCREEN_STEPS {
                    for sy in 0..TEST_SCREEN_STEPS {
                        let ndc = Vec2::new(sx as f32, sy as f32) / (TEST_SCREEN_STEPS - 1) as f32 * 2.0 - 1.0;
                        let direction = (world_from_clip.project_point3(ndc.extend(0.5)) - camera).normalize();
                        for step in 0..TEST_HEIGHT_STEPS {
                            let height = low + (high - low) * step as f32 / (TEST_HEIGHT_STEPS - 1) as f32;
                            if direction.y >= 0.0 || height >= camera.y {
                                continue;
                            }
                            let point = camera + direction * ((height - camera.y) / direction.y);
                            let real = axis.dot(point - origin);
                            assert!(range.far <= real && real <= range.near, "{case}: real {point} at {real}");
                            // The cell under the point, at its corner and at its anchor.
                            for corner in [Vec2::ZERO, Vec2::ONE] {
                                let reach = logical_height_reach(z_band);
                                for logical_height in [-reach, reach] {
                                    let cell = point.xz().floor() + corner;
                                    let logical = axis.dot(Vec3::new(cell.x, logical_height, cell.y) - origin);
                                    assert!(range.far <= logical && logical <= range.near,
                                        "{case}: logical {cell} at {logical}");
                                }
                            }
                            let depth = clip_from_view.project_point3(view_from_world.transform_point3(point)).z;
                            assert!((0.0..=1.0).contains(&depth), "{case}: {point} clipped at depth {depth}");
                        }
                    }
                }
                let near_plane = fit.row.numerator / (1.0 - fit.row.constant);
                assert!(near_plane <= view.near_plane_limit(), "{case}: near plane {near_plane}");
                let player_depth = axis.dot(camera - view.player);
                let linear = |depth: f32| fit.mapping.x * axis.dot(camera - axis * depth - origin) + fit.mapping.y;
                let lens = |depth: f32| fit.row.constant + fit.row.numerator / depth;
                let row_terms = fit.row.constant.abs() + fit.row.numerator / player_depth;
                let tolerance = (TEST_CUBE_DEPTH_VIEW_Z * fit.mapping.x)
                    .max(TEST_ROW_ROUNDING_ULPS * f32::EPSILON * row_terms);
                assert!((lens(player_depth) - linear(player_depth)).abs() <= tolerance, "{case}: the cube's depth");
                let tangent = fit.row.constant < 0.0;
                if tangent {
                    let step = 1.0;
                    let slope = (lens(player_depth + step) - lens(player_depth - step)) / (2.0 * step);
                    assert!((slope + fit.mapping.x).abs() <= 1e-2 * fit.mapping.x, "{case}: slope {slope}");
                }
            }
        }
    }

    /// At zoom 1 the rows of cells are steps apart in the 14 bits AMD's coarse depth keeps, by which the GPU rejects the
    /// land behind the statics before shading it (NEAR_PLANE_SHARE).
    #[test]
    fn the_rows_are_apart_in_the_coarse_depth() {
        const COARSE_DEPTH_STEPS: f32 = (1 << 14) as f32;
        const MIN_STEPS_PER_ROW: f32 = 8.0;
        for player_z in TEST_PLAYER_Z {
            let (view, _) = follow_view(1.0, player_z, MapZBounds::CLIENT_FILES);
            let fit = view.fit(PerspectiveDepth::default().keep(view.needed_range().unwrap()));
            let row_depth = fit.mapping.x * view.origin().1.x;
            assert!(row_depth * COARSE_DEPTH_STEPS >= MIN_STEPS_PER_ROW, "player z {player_z}: {fit:?}");
        }
    }

    /// A walk keeps the range, and with it the scene's map; zooming out past the slack replaces it, and so does
    /// zooming far in.
    #[test]
    fn the_range_is_kept_while_it_holds_the_view() {
        let (view, _) = follow_view(20.0, 0.0, MapZBounds::CLIENT_FILES);
        let mut kept = PerspectiveDepth::default();
        let first = kept.keep(view.needed_range().unwrap());
        let mut walked = view;
        for step in 0..32 {
            let offset = Vec3::new(step as f32 * 0.37, 0.0, step as f32 * 0.21);
            walked.world_from_view = GlobalTransform::from_translation(offset) * view.world_from_view;
            walked.player = view.player + offset;
            assert_eq!(kept.keep(walked.needed_range().unwrap()), first, "step {step}");
        }
        let (zoomed_out, _) = follow_view(30.0, 0.0, MapZBounds::CLIENT_FILES);
        assert_ne!(kept.keep(zoomed_out.needed_range().unwrap()), first);
        let (zoomed_in, _) = follow_view(4.0, 0.0, MapZBounds::CLIENT_FILES);
        let near_range = kept.keep(zoomed_in.needed_range().unwrap());
        assert!(near_range.width() <= RANGE_MAX_EXCESS * zoomed_in.needed_range().unwrap().width());
    }
}
