---
name: shared-machine-runs
description: Run builds, timings and renderer previews on a machine other agents or sessions use at the same time, without deadlocks, spoilt timings, a full disk or leftover processes. Use before any timed run, GPU window, release build or long test, when a lock or marker blocks you, when you start sub-agents, and when you clean up after them.
---

# Runs on a shared machine

Several agents, and the user, share one GPU, one CPU, 27 GB of memory and one nearly full disk. Two locks, a build
wrapper and a few habits keep their runs apart. The **scratch folder** defaults to
`$HOME/rust-target/uodynamapper-scratch`. Set `UODYNAMAPPER_SCRATCH` to use another folder. Sessions sharing
the machine should use the same path for the locks. Run commands from the root of your checkout or worktree.

## Look first

```sh
python3 -I -B skills/shared-machine-runs/scripts/shared_machine.py status
```

It prints who holds each lock, the heavy jobs running, and the free memory and disk, with `LOW` where a build would
probably fail:

```text
timing marker: STALE, pid 7528 is dead: the next timed run removes it: renderer-profiling frame_profile.py 2026-12-18 02:01:54 pid 7528
preview lock: held by pid 32607: python3 -I -B skills/renderer-reference-validation/scripts/visual_harness.py compare ...
heavy jobs: 1
  32607: python3 -I -B skills/renderer-reference-validation/scripts/visual_harness.py compare ...
memory available: 17.5 GiB
disk free for the scratch folder: 16.9 GiB
load: 2.9 2.7 3.0 on 20 CPUs
```

## Which lock do I need?

| I am about to run | Do this |
|---|---|
| `visual_harness.py`, `frame_profile.py`, or another script of the renderer skills | **Run it directly.** It takes the locks itself, per launch |
| `cargo build`, `cargo test`, a pack | `skills/shared-machine-runs/scripts/lowprio.sh cargo build ...`; no lock |
| the same while somebody is timing (the marker is in use) | wait for the marker, or hold it: `shared_machine.py run --timing "NAME: PURPOSE" -- ...` |
| my own timing (a load, a pack, a tool) without a window | `shared_machine.py run --timing "NAME: PURPOSE" -- COMMAND` |
| my own program that opens a GPU window | `shared_machine.py run --preview -- COMMAND` |
| my own program that opens a window **and** is timed | `shared_machine.py run --timing "NAME: PURPOSE" --preview -- COMMAND` |
| reading, editing, `cargo check` of a small crate, offline tests | nothing |

Full command, for example:

```sh
python3 -I -B skills/shared-machine-runs/scripts/shared_machine.py run --timing "pack agent: art pack time" -- \
  /path/to/udd-cli pack ...
```

`run` waits for its turn, holds the locks in the right order, releases them however the command ends, and exits with the
command's status.

## The two locks

1. **`BENCHMARK_RUNNING`**, the timing marker, is the **outer** lock: a file whose first line says who, when and
   `pid N`, the process that will delete it.
2. **`preview.lock`** is the **inner** lock, a `flock`: one GPU window at a time.

- Never wait for the marker while you hold the preview lock. Two agents deadlocked for half an hour that way.
- Hold each for one run, never for a chain of runs or while you think. A chain takes and releases them per run; the
  10 s pause after each release is what lets the next agent in.
- A marker whose PID is dead is stale. Any timed run removes it by itself, so leave it alone unless it blocks you.
- A marker that names no PID, or a live one that looks stuck, belongs to somebody: ask the user, don't delete it.
- Never write the marker with `>` or `touch`: that overwrites another agent's. Use `run`.
- `... would wait for its own parent` means you wrapped a script that takes the locks itself. Start it directly.

In Python, use the module instead of a copy of it: `with sm.benchmark_hold('NAME: PURPOSE'), sm.PreviewLock():`.

## Builds

`lowprio.sh` waits until 8 GiB of memory are free, then runs the command at idle priority on CPUs 4-9 and 14-19 with
six cargo jobs. The target folder is the one in `.cargo/config.toml`: don't set `CARGO_TARGET_DIR`. A release build of
dynamapper takes minutes; run it once, in the background if your harness allows, and copy the binary to your scratch
folder before another agent's build replaces it.

**Time what ships**: release builds with `--no-default-features --features linux_wayland,linux_x11`. The default
features add Bevy's development checks. Name the profile and the features next to every figure you report.

## Waiting

- Wait on a PID you know, or on a line in a log, always with a limit:
  `timeout 1800 sh -c 'while kill -0 PID 2>/dev/null; do sleep 5; done'`.
- Never wait on `pgrep -f PATTERN`: it matches your own shell, and the wait never ends.
- A job that died says so in its log. Read the log before you start it again, and don't start it twice.

## Disk

- Your files go in a folder of your own under the scratch folder. Never in `/tmp`, which is a small RAM disk.
- Below 10 GiB free, stop and tell the user before a build or a large capture.
- Delete what you no longer need with `rm`, not to the Trash: the Trash is on the same disk and once held 63 GB.
- Delete only what you made. Other folders there belong to other sessions, and may hold unfinished work.
- Bound every frame extraction: `ffmpeg ... -frames:v N`, with `-ignore_loop 1` before an APNG input.

## When you finish

```sh
python3 -I -B skills/shared-machine-runs/scripts/shared_machine.py leftovers --under SCRATCH/YOUR-FOLDER
python3 -I -B skills/shared-machine-runs/scripts/shared_machine.py leftovers --under SCRATCH/YOUR-FOLDER --kill
```

Each preview leaves about nine session processes behind (dbus, desktop portals, at-spi, `sleep`). The first command
lists those of your folder, the second stops them. Then remove your launch folders, spare binaries and worktrees
(`git worktree remove PATH`), and check with `status` that nothing of yours still runs. Stop only processes you
started.

## Starting sub-agents

Give each its own worktree and scratch folder, and begin its prompt with: "Read
`skills/shared-machine-runs/references/sub-agent-rules.md` in full and follow it." It holds the rules that earlier
sub-agents broke when nobody had told them. Add the task, the folder names, what it may not touch, and what to report.
Agents that build dynamapper or launch it wait for each other: two or three at once is the useful limit.

After editing the scripts, run `python3 -I -B skills/shared-machine-runs/scripts/test_shared_machine.py`.
