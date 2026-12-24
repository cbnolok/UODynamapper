# Shader compiles and their overlay

What compiles when, why the land shader is built as it is, and how its registers were brought down. It holds today:
every render style has a land pipeline of its own, compiled in the background, and the land shader runs at 18 (Classic),
16 (Enhanced) and 14 waves (KR-like, UOD-Painterly).

All figures are from a Radeon 880M (RADV gfx1150, ACO, Mesa 26.2). "Cold" means an empty Mesa shader cache. "Demand" is
the peak of live vector registers (VGPRs) that ACO reports before it allocates them.

## The overlay

`render/shader_compiles.rs` keeps one book of what is compiling and `ui/overlays/shader_compiles.rs` draws it. Two
sources feed it:

- **Bevy's `PipelineCache`**, read in `RenderSystems::Cleanup`. It covers every material and compute pipeline that Bevy
  makes.
- **The app's own wgpu compiles.** Hold `begin_shader_compile(name)` around the creation, or call
  `shader_compile_started(name)` and `shader_compile_ended(id)` from any thread. Without either the user sees nothing of
  it. The export and the control socket's readiness (`waiting_pipelines`) count Bevy's pipelines only.

Creating a pipeline with wgpu blocks the thread that asks. RIFE, SPAN and the BC7 encoder therefore each have a warm-up
thread (`mobiles/compute_warm_up.rs`). RADV compiles pipelines of two threads side by side: BC7 with RIFE and SPAN took
20.8 s against 22.2 s one after the other. The encoder compiles only while a loaded animation package is BC7. Cold,
RIFE's pipelines take 469-473 ms on the matrix units, SPAN's 114 ms, and both together 637-641 ms (warm 56-58;
2026-11-22). The encoder's times are [below](#our-block-encoder).

## Cold start: the world waits for the window's pipelines

`render/world_draw_hold.rs` keeps the cameras off every render layer until the window's own pipelines are ready (about
41, 0.6-0.9 s even cold), at most `HOLD_LIMIT` (10 s). Without it the window stayed blank for the whole land compile.
Worse, Bevy's upscaling prepare **blocks the frame** on a view's blit pipeline when its format is new: turning to night
8 s into a cold start froze the app for 26-30 s, because the light buffer camera has its own format. Now the longest
frame there is 301 ms.

- Bevy's async compute pool has one thread (`app.rs`, c3c5bc6e, to save memory). More threads did not help while the
  land was a single pipeline (35.1-35.8 s with 1 to 20 threads, 2026-11-21). With the land smaller, two threads gave
  10.5-10.9 s against 10.9-11.7 (one run each): worth a repeated measurement.
- Bevy maps a screenshot's buffer on that same pool. **A capture requested during the cold compiles is taken at once but
  completes after them.**

## The land pipeline: shade_land inlined ten times

**NIR inlines every function call, so every call site is a copy of the function.** `shade_land` once had ten copies:
286,940 instructions and 32.5 s of compile for one pipeline. Keep every `shade_land` call and every material sample at
its one call site, in a loop over the passes (`compose_land`, `blend_ec_terrain_transitions`).

| Land fragment shader | Instructions | Compile |
|---|---:|---:|
| ten copies | 286,940 | 32.5 s |
| the neighbour blend as a loop | 260,612 | 25.9 s |
| both loops, the lead pass outside the pass loop (four copies) | 138,690 | 13.9 s |
| **both loops, two copies (cached and uncached): in the code** | 76,314 | 4.2-4.6 s |
| both loops, one copy with `cached` a runtime value | 48,864 | 2.3-2.4 s |

One copy was turned down: it costs 1.0 to 21.4 % of the frame in every style. The counts are of 2026-11-22; today's are
[below](#the-land-pipelines-registers-again).

wgpu's loop bounding is not part of this cost, because Bevy creates material shaders unchecked.

**A known harness change:** every change of this shader's layout moves the four acid-pools captures (KR-like and
UOD-Painterly over Classic land) on 0.01-0.03 % of their pixels, by up to 40 levels. They lie on 2x2 quads across a tile
seam, where an implicit derivative most likely depends on how the compiler laid the shader out (not traced to the
instruction). No layout is more right than another.

## The land pipeline's registers

ACO gives registers in steps, and the step sets how many waves a SIMD holds. Going from 4 to 6 waves took 25 to 33 % off
the frame in the three EC styles (2026-11-28).

| VGPRs | 56 | 64 | 72 | 80 | 96 | 128 | 168 | 256 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| waves | 18 | 16 | 14 | 12 | 10 | 8 | 6 | 4 |

A demand up to a step's size fits it at the lower steps. At the upper ones a demand of 122 (seen up to 125) got 128, 131
to 163 got 168, and 169 or more got 256.

**An early return inside a nested block, with code after it, keeps junk alive.** `nir_lower_returns` turns it into a
flag and a store. In a loop the returned variable then enters the header as undefined or as the last pass's value, and
stays live through the whole body. One such pass loop carried 107 of them. So every function that the pass loop inlines
returns once, at its end. A plain chain of top-level `if (c) { return a; } return b;` is harmless.

