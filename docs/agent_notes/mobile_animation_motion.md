# Mobile animation motion: decisions and reasons

How the mobiles' short client animations are made to move and look well on a fast display: what was chosen, what was
rejected, and the measurements behind both. In force today: a crossfade between frames by default with RIFE in-betweens
as an option, walk cycles paced to the ground by measured strides, SPAN 2x upscaling off by default, CAS sharpening per
body, and one depth rule for the part of a body below its anchor.

The client animations are short (Classic animals 5 walk frames at 80 ms, Enhanced 6–12 at 9 fps), so on a 60–255 Hz
display each pose stays on screen for 5–28 frames. The user judged every visual choice from videos and stills.

**Evidence priority** for animation behaviour: visuals first, then the official Classic client for UOP bodies and
ClassicUO for MUL bodies, the Enhanced client last. A bigger animation package is acceptable only if the benefit is
clearly visible.

**Scripts** in [`mobile_animation_motion/`](mobile_animation_motion/). Three run from a clone:

- `stride_hand_compare.py`: measured strides against the hand counts of 2026-11-22. Its Classic dog walk (0.95), wolf walk
  (1.0) and horse gallop (2.4) were recounted since: `Strides.kdl` has 0.52, 0.7 and 2.25;
- `span_bc7_sheets.py`: error tables, sheets and crowd backlog of the BC7 profiles on SPAN 2x frames;
- `span_encode_table.py`: the patch-error table of the 1x encodes.

The other ten are the 2026-11-21 prototypes, kept as a record of the methods. Nine of them (`pace_compare`,
`rife_crisp_warp`, `rife_export`, `rife_gen`, `rife_leg_fixes`, `stride_measure`, `upscale_realesrgan`, `upscale_span`,
`upscale_span_export`) use external modules and study data under `~/rust-target/uodynamapper-scratch`.
Set `UODYNAMAPPER_SCRATCH` to point to a different copy of that directory.
`rife_warplayer.py` is the warp they share. All need PyTorch.

GPU figures are from a Radeon 880M (RADV) unless another device is named.

## Stopping

`world_rendering.mobile_stop` is half a step later (default) or at once. A walk keeps playing for half a step after the
last step, so tapping a direction does not snap to standing between steps. The user asked for both as a run-time switch
after comparing them.

## Between frames

| Method | Verdict | Why |
|---|---|---|
| No blend (hold) | rejected as default | pops between poses; "doesn't look so bad", but the fade is smoother |
| Crossfade over the whole gap | rejected | thin limbs look doubled (the "thin horse leg" was this, not the art) |
| **Crossfade over the middle 50 % of the gap** (`CROSSFADE_SPAN`) | **default** | user: "cleaner, with less halo"; poses stay solid longer |
| DIS / Farnebäck optical flow warp | rejected | limbs bend and smear: "extremely weird, movement extremely unnatural" |
| Block matching | rejected | no better than the fade in the measurement study |
| **RIFE v4.25** (Practical-RIFE, MIT) | **options ×2 / ×4** | single solid limbs at believable halfway positions; "convinces me very much" |

The crossfade runs in the art sprite shader, so it costs no CPU or upload at any refresh rate. It still runs between the
shorter RIFE frames.

### RIFE: generated at run time on the GPU, not stored

