# Humanoid and equipment baselines

## Classic zombie and liche

Classic bodies 3 and 24 supplied ten walk poses in each of the five
native directions from package `bd362e6445a5dac4`. Both experiments use
action 0 for fitting and held-out comparisons. The liche uses action 1
for camera calibration. Its crown and staff-cap marks were selected on
the stand frames and filtered separately in each fold.

| Case | Renderer camera IoU | Calibrated camera IoU |
|---|---:|---:|
| Zombie walk, 50 poses/views | 59.18% | — |
| Liche walk, 50 poses/views | 64.25% | 69.22% |
| Liche staff-cap neighborhood, 16 regions | 33.47% | 76.14% |

The zombie crown and toe observations yielded a nonpositive fitted away
coefficient in all five folds. The report uses the renderer-camera hull
as its first baseline. More reliable depth-separated landmarks are needed
for a calibrated comparison.

The liche calibration varied from 11.0° to 13.6° across folds. It reduced
mean missing silhouette area from 136.1 to 5.6 px and raised mean excess
area from 633.5 to 693.2 px. The [staff-cap regions](lich-walk-staff-regions.json)
use six-pixel circles on 16 visible caps. Direction 6 has no selected cap
where it is obscured by the head. Calibration reduced missing pixels
near the cap from 43.6 to 0.2 per region and introduced more excess
coverage there. This experiment fits the cap and robe with the same hull.

Classic manifests record an 80 ms frame interval and a zero fps field.
The comparison helper used the recorded interval. The decoded motion
loops have ten frames, 800 ms in total, and infinite looping.

## Reproduce

Use the [native frame export](README.md#export-and-reconstruct-a-clip) with
family `cc`, body 3 or 24, and action 0. Export body 24 action 1 for the
liche calibration.

```sh
export OPENBLAS_NUM_THREADS=1
python3 -B scripts/mobile3d/prepare_native_folds.py \
    --source "$walk" --models renderer --out "$run/fit"
python3 -B scripts/mobile3d/compare_native_folds.py \
    --source "$walk" --run "$run/fit" --model renderer "Renderer camera" \
    --out "$run/comparison"
```

For the liche, fit both camera models with `--calibration-source "$stand"`
and [the stand landmarks](lich-stand-landmarks.json). Pass
`--model calibrated "Calibrated camera"` and
`--regions scripts/mobile3d/lich-walk-staff-regions.json` when scoring.
The scored meshes retain four native directions in each fold.

## Rigid liche staff experiment

The liche follow-up fitted a generic rigid staff shape across all ten
walk poses, with one rotation and translation per pose and a separate
scoring direction in each of five folds. The retained cues were visible
cap, grip, tip and shaft centerline observations. Only 20 of the 50
fold-poses had sufficiently conditioned tip triangulation to include the
lower segment in the combined mesh. Median held-out reprojection error was
0.90 px at the grip, 1.30 px at the cap, and 1.35 px at the lower tip. A
known rigid-rod fixture recovered its five input shape dimensions and
projected all 20 withheld observations within 0.001 px.

A bounded replacement improved cap-region IoU from 76.16% to 76.88%
across 40 regions. Upper shaft IoU fell from 71.08% to 69.59%, lower shaft
IoU fell from 62.52% to 61.73%, and whole IoU changed from 69.22% to
69.19%. The grip and robe controls matched. The rod has value as a pose
and attachment estimate, while the calibrated hull remains the stronger
whole-character proxy in this walk. The fit, validation, registered
comparison and exact commands are in
`target/mobile3d-joint-refit.RXfj5Cg7/staff/README.md`.

## Human, orc and equipment holdouts

Use the [native export](README.md#export-and-reconstruct-a-clip) for Enhanced
human 400, platemail gloves 530 and halberd 624 on action 3, and Enhanced
orc 17 on action 22. Use the Classic liche action 0 and stand calibration
described above. The human and both equipment clips share the same nine
playable slots. Their animation explicitly skips slot 0.

The hulls each use four of the five native facings with 96 samples along
the longest grid axis. Each playable slot is scored in turn in the fifth
facing. The liche uses its retained-view stand calibration. The other
results are for the renderer camera. Empty hulls count as zero overlap.

| Clip | Hulls produced / scored poses | Mean held-out silhouette IoU |
|---|---:|---:|
| Human | 45 / 45 | 59.6% |
| Liche | 50 / 50 | 69.2% |
| Orc | 50 / 50 | 67.9% |
| Gloves | 45 / 45 | 8.2% |
| Halberd | 35 / 45 | 0.9% |

Encoding the same inputs with explicit azimuth and crop position
reproduced the exact mesh and registration arrays for all 45 successful
fits with direction 5 withheld. The same two halberd poses yielded an
empty hull in both formats. On that fold, increasing the longest grid
axis from 96 to 192 samples raised glove IoU from 8.0% to 9.2%. Halberd
IoU stayed below 1% and the same two poses remained empty.

Across 36 glove views with two foreground components of at least five
pixels, the hull never hit both components. The registered halberd layer
also has gaps. In direction 5, slot 5, all 12 transparent samples along a
line across a visible shaft break were covered by the registered human
silhouette. The raw layer establishes the visible strokes and leaves
shaft geometry behind the wearer unresolved.

Use a wearer-registered local model for gloves, with coverage and wrist
alignment measured per visible hand. For a held item compare a shared
rigid shape and frame-specific grip transform. Check head and shaft
coverage separately and account for body occlusion when evaluating the
item. The [equipment workflow](../../skills/mobile-mesh-experiments/references/decision-tree.md#equipment-registration-and-visibility)
describes the checks.
