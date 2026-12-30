//! The effects of the statics in view: the chunks are built with where they play (`EffectAnchor`), and here their
//! simulations are stepped, flattened and laid out as the frame to draw (`EffectFrame`). All copies of an effect that
//! show the same simulation share its triangles.

use std::collections::HashMap;

use bevy::math::DVec3;
use bevy::prelude::*;
use effect_player::clock::EffectClock;
use effect_player::flatten::{EffectBox, FlatSpan};
use effect_player::variant::seed_of_cell;
use serde::Serialize;

use super::frame::{EffectCopy, EffectDraw, EffectFrame};
use super::load::{EffectAssets, EffectAssetsState, effects_wanted};
use crate::content::MapPlanesRes;
use crate::prelude::*;
use crate::render::scene::SceneStateData;
use crate::render::statics::static_chunk_cache::StaticChunkRenderCache;
use crate::render::statics::static_placement::{PRIORITY_Z_STEPS_PER_ROW, STATIC_BILLBOARD_RIGHT_XZ};
use crate::render::statics::static_source::StaticArtSourceState;
use crate::render::terrain::mesh_material::cave_lift_z;
use crate::render::view::camera::PlayerCamera;
use crate::world::maps::map_z_band;

/// How far outside the view, in pixels, an effect is still drawn: a frame can reach past the box measured before it.
const EFFECT_CULL_MARGIN_PX: f32 = 4.0;
/// From the corner of a cell, where the client places its effects, along the line of sight of the camera that follows
/// the player, to the plane in which upright art stands there. That camera shows the effect at the same pixels in it,
/// and a turned or a perspective one shows it on its item.
const CELL_TO_UPRIGHT_PLANE: Vec3 = Vec3::ONE;

/// A static that plays an effect (`EffectItems::draws`), where it stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct EffectAnchor {
    pub graphic: u16,
    pub hue: u16,
    /// Its cell, the world x and z of the effect.
    pub cell: [u16; 2],
    /// The world height of its base.
    pub base_world_y: f32,
    /// The x and z that Enhanced upright art there is ordered at.
    pub depth_anchor: [f32; 2],
    /// Its priority z and the world height of the ground there (`effect_place` in render/statics/statics_collect.rs).
    pub priority_z: f32,
    pub ground_world_y: f32,
    /// `static_batches::cave_instance_flags`.
    pub cave_flags: u32,
}

/// What the effects did in the last frame, for the control channel.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub(crate) struct EffectCounts {
    /// The effects are wanted, and still loading: the items are drawn as sprites until they are there.
    pub loading: bool,
    /// Whether time passes for them (`world_rendering.animate_static_items`).
    pub playing: bool,
    /// The statics that play one, in the chunks in view.
    pub anchors: usize,
    /// The variants and the simulations of these that were in the view.
    pub variants: usize,
    pub simulations: usize,
    /// The parts drawn, the draws they took and the triangles these share.
    pub copies: usize,
    pub draws: usize,
    pub triangles: usize,
}

/// A part of an effect whose place is in the view.
struct CopyInView {
    /// In `EffectAssets::variants`.
    variant: usize,
    seed: u32,
    /// The world position of the part's anchor.
    position: Vec3,
    anchor: EffectAnchor,
    /// How near the draw order has it; the larger, the nearer.
    nearness: f64,
}

/// The camera, as far as the effects need it on the CPU.
pub(super) struct EffectView {
    pub clip_from_world: Mat4,
    /// From the scene towards the camera.
    pub backward: DVec3,
    /// The part of the frame it draws, in pixels.
    pub viewport: Rect,
}

impl EffectView {
    fn new(camera: &Camera, transform: &Transform) -> Option<Self> {
        Some(Self {
            clip_from_world: camera.clip_from_view() * transform.to_matrix().inverse(),
            backward: transform.back().as_dvec3(),
            viewport: camera.physical_viewport_rect()?.as_rect(),
        })
    }

