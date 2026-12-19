# Hidden pixel and hidden data work

2026-11-29, on dev at 11a11c9f: the land pixel shader at 168 VGPRs and 6 waves (c3bcebf0). The question: does the
renderer skip reading data and shading pixels that end up hidden, or whole tiles that are never seen? What is
skipped, what is not, what the rest costs, and what each way of skipping it would gain.

Measured on the Radeon 880M (RADV/ACO), 1900x1000, orthographic, afternoon, with a prototype build. The prototype
puts every option behind an environment switch; it is not committed, and the parts that matter are quoted
[below](#prototype-code). The scripts are in [`hidden_pixel_work/`](hidden_pixel_work/), but for `hp_measure.py` and
`hp_identity.py`, which moved to the [renderer-profiling skill](../../skills/renderer-profiling/SKILL.md)'s `scripts/`:

- `hp_measure.py` launches the preview on Desktop 4 and visits the scenes. For each scene it samples the frame time,
  the GPU time and the pipeline statistics of each pass, and the prototype's streaming counters. It can also capture
  the frame, with the statics on and off.
- `hp_analyse.py markers` counts the pixels each surface shows, from two captures with marker colours.
- `hp_table.py` builds the wasted-work table.
- `hp_compare.py` and `hp_summary.py` compare an option's runs with the baseline's.
- `hp_walk.py` summarises the walks: streaming counters and frames.
- `hp_identity.py` checks pixel identity.
- `hp_stats.py` reads the RADV shader statistics.
- `run_timings.sh` is the list of timed launches.

## Bottom line

**Mostly not.**

- **The land shades every fragment, also those a static covers.** It is drawn first and writes its depth in its pixel
  shader, so the GPU can reject nothing early. At zoom 1, 28 to 64 % of the land's fragments end up hidden, and 100 %
  in a black cave. That costs 1.7 to 5.8 ms per frame in Enhanced and KR-like, and up to about 11 ms in UOD-Painterly.
  Classic is CPU-bound and loses no frame time to it.
  - Fixed since 2026-12-04 by option 1: the opaque statics draw first, and the land declares a conservative depth,
    so the GPU rejects the land behind them before shading it. At zoom 1 the frame is 6-26 % shorter in Enhanced,
    1-17 % in KR-like and 4-25 % in UOD-Painterly ([timings](#timings-of-the-implementation)).
- **Each sprite card is shaded twice.** Its opaque pass and its transparent pass both shade all of its texels, and
  each keeps only its own (art_alpha_passes.md). This costs most in KR-like: its transparent pass is 4.3 ms in the
  city.
- **Off screen, the renderer streams 25 times the tiles shown.** It vertex-shades every static of them three times
  (opaque, shadow, transparent): 93 to 96 % of those triangles fall off screen at zoom 1. That is cheap at zoom 1.
  At zoom 50, culling the batches takes 16-30 % off the frame.
  - Fixed since 2026-12-03 by options 2 and 4: the batches are culled per view, and no shadow batch is drawn where
    the style casts no shadow. At zoom 50 the frame is 18-50 % shorter ([2 and 4](#2-and-4-as-implemented)).

The options; the recommendation below ranks them. The frame times are at zoom 1 unless noted. "Pixel-identical"
means no pixel of any capture changed by more than 4 levels.

| # | Option | Frame time gained | Pixel-identical | Pipelines and variants | Size |
|---|---|---|---|---|---|
| 1 | **Opaque statics before the land, land depth declared conservative**. **Implemented** 2026-12-04 | Enhanced 0.95-3.7 ms (9-27 %), KR-like 0.9-3.2 ms (6-17 %). UOD-Painterly: timed only with 3, where its GPU time falls 2.3-8.5 ms. Classic: 0.2-1.0 ms of GPU, no frame time (CPU-bound). Far zoom: none. As implemented: Enhanced 0.3-3.6 ms (6-26 %), KR-like 0.1-3.6 ms (1-17 %), UOD-Painterly 0.4-7.9 ms (4-25 %); Classic 0-0.8 ms of GPU; far zoom within noise ([timings](#timings-of-the-implementation)) | Yes in all 4 styles (UOD-Painterly checked through 1+3) and every scene, but for the cave mouth's veil, which the prototype broke and an implementation keeps (cause known, [below](#1-opaque-statics-before-the-land)). As implemented: in all four styles, both cameras, zoom 1 to 50 and at night, the veil included | None added. The land moves to the alpha-mask phase and the opaque statics to the opaque phase; the land's fragment entry gets one attribute. Land pixel shader unchanged: 80,776 instructions, 168 VGPRs, 6 waves. As implemented: the pixel shader is dev's; the vertex shader grows from 5,547 to 7,997 instructions | Small: about 40 lines of Rust and WGSL. As implemented: 75 lines of WGSL and 50 of Rust, mostly comments, and a test |
| 2 | **No shadow batches when nothing casts a shadow** (Classic, Enhanced). **Implemented** 2026-12-03 | Zoom 1: 0-0.3 ms. Far zoom: Classic 16.6 ms (25 %), Enhanced 6.8 ms (8 %). As implemented: far zoom Classic 16.7 ms (26 %), Enhanced 7.1 ms (9 %); with 4, 0-2.3 ms more ([2 and 4](#2-and-4-as-implemented)) | Yes (exact) in Classic and Enhanced. KR-like (client shadows) and UOD-Painterly (projected shadows on) need the batch: it does not apply there | One draw per batch fewer | Tiny: about 10 lines |
| 3 | **Art depth from the vertex, transparent pass rejects the card's own opaque texels**. The first half, the depth, **implemented** 2026-12-17 ([3. The depth, implemented](#3-the-depth-implemented)) | KR-like 1.2-3.5 ms (8-19 %); Enhanced 0.05-0.7 ms; Classic none; far zoom within noise. As built, after 1: KR-like 0.5-2.5 ms (3-14 %), Enhanced 0.1-0.4 ms (1-4 %) | No, as prototyped: blended flat statics lying on the land (water foam) vanish (0.4 % of a shore scene). A fix costs a pipeline or a batch split. As built 2026-12-04: the foam is fixed by a one-step lift, but where two cards tie exactly, the strict test drops the soft texels of EC foliage: up to 893 pixels a capture, which is inherent ([3. Built, held back](#3-built-held-back)) | 1 or 2 variants (see [3](#3-art-depth-from-the-vertex-and-a-strict-transparent-test)). As built: none | Medium. As built: about 60 lines of WGSL and 20 of Rust, mostly comments, and two tests |
| 1+3 | **Both** | Enhanced 1.2-4.3 ms (11-32 %), KR-like 1.7-6.8 ms (13-36 %), UOD-Painterly 2.3-5.2 ms (12-20 %) | As 1 and 3 | As 1 and 3 | |
| 4 | **Static batches frustum-culled**. **Implemented** 2026-12-03, boxes from the data | Zoom 1: Classic 0.1-0.3 ms, KR-like within noise. Far zoom: Classic 20.3 ms (30 %), KR-like 13.3 ms (16 %). Overlaps 2 there. As implemented: far zoom Classic 30 ms (46 %), Enhanced, KR-like and UOD-Painterly 16-17 ms (19-20 %); zoom 1 up to 0.5 ms ([2 and 4](#2-and-4-as-implemented)) | Yes (exact) in Classic and KR-like. As implemented: in all four styles, both cameras, zoom 1 to 50 and at night | None | Small: about 30 lines. The box must come from the batch's data ([risks](#4-static-batches-frustum-culled)). As implemented: about 250 lines and tests |
| 5 | Smaller streaming pad (64 to 16 tiles) | No frame time. Walking: 60 µs of collect a frame, 16 MB uploaded instead of 61 per 20 s, 16 chunks resident instead of 56 | Not checked: below 37 tiles an i8 map can show gaps at the edge | None | Belongs to the pad that follows the player's z ([wide_z_range_cost.md](wide_z_range_cost.md#streaming-footprint)) |
| 6 | Opaque statics front to back (on top of 3) | KR-like city 0.5 ms; elsewhere within noise | Yes (as 3) | None | Small |
| 7 | Early discard at the top of the land shader | Costs 0.3-0.6 ms (2-5 %) in every scene but a black cave. There the GPU time falls 0.2-2.8 ms, but only UOD-Painterly is GPU-bound: its frame falls 0.8 ms | Yes | None; +268 instructions, VGPRs unchanged | Small |

Rejected without timing: a depth prepass, and a CPU proof of the land cells statics cover. See
[Rejected](#rejected).

**Recommendation.**
1. Implement **1** first. It is pixel-identical and adds no pipeline. It gains the most where the frame is
   GPU-bound, and the cave veil's fix is known. **Done** 2026-12-04 ([1. Implemented](#1-implemented)).
2. Implement **2** with it (the coordinator plans to). It is exact and tiny. **Done** 2026-12-03.
3. Then **4**. It is exact, adds no pipeline, and gives the far zoom its largest saving. Its box must be derived
   from the data, not fixed as in the prototype. **Done** 2026-12-03, with the boxes from the data
   ([2 and 4 as implemented](#2-and-4-as-implemented)).
4. Take **3** only after the design question on the water foam is answered ([Open questions](#open-questions)).
   Add **6** with it if the KR-like city's 0.5 ms is worth a second batch mesh. *Built 2026-12-04 and held back:* the
   foam is answered, but the strict test changes the EC foliage where cards tie exactly. This needs the user's
   decision ([3. Built, held back](#3-built-held-back), open question 4). *Parked* by the user on 2026-12-06. Without
   the strict test nothing that ties changes: the depth from the vertex and the early test are **done** since 2026-12-17
   ([3. The depth, implemented](#3-the-depth-implemented)).
5. Leave **5** to the pad that follows the player's z. It saves CPU, uploads and memory, not frame time.
6. Do not implement **7**.

## Method

**The build.** Dev 11a11c9f plus the prototype: every option is an environment switch, so one binary times them all
and the baseline runs the same binary with no switch set. Its shader statistics: the land pixel shader has
168 VGPRs and 6 waves in every variant timed.

| Variant | Instructions | VGPRs | Waves per SIMD |
|---|---|---|---|
| dev | 80,776 | 168 | 6 |
| 1 (land bound) | 80,776 | 168 | 6 |
| 7 (early discard) | 81,044 | 168 | 6 |
| land vertex depth ([rejected](#rejected)) | 80,208 | 168 | 6 |

**The scenes.** All at zoom 1 unless noted.

| Scene | Map | Position | Notes |
|---|---|---|---|
| city-britain | 1 | 1496,1628,10 | |
| yew-forest | 1 | 620,1020,0 | |
| deceit-dungeon | 1 | 5317,742,0 | |
| ter-mur-hall | 5 | 664,3427,15 | zoom 0.75, the player's floor only |
| britain-house-zcut | 1 | 1409,1596,30 | upstairs in a house, the player's floor only |
| land-mountains | 1 | 2542,488,-5 | |
| trammel-overview | 1 | 2550,2025,0 | zoom 50 |
| cave-black | 1 | 2557,499,0 | the player's floor only, black surroundings |
| walk-field | 1 | 2111,817,0 | walking north for 20 s |

**Timing.**
- Each scene: 3 s to settle, then 5 s of samples.
- Frame time: the median of the control socket's frame_ms.
- GPU time: the render diagnostics' timestamp queries, summed over the passes.
- The pipeline statistics give the fragment, vertex and clipper counts per pass.
- Frame limiter and vsync off.
- Each timed launch held BENCHMARK_RUNNING for itself alone.

The timing noise comes from a repeat of the baseline (base3, in Enhanced, KR-like and UOD-Painterly):
- at zoom 1, frames within 0.25 ms and GPU times within 0.3 ms;
- at zoom 50, frames within 2.6 ms (3 %) and GPU times within 1.9 ms.
- One exception: the first baseline's KR-like cave-black frame, 8.42 ms, was a stall. Its repeat gives
  6.11 ms, and every table here uses that: those cells compare the option's run with base3's row, the others with
  base2's.
- cave-black is CPU-bound at 6.0-6.3 ms in Classic, Enhanced and KR-like, so its frame changes there are noise.
  Its GPU time in KR-like also varies by up to 0.6 ms between launches.

**The markers.** Two launches, statics on and off, the land and the art each tinted a marker colour:
- launch A: land (1,0,1), art (0,0,1);
- launch B: land (0,1,0), art (1,1,0).

The sign of each pixel's red change between them (threshold 8) says which surface shows there. The markers were
taken on the build before c3bcebf0. They count pixels, not time, so the shader's speed-up does not change them.

**Pixel identity.** Each option's capture is compared with the baseline's at a threshold of 4 levels. The baseline
repeats exactly:
- this build against the one before c3bcebf0: every Classic, Enhanced and KR-like scene is identical (maximum
  difference 0);
- two launches of UOD-Painterly (baseline, and option 7 where it changes nothing) are identical too.
- Some KR-like and UOD-Painterly captures show up to a few hundred scattered pixels off by 1 or 2 levels. Two
  launches of the baseline show the same (up to 0.012 % of the pixels), so they are launch noise, not a change.

## Wasted work

The land's fragments, and the pixels the land shows, per style.
- **Land ms** is the opaque pass with the statics off, which is the land alone.
- **Hidden** is the share of the land's fragments that the frame does not show (1 - visible / shaded).
- **Wasted** is land ms × hidden.
- **Art frags per px** is the art's fragments (opaque and transparent passes) per pixel the art shows.

The land shades 1 fragment per pixel (1.90 M at 1900x1000; it never overlaps itself), so all the hidden land is under
statics, or discarded.

| Scene | Hidden land | Classic: frame / land / wasted ms | Enhanced | KR-like | UOD-Painterly (hidden share from KR-like) | Art frags per px (Classic, KR-like) |
|---|---|---|---|---|---|---|
| city-britain | 53 % | 6.53 / 2.64 / 1.39 | 13.43 / 10.43 / 5.49 | 18.97 / 9.39 / 4.94 | 28.27 / 21.82 / 11.6 | 12.6, 9.7 |
| yew-forest | 35-36 % | 6.46 / 2.49 / 0.87 | 10.74 / 8.62 / 3.09 | 15.00 / 7.79 / 2.82 | 21.05 / 15.76 / 5.7 | 10.7, 11.6 |
| deceit-dungeon | 28 % | 6.29 / 2.33 / 0.65 | 9.01 / 7.48 / 2.07 | 10.11 / 6.10 / 1.69 | 18.26 / 14.51 / 4.1 | 8.4, 6.9 |
| ter-mur-hall | 59-64 % | 6.31 / 2.41 / 1.55 | 11.70 / 9.09 / 5.78 | 17.25 / 7.93 / 4.67 | 23.67 / 17.49 / 10.3 | 11.0, 9.0 |
| britain-house-zcut | 49 % (39 % under statics, 10 % cut) | 6.41 / 3.39 / 1.65 | 12.83 / 10.73 / 5.24 | 15.61 / 10.60 / 5.18 | 26.31 / 21.88 / 10.7 | 7.8, 6.3 |
| land-mountains | 46 % | 6.52 / 2.85 / 1.32 | 12.24 / 9.91 / 4.54 | 14.30 / 10.01 / 4.59 | 24.35 / 19.62 / 9.0 | 6.6, 6.0 |
| trammel-overview (zoom 50) | 11 % | 66.95 / 4.12 / 0.44 | 81.56 / 36.19 / 3.93 | 84.72 / 39.31 / 4.27 | 87.10 / 38.67 / 4.3 | 15.2, 11.3 |
| cave-black | 100 % (all discarded) | 6.00 / 1.42 / 1.42 | 6.16 / 4.09 / 4.09 | 6.11 / 2.48 / 2.48 | 6.98 / 3.54 / 3.5 | 4.6, 4.9 |

- **Classic** is CPU-bound: the GPU is 67-81 % busy, and the frame is 6.0-6.5 ms with or without the statics. Its
  hidden land costs GPU time but no frame time.
- **Enhanced, KR-like and UOD-Painterly** are GPU-bound (98-99 % busy). The wasted land is 17-49 % of their frame at
  zoom 1.
- **A discarded land fragment is not free.** `land_color` computes the screen gradients, the surface normal and the
  client shade before its NODRAW and z-cut discards (land/main.wesl `land_color`). In cave-black, where all of the
  land is discarded, the land still costs 40-55 % of a shaded frame's land in Enhanced.
- **The art overdraws 5 to 15 fragments per pixel it shows.** Every card is drawn by three materials (opaque, shadow,
  transparent) over all its texels. In Classic and Enhanced the shadow material culls non-casters in its vertex stage
  and discards casters in its fragment stage, because projected shadows are off.

## Data never seen

**Streaming.**
- The follow view keeps a pad of 64 tiles past the footprint at chunk scale 1 and 2
  (`render/view/footprint.rs:57`, `chunk_edge_pad_tiles`). The pad dates from the 8-tile chunks.
- With 32-tile chunks at zoom 1 that is 49 chunks: 50,176 tiles, 25.6 times the 1,963 on screen.
- [wide_z_range_cost.md](wide_z_range_cost.md#streaming-footprint) finds that an i8 map needs at most 37 tiles of pad
  (its worst-case height reach), and proposes a pad that follows the player's z.

**Land.** Bevy frustum-culls the land per chunk:
- 15 of the 49 chunks are drawn;
- 13 % of their triangles reach the screen (30,720 in, 4,059 out of the clipper).

**Statics.** Every static batch is spawned with `NoFrustumCulling` (`render/statics/statics_draw.rs`):
- every static of the 49 chunks is drawn, three times (opaque, shadow, transparent);
- at zoom 1 in the city, 73,618 opaque static triangles go in and 4,810 come out: 93.5 % off screen (93-96 %
  across the scenes);
- the vertex cost of that is small at zoom 1: the static vertex shader runs 150 k times in the opaque pass and 299 k
  times in the transparent one (shadow and transparent);
- at zoom 50 it is 11.3 M and 22.6 M, and 76 % of the triangles are off screen.

**Pages of cut statics.** `bind_chunk_pages` (`render/statics/statics_collect.rs:1721`) binds all of a chunk's art
pages, also those of statics the z-cut hides. `StaticCut::hides` drops those statics only when the instances are
assembled. So with the player indoors, a house's upper floors and roof keep their pages resident. Their memory is not
measured here.

**Uploads and collection.**
- At rest, `sys_collect_visible_statics` costs 100-135 µs per frame and uploads nothing.
- A teleport at zoom 1 costs 0.03-0.1 s of collect time and uploads 8-38 MB.
- Switching to the zoom 50 view costs 5.6-7.7 s of collect time and uploads 5.5-5.7 GB, in 29-62 uploads of whole
  buffers.
- Going back to zoom 1 costs 0.4 s and 400 MB.
- Walking north at zoom 1, the collect costs 148 µs a frame, at most 1 ms, and uploads 61 MB in 20 s (74 uploads).
  [5](#5-a-smaller-streaming-pad) measures how much of that the pad causes.

## Options

The frame and GPU times per scene and style are in the tables under each option. A cell reads "baseline → option
(change, %)".

### 1. Opaque statics before the land

**What it changes.**
- The opaque statics (and the ground's opaque art) move to Bevy's opaque phase, and the land moves to the
  alpha-mask phase, which draws after it.
- The land's depth test becomes `Greater`, so a land fragment at exactly a static's depth still loses the tie, as it
  does today when it draws first.
- The land's vertex stage writes a bound of its fragments' depth: the nearest of the 3x3 cells around the vertex, at
  the land priority.
- Its fragment entry declares `@early_depth_test(less_equal)`: the depth it writes is never nearer than that bound.
  The GPU then rejects a land fragment behind a static before shading it, and the final depth and colour are the
  same as today's.

Conservative depth was tried before and gained nothing
([DEPTH_SCALE_AND_KR_CLIENT.md](../dev_wiki/rendering/DEPTH_SCALE_AND_KR_CLIENT.md)). That was because the land drew
first, with nothing in front of it to reject against. It is the reordering that makes the declaration pay.

The frame time (GPU time for Classic):

| Scene | Classic (GPU) | Enhanced | KR-like |
|---|---|---|---|
| city-britain | 4.61 → 3.61 (-1.00, -22 %) | 13.43 → 9.74 (-3.69, -27 %) | 18.97 → 15.82 (-3.15, -17 %) |
| yew-forest | 3.48 → 3.47 (-0.01, -0 %) | 10.74 → 9.79 (-0.95, -9 %) | 15.00 → 14.07 (-0.93, -6 %) |
| deceit-dungeon | 3.63 → 3.14 (-0.49, -13 %) | 9.01 → 8.01 (-0.99, -11 %) | 10.11 → 9.22 (-0.89, -9 %) |
| britain-house-zcut | 4.13 → 3.76 (-0.37, -9 %) | 12.83 → 10.27 (-2.56, -20 %) | 15.61 → 12.99 (-2.62, -17 %) |
| land-mountains | 4.04 → 3.47 (-0.58, -14 %) | 12.24 → 10.27 (-1.97, -16 %) | 14.30 → 12.52 (-1.77, -12 %) |
| trammel-overview | 55.76 → 57.92 (+2.16, +4 %) | 81.56 → 81.34 (-0.22, -0 %) | 84.72 → 83.29 (-1.43, -2 %) |
| cave-black | 1.78 → 1.61 (-0.18, -10 %) | 6.16 → 6.16 (-0.00, -0 %) | 6.11 → 6.31 (+0.20, +3 %) |

**UOD-Painterly** was timed only with 3 ([1+3](#13-together)). There its opaque pass, which holds the land, took
7.6 ms less in the city, against 0.16 ms for 3's share of that pass in the other styles.

The gain follows the hidden land:
- it recovers 35-70 % of the "wasted" column above, most in the city;
- what is left is land under blended texels and card edges, which must be shaded, plus the bound's slack.
- In cave-black Enhanced, the GPU time falls 0.5 ms, but the frame was already at the CPU's 6.2 ms.

**Pixel identity.** Every capture in Classic, Enhanced and KR-like is identical (UOD-Painterly through 1+3), with one
exception: the black cave's mouth (0.37-0.48 % of cave-black, up to 17 levels).
- The cause: the cave mouth veil and its backdrop are blended copies of the land's material
  (`render/terrain/cave_mouth_veil.rs`). The veil draws at the land's own depth, and the prototype's `Greater`
  reached its pipeline too, so the veil failed against the depth the land had just written.
- The fix: an implementation sets `Greater` only on the land's own pipeline, not on blended copies. That is the
  material's alpha mode, which the pipeline key already carries.
- The fix was not re-timed. The veil draws only at a cave mouth.

**Risks.**
- **The bound holds for the full-detail mesh only.** It is exact when each quad is one cell. The coarse meshes of the
  far zooms span several cells per triangle: there the bound must cover the triangle's span (the vertex knows the LOD
  step), or the entry must drop the declaration. The zoom 50 captures were identical, but that view is not a proof.
  The implementation gives the coarse meshes the near plane as their bound ([1. Implemented](#1-implemented)).
- **Only part of the space was tested.** The perspective camera, night (the light scene pass reads the depth after
  the opaque pass) and the free camera were not timed or compared. Their final depth buffer is the same by
  construction: the same ties, the same values. The implementation's harness run compares the perspective camera
  and night (fixtures of 70a4a2a9); the free camera is still not compared.
- **Bevy's mask phase** sorts front to back and adds no shader definitions the land reads. The prepass is not used
  for the land.

**Size.**
- Rust: the land material's alpha mode, the statics' and ground's alpha modes, and the land pipeline's compare
  function (about 15 lines).
- WGSL: the vertex bound (9 atlas reads per vertex) and the entry attribute (about 15 lines).
- It keeps land-regs' rules: nothing in the pass loop changes.

#### 1. Implemented

Built 2026-12-03 on dev 818a5eea. Compared and timed again 2026-12-04 on dev 7f1094f7, with options 2 and 4 and the
PBR cuts merged. The phases are the prototype's. Three things differ.

**The test.** `Greater` is set only on the land's own pipeline, the one that writes depth
(`LandMaterialExtension::specialize`). The veil and its backdrop keep `GreaterEqual`, so the cave mouth is identical.

**The bound.** The land's vertex stage writes, in its clip z, a depth no fragment of the triangles around the vertex
writes nearer (land/main.wesl `vertex`, `land_depth_bound_view_z`). The mesh's quad side, in cells, rides in its UV_1
x (setup_base_mesh.rs `grid_mesh`). Two other bounds were built and timed against it (below).

- **Full detail (zoom under 4).** The bound is the nearest of the cells around the vertex V, each at its own anchor
  and average z, as the fragment computes it:
  - the four cells around V, which the triangles around it cover;
  - the 16 from V - 2 to V + 1 where one of those triangles' 3x3 vertices lies on reviewed liquid. A liquid bank
    moves only such a vertex, by at most a quarter cell in x and z (liquid_bank.wesl `ec_bank_vertex`), so their
    fragments may fall in the next ring;
  - plus the cave lift if one of the 16 is the cave's mouth. They hold the corners of every vertex of those triangles,
    which say whether it is lifted, and a fragment's lift is a blend of its triangle's vertices' lifts.
  - One loop reads the 16 cells' average z and flags and keeps both maxima.
- **The coarser meshes (zoom 4 and up).** This is open question 2. Their bound is the near plane (depth 1), so their
  land is shaded as on dev.
  - A coarse triangle covers up to 66 x 66 cells around a vertex at zoom 50, too many to read.
  - The first implementation bounded that span: the nearest corner of the span's box, at the 10-bit z's highest or
    lowest, whichever is nearer. That bound lay about 2 rows per quad side nearer than the land, plus up to four rows
    for the z, and rejected almost nothing. The prototype's far zoom had gained nothing either.
  - So the near plane gives up nothing measurable, and drops the box, the z range and the camera's axis from the
    shader.
  - One pipeline still covers every zoom, and the entry keeps its one declaration.
- **The margin.** The bound lies `LAND_DEPTH_BOUND_VIEW_Z_MARGIN` nearer, 1/32 view z (about a twentieth of a row). It
  covers three roundings, each under 1e-2 view z:
  - a fragment whose interpolated position rounds past its triangle's far edge, into a cell the vertex does not
    bound. There the vertex's weight is about 1e-3, on a gap of at most 3 view z;
  - the two stages computing a cell's view z apart;
  - the depth itself.
- **Why it holds under any interpolation.** Each vertex's bound covers every fragment of every triangle around it. So
  any convex blend of a triangle's three bounds covers its fragments, the rasteriser's screen-linear one included.
  A vertex-linear bound (each vertex's own anchor) would be tighter. But it holds in the orthographic camera only:
  the perspective camera interpolates the depth linearly on screen, and the world position perspective-correctly.
- **The near plane.** A vertex past it (clip z over w) keeps its own clip z, nearer than any bound.

**Two other bounds, timed against it** ([timings](#timings-of-the-implementation)).
- **The 16 cells everywhere,** without the liquid test: the simplest, and the first built after the user's preference
  for maintainable code (2026-12-03). It reads the same cells, with 58 fewer vertex instructions (7,939). But at zoom 1
  it gains a quarter to three quarters as much in Enhanced, KR-like and UOD-Painterly; only in the yew forest are the
  two within noise. The ring beyond the four cells holds the row nearer the camera, which puts the bound in front of
  the statics standing on the land it covers, so their land is shaded. The liquid test is the one specialization
  kept: one flag, read with the cells the loop already reads.
- **The first implementation** took the four cells, or the 16 where a vertex lay on EC-layout liquid. That needed
  the cell's source mode from the atlas (a new `atlas_read_source`), a second loop for the lift, and the coarse box
  above. Its land vertex shader had 11,345 instructions. It gained what the chosen bound gains at zoom 1, and nothing
  more at zoom 50.

**Cost.**
- The land pixel shader is unchanged: 80,541 instructions, 168 VGPRs, 108 SGPRs, 0 spilled VGPRs, 124 spilled SGPRs,
  6 waves, 44,032 bytes of scratch and 417,996 of code. Dev 818a5eea has the same counts (`hp_stats.py`, RADV
  `shaderstats`, Enhanced city), and dev changed no shader up to 7f1094f7.
- The land vertex shader grows from 5,547 to 7,997 instructions. It stays at 48 VGPRs, with no spills.
- At full detail the bound computes 16 average z per vertex (64 reads of 25 z texels) and reads 16 flag texels.

**Pixel identity** (`visual_harness.py`, 1280x800). On dev 7f1094f7, the implementation's captures were compared
with dev's, both with the fixtures of 70a4a2a9.
- **Quick tier:** 127 captures, 105 identical and 22 within tolerance, none changed.
- **Full tier, the caves, player-cave, zoom, perspective, land-depth and msaa fixtures:** every style, afternoon and
  night, 347 captures. 297 are identical and 50 within tolerance, none changed.
  - These include the cave mouths' veil, zoom 20 and 50 in every style, the perspective camera at zoom 1 to 50, and
    night.
- **The differences:**
  - Most are 1 or 2 levels on a few pixels.
  - The lava under local lights at night is 1 level off on up to 0.43 % of its pixels. Two dev launches differ as
    much (0.32-0.38 %).
  - The rest, up to 12 levels on 1 to 4 pixels, are night glows: Britain in the perspective camera at zoom 10 to 50,
    and the lit city at zoom 20. Two dev launches differ in the same pixels by as much: up to 10 levels at zoom 10.
    Most of those captures' consecutive frames never agree, and the harness marks them unstable.
  - So all of them are launch noise.
- **On dev 818a5eea** the same runs, with the 16 cells everywhere, gave 105, 22 and 0 in the quick tier and 279, 50
  and 0 in 329 captures of the full tier's fixtures above. The first implementation gave the same quick-tier counts.

#### Timings of the implementation

Timed 2026-12-04 on dev 7f1094f7 against dev's build, both with the fixtures of 70a4a2a9. The method is the one
under [2 and 4 as implemented](#2-and-4-as-implemented): uncapped present, the GPU time from the render diagnostics
line, and the 1-minute load under 6 before each launch. It stayed at 1.1-2.6, so no launch waited.
- **Two interleaved rounds.** Each style ran dev, then the change; the second round ran the change first. Each cell
  is the mean of the two.
- **Repeat noise.** At zoom 1 the two rounds' changes agree within 0.2 ms (0.3-0.35 ms of GPU in UOD-Painterly's
  city and mountains). At zoom 50 launches of one build differ by 2-4 ms.

Each cell is dev, then the change (difference, percent). Frame ms:

| Scene | Classic | Enhanced | KR-like | UOD-Painterly |
|---|---|---|---|---|
| city-britain | 5.57 → 5.47 (-0.10, -2 %) | 13.87 → 10.24 (-3.63, -26 %) | 21.11 → 17.52 (-3.59, -17 %) | 31.21 → 23.33 (-7.87, -25 %) |
| yew-forest | 5.45 → 5.43 (-0.03, -0 %) | 11.19 → 10.32 (-0.87, -8 %) | 16.51 → 15.53 (-0.98, -6 %) | 22.90 → 21.12 (-1.78, -8 %) |
| deceit-dungeon | 5.37 → 5.28 (-0.09, -2 %) | 9.43 → 8.57 (-0.86, -9 %) | 11.55 → 10.63 (-0.92, -8 %) | 20.45 → 18.33 (-2.12, -10 %) |
| britain-house-zcut | 5.57 → 5.53 (-0.04, -1 %) | 13.16 → 10.76 (-2.39, -18 %) | 17.39 → 14.56 (-2.83, -16 %) | 29.13 → 23.57 (-5.57, -19 %) |
| land-mountains | 5.50 → 5.38 (-0.12, -2 %) | 12.78 → 10.97 (-1.81, -14 %) | 15.99 → 14.04 (-1.94, -12 %) | 26.62 → 23.02 (-3.60, -14 %) |
| trammel-overview | 31.96 → 32.94 (+0.98, +3 %) | 64.76 → 64.87 (+0.11, +0 %) | 65.18 → 65.20 (+0.02, +0 %) | 68.17 → 68.32 (+0.15, +0 %) |
| cave-black | 5.41 → 5.41 (-0.00, -0 %) | 5.80 → 5.47 (-0.33, -6 %) | 5.64 → 5.58 (-0.06, -1 %) | 8.17 → 7.82 (-0.36, -4 %) |

GPU ms, same layout:

| Scene | Classic | Enhanced | KR-like | UOD-Painterly |
|---|---|---|---|---|
| city-britain | 4.62 → 3.79 (-0.83, -18 %) | 13.08 → 9.46 (-3.62, -28 %) | 20.08 → 16.45 (-3.63, -18 %) | 30.45 → 22.41 (-8.03, -26 %) |
| yew-forest | 3.73 → 3.68 (-0.04, -1 %) | 10.33 → 9.50 (-0.83, -8 %) | 15.46 → 14.43 (-1.03, -7 %) | 21.98 → 20.23 (-1.75, -8 %) |
| deceit-dungeon | 3.69 → 3.53 (-0.16, -4 %) | 8.72 → 7.82 (-0.90, -10 %) | 10.69 → 9.74 (-0.94, -9 %) | 19.47 → 17.52 (-1.95, -10 %) |
| britain-house-zcut | 4.00 → 3.69 (-0.31, -8 %) | 12.33 → 9.89 (-2.44, -20 %) | 16.42 → 13.60 (-2.82, -17 %) | 28.15 → 22.68 (-5.47, -19 %) |
| land-mountains | 3.77 → 3.62 (-0.15, -4 %) | 11.90 → 10.19 (-1.71, -14 %) | 15.01 → 13.11 (-1.90, -13 %) | 25.73 → 22.12 (-3.61, -14 %) |
| trammel-overview | 24.25 → 25.05 (+0.81, +3 %) | 55.80 → 55.81 (+0.01, +0 %) | 59.13 → 59.27 (+0.14, +0 %) | 60.67 → 61.21 (+0.54, +1 %) |
| cave-black | 1.93 → 1.90 (-0.03, -2 %) | 5.27 → 4.91 (-0.36, -7 %) | 4.82 → 4.69 (-0.14, -3 %) | 7.43 → 7.09 (-0.34, -5 %) |

- **Zoom 1.**
  - Enhanced gains 0.3-3.6 ms (6-26 %), KR-like 0.1-3.6 ms (1-17 %) and UOD-Painterly 0.4-7.9 ms (4-25 %). The city
    gains most, and the house with its roof cut next.
  - Classic is CPU-bound at 5.3-5.6 ms, so its frame moves by 0.1 ms at most. Its GPU time falls by up to 0.8 ms
    (18 %), in the city.
- **The far zoom (trammel-overview, zoom 50) is unchanged within the noise.**
  - Classic's two rounds gave +2.7 and -0.8 ms. Six more Classic launches there, interleaved, made five of each
    build: dev 30.8-34.6 ms, the change 32.1-36.1 ms. The medians are 32.8 and 32.4 ms of frame, and 25.1 and
    24.7 ms of GPU.
  - Two more variants ran there, two launches each: without the early-depth declaration (32.4 and 33.2 ms), and
    also with the vertex's own depth, which is dev's land in the new phase order (32.1 and 34.5 ms). So neither the
    declaration nor the near-plane bound costs anything measurable at the far zoom.
  - In the other styles each round's change stays within 0.6 ms of frame and 1 ms of GPU.

**The three bounds,** timed 2026-12-03 on dev 818a5eea, before options 2 and 4. One round, GPU ms. Each cell is
dev, then the change in ms with the chosen bound / the 16 cells everywhere / the first implementation:

| Scene | Classic | Enhanced | KR-like | UOD-Painterly |
|---|---|---|---|---|
| city-britain | 5.31: -0.78 / -0.52 / -0.82 | 13.66: -3.46 / -2.39 / -3.61 | 20.66: -3.54 / -2.72 / -3.56 | 30.86: -7.83 / -5.40 / -7.90 |
| yew-forest | 4.27: -0.15 / -0.11 / -0.15 | 10.64: -0.87 / -0.70 / -0.93 | 15.63: -0.89 / -1.00 / -0.89 | 22.27: -1.60 / -1.38 / -1.76 |
| deceit-dungeon | 3.92: -0.12 / -0.06 / -0.22 | 8.85: -0.99 / -0.28 / -0.98 | 10.79: -0.90 / -0.23 / -0.93 | 19.66: -1.97 / -0.60 / -2.07 |
| britain-house-zcut | 4.54: -0.32 / -0.08 / -0.31 | 12.78: -2.46 / -1.09 / -2.49 | 16.71: -2.79 / -1.62 / -2.57 | 28.34: -5.31 / -2.17 / -5.19 |
| land-mountains | 4.45: -0.32 / -0.04 / -0.40 | 12.47: -1.83 / -0.65 / -1.81 | 15.28: -1.76 / -0.55 / -1.78 | 26.09: -3.52 / -1.02 / -3.59 |
| trammel-overview | 53.40: +1.59 / +0.08 / +1.54 | 80.99: -1.11 / -0.86 / +0.37 | 81.29: +0.48 / -0.38 / +4.50 | 82.90: +2.54 / +2.03 / +2.46 |
| cave-black | 1.96: -0.06 / -0.04 / -0.06 | 5.35: -0.38 / -0.35 / -0.35 | 4.88: -0.08 / -0.11 / +0.77 | 7.49: -0.36 / -0.34 / -0.33 |

- The chosen bound and the first implementation's gain the same, within noise. The 16 cells everywhere gain a
  quarter to three quarters as much in Enhanced, KR-like and UOD-Painterly, except in the yew forest.
- The far zoom's row is one launch each, within the noise measured above.
- Two of these launches, dev's and the first implementation's in Classic, overlapped another agent's GPU work that
  had taken no benchmark marker. They were re-run, and the table has the re-runs.

### 2. No shadow batches when nothing casts a shadow

`sys_sync_static_sprite_shadow_entities` spawns one shadow entity per sprite batch, whatever the style.

**Where the batch draws nothing.** In Classic and Enhanced every factory preset has
`enable_art_projected_shadows = 0` and no client shadows, so the shadow material draws nothing:
- its vertex stage collapses every non-caster to `SHADOW_CULLED_POSITION`;
- its fragment stage discards every caster's fragment (art/main.wesl, `PASS_MODE_SHADOW`).

**Where it draws.** KR-like draws the client's shadows through the same batch (`PASS_MODE_CLIENT_SHADOW`), and
UOD-Painterly has projected shadows on (`enable_art_projected_shadows = 1`).
- The prototype skipped the batch in UOD-Painterly too, and its tree shadows vanished: 1-6 % of each scene.
- So the condition is: no client shadows, and projected shadows off or at zero strength. These are the same tests the
  fragment stage makes, plus `shadow_pass_mode`.

| Scene | Classic | Enhanced |
|---|---|---|
| city-britain | 6.53 → 6.46 (-0.07, -1 %) | 13.43 → 13.22 (-0.21, -2 %) |
| yew-forest | 6.46 → 6.33 (-0.13, -2 %) | 10.74 → 10.60 (-0.14, -1 %) |
| deceit-dungeon | 6.29 → 6.21 (-0.08, -1 %) | 9.01 → 9.00 (-0.00, -0 %) |
| britain-house-zcut | 6.41 → 6.48 (+0.08, +1 %) | 12.83 → 12.77 (-0.06, -0 %) |
| land-mountains | 6.52 → 6.26 (-0.26, -4 %) | 12.24 → 12.16 (-0.07, -1 %) |
| trammel-overview | 66.95 → 50.37 (-16.57, -25 %) | 81.56 → 74.77 (-6.80, -8 %) |
| cave-black | 6.00 → 6.13 (+0.13, +2 %) | 6.16 → 6.07 (-0.08, -1 %) |
| ter-mur-hall | 6.31 → 6.18 (-0.13, -2 %) | 11.70 → 11.88 (+0.18, +2 %) |

- At zoom 1 it saves 0.1-0.4 ms of GPU time (0.4-1.4 M fragments discarded, 0.02-0.15 M vertices), which is about
  noise in the frame.
- At zoom 50 it halves the transparent pass's vertex work (22.6 M to 11.3 M in Classic): 15 ms of GPU time in Classic,
  11 ms in Enhanced.
- **Pixel identity:** exact (maximum difference 0) in every Classic and Enhanced scene.
- **Risk:** the shadow entities must come back when a user turns projected shadows on in a style's shader settings,
  or switches to KR-like or UOD-Painterly. The sync already re-runs on a batch signature; the shadow switch has to
  enter it.

**Implemented (2026-12-03).**
- `static_shadow_batches_draw` (statics_draw.rs) is the condition. The shadow material draws when `shadow_pass_mode`
  picks the client's shadows, or when projected shadows are on and stronger than the fragment stage's discard
  threshold (`ART_PROJECTED_SHADOW_MIN_STRENGTH`).
- `sys_sync_static_sprite_shadow_entities` reads it every frame. When it is false the sync's batch list is empty, so
  the signature changes and the shadow entities despawn. When it turns true they spawn again on the next frame. A
  style switch and a change in the shader window both take effect, either way.
- A unit test reads the factory presets: false in Classic and Enhanced, true in KR-like and UOD-Painterly. It also
  turns each setting on and off.
- Timings: [2 and 4 as implemented](#2-and-4-as-implemented).

### 3. Art depth from the vertex and a strict transparent test

The art writes its depth in the fragment shader, though in the orthographic view it is constant per card
(`shade_fragment` sets `out.depth = view_z_depth(in.logical_view_z)`). That forces late depth testing, so a card
behind another card's opaque texels is shaded before it is rejected.

The prototype:
- writes that depth from the vertex stage instead, for the sprites and the ground's art (not the mobiles, the shadow
  passes, or the client shadow);
- sets the blended pipelines' test to `Greater`. The transparent pass then also rejects, before shading, its card's
  own opaque texels, which the opaque pass wrote at the same depth.

| Scene | Classic | Enhanced | KR-like |
|---|---|---|---|
| city-britain | 6.53 → 6.44 (-0.09, -1 %) | 13.43 → 12.74 (-0.69, -5 %) | 18.97 → 15.43 (-3.54, -19 %) |
| yew-forest | 6.46 → 6.29 (-0.17, -3 %) | 10.74 → 10.57 (-0.17, -2 %) | 15.00 → 13.67 (-1.33, -9 %) |
| deceit-dungeon | 6.29 → 6.11 (-0.19, -3 %) | 9.01 → 8.96 (-0.05, -1 %) | 10.11 → 8.93 (-1.18, -12 %) |
| britain-house-zcut | 6.41 → 6.49 (+0.09, +1 %) | 12.83 → 12.52 (-0.31, -2 %) | 15.61 → 14.25 (-1.36, -9 %) |
| land-mountains | 6.52 → 6.36 (-0.16, -2 %) | 12.24 → 11.75 (-0.49, -4 %) | 14.30 → 13.08 (-1.21, -8 %) |
| trammel-overview | 66.95 → 64.42 (-2.53, -4 %) | 81.56 → 81.88 (+0.31, +0 %) | 84.72 → 82.22 (-2.49, -3 %) |
| cave-black | 6.00 → 6.12 (+0.12, +2 %) | 6.16 → 6.16 (+0.00, +0 %) | 6.11 → 6.55 (+0.44, +7 %) |

- The transparent pass's fragments fall by 60-75 % in every style (city: 6.99 M to 2.04 M in Classic).
- That matters in KR-like, whose transparent pass costs 1.5-4.3 ms. It does little in Enhanced and Classic, whose
  art fragments are cheap.

**Pixel identity: no.**
- **The water foam.** In land-mountains, 0.43 % of the pixels change (up to 66 levels) in Enhanced, KR-like and
  UOD-Painterly: the light foam lines on the water vanish. The foam statics (0x1796-0x17B2, 0x346E-0x34D2) are
  blended flat art that lies exactly at the land's depth. `GreaterEqual` lets them draw over the land; `Greater`
  does not.
- **The far zoom.** At zoom 50, 40-70 pixels differ (up to 177 levels).
- The other scenes are identical.

**Fixes, each with a cost.**
- Draw the blended flat statics that can lie at the land's depth in batches of their own with `GreaterEqual`: one
  more transparent pipeline, and a batch split by class.
- Or lift them by one depth step: a depth change, which needs the user's confirmation and its own validation.

**Other limits.**
- **The wall caps** move their depth per fragment (`wall_cap_row_shift`). They need the
  fragment depth: a variant per camera mode, or the conservative declaration of 1 instead of a vertex depth.
- **The mobiles** keep their per-fragment ground and ceiling depth: no change there.

**Pipelines.** A colour-only art entry next to the current one: one variant per art pipeline that takes it. Plus the
foam pipeline.

#### 3. Built, held back

Built 2026-12-04 on dev 642c8297, with options 1, 2 and 4 merged. No pipeline, variant or batch split is added. It is
not merged: the strict test changes pixels where two cards tie exactly ([below](#pixels-the-strict-test-changes)).
Parked by the user on 2026-12-06, as not worth its pixel changes and its open cause for 1-6 % outside the KR-like
city. The code is commit 5e118298 on the local branch `parked/hp-art-depth-from-vertex`, on top of fdd00e4e.

**The design.**
- **The depth comes from the vertex.** The art's vertex stage computes the depth of the instance's logical point
  (`ArtVertexOutput::depth`, flat), and the one fragment entry writes it unchanged. There are two exceptions:
  - a wall's cap moved back a row (`wall_cap_row_shift`) moves only farther;
  - the mobiles (MOBILE_FRAMES) move both ways, so their entry keeps no declaration.
  The ground art (ground.wesl) does the same.
- **The declaration.** The statics' and the ground art's fragment entries declare `@early_depth_test(less_equal)`.
  The vertex stage puts the bound in the clip z (art/depth.wesl `art_depth_bound`, `clip_with_depth_bound`):
  - the depth itself in the orthographic camera, whose clip w is 1;
  - PERSPECTIVE_DEPTH_BOUND_MARGIN (2^-20) nearer in the perspective camera, whose rasteriser interpolates z/w;
  - the near plane for the projected shadows, whose fragments take their own cell's depth.
  A vertex past the near plane keeps its own clip z.
- **The strict test.** The statics' transparent pipeline tests `Greater` (`ArtSpriteMaterialKey::strict_depth`).
  The mobiles and the ground art keep `GreaterEqual`.
- **The foam (open question 1).** In the transparent pass, a texel at tie level 0 lies one depth step nearer:
  `depth_step_nearer`, the next float, the least step the depth format keeps. These are the CC flat art (water,
  foam, dry ground), the EC item surfaces and the radar dots. Under `Greater` this equals `GreaterEqual` exactly:
  for floats, next(d) > s exactly when s ≤ d. The recognition is the CPU's tie level (`sort_bias_ordinal ==
  FLAT_TIE_LEVEL`, kept in sync by a test); no new category is classified.
  - The light scene and the pick pass keep the depth unlifted.
  - The EC foam drawn as ground art keeps `GreaterEqual` in its own pipeline.
  - No other category needed the step: every capture of the water, shore and foam fixtures is identical (below).

**Never nearer, per pass** (the comment on art/main.wesl `fragment`):
- **Opaque and transparent:** the vertex's depth, which is the bound, or under it by the margin. A lifted texel's
  step is taken in the vertex, so the bound carries it.
- **A cap moved back a row:** its anchor's priority z is at least the wall's z (+ 1 with a height, - 1 for a
  Background). The moved cap's priority z is at most its top's z - 2 (`wall_cap_priority_z`), at tie level 8,
  a row back. So it lies at least 264 - max(height - 2, 0) - 8/9 priority z farther: 10 for a height of 255.
  depth_tests.rs `a_cap_moved_back_a_row_lies_farther_than_its_card` checks every height to 255, every priority-z
  rule and every tie level.
- **The KR client shadows:** the vertex's depth, their caster's anchor a level behind.
- **The projected shadows:** each fragment's cell depth, at most the near plane, their bound.
- **The caves:** the lift is added in the vertex before the depth, the cap's with it.
- **The light scene and the pick pass:** entries of their own, without the declaration. The light scene has no depth
  attachment.
- **The mobiles:** no declaration.

**Cost** (RADV `shaderstats`, Enhanced and KR-like city, dev's counts first).
- Art pixel shader: 14,287 → 14,326 instructions. 64 VGPRs, 16 waves per SIMD and no spills are unchanged.
- KR-like client-shadow pixel shader: 12,084 → 12,155.
- Ground art pixel shader: 10,890 → 10,838.
- Vertex shaders: art 832 → 867, KR-like 750 → 786, ground art 355 → 426.

**Checks.** `cargo check --workspace --all-targets` and `just bevy-lint` were clean. The depth tests passed,
including the two new ones and the GPU tests.

##### Pixels the strict test changes

Compared with `visual_harness.py` against dev 642c8297, with the new fixture `sea-shore-foam-over-land` (the shore
of [the land-mountains scene](#3-art-depth-from-the-vertex-and-a-strict-transparent-test), by day and at night).
- **Quick tier:** 127 captures, 87 identical and 40 within tolerance. Pixel by pixel, 106 have no pixel more than 4
  levels apart. The other 21 are minoc-hall-tables-zview (kind 1) and the zoom-20 fixtures (kind 2, with a few
  pixels of kind 1 in EC art).
- **Full tier, the fixtures tagged water, liquids, foam, zoom, perspective, draw-order, depth, land-depth, msaa,
  caves, player-cave, lights, night, darkness, mobiles, shadows or culling:** 626 captures. Pixel by pixel, 494 have
  no pixel more than 4 levels apart. 31 differ by kind 1 alone, and 101, from zoom 10 on, by kind 2 with a few
  pixels of kind 1 in EC art.
- **Launch noise:** the left edge of a vine in mobiles-ter-mur-dragon-behind-tall-building flickers between launches
  in Enhanced and UOD-Painterly. Two of the diagnostic builds below differ from dev there by 20-26 pixels, at other
  rows than the change's.

**Kind 1: cards that tie exactly.**
- **Where it happens.** Two upright cards tie when they share the row, the priority z, the emission rank and the x
  parity: cells two apart along a row, 88 px apart, whose wide canopies overlap. No cell nearby held the five statics
  of one priority z that also tie (the saturated rank).
- **What changes.** Dev's `GreaterEqual` blends each card's soft texels over the other's opaque ones. `Greater`
  rejects them, so the opaque texel shows unblended.
- **The art it touches.** EC art, whose foliage has soft edges. CC art's alpha is hard, so Classic with CC art is
  identical.
- **The counts:**

  | Fixture | Pixels changed |
  |---|---|
  | slope-fallen-logs | 556 (Classic, EC art), 593 (Enhanced), 893 (KR-like); speckled canopy overlaps, up to 121 levels |
  | hill-tree-line-rising-ground | 10, 11 and 24 |
  | minoc-hall-tables-zview | 31 in KR-like (brambles 0xD3F at 2482,385 over willow leaves 0xCE7 at 2480,387, both row 2867, priority z 16, rank 0, level 1) |
  | britain-orthographic-zoom-10-batch-edges | 3; 18 in KR-like, which has 3 of kind 2 besides |
  | mobiles-ter-mur-dragon-before-tall-building | 4-6; 13 in KR-like |
  | mobiles-ter-mur-dragon-behind-tall-building | 6-11 along a vine's left edge over a wall |
  | mobiles-ter-mur-exodus-beside-building | 1; 5 in KR-like |
  | mobiles-yew-forest-behind-trunks | 1 |
  | wrong-hills-cave-mouth-player-cave | 1 in KR-like |

- **The proof.** A build that lifts every transparent texel by the step, which equals dev's `GreaterEqual`, is
  identical to dev on all of these, but for kind 2's 3 pixels at zoom 10 and the vine's launch noise.
- **It is inherent.** Depth alone cannot tell a card's own opaque texels from another card's at the same depth, and
  rejecting its own is the strict test's whole gain. Keeping dev's pixels needs one of these:
  - dev's test, which gives up that gain;
  - a depth lattice in which distinct cards never tie. That is a depth change: its own tie-break replaces dev's draw
    order, which changes these pixels too.

**Kind 2: the far zooms, single pixels of the radar dots.**
- 1 to 32 pixels per capture from zoom 10 on, in both cameras and every style, CC art too:
  - britain-wide-shoreline-water and minoc-wide-water-statics (zoom 20): 2 to 6;
  - britain-night-lit-city-zoom-20: 1 to 8;
  - britain-perspective-zoom-10-draw-order: 12 to 20; -zoom-20: 7 to 12; -zoom-50: 7 to 9;
  - minoc-mountains-perspective-zoom-20: 30 to 32; -zoom-50: 9;
  - minoc-mountains-zoom-50: 9; britain-orthographic-zoom-50-batch-edges: 3; trammel-overview: 7;
  - britain-orthographic-zoom-10-batch-edges: 3 in KR-like.
- The lifted build of kind 1 keeps most of them, so they are not ties under the strict test: 2 to 8 a capture at
  zoom 20, 11 to 19 at perspective zoom 10, and the 3 in KR-like at zoom 10. The rest, up to 10 a capture in EC
  art, are ties as in kind 1.
- The radar dots are 1 by 1 cards about 2 pixels wide, which lie at tie level 0. The pixels checked on the wide
  water fixtures lie on them.
- A build with dev's depth everywhere, and the bound only in the clip z, keeps them. Removing the declaration keeps
  them too.
- Restoring dev's clip z removes them. Moving the bound into one pass only, opaque or transparent, keeps them in
  both.
- So the pixel follows the clip z of either pass, not the depth any pass writes. That held for CC art in Classic,
  on the wide water fixtures and at perspective zoom 10. With EC art at perspective zoom 10 the clip z alone changes
  2 to 10 pixels, which in Enhanced by day lie elsewhere: the change's appear only with the declaration and the
  vertex's depth too.
- These do not explain it, as each leaves the pixel as it was:
  - dev with a clip change in a branch never taken, so it is not the compiled code;
  - RADV without NGG culling (`RADV_DEBUG=nonggc`) or without HiZ (`nohiz`), in dev and the change alike;
  - the land without its declaration.
- Clipping is ruled out too: at zoom 20 the screen's top lies at view z -372, well inside the camera's ±1000.
- These are the prototype's 40-70 pixels at zoom 50, without its foam: the 9 and 3 above.
- The mechanism, found 2026-12-17: it was the depth after all, a unit in the last place off in every pass. The clip
  position is `@invariant`, so what feeds it is computed exactly as written, and the compiler fuses no product into a
  sum there. Dev's sums of the view z fed the varying alone, and it fused them. Once the clip z took the depth, the same
  source line gave another last bit, in the varying too: the build "with dev's depth everywhere" no longer wrote dev's
  depth, and the pass without the bound differed from the pass with it. With the fused products named in the source
  (`fma`, art/depth.wesl) these fixtures keep their pixels ([3. The depth, implemented](#3-the-depth-implemented)).
- It repeats exactly between launches: the quick and full tiers launch each build separately, and on the wide water
  fixtures each build's two launches agree in every style, as do the dev-like diagnostic builds.

**The water foam and the shores are identical.** sea-shore-foam-over-land is identical in every style, by day and at
night. So are the other water and liquid fixtures at zoom 1: minoc-river-water-terrain, lava-dirt-local-lights,
deceit-swamp-surface, acid-pools and swamp-statics. The two at zoom 20 differ by kind 2's pixels, and by 3 of kind
1 in EC art.

##### Timings as built

Timed 2026-12-04, dev fdd00e4e against the held build 5e118298 on top of it (option 1 is in both). The method is
[the land-first timings'](#timings-of-the-implementation): `hp_measure.py`, uncapped present, the GPU time from the
render diagnostics line, and the 1-minute load under 6 before each launch (it stayed at 0.8-1.7). There were two
interleaved rounds: each style ran dev, then the change, and the second round ran the change first. Each cell is the
mean of the two rounds: dev, then the change (difference, percent).

Frame ms:

| Scene | Classic | Enhanced | KR-like | UOD-Painterly |
|---|---|---|---|---|
| city-britain | 5.53 → 5.48 (-0.05, -1 %) | 10.27 → 9.83 (-0.44, -4 %) | 17.48 → 15.03 (-2.45, -14 %) | 23.37 → 22.65 (-0.72, -3 %) |
| yew-forest | 5.42 → 5.39 (-0.03, -1 %) | 10.24 → 10.16 (-0.08, -1 %) | 15.50 → 15.01 (-0.49, -3 %) | 21.22 → 20.97 (-0.25, -1 %) |
| deceit-dungeon | 5.35 → 5.37 (+0.02, +0 %) | 8.51 → 8.36 (-0.15, -2 %) | 10.68 → 10.02 (-0.67, -6 %) | 18.30 → 18.13 (-0.17, -1 %) |
| britain-house-zcut | 5.51 → 5.56 (+0.05, +1 %) | 10.78 → 10.35 (-0.43, -4 %) | 14.49 → 13.87 (-0.62, -4 %) | 23.62 → 23.31 (-0.31, -1 %) |
| land-mountains | 5.46 → 5.46 (-0.00, -0 %) | 11.05 → 10.74 (-0.31, -3 %) | 14.03 → 13.26 (-0.78, -6 %) | 23.13 → 22.76 (-0.37, -2 %) |
| trammel-overview | 30.69 → 33.94 (+3.25, +11 %) | 64.99 → 65.69 (+0.70, +1 %) | 65.56 → 65.49 (-0.08, -0 %) | 68.38 → 68.56 (+0.18, +0 %) |
| cave-black | 5.38 → 5.33 (-0.05, -1 %) | 5.42 → 5.46 (+0.04, +1 %) | 5.52 → 5.45 (-0.08, -1 %) | 7.83 → 7.77 (-0.06, -1 %) |

GPU ms, same layout:

| Scene | Classic | Enhanced | KR-like | UOD-Painterly |
|---|---|---|---|---|
| city-britain | 3.82 → 3.62 (-0.19, -5 %) | 9.51 → 9.04 (-0.47, -5 %) | 16.52 → 14.11 (-2.41, -15 %) | 22.46 → 21.76 (-0.70, -3 %) |
| yew-forest | 3.69 → 3.62 (-0.06, -2 %) | 9.48 → 9.32 (-0.17, -2 %) | 14.43 → 14.01 (-0.42, -3 %) | 20.27 → 20.02 (-0.25, -1 %) |
| deceit-dungeon | 3.49 → 3.46 (-0.03, -1 %) | 7.82 → 7.65 (-0.17, -2 %) | 9.79 → 9.20 (-0.59, -6 %) | 17.49 → 17.26 (-0.23, -1 %) |
| britain-house-zcut | 3.70 → 3.60 (-0.09, -3 %) | 9.99 → 9.59 (-0.40, -4 %) | 13.52 → 12.92 (-0.60, -4 %) | 22.80 → 22.40 (-0.40, -2 %) |
| land-mountains | 3.62 → 3.55 (-0.07, -2 %) | 10.29 → 10.02 (-0.27, -3 %) | 13.10 → 12.35 (-0.75, -6 %) | 22.22 → 21.84 (-0.38, -2 %) |
| trammel-overview | 23.32 → 24.39 (+1.07, +5 %) | 56.26 → 56.20 (-0.06, -0 %) | 58.75 → 59.41 (+0.65, +1 %) | 61.11 → 61.72 (+0.61, +1 %) |
| cave-black | 1.92 → 1.85 (-0.07, -4 %) | 4.89 → 4.85 (-0.04, -1 %) | 4.71 → 4.44 (-0.26, -6 %) | 7.07 → 7.02 (-0.05, -1 %) |

- **Zoom 1.** KR-like gains 0.5-2.5 ms of frame (3-14 %): 2.45 ms in the city, 0.5-0.8 ms elsewhere, and 0.08 ms in
  the black cave. Enhanced gains 0.1-0.4 ms (1-4 %), and none in the black cave; UOD-Painterly 0.1-0.7 ms (1-3 %).
  Classic is CPU-bound and unchanged; its GPU time falls by up to 0.2 ms.
- **Repeat noise.** At zoom 1 the two rounds' differences agree within 0.2 ms, but for UOD-Painterly's house
  (-0.07 and -0.54 ms of frame).
- **The far zoom (trammel-overview, zoom 50)** is within the noise measured for option 1 (2-4 ms between launches of
  one build). Classic's rounds gave +6.31 and +0.19 ms of frame. Enhanced's +0.77 and +0.64 ms of frame are not in
  its GPU time (-0.25 and +0.13 ms).
- **Against the prototype** (1.2-3.5 ms in KR-like, timed before option 1): option 1 now rejects much of the same
  hidden art, so only the KR-like city keeps a gain of that size.

#### 3. The depth, implemented

2026-12-17: the second way of open question 4. The art's depth comes from the vertex, the clip z carries it as a bound
and the fragment entries declare `@early_depth_test(less_equal)`, but the transparent pass keeps `GreaterEqual`. Cards
that tie draw as before, the foam needs no step, and no pipeline is added. A card's own opaque texels are still shaded
again in the transparent pass; what the GPU now rejects is the art behind other art. The gain and the pixels are in
[gpu_frame_profile.md](gpu_frame_profile.md#the-arts-early-depth-test).

It starts from the held build's shaders (commit 5e118298), without the strict test and the lift, and differs in four
places:
- **The sums name their fused products** (`fma`), which removes kind 2.
- **The near plane as a bound** slopes away from the plane by a thousandth of the vertex's own distance
  (`NEAREST_DEPTH_BOUND_SLOPE`). The held build put every vertex behind the plane exactly on it. With one corner in
  front of the plane, the plane's line through a triangle then ran along its other corners, and the triangle vanished
  whole: projected shadows under a low free camera did.
- **A wall's moved cap in a turned view.** A row back is farther only in the isometric view. As a free camera turns
  right that row nears, until it lies in front (from 37 degrees for a wall 20 z high), so in a turned view these walls
  take the near plane as their bound (`wall_cap_may_come_nearer`).
- **Cards the near plane cuts.** Where a perspective camera stands among the statics, a card whose constant depth stood
  in its clip z was cut elsewhere than by its own z. Within `NEAR_PLANE_CUT_REACH` of the camera the art takes the
  sloped bound, which keeps the cut in its place, and has no early test.

### 1+3 together

| Scene | Classic | Enhanced | KR-like | UOD-Painterly |
|---|---|---|---|---|
| city-britain | 6.53 → 6.42 (-0.10, -2 %) | 13.43 → 9.13 (-4.30, -32 %) | 18.97 → 12.17 (-6.80, -36 %) | 28.27 → 23.17 (-5.10, -18 %) |
| yew-forest | 6.46 → 6.30 (-0.16, -2 %) | 10.74 → 9.59 (-1.15, -11 %) | 15.00 → 13.05 (-1.95, -13 %) | 21.05 → 18.60 (-2.45, -12 %) |
| deceit-dungeon | 6.29 → 6.06 (-0.23, -4 %) | 9.01 → 7.85 (-1.16, -13 %) | 10.11 → 8.37 (-1.74, -17 %) | 18.26 → 16.00 (-2.26, -12 %) |
| britain-house-zcut | 6.41 → 6.40 (-0.00, -0 %) | 12.83 → 9.99 (-2.84, -22 %) | 15.61 → 11.77 (-3.84, -25 %) | 26.31 → 21.07 (-5.23, -20 %) |
| land-mountains | 6.52 → 6.35 (-0.17, -3 %) | 12.24 → 9.90 (-2.34, -19 %) | 14.30 → 11.69 (-2.61, -18 %) | 24.35 → 20.31 (-4.04, -17 %) |
| trammel-overview | 66.95 → 64.25 (-2.70, -4 %) | 81.56 → 80.95 (-0.62, -1 %) | 84.72 → 81.49 (-3.23, -4 %) | 87.10 → 83.33 (-3.77, -4 %) |
| cave-black | 6.00 → 6.06 (+0.06, +1 %) | 6.16 → 6.26 (+0.10, +2 %) | 6.11 → 6.61 (+0.50, +8 %) | 6.98 → 6.31 (-0.67, -10 %) |
| ter-mur-hall | 6.31 → 6.29 (-0.02, -0 %) | 11.70 → 9.72 (-1.98, -17 %) | 17.25 → 14.96 (-2.29, -13 %) | 23.67 → 22.53 (-1.14, -5 %) |

- The gains add up: in the city, Enhanced 3.69 + 0.69 = 4.38 against 4.30 measured; KR-like 3.15 + 3.54 = 6.69
  against 6.80.
- In UOD-Painterly the city's GPU time falls 8.5 ms (31 %). The frame falls 5.1 ms, because the frame is then no
  longer bound by the passes measured alone.
- Pixel identity: that of 1 and 3 together. UOD-Painterly is identical but for the same three places: the foam, the
  cave veil and the far zoom's few pixels.

### 4. Static batches frustum-culled

The prototype removes `NoFrustumCulling` from the static batch entities and gives each the box of its chunk, padded
8 tiles on each side, from world Y -16 to 32. Bevy then skips a batch whose box is outside the view.

| Scene | Classic | Classic (GPU) | KR-like |
|---|---|---|---|
| city-britain | 6.53 → 6.41 (-0.12, -2 %) | 4.61 → 4.16 (-0.45, -10 %) | 18.97 → 18.77 (-0.20, -1 %) |
| yew-forest | 6.46 → 6.22 (-0.24, -4 %) | 3.48 → 3.31 (-0.18, -5 %) | 15.00 → 14.94 (-0.06, -0 %) |
| deceit-dungeon | 6.29 → 6.11 (-0.18, -3 %) | 3.63 → 3.93 (+0.31, +8 %) | 10.11 → 10.08 (-0.03, -0 %) |
| britain-house-zcut | 6.41 → 6.35 (-0.06, -1 %) | 4.13 → 3.63 (-0.50, -12 %) | 15.61 → 15.49 (-0.12, -1 %) |
| land-mountains | 6.52 → 6.24 (-0.28, -4 %) | 4.04 → 3.46 (-0.59, -15 %) | 14.30 → 14.31 (+0.01, +0 %) |
| trammel-overview | 66.95 → 46.61 (-20.34, -30 %) | 55.76 → 37.66 (-18.10, -32 %) | 84.72 → 71.41 (-13.31, -16 %) |
| cave-black | 6.00 → 6.20 (+0.20, +3 %) | 1.78 → 1.93 (+0.15, +8 %) | 6.11 → 6.21 (+0.10, +2 %) |

- **At zoom 1** the statics' vertex work halves: in the city, 0.19 to 0.10 M vertices in the opaque pass and 0.29 to
  0.12 M in the transparent one. The fragments do not change, since a culled batch had none on screen. The frame
  changes within the noise in KR-like and falls 0.1-0.3 ms in Classic.
- **At zoom 50** the statics' vertices fall from 11.3 to 6.8 M (opaque) and from 22.6 to 13.6 M (transparent). That
  is 18 ms of GPU time in both styles.
- **2 and 4 overlap at the far zoom.** Both cut the transparent pass's vertices in Classic, and they were not timed
  together: their sum (16.6 + 20.3 ms) overstates what both give.
- **Pixel identity:** exact in Classic and KR-like. Three KR-like scenes have scattered pixels off by 1 level, the
  launch noise described under [Method](#method).

**Risks.**
- **The box must hold everything the batch draws.**
  - The prototype's box is fixed. Its 8 tiles of pad cover cards wider than their tile and the shadows. Its Y range
    covers i8 heights (±11.6 world units at 4/44 per z unit) plus the tallest card (591 px, 13.4 world units).
  - A box that is too small drops visible statics at the screen's edges. The captures show none, but that is not a
    proof.
  - An implementation takes the box from the batch's own data: the chunk's lowest and highest z, the tallest card,
    and the longest shadow (KR-like's client shadows, UOD-Painterly's projected ones). With
    [10-bit z](wide_z_range_cost.md) the fixed Y range does not hold.
- **Only the follow camera was tested.** The perspective and free cameras cull against their own frustum and were
  not compared.

**Pipelines:** none. **Size:** small, about 30 lines. The box comes from the collect, which already knows each
chunk's statics.

**Implemented (2026-12-03).** The implementation is larger than the 30 lines planned: about 250 lines of Rust plus
tests, in `static_batch_bounds.rs`.
- **Where the boxes come from.** `finish_rebuilt_static_chunk` builds a `StaticBatchBounds` from the chunk's
  instances, and each `StaticChunkBatch` carries it. Whatever rebuilds a chunk's statics also rebuilds its box: a
  z cut, a style switch or new data. The bounds hold:
  - `quads`: every card's four corners, placed as the shaders place them. `static_quad_corner_offset` is shared with
    picking, which used to repeat that layout inline. An Enhanced camera-facing quad adds a sphere of its reach at any
    yaw or pitch.
  - `client_shadows`: one sphere per KR client shadow caster. Its radius bounds the card as client_shadow.wesl
    turns and drops it, for any turn of the camera.
  - The projected shadows' footprint at ground height and their largest lean. A wall's lean is its tiledata height;
    another caster's is its card's height above its base. The foliage profile is applied to every caster, not only
    foliage: one rule, a slightly looser box.
- **The boxes take the real content.** The z range is the instances' own world heights, with 10-bit z included. The
  height is each card's own top, so the box needs no fixed bound such as `TALLEST_SPRITE_PIXELS`.
- **Per pass.** The opaque and transparent entities take `quads`. The shadow entities take the client shadows' box,
  or the projected shadows' box widened by the preset's Length, as `shadow_pass_mode` picks. A batch whose box is
  empty gets no entity, such as one with no caster in the shadow pass.
- **Culling.** Each entity has `NoAutoAabb` and that `Aabb`, padded 1/64 world unit, in place of
  `NoFrustumCulling`. Bevy culls it in every view against that view's frustum, whether orthographic or perspective.
  The sync signature hashes the boxes. A changed box, from a rebuilt chunk or a new shadow Length, is put on the
  existing entity.
- **Tests.** Random cards of every flat-quad mode, in the follow camera (orthographic and perspective) and in
  free-camera views turned at random. The vertices the shaders compute lie in their batch's box and in their own
  instance's box. Shrinking the camera quad, the sun lean or the foliage term by 3 % fails the test. The
  client-shadow sphere is conservative, so a 3 % shrink of its radius still passes.
- **New fixtures.** `britain-orthographic-zoom-10-batch-edges` and `britain-orthographic-zoom-50-batch-edges` put
  chunk edges at the borders of a close and a far view.
- **Not compared:** the free camera, which only the unit tests cover.

### 2 and 4 as implemented

Timed 2026-12-03 on dev 818a5eea, with four dev builds:
- the baseline;
- 2 alone;
- 4 alone, with 2's condition forced true, so every style keeps its shadow entities;
- both.

The method is the one under [Method](#method), with these changes:
- **Uncapped present.** `MESA_VK_WSI_PRESENT_MODE=immediate`, set because the preview's XWayland window otherwise
  presented at 60 Hz with the limiter off.
- **GPU time.** The total of the dev build's render diagnostics line. `hp_measure.py` reads it when a build has no
  HPDIAG line.
- **Interleaved runs.** Other agents' builds and packs loaded the machine, up to a load average of 27. The builds ran
  back to back within each style: base, 2, 4, both. Each launch first waited for the 1-minute load to fall under 6.
- **Classic timed twice.** Its first baseline still started under load 8.6, after the wait ran out, and its
  CPU-bound frames came out 1-4 ms slow. Classic was timed again in the reverse order (both, 4, 2, base), and the
  tables use that repeat.
- **Repeat noise.** Between the two Classic runs, the far zoom moved by 1-2 ms (3 %). The repeat's cave-black with
  both (8.10 ms, GPU 2.01 ms) is a CPU stall: the first run gave 6.03 ms.

Each cell is the baseline, then 2, 4 and both, then the change with both.

| Scene | Classic | Enhanced | KR-like | UOD-Painterly |
|---|---|---|---|---|
| city-britain | 6.37 → 6.34 / 6.27 / 6.23 (-2 %) | 13.21 → 13.01 / 12.89 / 12.75 (-3 %) | 19.05 → 19.07 / 18.58 / 18.62 (-2 %) | 28.06 → 28.14 / 27.72 / 27.79 (-1 %) |
| yew-forest | 6.18 → 6.20 / 6.14 / 6.24 (+1 %) | 10.75 → 10.64 / 10.60 / 10.50 (-2 %) | 15.02 → 15.04 / 14.84 / 14.83 (-1 %) | 20.68 → 20.78 / 20.51 / 20.60 (-0 %) |
| deceit-dungeon | 6.05 → 6.04 / 6.09 / 6.03 (-0 %) | 9.11 → 9.01 / 9.00 / 8.99 (-1 %) | 10.24 → 10.21 / 10.14 / 10.14 (-1 %) | 18.26 → 18.29 / 18.18 / 18.21 (-0 %) |
| britain-house-zcut | 6.31 → 6.28 / 6.24 / 6.37 (+1 %) | 12.71 → 12.67 / 12.50 / 12.48 (-2 %) | 15.80 → 15.65 / 15.26 / 15.31 (-3 %) | 26.11 → 26.31 / 25.92 / 26.00 (-0 %) |
| land-mountains | 6.30 → 6.21 / 6.13 / 6.24 (-1 %) | 12.12 → 12.01 / 11.89 / 11.87 (-2 %) | 14.58 → 14.40 / 14.03 / 14.01 (-4 %) | 24.14 → 24.29 / 23.90 / 23.80 (-1 %) |
| trammel-overview | 64.67 → 48.02 / 34.68 / 32.35 (-50 %) | 81.98 → 74.92 / 65.76 / 65.58 (-20 %) | 84.46 → 84.62 / 67.75 / 67.89 (-20 %) | 83.48 → 84.98 / 67.80 / 68.62 (-18 %) |
| cave-black | 5.98 → 6.01 / 5.98 / 8.10 (stall) | 5.98 → 5.97 / 6.04 / 6.10 (+2 %) | 6.27 → 6.16 / 6.24 / 6.25 (-0 %) | 6.95 → 6.97 / 6.99 / 6.99 (+1 %) |
| ter-mur-hall | 6.11 → 6.05 / 6.06 / 6.03 (-1 %) | 12.20 → 11.97 / 11.75 / 11.70 (-4 %) | 17.09 → 17.22 / 16.68 / 16.86 (-1 %) | 23.59 → 23.52 / 23.33 / 23.50 (-0 %) |

GPU ms, same layout:

| Scene | Classic | Enhanced | KR-like | UOD-Painterly |
|---|---|---|---|---|
| city-britain | 5.31 → 5.06 / 4.91 / 4.72 (-11 %) | 12.41 → 12.27 / 12.09 / 12.00 (-3 %) | 18.12 → 18.15 / 17.63 / 17.64 (-3 %) | 27.13 → 27.21 / 26.80 / 26.82 (-1 %) |
| yew-forest | 4.30 → 4.17 / 4.13 / 4.04 (-6 %) | 9.97 → 9.83 / 9.75 / 9.73 (-2 %) | 13.91 → 13.91 / 13.75 / 13.77 (-1 %) | 19.67 → 19.75 / 19.46 / 19.47 (-1 %) |
| deceit-dungeon | 3.88 → 3.82 / 3.83 / 3.83 (-2 %) | 8.39 → 8.30 / 8.30 / 8.26 (-1 %) | 9.36 → 9.38 / 9.30 / 9.32 (-0 %) | 17.43 → 17.51 / 17.40 / 17.39 (-0 %) |
| britain-house-zcut | 4.58 → 4.47 / 4.39 / 4.31 (-6 %) | 11.88 → 11.84 / 11.67 / 11.66 (-2 %) | 14.77 → 14.66 / 14.30 / 14.32 (-3 %) | 25.21 → 25.39 / 25.02 / 25.09 (-0 %) |
| land-mountains | 4.50 → 4.25 / 4.11 / 4.06 (-10 %) | 11.33 → 11.25 / 11.08 / 11.07 (-2 %) | 13.61 → 13.46 / 13.10 / 13.07 (-4 %) | 23.12 → 23.25 / 22.80 / 22.82 (-1 %) |
| trammel-overview | 55.27 → 38.78 / 25.42 / 24.73 (-55 %) | 81.61 → 69.75 / 56.75 / 56.66 (-31 %) | 83.35 → 83.67 / 60.05 / 59.58 (-29 %) | 84.94 → 86.03 / 60.20 / 61.04 (-28 %) |
| cave-black | 1.92 → 1.95 / 1.92 / 2.01 (+4 %) | 4.92 → 4.90 / 4.91 / 4.91 (-0 %) | 4.37 → 4.32 / 4.42 / 4.38 (+0 %) | 6.38 → 6.38 / 6.39 / 6.41 (+0 %) |
| ter-mur-hall | 5.50 → 5.07 / 5.06 / 4.81 (-12 %) | 11.34 → 11.17 / 10.97 / 10.91 (-4 %) | 16.19 → 16.28 / 15.84 / 15.96 (-1 %) | 22.71 → 22.62 / 22.43 / 22.43 (-1 %) |

- **The far zoom.**
  - 4 alone takes 30 ms (46 %) off Classic's frame, and 16-17 ms (19-20 %) off each of the other styles'. That is
    more than the prototype's fixed box gave (20.3 ms in Classic, 13.3 ms in KR-like): these boxes are tighter.
  - 2 alone takes 16.7 ms (26 %) off Classic and 7.1 ms (9 %) off Enhanced. It changes nothing in KR-like and
    UOD-Painterly, whose shadows draw.
  - With both, 2 adds 2.3 ms to 4 in Classic (1st run: 0.3 ms) and nothing measurable elsewhere. Once the
    off-screen batches are culled, only the on-screen shadow batches are left for 2 to remove.
- **Zoom 1.**
  - Classic is CPU-bound at 6.0-6.4 ms, so its frame does not move. Its GPU time falls 0.05-0.7 ms.
  - Enhanced and KR-like gain 0.1-0.5 ms (1-4 %).
  - UOD-Painterly is within the noise.
- **Pixel identity.** Compared against a baseline recorded before the work: dev 9e978206, whose dynamapper sources
  are the same as 818a5eea's.
  - The quick tier: 24 fixtures, 119 captures in all four styles. 2 alone gave 94 identical, 25 within tolerance and
    0 changed; both together 93, 26 and 0.
  - 15 fixtures of the full tier: 117 captures, all four styles. They cover the far zoom (trammel-overview, zoom 50
    in both cameras), the perspective camera (draw order at zoom 10 and 50, the shop floor, the rotated swamp, the
    mine mouth), the night lights (lamp post, candelabra, door), KR-like's shadows on the castle wall, trees, roofs
    and the two new chunk-edge fixtures. 2 alone gave 92, 25 and 0; both together 89, 28 and 0.
  - Within tolerance means at most 1-2 levels off, or a few pixels off by up to 12 levels. The few-pixel ones were all
    perspective captures at night. Enhanced's were among them with 2 alone, though the batches 2 removes drew nothing
    there. Recaptured, that one came out identical, and the others moved between runs. They are launch noise.

### 5. A smaller streaming pad

The prototype overrides `chunk_edge_pad_tiles` with a fixed pad. Three walks in KR-like at zoom 1: 20 s north from
walk-field, about 410 tiles, from open field into trees.

| Pad (tiles) | Live chunks | Collect over the walk | Collect per frame | Longest collect | Uploaded | Walk frame ms (median, p95) | Frames over 33 ms |
|---|---|---|---|---|---|---|---|
| 64 (dev) | 56 | 0.24 s | 148 µs | 1.03 ms | 61 MB in 74 | 13.84, 20.16 | 21 |
| 32 | 30 | 0.18 s | 111 µs | 0.62 ms | 34 MB in 78 | 13.81, 19.78 | 21 |
| 16 | 16 | 0.14 s | 88 µs | 0.40 ms | 16 MB in 68 | 13.15, 18.98 | 17 |

- **The frame time does not change.** At rest the three pads give 9.8 ms. While walking, the frame follows the
  scenery: the land and the trees on the route double the opaque fragments, whatever the pad.
- **What the pad costs** is CPU and memory, not frame time. From 64 to 16 tiles:
  - the collect falls by 60 µs a frame;
  - the uploads fall from 61 to 16 MB over the walk;
  - the resident chunks fall from 56 to 16. Their memory was not measured.
- **The risk is gaps at the screen's edge.** An i8 map needs up to 37 tiles of pad for its tallest terrain and
  statics ([wide_z_range_cost.md](wide_z_range_cost.md#streaming-footprint)), so 32 and 16 are below the worst case.
  The walks took no captures, so they do not show whether a gap appeared. At pad 32, one sample in 40 saw 6 land
  chunks unbuilt.
- **The better form** is the pad that follows the player's z, which wide_z_range_cost.md proposes. That work owns the
  pad; this note adds only its cost.

### 6. Opaque statics front to back

A batch's instances are in painter's order, back to front, and its opaque pass draws them in that order. The
prototype gives the opaque batches a mesh that reads them in reverse, front first. A card behind an opaque texel
drawn before it is then rejected before shading.

This pays only with 3. Without it, the art writes its depth in the fragment shader, so the GPU tests late and order
saves nothing. It was timed in KR-like on top of 3.

| Scene | KR-like, 3 → 3 + 6 | GPU |
|---|---|---|
| city-britain | 15.43 → 14.92 (-0.51, -3 %) | 14.58 → 13.96 (-0.61, -4 %) |
| yew-forest | 13.67 → 13.49 (-0.17, -1 %) | 12.53 → 12.44 (-0.09, -1 %) |
| deceit-dungeon | 8.93 → 8.85 (-0.08, -1 %) | 8.08 → 8.03 (-0.05, -1 %) |
| britain-house-zcut | 14.25 → 14.32 (+0.07, +0 %) | 13.34 → 13.32 (-0.02, -0 %) |
| land-mountains | 13.08 → 13.06 (-0.02, -0 %) | 12.14 → 12.12 (-0.02, -0 %) |
| trammel-overview | 82.22 → 84.74 (+2.51, +3 %) | 82.41 → 83.19 (+0.77, +1 %) |
| cave-black | 6.55 → 6.25 (-0.30, -5 %) | 3.49 → 4.38 (+0.89, +26 %) |

- **The city is the only gain.** Its opaque fragments fall 13 % (5.47 to 4.75 M), and the opaque pass falls 0.6 ms.
  Elsewhere the change is within the noise.
- **Pixel identity:** identical to 3 (at most 2 levels).
- **Pipelines:** none. A second batch mesh per size, or the opaque batches' instances in reverse.
- It does not change 1. The land is rejected against the statics' final depth, whatever order they drew in.

### 7. Early discard at the top of the land shader

The NODRAW and z-cut discards moved to the fragment entry's top, before the gradients, normal and shade that
`land_color` computes today. No new pipeline.

| Scene | Classic | Enhanced | KR-like | UOD-Painterly |
|---|---|---|---|---|
| city-britain | 6.53 → 6.44 (-0.09, -1 %) | 13.43 → 13.80 (+0.37, +3 %) | 18.97 → 19.43 (+0.46, +2 %) | 28.27 → 28.50 (+0.23, +1 %) |
| deceit-dungeon | 6.29 → 6.09 (-0.21, -3 %) | 9.01 → 9.47 (+0.46, +5 %) | 10.11 → 10.52 (+0.40, +4 %) | 18.26 → 18.57 (+0.31, +2 %) |
| britain-house-zcut | 6.41 → 6.38 (-0.03, -0 %) | 12.83 → 13.41 (+0.58, +5 %) | 15.61 → 16.03 (+0.42, +3 %) | 26.31 → 26.65 (+0.34, +1 %) |
| cave-black | 6.00 → 5.93 (-0.07, -1 %) | 6.16 → 6.01 (-0.15, -2 %) | 6.11 → 6.41 (+0.30, +5 %) | 6.98 → 6.21 (-0.77, -11 %) |

- **Where it gains:** only where whole areas of land are discarded. In cave-black the GPU time falls from 4.90 to
  2.26 ms in Enhanced, 4.13 to 3.46 in KR-like and 6.34 to 3.53 in UOD-Painterly. Only UOD-Painterly is GPU-bound
  there, so only its frame falls (0.8 ms).
- **Where it costs:** everywhere else, 0.3-0.6 ms (2-5 %). The two extra metadata and height reads run for every
  fragment, and the house scene's z-cut removes too little land to pay for them.
- **Pixel identity:** identical in all four styles.
- 1 does not take this gain. Nothing covers the black cave's discarded land, so there is nothing to reject it
  against. But the frame gains only in UOD-Painterly's black caves, and it pays in every other scene.

## Rejected

- **A depth prepass** (Bevy's `DepthPrepass`, or a custom pass of the statics' opaque texels).
  - It draws every static a fourth time, with its alpha test, before the main passes.
  - 1 gets the same rejection with the statics' own opaque pass, at no extra pass.
- **The land's vertex depth instead of the conservative bound** (land writes no fragment depth).
  - It gives the GPU an exact early test, but the land's depth is per cell (the cell's average z, ClassicUO's
    `Land.AverageZ`), not linear across a triangle that spans two cells' corners.
  - Not pixel-identical by construction: it changes 0.5-1.6 % of the pixels, by up to 216 levels.
  - Timed for reference, with 1's ordering. It gains 1.3-4.5 ms, against 0.9-3.7 ms for 1's bound.

    | Scene | Enhanced | KR-like |
    |---|---|---|
    | city-britain | -4.54 (bound -3.69) | -3.94 (bound -3.15) |
    | yew-forest | -1.45 (bound -0.95) | -1.27 (bound -0.93) |
    | land-mountains | -3.27 (bound -1.97) | -3.02 (bound -1.77) |

  - So the bound's slack costs 0.3-1.3 ms. A tighter bound could recover part of that, for example over fewer cells
    than the 3x3 the prototype reads, or at the vertex's own position. Each would need its own proof that no
    fragment writes a nearer depth.
- **A tighter land bound than the nearest of the four cells around each vertex** (2026-12-15, on dev b8e06453).
  - The upper bound of what it could gain, timed with an over-tight bound (the farthest of the four cells, which may
    reject land that shows): UOD-Painterly 12.2 -> 11.55 ms in Britain and 10.1 -> 9.2 at the mountains, Enhanced 0.12
    and 0.32 ms less (two launches each, alternating).
  - No exact bound is tighter. A land fragment takes the depth of the cell its world position floors to, and at zoom 1
    the cells' edges and corners run through pixel centres, so a triangle's pixels on its square's edges and corners
    belong to the cells across them, up to two rows nearer. A vertex's bound must cover every cell meeting at it: the
    four, as today. Vertices of their own per triangle or per cell change nothing, for either diagonal.
  - Tighter only by giving a triangle's edge pixels its own cell's depth while they show the neighbour's colour: lines
    of pixels at the statics' bases change order. Not taken.
- **A CPU proof of the land cells statics cover.**
  - A floor or a roof covers a cell only at some z, shifted by its height, cut by the z-view, lifted in caves, and
    different per style (KR-like's client filter).
  - The proof would duplicate the depth test on the CPU and be stale on every change. 1 does it per pixel on the GPU.

## Prototype code

The load-bearing parts, against 11a11c9f.

**1. The land's depth bound** (land/main.wesl `vertex`, after `out.position`). The nearest land depth any fragment of
the cells around the vertex can write:

```wgsl
var zmax = atlas_read_z(wx, wz);
for (var dz = -1; dz <= 1; dz++) {
  for (var dx = -1; dx <= 1; dx++) {
    zmax = max(zmax, atlas_read_z(wx + dx, wz + dz));
  }
}
let bound = logical_view_z(vec2<f32>(f32(wx) + 1.0, f32(wz) + 1.0),
  priority_logical_height(f32(zmax) + LAND_PRIORITY_Z_OFFSET, 1.0)) + land_view_z_lift;
out.position.z = view_z_depth(bound) * out.position.w;
```

**1. The fragment entry.** Reverse-Z: `less_equal` promises that the depth written is never nearer than the
position's:

```wgsl
@fragment @early_depth_test(less_equal)
fn fragment(in: LandVertexOutput) -> LandFragmentOutput { ... }
```

**1. The phases and the land's test** (render/assets/land.rs, render/statics/statics_draw.rs,
render/terrain/mesh_material.rs `specialize`):

```rust
// The land material: drawn after the opaque statics.
alpha_mode: AlphaMode::Mask(0.5),
// The statics' opaque material and the ground's: drawn first.
alpha_mode: AlphaMode::Opaque,
// LandMaterialExtension::specialize, for the land's own pipeline only (not the veil's blended copies):
depth_stencil.depth_compare = Some(CompareFunction::Greater);
```

**2. The shadow batches** (render/statics/statics_draw.rs, `sys_sync_static_sprite_shadow_entities`). The prototype
returned early unconditionally; an implementation tests the active preset (no client shadows, projected shadows off
or at zero strength) and despawns the existing shadow entities when it turns false:

```rust
if std::env::var_os("HP_NO_SHADOW_BATCH").is_some() {
    return;
}
```

**3. The art's vertex depth and the strict blended test** (art/main.wesl `vertex`, ArtSpriteMaterialExtension
`specialize`):

```wgsl
out.position.z = view_z_depth(out.logical_view_z) * out.position.w;
```

```rust
if !depth_stencil.depth_write_enabled.unwrap_or(true) {
    depth_stencil.depth_compare = Some(CompareFunction::Greater);
}
```

**4. The batch box** (render/statics/statics_draw.rs, on each batch entity spawned). The prototype's fixed box; an
implementation derives it from the chunk's z range, its tallest card and its longest shadow:

```rust
entity.remove::<NoFrustumCulling>().insert((
    NoAutoAabb,
    Aabb::from_min_max(
        Vec3::new(x0 - HP_CULL_PAD_TILES, HP_CULL_MIN_Y, z0 - HP_CULL_PAD_TILES),
        Vec3::new(x0 + span + HP_CULL_PAD_TILES, HP_CULL_MAX_Y, z0 + span + HP_CULL_PAD_TILES),
    ),
));
```

**6. Front to back** (`ArtBatchMeshes`, for the opaque batches only). The batch mesh's per-quad instance index,
reversed:

```rust
let reversed: Vec<[f32; 2]> = (0..count).flat_map(|local| [[(count - 1 - local) as f32, 0.0]; 4]).collect();
mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, reversed);
```

**7. The early discard** (land/main.wesl `fragment`, after the backdrop's return):

```wgsl
let tile = atlas_read_meta(cell.x, cell.y);
if (tile.texture_size == LAND_SOURCE_NODRAW) { discard; }
if ((tile.terrain_flags & TERRAIN_FLAG_PLAYER_CAVE) == 0u && f32(atlas_read_z(cell.x, cell.y)) > scene.land_max_z) {
  discard;
}
```

## Open questions

1. **The water foam (option 3).** Blended flat statics lying at the land's depth need `GreaterEqual`. Which fix?
   - their own batch and pipeline (one more pipeline, pixel-identical);
   - a one-step depth lift (no pipeline, a depth change to validate);
   - or keep option 3 out, and take 1 and 2 only.
   *Answered 2026-12-04:* the one-step lift, chosen by the user 2026-12-03 ([3. Built, held back](#3-built-held-back)).
   - It lifts the transparent pass's texels at tie level 0, the CPU's own recognition, by one float step, which
     under `Greater` equals `GreaterEqual` exactly.
   - The foam, shore and other water fixtures at zoom 1 are identical in every style, by day and at night. No other
     category needed it.
   - The ground art's foam keeps its pipeline's `GreaterEqual`.
2. **The far zooms (option 1).** Should the coarse land meshes compute the bound over their LOD span, or draw without
   the declaration? The first keeps one pipeline; the second needs the entry without the attribute, which is a
   variant. *Answered 2026-12-03:* neither. The coarse meshes keep the declaration with the near plane as their bound:
   one pipeline, and their land is shaded as before ([1. Implemented](#1-implemented)).
3. **Night and the perspective camera.** Neither was timed or compared here. Should the implementation's validation
   add them to the regression fixtures?
   - Answered for 2 and 4 (2026-12-03): the fixtures already have both. The light fixtures capture the night, and
     the perspective draw-order fixtures run at zoom 10, 20 and 50. 2 and 4 were compared on them,
     together with two new orthographic fixtures with chunk edges at the view's borders. Neither night nor the
     perspective camera was timed.
   - Answered for 1 (2026-12-03): yes, for the land's depth. 70a4a2a9 adds Britain's lit streets at zoom 1 and 20,
     the Minoc mountains at zoom 50, and the perspective camera over the Minoc cliffs and Britain.
4. **Option 3's exact ties.** Where two cards tie exactly, the strict transparent test drops each card's soft texels
   over the other's opaque ones. This affects EC foliage: up to 893 pixels a capture in KR-like
   ([3. Built, held back](#3-built-held-back)). Which way?
   - Accept it for the gain: in KR-like 0.5-2.5 ms of frame (3-14 %) at zoom 1, in Enhanced 0.1-0.4 ms (1-4 %)
     ([Timings as built](#timings-as-built)).
   - Keep dev's `GreaterEqual` in the transparent pass, with the vertex depth and the declaration. Its equivalent
     was identical on every capture it was compared on at zoom 1 to 10. But it gives up rejecting the card's own
     opaque texels, the option's main gain.
   - Change the depth lattice so that distinct cards never tie. This is a depth change, and it changes these pixels
     too.
   - *Answered 2026-12-06:* none of them; the user parked option 3 ([3. Built, held back](#3-built-held-back)).
   - *Since 2026-12-17* the second way is in ([3. The depth, implemented](#3-the-depth-implemented)); the strict test
     stays parked.
5. **Option 3's radar-dot pixels.** From zoom 10 on, putting the depth bound in the art's clip z changes 1 to 32
   single pixels per capture on the radar dots. It does so in either pass alone, though every
   fragment writes dev's depth. Neither HiZ, NGG culling, the land's declaration, the compiled code nor clipping
   explains it ([3. Built, held back](#3-built-held-back)). Is it worth finding before any bound in the art's
   clip z is merged? *Answered 2026-12-17:* the bound changed the last bit of the depth itself, and `fma` by name gives
   it back (kind 2, [above](#pixels-the-strict-test-changes)).
