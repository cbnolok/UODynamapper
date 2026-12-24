# Hidden pixel and hidden data work

How the renderer avoids shading pixels that end up hidden and drawing tiles that are never seen. A study of 2026-11-29
found seven options. Today 1, 2, 4 and the first half of 3 are in the code; the rest was turned down, for the reasons
below. The numbers are fixed: the code and other notes cite them.

Frames are at 1900x1000, orthographic, on a Radeon 880M, and compare with the build before each change.

| # | Option | State | Frame time |
|---|---|---|---|
| 1 | opaque statics before the land, the land tested early | in, 2026-12-04 | zoom 1: Enhanced 0.3-3.6 ms less (6-26 %), KR-like 0.1-3.6 (1-17 %), UOD-Painterly 0.4-7.9 (4-25 %); far zoom unchanged |
| 2 | no shadow batches when nothing casts a shadow | in, 2026-12-03 | far zoom: Classic 16.7 ms less (26 %), Enhanced 7.1 (9 %) |
| 3 | the art's depth from the vertex, tested early | in, 2026-12-17 | [gpu_frame_profile.md](gpu_frame_profile.md#the-arts-early-depth-test) |
| 3 | and a strict transparent test | parked by the user, 2026-12-06 | KR-like 0.5-2.5 ms less, Enhanced 0.1-0.4 |
| 4 | static batches culled against the view | in, 2026-12-03 | far zoom: Classic 30 ms less (46 %), the others 16-17 (19-20 %) |
| 5 | a smaller streaming pad | no | none |
| 6 | opaque statics front to back | no | 0.5 ms less in KR-like's city, elsewhere noise |
| 7 | an early discard at the top of the land shader | no | 0.3-0.6 ms more everywhere but in a black cave |

## 1. Opaque statics before the land

The opaque statics draw in the opaque phase, the land after them in the alpha-mask phase. The land's vertex stage writes
in its clip z a depth that no fragment around the vertex is nearer than (`land_depth_bound_view_z`, `land/main.wesl`),
and the fragment entry declares `@early_depth_test(less_equal)`. The GPU then rejects land behind the statics before
shading it. Before, 28 to 64 % of the land's fragments at zoom 1 were shaded and then hidden.

- **Only the land's own pipeline tests `Greater`.** The cave mouth's veil and its backdrop keep `GreaterEqual`, or the
  cave mouth breaks.
- **The bound at zoom under 4** is the nearest of the four cells around the vertex. Where a vertex of the triangles
  around it lies on reviewed liquid it is the nearest of 16, because a liquid bank moves such a vertex by up to a
  quarter cell. The cave's lift is added. Taking the 16 cells everywhere is simpler, but gains only a quarter to three
  quarters as much.
- **The coarse meshes (zoom 4 and up)** use the near plane as their bound, so their land is shaded as before. A coarse
  triangle covers up to 66x66 cells, and a bound over that span rejected almost nothing.
- **The margin,** `LAND_DEPTH_BOUND_VIEW_Z_MARGIN` (1/32 view z), covers the rounding between the two stages.
- **Why it holds in both cameras:** each vertex's bound covers every fragment of every triangle around it, so any blend
  of a triangle's three bounds covers its fragments too. A bound from each vertex's own place would be tighter, but
  holds in the orthographic camera only.

## 2. No shadow batches when nothing casts a shadow

Classic and Enhanced cast no projected and no client shadows, yet every static had a shadow entity whose vertices were
shaded for nothing: 16.6 ms a frame in Classic at the overview zoom. `static_shadow_batches_draw` (`statics_draw.rs`)
now decides from the live settings whether those entities exist.

## 3. Art depth from the vertex and a strict transparent test

### 3. The depth, implemented

The gain and the four things that keep the picture are in
[gpu_frame_profile.md](gpu_frame_profile.md#the-arts-early-depth-test). Three traps in `art/depth.wesl`:

- **Never put a vertex exactly on the near plane.** With one corner in front of the plane, the plane's line through the
  triangle then runs along its other corners and the whole triangle vanishes. `NEAREST_DEPTH_BOUND_SLOPE` slopes the
  bound away by a thousandth of the vertex's distance.
- **A wall's cap moved back a row is farther only in the isometric view.** In a view turned by a free camera it can come
  nearer (from 37 degrees for a wall 20 z high), so those walls take the near plane as their bound
  (`wall_cap_may_come_nearer`).
- **Mobiles have no early test:** their fragments move both nearer and farther.

### The strict test, parked

With `Greater` in the transparent pass the GPU would also reject a card's own opaque texels. Two cards of the same row,
priority and tie level then lose the soft edge of EC foliage where they overlap: up to 893 pixels a capture, by up to
121 levels. That is inherent to the test, and the user parked it (2026-12-06). The code is commit 5e118298 on the local
branch `parked/hp-art-depth-from-vertex`. As prototyped it also hid the foam that lies flat on the land (the harness
fixture `sea-shore-foam-over-land`); there a lift of one float step cured it.

## 4. Static batches frustum-culled

The batches used to draw without culling, so the renderer shaded the vertices of 25 times the tiles shown. Each batch
now carries a box made from its own instances: the cards' sizes, their z and their shadows' reach
(`static_batch_bounds.rs`). **The box must come from the batch's data:** one that is too small drops visible statics at
the edge of the screen, and 10-bit z has no fixed range. A fixed box also gained less, 20.3 ms in Classic instead of 30.
The batches are further cut into [row bands](gpu_frame_profile.md#ranked-optimizations) (item 2 there).

Statics that the z cut hides still hold their art pages: `bind_chunk_pages` (`statics_collect.rs`) binds every page of a
chunk, so a house's upper floors and roof stay resident while the player is inside. What that memory costs was not
measured.

## 5. A smaller streaming pad

From 64 to 16 tiles of pad the frame time does not change. The collect falls by 60 µs a frame and the uploads of a 20 s
walk from 61 to 16 MB. But an i8 map needs up to 37 tiles for its tallest terrain and statics
([wide_z_range_cost.md](wide_z_range_cost.md#streaming-footprint)), so a smaller fixed pad can show gaps at the edge.

## 6. Opaque statics front to back

It needs a second batch mesh read in reverse. The land is rejected against the statics' final depth whatever their
order, so only art behind art gains.

## 7. Early discard at the top of the land shader

Moving the no-draw and z-cut discards to the top reads two more texels for every fragment. It pays only where whole
areas of land are discarded, and there only UOD-Painterly's frame gets shorter (0.8 ms).

## Rejected

- **A depth prepass:** it draws every static a fourth time. Option 1 gets the same rejection from the statics' own
  opaque pass.
- **The land's depth from its vertices:** it gains 1.3-4.5 ms against the bound's 0.9-3.7, but the land's depth is one
  value a cell, not linear across a triangle. It changes 0.5-1.6 % of the pixels, by up to 216 levels.
- **A tighter bound than the four cells** (2026-12-15): none is exact. At zoom 1 the cells' edges run through pixel
  centres, so a bound must cover every cell that meets at the vertex. The most it could gain is UOD-Painterly 12.2 to
  11.55 ms in Britain, and 0.12-0.32 ms in Enhanced.
- **A CPU proof of the cells that statics cover:** it would repeat the depth test on the CPU for every height, cut, cave
  lift and style, and go stale on every change.

## Measuring this again

The pass times and the captures come from the [renderer-profiling skill](../../skills/renderer-profiling/SKILL.md)
(`hp_measure.py`, `hp_identity.py`). Set `MESA_VK_WSI_PRESENT_MODE=immediate`: the preview window otherwise presents at
60 Hz even with the frame limiter off.
