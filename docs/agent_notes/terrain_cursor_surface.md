# Terrain cursor surface query

Which map cell and height the pointer is on, used by the position label, the cell inspector and click teleporting. The
query (`dynamapper/src/render/picking/terrain_cursor.rs`, resource `TerrainCursor`) meets the **drawn** terrain triangles, but
gives the cell's **original** signed map z. It knows land only; the object under the pointer is
[a separate GPU query](static_hover_geometry.md).

## The hit

`TerrainCursorHit` keeps two values apart:

- `world_position`: the point on the displayed surface, with the bank adjustments and the mesh's interpolation.
- `logical`: the owning cell's X/Y, its original signed z and the facet, with the source graphic beside it. Ownership uses
  `floor`, as the terrain fragment shader does, not the nearest vertex.

Click teleporting passes `logical` to `world::teleport::teleport_player`. Never derive a logical z from the drawn relief: the
lava slope cell (5747,2925) on map 0 has z 40 and is drawn at about 3.49 world units. Outside the map, on back faces and over
unloaded land there is no hit, not a clamped cell or a zero height.

## Geometry

- Only land chunks with an assigned mesh, visible in the current view and on the player's facet, take part.
  `LandMeshHandles::grid` reads the mesh **actually assigned**, not the one the zoom predicts: a scale handoff keeps the
  previous scale's chunks for some frames, and wide meshes have another sample spacing. A test compares its dimensions with
  the meshes of `setup_land_mesh`.
- Triangles use the mesh's NW-SE diagonal. Heights come from the CPU metadata atlas with the shaders' z scale, and the bank
  vertices from `bank_vertex`, a CPU copy of `land/liquid_bank.wesl`. The Vulkan liquid-sampling test compares six bank
  positions with the shader: **change both together**.
- The ray goes through the physical pixel's centre, as static picking does, and respects inset viewports and scale factors.
  The nearest front face wins, within the camera's clipping. Ray differences are taken locally in f64, because at facet
  coordinates f32 cancels.

## When there is no hit

- The query needs settled metadata: no pending atlas writes or uploads, and the submitted revision equal to the content's. A
  triangle with a missing vertex is left out. So no hit can mean "still streaming"; `status.terrain` tells the two apart.
- The hit is cached until the pointer, view, viewport, map, content, land package, readiness or admitted meshes change.
- `status.terrain_cursor` shows the pointer and the hit. During camera motion it lags by the normal view-update latency.

It is an editing and inspection query, not a walking surface: a bridge sprite does not become terrain. MSAA edge samples can
straddle two surfaces; land uses the pixel centre, while the static picker resolves sample coverage.
