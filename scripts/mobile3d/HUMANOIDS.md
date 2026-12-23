# Classic zombie and liche baselines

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