To check: in the final NIR of the fragment shader (`RADV_DEBUG=shaders,nocache`), count the phis of each loop's header
whose entry value is `undefined`. `ACO_DEBUG=liveinfo` prints each block's demand and live-in values.

Spilled scalar registers (SGPRs) go to lanes of a vector register, not to memory, and did not decide the waves.

## The land pipeline at 8 waves

What the pass loop must not carry (2026-12-07). A value made before the loop and used in it is live through every pass
and through the loops inlined in it:

- **The pass's tile** is read again from the atlas in each pass, not kept from outside.
- **The sample's uv and gradients** are made where they are used (`land_sample_uv`, `land_uv_gradients`).
- **The cache's place** is one packed `u32` (`EcTerrainCache.location`), and the cheap path one flag a fragment.
- **The depth is written before the colour,** so one value is live through `land_color` instead of the cell, the height
  and the position it is made of.
- **The uncached layer stack is passed by pointer** and declared in `compose_land_uncached`, the uncached call's own
  function. naga sets a function's variables to zero at its entry. Declared in `land_color`, the stack cost 22 scratch
  stores for every pixel, and frames up to 90 % longer at the same waves.

A neighbour that does not blend returns black, not the tile's own colour, which would stay live through the neighbour
loop.

## Per-style land pipelines: cost and gain

One pipeline for all styles could not go beyond 8 waves. The gain comes from making constants of the texture filter, the
blur, the bump, the texture variation and the sharpening, and for Classic the shading mode. Sharpening left as a uniform
costs Classic 24 and Enhanced 32 VGPRs. The transitions cost 6,000-8,000 instructions. Every strength stays a uniform,
so a slider compiles nothing, except the sharpening's when it leaves or reaches 0.

### Implemented

Since 2026-12-07:

- **The key** is `LandMaterialKey` (`render/terrain/mesh_material.rs`), derived from the material's uniforms. It reaches
  the shaders as `LAND_KEY_*` constants, which `land_bindings.wesl` reads. Every preset slot of a style has the same
  key, so a change of the time of day never compiles.
- **The other styles compile ahead** (`render/terrain/style_pipelines.rs`), one at a time, once the drawn land's
  pipeline is ready and nothing else compiles. Bevy has no call for this: `land_mesh_key` repeats what Bevy's
  `specialize_material_meshes` computes. **Check it at every Bevy update.** If the two differ, the app warns once and
  stops compiling ahead.
- **Until a new key's pipeline is ready the land is not drawn at all:** Bevy's `SetItemPipeline` skips it, and statics
  and mobiles stand on the clear colour, for seconds with a cold Mesa cache and about 0.2 s with a warm one. Each keyed
  switch of the shading dialog does it once per new value. A capture taken then shows no land, and its times are too good.
- **Not compiled ahead:** the cave mouth veil's blended copies, the debug override's keys, and anything in an export.

| | One pipeline | A pipeline per style |
|---|---:|---:|
| cold: the land is ready after | 8.0-8.1 s | 3.2-4.9 s |
| cold: nothing left to compile after | 11.3-11.5 s | 15.9-17.9 s |
| switch of style once settled | 0.08-0.1 s | 0.07-0.1 s |
| switch while the others still compile, cold | 0.1 s | 6.3-6.9 s |

Enhanced's frames became 9-17 % shorter, KR-like's and UOD-Painterly's 3-6 %.

## Packing the land tile's fields

Parked on the local branch `parked/land-tile-packing`: packing the tile's fields into fewer words brings the demand from
121 to 115 and is exact. Classic and KR-like gain 1-4 %, but Enhanced gets about 1 % slower, and no wave is gained. Two
lessons: common subexpression elimination undoes a value unpacked again at its use, and 16-bit floats change pixels.

## The blur kernel in groups of three

The nine-tap kernel is gone; the blur now reads blurred copies of the pages (`land_blur_levels`). What it taught:

- NIR merges two `if`s on the same condition only when nothing stands between them. Merged, their texture reads are in
  flight together. A rolled loop of the nine taps made each read wait for the last and cost 2.6-3.6 % of the frame.
- The order of floating-point additions is part of the image. Keep it when regrouping.

## The land pipeline's registers, again

