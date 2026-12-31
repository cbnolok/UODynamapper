//! The effects of the statics in view, from their anchors to the draws.

use bevy::prelude::*;
use effect_player::flatten::{EffectBlend, EffectVertex, FlatFrame};
use effect_player::test_package::{TestPackage, ids, open};
use effect_player::textures::TextureLayers;
use effect_player::variant::seed_of_cell;

use super::frame::EffectFrame;
use super::items::load_items;
use super::load::PlacedEffects;
use super::tests::{TEST_FOCUS, TEST_WINDOW, TEST_ZOOMS, TestCamera, test_cameras};
use super::world::{EffectAnchor, EffectCounts, EffectView, fill_frame};
use crate::render::statics::static_batches::STATIC_FLAG_CAVE_OUTSIDE;
use crate::render::statics::static_placement::{STATIC_BILLBOARD_RIGHT_XZ, apply_static_world_anchor_translation};
use crate::render::view::camera::PlayerCamera;

const SPARKS: u16 = ids::TILE as u16;
const STEP_MS: u32 = 16;

/// An item with sparks on the cell `x`, `y`.
fn sparks_at(x: u16, y: u16, priority_z: f32) -> EffectAnchor {
    let depth_anchor = [f32::from(x), f32::from(y)];
    EffectAnchor { graphic: SPARKS, hue: 0, cell: [x, y], base_world_y: TEST_FOCUS.y, depth_anchor, priority_z,
        ground_world_y: TEST_FOCUS.y, cave_flags: 0 }
}

pub(super) fn view_of(camera: &TestCamera) -> EffectView {
    EffectView {
        clip_from_world: camera.clip_from_view * camera.world_from_view.inverse(),
        backward: camera.world_from_view.z_axis.truncate().normalize().as_dvec3(),
        viewport: Rect::from_corners(Vec2::ZERO, TEST_WINDOW),
    }
}

/// The effects of the items of a package, and its textures.
struct TestAssets {
    placed: PlacedEffects,
    textures: TextureLayers,
}

fn test_assets() -> TestAssets {
    assets_of(TestPackage::standard())
}

fn assets_of(package: TestPackage) -> TestAssets {
    let (package, _) = open(package);
    let (items, variants) = load_items(&package);
    let placed = PlacedEffects { items: items.into(), variants };
    TestAssets { placed, textures: TextureLayers::load(&package).unwrap().0 }
}

fn drawn(anchors: &[EffectAnchor], assets: &mut TestAssets, view: &EffectView) -> (EffectFrame, EffectCounts) {
    drawn_after(&[STEP_MS], anchors, assets, view)
}

fn drawn_after(
    steps: &[u32],
    anchors: &[EffectAnchor],
    assets: &mut TestAssets,
    view: &EffectView,
) -> (EffectFrame, EffectCounts) {
    let (mut frame, mut counts) = default();
    fill_frame(&mut frame, &mut counts, anchors, Vec::new(), &assets.textures, &mut assets.placed, view, steps, 0.0);
    (frame, counts)
}

/// Items on cells that show the simulation `seed` of the sparks: those of a row, from the cell `from` on.
fn sparks_of(seed: u32, assets: &TestAssets, from: [u16; 2]) -> impl Iterator<Item = EffectAnchor> + use<> {
    let seeds = assets.placed.variants[0].seed_count();
    (0..=from[0]).map(move |step| (from[0] - step, from[1] + step))
        .filter(move |&(x, y)| seed_of_cell(x, y, seeds) == seed).map(|(x, y)| sparks_at(x, y, 0.0))
}

/// The farther row comes first whatever stands on it, then the lower of a row, in both cameras; the items of a cell
/// that lie on its slope go upwards; and an effect out of the view is not drawn.
#[test]
fn the_effects_in_view_are_drawn_from_the_farthest_on() {
    const TOP_Z: f32 = 127.0;
    let mut assets = test_assets();
    let [x, y] = [TEST_FOCUS.x as u16, TEST_FOCUS.z as u16];
    let foot = sparks_at(x, y, -TOP_Z);
    let crest = EffectAnchor { base_world_y: foot.base_world_y + 1.0, ..foot };
    let order = [sparks_at(x, y - 1, TOP_Z), foot, crest, sparks_at(x - 1, y + 1, 0.0), sparks_at(x + 1, y, -TOP_Z)];
    let out_of_view = sparks_at(x, y + (TEST_WINDOW.y * TEST_ZOOMS[TEST_ZOOMS.len() - 1]) as u16, 0.0);
    for camera in test_cameras() {
        let view = view_of(&camera);
        let shuffled = [out_of_view, order[2], order[4], order[0], order[3], order[1]];
        let (frame, counts) = drawn(&shuffled, &mut assets, &view);
        let height = |anchor: f32| (anchor - frame.copies[0].anchor[1]).round();
        let places: Vec<_> = frame.copies.iter()
            .map(|copy| [copy.place[0], copy.place[1], copy.place[2], height(copy.anchor[1])]).collect();
        let expected = order.map(|anchor| [anchor.depth_anchor[0], anchor.depth_anchor[1], anchor.priority_z,
            anchor.base_world_y - order[0].base_world_y]);
        assert_eq!(places, expected, "{}", camera.name);
        assert_eq!((counts.variants, counts.copies), (1, order.len()), "{}", camera.name);
        let area = frame.area.expect("something is drawn").as_rect();
        for copy in &frame.copies {
            let at = view.clip_from_world.project_point3(copy.anchor.into()).xy();
            let pixel = (at * Vec2::new(0.5, -0.5) + 0.5) * TEST_WINDOW;
            assert!(area.contains(pixel), "{}: {area:?} without {pixel}", camera.name);
        }
    }
}