    /// The pixels in the view that the box `bounds` around `position` lies on, with the margin; `None` out of view.
    fn pixels(&self, position: Vec3, bounds: EffectBox) -> Option<Rect> {
        let mut covered = Rect::EMPTY;
        let mut corners_behind = 0;
        for x in [bounds.min[0], bounds.max[0]] {
            for y in [bounds.min[1], bounds.max[1]] {
                let clip = self.clip_from_world * (position + upright_offset(Vec2::new(x, y))).extend(1.0);
                if clip.w <= 0.0 {
                    corners_behind += 1;
                    continue;
                }
                let from_top_left = (clip.xy() / clip.w * Vec2::new(0.5, -0.5) + 0.5) * self.viewport.size();
                covered = covered.union_point(self.viewport.min + from_top_left);
            }
        }
        let covered = match corners_behind {
            0 => covered.inflate(EFFECT_CULL_MARGIN_PX),
            4 => return None,
            // It passes the perspective camera, somewhere over the view.
            _ => self.viewport,
        };
        Some(covered.intersect(self.viewport)).filter(|seen| !seen.is_empty())
    }

    /// How near the draw order has art ordered at `depth_anchor` with `priority_z` (art/depth.wesl
    /// `logical_view_z`).
    fn nearness(&self, depth_anchor: [f32; 2], priority_z: f32) -> f64 {
        let [x, z] = depth_anchor.map(f64::from);
        self.backward.dot(DVec3::new(x, f64::from(priority_z) / PRIORITY_Z_STEPS_PER_ROW, z))
    }
}

/// `offset`, right along the plane of upright art and up, in the world.
fn upright_offset(offset: Vec2) -> Vec3 {
    let right = STATIC_BILLBOARD_RIGHT_XZ * offset.x;
    Vec3::new(right.x, offset.y, right.y)
}

/// Steps the simulations in view and lays out the frame. Runs once the camera has its place and its projection.
pub(super) fn sys_update_effects(
    time: Res<Time>,
    settings: Res<Settings>,
    source_state: Res<StaticArtSourceState>,
    statics: Res<StaticChunkRenderCache>,
    scene: Res<SceneStateData>,
    map_planes: Option<Res<MapPlanesRes>>,
    cameras: Query<(&Camera, &Transform), With<PlayerCamera>>,
    mut assets: ResMut<EffectAssetsState>,
    mut frame: ResMut<EffectFrame>,
    mut counts: ResMut<EffectCounts>,
    mut clock: Local<EffectClock>,
) {
    let playing = settings.world_rendering.animate_static_items;
    let loading = effects_wanted(&settings, &source_state)
        && source_state.effect_items_as_sprites()
        && !matches!(*assets, EffectAssetsState::Missing);
    *counts = EffectCounts { loading, playing, anchors: statics.effect_anchors.len(), ..default() };
    // The clock goes on while there is nothing to play, so that the first step after is as long as its frame.
    let steps: Vec<u32> = if playing { clock.tick(time.delta()).collect() } else { Vec::new() };
    let EffectAssetsState::Ready(assets) = &mut *assets else { return };
    let Some(view) = cameras.single().ok().and_then(|(camera, transform)| EffectView::new(camera, transform)) else {
        return;
    };
    let cave_lift_z = cave_lift_z(map_z_band(map_planes.as_deref(), scene.map_id));
    fill_frame(&mut frame, &mut counts, &statics.effect_anchors, assets, &view, &steps, cave_lift_z);
}

