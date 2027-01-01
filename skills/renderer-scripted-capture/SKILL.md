---
name: renderer-scripted-capture
description: Drive one launch of Dynamapper through a written plan (teleport, zoom, walk, free camera, style, time, settings, clicks) and keep pictures, sweeps, real-time recordings, status and what lies under given pixels; then make labelled lossless side-by-side clips, flipping pictures and shimmer figures. Use for a view or a movement the fixed regression fixtures do not cover, and for before/after clips the user should judge.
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
OUT=/home/claudio/rust-target/uodynamapper-scratch/YOUR-FOLDER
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
build is.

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

`side` lines recordings up on the moment the keys went down. If it prints two parts, make the box or the time smaller.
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
