# What Bevy's PBR machinery costs us

Would replacing Bevy's `Material` pipeline make the renderer faster? **No.** Everything Bevy does for PBR takes 0.06 to
0.10 ms of GPU a frame, and a pipeline of our own would be 1.5 to 3 thousand lines that follow Bevy's render internals,
for 1 to 2.5 ms of CPU summed over all threads. The cheap part of the gain, switching off what we do not use, is taken.
Studied on 2026-11-28 with Bevy 0.20.

## What we use of it

Land, art, art on the ground and light clips are `ExtendedMaterial<StandardMaterial, _>`. The base material brings the
alpha mode and so the phase; the shaders use Bevy's view and mesh bindings. The sorting of `Transparent3d` (distance,
then the depth bias, then Bevy's tie order) decides which art lies on top, so a replacement would risk the statics' draw
order ([DEPTH_SCALE_AND_KR_CLIENT.md](../dev_wiki/rendering/DEPTH_SCALE_AND_KR_CLIENT.md#ties-between-batches)).

Nothing uses Bevy's lights, clusters, shadows, probes, prepass, deferred rendering or fog.

## What is switched off

Together these took 10 to 13 % off the process's CPU at zoom 0.5 (0.6 to 1.3 ms a frame) and 1.5 to 6 % at zoom 50, with
the same pictures. The frame time stays, as the GPU bounds it.

| What | Where | Watch out |
|---|---|---|
| Light clusters | `disable_light_clustering`, `render/view/camera.rs` | `ClusterConfig::None` alone fails at the first frame with a zero-sized texture. Set `GlobalClusterSettings::gpu_clustering = None` first. This cut brings two thirds of the gain. |
| The `DirectionalLight` | no light is spawned | `StandardMaterial`s of ours must be `unlit`. |
| Deferred lighting | `custom_pbr_plugin_settings`, `app.rs` | Bevy 0.20 reads `prepass_enabled` nowhere. |
| `PostProcessPlugin` | `app.rs` | It also adds `MsaaWritebackPlugin`, which must be added back: with MSAA on, the UI camera loads the world's picture through it. The harness runs with anti-aliasing off and does not catch this. |

Later cuts (sprites, picking, scenes, TAA) are in [fps_and_cpu_targets.md](fps_and_cpu_targets.md#the-cpu-at-the-cap).

## What must stay on

| Switch | What breaks without it |
|---|---|
| Indirect drawing (`NoIndirectDrawing` on a camera) | The light sprites vanish at night: `render_deferred_light_sprites` (`render/lighting/light_scene.rs`) replays the light camera's batches through it, and warns once. Classic also gets 6 to 39 % slower at zoom 0.5. |
| GPU preprocessing (`use_gpu_instance_buffer_builder`) | The opaque pass draws nothing: no land, no masked art. |
| `GizmoRenderPlugin` | The outline of the hovered static goes. Its pipeline is built on `MeshPipeline`, so `PbrPlugin` cannot leave either. |

## Method

- **A/B by configuration.** One prototype binary read the cuts from an environment variable and was timed against itself
  without them, in Classic and Enhanced, over six views from zoom 0.5 to 50. The adopted code was then timed against the
  commit before it, three launches each in turn.
- **CPU a frame** is the process's user and system time over all threads (`/proc/<pid>/stat`) divided by the frames the
  app counted.
- **Per system,** a tracing layer summed each span's time by name. It adds about 0.5 µs a system run and slowed a frame
  from 4.1 to 6.1 ms, so its figures are shares, not costs. The tool is now the skill's [span
  trace](../../skills/renderer-profiling/scripts/span_trace/README.md).
- **Per pass,** `RenderDiagnosticsPlugin` gives the GPU time of every Bevy render span.
- **Pictures** were compared with the regression harness, all four styles, and by hand with MSAA 4x, FXAA and SMAA.
- **Set `reduce_unfocused_fps = false`.** Without it a launch that loses the focus follows the compositor's 60 Hz.
