//! The boxes a static chunk's batches draw in (`StaticBatchBounds`), from their instances. Each batch entity
//! carries its box as its `Aabb` (statics_draw.rs), and Bevy culls it against each view's frustum: a chunk off screen
//! costs no vertex work. Before, the batches drew with `NoFrustumCulling`, and the renderer vertex-shaded the statics
//! of 25 times the tiles shown; at the overview zoom that was 16-30 % of the frame
//! (docs/agent_notes/hidden_pixel_work.md, 2026-11-29).
//!
//! A batch is drawn in bands of its rows (`StaticBandBounds`), each an entity with its box, so a chunk partly on
//! screen draws the bands on screen: the overview's super-chunks span more rows than the view. The boxes lie in the
//! batch frame (`static_batch_transform`), turned an eighth of a turn about the vertical: a box's x runs across the
//! map's diagonal rows (x + y), down the screen of the isometric views, and its z along them, so it hugs a band of
//! rows, which an axis-aligned world box spans from corner to corner.
//!
//! A box holds every vertex the art shaders (art/main.wesl, art/client_shadow.wesl, art/ground.wesl) put out for the
//! batch's instances in any camera: the orthographic and perspective follow cameras, the free camera turned any way,
//! the export's. Each comes from the instance's own geometry, so its z, wide z included, its card's height and width:
//! - the upright cards and the flat quads, from their corners;
//! - an EC camera quad, which turns with the orthographic view, the sphere it reaches from its anchor;
//! - the projected shadows (`PASS_MODE_SHADOW`), which lean from their casters' bases by the preset's Length and the
//!   sun: their casters laid on the ground, widened by the longest lean any sun gives (`projected_shadows`), so the
//!   shadow of a caster off screen still draws;
//! - the KR client's shadows (`PASS_MODE_CLIENT_SHADOW`), the caster's card turned in the camera's plane: the sphere
//!   around the caster's anchor that it reaches in any camera.

use bevy::camera::primitives::Aabb;
use bevy::math::Affine3A;
use bevy::prelude::*;
use std::ops::Range;
use std::sync::Arc;

use super::item_frames::{AnimatedItem, played_frames};
use super::static_batches::{CLIENT_SHADOW_FLAG_CASTS, CLIENT_SHADOW_FLAG_WALL, GroundTileInstance, SpriteInstance};
use super::statics_draw::ART_BATCH_MESH_CENTRE;
use super::static_placement::{
    EC_CAMERA_QUAD_ORIGIN_OFFSET, FLAT_QUAD_BILLBOARD, FLAT_QUAD_EC_CAMERA, FLAT_QUAD_EC_SURFACE, StaticDepthClass,
    ec_camera_quad_screen, static_quad_corner_offset,
};
use crate::render::lighting::light_scene::{STATIC_FLAG_LIGHT_WALL, STATIC_LIGHT_HEIGHT_MASK, STATIC_LIGHT_HEIGHT_SHIFT};
use crate::render::view::camera::ORTHO_WIDTH_SCALE_FACTOR;
use crate::world::coords::UO_Z_TO_WORLD_SCALE;

/// Every box grows by this much on each side: the GPU computes the vertices in another order than the CPU, with
/// another rounding, far into the map where an f32 world coordinate keeps about 1/2000 of a tile, and the batch
/// frame's turn rounds its points as much again. A sixty-fourth of a tile is half a pixel at zoom 1.
const STATIC_BATCH_BOUNDS_MARGIN: f32 = 1.0 / 64.0;
/// The batch frame's turn about the vertical (`static_batch_transform`): its x along the world's x + z, the rows'
/// diagonal.
const STATIC_BATCH_FRAME_TURN: f32 = -std::f32::consts::FRAC_PI_4;
/// The most diagonal rows (x + y) of cells a band holds (`StaticBandBounds`): a chunk of 32 cells a side spans 63
/// rows, one band; the overview's super-chunks of 1024, 2047 rows, 32 bands.
pub(crate) const STATIC_BATCH_BAND_ROWS: f32 = 64.0;
/// The view's y units per screen-square unit (art/client_shadow.wesl's and main.wesl's `pixel_aspect`): both lenses,
/// and the export's camera, stretch the view's y by `ORTHO_WIDTH_SCALE_FACTOR`.
const VIEW_PIXEL_ASPECT: f32 = 1.0 / ORTHO_WIDTH_SCALE_FACTOR;
/// The unit quad's corners, as the art shaders take them from the batch mesh.
const QUAD_CORNERS: [Vec2; 4] = [Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::ONE];

// art/main.wesl and art/projected_shadow.wesl, the projected shadows. Kept in sync with the shaders.
/// A projected shadow lies this far above its caster's base (`PROJECTED_SHADOW_GROUND_LIFT`).
const PROJECTED_SHADOW_GROUND_LIFT: f32 = 0.012;
/// A foliage caster's shadow leans this much further than another's (the vertex stage's `profile_length`): the boxes
/// take it for every caster.
const PROJECTED_SHADOW_FOLIAGE_PROFILE: f32 = 1.18;
/// The longest lean, in the preset's Lengths: the sun's run over the reference sun's at most
/// (`PROJECTED_SHADOW_MAX_SUN_RUN_RATIO`).
const PROJECTED_SHADOW_MAX_SUN_RUN_RATIO: f32 = 4.0;
/// From a wall's anchor back to its cell's corner (light_scene.wesl `LIGHT_SCENE_ANCHOR_OFFSET`), and the cell's size
/// (`WALL_SHADOW_CELL_SIZE`): its shadow is cast from the cell's square.
const WALL_SHADOW_CELL_FROM_ANCHOR: Vec2 = Vec2::new(0.5, 1.5);
const WALL_SHADOW_CELL_SIZE: f32 = 1.0;

// art/client_shadow.wesl and art/client_camera.wesl, the KR client's shadow. Kept in sync with the shaders.
const CLIENT_SHADOW_LEAN: f32 = 0.19634375;
const CLIENT_SHADOW_BEHIND: f32 = 0.0001;
const CLIENT_SHADOW_WALL_DROP: f32 = 1.05;
const CLIENT_SHADOW_WALL_SHIFT: Vec3 = Vec3::new(-1.0, 0.0, -1.0);
const CLIENT_Z_UNIT: f32 = 0.12856454;

