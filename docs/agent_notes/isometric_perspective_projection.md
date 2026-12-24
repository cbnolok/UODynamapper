# Perspective lens and baked isometric art

How the perspective camera is set up so that art painted for the isometric view still fits together. It orbits in the
isometric direction, stretches the picture in the lens, and stands at the distance that matches the orthographic view.
It does not make 2D sprites right from other angles.

## Pitch and lens

The orbit keeps the isometric direction (`Vec3::ONE`), and the vertical stretch belongs to the projection
(`render/view/camera/perspective.rs`), as in the orthographic camera. Multiplying the orbit's Y by the stretch instead
changes the pitch from 35.26 to 51.69 degrees: the ground anchors spread apart under the upright sprites and thatched
roofs show striped gaps (map 0, `(2518,561)`). Changing the sprites' draw priority does not cure that.

- The lens coefficient is `sqrt(3)` for both cameras (`ORTHO_WIDTH_SCALE_FACTOR`, `render/view/camera.rs`). Older texts
  give 1.79, an empirical value; see [static height calibration](static_height_calibration.md).
- Terrain and art share the lens. There is no scale for sprites alone.
- Off-centre subviews scale the lens coefficient, never the crop's centre offset.
- Test for perspective with `Projection::is_perspective()`: the projection is a custom one.

How depth ties work under perspective is in [the draw order rule](../dev_wiki/rendering/DEPTH_SCALE_AND_KR_CLIENT.md#the-rule).

## Orbit distance

`perspective::orbit_distance` derives the distance from the window's height, so that a world unit at the focus covers as
many pixels as in the orthographic view at the same zoom. A fixed distance cannot do this, because a fixed field of view
shows a fixed world height: the former 114 units matched only a window about 892 pixels high, and at 2880x1692 the tiles
came out about 1.9 times too large, as if the zoom were stuck. Measured against the orthographic view on flat land, the
scale is 0.99 at zooms 0.6, 1.0 and 1.6.

The free camera has no focus to orbit. Zooming moves it along its own backward vector by the change in orbit distance,
from the clamped zoom, so pushing past a limit does not move it.

## Flat Classic ground and the static cache

Flat Classic diamonds lie on the ground only when all four map corners are resident and at the static's Z, so a cached
static chunk depends on the land under it. A chunk built before its land arrived once kept the wrong shape for good.
The tile atlas now logs which cells each revision changed (`TileAtlas::changed_cells_after`), and only the chunks that
read those cells are rebuilt (`StaticChunkRenderCache::invalidate_changed_land`, counted in
`status.art.land_invalidated_chunks`).
