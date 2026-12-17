# Frame rate and CPU targets

2026-12-13 and 14, from dev c154a9b7. The goal: reach docs/TODO.md's frame rates and a CPU target, every pixel kept but
where the user chose otherwise (UOD-Painterly's blur).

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
profile, where the same build takes about a fifth longer. Compare a change with its own "before" only. The blur, the registers and the CPU at the cap
were timed on AC (their sections below).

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

### UOD-Painterly's blur

UOD-Painterly blurs its land a little (`enable_blur`, strength 0.28, radius half a pixel). The blur took nine taps of the
texture around each tap of the texture variation, the largest share of its land's time. It now reads blurred copies
of each texture, made once: `uot-gpu-compute` `tile_levels` shrinks a texture by 2 four times, each texel the 4 x 4
before it under the tent 1 3 3 1, in linear light, wrapping around the texture's own edges so that its neighbours on
the page never leak in. The copies are a texture of half the page atlas's size with four mips (RGBA8, about a third more
than the atlas's own layers), made on the GPU as each page is uploaded and again when the atlas grows, and only while
the land drawn blurs: in the other styles the binding holds an 8 x 8 placeholder (`LandPageAtlas::set_blurring`).

The shader (`blurred_albedo`) takes the level whose texel spans twice the radius, half a level nearer
(`BLUR_LEVEL_BIAS`), and mixes the two levels around it; level 0 is the texture itself. A simulation on the CPU of 24
Enhanced textures chose the bias: against the nine taps, a mean difference of 0.6 to 1.7 levels, at most about 35 on a
few texels, and up to 6 % softer at the farthest zooms. The first build faded the blur out below level 1 instead of
reading the texture there, which let the detail layer of a layered material show through at zoom 0.5 (3.4 % of the
pixels more than 8 levels off); with level 0 none are. Against the nine taps in Britain, the Minoc mountains and the
open field at zooms 0.5, 1 and 2 the mean difference is under one level. The user approved it from lossless videos
(2026-12-14).

Only the Enhanced and Kingdom Reborn land has copies: UOD-Painterly drawn with the Classic land source keeps that land
unblurred.

### The land shader's registers

The land pixel shader needed 128 VGPRs in UOD-Painterly and KR-like (8 waves) and 96 in Enhanced (10). Reading RADV's
statistics of the shader on the GPU for each edit, these brought it to 96 (10 waves) and 72 (14 waves), every picture
kept (the harness's quick tier, 152 views: none more than 1 level apart, bar one perspective night view that is unstable
by itself):

- An EC material's base texture is sampled through its own lookup slot, as its detail texture is: the tile's generic
  path held the missing, Classic-art and texmap branches live.
- The base and detail slots are read inside the variation's tap loop, and the blur reads its own slot, so that none is
  live across the loop.
- The variation's colour sum folds the plain tap in as it comes (`LandVariationColorSum`), three registers fewer.
- The EC transitions and the cave mouth make the fragment's cell from its world point; the second pass makes its alpha
  from the bank's weight in the pass loop; the variation's triangle is a bool.

Tried and dropped: one sampling loop over the base and detail layers (more registers), the quarter turn kept as a
cosine and sine, the cell floored in the neighbour loop (no change).

### Timings of the two

AC, the `balanced` profile, 2026-12-14 evening, after a system update (kernel 7.3.8, Mesa 26.2.8): the laptop also
became about 10 % slower for good in the middle of the evening, cause unknown, so only runs taken in turn are compared.
Medians of three runs, frame ms, Britain / mountains.

| | Orthographic | Perspective | Fullscreen |
|---|---|---|---|
| UOD-Painterly, both changes | 16.07 → 13.38 / 14.60 → 11.09 | 15.71 → 12.87 / 14.49 → 10.98 | 39.56 → 31.86 / 37.05 → 27.93 |
| KR-like, the registers | 7.55 → 7.22 / 7.03 → 6.50 | 7.35 → 6.97 / 7.06 → 6.55 | 18.40 → 17.34 / 17.91 → 16.70 |
| Enhanced, the registers | 4.31 → 4.01 / 4.23 → 3.81 | 4.25 → 3.98 / 4.13 → 3.78 | 10.38 → 9.61 / 10.26 → 9.31 |
| Classic, the registers | 2.09 → 2.06 / 1.82 → 1.78 | - | - |

### Walking

Ten seconds north over the open field (2111,810 to 2111,589, map 1), orthographic, battery, two launches each, c154a9b7
against all the changes: Classic 3.25 → 2.12 ms (308 → 471 fps) and 5.1 → 3.0 ms of CPU a frame; UOD-Painterly 16.88 →
16.21 ms and 9.5 → 6.7 ms of CPU. Frames over 33 ms: one before, none after.

### The CPU at the cap

2026-12-15, AC, the `balanced` profile, `pg.py --cap 60 --no-diag` (now the
[renderer-profiling skill](../../skills/renderer-profiling/SKILL.md)'s `frame_profile.py`; the shipped settings have
the render diagnostics off), three launches of each build in turn. Profiled with `perf record -e cpu-clock:u
--user-callchains --call-graph dwarf` on the cargo profile `profiling`, launched through a wrapper (Yama's ptrace scope
keeps perf from attaching).

About 11 % of a capped frame's CPU went to the executor between some 870 systems, and many were Bevy's own for
features nothing uses. Running systems every few frames instead was not taken: input lag, stutter, missed events, and
the scheduler's cost stays. Taken instead:

- The statics' collection on frames whose view holds still (7ede7827): the terrain parameters followed by their
  revision, the light signature worked out only when the lights change, the art pages of an unchanged assembly
  counted once.
- Bevy's sprite, 2D mesh, tilemap, 2D text and scene plugins off (b814b5a1); the UI keeps the image events it took
  from the sprite renderer.
- Bevy's picking, custom cursors, TAA and CAS off (314fe2fd); FXAA and SMAA, the only filters the settings offer, stay.
- The light sprites' tie order copied to the render world only when the sprites change, not for each sprite on
  every frame (2dc44791): nothing at the cap in Britain, 1.4-1.6 ms less a frame at zoom 50. Gone since 2026-12-17, as
  one entity draws the sprites.

CPU a frame, ms, Britain:

| Style | before (de7539db) | after |
|---|---:|---:|
| Classic | 3.22 | 2.76-2.8 |
| Enhanced | 3.46 | 3.0-3.1 |
| KR-like | 3.96 | 3.4-3.6 |
| UOD-Painterly | 4.57 | 4.1-4.2 |

The Minoc mountains, after: Classic 2.7, Enhanced 2.9, KR-like 3.2, UOD-Painterly 3.6.

UOD-Painterly takes 1.4 ms more than Classic at the same clocks: 24 % more instructions a frame (more passes to
prepare and record, its light sprites), and 0.52 instructions a cycle instead of 0.64. On this APU the CPU shares its memory with a GPU 71 % busy
instead of 18 %, so less GPU work in UOD-Painterly would lower its CPU time too.

Zoom 50 over Trammel, uncapped: every style is GPU-bound (Classic 124 fps, Enhanced and KR-like 63, UOD-Painterly 60,
the GPU 98-99 % busy); Enhanced takes about 10 ms of CPU a frame, against 24 ms on one compute-pool thread alone at
ec10c900. Most of what was left was Bevy's per-entity systems over the light sprites, one entity each until 2026-12-17
([gpu_frame_profile.md](gpu_frame_profile.md), item 6).

**The night, and one entity for the light sprites (2026-12-17).** CPU a frame at the 60 fps cap, ms, dev 25f2dd82 ->
the day's changes (million instructions a frame in brackets), AC, `balanced`, `frame_profile.py ab --cap 60 --no-diag
--perf-stat`, two launches each:

| View | Classic | Enhanced | KR-like | UOD-Painterly |
|---|---|---|---|---|
| Britain, day | 3.2 -> 2.8 (3.0 -> 2.9) | 3.0 -> 2.8 (3.3 -> 2.8) | 3.2 -> 3.3 (3.5 -> 3.0) | 3.6 -> 3.7 (3.5 -> 3.0) |
| Britain, night | 5.5 -> 3.3 (12.2 -> 3.8) | 6.6 -> 3.5 (17.1 -> 3.5) | 6.8 -> 3.6 (17.2 -> 3.6) | 7.1 -> 4.5 (17.4 -> 3.7) |
| Trammel, zoom 50, day | 4.7 -> 4.4 (9.2 -> 8.4) | 8.2 -> 4.2 (39.6 -> 5.4) | 8.9 -> 4.4 (39.9 -> 5.5) | 10.3 -> 4.7 (39.7 -> 5.5) |
| Trammel, zoom 50, night | 31.7 -> 9.6 (127 -> 32) | 78 -> 5.1 (340 -> 6.7) | 78 -> 5.1 (340 -> 6.7) | 77 -> 5.3 (341 -> 6.8) |

A night frame used to cost about twice a day's, because every light was drawn whether the view held it or not
(culled since: 100 M instructions at zoom 50 in Enhanced, 32 M in Classic), and the styles with light sprites paid for an
entity a sprite, by day too. The launches of one build differ by up to 0.5 ms of CPU and 1 % of instructions.

## Where the targets stand

On AC, 2026-12-16, after [the land's registers](gpu_frame_profile.md#registers-and-work-once-a-fragment) (frame ms,
Britain, the slower place; three launches each, with the render diagnostics on as in the timings above). Classic's
orthographic frame and the fullscreen ones of Classic and Enhanced are 2026-12-15's, on dev 23844f27, which was slower;
the CPU row is 2026-12-17's, from [its own section](#the-cpu-at-the-cap).

| Target | Classic | Enhanced | KR-like | UOD-Painterly |
|---|---|---|---|---|
| Orthographic, 2.5 ms (Classic's) | met (2.08) | - | - | - |
| Perspective, 6.9 ms | met (2.01) | met (3.38) | met (4.66) | 6.91, the mountains 6.01 (11.61 on 2026-12-15) |
| Fullscreen, 16.7 ms | met (4.6) | met (9.55) | met (11.86) | 16.91, the mountains 15.36 (28.9 on 2026-12-15) |
| CPU at the cap, 4.2 ms | met (2.8, at night 3.3) | met (2.8, at night 3.5) | met (3.3, at night 3.6) | met by day (3.7), at night 4.5 |

UOD-Painterly misses its two targets in Britain alone, by 0.01 ms in perspective and 0.21 (1.3 %) fullscreen.
What brought it there from 2026-12-15 on, each step with its picture kept or the user's approval:

- its fog at half resolution (0.6 ms off at 1900x1000, 1.5 fullscreen; [gpu_frame_profile.md](gpu_frame_profile.md)
  item 8) and its grunge noise baked into a texture (1.2 and 3 ms;
  [UOD-Painterly's land](gpu_frame_profile.md#uod-painterlys-land));
- no blur, first on the overlays (79743e52: 0.5 and 1.5 ms) and then on all its land, as the user preferred (c33f8ab2:
  0.4-0.6 and 1.1 ms);
- the noise of effects at strength 0 not read, the grunge texture read once a fragment
  ([e68dce73](gpu_frame_profile.md#effects-at-zero-strength): 0.1-0.4 ms);
- the texture variation's weights by multiplications instead of a power (f88835ec: 0.1-0.3 ms);
- the faint tails of the land's layers not drawn ([approved](gpu_frame_profile.md#faint-layer-tails): 0.7-0.8 and 2.45
  ms);
- the land's registers, and its static lights once a fragment (0.7 and 2.1 ms).

The user declined a render scale, cheaper effects and a land baked into a texture (2026-12-15), and no tighter land
depth bound keeps every pixel ([hidden_pixel_work.md](hidden_pixel_work.md)). KR-like's 6.97 and 17.34 ms of 2026-12-14
were taken while the laptop ran about 10 % slower (Timings of the two). At the 60 fps cap UOD-Painterly's CPU was 4.3 ms
a frame by day in Britain orthographic on 2026-12-15, spread over Bevy's schedule with no function above 1.5 %; it is
3.7 since 2026-12-17, and 4.5 at night.
