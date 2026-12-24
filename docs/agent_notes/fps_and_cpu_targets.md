# Frame rate and CPU targets

The renderer's frame time and CPU targets, where each style stands against them, what brought it there and what the user
declined. All are met but one: UOD-Painterly's CPU at night. Read this before any performance work, then
[gpu_frame_profile.md](gpu_frame_profile.md) for where a frame's time goes and the [renderer-profiling
skill](../../skills/renderer-profiling/SKILL.md) for how to measure.

| Target | Frame |
|---|---:|
| 400 fps, orthographic, read as Classic at zoom 1, 1900 x 1000 | 2.5 ms |
| 144 fps, perspective, 1900 x 1000 | 6.9 ms |
| 60 fps fullscreen (2880 x 1692) on an integrated GPU, every preset | 16.7 ms |
| CPU at the 60 fps cap: a quarter of a core, all threads (chosen here, none was set) | 4.2 ms |

Every pixel is kept, but where the user chose otherwise (UOD-Painterly's blur and the faint tails of its layers).

## Where the targets stand

Measured 2026-12-17 on the Radeon 880M laptop (Ryzen AI 9 365, boost off, on AC, the `balanced` profile), with
shipped-feature release builds (`--no-default-features --features linux_wayland,linux_x11`), in Britain (map 1,
1496,1628), the slower of the two places timed; the other is the Minoc mountains (2542,488). Frame ms, three launches
each, with the render diagnostics on.

| Target | Classic | Enhanced | KR-like | UOD-Painterly |
|---|---|---|---|---|
| Orthographic, 2.5 ms (Classic's) | met (1.90) | - | - | - |
| Perspective, 6.9 ms | met (1.97) | met (3.10) | met (4.07) | met (6.29, the mountains 5.84) |
| Fullscreen, 16.7 ms | met (4.18) | met (7.43) | met (10.67) | met (15.85, the mountains 15.06) |
| CPU at the cap, 4.2 ms | met (2.8, at night 3.3) | met (2.8, at night 3.5) | met (3.3, at night 3.6) | met by day (3.7), at night 4.5 |

UOD-Painterly's GPU targets in Britain were the last to be met: it took 11.61 ms in perspective and 28.9 fullscreen on
2026-12-15. What brought it there, in ms off at 1900 x 1000 and fullscreen:

| Step | 1900 x 1000 | Fullscreen |
|---|---:|---:|
| The grunge noise baked into a texture ([its land](gpu_frame_profile.md#uod-painterlys-land)) | 1.2 | 3 |
| The faint tails of the land's layers not drawn ([approved](gpu_frame_profile.md#faint-layer-tails)) | 0.7-0.8 | 2.45 |
| The land's registers, and its static lights once a fragment | 0.7 | 2.1 |
| The fog at half resolution ([item 8](gpu_frame_profile.md#ranked-optimizations)) | 0.6 | 1.5 |
| [The art's early depth test](gpu_frame_profile.md#the-arts-early-depth-test) | 0.6 | 1.1 |
| No blur on the overlays, as the user preferred | 0.5 | 1.5 |
| No blur on the rest of the land, likewise | 0.4-0.6 | 1.1 |
| The noise of effects at strength 0 not read ([effects](gpu_frame_profile.md#effects-at-zero-strength)) | 0.1-0.4 | |
| The texture variation's weights by multiplications instead of a power | 0.1-0.3 | |

**The user declined, on 2026-12-15,** a render scale, cheaper effects and a land baked into a texture. No tighter depth
bound for the land keeps every pixel ([hidden_pixel_work.md](hidden_pixel_work.md)).

## What holds the targets

### Schedules on one thread

Most of our systems take microseconds, and handing each to a compute-pool thread cost more than running it, so
`app/serial_schedules.rs` runs them on one. With the window written only once a frame and the process metrics read only
while the overlay shows them, it took CPU a frame from 5.3 to 3.1 ms in Classic and from 10.0 to 6.9 in UOD-Painterly
(uncapped, orthographic Britain, 2026-12-13).

### The perspective camera's near plane

The land draws after the opaque statics, and its vertex stage writes a depth in front of all its fragments', so that the
GPU can reject it under the buildings before the costly land shader runs. **With the near plane too close to the camera
that rejection stops working.** AMD's coarse depth keeps 14 bits. The lens's near plane was 0.1 in front of a camera 128
units away at zoom 1, so the whole perspective view fell into about a thousandth of the depth's range and a few coarse
steps.

`NEAR_PLANE_SHARE` (`view/camera/perspective/depth.rs`) puts the plane half the way to the nearest point the camera can
show, never nearer than the lens's own. In perspective Britain it took KR-like from 11.59 to 8.39 ms and UOD-Painterly
from 23.68 to 18.47 (on battery).

To check that the rejection works, force the bound to the near plane: an opaque pass that does not get longer rejected
nothing before (perspective before the fix, 8.00 and 7.99 ms; orthographic, 5.57 to 7.89). Then force it behind
everything: a shorter pass (5.27 ms in both) shows that the test itself works.

### Classic's transparent pass

The transparent pass draws every static again for the texels under the alpha cutoff. Classic's art is cut out, so nearly
all of its cards drew nothing there. The statistics pass (`uot-gpu-compute`, `sprite_stats.wgsl`) records whether a
sprite has any texel between empty and the cutoff, read from the page as the GPU decodes it, so the few arts whose BC7
blocks decode to a little alpha keep their card. The art's vertex stage collapses the others' cards in that pass, under
the nearest-texel filter only (Classic and Enhanced): the client's filter makes such texels at every edge.

In Britain the pass went from 0.78 to 0.04 ms, as fast as dropping every upright card from it. Enhanced is unchanged:
its art has soft edges.

**The light scene and picking draw the same batches with the same material** and need the opaque texels too, so the cull
is compiled out of both. Culling in the light scene changed the walls' shadows in every Classic night view.

### UOD-Painterly's blur

No preset blurs the land: the user preferred it without (2026-12-15). The option stays (`enable_blur`), in
UOD-Painterly's look and any other, and reads blurred copies of each texture instead of taking nine taps.

- **The copies.** `tile_levels` (`uot-gpu-compute`) shrinks a texture by 2 four times, each texel the 4 x 4 before it
  under the tent 1 3 3 1, in linear light, wrapping around the texture's own edges so that its neighbours on the page
  never leak in. They are made on the GPU as each page is uploaded and again when the atlas grows, and only while the
  land drawn blurs; otherwise the binding holds an 8 x 8 placeholder (`LandPageAtlas::set_blurring`). They take about a
  third more memory than the atlas's own layers.
- **The level.** `blurred_albedo` takes the level whose texel spans twice the radius, half a level nearer
  (`BLUR_LEVEL_BIAS`), and mixes the two levels around it. The bias came from a simulation of 24 Enhanced textures: a
  mean difference of 0.6 to 1.7 levels from the nine taps.
- **Level 0 is the texture itself.** Fading the blur out below level 1 instead let the detail layer of a layered
  material show through at zoom 0.5 (3.4 % of the pixels more than 8 levels off); with level 0 none are.
- **Only the Enhanced and Kingdom Reborn land has copies.** The Classic land source stays unblurred.

### The CPU at the cap

About 11 % of a capped frame's CPU went to the executor between some 870 systems, and many were Bevy's own for features
nothing uses. What was taken (2026-12-15):

- The statics are not collected again on frames whose view holds still: the terrain parameters are followed by their
  revision, the light signature is worked out only when the lights change, and the art pages of an unchanged assembly
  are counted once.
- Bevy's sprite, 2D mesh, tilemap, 2D text and scene plugins are off. The UI keeps the image events it took from the
  sprite renderer.
- Bevy's picking, custom cursors, TAA and CAS are off. FXAA and SMAA, the only filters the settings offer, stay.
- One entity draws all the light sprites (2026-12-17), and lights outside the view are culled. A night frame used to
  cost about twice a day's.

**Running systems every few frames was rejected:** it brings input lag, stutter and missed events, and the scheduler's
cost stays.

CPU a frame at the cap, ms, two launches each (million instructions a frame in brackets), before and after the light
sprites became one entity:

| View | Classic | Enhanced | KR-like | UOD-Painterly |
|---|---|---|---|---|
| Britain, day | 3.2 -> 2.8 (3.0 -> 2.9) | 3.0 -> 2.8 (3.3 -> 2.8) | 3.2 -> 3.3 (3.5 -> 3.0) | 3.6 -> 3.7 (3.5 -> 3.0) |
| Britain, night | 5.5 -> 3.3 (12.2 -> 3.8) | 6.6 -> 3.5 (17.1 -> 3.5) | 6.8 -> 3.6 (17.2 -> 3.6) | 7.1 -> 4.5 (17.4 -> 3.7) |
| Trammel, zoom 50, day | 4.7 -> 4.4 (9.2 -> 8.4) | 8.2 -> 4.2 (39.6 -> 5.4) | 8.9 -> 4.4 (39.9 -> 5.5) | 10.3 -> 4.7 (39.7 -> 5.5) |
| Trammel, zoom 50, night | 31.7 -> 9.6 (127 -> 32) | 78 -> 5.1 (340 -> 6.7) | 78 -> 5.1 (340 -> 6.7) | 77 -> 5.3 (341 -> 6.8) |

The launches of one build differ by up to 0.5 ms of CPU and 1 % of instructions, so compare the instructions.

UOD-Painterly takes more CPU than Classic for the same work: it runs 0.52 instructions a cycle instead of 0.64, because
on this APU the CPU shares its memory with a GPU 71 % busy instead of 18 %. Less GPU work in UOD-Painterly lowers its
CPU time too. No function takes more than 1.5 %: the work is spread over Bevy's schedule (Britain by day, 2026-12-15).

## Reading old timings

- On battery, in the low-power profile, the same build takes about a fifth longer than on AC.
- On the evening of 2026-12-14 the laptop became about 10 % slower for good, cause unknown. Compare a change only with a
  "before" taken in turn with it.