Today's figures (2026-12-16). Run `shader_registers.py report` after any change to these shaders; it needs no app and
takes seconds ([how](../../skills/renderer-profiling/SKILL.md#did-my-shader-edit-cost-registers)).

| Land pixel shader | Classic | Enhanced | KR-like | UOD-Painterly |
|---|---:|---:|---:|---:|
| demand | 54 | 59 | 71 | 70 |
| VGPRs | 56 | 64 | 72 | 72 |
| waves | 18 | 16 | 14 | 14 |
| instructions | 18,102 | 22,466 | 29,100 | 26,705 |

KR-like has one register left before it falls to 12 waves, UOD-Painterly and Classic two, Enhanced five. The ground has
56 VGPRs and 18 waves, the mobiles 168 and 6. The art has 72 and 14, with [one register to
spare](gpu_frame_profile.md#dyed-statics-that-keep-their-undyed-parts).

Three things kept values live, and each has its cure:

- **A value made once and used on both sides of the peak.** Making it again at its use is not enough: NIR finds the
  equal expression and keeps the first. It has to be *another* expression with the same value: `land_pass_cell` takes
  the floor as `-ceil(-x)`.
- **A value made in a loop that does not change there.** NIR moves it before the loop, where it is live through all of
  it. Under an `if` in the loop it stays: the neighbours' cells, the variation's grid.
- **A product and its factors together.** `a / size + b / size` becomes `(a + b) * rcp(size)`, and all three are live
  where one value would do. A clamp the compiler cannot see through ends that (`CLIENT_FILTER_BOX_TAP_REACH`).

**An equal expression can still move pixels.** In the orthographic views whole lines of pixel centres lie exactly on a
texel's edge or a repetition seam, where the last bit of the sampled point decides which texel is read. Three edits that
are equal on paper changed 39 of the quick tier's 152 captures, by up to 123 levels. Each is now written so that it
rounds as it did before:

- the mip box's offsets are added whole, not wrapped into the rectangle first;
- the variation's grid edge stands behind a `select`, or the compiler folds it into the skew's constant;
- a tap's quarter turn is made by a rotation's products (`land_variation_turned_point`), not by swapping and negating.

So an edit to a sampled point needs the harness however exact it looks, and dev captured twice to show the harness's own
noise.

**Never wrap a texel by an integer remainder.** GPUs have no integer divider: one costs about 25 instructions an axis,
the same in floats five (`client_tap_texels`).

Waves of the options that no shipped preset draws with (Classic / Enhanced / KR-like / UOD-Painterly):

| Option | Waves |
|---|---|
| the bump (`LAND_KEY_NORMAL_MAPS`) | 14 / 10 / 10 / 10 |
| the blur | 16 / 12 / 12 / 12 |
| the sharpening | 14 / 12 / 10 / 10 |
| Classic's transitions on | 16 / 16 / 14 / 14 |

The frame times are in [gpu_frame_profile.md](gpu_frame_profile.md#registers-and-work-once-a-fragment).

## Our block encoder

`uot-gpu-compute` runs its own copies of block_compression 0.11.0's BC7 and BC1 kernels (MIT, CREDITS.md). The crate
compiles one BC7 pipeline for every quality, in about 21 s. Ours makes the profile's modes WGSL constants, so the driver
drops the modes it never runs.

**The numeric settings must stay in the storage buffer.** As constants the compiler folds and reorders the float math:
502 of 188,169 UltraFast blocks with alpha and 32 opaque Slow blocks came out different from the crate's. With them in
the buffer every profile matches byte for byte (test `our_kernels_encode_as_block_compression`).

| Profile, cold | With alpha | Opaque |
|---|---:|---:|
| UltraFast | 5.65 s | 0.98 s |
| VeryFast (Fast has the same modes) | 14.5 s | 5.6 s |
| Basic | 18.4 s | the same source as with alpha |
| Slow | 21.8 s | the same source as with alpha |
| BC1 | 0.25 s | |

Warm, every profile takes 12-15 ms. The kernels run without bounds checks, after an audit of every index (2026-11-22,
[atlas_page_compression.md](atlas_page_compression.md)): 1.6 times as fast.

The app compiles only the profile of the setting `world_rendering.mobile_bc7_quality`. One chosen later compiles on its
own thread while the encoder in use goes on, and no frame waits for it. In a busy app VeryFast took 27.7 s.

## Atlas page formats and what compiles

No Bevy pipeline depends on whether a package's pages are RGBA8888 or BC7: bindings are float textures, and both
atlases' branches are in the art shader. A shader def for the loaded formats would save at most 0.08 s a mobile pipeline
and recompile the mobiles whenever a package of the other format loads. Not done.

## Testing with a cold cache

Point `MESA_SHADER_CACHE_DIR` at a fresh empty directory under the scratch folder for the launch (never delete
`~/.cache/mesa_shader_cache`); RADV keeps its pipeline cache there too. The control socket's captures cannot time the
start (see above), Xvfb cannot present with RADV (no DRI3) and ffmpeg cannot grab an XWayland window off the active
desktop (BadMatch). A private headless KWin works: `dbus-run-session -- kwin_wayland --virtual --xwayland --width 1280
--height 800 --socket <name> <holder script>` gives a `DISPLAY` with DRI3 where the app presents, and `ffmpeg -f x11grab
-draw_mouse 0 -window_id <id>` records it. Hold the preview lock around it. About one recording in eight froze on one
frame while the app ran on (before and after the hold alike): check the recording, not only its timings (2026-11-21,
scripts under the scratch folder's `cold-start/`).
