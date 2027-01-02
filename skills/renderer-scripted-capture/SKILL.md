---
name: renderer-scripted-capture
description: Drive one launch of Dynamapper through a written plan (teleport, zoom, walk, free camera, style, time, settings, clicks, a scene folder) and keep pictures, sweeps, recordings (real time, or 120 fps and more in exact slow motion), status and what lies under given pixels; then make labelled lossless side-by-side clips, flipping pictures and shimmer figures. Use for a view or a movement the fixed regression fixtures do not cover, and for before/after clips the user should judge.
---

# Scripted captures of the renderer

You write **what to show** in a plan file. The script launches a build, takes the steps, checks every wait, and stops
the build. Run the same plan with the old and the new build, then compare the two result folders.

Run every command from the root of your checkout or worktree. The scripts take the preview lock themselves
([shared-machine-runs](../shared-machine-runs/SKILL.md)): don't wrap them in another lock.

## Is this the right tool?

| I want | Use |
|---|---|
| to know whether a change broke any known view | [visual_harness.py](../renderer-reference-validation/SKILL.md#regression-harness), not this |
| a view, a state or a sequence of my own | a plan with `capture` steps |
| to see a movement: walking, crawl, shimmer, a pop | a plan with `record` steps and `--virtual` |
| the same at 120 fps, every frame once | that, with `recording = { fps = 120, slow_motion = 8 }` ([slow motion](#120-fps-and-more-slow-motion)) |
| a slow zoom or camera move, frame by frame | a `sweep` step |
| to know which static or land cell is under a pixel | a `pick` step with `inspect = true` |
| a screenshot of another GUI (`uocf-editor-gui`, `udd-conv-gui` ...) | [kde-x11-preview](../kde-x11-preview/SKILL.md) |
| frame times | [renderer-profiling](../renderer-profiling/SKILL.md), not this |

## 1. Write the plan

```toml
start = [1496, 1628, 10, 1]     # x, y, z, map
style = "enhanced"              # classic, enhanced, kr, painterly
time = "afternoon"              # morning, afternoon, night, cave
steps = [
  { capture = "day" },
  { time = "night" },
  { capture = "night" },
  { zoom = 4.0 },
  { capture = "night-far" },
]
```

Keep it in your scratch folder, with a short path. All the keys and steps are in the script's help:

```sh
python3 -I -B skills/renderer-scripted-capture/scripts/scripted_capture.py --help
python3 -I -B skills/renderer-scripted-capture/scripts/scripted_capture.py PLAN.toml --check
```

`--check` reads the plan without launching. An error names the step: `step 2 (zoom): must be a number from ...`.

Choices that matter:

- **Place.** Coordinates with a known case come from `fixtures.toml` of renderer-reference-validation, or from
  [world-data-probe](../world-data-probe/SKILL.md), which finds statics by flag, name or height.
- **Walking.** Use the open field on map 1 at 2111,790, z 0: nothing blocks the player for 27 cells in any of the eight
  directions. To walk east start at 2084,790. Never walk in Britain around 1495,1697: a statue stops the player.
  For art moving under the camera, Minoc at 2453,417, z 15, walking west (`KeyA`): roofs, plank and stone walls, trees
  and cobbles, free for 22 cells, with nothing tall in front of the player.
- **Scene.** `scene = "DIR"` launches the build with `--scene DIR` (a folder of scene files: placed items, lights,
  multis), relative to the plan's folder.
- **Player.** It is hidden by default, and then moves 20 cells a second, which suits streaming tests. For a walk that
  looks like the game's, show it: `player = { body = 9 }` (the daemon) walks 2.5 cells a second. Hold `ShiftLeft`
  too to run.
- **Keys.** `KeyW` north (y - 1), `KeyS` south, `KeyA` west (x - 1), `KeyD` east; two at once for a diagonal.
- **Spells and other requested effects.** `{ effects = [ { spell = 18, target = { mobile = 0 } } ] }` plays them; with
  `hold_secs` they stand still at that age, for a `capture`. To record one from its start, give the `effects` to the
  `record` step. Add `effect_display = "particles"` (or `"both"`) to `[settings.world_rendering]`: else their frames
  show.
- **Water, fog and animated items** stand still, so two builds can be compared. To record torches, fountains and Classic
  waterfalls playing their frames, add `[settings.world_rendering]` with `animate_static_items = true` at the end of the
  plan.
- **All four styles.** A visual change must be looked at in each. Use one plan with `style` steps for stills, and one
  plan a style for recordings.

## 2. Run it with both builds

```sh
SC=skills/renderer-scripted-capture/scripts/scripted_capture.py
OUT="${UODYNAMAPPER_SCRATCH:-$HOME/rust-target/uodynamapper-scratch}/YOUR-FOLDER"
python3 -I -B $SC PLAN.toml before --binary OLD_DYNAMAPPER --tree OLD_CHECKOUT --out $OUT
python3 -I -B $SC PLAN.toml after  --binary NEW_DYNAMAPPER --tree NEW_CHECKOUT --out $OUT
```

`--tree` is the checkout whose shaders and settings the build runs with. A build run with another checkout's shaders
shows that checkout's shaders: give the one it was built from.

```text
  1/5 hold {"keys": ["KeyD"], "seconds": 2}  3.58 s
  2/5 teleport [2084, 790, 0, 1]  1.55 s
  3/5 capture "stand"  0.71 s
  4/5 record {"name": "walk", "seconds": 4, "keys": ["KeyD"]}  8.3 s
  5/5 record {"name": "still", "seconds": 1}  1.57 s
.../virt: 5 steps, 0 problems
```

`OUT/before` then holds a file per named step, `run.json` (the build's hash, the checkout's commit, every step and its
result) and `app.log`. The exit status is 0 when all went well, 1 when the pictures exist but something needs a look,
2 when a step failed.

| Message | Meaning and what to do |
|---|---|
| `waiting for the preview lock` | another agent shows a window; it ends by itself, let it wait |
| `PROBLEM: NAME: no two pictures in a row were equal` | something in the view moves; look at the picture, and don't compare it pixel by pixel |
| `PROBLEM: ... the picture held still` | the recording froze (about one in eight did) or the player hit something; record again, then move the start |
| `step N: the preview helper closes the window` | the plan takes over 280 s; split it, or add `--virtual` |
| `... exists: pass --replace` | the label has results; another label keeps both |
| `(the app is gone)` | the build crashed at that step; read `app.log` |
| `PROBLEM: N error lines in the app log` | read the line: `failed to process shader` means that a shader does not compile, and what it draws is missing from every picture |

## 3. Record movement

A recording needs `--virtual`: the build then runs in a private KWin with a virtual screen, on the real GPU. (On the
user's inactive desktops ffmpeg fails with `BadMatch`.) `--virtual` also works for plans without a recording.

```toml
start = [2084, 790, 0, 1]
player = { body = 9 }
steps = [
  { hold = { keys = ["KeyD"], seconds = 2 } },        # loads the way once, so the recording shows no loading
  { teleport = [2084, 790, 0, 1] },
  { record = { name = "walk", seconds = 4, keys = ["KeyD"] } },
]
```

The recording is lossless, 30 fps, and starts one second before the keys go down (`lead`). It is large, about 50 MB a
second at 1280 x 800: keep it short and delete it after the clip is made. Recordings show how motion looks, not how fast a
build is. `recording = { box = [left, top, width, height] }` grabs only that part of the window, and makes it smaller.

### 120 fps and more: slow motion

`recording = { fps = 120 }` grabs 120 times a second, but this shared machine does not draw 120 even frames a second:
with its frame limit at 120 the build averaged 114, with hitches of 58 ms, and one grab in fifteen of the walk repeated
the frame before it; with no frame limit the window changed at uneven times (177 different pictures in 600 grabs). For a clip
that holds every frame once, slow the build down:

```toml
recording = { fps = 120, slow_motion = 8, box = [160, 100, 960, 600] }
```

With `slow_motion = 8` the build draws 15 frames a second (its frame limit, fps / slow_motion) and the player walks and
runs 8 times slower, so each frame moves as far as a frame at 120 fps. `hold` and `record` take 8 times as long: a
`record` of 4 seconds with its second of lead grabs for 40 s. The grabs come at 120 a second, about 8 of each frame;
the script folds each run of equal grabs into one frame (two for a run of 16: a frame drawn twice the same, which a
camera snapped to whole pixels makes) and writes `name.mkv` at 120 fps. `name.json` then holds the proof:

| Key | Means | Good |
|---|---|---|
| `grabs`, `grab_fps`, `longest_grab_gap_ms` | what ffmpeg took | 120.0; gaps far under a frame of the build, 66 ms |
| `walk_runs` | the grabs each frame of the walk lasted, by length | all near 8 |
| `walk_frames`, `drawn_in_walk_span` | the clip's frames from the set-off to the release, against the least and most the build drew in a span as long (its `frame_times`) | equal, give or take one; else a `PROBLEM` line |
| `drawn_frame_ms` | the build's frames: mean, spread, longest | spread small against the mean: each frame moves as far as it lasts |

Only the walk slows. What runs on the clock (the player's limbs, which slow to a third at most, other mobiles, the
idle stance, requested effects, `animate_static_items`) plays up to 8 times fast in the clip: use slow motion for the
world moving under the camera, not for animation. Two builds' clips start on the same frame, but the camera can stand up
to a pixel apart later on, as each frame moves by its own length: compare them side by side, not pixel by pixel.
`slow_motion` is a whole 2 to 10 (the walker's speed goes down to 0.1), fps a multiple of it, and vsync stays off. A
960 x 600 box makes 75 to 110 MB a second of clip, and a launch with two such recordings takes about 4 minutes.

## 4. Make something the user can judge

The user judges visual changes from lossless clips or flipping pictures, under 30 MiB each, not from sheets of stills.

```sh
CL=skills/renderer-scripted-capture/scripts/clips.py
python3 -I -B $CL side $OUT/walk.mp4 --box 300,150,500,400 --start -0.5 --seconds 2 \
    "before"=$OUT/before/walk.mkv "after"=$OUT/after/walk.mkv
python3 -I -B $CL flip $OUT/roof.png --box 300,150,200,150 --scale 4 "before"=$OUT/before/day.png "after"=$OUT/after/day.png
python3 -I -B $CL stats --box 700,300,300,300 before=$OUT/before/walk.mkv after=$OUT/after/walk.mkv
```

| The difference is | Make |
|---|---|
| in motion: crawl, shimmer, pops, animation | `side` of two recordings |
| in a zoom or a camera move | `side --repeat 2` of two sweep folders |
| a few pixels, or a slight change of colour | `flip`, with a small `--box` and `--scale 3` or 4 |
| "does it shimmer more?" | `stats`, and a `side` clip for the user |

`side` lines recordings up on the moment the keys went down, and keeps their fps. If it prints two parts, make the box or
the time smaller: a 120 fps clip of two 440 x 240 panels and 2 s is about 23 MiB. When the plan's `recording` has a
`box`, the frames are that box, and the clip's `--box` counts from its corner.
`stats` prints:

```text
                         frames  grain (least-most)   crawl
walk                        119  12.90 (12.62-13.35)    5.48
still                        30  12.53 (12.53-12.53)    0.00
```

Grain is how rough the picture is from pixel to pixel; crawl is how much it changes between frames once the movement is
taken out. Compare only the same box, place and movement; pick a box without the player. The figures depend on the art, so
only before against after means something.

**Look at every picture and clip yourself before you send it** (extract a frame: `ffmpeg -ss 1.5 -i CLIP -frames:v 1 F.png`).
Tell the user what each view shows, where it is and what to look for.

## What is under a pixel?

```toml
start = [1496, 1628, 10, 1]
inspect = true
steps = [ { pick = { name = "centre", points = [[640, 400], [300, 300]] } } ]
```

`centre.json` gives, for each point, the land cell (`terrain.hit.logical`: x, y, z, map) and the inspector's text with the
static's graphic, if one is there. `inspect = true` also draws the inspector's panel over the picture, so take the
pictures that you compare with another plan.

## Mistakes to avoid

- Comparing pictures from two plans, window sizes or zooms. Same plan, two builds, nothing else.
- Sending a recording made with the wrong `--tree`: check `tree` and `binary` in both `run.json` files.
- Reading speed off a recording, or an absence of shimmer off a still.
- Adding `wait` steps to be safe. Each step already waits for the scene; use `wait` only to let an effect run.

When you finish, delete the recordings and run `shared_machine.py leftovers --under $OUT`. After editing the scripts, run
`python3 -I -B skills/renderer-scripted-capture/scripts/test_scripted_capture.py`. To drive a launch from your own script,
import `open_launch` and `Runner` of `scripted_capture.py`; `state_stress.py` of renderer-state-stress does.
