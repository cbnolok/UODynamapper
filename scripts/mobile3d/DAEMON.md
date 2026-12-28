# Enhanced daemon wing shadow proxy

The experiment uses all ten native source poses of Enhanced body 9 action 22
from BC7 package `30e7c0187cc60b6e`. Direction 5 was reserved for scoring.
Stand action 25 calibrated pitch at 26.291200° and vertical scale at 1.577387
from directions 3, 4, 6, and 7. The two stand landmark identities came from
the earlier calibration experiment. The fit inputs omit the direction-5
raster paths, pivots, and marks. Fixed carving bounds match the earlier
experiment, with no occupied samples touching them.

The control is an independent per-pose hull for each slot. The clipped core
cuts the outer upper lobes from that same hull. The wing proxy starts with
this core and adds two generic thin membranes with a fixed topology and a
shared set of shape parameters. The wrist and tip are triangulated from
[sparse wing landmarks](daemon-walk-wing-landmarks.json) in four sampled
poses, interpolated over the loop, and refined against the retained views.
The root follows the wrist from a fixed shoulder seed. Each wing has 28
triangles and a thickness of 1.25 model pixels. The rest of the body remains
a per-pose hull.

| Mean metric | Per-pose hull | Clipped core | Wing proxy |
|---|---:|---:|---:|
| Retained silhouette IoU | 91.56% | 60.55% | 84.62% |
| Withheld silhouette IoU | 63.90% | 57.84% | 65.38% |
| Withheld foot-region IoU | 81.32% | 80.52% | 80.51% |
| Withheld wing-to-torso gap filled | 100% | 100% | 100% |
| Adjacent ground-shadow IoU | 76.89% | 81.70% | 75.78% |
| Ground-shadow loop seam IoU | 79.15% | 81.34% | 77.18% |

The wings improved the withheld whole silhouette in eight poses. Mean
excess decreased from 3,879.5 to 3,361.1 px, while mean missing coverage
increased from 18.6 to 193.4 px. The clipped core covered all 723 pixels
in the seven scored apertures without either replacement wing. The other
three poses had no predefined enclosed aperture. Upper-body and attachment
geometry need to be modeled separately to test recovery of these gaps.

The triangles crossing the ground plane were identical to the per-pose
hulls in every pose. The small foot-region IoU change measures a projected
neighborhood and the experiment provides no independent foot contact
truth. At the fixed light, the proxy reduced average shadow area from
12,558.8 to 11,289.4 pixels. A smaller area and a lower adjacent overlap
describe appearance and temporal variation. There is no measured reference
shadow for this clip. The result supports testing the thin wing model
with a better torso proxy before choosing a production mesh.

## Reproduce the fit