/// A box of the batch frame (`static_batch_transform`); `BatchBox::EMPTY` holds nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BatchBox {
    pub min: Vec3,
    pub max: Vec3,
}

impl Default for BatchBox {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl BatchBox {
    pub const EMPTY: Self = Self { min: Vec3::INFINITY, max: Vec3::NEG_INFINITY };

    pub fn is_empty(&self) -> bool {
        self.min.cmpgt(self.max).any()
    }

    fn add_point(&mut self, point: Vec3) {
        self.min = self.min.min(point);
        self.max = self.max.max(point);
    }

    fn add_sphere(&mut self, centre: Vec3, radius: f32) {
        self.min = self.min.min(centre - Vec3::splat(radius));
        self.max = self.max.max(centre + Vec3::splat(radius));
    }

    /// The box grown by `by` along x and z: it holds every point within `by` across the vertical of a point it held,
    /// in any frame turned about the vertical.
    fn widened_xz(self, by: f32) -> Self {
        if self.is_empty() {
            return self;
        }
        let by = Vec3::new(by, 0.0, by);
        Self { min: self.min - by, max: self.max + by }
    }

    /// The box holding both.
    fn union(self, other: Self) -> Self {
        Self { min: self.min.min(other.min), max: self.max.max(other.max) }
    }

    /// The batch entity's `Aabb`: the box with its margin. None for an empty box, which draws nothing.
    pub fn aabb(self) -> Option<Aabb> {
        let margin = Vec3::splat(STATIC_BATCH_BOUNDS_MARGIN);
        (!self.is_empty()).then(|| Aabb::from_min_max(self.min - margin, self.max + margin))
    }
}

/// The batch entities' `Transform` (statics_draw.rs): the batch frame, turned about the art batch mesh's centre
/// (`ART_BATCH_MESH_CENTRE`), which the transparent passes sort a batch by. Turned, the centre stays where it was to
/// the bit, so they sort the batches as before, among them and against the mobiles' (`build_art_batch_mesh`). The art
/// shaders place their cards from the instances alone.
pub(crate) fn static_batch_transform() -> Transform {
    let rotation = Quat::from_rotation_y(STATIC_BATCH_FRAME_TURN);
    // The centre turned as Bevy's sort turns it, by the transform's matrix.
    let turned_centre = Mat3::from_quat(rotation) * ART_BATCH_MESH_CENTRE;
    Transform::from_rotation(rotation).with_translation(ART_BATCH_MESH_CENTRE - turned_centre)
}

/// From the world into the batch frame.
fn batch_frame() -> Affine3A {
    static_batch_transform().compute_affine().inverse()
}

/// A band of a chunk's instances, which one entity draws in each pass: the instances from the band before's `end` to
/// its own, and their boxes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StaticBandBounds {
    pub end: u32,
    pub bounds: StaticBatchBounds,
}

/// The ranges of the bands of a chunk's `instances`, in their draw order (`static_depth_key`): runs of instances
/// whose `row` lies less than `STATIC_BATCH_BAND_ROWS` past the run's first. The draw order goes by rows: a band takes
/// whole rows, and a chunk of the follow camera's at zoom 1 stays one band.
fn band_ranges<T>(instances: &[T], row: impl Fn(&T) -> f32) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let Some(first) = instances.first() else { return ranges; };
    let (mut start, mut start_row) = (0, row(first));
    for (index, instance) in instances.iter().enumerate() {
        let row = row(instance);
        if row - start_row >= STATIC_BATCH_BAND_ROWS {
            ranges.push(start..index);
            (start, start_row) = (index, row);
        }
    }
    ranges.push(start..instances.len());
    ranges
}

/// The boxes of a band of a chunk's sprite or ground batch, built with the chunk: what each of its passes draws, in the
/// batch frame. A band draws its instances but those the z-view's cut hides or whose page is not resident yet, so the
/// chunk's boxes hold the band's.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StaticBatchBounds {
    /// The opaque and transparent passes: the cards and quads.
    pub quads: BatchBox,
    /// The projected shadows' casters laid on the ground, before they lean.
    pub projected_shadow_ground: BatchBox,
    /// The most a projected shadow leans, per unit of step (`projected_shadow_step`): its caster's height above its
    /// base, a foliage caster's lengthened, a wall's height.
    pub projected_shadow_lean: f32,
    /// The KR client's shadows.
    pub client_shadows: BatchBox,
}

impl StaticBatchBounds {
    /// The bands of a chunk's sorted `instances` (`band_ranges`), of which the animated play the frames of the chunk's
    /// `items` (`item_frames::played_frames`).
    pub(super) fn sprite_bands(instances: &[SpriteInstance], items: &[Arc<AnimatedItem>]) -> Vec<StaticBandBounds> {
        band_ranges(instances, |instance| instance.tile_x + instance.tile_y).into_iter()
            .map(|range| StaticBandBounds {
                end: range.end as u32,
                bounds: Self::of_sprites(&instances[range], items),
            })
            .collect()
    }

    pub fn ground_bands(instances: &[GroundTileInstance]) -> Vec<StaticBandBounds> {
        band_ranges(instances, |instance| instance.tile_x + instance.tile_y).into_iter()
            .map(|range| StaticBandBounds { end: range.end as u32, bounds: Self::of_ground(&instances[range]) })
            .collect()
    }

    /// The boxes hold every frame of an animated static, and the static as it is, which it is drawn as until its
    /// frames' pages have arrived.
    fn of_sprites(instances: &[SpriteInstance], items: &[Arc<AnimatedItem>]) -> Self {
        let frame = batch_frame();
        let mut bounds = Self::default();
        for instance in instances {
            bounds.add_sprite(instance, &frame);
            for played in played_frames(instance.layer, items) {
                let (local_min, local_max) = (played.shown.local_min, played.shown.local_max);
                bounds.add_sprite(&SpriteInstance { local_min, local_max, ..*instance }, &frame);
            }
        }
        bounds
    }

