# Frame rate and CPU targets

2026-12-13 and 14, from dev c154a9b7. The goal: reach docs/TODO.md's frame rates and a CPU target, every pixel kept.

## Targets

| Target | Frame |
|---|---:|
| 400 fps, orthographic, read as Classic at zoom 1, 1900 x 1000 | 2.5 ms |
| 144 fps, perspective, 1900 x 1000 | 6.9 ms |
| 60 fps fullscreen (2880 x 1692) on an integrated GPU, every preset | 16.7 ms |
| CPU at the 60 fps cap: a quarter of a core, all threads (chosen here, none was set) | 4.2 ms |

Measured on the Radeon 880M laptop (Ryzen AI 9 365, boost off), shipped-feature release builds
(`--no-default-features --features linux_wayland,linux_x11`), at Britain (map 1, 1496,1628) and the Minoc mountains
(2542,488).

**Two sets of clocks.** The baseline was timed on AC. Everything after it was timed on battery, in the low-power
profile, where the same build takes about a fifth longer. Compare a change with its own "before" only. The targets are
still to be timed on AC with all the changes in.

## What was done

### Schedules on one thread

`app/serial_schedules.rs`: most of our systems take microseconds, and handing each to a compute-pool thread cost more
than running it. With phase 1's two other changes (the world camera no longer writes the window, the UI's does, once;
the process metrics are read only while the overlay shows them), CPU per frame, uncapped, orthographic Britain:

| Style | before | after |
|---|---:|---:|
| Classic | 5.3 | 3.1 |
| Enhanced | 5.8 | 3.5 |
| KR-like | 6.4 | 4.3 |
| UOD-Painterly | 10.0 | 6.9 |

At the 60 fps cap on battery the process takes 34-42 % of a core instead of 51-57 %.

### The perspective camera's near plane

The land draws after the opaque statics and its vertex stage writes a depth in front of all its fragments' (61a9a9ef),
so that the GPU can reject it under the buildings before the costly land shader runs. In the orthographic camera that
saves 2.3 ms in KR-like; in perspective it saved nothing.

- **How it was found.** With the bound forced to the near plane (no rejection) KR-like's opaque pass went from 5.57 to
  7.89 ms in orthographic, and stayed at 8.00 and 7.99 in perspective. With it forced behind everything, both cameras
  rejected alike (5.27 and 5.27), so the test itself worked. Painting the depth showed the orthographic view over half
  of the depth's range and the perspective one in about a thousandth of it.
- **The cause.** The lens's near plane was 0.1 in front of a camera 128 units away at zoom 1, and the depth map is
  fitted so that the row of the projection matrix stays in front of that plane. AMD's coarse depth keeps 14 bits, under
  which the whole view fell into a few steps.
- **The fix** (`view/camera/perspective/depth.rs`, `NEAR_PLANE_SHARE`): the plane lies half the way to the nearest
  point the camera can show, never nearer than the lens's own.

Frame ms on battery, medians of two launches, before → after:

| Style | Britain | Minoc mountains |
|---|---:|---:|
| Classic | 3.94 → 3.45 | 2.66 → 2.35 |
| Enhanced | 7.28 → 5.34 | 6.12 → 5.23 |
| KR-like | 11.59 → 8.39 | 9.95 → 8.18 |
| UOD-Painterly | 23.68 → 18.47 | 19.16 → 16.96 |

### Classic's transparent pass

The transparent pass draws every static again for the texels under the alpha cutoff. Classic's art is cut out, so nearly
all of its cards drew nothing there. The statistics pass (`uot-gpu-compute`, `sprite_stats.wgsl`) now records whether a
sprite has any texel between empty and the cutoff, read from the page as the GPU decodes it, so the few arts whose BC7
blocks decode to a little alpha keep their card. The art's vertex stage collapses the others' cards in that pass, under
the nearest-texel filter only (Classic and Enhanced): the client's filter makes such texels at every edge.

Frame ms, battery, orthographic: Classic 3.25 → 2.56 in Britain (the pass 0.78 → 0.04) and 2.32 → 2.18 in the
mountains, as fast as dropping every upright card from the pass. Enhanced is unchanged: its art has soft edges.

The pass's batches are also drawn, with its material, by the light scene and by picking, which need the opaque texels
too; the cull is compiled out of both. The first build culled them in the light scene and changed the walls' shadows
in every Classic night view, which the harness caught.

### Walking

Ten seconds north over the open field (2111,810 to 2111,589, map 1), orthographic, battery, two launches each, c154a9b7
against all the changes: Classic 3.25 → 2.12 ms (308 → 471 fps) and 5.1 → 3.0 ms of CPU a frame; UOD-Painterly 16.88 →
16.21 ms and 9.5 → 6.7 ms of CPU. Frames over 33 ms: one before, none after.

## Where the targets stand

Battery timings with the changes in, so a pass here is a pass on AC; a miss may not be one.

| Target | Classic | Enhanced | KR-like | UOD-Painterly |
|---|---|---|---|---|
| Orthographic, 2.5 ms (Classic's) | 2.56 city, 2.18 mountains | - | - | - |
| Perspective, 6.9 ms | met (3.45) | met (5.34) | 8.39 | 18.47 |
| Fullscreen, 16.7 ms (before the cutout change) | met (7.74) | met (13.33) | 20.65; 16.70 on AC before any change | 42.23; 35.94 on AC before |
| CPU at the cap, 4.2 ms | 6.45 | 6.4 | 5.6 | 7.0 |

The perspective and fullscreen rows give the slower of the two places, Britain.

UOD-Painterly will not reach 60 fps fullscreen nor 144 in perspective on this GPU with its pixels kept: it needs less
than half its time, its opaque pass, mostly land, takes three quarters of the frame, and the exact savings there are nearly
spent ([gpu_frame_profile.md](gpu_frame_profile.md#uod-painterlys-land)). What is left changes the picture (a render
scale, or fewer blur taps), which is the user's choice.