- Stored ×2 in-betweens would double the packages (Classic 0.9 → ~1.8 GB, Enhanced 2.7 → ~5.4 GB, RGBA8888) and ×4 would
  quadruple them. The [measurement on BC7 packages](#ahead-of-time-instead-of-at-run-time-measured-2026-11-22) gives the
  same verdict.
- It runs as wgpu compute shaders on Bevy's own device. Rejected: OpenCL (patchy, deprecated on macOS), ncnn and ONNX
  Runtime (separate devices and thread pools), burn/CubeCL (its own wgpu version).
- The 11.3 MB of fp16 weights change the output by at most 0.64/255 against fp32. The port matches PyTorch within
  0.00025 px of flow and 0.014/255 of colour on the shader cores.
- One in-between costs 1.4 ms (64²), 2.0 (128²), 4.8 (256²) and 17 ms (576×512) on the shader cores, about half what it
  was before naga's loop bounding was turned off
  ([wgsl_loop_bounding_blocks_unrolling.md](wgsl_loop_bounding_blocks_unrolling.md)); the [matrix
  units](#rife-on-the-matrix-units) take less.
- Expected visible change: at 30 fps ×2 adds about 1 blended frame per pose change, at 144 fps about 6–8.

### RIFE details

- **Nearest sampling at the final warp**, keeping RIFE's flow: bilinear made the in-betweens of small sprites softer
  than the real frames; nearest keeps dithering and pixel outlines crisp.
- **Classic alpha is snapped at 50 %**: Classic art has binary alpha, so a half-transparent pixel is always an artefact.
- **The grey backdrop (RGB over 0.5 grey) covers the whole canvas** the clip's frames share; only the padding up to a
  multiple of 64 stays black. With grey on each frame's own rectangle only, the flow near the feet changed and Classic
  body 9's walk measured 2.66 tiles instead of 2.79.
- **Known limit**: when a thin limb changes shape completely between frames (the Classic horse's foreleg, curled then
  extended), RIFE finds no correspondence and the leg turns thin and half transparent. A finer last scale, 2× input and
  taking each pixel whole from one frame do not fix it, and a whole-sprite ghost score does not single out the bad pairs
  (the failure is local). Generative in-betweening (ToonCrafter, FCVG, ARVFI) is too slow and inconsistent for this.

## Walk pace

No client matches the feet to the ground; Dynamapper does by default (`mobile_walk_pace = "match_the_ground"`), and
"client timing" stays as a setting. Classic's art suits its timing (a 5-frame animal cycle is one 0.4 s step), but the
large Enhanced creatures skate, and in-betweens make that more visible because the feet never plant.

What each client times a clip by:

| Client | Timing |
|---|---|
| ClassicUO, MUL bodies | a frame every 80 ms (`Mobile.ProcessAnimation`) |
| Classic 7.0.102.3, MUL bodies | one frame a mobile tick (over 75 ms), only while a step runs: 4 frames a walk step, 2 a run step for every body (`animinfo.mul`; missing or 0 entries read 4 and 2, `AnimInfo_Load` 0x0056a970; frame counter +0x1a0). A 10-frame cycle covers 2.5 tiles walking and 5 running |
| Classic 7.0.102.3, UOP bodies (`mobtypes.txt` flag 0x10000) | 1000 / fps of the action in `AnimationSequence.uop`, aliases resolved (`CMobile_SetUopAction` 0x005b6580) |
| Enhanced 4.0.102.3 | 1 / fps of the sequence for every body (`GetActionFps`); nothing on the way reads the movement |

Traces: [classic_frames.md](../client_research/ghidra-classic-frames/results/classic_frames.md#walk-pace) and
[uosa_animation.md](../client_research/ghidra-animation/results/uosa_animation.md). `mobile_anim_cc.uddp` stores the fps
on the UOP records; MUL records, and UOP bodies without an entry, keep 80 ms.

**The user's choice, from videos: the measured stride**, over the Enhanced clip timing and over borrowing the Classic
body's cycle. A cycle lasts stride_tiles × step_secs (√2 times that on a facing that steps along a screen diagonal),
clamped to a third to three times the clip's own speed. Half to twice was too tight: a Classic monster runs its walk at
the run's 0.2 s steps, 0.37 of its own cycle for the orc.

- **Unit**: side tiles, the 44 screen px of a step along the screen's horizontal. The art moves the feet as far on the
  screen in every facing, but a step along a screen diagonal (server directions 0, 2, 4, 6) covers 31.1 px. Reading a
  stride as "tiles per step" in every facing played a creature walking east √2 too fast.
- **Facings**: only the side facings (server directions 4, 5, 6) agree with each other, so the stride is the median of
  those that measured, at least two, even when they disagree. Rejecting a spread over 60 % of the median turned away
  clips the user had approved (Enhanced wyrm 46, stygian 826).
- **No stride**: a clip whose median is not positive or is under a quarter tile keeps the client timing: bodies without
  planted feet (gazers, slimes, wisps) and the smallest creatures.
- **Riders** never use a stride of their own: mount and rider share one cycle, paced by the mount. The data already aims
  for this: the riders' mounted walks and runs are 12 fps instead of 9 (709 bodies in the Enhanced package), and so is a
  mount's ridden run by an animation editor's remark (body 1409, not in the installed clients).
- **Empty placeholders**: a sequence's frame count can exceed the stored frames; the app drops the empty ones, so
  neither the in-betweens nor the strides see them.

**Where the strides live.** `metadata/strides.bin` in both animation packages
([UDDP_FORMATS.md](../dev_wiki/UDDP_FORMATS.md)), keyed by body and action, each with the XXH64 of the frames it was
measured on. The app checks that hash once a session per clip on the background pool, 5–30 ms of one worker, nearly all
of it reading the pages; until it matches, the clip keeps the client timing.

**Precedence when a package is packed**, per clip:

1. the stride carried from the package it replaces (or `--strides-from`), when the frames hash the same or come from the
   same client frames (`metadata/stride_sources.bin` keeps the hash of the client frames before filter, trim, scale and
   encode, so a change in `MobileFrameFilters.kdl` keeps the strides);
2. the shipped cache `MobileStrides.tsv`, keyed by the client frames' hash: 6817 rows (2026-11-25) from four client
   folders; 718 Classic and 1616 Enhanced rows say "measured, none fits";
3. measuring, for what neither gave.

With the cache, a fresh pack of a known client measures nothing: hashing the source frames takes 1.6–6.7 s (Classic) and
7–12 s (Enhanced), against 65–92 s and 129–182 s for measuring in full. `udd-cli tool strides` has the commands
(`measure changed|full`, `inspect`, `status`, `export`, `import`, `sources`, `cache-export`).

### Classic mounts gallop (2026-11-22)

A ridden Classic mount on the move plays its run (a gallop) and the rider its fast ride, on a mounted walk too: one
cycle in the clip's own 0.4 s on a mounted walk, half of it on a mounted run (`MobileCycle::LeadClipTimes`).

The reason is the ground speed. A mounted walk goes by at 5.0 tiles/s, and the horse's trot covers only about 1.05 tiles
a cycle, so it can keep up only by scurrying at 5 cycles a second. The gallop covers 2.0–2.8 tiles a cycle. Both clients
play the trot at 80 ms a frame, and its hooves slide at half the ground's speed. Enhanced mounts keep their measured
strides (ten-frame clips).

### Human walk and run (2026-11-22)

The user found the walking human's legs too fast for how far it moved. The first measurement, by RIFE's optical flow,
read most small and middle-sized bodies at 0.6–0.8 of their real stride (the Classic human's walk 0.78 tiles against 1.3
by hand). That is why the planted foot replaced it, and why the humans' strides are curated.

### Planted-foot measurement (2026-11-22)

`udd-cli tool strides measure` follows the planted foot from frame to frame on the CPU, deterministically
(`strides/planted_foot.rs` documents the method): in the lowest 15 % of the silhouette, each pixel's 5x5 patch is looked
for in the next frame within a mean RGBA difference of 20, and the backward shift most pixels vote for, at least 4, is
the pair's travel. 30 % of the pairs must find one.

| | Planted foot | RIFE flow (`--method flow`) |
|---|---:|---:|
| Mean distance from 23 hand counts, tiles | 0.13 (largest 0.38) | 0.50 |
| Within 0.1 tiles of the hand count | 12 of 23 | 2 of 23 |
| Both packages | 46 s Classic, 89 s Enhanced | about 40 minutes |
| Clips with a stride, Classic / Enhanced | 1339 of 1914 / 2649 of 4125 | 882 / 1627 |

- **The hand counts** were read off the frames on the south-west facing (straight left on the screen), by eye and pixel
  counting. They carry about ±0.1–0.2 tiles.
- **Reproduce**: `udd-cli tool strides measure full mobile_anim_cc.uddp mobile_anim_ec.uddp --report DIR`, then `python3
  stride_hand_compare.py DIR/*.tsv`. The script holds the hand counts. The band, tolerance, votes and reduction were
  tuned over 92 settings against them.
- **Where it fails**: five-frame Classic runs jump 20–40 px a frame and mostly find no planted foot, so they get no
  stride; wings reach into the ground band (daemons); paws of 2–3 px leave almost no votes; a flight has no planted foot
  at all.
- **West facing reads long** on some Classic walks (orc S 1.31, SW 1.49, W 2.12; lich 1.12, 1.46, 2.01). Around the
  cycle's wrap the lifted foot, toe down, matches the other foot's toe about 20 px behind it. The median of three
  facings absorbs it.
- **Two fixes for that were measured over every body and dropped**, because they moved good results more than they
  mended these:

| Extra condition on a match | Strides moved by 0.2 or more (Classic / Enhanced) | Lost | Mean distance from the hand counts |
|---|---:|---:|---|
| it holds back from the second frame within 1 px | 162 / 233 | 150 | 0.130 → 0.222 |
| the matched spot holds still in the second frame | 70 / 125 | 139 | 0.130 → 0.135 |

The flow method stays on the shader cores on every device, so its result does not depend on the GPU. It blends with
Practical-RIFE's bilinear warp, not the in-betweens' nearest one: the nearest warp moved Classic body 1's west walk from
1.919 to 1.935 tiles.

`udd-devtools-cli video-pace <video> --half N` measures a recording's cycles a second and the ground's scroll. It needs
enough colour in the silhouette: small creatures (wolf, dog) give no period, and it can lock on repeated frames.

#### Curated strides (2026-11-22)

`dynamapper/assets/runtime_specs/mobiles/Strides.kdl` owns the clips whose stride is counted by hand or left to the
client timing, each with its reason in the comment above it.

**When to add one**: the count differs from the tool by more than a tenth, or the tool has no foot to follow. Suspect a
clip with a planted foot in under half its pairs, a spread across facings or pairs over 0.5 of the median, only five
frames, or votes off the feet.

**How to count**: `udd-cli tool strides inspect PACKAGE --body B --action A --strip DIR` draws the frames side by side
with the ground band blue and the voting pixels red. Take the pairs whose red sits on one foot that touches the band in
both frames, on the south-west facing, and count them alone with `--facing F --pair P ...` (a pair is named by its first
frame, from 0). Check the result against the foot's x read off the strip.

| Clip | Pairs counted |
|---|---|
| Classic horses' gallop (1) | SW 0, 1 |
| Classic wolves' and dog's walk (0) | SW 1–4 |
| Enhanced daemons' run (24) | 4, 5 on every facing (S 6.54, SW 6.82, W 7.34) |
| Enhanced kirin's run (24, 30) | 1, 6 (S 6.30, SW 6.88, W 7.76) |
| Enhanced ostards' run (24) | SW 7, 8 (6.18), S 6, 7 (6.28), W 7, 8 (6.84) |
| Enhanced orc captain's run (24) | SW 0, 2, 3 (the stance pairs, 3–12 px; the others sweep the swinging leg, 22–33 px) |
| Classic horses' trot, cows' and bulls' walk (0) | by the leading hoof's contact x on SW: 9.25 and 9 px a frame |

About 70 common bodies were looked at in both packages. Left to the tool because its facings agree: the ridden ostards'
run and walk, the trolls' run, the bears' walk, the Classic cat's walk and the Enhanced horses' run. Left without a
stride, because no pair shows a clear planted foot: the five-frame Classic runs of the dog, cat and wolves, and the
Enhanced runs of the skeletons, wolves, dog, cat, cow and hind.

The Classic armed walk and run (1, 3) and war walk (15) have no stride records and the renderer does not play them.

## Upscaling when zoomed

- **Rejected: Real-ESRGAN's compact models** (realesr-animevideov3, realesr-general-x4v3, BSD-3) on the Enhanced and KR
  frames: painted look and a maze pattern on fine texture; bicubic looked better. Their real-world degradation and GAN
  training invents detail.
- **Chosen: 4xmssim_span** (CC-BY-4.0), one of the SPAN models trained on pixel loss, which look like a sharper bicubic
  without invented texture. The user: looks better, most of all on small animations, where bicubic blurs the little
  detail there is. Folded for inference it has 426k parameters, 0.86 MB as fp16, within 0.08/255 of the original.
- **2x is kept, not the network's 4x**: 4x frames would cost 16 times the atlas memory, tight on a 4 GB card. Alpha is
  upscaled bicubically, not through the network.
- For Classic's hard one-pixel art the pixel-art scalers (xBR, MMPX, see CREDITS.md) are what was made for the job. SPAN
  runs on Classic frames too in game, with the 2x alpha snapped at 0.5 so their edges stay hard.

### SPAN 2× in game (`mobile_upscale`, 2026-11-21)

`world_rendering.mobile_upscale` is `off` (default), `balanced` or `always`. Off by default: it costs GPU time and VRAM
the zoomed-out view never shows, and the user has not chosen the look for every style. The mechanism is documented in
`render/mobiles/upscales.rs`; the reasons are here.

- **From 1.5x magnification, down to 1.35x**, so a zoom around the threshold does not flap.
- **A body upscales whole or not at all**, so its sharpness does not jump between actions. With a rule per clip, a
  Classic dragon upscaled its walk but not its attack.
- **RIFE first**: in a RIFE mode the finished sequence is upscaled, not the clip. Upscaling a sequence still being made
  would be thrown away.
- **2x frames have atlas pages of their own** (16), so 1x frames are never evicted for them.
- **Jobs started stay alive for 10 s** after their sequence was last drawn. Without that, the walk of a mobile that
  stops and starts again often never reached 2x.
- **Cost** (2026-11-22, on the shader cores): the shared [2 ms budget](#the-compute-budget) holds, frame time is within
  noise of upscale off, and turning the upscales off frees 96 MiB with RGBA8 packages. A workspace takes about 1360
  bytes per canvas pixel: 5.6 MB at 64², 89 MB at 256².
- **Time to 2x**: 0.03–0.4 s for the Classic dog and human on a horse; 8.6–8.9 s for Enhanced 197, 198 and 826 standing.
  The budget is per frame, so slow frames make it longer.

### Modes, Upscale.kdl and tiles (2026-11-23)

The user's decisions: three modes; large bodies upscale in tiles without a larger workspace; and a `never` in
`Upscale.kdl` wins in Always too (2026-11-27), so a body the user wants at 1x stays at 1x in both modes.

- **Balanced** takes a body when every sequence it can show fits a canvas of 260x260 with its 2-pixel border. That
  leaves out 49 of 1030 Classic bodies (54 in a RIFE mode, whose in-betweens sit on the card of two frames) and 60 of
  1145 Enhanced ones (76), with the 2026-11-22 packages: the dragons, most wyrms and daemons, the wyvern, the giant
  beetle and the great UOP bodies.
- **Tiles**: a larger canvas is cut into 256x256 windows, each keeping only what lies 21 pixels inside its inner edges.
  21 is the network's reach, one per 3x3 convolution, so the tiles put together equal the whole canvas's upscale bit for
  bit (`tiles_stitch_into_the_whole_canvas`).
- **Parts**: a frame wider than 510 canvas pixels (BC7; 511 in RGBA8) does not fit an atlas page at 2x and is drawn as
  cards side by side. Classic 12, 49, 59, 105, 106, 180, 198, 826, 1531, 1532, 1545 and 1760 and Enhanced 12, 59, 197,
  198, 797 and 826 have such frames. Their standing, walking and running clips are narrower, so only unit tests cover
  parts.
- **Frame time while tiling**: unchanged in Classic (CPU-bound); in the GPU-bound Enhanced style Enhanced 197's upscale
  raised the median from 14.3 to 16.1 ms while it ran, the 2 ms budget.

## Ahead of time instead of at run time (measured 2026-11-22)

RIFE and SPAN stay at run time. Both fit the shared 2 ms budget with frame time within noise, and packing their frames
costs far more disk than it saves time. Estimated by `ahead_of_time_motion_costs` (ignored test in
`lib/udd-conv/src/animation/ahead_of_time_motion.rs`) from a stratified sample of clips, BC7 pages with Zstd 9:

| Option | Classic package | Enhanced package | Both | Conversion (both) |
|---|---:|---:|---:|---:|
| 1x | 0.87 GB | 1.94 GB | 2.8 GB | — |
| SPAN 2x (+ the 1x frames) | 4.4 GB | 9.3 GB | 13.7 GB | 2.5 h |
| RIFE ×2 | 1.6 GB | 3.8 GB | 5.5 GB | 2.1 h |
| RIFE ×4 | 2.7 GB | 7.2 GB | 9.9 GB | 4.9 h |
| SPAN 2x + RIFE ×2 | 8.2 GB | 18.4 GB | 26.6 GB | 7.0 h |
| SPAN 2x + RIFE ×4 | 14.2 GB | 34.3 GB | 48.5 GB | 14.5 h |

- VRAM barely changes: the frames take the same atlas pages either way.
- Packing also fixes the choice of in-between mode and of SPAN, and in-betweens in a package need a format field the
  clips lack (their frame timing).
- RIFE ×2 alone (+2.7 GB) is the only option of the size of one more package.

### Packed 2× frames, opt-in (2026-11-23)

The user's decision: the converter may make SPAN 2x frames ahead of time (`--prescale`, `--prescale-max-side`, `udd-cli
tool prescale-mobile-anims`, `MobilePrescale.kdl`), opt-in and with a warning. Format: [UDDP_FORMATS.md
§3.2](../dev_wiki/UDDP_FORMATS.md#32-packed-2x-frames).

**Not recommended.** The smallest bodies, which the size rule picks, already reach 2x at run time in a few hundredths of
a second, and their borders make their 2x frames the costliest per texel. The large bodies are where it would show: an
`always` entry for a few of them is the use that makes sense.

| Largest frame side | 2x pages | Package (from 826.3 MiB, Classic BC7, 2026-11-25) |
|---:|---:|---:|
| 48 px | 244 | +40.6 % |
| 64 px | 362 | +57.4 % |
| 96 px | 609 | +94.0 % |
| 128 px | 787 | +120.7 % |

The packed frames equal the run-time ones before the page encode, because the pass upscales on the clip's own workspace
canvas as the renderer does. On each frame's own canvas 4.3 % of the texels would differ.

## Faster networks: GPU kernels and CPU inference (measured 2026-11-22)

**Shipped: the matrix units** (`ConvUnits::Matrix`: wgpu's cooperative matrices with 16x16x16 fp16 products into f32
sums; AMD WMMA on RDNA 3, NVIDIA tensor cores). `ConvUnits::of` asks the adapter's properties, since wgpu enables the
feature for any shape; other devices keep the f32 shader-core kernels.

| SPAN, one canvas | Shader cores, ms | Matrix units, ms |
|---|---:|---:|
| 48x40 | 1.63 | 0.80 (2.0x) |
| 80x85 | 5.0 | 2.53 (2.0x) |
| 128² | 7.8–8.2 | 5.57 (1.4x) |
| 256² | 28.4–29.6 | 20.8 (1.4x) |

The error against PyTorch's fp32 is 0.20–0.29/255 on the matrix units and 0.0004/255 on the shader cores. The kernel is
bound by its loads and barriers, not by its products: 1240–1400 GMAC/s against 600–1000 on the shader cores. Tuning on
256² (`conv_matrix.wgsl` keeps the best):

| Variant | ms |
|---|---|
| 16 rows a step (kept); 32; 64; 96 | 20.8; 21.0–21.4; 23.4; 32.6 |
| 128 threads instead of 256; 512 | 20.6; 23–25 |
| rows padded by 4 halves (kept); not padded (bank conflicts) | 20.8; 38.9 |
| rows padded by 2 halves (misaligned loads) | 4x slower |
| row-major A and B | 85 |

**Rejected: fp16 or bf16 on the CPU.** PyTorch's bf16 is 1.1–1.8x faster than its fp32, but the error is far past the
0.64/255 tolerance: SPAN 2.4–3.0/255, RIFE up to 33/255 and 0.47 px of flow. fp16 operands with f32 sums are fine for
SPAN; fp16 sums were not tried.

**Rejected: a CPU worker.** With 10 cores the CPU (Ryzen AI 9 365) is 8–14 times slower than this iGPU, and the
background pool needs those cores to decode, unpack and build statics. On 4 threads it would add about 3 SPAN frames of
256² a second to the GPU's 8–16. Best CPU times (PyTorch, 10 threads): SPAN 256² 273 ms, RIFE 576×512 245 ms.

**Evaluated and not written**: Winograd F(2,3) (the matrix kernel is load-bound, and the transforms add loads and fp16
error); fusing RIFE's roughly 120 small dispatches (up to ~1 ms of the 1.4 ms at 64², which the budget already absorbs);
packed fp16 dot products for devices with fp16 but no matrix units (they need an error check of their own).

### RIFE on the matrix units

RIFE's block convolutions run there too (`shaders/rife/conv_matrix.wgsl`). Error against PyTorch: flow at most 0.017 px,
merged frame 1.1/255, mask logit 0.034. One in-between, both frames' encode included (2026-11-23):

| Frame | Shader cores, ms (2026-11-22) | Matrix units, ms | Three in-betweens of a pair, ms |
|---|---:|---:|---:|
| 64² | 1.41 | 1.03 | 2.93 |
| 128² | 2.01 | 1.41 | 3.92 |
| 256² | 4.82 | 3.16 | 8.6 |
| 576×512 | 17.49 | 11.5 | 30.3 |

Three parts stay in f32 on the shader cores on every device:

- **the Head** (the encoder of both frames): in fp16 the merged frame moved up to 2.35/255, past the 2/255 tolerance,
  and it ran no faster;
- **grids under 8 pixels**: 0.021 ms there against 0.028 on the matrix units;
- **the flow strides**, so a measured stride does not depend on the device.

Below 256² RIFE is bound by its dispatches, about 10 µs each. On large frames what is left is the pixel steps (warps,
input resampling, merge) and the Head. Two things cut them on 2026-11-23: a thread per resize corner in the downscaling
blocks, and split sums counted by threads rather than workgroups (`MATRIX_TARGET_WORKGROUPS`). Tried and dropped: frame
colour and features packed per pixel (the warps gain nothing and the Head's last convolution slows from 0.45 to 0.65
ms).

### The compute budget

RIFE and SPAN share one budget of 2 ms a frame (`MOBILE_COMPUTE_FRAME_BUDGET_MS`), RIFE first. One budget rather than
two, because what matters is the frame's total GPU time.

**2.5 ms was rejected** (2026-11-22). In the GPU-bound styles it raised the median frame time in every round, by
0.56–0.86 ms in Enhanced and 0.40–0.61 in KR-like, and the p99 by 0.7–1.2 ms. It bought about 10 % more 2x sets in two
minutes and a 2x wait of 0.75 s instead of 1.0. 2.25 ms costs about half as much. Classic is CPU-bound and keeps up at 2
ms already.

**A budget that follows the GPU's headroom was not shipped** (2026-11-23). It read the headroom as the gap between
frames, from two timestamps. A frame's submission most likely waits on the GPU's queue for the swapchain image the
compositor gives back, and that wait counts as busy: at 60 fps Classic used the GPU 43–49 % of the time and still showed
a gap of only 2 ms, and Enhanced, which renders in 14 ms, none. Signals for a later try:

- `drm-engine-gfx` in `/proc/self/fdinfo`: excludes those waits, but sums overlapping jobs, is Linux only and averages
  over frames;
- timestamps inside the frame's own passes: the GPU's real work, at the cost of a query per pass;
- both read time at the clock the governor chose, so the headroom looks smaller than it is.

A larger budget also costs CPU to record its dispatches, so it should want the frame limiter to have slept.

## Sharpening

The CPU FSR 1.1 EASU and RCAS are in `lib/support/uot-image-postprocess/src/upscaling/fsr.rs`; a WESL port of EASU, not
wired, is in [`proposals/fsr-upscaling/`](proposals/fsr-upscaling/). The land shader has its own unsharp mask
(`apply_sharpening`).

### Mobile sharpening (CAS, 2026-11-25)

The art sprite shader sharpens the mobiles' frames at run time (`art/mobile_sharpen.wesl`), so the 1x frames, the SPAN
2x frames and the RIFE in-betweens all take it. The style's `mobile_sharpening` (0 to 2, shipped at 1) multiplies the
body's strength.

- **CAS, not RCAS**: RCAS is the pass after an FSR upscale and limits its lobe to stop ringing on a resampled image.
  CAS's amplitude already sharpens soft detail more than hard edges, which is what pixel-art outlines want.
- **Not at pack time**: there is no 1x neural sharpener, and SPAN downscaled back returns about the input.
- **On the frame's own texels**, so the sharpening is a property of the art and does not shimmer as the view zooms.
- **Look**: no halo in any style. At strength 1 the first Enhanced frames grained, and their BC7 blocks came out.
- **Cost** at strength 1 on a daemon covering 10 % of a 1900x1000 window: Enhanced +0.06 ms of 13.2, KR-like +0.28 of
  16.0 (its taps go through the client filter), UOD-Painterly +0.21 of 26.6 (noise), Classic nothing. Off, the branch is
  not taken.

### Per-body strength and edge options (Sharpening.kdl, 2026-11-26)

One strength per style did not fit every body, so `runtime_specs/mobiles/Sharpening.kdl` gives each its own, by package,
size class and body. That file's header owns the shipped values, the properties and the user's reasons for them.

The edge options exist for the Enhanced frames' soft anti-aliased rim, which sharpened and zoomed turns into blocky
light and dark texels. The user's order from the clips: `outline` 1, far better than any other, then `contour` 0.8, then
0.4. `alpha_contrast` about 0.5 is the choice when only the rim bothers: it removes the half-transparent texels without
changing the silhouette and costs nothing measurable. `fringe_sharpening` 0 barely shows.

### The outline's cost and a baked outline (2026-11-26)

- **The cost was the four cross taps**, not the blend: each went through the whole frame read (rectangle test, the
  crossfade's second frame, the client bilinear in KR-like) for one alpha. `mobile_outline_cross_alpha` now reads alpha
  alone with `textureGather`, for the same pixels:

  | Outline 1 against off | Enhanced | KR-like | UOD-Painterly |
  |---|---|---|---|
  | Daemon, zoom 0.25 | +0.26 → +0.14 ms | +0.53 → +0.18 ms | +0.25 → +0.11 ms |
  | Crowd of 60 and the player, zoom 1 | +0.50 → +0.27 ms | +1.11 → +0.49 ms | +0.67 → +0.33 ms |

- **A baked outline was rejected.** Written into the Enhanced package by the packer, it cost +15.2 % on disk (+301 MB)
  and +26 % pack time. It loses the choice per body, the opacity and the colour at run time, comes before the sharpening
  and the in-betweens, needs a format flag to stop the renderer drawing its own, and looked patchier at 1x.

### The outline on upscaled frames (2026-11-27)

A 2x frame draws an art pixel as two texels, so the one-texel outline is half as wide on screen as at 1x.
`world_rendering.mobile_outline_width` chooses: `one_texel` (shipped) or `follows_upscale`, two texels on a 2x frame.

The wide line takes its taps at distances 1 and 2 along the four axes only: on a 2x-scaled silhouette that is exactly
the 1x line scaled by two, where a diagonal tap would round the corners differently. It costs Enhanced up to about +0.2
ms more on a crowd, and nothing measurable more in KR-like.

### Interior lines and contrast (2026-11-27, lines redone 2026-11-28)

`inner_lines` and `inner_contrast` draw the edges inside a body that Classic's pixel art draws and the Enhanced renders
lack. Both are off until the user has judged them. `Sharpening.kdl`'s header holds the tuned values, and
`art/mobile_inner_edges.wesl` documents the method.

What the first version taught (the user: "patchy and scrambles some colour"):

- An RGB colour step counts the skin's chroma texture as edges. The smoothed luma does not.
- Non-maximum suppression flips from side to side on ties. Placing the line on the foot of the dark side does not.
- Edges must be found on the raw texels and applied to the sharpened colour. Found on CAS's output, they gain 17 % more
  lined texels on the daemon, all specks.
- On a SPAN 2x frame the window must step two texels, or the lines come half as wide and dotted.
- Dither does not help: a Bayer threshold on the line's weight adds the very patchiness being fixed, and 15-bit colour
  with a Bayer dither over the whole body changes nothing visible on the Enhanced frames.

**Trap: the art shader's registers.** Any fetch beyond the 3x3 window through `mobile_offset_tap` (the client filter)
took the art pixel shader from 168 to 256 VGPRs and from six waves to four, which slowed every art draw, lines on or
off. Read further taps by the nearest texel (`mobile_inner_line_tap`).

**Cost when on**: +0.5 ms for a daemon at zoom 0.25 and +2.2 ms for a crowd of 32 at zoom 0.5, in Enhanced, for either
option. Off, nothing.

**Known defects**: short dashes on the daemon's skin and marks under the hooves' highlights; a stitch-like line at the
ogre's neck seam; dark blots on the humans and elves where a hand lies on the cloth, with the contrast even at 0.5. The
lines have not been looked at on humans, elves or gargoyles.

## Block-compressed frame atlas (2026-11-21)

The frame atlas takes the pixel format of the animation package it shows, and stored BC7 blocks are copied into it
without a decode (`render/mobiles/frame_atlas.rs`).

- **One atlas per format, not per source**: both packages usually have the same format, and an atlas per source would
  double the atlases of that common case for nothing. Two packages of different formats make two (RGBA8 32 MiB, BC7 8
  MiB).
- **BC7 rectangles** start on multiples of 4, are padded to whole blocks and lie a block apart.
- **Copies**: a multi-row block copy needs 256-byte rows, so blocks are copied a block row at a time. A copy within one
  texture layer is not allowed, so a pair's first frame goes through a 1 MiB bounce buffer.
- **In-betweens and upscales of a BC7 clip** are encoded on the GPU inside the 2 ms budget, UltraFast by default. The
  work holds 6 MiB more in the render world.
- **BC1 was rejected**, for Classic too (the user): its colour noise on dithered art shows at 4x.

Why UltraFast, from `evaluate_block_formats` (ignored test in `uot-gpu-compute`), GPU ms a frame encoded alone, error on
colour × alpha:

| Frames | Format | GPU ms | RGB PSNR (α>0) | Shown PSNR / max |
|---|---|---:|---:|---:|
| Classic (~3k px) | BC1 with punch-through alpha | 0.007 | 30.0 | 33.8 / 52 |
| Classic | BC7 UltraFast | 0.27 | 37.4 | 41.3 / 24 |
| Classic | BC7 Fast / Slow | 1.9 / 12.4 | 37.9 / 38.1 | 41.8 / 20 |
| Enhanced (~43k px) | BC7 UltraFast | 0.28 | 33.9 | 38.6 / 80 |
| Enhanced | BC7 Fast / Slow | 2.0 / 13.4 | 35.8 / 36.1 | 40.3 / 40.5, max 91 |

An in-between takes 0.27 ms at 64² and at 128² and 0.53 at 256² (UltraFast): the time of small frames is latency, not
size.

BC7 itself leaks a little alpha onto transparent texels of the Enhanced frames (up to 32 with UltraFast, 40 with Fast);
the CPU encoder does the same.

The encoder is uot-gpu-compute's own copy of the [block_compression](https://github.com/hasenbanck/block_compression)
kernels (MIT, a WGSL port of Intel's ISPC ones), one pipeline per format and profile, because the crate compiled all its
pipelines: 38.6 s cold in the app against 6.6 s for BC7 UltraFast alone. The crate is still the tests' reference.

### BC7 profiles on SPAN 2x frames (measured 2026-11-27)

Whether the 2x frames deserve a slower profile than UltraFast. Harness: `evaluate_span_frame_profiles` (ignored test,
`block_encode/tests/span_frames.rs`), then [`span_bc7_sheets.py`](mobile_animation_motion/span_bc7_sheets.py).

| Frames | Profile | GPU ms a frame | RGB PSNR (α>0) | Shown over the ground | Alpha max |
|---|---|---:|---:|---:|---:|
| Enhanced human 400 (8k px) | UltraFast | 0.21 | 32.1 | 37.2 | 41 |
| | VeryFast | 1.02 | 32.8 | 37.4 | 67 |
| | Fast / Slow | 1.51 / 8.0 | 32.9 / 33.0 | 37.4 | 67 |
| Enhanced daemon 9 (113k px) | UltraFast | 0.34 | 29.4 | 38.5 | 47 |
| | VeryFast | 2.05 | 32.7 | 40.8 | 96 |
| | Fast / Slow | 3.0 / 15.9 | 32.8 / 33.0 | 40.9 | 96–104 |
| Enhanced dragon 12 (147k px) | UltraFast | 0.35 | 30.5 | 38.9 | 49 |
| | VeryFast | 2.05 | 33.5 | 40.6 | 119 |
| | Fast / Slow | 3.1 / 16.1 | 33.6 / 33.8 | 40.8 | 119 |
| Classic horse 200 (30k px) | UltraFast | 0.19 | 40.3 | 44.7 | 1 |
| | VeryFast / Fast / Slow | 1.05 / 1.57 / 8.1 | 40.7 / 40.9 / 41.0 | 43.8–44.1 | 4 |

- VeryFast is where the gain is: 1.7–2.3 dB of the shown image on the large Enhanced bodies. Fast and Slow add at most
  0.25 dB.
- On the Classic horse the slower profiles lose up to 0.8 dB over the ground, because they turn opaque texels to alpha
  251. On the Classic daemon 9 they gain 1.2–1.7 dB (42.1 → 43.3–43.8).
- The difference is block-sized colour shifts along the silhouette and on thin bright details (claws, horns). At a 2x
  view the sheets show nothing a viewer would pick out.
- VeryFast compiles in 14.5 s cold against 5.7 s, and drains a crowd's backlog 9–10 % slower for large bodies, 27–34 %
  for humans.

### Choosing the profile (2026-11-28)

The user asked for VeryFast as a choice: `world_rendering.mobile_bc7_quality`, `ultra_fast` by default, for the upscales
and the in-betweens alike. It is worth it on large Enhanced bodies at a 2x view or closer; elsewhere UltraFast is as
good to the eye and a crowd's frames come sooner.

- The scheduler's estimates (`MobileBc7Quality::encode_ms`) bound the measured fits from above: 0.19 ms + 1.2 per
  megapixel for UltraFast, 0.87 + 9.1 for VeryFast.
- The frame time does not change, because the budget caps the encode's share of a frame. The cost is the backlog.
- Frames already in the atlas keep their blocks after a switch. A flush would drop every upscale and in-between and
  requeue a crowd's whole backlog, for a difference only a 4x view shows.

### Pale patches on the hooves at SPAN 2x (2026-11-28)

The user saw pale patches with straight edges at the bottom of the Enhanced daemon's hooves on SPAN 2x frames. The cause
is the packed 1x frame. A BC7 block across the change from orange to grey gets one colour line and comes out washed; at
1x the art's mottle hides it, and SPAN smooths the mottle away but keeps the block's edge. The sampling, the atlas and
the run-time encode add almost nothing (UltraFast moves the patch error by 0.02).

**Outcome**: the mobile animation packers encode at Fast (`MOBILE_ANIM_BC7_QUALITY`) with the lossless level. Every
other packer keeps UltraFast.

Patch error: the colour error against SPAN of the client's own frame, low-passed over 9x9 texels, after SPAN and the
run-time UltraFast encode. Harness: `evaluate_source_frame_encodes` (ignored test,
`block_encode/tests/source_encodes.rs`), then [`span_encode_table.py`](mobile_animation_motion/span_encode_table.py).

| 1x frame | Daemon stand | Daemon walk | Dragon | Ettin | Ogre |
|---|---:|---:|---:|---:|---:|
| packed by the packers of that day (UltraFast, `minimal`) | 1.87 | 1.88 | 3.68 | 1.68 | 1.78 |
| CPU AnalyticalWide | 1.48 | 1.46 | 3.07 | 1.41 | 1.32 |
| GPU UltraFast | 1.29 | 1.29 | 2.41 | 1.39 | 1.18 |
| GPU VeryFast | 1.07 | 1.03 | 1.54 | 1.37 | 0.94 |
| GPU Fast | 0.94 | 0.88 | 1.34 | 1.06 | 0.72 |
| GPU Slow | 0.93 | 0.88 | 1.27 | 1.02 | 0.72 |
| client (lossless) | 0.45 | 0.49 | 0.79 | 0.37 | 0.37 |

- **Share**: about two thirds of the packed error came from the encoder and one third from the lossy level `minimal`
  ([bc7_anim_supercompression.md](bc7_anim_supercompression.md)).
- **After the repack** the daemon's and the ogre's error more than halves and the ettin's loses a third. The dragon's
  loses a fifth, because its frames also carry the `median` filter of `MobileFrameFilters.kdl`. The hoof bottoms of one
  walk frame stay at about 2.1 with every encode. The Enhanced package is 2144.94 MiB, against 1753.0 before.
- **Nothing at run time brings it back**, because the stored frame has lost the hue. Deblocking the 1x frame before SPAN
  raised the plain error from 5.31 to 5.7–6.9; deblocking the 2x frame evened the edges and left the patch washed.

### The pale fringe at SPAN 2x, fixed (2026-11-28)

Two sources, both handled in `shaders/upscale/pixel.wgsl` without a repack:

- **Leaked alpha.** BC7 leaks alpha of 1 to 28, mostly 4 and 8, onto texels the client leaves transparent, which SPAN
  grows into faint pale rectangles. A texel under 6 steps of alpha (`LEAKED_ALPHA_STEPS`) now counts as transparent. The
  Enhanced client's least partial alpha is 15 (its coverage is 255·f >> 4). The cut drops 75–86 % of the leaked texels,
  and 13–50 % of the client's own at alpha 15, which the pack had already brought down to 4 or 8.
- **The matte removal.** Dividing the network's colour by alpha turns its small errors near-white where alpha is low.
  Each partly covered sample is kept no brighter, channel by channel, than the brightest texel with alpha about it.

On the daemon's stand the pale rim texels go from 3672 to 178. Rejected: a clamp from both sides (it also removes the
dark rim the network draws: 1109 → 802 texels on the daemon), a ceiling on the luma alone (1840 texels left over the
ceiling against 186), and a ceiling over the covered texels only (leaves half the fringe). The pass costs under 0.5 % of
an upscale.

### A risk-guided refinement on a Fast base (2026-11-28)

The user asked for more search only on the blocks likely to come out washed. **Not adopted**: encoding the flagged
blocks again at Slow costs 2.4 to 6 times Fast's GPU time per page and takes at most 0.04 (4 %) off Fast's patch error,
which the run-time encode's noise then hides. Blocks were flagged by how far their colours lie off one line, by the base
encode's error, by either, or all of them.

| 32 pages of the Enhanced package | s a page | Size | RGB PSNR |
|---|---:|---:|---:|
| UltraFast | 0.006 | 28.29 MiB | 32.37 dB |
| VeryFast | 0.031 | 30.05 MiB | 33.54 dB |
| Fast | 0.050 | 32.46 MiB | 34.05 dB |
| Slow | 0.246 | 32.87 MiB | 34.19 dB |
| Fast, Slow on the 23.7 % flagged before the encode | 0.120 | 32.60 MiB | 34.17 dB |
| Fast, Slow on every block | 0.300 | 32.81 MiB | 34.19 dB |

Two variants did no better: a VeryFast base saves bytes but stays above Fast's error unless every block is refined, and
refining the CPU encoder's flagged blocks took 8.5 times the time for +0.45 dB. Reopen only with a better way to tell
which blocks a viewer sees.

## Ground, collision and draw order of a walking body (2026-11-22)

The code comments give the rules: `layer_screen_offset_px` (the Enhanced layer offsets point up), `mobile_depth_cell` (a
sliding body is ordered from the nearer cell of its step), `body_step` and `slide_towards`.

**Not proven**: that the Enhanced layer offsets point up was measured on two cases, not traced in the client's draw. The
stygian dragon 826's flying walk (+125) otherwise runs 200–300 px underground, and every Enhanced body stood 30 px above
the Classic one on the same cell.

### One ground rule below the anchor, and the roof over a tall body (2026-11-26)

A mobile's card has one depth, so without a rule of its own the part of a body below the anchor is covered by the land
of the rows in front, and a dragon's head shows through the roof over it. `render/mobiles/ground.rs`,
`art/mobile_ground.wesl`, `art/depth.wesl` (`mobile_fragment_view_z`) and `render/mobiles/ceiling.rs` document the rule:
each pixel below the anchor takes the depth of the ground its line of sight meets, as drawn there; each pixel over the
ceiling takes the ceiling's, just under it.

Why not something simpler:

| Tried | Why it failed |
|---|---|
| Strips or slices of whole rows, as the clients draw (4 Enhanced strips cut 8 px over the anchor, one Classic slice at it) | either the land of the next row covers a low tail, or a static of those rows draws behind the body |
| A plane at the mobile's own z | land rising 1 or 2 z in the next row, or a carpet's edge, covers a sliver of a hoof along each cell edge |
| A plane 2 z over the base | on flat ground every hit moves a cell nearer along the edges, so a post or trunk on the cell behind draws under the hoof |

**The clients' own slices**: ClassicUO (`MobileView.DrawInternal`) draws a frame down to the anchor at the mobile's
depth + 1 and the rest two rows nearer; the Enhanced client draws 4 strips
([uosa_animation.md](../client_research/ghidra-animation/results/uosa_animation.md#drawing-a-mobile-the-card-and-its-ground-strips)).
ClassicUO draws the lower slice over a post in front; that is a client artefact and is not reproduced.

**Statics standing on the ground cover the body** however deep they stand: 820 item tiles of the 7.0.20 tiledata are
Background with height (posts, trees), a z under a mobile's priority, and a tower's top can rise out of a pit in front.

**Places to test** (map 1 unless named):

| Case | Where |
|---|---|
| A post in front of a hoof (0x1296) | Britain, daemon at 1458,1622, post at 1459,1622 |
| Tree trunks in front of a claw and a hoof | Yew, 2067,762 and 2072,761 |
| Land rising 1–2 z in front | the mine at 2578,478 |
| Carpets over boards | the upper floor at 1412,1601 |
| A Classic tail flat on the ground (ophidian 86) | the field west of Yew, 2093,790 |
| A ridden Enhanced horse's front hooves, which reach past its own cell as it walks | any flat ground, walking east |
| A tower top out of a pit, in front of a dragon's claws | Ter Mur, dragon 826 at 1003,3838 (fixture `mobiles-ter-mur-dragon-claws-behind-sunk-toppe`) |
| A tall body under a roof | dragon 12 or daemon 9 in a house, the player outside |

**Limits kept**: a tree or a wall behind the house, between the ceiling's hit and the mobile's row, can cover a head
where no roof tile is drawn. With the Enhanced statics a floor is taken 0.042 cells past its diamond, as far as its art
reaches, so a floor not drawn on a camera quad gives up that much of a post's foot.

Test mobiles come from the control channel (`spawn_mobile`,
[renderer_control_channel.md](renderer_control_channel.md#test-mobiles)), because the visual harness hides the player.