    /// The ground quads (art/ground.wesl): their cell, flat at the instance's height. They cast no shadow.
    pub fn of_ground(instances: &[GroundTileInstance]) -> Self {
        let frame = batch_frame();
        let mut bounds = Self::default();
        for instance in instances {
            let anchor = Vec3::new(instance.world_x, instance.world_y, instance.world_z);
            for corner in QUAD_CORNERS {
                let local = quad_point(Vec2::from(instance.local_min), Vec2::from(instance.local_max), corner);
                bounds.quads.add_point(frame.transform_point3(anchor + Vec3::new(local.x, 0.0, local.y)));
            }
        }
        bounds
    }

    /// The boxes holding both's.
    pub fn union(&self, other: &Self) -> Self {
        Self {
            quads: self.quads.union(other.quads),
            projected_shadow_ground: self.projected_shadow_ground.union(other.projected_shadow_ground),
            projected_shadow_lean: self.projected_shadow_lean.max(other.projected_shadow_lean),
            client_shadows: self.client_shadows.union(other.client_shadows),
        }
    }

    /// Where the projected shadows draw under the Length `shadow_length`, whatever the sun: each leans at most
    /// `PROJECTED_SHADOW_MAX_SUN_RUN_RATIO` Lengths per unit of height (`projected_shadow_step`).
    pub fn projected_shadows(&self, shadow_length: f32) -> BatchBox {
        self.projected_shadow_ground
            .widened_xz(shadow_length.abs() * PROJECTED_SHADOW_MAX_SUN_RUN_RATIO * self.projected_shadow_lean)
    }

    /// Adds `instance`, its points taken into the batch frame by `frame` (`batch_frame`).
    fn add_sprite(&mut self, instance: &SpriteInstance, frame: &Affine3A) {
        let anchor = Vec3::new(instance.world_x, instance.world_y, instance.world_z);
        let local_min = Vec2::from(instance.local_min);
        let local_max = Vec2::from(instance.local_max);
        let corners = QUAD_CORNERS.map(|corner| anchor + static_quad_corner_offset(instance.flat_quad(),
            local_min, local_max, corner));
        for corner in corners {
            self.quads.add_point(frame.transform_point3(corner));
        }
        // An EC camera quad takes its screen quad in the orthographic isometric view, its horizontal cell in the
        // others: both.
        if instance.flat_quad() == FLAT_QUAD_EC_CAMERA {
            self.quads.add_sphere(frame.transform_point3(anchor + EC_CAMERA_QUAD_ORIGIN_OFFSET),
                ec_camera_quad_reach());
        }
        if projected_shadow_casts(instance) {
            self.add_projected_shadow(instance, &corners, frame);
        }
        if instance.client_shadow_flags() & CLIENT_SHADOW_FLAG_CASTS != 0
            && instance.flat_quad() == FLAT_QUAD_BILLBOARD {
            let wall = instance.client_shadow_flags() & CLIENT_SHADOW_FLAG_WALL != 0;
            let centre = if wall { anchor + CLIENT_SHADOW_WALL_SHIFT } else { anchor };
            self.client_shadows.add_sphere(frame.transform_point3(centre), client_shadow_reach(local_min, local_max,
                instance.client_shadow_height, wall));
        }
    }

    /// main.wesl's `PASS_MODE_SHADOW` vertex: a wall's shadow from its cell's square, another caster's from its card,
    /// each point at the base's height and leaning by its height above it, as far as a foliage caster's.
    fn add_projected_shadow(&mut self, instance: &SpriteInstance, corners: &[Vec3; 4], frame: &Affine3A) {
        let ground_y = instance.base_world_y + PROJECTED_SHADOW_GROUND_LIFT;
        if instance.flat_quad() == FLAT_QUAD_BILLBOARD && instance.is_wet_flags & STATIC_FLAG_LIGHT_WALL != 0 {
            // `round` in the shader: the cells either way of a half.
            let cell = Vec2::from(instance.client_grunge_anchor) - WALL_SHADOW_CELL_FROM_ANCHOR;
            let tiledata_height = (instance.is_wet_flags >> STATIC_LIGHT_HEIGHT_SHIFT) & STATIC_LIGHT_HEIGHT_MASK;
            let height = if tiledata_height > 0 {
                tiledata_height as f32 * UO_Z_TO_WORLD_SCALE
            } else {
                (instance.world_y + instance.local_max[1] - instance.base_world_y).max(0.0)
            };
            let square_min = cell.floor();
            let square_max = cell.ceil() + Vec2::splat(WALL_SHADOW_CELL_SIZE);
            for corner in QUAD_CORNERS {
                let point = quad_point(square_min, square_max, corner);
                self.projected_shadow_ground.add_point(frame.transform_point3(Vec3::new(point.x, ground_y, point.y)));
            }
            self.projected_shadow_lean = self.projected_shadow_lean.max(height);
            return;
        }
        for corner in corners {
            self.projected_shadow_ground.add_point(frame.transform_point3(Vec3::new(corner.x, ground_y, corner.z)));
            self.projected_shadow_lean = self.projected_shadow_lean
                .max((corner.y - instance.base_world_y).max(0.0) * PROJECTED_SHADOW_FOLIAGE_PROFILE);
        }
    }
}

/// The point of the quad from `min` to `max` at `corner`, each axis on its own (the shaders' `mix`).
fn quad_point(min: Vec2, max: Vec2, corner: Vec2) -> Vec2 {
    min + (max - min) * corner
}

/// projected_shadow.wesl `projected_shadow_casts`: the regular statics and foliage standing up that the KR client
/// casts a shadow for.
fn projected_shadow_casts(instance: &SpriteInstance) -> bool {
    (instance.depth_class() == StaticDepthClass::Regular.encoded()
        || instance.depth_class() == StaticDepthClass::Foliage.encoded())
        && instance.flat_quad() < FLAT_QUAD_EC_SURFACE
        && instance.client_shadow_flags() & CLIENT_SHADOW_FLAG_CASTS != 0
}

/// How far an EC camera quad's corners lie from its origin, in any camera: its screen quad spans the camera's right
/// and up axes, the up axis stretched by the pixel aspect.
fn ec_camera_quad_reach() -> f32 {
    QUAD_CORNERS.into_iter().map(|corner| {
        let screen = ec_camera_quad_screen(corner);
        Vec2::new(screen.x, screen.y * VIEW_PIXEL_ASPECT).length()
    }).fold(0.0, f32::max)
}