/// The corner of its cell and an effect's anchor are one pixel to the camera that follows the player, and the anchor
/// lies in the plane of the upright art there, so that no camera shows the effect beside its item.
#[test]
fn an_effect_stands_in_the_plane_of_its_items_art() {
    let mut assets = test_assets();
    let [x, y] = [TEST_FOCUS.x as u16, TEST_FOCUS.z as u16];
    let (frame, _) = drawn(&[sparks_at(x, y, 0.0)], &mut assets, &view_of(&test_cameras()[1]));
    let anchor = Vec3::from(frame.copies[0].anchor);
    let from_corner = anchor - Vec3::new(x.into(), TEST_FOCUS.y, y.into());
    assert_eq!(from_corner.cross(PlayerCamera::BASE_OFFSET_FROM_PLAYER), Vec3::ZERO);
    let (art_x, art_z) = apply_static_world_anchor_translation(x.into(), y.into());
    let from_art = anchor.xz() - Vec2::new(art_x, art_z);
    assert_eq!(from_art.perp_dot(STATIC_BILLBOARD_RIGHT_XZ), 0.0);
}

/// Copies of one simulation share its triangles, and one draw where nothing else comes between them.
#[test]
fn copies_of_one_simulation_share_its_triangles() {
    let mut assets = test_assets();
    let camera = &test_cameras()[1];
    let focus = [TEST_FOCUS.x as u16, TEST_FOCUS.z as u16];
    let alike: Vec<_> = sparks_of(0, &assets, focus).take(2).collect();
    let (frame, counts) = drawn(&alike, &mut assets, &view_of(camera));
    assert_eq!((counts.simulations, counts.copies, counts.draws), (1, 2, 1));
    assert_eq!((frame.draws[0].copies.clone(), frame.flat.runs.len()), (0..2, 1));
    // One of another simulation, of a priority z between theirs.
    let between = EffectAnchor { priority_z: 1.0, ..sparks_of(1, &assets, focus).next().unwrap() };
    let above = EffectAnchor { priority_z: 2.0, ..alike[1] };
    let (_, counts) = drawn(&[alike[0], between, above], &mut assets, &view_of(camera));
    assert_eq!((counts.simulations, counts.copies, counts.draws), (2, 3, 3));
}

/// Time passes for a simulation once a frame, however many copies in view show it, and not at all while none does.
#[test]
fn a_simulation_moves_only_while_it_is_seen() {
    const UNSEEN_FRAMES: usize = 3;
    let (mut assets, mut by_hand) = (test_assets(), test_assets());
    let view = view_of(&test_cameras()[1]);
    let focus = [TEST_FOCUS.x as u16, TEST_FOCUS.z as u16];
    let copies: Vec<_> = sparks_of(0, &assets, focus).take(2).collect();
    let another = sparks_of(1, &assets, focus).next().unwrap();
    let far_off = sparks_of(0, &assets, [focus[0], 0]).next().unwrap();

    let mut vertices_by_hand = |steps: &[u32]| -> Vec<EffectVertex> {
        let (variant, mut flat) = (&mut by_hand.placed.variants[0], FlatFrame::default());
        steps.iter().for_each(|&step_ms| variant.step(0, step_ms));
        variant.flatten(0, &by_hand.textures, &mut flat).expect("it draws something");
        flat.vertices
    };
    let (still, moved) = (vertices_by_hand(&[]), vertices_by_hand(&[STEP_MS]));
    assert!(still != moved);
    let (frame, counts) = drawn(&copies, &mut assets, &view);
    assert_eq!(counts.copies, copies.len());
    assert!(frame.flat.vertices == moved, "two copies in view, one step");

    for _ in 0..UNSEEN_FRAMES {
        let (_, counts) = drawn(&[another, far_off], &mut assets, &view);
        assert_eq!((counts.simulations, counts.copies), (1, 1));
    }
    let (frame, _) = drawn_after(&[], &copies, &mut assets, &view);
    assert!(frame.flat.vertices == moved, "one step in view, none out of it");
}

/// Light that is screened covers the ground outside the player's cave, so a copy there does not join the draw of one in
/// the cave.
#[test]
fn screened_light_covers_the_ground_outside_the_cave() {
    let mut assets = assets_of(TestPackage { screened_spark: true, ..TestPackage::standard() });
    let camera = &test_cameras()[1];
    let [x, y] = [TEST_FOCUS.x as u16, TEST_FOCUS.z as u16];
    let sparks = |priority_z, cave_flags| EffectAnchor { cave_flags, ..sparks_at(x, y, priority_z) };
    let (inside, outside) = (0, STATIC_FLAG_CAVE_OUTSIDE);
    let anchors = [sparks(0.0, inside), sparks(1.0, inside), sparks(2.0, outside), sparks(3.0, outside)];
    let (frame, _) = drawn(&anchors, &mut assets, &view_of(camera));
    let draws: Vec<_> = frame.draws.iter().map(|draw| (draw.blend, draw.copies.clone())).collect();
    assert_eq!(draws, [(EffectBlend::Screen, 0..2), (EffectBlend::Over, 2..4)]);
}

/// No static plays anything: the frame stays empty.
#[test]
fn without_an_anchor_in_view_nothing_is_done() {
    let mut assets = test_assets();
    let camera = &test_cameras()[1];
    let far_off = sparks_at(0, 0, 0.0);
    for anchors in [&[][..], &[far_off]] {
        let (frame, counts) = drawn(anchors, &mut assets, &view_of(camera));
        assert!(frame.copies.is_empty() && frame.draws.is_empty() && frame.area.is_none());
        assert_eq!(counts, EffectCounts::default());
    }
}
