# Static hover geometry

How the renderer knows which static is under the pointer. The GPU answers: a one-pixel query draws the statics with the
real shaders, and only the picked static's outline is rebuilt on the CPU.

## Current visibility query

`render/picking/gpu_picking.rs` rasterizes one pixel at the pointer and reads back an instance index.

- It reuses the drawing art and ground shaders, transparent batches and instance buffers, so coverage, opacity and
  material masks match the picture. It has two local passes: opaque fragments write the pixel's own depth, transparent
  ones keep the real phase order. Both are tested against the main opaque depth. Main colour and depth are never written.
- With MSAA the object ids are resolved before colours are averaged: the most covered id wins, the first sample on a tie.
- The renderer keeps to four bind groups. Art does not use the stock mesh group, so the query puts its data there.
- No query runs without an inspection or highlight request. A static view keeps its answer. A reply is dropped when the
  view, the pointer, the content or the alpha rules changed meanwhile.
- The highlight and the inspector's source label come from `StaticPickingResources` (`picking/static_geometry.rs`), which
  takes source, anchors and scales from the collector.

**The answer is a drawn object, not a place to walk.** Do not use a render index, a billboard offset or the draw priority
as a walking coordinate: the logical X, Y and signed Z stay on the tile. The ground under the pointer is
[a query of its own](terrain_cursor_surface.md).

**Do not touch a watched resource every frame.** The source selector once wrote `warned_unavailable_source = None` each
frame; the change tick made every pending reply stale, so no query ever finished. It writes only when a warning exists.

## Reading it from a script

`status.picking` gives the state, the physical pixel and the request, render-seen and encoded serials. Encoded means the
commands were recorded, not that the answer is back. `control.py wait-pick` waits for the injected pointer's reply and the
inspector update after it. A reply with no object is a valid answer; a failed readback is not
([control workflow](../../scripts/dev-helpers/renderer/README.md)).

## Limits

- It samples the pixel's centre before fog, blur, FXAA or SMAA and the interface.
- Two opaque surfaces at exactly the same depth can be answered in the wrong order: the query does not replay the opaque
  submission order.
- Other facets, large multis and arbitrary camera angles were not covered broadly.