/// How far the KR client's shadow of a card spanning `local_min` to `local_max` lies from its anchor (a wall's moved
/// by `CLIENT_SHADOW_WALL_SHIFT`), in any camera: client_shadow.wesl `client_shadow_world_offset` bounded for every
/// turn of the camera.
///
/// The card's corners lie within `n` of the anchor, so its edges in the camera plane do too: r (right) within n, and
/// u (up, in screen-square units, the view's y over the pixel aspect) within n / aspect, moved by the pivot's drop
/// (`h * CLIENT_Z_UNIT`) and a wall's `CLIENT_SHADOW_WALL_DROP`. Turned by θ, a corner keeps r within
/// n (2 - cos θ) + U sin θ, the top's corners shifted by the card's width; back from the pivot and in view units, its
/// up within n + aspect (drop (1 - cos θ) + wall drop + n sin θ), and its depth `CLIENT_SHADOW_BEHIND`.
fn client_shadow_reach(local_min: Vec2, local_max: Vec2, height: f32, wall: bool) -> f32 {
    let (sin, cos) = CLIENT_SHADOW_LEAN.sin_cos();
    let n = local_min.length().max(local_max.length());
    let drop = (height * CLIENT_Z_UNIT).abs();
    let wall_drop = if wall { CLIENT_SHADOW_WALL_DROP } else { 0.0 };
    let up = n / VIEW_PIXEL_ASPECT + drop + wall_drop;
    let right = n * (2.0 - cos) + up * sin;
    let view_up = n + VIEW_PIXEL_ASPECT * (drop * (1.0 - cos) + wall_drop + n * sin);
    Vec3::new(right, view_up, CLIENT_SHADOW_BEHIND).length()
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::static_batches::SpriteInstanceBits;
    use super::super::static_placement::{FLAT_QUAD_CC_FLAT, STATIC_BILLBOARD_RIGHT_XZ};
    use crate::render::view::camera::PlayerCamera;
    use crate::util_lib::wesl_source::{wesl_const, wesl_f32_const, wesl_fn_body};
    use std::f32::consts::{FRAC_PI_2, PI, SQRT_2};
    use uocf::world_z::{WORLD_Z_MAX, WORLD_Z_MIN};

    const ART_MAIN_WESL: &str = include_str!("../../../assets/shaders/world/art/main.wesl");
    const PROJECTED_SHADOW_WESL: &str = include_str!("../../../assets/shaders/world/art/projected_shadow.wesl");
    const CLIENT_SHADOW_WESL: &str = include_str!("../../../assets/shaders/world/art/client_shadow.wesl");
    const CLIENT_CAMERA_WESL: &str = include_str!("../../../assets/shaders/world/art/client_camera.wesl");
    const LIGHT_SCENE_WESL: &str = include_str!("../../../assets/shaders/world/art/light_scene.wesl");

    // projected_shadow.wesl `projected_shadow_step`, for the port of the shadow pass.
    const PROJECTED_SHADOW_REFERENCE_SUN_RUN: f32 = 0.56568542;
    const PROJECTED_SHADOW_MIN_LIGHT_XZ: f32 = 0.001;
    const PROJECTED_SHADOW_MIN_LIGHT_Y: f32 = 0.000001;

    /// How far a vertex may lie outside its box: a quarter of the margin the entities' boxes grow by, for the port's
    /// rounding far into the map.
    const TOLERANCE: f32 = STATIC_BATCH_BOUNDS_MARGIN / 4.0;
    /// The suns: the presets' reference sun, a low one, one on the horizon and one overhead.
    const SUNS: [Vec3; 4] = [Vec3::new(-1.0, 2.5, -1.0), Vec3::new(0.0, 1.0, 1.0), Vec3::new(1.0, 0.0, 0.2),
        Vec3::new(0.0, 1.0, 0.0)];
    /// A projected shadow's Length: UOD-Painterly's afternoon one, and a long one.
    const SHADOW_LENGTHS: [f32; 2] = [0.44, 1.5];
    /// The cases: their seed, how many instances, in how many batches, and how many turns of the free camera.
    const SEED: u64 = 0x5eed_ba7c;
    const INSTANCES: usize = 400;
    const BATCHES: usize = 4;
    const VIEWS: usize = 48;
    /// The largest map, in tiles: the cases lie anywhere on it, where f32 keeps the fewest bits.
    const MAP_TILES: Vec2 = Vec2::new(7168.0, 4096.0);
    /// The cards: their left edge and right edge from the anchor up to this far, their bottom and top in these ranges.
    const CARD_HALF_WIDTH: f32 = 3.0;
    const CARD_BOTTOM: (f32, f32) = (-1.0, 0.5);
    const CARD_TOP: (f32, f32) = (0.5, 14.0);
    /// How far an anchor may lie over its base (`STATIC_ART_Y_BIAS` and the like).
    const ANCHOR_RISE: f32 = 0.01;
    /// The KR client's shadow pivot, `client_shadow_height`, up to this.
    const CLIENT_SHADOW_HEIGHT: f32 = 120.0;
    /// A wall's tiledata height in z.
    const WALL_TILEDATA_HEIGHT: u32 = 20;
    /// The shares of the cases: mirrored cards, walls, walls with a tiledata height.
    const MIRRORED_SHARE: f32 = 0.2;
    const WALL_SHARE: f32 = 0.3;
    const TILEDATA_HEIGHT_SHARE: f32 = 0.5;
    /// The free camera's roll, up to this either way.
    const ROLL: f32 = 0.4;
    /// The share of the free camera's views where the EC camera quads take their screen quad: the shaders take it in
    /// the orthographic isometric view alone, its box holds it in any.
    const CAMERA_QUAD_SHARE: f32 = 0.5;
    /// The cases' generator, PCG's multiplier and increment.
    const LCG_MULTIPLIER: u64 = 6364136223846793005;
    const LCG_INCREMENT: u64 = 1442695040888963407;
    const LCG_OUTPUT_SHIFT: u32 = 33;

    /// The components of a WESL vector constant, `vecN<f32>(a, b, ..)`.
    fn wesl_vector(source: &str, name: &str) -> Vec<f32> {
        let value = wesl_const(source, name);
        let inner = value.split_once('(').and_then(|(_, rest)| rest.strip_suffix(')'))
            .unwrap_or_else(|| panic!("`{name}` is `{value}`, not a vector"));
        inner.split(',').map(|part| part.trim().parse().unwrap()).collect()
    }

    #[test]
    fn the_bounds_follow_the_shaders_constants() {
        assert_eq!(wesl_f32_const(ART_MAIN_WESL, "PROJECTED_SHADOW_GROUND_LIFT"), PROJECTED_SHADOW_GROUND_LIFT);
        assert!(wesl_fn_body(ART_MAIN_WESL, "vertex")
            .contains(&format!("profile_length = {PROJECTED_SHADOW_FOLIAGE_PROFILE};")));
        for (name, value) in [("PROJECTED_SHADOW_MAX_SUN_RUN_RATIO", PROJECTED_SHADOW_MAX_SUN_RUN_RATIO),
            ("WALL_SHADOW_CELL_SIZE", WALL_SHADOW_CELL_SIZE),
            ("PROJECTED_SHADOW_REFERENCE_SUN_RUN", PROJECTED_SHADOW_REFERENCE_SUN_RUN),
            ("PROJECTED_SHADOW_MIN_LIGHT_XZ", PROJECTED_SHADOW_MIN_LIGHT_XZ),
            ("PROJECTED_SHADOW_MIN_LIGHT_Y", PROJECTED_SHADOW_MIN_LIGHT_Y)] {
            assert_eq!(wesl_f32_const(PROJECTED_SHADOW_WESL, name), value, "{name}");
        }
        assert_eq!(wesl_vector(LIGHT_SCENE_WESL, "LIGHT_SCENE_ANCHOR_OFFSET"), WALL_SHADOW_CELL_FROM_ANCHOR.to_array());
        assert_eq!(wesl_f32_const(CLIENT_SHADOW_WESL, "CLIENT_SHADOW_LEAN"), CLIENT_SHADOW_LEAN);
        assert_eq!(wesl_f32_const(CLIENT_SHADOW_WESL, "CLIENT_SHADOW_BEHIND"), CLIENT_SHADOW_BEHIND);
        assert_eq!(wesl_f32_const(CLIENT_SHADOW_WESL, "CLIENT_SHADOW_WALL_DROP"), CLIENT_SHADOW_WALL_DROP);
        assert_eq!(wesl_vector(CLIENT_SHADOW_WESL, "CLIENT_SHADOW_WALL_SHIFT"), CLIENT_SHADOW_WALL_SHIFT.to_array());
        assert_eq!(wesl_f32_const(CLIENT_CAMERA_WESL, "CLIENT_Z_UNIT"), CLIENT_Z_UNIT);
    }

    /// A camera's axes as the art shaders read them from the view, and whether the EC camera quads take their screen
    /// quad in it (main.wesl `ec_camera_quad_geometry`: in the orthographic isometric view).
    struct View {
        right: Vec3,
        up: Vec3,
        back: Vec3,
        camera_quads: bool,
    }

    impl View {
        fn from_rotation(rotation: Quat, camera_quads: bool) -> Self {
            Self { right: rotation * Vec3::X, up: rotation * Vec3::Y, back: rotation * Vec3::Z, camera_quads }
        }

        /// The follow camera's, looking at the player from `PlayerCamera::BASE_OFFSET_FROM_PLAYER`, orthographic
        /// (`camera_quads`) or perspective.
        fn isometric(camera_quads: bool) -> Self {
            let transform = Transform::from_translation(PlayerCamera::BASE_OFFSET_FROM_PLAYER)
                .looking_at(Vec3::ZERO, Vec3::Y);
            Self::from_rotation(transform.rotation, camera_quads)
        }

        fn view_from_world(&self, world: Vec3) -> Vec3 {
            Vec3::new(world.dot(self.right), world.dot(self.up), world.dot(self.back))
        }

        fn world_from_view(&self, view: Vec3) -> Vec3 {
            self.right * view.x + self.up * view.y + self.back * view.z
        }
    }

    /// An art pass's vertices: the cards and quads (the opaque and transparent passes), the projected shadows under a
    /// sun and a Length, the KR client's shadows.
    #[derive(Clone, Copy)]
    enum Pass {
        Quads,
        ProjectedShadow { sun: Vec3, length: f32 },
        ClientShadow,
    }

    /// The four vertices main.wesl's vertex stage puts out for `instance` in `pass` and `view`, or none where it
    /// collapses them (`CULLED_POSITION`). A port of the vertex stage, with client_shadow.wesl and
    /// projected_shadow.wesl.
    fn shader_vertices(instance: &SpriteInstance, pass: Pass, view: &View) -> Option<[Vec3; 4]> {
        let anchor = Vec3::new(instance.world_x, instance.world_y, instance.world_z);
        let local_min = Vec2::from(instance.local_min);
        let local_max = Vec2::from(instance.local_max);
        let camera_quad = instance.flat_quad() == FLAT_QUAD_EC_CAMERA && view.camera_quads;
        let vertex = |corner: Vec2| -> Vec3 {
            let world = anchor + static_quad_corner_offset(instance.flat_quad(), local_min, local_max, corner);
            match pass {
                Pass::ProjectedShadow { sun, length } => projected_shadow_vertex(instance, world, corner, sun, length),
                Pass::ClientShadow => anchor + client_shadow_offset(instance, view, corner),
                Pass::Quads if camera_quad => {
                    let screen = ec_camera_quad_screen(corner);
                    anchor + EC_CAMERA_QUAD_ORIGIN_OFFSET + view.right * screen.x
                        + view.up * (screen.y * VIEW_PIXEL_ASPECT)
                }
                Pass::Quads => world,
            }
        };
        let casts = match pass {
            Pass::ProjectedShadow { .. } => projected_shadow_casts(instance),
            Pass::ClientShadow => instance.client_shadow_flags() & CLIENT_SHADOW_FLAG_CASTS != 0
                && instance.flat_quad() == FLAT_QUAD_BILLBOARD,
            Pass::Quads => true,
        };
        casts.then(|| QUAD_CORNERS.map(vertex))
    }

    /// main.wesl's `PASS_MODE_SHADOW` vertex of the card point `world` at `corner`, with projected_shadow.wesl's
    /// `projected_shadow_step` and `wall_shadow_ground_box`.
    fn projected_shadow_vertex(instance: &SpriteInstance, world: Vec3, corner: Vec2, sun: Vec3, length: f32) -> Vec3 {
        let light_xz = sun.xz().length();
        let step = if light_xz < PROJECTED_SHADOW_MIN_LIGHT_XZ {
            Vec2::ZERO
        } else {
            let run = light_xz / sun.y.max(PROJECTED_SHADOW_MIN_LIGHT_Y);
            let ratio = (run / PROJECTED_SHADOW_REFERENCE_SUN_RUN).min(PROJECTED_SHADOW_MAX_SUN_RUN_RATIO);
            -sun.xz() / light_xz * length * ratio
        };
        let ground_y = instance.base_world_y + PROJECTED_SHADOW_GROUND_LIFT;
        if instance.flat_quad() == FLAT_QUAD_BILLBOARD && instance.is_wet_flags & STATIC_FLAG_LIGHT_WALL != 0 {
            let cell = (Vec2::from(instance.client_grunge_anchor) - WALL_SHADOW_CELL_FROM_ANCHOR).round();
            let tiledata_height = (instance.is_wet_flags >> STATIC_LIGHT_HEIGHT_SHIFT) & STATIC_LIGHT_HEIGHT_MASK;
            let height = if tiledata_height > 0 {
                tiledata_height as f32 * UO_Z_TO_WORLD_SCALE
            } else {
                (instance.world_y + instance.local_max[1] - instance.base_world_y).max(0.0)
            };
            let reach = step * height;
            let ground =
                quad_point(cell + reach.min(Vec2::ZERO), cell + WALL_SHADOW_CELL_SIZE + reach.max(Vec2::ZERO), corner);
            return Vec3::new(ground.x, ground_y, ground.y);
        }
        let profile = if instance.depth_class() == StaticDepthClass::Foliage.encoded() {
            PROJECTED_SHADOW_FOLIAGE_PROFILE
        } else {
            1.0
        };
        let offset = step * (world.y - instance.base_world_y).max(0.0) * profile;
        Vec3::new(world.x + offset.x, ground_y, world.z + offset.y)
    }

    /// client_shadow.wesl `client_shadow_world_offset`.
    fn client_shadow_offset(instance: &SpriteInstance, view: &View, corner: Vec2) -> Vec3 {
        let rotate = |p: Vec2| {
            let (sin, cos) = CLIENT_SHADOW_LEAN.sin_cos();
            Vec2::new(p.x * cos + p.y * sin, p.y * cos - p.x * sin)
        };
        let to_world = |local: [f32; 2]| Vec3::new(local[0] * STATIC_BILLBOARD_RIGHT_XZ.x, local[1],
            local[0] * STATIC_BILLBOARD_RIGHT_XZ.y);
        let low = view.view_from_world(to_world(instance.local_min));
        let high = view.view_from_world(to_world(instance.local_max));
        let r0 = low.x.min(high.x);
        let width = (high.x - low.x).abs();
        let along = if low.x > high.x { 1.0 - corner.x } else { corner.x };
        let height = (high.y - low.y).abs() / VIEW_PIXEL_ASPECT;
        let h = instance.client_shadow_height;
        let drop = h * CLIENT_Z_UNIT;
        let wall = instance.client_shadow_flags() & CLIENT_SHADOW_FLAG_WALL != 0;
        let mut u0 = low.y.min(high.y) / VIEW_PIXEL_ASPECT + drop;
        if wall {
            u0 -= CLIENT_SHADOW_WALL_DROP;
        }
        let u1 = u0 + height;
        let p = if corner.y < 0.5 {
            rotate(Vec2::new(r0, u1)) + Vec2::new(along * width, 0.0)
        } else if h == 0.0 {
            Vec2::new(r0 + along * width, u0)
        } else {
            rotate(Vec2::new(r0 + along * width, u0))
        };
        let offset = view.world_from_view(Vec3::new(p.x, (p.y - drop) * VIEW_PIXEL_ASPECT, -CLIENT_SHADOW_BEHIND));
        if wall { offset + CLIENT_SHADOW_WALL_SHIFT } else { offset }
    }

    /// A small deterministic generator for the cases.
    struct Cases(u64);

    impl Cases {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_mul(LCG_MULTIPLIER).wrapping_add(LCG_INCREMENT);
            self.0 >> LCG_OUTPUT_SHIFT
        }

        fn unit(&mut self) -> f32 {
            self.next() as f32 / (1u64 << (u64::BITS - LCG_OUTPUT_SHIFT)) as f32
        }

        fn range(&mut self, (low, high): (f32, f32)) -> f32 {
            low + (high - low) * self.unit()
        }

        fn chance(&mut self, share: f32) -> bool {
            self.unit() < share
        }

        fn pick<T: Copy>(&mut self, values: &[T]) -> T {
            values[self.next() as usize % values.len()]
        }
    }

    /// Instances of every kind: the four quads, regular statics, foliage, walls and the rest, casting or not, cards
    /// mirrored, anywhere on the largest map, at any height of the 10-bit z.
    fn instances(cases: &mut Cases) -> Vec<SpriteInstance> {
        let classes = [StaticDepthClass::Regular, StaticDepthClass::Background, StaticDepthClass::Foliage,
            StaticDepthClass::Roof, StaticDepthClass::SurfaceLikeFloor].map(StaticDepthClass::encoded);
        (0..INSTANCES).map(|_| {
            let tile = Vec2::new(cases.range((0.0, MAP_TILES.x)), cases.range((0.0, MAP_TILES.y))).floor();
            let anchor = tile + WALL_SHADOW_CELL_FROM_ANCHOR;
            let base = cases.range((f32::from(WORLD_Z_MIN), f32::from(WORLD_Z_MAX))).floor() * UO_Z_TO_WORLD_SCALE;
            let mut local_min = [cases.range((-CARD_HALF_WIDTH, 0.0)), cases.range(CARD_BOTTOM)];
            let mut local_max = [cases.range((0.0, CARD_HALF_WIDTH)), cases.range(CARD_TOP)];
            if cases.chance(MIRRORED_SHARE) {
                std::mem::swap(&mut local_min[0], &mut local_max[0]);
            }
            let wall = cases.chance(WALL_SHARE);
            let tiledata_height = if cases.chance(TILEDATA_HEIGHT_SHARE) { WALL_TILEDATA_HEIGHT } else { 0 };
            let client_shadow_height = cases.range((0.0, CLIENT_SHADOW_HEIGHT));
            SpriteInstance {
                world_x: anchor.x,
                world_z: anchor.y,
                world_y: base + cases.range((0.0, ANCHOR_RISE)),
                packed: SpriteInstanceBits {
                    depth_class: cases.pick(&classes),
                    flat_quad: cases.pick(&[FLAT_QUAD_BILLBOARD, FLAT_QUAD_BILLBOARD, FLAT_QUAD_CC_FLAT,
                        FLAT_QUAD_EC_SURFACE, FLAT_QUAD_EC_CAMERA]),
                    client_shadow_flags: cases.pick(&[0, CLIENT_SHADOW_FLAG_CASTS,
                        CLIENT_SHADOW_FLAG_CASTS | CLIENT_SHADOW_FLAG_WALL]),
                    ..default()
                }.pack(),
                base_world_y: base,
                local_min,
                local_max,
                is_wet_flags: if wall { STATIC_FLAG_LIGHT_WALL | tiledata_height << STATIC_LIGHT_HEIGHT_SHIFT } else { 0 },
                client_shadow_height: cases.pick(&[0.0, client_shadow_height]),
                client_grunge_anchor: anchor.to_array(),
                ..bytemuck::Zeroable::zeroed()
            }
        }).collect()
    }

    /// The follow camera's views in both lenses, and the free camera turned every way.
    fn views(cases: &mut Cases) -> Vec<View> {
        let mut views = vec![View::isometric(true), View::isometric(false)];
        views.extend((0..VIEWS).map(|_| {
            let rotation = Quat::from_euler(EulerRot::YXZ, cases.range((-PI, PI)), cases.range((-FRAC_PI_2, FRAC_PI_2)),
                cases.range((-ROLL, ROLL)));
            View::from_rotation(rotation, cases.chance(CAMERA_QUAD_SHARE))
        }));
        views
    }

    /// The world `vertices` lie in the batch frame's box `bounds`.
    fn assert_inside(vertices: [Vec3; 4], bounds: BatchBox, what: &str) {
        let frame = batch_frame();
        for vertex in vertices.map(|vertex| frame.transform_point3(vertex)) {
            assert!(vertex.cmpge(bounds.min - TOLERANCE).all() && vertex.cmple(bounds.max + TOLERANCE).all(),
                "{what}: {vertex} outside {bounds:?}");
        }
    }

    /// Every vertex each pass puts out for a batch lies in that pass's box, in any camera, under any sun and Length:
    /// the batch culled to its box draws all it drew. Each instance is checked against its batch's box and against
    /// its own, which its vertices reach: the batch's spans the map.
    #[test]
    fn a_batch_box_holds_every_vertex_its_passes_draw() {
        let mut cases = Cases(SEED);
        let instances = instances(&mut cases);
        let views = views(&mut cases);
        for batch in instances.chunks(INSTANCES / BATCHES) {
            let batch_bounds = StaticBatchBounds::of_sprites(batch, &[]);
            for instance in batch {
                let own_bounds = StaticBatchBounds::of_sprites(std::slice::from_ref(instance), &[]);
                for bounds in [batch_bounds, own_bounds] {
                    for view in &views {
                        assert_inside(shader_vertices(instance, Pass::Quads, view).unwrap(), bounds.quads, "quad");
                        if let Some(vertices) = shader_vertices(instance, Pass::ClientShadow, view) {
                            assert_inside(vertices, bounds.client_shadows, "client shadow");
                        }
                    }
                    for sun in SUNS {
                        for length in SHADOW_LENGTHS {
                            let pass = Pass::ProjectedShadow { sun, length };
                            if let Some(vertices) = shader_vertices(instance, pass, &views[0]) {
                                assert_inside(vertices, bounds.projected_shadows(length), "projected shadow");
                            }
                        }
                    }
                }
            }
        }
    }

    /// The boxes of a batch hold every frame an animated static of it plays, in every pass, and the static as it is;
    /// the frames another item plays do not widen it.
    #[test]
    fn a_batch_box_holds_every_frame_of_its_animated_statics() {
        use super::super::item_frames::{AnimatedItemFrame, FrameClock, ItemFrame, item_record_bits};
        use crate::render::assets::art::ArtPageKey;
        const RECORDS: [u32; 2] = [3, 8];
        let mut cases = Cases(SEED);
        let views = views(&mut cases);
        let instances = instances(&mut cases);
        // Each instance plays the cards of the two after it.
        for played in instances.windows(3).step_by(INSTANCES / BATCHES) {
            let shown = |card: &SpriteInstance| AnimatedItemFrame { page: ArtPageKey::Classic(0),
                shown: ItemFrame { local_min: card.local_min, local_max: card.local_max,
                    ..bytemuck::Zeroable::zeroed() } };
            let item = |record, frames| Arc::new(AnimatedItem { record, frames,
                clock: FrameClock::Enhanced { interval: 1.0 } });
            let far = SpriteInstance { local_max: [CARD_HALF_WIDTH * 10.0; 2], ..played[0] };
            let frames = played[1..].iter().map(shown).collect();
            let items = [item(RECORDS[0], frames), item(RECORDS[1], vec![shown(&far)])];
            let instance = SpriteInstance { layer: 1 | item_record_bits(RECORDS[0]), ..played[0] };
            let bounds = StaticBatchBounds::of_sprites(&[instance], &items);
            let mut union = StaticBatchBounds::default();
            for card in played {
                let frame = SpriteInstance { local_min: card.local_min, local_max: card.local_max, ..instance };
                union = union.union(&StaticBatchBounds::of_sprites(&[frame], &[]));
                for view in &views {
                    assert_inside(shader_vertices(&frame, Pass::Quads, view).unwrap(), bounds.quads, "quad");
                    if let Some(vertices) = shader_vertices(&frame, Pass::ClientShadow, view) {
                        assert_inside(vertices, bounds.client_shadows, "client shadow");
                    }
                }
                let (sun, length) = (SUNS[0], SHADOW_LENGTHS[1]);
                if let Some(vertices) = shader_vertices(&frame, Pass::ProjectedShadow { sun, length }, &views[0]) {
                    assert_inside(vertices, bounds.projected_shadows(length), "projected shadow");
                }
            }
            assert_eq!(bounds, union);
        }
    }

    /// A batch of no caster has no shadow box, and so no shadow entity; nor has the overview's radar dots.
    #[test]
    fn a_batch_without_casters_has_no_shadow_box() {
        let bits = SpriteInstanceBits { flat_quad: FLAT_QUAD_BILLBOARD,
            depth_class: StaticDepthClass::Regular.encoded(), ..default() };
        let dot = SpriteInstance { local_max: [1.0, 1.0], packed: bits.pack(), ..bytemuck::Zeroable::zeroed() };
        let surface = SpriteInstanceBits { flat_quad: FLAT_QUAD_EC_SURFACE, ..bits };
        let bounds = StaticBatchBounds::of_sprites(&[dot, SpriteInstance { packed: surface.pack(), ..dot }], &[]);
        assert!(!bounds.quads.is_empty());
        assert!(bounds.projected_shadows(SHADOW_LENGTHS[1]).aabb().is_none());
        assert!(bounds.client_shadows.aabb().is_none());
        assert!(StaticBatchBounds::of_sprites(&[], &[]).quads.aabb().is_none());
    }

    /// The ground quads lie flat over their cell at their height: in the batch frame, the cell's diamond.
    #[test]
    fn a_ground_batch_box_holds_its_cells() {
        let ground = GroundTileInstance { world_x: 100.0, world_z: 200.0, world_y: -3.0, local_min: [0.0, 0.0],
            local_max: [1.0, 1.0], ..bytemuck::Zeroable::zeroed() };
        let bounds = StaticBatchBounds::of_ground(&[ground, GroundTileInstance { world_y: 2.0, ..ground }]);
        let frame = batch_frame();
        let (near, far) = (frame.transform_point3(Vec3::new(100.0, -3.0, 200.0)),
            frame.transform_point3(Vec3::new(101.0, 2.0, 201.0)));
        let (left, right) = (frame.transform_point3(Vec3::new(100.0, 0.0, 201.0)),
            frame.transform_point3(Vec3::new(101.0, 0.0, 200.0)));
        assert_eq!(bounds.quads.min, Vec3::new(near.x, near.y, left.z.min(right.z)));
        assert_eq!(bounds.quads.max, Vec3::new(far.x, far.y, left.z.max(right.z)));
        assert!((bounds.quads.max - bounds.quads.min - Vec3::new(SQRT_2, 5.0, SQRT_2)).abs().max_element() < TOLERANCE);
        assert!(bounds.client_shadows.is_empty() && bounds.projected_shadow_ground.is_empty());
    }

    /// The batch frame runs its x across the rows, its z along them.
    #[test]
    fn the_batch_frame_runs_across_the_rows() {
        let frame = batch_frame();
        let along = frame.transform_vector3(Vec3::new(1.0, 0.0, -1.0));
        let across = frame.transform_vector3(Vec3::new(1.0, 0.0, 1.0));
        assert!(along.x.abs() < TOLERANCE && (along.z.abs() - SQRT_2).abs() < TOLERANCE, "{along}");
        assert!(across.z.abs() < TOLERANCE && (across.x - SQRT_2).abs() < TOLERANCE, "{across}");
    }

    /// The turned batches' mesh centre stays where the unturned ones' was, to the bit, on both of Bevy's paths to the
    /// transparent sort (`get_mesh_instance_world_from_local`): the CPU's mesh transforms and the GPU's input uniform.
    #[test]
    fn the_batch_transform_keeps_the_batch_mesh_centre() {
        use bevy::math::{Affine3, Affine3Ext};
        let world_from_local = Affine3::from(GlobalTransform::from(static_batch_transform()).affine());
        assert_eq!(world_from_local.transform_point3(ART_BATCH_MESH_CENTRE), ART_BATCH_MESH_CENTRE);
        let input = Affine3::from_transpose(world_from_local.to_transpose());
        assert_eq!(input.transform_point3(ART_BATCH_MESH_CENTRE), ART_BATCH_MESH_CENTRE);
    }

    /// A chunk's bands take whole rows, at most `STATIC_BATCH_BAND_ROWS` of them, in the instances' order; a chunk of
    /// 32 cells a side is one band.
    #[test]
    fn the_bands_take_runs_of_rows() {
        const CHUNK_CELLS: u32 = 32;
        const SUPER_CHUNK_CELLS: u32 = 1024;
        let rows_of = |cells: u32| -> Vec<f32> {
            let mut rows: Vec<f32> = (0..cells).flat_map(|x| (0..cells).map(move |y| (x + y) as f32)).collect();
            rows.sort_by(f32::total_cmp);
            rows
        };
        let chunk = rows_of(CHUNK_CELLS);
        assert_eq!(band_ranges(&chunk, |row| *row), [0..chunk.len()]);
        let super_chunk = rows_of(SUPER_CHUNK_CELLS);
        let ranges = band_ranges(&super_chunk, |row| *row);
        assert_eq!(ranges.len(), (2 * SUPER_CHUNK_CELLS - 1).div_ceil(STATIC_BATCH_BAND_ROWS as u32) as usize);
        assert_eq!(ranges.first().unwrap().start, 0);
        assert_eq!(ranges.last().unwrap().end, super_chunk.len());
        for (range, next) in ranges.iter().zip(&ranges[1..]) {
            assert_eq!(range.end, next.start);
            let rows = &super_chunk[range.clone()];
            assert!(rows.last().unwrap() - rows.first().unwrap() < STATIC_BATCH_BAND_ROWS);
            assert!(super_chunk[next.start] > *rows.last().unwrap(), "a row split between bands");
        }
        assert!(band_ranges::<f32>(&[], |row| *row).is_empty());
    }
}
