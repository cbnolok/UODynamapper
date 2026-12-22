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
