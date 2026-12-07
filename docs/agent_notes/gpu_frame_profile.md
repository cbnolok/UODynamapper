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
  ns). Classic's costs 1.1-1.8 ns. The perspective city's opaque pass costs 2.6-7.5 ms more than the orthographic
  one's with 10 % more fragments, probably the distant land (not probed). The land is the land registers work's
  subject, not this note's.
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
- **Elsewhere:**
  - KR-like's art with the client filter costs 4.3 + 3.8 ms at zoom 1, against Enhanced's 1.5 + 0.65.
  - UOD-Painterly's fog costs 1.5 ms.
  - Shadow cards cost 0.2-0.5 ms.
  - The night adds 0.6-0.7 ms of GPU.
  - Classic's frame at zoom 1 is CPU-bound (5.2-5.7 ms against 2.9-3.7 of GPU).
- **The best exact win is a two-line shader change:** take the art quad's corner and index from the vertex index
  instead of the vertex buffer. It saves 7.3-7.8 ms of GPU at zoom 50 (frame: Classic 8.5 ms, Enhanced 6.3), and
  the captures are pixel-identical. Once the mesh drops its attributes, it also frees about 350 MB of batch meshes.
- **Next:** draw only the on-screen rows of each far-zoom batch. It is exact, because a batch's instances are sorted
  by row, and it takes an estimated 6 ms more at zoom 50.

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
4. **KR-like's transparent pass** (from earlier notes).
   - It runs the client filter, four texel loads a tap, for every covered fragment, only to discard the opaque
     texels: 3.8 ms at zoom 1 against Enhanced's 0.65.
   - Option 3 of [hidden_pixel_work.md](hidden_pixel_work.md#3-art-depth-from-the-vertex-and-a-strict-transparent-test)
     rejects those fragments by depth (0.5-2.5 ms in KR-like). It is built and held back on its exact ties, which are
     the user's decision.
   - The shadow cards are 0.2-0.5 ms (`noshadow`); option 2 already drops empty shadow batches.
5. **Smaller instances.**
   - A `SpriteInstance` is 144 B, read once per quad per pass from memory: 236 MB a pass at zoom 50.
   - Packing its small integer fields would be lossless: `layer`, `depth_class`, `flat_quad`, `hue_flags` and the
     shadow flags hold a few bits each.
   - Perhaps 1 ms a pass at zoom 50. Medium code (the Rust struct and three shaders), not measured.
6. **Glow entities batched** (CPU; `lightsoff` bounds it).
   - The 40 000-50 000 client light sprites at zoom 50 are one entity each.
   - [bevy_pbr_overhead.md](bevy_pbr_overhead.md) puts their cost at about 3.8 ms of CPU a frame in Enhanced by day,
     with none drawn.
   - Today the GPU-bound frame hides it: removing the lights altogether saves 0.5 ms of frame at zoom 50 by day and
     1.2 ms in the night city (0.5 of it GPU).
   - It becomes worth doing once items 1 and 2 make zoom 50 CPU-bound. Exact if the batches keep
     `ClientLightSpriteOrder`'s order. The code cost is medium to large.
7. **Classic's transparent pass at zoom 50** (10.8 ms, almost all vertex work).
   - A card whose decoded art has no texel between 0 and the cutoff draws nothing in it.
   - Classic art is binary, but its BC7 pages decode a few ghost texels with a little alpha
     ([atlas_page_compression.md](atlas_page_compression.md)), so skipping is not proven exact. It needs a per-art
     flag from the decoded pages.
   - Items 1 and 2 take most of this pass's cost anyway.
8. **UOD-Painterly's fog**, 1.5 ms at every view: a fullscreen pass of eight fbm evaluations, ALU-bound. No exact
   reduction found: a lower resolution or fewer octaves change the image.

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

## Method

**Per-pass timings.** With `log_render_breakdown`, the diagnostics dump now has a `Render passes` line
(`diagnostics.rs`, 835c4b78): every span of Bevy's render diagnostics with its GPU time and pipeline statistics
(vertex shader invocations, clipper invocations and primitives out, fragment shader invocations), one figure per view,
costliest first. `pass_timings.py` keeps it as `passes_gpu_ms` (fd307b66). The night composite got its own span.

- **The opaque span holds two phases.** `main_opaque_pass_3d` is one render pass: the opaque phase (the opaque
  statics, drawn first since option 1 of [hidden_pixel_work.md](hidden_pixel_work.md)) and then the alpha-mask
  phase (the land). Bevy times the pass, not its phases. Splitting them takes either a timestamp written between the
  phases inside the pass (`TIMESTAMP_QUERY_INSIDE_PASSES`, which RADV has; a patch to Bevy's opaque pass node) or
  the phases in two render passes (one more load and store of the colour and depth targets). Here the probes split
  them instead.
- **The transparent span** is every blended draw: the statics' transparent cards and, in KR-like and UOD-Painterly,
  their shadow cards; the cave veils; mobiles.
- **Views share span names.** The world camera, the light buffer camera (at night) and the UI camera each run
  `upscaling`, and at night both 3D cameras run the main passes. The line lists the views separately; the totals here
  sum them. The smoothed `render/*/elapsed_gpu` value of the diagnostics store averages the views, so the old
  `Render |` summary line under-reported a pass run by two views; it now sums them too.
- **Not timed:** render-target clears, buffer uploads and copies outside a pass, picking (on demand, not in steady
  frames), and the mobiles' compute (none in these views).

**Frame time against GPU time.** The frame time is the control socket's `frame_ms`, the GPU time the sum of the
passes, and "busy" the median of `gpu_busy_percent` (sysfs) while sampling. Where the frame is clearly longer than
the GPU sum and busy is under about 95 %, the CPU (or a wait on it) bounds the frame, and GPU savings show only in
part.

**Launches.** gp_measure.py extends hidden_pixel_work's `hp_measure.py`: one preview launch per style on Desktop 4,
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

**Compiler statistics.** `RADV_DEBUG=shaderstats,nocache` and `MESA_SHADER_CACHE_DISABLE=true` on separate,
untimed launches, so every pipeline compiles and is reported; the user's Mesa cache was not touched. `stats_table.py`
groups the reports by pipeline hash and names the scene that first compiled each.

## Reproduction

In [`gpu_frame_profile/`](gpu_frame_profile/):
- `gp_measure.py`: the launches. It reuses hidden_pixel_work's `hp_measure.py` and the renderer-reference-validation
  harness, so it runs from this worktree's layout.
- `make_trees.py WORKTREE OUT [PROBE ...]`: the probe asset trees (`base` is the unpatched copy).
- `runs.sh`: every launch, in order, from the scratch folder with the binary in `bin/` (a `cargo build -p
  dynamapper` of the commit above).
- `tables.py [frame] [pass] [geometry] [probes] [deltas] [detail]`: this note's tables from the result files
  (`deltas` is the probe table above).
- The `vertexid` pixel identity: `runs.sh`'s capture launches, then hidden_pixel_work's `hp_identity.py
  runs/identity-base.json runs/identity-vertexid.json`.
- `stats_table.py RESULT.json`: the compiler statistics of a statistics launch, from its `app.log`.
