---
name: renderer-reference-validation
description: Reproduce renderer defects, capture temporary frames with isolated settings, and compare actual output against supplied original-client reference images. Use for visual correctness checks of graphics, texture, material, geometry, and shader changes.
---

# Renderer reference validation

Build evidence from the actual renderer and original reference pixels. Separate observable mismatches from hypotheses about their cause; a plausible screenshot does not establish the original client's implementation.

## Establish a reproducible fixture

Read the repository's engineering and rendering guidance. Inspect current user changes before editing. Record the scene/map, coordinates, camera, zoom, resolution, asset sources/package versions, rendering preset, and relevant animation/effect settings.

Inspect the supplied reference images with the image-viewing tool. Check what each image actually depicts; file names and nearby screenshots do not prove matching coordinates or settings. Keep originals intact. Generated or retouched images cannot establish renderer fidelity.

Prepare an isolated temporary working/settings directory using the application's actual settings and cache precedence. Point it at the intended asset packages. Do not overwrite saved user preferences to obtain a test view. Give captures and logs descriptive names that identify the fixture and tested variant.

For KDE desktop placement, use the sibling [kde-x11-preview skill](../kde-x11-preview/SKILL.md) when the test must stay on a named desktop. Otherwise use the environment's appropriate isolated preview mechanism. Preserve any desktop constraint specified by the user.

## Capture the real output

Prefer an existing renderer-native screenshot mechanism. Wait for scene loading, atlas uploads, and shader compilation to settle before capture. Check the produced image and logs rather than assuming a fixed sleep produced a usable frame.

In this repository, first read the [renderer control commands](../../scripts/dev-helpers/renderer/README.md) and [control endpoint notes](../../docs/agent_notes/renderer_control_channel.md). Launch with `DYNAMAPPER_CONTROL_SOCKET` set to a new absolute path in the isolated run directory. The KDE preview helper inherits it. While the bounded preview runs, use a separate tool call from the repository root:

```sh
python3 scripts/dev-helpers/renderer/control.py --socket /tmp/my-preview/control.sock status
python3 scripts/dev-helpers/renderer/control.py --socket /tmp/my-preview/control.sock wait-ready
python3 scripts/dev-helpers/renderer/control.py --socket /tmp/my-preview/control.sock capture /tmp/my-preview/scene.png
```

Replace the sample paths with this run's actual paths. The capture parent must exist and the PNG destination must be new. `status.render` reports the effective preset and effects; readiness includes terrain and art queues but is not a GPU fence. App-only `key`, `text`, `pointer`, `click`, and `scroll` commands operate on inactive desktops without moving the real pointer or changing desktop focus. Use `reset-input` when finished. Follow the documented `wait-pick` workflow for picking checks.

For Bevy-specific temporary capture instrumentation, read [references/bevy-capture.md](references/bevy-capture.md). Remove diagnostic hooks before the production build unless a durable capture feature is part of the requested change.

Off-desktop XWayland windows can reject external `XGetImage`/ffmpeg capture with `BadMatch`. A direct renderer capture can work while the window remains on its assigned desktop. A newly created PNG may still be empty or incomplete; require the PNG signature and final IEND chunk before viewing. Keep baseline and changed captures separate.

When animation matters, capture more than one settled frame at recorded times or compare equivalent paused states. A single still cannot validate motion, reflection stability, or overlap flicker.

### Walking field for mobile recordings

Record walking and running mobiles at **2111,790, z 0, map 1** (Trammel, west of Yew): grass and dirt with a few small plants and flowers, no tree, wall or water within 27 cells along any of the 8 directions, and land z 0 along every one of them. Teleport to the centre less 27 steps of the direction and hold its keys until the player is 54 cells along: 54 steps one way, a 21 s walk and an 11 s run on foot. Do not record walks in Britain: around 1472,1714 to 1495,1697 the walker stops at statues and planters and the cycle freezes.

Drive the player with app-only keys through the control socket: `KeyW` north (y - 1), `KeyS` south, `KeyA` west (x - 1), `KeyD` east, two at once for a diagonal (NE is `KeyW` and `KeyD`), `ShiftLeft` held to run; set the body first (`set player_body 9`, the Enhanced daemon; `set player_mount_body 0`). Keys sent one by one land in different frames, so a diagonal can start with a straight step and walk one cell beside the ray; the field is free there too.

[`scripts/walk_check.py`](scripts/walk_check.py) runs the passes against a running preview and checks that nothing stops the walker: it polls `status.position` while the keys are held and fails a pass whose cell stays put for more than a second or that does not get 54 cells along. Run it before recording a new body or after a collision change (`--dirs`, `--modes walk,run`, `--body`; `--pause-secs` gives a recorder time to start). Verified 2026-11-23 with the Enhanced daemon (body 9) and a human (400), all 8 directions walking and running, and with the daemon in four more recording runs of E, W, SW and NE: every pass reached the far end without a stall but one southwest run, which held a cell one step beside the ray for a second once and never again. Pick another field the same way if a body is larger than the space: the cells along each ray and one cell beside it must hold no static with the Impassable flag and no impassable or wet land (`world/walk_z.rs`), and the land z should stay within a few units.

