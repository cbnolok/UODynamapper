//! The placed mobile under the cursor. The pixels of the frames are not looked at, nor what stands before it.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use crate::render::effects::world::upright_offset;
use crate::render::mobiles::clips::MobileClips;
use crate::render::mobiles::draw::MobileShownLayers;
use crate::render::mobiles::mirror::PlacedMobile;
use crate::render::statics::static_placement::{StaticBillboardBounds, apply_cc_static_world_anchor_translation};
use crate::render::view::camera::PlayerCamera;
use crate::world::placed::PlacedId;

#[derive(SystemParam)]
pub(crate) struct PlacedMobilesInView<'w, 's> {
    clips: Res<'w, MobileClips>,
    mobiles: Query<'w, 's, (&'static PlacedMobile, &'static Transform, &'static MobileShownLayers)>,
    cameras: Query<'w, 's, (&'static Camera, &'static GlobalTransform), With<PlayerCamera>>,
}

impl PlacedMobilesInView<'_, '_> {
    /// The mobile whose card `pointer` is on, in the window; of several the nearest to the viewer.
    pub(crate) fn at(&self, pointer: Vec2) -> Option<PlacedId> {
        let (camera, camera_at) = self.cameras.single().ok()?;
        let is_under = |(_, at, layers): &(&PlacedMobile, &Transform, &MobileShownLayers)| {
            layers.cards(&self.clips)
                .filter_map(|card| card_in_window(at.translation, card, camera, camera_at))
                .any(|card| card.contains(pointer))
        };
        let backward = camera_at.back();
        let nearness = |at: &Transform| backward.dot(at.translation);
        let hovered = self.mobiles.iter().filter(is_under);
        Some(hovered.max_by(|(_, a, _), (_, b, _)| nearness(a).total_cmp(&nearness(b)))?.0.0)
    }
}

/// The part of the window that the `card` of a mobile at `position` takes; `None` when a corner is behind the camera.
fn card_in_window(
    position: Vec3,
    card: StaticBillboardBounds,
    camera: &Camera,
    camera_at: &GlobalTransform,
) -> Option<Rect> {
    let (x, z) = apply_cc_static_world_anchor_translation(position.x, position.z);
    let mut window = Rect::EMPTY;
    for right in [card.local_min_x, card.local_max_x] {
        for up in [card.local_min_y, card.local_max_y] {
            let corner = Vec3::new(x, position.y, z) + upright_offset(Vec2::new(right, up));
            window = window.union_point(camera.world_to_viewport(camera_at, corner).ok()?);
        }
    }
    Some(window)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use bevy::camera::{ComputedCameraValues, RenderTargetInfo, ScalingMode};

    use crate::render::mobiles::clips::{AnimSource, ClipKey};
    use crate::render::mobiles::placement::{FramePlacement, mobile_card_bounds};
    use crate::render::view::camera::{ORTHO_SIZE_FACTOR, ORTHO_WIDTH_SCALE_FACTOR};

    const WINDOW: UVec2 = UVec2::new(800, 600);
    const FOCUS: Vec3 = Vec3::new(100.0, 0.0, 200.0);
    const FRAME: FramePlacement = FramePlacement { width: 40.0, height: 60.0, anchor_x: 20.0, anchor_y: 50.0 };

    /// The game's camera at the usual zoom, on `FOCUS`.
    fn camera() -> (Camera, GlobalTransform) {
        let (width, height) =
            (WINDOW.as_vec2() / ORTHO_SIZE_FACTOR / Vec2::new(1.0, ORTHO_WIDTH_SCALE_FACTOR)).into();
        let mut projection = OrthographicProjection::default_3d();
        projection.scaling_mode = ScalingMode::Fixed { width, height };
        let mut projection = Projection::Orthographic(projection);
        projection.update(WINDOW.x as f32, WINDOW.y as f32);
        let computed = ComputedCameraValues {
            clip_from_view: projection.get_clip_from_view(),
            target_info: Some(RenderTargetInfo { physical_size: WINDOW, scale_factor: 1.0 }),
            ..default()
        };
        let camera_at = Transform::from_translation(FOCUS + PlayerCamera::BASE_OFFSET_FROM_PLAYER)
            .looking_at(FOCUS, Vec3::Y);
        (Camera { computed, ..default() }, camera_at.into())
    }

    /// Shows the mobile `id` alone, and gives where it is in the window.
    pub(crate) fn show_mobile(world: &mut World, id: PlacedId) -> Vec2 {
        let key = ClipKey { source: AnimSource::Classic, body: 400, action: 0, direction: 0 };
        world.insert_resource(MobileClips::with_still(key, FRAME));
        world.spawn((PlacedMobile(id), Transform::from_translation(FOCUS), MobileShownLayers::of(key)));
        world.spawn((camera(), PlayerCamera));
        WINDOW.as_vec2() / 2.0
    }

    /// At the usual zoom a card is as large on the screen as its frame, and stands on its cell; one of a mirrored
    /// frame, whose x bounds come in reverse, as well.
    #[test]
    fn a_card_takes_the_pixels_of_its_frame() {
        let (camera, camera_at) = camera();
        for mirrored in [false, true] {
            let card = mobile_card_bounds(FRAME, mirrored, (0.0, 0.0), 1.0);
            let rect = card_in_window(FOCUS, card, &camera, &camera_at).unwrap();
            assert!((rect.size() - Vec2::new(40.0, 60.0)).abs().max_element() < 0.5, "{rect:?}");
            assert!((rect.center().x - WINDOW.x as f32 / 2.0).abs() < 0.5, "{rect:?}");
            assert!(rect.contains(WINDOW.as_vec2() / 2.0), "{rect:?}");
        }
    }
}
