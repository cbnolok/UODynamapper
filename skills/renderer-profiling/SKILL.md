---
name: renderer-profiling
description: Measure where the renderer's frame time goes on this machine: GPU- or CPU-bound, per render pass, per effect (probe trees), per CPU thread and function, hitches in a walk or at nightfall, shader registers and instructions; tell a real gain from noise; make lossless before/after clips for the user's visual review. Use before and after any renderer performance change.
---

# Renderer profiling

Every command runs from the repository root, with `python3 -I -B`. Each code block sets the shell variables it uses,
so it can be copied alone (shell variables do not survive between tool calls in most harnesses). Scratch goes under
`$HOME/rust-target/uodynamapper-scratch/`, never `/tmp` (a RAM disk).

The machine: a laptop with a Radeon 880M APU (RADV gfx1150, Mesa, ACO). CPU and GPU share the memory bandwidth, so GPU
load raises CPU time too. The targets and how they stand: [fps_and_cpu_targets.md](../../docs/agent_notes/fps_and_cpu_targets.md).

## Rules (learned the hard way)

- **Time only shipped-feature release builds.** Default features (glibc and the rest) time differently.
- **The binary and the tree must match.** Shaders and settings load at run time from `--tree`'s `dynamapper/assets`
  (the launch copies them). A binary run with another commit's shaders can draw wrongly, for example without statics,
  and its timings are garbage. `report` warns when a label's statics count (`status.art.emitted_instances`) differs
  from the baseline's.
- **Measure on AC power**, and note the platform profile: `cat /sys/class/power_supply/ACAD/online` must print `1`;
  `cat /sys/firmware/acpi/platform_profile` (normally `balanced`). On battery the same build is about a fifth slower.