## Regression harness

[`scripts/visual_harness.py`](scripts/visual_harness.py) captures the fixed views of [`fixtures.toml`](fixtures.toml) with a given binary and compares them with a baseline. It applies the preview rules itself: Desktop 4 through the exact-PID preview helper, private copies of the settings and cache, the shared preview lock held per launch, positioning and capture through the control socket, and a discarded first capture after a launch and after every runtime switch. It also freezes water, lava and fog drift, and repeats each capture until two consecutive frames agree, at most four times. Run it with `python3 -I -B` from any checkout. `--tree` names the checkout whose `dynamapper/assets` the runs copy; the default is the script's own.

For every visual change:

1. Before the change, build and record a baseline: `visual_harness.py record before-<topic> --binary <old dynamapper>`. A baseline from the same commit can be reused.
2. Make the change and build.
3. Run `visual_harness.py compare before-<topic> after-<topic> --binary <new dynamapper>`. It captures the label unless it exists and writes `summary.json` and sheets (baseline, current, |diff| ×4, client reference) under `--root`. The exit status is 0 when nothing changed beyond each fixture's tolerance, 1 on changes and 2 on errors.
4. View the sheets of the changed fixtures, and attach the summary and the sheets that show the intended change to the report. An intended change is still listed as changed; say why it is expected.
5. Add a fixture for every visual bug fixed: the smallest view that showed it, with `guards` naming the bug and the fix commit.