/// Fills the empty `frame` with the effects of the `anchors` that are in the `view`, `steps` later.
pub(super) fn fill_frame(
    frame: &mut EffectFrame,
    counts: &mut EffectCounts,
    anchors: &[EffectAnchor],
    assets: &mut EffectAssets,
    view: &EffectView,
    steps: &[u32],
    cave_lift_z: f32,
) {
    let EffectAssets { textures, items, variants } = assets;
    let mut copies = Vec::new();
    for anchor in anchors {
        let [x, z] = anchor.cell;
        for part in items.parts(anchor.graphic, anchor.hue) {
            let variant = &variants[part.variant];
            let corner = Vec3::new(x.into(), anchor.base_world_y, z.into());
            let position = corner + CELL_TO_UPRIGHT_PLANE + upright_offset(part.offset);
            if variant.reach().is_none_or(|reach| view.pixels(position, reach).is_none()) {
                continue;
            }
            let seed = seed_of_cell(x, z, variant.seed_count());
            let nearness = view.nearness(anchor.depth_anchor, anchor.priority_z);
            copies.push(CopyInView { variant: part.variant, seed, position, anchor: *anchor, nearness });
        }
    }

    // What the copies show: each simulation stepped with its variant, and flattened once.
    let mut spans: HashMap<(usize, u32), Option<FlatSpan>> = HashMap::new();
    let mut stepped = vec![false; variants.len()];
    for copy in &copies {
        if !std::mem::replace(&mut stepped[copy.variant], true) {
            steps.iter().for_each(|&step_ms| variants[copy.variant].step(step_ms));
            counts.variants += 1;
        }
        spans.entry((copy.variant, copy.seed))
            .or_insert_with(|| variants[copy.variant].flatten(copy.seed, textures, &mut frame.flat));
    }
    counts.simulations = spans.len();

    let mut drawn: Vec<(&CopyInView, &FlatSpan)> = copies.iter()
        .filter_map(|copy| Some((copy, spans[&(copy.variant, copy.seed)].as_ref()?)))
        .collect();
    // The farthest first. The effects of a row have no order of their own: by the cell it is always the same one. The
    // items of a cell whose slope they lie on go upwards, and the parts of one effect by their depth, as the client
    // sorts them.
    drawn.sort_by(|(a, a_span), (b, b_span)| a.nearness.total_cmp(&b.nearness)
        .then_with(|| a.anchor.cell.cmp(&b.anchor.cell))
        .then_with(|| a.anchor.base_world_y.total_cmp(&b.anchor.base_world_y))
        .then_with(|| b_span.depth.total_cmp(&a_span.depth)));

    let mut area = Rect::EMPTY;
    let mut last = None;
    for (copy, span) in drawn {
        let Some(pixels) = view.pixels(copy.position, span.bounds) else { continue };
        area = area.union(pixels);
        let index = frame.copies.len() as u32;
        let anchor = &copy.anchor;
        let drawn_copy = EffectCopy {
            anchor: copy.position.to_array(),
            flags: anchor.cave_flags,
            place: [anchor.depth_anchor[0], anchor.depth_anchor[1], anchor.priority_z, anchor.ground_world_y],
            ceiling: [0.0; 2],
            cave_lift_z,
        };
        frame.copies.push(drawn_copy);
        let runs = &frame.flat.runs[span.runs.clone()];
        // Neighbours in the order with the same triangles and blending are one draw. Those of several runs would mix:
        // every copy's first run would come before the second run of any.
        if let [run] = runs
            && last == Some(&span.runs)
            && let Some(draw) = frame.draws.last_mut()
            && draw.blend == drawn_copy.blend(run.blend)
        {
            draw.copies.end = index + 1;
        } else {
            frame.draws.extend(runs.iter().map(|run| EffectDraw {
                blend: drawn_copy.blend(run.blend),
                indices: run.indices.clone(),
                copies: index..index + 1,
            }));
        }
        last = Some(&span.runs);
    }
    frame.area = (!frame.copies.is_empty())
        .then(|| Rect::from_corners(area.min.floor(), area.max.ceil()).as_urect());
    counts.copies = frame.copies.len();
    counts.draws = frame.draws.len();
    counts.triangles = frame.flat.indices.len() / 3;
}
