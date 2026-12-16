# Shader compiles and their overlay

`render/shader_compiles.rs` keeps one book of the pipelines compiling and `ui/overlays/shader_compiles.rs` draws it
bottom right ("Compiling shaders done/total", a bar, the three running longest by name, their seconds once over 1 s).
A batch shows once one of its compiles has run 0.3 s and stays 0.5 s after its last one ends; a compile ready after
more than 1 s is logged at info level (`Shader compile: <name> ready after <s> s.`).

Two sources feed it:

- Bevy's render-world `PipelineCache`, synced in `RenderSystems::Cleanup`: an entry of `waiting_pipelines()` is
  compiling, one that left it is done (failed when its state is `Err`). Its name is the descriptor label and the file of
  its fragment (or compute, mesh) shader, as `pbr_opaque_mesh_pipeline (ground.wesl)`.
- The app's own wgpu compiles outside the cache: hold `begin_shader_compile(name)` around the creation, or call
  `shader_compile_started(name)` and `shader_compile_ended(id)` from any thread (plain data, no Bevy types; meant for a
  warm-up callback). Fed now: the GPU compute warm-up (`mobiles/compute_warm_up.rs`), every pipeline of
  `lib/support/uot-gpu-compute` by its label, on up to three threads side by side: RIFE's at startup (`RIFE conv
  Stride1/Leaky tile 64x32`, `RIFE pixel step: merge`), SPAN's at startup (`upscale conv 3x3/Silu tile 64x48`,
  `upscale prepare`), and the block encoder's (`BC7 encoder (UltraFast)`) only while a loaded animation package
  is BC7, from the first frame one is (below); the RIFE network when the warm-up did not give it,
  and the atlas steps (`rife_in_betweens/render.rs`, background pool); the static picking MSAA resolve
  (`gpu_picking.rs`, render thread, only with MSAA). The SPAN pipelines are warmed but not drawn with yet
  (2026-11-21).

## The GPU compute pipelines, one by one

Measured on the Radeon 880M (RADV STRIX1) in a release probe outside the app (2026-11-21), each pipeline created
alone in a fresh process; cold is a new empty `MESA_SHADER_CACHE_DIR`, warm the same folder again; the median of 3
(range):

| pipeline | cold | warm |
|---|---:|---:|
| block_compression BC1 | 118 ms (117–121) | 1.5 ms |
| BC2 | 128 ms (124–130) | 1.5 ms |
| BC3 | 133 ms (131–144) | 1.7 ms |
| BC4 | 13 ms (13–14) | 0.7 ms |
| BC5 | 22 ms (21–24) | 0.7 ms |
| BC7 (one pipeline for every quality) | 20.64 s (20.54–20.75) | 4.3 ms |
| `GpuBlockCompressor::new` (all six, serial) | 21.20 s (20.95–21.28) | 24 ms |
| `MobileBlockEncoder` (the compressor and the BC1 punch-through) | 20.91 / 20.95 s (2 runs) | 25 ms |
| RIFE and SPAN (`uot_gpu_compute::warm_up`) | 1.29 s (1.29–1.32) | 84 ms |

The naga parse and validation of the modules is 4 ms (bc1_to_5.wgsl) and 10 ms (bc7.wgsl) a process, cold or warm.
BC1 to BC5 together are 0.4 s, 2 % of the compressor. These rows are block_compression's own pipelines, which the
app no longer builds: uot-gpu-compute runs its own copies of the crate's BC7 and BC1 kernels (below), and the crate is
a dev-dependency, the reference the copies are checked against. In the app the compressor took 27 to 50 s cold (37 s in an
earlier run), with Bevy's own pipelines compiling at the same time on its async compute thread and the machine more or
less busy.

**RADV compiles pipelines of two threads side by side.** BC7 on one thread and RIFE with SPAN on another: 20.8 s wall
(20.5–21.1) against 22.2 s (21.9–22.3) one after the other, each as long as alone (RIFE and SPAN 1.32–1.42 s, BC7
20.4–21.1 s); BC1–BC5 against BC7: 20.7 s against 21.1 s summed. So the block encoder, RIFE and SPAN each have a
thread of their own and none waits for another.

In the app (dev build, Britain, Desktop 4, one run each on a shared machine, 2026-11-21), the warm-up's threads as
logged, and the world's land/art pipelines ready (`main.wesl`, `ground.wesl`; the window draws from 2.5 s on):

| build | packages | start | warm-up threads | world pipelines ready |
|---|---|---|---|---|
| one thread for all, every package | RGBA8888 | cold | 52.0 s (BC compressor 49.9 s; machine busy) | 50.1–51.1 s |
| | BC7 | cold | 28.1 s (BC compressor 26.6 s) | 32.3–33.0 s |
| | either | warm | 0.1–0.3 s | |
| encoder only with BC7, its own thread | RGBA8888 | cold | networks 1.4 s, no BC compile | 31.3–32.0 s |
| | BC7 | cold | networks 1.4 s, encoder 29.9 s (with BC1–BC5) | 34.6–35.2 s |
| three threads, BC7 only | RGBA8888 | cold | RIFE 1.0 s, SPAN 0.5 s, no BC compile | 31.8–32.4 s |
| | BC7 | cold | RIFE 0.9 s, SPAN 0.5 s, encoder 26.5 s | 32.2–32.9 s |
| | either | warm | 0.0–0.1 s each | |

The world waits for Bevy's own pipelines, not for these: with the machine quiet the BC7 compile costs the world about
a second, and with RGBA8888 packages nothing of block_compression compiles at all.

**RIFE on the matrix units (2026-11-22)** compiles less: 14 convolution compiles instead of 20: 8 matrix kernels and 6
on the shader cores (the Head's 3, and 3 for grids under 8 pixels, whose split-K reductions the matrix kernels
share), the pixel and frame steps unchanged. `warm_up::time_the_warm_up`
(dev test build, a new `MESA_SHADER_CACHE_DIR` for cold and the same again for warm, two runs alternated with dev
5c1b85d7's build):

| | dev 5c1b85d7 | RIFE on the matrix units |
|---|---:|---:|
| RIFE pipelines, cold | 831 / 856 ms | 469 / 473 ms |
| SPAN pipelines, cold | 115–118 ms | 114 ms |
| whole warm-up (RIFE and SPAN), cold | 1010 / 1034 ms | 637 / 641 ms |
| whole warm-up, warm | 81 / 86 ms | 56 / 58 ms |

A matrix kernel compiles in 23 to 34 ms, a shader-core one in 29 to 47 ms. In the app the warm-up's line reads "The
RIFE pipelines are compiled for the Matrix, in X s".

## Cold start: the world waits for the window's pipelines

With Mesa's cache empty (RADV, Radeon 880M, 2026-11-21) the startup pipelines take about 35 s (up to 48 s with the
machine busy), most of it the first land/art `main.wesl` pipeline. `app.rs` gives Bevy's async compute pool one thread
and Bevy compiles its queued pipelines on that pool, in the order it spawned them, so a pipeline waits for every one
spawned before it. The app did not freeze at the start (frames ran at about 50 fps), but the window stayed blank: the
blit to the window, egui's pipeline, the tonemapping and the screenshot pipeline were queued in the same frames as the
world's and came out only at the end, with the overlay of the compiles. Bevy's upscaling prepare calls
`block_on_render_pipeline` on a view's blit when its key is new; in the first frame that returns at once (the blit's
shader is not loaded yet), but a blit for a new format requested while compiles are in flight waits for all of them:
switching to night 8 s into a cold start (the light buffer camera, whose image has its own format, turning on) froze
the app for 26 to 30 s. No other `block_on` runs on the frame path, in Bevy 0.20 (egui's pipelines are read with
`get_render_pipeline`) or in the app.

`render/world_draw_hold.rs` holds the world back once, at the start: every `Camera3d` (the world camera and the light
buffer camera) starts active on no render layer, so its pipelines are not even requested but its blit is, until the
render world reports the window's pipelines ready (every view drawing to a target has requested its blit and no
pipeline is waiting), at most `HOLD_LIMIT` (10 s); then each gets its own layers and activity back. The first frames
queue only Bevy's own and the window's pipelines, about 41, ready in 0.6 to 0.9 s even cold; the world's queue behind
nothing, the window and the overlay draw while they compile (one batch with the GPU compute warm-up, which keeps it
open) and the world fills in as they arrive. While held, `WaitingRenderPipelines` counts the hold as one pipeline, so
the export and the control channel's readiness wait for it. Measured from the launch in a headless KWin (below), with
the 1280 x 800 session at Britain (1488, 1686), each style's afternoon; cold one run each, warm the median of 5:

| start | style | first presented, before | after | world drawn, before | after | longest frame until then, before | after |
|---|---|---|---|---|---|---|---|
| cold | Classic | 36.7 s | 2.4 s | 37.2 s | 36.3 s | 331 ms | 302 ms |
| cold | Enhanced | 35.2 s | 2.9 s | 36.0 s | 36.1 s | 304 ms | 305 ms |
| cold | KR-like | 35.2 s | 2.7 s | 36.3 s | 36.1 s | 318 ms | 320 ms |
| cold | UOD-Painterly | 35.2 s | 2.9 s | 36.0 s | 36.2 s | 309 ms | 314 ms |
| warm | Classic | 3.0 s | 2.3 s | 3.2 s | 3.1 s | 215 ms | 209 ms |
| warm | Enhanced | 2.8 s | 2.6 s | 3.4 s | 3.4 s | 222 ms | 214 ms |
| warm | KR-like | 3.5 s | 2.6 s | 3.5 s | 3.3 s | 241 ms | 224 ms |
| warm | UOD-Painterly | 2.8 s | 2.6 s | 3.4 s | 3.1 s | 221 ms | 218 ms |

The night switch 8 s into a cold start: before, one 26.5 s frame; after, at most 301 ms.

**More async compute threads do not shorten it.** The one thread dates from c3c5bc6e (2026-03-22, "Memory savings"):
Bevy's default of a thread per CPU left about 20 idle threads, and 0bd65dce/0251834c tried 4 and went back; nothing
in the app spawns on that pool, only Bevy's pipeline compiles and its screenshot readback. Measured with the pool at
1, 2, 4 and 20 threads (an environment override in a measurement build, not kept), the same headless KWin as below,
Enhanced afternoon at Britain (1488, 1686), two runs each (2026-11-21):

| start | async compute threads | world drawn | pipelines done | longest frame until then |
|---|---:|---:|---:|---:|
| cold | 1 | 35.8 s | 35.8 s | 394 ms |
| cold | 2 | 35.1 s | 35.0 s | 267 ms |
| cold | 4 | 35.3 s | 35.1 s | 252 ms |
| cold | 20 | 35.2 s | 35.1 s | 235 ms |
| warm | 1 | 3.4 s | 3.5 s | 251 ms |
| warm | 2 | 3.4 s | 3.4 s | 242 ms |
| warm | 4 | 3.4 s | 3.5 s | 237 ms |
| warm | 20 | 3.4 s | 3.5 s | 221 ms |

(One recording of the 20-thread cold runs never settled; its pipelines were done at 35.1 s like the other.) The cold
start is one pipeline: the first land/art `main.wesl` pipeline alone takes about 32 s in RADV however many others
compile beside it, and the rest are ready with it. 0.7 s (2 %) is within the run-to-run spread, so the pool keeps its
one thread.

The screenshot is the one thing still behind the batch: Bevy maps its readback buffer in a task on the same async
compute pool, so a capture requested during the cold compiles completes after them (the frame is captured at once).

## The land pipeline: shade_land inlined ten times

The 32 s pipeline is the land's (`shaders/world/land/main.wesl`, `LandMaterialExtension`). It has no shader def of its
own: styles are uniforms, so one land pipeline serves all four styles, and only one compiles. RADV's statistics
(`RADV_DEBUG=shaderstats`, Mesa 26.2.7, ACO) of the cold Enhanced start at dev 3eee2b00: 120 shaders, 398,839
instructions, of which the land's pixel shader 286,211 (256 VGPRs, 44,032 bytes of scratch, 1.51 MB of code, 5,032
branches, 7,554 SGPRs spilled). The next largest are the art and ground pixel shaders at 12,753 and 8,841; every other
shader is under 6,000.

Bevy creates material shader modules unchecked (`ValidateShader::Disabled`, `ShaderRuntimeChecks::unchecked()`), so
wgpu's loop bounding is already off for this module: it is not the cost. The cost is inlining. NIR inlines every
function call, so each call site of a function is a copy of its body. `shade_land` (sampling, blur, sharpening, bump,
grunge, KR micro-contrast, the three shading modes, light decals, transition blends) had six call sites, four in
`compose_ec_terrain`, which itself has two calls (cache hit and miss): ten copies. Bisected on the composed WGSL in a
standalone wgpu 30 probe (a pipeline with the app's 20 shader defs, a fresh `MESA_SHADER_CACHE_DIR` per compile, the
app's cold time reproduced):

| land fragment shader | pixel shader instructions | compile |
|---|---:|---:|
| dev 3eee2b00 | 286,940 | 32.5 s |
| `shade_land` returning its input | 10,645 | 0.8 s |
| one `shade_land` call site | 65,385 | 3.8 s |
| one call site, the eight-neighbour EC transition blend stubbed | 35,478 | 1.7 s |

So `shade_land` is about 276,000 of the 287,000 instructions. The EC transition blend (eight unrolled neighbour
material samples) is about 30,000 of a copy that can run it, but only the fragment's own tile runs it: the composed
passes call `shade_land` with a literal `ordered_coverage` of true, which drops it. The compile time grows faster than
the size.

**Committed: the neighbour blend loops.** `blend_ec_terrain_transitions` loops over a constant table of the eight
neighbour offsets, in the old order (west, east, north, south, then the diagonals) and with the same accumulation, so
its sums are the same: one inlined material sample, not eight. The probe's compile goes from 32.5 to 25.9 s (260,612
instructions, 7,208 spilled SGPRs) and the app's cold start by about 6 to 10 s (below), with no frame cost.

**Committed after the neighbour loop: one `shade_land` call site for the passes.** The rest is the ten copies. `compose_land`
replaces `compose_ec_terrain` and the two `shade_land` calls of `land_color`: it works out the passes first (the lead,
taken whole; an optional second one, mixed by its alpha: the all-liquid chunk's own layer under the bank, or without
EC transitions the dry bank; then the coverage layers above the lead) and runs them through one `shade_land` call in a
loop, in the old order. `land_color` calls it twice, with a literal `cached` (the cache hit, or no EC coverage at all;
and the uncached reconstruction): two copies. It costs Enhanced a little frame time (below), taken for the cold start. The
variants, Enhanced cold start in the probe:

| land fragment shader | instructions | code | branches | spilled SGPRs / VGPRs | probe compile |
|---|---:|---:|---:|---:|---:|
| dev 3eee2b00 | 286,940 | 1.52 MB | 5,047 | 7,554 / 0 | 28.9 to 32.5 s |
| neighbour loop (committed) | 260,612 | | | 7,208 / 0 | 25.9 s |
| pass loop alone, neighbours unrolled | 104,661 | | | 192 / 586 | 11.3 s |
| both loops, two `shade_land` copies | 76,314 | 0.39 MB | 1,757 | 113 / 1 | 4.2 to 4.6 s |
| both, the lead pass outside the loop (four copies) | 138,690 | 0.72 MB | 2,902 | 2,207 / 0 | 13.9 s (machine busy) |
| both, one copy (`cached` a runtime value) | 48,864 | 0.25 MB | 1,243 | 84 / 0 | 2.3 to 2.4 s |

Cold starts in the app (pipelines done, one run each, the headless KWin below at Britain, 2026-11-22):

| style | dev 3eee2b00 | neighbour loop | both loops, two copies | one copy |
|---|---:|---:|---:|---:|
| Classic | 38.3 s | 28.0 s | 12.5 s | 7.4 s |
| Enhanced | 35.6 s | 28.8 s | 11.4 s | 7.8 s |
| KR-like | 35.5 s | 29.1 s | 11.4 s | 8.1 s |
| UOD-Painterly | 38.3 s | 28.9 s | 11.2 s | 9.0 s |

Warm frame times (`frame_benchmark.py`, 1900 x 1000, the same binary with each tree's shaders on a warmed Mesa cache,
median ms of 2 launches; Enhanced again with 3 launches and the neighbour loop alone):

| camera | style | view | dev | both loops | change | Enhanced again: dev | neighbour loop | both loops |
|---|---|---|---:|---:|---:|---:|---:|---:|
| ortho | Classic | city-britain | 7.56 | 7.59 | +0.4 % | | | |
| ortho | Classic | land-mountains | 5.28 | 5.30 | +0.4 % | | | |
| ortho | Enhanced | city-britain | 18.90 | 18.96 | +0.3 % | 19.17 | 19.13 (-0.2 %) | 19.18 (+0.1 %) |
| ortho | Enhanced | land-mountains | 14.64 | 14.86 | +1.5 % | 14.74 | 14.69 (-0.4 %) | 14.96 (+1.4 %) |
| ortho | KR-like | city-britain | 24.85 | 24.44 | -1.7 % | | | |
| ortho | KR-like | land-mountains | 15.51 | 15.22 | -1.9 % | | | |
| persp | Classic | city-britain | 7.68 | 7.62 | -0.7 % | | | |
| persp | Classic | land-mountains | 5.29 | 5.31 | +0.3 % | | | |
| persp | Enhanced | city-britain | 17.94 | 19.04 | +6.1 % | 19.10 | 18.84 (-1.4 %) | 19.50 (+2.1 %) |
| persp | Enhanced | land-mountains | 14.64 | 15.13 | +3.3 % | 15.07 | 14.73 (-2.2 %) | 15.10 (+0.2 %) |
| persp | KR-like | city-britain | 24.54 | 24.42 | -0.5 % | | | |
| persp | KR-like | land-mountains | 16.82 | 16.75 | -0.4 % | | | |

Per launch, Enhanced land-mountains with both loops was slower in every one (0.06 to 0.58 ms); the neighbour loop
alone never was, so the cost is the pass loop's. The one-copy variant cost 1.0 to 21.4 % in every style and is
rejected.

The regression harness (full tier, all styles, 493 captures) with both loops: 452 identical, 37 within tolerance
(at most 1 level), 4 changed, all acid-pools in KR-like and UOD-Painterly over Classic land (cc/cc, ec/cc): 0.010 to
0.017 % of the pixels, at most 18 levels, on single-pixel lines along the tile seams. A rerun of each tree reproduces
both images exactly, but the pass loop alone (neighbours unrolled) changes them differently from launch to launch, and
putting the lead pass back outside the loop changes them too (at most 11 and 18 levels). Those pixels lie on the 2 x 2
quads across a seam, whose lanes sit on two tiles; most likely (not traced to the instruction) a derivative there reads
a lane that took another path: Classic textures take their footprint with `fwidth(uv)`/`dpdx(uv)` of the per-tile UV
(`blurred_albedo`, `apply_sharpening`) and implicit-LOD samples, so the value depends on how the compiler laid the
shader out, and dev's is no more defined than the loop's. The neighbour loop alone leaves the acid-pools captures
identical; over the whole full tier it gives 476 identical and 17 within tolerance (at most 2 levels, EC land in
Enhanced, KR-like and UOD-Painterly), none changed.

The main.wesl comments at the pass loop and the neighbour loop say why they are loops; keep every `shade_land` and
material sample at its one call site. The full tier against dev 72c65d90 when it was committed: 423 identical, 66
within tolerance (at most 2 levels, mostly KR-like and UOD-Painterly), and the same 4 acid-pools captures changed
(0.010 to 0.017 %, at most 18 levels).

## The land pipeline's registers

With the pass loop the land pixel shader was smaller, but at the hardware's cap. In the probe at dev a065ee48
(2026-11-28; `RADV_DEBUG=shaderstats,nocache`, Radeon 880M gfx1150, Mesa 26.2.7 ACO, the pixel shader in wave64):
82,128 instructions, 256 VGPRs, 18 VGPRs and 114 SGPRs spilled, 47,104 bytes of scratch, 424 KB of code, 4 waves
per SIMD (the app's own statistics, quoted in docs/TODO.md for the snow environment add: 82,108 instructions, the
same 18 VGPRs spilled).

**Where the pressure was.** `RADV_DEBUG=shaders` with `ACO_DEBUG=liveinfo` prints ACO's register demand per block
before allocation. Dev's peak was 265 VGPRs, in the cached copy's pass loop (deleting the uncached copy left it at
265). Into the busiest block of that loop came 246 live values, 67 of them phis of the loop's header; in the fragment
shader's final NIR the two pass loops' headers held 112 and 99 phis, 107 and 94 of them entering with an undefined
value. They are the previous pass's results of the functions the loop inlines. NIR inlines every call, giving each
its return variable; `nir_lower_returns` turns an early return inside a nested block into a flag and a store, and every
statement after it into a branch on that flag. SSA construction then cannot see that every path writes the variable
before it is read, so at the loop header the variable is a phi of undefined (entry) and its value from the last pass,
and ACO keeps it live across the loop body. `atlas_read_meta` (a whole `TileUniform` per inlined call) and its
`atlas_tile_texel` were most of them, then the colour of `sample_tile_albedo` and `sample_tile_albedo_grad`. A plain
chain of top-level `if (c) { return a; } return b;` makes none: NIR folds that flag, and rewriting the variation
helpers, `sample_ec_lookup_slot_rgba`, `sample_classic_land_art`, the filtered and client samplers,
`sample_ec_bump_environment` and `apply_sharpening` to one return gave the same code, instruction for instruction.
The second source was the carried state: `compose_land` made the lead and second passes' `TileUniform`s and grime
masks before the loop, 22 more values live through it.

**The occupancy steps.** Over about 40 variants, ACO gave 128 VGPRs (8 waves) to a demand of at most 122, 168 VGPRs
(6 waves) to a demand of 131 to 163, and 256 (4 waves) to every demand from 169 up; no variant came out at 192. So the
target is a demand of at most 163, and 8 waves would need 122.

**Options, measured** (probe statistics; demand is ACO's peak before allocation):

| land pixel shader | demand | VGPRs | waves | spilled VGPRs / SGPRs | instructions | code | probe compile |
|---|---:|---:|---:|---:|---:|---:|---:|
| dev a065ee48 | 265 | 256 | 4 | 18 / 114 | 82,128 | 424 KB | 6.3 to 9.4 s |
| `atlas_read_meta` and `atlas_tile_texel` return once | 193 | 256 | 4 | 0 / 111 | 81,242 | 420 KB | |
| the tile samplers alone return once | 238 | 256 | 4 | 0 / 108 | 81,529 | 422 KB | |
| both (committed) | 169 | 256 | 4 | 0 / 108 | 80,883 | 418 KB | 5.7 to 8.8 s |
| and each pass reads its tile in the loop (committed) | 151 | 168 | 6 | 0 / 121 | 80,717 | 419 KB | 5.6 to 8.7 s |
| the pass sources alone, on dev | 264 | 256 | 4 | 11 / 126 | 81,840 | | |
| pass sources, re-reading the fragment's own tile per pass too | 144 | 168 | 6 | 0 / 121 | 80,649 | 419 KB | |
| both returns, the blur kernel's nine taps summed as sampled | 163 | 168 | 6 | 0 / 109 | 85,103 | 440 KB | |
| both returns, the blur kernel a rolled loop of nine taps | 163 | 168 | 6 | 0 / 109 | 75,268 | 388 KB | |
| committed, and the blur kernel a rolled loop | 151 | 168 | 6 | 0 / 121 | 75,250 | 390 KB | |
| committed, without blur, sharpening, EC neighbours, CC transitions, variation | 131 | 168 | 6 | 0 / 60 | 50,779 | 258 KB | |

What each feature held at dev, by deleting it alone (demand, spilled VGPRs): the cached copy 241 / 0, the uncached
copy 265 / 12 (the peak is the cached copy's, and the copies do not add), sharpening 250 / 0, the texture
variation 244 / 0, the CC transitions 242 / 0, blur and the EC neighbours 259 / 6 each, the bump and the snow
environment 264 / 16 each, the client filter, grunge and the EC liquid nothing. No feature was the cause: each only
added to the junk carried around the loop.

The blur kernel's nine `sample_tile_albedo_grad` calls are where the peak sat once the junk was gone: the nine taps'
colours, 27 VGPRs, are all live at the weighted sum. Most likely NIR merges the nine calls' identical source branches
into one that samples every tap (summing each tap as it is sampled, which keeps the branches apart, costs 4,200
instructions and 200 branches more); a rolled loop of the nine taps, in
the same order and with the same sums, is one inlined sample (-5,500 instructions, -29 KB) but serialises the taps'
latency, and only UOD-Painterly blurs. With the pass sources committed the peak is elsewhere and the loop no longer
changes the demand.

**SGPRs.** The spilled SGPRs go to lanes of a linear VGPR, not to memory, and did not decide the VGPR count (a
variant with 35 spilled SGPRs got 128 VGPRs). At the SGPR peak most live SGPRs are wave64 lane masks: the exec masks
saved by nested divergent branches and comparisons NIR shares across the shader, such as `texture_size == 2`; the
rest are descriptors and uniforms. Dev's shader in wave32 (`RADV_PERFTEST=pswave32`, a diagnostic only: the app
cannot choose it per pipeline) spills 6 SGPRs, and 5 with the single returns. Reading uniform fields at their use was
not tried.

**Scratch.** The 44,032 bytes of scratch left without spills are 64 lanes of two 344-byte `EcTerrainStack`s
(17 `vec4<u32>`, 17 `f32` and a count), arrays the uncached reconstruction indexes at run time: most likely its own
stack and the copy `compose_land` takes by value. Only fragments the EC cache misses touch them, and the waves follow
the VGPRs alone (6 with this scratch); passing the stack by pointer would drop one copy (not measured).

**Frame time.** `frame_benchmark.py`, orthographic at 1900x1000, still, afternoon, its two views and the Dagger Isle
snow view (`dagger-isle-snow-environment-map`), one dev build with the three asset trees, median of 3 alternating runs
(range), all GPU-bound at 97 to 100 %:

| style | view | dev a065ee48 | single returns | and the pass sources (6 waves) |
|---|---|---:|---:|---:|
| Enhanced | city-britain | 16.92 (16.75 to 17.37) | 16.50 (16.33 to 16.51), -2.5 % | 12.31 (12.21 to 13.00), -27.3 % |
| Enhanced | land-mountains | 13.31 (13.27 to 13.46) | 13.05 (12.99 to 13.14), -2.0 % | 9.05 (9.00 to 9.14), -32.0 % |
| Enhanced | dagger-isle-snow | 12.81 (12.42 to 12.84) | 12.55 (12.44 to 21.16), -2.0 % | 9.13 (8.74 to 9.33), -28.7 % |
| KR-like | city-britain | 23.01 (21.54 to 23.04) | 21.01 (20.92 to 22.74), -8.7 % | 17.16 (16.93 to 17.66), -25.4 % |
| KR-like | land-mountains | 14.20 (14.07 to 20.57) | 13.62 (13.43 to 13.68), -4.1 % | 9.59 (9.57 to 9.85), -32.5 % |
| KR-like | dagger-isle-snow | 12.72 (12.64 to 27.77) | 12.24 (12.00 to 12.56), -3.8 % | 9.41 (8.72 to 10.10), -26.1 % |

UOD-Painterly (median of 3), with the blur kernel as a rolled loop on top of the committed shader as the third tree:

| view | dev a065ee48 | pass sources (6 waves) | and the blur kernel a rolled loop |
|---|---:|---:|---:|
| city-britain | 36.43 (36.24 to 38.78) | 27.33 (27.32 to 27.36), -25.0 % | 29.03 (28.44 to 29.88), -20.3 % |
| land-mountains | 26.34 (26.19 to 502.12) | 18.26 (18.26 to 18.28), -30.7 % | 18.84 (18.64 to 20.61), -28.5 % |
| dagger-isle-snow | 20.49 (20.38 to 21.25) | 14.65 (14.63 to 14.71), -28.5 % | 15.60 (15.59 to 17.17), -23.8 % |

The rolled blur loop costs 3 to 6 % against the committed shader for its 5,500 fewer instructions: the nine taps'
fetches no longer overlap. It is rejected.

Classic is not GPU-bound at this size (59 to 96 % busy), one run each: city-britain 6.03, 6.08 and 6.29 ms (dev, single
returns, pass sources), land-mountains 5.30, 5.30 and 5.38, dagger-isle-snow 5.74, 5.74 and 5.86, within a single run's
noise, while the GPU's busy share fell from 96, 79 and 70 % to 80, 64 and 59 %.

Other agents' harness and benchmark runs shared the GPU through the preview lock; three of the 54 view runs fell to 48
to 72 % GPU busy with long frames (the ranges' outliers) and leave the medians alone. The cold land compile did not
move measurably: probe, three alternating rounds while other agents ran, 6.3 to 9.4 s at dev, 5.7 to 8.8 s with the
single returns and 5.6 to 8.7 s with the pass sources.

The regression harness, full tier (594 captures in 40 launches, all four styles), dev a065ee48 against both commits,
one dev build with each asset tree: 538 identical, 56 within tolerance, none changed. 52 of the 56 differ by at most 2
levels (KR-like, UOD-Painterly, three Enhanced at night; the run-to-run noise of one binary). The other 4 are the
acid-pools captures in KR-like and UOD-Painterly over Classic land (cc/cc, ec/cc), as at every change of the shader's
layout above: 0.013 to 0.016 % of the pixels, 21 to 29 over the threshold, at most 32 and 11 levels, on the tile seams'
derivative quads.

**What was left then.** 8 waves need a demand of at most 122, and the committed shader without blur, sharpening, the EC
neighbours, the CC transitions and the texture variation still asks 131 (table above): only taking large features out
of the one pipeline would reach it. Re-reading the fragment's own tile in the loop as well brings the demand to 144,
inside the same 168 VGPRs, for an atlas read per pass; it was not taken. The SGPR spills are wave64 lane masks and
cost no waves. (The next section reaches 8 waves with every feature kept: the tile read again, and the other values
the loop carried taken out of it.)

Keep the functions the pass loop inlines (`shade_land` and everything it calls) returning once, at their end, when the
return sits inside a nested block with code after it, and keep the pass loop free of per-pass values made before it.
To check a change: in the fragment shader's final NIR (`RADV_DEBUG=shaders,nocache`), count each loop's header phis
whose entry value is an `undefined` (dev's pass loops held 107 and 94, now 1 each); ACO's print after it, with
`ACO_DEBUG=liveinfo`, gives each block's demand and live-in values.

## The land pipeline at 8 waves

Re-measured at dev f249eccb (2026-12-07; the probe and the GPU as above), the land pixel shader had 80,497
instructions, 168 VGPRs for a demand of 151 (6 waves), 0 VGPRs and 121 SGPRs spilled, 44,032 bytes of scratch and
418 KB of code. Its peak was the cached copy's pass loop again, but what ACO kept live there was no longer junk: values
the loop carried through every pass, and through the inlined loops inside it (the EC neighbours, the texture
variation's taps, the blur kernel), without needing them there. Each change below takes one group of them out. None
changes the arithmetic, so the image is the same (harness below), and none adds a pipeline, a shader def, a variant or
a call site.

| land pixel shader (each row adds to the one above) | demand | VGPRs | waves | spilled SGPRs | instructions | code | scratch |
|---|---:|---:|---:|---:|---:|---:|---:|
| dev f249eccb | 151 | 168 | 6 | 121 | 80,497 | 418 KB | 44,032 |
| the blur kernel's taps summed as sampled (1) | 151 | 168 | 6 | 120 | 84,603 | 438 KB | 44,032 |
| the EC terrain stack passed by pointer | 151 | 168 | 6 | 120 | 84,245 | 437 KB | 22,016 |
| each pass reads its tile; a neighbour that does not blend black | 138 | 168 | 6 | 120 | 84,154 | 437 KB | 22,016 |
| the sample uv made at each use; the depth before the colour | 131 | 168 | 6 | 136 | 84,185 | 437 KB | 22,016 |
| the cheap path a flag, Classic's vertex light the client shade, the cache packed | 124 | 128 | 8 | 145 | 84,202 | 437 KB | 22,016 |
| the plain tap's uv and the neighbours' world point made in their loops (committed) | 121 | 128 | 8 | 145 | 84,208 | 437 KB | 22,016 |
| committed, but the blur kernel summed at its end as before | 132 | 168 | 6 | 145 | 79,806 | 414 KB | 22,016 |

(1) Rows 2 to 6 also summed sharpening's four neighbours and the client filter's four box taps as sampled. Taking
both back out changed the demand by nothing and the instructions by 8, so only the blur kernel's sum is committed.

What each change takes out of the loop:

- **The blur kernel.** With the other values gone, the nine colours of `blurred_albedo_kernel` (27 VGPRs, all live at
  the old weighted sum) were the peak again: without the sum as sampled the committed shader asks 132 (last row). The
  sum keeps the old expression's order. It costs 4,400 instructions and 220 branches of code (the nine calls' source
  branches no longer merge, above), on UOD-Painterly's path alone.
- **The EC terrain stack.** `compose_land` took the uncached reconstruction's `EcTerrainStack` by value: a second
  344-byte copy per lane in scratch. `ec_terrain_stack_uncached` fills the caller's stack through a pointer, and
  `compose_land` reads it through one: 22,016 bytes of scratch instead of 44,032. The registers do not change. The
  stack belongs to `compose_land_uncached`, the uncached call's own function, because a function's variables are
  zero-initialized at its entry (naga's SPIR-V, inlined as it is): declared in `land_color`, the stack's zeros were 22
  scratch stores for every pixel of every style, and frames were up to 90 % slower (Classic the most) at the same
  waves. Inlined on the uncached path, only the fragments the cache misses write them, as at dev.
- **The pass tile.** The lead and the second pass took `tile`, the fragment's own `TileUniform`, so its fields were
  live through the loop. Each such pass reads the atlas at its source cell (the fragment's or the bank's), one atlas
  read more per pass (the 144 row of the section above). `ec_transition_neighbor_color` returned the tile's own colour
  with weight 0 for a neighbour that does not blend, which kept that colour live through the neighbour loop; it returns
  black, and the blend adds colour times weight, so the sums are the same.
- **The sample uv.** `shade_land` made the tile's sample uv and its gradients before the cheap path's test and kept
  them through every base-colour sample, blur and sharpening; `land_sample_uv` and `land_uv_gradients` make them at
  each use. The fragment writes its depth before its colour, so one value is live through `land_color` instead of the
  cell, the average z and the position it is made of.
- **Per-fragment values.** The cheap path's choice of pixels (`land_cheap_path`) is made once per fragment from the
  pixel position and passed to `shade_land` as a flag. Classic's vertex Lambert (`uv_b.x`) comes in as `client_shade`,
  which was 1 and unread in Classic, so one value is live through the passes instead of two. The EC terrain cache's
  location (the header texel, the stack texture's slot and the owning cell's corner) is packed into one `u32`
  (`EcTerrainCache.location`): x is at most 31 * 35, y below 32, the slot below 16 (`ec_terrain_cache` checks it) and
  the corner below 4.
- **The tap loops.** The EC material sample took the plain tiling's uv as a parameter, live through its tap loop; the
  plain tap now makes it from its own point, which is the fragment's, so the value is the same (the adaptive cheap path
  passes its quantization's cells, and the plain tap quantizes as before). The neighbour loop makes the fragment's
  world point from its cell and uv instead of carrying it.

ACO gave 128 VGPRs to a liveinfo peak of 125 (the sixth row), so the step to 8 waves lies a little above the 122 of the
section above; the committed shader's peak is 122 (one block; the next is 119), so a small change can cost the waves
again. The probe's compile is no slower: 6.5 to 7.2 s in the last runs, against 7.8 s at dev (one run each).

Frame times (frame_benchmark.py at 1900 x 1000, orthographic, zoom 0.5; one dev binary with the shaders of each tree;
the median of 3 alternating launches, 1 for Classic; ms):

| style | city-britain | dagger-isle-snow | land-mountains |
|---|---|---|---|
| Classic | 5.20 → 5.19 (-0.2 %) | 4.89 → 4.85 (-0.7 %) | 4.65 → 4.56 (-1.8 %) |
| Enhanced | 6.64 → 5.91 (-11.0 %) | 8.72 → 6.83 (-21.7 %) | 9.29 → 7.11 (-23.4 %) |
| KR-like | 11.03 → 10.23 (-7.2 %) | 8.81 → 7.23 (-18.0 %) | 9.74 → 7.80 (-20.0 %) |
| UOD-Painterly | 15.46 → 15.19 (-1.7 %) | 14.41 → 14.45 (+0.3 %) | 18.26 → 16.72 (-8.4 %) |

At trammel-overview (map 1 at 2550, 2025, z 0, zoom 50; one launch per style), Classic went from 32.04 to 31.62 ms,
Enhanced from 65.23 to 47.22, KR-like from 64.68 to 47.86 and UOD-Painterly from 65.40 to 51.47. Those runs are
rougher: every one had 13 to 16 frames over 100 ms, and the GPU was busy 80 to 91 % of the time.

The harness against dev f249eccb, with the same binary and the shaders from each tree (the committed `--tree`): the
quick tier, 104 captures identical, 23 within and 0 changed, all within 1 level but for
britain-perspective-zoom-20-draw-order's UOD-Painterly night (6 levels, a capture the harness marks unstable). The full
tier ran on the shader before the stack's move into `compose_land_uncached`, which changes no arithmetic: 658
identical, 105 within, 5 changed. Four of the changed are acid-pools in KR-like and UOD-Painterly over Classic land
(32 and 40 levels on 0.02 % of the pixels), known from the earlier work: quads across a tile seam, whose derivatives
the shader's order changes. The fifth, mobiles-ter-mur-dragon-behind-tall-building's UOD-Painterly ec/ec (40 levels
on 20 pixels along a wall's edge), recaptured within 1 level of the baseline with both dev and the committed shader.
The within are at most 2 levels, but for the night captures of Britain's perspective draw-order and lit-city
fixtures, 3 to 12 levels on a few pixels, by which dev's own runs differ: recaptured, zoom 10's night differs from
the baseline by 10, 7, 7 and 12 levels with dev as with the committed shader.

**What is left.**

- **The margin.** The committed shader's peak is 122 in one block: the client filter's sampled tap in the EC material
  sample of the neighbour loop, inside the cached copy's pass loop (the next block peaks at 119). Live there are the
  pass tile's merged fields (13), the neighbour's tile, the tap's and the variation frame's values and the
  fragment's cell. A value added to what the pass loop or the neighbour loop carries can take the
  shader back to 6 waves; the probe's `waves` shows it before a frame time does.
- **The blur sum's code.** It adds 4,400 instructions and 220 branches (5 %), which only UOD-Painterly runs: summing as
  it samples keeps the nine calls' source branches apart. A form that sums early and still lets them merge is left
  to try.
- **SGPR spills** went from 121 to 145. ACO spills them to VGPR lanes, not to memory.
- **Scratch.** The 22,016 bytes are the uncached stack, which only fragments the cache misses write.
- **10 waves** needs at most 96 VGPRs, 25 fewer than the demand now. Within one pipeline for the four styles, no
  further group of carried values that large was found; a shader specialized for Classic or Enhanced reaches it, one for KR-like or UOD-Painterly does
  not. Measured for
  comparison and not committed (it would be four variants), in a copy of the shaders whose style toggles were
  replaced by each style's afternoon preset as constants, so the compilers fold the other styles' code away:

| land pixel shader specialized for | demand | VGPRs | waves | spilled SGPRs | instructions | code |
|---|---:|---:|---:|---:|---:|---:|
| Classic | 69 | 72 | 14 | 43 | 27,540 | 141 KB |
| Enhanced | 87 | 96 | 10 | 77 | 26,944 | 139 KB |
| KR-like | 111 | 128 | 8 | 74 | 42,343 | 218 KB |
| UOD-Painterly | 113 | 128 | 8 | 143 | 52,937 | 273 KB |

Their frame times were not measured. The next section measures a key that keeps every setting, with the same waves.

## Per-style land pipelines: cost and gain

The question (2026-12-07): if each style had its own land pipeline, how much code would be duplicated, and how much
longer would the shaders take to compile? The preset-constant table above put every style toggle at the afternoon
preset's value. A real key must keep every setting the user can change, so this study measured that form. The
discrete switches become shader defs in the land pipeline's key, read by the shaders as constants. The strengths and
colours stay uniforms. All of it was measured in copies of the land shaders, not committed, in which each switch read
is replaced by the style's preset value and the default graphics settings (CC transitions off, EC on, sharpening 0, no
debug override). Shader defs would make exactly that. The probe, the GPU and the method are as above. The scripts are
in the scratch folder's `land-spec/`.

**Code.** No code is duplicated: there is one source, and the switch reads become constants. Bevy 0.20 composes a WESL
shader with a `constants` module that holds every `ShaderDefVal::UInt` and `Int` def as a `const`
(bevy_shader-0.20.0 `shader_cache.rs`, about line 249). A read such as `effects.texture_filter` becomes
`constants::LAND_TEXTURE_FILTER` and needs no `@if`. The compilers fold the comparisons and drop the dead branches,
as they did in the measured copies, which put the literal value in place of the read.

The land shaders read the discrete switches 45 times, all in `main.wesl` and `sampling.wesl`. Some other land modules
and the compute shaders that import them name the fields only in comments. The reads, by group:

| group | fields | reads |
|---|---|---:|
| mode | `effects.shading_mode` (3 is the debug flat mode) | 5 |
| model | `land_light.terrain_shading_model` | 3 |
| normals | `effects.normal_mode`, `land_light.enable_bent` | 2 + 2 |
| linear | `effects.enable_linear_filtering` | 6 |
| filter | `effects.texture_filter` | 4 |
| blur | `effects.enable_blur` | 1 |
| profile | `effects.post_process_profile` | 3 |
| grunge, grime, wash | `effects.enable_grunge`, `enable_kr_transition_grime`, `enable_kr_color_wash` | 2 + 1 + 1 |
| water | `effects.enable_water_animation` | 1 |
| bump | `effects.enable_normal_maps` | 1 |
| variation | `effects.land_texture_variation` | 1 |
| transitions | `effects.terrain_transition_flags` (2 bits from the graphics settings) | 4 |
| post | `global_light.enable_gloom`, `enable_tonemap`, `enable_grading`, `tone_curve` | 4 |
| cheap | `scene.adaptive_zoom_simplification` (the debug override's cheap path) | 2 |
| sharpen | `effects.sharpening_amount > 0`, a switch derived from a strength | 2 |

On the Rust side, `LandMaterialExtension` would get `#[bind_group_data(LandMaterialKey)]`, a key struct with a
`From<&LandMaterialExtension>`, and a `specialize` that pushes the defs into the vertex and fragment stages, as
`ArtSpriteMaterialKey` does with `MOBILE_FRAMES`. That is about 55 lines with docs for the minimal key below (sketch
in `land-spec/sketch.rs`), and about 110 for all 21 switches. Nothing else has to change:

- The uniforms keep their fields, which the strengths still need.
- `sys_push_land_uniforms_if_dirty` already rewrites the materials whose key derives from them.
- The cave mouth veil and its backdrop are clones of the land material, so they inherit its key.
- The debug override's mode 3 and cheap path become key values like any other.

**The switches that carry the gain.** The land pixel shader (probe, RADV statistics):

| land pixel shader | demand | VGPRs | waves | spilled SGPRs | instructions | code |
|---|---:|---:|---:|---:|---:|---:|
| dev (one pipeline) | 121 | 128 | 8 | 145 | 84,220 | 437 KB |
| preset constants (the table above, re-measured): Classic | 69 | 72 | 14 | 43 | 27,552 | 141 KB |
| Enhanced | 87 | 96 | 10 | 77 | 26,956 | 139 KB |
| KR-like | 111 | 128 | 8 | 74 | 42,355 | 218 KB |
| UOD-Painterly | 113 | 128 | 8 | 143 | 52,949 | 273 KB |
| every switch a def, sharpening a uniform: Classic | 80 | 96 | 10 | 19 | 22,420 | 115 KB |
| Enhanced | 98 | 128 | 8 | 39 | 21,413 | 110 KB |
| KR-like | 118 | 128 | 8 | 32 | 33,550 | 172 KB |
| UOD-Painterly | 112 | 128 | 8 | 85 | 46,681 | 239 KB |
| every switch a def, with sharpening's (full key): Classic | 69 | 72 | 14 | 19 | 20,161 | 103 KB |
| Enhanced | 87 | 96 | 10 | 39 | 18,367 | 93 KB |
| KR-like | 111 | 128 | 8 | 32 | 28,830 | 148 KB |
| UOD-Painterly | 112 | 128 | 8 | 85 | 41,982 | 215 KB |
| minimal key (10 groups, below): Classic | 70 | 72 | 14 | 24 | 24,172 | 124 KB |
| Enhanced | 87 | 96 | 10 | 79 | 25,620 | 132 KB |
| KR-like | 112 | 128 | 8 | 84 | 38,385 | 198 KB |
| UOD-Painterly | 113 | 128 | 8 | 105 | 44,596 | 228 KB |

