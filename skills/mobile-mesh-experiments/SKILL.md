---
name: mobile-mesh-experiments
description: Run and document offline mobile-silhouette mesh comparisons with native UDDP or independently authored sprite views, held-out calibration, regional errors, and ground-shadow previews. Use for creature and equipment proxy studies before renderer integration.
---

# Offline mobile mesh comparisons

Use the [mobile mesh tools](../../scripts/mobile3d/README.md) with local animation packages or decoded sprite clips. Run from the repository root with NumPy, Pillow and SciPy. Put input exports and generated outputs in a fresh run directory. Follow [shared-machine runs](../shared-machine-runs/SKILL.md) when builds or substantial jobs share the machine.

For a named clip with an established fitter, start with the
[operator pass](references/operator-pass.md). It packages the job inputs,
source validation, archive checks, and handoff for another model.
For a new clip, an unexplained residual, or a decision about advancing a
candidate, start at the matching stage of the
[sprite-to-mesh decision tree](references/decision-tree.md). It routes from
source and calibration through geometry, motion, learned priors, transfer,
and optional renderer validation.

## Prepare a comparable fold

1. Export UO frames with [`udd-devtools-cli mobile-frames`](../../tools/udd-devtools-cli/README.md#mobile-reconstruction-source-frames). For a Diablo-style clip, use the [explicit facing manifest](../../scripts/mobile3d/README.md#import-independent-facings-and-frame-positions) and preserve each independently authored azimuth and signed crop placement. Record source identity, pose slot, playback index, facing and frame interval. Inspect animation variants and source spans before comparing actions. A mirrored direction supplies no independent shape observation.
2. Reserve a native direction or whole action for evaluation. Exclude its images and marks from camera calibration, geometry fitting, correspondence selection, bounds estimation and parameter tuning. Keep scoring input separate. [Native fold preparation](../../scripts/mobile3d/prepare_native_folds.py) retains the direction records and removes the withheld images, crop placement and marks. [The daemon runner](../../scripts/mobile3d/prepare_daemon_folds.py) also filters the wing landmarks for that experiment.
3. Calibrate using corresponding visible landmarks on the same source pose. Use pixel centers in the original crop. The local pivot is the anchor minus the display offset for UO, or the negative of the crop position for explicit facings. Mark a landmark as grounded only when the observation supports that. Record residuals, skipped observations and available views.
4. Keep a per-pose hull across the retained inputs as a control. Use matched grid spacing, bounds, pivots, mask threshold, and light. For a shape comparison, also use the same camera. Verify complete playback and inspect grid truncation and topology diagnostics. Keep explicitly skipped source slots in the manifest and expect a mesh only for playable slots. Label a direction used to design the method as development and report it apart from additional folds.

## Compare a local geometry change

- Replay the current model first and compare its mesh arrays with the archived meshes. Keep the unedited geometry shared across variants. If replacing a feature requires cutting the hull, include the cut alone to measure what the cut removes.
- Score joint reprojection and regional silhouette coverage independently. A better joint position can still miss the visible feature. Report missing and excess pixels together. Verify the intended structural constraints, such as fixed lengths, seated roots and unchanged ground sections.
- Treat foot placement in the native image and sole contact in 3D as distinct measurements. A silhouette's lowest pixel can belong to a wing or tail. Use a known floor and labeled planted poses for footprint accuracy.
- For transfer, freeze fitted dimensions and the fold camera from the training action. Compare the source frame spans to verify that the new action has distinct data. Pose fitting may use retained views from the new action. Report which dimensions were frozen, what was fitted again and which direction was reserved for scoring.
- Try strict transfer before adding a fallback. If the shape would fold or lose an attachment in some poses, record the affected sides and poses. Score any attenuated prior separately from exact transfer.
- When using tracked features, leave manual evaluation observations in place. Test visibility and calibrated agreement across retained directions before adding tracks at unmarked poses. Measure their effect with a matched fit using the same manual inputs alone.

For worn layers or held items, follow the [equipment branch](references/decision-tree.md#equipment-registration-and-visibility). Compare the same wearer, action, pose and camera. Include cuff or grip alignment and the visible equipment coverage in the result.

## Measure and publish

- [Native fold scoring](../../scripts/mobile3d/compare_native_folds.py) rasterizes at source pixel centers on a common enclosing canvas and writes whole IoU, missing and excess pixels, contour error, and optional source regions. Choose thin-part, foot or gap regions before scoring candidates. For gap recovery, report how much opening stays blocked **and** how much adjacent foreground remains. Document sample counts and aggregation when one direction dominates.
- For motion, compare equivalent source slots and durations. Inspect worst matches and loop seams. Report ground-shadow area with adjacent-mask overlap under the same fixed light, and distinguish appearance from measured shadow accuracy. A known-geometry fixture can validate hidden surfaces, contact or shadow accuracy.
- For free-camera shape tests, use a known mesh and score azimuths and elevations absent from training. Record which candidates receive supplied joints or body geometry alongside their masks. Treat off-axis renders of native assets as visual inspection when no reference geometry exists.
- Save a labelled `comparison.png`, a `motion.webp` when motion matters, and machine-readable scores. Link these from the run's `README.md` together with the exact split and command. Describe residual failures and which geometry is hypothesized. Keep client images and generated proxies in the local run directory.
- Use [image comparisons](../image-comparisons/SKILL.md) to compose pre-registered panels. Treat the still and decoded animation as separate deliverables and inspect both. For live game captures use [renderer scripted capture](../renderer-scripted-capture/SKILL.md).
