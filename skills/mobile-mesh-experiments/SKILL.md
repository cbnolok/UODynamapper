---
name: mobile-mesh-experiments
description: Run and document offline UODynamapper mobile-silhouette mesh comparisons with native UDDP views, held-out calibration and fitting, regional errors, and ground-shadow previews. Use for creature and equipment proxy studies before renderer integration.
---

# Offline mobile mesh comparisons

Use the [mobile mesh tools](../../scripts/mobile3d/README.md) with local animation packages. Run from the repository root with NumPy, Pillow and SciPy. Put input exports and generated outputs in a fresh run directory. Follow [shared-machine runs](../shared-machine-runs/SKILL.md) when builds or substantial jobs share the machine.

## Prepare a comparable fold

1. Export native frames with [`udd-devtools-cli mobile-frames`](../../tools/udd-devtools-cli/README.md#mobile-reconstruction-source-frames). Record family, package hash, body, requested and resolved action, source slot, playback index, facing, and frame interval. Inspect the animation and source-span identities before comparing actions or flight settings. Preserve native crop and pivot. A mirrored direction supplies no independent shape observation.
2. Reserve a native direction or whole action for evaluation. Exclude its images and marks from camera calibration, geometry fitting, correspondence selection, bounds estimation, and parameter tuning. Keep scoring input separate. For a direction-fold manifest, preserve all five direction records and mark the withheld slots missing with their PNG, size and pivot nulled. See [the daemon fold preparation](../../scripts/mobile3d/prepare_daemon_folds.py).
3. Calibrate using corresponding visible landmarks on the same source pose. Use pixel centers in the original crop and the manifest anchor minus its offset. Apply the same fitted camera to baseline and candidate. Mark a landmark as grounded only when the observation supports that. Record residuals, skipped observations and available views.
4. Keep a per-pose hull across the retained inputs as a control. Hold the grid spacing, world bounds, mask threshold, camera, pivots, and light constant across comparable methods. Verify complete playback and inspect grid truncation and topology diagnostics. Label a direction used to design the method as development and report it apart from additional folds.

## Measure and publish

- Rasterize at source pixel centers on a common enclosing canvas that preserves the source crop and predicted excess outside it. Report whole IoU, missing and excess pixels, and contour error when available. Choose source-only regions for thin parts, foot contact or gaps before scoring candidates. For gap recovery, report how much opening stays blocked **and** how much adjacent foreground remains. Document sample counts and aggregation when one direction dominates.
- For motion, compare equivalent source slots and durations. Inspect worst matches and loop seams. Report ground-shadow area with adjacent-mask overlap under the same fixed light, and distinguish appearance from measured shadow accuracy. A known-geometry fixture can validate hidden surfaces, contact or shadow accuracy.
- Save a labelled `comparison.png`, a `motion.webp` when motion matters, and machine-readable scores. Link these from the run's `README.md` together with the exact split and command. Describe residual failures and which geometry is hypothesized. Keep client images and generated proxies in the local run directory.
- Use [image comparisons](../image-comparisons/SKILL.md) to compose pre-registered panels. Treat the still and decoded animation as separate deliverables and inspect both. For live game captures use [renderer scripted capture](../renderer-scripted-capture/SKILL.md).