The default selection is the quick tier: 111 captures in 9 launches, about 12 minutes with other agents sharing the preview lock (2026-11-27; 60 launches with `--fresh-launch`). Use `--tier full` (565 captures; 203 launches with `--fresh-launch`; not timed since the mobile fixtures came, whose 51 full-tier captures alone take 16 to 18 minutes with the lock shared) before a milestone or after shared shader, lighting or atlas changes. Two runs of one binary match within 1 level on a few pixels (Painterly, KR, night lights, lava at night; 2026-12-09: two runs of the fixed binary on the full-tier fixtures at zoom 4 and out with `sea-shore-foam-over-land`, 104 identical and 47 within; the quick tier of a run before the fix that kept no stale chunk and one after, 120 identical and 23 within). Still noisy, within tolerance and not tied to the views before: the night views from zoom 10 out (`britain-perspective-zoom-*-draw-order`, `britain-night-lit-city-zoom-20`, `britain-orthographic-zoom-50-batch-edges`, `minoc-mountains-*zoom-*`), whose consecutive frames rarely agree, by up to 10 levels on at most 6 pixels (once 39 levels on 3 pixels of `britain-perspective-zoom-10-draw-order`); `britain-orthographic-zoom-10-batch-edges` by up to 11 levels on 3 pixels; `britain-bay-static-sea-meets-terrain-sea-zoom-18` in KR by 27 levels on one pixel. Until 2026-12-09 a land chunk could keep the mesh LOD of the views before: two runs differed by up to 13.5 % of the pixels of `britain-walkway-tops-ec-surface-fade-zoom-4` (KR-like, lines along the chunks' cells), and `sea-shore-foam-over-land` was seen to differ by up to 10 %; the renderer now swaps every chunk to the view's LOD, and the readiness waits for `status.terrain.stale_mesh_chunks` and `chunk_sync_pending` to clear. A capture whose consecutive frames never agree is marked unstable in the manifest and the compare output. Narrow a run with `--only <name or tag glob>`, `--style`, `--source art/land` and `--time`. `list -v` shows the fixtures and the launches they need. `sheet <label>` draws a label's captures with the styles side by side. `clean --keep N` drops old labels. `self-test` checks the parser, the settings rewriting and the diff math without a GUI.

By default one launch per map goes from fixture to fixture and switches the style, time of day, art and land sources, zoom and allowlisted settings through the control socket (`preset`, `sources`, `set`; see [the control channel note](../../docs/agent_notes/renderer_control_channel.md#runtime-switches)), the same code path as the UI. It holds the preview lock for about `--chunk-seconds` (60 by default) and then closes, so other agents' previews get their turn, and the next launch goes on. `--fresh-launch` restores one launch per style, time, source, map and settings set. A fixture with an override the socket cannot switch (a `preset` override, another graphics key, the camera) always gets launches of its own, as does every capture with a binary built before the switch commands. Both modes give the same pixels within tolerance, and so does a launch of one fixture alone: the night glows no longer depend on the views the launch visited before (2026-11-16, full tier at night, live, `--fresh-launch` and one launch per capture of the keep and Britain lamp-post fixtures, at most 2 levels apart). The manifest records the mode of the label and of each launch.

The harness hides the player. A fixture's `mobiles` list places standing test mobiles instead (`spawn_mobile`, [the control channel note](../../docs/agent_notes/renderer_control_channel.md#test-mobiles)): after the teleport it clears the mobiles of the view before and spawns the fixture's afresh for every capture, so none keeps the cycle or 2x choices of an earlier source or style. It waits until `status.mobiles` counts them, draws a frame of each and has no layer waiting for its clip, in-betweens or 2x frames, then discards the first capture. A spawned mobile is held at its `clip_secs` (frame 0 of its standing clip by default) and never animates, so two runs of one binary match exactly. The art source picks its frames: art `cc` draws the Classic bodies, `ec` the Enhanced ones. The mobile fixtures allow 5 pixels past 4 levels (`changed_pct = 0.0005`): a sliver of land over a hoof is 12 to 64 pixels, inside the default tolerance, while two runs differ by 1 level on a few pixels at most. Put mobile views in the full tier unless they guard something the quick tier must catch; the quick tier holds two (open ground, Britain's planter).

Each capture stores the digests of the collected statics, static lights and light sprites (`status.art.digest`, `status.static_lights.digest`, `status.client_light_sprites.digest`), which do not depend on the loading order. When the baseline and the label come from one binary (a live run against a `--fresh-launch` one), compare marks a capture changed if a digest differs, even when the pixels stay within tolerance. `--reload-land-check` also sends `reload_land` after each capture, dropping the loaded map blocks and the cached statics as 60 idle seconds would, and reports a problem when the statics or lights rebuilt from scratch differ from the cached ones. It would have caught the client shadows that lost their land after idling (2026-11-16) and costs about a second per capture.

Labels default to `/home/claudio/rust-target/uodynamapper-scratch/visual-baselines/`, outside the repository. A label stores the tree commit, the binary hash and a hash of each fixture's view. A fixture edited after the baseline reports `stale` instead of a diff. Captures are lossless WebP by default; `--format jpeg` is leaner for throwaway runs.

### Frame time benchmark

[`scripts/frame_benchmark.py`](scripts/frame_benchmark.py) measures what the screenshots cannot: the GPU cost of a change, such as the land's `frag_depth`, which turns off its early depth test ([draw order benchmark](../../docs/dev_wiki/rendering/DEPTH_SCALE_AND_KR_CLIENT.md#benchmark)). It is a measure, not a test: timings follow the machine's clocks and load. It launches each binary through the harness's `Launch` (same preview rules, the lock held per launch) in a 1900 x 1000 window at zoom 0.5, uncapped (no frame limiter, no vsync), visits a land view with statics off and Britain, and samples the app's frame time and the amdgpu busy percentage for 8 s each. The binaries' order rotates with the repetition.

```sh
python3 -I -B scripts/frame_benchmark.py run OUT.json --binary before=<old dynamapper>@<old tree> \
    --binary after=<new dynamapper> --repetitions 3
python3 -I -B scripts/frame_benchmark.py table OUT.json
```

`@TREE` names the checkout whose shaders the binary runs with (the script's own by default). `--camera` and `--style` narrow a run (default both cameras, Classic cc/cc and KR-like ec/kr; about 25 s per launch). `run` appends to `OUT.json`, so a run can be split or resumed; `table` prints the medians, their ranges and each binary against the first. Build every binary in the same profile and keep the default repetitions: one repetition of two identical debug builds, with other agents capturing, differed by 10 to 67 %.

For per-pass GPU times, CPU time per thread, effect probes, shader statistics and before/after clips, use the sibling [renderer-profiling skill](../renderer-profiling/SKILL.md).

## Compare and diagnose

View the baseline, changed capture, and relevant original reference images. Compare the affected content, not just overall color or aesthetic similarity. Useful independent dimensions include:

- Selected texture/material and resource ownership.
- Authored art windows, orientation, repetition, and UV continuity.
- Geometry placement, height, occlusion, and depth behavior.
- Alpha coverage and composition across material/geometry boundaries.
- Lighting, reflections, animation, and postprocessing.

For texture/material defects, trace representative visible cells or objects through original source references, conversion, packed pixels/provenance, runtime lookup, and shader sampling. An improved runtime selector cannot change pixels already packed from a different source. Fix the earliest incorrect stage and recheck adjacent content families.

Use source data and preserved metadata to justify behavior. Name third-party reconstructions and shader guesses as such. Avoid coordinate-specific substitutions, arbitrary tinting, or disabling effects simply to conceal an unresolved source-selection problem.

Pixel-difference metrics help only when scene, framing, timing, and color handling are comparable. They do not replace visual inspection. A clean shader log and complete asset-slot coverage do not prove the right artwork was selected.

## Close the validation loop

Run the repository's required rendering presets and asset-source regressions. Revisit both the primary defect fixture and a previously accepted scene affected by shared code. Use focused structural tests for source selection, metadata, package conversion, and shader composition where they can prevent the observed failure.

Remove temporary instrumentation and debug assets, rebuild normally, and check the final diff. Keep user-provided references and unrelated edits untouched. Report the root cause, actual before/after evidence, checks performed, and visible limitations that remain. Record durable pipeline findings in the repository's appropriate engineering notes when its rules require that.