Use Python with NumPy, Pillow and SciPy. Follow the
[stand and walk export instructions](README.md#reproduce-the-calibrated-comparison).
The local run contains the baseline preparation and scoring commands,
native evaluation regions, both mesh sequences, the comparison sheets and
the ten-frame shadow preview. The fit accepts the filtered walk manifest
and reuses the camera and grid of the blind hull run.

```sh
run=target/enhanced-daemon.ONwztAaG
OPENBLAS_NUM_THREADS=1 python3 -B scripts/mobile3d/wing_proxy.py \
    --manifest "$run/baseline/walk-fit-input.json" \
    --camera "$run/baseline/camera.json" --hulls "$run/baseline/hulls" \
    --landmarks scripts/mobile3d/daemon-walk-wing-landmarks.json \
    --out "$run/my-wing-fit"
```

The two fit runs produced identical arrays for all ten core and wing
proxy exports. The topology check confirmed consistent indices, paired
oriented edges, finite vertices, and nondegenerate triangles on both
wing shells across the clip.

## Shared torso depth and separate wing roots

The second pass fits a clip-wide elliptical depth envelope through the
trunk, with a gradual transition into the existing hips and head. It
keeps the distal wing meshes from the wing-only fit. A separate variant
shortens the proximal membrane and seats two tapered wing-root segments
in the fitted shoulder. Both variants fit their dimensions using only the
four retained source directions, including the poses between landmark
samples. In each fold the original hull, wing-only, torso, and root models
use the same calibration and source pivots. There are ten poses per fold.

Direction 5 informed the torso experiment and is reported as development.
An all-hit trace of its 723 original aperture pixels found central-core
geometry on 707 rays and several disjoint occupied intervals on 421.
The wing shells alone occupied 103. Keeping both the original wings and
the entire original lower core at or below model height 46 would leave
at least 520 pixels blocked. The new envelope starts above height 20.
All 150 candidate ground sections remained exactly equal to their
respective hulls across the five folds.

### Four additional withheld directions

The table pools 40 pose-direction pairs. For gaps, the scoring rule selects
enclosed upper-silhouette background components from the source alpha
before looking at the predictions. It scores 3,842 aperture pixels in 19
pose-direction pairs. Direction 4 contributes 3,048 of those pixels.
The per-pose mean is also included so the largest apertures do not
dominate the comparison. Foreground recall is measured within four native
pixels of each opening.

| Metric | Per-pose hull | Thin wings | Torso and thin wings | Separate wing roots |
|---|---:|---:|---:|---:|
| Whole silhouette IoU | 68.61% | 67.24% | 68.80% | 68.66% |
| Mean excess coverage, px | 3,957 | 3,294 | 2,845 | 2,805 |
| Mean missing coverage, px | 50 | 677 | 789 | 840 |
| Pooled aperture filled | 90.55% | 81.39% | 72.12% | 72.07% |
| Mean per-pose aperture filled | 96.67% | 91.35% | 85.70% | 85.68% |
| Foreground recall around apertures | 99.97% | 97.62% | 93.24% | 92.88% |
| Mean ground shadow area, px | 12,596 | 11,247 | 10,248 | 10,177 |
| Adjacent ground-shadow IoU | 77.41% | 76.02% | 75.78% | 75.35% |

The torso improved held-out whole silhouette relative to the thin wings
in all four directions. It beat the per-pose hull in directions 4 and 7
and trailed it in 3 and 6. The smaller volume opens more space and also
loses foreground near the openings. The separate roots added little gap
recovery and cut coverage further. Use the torso with the existing wings
as the completion candidate and keep the hull as the shadow control.
The fixed-lit ground masks show smaller casts and slightly lower adjacent
overlap. There is no independent shadow truth for this clip.

### Development direction 5

The torso variant raised whole silhouette IoU from 65.38% with thin wings to
70.85%. It recovered 25 of the original 723 manually selected aperture
pixels. The separate-root variant had the same aperture coverage and
70.43% whole IoU. The hull and thin-wing geometry reproduced the earlier
experiment exactly. The retained body alone covered all 698 pixels
still blocked by the torso variant. The wings overlapped 103 of those
pixels.

### Reproduce the folds

Run from the repository root with the exported stand and walk clips from
the same package and a Python environment containing NumPy, Pillow and
SciPy.

```sh
export OPENBLAS_NUM_THREADS=1
input=/tmp/uodynamapper-mobile3d/exports
run=target/my-daemon-folds
python3 -B scripts/mobile3d/prepare_daemon_folds.py \
    --stand "$input/ec-daemon-stand/manifest.json" \
    --walk "$input/ec-daemon-walk/manifest.json" --out "$run"
for direction in 3 4 5 6 7; do
    fold="$run/fold-$direction"
    python3 -B scripts/mobile3d/wing_proxy.py --holdout "$direction" \
        --manifest "$fold/walk-fit-input.json" --camera "$fold/camera.json" \
        --hulls "$fold/hulls" --landmarks "$fold/wing-marks.json" --out "$fold/wing-fit"
    python3 -B scripts/mobile3d/torso_proxy.py --holdout "$direction" \
        --manifest "$fold/walk-fit-input.json" --camera "$fold/camera.json" \
        --hulls "$fold/hulls" --wing-fit "$fold/wing-fit/fit.json" --out "$fold/compare"
    ln -s ../wing-fit/proxy "$fold/compare/wing"
done
```

The measured run is `target/enhanced-daemon-torso.I4Hgwf03`. It includes
the scoring and ray-trace scripts, the frozen measurement protocol, the
per-fold masks and a complete shadow loop for direction 5.

## Separate arms and seated shoulder joints

A further walk experiment reuses the same five fold cameras, wing shapes
and lower hulls. [Arm marks](daemon-walk-arm-landmarks.json) locate the
shoulder, elbow and wrist on each side at four source poses. The fitter
triangulates 19–24 accepted marks per fold and interpolates the remaining
poses. The shoulder marks set the width range for a narrower torso.
The arm candidate adds two tapered capsules to each side using one
clip-wide radius. The fixed-length variant seats each shoulder in the
fitted torso and keeps its upper- and lower-arm lengths through the cycle.

| Four additional holdouts | Previous torso | Narrower torso | Fitted arms | Seated, fixed-length arms |
|---|---:|---:|---:|---:|
| Whole silhouette IoU | 68.80% | 68.65% | 70.10% | 69.90% |
| Pooled opening pixels filled | 72.12% | 58.62% | 58.98% | 58.93% |
| Foreground recall around openings | 93.24% | 86.93% | 88.64% | 88.77% |
| Adjacent projected-shadow IoU | 75.78% | 73.86% | 73.96% | 73.96% |

The narrower torso clears more of the openings and loses adjacent
foreground. Adding the arms recovers a share of that foreground.
On the original side-view apertures, the fixed-length candidate recovered
five of 723 pixels, versus 25 for the previous torso. Across 26 source-only
wrist regions in all five directions, IoU fell from 58.99% for hulls to
53.81% for the previous torso, 52.28% for fitted arms and 47.78% for
fixed-length arms. Thin capsules miss visible wrist and hand coverage.

The structural check found 36 of 100 original fitted shoulder centers
inside the torso. Seating moved the remaining centers by up to 8.93
model pixels and put all 100 inside. Both locked segment lengths held
across the clip. All 150 ground-crossing triangle sections matched the
original hull. The fitted-arm and torso-only archives replayed exactly
when the fixed-length variant was added.

### Reproduce the arm comparison

Start with the five fold fits above. Run this command once per fold.
It writes the narrow torso, fitted arms and fixed-length arms to separate
mesh folders. The input torso fit stays available as a control.

```sh
direction=5
fold="$run/fold-$direction"
python3 -B scripts/mobile3d/arm_proxy.py --holdout "$direction" \
    --manifest "$fold/walk-fit-input.json" --camera "$fold/camera.json" \
    --hulls "$fold/hulls" --wing-fit "$fold/wing-fit/fit.json" \
    --torso-fit "$fold/compare/torso-fit.json" \
    --arm-marks scripts/mobile3d/daemon-walk-arm-landmarks.json \
    --out "$fold/arm-comparison"
```

The measured run is `target/mobile3d-autonomous.Kl516Yyx`. Its
`arm-score` directory includes the frozen aperture scorer, the five
comparisons, and the independent wrist measurements. Its `arms`
directory records shoulder, fixed length, and ground-section checks.

## Wrist refit and neutral palms

The hand study pairs three proxies with identical body and wing geometry
per fold. The control replays the prior seated rig. The refit uses
retained shoulder, elbow and wrist marks to optimize each arm's joint
positions with fixed upper- and lower-arm lengths. Its shoulder can move
within the nearest grid cell whose eight corners are interior to the
torso. A second variant adds a tapered capsule along each forearm beyond
the wrist. Each fold selects one palm length and radius from the retained
wrist masks, with an excess-pixel penalty. The refit and palm variants
have identical wrist positions.

Action 22 walk contributed 50 pose-direction pairs, including the
direction-5 development fold. The scorer measures wrist reprojection
on 26 visible markers and coverage within a 10-pixel circle at each
marker. Coverage includes any part of the silhouette inside the circle.
The automatic aperture measure uses enclosed openings in the upper
75 percent of the source silhouette and excludes components under
24 pixels. Its pooled result covers 5,336 aperture pixels across 26
pose-direction pairs.

| Action 22 walk, all directions | Hull | Current rig | Refit | Refit and palm |
|---|---:|---:|---:|---:|
| Mean wrist error, px | | 3.09 | 2.88 | 2.88 |
| 95th-percentile wrist error, px | | 6.32 | 6.68 | 6.68 |
| Wrist-region IoU | 59.00% | 47.78% | 49.46% | 54.99% |
| Mean wrist-region missing, px | 0.2 | 59.1 | 56.9 | 44.3 |
| Mean wrist-region excess, px | 114.5 | 41.3 | 41.6 | 47.3 |
| Pooled opening filled | 93.20% | 68.35% | 69.00% | 69.00% |
| Foreground recall near openings | 99.98% | 91.09% | 91.27% | 91.33% |
| Whole silhouette IoU | 67.67% | 70.16% | 70.09% | 70.18% |

Excluding direction 5, the palm variant changes whole IoU from 69.90%
to 69.90% at two decimal places. It leaves 2,299 of 3,842 aperture pixels
filled, compared with 2,264 for the current rig. The added coverage comes
with a modest increase in excess around the wrists, and the refit's
largest point errors remain worth inspecting.

### Transfer to action 24

Action 24 is a forward-leaning run, eight slots at 9 fps in all five
native directions. Its underlying frame spans are distinct from those of
stand 25 and walk 22. The direction-4 walk results supply the camera,
torso envelope, wing dimensions, arm lengths and radii, and palm
dimensions. The palm is 3 model units long with a radius of 4. The
run infers a new torso center and retained-view core per pose and
fits wing and arm poses from the retained run views. Its
[arm](daemon-run-arm-landmarks.json) and [wing](daemon-run-wing-landmarks.json)
marks cover slots 0, 2, 4 and 6. The existing stand camera helped check
cross-view landmark correspondence. The left elbow has no triangulated
anchor for this fold, so the baseline uses the neutral bend. Direction 4
contributes seven wrist markers to evaluation.

| Action 24 run, direction 4 withheld | Hull | Current rig | Refit | Refit and palm |
|---|---:|---:|---:|---:|
| Mean wrist error, px | | 4.41 | 3.77 | 3.77 |
| Wrist-region IoU | 68.38% | 42.44% | 43.79% | 53.80% |
| Mean wrist-region missing, px | 0.0 | 91.0 | 89.0 | 67.7 |
| Mean wrist-region excess, px | 93.4 | 24.9 | 26.0 | 32.7 |
| Pooled opening filled | 90.81% | 92.98% | 93.48% | 94.82% |
| Foreground recall near openings | 100.00% | 95.14% | 95.04% | 96.07% |
| Whole silhouette IoU | 73.24% | 60.56% | 60.54% | 60.98% |

The shared palm recovers hand coverage in this run. The whole-model
score and the aperture score favor the hull, and the native views show
larger residuals along the wing roots, membrane contours and trunk.
This one direction establishes a local result on the run. The next
experiment should pair a movable, seated wing root with additional
membrane correspondences and measure separate wing and torso regions
against the hull before trying finer hand anatomy.

### Reproduce the hand study

Run the walk command once per fold with the camera, hulls and split
body of the previous daemon comparison. Set `run` to a fresh output
root, `baseline` to the root containing the previous `fold-N` fits
(`target/mobile3d-autonomous.Kl516Yyx/arm-rigged-fits` in the measured run),
and `walk_source` to the complete action-22 manifest.

```sh
export OPENBLAS_NUM_THREADS=1
for d in 3 4 5 6 7; do
    source_fold="$baseline/fold-$d"
    fold="$run/walk/fold-$d"
    mkdir -p "$fold"
    ln -s "$(realpath "$source_fold/hulls")" "$fold/hulls"
    python3 -B scripts/mobile3d/hand_proxy.py --holdout "$d" \
        --manifest "$source_fold/walk-fit-input.json" --camera "$source_fold/camera.json" \
        --hulls "$source_fold/hulls" --wing-fit "$source_fold/wing-fit/fit.json" \
        --arm-fit "$source_fold/compare/arm-fit.json" \
        --arm-marks scripts/mobile3d/daemon-walk-arm-landmarks.json --out "$fold/compare"
done
python3 -B scripts/mobile3d/score_hands.py --source "$walk_source" \
    --run "$run/walk" --out "$run/walk/score" \
    --arm-marks scripts/mobile3d/daemon-walk-arm-landmarks.json
```

For transfer, export Enhanced body 9 action 24 with `mobile-frames` as
in the [source export instructions](README.md#export-and-reconstruct-a-clip). Set
`run_source` to its manifest and pass it through `retained_manifest`
from [native fold preparation](prepare_native_folds.py) with direction 4
held out. Reconstruct the run hulls from the filtered manifest at the
direction-4 walk pitch and vertical scale using the same fixed bounds,
grid resolution and silhouette margin. Then use the direction-4 parent
fit to freeze the dimensions.

```sh
fold="$run/transfer/fold-4"
mkdir -p "$fold"
PYTHONPATH=scripts/mobile3d python3 -B - "$run_source" "$fold/retained.json" <<'PY'
from pathlib import Path
import sys
from prepare_native_folds import read_native, retained_manifest, write_json

source, destination = map(Path, sys.argv[1:])
write_json(destination, retained_manifest(read_native(source), source.resolve(), 4))
PY
python3 -B scripts/mobile3d/reconstruct.py "$fold/retained.json" \
    --exclude-direction 4 --bounds -144 -144 -48 144 144 144 --resolution 149 \
    --pitch 26.779497201773165 --vertical-scale 1.5841144218341487 --margin .65 \
    --out "$fold/hulls"
python3 -B scripts/mobile3d/hand_proxy.py --holdout 4 \
    --manifest "$fold/retained.json" --camera "$baseline/fold-4/camera.json" \
    --hulls "$fold/hulls" --frozen-fit "$run/walk/fold-4/compare/hand-fit.json" \
    --arm-marks scripts/mobile3d/daemon-run-arm-landmarks.json \
    --wing-marks scripts/mobile3d/daemon-run-wing-landmarks.json --out "$fold/compare"
python3 -B scripts/mobile3d/score_hands.py --source "$run_source" --directions 4 \
    --run "$run/transfer" --out "$run/transfer/score" \
    --arm-marks scripts/mobile3d/daemon-run-arm-landmarks.json
```

The measured run is `target/mobile3d-joint-refit.RXfj5Cg7`. All 50 walk
control archives matched their predecessors array for array. All 174
walk and run variant ground-crossing triangle sets matched their
respective hulls, and all refits converged with shoulders inside the torso
and arm lengths preserved within floating-point precision. Decoded
shadow previews retain all 10 walk or eight run frames, returning to the
first pose after 1,111 or 889 ms respectively. The shadow images show a
fixed-light projection with no independent reference shadow.

## Seated roots and flexible wing membranes

This follow-up uses the eight poses of action 24 and adds a direction-3
fold to the direction-4 development fold. The calibrated hull and palm
rig are controls in each fold. A body-and-palms variant removes both
existing wing shells. The first replacement moves each wing root
inside the narrow retained-view torso, with a bounded search around
its seated position. The second keeps those roots, thumb and tip
positions fixed and allows the two trailing-edge controls to move
along the local chord and membrane normal, up to 12 model units along
either axis. A blend carries some motion into the sleeve. The solver
penalizes departure from the template and motion relative to the
preceding pose, and rejects local face flips and collapse. It uses
the four retained alpha masks at half resolution. The walk-derived
dimensions and the hand fit remain fixed.

The [source-only circles](daemon-run-wing-torso-regions.json) score
visible proximal wing struts, distal membranes and the torso in slots
0, 2, 4 and 6. The regions contain any foreground in each circle,
including overlap of adjacent parts. Three proximal attachments are
ambiguous or hidden in direction 4 and were omitted.

| Fold and IoU measure | Samples | Hull | Body and palms | Previous wing rig | Seated roots | Seated roots and flex |
|---|---:|---:|---:|---:|---:|---:|
| Direction 3 whole | 8 | 43.08% | 44.96% | 46.55% | 46.56% | 50.25% |
| Direction 3 wing root | 8 | 49.86% | 51.10% | 51.18% | 51.15% | 51.16% |
| Direction 3 membrane | 8 | 57.79% | 0.00% | 55.17% | 55.17% | 59.14% |
| Direction 3 torso | 4 | 82.44% | 85.34% | 85.34% | 85.34% | 85.34% |
| Direction 4 whole | 8 | 73.24% | 51.93% | 60.98% | 60.76% | 63.30% |
| Direction 4 wing root | 5 | 62.42% | 63.15% | 64.80% | 63.97% | 70.07% |
| Direction 4 membrane | 8 | 79.78% | 7.82% | 41.34% | 41.10% | 58.65% |
| Direction 4 torso | 4 | 82.71% | 82.71% | 82.71% | 82.71% | 82.71% |

The direction-3 membrane improvement comes from reducing excess
coverage by 35.1 px per region with 2.1 additional missing pixels.
Direction 4 gains coverage, with 48.6 fewer missing pixels and 18.0
fewer excess pixels on average. Direction 4 still favors the hull
for whole silhouette and membrane coverage. The flexible wing also
reduces direction-4 aperture fill from 94.82% to 79.37%, with nearby
foreground recall decreasing from 96.07% to 92.91%. Both aperture
measures have the same values across the direction-3 wing variants.

All 16 archived palm poses replayed exactly before fitting. Only three
of the 32 previous root centers were inside their retained-view torso
fields. All 32 seated roots are inside. Thumb and tip positions,
the shared body and arm meshes, and 48 ground-crossing triangle sets
match their controls. All 64 fitted wing shells passed the closed-edge
and nondegenerate-face checks. Perturbing every withheld direction-3
wing mark reproduced the fit record and all 24 variant mesh archives.
Both fixed-light previews decode to eight phases in 889 ms.

The additional freedom improved native silhouette agreement in both
folds of one action. It introduces pose-specific motion and gives no
measured shape reference at off-axis camera angles. The off-axis
renders still show a faceted membrane and a coarse join to the body.
The wing meshes overlap the torso and have separate indices.

### Reproduce the wing comparison

Use the action-24 export and frozen walk fit from the hand study.
Prepare direction 3 with the same transfer commands, substituting
direction 3 throughout and taking pitch and vertical scale from its
fold-3 camera. Use bounds `-144 -144 -48 144 144 144`, resolution 149
and a 0.65-pixel margin for both folds. Run the hand transfer in each
fold and preserve its `compare/palm` as a control.

For each `direction` set `inputs` to the corresponding transfer fold
with `retained.json`, `camera.json`, `hulls` and `compare`. Set `run` to
a fresh comparison root and `run_source` to the complete action-24
manifest. Use absolute paths for `inputs` when linking the controls.

```sh
export OPENBLAS_NUM_THREADS=1
fold="$run/fold-$direction"
mkdir -p "$fold"
ln -s "$inputs/hulls" "$fold/hulls"
ln -s "$inputs/compare/palm" "$fold/palm"
python3 -B scripts/mobile3d/wing_articulation.py --holdout "$direction" \
    --manifest "$inputs/retained.json" --camera "$inputs/camera.json" \
    --hulls "$inputs/hulls" --hands "$inputs/compare" \
    --wing-marks scripts/mobile3d/daemon-run-wing-landmarks.json --out "$fold/articulated"
```

```sh
python3 -B scripts/mobile3d/compare_native_folds.py --source "$run_source" --run "$run" \
    --regions scripts/mobile3d/daemon-run-wing-torso-regions.json --directions 3 4 \
    --model hulls 'Calibrated hull' --model articulated/body 'Body and palms' \
    --model palm 'Previous wing rig' --model articulated/root 'Seated wing roots' \
    --model articulated/membrane 'Seated roots and membrane' --out "$run/evaluation"
```

The measured run is `target/mobile3d-wings.oHJMfE4K`. See its index
for the native overlays, coverage metrics, aperture checks, decoded
shadow loops, structural validation and qualitative off-axis comparison.
