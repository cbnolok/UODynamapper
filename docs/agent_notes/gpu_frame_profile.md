# GPU frame profile

2026-12-06, on dev at f249eccb with the per-pass diagnostics of 835c4b78. The question: where does each style's GPU
time go, per render pass, and which optimizations would take time off while keeping every pixel?

Measured on the Radeon 880M (RADV gfx1150, Mesa 26.2, ACO), 1900x1000, afternoon, orthographic unless noted, one
dev-profile build of the committed code (dynamapper at opt-level 1, as in hidden_pixel_work.md's timings). The GPU
times do not depend on the profile; the CPU side of a frame is slower than a release build's. The scripts are in
[`gpu_frame_profile/`](gpu_frame_profile/) ([reproduction](#reproduction)).

## Bottom line

- **The land is the largest item in every EC frame.** Its share of the opaque pass (the `noland` probe):
  - zoom 1: Enhanced 6.1 of 7.6 ms, KR-like 6.6 of 11.0, UOD-Painterly 14.6 of 17.1;
  - zoom 4.9: 33-52 ms, 90-95 % of the frame;
  - zoom 50: 35-38 ms;
  - Classic: 1.2-3.4 ms.

  Per land fragment, the EC land costs 5 ns at zoom 1 (12 ns in UOD-Painterly) and 17-19 ns at zoom 4.9 and 50 (27
  ns). Classic's costs 1.1-1.8 ns. The perspective city's opaque pass cost 2.6-7.5 ms more than the orthographic
  one's with 10 % more fragments: the land behind the statics, which the GPU rejected before shading in the
  orthographic camera alone ([fixed](fps_and_cpu_targets.md#the-perspective-cameras-near-plane)). The land is the
  land registers work's subject, not this note's.
- **UOD-Painterly's land costs 2.0-2.7 times Enhanced's**, for its effects: the blur is 30-37 % of its opaque pass,
  the passes after the lead one 38-45 %. The blur kernel's taps in groups of three and the grunge field made once a
  fragment take 12-14 % off that pass, the groups as a loop 3.6-4.7 % more, pixel-identical; KR-like's GPU stays
  within 1 % of before the cuts ([UOD-Painterly's land](#uod-painterlys-land)).
- **Each render style draws its land with a pipeline of its own**, pixel-identical
  ([shader_compile_progress.md](shader_compile_progress.md#implemented)): the controls that choose the land's code are
  constants of its pipeline. Enhanced's land runs at 10 waves instead of 8, and its frame takes 9 to 17 % less at
  zoom 1 and 4.9. Classic's GPU time falls by 14 to 29 %, but its frame is the CPU's. KR-like and UOD-Painterly stay at
  8 waves and take 2 to 8 % less GPU.
- **The EC land's far-zoom cost was its stack cache's misses** ([far zoom](#far-zoom)). The cache held the 4 x 4
  chunks around the view's centre, so 35 % of a zoom 4.9 frame and 89 % of a zoom 50 one rebuilt their stacks in the
  shader. Caching the chunks the view shows takes the zoom 4.9 frame from 24.1 to 13.7 ms in Enhanced and from
  48.9 to 35.9 in UOD-Painterly (on the land shader at 8 waves; from 36.5 to 16.7 and 59.2 to 36.8 before it),
  pixel-identical. Zoom 50 shows too many chunks to cache, but its frame is now the CPU's, about 37 ms. Beyond zoom
  20 the EC land draws one material a tile, a level of detail the user approved: it takes 6.8-8.5 ms of GPU off
  zoom 50 and none of the frame, and changes 3.5-3.9 % of that view. Since 2026-12-17 that material takes no stack in
  scratch memory, and zoom 50 by day takes half its frame: 7.9 ms instead of 15.8 in Enhanced
  ([the level of detail](#far-zoom)). Since the cache packs its chunks into pages under a VRAM budget
  ([packed pages](#packed-pages)) it holds every chunk out to zoom 20: zoom 12 takes 9.5 ms of GPU instead of 17.4 in
  Enhanced and zoom 19 10.3 instead of 23.2 (7.9-13.6 ms less in the EC styles), in 32 and 64 MiB, for 0.13-0.49 ms
  more at zooms 1 and 4.9, which storing the alpha bytes took back ([alpha bytes](#alpha-bytes): 0.12-0.41 ms less
  there, 0.21-0.32 at zooms 12 and 19).
- **Bottlenecks at far zoom.**
  - Zoom 4.9: the EC frames are the land's fragment shading. The art is cheap there (0.26 M vertices), and Classic is
    CPU-bound (83 % busy).
  - Zoom 50: the art's vertex stage (below) and the land's fragments. The frame runs 5-9 ms past the GPU sum in the
    EC styles. With the statics off, the frame falls by 24.8 ms in Classic and 28.7 ms in Enhanced, of which 20.2-20.5
    ms are GPU time.
- **At zoom 50 the art is about 21 ms in every style, and almost all of it is vertex work.** Each pass runs 6.55 M
  vertices for 0.3-0.4 M art fragments. With every card collapsed after its vertex shader (`noart`), the transparent
  pass still takes 9.1-9.2 ms, and the opaque pass's art about 9.5 ms. The time is memory traffic before any culling:
  - Fetching the batch mesh's vertex buffer (56 B a vertex, 367 MB a pass) costs 3.6-4.2 ms a pass.
  - The driver's primitive culling (`nggc`) and the clipper's off-screen rejection (`offscreen`) each move it by
    under 1 ms.
  - 58 % of the triangles are off screen. They belong to the 1024-tile super-chunks that straddle the view.
- **Hidden art is not shaded since 2026-12-17:** its depth comes from the vertex stage, under an early depth test.
  Britain at zoom 1 takes 0.3 ms less in Enhanced and 0.6 in KR-like and UOD-Painterly, 0.5 and 1.1 fullscreen; zoom 50
  takes 0.1-0.2 ms more ([the art's early depth test](#the-arts-early-depth-test)).
- **Elsewhere:**
  - KR-like's art with the client filter cost 4.3 + 3.8 ms at zoom 1, against Enhanced's 1.5 + 0.65; most of it
    was the filter's wrap, now cheaper (item 4). Its mip box is gone where the art spans under two texels a pixel,
    0.6 ms off the city for 0.04 % of its pixels (item 4).
  - UOD-Painterly's fog cost 1.5 ms, now 0.36 at 1900x1000 (item 8).
  - Shadow cards cost 0.2-0.5 ms.
  - The night adds 0.6-0.7 ms of GPU.
  - Classic's frame at zoom 1 is CPU-bound (5.2-5.7 ms against 2.9-3.7 of GPU).
- **The best exact win was a two-line shader change:** take the art quad's corner and index from the vertex index
  instead of the vertex buffer. It saves 7.3-7.8 ms of GPU at zoom 50 (frame: Classic 8.5 ms, Enhanced 6.3), and
  the captures are pixel-identical. Once the mesh drops its attributes, it also frees about 350 MB of batch meshes.
  Done, as are the far-zoom batches drawn by on-screen row bands: items 1 and 2 of the
  [ranked optimizations](#ranked-optimizations). The items left are in docs/TODO.md, "Renderer Performance
  Follow-Up".

## The night of 2026-12-06: before and after (release)

Measured 2026-12-07 on release builds of dev at f249eccb (the night's start) and ec10c900 (its end: the art quads
from the vertex index, the static batches in row bands, the land pixel shader at 8 waves, the stack cache holding
every chunk on screen, and the art fragments reading the instance's attributes).

- **Builds:** `cargo build --release -p dynamapper --no-default-features --features linux_wayland,linux_x11` with
  the workspace's `.cargo/config.toml` (opt-level 3, thin LTO, one codegen unit, Bevy's debug features off). Each
  binary ran with its own commit's asset tree. ec10c900 changed only shaders, so its binary is byte-identical to
  56e637d7's.
- **Runs:** `gp_measure.py --bench`, 1900x1000, afternoon, orthographic unless noted. Two launches per build and
  style, alternating before and after. A cell is the two launches' median, with their difference in brackets.
- **GPU ms** is the sum of every pass over all views. The before build logs only the old summary line, which times
  one view's upscale, keeps the last value of a pass that stopped and leaves out KR-like's night composite. Its
  column adds the second upscale and the after build's composite time; dagger-isle-snow's is rebuilt from the main
  3D span.
- **Desktop load:** a first perspective set ran while the compositor took 40 % of the GPU and was discarded. During
  the perspective launches and the probes below, no other client used more than 2 % (logged from the DRM fdinfo
  every 5 s). The orthographic launches came before that logging; their pairs agree within 0.3 ms except at zoom 50.

| View | Style | Frame ms | Change | GPU ms | Change | GPU busy |
|---|---|---:|---:|---:|---:|---:|
| city-britain | Classic | 3.8 (0.0) → 3.9 (0.0) | +2 % | 3.3 (0.1) → 3.0 (0.0) | -9 % | 96 → 87 % |
| city-britain | Enhanced | 9.2 (0.1) → 7.6 (0.1) | -17 % | 8.6 (0.1) → 7.1 (0.0) | -18 % | 97 → 96 % |
| city-britain | KR-like | 15.4 (0.1) → 13.9 (0.0) | -9 % | 14.8 (0.0) → 13.3 (0.0) | -10 % | 98 → 98 % |
| city-britain | UOD-Painterly | 20.2 (0.1) → 19.5 (0.1) | -4 % | 19.6 (0.1) → 18.8 (0.1) | -4 % | 98 → 98 % |
| land-mountains | Classic | 3.7 (0.0) → 3.8 (0.0) | +2 % | 3.1 (0.1) → 2.7 (0.0) | -14 % | 93 → 82 % |
| land-mountains | Enhanced | 10.1 (0.0) → 8.2 (0.0) | -19 % | 9.5 (0.0) → 7.6 (0.0) | -20 % | 98 → 97 % |
| land-mountains | KR-like | 12.3 (0.0) → 10.8 (0.0) | -13 % | 11.7 (0.0) → 10.1 (0.1) | -14 % | 98 → 98 % |
| land-mountains | UOD-Painterly | 20.4 (0.2) → 20.0 (0.0) | -2 % | 19.6 (0.1) → 19.2 (0.1) | -2 % | 99 → 98 % |
| dagger-isle-snow | Classic | 3.4 (0.0) → 3.5 (0.0) | +3 % | 2.6 (0.1) → 2.2 (0.0) | -16 % | 85 → 71 % |
| dagger-isle-snow | Enhanced | 9.5 (0.2) → 7.5 (0.0) | -21 % | 9.0 (0.1) → 6.9 (0.0) | -23 % | 97 → 96 % |
| dagger-isle-snow | KR-like | 8.4 (0.1) → 6.9 (0.0) | -18 % | 7.9 (0.0) → 6.3 (0.0) | -21 % | 98 → 96 % |
| dagger-isle-snow | UOD-Painterly | 15.9 (0.1) → 15.7 (0.0) | -1 % | 15.2 (0.1) → 15.0 (0.0) | -2 % | 98 → 98 % |
| zoomout-britain (4.9) | Classic | 5.7 (0.2) → 5.0 (0.1) | -13 % | 5.2 (0.2) → 4.5 (0.1) | -13 % | 96 → 98 % |
| zoomout-britain (4.9) | Enhanced | 36.4 (0.1) → 13.7 (0.1) | -62 % | 35.8 (0.1) → 13.1 (0.0) | -63 % | 99 → 98 % |
| zoomout-britain (4.9) | KR-like | 43.7 (0.2) → 20.3 (0.2) | -53 % | 42.9 (0.1) → 19.5 (0.1) | -55 % | 99 → 98 % |
| zoomout-britain (4.9) | UOD-Painterly | 58.8 (0.2) → 35.6 (0.3) | -39 % | 58.1 (0.3) → 34.8 (0.4) | -40 % | 100 → 99 % |
| trammel-overview (50) | Classic | 32.6 (1.2) → 11.2 (0.0) | -66 % | 25.8 (0.2) → 8.2 (0.1) | -68 % | 78 → 71 % |
| trammel-overview (50) | Enhanced | 58.6 (1.8) → 29.4 (0.0) | -50 % | 56.9 (0.4) → 23.9 (0.0) | -58 % | 98 → 80 % |
| trammel-overview (50) | KR-like | 61.2 (0.1) → 33.3 (2.8) | -46 % | 59.5 (0.5) → 26.8 (1.0) | -55 % | 98 → 82 % |
| trammel-overview (50) | UOD-Painterly | 62.2 (0.6) → 34.2 (2.5) | -45 % | 61.1 (0.5) → 29.3 (0.9) | -52 % | 98 → 82 % |
| city-britain, perspective | Enhanced | 12.9 (0.1) → 10.4 (0.0) | -20 % | 12.4 (0.1) → 9.9 (0.0) | -20 % | 98 → 98 % |
| city-britain, perspective | KR-like | 16.4 (0.0) → 13.8 (0.0) | -16 % | 15.7 (0.1) → 13.2 (0.0) | -15 % | 98 → 98 % |
| city-britain, perspective | UOD-Painterly | 28.2 (0.0) → 27.0 (0.0) | -4 % | 27.5 (0.1) → 26.4 (0.0) | -4 % | 99 → 99 % |

- **Zoom 50 is no longer GPU-bound in any style.** The GPU is busy 71 % in Classic and 80-82 % in the EC styles, and
  the frame runs past the GPU sum by 3.0 ms in Classic and 4.9-6.5 ms in the EC styles. Before the night the EC
  styles were GPU-bound there (98 %). The excess is the statics' CPU work:
  - One Bevy compute-pool thread spends 7.7 ms of each Classic frame and 24 ms of each Enhanced frame. The render
    thread spends 2.0 and 4.6 ms. What that thread does was not profiled.
  - With the statics off, Enhanced is GPU-bound again (frame 19.4 ms, GPU 18.8, 98 % busy), and the thread spends
    4.9 ms. Classic's frame falls to 5.1 ms (GPU 3.6), with 4.4 ms on the thread. The static lights alone change
    nothing (30.6 ms against 30.4).
  - The frame varies by launch. Two more quiet-desktop launches gave 34.6 ms in KR-like (GPU 27.3) and 35.4-36.3 ms
    in UOD-Painterly (GPU 29.8).
- **Classic at zoom 1 is CPU-bound.** The night took 9-16 % off its GPU time, to 2.2-3.0 ms, and the frame didn't
  follow: 3.8-3.9 ms (3.5 at dagger-isle-snow), 0.05-0.1 ms longer than before, with the GPU busy 71-87 %.
  - A compute-pool thread is busy 81 % of the frame (3.1 ms), and the render thread 43 % (1.7 ms).
  - With the statics off the frame is still 3.4 ms against 2.5 ms of GPU, so the floor is the frame's general CPU
    work, not the statics.
- **Everything else is GPU-bound (96-100 % busy):** the EC styles at zoom 1 and 4.9, the perspective city, and
  Classic at zoom 4.9, which was CPU-bound in the dev build (83 % busy).
- **ec10c900 alone,** against 56e637d7 (one or two launches a style): at zoom 50 it takes 2.1 ms of GPU off Classic
  (frame 13.9-15.1 to 11.2 ms) and 0.7-1.2 ms off the EC styles.
- **Release against the dev build:** the GPU times match. At zoom 50 before the night they are 25.8 against 25.9 ms
  in Classic and 56.9 against 56.8 in Enhanced. The CPU side is shorter: Classic's zoom-1 frame is 3.8 ms against
  5.2-5.7 ms in the dev build, and Enhanced's zoom-50 frame before the night was 58.6 ms against 65.5.

## Ranked optimizations

All keep every pixel unless stated, and none adds a pipeline or a shader variant. The milliseconds are GPU time from
the probes; a frame gains less where the CPU bounds it (Classic at zoom 1).

1. **Corner and quad index from the vertex index** (the `vertexid` probe, measured).
   - **The change.** In the art and ground vertex shaders:
     - `local = vertex_index - mesh[instance_index].first_vertex_index`;
     - the instance is `get_tag(..) + local / 4`;
     - the corner is `(local & 1, (local >> 1) & 1)`.
     - These are the corner and index that `build_art_batch_mesh` writes into `position` and `uv_b`. bevy_pbr's
       morph targets index their vertices the same way.
   - **Saving.**
     - zoom 50: 3.7 + 3.6 ms in Classic (frame 8.5) and 3.6 + 4.2 ms in Enhanced (frame 6.3);
     - zoom 4.9: 0.3 ms;
     - zoom 1: 0.1 ms or less;
     - the other styles use the same pipelines.
   - **Exact.** The values are the same integers.
     - The probe's fragment counts equal the baseline's in every view.
     - Its captures of city-britain and trammel-overview in Classic, Enhanced and KR-like are pixel-identical to the
       base tree's: 0 pixels changed (`hp_identity.py`).
   - **Cost.** A few lines in `art/main.wesl` and `art/ground.wesl`; the mobiles share the shader and the mesh.
     - Then `build_art_batch_mesh` can keep only what Bevy's mesh layout needs. Today it holds 56 B a vertex: the
       drawn batches' meshes alone take 350 MB of VRAM at zoom 50, on a card whose desktop already takes about 2.3
       of its 4 GB.
     - The time is saved by the shader alone: unused inputs are not fetched.
   - **Implemented** (2026-12-07, `art/batch_mesh.wesl`); the batch mesh keeps one 4-byte attribute that no pipeline
     reads, in place of 56 B a vertex. Frame (GPU) ms, base → implemented, one launch, orthographic 1900x1000:
     - zoom 50: Classic 33.9 (25.4) → 20.7 (15.2), Enhanced 65.0 (55.8) → 59.3 (48.7), KR-like 65.6 (60.0) → 59.9
       (49.7), UOD-Painterly 68.2 (61.5) → 60.5 (53.4);
     - zoom 4.9: 0.1-0.3 ms less in every style; zoom 1: 0.1 ms or less, no style slower.
     - 0 pixels changed in city-britain and trammel-overview, all four styles (`hp_identity.py`); the harness's quick
       tier against dev: 104 captures identical, 23 within 2 levels of noise, none changed.
2. **Draw only a far-zoom batch's on-screen rows** (estimated, not prototyped).
   - **Why it is exact.** `sort_static_chunk_instances` orders a batch by `static_depth_key`: row (`tile_x +
     tile_y`), then priority z. In the follow camera, row is screen y, so the instances whose cards can reach the view
     are one contiguous run of the batch. Drawing that run alone keeps every drawn instance and their order.
     - The run's margin comes from the batch's own data, as option 4's boxes do: the cards' heights, the z range, the
       shadows' reach.
   - **Saving.** At zoom 50 the drawn super-chunks span 1024 tiles, so about 45 % of their instances lie in rows
     outside the view. That estimate assumes even density; the clipper's 42 % on screen agrees. Once item 1 is in,
     that is about 6 ms of the remaining 13-15 ms of art in every style. At zoom 1 and 4.9 the chunks are 32 tiles
     and option 4 already culls them: nothing.
   - **Cost.** Medium, CPU only. Two forms:
     - Row bands as their own entities, drawn consecutively. The transparent tie key (`transparent_order.rs`) gains
       the band index. Each band's box comes from option 4's `StaticBatchBounds`, with the entity's `Transform` turned
       45° about Y so its local `Aabb` hugs the band; the art shaders ignore the transform, and the sort distance
       comes from the translation, which stays zero.
     - Or retarget each batch entity per frame: `MeshTag` = first visible instance, and the mesh of a bucketed count
       (`ArtBatchMeshes`). The bucket's extra instances are off-screen ones of the same batch, in order, so the image
       holds. This churns components while the camera moves.
   - **Limit.** The run must cover every view that draws the entity: the world camera, the night light buffer
     camera, picking. For the perspective and free cameras, the frustum's corners at the batch's lowest and highest
     y give the rows; where a ray misses, draw the whole batch.
   - Cites [hidden_pixel_work.md, option 4](hidden_pixel_work.md#4-static-batches-frustum-culled) and
     `static_placement.rs`.
   - **Implemented** (2026-12-07) as row bands: a band holds at most `STATIC_BATCH_BAND_ROWS` = 64 rows, so a 32-tile
     chunk (63 rows) stays one band and a 1024-tile super-chunk makes 32. Each band is an entity whose box lies in
     the batch frame, turned 45° about Y (`static_batch_transform`), and Bevy's frustum culling tests it in every
     view. The transparent tie key gains the band; picking keeps whole chunks; the shadow pass keeps one entity a
     chunk, since nothing orders the shadow entities among themselves.
     - Frame (GPU) ms, item 1 → bands, one launch, orthographic 1900x1000, zoom 50: Classic 20.7 (15.2) → 15.2
       (10.8), Enhanced 59.3 (48.7) → 55.7 (43.7), KR-like 59.9 (49.7) → 54.5 (46.1), UOD-Painterly 60.5 (53.4) →
       55.3 (47.1). Zoom 4.9 and 1 move by 0.1 ms or less, as does the perspective camera at city-britain in KR-like
       (16.2 → 16.3).
     - Rows a band, zoom 50, frame (GPU): 32 rows Classic 15.1 (10.7), KR-like 55.4 (47.1); 64 rows 15.2 (10.8),
       54.5 (46.1); 128 rows 16.1 (11.2), 54.3 (45.8). Zoom 1 and 4.9 do not move. 32 rows gain nothing beyond the
       noise and split every zoom-1 chunk in two; 128 rows lose 0.4 ms of GPU in Classic.
     - 0 pixels changed in city-britain and trammel-overview, all four styles (`hp_identity.py`); the harness's full
       tier against dev: 662 captures identical, 105 within noise, 1 changed,
       mobiles-ter-mur-dragon-behind-tall-building in UOD-Painterly, which a run of another dev-based change shows too
       and a recapture matches exactly; the deltas over 2 levels are a few pixels of night flames, as in dev's own
       recaptures. The quick tier of the final build: 106 identical, 21 within noise, none changed.
3. **Instance-constant outputs read in the fragment shader** (bounded by `artattrs`, not measured exactly).
   - **Upper bound.** Setting nine of the art vertex shader's twelve outputs to constants saves:
     - zoom 50: 4.2 + 4.1 ms in Classic, 2.4 + 2.8 in Enhanced;
     - zoom 1: up to 1.6 ms in Enhanced, mostly fragment work folded away.
   - **The exact subset.** These outputs are copies of the instance, which the fragment shader already loads:
     - `color` (`color_rgba`, interpolated but equal at the four corners);
     - `depth_class`, `is_wet`;
     - `uv_b` (from `layer`);
     - `logical_view_z` (flat).
     - That is 9 of 25 scalars, and the 7 attribute slots fall to about 5. `reflection_uv` and `shadow_ground_xz`
       are never both live, so they could share a location.
   - **Exactness and cost.** The integer fields are exact. `logical_view_z` recomputed per fragment needs a pixel
     comparison. It moves loads into the fragment shader, which runs about 100 times as often at zoom 1. Small code;
     time it before adopting.
   - **Implemented** (2026-12-07, `art/main.wesl`, which the mobiles share) for `color`, `uv_b`, `depth_class` and
     `is_wet`: the fragment reads them from its instance, and the vertex shader writes 5 attribute slots instead of 7.
     RADV: vertex shader 821 instructions / 48 VGPRs / 20 waves, pixel shader 14 124 / 64 / 16 (before: 827 and
     14 287, same registers).
     - `logical_view_z` stays a flat output. It shares the instance index's slot; recomputed per fragment it saves no
       slot and takes the pixel shader to 72 VGPRs and 14 waves, though its captures matched too.
     - Sharing a location between `reflection_uv` and `shadow_ground_xz` saves no slot: 13 interpolated scalars
       still take 4.
     - `art/ground.wesl`'s same change (6 slots to 4), two launches against this one's: Classic and Enhanced +0.00 to
       +0.12 ms of GPU at every view, UOD-Painterly -0.14 to +0.11, KR-like -0.13 to -0.86. No consistent gain, so it
       is left out; KR-like's may deserve a re-measure. The KR client shadow is unchanged.
       - Re-measured (2026-12-07) on top of item 4's filter change, GPU ms against it, medians of 4 alternating
         launches in KR-like: city-britain +0.23, land-mountains +0.08, the night city +0.12, zoom 4.9 +0.07, zoom
         50 -0.17. One launch in the others: Classic -0.02 to +0.02, Enhanced -0.05 to +0.04 at zoom 1 and -0.45 at
         50, UOD-Painterly -0.20 and -0.15 at zoom 1, -0.12 and -0.46 beyond. KR-like is slower at zoom 1, so the
         change stays out.
     - Frame (GPU) ms, base → implemented, medians of 3 launches at zoom 50 and 4.9, 4 at zoom 1, orthographic
       1900x1000:
       - zoom 50: Classic 14.5 (10.2) → 12.4 (8.2), Enhanced 37.7 (26.5) → 37.5 (25.1), KR-like 39.3 (28.8) → 41.0
         (27.3), UOD-Painterly 39.9 (31.5) → 38.3 (29.9). The EC frames are CPU-bound there, and nothing on the CPU
         changed: KR-like's implemented launches took 38.1, 41.0 and 46.0 ms (38.1 and 38.3 with the ground change),
         its base launches 39.3-39.4.
       - zoom 4.9: GPU +0.01 to +0.04 ms, UOD-Painterly +0.13 (48.23 → 48.36); frames -0.05 to +0.11.
       - zoom 1: GPU +0.02 to +0.03 ms in every style, inside each style's range over launches (Enhanced: base
         7.00-7.07, implemented 7.05-7.08); frames -0.02 to +0.01, and KR-like +0.16, whose base launches split
         between 13.98-14.17 and 14.80-14.81 and the implemented took 13.96-14.75.
     - Smaller than the `artattrs` bound, which also dropped the interpolated outputs the image needs.
     - Pixels: 0 changed in 14 of 16 captures (`hp_identity.py`: city-britain, zoomout-britain, trammel-overview, all
       four styles, and the night city); zoomout-britain in KR-like and UOD-Painterly change 8 and 7 pixels by one
       level, as base recaptured against itself (10 and 7). The harness's quick tier against dev: 108 identical, 19
       within noise, none changed.
4. **KR-like's transparent pass** (from earlier notes).
   - It runs the client filter, four texel loads a tap, for every covered fragment, only to discard the opaque
     texels: 3.8 ms at zoom 1 against Enhanced's 0.65.
   - Option 3 of [hidden_pixel_work.md](hidden_pixel_work.md#3-art-depth-from-the-vertex-and-a-strict-transparent-test)
     rejects those fragments by depth (0.5-2.5 ms in KR-like). Its strict test is parked on its exact ties; its depth
     from the vertex is in since 2026-12-17 ([the art's early depth test](#the-arts-early-depth-test)).
   - The shadow cards are 0.2-0.5 ms (`noshadow`); option 2 already drops empty shadow batches.
   - **Where the time went** (2026-12-07): probes of the art shader in KR-like, GPU ms against base, medians of 2-3
     launches (base: 7). Base: city-britain 13.34 (opaque 8.88, transparent 3.97), land-mountains 10.19, zoom 4.9
     19.75. The opaque pass includes the land.

     | Probe | Removes | city | mountains | zoom 4.9 |
     |---|---|---:|---:|---:|
     | `nofilter` | the art's client filter (nearest texel instead) | -6.17 | -1.84 | -5.57 |
     | `nowrap` | the art's wrap: its taps clamp | -5.03 | -1.64 | -4.39 |
     | `nobox` | the emulated mip box: one tap at every zoom | -4.66 | -1.61 | -4.59 |
     | `boxeps` | boxes whose tap offsets are under 0.004 texels | +0.03 | -0.12 | -0.19 |
     | `noshade` | everything after the alpha test: hue, grunge, shading, grading | -0.48 | -0.15 | -0.90 |
     | `notrdraw` | the transparent pass's kept fragments (all discarded) | +0.04 | -0.13 | -0.50 |

     - **The wrap was the cost.** `client_rect_texel` wrapped both texels of a tap's axis as `((t % s) + s) % s`, in
       a `select` with the clamp, so every tap ran eight integer remainders, wrapping or not. A remainder by a
       non-constant divisor is dozens of instructions on this GPU. The opaque pass's 4.3 ms and the transparent
       pass's 3.8 were the same filter.
     - **Not the zoom-1 box.** At zoom 1 the footprint is one texel up to rounding, which can enable a nearly empty
       box, but dropping such boxes (`boxeps`) gains nothing. `nobox`'s 4.7 ms is either wider boxes the city's art takes
       at zoom 1 or the cost of the box's code being there (`nobox`: art pixel shader 64 → 56 VGPRs, 16 → 18
       waves); not separated.
     - The shading after the filter and the transparent pass's kept fragments cost little.
   - **Implemented** (2026-12-07, `client_tap_texels` in `client_filter.wesl`, shared by `art/mobile_frames.wesl`):
     one remainder an axis, the next texel from the first. The same integers, so exact.
     - RADV pixel shaders, instructions / VGPRs / waves, base → implemented: art 14 124 → 11 744 (64 / 16 both);
       ground 10 890 / 64 / 16 → 8 469 / 56 / 18; KR client shadow 11 932 → 9 521 (64 / 16 both); land 84 216 →
       79 477 (128 / 8 both). The land's client-filtered tiles wrap through the same function. Vertex shaders
       unchanged.
     - Frame (GPU) ms in KR-like, base → implemented, medians of 4 alternating launches, orthographic 1900x1000:
       city-britain 14.11 (13.59) → 8.90 (8.36); land-mountains 10.76 (10.12) → 8.29 (7.82); the night city 16.33
       (14.61) → 12.45 (9.01); zoom 4.9 20.40 (19.62) → 16.02 (15.33); zoom 50 39.1 (27.57) → 39.9 (27.44), a
       CPU-bound frame whose launches span 38.2-41.8 on both trees. Perspective city, 2 launches: 13.88 (13.27) →
       10.48 (9.91).
     - The other styles, one launch each, GPU: Classic -0.10 at zoom 1, -0.16 at 4.9, -0.03 at 50; Enhanced -0.03
       and +0.03 at zoom 1, +0.02, +0.10; UOD-Painterly +0.10 and -0.07 at zoom 1, -0.43, -0.10. The Enhanced
       launch of the implemented tree had its frames held at 16.67 ms, a vsync-like cap a few launches of every
       tree hit that day; its GPU times are unaffected.
     - Pixels: 0 changed in 20 captures of the four views and the night city in all four styles (`hp_identity.py`);
       zoomout-britain differs by one level in 10 pixels in KR-like and 3 in UOD-Painterly, as base recaptured
       against itself. The harness's full tier against dev (`lr2-dev-full`): 658 identical, 106 within noise, 4
       changed, the known acid-pools seam captures in KR-like and UOD-Painterly.
     - **Rejected**, each exact and measured the same way:
       - `gather`: an early alpha test from `textureGather` of the tap's four alphas, before the colour loads:
         -2.48 / -1.58 / -2.90 on the old wrap, art 14 757 instructions.
       - `branchwrap`: the old wrap behind a branch: -2.71 at the city. The compiler flattens it into selects.
       - `pairloop`: the box's four taps as a loop over one copy of the tap code, on top of the implemented wrap.
         Art 10 053 instructions, ground 7 091, but 0.3-0.5 ms slower than without the loop at every view (city
         8.99 against 8.51).
       - Specialising the filter on `wrap` (a dispatcher calling it with a constant `true` or `false`) compiles the
         filter twice (art 12 530 instructions). `nowrap` bounds its gain over the implemented form at 0.2 ms at the
         city and none at zoom 4.9: not worth the second copy.
     - Left: `nofilter` − implemented is 1.3 ms at the city and 1.2 at zoom 4.9, the filter's four loads a tap.
   - **The box on the new wrap** (2026-12-07, dev 19e32132): KR-like, GPU ms of all passes, medians of 3 alternating
     launches a tree, 1900 x 1000 orthographic. `nobox` still takes 1.38 ms off the city (8.49 → 7.12, frames 8.96 →
     7.66), 0.28 off the mountains and 1.15 off zoom 4.9 (15.47 → 14.32, frames 16.17 → 15.02), about half in each
     pass. It is the box's own work, not its code being there, and no exact form of it was cheaper.
     - **The art takes real boxes at zoom 1.** A probe colouring the art by its box (`boxviz`) finds no art pixel
       without one and none whose taps are under 0.004 texels apart. KR-like draws the EC art at 1.25-1.75 texels a
       screen pixel (53 % of the city's art pixels) or 2.5 and more (46 %; all of them at zoom 4.9), and at zoom 1
       `client_view_scale` is about 2.35, so under 2.35 texels a pixel the box is the footprint less one texel and
       0.25-0.75 texels at the city's 1.25-1.75. `nobox` changes 14.8 % of the
       city's pixels by more than 4 levels (up to 92), 28.7 % at zoom 4.9 (up to 198) and 0.015 % in the mountains.
     - **The cost is the taps' arithmetic.** RADV pixel shaders, instructions / VGPRs / waves (a statistics launch
       of each tree at city-britain), and GPU ms against base:

       | probe | what it does | art | ground | KR client shadow | city | mountains | zoom 4.9 |
       |---|---|---|---|---|---:|---:|---:|
       | base | the box as on dev | 11,744 / 64 / 16 | 8,469 / 56 / 18 | 9,521 / 64 / 16 | 8.49 | 7.89 | 15.47 |
       | `nobox` | one tap at every zoom (changes the image) | 9,820 / 56 / 18 | 6,921 / 56 / 18 | 7,575 / 56 / 18 | -1.38 | -0.28 | -1.15 |
       | `boxload1` | the taps weighted as before, all loading the centre tap's four texels (changes the image) | 11,484 / 64 / 16 | 8,392 / 56 / 18 | 9,250 / 64 / 16 | -0.16 | -0.07 | -0.27 |
       | `boxcost` | the box computed but one tap shown: `nobox`'s image, the box's work kept | 11,673 / 72 / 14 | 8,463 / 56 / 18 | 9,509 / 64 / 16 | +0.75 | +0.09 | +0.26 |
       | `boxwin` | exact: one 3 x 3 window of 9 loads where the taps allow it (below) | 12,831 / 96 / 10 | 9,388 / 80 / 12 | 10,627 / 96 / 10 | +1.12 | +0.28 | +0.76 |

       `boxload1` was timed in a round of its own against base (8.86, 8.01 and 15.64 ms there).

       The land's pixel shader (76,682 / 128 / 8) is the same in every tree: its client filter samples through a
       bilinear sampler (`client_filtered_rect_sampled`).
     - `boxload1` bounds what sharing the box's loads could gain: 0.07-0.27 ms. `boxcost` shows that the box's image
       costs nothing after the filter: with `nobox`'s image and the box still computed, it is slower than base (one tap
       more, 8 registers more). So `nobox`'s gain is the four taps' floors, weights, clamps, premultiplications and
       mixes, and the 8 registers they hold, in every art, ground and shadow fragment of both passes.
     - **Rejected, exact:** `boxwin` loads 9 texels instead of 16 where the taps' first texels lie within one texel
       of each other and share their rows and columns: the same integers and the same mixes, 0 pixels changed in the
       five KR-like captures (`hp_identity.py`). Holding the window takes 32 more registers (16 → 10 waves) and it is
       slower in every view. The taps as a loop (`pairloop`, above) was slower too.
     - Cheaper boxes change the image: a separable weighting of that 3 x 3 window (the same weights, summed in
       another order), or no box where the art has under two texels a pixel. The user approved trying both.
   - **The cheaper box** (2026-12-07, dev 6337a0cb): **a sprite keeps the client's one bilinear tap until a pixel
     spans two texels** (`client_sprite_mip_box`, `CLIENT_FILTER_MIN_SPRITE_BOX_FOOTPRINT_TEXELS`), for the art, the
     ground, the KR client shadow and the mobiles' frames. Short of two texels the box spans a quarter to three
     quarters of a texel; one tap there is the client's own filter. The land keeps its box (its taps go through a
     bilinear sampler). KR-like, GPU ms of all passes, medians of 3 alternating launches a tree, 1900 x 1000
     orthographic; RADV pixel shaders as above (a statistics launch of each tree at city-britain); pixels changed
     by more than 2 levels against dev (max) in captures of each view:

     | tree | art | ground | KR client shadow | city | mountains | zoom 4.9 | night city |
     |---|---|---|---|---:|---:|---:|---:|
     | dev | 11,744 / 64 / 16 | 8,469 / 56 / 18 | 9,521 / 64 / 16 | 8.62 | 7.99 | 15.68 | 9.05 |
     | no box under two texels (implemented) | 11,748 / 64 / 16 | 8,471 / 56 / 18 | 9,530 / 64 / 16 | -0.56 | -0.22 | -0.05 | -0.66 |
     | pixels changed | | | | 0.039 % (15) | 0.045 % (29) | 0 (1) | 0.026 % (12) |
     | separable 3 x 3 window (rejected) | 11,176 / 64 / 16 | 8,001 / 56 / 18 | 8,989 / 64 / 16 | -0.56 | -0.09 | +0.86 | -0.42 |
     | pixels changed | | | | 14.8 % (57) | 0.000 % (2) | 28.0 % (174) | 12.0 % (52) |

     - Frames: the city 8.80 → 8.47 ms, the night city 13.04 → 11.89, zoom 4.9 unchanged (16.10 against 16.16).
     - **No box under two texels**: its gain is a branch, not fewer instructions. At zoom 1 about half the art's
       pixels skip the box (`boxviz`'s 53 %), so it takes about 40 % of `nobox`'s gain off the city, changing 0.039 %
       of its pixels by more than 2 levels where `nobox` changes 14.8 % by more than 4. Zoom 4.9's art spans 2.5
       texels a pixel and more, so that view keeps every box and every pixel. The pixels over 2 levels are scattered
       along the art's edges (the walls' crenellations, a door, flowers), where the box reached a transparent texel.
     - **The separable window, rejected.** Each screen axis's two taps become three texels a texel axis, weighted
       separably: 9 loads instead of 16, for the same registers. It is exact only where the derivatives follow the
       texel axes and the taps lie within a texel of each other. The ground's world-space texture coordinates turn
       its derivatives 45 degrees in texel space, so its four taps form a diamond that no separable window holds:
       the roofs and the paving change at the city. At zoom 4.9 the taps lie two texels apart and more, the window
       merges their inner texels into the centre one, and 28 % of the view changes. It saves no more than the branch
       at the city and is slower at zoom 4.9.
     - Lossless flips (dev against each option, crops at 2x with |diff| x4 beside) of the city at zoom 1 and of
       Britain at zoom 4.9 are in the study's media folder (the report names it).
     - The harness's full tier against dev (`lr2-dev-full`, run together with the far-zoom level of detail): 82 KR-like
       captures nearer than zoom 20 change by more than 4 levels on 0.002-0.19 % of their pixels, at most 149
       levels on a shop floor's carpet pattern: the sprites' edges and fine detail where the box went. No capture
       of another style changes for it.
   - **The pass at zooms 4.9 to 19** (2026-12-10, release build of dev 12b9d969). Probes of the art shader in
     KR-like, GPU ms of the transparent pass against base, one launch each, 1900 x 1000 orthographic, Britain, after
     the stack cache's fill. Base: 2.12, 4.92 and 5.71 ms at zooms 4.9, 12 and 19 (all passes 13.6, 17.2 and 18.9),
     for 4.2, 5.0 and 4.6 M fragments; the opaque pass, which holds the land, moved by up to 0.6 ms in the probes.

     | Probe | Leaves out of the transparent pass | fragments at zoom 12 | zoom 4.9 | zoom 12 | zoom 19 |
     |---|---|---:|---:|---:|---:|
     | `noshadow` | the KR client shadows | 2.08 M | -0.32 | -1.33 | -1.54 |
     | `notrart` | the art pipeline's cards (the statics') | 2.71 M | -1.45 | -3.00 | -3.19 |
     | `notrfoliage` | the foliage's cards | 0.65 M | -0.05 | -0.87 | -1.28 |
     | `notrflat` | the flat cards: Classic's water and ground diamonds, the EC item surfaces | 0.24 M | -0.36 | -0.82 | -0.54 |
     | `notrsurface` | the EC item surfaces alone | 0.24 M | -0.33 | -0.80 | -0.54 |
     | `notrground` | the ground pipeline's cards | 0.18 M | -0.10 | -0.17 | -0.06 |
     | `trearly` | the art's fragments, discarded on entry | (drawn) | -1.40 | -2.94 | -3.10 |
     | `trlate` | the art's fragments, discarded after the alpha test | (drawn) | -0.26 | -0.75 | -0.82 |
     | `trnofilter` | the client filter of the art and the shadows: one nearest tap (changes the image) | (drawn) | -0.68 | -1.91 | -2.17 |

     - **The art's fragment shader is the cost**, not the rasterizer: discarding every fragment on entry (`trearly`)
       takes as much as drawing none (`notrart`). At zoom 12, 2.2 ms come before the alpha test (`trearly` less
       `trlate`): the instance and the derivatives, the client filter's 16 loads (the box is on at zooms past 2
       texels a pixel), the item surfaces' maps. The fragments kept, shaded and blended, cost 0.75 ms. The client
       filter is about 1.9 ms of the pass with the shadows' (`trnofilter`).
     - **The shadows** cost 1.3-1.5 ms at zooms 12 and 19 for 2.1 M fragments, the art 3.0-3.2 ms for 2.7 M; the
       vertices and the fixed work are about 0.4 ms at zoom 12 and 0.9 at 19.
     - **The EC item surfaces cost 3.3 ns a fragment** at zoom 12 (0.80 ms for 0.24 M), against 0.9 ns for the rest
       of the art. Their maps add two or three taps, and a repeating surface's art wraps the filter's texels
       (`client_tap_texels`, a remainder an axis a tap); which of these dominates was not probed.
     - **An early test saves only where a whole wave leaves.** A wave holds 64 fragments of one draw, which mixes
       cards, their opaque, edge and empty texels. Three early tests, each discarding before the art's filter a
       fragment that the pass would discard after it, measured slower (GPU ms of all passes against the tree without
       them):
       - `eo`: the art's alpha from the hardware's bilinear taps of the same footprint (4 samples where the filter
         loads 16), 1/32 wide of the cutoff: the opaque pass discards what is surely under it, the transparent pass
         what is surely over it. Exact. +0.19, +0.37, +0.73 and +0.84 ms at zooms 1, 4.9, 12 and 19 in KR-like (one
         launch), slower in both passes.
       - `eoz`: `eo`, and the transparent pass discards what those taps find fully transparent (which is not exact,
         within a level): +0.13 to +0.74 ms.
       - The EC item surfaces' and EC item water's alpha before the art's filter: their alpha never reads the art
         (`ec_item_surface_coverage`, the water's bump and fourth map), so both passes could test it first, the
         surface's colour, the art's filter and the water's shading after. Pixel-identical (harness quick tier
         against `gpubake-final-q`: 117 identical, 26 within, 0 changed), art pixel shader 10,013 → 10,270
         instructions, registers and waves unchanged. The transparent pass took 0.02-0.10 ms more in every style
         and view, all passes 0.11-0.22 more in KR-like and -0.10 to +0.20 in UOD-Painterly (medians of two
         interleaved launches, zooms 1, 4.9, 12 and 19): the surfaces are 0.24 M of KR-like's 5.0 M fragments at
         zoom 12, and their waves hold the rest of their cards' art.
     - **The KR client shadow through the hardware's bilinear taps** (`shs`): its alpha alone, 4 samples of the art
       atlas where the filter loads 16 texels, takes 0.19 and 0.16 ms off the pass at zooms 12 and 19, 0.08 at 4.9
       and 0.02 at zoom 1 (one launch). The hardware's weights are 8-bit, so the shadow moves by up to a level, and
       the art atlas has no linear sampler of its own (the probe borrowed the grunge's). Not taken.
     - **Taken: the EC lookups by shift and mask** (`ec_liquid.wesl` `ec_lookup_record`, the pattern of the land's
       page walk and page lookup): every EC lookup is a power of two wide, asserted beside its constant, and a
       repeating liquid's taps wrap with the client filter's one remainder an axis. The art pixel shader 12,468 →
       10,013 instructions, KR-like's client shadow 10,254 → 7,815, the ground 9,838 → 7,114, the land's 1,080-3,220
       fewer, registers and waves unchanged. GPU ms against base, medians of two interleaved launches at zooms 1,
       4.9, 12 and 19: KR-like -0.06 to -0.12 (its transparent pass -0.03 to -0.06), UOD-Painterly -0.01 to -0.14,
       Enhanced 0.00 to -0.07 (transparent -0.03 to -0.09), Classic -0.04 to +0.03. Pixel-identical (harness quick
       tier: 114 identical, 29 within, 0 changed).
     - **Taken, 2026-12-10: the Classic land art lookup the same way** (land/sampling.wesl
       `read_classic_land_art_slot` through `ec_lookup_record`, `CLASSIC_LAND_ART_LOOKUP_WIDTH` asserted a power of
       two). The land pixel shaders lose 140-315 instructions: Classic 23,246 → 22,931, Enhanced 24,022 → 23,870,
       KR-like 31,470 → 31,330 and UOD-Painterly 34,774 → 34,570. Their registers, waves and scratch are unchanged,
       and so are the other pipelines. The harness's quick tier against the build before gives 122 identical, 21
       within and 0 changed. Not timed.
     - What was left was option 3 of hidden_pixel_work.md, the art's and shadows' depth from the vertex and an early
       depth test: `trearly` and `noshadow` bound it at 4.3 ms of this pass at zoom 12. In since 2026-12-17 without
       its strict test ([the art's early depth test](#the-arts-early-depth-test)).
5. **Smaller instances.** Done 2026-12-15.
   - A `SpriteInstance` was 160 B (144 before `art_stats`), read once per quad per pass.
   - Its six small integer fields (`hue_id`, the tie level, `depth_class`, `flat_quad`, `hue_flags`, the KR shadow
     flags) now share one word (`SpriteInstanceBits`, art_bindings.wesl `sprite_*`), and the struct is 128 B.
   - Zoom 50 over Trammel, frame ms, two interleaved launches: Classic 8.0 -> 7.6, KR-like 16.05 -> 15.7, Enhanced
     16.0 -> 15.85, UOD-Painterly 17.0 -> 16.8 (the transparent pass 0.1-0.2 ms less in each). Britain at zoom 1 is
     unchanged in every style (Classic re-timed in three rounds of opposite order). Lossless: the quick tier gives
     120 identical, 32 within, 0 changed. `status.art.digest` hashes the instances' bytes, so its values changed.
6. **Glow entities batched** (CPU; `lightsoff` bounds it). Done 2026-12-17.
   - The 40 000-50 000 client light sprites at zoom 50 were one entity each.
     [bevy_pbr_overhead.md](bevy_pbr_overhead.md) put their cost at about 3.8 ms of CPU a frame in Enhanced by day, with
     none drawn. At night each drawn one cost more: a frame at zoom 50 was bound by the CPU.
   - One entity now draws them from a storage buffer, sorted farthest first as Bevy sorted their entities
     (`light_sprite_draw.rs`, light_sprites.wesl;
     [the night's wiki page](../dev_wiki/rendering/CLIENT_NIGHT_LIGHTING_AND_SHADOWS.md)).
   - Against an entity each, culled to the view (27aa0e65), at the 60 fps cap over Trammel at zoom 50, in the three
     styles with sprites: 4.2-4.7 ms of CPU a frame by day instead of 7.1-7.3, 5.1-5.3 at night instead of 20 (5.4-5.5
     and 6.7-6.8 million instructions instead of 39 and 99).
   - Uncapped, the night's frame there takes 11.5, 12.3 and 14.1 ms instead of 15.1, 16.0 and 17.8 (Enhanced, KR-like,
     UOD-Painterly; three rounds, each paired difference 3.6-3.7 ms within 0.05), with 5.9-6.4 ms of CPU a frame
     instead of 20.6-20.9, and the GPU bounds it. By day there, and in Britain at zoom 1, the frames take the same
     time; by day there the 95th percentile of the frame times is 0.3-0.7 ms higher.
   - The frame in which night falls there took 13-17 ms instead of 47-50, and the one in which day breaks 11-13.5
     instead of 11-18, timed in builds that also had the statics' early depth test. In the builds without it the
     60-70 ms frame of the land textures' check every 5 s ([TODO.md](../TODO.md)) came after every turn and hid them.
     With that check made shorter and without the early depth test (2026-12-20, on battery, two rounds), the frame
     after a turn to night takes 29-32 ms instead of 45-49, and by day 2.3-2.7 ms less CPU a frame.
   - The first light scan reads the 30 textures at once, in 24 ms, where each used to be read as its first light came
     into view.
7. **Classic's transparent pass at zoom 50** (10.8 ms, almost all vertex work).
   - Done 2026-12-14, per art, by a flag the GPU measures from the decoded page
     ([fps_and_cpu_targets.md](fps_and_cpu_targets.md#classics-transparent-pass)).
   - A card whose decoded art has no texel between 0 and the cutoff draws nothing in it.
   - Classic art is binary, but its BC7 pages decode a few ghost texels with a little alpha
     ([atlas_page_compression.md](atlas_page_compression.md)), so skipping is not proven exact. It needs a per-art
     flag from the decoded pages.
   - Items 1 and 2 take most of this pass's cost anyway.
8. **UOD-Painterly's fog**, 1.5 ms at every view: a fullscreen pass of eight fbm evaluations, ALU-bound. No exact
   reduction found: a lower resolution or fewer octaves change the image.
   - Done 2026-12-15, a change to the picture the user accepted: the density is computed at half resolution
     (`fog_density`, one texel per 2x2 pixels) and mixed in per pixel, upsampled bilinearly (`fog_composite`).
   - Fog GPU ms, Britain, two launches alternating: 0.92 -> 0.36 at 1900x1000 (frame 12.2 -> 11.3-11.65), 2.32 ->
     0.91 at 2880x1692 (frame 28.8 -> 27.3-27.7); the Minoc mountains' frame 10.2 -> 9.5-9.6.
   - From zoom 0.5 to 2 a pixel moves by at most 2 levels. At far zooms (20, the wide views) the wisps are a few
     pixels wide and come out softer: a fifth of the pixels move by more than 4 levels, at most 29.
   - Not worth adding: a table of the noise's lattice gradients. It would speed only the density pass, 0.23 ms.

**Not worth doing:**
- **NGG culling** (`RADV_PERFTEST=nggc`, a driver switch): it cuts the clipper's input from 3.24 to 0.7-0.9 M at
  zoom 50 but saves 0.2-1.3 ms.
- **Culling off-screen triangles earlier in the shader:** moving 1.1 M off-screen triangles into the rasterizer
  (`offscreen`) costs at most 0.5 ms, so rejecting them is already cheap.
- **Fewer vertices per card:** the quads run 4.0 vertex invocations each already.
- **A level of detail at zoom 50:** not pixel-exact, cards there are about 1 px.

## Frame and GPU time

Frame ms (spread of the two launches) / sum of the passes' GPU ms / GPU busy. The views: city-britain (1, 1496, 1628,
10), land-mountains (2542, 488, -5), dagger-isle-snow (4086, 590, 0) and city-britain-night at zoom 1; zoomout-britain,
Britain at zoom 4.9; trammel-overview (2550, 2025, 0) at zoom 50. The night and perspective views are timed in the
three EC styles only.

| View | Classic | Enhanced | KR-like | UOD-Painterly |
|---|---:|---:|---:|---:|
| city-britain | 5.7 (0.1) / 3.7 / 72 % | 9.2 (0.2) / 8.7 / 98 % | 16.4 (1.3) / 15.7 / 98 % | 21.0 (1.7) / 20.4 / 99 % |
| land-mountains | 5.5 (0.1) / 3.5 / 71 % | 10.1 (0.2) / 9.6 / 98 % | 12.8 (0.8) / 12.1 / 98 % | 21.2 (1.1) / 20.4 / 99 % |
| dagger-isle-snow | 5.2 (0.0) / 2.9 / 65 % | 9.5 (0.0) / 9.0 / 98 % | 8.6 (0.2) / 8.1 / 97 % | 16.3 (0.9) / 15.6 / 98 % |
| city-britain-night | - | 11.8 (1.8) / 9.5 / 94 % | 18.4 (1.2) / 16.9 / 100 % | 23.3 (1.5) / 21.5 / 99 % |
| city-britain, perspective | - | 12.9 (0.2) / 12.4 / 98 % | 16.2 (0.1) / 15.6 / 98 % | 28.2 (0.1) / 27.6 / 99 % |
| zoomout-britain (4.9) | 6.8 (0.4) / 5.3 / 83 % | 36.6 (0.1) / 36.0 / 99 % | 44.3 (1.1) / 43.7 / 100 % | 59.8 (2.3) / 59.1 / 100 % |
| trammel-overview (50) | 33.5 (0.4) / 25.9 / 74 % | 65.5 (0.3) / 56.8 / 90 % | 65.6 (0.2) / 60.2 / 92 % | 68.2 (0.1) / 61.3 / 92 % |

Classic's GPU is 65-83 % busy. At zoom 1 and 4.9 its frame does not follow its GPU time; at zoom 50 it does in part
(`vertexid` takes 8.5 ms off it). The EC styles are GPU-bound except at zoom 50, where 5-9 ms of each frame is not
GPU time.

### Per pass

GPU ms, views summed; the fragments are per screen pixel. "Fog" is UOD-Painterly's fog post-process.

| View | Style | opaque | transparent | light scene | light sprites | night composite | upscaling | fog | frags/px opaque + transparent |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| city-britain | Classic | 2.76 | 0.48 | - | - | - | 0.41 | - | 3.5 + 3.0 |
| city-britain | Enhanced | 7.64 | 0.65 | - | - | - | 0.41 | - | 2.7 + 2.0 |
| city-britain | KR-like | 10.95 | 4.25 | - | - | 0.11 | 0.37 | - | 2.6 + 3.1 |
| city-britain | UOD-Painterly | 17.14 | 1.31 | - | - | - | 0.39 | 1.51 | 2.6 + 2.8 |
| land-mountains | Classic | 2.84 | 0.23 | - | - | - | 0.42 | - | 2.2 + 1.4 |
| land-mountains | Enhanced | 8.73 | 0.45 | - | - | - | 0.37 | - | 1.9 + 1.1 |
| land-mountains | KR-like | 10.11 | 1.47 | - | - | 0.11 | 0.34 | - | 1.9 + 1.5 |
| land-mountains | UOD-Painterly | 17.96 | 0.56 | - | - | - | 0.37 | 1.51 | 1.9 + 1.3 |
| dagger-isle-snow | Classic | 2.59 | - | - | - | - | 0.30 | - | 1.0 + 0.0 |
| dagger-isle-snow | Enhanced | 8.65 | - | - | - | - | 0.29 | - | 1.0 + 0.0 |
| dagger-isle-snow | KR-like | 7.66 | - | - | - | 0.09 | 0.29 | - | 1.0 + 0.0 |
| dagger-isle-snow | UOD-Painterly | 13.74 | - | - | - | - | 0.30 | 1.49 | 1.0 + 0.0 |
| city-britain-night | Enhanced | 7.56 | 0.67 | 0.34 | 0.10 | 0.19 | 0.56 | - | 2.7 + 2.0 |
| city-britain-night | KR-like | 11.29 | 4.46 | 0.36 | 0.10 | 0.17 | 0.49 | - | 2.6 + 3.1 |
| city-britain-night | UOD-Painterly | 17.38 | 1.35 | 0.35 | 0.10 | 0.18 | 0.52 | 1.54 | 2.6 + 2.7 |
| city-britain, perspective | Enhanced | 11.38 | 0.57 | - | - | - | 0.41 | - | 3.0 + 2.0 |
| city-britain, perspective | KR-like | 13.52 | 1.61 | - | - | 0.12 | 0.37 | - | 3.0 + 3.1 |
| city-britain, perspective | UOD-Painterly | 24.61 | 1.09 | - | - | - | 0.39 | 1.46 | 3.0 + 2.8 |
| zoomout-britain | Classic | 4.10 | 0.71 | - | - | - | 0.44 | - | 3.2 + 2.2 |
| zoomout-britain | Enhanced | 34.48 | 1.04 | - | - | - | 0.43 | - | 2.6 + 1.6 |
| zoomout-britain | KR-like | 38.88 | 4.22 | - | - | 0.18 | 0.38 | - | 2.6 + 2.2 |
| zoomout-britain | UOD-Painterly | 55.07 | 2.05 | - | - | - | 0.43 | 1.47 | 2.6 + 1.9 |
| trammel-overview | Classic | 14.64 | 10.82 | - | - | - | 0.42 | - | 1.2 + 0.2 |
| trammel-overview | Enhanced | 46.03 | 10.38 | - | - | - | 0.40 | - | 1.2 + 0.2 |
| trammel-overview | KR-like | 49.42 | 10.21 | - | - | 0.16 | 0.34 | - | 1.2 + 0.2 |
| trammel-overview | UOD-Painterly | 49.19 | 10.15 | - | - | - | 0.42 | 1.46 | 1.2 + 0.2 |

Every other span (Bevy's preprocessing, bin unpacking, uniform allocation, the 2D opaque pass, the empty shadow
views) is under 0.05 ms in total. The night light scene, its deferred sprites and the composite cost 0.6-0.7 ms of
GPU together.

### Geometry at far zoom

Counts per frame, millions; "clipper out" is the triangles the clipper passes on, so the off-screen share is
1 - out / in.

| View | Style | pass | ms | vertices | clipper in | clipper out | fragments |
|---|---|---|---:|---:|---:|---:|---:|
| zoomout-britain | Classic | opaque | 4.10 | 0.26 | 0.15 | 0.09 | 6.04 |
| zoomout-britain | Classic | transparent | 0.71 | 0.22 | 0.11 | 0.07 | 4.11 |
| zoomout-britain | Enhanced | opaque | 34.48 | 0.26 | 0.15 | 0.09 | 4.89 |
| zoomout-britain | KR-like | opaque | 38.88 | 0.26 | 0.15 | 0.09 | 4.89 |
| zoomout-britain | KR-like | transparent | 4.22 | 0.43 | 0.21 | 0.16 | 4.17 |
| zoomout-britain | UOD-Painterly | opaque | 55.07 | 0.26 | 0.15 | 0.09 | 4.89 |
| trammel-overview | Classic | opaque | 14.64 | 6.56 | 3.24 | 1.36 | 2.31 |
| trammel-overview | Classic | transparent | 10.82 | 6.53 | 3.21 | 1.35 | 0.41 |
| trammel-overview | Enhanced | opaque | 46.03 | 6.55 | 3.24 | 1.36 | 2.22 |
| trammel-overview | Enhanced | transparent | 10.38 | 6.53 | 3.21 | 1.35 | 0.32 |
| trammel-overview | KR-like | opaque | 49.42 | 6.55 | 3.24 | 1.36 | 2.22 |
| trammel-overview | UOD-Painterly | opaque | 49.19 | 6.55 | 3.24 | 1.36 | 2.22 |

The other styles' transparent passes at zoom 50 match Enhanced's (10.2 ms, same counts): no shadow card is drawn at
zoom 50, while at zoom 4.9 KR-like and UOD-Painterly draw one per card (0.43 M vertices against 0.22 M).

At zoom 50 each pass runs 4.0 vertices per quad (1.64 M quads), so the post-transform reuse is already complete; 58 %
of the triangles fall outside the view, and each pass shades only 0.3-0.4 M art fragments.

### What each layer costs

GPU ms saved in the opaque + the transparent pass (frame ms saved), the baseline median minus the probe's one
launch. Negative is slower.

| Probe | View | Classic | Enhanced | KR-like | UOD-Painterly |
|---|---|---:|---:|---:|---:|
| noland | city-britain | 1.2 + 0.0 (0.2) | 6.1 + 0.0 (3.4) | 6.6 + -0.1 (6.9) | 14.6 + -0.0 (13.6) |
| noland | zoomout-britain | 2.4 + 0.0 (0.5) | 32.7 + -0.0 (29.7) | 34.7 + -0.4 (34.6) | 52.3 + -0.1 (50.6) |
| noland | trammel-overview | 3.4 + 0.0 (2.9) | 35.2 + 0.3 (28.3) | 38.3 + 0.0 (28.4) | 38.1 + -0.0 (30.9) |
| staticsoff | city-britain | -0.1 + 0.5 (0.4) | -2.8 + 0.6 (-2.1) | - | - |
| staticsoff | zoomout-britain | 0.7 + 0.7 (0.9) | 1.1 + 1.0 (2.2) | - | - |
| staticsoff | trammel-overview | 10.0 + 10.5 (24.8) | 10.2 + 10.0 (28.7) | - | - |
| noart | city-britain | -0.3 + 0.4 (0.1) | -2.8 + 0.6 (-2.3) | 1.3 + 4.2 (5.6) | -4.6 + 1.2 (-3.4) |
| noart | zoomout-britain | 0.6 + 0.4 (0.5) | 0.9 + 0.8 (1.6) | 3.9 + 3.7 (7.7) | 2.6 + 1.5 (4.2) |
| noart | trammel-overview | 1.7 + 1.7 (3.8) | 1.6 + 1.3 (1.7) | 1.1 + 1.1 (1.4) | 0.7 + 1.0 (2.8) |
| artdiscard | city-britain | -0.3 + 0.3 (-0.0) | -2.9 + 0.5 (-2.4) | - | - |
| artdiscard | zoomout-britain | 0.4 + 0.4 (0.4) | 0.8 + 0.7 (1.6) | - | - |
| artdiscard | trammel-overview | 0.7 + 0.7 (1.6) | 1.0 + 0.6 (0.9) | - | - |
| vertexid | city-britain | 0.1 + 0.0 (0.2) | 0.0 + 0.0 (0.1) | - | - |
| vertexid | zoomout-britain | 0.2 + 0.1 (0.5) | 0.2 + 0.1 (0.3) | - | - |
| vertexid | trammel-overview | 3.7 + 3.6 (8.5) | 3.6 + 4.2 (6.3) | - | - |
| artattrs | city-britain | 0.0 + 0.2 (0.0) | 1.2 + 0.4 (1.7) | - | - |
| artattrs | zoomout-britain | 0.3 + 0.3 (0.5) | 0.6 + 0.6 (1.2) | - | - |
| artattrs | trammel-overview | 4.2 + 4.1 (9.8) | 2.4 + 2.8 (6.5) | - | - |
| noshadow | city-britain | - | - | 0.7 + 0.5 (1.3) | 0.7 + 0.2 (1.0) |
| noshadow | city-britain-night | - | - | 0.8 + 0.5 (1.1) | 0.8 + 0.2 (1.0) |
| noshadow | zoomout-britain | - | - | 0.7 + 0.4 (0.9) | 0.6 + 0.2 (0.9) |
| noshadow | trammel-overview | - | - | 0.4 + 0.2 (0.2) | 0.1 + 0.2 (0.7) |
| lightsoff | city-britain-night | - | 0.0 + 0.0 (1.2) | - | - |
| lightsoff | trammel-overview | - | 0.4 + 0.2 (0.5) | - | - |
| offscreen | zoomout-britain | 0.1 + 0.0 (0.5) | -0.3 + -0.0 (0.1) | - | - |
| offscreen | trammel-overview | -0.2 + -0.2 (-0.5) | -0.5 + -0.0 (-0.3) | - | - |
| nggc | city-britain | 0.1 + 0.0 (0.2) | 0.2 + 0.0 (0.2) | 0.7 + 0.2 (1.0) | 0.8 + 0.1 (0.8) |
| nggc | zoomout-britain | 0.1 + 0.0 (0.4) | 0.0 + 0.0 (-0.1) | 0.6 + 0.1 (0.6) | 0.5 + 0.0 (0.6) |
| nggc | trammel-overview | 0.2 + 0.2 (0.2) | 0.2 + 0.7 (0.7) | 0.7 + 0.6 (0.8) | 0.6 + 0.4 (2.4) |

`staticsoff` and `lightsoff` compare samples of the same launch before and after the toggle, not against the
baseline. At night, `lightsoff`'s GPU saving (0.5 ms) is outside the two passes, in the light scene and its sprites.

- **Probe noise.** In KR-like and UOD-Painterly every probe launch, including `nggc` and `noshadow`, which leave the
  opaque pass alone at zoom 1, came out 0.4-0.8 ms below the baseline's opaque pass. Savings under about 1 ms in
  those two styles are noise.
- **What hides the land.** Without the art (`noart`, `artdiscard`, `staticsoff`), the land shades the pixels the
  opaque statics covered: 1.2 M land fragments become 1.9 M in the city, and Enhanced's opaque pass grows by
  2.8 ms. That is option 1 of hidden_pixel_work.md at work.
- **Art fragments against art vertices at zoom 50.**
  - `artdiscard` (the art's pixel shaders return at once) saves only 0.6-1.0 ms a pass.
  - `noart` (no art fragment at all) leaves the transparent pass at 9.1-9.2 ms of pure vertex work.
  - `vertexid` alone takes 3.6-4.2 ms a pass off that.
- **`artattrs` is an upper bound.** Its constant outputs let the compiler drop the work and instance loads behind
  them in the vertex shader, and fold them into the fragment shader; the image changes.

### Compiler statistics

RADV's report per pipeline (gfx1150, wave64 pixel shaders; `instr` counts the binary's instructions, not executed
ones). Every style draws the art, ground and land with the same pipelines; the shading mode is a uniform. The art
pipeline is compiled twice (opaque and transparent blend states), three times in UOD-Painterly (projected shadows).

| Pipeline | Vertex shader: instr / VGPRs / waves, inputs/outputs | Pixel shader: instr / VGPRs / waves | Pixel shader code, spills |
|---|---|---|---|
| Art (`art/main.wesl`) | 832 / 48 / 20, 2/7 | 14 287 / 64 / 16 | 75 kB |
| Ground (`art/ground.wesl`) | 355 / 32 / 32, 2/6 | 10 890 / 64 / 16 | 57 kB |
| Land (`land/main.wesl`) | 7 997 / 48 / 20, 2/4 | 80 541 / 168 / 6 | 418 kB; 124 SGPRs spilled, 44 kB scratch |
| KR client shadow | 750 / 40 / 24, 2/5 | 12 084 / 64 / 16 | 64 kB |
| Glow (static lights) | 140 / 32 / 32, 3/3 | 2 717 / 72 / 14 | 15 kB |
| Night light scene | 629 / 40 / 24, 2/4 | 2 148 / 40 / 24 | 11 kB |
| Fog (UOD-Painterly) | 54 / 16 / 32 | 1 641 / 32 / 32 | 8 kB |

The mobiles' art pipeline did not compile in the statistics launch of mobiles-planter;
[mobile_animation_motion.md](mobile_animation_motion.md) has its figures. The land's pixel shader (418 kB of code,
many times the instruction cache, and 6 waves a SIMD) is the land registers work's subject. The art vertex shader
reads two of its five vertex attributes (position and uv_b) and writes 12 outputs, packed into 7 attribute slots.

## Far zoom

2026-12-07, on e3c5a188. The question: why does an EC land fragment cost 3-4 times as much zoomed out as at zoom 1
([bottom line](#bottom-line)), and what comes off while keeping every pixel? Timed as above, in Enhanced and
UOD-Painterly, on the opaque pass, which draws the land. The baseline is the median of two launches; each probe is one
launch.

**The cause: the EC terrain stack cache missed.**
- The land's pixel shader composes an EC fragment from its ownership stack: the materials whose original 32 x 32 masks
  cover it, in pass order, with their alphas.
- `coverage/cache/runtime.rs` bakes the stacks of whole 32 x 32-tile chunks on the CPU into a texture array, one layer
  (a slot) per chunk.
- A fragment whose chunk has no slot rebuilds its stack in the shader (`ec_terrain_stack_uncached`): 16 cells'
  metadata and coverage records, the edge membership checks, an insertion sort and two private arrays of 17. Then it
  composes the stack.
- The cache held 16 slots, the 4 x 4 chunks around the view's centre. That is all of a zoom 1 view. At zoom 4.9 the
  view shows about 68 chunks, and at zoom 50 about 4 800.
- The misses, as the `missmark` probe paints them in captures of Enhanced: none at zoom 1, 34.9 % of the frame at
  zoom 4.9 and 89.0 % at zoom 50 (nearly all its EC land; the rest is sea and land that never blends).

**Attribution.** Opaque-pass GPU ms saved against the baseline (frame ms saved in brackets); negative is slower. The
baseline row gives the times themselves. All probes but `nocache` change the image.

| Probe | Enhanced zoom 1 | Enhanced 4.9 | Enhanced 50 | UOD-Painterly 1 | UOD-Painterly 4.9 | UOD-Painterly 50 |
|---|---:|---:|---:|---:|---:|---:|
| baseline (ms) | 7.6 (9.1) | 34.5 (36.5) | 46.0 (65.4) | 16.4 (20.2) | 54.5 (59.2) | 49.4 (68.1) |
| `missmark` | 0.0 (-0.2) | 25.3 (25.4) | 32.0 (27.9) | -0.1 (-0.1) | 38.4 (38.3) | 36.7 (30.7) |
| `misscheap` | 0.0 (-0.1) | 13.9 (13.9) | 27.0 (27.6) | -0.1 (0.2) | 20.2 (20.2) | 28.9 (22.5) |
| `nocache` | -13.9 (-14.2) | -9.2 (-9.3) | -0.2 (0.3) | -14.0 (-14.1) | -8.7 (-8.7) | 0.8 (0.6) |
| `texnear` | -0.2 (-0.3) | 5.8 (5.7) | 3.1 (5.4) | -0.1 (-0.2) | 8.9 (8.8) | 3.6 (2.6) |
| `blocksnap` | 0.4 (0.4) | 6.3 (6.3) | 6.1 (5.5) | 1.1 (1.3) | 12.5 (12.5) | 8.8 (8.6) |

The probes, each a patch of the land shader:

| Probe | What it changes |
|---|---|
| `missmark` | a miss returns magenta at once: everything a miss costs |
| `misscheap` | a miss draws its own tile in one uncomposed pass, as with the EC transitions off: the lead pass, which blends the eight neighbours' materials (`blend_ec_terrain_transitions`) |
| `nocache` | the cache never hits: every EC fragment rebuilds its stack (same image) |
| `texnear` | the land's texture coordinates are pulled toward their slot's origin by the zoom, so neighbouring pixels read neighbouring texels as at zoom 1; every instruction stays |
| `blocksnap` | every pixel of an 8 x 8 block shades its block's first pixel's world point: no divergence within a wave, and every read shared |

**The five hypotheses.**
1. **Cache misses: the cause.** The misses take 70-74 % of the opaque pass at zoom 4.9 and 50 in both styles. A
   rebuilt stack costs about three times a cached one at any zoom: `nocache` adds 14 ms at zoom 1. Zoomed out, most
   fragments rebuilt.
2. **Texture footprint: real, second.** The land page atlas has one mip level (`land/texture_array.rs`), so at zoom
   4.9 neighbouring pixels read texels 4.9 times as far apart as at zoom 1. Pulling them together (`texnear`) saves 5.8-8.9 ms at zoom 4.9
   and 3.1-3.6 ms at zoom 50. A mip chain would take most of that, but it changes the image (the far land averaged
   instead of point-sampled) and adds a third to the atlas's VRAM: not exact.
3. **Divergence: second order.** `blocksnap` removes the divergence within a wave and shares every read. Beyond what
   `texnear` saves, it saves 0.5 ms (Enhanced) and 3.6 ms (UOD-Painterly) at zoom 4.9, and 3.0 and 5.2 ms at zoom
   50. That bounds the divergence together with the locality of the other reads: metadata, coverage records, slots.
4. **Instruction cache: not separable.** The land's pixel shader is 418 kB, many times the instruction cache, at
   every zoom. A miss runs the reconstruction's code besides the composition's, but no probe removes one without the
   other's work.
5. **Neighbour reads: part of a miss.** A rebuild reads 16 cells' metadata and coverage records, and up to three
   exterior cells more for an edge cell of a positive-exponent mask. The uncomposed path reads eight neighbours'
   materials instead: `misscheap` still costs 11.4 ms of the 25.3 at zoom 4.9 (Enhanced). A cached fragment reads
   its slot: two texels a layer.

**The fix: cache the chunks the view shows** (exact; `coverage/cache/runtime.rs`, 6f111f5f).
- `desired_chunks` projects each chunk's ground (its rectangle at the map's lowest and highest land) into the view.
  It takes the chunks the view shows, nearest its centre first, then the ring around them, which it shows next when
  it moves.
- The slots grow in steps of 16 until they hold every chunk the view shows, up to 128. A near view keeps the 16 it
  always had (9.5 MB of VRAM); zoom 4.9 holds about 80, and 128 (76 MB) is every chunk a 1920 x 1080 view shows out to
  zoom 7. A farther view caches the chunks nearest its centre, and the others rebuild as before. The texture does
  not shrink when the view comes back in.
- A bake is written into its own layer from the render world (`sys_render_upload`). Before, every bake re-uploaded
  the whole image, 9.5 MB at 16 slots, and the main world kept a copy of it; now it keeps none. Growing the texture
  copies the layers baked before (Bevy's `copy_on_resize`).
- A slot is checked against the land atlas again only when the atlas changed cells of its halo
  (`TileAtlas::changed_cells_after`, as the statics cache does): a far view holds many slots, and the atlas changes
  with every page it streams.
- The shader bounds a slot by the texture's layers (`textureNumLayers`) instead of a constant.

Before and after, ms, medians of two launches each (the two launches of the fix differ by 0.3 ms at most):

| View | Enhanced opaque | Enhanced frame | UOD-Painterly opaque | UOD-Painterly frame |
|---|---:|---:|---:|---:|
| city-britain (1) | 7.6 / 7.6 | 9.1 / 9.1 | 16.4 / 16.5 | 20.2 / 20.3 |
| zoomout-britain (4.9) | 34.5 / 14.6 | 36.5 / 16.7 | 54.5 / 32.1 | 59.2 / 36.8 |
| trammel-overview (50) | 46.0 / 45.6 | 65.4 / 65.2 | 49.4 / 49.0 | 68.1 / 68.1 |

- **Exact.** Captures of the three views in all four styles (`hp_identity.py`) are pixel-identical to the
  baseline's, but for 1 level on at most 0.001 % of the pixels (KR-like and UOD-Painterly at zoom 4.9, run-to-run
  noise). The regression harness's full tier against dev's (`lr2-dev-full`, f249eccb): 671 captures identical, 97
  within tolerance, none changed. The few rows over 2 levels (up to 11, on at most 0.01 % of their pixels) are the
  night perspective draw-order views: they differ as much between two captures of dev, or are unstable in dev's own
  capture.
- **What is left at zoom 4.9.** No fragment misses there now: `missmark` on the fix paints 0.00 % of the frame. The
  opaque pass still costs twice as much per shaded fragment as at zoom 1 (3.0 against 1.5 ns in Enhanced, the
  statics included), and the texture footprint accounts for most of the gap (hypothesis 2).
- **Zoom 50 is unchanged.** 128 slots cover under 3 % of its chunks: 86.9 % of the frame still misses, against
  89.0 %. Every slot is 591 kB however few layers its cells hold, so the cache cannot reach that view.

**On the land shader at 8 waves** (dev 535d880d, 5c2bf266's shader; the fix rebased onto it, one launch each). The
packed cache location (`EcTerrainCache.location`) takes 7 bits for the slot, enough for 128. The land pixel shader's
register demand does not move: the probe of [shader_compile_progress.md](shader_compile_progress.md#the-land-pipeline-at-8-waves)
reports 121 VGPRs before scheduling, 128 allocated and 8 waves for dev, for the fix (12 instructions more) and for
the level of detail below (81 more). Opaque pass ms (frame ms):

| Build | Enhanced zoom 1 | Enhanced 4.9 | Enhanced 50 | UOD-Painterly 1 | UOD-Painterly 4.9 | UOD-Painterly 50 |
|---|---:|---:|---:|---:|---:|---:|
| dev | 6.0 (7.6) | 22.1 (24.1) | 22.4 (37.6) | 15.7 (19.4) | 44.5 (48.9) | 25.9 (40.0) |
| the fix | 6.0 (7.6) | 11.7 (13.7) | 21.8 (37.8) | 15.7 (19.5) | 31.4 (35.9) | 25.1 (38.2) |
| the fix with `missmark` | 6.0 (7.5) | 11.7 (13.7) | 6.7 (35.9) | 15.6 (19.4) | 31.1 (35.7) | 5.8 (42.3) |
| the fix with the level of detail | 5.9 (7.6) | 11.6 (13.6) | 15.9 (37.3) | 15.7 (19.4) | 31.2 (35.9) | 17.2 (37.3) |

- The 8 waves cut what the misses cost at zoom 4.9 from 19.9 to 10.4 ms (Enhanced) and from 22.4 to 13.1 ms
  (UOD-Painterly), but they were still 47 % and 29 % of its opaque pass: the fix takes that much off it, and off
  the frame.
- At zoom 50 the misses still cost 15.1 ms of GPU in Enhanced and 19.3 in UOD-Painterly (`missmark`), but the frame
  is the CPU's now: 36-42 ms however little the GPU does, with the GPU busy 65-77 % of the time on dev and the fix.
- **Exact here too.** Captures of the three views in all four styles (`hp_identity.py`), the fix against dev: no
  pixel changed by more than 2 levels, at most 1 level on 0.001 % (KR-like and UOD-Painterly at zoom 4.9). The
  regression harness's quick tier against dev's (`lr2-dev-quick`): 103 captures identical, 24 within tolerance, none
  changed; over 2 levels only the night draw-order view at zoom 20, unstable in this capture.

**The far-zoom level of detail** (proposed 2026-12-06, approved by the user and made real 2026-12-07 on dev
6337a0cb; it changes the image).
- **The change.** Beyond zoom 20 (`EC_STACK_MAX_ZOOM`, `land/coverage.wesl`), where a tile spans two pixels or less,
  every EC land fragment draws its own material alone, as a composed stack of one layer: no slot read, no rebuild.
  It must not take the uncomposed lead pass instead: that one blends the eight neighbours' materials, and
  `misscheap` shows it costs nearly as much as a rebuild. The shader skipped the cache lookup in `land_color` and
  gave `compose_land_uncached` the one-layer stack, so it added no call of `compose_land`.
- **Half the far frame was that stack's array** (2026-12-17). `compose_land_uncached` keeps its stack, 17 layers, in
  scratch memory, and every land fragment cleared all of it to fill one layer. The one layer now goes through the
  cached call instead: its location is the tile's payload (`ec_terrain_single_cache`), which `ec_single_layer` makes
  the layer of again, with no array. Trammel at zoom 50 by day (trammel-overview), frame ms, means of 3 interleaved
  launches each, dev 25f2dd82 → the change: Enhanced 15.80 → 7.94, KR-like 16.62 → 8.52, UOD-Painterly 19.34 → 9.95;
  Classic, which draws no EC land, 7.29 → 7.33 (within the launches' spread). No pixel moves: not in the
  harness's quick tier and its far and night views (251 captures), nor in 96 more of five places (a bay, a river, a
  mine's mouth with its cave dimmed, a dungeon, a lava field) at zooms 20.25, 25 and 35 in the four styles, the bay in
  perspective too.
- **The cache stops at the same zoom.** `coverage/cache/runtime.rs` has the same constant (a unit test reads the
  shader's) and beyond it bakes, checks and uploads nothing. It keeps its slots but unpublishes them: the scene
  uniform's zoom follows the camera's only in steps over 0.1, so the shader may still read the cache just past
  zoom 20, and it must find no slot the cache has stopped checking. Back inside, the atlas's changes meanwhile are
  checked as every frame's are before a slot is published again, and the chunks without one rebuild in the shader.
  Zooming out to 30, moving 500 tiles and coming back to 4.9 and 1 gives dev's captures exactly.
- **Gain at zoom 50.** trammel-overview, GPU ms of all passes (of the opaque pass), frame ms and GPU busy, medians
  of 3 alternating launches a build, dev → the level of detail:

  | Style | GPU | frame | busy |
  |---|---:|---:|---:|
  | Classic | 8.22 (5.42) → 8.20 (5.39) | 13.7 → 12.6 | 63 → 62 % |
  | Enhanced | 25.46 (22.02) → 18.69 (15.24) | 37.7 → 37.2 | 64 → 48 % |
  | KR-like | 27.34 (23.89) → 20.21 (16.81) | 39.5 → 37.5 | 68 → 52 % |
  | UOD-Painterly | 30.05 (25.15) → 21.54 (16.68) | 39.4 → 37.4 | 76 → 55 % |

  The EC styles' GPU loses 6.8-8.5 ms, but the frame stays the CPU's, about 37 ms. Classic, with its own sources,
  draws no EC land. Zoom 4.9 (the control) is within 0.1 ms in every style.
- **The image.** At zoom 50 (trammel-overview) 3.8 % of the frame changes by more than 2 levels in Enhanced (at
  most 168 levels), 3.5 % in KR-like (105) and 3.9 % in UOD-Painterly (189); Classic with its own sources does not
  change. Nearer, more of the frame is borders: a sweep over Britain changes 9.1 % at zoom 20.25, falling to 8.3 %
  at 24, and is pixel-identical to dev from 16 to 20. The changes run along every border between materials.
  One-tile-wide features lose the blend that spilled over their neighbours and widened them: roads, paths, streams
  and shores come out thinner and fainter. A lossless video of that sweep from zoom 18 to 22 in Enhanced, dev
  beside the level of detail, is in this work's media folder, the flips of 2026-12-06 in the far-zoom study's
  (the report names both).
- **The harness's full tier** against dev (`lr2-dev-full`, run together with item 4's cheaper KR-like box): 41
  captures beyond zoom 20 change, by more than 4 levels on 2.5-6.7 % of their pixels: the five zoom 50 views in
  every style that draws the EC land, Classic with EC sources included. No capture at zoom 20 or nearer changes
  for it.

### Packed pages

2026-12-09, on dev 0898805c. The fix's 128 slots held the 128 chunks nearest the centre of a zoom 12 view's
about 470, and a third of that frame missed: 9.6 of its 18.9 ms of GPU in Enhanced. Every slot took 591 kB, however
few layers its chunk held. The cache now packs the stacks ([ec_terrain_stack_cache.md](ec_terrain_stack_cache.md)):
- A chunk's stacks fill 64 KiB pages of a 2D array of 1024 x 1024 RGBA32Uint layers, 256 pages a layer: its headers,
  its guard and the layers its first page has room for, the others in more pages. A layer is one texel instead of
  two: its four corners' alphas are 2-bit codes (none, the material's cardinal or diagonal byte, owned), which the
  shader normalizes as the uncached path does (since 2026-12-10 the bytes themselves, [alpha bytes](#alpha-bytes)).
  Most chunks take one page, Britain's views 1-29 % more pages than chunks; a 16-material checkerboard takes the
  most, five.
- The texture grows by whole layers (16 MiB) to the pages the view needs, within the graphics setting
  `ec_terrain_cache_mib` (default 256 MiB, 4,096 pages), and gives the top layers back 5 s after the view needs
  fewer. A view that needs more than the budget caches the chunks nearest its centre.

Total GPU ms of all passes (frame ms), before → after, means of two interleaved launches each, 1900 x 1000, after
the cache filled; dev's `BAKES_PER_FRAME` of 2 kept:

| Style | city-britain (1) | zoomout-britain (4.9) | zoom12-britain (12) | zoom19-britain (19) |
|---|---:|---:|---:|---:|
| Classic | not run | 3.43 → 3.43 (4.75 → 4.69) | 4.65 → 4.63 (6.31 → 6.22) | 5.17 → 5.17 (6.73 → 6.75) |
| Enhanced | 4.06 → 4.19 (4.69 → 4.80) | 8.47 → 8.67 (9.01 → 9.24) | 17.41 → 9.51 (18.00 → 10.35) | 23.21 → 10.34 (23.87 → 11.29) |
| KR-like | 6.58 → 6.75 (7.18 → 7.36) | 13.82 → 14.31 (14.56 → 14.87) | 25.29 → 17.26 (26.03 → 18.08) | 32.90 → 19.29 (33.54 → 20.35) |
| UOD-Painterly | 12.67 → 12.90 (13.39 → 13.61) | 24.71 → 25.00 (25.44 → 25.86) | 26.02 → 18.02 (26.77 → 18.83) | 31.99 → 19.01 (32.46 → 20.07) |

| View | chunks cached, before → after | pages | layers (MiB) | texture before |
|---|---:|---:|---:|---:|
| city-britain (1) | 16 → 34 | 43-44 | 1 (16) | 9.5 MB |
| zoomout-britain (4.9) | 80 → 131 | 140-142 | 1 (16) | 47 MB |
| zoom12-britain (12) | 128 → 468 | 477-479 | 2 (32) | 76 MB |
| zoom19-britain (19) | 128 → 969 | 979-981 | 4 (64) | 76 MB |

- **Zooms 12 and 19** lose 7.9-8.0 and 12.9-13.6 ms of GPU in the EC styles: every chunk the view shows is cached,
  none overflows. Enhanced's zoom 12 frame goes from 18.0 to 10.4 ms, its zoom 19 one from 23.9 to 11.3.
- **Zooms 1 and 4.9 cost 0.13-0.49 ms more** in the EC styles, where both builds cache every chunk the view shows: a
  hit's own cost. The land pixel shaders take about 350 instructions more (Enhanced's 25,121 → 25,475,
  UOD-Painterly's 37,919 → 38,268), with the same 128 or 96 VGPRs, waves (8 and 10) and scratch (RADV's statistics,
  `RADV_DEBUG=shaderstats`): the alpha codes' decode and the pages' addressing, split since: the decode's
  ([alpha bytes](#alpha-bytes)).
- **Filling** takes longer: two bakes a frame, so it follows the frame rate. The cached chunks stop changing 1.8 s
  after the view arrives at zoom 12 and 3.0 s at zoom 19 in Enhanced, 3.0 and 4.8 s in KR-like and UOD-Painterly
  (0.1-0.4 s for the slots' 128 before); meanwhile the chunks not yet baked miss as before.
- **VRAM.** The texture is 16, 16, 32 and 64 MiB at the four views; sysfs's VRAM, 3.0-3.6 GB with the desktop's,
  varies more between launches than that. GTT stays at 464-474 MiB, within 0.1-4.7 MiB of before: no spill.
- **Exact.** Captures of the four views in the EC styles and of zooms 4.9-19 in Classic, after the fill, are
  identical to before's or within 1 level, as two launches of before are. One capture of UOD-Painterly at zoom 19
  differs on 10 pixels (4 by up to 72 levels), triangle edges in the grass; the other launch of the same build is
  identical to before's.
- **One page a chunk, the rest uncached** (the design first approved) was measured too: its zoom 4.9 cost 4.0-4.6
  ms more than before, for the 9-11 dense chunks near the centre that overflowed their page and missed. Enhanced
  took 10.49 ms at zoom 12 and 10.99 at 19 with it, against 9.51 and 10.34 with the further pages.

### Baking on the GPU

2026-12-10, f3112c60 (the CPU bake, two chunks a frame) against the GPU bake: a compute pass runs the land's own
builder of a corner's stack (land/coverage_bake.wesl, coverage.wesl `ec_terrain_corner_stack`), 16 chunks a frame, a
256-thread workgroup a chunk. Total GPU ms of all passes (frame ms), before → after, means of two interleaved launches
each, 1900 x 1000, after the cache filled:

| Style | city-britain (1) | zoomout-britain (4.9) | zoom12-britain (12) | zoom19-britain (19) |
|---|---:|---:|---:|---:|
| Classic | 2.75 → 2.76 (4.19 → 4.22) | 3.96 → 3.96 (4.82 → 4.79) | 5.21 → 5.23 (5.83 → 5.85) | 5.79 → 5.79 (6.62 → 6.63) |
| Enhanced | 4.83 → 4.83 (5.33 → 5.32) | 9.55 → 9.55 (10.15 → 10.10) | 10.12 → 10.07 (10.80 → 10.83) | 10.88 → 10.84 (11.82 → 11.77) |
| KR-like | 7.58 → 7.56 (8.19 → 8.16) | 15.34 → 15.37 (16.01 → 16.04) | 17.28 → 17.92 (18.39 → 18.57) | 19.71 → 19.78 (20.57 → 20.52) |
| UOD-Painterly | 14.48 → 14.50 (15.17 → 15.18) | 27.41 → 27.44 (28.12 → 28.12) | 19.87 → 19.77 (20.56 → 20.44) | 21.02 → 20.92 (21.71 → 21.64) |

- **The same frame once filled**: the cache holds the same chunks in as many pages (43-44, 140-142, 477-479 and
  979-981), and no bake runs. Both builds ran 0.0-2.4 ms slower than the same code did in 2026-12-09's table (the
  most in UOD-Painterly), so compare these runs with each other only. KR-like's zoom 12 is noise: a rerun gave 18.02
  before, 17.46 with the shared builder alone (4abcff4c) and 17.78 after; its transparent pass took 4.87-4.88 or
  5.16-5.20 ms from one launch to the next, in all three builds.
- **The bake pass** takes 0.37-0.55 ms a frame while a view fills, 0.023-0.034 ms a chunk, and fills a view in 1.3-3.4
  s instead of 4.1-9.2 ([ec_terrain_stack_cache.md](ec_terrain_stack_cache.md#measured), with the main thread's
  cost). A workgroup of 256 threads a chunk: 128 took 1.5-1.7 times as long and 64 2.2-3.0 times (Enhanced, 16
  chunks a dispatch).
- **Shaders** (RADV's statistics): the land pixel shaders are those of the shared builder alone (4abcff4c), each
  variant's instructions, registers, waves and scratch the same. The bake's compute shader takes 8,375 instructions,
  64 VGPRs, 16 waves, 35,328 bytes of scratch and 8 KiB of LDS.
- **VRAM**, 2980-3460 MiB with the desktop's (before 2992-3681) in the EC styles; GTT 463-481 MiB (before 464-539,
  one launch's 539): no spill.
- **Exact.** Of the 32 captures (the four views in the four styles, two launches each), 30 are identical to one of
  before's; the other two, KR-like's zoom 4.9 and UOD-Painterly's zoom 12, differ from both by 1 level on 2 and 6
  pixels, as from the other launch of their own build. Two launches of one build differ by up to 72 levels on 8
  pixels (UOD-Painterly's zoom 19), before and after alike.

### Alpha bytes

2026-12-10, 5a5925ec against a layer texel that stores its four corners' alpha bytes (0, the material's cardinal or
diagonal byte, 255 where the layer owns the corner) instead of 2-bit codes naming them
([ec_terrain_stack_cache.md](ec_terrain_stack_cache.md#exact-inputs-and-representation)). Total GPU ms of all passes
(frame ms), before → after, means of two interleaved launches each, 1900 x 1000, after the cache filled:

| Style | city-britain (1) | zoomout-britain (4.9) | zoom12-britain (12) | zoom19-britain (19) |
|---|---:|---:|---:|---:|
| Classic | 2.49 → 2.49 (4.23 → 4.21) | 3.43 → 3.42 (4.80 → 4.73) | 4.62 → 4.58 (6.29 → 6.29) | 5.13 → 5.13 (6.76 → 6.85) |
| Enhanced | 4.19 → 4.03 (5.08 → 5.04) | 8.77 → 8.44 (9.39 → 9.04) | 9.45 → 9.17 (10.31 → 9.99) | 10.18 → 9.86 (11.10 → 10.78) |
| KR-like | 6.70 → 6.57 (7.30 → 7.13) | 14.07 → 13.76 (14.85 → 14.52) | 17.04 → 16.75 (17.90 → 17.57) | 19.04 → 18.73 (20.09 → 19.84) |
| UOD-Painterly | 13.14 → 12.73 (13.69 → 13.50) | 24.97 → 24.72 (25.81 → 25.53) | 18.00 → 17.77 (18.81 → 18.59) | 18.92 → 18.71 (20.10 → 19.82) |

- **A hit costs 0.12-0.41 ms less** at zooms 1 and 4.9 in the EC styles, about what the packed pages had added there
  (0.13-0.49 ms, on another day), and 0.21-0.32 ms less at zooms 12 and 19; Classic moves 0.03 ms or less.
  UOD-Painterly's zoom 1 is the noisiest: its two launches before took 12.88 and 13.41 ms, after 12.72 and 12.75.
- **Where the cost went.** Variants that each drop one piece of a hit, RADV's statistics of UOD-Painterly's land pixel
  shader (37,287 instructions before): the page-to-texel addressing (`ec_cache_texel`) takes 43 instructions, the
  guard's reads 25, the header's owner check 108 (160 in Enhanced's extra variant). Without the codes' decode the
  shader compiled 533 instructions larger, so the count does not place it; timed, the decode was the cost. A corner's
  layers kept within one row of their page, with a location of their first texel's coordinates, took 38 instructions
  off the pixel shader and 77 off the bake's, and timed -0.10 to +0.21 ms against before: noise, so it is not kept;
  with the bytes it timed as the bytes alone or slower.
- **The bytes compile to more instructions and run faster**: the land pixel shaders take 1,440-1,530 more, VGPRs, waves
  and scratch unchanged (RADV gfx1150): UOD-Painterly 37,287 → 38,806 (128 VGPRs, 8 waves), KR-like 34,108 → 35,594
  (128, 8), Enhanced 24,551 → 25,987 (96, 10), its extra variant 23,564 → 25,098 (72, 14), 17,664 bytes of scratch
  each. The bake's compute shader takes 8,375 → 8,378 instructions, 64 VGPRs, 16 waves, 35,328 bytes of scratch and
  8 KiB of LDS. Of variants with one side of the change, the builder's adds 38 instructions, the decode's 1,515.
- **Same texel, same pages.** The raw alias keeps the low 16 bits of `z`, the first two corners' bytes above it; the
  last two take `w`'s low 16 bits, where the cardinal and diagonal weights were, which only the alpha read; the flags
  keep the high 16. The cache holds the same chunks in as many pages (43-44, 140-142, 477-479 and 979-981).
- **Exact.** The harness's quick tier against the GPU bake's (`gpubake-final-q`): 116 identical, 27 within, 0
  changed. Of the 16 bench captures after, 11 are identical to one of before's two launches; the other five differ
  from both by 1 level on up to 31 pixels (KR-like's zoom 12, whose two launches before differ by 1 level on 22) or
  by up to 29 levels on 2 pixels (Enhanced's zoom 19, whose two before differ by 79 levels on 2), as launches of one
  build do.

### The halo's fingerprints

2026-12-10: the cache asks for a chunk's bake once the tile metadata atlas's fingerprint of its halo says the atlas
holds it, instead of reading the halo from the map and the atlas on the main thread
([ec_terrain_stack_cache.md](ec_terrain_stack_cache.md#measured)). No shader changes. With the alpha bytes, against
5a5925ec as above (two interleaved launches each, 1900 x 1000, after the fill): Classic within 0.02 ms, the EC styles
0.13-0.17 ms less at zoom 1, 0.30-0.32 at 4.9, 0.22-0.32 at 12 and 0.27-0.28 at 19, what the alpha bytes alone gave.
Of the 32 captures after, 22 are identical to one of before's two launches; the others differ from both by 1 level on
up to 50 pixels (KR-like's zooms 12 and 19, whose two launches after differ from each other on 32 and 53), or by up
to 79 levels on up to 9 pixels (Enhanced's and UOD-Painterly's zoom 19, whose two before differ by 79 and 46 levels
on 2 and 10). The harness's quick tier against `gpubake-final-q`: 117 identical, 26 within, 0 changed.

## UOD-Painterly's land

Since 2026-12-14 the blur reads pre-blurred copies of each texture instead of nine taps, and the land shader needs 96
VGPRs instead of 128 ([fps_and_cpu_targets.md](fps_and_cpu_targets.md#uod-painterlys-blur)): what follows measured the
nine taps.

**Each effect's cost today** (2026-12-15, dev 32620db1, after the pre-blurred textures and the half-resolution fog):
UOD-Painterly in Britain at 1900 x 1000, zoom 1, each effect off in the afternoon preset (`land.toml`), two
alternating launches each; frame and pass GPU ms, the change against the preset as shipped (frame 11.38, opaque 8.34,
transparent 2.16). All change the picture; savings are not additive, and under about 0.15 ms is noise.

| off | key | frame | opaque | transparent |
|---|---|---:|---:|---:|
| every effect below | | -5.43 (5.96) | -4.01 | -0.93 |
| the grunge, land and art | `enable_grunge` | -1.40 | -1.01 | -0.35 |
| the art's fake normals | `enable_art_fake_normals` | -0.82 | -0.46 | -0.23 |
| the blur (pre-blurred copies) | `enable_blur` | -0.59 | -0.78 | +0.05 |
| the colour wash | `enable_kr_color_wash` | -0.52 | -0.34 | -0.11 |
| the land's normal mode | `normal_mode` 0 | -0.33 | -0.29 | 0 |
| the fog (its own passes) | `enable_fog` | -0.31 | 0 | 0 |
| the static light decals | `light_decal_intensity` 0 | -0.29 | -0.23 | 0 |
| the KR post profile | `post_process_profile` 0 | -0.29 | -0.16 | -0.07 |
| the projected art shadows | `enable_art_projected_shadows` | -0.19 | 0 | -0.23 |
| the relief shadow | `kr_land_relief_shadow_strength` 0 | -0.18 | -0.17 | 0 |
| bent normals, transition grime, material contrast, gloom, shadow mottle | | 0 to -0.07 | | |

With every effect off the frame takes 5.96 ms, Enhanced's 4.0 plus about 2: the stack of passes and the KR-style
lighting UOD-Painterly keeps. The grunge is the largest single effect now that the blur reads pre-blurred copies.

**The grunge baked** (2026-12-15, a change to the picture the user accepted). Its weathering field, two four-octave
value-noise fbm a fragment (32 hashes) in the land and the art, is now a 1024² `R8Unorm` texture baked once at startup
(`util_lib::image::grunge_field_image`, 13 ms) that tiles every 32 noise units (582 and 157 tiles for UOD-Painterly's
two layers), read twice with a repeating bilinear sampler. Two launches each, alternating, against dev 32620db1: frame
11.51 -> 10.31 ms in Britain (opaque -0.93, transparent -0.33), 9.56 -> 8.74 at the mountains, 10.21 -> 8.76 at
mobiles-planter, 27.7 -> 24.7 fullscreen. The pattern is a new one of the same noise: 0.2-0.7 levels on average and
at most 16 in captures at zoom 0.5 to 4, none over 8; the quick tier changes UOD-Painterly's captures alone, the only
style whose presets turn the grunge on.

2026-12-07, on dev f4e7fbf4, the cuts checked again on 1e950060. The question: UOD-Painterly's land costs 2.0-2.7
times Enhanced's per fragment; where does that go, and what comes off while keeping every pixel? Timed with
`gp_measure.py` at 1900 x 1000, orthographic but for one perspective view, on the opaque pass (the land and the opaque
statics), with one dev binary and each tree's shaders.

**The gap.** Opaque-pass ms on dev, the fastest of 4 launches; the two styles draw the same fragments:

| view | Enhanced | UOD-Painterly | ratio |
|---|---:|---:|---:|
| city-britain (zoom 1) | 5.97 | 15.70 | 2.6 |
| land-mountains (zoom 1) | 6.75 | 16.79 | 2.5 |
| dagger-isle-snow (zoom 1) | 6.58 | 13.27 | 2.0 |
| zoomout-britain (zoom 4.9) | 11.57 | 30.82 | 2.7 |

**Attribution.** One launch per probe, at city-britain and zoomout-britain, on the shaders with the land tile's fields
packed (parked, [shader_compile_progress.md](shader_compile_progress.md#packing-the-land-tiles-fields);
UOD-Painterly's times are dev's with it): the opaque-pass ms each takes off that tree's launch of the same round
(15.71 and 31.16 ms), and its share. The preset probes change the afternoon preset; `onepass` is a patch of the land
shader. All change the image.

| probe | what it turns off | city-britain | zoomout-britain |
|---|---|---:|---:|
| `noblur` | the blur (`enable_blur`) | 4.76 (30 %) | 11.53 (37 %) |
| `nogrunge` | the grunge (`enable_grunge`) | 1.37 (9 %) | 1.86 (6 %) |
| `nogrime` | the KR transition grime | 0.05 | 0.02 |
| `nodecals` | the static light decals (`light_decal_intensity` 0) | 0.42 | 0.68 |
| `allfx` | all the above, the colour wash, the KR material contrast and relief shadow, bicubic normals, bent normals, specular and gloom | 10.50 (67 %) | 21.12 (68 %) |
| `onepass` | every pass after the lead one: each fragment shades its first stack layer only | 6.00 (38 %) | 13.96 (45 %) |
| `onepass`, Enhanced | the same, against Enhanced's 6.03 and 11.80 ms | 1.33 (22 %) | 3.43 (29 %) |

- **The gap is UOD-Painterly's effects.** With them off (`allfx`) its opaque pass takes 5.21 and 10.04 ms, less than
  Enhanced's.
- **The blur is the largest.** `blurred_albedo` runs once a pass: its 9-tap kernel for each active tap of the texture
  variation's frame (one to three; 1.76 on average where the variation is on), so up to 27 `sample_tile_albedo_grad`
  a pass, each its whole chain of source branches. Its mix weight (`blur_strength`, 0.28) is a uniform and the
  kernel's weights are constants, so no pixel or tap has a zero weight to skip; the variation's inactive taps are
  skipped already.
- **The passes after the lead one cost 4-5 times as much as Enhanced's.** All of `shade_land` runs again in each pass,
  though some of it is the same for every pass of a fragment: the grunge field (two fbm of the world position, about
  580 instructions), the colour wash's two noise and the mottle's one, the light decals' loop.

**The cuts.** Both exact by construction: the same expressions, in the same order, run fewer times or in another
place.

- **The blur kernel's taps in groups of three.** Summed as they were sampled, for the 8 waves
  ([shader_compile_progress.md](shader_compile_progress.md#the-land-pipeline-at-8-waves)), each tap's texture read
  waited for the one before, and the nine calls' source branches stayed apart. The kernel now takes three groups:
  their uvs, then their three samples with nothing between them, so the compilers merge their branches and the three
  reads are in flight together, then their three adds in the old order
  ([shader_compile_progress.md](shader_compile_progress.md#the-blur-kernel-in-groups-of-three)).
- **The grunge field once a fragment.** `kr_land_grunge_procedural` (`postprocess/grunge.wesl`) makes the KR
  profile's two fbm before the passes (`compose_land`), and `shade_land` takes the value. It is the same code with the
  same literal constants, so it rounds the same; the select-based grunge of the art and the water, whose `mix` NIR
  lowers differently, is untouched.
- **The groups as a loop** (2026-12-07, on dev 19e32132). `blurred_albedo_kernel` loops over one copy of a group's
  three samples and adds; `blurred_albedo_kernel_group` gives each group's uvs, the old expressions, and weights. The
  shader takes 5,233 instructions (6.8 %) less for no register, and UOD-Painterly 0.47-1.08 ms (2.7-4.1 %) less GPU
  ([shader_compile_progress.md](shader_compile_progress.md#the-blur-kernel-in-groups-of-three)).

**Timed** on dev f4e7fbf4: opaque-pass GPU ms, dev → the cuts, the fastest of 4 launches of dev and of 2 of the cuts,
alternating. One launch of each tree had some or all of its frames held at 16.67 ms, a vsync-like cap; the cuts' one
read up to 0.4 ms high in the light styles, and the fastest leaves it out.

| style | city-britain | land-mountains | dagger-isle-snow | zoomout-britain |
|---|---|---|---|---|
| Classic | 2.54 → 2.54 (-0.2 %) | 2.46 → 2.44 (-0.8 %) | 2.39 → 2.42 (+1.3 %) | 3.50 → 3.56 (+2.0 %) |
| Enhanced | 5.97 → 5.98 (+0.2 %) | 6.75 → 6.76 (+0.1 %) | 6.58 → 6.62 (+0.6 %) | 11.57 → 11.62 (+0.4 %) |
| KR-like | 9.11 → 8.88 (-2.5 %) | 8.08 → 8.12 (+0.5 %) | 5.94 → 6.04 (+1.7 %) | 14.75 → 14.52 (-1.5 %) |
| UOD-Painterly | 15.70 → 13.59 (-13.4 %) | 16.79 → 14.58 (-13.1 %) | 13.27 → 11.43 (-13.9 %) | 30.82 → 27.09 (-12.1 %) |

- **UOD-Painterly** takes 1.8-3.7 ms less GPU, 12-14 % of its opaque pass, in every view and launch. Its frames:
  19.43 → 17.33, 20.01 → 17.77, 15.81 → 14.00, 35.55 → 31.82 ms (10.5-11.5 % less). In perspective at
  city-britain, 2 alternating launches each: opaque 23.46 and 23.53 → 20.06 and 20.20 ms (-14.5 %), frames 27.1 →
  23.7.
- **The other styles** skip both cuts on a uniform branch; their -2.5 to +2.0 % are within the spread of dev's own
  launches on that base (KR-like at dagger-isle-snow: 5.94-6.39 over three uncapped launches). The tighter rounds on
  1e950060 below find KR-like about 1 % slower.

**Timed again on dev 1e950060** (the client filter's new wrap): medians of 2 launches a tree in two rounds of
opposite order, one launch of dev in UOD-Painterly against 3 of the cuts (13.59-13.66 ms at city-britain):

| style | city-britain | land-mountains | dagger-isle-snow | zoomout-britain |
|---|---|---|---|---|
| Classic | 2.49 → 2.50 (+0.6 %) | 2.41 → 2.42 (+0.7 %) | 2.40 → 2.42 (+1.1 %) | 3.39 → 3.42 (+0.8 %) |
| Enhanced | 5.95 → 5.94 (-0.2 %) | 6.70 → 6.71 (+0.1 %) | 6.62 → 6.62 (+0.0 %) | 11.59 → 11.62 (+0.3 %) |
| KR-like | 6.17 → 6.22 (+0.9 %) | 6.74 → 6.80 (+0.9 %) | 5.43 → 5.44 (+0.2 %) | 12.63 → 12.75 (+1.0 %) |
| UOD-Painterly | 15.70 → 13.66 (-13.0 %) | 16.81 → 14.64 (-12.9 %) | 13.21 → 11.53 (-12.7 %) | 30.80 → 27.22 (-11.6 %) |

- **Classic and Enhanced** are unchanged. In Classic the cuts' first launch, which ran first, read 0.02-0.07 ms
  higher, and their second, after dev's, 0.01 lower to 0.01 higher.
- **KR-like is about 1 % slower** at city-britain, land-mountains and zoomout-britain (0.05-0.12 ms in the medians),
  in each of the cuts' 4 launches against dev's 5 (two more rounds of KR-like alone): 6.21-6.41 against 6.13-6.21 ms
  at city-britain, 12.73-12.82 against 12.52-12.70 at zoomout-britain; dagger-isle-snow is unchanged. KR-like runs
  neither cut (its presets have no blur and no grunge), so it is the compiled code around them. Neither cut alone
  carries it: the groups alone and the grunge field alone, 2 launches each, read between 0.04 ms lower and 0.37
  higher, not consistently. The grunge field gains 0.10-0.46 ms in UOD-Painterly on top of the groups (13.62 against
  13.95 ms at city-britain, 27.27 against 27.73 at zoomout-britain, 2 launches each), so both cuts are kept, for the
  merge to weigh.

**KR-like on dev 19e32132**, medians of 3 alternating launches: before the two cuts (d0adc183^'s `grunge.wesl` and
land shaders), dev, and the groups as a loop. GPU ms, and the opaque pass's in brackets:

| tree | land shader | city-britain | land-mountains | dagger-isle-snow | zoomout-britain |
|---|---|---:|---:|---:|---:|
| before the cuts | 79,478 instructions, demand 121 | 8.71 (6.46) | 7.92 (6.82) | 5.85 (5.44) | 15.37 (12.69) |
| dev | 76,671, demand 122 | 8.65 (6.45) | 7.97 (6.88) | 5.85 (5.44) | 15.44 (12.79) |
| the loop | 71,438, demand 122 | 8.83 (6.57) | 7.92 (6.83) | 5.88 (5.47) | 15.47 (12.82) |

The cuts' cost to KR-like is 0.05-0.07 ms here (0.6 %; 0.06-0.10 ms of the opaque pass) at land-mountains and
zoomout-britain, none at dagger-isle-snow; city-britain's launches spread 0.5 ms (8.30-8.80 before the cuts). All
three shaders are at 128 registers and 8 waves. The loop takes the mountains' back in both of its sets of rounds and
zoomout-britain's in one of the two, though it takes off more code than the cuts did. What is left of it is the
compiled code's layout around branches KR-like does not take; not chased further.

**Exact.** Captures of the four orthographic views in all four styles and of city-britain at night (`hp_identity.py`):
0 pixels changed in 20 of 20. The harness's full tier against dev (`lr2-dev-full`), UOD-Painterly's 140 captures: 84
identical, 54 within, 2 changed. The changed are the known acid-pools seam captures over Classic land (40 levels on
0.02 % of the pixels); the within are 1-2 levels, but for the Britain perspective draw-order views at night (11 and 12
levels), by which dev's own runs differ. The land and terrain unit tests, the terrain stack GPU test and the liquid
sampling GPU test pass on both bases. On dev 1e950060, UOD-Painterly's five captures (the four views and the night
city): 0 pixels changed.

**Tried and not kept.**
- The source branch's per-tile values made once at the top of `sample_tile_albedo_grad` (the tile's dimensions, the
  atlas's, the gradients' scale and the seam width, with `pixel_art_uv_iq_grad` split in two), on top of the groups:
  14.06 and 27.21 ms against the groups' 14.23 and 27.45 (one launch each, on the packed shaders), for a helper split
  in two and 2 registers more.
- Groups of 2, 2, 2 and 3, or of 4 and 5: probe statistics only (shader_compile_progress.md).
- The nine taps as a loop over one call site: 1,356 instructions fewer than the groups' loop, but each tap's read waits
  for the one before, and UOD-Painterly is 0.45-0.80 ms (2.6-3.6 %) slower than dev in every view.
- The colour wash's noise, the KR shadow mottle's and the light decals' terms made once before the passes, like the
  grunge field (2026-12-15, after the pre-blurred textures; a `LandFragmentFields` struct handed to `shade_land`,
  exact by construction): 7 more values through the pass loop. UOD-Painterly's variant stayed at 96 VGPRs (demand 87
  to 94) and took 0.25-0.35 ms less (12.12 to 11.80 ms in Britain, 10.11 to 9.85 at the mountains, 3 launches each
  in turn); KR-like's went from 96 to 128 (demand 95 to 102, 10 waves to 8) and took 0.4-0.65 ms more (6.51 to 6.94,
  5.95 to 6.58), Enhanced's from 72 to 80 and 0.2 ms more (3.99 to 4.20). Keeping it for UOD-Painterly's variant
  alone would need a second path for each effect, chosen by the pipeline key; not taken.

### Lighter overlays

2026-12-15, on dev 2c07ee12, a change to the picture the user accepted (they find the plain overlays fit the painterly
style better). Where a fragment's land stacks layers, every pass after the lead (`shade_land`'s `overlay`: transition
fringes, and roads or paths drawn over a base) skips the blur, the sharpening and the bump derived from the texture.
No shipped preset sharpens the land (`sharpening_amount` 0) or turns its bump on (`enable_normal_maps` 0), so in
practice an overlay pass skips the blur alone: the blurred level's read for each active variation tap (one to three)
and its mix, 28 % of the blurred texture in UOD-Painterly's presets (`blur_strength`). Only UOD-Painterly blurs its
land, so the quick tier changes its captures alone: up to 6.7 % of a capture's pixels moved by more than 4 levels, at
most 54; overlays come out a little sharper (detail +5 % at zoom 1-4).

With the lead plain too (every pass, a probe: the land with no blur, as `enable_blur` 0 draws it), the frame takes
another 0.38 ms in Britain (9.38 -> 9.00), 0.63 at the mountains (8.34 -> 7.71) and 1.08 fullscreen (23.61 -> 22.53);
the land comes out more vivid (detail up to +23 %, mean luminance within 1 level, contrast +1-5 %).
The user preferred that look: since 2026-12-15 UOD-Painterly's presets draw the land without blur (`enable_blur` 0),
and no shipped preset blurs the land any more.

Ceilings and the change, two launches each, alternating, `bin/grunge` (dev's code), Britain and the mountains in
perspective at 1900 x 1000 and Britain fullscreen (2880 x 1692), frame ms:

| tree | city-britain | land-mountains | fullscreen |
|---|---:|---:|---:|
| dev | 9.65-9.84 | 8.59-8.67 | 24.7-25.0 |
| no land (`noland`) | 4.50 | 2.33 | 10.22 |
| the lead pass only (`onepass`) | 7.17 | 6.17 | 17.21 |
| overlays unlit: their albedo, no lighting, decals or wash (probe) | -0.85 | -0.68 | -2.59 |
| overlays unlit and plain (probe) | -1.17 | -1.03 | -3.88 |
| **overlays plain** (the change) | **9.28 (-0.53)** | **8.21 (-0.46)** | **23.38 (-1.51)** |

**Lighting the land once does not pay.** Blending the layers' surfaces (albedo, bumped normal, bump light, liquid share,
pre-lit liquid colour, decal albedo, the snow's environment) and lighting the blend once, after the loop, kept the
instructions (31,676 -> 31,815 in the largest land pixel shader) but those values stay live through every pass's
texturing, the shader's peak: VGPRs 96/96/72/72 -> 128/128/96/80 in the four large land pipelines (waves 10 -> 8).
Frames: Britain -0.14 ms, the mountains +0.25, fullscreen -0.79. Packing the blend into 16-bit pairs (9 registers)
left 128/96/80/80; carrying only the albedo and normal 96/96/80/72, too few values for the liquids, decals and snow.
The unlit-overlay probe's gain (above) is the ceiling only for a version that carries the colour alone.

### Effects at zero strength

2026-12-15 night, on dev c33f8ab2, every pixel kept. Three effects read noise whose term the shipped presets multiply
by 0, and the grunge read its texture again in every pass:

- The art's mottle (`art_mottle_strength` 0 in every preset): its three noises (`art_mottle_noise`) are read only
  under a positive strength.
- The KR land shadow mottle (`kr_land_shadow_mottle_strength` 0 in KR-like's presets): its noise only with a depth.
- UOD-Painterly's land grunge: the visual grunge texture's read joins the field's, once a fragment before the passes
  (`grunge_value`); a pass weathers its colour with the value (`apply_kr_shadow_aware_land_grunge`, and
  `apply_visual_grunge_value` on the liquids).

The four large land pipelines keep 96/72/72/96 VGPRs. Two launches each in turn, perspective 1900 x 1000, frame ms:
UOD-Painterly 9.79 -> 9.38 in Britain, 8.26 -> 8.15 at the mountains; KR-like 6.97 -> 6.81 and 6.54 -> 6.47.
The quick tier against dev: 125 captures identical, 27 within (at most 2 levels, no pixel more than 4).

Not kept: the colour wash's two noises made once before the passes too. UOD-Painterly gained (24.51 -> 23.62 ms
fullscreen), but KR-like's land went to 128 VGPRs (8 waves) and 0.44-0.65 ms slower, as in the hoist above.

### What else was tried on the land

2026-12-16 night, on dev e68dce73, two launches each in turn, perspective 1900 x 1000, frame ms in Britain / the
mountains.

**The variation's weight power by multiplications** (kept, `land_variation_sharpen`): UOD-Painterly -0.33 / -0.14,
KR-like unchanged, registers unchanged; the quick tier against dev within noise.

**The variation's texture slots read once a pass** instead of once a tap: UOD-Painterly -0.36 / -0.18, but KR-like's land
went to 128 VGPRs (8 waves) and +0.37 / +0.55. Not kept.

**The static light decals' range test** (a light skipped unless the fragment is in its radius, before its colour and
square root): +0.14 / +0.29 in UOD-Painterly, nothing elsewhere. The decals' 0.26-0.42 ms is not their loop's arithmetic.

**Lighting the overlays from the lead's ratio** (an overlay pass takes the lead's lit colour over its albedo, channel by
channel, instead of its own lighting): UOD-Painterly -0.72 / -0.57 and -1.91 fullscreen, but KR-like's land went to 128
VGPRs and +0.6 (with the colour and the ratio carried as half floats too), and the land's lighting is far from a
product with the albedo: captures moved by up to 154 levels, a fifth of their pixels by more than 4. Not kept.

**The variation's weak taps.** Dropping the taps under 5 % or 10 % of the weight, or the variation on the overlays:
UOD-Painterly 0.03-0.29 ms, too little for a change to the picture.

**What each of UOD-Painterly's effects costs** (its strength 0, the rest as in the preset): static light decals -0.42 /
-0.26, relief -0.32 / -0.12, specular -0.22 / 0, mottle -0.17 / 0, rim and gloom nothing measurable.

### Faint layer tails

2026-12-16 night, on dev c33f8ab2, a change to the picture the user approved on 2026-12-16. A layer's alpha in the EC
coverage stack is the bilinear mix of its four corners' bytes, so a transition fades out over most of a cell: its
fringe pass runs wherever any corner has a little of it, and the layers under one that is all but opaque keep
theirs. `ec_layer_alpha` (`coverage.wesl`) takes the alpha to 0 within 1/32 of 0 and to 1 within 1/32 of 1, and
stretches it linearly between, so the blend has no step: a pass under the margin is skipped, and a layer over it
hides the layers below.

Two launches each in turn, perspective 1900 x 1000 (Britain / the mountains) and Britain fullscreen orthographic,
frame ms:

| | dev | a hard cut at 1/256 | a hard cut at 1/32 | margin 1/64 | **margin 1/32** |
|---|---|---|---|---|---|
| UOD-Painterly | 9.75 / 8.27 | -0.17 / -0.12 | -0.83 / -0.74 | -0.50 / -0.54 | **-0.81 / -0.73** |
| KR-like | 6.95 / 6.59 | | | -0.53 / -0.66 | **-0.80 / -0.88** |
| UOD-Painterly fullscreen | 24.46 | | | | **-2.45** |

The quick tier against dev, the margin at 1/32: up to 0.46 % of a capture's pixels more than 4 levels apart, at most
30 levels, the mean under half a level; at 1/64 up to 0.06 %, at most 17.

### Registers and work once a fragment

2026-12-16, on dev c393b8bb, every picture kept. The land pixel shaders' registers were lowered until the GPU holds more
pixel groups at once (waves a SIMD): Classic from 14 to 18, Enhanced 14 to 16, KR-like and UOD-Painterly 10 to 14
([what it took](shader_compile_progress.md#the-land-pipelines-registers-again)). The shared texture filter also lost its
integer remainder, which the land, the art and the ground all ran. That left room for one of two speedups that had
waited for registers:

- **The static lights' light once a fragment** (`static_light_decal`, made in `compose_land` before its passes instead
  of in each): the same registers and waves in every style. Kept.
- **The overlays lit once with the lead**, the passes' colours blended first and lit together in one more turn of the
  loop: even at the same waves it is slower in KR-like (+0.06 / +0.12 ms) and Classic (+0.08 / +0.11), by 0.04 / 0.09 in
  Enhanced, and gains 0.33 / 0.14 only in UOD-Painterly (two launches each, against the registers alone), probably because a fragment of one pass
  pays for the extra turn too. Fullscreen it was the only build under UOD-Painterly's 16.7 ms target (16.65 ms, against
  16.84 with the static lights once in the same rounds), but it took KR-like to 12.01 against 11.80. Not kept.

Frame ms, three launches each in turn, 1900 x 1000 perspective (Britain / the mountains / the docks) and fullscreen
orthographic (Britain / the mountains):

| | dev c393b8bb | the registers | and the static lights once |
|---|---|---|---|
| Classic | 2.07 / 1.78 / 1.87 | 2.02 / 1.71 / 1.82 | **2.01 / 1.72 / 1.82** |
| Enhanced | 3.61 / 3.40 / 3.01 | 3.46 / 3.12 / 2.71 | **3.38 / 3.12 / 2.71** |
| KR-like | 5.38 / 5.11 / 4.24 | 4.66 / 4.21 / 3.58 | **4.66 / 4.23 / 3.58** |
| UOD-Painterly | 7.61 / 6.74 / 5.70 | 7.02 / 6.10 / 5.22 | **6.91 / 6.01 / 5.19** |
| KR-like fullscreen | 13.62 / 13.32 | 11.87 / 11.52 | **11.86 / 11.51** |
| UOD-Painterly fullscreen | 18.99 / 17.35 | 17.44 / 15.62 | **16.91 / 15.36** |

Launches of one build differ by up to 0.2 ms, most by under 0.1.

The quick tier against dev: 106 captures identical, 46 within (at most 2 levels), 0 changed. An earlier form that rounded
the sampled points differently changed 39
([the register notes](shader_compile_progress.md#the-land-pipelines-registers-again)).

### The art's early depth test

2026-12-17, on 27ce2dc8 with the night's lights of the same day. The statics' and the ground art's fragments wrote their
depth with no bound declared, so the GPU shaded every fragment of every card, those behind something already drawn too.
That depth is one value a card. The vertex stage now makes it, puts it in the clip z as well
(`clip_with_depth_bound`, art/depth.wesl), and the fragment entries declare that they write nothing nearer
(`@early_depth_test(less_equal)`): the art behind what is drawn is rejected unshaded, the KR client shadows with it. It
is the first half of option 3 of [hidden_pixel_work.md](hidden_pixel_work.md#3-the-depth-implemented), without the
strict test that the user parked: the transparent pass still shades the card's own opaque texels.

Frame ms, 1900 x 1000, orthographic, release builds without and with this change alone, three launches each in turn:

| View | Classic | Enhanced | KR-like | UOD-Painterly |
|---|---|---|---|---|
| Britain, day | 1.91 → 1.90 | 3.43 → **3.14** | 5.04 → **4.47** | 7.13 → **6.53** |
| Britain, night | 2.67 → 2.67 | 4.20 → **3.92** | 5.75 → **5.08** | 7.95 → **7.33** |
| Trammel, zoom 50, day | 7.38 → 7.46 | 7.91 → 8.07 | 8.63 → 8.81 | 9.99 → 10.15 |
| Trammel, zoom 50, night | 11.15 → 11.23 | 13.50 → 13.73 | 14.17 → 14.37 | 15.61 → 15.75 |

The gain is the transparent pass's, the cards and the KR client shadows behind what the opaque pass drew: 0.28 ms of
it in Enhanced, 0.59 in KR-like and 0.54 in UOD-Painterly. Zoom 50 pays for the longer vertex stage: each card covers a
few pixels, so there is little to reject, and both passes take 0.04-0.11 ms more.

With all of the day's changes against dev 25f2dd82, by day, Britain / the mountains (in Britain orthographic by day the
others move the frame by at most 0.07 ms):

| View | Classic | Enhanced | KR-like | UOD-Painterly |
|---|---|---|---|---|
| Perspective, 1900 x 1000 | 2.02 / 1.74 → 1.97 / 1.67 | 3.39 / 3.14 → 3.10 / 3.03 | 4.68 / 4.22 → 4.07 / 4.03 | 6.93 / 6.03 → **6.29** / 5.84 |
| Orthographic, 2880 x 1692 | 4.27 / 3.81 → 4.18 / 3.78 | 8.00 / 7.76 → 7.43 / 7.58 | 11.80 / 11.50 → 10.67 / 11.38 | 16.97 / 15.41 → **15.85** / 15.06 |

So UOD-Painterly meets its two GPU targets, the last ones open
([where the targets stand](fps_and_cpu_targets.md#where-the-targets-stand)).

Registers and waves are as before: the art's pixel shaders hold 72 VGPRs and 14 waves, the ground's 56 and 18, the
mobiles' 168 and 6. Over the four styles the art's pixel shaders have 8,888 instructions instead of 8,828, its vertex
shaders 1,024 instead of 981.

What it took to keep the picture:
- **Fused products named in the source.** What feeds the `@invariant` clip position is computed as written, and the
  compiler fuses no product into a sum there. The same formulas gave depths a unit in the last place apart once the
  position took them, and at far zooms single pixels changed hands between cards that tie. With `fma` in the source
  every shader and stage gives the value that dev's fused sums gave.
- **One depth for the light scene too.** It draws the statics again and keeps the texel whose depth equals the drawn
  one, and dev made the two depths in two fragment shaders. In a free orthographic camera turned away from the isometric
  view they could miss by a unit in the last place, and a glow went over the static unclipped: in one of 48 random night
  poses in Britain 1,100 pixels, by up to 81 levels. Now both are made by the same lines of the vertex stage, and the
  mask holds. This is the one place where the picture changes for the better.
- **The near plane.** The bound moves the clip z, and with it the place where the near plane cuts a card. Within 48
  units of a perspective camera the art therefore keeps its own cut and has no early test there. What is left are
  single pixels on the edges of art cut right in front of a free perspective camera, where the cut's new corner rounds
  to another place. Of 108 random poses low among the plants 97 are identical to dev; in eight of the others at most
  nine pixels move by more than a level, in the last three 54, 161 and 285, by up to 128 levels, along the leaves that
  the plane cuts.

Checked with the day's other changes against dev 25f2dd82:
- 615 captures of the regression harness: the quick tier, the far and wide views, both cameras, by day and at night,
  the three light covers, light levels 1 and 30, caves. None lies further from dev than a second launch of dev does.
  Dev itself moves single pixels from launch to launch, by up to 39 levels, at Minoc at zoom 50 and at one spot of
  Britain at zoom 10.
- A night of 13 steps (covers, window sizes, day and back, zoom 10) in the four styles: the same.
- 49 captures at zoom 50 in a window of 2880 x 1692: in perspective at most four pixels move by more than a level. In
  orthographic 160-340 do, by up to 163 levels, all on the edges of the two empty bands that dev leaves at the top and
  the bottom of so large a view: its depth range ended there, and the cards are cut where their own depth passes it,
  no longer where the card itself does. The range holds the whole view since 2026-12-19
  ([wide_z_range_cost.md](wide_z_range_cost.md#the-orthographic-range-at-zoom-50-in-tall-windows)), which drew those
  bands and their edges.
- Random poses of a free camera, 48 to 60 a style and camera: identical but for the two cases above, the light scene's
  correction and the near plane's cut.
- `depth_tests.rs`: `gpu_art_depth_bound_covers_its_depths_and_keeps_the_planes` reads back that the bound covers every
  depth in both cameras and that neither plane cuts elsewhere.

### Dyed statics that keep their undyed parts

2026-12-23, commit 1fa0bd27: a dyed Classic item takes the dye only on its grey texels, as in the client. The art's
pixel shader reads a mask, a bit per texel (`static_hue_mask`, art/main.wesl), for each of the up to 16 texels a pixel
averages (`greyed_client_filtered`, art/grey_filter.wesl). Release builds of 0258baa4 with the old `tex_art_cc` package
and of e57b2646 with the new one, 1900 x 1000, orthographic, afternoon, both open at once and timed in turns
([`paired_timing.py`](../../skills/renderer-profiling/SKILL.md#a-gpu-difference-too-small-for-ab), whose method was made
for this). Five views: the dyed tents at 2520,650 on map 0 at zooms 1, 2.5 and 5, where 602 of the 849 statics within 22
tiles are dyed, and Britain's bank at 1434,1699 at zooms 1 and 2.5, with no dyed static within 55.

All five views, GPU ms of all passes at 2300 MHz, the mean and its 95 % interval over the launches:

| | Classic | Enhanced | KR-like | UOD-Painterly | Launches |
|---|---|---|---|---|---|
| **after - before, Classic art** | **+0.045** ±0.021 (2.0 %) | **+0.050** ±0.021 (2.1 %) | **+0.151** ±0.061 (3.6 %) | **+0.178** ±0.078 (3.3 %) | 5 |
| before - before, the noise | +0.003 ±0.025 | -0.009 ±0.030 | -0.006 ±0.066 | +0.001 ±0.082 | 4 |
| after with the old package, which has no masks - before | +0.027 ±0.031 | +0.040 ±0.041 | +0.084 ±0.029 | +0.086 ±0.062 | 4 |
| the mask's code taken out - after | -0.021 ±0.068 | -0.064 ±0.112 | -0.129 ±0.096 | -0.150 ±0.160 | 3 |
| after - before, Enhanced art and land | +0.019 ±0.102 | +0.036 ±0.073 | +0.050 ±0.109 | +0.121 ±0.194 | 4 |

Unscaled the first row is +0.049, +0.052, +0.155 and +0.208; the clock went from 1238 to 2792 MHz. The dearest views,
the tents zoomed out, Classic art, the time before in brackets:

| View | Classic | Enhanced | KR-like | UOD-Painterly |
|---|---|---|---|---|
| Tents, zoom 2.5 | +0.083 ±0.038 (2.16) | +0.095 ±0.031 (2.34) | **+0.250** ±0.075 (4.14) | **+0.211** ±0.108 (5.93) |
| Tents, zoom 5 | +0.055 ±0.015 (3.11) | +0.061 ±0.020 (3.32) | **+0.253** ±0.102 (6.64) | +0.166 ±0.147 (8.91) |

- **With Enhanced art, the shipped default, the cost is not distinguishable from zero.** Only KR-like's transparent pass
  shows it, +0.038 ±0.025. The intervals leave room for 0.1 ms in Classic and Enhanced, 0.16 in KR-like and 0.3 in
  UOD-Painterly.
- It is in the two passes that draw the art: over all views +0.043 to +0.115 ms in the opaque pass, and +0.074 in
  KR-like and +0.058 in UOD-Painterly in the transparent one. The others are unchanged.
- About half is paid without any mask. That is probably the price of the longer shader: 10,111 instructions instead of
  8,926. The mask's code is 967 of them.

**The shader stays as it is.** The cost is at most about 0.25 ms, at a place full of dyed statics with Classic art, and
each remedy costs more upkeep than it returns:
- A pipeline variant without the mask's code wins back only the standing half, 0.03-0.09 ms, for one more variant.
- The colour from the ordinary filter and one bit from the mask changes the picture where dyed and undyed texels meet,
  and takes more registers (80, at 12 waves).
- Items that are grey all over store no mask already (`static_grey_mask`, lib/udd-conv/src/textures/tex_art_cc.rs).

**The art's pixel shader has no spare register left at 14 waves.** It holds 72 VGPRs as before, but its peak demand went
from 65 to 72, all of the rise the mask's. Commit aa5c4cf0 freed one again (71). A later edit of art/main.wesl, or of
what it imports, that raises the demand probably drops it to 12 waves, which can cost more than this commit did. Check
every such edit with
[`shader_registers.py`](../../skills/renderer-profiling/SKILL.md#did-my-shader-edit-cost-registers)
`report --shader art --against dev`; the mask's code is the first place to look for room.

Commit aa5c4cf0 of the same day changed the grey filter after these timings: the filters sum the grey and the coloured
texels apart. The registers stay at 72 and the instructions fall to 10,032; its own cost was not timed. Not timed
either: the bank at zoom 5, perspective, fullscreen, night, battery, other GPUs. Other sessions used the CPU during most
launches.

## The materials' CPU work a frame

2026-12-10, on dev 22cb1a24, against copies of it with the changes; Classic and Enhanced, Britain, orthographic
1900 x 1000, interleaved launches (2 of each in dev and in release builds). A temporary probe timed the land and art
material systems and counted the materials' asset events a frame; the frame is the probe's frame delta.

### The land's static lights

`sys_update_shared_land_material` chose the land's static lights (`LAND_STATIC_LIGHT_MAX`) in every frame: it sorted
all of them, scoring both lights of every comparison. It now chooses them only when what the choice reads changes,
the lights (`RenderStaticLightInstances`, written only when they are scanned again) or the player's position, and
scores each light once, sorting only the chosen (`select_land_static_lights`). The uniform is bit for bit the old
sort's, ties included (`the_land_static_light_selection_is_the_full_sorts`). Since 2026-12-11 the choice scores only
the lights of the map cells that can beat the ones it has, and the uniform holds the chosen lights in tile order, so
the material is written only when the chosen set changes
([the light index and the tile order](#the-light-index-and-the-tile-order)).

| System, µs a frame (base → now) | zoom 1 | zoom 12 | zoom 25 |
|---|---|---|---|
| Classic, dev | 85-87 → 2.4 | 224-227 → 2.3 | 420-426 → 2.3-2.4 |
| Enhanced, dev | 135-137 → 2.1 | 1,913-1,920 → 2.9 | 7,149-7,169 → 5.9-6.0 |
| Classic, release | 63 → 1.3 | 206-211 → 1.9 | 311-314 → 1.8 |
| Enhanced, release | 108-112 → 1.5 | 1,670-1,694 → 1.7-1.8 | 5,229-5,275 → 4.1-4.2 |

The frame gains where the main thread bounded it. Enhanced at zoom 25 takes 16.1 ms instead of 17.7 in release (main
thread 11.5-11.6 ms instead of 15.3-15.4) and 17.6 instead of 23.2-23.4 in dev. Classic takes 0.2-0.3 ms less at
zooms 12 and 25 in release. Zoom 1, and Enhanced at zoom 12, are within the launches' spread. GPU times are unchanged.

#### While the player moves

2026-12-10, release, dev 0540b28b against 63a363a7 (the full sort), with the probe counting the selections and the
writer of each material modification. Britain, from 1496,1628 (z 10): a walk 36 cells east as a human (body 400) and
a run back; the cell advanced at every step of every pass (none held longer than 0.57 s walking, 0.38 s running).
Classic and Enhanced, zooms 1, 12 and 25, orthographic 1900 x 1000, 2 interleaved launches of each build.

- The land chooses among 463, 1,203 and 2,147 lights in Classic at zooms 1, 12 and 25, and among 750, 8,353 and
  27,025 in Enhanced, KR-like and UOD-Painterly alike (one launch of each, dev build); 485 and 772 at zoom 1 by the
  route's east end.
- The body slides between cells, so the player's position, and the selection with it, changes in every frame of a
  step.

| Land material system, µs a frame (63a363a7 → dev) | zoom 1 | zoom 12 | zoom 25 |
|---|---|---|---|
| Classic, idle | 62-63 → 1.1 | 198-202 → 1.1-1.3 | 308-310 → 1.2 |
| Classic, walking | 68-69 → 16.3-16.5 | 182 → 28.0-28.2 | 332-333 → 52.5-53.0 |
| Classic, running | 72-73 → 16.8 | 183-184 → 27.5-28.5 | 335 → 52.2-52.8 |
| Enhanced, idle | 102-105 → 1.0-1.1 | 1,719-1,784 → 1.7-1.8 | 5,190-5,200 → 3.4-3.7 |
| Enhanced, walking | 124-125 → 21.7-22.8 | 1,437-1,439 → 218-249 | 5,080-5,102 → 672-678 |
| Enhanced, running | 130-131 → 23.3-24.1 | 1,433-1,462 → 217-237 | 5,084-5,086 → 658-670 |

- Walking, Enhanced at zoom 25 takes 12.3-12.4 ms a frame (median) instead of 15.8-15.9, its main thread 17.0 ms
  instead of 23.9 (means, with the chunks streaming in); running, 12.3-12.5 instead of 16.0, main thread 17.5-17.7
  instead of 24.6. Classic at zoom 25 takes 5.47 ms instead of 5.68-5.70 walking, 5.54-5.57 instead of 5.71-5.77
  running. Zoom 1 is within 0.2 ms, and Classic at zoom 12 within the launches' spread.
- Enhanced at zoom 12 took 0.3-1.2 ms longer a frame (median) on dev in these launches, idle as well as moving, and
  as long with no selection at all (below), while its GPU passes took 8.9-9.2 ms in both builds. Three interleaved
  launches of each commit put it at 0.13-0.25 ms of median and 0.02-0.17 of mean, with 0.6-0.9 ms less p90; the
  mean grows with the scene frame buffer's GPU time
  ([Enhanced at zoom 12, idle](#enhanced-at-zoom-12-idle-commit-by-commit)).
- The pushed selection changes 2.0-2.5 times a step in Classic and 2.7-4.3 times in Enhanced, alike in both builds.
  Each change modifies the land's material (its bind group prepared again, its chunks re-specialized) and, a frame
  later, the veil's two copies of it.

A scratch copy of dev with switches measured the ways out, one launch each (`mode`: as dev; no selection while the
player moves, the floor; the selection made from the player's cell, so once a step; the chosen lights pushed in tile
order rather than by score; both). Walking at zoom 25:

| Mode | land system, µs a frame | land modifications a step | frame median, ms | main thread mean, ms |
|---|---|---|---|---|
| Classic, as dev | 52.6 | 2.2 | 5.54 | 7.90 |
| Classic, no selection | 1.8 | 0 | 5.47 | 7.74 |
| Classic, from the cell | 3.2 | 0.78 | 5.33 | 7.63 |
| Classic, in tile order | 54.8 | 0.25 | 5.50 | 7.82 |
| Classic, both | 3.4 | 0.22 | 5.49 | 7.79 |
| Enhanced, as dev | 668 | 3.4 | 12.29 | 16.96 |
| Enhanced, no selection | 3.9 | 0 | 11.62 | 16.79 |
| Enhanced, from the cell | 37 | 0.94 | 11.75 | 16.71 |
| Enhanced, in tile order | 680 | 0.31 | 12.09 | 16.83 |
| Enhanced, both | 39 | 0.28 | 11.82 | 16.81 |

- Running gives the same picture: Enhanced at zoom 25, 12.57 ms as dev, 11.59 with no selection, 11.70-11.77 from
  the cell. At zooms 1 and 12 the modes scatter by up to 0.3 ms, not in the order of their selection's cost.
- So the selection while moving costs Enhanced at zoom 25 about 0.7 ms of median frame: the scoring takes 0.66 ms of
  main thread a frame (27,025 lights, about 25 ns each), and the modifications' share is about 0.2 ms (as dev → in
  tile order). In Classic both are within the spread. Single launches differ by about 0.1 ms here.
- In tile order the material changes only when the chosen set does, about ten times less often than its order. The
  land shader sums the lights, so the order changes only the sum's rounding.
- From the cell, the scoring runs once a step, but each run still takes Enhanced 0.7 ms at zoom 25. The lights chosen
  within a step would be the nearest cell's, not the sliding body's.

Not measured then, both exact: a spatial index of the lights (per chunk, scoring only those near enough to beat the
16th) would bring every zoom's selection near zoom 1's (16-24 µs for 463-772 lights); the static light uniform in a
storage buffer written in place, as the scene frame is, would leave the material untouched while the player moves.
The index and the tile order were done on 2026-12-11 (below); the index brought zoom 25 to 22-23 µs in Classic and
155 µs in Enhanced, not to zoom 1's.

#### The light index and the tile order

2026-12-11, release, dev a93e1011 against the change, both with the probe; the route and the views above, two
launches of each build per style, interleaved (dev, change, dev, change).

- The selection (`render/terrain/static_light_selection.rs`) scores only the lights of the cells that can beat the
  `LAND_STATIC_LIGHT_MAX`th it has. `LandStaticLightIndex` holds the lights by cells of 16 tiles and is made again only
  when the lights change (`RenderStaticLightInstances`' change tick). A cell bounds its lights' scores with its
  strongest light's strength at its nearest point to the player. The score grows with the strength and falls with the
  distance, rounding included, so no light scores above its cell's bound. The cells are visited best bound first, and
  the visit stops at the first whose bound is below the 16th score (a tie is scored).
- The chosen lights and their order are the full sort's. The tests compare them with it over random lights in many
  cells, with NaN and infinite places, sizes and foci, ties split across cells by the tile order and by the lights'
  order, and 0 to 5,000 lights.
- The uniform holds the chosen lights in tile order (then the lights' order), not by score. The system writes the
  material only when the uniform's bytes differ from the material's, so a step that keeps the chosen set leaves the
  material untouched. The land shader sums the lights, so the order changes only the sum's rounding.
- Harness quick tier against gpubake-final-q: 119 identical, 24 within, 0 changed. The within captures are the ones
  other builds show against that label (lava at night, the zoom-20 night draw order, Painterly), at most 1 level
  apart from the unstable night views.

| Dev → index | land system, µs a frame | static light writes a step | frame median, ms | frame p90, ms |
|---|---|---|---|---|
| Classic, walking, zoom 1 | 16.0-17.7 → 13.6-14.2 | 2.40-2.43 → 0.26 | 4.25-4.80 → 4.18-4.21 | 4.76-5.33 → 4.58-4.64 |
| Classic, walking, zoom 12 | 27.7-27.9 → 16.7-17.7 | 2.34-2.40 → 0.26 | 5.17-5.23 → 5.21-5.22 | 5.98-6.08 → 6.12-6.16 |
| Classic, walking, zoom 25 | 53.4-53.5 → 22.0-23.2 | 2.14-2.17 → 0.26 | 5.55-5.89 → 5.84-5.87 | 6.20-6.67 → 6.62-6.64 |
| Classic, running, zoom 1 | 16.4-18.1 → 13.8-14.3 | 2.44-2.47 → 0.28 | 4.28-4.76 → 4.21-4.29 | 4.78-5.17 → 4.66-4.83 |
| Classic, running, zoom 12 | 27.4-28.0 → 17.0-17.7 | 2.31-2.42 → 0.28 | 5.20-5.21 → 5.19-5.22 | 6.00-6.10 → 6.16 |
| Classic, running, zoom 25 | 52.7-53.2 → 22.0-22.9 | 1.97-2.00 → 0.28 | 5.66-5.85 → 5.82-5.87 | 6.44-6.60 → 6.64-6.68 |
| Enhanced, walking, zoom 1 | 21.2-23.4 → 17.7-18.2 | 4.40-4.43 → 0.31 | 4.94-5.20 → 4.92-4.95 | 5.54-5.79 → 5.49-5.57 |
| Enhanced, walking, zoom 12 | 213-222 → 58-60 | 4.17-4.23 → 0.31 | 9.11-9.88 → 9.89-9.98 | 10.29-11.22 → 11.18-11.37 |
| Enhanced, walking, zoom 25 | 659-665 → 155 | 3.49-3.54 → 0.31 | 12.27-12.33 → 11.79-11.83 | 82.8-82.9 → 82.9-83.0 |
| Enhanced, running, zoom 1 | 21.2-23.6 → 18.1-18.3 | 3.86-3.92 → 0.28 | 4.93-5.23 → 4.87-4.94 | 5.55-5.85 → 5.46-5.53 |
| Enhanced, running, zoom 12 | 213-227 → 58-61 | 3.50-3.75 → 0.28 | 8.97-9.77 → 9.91-9.94 | 10.46-11.21 → 11.33-11.45 |
| Enhanced, running, zoom 25 | 661-663 → 154 | 2.64-2.83 → 0.25-0.30 | 12.36-12.46 → 11.73-11.80 | 82.8-83.0 → 82.9 |

- Idle, nothing changes: the system takes 1.1-4.1 µs a frame in both builds and writes nothing.
- Each static light write modifies the land's material and, a frame later, the veil's two copies of it. The writes
  fall 7 to 14 times, to one every 3-4 steps: as often as the chosen set changes.
- Enhanced's selection at zooms 12 and 25 takes about a quarter of the full scoring's time (58-61 and 154-155 µs for
  8,353 and 27,025 lights), Classic's 60 % and 42 % (1,203 and 2,147 lights), and zoom 1's about 80 %. The index
  skips less here than on synthetic towns, where cells of 16 tiles were the best side (about 30 times less than the
  full scoring).
- In dev's first launch of each style, the campaign's first two, the GPU passes took 0.1-0.7 ms less in every view,
  idle too (Classic at zoom 12, 4.58-4.77 ms against 5.26-5.28; Enhanced 9.0-9.2 against 9.7-9.8), so dev's ranges
  reach lower. Against
  dev's second launch the medians agree within 0.1 ms, but Enhanced at zoom 25 is 0.45-0.6 ms shorter (walking
  11.79-11.83 against 12.27, running 11.73-11.80 against 12.36), near the 11.6 ms measured above with no
  selection. Enhanced at zoom 12 running is 0.14-0.17 ms longer (9.91-9.94 against 9.77; walking 9.89-9.98 against
  9.88), where the GPU bounds the frame (9.7 ms).
- In both builds, 11.5-12.4 % of Enhanced's frames at zoom 25 take 81-108 ms while moving (2.8 % idle, 86-89 ms),
  hence the 83 ms p90. Traced on 2026-12-12: each is a frame that answered the script's `status` request (every
  0.1 s moving, 0.5 s idle), whose `art.digest` hashed every collected static instance with SipHash, 79-83 ms over
  Britain's 1.27 million at zoom 25 (60 ms over 0.97 million at zoom 20), in every style; Classic's frames are short
  enough that its 6 % stayed above the p90. Frames with no request had none. The digest is now kept until the
  instances change and hashed with foldhash (25-31 ms when it is recomputed), and the static light and light sprite
  digests (2.3 and 2.5 ms in Enhanced) until their lights change: a `status` takes 0.2-0.3 ms.
- Left, both exact and not measured: the uniform in a storage buffer written in place (no material write at all, now
  one every 3-4 steps); each cell's lights sorted by strength, so a cell's scoring stops at its first light whose
  bound cannot beat the 16th.

#### Enhanced at zoom 12, idle, commit by commit

2026-12-10, release builds of 63a363a7, 2201e795 (the selection), 77b0f5e4 (the scene frame buffer), 0540b28b (the
land art lookup) and dev f5a31344, each with a scratch frame probe: the main world's First and Last, and the render
world's set boundaries, swapchain acquire (`prepare_windows`) included, on one clock. Idle 8 s after a 3 s warm-up,
orthographic 1900 x 1000, a human player, immediate present; Britain (1496,1628, z 10) and Yew (620,1020, z 0).
Three launches of each build, interleaved in three orders. Frame medians, ms:

| Build | Enhanced, Britain, zoom 1 | zoom 12 | zoom 25 | Enhanced, Yew, zoom 12 | Classic, Britain, zoom 12 | Classic, Yew, zoom 12 |
|---|---|---|---|---|---|---|
| 63a363a7 | 4.47-4.56 | 9.45-9.51 | 15.41-15.47 | 8.50-8.91 | 5.63-5.94 | 5.39-5.42 |
| 2201e795 | 4.58-4.67 | 9.51-9.61 | 14.62-14.76 | 7.98-8.09 | 5.78-5.91 | 5.39-5.44 |
| 77b0f5e4 | 4.57-4.64 | 9.60-9.73 | 14.61-14.78 | 7.95-8.04 (8.89) | 5.70-5.79 | 5.42-5.45 |
| 0540b28b | 4.65-4.70 | 9.61-9.66 | 14.64-14.70 | 8.00-8.09 | 5.79-5.89 | 5.39-5.49 |
| f5a31344 | 4.53-4.68 | 9.64-9.70 | 14.66-14.69 | 8.02-8.04 (8.78) | 5.74-5.81 | 5.42-5.45 |

In parentheses, a launch whose view drew more (GPU 8.2-8.3 ms instead of 7.5-7.6). Enhanced at Britain, zoom 12:

| Build | frame mean | frame p90 | GPU passes | swapchain wait | render world | main world, First to Last |
|---|---|---|---|---|---|---|
| 63a363a7 | 9.53-9.62 | 10.74-10.96 | 9.04-9.07 | 0.96-1.09 | 8.76-8.83 | 7.56-7.61 |
| 2201e795 | 9.53-9.61 | 10.00-10.08 | 9.00-9.04 | 3.29-3.32 | 8.87-8.98 | 7.76-7.88 |
| 77b0f5e4 | 9.62-9.73 | 10.12-10.24 | 9.04-9.12 | 3.25-3.41 | 8.95-9.08 | 7.86-7.97 |
| 0540b28b | 9.64-9.68 | 10.08-10.14 | 9.06-9.15 | 3.16-3.46 | 8.96-9.04 | 7.88-7.89 |
| f5a31344 | 9.64-9.70 | 10.10-10.17 | 9.06-9.12 | 3.12-3.63 | 8.98-9.06 | 7.83-7.93 |

- The frame is the GPU's: from 2201e795 on, the render world waits 3.1-3.6 ms a frame for the swapchain image, and
  it ends after the main world's Last in all frames but one of about 12,500. Between 63a363a7 and dev, the median grows
  0.13-0.25 ms, the mean 0.02-0.17, and the p90 falls 0.6-0.9 ms. At Yew, dev is 0.5-0.9 ms faster: there
  63a363a7's selection bounded the frame (GPU 90-92 % busy).
- 2201e795 leaves the mean as it was. In 63a363a7 the 1.7 ms selection held a compute thread, the render world's
  meshes to specialization took up to 1.73 ms instead of 0.28, and the frames alternated (p90 10.7-11.0).
- 77b0f5e4 adds up to 0.07 ms of GPU at zooms 1 and 12. Enhanced at Britain: 3.94-3.96 → 3.97-4.01 ms at zoom 1,
  9.00-9.04 → 9.04-9.12 at zoom 12. The transparent pass (art only) takes 0.02-0.03 ms more in the zoom 1 views and
  in Classic: Enhanced at Britain, zoom 1, 0.57 → 0.59; Classic at zoom 12, 0.98-1.00 → 1.02-1.03 at Britain and
  0.79-0.80 → 0.81-0.82 at Yew. At zoom 25, and at Yew's zoom 12 in Enhanced, it is within the spread. That fits the
  binding's instructions ([the scene's frame values](#the-scenes-frame-values)); the frame follows at Britain's zoom
  12, by 0.05-0.1 ms. The render world's prepare takes 0.1 ms longer (1.63-1.67 → 1.73-1.77 ms), hidden by the
  swapchain wait.
- 0540b28b changes nothing measurable.
- The main world's First to Last stretches: with the 1.7 ms selection in it, it was shorter.
- The values back in the materials' uniforms would undo the zoom's gain. A uniform binding of the same buffer needs a
  hand-written bind group (Bevy's `AsBindGroup` binds a buffer handle only as storage) and still reads a second
  binding; unmeasured.

### The scene's frame values

A modification of a material re-prepares its bind group and re-specializes everything it draws (0.33-1.00 ms of
frame for the land's, dev build, 675bc3cd). Every frame of a zoom modified the land material, for the zoom and, in
the orthographic camera, the client view scale, and the five art and ground materials, for the view scale and every
0.1 of zoom; the perspective camera's depth map (`sys_fit_perspective_depth`) modified all of them when it moved.
The zoom, the client view scale and the perspective depth map are now one `SceneFrame` in a storage buffer
(`SCENE_FRAME_BUFFER`, binding 119 of the land, art and ground materials), written only when one changes. Bevy 0.20
writes a `ShaderBuffer` of the same size in place, so no material that binds it is prepared again (bevy_render
storage.rs `prepare_asset`). `sys_write_scene_frame` runs after the camera sizes its projection
(`CameraUpdateSystems`) and before `AssetEventSystems`.

The zoom 1 → 12 → 1 animation (999 frames), before → after. The figures are ms, and the material modifications a
frame are those of the land, the art and the ground:

| | modifications | median frame | main thread | prepare | queue |
|---|---|---|---|---|---|
| Classic, orthographic, release | 3.0, 6.0, 2.0 → 0.006, 0.006, 0 | 6.99-7.12 → 5.88-5.92 | 9.39-9.44 → 8.48-8.59 | 8.45-8.54 → 7.22-7.23 | 3.67-3.69 → 2.63-2.74 |
| Enhanced, orthographic, release | 3.0, 6.0, 2.0 → 0.009, 0.012, 0 | 8.99-9.00 → 9.05-9.09 | 10.44-10.47 → 9.85-9.98 | 9.45-9.52 → 8.71-8.81 | 4.96-5.12 → 3.46-3.47 |
| Classic, perspective, release | 3.15, 2.38, 0.79 → 0.006, 0.006, 0 | 6.81-6.89 → 5.79-5.94 | 8.95-9.22 → 8.45-8.96 | 8.08-8.32 → 7.22-7.51 | 3.52-3.61 → 2.62-2.81 |
| Enhanced, perspective, release | 3.15, 2.39, 0.79 → 0.009, 0.012, 0 | 9.31-9.33 → 9.29-9.37 | 10.38-10.57 → 10.13-10.28 | 9.41-9.57 → 8.93-9.18 | 5.06-5.07 → 3.78-3.81 |
| Classic, orthographic, dev | 3.0, 6.0, 2.0 → 0.006, 0.006, 0 | 9.05-9.12 → 7.42-7.49 | 13.55-13.75 → 12.19-12.36 | 12.28-12.45 → 10.23-10.39 | 4.90-4.95 → 3.17-3.23 |
| Enhanced, orthographic, dev | 3.0, 6.0, 2.0 → 0.015, 0.012, 0 | 10.50-10.52 → 9.39-9.42 | 14.79-14.86 → 13.67-13.76 | 13.38-13.45 → 11.88-12.02 | 6.54-6.65 → 3.59-3.70 |

- Enhanced's zoom is bound by its GPU (about 10 ms), so its frame keeps its length.
- The few modifications left (6-15 in the 999 frames, none in the idle views) come at a few zooms on the way out (in
  Classic: the art's at 1.85 and 2.87, the land's at 9.0-10.3). Their writers are not the zoom's
  ([what still modifies a material](#what-still-modifies-a-material)).
- GPU times and the idle views at zooms 1, 12 and 25 are within the launches' spread. Three interleaved launches
  each resolve up to 0.07 ms more GPU at zooms 1 and 12
  ([Enhanced at zoom 12, idle](#enhanced-at-zoom-12-idle-commit-by-commit)).
- RADV compiler statistics:
  - The binding costs the land pixel shaders -33 to +58 instructions (Classic 23,279 → 23,246, Enhanced 23,988 →
    24,022, KR-like and UOD-Painterly +58) and 1-15 more spilled SGPRs.
  - The art's grows from 10,013 to 10,028 instructions and KR-like's client shadow from 7,815 to 7,823; the ground
    falls from 7,114 to 7,106.
  - Registers, waves and scratch are unchanged.

The orthographic land took the view scale a frame late: in 998 of the 999 frames its value differed from the
camera's, and now in none. The art took the zoom only once it had moved 0.1. The orthographic camera hid that, since
each view scale change wrote the zoom too. The perspective camera's view scale stays put, so a zoom from 19.98 to
20.03 drew the EC item water with the zoom before its threshold (ec_item_liquid.wesl `SHORELINE_FILTER_ZOOM`):
5,297-5,489 pixels (0.52-0.54 % of a 1280 x 800 view of Britain's shore, up to 105 levels) in Enhanced, KR-like and
UOD-Painterly, until the zoom moved on. Reached from 19.98, the view now matches the one reached from zoom 1 in every
style and both cameras. At 10.03 the two paths still differ as they did before:
- in the perspective camera, by the same pixel in every EC style, and by 16 in KR-like (11 before);
- in KR-like's orthographic view, by up to 28 pixels of 1 level, a count that varies between launches.

The harness's quick tier against gpubake-final-q gives 117 identical, 26 within and 0 changed.

### What still modifies a material

2026-12-10, dev 0540b28b, release, Britain (1496,1628, z 10), 1900 x 1000; Classic and Enhanced, both cameras. A
temporary probe set a bit for each writer that took a land, art or ground material mutably, and logged the bits with
each frame. In the zoom 1 → 12 → 1 animation (two cycles), every modification is on the first way out, none on the
way back or in the second cycle, and each follows a change of the data the material binds:

| Zoom | Material | Writer | Why |
|---|---|---|---|
| 1.85, 2.87 (Enhanced also 1.87, 3.27) | art | `sys_apply_pending_art_page_atlas_resizes` → `bind_sprite_art_atlases` | an art page atlas grows into a new image |
| 7.6-8.2, Enhanced only | land | `coverage/cache/runtime.rs` `sync_texture` | the EC stack cache grows its texture |
| 9.02, 10.16 | land | `sys_update_shared_land_material` (`atlas_changed`) | the tile atlas maps another page of the map (`AtlasParams::page_to_layer`) |
| a frame after each of the land's | land: the veil and its backdrop | `sys_sync_cave_mouth_veil_material` | they are copies of the land's material |

None writes an unchanged value or takes a material without changing it. A new image needs a new bind group, so the
atlas and the cache must modify their materials, unless they were made at their largest at the start. The page table
alone could leave the land's material untouched, in a storage buffer written in place as the scene frame is, together
with the veil's two copies; that saves two re-specializations of the land a session in this view.

## Method

How the per-pass timings, the frame against GPU time and the compiler statistics are taken and read: the
[renderer-profiling skill](../../skills/renderer-profiling/SKILL.md).

**Launches.** gp_measure.py extends `hp_measure.py` (both now in the skill's scripts): one preview launch per
style on Desktop 4,
isolated settings, the scenes visited through the control socket, 3 s of warm-up after the scene is ready and 5 s of
sampling per scene, the first diagnostics dump of each sample discarded. Each timed launch held the shared `BENCHMARK_RUNNING` marker. Baseline cells are the median of
two launches; the spread is the difference between them. Probes are one launch each; their savings are against the
baseline median, so a saving under about 0.3 ms at zoom 1 and 2-4 ms at zoom 50 is noise
([hidden_pixel_work.md](hidden_pixel_work.md#timings-of-the-implementation)).

**Probes** (diagnostic only, never committed; `make_trees.py` patches a copy of the assets). The art probes ran in
Classic and Enhanced only, to fit the time: every style draws the art and ground cards with the same two pipelines.

| Probe | What it removes | Styles |
|---|---|---|
| `noland` | the land: every land vertex is collapsed, so nothing of it is rasterized; its vertex shader still runs | all |
| `nggc` | nothing removed: the driver's shader-based primitive culling forced on (`RADV_PERFTEST=nggc`) | all |
| `offscreen` | the reverse of a cull: billboards wholly off screen are moved onto the screen as a degenerate point, so the clipper passes them on | Classic, Enhanced |
| `noshadow` | the shadow cards (KR-like client shadows, UOD-Painterly projected shadows) | KR-like, UOD-Painterly |
| `artattrs` | the art vertex shader's outputs but position, uv and uv_b, set to constants: the attribute volume | Classic, Enhanced |
| `vertexid` | the art batch mesh's vertex fetch: the corner and the quad's index come from the vertex index (same values) | Classic, Enhanced |
| `noart` | every art card's rasterization and shading, all passes: the art and ground vertex shaders still run, then collapse the card | all |
| `staticsoff` | the statics: the `enable_statics` setting off, so no batch is built or drawn (CPU and GPU) | Classic, Enhanced |
| `artdiscard` | the art and ground pixel shaders' work: they discard at once (rasterization and the vertex work stay) | Classic, Enhanced |
| `lightsoff` | the static lights: the `enable_static_lights` setting off | Enhanced |

Savings are **not additive**: removing the land lets the GPU's early depth test do other work, removing the statics
also removes their CPU work, and a probe that shortens the GPU time of a CPU-bound frame does not shorten the frame.

## Reproduction

The launch scripts moved to the [renderer-profiling skill](../../skills/renderer-profiling/SKILL.md)'s `scripts/`:
- `gp_measure.py`: the launches. It reuses `hp_measure.py` and the renderer-reference-validation harness.
- `shader_stats_table.py` (formerly `stats_table.py`) `RESULT.json`: the compiler statistics of a statistics launch,
  from its `app.log`.
- `hp_identity.py`: pixel identity of `hp_measure.py --capture` launches.

In [`gpu_frame_profile/`](gpu_frame_profile/):
- `make_trees.py WORKTREE OUT [PROBE ...]`: the probe asset trees (`base` is the unpatched copy).
- `runs.sh`: every launch, in order, from the scratch folder with the binary in `bin/` (a `cargo build -p
  dynamapper` of the commit above).
- `tables.py [frame] [pass] [geometry] [probes] [deltas] [detail]`: this note's tables from the result files
  (`deltas` is the probe table above).
- The `vertexid` pixel identity: `runs.sh`'s capture launches, then `hp_identity.py
  runs/identity-base.json runs/identity-vertexid.json`.
- [Far zoom](#far-zoom): its probes are patched copies of the assets, like `make_trees.py`'s, with each probe table
  row's change to `land_color` (`land/main.wesl`). The timings are `gp_measure.py` launches and the captures
  `hp_measure.py` launches, both with the zoom 4.9 scene (`zoomout-britain`) added. The miss share counts the
  pixels where red and blue dominate green in the `missmark` captures, less those of the baseline's. Those scripts
  were not kept in the repository.
- Item 4's KR-like art probes: patched copies of the assets like `make_trees.py`'s, each table row's change to the
  filter call in `art/main.wesl` or to `client_filter.wesl`, timed by interleaved `gp_measure.py --bench --style kr`
  launches. Those scripts were not kept either.
- [UOD-Painterly's land](#uod-painterlys-land): the preset probes set the afternoon preset's keys in the launch's
  `cache/settings/shaders/land.toml` before it starts; `onepass` and the cuts are
  patched copies of the assets. Timed by interleaved `gp_measure.py --bench` launches, pixels by `hp_measure.py
  --capture` launches compared with `hp_identity.py`. Those scripts were not kept either.