- **Interleave and compare within one session.** `frame_profile.py ab` launches the variants in turn, round after round
  ([how to read it](#did-my-change-help-or-is-it-noise)). Never compare with figures from another day or another note.
- **Keep the machine quiet.** No compiling, no other GPU work while timing. Don't edit a tree's assets while a run
  uses it. Check before you start and wait on what runs, by PID ([Housekeeping](#housekeeping)).
- **Noise:** a difference is a result only when it is clearly larger than its error, which `report` prints beside it.
  Two single launches of one build already differ by up to 0.15-0.3 ms at zoom 1 and 2-4 ms at zoom 50.
- **Previews only through the harness:** KDE Desktop 4, isolated settings, the shared preview lock. The scripts below
  do this for you. Windows at most 1900 wide for 1080p-class tests (a request for 2/3 of the screen comes up
  maximized); fullscreen tests use `--window 2880x1692`.
- **Don't poll the control socket's `status` in a tight loop**: it used to stall far-zoom frames. The scripts read it
  twice a sample, and the length of every frame from `frame_times`, once a second.

## Build what you time

```sh
S="${UODYNAMAPPER_SCRATCH:-$HOME/rust-target/uodynamapper-scratch}/renderer-profiling"
mkdir -p "$S/bin"
cargo build --release -p dynamapper --no-default-features --features linux_wayland,linux_x11
BUILD_TARGET="$(cargo metadata --locked --no-deps --format-version 1 | python3 -c 'import json, sys; print(json.load(sys.stdin)["target_directory"])')"
cp "$BUILD_TARGET/release/dynamapper" "$S/bin/after"
```

Copy the binary under a name at once: the next build overwrites it.
For the "before" binary, build the old commit in its own worktree, which is also its tree:

```sh
S="${UODYNAMAPPER_SCRATCH:-$HOME/rust-target/uodynamapper-scratch}/renderer-profiling"
git worktree add --detach "$S/before" OLD_COMMIT
(cd "$S/before" && cargo build --release -p dynamapper --no-default-features --features linux_wayland,linux_x11)
BUILD_TARGET="$(cd "$S/before" && cargo metadata --locked --no-deps --format-version 1 | python3 -c 'import json, sys; print(json.load(sys.stdin)["target_directory"])')"
cp "$BUILD_TARGET/release/dynamapper" "$S/bin/before"
```

When a change touches only `dynamapper/assets` (shaders, presets), one binary with two trees is enough. Remove the
worktree when done: `git worktree remove "$S/before"`.

## The main tool: `frame_profile.py`

[`scripts/frame_profile.py`](scripts/frame_profile.py) `run` makes one launch per style and visits the scenes through
the control socket; `ab` does it for several variants in turn. Per scene it waits 3 s after the view is ready, then
samples (8 s by default) and logs one line. A launch takes about 15 s plus 11 s a scene and is stopped after 300 s.

```text
  classic   city-britain       on                     fps  465.6 ms   2.15 gpu   1.90 busy  97 cpu/f   2.84 cpu%  132 [1900.0, 1000.0] {'over_100ms': 0, 'over_33ms': 0, 'over_66ms': 0} | Render thread=1.52 dev-fog=1.11 Compute Task P=0.18 ...
```

The window size in brackets is the real one: check it, since a request the compositor maximizes comes up larger.

- `ms`/`fps`: wall clock over the app's frame counter.
- `gpu`: the sum of every render pass's GPU time (below).
- `busy`: amdgpu's `gpu_busy_percent`, mean over the sample.
- `cpu/f`: the process's CPU ms a frame, all threads (`/proc/PID/task/*/schedstat`); `cpu%`: the same in % of a core.
- `{...}`: frames over 33, 66 and 100 ms during the sample. Then the busiest threads, CPU ms a frame each (the main
  thread carries the binary's file name, here `dev-fog`).

Rows append to the JSON (labels: lowercase letters, digits, `-`, `_`, `.`). Never have two runs
with a label in common at the same time: the second rewrites the launch folders of the first, even while it waits for
the locks. Take one file per question: `report` keeps styles, scenes, cameras, windows, caps and walks apart, but not
launches with and without `--no-diag` or an `--env`.
Styles: `classic enhanced kr painterly` (default all four). Scenes (default `city-britain land-mountains
zoomout-britain`; all on map 1; `-night` is the same view at night):

| Scene | Where | Zoom |
|---|---|---|
| `city-britain`, `city-britain-night` | Britain, 1496,1628 | 1 |
| `land-mountains` | Minoc mountains, 2542,488 | 1 |
| `zoomout-britain`, `zoomout-britain-night` | Britain | 4.9 |
| `trammel-overview`, `trammel-overview-night` | 2550,2025 | 50 |
| `water-docks` (open sea, a shore and docks) | 1500,1750 | 1 |
| `dagger-isle-snow` | 4086,590 | 1 |
| `mobiles-planter` | Britain's planter with two mobiles | 1 |
| `open-field` | west of Yew, 2111,810: the walking field | 1 |

Other options: `--camera perspective`, `--window WxH`, `--cap FPS` (frame limiter on), `--no-diag` (render
diagnostics off), `--walk` (hold `KeyW` while sampling, then go back to the start; use `open-field`), `--nightfalls N`
([turn to night and back](#does-it-hitch-in-a-walk-or-at-nightfall)), `--perf DIR` ([run under
perf](#which-cpu-thread-system-or-function-costs-what)), `--toggle KEY=VALUE` (sample each scene again after a
control-socket `set`, then set it back), `--env K=V` (extra environment for the app), `--sample S`, `--no-bench` (don't
hold the shared timing marker: untimed launches only). Launch folders and app logs go under `$HP_SCRATCH`, by default
`$HOME/rust-target/uodynamapper-scratch/renderer-profiling/work/fp-LABEL/`; each row keeps its app log's path
in `log`.

## Is this frame GPU-bound or CPU-bound?

```sh
S="${UODYNAMAPPER_SCRATCH:-$HOME/rust-target/uodynamapper-scratch}/renderer-profiling"
python3 -I -B skills/renderer-profiling/scripts/frame_profile.py run "$S/bound.json" --label now \
  --binary "$S/bin/after" --style classic painterly --scene city-britain zoomout-britain
```

Read each line's `ms`, `gpu` and `busy`:

- `ms` close to `gpu` and `busy` about 95 % or more: **GPU-bound**. Only GPU savings shorten the frame.
- `ms` clearly longer than `gpu` and `busy` under about 95 %: **CPU-bound** (or waiting on the CPU). GPU savings show
  only in part; look at `cpu/f` and the threads ([CPU](#which-cpu-thread-system-or-function-costs-what)).
- At a frame cap (`--cap 60`) the question is the CPU a frame, not the frame time: use `--cap 60 --no-diag`.

## Which render pass costs what?

The same run. The per-pass GPU times come from timestamp queries (wgpu `TIMESTAMP_QUERY` and
`TIMESTAMP_QUERY_INSIDE_PASSES`, Bevy's `RenderDiagnosticsPlugin`, and our own `diagnostics.pass_span(...)` for
passes such as `fog_density`). With `log_render_breakdown` on (the scripts turn it on unless `--no-diag`), the app log
gets a `Render passes` line every dump: each pass, its GPU ms and pipeline statistics, one figure per view joined by
`+`. The script keeps each pass's median, first dump dropped. To see them:

```sh
S="${UODYNAMAPPER_SCRATCH:-$HOME/rust-target/uodynamapper-scratch}/renderer-profiling"
python3 -I -B skills/renderer-profiling/scripts/frame_profile.py report "$S/bound.json" --passes 12
```

How to read them:

- **Passes, not draws.** `main_opaque_pass_3d` is one render pass holding the opaque statics and then the land (an
  alpha-mask phase); Bevy times the pass, not its phases. Split them with probes ([next section](#which-effect-or-shader-feature-costs-what)).
- `main_transparent_pass_3d` is every blended draw: transparent static cards, KR-like and UOD-Painterly shadow cards,
  cave veils, mobiles.
- **Views share span names and are summed.** The world camera, the night light-buffer camera and the UI camera each
  run `upscaling`; at night both 3D cameras run the main passes.
- **Not timed:** render-target clears, buffer uploads and copies outside a pass, picking, the mobiles' compute.
- Render diagnostics cost a little themselves: use `--no-diag` for CPU figures at a cap.

The `gpu-profiling` cargo feature (wgpu-profiler) can also write a Chrome trace of the GPU passes
(`dynamapper/src/diagnostics/gpu_profiling.rs`); the pass line above is the usual tool.

## Which effect or shader feature costs what?

Time a **probe**: the same binary with a tree that differs in one thing. `probe-tree` makes a symlink farm of a tree's
`dynamapper/assets` and replaces only the files you change:

```sh
S="${UODYNAMAPPER_SCRATCH:-$HOME/rust-target/uodynamapper-scratch}/renderer-profiling"
python3 -I -B skills/renderer-profiling/scripts/frame_profile.py probe-tree "$S/trees/nogrunge" \
  --set settings/shaders/land.toml:painterly.afternoon.effects.enable_grunge=0
```

`--set FILE:SECTION.KEY=VALUE` edits one key (the scenes run in the afternoon preset unless they are night scenes; the
UOD-Painterly effect switches are in `[painterly.afternoon.effects]` of `dynamapper/assets/settings/shaders/land.toml`).
`--replace REL=FILE` swaps a whole file, such as an edited shader (`--replace shaders/world/land/main.wesl=/path/to/main.wesl`).
`--tree` picks the source tree (default this checkout). Then time the base and the probe in turn:

```sh
S="${UODYNAMAPPER_SCRATCH:-$HOME/rust-target/uodynamapper-scratch}/renderer-profiling"
python3 -I -B skills/renderer-profiling/scripts/frame_profile.py ab "$S/probe.json" --style painterly \
  --scene city-britain zoomout-britain \
  --variant base "$S/bin/after" . --variant nogrunge "$S/bin/after" "$S/trees/nogrunge"
python3 -I -B skills/renderer-profiling/scripts/frame_profile.py report "$S/probe.json"
```

A world setting the control socket can switch needs no tree: `--toggle enable_statics=false` or
`--toggle enable_static_lights=false` samples each scene again with it (the allowlist is in
[the control channel note](../../docs/agent_notes/renderer_control_channel.md#runtime-switches)); `report` shows it as
`LABEL[KEY=VALUE]`. Several toggles are sampled one at a time, not together.

- **A probe must change nothing but the thing under test.** Check it with captures of base and probe (untimed;
  `hp_identity.py` prints per scene the share of pixels off by more than 4 levels), or with the
  [harness's](../renderer-reference-validation/SKILL.md#regression-harness) `compare` and `--tree`:

  ```sh
  S="${UODYNAMAPPER_SCRATCH:-$HOME/rust-target/uodynamapper-scratch}/renderer-profiling"
  HP_SCRATCH="$S" python3 -I -B skills/renderer-profiling/scripts/hp_measure.py run "$S/id-base.json" --label id-base \
    --binary "$S/bin/after" --tree . --style painterly --scene city-britain land-mountains --capture --no-off --sample 1
  HP_SCRATCH="$S" python3 -I -B skills/renderer-profiling/scripts/hp_measure.py run "$S/id-nogrunge.json" --label id-nogrunge \
    --binary "$S/bin/after" --tree "$S/trees/nogrunge" --style painterly --scene city-britain land-mountains --capture --no-off --sample 1
  python3 -I -B skills/renderer-profiling/scripts/hp_identity.py "$S/id-base.json" "$S/id-nogrunge.json"
  ```

- **Probe savings are not additive.** Removing the land frees the early depth test for other work; removing the
  statics also removes their CPU work; a GPU saving in a CPU-bound frame does not shorten it.
- To split a pass by surface, [`cull_probes.py`](scripts/cull_probes.py) writes asset trees in which the land, the opaque
  statics, the transparent ones, the shadows or all the art is not drawn (`noland`, `noopaque`, `notransparent`,
  `noshadow`, `noart`). What earlier studies found with them is in
  [gpu_frame_profile.md](../../docs/agent_notes/gpu_frame_profile.md). To see where in the picture a branch is taken, rather than what it costs, use
  [shader-fault-isolation](../shader-fault-isolation/SKILL.md).

## Which CPU thread, system or function costs what?

1. **Per thread:** every `frame_profile.py` line lists the busiest threads in CPU ms a frame (`Render thread`, the
   main thread under the binary's name, `Compute Task Po...`, `background-N`). For figures at the cap:

   ```sh
   S="${UODYNAMAPPER_SCRATCH:-$HOME/rust-target/uodynamapper-scratch}/renderer-profiling"
   python3 -I -B skills/renderer-profiling/scripts/frame_profile.py run "$S/cap.json" --label now \
     --binary "$S/bin/after" --cap 60 --no-diag --scene city-britain
   ```

2. **Between two builds: instructions a frame.** The CPU ms of one binary differ by up to half between launches (3.1 and
   4.5 ms in KR-like at zoom 50), at the same clock and the same instructions: the threads wait more for memory in some
   launches, probably by the cores they run on. So compare CPU work by the instructions. Run the
   [`ab` below](#did-my-change-help-or-is-it-noise) with `--cap 60 --no-diag --perf "$S/perf" --perf-stat`: `report`
   then shows `M instructions a frame`, in millions, of the app's own code without the kernel's, and their paired
   difference. `counters` in the JSON also has the cycles. Samples under 3 s may have no counts: perf counts second by
   second.

3. **Per function: perf.** Build the `profiling` cargo profile (release with line tables, no LTO; `[profile.profiling]`
   in `Cargo.toml`) and run it with `--perf DIR`. A wrapper starts `perf record -e cpu-clock:u
   --user-callchains --call-graph dwarf` on its own PID, with counting off, and then becomes the app, whose window the
   preview helper knows by that PID. The script turns the counting on only while sampling.

   ```sh
   S="${UODYNAMAPPER_SCRATCH:-$HOME/rust-target/uodynamapper-scratch}/renderer-profiling"
   cargo build --profile profiling -p dynamapper --no-default-features --features linux_wayland,linux_x11
   BUILD_TARGET="$(cargo metadata --locked --no-deps --format-version 1 | python3 -c 'import json, sys; print(json.load(sys.stdin)["target_directory"])')"
   cp "$BUILD_TARGET/profiling/dynamapper" "$S/bin/prof"
   python3 -I -B skills/renderer-profiling/scripts/frame_profile.py run "$S/perf.json" --label prof \
     --binary "$S/bin/prof" --style classic --scene city-britain --cap 60 --no-diag --perf "$S/perf"
   perf report -i "$S/perf/prof-classic-ortho.data" --no-children --sort comm,sym --percent-limit 0.5 --stdio | head -80
   ```

   The data file is `DIR/LABEL-STYLE-CAMERA.data`, the camera cut to 5 letters; `ab` puts `-rROUND` before the dot.
   `--perf-event` changes the event. To see where one function's time goes:
   `perf script -i FILE.data -F tid,ip,sym > "$S/perf.txt"`, then
   `python3 -I -B skills/renderer-profiling/scripts/span_trace/perf_callees.py "$S/perf.txt" FUNCTION`.

4. **Per Bevy system: the span trace.** The `span_trace` cargo feature adds Bevy's per-system spans and
   `DYNAMAPPER_SPAN_TRACE=FILE` writes them; the scripts find long frames and spikes in a walk. Steps:
   [scripts/span_trace/README.md](scripts/span_trace/README.md). A finished study that used it:
   [bevy_pbr_overhead.md](../../docs/agent_notes/bevy_pbr_overhead.md#method). The `trace_tracy` feature feeds Tracy,
   which is not installed here.

## Does it hitch, in a walk or at nightfall?

A mean hides single long frames. So each sample also times every frame, and `report` shows `p95 frame ms`,
`p99 frame ms` and `longest frame ms`.

- **A walk:** `run` or `ab` with `--walk --no-diag --scene open-field`. Compare the p99 first: the longest is a single
  frame and varies more between launches. `frame_times` in the JSON also counts the frames over 33, 66 and 100 ms.
- **Nightfall:** `--nightfalls N` turns each scene N times to night and back after its sample. `report` has the longest
  frame in the 3 s after a turn, `to night` and `to day`, each the median over the turns; the log lists every turn.
  A turn there and back takes about 9 s, so take few scenes.
- **At a steady pace:** the log lists a sample's long frames, at least twice the median one, with the second each came
  at (`frame_times.hitches` in the JSON). An even gap between them means a timer; take `--sample 15` or more to see it.
  At zoom 50 every version has a frame every 5 s, the land textures' check: 60-70 ms until 2026-12-20, 26-33 ms since
  ([TODO.md](../../docs/TODO.md)). There it is also what `to night` and `to day` mostly show: read in the log the
  turns without it.
- **What a long frame spent its time on:** record the profiling build with `--perf` ([step 3](#which-cpu-thread-system-or-function-costs-what)).
  `perf_bursts.py` then names the app's functions that held the main thread longest at a stretch, how long and when:

  ```sh
  perf script -i FILE.data -F comm,tid,time,ip,sym --no-inline > "$S/perf.txt"
  python3 -I -B skills/renderer-profiling/scripts/span_trace/perf_bursts.py "$S/perf.txt"
  ```

  For every system of every long frame of a walk, take the [span trace](scripts/span_trace/README.md).
- A binary from before the control command `frame_times` has no percentiles, and the log says `no frame times from this
  binary`. Its nightfalls still work: they read `status.longest_frame_ms`.

## Did my shader edit cost registers?

Run this after every change to the land, art or ground shaders, before any timing. It takes seconds, needs no app and
no release build, and says whether the change costs waves:

```sh
python3 -I -B skills/renderer-profiling/scripts/shader_registers.py report --against dev
```

[`scripts/shader_registers.py`](scripts/shader_registers.py) composes the shaders as Bevy does, with
[`tools/uot-shader-probe`](../../tools/uot-shader-probe/src/main.rs), compiles them with the installed driver and prints
a row per style for the working tree and for the Git revision (or assets folder) it is compared with:

- `waves` is what matters: how many pixel groups a SIMD holds at once. One wave step was worth 0.2-0.3 ms of
  the land's frame at 1900x1000, two to three times that fullscreen.
- `demand` is the most values the shader keeps at once, `vgpr` the registers it gets for them: 56, 64, 72, 80, 96, 128,
  168 or 256, at 18, 16, 14, 12, 10, 8, 6 or 4 waves. `room` is how many more values fit before the next step, `cut` how
  many must go for more waves.
- A change inside the `room` is free of registers; one past it needs values freed elsewhere, or a timing that says it
  is worth a step.

Options: `--shader land,art,mobiles,ground` (default land), `--style kr,painterly`, and `--def` for a pipeline key no
shipped preset sets: `--def LAND_KEY_NORMAL_MAPS=1` (bump), `LAND_KEY_BLUR=1`, `LAND_KEY_SHARPENING=1`. Compile those
too when you touch what they share: it is also the quickest check that every variant still composes. Two checkouts that
measure at the same time each need an `--out` of their own.

To find what to free, keep the logs and look at the peak:

```sh
python3 -I -B skills/renderer-profiling/scripts/shader_registers.py report --style kr --keep   # prints the log's path
python3 -I -B skills/renderer-profiling/scripts/shader_registers.py peak LOG                   # what is live there
python3 -I -B skills/renderer-profiling/scripts/shader_registers.py uses LOG 18857             # trace one value (%18857)
```

In the `peak` list, look for values made long before the peak and used long after it, or only at the next turn of a
loop. What lowered the land's demand, and what did not, is in
[shader_compile_progress.md](../../docs/agent_notes/shader_compile_progress.md#the-land-pipelines-registers-again).

`report` shows the pixel shader only. To judge a change to a vertex shader, compare every stage in the logs of both
versions:

```sh
R="${UODYNAMAPPER_SCRATCH:-$HOME/rust-target/uodynamapper-scratch}/renderer-profiling/work/registers"
python3 -I -B skills/renderer-profiling/scripts/shader_registers.py report --shader art --against dev --keep
python3 -I -B skills/renderer-profiling/scripts/shader_registers.py stages "$R/art-dev.log" "$R/art-this.log"
```

In the rows of the vertex shader, read `inv.thr` first, the cycles a wave keeps the GPU busy, then `instr` and
`outputs`, the slots of the values it hands to the pixel shader. The cycles are the driver's estimate: time the change
too, at `trammel-overview`, where the art is almost all vertex work.

## How many registers and instructions does a shader take in the app?

For the pipelines the probe does not know, or to confirm its figures: an untimed launch with the driver's statistics on
and every cache off, so every pipeline compiles and reports:

```sh
S="${UODYNAMAPPER_SCRATCH:-$HOME/rust-target/uodynamapper-scratch}/renderer-profiling"
python3 -I -B skills/renderer-profiling/scripts/frame_profile.py run "$S/stats.json" --label stats \
  --binary "$S/bin/after" --style painterly --scene city-britain --sample 2 --no-bench \
  --env RADV_DEBUG=shaderstats,nocache --env MESA_SHADER_CACHE_DISABLE=1
python3 -I -B skills/renderer-profiling/scripts/shader_stats_table.py "$S/stats.json"
```

The table groups the reports by pipeline, names the scene that first compiled each and shows the big ones
(`--all` for every shader). Read `VGPRs`, `waves` (subgroups per SIMD: what the VGPRs leave room for; fewer VGPRs only
help when they cross a step to more waves), `instr` (static instruction count), spills and scratch. `shader_stats.py
--app-log LOG --output NEW.json --label L` dumps every stage of one app log as JSON (the log's path is in each row's
`log`).

- The biggest module is not necessarily the one you changed: identify a pipeline by a controlled shader change.
- Static counts explain a timing, they do not replace it, nor count the instructions run per pixel.
- A reused pipeline cache entry reports nothing: keep `nocache` and `MESA_SHADER_CACHE_DISABLE=1`.

## Did my change help, or is it noise?

```sh
S="${UODYNAMAPPER_SCRATCH:-$HOME/rust-target/uodynamapper-scratch}/renderer-profiling"
python3 -I -B skills/renderer-profiling/scripts/frame_profile.py ab "$S/ab.json" --style classic painterly \
  --variant before "$S/bin/before" "$S/before" --variant after "$S/bin/after" .
python3 -I -B skills/renderer-profiling/scripts/frame_profile.py report "$S/ab.json"
```

`ab` takes two or more `--variant LABEL BINARY TREE` and the other options of `run`. Each round (3, or `--rounds N`)
launches every style with every variant, and the order of the variants turns from round to round, so that a drift of the
machine favours none. Run it again on the same file to add rounds. A failed launch does not stop it: it names the failed
ones at the end and exits with 1, and `report` leaves out their pairs.

`report` prints, per style, scene and setup, the median over a label's launches (`n`) of the frame, the GPU sum, busy,
CPU a frame and the costliest passes, each with its delta against the baseline (the first label, or `--baseline`), and
in `launches max-min` the spread of the frame among a label's launches. Judge by `paired difference`: the mean over the
rounds of label minus baseline, +- the standard error of that mean (launches of `run` pair in their order). **It is a
result only when it is clearly larger than its error**, about four times with 3 rounds, three times with 5; two rounds
are too few to know the error. Otherwise run more rounds or call it noise. A GPU gain in a CPU-bound frame shows in
`GPU sum` and the pass, not in the frame.

`ab` cannot settle a GPU difference under about 0.3 ms on a machine that others use too: go on to
[`paired_timing.py`](#a-gpu-difference-too-small-for-ab).

After a renderer change, also check the pictures: the quick tier of the
[renderer-reference-validation](../renderer-reference-validation/SKILL.md#regression-harness) harness, all four
styles (Classic, Enhanced, KR-like, UOD-Painterly).

## A GPU difference too small for `ab`

[`scripts/paired_timing.py`](scripts/paired_timing.py) opens two builds at once and times them in turns of about two
seconds, in the order A B B A, B A A B. It stops one app (`SIGSTOP`) while the other is timed. A change of the clock, of
the heat or of what other sessions do then falls on both builds alike.

| Question | Tool |
|---|---|
| Does a shader, preset, package or pass cost a few hundredths or tenths of a ms of GPU time? | `paired_timing.py` |
| `ab` gave a GPU difference about as large as its error | `paired_timing.py` |
| Frame time, FPS, CPU, instructions, long frames, a walk, nightfall | `frame_profile.py ab` |
| More than two builds | `frame_profile.py ab`, or `paired_timing.py` once for each pair |

What it can tell apart, from five views and 4 to 5 rounds of
[the first study](../../docs/agent_notes/gpu_frame_profile.md#dyed-statics-that-keep-their-undyed-parts): over all views
about 0.03 ms in Classic and Enhanced and 0.08 ms in KR-like and UOD-Painterly; in a single view 0.02 to 0.1 ms in most,
in the worst 0.3.

**1. Plug in.** On battery the GPU is slower. The script reads the AC state before and after every view and stops
without keeping the view when it is off.

**2. Time the "before" build against itself.** This is the noise floor. Use the views, styles and options of the real
run, and the same number of rounds:

```sh
S="${UODYNAMAPPER_SCRATCH:-$HOME/rust-target/uodynamapper-scratch}/renderer-profiling"
python3 -I -B skills/renderer-profiling/scripts/paired_timing.py run "$S/floor.json" \
  --variant before "$S/bin/before" "$S/before" --variant again "$S/bin/before" "$S/before" \
  --view city:1496,1628,10:1,2.5,5 --view mountains:2542,488,-5:1
python3 -I -B skills/renderer-profiling/scripts/paired_timing.py report "$S/floor.json"
```

**3. Time "before" against "after".** Give "before" first, since the report is the second minus the first:

```sh
S="${UODYNAMAPPER_SCRATCH:-$HOME/rust-target/uodynamapper-scratch}/renderer-profiling"
python3 -I -B skills/renderer-profiling/scripts/paired_timing.py run "$S/pair.json" \
  --variant before "$S/bin/before" "$S/before" --variant after "$S/bin/after" . \
  --view city:1496,1628,10:1,2.5,5 --view mountains:2542,488,-5:1
python3 -I -B skills/renderer-profiling/scripts/paired_timing.py report "$S/pair.json"
```

- `--variant LABEL BINARY TREE [PACKAGES]`: the package folder is optional, for two builds that read different packages.
- `--view NAME:X,Y,Z:ZOOM,...` (repeatable): choose places that show what you changed. Give each place its own name:
  the report knows a view by its name and zoom. `--map N` sets the map of all of them (default 1).
- `--style` (default all four), `--art cc|ec` and `--land cc|ec|kr` (default the style's own sources), `--time`,
  `--camera`, `--window`.
- `--rounds N` (default 5): a round is one fresh launch of each build. `--cycles N` (default 2): the A B B A cycles a
  view gets in each round. For smaller intervals add rounds, not cycles: launches differ more than turns.
- **Time:** about 20 s a view and style, and 20 s more a pair of launches, which has room for about 12 of them. The four
  views above in four styles take about 6 minutes a round, half an hour for 5 rounds. Run it in the background: end the
  command with `> "$S/pair.log" 2>&1 & echo $!`, wait for that PID to end, with a time limit, and only then read the
  last line of the log. `every view has its N rounds` is success. `incomplete rounds: ...` or `on battery ...` is not,
  and with those the success line never comes.
- **Stop and go on:** every view is saved as soon as it is timed. Give the same command again and it times only what the
  file lacks. A higher `--rounds` adds rounds. A view that fails gets a `FAILED` line with the reason, and the others go
  on; its round is named at the end, with exit status 1: give the same command again. If the same view fails again,
  read the reason: a place without statics, for instance, never gets ready. Take that view out or choose another place.
- **Launch folders** go under `$HP_SCRATCH/work/pt-LABEL`, about 10 MB a launch, by default in the folder that all
  sessions share. Put `HP_SCRATCH="$S"` with a folder of your own in front of the command, and delete its `work` when
  you are done.
- **After a rebuild take a new file.** The script knows the builds by their labels only.
- **To interrupt it,** press Ctrl+C once, or `kill PID` with the script's PID. It wakes and closes both apps and
  releases the locks, in about 10 s. Never `kill -9`: a stopped app then stays until the preview helper closes it, up
  to 5 minutes after its launch.

**How to read the report.** One table per style:

```text
kr, art cc, land cc, afternoon orthographic 1900x1000: after minus before, GPU ms at 2300 MHz (the clock was 2425-2591)
view                rounds    before                all passes       main_opaque_pass_3d ...    all passes, unscaled
tents-z2.5               2     4.481          +0.127 +-0.439            +0.074 +-0.393 ...          +0.137 +-0.215
all views                2     3.728          +0.022 +-0.135            +0.007 +-0.187 ...          +0.037 +-0.066
```

- `before` is the first build's GPU time, all render passes together. The other columns are differences: the mean over
  the rounds and the half width of its 95 % interval. `*` marks an interval that does not hold 0.
- `all passes`, the costliest passes (`--passes N`, default 2) and `other passes` are scaled to one GPU clock
  (`--mhz`, default 2300). `all passes, unscaled` is as measured.
- `all views` counts only the rounds that have every view.
- **It is a result when `all views`, or every view that shows the change, has a `*`, and the difference is clearly
  larger than what the floor run shows in the same row.** One cell in twenty gets a `*` by chance, so a lone one in a
  single view or pass is not a result. Otherwise say "not distinguishable from zero" and give the interval.
- With one round there is no interval and the cell shows `+-  ?`. With 2 the intervals are too wide to judge by, as
  above. That only shows that the run works. Take 5.
- A `WARNING` on static instances means that a binary does not match its tree: the figures are worthless.

**Limits:**

- **Memory.** Two apps share the 4 GB card. With the desktop they took 3.0-3.2 GB of VRAM and 0.4-0.5 GB of GTT at
  1900x1000. Each view's line in the log has both figures. If VRAM comes near 4096 MiB or GTT is much larger, textures
  have spilled and the times are those of the spill: close other GPU programs, or take a smaller window. Fullscreen and
  zoom 50 have not been tried.
- **The clock scaling is an approximation** (ms x MHz / 2300). A pass that waits for memory does not follow the clock.
  When the scaled and the unscaled column disagree, trust neither.
- **Whole frames are not covered,** nor the CPU: one app is stopped half of the time. A GPU cost in a CPU-bound frame
  may not show in the frame at all. Ask `ab`.
- Only what the `Render passes` line times is counted ([what is not](#which-render-pass-costs-what)).

## Before/after clips for the user's visual review

The user judges a visual change from lossless clips, not from sheets of stills. Capture the same views with each
binary and its tree, then make the clips:

```sh
S="${UODYNAMAPPER_SCRATCH:-$HOME/rust-target/uodynamapper-scratch}/renderer-profiling"
python3 -I -B skills/renderer-profiling/scripts/capture_views.py before --binary "$S/bin/before" --tree "$S/before" --style painterly
python3 -I -B skills/renderer-profiling/scripts/capture_views.py after --binary "$S/bin/after" --style painterly
python3 -I -B skills/renderer-profiling/scripts/before_after_video.py "$S/views/before" "$S/views/after" \
  --out "$S/clips" --before-name 'BEFORE (fog per pixel)' --after-name 'AFTER (fog at half resolution)'
```

`capture_views.py` captures stable frames of three views (Britain, the mountains, the open field) at zooms 0.5, 1 and
2, and a 90-frame zoom sweep over the mountains from 4 to 0.6; `--view NAME:X,Y,Z:ZOOM,...` (repeatable),
`--sweep X,Y,Z:FROM:TO:FRAMES`, `--no-sweep`, `--time`, `--camera`, `--window` change them. `before_after_video.py`
writes `before-after.mp4` (each view alternating, then its centre enlarged 3x) and `zoom.mp4` (the sweeps side by
side), x264 qp0 in yuv444p, and prints per view how much changed. For a change that shows only in places,
`--centre-on-change` enlarges the place that changed the most instead of the centre. A file sent to the user must stay
under 30 MiB: the script splits a larger clip into parts (`--max-mib`).

## Housekeeping

The [shared-machine-runs skill](../shared-machine-runs/SKILL.md) has the locks, the waits and the clean-up:

- **Before timing**, `python3 -I -B skills/shared-machine-runs/scripts/shared_machine.py status` shows what else runs.
  Timed launches hold `BENCHMARK_RUNNING` and the harness's preview lock, and wait for each other's; compiles do not:
  wait for theirs by PID. To wait for your own background run, count its rows in the result JSON, not processes.
- **After previews**, `shared_machine.py leftovers --under YOUR-FOLDER --kill` stops the session daemons they leak.
- **When done**, remove the launch folders, about 10 MB for every launch of every round
  (`rm -r $HOME/rust-target/uodynamapper-scratch/renderer-profiling/work`), perf data, probe trees and
  worktrees (`git worktree remove`) for real, not to the Trash; keep the result JSONs a note quotes.

## Next step: Radeon GPU Profiler

The pass line times whole passes. For per-draw timings, wave occupancy and stalls, the next tool is an RGP capture:
RADV writes one with `--env MESA_VK_TRACE=rgp` (and `MESA_VK_TRACE_FRAME=N` or `MESA_VK_TRACE_TRIGGER=FILE` to choose the
frame), opened in AMD's Radeon GPU Profiler. Neither has been set up on this machine yet.

## Scripts

| Script | What |
|---|---|
| [`frame_profile.py`](scripts/frame_profile.py) | `run`, `ab`, `report`, `probe-tree`: everything above |
| [`test_frame_profile.py`](scripts/test_frame_profile.py) | its unit tests, without the app; after an edit run `python3 -I -B skills/renderer-profiling/scripts/test_frame_profile.py` |
| [`paired_timing.py`](scripts/paired_timing.py) | `run`, `report`: the GPU cost of a change to a few hundredths of a ms, two builds open at once |
| [`test_paired_timing.py`](scripts/test_paired_timing.py) | its unit tests, without the app; after an edit run `python3 -I -B skills/renderer-profiling/scripts/test_paired_timing.py` |
| [`capture_views.py`](scripts/capture_views.py) | stills and a zoom sweep of fixed views |
| [`before_after_video.py`](scripts/before_after_video.py) | lossless before/after mp4s, split under 30 MiB; `--centre-on-change` enlarges what changed the most |
| [`cull_probes.py`](scripts/cull_probes.py) | probe asset trees in which one surface is not drawn |
| [`shader_registers.py`](scripts/shader_registers.py) | registers, waves, the values live at the peak and every stage's statistics, without the app |
| [`shader_stats_table.py`](scripts/shader_stats_table.py) | RADV statistics of a run, by pipeline, as a table |
| [`shader_stats.py`](scripts/shader_stats.py) | RADV statistics of one app log, as JSON |
| [`gp_measure.py`](scripts/gp_measure.py) | the scenes, the pass-line parser and the launch `frame_profile.py` builds on; its own `run` is the older pass-only tool of [gpu_frame_profile.md](../../docs/agent_notes/gpu_frame_profile.md) |
| [`hp_measure.py`](scripts/hp_measure.py) | the base launch (diagnostics on, uncapped, vsync off, `BENCHMARK_RUNNING`); its own `run` captures frames (`--capture --no-off`, set `HP_SCRATCH`) for pixel identity, as in [hidden_pixel_work.md](../../docs/agent_notes/hidden_pixel_work.md) |
| [`hp_identity.py`](scripts/hp_identity.py) | pixel identity of `hp_measure.py --capture` results |
| [`span_trace/`](scripts/span_trace/README.md) | the span trace of a walk: long frames and spikes; from perf, a function's callees and the functions that made a frame long |

The renderer-reference-validation skill's
[`frame_benchmark.py`](../renderer-reference-validation/scripts/frame_benchmark.py) compares binaries on frame time
and busy alone; [`scripts/dev-helpers/renderer/benchmark.py`](../../scripts/dev-helpers/renderer/benchmark.py) and
`pass_timings.py` sample a preview you already run.
