---
name: renderer-state-stress
description: Check that Dynamapper leaves nothing behind after map switches, teleports that overtake the loading, and idle eviction - memory, longest frame, and pictures equal to a fresh launch. Use after changes to streaming, caches, eviction, atlases, teleport or per-map resources, or for a bug that shows only after a while, after a teleport or on the second visit.
---

# Stress the renderer's state

A picture must depend on **where you are**, never on what the session did before. This skill drives a long session and
compares its pictures with those of a fresh launch at the same place. A difference is a bug in the state: a page not
rebuilt, a late result of the old map, an eviction that dropped something in use.

Run the commands from the root of your checkout. The script shows no window, takes the preview lock and waits for other
agents by itself ([shared-machine-runs](../shared-machine-runs/SKILL.md)).

## Which test?

| I changed, or the bug is | Run | Time |
|---|---|---|
| map switching, per-map buffers, atlases, caches; "wrong after a teleport"; memory grows | `tour` | 6 min |
| background loading, chunk builds, page requests; "sometimes wrong after two quick teleports" | `race`, then `race --case small-map` | 4 min each |
| eviction, caches with a timeout; "wrong after a minute"; "hitch while standing still" | `idle` | 4 min |
| the placed objects, scene files, what plays or draws them; "still there after the scene was unloaded" | `scene`, with a scene of yours | 3 min |
| I don't know | the first three, in this order | 18 min |

For another question use another tool: walking hitches, [renderer-profiling](../renderer-profiling/SKILL.md); a
movement to look at, [renderer-scripted-capture](../renderer-scripted-capture/SKILL.md); a picture that is wrong in a
fresh launch too, [shader-fault-isolation](../shader-fault-isolation/SKILL.md).

## Run it

```sh
SS=skills/renderer-state-stress/scripts/state_stress.py
OUT="${UODYNAMAPPER_SCRATCH:-$HOME/rust-target/uodynamapper-scratch}/YOUR-FOLDER"
python3 -I -B $SS tour after --binary NEW_DYNAMAPPER --tree NEW_CHECKOUT --out $OUT
```

`--tree` is the checkout the build was made from. `--style` picks one style (default `enhanced`): use the one the bug
shows in; for a change to shared code run `tour` in `classic`, `enhanced`, `kr` and `painterly`. `--time night` also tests the
lights. `stops` lists the places; a place of your own is `x,y,z,map`.

Exit status: 0 nothing found, 1 lines marked `FOUND`, 2 the run failed. The pictures and `result.json` are in `OUT/LABEL`.

## Read the output

### tour

```text
round stop                  ready s  longest frame ms  memory, MiB
    1 minoc-mine              start                    anonymous   569  file   219  vram   517  gtt    70
    1 minoc-mine-felucca        0.5              25.6  anonymous   574  file   220  vram   517  gtt    70
    ...
    3 britain                   0.5              25.6  anonymous   617  file   247  vram   667  gtt   102
grew from round 2 to the last, the mean over the stops, MiB: anonymous   -23  file     0  vram     0  gtt     8
luna-toured against luna-fresh: equal, 0 pixels differ by more than 4 levels, the most by 0
```

- **Pictures** are the main result. `DIFFERENT` is always a bug, however few the pixels.
- **Memory**: `anonymous` is what the app allocated, `file` the mapped packages (harmless), `vram` and `gtt` the GPU's.
  Round 1 fills caches, so only the growth from round 2 to the last counts. More than 60 MiB is `FOUND`. To tell a leak
  from a cache that still fills, run `--cycles 6`: a leak keeps growing.
- **Longest frame**: over 100 ms is `FOUND`. This limit suits zoom 1. At `--zoom 20` a first visit takes 100 to 290 ms in a
  good build too: there, compare with the old build instead.

### race

```text
gap-300ms: left while waiting for metadata_pending True, unbuilt_chunks 20, pending_chunk_builds 28; ready after 1.45 s, longest frame 52.9 ms
gap-300ms against fresh: equal, 0 pixels differ by more than 4 levels, the most by 0
```

The words after `left while waiting for` say which stage the second teleport interrupted. `NOTHING` means the
gap tested nothing: give shorter `--gaps`. A race that fails once in several runs is still a bug: give the failing gap
more times, `--gaps 0.3 0.31 0.32 0.33`.

### idle

```text
arrived                longest frame ms         MiB: anonymous   544  file   219  vram   517  gtt    70
still for 75 s         longest frame ms   18.9  MiB: anonymous   531  file   219  vram   517  gtt    70
...
minoc-mine-idled against minoc-mine-before: equal, 0 pixels differ by more than 4 levels, the most by 0
```

The app drops what nobody read for 60 s. `anonymous` should fall a little, no frame should show the work, and the
picture must stay.

### scene

```sh
python3 -I -B $SS scene mine --scene FOLDER --edited FOLDER2 --stop x,y,z,map --binary NEW_DYNAMAPPER --out $OUT
```

Write two scene folders ([docs/scene_files.md](../../docs/scene_files.md)): `FOLDER`, and `FOLDER2` with the same
files, some rows changed. Put what you test near the stop, within the view. Each round loads the first, saves the files
of the second over it, and unloads it; the items and effects move meanwhile, and stand still for the pictures.

- Effects show their frames and their particles together (`--effect-display both`), so both are tested.
- `effects` counts the placed effects that play near the view (`status.effects.placed`). After `unloaded` it must be 0.
- `edited` is compared with a fresh launch that loads `FOLDER2`, `unloaded` with the view before the first loading.
- The memory reads as in `tour`.

## When something is FOUND

1. **Is it new?** Run the same command with the build from before the change. If that one fails too, the bug is older: say
   so, and don't mix it into your change.
2. **Look at both pictures.** Crop the place side by side:
   `python3 -I -B skills/renderer-scripted-capture/scripts/clips.py flip $OUT/d.png "toured"=$OUT/after/luna-toured.png "fresh"=$OUT/after/luna-fresh.png`
3. **Make it short.** `tour --stops A B --cycles 3` with two stops: halve the list until the fault needs both.
4. **Name the stale thing** from what differs:

   | What differs | Look at |
   |---|---|
   | land patches, whole squares of 8 cells | the terrain page cache and the land's metadata texture |
   | statics missing, doubled or of the other map | the chunk batches, and late results of a build for the old map |
   | statics with the wrong art | atlas pages reused while still referenced |
   | light or glow | the static lights and light sprites of the old map |
   | one or two levels everywhere | a time-dependent effect or a preset not restored, not streaming |

5. **Confirm** with a test in the Rust code where the state lives, then run the failing command again, three times for a race.

## Mistakes to avoid

- Comparing with a fresh launch of *another build*. The script never does; don't do it by hand.
- Calling a picture difference "noise". The scene is frozen: good builds gave 0 differing pixels in every comparison.
- Reading one memory line. Single readings move by 50 MiB; read the `grew` line.
- Timing anything while another agent builds. The frame figures are worth reporting only from a quiet machine.

Delete `OUT` when you finish. After editing the script run
`python3 -I -B skills/renderer-state-stress/scripts/test_state_stress.py`.