The full key reaches the preset-constant table's waves only with a def for sharpening. Its strength is 0 in every
preset, but as a uniform its four-neighbour path costs Classic 24 VGPRs and Enhanced 32 (10 and 8 waves instead of
14 and 10). The full key then drops further below that table's instruction counts, because it also folds the
transitions, the cheap path, water, `enable_bent` and the post toggles.

Leaving one group at a time as a uniform, from the full key, shows which groups matter:

- **Waves, Classic** (14 → 12 or 10): mode (80 VGPRs), linear, filter, blur, bump, variation and sharpen (96 each).
- **Waves, Enhanced** (10 → 8): linear, filter, blur, bump and sharpen (98 to 112 demand).
- **Waves, KR-like and UOD-Painterly:** they stay at 8 waves whatever the key, since their demand is 111 and 112 with
  everything constant (10 waves needs 96).
- **Instructions only:**
  - transitions: +6,000 to +8,000 in every style;
  - cheap: +1,000 to +5,800;
  - KR-like's blur, which is off: +9,200;
  - UOD-Painterly's filter: +8,200;
  - grunge: +100 to +2,700;
  - model: +0 to +3,000;
  - KR-like's grime: +3,400.
- **Next to nothing** (at most +500 instructions): normals (the land relief slider's two thresholds), profile, wash,
  water and the four post toggles.

Together, the seven groups that cost Classic its waves left it at 80 VGPRs (12 waves). Grunge, or the profile, took
it to 72: `land_surface_normal`'s `shadow_grunge` (grunge on and profile 2) keeps the surface normal's code alive
in mode 0. The minimal key is those eight groups plus transitions and cheap, which change only with a graphics setting
or the debug override. It holds 28 of the 45 reads, with every style at its full key's waves.

**Compile time.** The probe ran cold (no Mesa cache), with the median of three rounds alternating the order, all in
one hold of the marker per round. The app ran cold at city-britain with a fresh `MESA_SHADER_CACHE_DIR` per launch:
the land pipeline's "Shader compile: pbr_opaque_mesh_pipeline (main.wesl) ready after" line, timed from its queueing
on Bevy's one compile thread, with RIFE, SPAN and the BC7 encoder compiling on their own threads beside it. "Warm" is
the probe's second compile with the first one's Mesa cache.

| land pipeline | Classic | Enhanced | KR-like | UOD-Painterly | all four |
|---|---:|---:|---:|---:|---:|
| probe, rounds 1-3: dev (one pipeline) | 5.4 s | = | = | = | 5.4 s |
| full key | 1.70 s | 1.66 s | 1.93 s | 2.73 s | 8.0 s |
| full key, sharpening a uniform | 1.78 s | 1.77 s | 2.07 s | 2.94 s | 8.6 s |
| preset constants (the table above) | 1.99 s | 1.98 s | 2.41 s | 3.49 s | 9.9 s |
| probe, rounds 4-6: dev | 6.1 s | = | = | = | 6.1 s |
| minimal key | 2.03 s | 2.15 s | 2.68 s | 3.06 s | 9.9 s |
| probe, rounds 7-9 (all three together): dev | 7.6 s | = | = | = | 7.6 s |
| full key | 1.88 s | 1.90 s | 2.26 s | 3.64 s | 9.7 s |
| minimal key | 2.09 s | 2.48 s | 3.21 s | 4.03 s | 11.8 s |
| warm (second compile, Mesa cache): dev | 0.27 s | = | = | = | |
| full key | 0.25 s | 0.24 s | 0.27 s | 0.21 s | |
| minimal key | 0.19 s | 0.18 s | 0.19 s | 0.18 s | |
| app cold start, land ready after: dev | 8.4 s | 8.7 s | 9.0 s | 9.6 s | |
| full key | 2.7 s | 2.9 s | 3.4 s | 5.6 s | |
| minimal key | 3.1 s | 3.7 s | | | |

The probe's absolute times drift with the machine's load: dev took 5.3 s in a quiet round and 7.6 s in a loaded
one. Compared with dev in the same round, one style's land compiles in 0.29 to 0.50 of the time with the full key and
0.31 to 0.53 with the minimal key. Compiling all four presets costs 1.2 to 1.5 times dev's one pipeline with the
full key and 1.5 to 1.7 times with the minimal key, round by round. The app's
cold starts are one launch each (the second round did not fit beside the other agents' runs). They follow the probe:
the land is ready 5.7 (Classic) to 4.0 s (UOD-Painterly) sooner. On the harness's packages, the BC7 encoder's compile
(7.5 to 8.5 s, on its own thread) now ends after the land with every key, though it does not hold the world back. The
KR-like and UOD-Painterly art and ground pipelines, queued behind the land, are ready right after it either way.

**Frame times.** `gp_measure.py`, orthographic at 1900x1000, with dev's release binary and the shaders of dev or of
the full key's copy for the style, each launch in its own hold of the marker. The first attempt found the hidden
window following the compositor's 60 Hz from 10:29 on: Enhanced's and KR-like's frames sat at 16.67 ms, while their
GPU timings, from the GPU's timestamps, stayed valid. The runs after it set `MESA_VK_WSI_PRESENT_MODE=immediate`.
Other agents' benchmarks held the marker most of the time, so each tree ran once per style. The first attempt agrees:
Classic's frames (it was not capped) within 0.1 ms, and the savings in Enhanced's and KR-like's opaque pass within
0.5 ms. Frame ms, the opaque pass's GPU ms (`dev/main3d`, the land with the art over it) and the frame's GPU ms,
dev → full key:

| style, scene | frame ms | opaque pass GPU ms | frame GPU ms |
|---|---|---|---|
| Classic, city-britain | 3.87 → 3.87 (0 %) | 2.10 → 1.60 (-24 %) | 3.04 → 2.54 (-16 %) |
| land-mountains | 3.72 → 3.77 (+1 %) | 2.02 → 1.46 (-28 %) | 2.71 → 2.15 (-21 %) |
| dagger-isle-snow | 3.41 → 3.39 (-1 %) | 1.82 → 1.27 (-30 %) | 2.15 → 1.60 (-26 %) |
| zoomout-britain | 4.94 → 4.35 (-12 %) | 3.37 → 2.32 (-31 %) | 4.47 → 3.43 (-23 %) |
| Enhanced, city-britain | 7.63 → 5.16 (-32 %) | 6.01 → 3.65 (-39 %) | 7.07 → 4.71 (-33 %) |
| land-mountains | 8.19 → 5.21 (-36 %) | 6.79 → 3.98 (-41 %) | 7.61 → 4.83 (-36 %) |
| dagger-isle-snow | 7.49 → 4.49 (-40 %) | 6.61 → 3.51 (-47 %) | 6.93 → 3.84 (-45 %) |
| zoomout-britain | 13.74 → 9.34 (-32 %) | 11.68 → 7.30 (-38 %) | 13.10 → 8.73 (-33 %) |
| KR-like, city-britain | 13.94 → 13.41 (-4 %) | 8.88 → 8.37 (-6 %) | 13.34 → 12.82 (-4 %) |
| land-mountains | 10.76 → 10.06 (-6 %) | 8.17 → 7.50 (-8 %) | 10.09 → 9.42 (-7 %) |
| dagger-isle-snow | 6.83 → 6.27 (-8 %) | 5.88 → 5.35 (-9 %) | 6.28 → 5.75 (-9 %) |
| zoomout-britain | 20.38 → 19.57 (-4 %) | 14.84 → 14.04 (-5 %) | 19.54 → 18.75 (-4 %) |
| UOD-Painterly, city-britain | 20.62 → 17.62 (-15 %) | 16.88 → 14.66 (-13 %) | 20.17 → 17.89 (-11 %) |
| land-mountains | 20.55 → 18.18 (-12 %) | 17.71 → 15.06 (-15 %) | 20.20 → 17.50 (-13 %) |
| dagger-isle-snow | 16.01 → 14.30 (-11 %) | 13.86 → 11.70 (-16 %) | 15.70 → 13.52 (-14 %) |
| zoomout-britain | 36.70 → 32.39 (-12 %) | 32.39 → 27.74 (-14 %) | 36.31 → 31.59 (-13 %) |

- **Enhanced** gains the most: at 10 waves its opaque pass is 38 to 47 % shorter, and its frames 32 to 40 %, 2.5 to
  4.4 ms.
- **Classic** at 14 waves saves 0.5 to 1.0 ms of GPU time, but at zoom 1 its frames wait on the CPU: the frame time
  stays, and the GPU is busy 74 % of the time instead of 87. Zoomed out, where the GPU leads, the frame is 12 % shorter.
- **KR-like and UOD-Painterly** stay at 8 waves, and gain from the code alone: KR-like 4 to 8 %, UOD-Painterly 11 to
  15 % (2 to 4 ms). The full key cuts their instructions by two thirds (KR-like) and a half (UOD-Painterly), and
  their spilled SGPRs from 145 to 32 and 85. The frames gain far less than the counts drop, likely because dev
  already skipped most of the removed branches at run time. Why UOD-Painterly gains twice what KR-like does was not
  looked into.

**A style switch at runtime.** A different key re-specializes the land, and it goes undrawn until the new pipeline is
ready:

- The changed material gives a new key, and `specialize_material_meshes` (bevy_pbr-0.20.0 `material.rs`, line 992 on)
  specializes the land's entities again.
- `SpecializedMeshPipelines` returns the existing pipeline for a key it has seen this session, so switching back is
  instant.
- A new key queues a compile on the one async compute thread. Until it is ready, `SetItemPipeline`
  (bevy_render-0.20.0 `render_phase/mod.rs`, about line 2270) returns `Skip`: the land is not drawn at all, while the
  statics and mobiles draw over the clear colour.
- The old pipeline stays in the cache, unused. Nothing keeps drawing with it.

So each switch to an unseen key, whether a style or any toggle of the shading dialog that is in the key, leaves the
world without land for the length of the variant's compile. That is the cold start's land time above (2.7 to 5.6 s
under the harness, 1.7 to 2.7 s in the probe) on a cold Mesa cache. Once Mesa's disk cache holds the variant, from
any earlier session or launch, the compile is a lookup: 0.18 to 0.27 s in the probe, 11 to 16 frames at 60 Hz, still
a visible blink of the land. Times of day never change the key, since every preset's switches are the same in the
morning, afternoon, night and cave periods.

Two mitigations would need code that Bevy does not provide:

- Compile the other presets' variants in the background after the current one: about 6 to 8 s more on the one thread.
- Keep the old key until the new pipeline is ready, by specializing it first on a hidden entity.

**Variants reachable.** The full key's switches combine to about 9.4 million variants: 4 modes × 2 models × 3
normal settings × 2^15 toggles and two-value choices × 3 profiles × 4 transition settings. The minimal key gives
4,096, or 1,536 without the debug values. Each preset is one, and every toggle that is in the key reaches another.

**Recommendation.** Worth doing, with the minimal key:

- **The gain** is mostly the waves: Enhanced's frames are a third shorter, and Classic's GPU time 16 to 26 % shorter,
  though at zoom 1 Classic waits on the CPU. The code the key removes gives KR-like 4 to 8 % and UOD-Painterly 11 to
  15 % more.
- **The cost in code** is small: nothing is duplicated, the key's reads become constants, and the Rust side is about
  55 lines. Each style's land compiles in 0.3 to 0.5 of dev's time, and the cold start draws the land 4 to 6 s
  sooner. Compiling all four presets would take 1.2 to 1.7 times dev's one pipeline.
- **The cost at run time** is the switch. The first change to a key value leaves the world without land for 2 to 6 s
  on a cold Mesa cache and for about 0.2 s on a warm one. Switching back within the session is instant.
- **The minimal key** has 10 switches: `shading_mode`, `enable_linear_filtering`, `texture_filter`, `enable_blur`,
  `enable_normal_maps`, `land_texture_variation`, `sharpening_amount > 0`, `enable_grunge`,
  `terrain_transition_flags` and the cheap path. That is 4,096 variants with the debug values. It covers 28 of the 45
  reads and gives every style the full key's waves. The other 17 reads stay uniforms, so their toggles never
  recompile. Its frame times were not measured. It keeps 2,600 (UOD-Painterly) to 9,600 (KR-like) of the instructions
  the full key drops, out of the 42,000 to 66,000 that the full key drops from dev. So it should give up a little of
  KR-like's and UOD-Painterly's gain, and none of the waves.
- **Open question: the blank land on a switch.** Compiling the other three presets' keys in the background after the
  first is ready would make a style switch instant. It costs about 6 to 8 s more on the one compile thread, or 0.6 to
  0.8 s with a warm Mesa cache. The shading dialog's toggles in the key would still blank the land once per new value.

### Implemented

Done on 2026-12-07 with the minimal key and the background compile, both as recommended above:

- **The key.** `LandMaterialKey` (`terrain/mesh_material.rs`) holds the 10 groups. The land material derives it from
  its uniforms (`#[bind_group_data]`, `From<&LandMaterialExtension>`), and its `specialize` adds it to both stages as
  `ShaderDefVal::UInt`s. `land_bindings.wesl` reads them from Bevy's `constants` module once, each as the test the
  shaders made of its field: `LAND_SHADING_MODE`, `LAND_BLUR`, `LAND_CC_TRANSITIONS` and `LAND_EC_TRANSITIONS` for
  the transition flags' two bits, and so on. Sharpening and the cheap path are "on" constants, and the shader still
  reads their strength. `main.wesl` and `sampling.wesl` read the constants instead of the 28 uniform reads. The
  uniforms keep every field, for the other shaders. The material changes with every uniform, so Bevy specializes the
  land again on each change, but `SpecializedMeshPipelines` returns the same pipeline while the key is the same: a
  strength never compiles anything.
- **The other styles, ahead** (`terrain/style_pipelines.rs`). The Shading window publishes the key each other style
  would load at the active time of day (`RenderStyleLandKeys`). It makes them as a switch does, with
  `apply_render_preset` on a copy of the uniform state, so the graphics settings' transitions are in them. Once the
  drawn land's pipeline is ready and no pipeline is compiling, the render world requests the first key without a
  pipeline. It goes through the land material's `base_specialize`, as Bevy's `specialize_material_meshes` would,
  for the land's mesh key in the view that draws it.
  - Only one is requested at a time, so a pipeline queued later (the night's, a new art pipeline) waits behind one
    style's land at most. The first land pipeline waits behind none of them.
  - Bevy 0.20 has no call to compile a key for a material, and only `specialize_material_meshes` computes the mesh
    key. `land_mesh_key` repeats its computation for an entity without lightmap, visibility range dither or motion
    vectors. The precompile runs only while the land's own pipeline is found under that key. If a Bevy update
    changes the computation, it warns once and stops, and a switch compiles as it would without it.
  - Not compiled ahead: the cave mouth veil's blended copies of the land material, the debug override's keys, and
    anything in an export, which draws one style. Every preset slot of a style has the same key, so times of day
    never compile.

The image is the same. Captures of five views (city-britain, land-mountains, dagger-isle-snow, city-britain-night,
zoomout-britain) in each style match dev's with no changed pixel (`hp_identity.py`); zoomout-britain moves at most 1
level in 1 to 6 pixels, as two dev captures of it do. The full harness tier against `lr2-dev-full` changed only what
dev at 6337a0cb changes against it too: the acid-pools seam, and the Ter Mur dragon's vines, identical between dev
and the keyed build captured again. After the rebase on dev's far-zoom level of detail (27697f5b), the same holds
against a dev build at 27697f5b ([below](#after-the-far-zoom-level-of-detail)).

**The land pixel shader** (probe, RADV statistics, no cache, the presets' keys with the default graphics settings):

| land pixel shader | demand | VGPRs | waves | spilled SGPRs | instructions | code | compile |
|---|---:|---:|---:|---:|---:|---:|---:|
| dev (one pipeline) | 122 | 128 | 8 | 146 | 71,205 | 369 KB | 5.9 s |
| Classic | 70 | 72 | 14 | 25 | 24,287 | 125 KB | 1.9 s |
| Enhanced | 87 | 96 | 10 | 79 | 25,740 | 132 KB | 2.2 s |
| KR-like | 112 | 128 | 8 | 77 | 35,216 | 182 KB | 2.6 s |
| UOD-Painterly | 118 | 128 | 8 | 109 | 38,532 | 196 KB | 2.9 s |

The statistics are of dev at 27697f5b and the keyed shaders rebased on it. The compile times are of the run before
the rebase (dev at 6337a0cb, one compile each in one hold of the marker; its shaders differ from these by 106 to
233 instructions); the rebased run compiled beside a harness run. Classic and Enhanced match the study's minimal
key. Dev itself lost 12,800 instructions since the study, to UOD-Painterly's blur groups and its grunge field made
once, and the keyed KR-like and UOD-Painterly kept that cut.

**Frames** (gp_measure, the optimized `dev` profile, orthographic 1900 x 1000, zoom 1 and zoomout-britain at 4.9,
the median of 3 launches alternating dev at 6337a0cb and the keyed build, immediate present, warm Mesa cache):

| style, scene | frame ms | opaque pass GPU ms | frame GPU ms |
|---|---|---|---|
| Classic, city-britain | 5.58 → 5.71 | 2.54 → 2.06 (-19 %) | 3.45 → 2.97 (-14 %) |
| Classic, land-mountains | 5.47 → 5.61 | 2.48 → 1.88 (-24 %) | 3.16 → 2.61 (-17 %) |
| Classic, dagger-isle-snow | 5.11 → 5.27 | 2.46 → 1.60 (-35 %) | 2.79 → 1.98 (-29 %) |
| Classic, zoomout-britain | 6.29 → 6.43 | 3.62 → 2.76 (-24 %) | 4.70 → 3.85 (-18 %) |
| Enhanced, city-britain | 7.56 → 6.28 (-17 %) | 5.97 → 4.75 (-21 %) | 7.01 → 5.81 (-17 %) |
| Enhanced, land-mountains | 8.01 → 7.30 (-9 %) | 6.73 → 5.31 (-21 %) | 7.55 → 6.15 (-18 %) |
| Enhanced, dagger-isle-snow | 7.47 → 6.42 (-14 %) | 6.64 → 5.12 (-23 %) | 6.94 → 5.44 (-22 %) |
| Enhanced, zoomout-britain | 13.63 → 11.54 (-15 %) | 11.63 → 9.54 (-18 %) | 13.04 → 10.98 (-16 %) |
| KR-like, city-britain | 8.96 → 8.69 (-3 %) | 6.18 → 5.98 (-3 %) | 8.33 → 8.20 (-2 %) |
| KR-like, land-mountains | 8.38 → 7.89 (-6 %) | 6.81 → 6.33 (-7 %) | 7.91 → 7.44 (-6 %) |
| KR-like, dagger-isle-snow | 6.83 → 6.64 (-3 %) | 5.45 → 5.04 (-8 %) | 5.86 → 5.45 (-7 %) |
| KR-like, zoomout-britain | 16.02 → 15.42 (-4 %) | 12.72 → 12.02 (-5 %) | 15.38 → 14.71 (-4 %) |
| UOD-Painterly, city-britain | 17.36 → 16.72 (-4 %) | 13.50 → 12.82 (-5 %) | 16.72 → 16.08 (-4 %) |
| UOD-Painterly, land-mountains | 17.20 → 16.46 (-4 %) | 14.28 → 13.24 (-7 %) | 16.77 → 15.70 (-6 %) |
| UOD-Painterly, dagger-isle-snow | 13.67 → 12.97 (-5 %) | 11.26 → 10.43 (-7 %) | 13.12 → 12.27 (-6 %) |
| UOD-Painterly, zoomout-britain | 31.35 → 29.73 (-5 %) | 26.59 → 24.99 (-6 %) | 30.54 → 28.89 (-5 %) |

Enhanced gains the most, from 8 to 10 waves and a third of the instructions. Classic's GPU time falls by 14 to 29 %,
but its frame is the CPU's at zoom 1 and 4.9 (GPU 47 to 69 % busy). Its frames measured 0.1 to 0.16 ms longer
here. Measured again after the rebase, 4 launches each alternating, dev at 27697f5b against the rebased build, they
were the same: 5.74 → 5.70, 5.58 → 5.55, 5.25 → 5.24 and 6.39 → 6.45 ms, with the GPU 15 to 29 % less as above.
KR-like and UOD-Painterly keep 8 waves and gain 2 to 8 % from the instructions alone.

**Starts and switches** (a launch per run through gp_measure's launcher, the city in each style, afternoon,
1900 x 1000, the Mesa cache emptied before each cold run; the switch is the control channel's `preset` command,
timed until no pipeline waits; "land ready" is the land pipeline's own compile from the log, which counts from when
it was queued):

| cold Mesa cache | dev | keyed |
|---|---:|---:|
| land pipeline ready after | 8.0-8.1 s | Classic 3.2, Enhanced 3.8, KR-like 4.5, UOD-Painterly 4.9 s |
| app log start to the land drawn | 10-11 s | 6-8 s |
| start to settled (no pipeline waiting) | 11.3-11.5 s | 15.9-17.9 s |
| switch to UOD-Painterly once settled | 0.1 s | 0.1 s |
| switch to UOD-Painterly as the first land is ready | 0.1 s | land again after 6.3-6.9 s |
| warm Mesa cache | | |
| land pipeline ready after | under 1 s (not logged) | under 1 s (not logged) |
| start to settled | 3.4-3.6 s | 4.5-4.8 s |
| switch to UOD-Painterly once settled | 0.08-0.09 s | 0.07-0.09 s |
| switch to UOD-Painterly as the land is drawn, until nothing waits | 0.08-0.36 s | 0.08-1.15 s |

- **The start.** The first land compiles in 40 to 60 % of dev's time, so the land draws 3 to 4 s sooner. The other
  three styles then compile one after another, 2.4 to 4.5 s each: they put off "settled", which the harness and the
  exports wait for, by 4.5 to 6.5 s (1.1 to 1.2 s with a warm cache), and nothing the user waits for.
- **A switch once they are compiled** is as fast as dev's: the land pipeline is found, nothing compiles.
- **A switch while they compile** waits for the one in flight. Switching from Classic to UOD-Painterly as Classic's
  land got ready (3 runs), the Enhanced precompile had just started, and UOD-Painterly's land was ready 6.3 to 6.9 s
  later instead of about 3.5. That is the window of the first 10 s after a cold start; ordering the keys would only
  move it.
- **The Shading window's controls** (each launch's land.toml edited, UOD-Painterly): its morning slot's blur strength
  at 0.5 switched in 0.07 s with no pipeline queued, and the night slot's blur off compiled one land pipeline
  (3.2 s, cold) and drew it; dev's captures of both slots match the keyed build's exactly.

### After the far-zoom level of detail

Rebased on dev 27697f5b (the EC land beyond zoom 20 draws one material a tile, `scene.render_zoom` against
`EC_STACK_MAX_ZOOM` in `main.wesl`) and 0e95ea5d (the sprites' client mip box), with no conflict: neither reads a
keyed field. Against a dev build at 27697f5b:

- `hp_identity.py`, the five views above and trammel-overview at zoom 50 in each style: no changed pixel in 24
  captures (KR-like's zoomout-britain moves 1 level).
- The harness, against dev baselines recorded for it (`lk-dev27-quick`, `lk-dev27-far`): the quick tier 106 identical, 21 within,
  0 changed; the full tier's zoom-50 fixtures and trammel-overview 33 identical, 16 within, 0 changed. Past 2 levels
  only britain-perspective-zoom-20-draw-order at night (5 and 11 levels in a few pixels), unstable within each label.
- The land pixel shader's statistics above are of these trees; the level of detail costs the keyed shaders 106
  to 122 instructions and no register, and took 233 off dev's.

## Packing the land tile's fields

At dev f4e7fbf4 (2026-12-07; the probe and the GPU as above) the land pixel shader asked 121 VGPRs (liveinfo peak
122) and got 128, 8 waves, with 145 SGPRs spilled, 84,220 instructions and 437 KB of code. The question was how much
margin is left under the 8 waves, and whether 10 are in reach, by four levers: small integer fields packed into one
`u32`, values made again near their use (re-materialization), SGPR pressure and 16-bit values.

| land pixel shader | demand | VGPRs | waves | instructions | code |
|---|---:|---:|---:|---:|---:|
| dev f4e7fbf4 | 121 | 128 | 8 | 84,220 | 437 KB |
| the texture extent packed (x \| y << 16) | 121 | 128 | 8 | 84,247 | 438 KB |
| the texture origin packed (x \| y << 16) | 118 | 128 | 8 | 84,527 | 439 KB |
| the extent and the origin | 118 | 128 | 8 | 84,537 | 439 KB |
| the page layer and the stretch kept as the lookup slot's x | 118 | 128 | 8 | 84,319 | 438 KB |
| the origin, the layer and the stretch | 115 | 128 | 8 | 84,647 | 439 KB |
| the three, extent included | 115 | 128 | 8 | 84,648 | 439 KB |
| f16 colour sums (a probe; it changes the pixels) | 118 | 128 | 8 | 84,216 | 437 KB |
| parked: the origin, the layer and the stretch | 115 | 128 | 8 | 84,537 | 439 KB |
| dev 1e950060 (the client filter's new wrap, `client_tap_texels`) | 121 | 128 | 8 | 79,478 | 413 KB |
| dev 1e950060, parked: the origin, the layer and the stretch | 115 | 128 | 8 | 79,793 | 414 KB |

Every row spills 145 SGPRs and has 22,016 bytes of scratch.

- **Packing.** The pass tile, a neighbour's tile and the EC material's detail slot (`LandLookupSlot`) are live through
  the peak, and each carried the texture's origin as two `u32` and its page layer and stretch as a `u32` and an `f32`.
  On the branch, `TileUniform.texture_layer_stretch` keeps the lookup slot's x as `land_page_lookup` holds it (the
  page index in bits 0-14, the bump layer flag in bit 15, the stretch in q8 in bits 16-31), and `land_page_layer` and
  `land_page_stretch` unpack it where it is read; `texture_origin_xy` holds the origin as x | y << 16
  (`land_pack_texture_origin`, `land_texture_origin`). The packages' slot coordinates are `u16`, as the slot's packed
  width and height are, so nothing is lost. 6 registers less at the peak, for 317 instructions more (0.4 %).
- **The extent** gains nothing packed: `shade_land` tests it first thing (`cc_transition_dry_material`'s
  `all(extent > 0)`), NIR's CSE merges every later unpack into that one, and both halves are live from there.
- **Re-materialization.** The same CSE undoes it: a value read or unpacked again near its use is merged into the
  identical earlier read that dominates it. Only reading something else frees registers, as the pass tile read from
  the atlas at its cell did ("The land pipeline at 8 waves").
- **SGPRs.** The 145 spilled SGPRs go to the lanes 0-55 of one linear VGPR: they cost at most one register at the peak.
- **16-bit.** The texture variation's colour sums and the EC neighbour blend's accumulators in f16 take 3 registers
  (118) at no instruction cost, but they change the pixels, need `SHADER_F16` on every adapter (Bevy requests it only
  where the adapter has it) or a second variant, and WGSL has no 16-bit integers for the packed fields. Not pursued.
- **10 waves** needs at most 96. The packing and f16 together reach about 112; only the style-specialized shaders of
  "The land pipeline at 8 waves" get there.

The packed shader's liveinfo peak is 116, in one block: the uncached copy's client-filter tap (four `image_load`) in
the EC neighbour loop. The cached copy's blur kernel is next, at 115.

**Not committed: parked on the local branch `parked/land-tile-packing`.** It keeps every pixel and the 8 waves, but
Enhanced is about 1 % slower with it, and the margin it makes does not outlive the next section's blur kernel:

- **Exact.** Captures of the four orthographic views (city-britain, land-mountains and dagger-isle-snow at zoom 1,
  zoomout-britain at 4.9) in all four styles, and of city-britain at night (`hp_identity.py`): no pixel changed. The
  harness's full tier against dev's (`lr2-dev-full`): 658 identical, 106 within, 4 changed. The changed are
  acid-pools in KR-like and UOD-Painterly over Classic land (32 and 40 levels on 0.02-0.03 % of the pixels), the known
  seam captures. The within are at most 3 levels, but for the Britain perspective draw-order views at night (7 to 12
  levels, by which dev's own runs differ; "The land pipeline at 8 waves").
- **The margin moves.** With the blur kernel's taps in groups of three (next section), the shader's peak is the
  kernel's. On dev 1e950060 the packing alone takes the demand from 121 to 115 (liveinfo peak 122 to 116) for 315
  instructions more; on top of the groups, from 122 to 121 (peak 123 to 122) for 339 more: 1 register.

Frame times (gp_measure.py at 1900 x 1000, orthographic, one dev binary with the shaders of each tree): the opaque
pass's GPU ms (it draws the land), the fastest of 3 launches of dev and 2 of the packed shader, since other work on
the machine slowed some launches by 2.6-5 ms.

| style | city-britain | land-mountains | dagger-isle-snow | zoomout-britain |
|---|---|---|---|---|
| Classic | 2.54 → 2.50 (-1.8 %) | 2.47 → 2.37 (-4.0 %) | 2.44 → 2.42 (-1.0 %) | 3.50 → 3.45 (-1.4 %) |
| Enhanced | 5.97 → 6.03 (+1.0 %) | 6.75 → 6.81 (+0.9 %) | 6.58 → 6.64 (+1.0 %) | 11.57 → 11.72 (+1.3 %) |
| KR-like | 9.11 → 8.88 (-2.5 %) | 8.29 → 8.21 (-0.9 %) | 5.94 → 5.87 (-1.1 %) | 14.98 → 14.84 (-0.9 %) |
| UOD-Painterly | 15.70 → 15.73 (+0.2 %) | 16.87 → 16.86 (-0.0 %) | 13.28 → 13.23 (-0.3 %) | 30.82 → 30.93 (+0.4 %) |

Classic and KR-like gain 1-4 %, UOD-Painterly is unchanged, and Enhanced loses about 1 % (0.06-0.15 ms) in every
view, its frames 0.4-1.7 %: the unpacking runs in every EC material sample.

The land and terrain unit tests, the terrain stack GPU test and the liquid sampling GPU test pass with it.

## The blur kernel in groups of three

2026-12-07, at dev f4e7fbf4 (the probe and the GPU as above). UOD-Painterly's blur is 30-37 % of its land's opaque
pass ([gpu_frame_profile.md](gpu_frame_profile.md#uod-painterlys-land)), and its kernel's sum as sampled costs 4,400
instructions ("The land pipeline at 8 waves"). The forms below were measured on the packed shader (the section above);
the committed one also on dev f4e7fbf4 and on dev 1e950060. What decides the code:

- **NIR merges the source branches of calls with nothing between them.** Each `sample_tile_albedo_grad` inlines as a
  chain of `if`s on the tile's source (missing, nodraw, Classic art, the atlas, `tex_big`, `tex_small`). `nir_opt_if`
  merges two adjacent `if`s on the same condition only when nothing separates them: an add to the sum, or the next
  tap's uv, keeps them apart. Merged, the taps' texture reads issue together from one block; apart, each waits for
  its own before the next starts.
- **What is made before a group is live through it.** The old kernel made its nine uvs first (18 registers); summed
  at the end, its nine colours (27) were the peak.
- **The order of the adds is the image.** Every form keeps the old expression's (`s0 * wc`, then `+ s1 * w1`, ...),
  so the pixels are the same.

| land pixel shader | demand | VGPRs | waves | spilled SGPRs | instructions | code |
|---|---:|---:|---:|---:|---:|---:|
| packed (the section above) | 115 | 128 | 8 | 145 | 84,537 | 439 KB |
| the nine uvs first, the sum at the end (as before the 8 waves) | 130 | 168 | 6 | 145 | 80,130 | 415 KB |
| the nine uvs first, an add after each three samples | 125 | 128 | 8 | 145 | 81,329 | 421 KB |
| each uv made in its call, an add after each three samples | 115 | 128 | 8 | 145 | 84,512 | 438 KB |
| groups of three: their uvs, their samples, their adds | 120 | 128 | 8 | 145 | 81,359 | 421 KB |
| groups of 2, 2, 2 and 3 | 119 | 128 | 8 | 145 | 81,884 | 424 KB |
| groups of 4 and 5 | 122 | 128 | 8 | 145 | 80,743 | 418 KB |
| sum as sampled, the source branch's per-tile values made once at its top | 115 | 128 | 8 | 152 | 83,640 | 434 KB |
| groups of three and those values | 122 | 128 | 8 | 152 | 80,974 | 419 KB |
| groups of three and the grunge field once a fragment | 121 | 128 | 8 | 146 | 81,752 | 424 KB |
| groups of three, those values and the grunge field | 123 | 128 | 8 | 152 | 81,028 | 419 KB |
| dev f4e7fbf4 | 121 | 128 | 8 | 145 | 84,220 | 437 KB |
| dev f4e7fbf4, groups of three and the grunge field | 122 | 128 | 8 | 146 | 81,411 | 423 KB |
| dev 1e950060 (the client filter's new wrap, `client_tap_texels`) | 121 | 128 | 8 | 145 | 79,478 | 413 KB |
| committed: dev 1e950060, groups of three and the grunge field | 122 | 128 | 8 | 146 | 76,671 | 398 KB |

Every row has 22,016 bytes of scratch. The grunge field is UOD-Painterly's two fbm, made once before the passes and
passed to `shade_land` ([gpu_frame_profile.md](gpu_frame_profile.md#uod-painterlys-land)); it costs 1 register at
the peak.

The committed shader takes 2,807 instructions (3.5 %) and 14 KB of code off dev 1e950060's, for 1 register: its demand
is 122, its liveinfo peak 123 (dev's 122), still 8 waves (ACO fit a demand of 124 in 128 registers, "The land pipeline
at 8 waves"). On dev f4e7fbf4 it took 2,809. Groups of three left the most registers for the code they took off. The
per-tile values were 1 % faster in UOD-Painterly's frame for a helper split in two and 2 registers more; not kept.

**The groups as a loop** (2026-12-07, dev 19e32132). Written out, the three groups inlined `sample_tile_albedo_grad`
nine times. `blurred_albedo_kernel_group` now gives a group's three uvs (the old expressions, each group's in a branch
of its own) and weights, and the kernel loops over one copy of the three samples and their adds. The loop stays a
loop (NIR does not unroll a body this large), so the samples inline three times. The sum starts at zero, which adds
nothing to the first product: the same order of adds, the same pixels.

| land pixel shader | demand | liveinfo peak | VGPRs | waves | spilled SGPRs | instructions | code | branches | VMEM |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| dev 19e32132, the groups written out | 122 | 123 | 128 | 8 | 146 | 76,671 | 398 KB | 1,882 | 1,128 |
| committed: the groups as a loop | 122 | 123 | 128 | 8 | 146 | 71,438 | 371 KB | 1,786 | 1,028 |
| the nine taps as a loop over one (a `switch` gives each tap's uv) | 122 | 123 | 128 | 8 | 146 | 70,082 | 364 KB | 1,760 | 996 |

The loop takes 5,233 instructions (6.8 %) and 27 KB of code off the shader for no register. The nine-tap loop takes
1,356 more but reads one tap an iteration, each waiting for its read, as the sum as sampled did: it is slower in
every view (below). GPU ms (all passes), medians of 3 alternating launches of each tree, 1900 x 1000 orthographic:

| style | city-britain | land-mountains | dagger-isle-snow | zoomout-britain |
|---|---|---|---|---|
| UOD-Painterly | 17.52 → 17.05 (-2.7 %) | 17.04 → 16.50 (-3.2 %) | 13.41 → 12.86 (-4.1 %) | 31.34 → 30.26 (-3.4 %) |
| UOD-Painterly, opaque pass | 14.29 → 13.78 (-3.6 %) | 14.61 → 14.04 (-3.9 %) | 11.59 → 11.04 (-4.7 %) | 27.48 → 26.37 (-4.0 %) |
| UOD-Painterly, frames | 18.21 → 17.72 | 17.86 → 17.30 | 14.07 → 13.61 | 32.04 → 31.00 |
| UOD-Painterly, the nine-tap loop | 17.52 → 17.96 (+2.6 %) | 17.04 → 17.66 (+3.6 %) | 13.41 → 13.87 (+3.4 %) | 31.34 → 32.14 (+2.6 %) |
| Classic | 3.47 → 3.45 (-0.6 %) | 3.12 → 3.12 (0.0 %) | 2.77 → 2.73 (-1.4 %) | 4.66 → 4.56 (-2.1 %) |
| Enhanced | 7.03 → 7.02 (-0.1 %) | 7.55 → 7.54 (-0.1 %) | 6.92 → 6.97 (+0.7 %) | 13.14 → 13.13 (-0.1 %) |
| KR-like | 8.86 → 8.68 (-2.0 %) | 7.96 → 7.87 (-1.1 %) | 5.85 → 5.89 (+0.7 %) | 15.48 → 15.39 (-0.6 %) |
| KR-like, 3 more rounds | 8.65 → 8.83 (+2.1 %) | 7.97 → 7.92 (-0.6 %) | 5.85 → 5.88 (+0.5 %) | 15.44 → 15.47 (+0.2 %) |

- **UOD-Painterly** takes 0.47-1.08 ms less, nearly all of it in the opaque pass. Every launch of the loop is faster
  than every launch of dev but one of dev's at city-britain (16.68 ms; its others 17.52 and 17.61, the loop's
  17.02-17.11).
- **The other styles** run no blur. Classic is 0.0-0.10 ms faster; Enhanced within 0.01 ms but at dagger-isle-snow,
  0.05 slower (6.91-6.93 against 6.96-6.98); KR-like's two sets agree only at land-mountains (0.05-0.09 faster) and
  dagger-isle-snow (0.03-0.04 slower), and city-britain's launches spread 0.5 ms.
- **Exact.** `hp_identity.py`, the four orthographic views and city-britain at night in all four styles: 0 pixels
  changed in 20 of 20 (at most 1 level, as between two launches of dev). The harness's full tier against
  `lr2-dev-full`, UOD-Painterly's 140 captures: 86 identical, 51 within (1-2 levels, but the Britain perspective
  draw-order views at night, 8-12), 3 changed: the two known acid-pools seam captures and
  `mobiles-ter-mur-dragon-behind-tall-building/painterly.afternoon.ec-ec` (20 pixels of a wall's edge, a 2-pixel
  column, up to 40 levels). Captured again twice with dev's shaders and twice with the loop, that view was identical
  to `lr2-dev-full` all four times: a launch's noise.

## The land pipeline's registers, again

2026-12-16, at dev c393b8bb, on the Radeon 880M (RADV, 64-wide pixel waves). The four styles have their own land
pipelines now ("Per-style land pipelines"), so each has its own peak. The figures are those of
`shader_registers.py report` ([the profiling skill](../../skills/renderer-profiling/SKILL.md#did-my-shader-edit-cost-registers)),
which composes and compiles the shaders without the app in seconds: run it after any change to these shaders.

Each cell is the demand, the VGPRs it gets and the waves they leave. Each row adds to the one above.

| | Classic | Enhanced | KR-like | UOD-Painterly |
|---|---|---|---|---|
| dev c393b8bb | 67 / 72 / 14 | 72 / 72 / 14 | 96 / 96 / 10 | 86 / 96 / 10 |
| the fragment's point held once; the cache reset after the uncached call | 63 / 64 / 16 | 70 / 72 / 14 | 94 / 96 / 10 | 84 / 96 / 10 |
| what the passes keep of the stack packed in one value | 60 / 64 / 16 | 67 / 72 / 14 | 91 / 96 / 10 | 81 / 96 / 10 |
| the texture variation's grid constants and zoom fade made where used | 60 / 64 / 16 | 65 / 72 / 14 | 89 / 96 / 10 | 79 / 80 / 12 |
| the cave mouth's edge, the pass count, the taps' quarter turns | 57 / 64 / 16 | 62 / 64 / 16 | 84 / 96 / 10 | 75 / 80 / 12 |
| the layer mask's gradients made in its loop; the mip box in rectangle sizes | 57 / 64 / 16 | 62 / 64 / 16 | 80 / 80 / 12 | 75 / 80 / 12 |
| the grime mask on the tile's flags; a neighbour's tile read only when it weighs | 57 / 64 / 16 | 60 / 64 / 16 | 77 / 80 / 12 | 72 / 72 / 14 |
| the variation's grid cell made again for each tap; the box's taps by rows | 57 / 64 / 16 | 60 / 64 / 16 | 72 / 72 / 14 | 69 / 72 / 14 |
| the box's taps wrapped before and after their offset | 57 / 64 / 16 | 60 / 64 / 16 | 68 / 72 / 14 | 69 / 72 / 14 |
| a repeating tap's texel wrapped in floats, the pixel-art seam one axis at a time | 56 / 56 / 18 | 59 / 64 / 16 | 68 / 72 / 14 | 67 / 72 / 14 |
| an EC liquid's uv made for the texture it has; the bank's cell kept as an offset alone | 54 / 56 / 18 | 57 / 64 / 16 | 68 / 72 / 14 | 67 / 72 / 14 |
| the static lights' light once a fragment (a speedup, below) | 54 / 56 / 18 | 59 / 64 / 16 | 71 / 72 / 14 | 70 / 72 / 14 |
| the box's taps as two diagonals and the variation's points rounded as before (below) | 54 / 56 / 18 | 59 / 64 / 16 | 71 / 72 / 14 | 70 / 72 / 14 |

Three things kept values live, and each has its cure:

- **A value made once and used on both sides of the peak.** The cell of the fragment, its point beside its cell and its
  position in the tile, a pass count beside a first pass. Making it again at its use is not enough: NIR finds an equal
  expression that dominates it and uses that one. It has to be *another* expression with the same value:
  `land_pass_cell` takes the floor as `-ceil(-x)`.
- **A value made in a loop that does not change there.** NIR moves it before the loop, where it is live through all of
  it, the texture taps included. Under an `if` in the loop it stays: the neighbours' cells, the variation's grid.
- **A product and its factors together.** `a / size + b / size` becomes `(a + b) * rcp(size)`, and a product used in
  several sums is fused into each, so `a`, `b` and `rcp(size)` are all live where one value would do. Something the
  compiler cannot see through, between the product and the sum, ends that: the mip box clamps its corners' offsets to a
  bound no view reaches (`CLIENT_FILTER_BOX_TAP_REACH`).

**An equal expression can still move pixels.** In the orthographic views whole lines of pixel centres lie exactly on a
texel's edge or on a texture's repetition seam, where the last bit of the sampled point decides which texel is read. In
perspective single pixels do too: `minoc-mountains-perspective` alone showed the quarter turn's. Three
edits that are equal on paper changed 39 of the quick tier's 152 captures, on up to 0.2 % of their pixels and by up to
123 levels, and each is now written so that it rounds as it did:

- the mip box's offsets wrapped into the rectangle before they were added (KR-like's seams): now they are added whole;
- the variation's grid edge as a constant, which the compiler folded into the skew's constant (Enhanced and
  UOD-Painterly): now behind a `select`;
- the quarter turn of a tap's point by swapping and negating: now by a rotation's products
  (`land_variation_turned_point`). The gradients keep the swap, which changed no pixel.

So an edit to a sampled point needs the harness however exact it looks, and dev captured twice to show that the harness
itself adds nothing.

The wrap of a repeating texture's texel was an integer remainder: GPUs have no integer divider, so one cost about 25
instructions an axis, four of them multiplications at a quarter of the rate. Taken in floats it costs five
(`client_tap_texels`): 900 to 2,000 instructions fewer in the land, 1,700 to 1,800 in the art and the ground. The shaders
in all, whose registers but the land's did not change (art 65 / 72 / 14, ground 52 / 56 / 18, mobiles 144 / 168 / 6):

| instructions | Classic | Enhanced | KR-like | UOD-Painterly | art | ground | mobiles |
|---|---:|---:|---:|---:|---:|---:|---:|
| dev c393b8bb | 20,913 | 23,173 | 30,728 | 27,368 | 10,500 | 6,618 | 119,623 |
| now | 18,102 | 22,466 | 29,100 | 26,705 | 8,828 | 4,793 | 117,240 |

The app's own statistics agree: 56, 64, 72 and 72 VGPRs, with the same demands. The pipelines no shipped preset draws
with gained as well, or kept their waves (Classic / Enhanced / KR-like / UOD-Painterly):

| waves with | dev c393b8bb | now |
|---|---|---|
| the bump (`LAND_KEY_NORMAL_MAPS`) | 10 / 8 / 8 / 8 | 14 / 10 / 10 / 10 |
| the blur | 14 / 10 / 10 / 10 | 16 / 12 / 12 / 12 |
| the sharpening | 14 / 10 / 8 / 8 | 14 / 12 / 10 / 10 |
| Classic's transitions on (`LAND_KEY_TERRAIN_TRANSITION_FLAGS` 1) | 14 / 12 / 8 / 10 | 16 / 16 / 14 / 14 |
| no texture variation | 14 / 14 / 10 / 12 | 18 / 16 / 14 / 14 |
| the linear filter | 12 / 10 / 10 / 10 | 16 / 14 / 14 / 14 |

The linear filter in KR-like and UOD-Painterly, and no texture variation in Classic, are the shipped pipelines, for
comparison.

KR-like has one register left before 80 VGPRs (12 waves), UOD-Painterly and Classic two, Enhanced five: the next value
a change keeps through the passes may cost KR-like a step. The frame times, and the two speedups that waited for these
registers, are in [gpu_frame_profile.md](gpu_frame_profile.md#registers-and-work-once-a-fragment).

## What the cold start compiles now

With the pass loop committed (2026-11-22), a measurement build that logs every pipeline as it becomes ready
(`SLOW_COMPILE` at zero, not kept), the headless KWin below at Britain, each style's afternoon, one cold run each:

| style | pipelines done | land pipeline | art `main.wesl` pipelines | ground pipelines |
|---|---:|---:|---:|---:|
| Classic | 10.9 s | 7.4 s | 3: 0.47 s | none at Britain |
| Enhanced | 11.3 s | 7.5 s | 3: 0.40 s | 2: 0.25 s |
| KR-like | 11.7 s | 7.5 s | 3: 0.57 s | 2: 0.25 s |
| UOD-Painterly | 11.5 s | 7.5 s | 3: 0.40 s | 2: 0.27 s |

The times are the gaps between pipelines becoming ready on Bevy's one compile thread. Until about 2.3 s the app loads
and nothing compiles; Bevy's own and the window's pipelines (64 to 66 logged) are ready by 3.1 s, none over 0.15 s and
0.6 to 0.7 s in all; then the land, then the art and ground pipelines (0.02 to 0.37 s each). RIFE and SPAN compile on
their own threads beside them (ready by 3.3 s). The land takes 7.4 to 7.5 s here against the probe's 4.2 to 4.6 s
because the harness runs the app at idle priority on the second CPU cluster, beside the warm-up threads; its share of
the start is the same.

Since 2026-12-07 each style's land has a pipeline of its own ([Implemented](#implemented)): the first land pipeline
is ready after 3.2 to 4.9 s instead of 8.0 to 8.1, and the other styles' compile after it in the background.

The next levers, measured:

- **Two async compute threads**: pipelines done at 10.5 to 10.9 s against 10.9 to 11.7 s (same runs, `UOD_ASYNC_THREADS`
  override in the measurement build, one run each), as the art and ground compile beside the land. The pool kept its
  one thread when the land was the whole start (above); 0.4 to 0.8 s is now 4 to 7 % and worth a repeated measurement.
- **The land's two `shade_land` copies** (cached and uncached) are the rest of the land's time. One copy with `cached`
  a runtime value costs frame time (above); one copy for free needs the uncached reconstruction to stop being a second
  shading path. A shader def per shading mode is not a lever: the probe's land pixel shader with `effects.shading_mode`
  a constant has 71,267 (mode 0), 72,749 (1) and 75,688 (2) instructions against 76,314, and compiles in 4.1 to 4.2 s
  against 4.4 s (one run each), while every style switch would compile a land pipeline of its own. (The ten controls
  that choose the land's code together were the lever:
  [Per-style land pipelines](#per-style-land-pipelines-cost-and-gain).)
- **The BC7 block encoder** was the largest compile left anywhere, though off the world's path and only with a BC7
  animation package (below): block_compression's `compress_bc7` reads its `BC7Settings` from a storage buffer, so the
  one pipeline holds every mode, while the mobiles encode at UltraFast only (`MOBILE_BC7_QUALITY`, bc7_encoding.rs:
  modes 4/5 and 6). With the settings a WGSL `const` of UltraFast's values, block_compression's runtime checks, one
  core, a fresh Mesa cache per run (median of 3): 4.50 s (4.50 to 4.68) against 22.34 s (21.76 to 22.66). Done
  (2026-11-22) with the modes only as constants, at 6.6 s: see [Our block encoder](#our-block-encoder).

## Our block encoder

`uot-gpu-compute` runs its own copies of block_compression 0.11.0's kernels (`shaders/block_encode/bc7.wgsl` and
`bc1.wgsl`, MIT, CREDITS.md), one pipeline per `MobileBlockFormat` (`Bc7(quality)`, `Bc7Opaque(quality)`, `Bc1`),
each compiled the first time it is used. dynamapper compiles `Bc7(UltraFast)` or `Bc7(VeryFast)`, as its setting
chooses (below). A BC7 profile's modes (which of
the groups 0/2, 1/3/7, 4/5 and 6 it tries, and whether it skips mode 2) are WGSL constants appended to the source
(`Bc7Profile::wgsl_constants`), so the driver drops every mode the profile never runs. Its numeric settings
(refinement iterations, fast-skip thresholds, channels) stay in the crate's storage buffer: as constants too (the 4.5 s
above), 502 of 188,169 blocks of UltraFast with alpha and 32 of Slow opaque came out different from the crate's (the
compiler folds and reorders the float math), and with them in the buffer every profile is the crate's byte for byte
(`our_kernels_encode_as_block_compression`, block_encode/tests.rs, on real atlas page crops and frames).

Cold, a new empty `MESA_SHADER_CACHE_DIR` per run, the time of `warm_up::tests::time_the_warm_up`'s block encoder
(test binary, Radeon 880M, other agents' previews running; 2026-11-22, three runs):

| block encoder | cold | warm |
|---|---:|---:|
| block_compression's compressor (BC7 every quality) | 23.0 s (21.9–24.6) | 20 ms |
| with BC1–BC5 and the BC1 punch-through (the old `bc1` feature) | 26.2 s (22.8–28.7) | 25 ms |
| ours, `Bc7(UltraFast)` | 6.6 s (6.5–8.0) | 15 ms |
| ours, `Bc1` (after it) | 0.28 s (0.25–0.28) | 6 ms |

Each format compiled in turn in one process (`block_encode::tests::time_every_format_compile`, cold): profiles with
the same modes give the same source, which Mesa's cache then hands back in about 12 ms (alpha Fast is VeryFast's
modes, opaque Basic alpha Basic's and opaque Slow alpha Slow's):

| format | cold, alpha | cold, opaque |
|---|---:|---:|
| UltraFast (modes 4/5, 6; opaque 6) | 5.65 s (5.37–6.61) | 0.98 s (0.96–0.98) |
| VeryFast (1/3/7, 4/5, 6; opaque 1/3/7, 6) | 14.5 s (14.0–15.6) | 5.6 s (5.6–5.7) |
| Fast (VeryFast's modes) | 13 ms | 13 ms |
| Basic (every mode, mode 2 skipped) | 18.4 s (17.5–18.5) | 12 ms (alpha Basic's) |
| Slow (every mode) | 21.8 s (21.7–22.0) | 12 ms (alpha Slow's) |
| `Bc1` | 0.25 s (0.23–0.25) | |

Warm, every format takes 12 to 15 ms (BC1 5 ms). A converter that wants Slow pays about what the crate's one pipeline
cost; dynamapper pays the chosen profile's (UltraFast's 5.4 to 8 s by default), on its own thread, and never the
others.

In the app (dev build, Britain, Desktop 4, the BC7 animation packages, one run each, other agents' previews queued;
2026-11-22), the warm-up's `The BC7 block encoder is compiled, in X s.`: cold 26.1 s with dev's crate compressor, 7.1 s
with ours; warm 0.0 s with both. The window's pipelines were ready after 0.9 to 1.0 s cold and 0.5 to 0.6 s warm with
both.

The BC7 kernel's solid blocks and its CPU-like opaque blocks (2026-11-22, atlas_page_compression.md, "Optimizing the
GPU BC7 encode") leave the compile where it was: the same test, before and after alternating, two cold runs each on a
loaded machine, UltraFast with alpha 7.5 and 6.2 s before, 6.5 and 6.4 s after; opaque UltraFast 1.3 to 1.4 s both;
BC1 0.23 to 0.27 s both; the slower profiles within their noise (VeryFast 15.5 to 17.9 s, Basic 17.0 to 25.7 s, Slow
23.8 to 44.3 s, both sides). Turning the kernels' bounds checks off (`ShaderRuntimeChecks`) took 0.5 s off UltraFast's
cold compile and made its kernel 1.6 times as fast with the same blocks. It was taken after an audit of every index
(2026-11-22, atlas_page_compression.md, "Bounds checks off"); measured again then, the cold compile is level within
the noise (UltraFast 7.9 and 5.5 s before, 4.8 and 5.3 s after, alternating on a loaded machine).
In the app (dev build, Minoc, the BC7 animation packages, an empty Mesa cache per launch, before and after alternating,
other agents' builds running), the warm-up's line read 11.9 and 14.4 s before, 12.4 and 13.6 s after: the whole
cache is cold there, so the encoder compiles beside every other pipeline. The renderer's quick tier is the same with
both (71 captures identical, 22 within tolerance; two Classic water captures caught the after binary's first, cold,
compile overlay and were identical when taken again).

The profile is a setting since 2026-11-28 (`world_rendering.mobile_bc7_quality`, Preferences, Graphics, "Frame
Encoding"; `ultra_fast` by default, or `very_fast`). The warm-up compiles the chosen profile alone, and its line names
it: `The BC7 block encoder (UltraFast) is compiled, in X s.` A profile chosen later compiles on a thread of its own
(`bc7 encoder compile`, render/mobiles/bc7_encoding.rs) under the overlay's `Mobile frames: BC7 encoder (VeryFast)`,
while the encoder in use goes on encoding; once compiled it takes that encoder's place between two frames' encodes,
and the log reads `The mobile frames the GPU makes encode at BC7 VeryFast from now on; ...`. Choosing the profile in
use again while the other compiles drops the compile (its thread runs out detached). In the app (dev build, Desktop 4,
1900 x 1000, a new empty `MESA_SHADER_CACHE_DIR` for the launch, Enhanced style with the EC packages, SPAN always and
RIFE x2, eight large Enhanced bodies drawing, other agents' captures running; 2026-11-28, one run): the warm-up's
UltraFast 8.0 s; VeryFast chosen through the control socket two minutes later, 27.7 s (14.5 s alone in the test
binary). The frames went on meanwhile: 16.15 ms mean against 16.14 ms just before, the worst 500 ms window 25.5 ms,
no 100 ms poll without a new frame.

## Atlas page formats and what compiles

Nothing Bevy compiles depends on a package's page format, so there is no RGBA8888 or BC7 pipeline to leave out. The
format is chosen where each texture is made: the Classic and EC land arrays (`land.rs`: `Rgba8UnormSrgb` or
`Bc7RgbaUnormSrgb`; the EC land atlas `Rgba8Unorm` or `Bc7RgbaUnorm`), the EC auxiliary layers (`aux_layers.rs`), the
art page atlases (`atlas_texture_format`, statics_draw.rs) and the mobiles' frame atlases (`AtlasFormat`,
frame_atlas.rs: the RGBA8 one bound as the first art atlas, the BC7 one as the Enhanced, `ART_LAYER_ENHANCED_ATLAS_BIT`
on the instance's layer). Every material binding declares a float filterable `texture_2d_array` (or `texture_2d`),
which a view of either format satisfies, and no shader def or pipeline key names a format (`ArtSpriteMaterialKey`
holds `mobile_frames` and `client_shadow`; the land material has no key), so one pipeline serves both formats.

What a format leaves dead is the other atlas's branch of the art shader: `art_page_sample` and
`art_page_client_filtered` (art/atlas_pages.wesl), and with `MOBILE_FRAMES` `mobile_frames_tap` and
`mobile_frames_client_filtered`, are inlined once per atlas. In the probe (art/main.wesl composed with the land's
defs, the page's `enhanced` forced false, median of 3 cold compiles, 2026-11-22):

| art pipeline | pixel shader instructions | compile |
|---|---:|---:|
| statics, both atlases | 12,742 | 0.20 s |
| statics, the first atlas only | 10,056 | 0.20 s |
| mobiles (`MOBILE_FRAMES`), both atlases | 18,602 | 0.37 s |
| mobiles, the RGBA8 atlas only | 13,039 | 0.29 s |

So a shader def for the formats loaded would save at most about 0.08 s per mobile pipeline, compiled after the land,
and would recompile the mobiles' pipelines (mobiles not drawn meanwhile) whenever a package of the other format
loads; the statics of the Enhanced styles draw from both atlases whatever the formats. Not done.

On the compute side the only format-dependent compile is the BC7 block encoder, started only while a loaded animation
package is BC7 (`sys_extract_block_encoder_wanted`, compute_warm_up.rs), on its own thread, or on the background pool
when a package needs it later; RGBA8 frames are copied into their atlas with nothing to compile. RIFE's and SPAN's
pipelines (and the RIFE frame steps, which read any float texture) serve both formats. The test packages are RGBA8,
so none of the runs above compiles the encoder.

## Testing with a cold cache

Point `MESA_SHADER_CACHE_DIR` at a fresh empty directory under the scratch folder for the launch (never delete
`~/.cache/mesa_shader_cache`); RADV keeps its pipeline cache there too. The control socket's captures cannot time the
start (see above), Xvfb cannot present with RADV (no DRI3) and ffmpeg cannot grab an XWayland window off the active
desktop (BadMatch). A private headless KWin works: `dbus-run-session -- kwin_wayland --virtual --xwayland --width 1280
--height 800 --socket <name> <holder script>` gives a `DISPLAY` with DRI3 where the app presents, and `ffmpeg -f
x11grab -draw_mouse 0 -window_id <id>` records it. Hold the preview lock around it. About one recording in eight froze
on one frame while the app ran on (before and after the hold alike): check the recording, not only its timings
(2026-11-21, scripts under the scratch folder's `cold-start/`).
