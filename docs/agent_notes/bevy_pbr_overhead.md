# What Bevy's PBR machinery costs us (2026-11-28)

Question: would removing or working around the Bevy PBR pipeline give a significant CPU and GPU load reduction?
We use almost none of PBR's features, but every world draw goes through its Material pipeline.

**Answer: no.** The GPU work Bevy adds for PBR is about 0.06-0.10 ms per frame, which is 0.1-1.9 % of a frame (and the
renderer is GPU-bound in every measured view). On the CPU, the PBR-shaped Bevy systems take 25-38 % of the summed
system time, 1.6-6 ms per frame over all threads, but they run beside the GPU work and none of the measured frames is
CPU-bound. The four configuration cuts that keep the pixels (no clusters, no `DirectionalLight`, no prepass plugin, no
post-process plugin) take about 8 % (4-12 %, 0.5-1.0 ms summed over threads) off the process's CPU time per frame at
normal zoom and leave the frame time where it was. They are adopted ([Adopted](#adopted-2026-12-03)); measured
on the adopted code, they take 10-13 % off at zoom 0.5 and 4-12 % at zoom 4.9.
A replacement of the Material pipeline would be 1.5-3 k lines that track Bevy's render internals, with draw-order risk
in the statics, for 1-2.5 ms of summed CPU and at most 0.1 ms of GPU per frame.
Details, method and the replacement estimate follow.

## What we use

Verified in the sources at a065ee48 (Bevy 0.20):

- Four `MaterialPlugin`s, all `ExtendedMaterial<StandardMaterial, _>`: land (`render/terrain.rs`), art sprites and art
  ground (`render/statics.rs`), light clips (`render/lighting/light_scene.rs`). Every `StandardMaterial` is `unlit`
  but the player's marker cube's (`render/scene/player.rs`, hidden by default), which was lit until 2026-12-03.
  The base material contributes the alpha mode (blend state and phase: `Opaque3d`, `AlphaMask3d` for
  `AlphaMode::Mask(0.5)`, `Transparent3d` for `Blend` and `Add`) and, for the light clips, its base color texture
  (`light_clip.wesl` calls `pbr_input_from_standard_material` and `main_pass_post_lighting_processing`).
- From the shader side: `mesh_view_bindings::{view, globals}`, `mesh_functions` (`get_world_from_local`, `get_tag`),
  `view_transformations`, `forward_io::Vertex`, and `bevy_core_pipeline::fullscreen_vertex_shader` for our own
  fullscreen passes (night composite, fog).
- Core 3D: the opaque, alpha-mask and transparent phases with their sorting, the depth texture, MSAA (setting), the
  per-camera upscaling blit.
- Not used: lighting (one `DirectionalLight` is spawned in `render/lighting/dynamic_light.rs` with shadows off; none
  of our shaders reads it, only Bevy's lit shader for the marker cube above), clustered lights, shadows, light
  probes, the depth/normal prepass (land disables it, no camera has `DepthPrepass`), deferred, OIT, Bevy fog (ours
  is `postprocess/fog_pass.rs`), frustum culling (every draw entity has `NoFrustumCulling`; we select chunks
  ourselves), tonemapping on the world camera (non-HDR) and on the light camera (`Tonemapping::None`).

Mesh3d entities are few, because the statics are batched into our own instanced meshes:

| Style | View | Mesh3d (visible) | of them light glows | statics instances |
|---|---|---:|---:|---:|
| Classic | land-mountains | 102 (6) | 66 | - |
| Classic | city-britain | 547 (114) | 403 | 29 299 |
| Classic | city-britain-night | 547 (517) | 403 | 29 299 |
| Classic | crowd-30 | 147 (119) | 0 | 5 311 |
| Classic | zoomout-britain (4.9) | 1 836 (696) | 990 | 123 445 |
| Classic | zoomout-max (50) | 5 192 (72) | 5 112 | 2 329 098 |
| Enhanced | land-mountains | 409 (6) | 373 | - |
| Enhanced | city-britain | 804 (152) | 622 | 29 281 |
| Enhanced | city-britain-night | 804 (774) | 622 | 29 281 |
| Enhanced | crowd-30 | 323 (124) | 171 | 5 311 |
| Enhanced | zoomout-britain (4.9) | 3 140 (865) | 2 125 | 123 413 |
| Enhanced | zoomout-max (50) | 40 585 (110) | 40 467 | 2 328 708 |

The light glows are drawn by the light camera only, which is inactive by day.

## Method

Release build of a065ee48 with the `span_trace` feature (Bevy's `trace`, in every mode, so every variant pays the same
span cost) plus a scratch prototype (reverted, see [Reproduction](#reproduction)), 1900x1000 window
on Desktop 4 through the regression harness's `Launch`, frame limiter and vsync off, Radeon 880M (amdgpu, 4 GB
carve-out). Views, all at zoom 0.5 unless noted: land-mountains (1, 2542, 488, -5, statics off), city-britain
(1, 1496, 1628, 10) by day and at night, crowd-30 (1, 2112, 791, 0, 30 standing test mobiles of bodies 400, 401, 9,
12, 200 and 86), zoomout-britain (zoom 4.9) and zoomout-max (zoom 50). Styles Classic and Enhanced. Each view is
sampled for 8 s after it settles; frame time is wall time over the frames counted by the app, GPU busy is amdgpu's
`gpu_busy_percent`, and CPU per frame is the app process's user plus system time (all threads, `/proc/<pid>/stat`)
over the same frames.

Three measurement modes, each a separate launch:

- **clean**: no instrumentation; frame time and GPU busy. Used for every A/B.
- **spans**: a tracing layer that sums the duration of every span by name (system, schedule, sub-app) over 1 s
  windows. It slows the frame (6.1 against 4.1 ms at Classic land-mountains) and adds about 0.5 µs per system run,
  so its numbers are shares, not absolute costs.
- **gpu**: `RenderDiagnosticsPlugin`, the GPU timestamp of every Bevy render span (`render/<span>/elapsed_gpu`).

## CPU

Spans mode, per frame, summed over all threads; wrappers that run other schedules or wait on the GPU left out.
"PBR-shaped" is every system of `bevy_pbr`, `bevy_light`, visibility, `bevy_render::batching`, mesh and material
render assets, core 3D extract/prepare/sort, prepass, deferred, OIT and mip generation: the work a renderer of our own
would drop or replace.

| Style | View | Frame ms (spans) | All systems ms (runs) | PBR-shaped ms (runs) | Share | 3D pass recording ms |
|---|---|---:|---:|---:|---:|---:|
| Classic | land-mountains | 6.14 | 4.38 (873) | 1.63 (259) | 37 % | 0.035 |
| Classic | city-britain | 6.80 | 5.07 (874) | 1.92 (259) | 38 % | 0.069 |
| Classic | city-britain-night | 12.24 | 10.02 (928) | 3.14 (286) | 31 % | 0.498 |
| Classic | crowd-30 | 10.80 | 8.43 (879) | 2.96 (259) | 35 % | 0.114 |
| Classic | zoomout-britain | 11.84 | 9.65 (879) | 3.55 (259) | 37 % | 0.117 |
| Classic | zoomout-max | 54.42 | 14.21 (921) | 4.75 (259) | 33 % | 0.146 |
| Enhanced | land-mountains | 13.35 | 7.37 (881) | 2.55 (259) | 35 % | 0.055 |
| Enhanced | city-britain | 16.71 | 6.36 (884) | 2.39 (259) | 37 % | 0.083 |
| Enhanced | city-britain-night | 18.47 | 8.74 (934) | 2.68 (286) | 31 % | 0.565 |
| Enhanced | crowd-30 | 17.46 | 6.74 (886) | 2.53 (259) | 38 % | 0.095 |
| Enhanced | zoomout-britain | 43.60 | 9.96 (911) | 3.53 (259) | 35 % | 0.115 |
| Enhanced | zoomout-max | 80.68 | 23.84 (947) | 6.04 (259) | 25 % | 0.122 |

By kind, Classic city-britain (Enhanced city-britain within 25 % of it):

| Kind | ms | Largest systems |
|---|---:|---|
| GPU preprocessing and batching | 0.84 | `write_indirect_parameters_buffers` 0.41, `write_batched_instance_buffers` 0.16, `prepare_preprocess_bind_groups` 0.09 |
| Mesh and material extract, prepare, queue, specialize | 0.37 | `prepare_mesh_bind_groups` 0.06, `collect_meshes_for_gpu_building` 0.05, `prepare_mesh_view_bind_groups` 0.04 |
| Lights, shadows, probes | 0.24 | `prepare_lights` 0.07, `check_point_light_mesh_visibility` 0.02, `extract_shadow_lod_origin`, `upload_light_probes` |
| Clusters | 0.23 | `prepare_clusters_for_gpu_clustering` 0.09, `cluster_on_gpu` 0.04, bind groups and upload 0.06 |
| Prepass, deferred, OIT, mip | 0.14 | `prepare_prepass_view_bind_group`, `prepare_previous_view_uniforms`, `prepare_oit_resolve_bind_group` |
| Visibility | 0.11 | `check_visibility_cpu_culling`, `collect_visible_cpu_culled_entities` |

At zoom 50 in Enhanced the 40 000 glow entities move the weight to mesh extraction and specialization (2.5 ms:
`collect_meshes_for_gpu_building` 1.14, `extract_meshes_for_gpu_building` 0.48, the light clips'
`check_entities_needing_specialization` 0.20) and visibility (1.28 ms, `check_visibility_cpu_culling` 1.05), by day,
when none of them is drawn. That is a per-entity cost of our own making, not PBR's: batching the glows into instanced
meshes, as the statics are, would remove it under any pipeline. Done 2026-12-17: one entity draws them all from a
storage buffer ([gpu_frame_profile.md](gpu_frame_profile.md), item 6).

The render thread and the main thread run in parallel (pipelined rendering); a clean frame is bound by the GPU. When the
`nogpupre` cut (below) empties the opaque pass, the GPU idles and the Classic frame falls to 2.8-3.2 ms at
land-mountains: roughly the CPU floor of a frame, against 4.0-4.4 ms GPU-bound frames there.

## GPU

GPU mode, medians per frame. "PBR-shaped" sums clustering (5 compute passes and a readback), mesh preprocessing, bin
unpacking, uniform allocation, the auxiliary-views span (the directional light's empty shadow pass) and sparse buffer
updates. The light-scene columns read the value of the last night frame on the day views after the night view; they
are not drawn there.

| Style | View | Frame ms | GPU busy | Opaque 3D | Transparent 3D | Upscaling | PBR-shaped | PBR share |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| Classic | land-mountains | 4.38 | 90 % | 3.29 | - | 0.14 | 0.083 | 1.9 % |
| Classic | city-britain | 5.74 | 98 % | 4.11 | 0.89 | 0.15 | 0.070 | 1.2 % |
| Classic | city-britain-night | 7.46 | 98 % | 2.05 | 0.46 | 0.15 | 0.089 | 1.2 % |
| Classic | crowd-30 | 6.81 | 97 % | 4.44 | 1.38 | 0.19 | 0.092 | 1.4 % |
| Classic | zoomout-britain | 8.20 | 98 % | 5.51 | 1.70 | 0.21 | 0.086 | 1.0 % |
| Classic | zoomout-max | 50.49 | 99 % | 20.23 | 28.70 | 0.21 | 0.095 | 0.2 % |
| Enhanced | land-mountains | 13.32 | 100 % | 12.75 | - | 0.13 | 0.058 | 0.4 % |
| Enhanced | city-britain | 16.77 | 100 % | 15.08 | 0.90 | 0.19 | 0.063 | 0.4 % |
| Enhanced | city-britain-night | 18.86 | 99 % | 7.54 | 0.46 | 0.17 | 0.087 | 0.5 % |
| Enhanced | crowd-30 | 17.74 | 99 % | 14.89 | 1.75 | 0.19 | 0.092 | 0.5 % |
| Enhanced | zoomout-britain | 47.96 | 99 % | 44.92 | 1.89 | 0.21 | 0.091 | 0.2 % |
| Enhanced | zoomout-max | 81.91 | 100 % | 53.47 | 21.14 | 0.21 | 0.103 | 0.1 % |

Clustering is most of it (0.045-0.065 ms); every other PBR pass is 0.001-0.012 ms. The frame is our own shading in the
opaque and transparent passes; the hidden pixel work (fragments shaded but never seen, a separate study running at the
same time) is where GPU time can be won.

## Configuration cuts

Each cut was switched by an environment variable in one prototype binary (see [Reproduction](#reproduction)) and
measured in clean mode against the same binary without cuts. Single cuts: Classic and Enhanced, land-mountains,
city-britain by day and at night, zoomout-max, one launch each. The four usable cuts together (`set` below): those
views once more plus a second launch over all six views, both styles. The CPU column is the whole process (user plus
system time of all threads per frame), so it includes whatever the cut changes outside Bevy's systems. Base launches of
the same view differ by up to 3 % in frame time and CPU. `nogizmo` and `nogpupre` were measured earlier (Classic, six
views, partly disturbed by concurrent captures) and dropped at once.

| Cut | What it does | Frame time vs base | Process CPU per frame vs base | Usable |
|---|---|---|---|---|
| `nocluster` | `GlobalClusterSettings::gpu_clustering = None` and `ClusterConfig::None` on the world camera | -5.5 to +0.4 % | **-3.8 to -6.5 %** (0.3-0.8 ms) at zoom 0.5; -1.7 to +0.1 % at zoom 50 | yes |
| `nodirlight` | despawn the unused `DirectionalLight` | -1.7 to +2.5 % | -0.7 to +3.3 % | yes |
| `noprepass` | `PbrPlugin { prepass_enabled: false, add_default_deferred_lighting_plugin: false }`; Bevy 0.20 reads `prepass_enabled` nowhere, so only the deferred lighting plugin goes | -2.2 to +2.6 % | -1.2 to +3.7 %, two Enhanced cells +14 and +17 % that the set does not repeat | yes |
| `nopostfx` | disable `PostProcessPlugin` (bloom, depth of field, motion blur, chromatic aberration: unused); it also took MSAA's writeback, which the harness's runs (anti-aliasing off) do not use | -1.4 to +1.6 % | -3.4 to +2.5 % | yes |
| `noindirect` | `NoIndirectDrawing` on the cameras | Classic +6 to +39 % at zoom 0.5 with the GPU only 73-89 % busy; Enhanced -3.7 to +0.3 % | Classic +7 to +48 %; Enhanced -5.3 to +2.7 % | **no**: slower in Classic, and the night light sprites vanish (below) |
| `nogizmo` | disable `GizmoRenderPlugin` | within noise | 0.02-0.03 ms in spans | **no**: the hovered-static outline is drawn with gizmos |
| `nogpupre` | `PbrPlugin { use_gpu_instance_buffer_builder: false }` | -20 to -46 %, GPU 26-60 % busy | - | **no**: `Opaque3d` and `AlphaMask3d` draw nothing (opaque pass 0.0003 ms; the land and the masked art are missing), only `Transparent3d` draws; not investigated further |
| `set` | `nocluster`, `nodirlight`, `noprepass` and `nopostfx` together | Classic -7.3 to +2.5 %, Enhanced -1.0 to +0.2 % | **-4.4 to -12.3 %, median -8 %** (0.5-1.0 ms) at zoom 0.5-4.9; 0 to -3.9 % (0-0.6 ms) at zoom 50 | yes: pixels hold |

The frame time does not move beyond the run-to-run spread: the frame is bound by the GPU, and the 0.05-0.1 ms of GPU
work the cuts remove is below the resolution. The CPU saving is real and repeatable: the set takes about 8 % off the
process's CPU time per frame at normal zoom, two thirds of it from the clusters. In absolute terms that is 0.5-1.0 ms
per frame summed over threads, 3-6 % of one core at a 60 fps limit; uncapped, where the app renders as fast as the GPU
allows, the process burns about 8 % less CPU for the same frames.

### Pixels

Regression harness, quick tier, all four styles, baseline recorded with the prototype binary and no cuts:

- `nocluster`, `nodirlight`, `noprepass`, `nopostfx` and `noindirect` together (111 captures): 87 identical, 18 within
  tolerance, **6 changed**: every night capture of Enhanced and KR-like with light sprites
  (`britain-lamp-posts-night-darkness` 34 % of the pixels, `lava-dirt-local-lights` 35 %, `britain-torch-walkway`
  0.7 %, up to 167 levels). The lamp posts' light pools are gone. They are the light sprites that
  `render_deferred_light_sprites` (`render/lighting/light_scene.rs`) draws by replaying the light camera's batched
  `Transparent3d` items, with the batch ranges and indirect parameters indices that pass was written for; with
  `NoIndirectDrawing` they draw nothing. Not investigated further, since `noindirect` gains nothing (above).
- `set`, the same cuts without `noindirect` (the night captures, 40, all four styles): 24 identical, 16 within
  tolerance, **none changed**. The day and cave captures were identical or within tolerance with `noindirect` too, and they do not
  draw the light sprites.

Every capture within tolerance differs by at most 1-2 levels and has no pixel more than 4 levels off (0.000 %); all of
them are light fixtures. No base-against-base run separated that from run-to-run noise.

## Adopted (2026-12-03)

The `set`'s four cuts are in the code; `noindirect`, `nogizmo` and `nogpupre` are not.

- **Clusters**, `render/view/camera.rs` (`disable_light_clustering`): `ClusterConfig::None` is a required component of
  `Camera3d`, so every 3D camera gets it at spawn, the light buffer camera, spawned after the world camera, included;
  a Startup system sets `GlobalClusterSettings::gpu_clustering = None` first, against the zero-sized texture above.
  Test: `a_later_3d_camera_spawns_without_light_clustering`.
- **`DirectionalLight`**: `render/lighting/dynamic_light.rs` and its plugin are gone (with its empty shadow pass, the
  auxiliary-views span in [GPU](#gpu)). Its one receiver was the player's marker cube (`render/scene/player.rs`, shown
  with `hide_player = false` and `player_body = 0`), now `unlit`: a flat green, (13, 122, 7) in the frame, where the
  light made it a darker green with shaded sides, (16, 62, 16) on top. A commit of its own.
- **Prepass**, `app.rs` (`custom_pbr_plugin_settings`): as `noprepass`; in Bevy 0.20 only the deferred lighting plugin
  and its systems go.
- **Post effects**, `app.rs`: `PostProcessPlugin` disabled, `MsaaWritebackPlugin` added back. With MSAA on, the UI
  camera (order 10, `ClearColorConfig::None`, the world camera's sample count) draws over the world camera's output; its
  writeback first copies that output, the night composite and the fog included, into the multisampled texture the UI
  pass loads. `nopostfx` removed it unnoticed: the harness runs with anti-aliasing off.

The guard: `render_deferred_light_sprites` (`render/lighting/light_scene.rs`) replays the light camera's batched
`Transparent3d` items and needs indirect drawing for that; its doc says so, and it warns once (`LogAbout::Renderer`)
when the light camera's view has `NoIndirectDrawing`, set on the camera or added by `extract_cameras` on a GPU that
cannot cull (`LogGpuPreprocessingModePlugin` logs the mode at startup).

Pixels, the regression harness's quick tier in all four styles against a baseline recorded from dev before the cuts
(119 captures): 100 identical, 19 within tolerance, none changed. Of the 44 night captures 32 are identical and 12
within tolerance, 1 level off at most, except a perspective capture the harness marked unstable (3 levels); the day
captures differ by 2 levels at most, the caves not at all. Three scratch fixtures, the Britain lamp posts with MSAA 4x,
FXAA and SMAA, by day and at night in the four styles (24 captures), are all identical.

Timing, clean mode on the six views in Classic and Enhanced: dev 9e978206 against the same commit with the cuts, plain
release builds (no `span_trace`), three launches of each in alternating order (2026-12-03, 23:04-23:55). Conditions:
on AC with the balanced profile, CPU boost off and 2 GHz at most; `MESA_VK_WSI_PRESENT_MODE=immediate`; frame limiter,
vsync and `reduce_unfocused_fps` off; the app at normal priority on CPUs 0-3 and 10-13. Without
`reduce_unfocused_fps = false`, a launch that loses the focus to another preview window on Desktop 4 drops to winit's
reactive mode, and its frames follow the compositor's 60 Hz: a first run was discarded for that. One sample
(zoomout-britain, Classic, with the cuts) ran beside another agent's app. Medians, with the range of the three launches:

| Style | View | Frame ms, before / after | CPU ms per frame, before / after | CPU |
|---|---|---:|---:|---:|
| Classic | land-mountains | 3.11 (3.07-3.14) / 2.88 (2.83-3.02) | 5.03 (4.97-5.06) / 4.44 (4.41-4.47) | -11.8 % |
| Classic | city-britain | 5.19 (5.13-5.23) / 5.08 (5.03-5.23) | 5.96 (5.90-6.20) / 5.25 (5.23-5.36) | -12.0 % |
| Classic | city-britain-night | 6.84 (6.82-6.93) / 6.69 (6.63-6.84) | 9.37 (9.18-9.43) / 8.29 (8.26-8.34) | -11.5 % |
| Classic | crowd-30 | 4.83 (4.82-4.84) / 4.81 (4.72-4.99) | 6.00 (5.87-6.04) / 5.32 (5.27-5.45) | -11.3 % |
| Classic | zoomout-britain | 7.18 (7.16-7.24) / 7.25 (7.11-7.63) | 7.13 (6.89-7.18) / 6.26 (6.23-6.28) | -12.2 % |
| Classic | zoomout-max | 48.89 (48.31-49.31) / 48.98 (48.74-50.70) | 14.69 (14.66-14.80) / 13.84 (13.19-13.93) | -5.8 % |
| Enhanced | land-mountains | 9.16 (9.13-9.74) / 8.99 (8.98-9.49) | 6.10 (6.06-9.05) / 5.33 (5.25-5.33) | -12.6 % |
| Enhanced | city-britain | 13.40 (13.29-13.61) / 13.26 (13.26-13.78) | 7.20 (7.13-10.38) / 6.45 (6.44-6.46) | -10.4 % |
| Enhanced | city-britain-night | 15.25 (15.12-15.55) / 15.05 (15.01-15.06) | 11.54 (11.28-14.65) / 10.25 (10.20-10.31) | -11.2 % |
| Enhanced | crowd-30 | 12.67 (12.62-12.99) / 12.61 (12.39-12.61) | 7.29 (7.20-10.41) / 6.39 (6.36-6.63) | -12.3 % |
| Enhanced | zoomout-britain | 38.52 (38.45-40.55) / 38.36 (38.31-38.37) | 15.42 (15.07-15.46) / 14.79 (14.70-14.84) | -4.0 % |
| Enhanced | zoomout-max | 76.40 (76.23-76.58) / 76.47 (76.00-78.65) | 29.45 (29.37-29.64) / 29.01 (28.11-29.25) | -1.5 % |

The process's CPU time per frame falls 10-13 % (0.6-1.3 ms) at zoom 0.5 in both styles, and the ranges of before and
after do not overlap in any of those cells; median -11.6 % over the ten cells at zoom 0.5-4.9, more than the
prototype's -8 %. At zoom 50 it is 1.5-6 %. The frame time moves by -2.2 to +1.0 % with the GPU 99-100 % busy, except
Classic land-mountains, -7.5 %: the one view where the GPU was not saturated before (93 % busy), so there the saved
CPU time shows in the frame. The first Enhanced launch without the cuts ran 3 ms per frame higher in four views; the
medians leave it out.

## Replacing the Material pipeline (estimate, not built)

The smallest real replacement keeps `bevy_core_pipeline` (the Core3d schedule, its three phases and their sorting, the
depth texture, MSAA, the upscaling blit, our fullscreen passes) and replaces `MaterialPlugin` and `MeshPipeline` with
phase items of our own, as Bevy's `specialized_mesh_pipeline` and `custom_phase_item` examples do. `PbrPlugin` itself
cannot leave `DefaultPlugins` while we draw gizmos: `bevy_gizmos_render`'s 3D pipeline is built on `MeshPipeline`, and
the hovered-static outline (`render/picking/hovered_static.rs`) is drawn with gizmos.

What we would write:

| Part | What it replaces | Notes |
|---|---|---|
| Extraction | `extract_meshes_for_gpu_building`, material render assets | land chunks, art and ground batches, mobiles, glows, cave veils: tens to hundreds of entities, 40 000 glows at zoom 50 in Enhanced |
| Instance data | `MeshUniform`, GPU preprocessing, indirect parameters | four shaders read it through `mesh_functions` (`get_world_from_local`, `get_tag`); a plain storage buffer of transforms and tags would do, since every draw is already a big instanced mesh |
| View bindings | `mesh_view_bindings` (view, globals, plus the lights, clusters, shadow maps and probes we never read) | `ViewUniform` and `GlobalsUniform` are `bevy_render`'s and stay |
| Specialization | `MaterialPipeline` and `MeshPipelineKey` | MSAA samples, the light camera's HDR target, blend state per alpha mode, depth write and compare, the art sprites' depth bias and shader defs (mobile frames, client shadows), vertex layouts |
| Queueing | `queue_material_meshes` | `Opaque3d` and `AlphaMask3d` bins, `Transparent3d` with the same distance key and depth bias, render layers per camera (the light camera draws only glows) |
| Bind groups | `MaterialBindGroupAllocator` | `AsBindGroup` still builds them |
| Shaders | `forward_io`, `mesh_functions`, `mesh_view_bindings`, `view_transformations`, `pbr_fragment` | eleven WESL files import them; a bindings module of our own with the same group layout; the light clips stop calling `pbr_input_from_standard_material` |

Size: about 1.5-3 k lines of render-world Rust and 150-300 lines of WESL, against the roughly 9.7 k lines of draw code
in the eight files that use materials today. The work is mostly in specialization and queueing, not in the shaders.

Gain, upper bound: the PBR-shaped CPU minus what the replacement still does (extract, sort, queue and bind a few hundred
items, perhaps a fifth to a third of today's figure): about 1-2.5 ms per frame summed over threads at zoom 0.5, more at
zoom 50 in Enhanced, where most of it is the 40 000 idle glow entities (below). On the GPU at most 0.06-0.1 ms, 0.1-2 %
of the frame. Frame time would not move while the GPU is the bound, which it is in every view measured; at 60 fps the
CPU saved is 6-15 % of one core. The configuration cuts already take 0.5-1.0 ms of that, so the replacement's own gain
over them is about 0.5-1.5 ms (spans-mode figures, which overstate a little).

Risks:

- Draw order. The statics' depth ordering ([static depth ordering](static_depth_ordering.md)) relies on
  `Transparent3d`'s distance sort, the depth bias and Bevy's tie order; any difference changes pixels where art
  overlaps, and the full tier is the only check that covers it.
- Upgrade cost. `Material` is Bevy's stable surface; phase items, binned phases, GPU preprocessing and the
  specialization caches changed in every release from 0.14 to 0.20, and each port would land on us.
- Features we would rebuild before using them: MSAA paths, OIT, a prepass if the hidden-pixel work wants one, the
  retained specialization that 0.20 made incremental.
- Two pipelines for a while: gizmos keep `PbrPlugin` loaded, so its per-frame systems that do not depend on materials
  (clusters, lights, probes) stay unless cut by configuration, the same cuts as above.

## Recommendation

Against total frame time none of this is significant:

- **Do not replace the Material pipeline.** The GPU side can win at most 0.06-0.1 ms (0.1-2 % of the frame, under 0.5 %
  in Enhanced); the CPU side about 1-2.5 ms of summed thread time at normal zoom, half of it already within reach of
  the configuration cuts, and none of it shortens a GPU-bound frame. The price is 1.5-3 k lines that track Bevy's
  render internals, and draw-order risk in the statics.
- **The configuration cuts are cheap hygiene** (adopted, [above](#adopted-2026-12-03)), a few lines each: the `set`
  takes about 8 % off the process's CPU per frame (0.5-1.0 ms summed over threads) at normal zoom, two thirds of it
  from the clusters, keeps the frame time and the pixels (quick tier). Never `noindirect`, `nogpupre` or `nogizmo`.
  The `DirectionalLight` is dead code either way.
- **Where the load is**: GPU time is our own shading in the opaque and transparent passes (3-53 ms and 0-29 ms), which
  the hidden-pixel study covers; on the CPU, the per-entity cost of the 40 000 glow entities at zoom 50 in Enhanced
  (about 3.8 ms by day, none drawn) is the largest single item, and it is ours under any pipeline. It is gone since
  2026-12-17 ([above](#cpu)).

## Reproduction

The prototype was scratch code on a065ee48 and is not in the tree. To redo it:

- **Cuts**, read from a comma-separated `DYNAMAPPER_PBR_PROTO`: in `app.rs`, `DefaultPlugins.build()` then
  `.set(PbrPlugin { use_gpu_instance_buffer_builder: !nogpupre, prepass_enabled: !noprepass,
  add_default_deferred_lighting_plugin: !noprepass, ..default() })`, `.disable::<PostProcessPlugin>()` (nopostfx),
  `.disable::<GizmoRenderPlugin>()` (nogizmo). A plugin added after `DefaultPlugins` sets
  `GlobalClusterSettings::gpu_clustering = None` and inserts `ClusterConfig::None` on the `Camera3d` (nocluster),
  despawns `DirectionalLight` entities (nodirlight) and inserts `NoIndirectDrawing` on the `Camera3d` (noindirect).
  `ClusterConfig::None` alone fails at the first frame: the GPU clustering path creates a zero-sized "clustering dummy
  texture" (`Device::create_texture ... Dimension X is zero`); turning GPU clustering off first avoids it.
  Disabling `SpritePlugin`/`SpriteRenderPlugin` or the picking plugins panics (`bevy_ui_render::prepare_uinodes` needs
  `SpriteAssetEvents`, `bevy_ui::widget::viewport::viewport_picking` needs `HoverMap`), so those were dropped.
- **Spans**: a `tracing_subscriber::Layer` in `app/span_trace.rs`, selected by an environment variable in
  `init_bevy_logging`, that adds up each span's duration by name and writes the sums when the `update` span closes,
  once per second. It needs the `span_trace` feature (Bevy's `trace`); the A/B binary had it too, so every variant
  pays the same span cost.
- **Counts and GPU spans**: a `Last` system that writes the `Mesh3d`, material and camera counts and every
  `DiagnosticsStore` value to a JSON line per second; `RenderDiagnosticsPlugin` for the GPU spans.
- **Driver**: the harness's `Launch` with the frame limiter and vsync off, `teleport` and `set` over the control socket,
  `spawn_mobile` for the crowd, `status` at the start and end of each 8 s sample for the frame count, and
  `/sys/class/drm/card*/device/gpu_busy_percent` sampled meanwhile.
- **Pixels**: `visual_harness.py record` with the uncut binary, then `compare` with the cut set in the environment
  (`Launch` passes the environment on), quick tier, all four styles.
