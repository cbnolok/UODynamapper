# Classic horse articulation experiment

The fit shares a rigid upper-body mesh from the stand hull and four two-link
legs across Classic body 200 actions 2, 0, and 1 (stand, trot, and gallop).
Each pose gets its own torso transform and joint positions. Corresponding
segments on both sides share lengths and radii throughout the clips. Stand and gallop
landmarks determine the lengths, with the original proportions as fallback.
Both segments of each leg are capped and overlap their neighbors at joints.
This keeps triangle connectivity fixed for a shadow caster and leaves visible
seams between pieces in a surface render.

The three fits use complete manual trot labels, only the first label per
view and landmark, or those same seed labels with CoTracker3 predictions.
The tracker runs independently per native view. Its predictions must be
visible and on opaque pixels. At fit time, predictions also need agreement
from at least two calibrated views within 3 source pixels. The two
first-label runs therefore measure what tracking adds at the same manual
label budget. For a held-out fold, the fitter excludes that direction from
calibration, the stand core, all pose masks, and all point constraints.
An annotator did inspect the views together to establish landmark identities.

## Reproduce the fit

Export the three Classic clips as in [the main README](README.md) and generate
the calibrated trot's mesh grid there. The commands below use the same
NumPy, Pillow and SciPy environment.

```sh
export OPENBLAS_NUM_THREADS=1
horse_fit() {
    python3 scripts/mobile3d/fit_horse.py \
        --clip "$work/horse-stand/manifest.json" scripts/mobile3d/horse-stand-rig-landmarks.json \
        --clip "$work/horse-trot/manifest.json" scripts/mobile3d/horse-trot-rig-landmarks.json \
        --clip "$work/horse-gallop/manifest.json" scripts/mobile3d/horse-gallop-rig-landmarks.json \
        --grid-report "$work/horse-calibrated/report.json" \
        --stand-calibration scripts/mobile3d/horse-stand-landmarks.json "$@"
}

horse_fit --out "$work/horse-fit-all"
for facing in 3 4 5 6 7; do
    horse_fit --exclude-direction "$facing" --out "$work/horse-fit-manual-$facing"
    horse_fit --exclude-direction "$facing" --seed-only --out "$work/horse-fit-seeds-$facing"
    horse_fit --exclude-direction "$facing" --tracked-trot "$work/trot-tracks.json" \
        --out "$work/horse-fit-tracked-$facing"
done
python3 scripts/mobile3d/preview.py "$work/horse-trot/manifest.json" \
    "$work/horse-fit-all/action-0/articulated" --out "$work/trot-rig-preview"
python3 scripts/mobile3d/validate_horse_fit.py --out "$work/horse-synthetic-shadow.json"
```

The mesh directories also contain the matched independent hulls. For gallop
previews use the gallop manifest and `action-1`. The two gait cycles have
five original poses at 80 ms each.

## Optional CoTracker3

The following is an isolated CPU PyTorch setup. CoTracker3 source and weights
use CC BY-NC 4.0. The tracker verifies the checkpoint SHA-256 and loads it with
PyTorch's weights-only deserializer. The source and weights can live in scratch.

```sh
tracking_work="$work/tracking"
mkdir -p "$tracking_work"
uv pip install --python python3.13 --target "$tracking_work/site" \
    --index https://download.pytorch.org/whl/cpu 'torch==2.10.0+cpu' numpy pillow
curl -L --fail -o "$tracking_work/cotracker3.tar.gz" \
    https://codeload.github.com/facebookresearch/co-tracker/tar.gz/82e02e8029753ad4ef13cf06be7f4fc5facdda4d
tar -xf "$tracking_work/cotracker3.tar.gz" -C "$tracking_work"
curl -L --fail -o "$tracking_work/scaled_offline.pth" \
    https://huggingface.co/facebook/cotracker3/resolve/bf55ea50d4390e1820a267f131cd6587240fb2c5/scaled_offline.pth
PYTHONPATH="$tracking_work/site:$tracking_work/co-tracker-82e02e8029753ad4ef13cf06be7f4fc5facdda4d" \
    python3.13 -B scripts/mobile3d/track_landmarks.py "$work/horse-trot/manifest.json" \
    scripts/mobile3d/horse-trot-rig-landmarks.json --checkpoint "$tracking_work/scaled_offline.pth" \
    --output "$work/trot-tracks.json" --report "$work/trot-tracker-report.json" --threads 3
```

Use the prediction file for the tracked fits. `--direction 3` restricts an
inference run to one native view. The isolated direction-3 run returned the
same coordinates as the five-view run for that direction.

## Results

Mean trot IoU across 25 withheld pose/view pairs is below. The hoof region is
the union of eight-pixel circles around visible hoof marks in the withheld
image. Those marks select where the metric is evaluated.

| Fit | Whole silhouette | Hoof region |
|---|---:|---:|
| Independent hulls, four native views | 71.64% | 61.42% |
| Articulated, full manual labels in retained views | 72.36% | 43.16% |
| Articulated, first labels per facing | 69.24% | 26.67% |
| Articulated, first labels plus CoTracker3 | 70.20% | 30.57% |

The full manual rig eliminated some excess area and also lost foreground
around hooves. On the fixed-light trot loop, mean adjacent shadow-mask IoU
rose from 88.23% to 93.25% and the loop seam from 88.13% to 94.63%. The
mean shadow area fell from 2,802 to 2,564 raster pixels. The more stable
outline can reflect lost limb motion, as the hoof-region test and preview
sheets show. Gallop adjacent IoU rose from 87.88% to 89.89%, with the seam
from 86.58% to 89.50%. Both loops were checked in two native views and
with a complete light sweep. The real clips have no measured shadow truth.

For a separate contact check, we used nine visually selected trot contacts
and five consecutive pairs where the same hoof looked planted. Average
absolute height from the assumed hoof-center ground height (1.9 model pixels)
was 0.80 px for dense manual labels, 0.67 px for first labels, and 1.30 px for
first labels plus tracks. The same fits averaged 3.05, 4.39, and 5.11 px of
horizontal drift respectively, after subtracting the 9.24 px per pose
from the assumed 1.05-tile stride. The contact selection and stride are
heuristics. The fit itself uses available views to infer contact.

The synthetic clip uses a known body and moving legs, exact landmarks, and
known segment lengths. Across five poses and four light angles, shadow IoU
against the known geometry increased from 76.00% for hulls to 80.66% for the
rig. This controlled case favors the articulated model because its leg
construction matches the fitted family.

CoTracker3 accepted 121 of 137 non-seed comparisons on the real clip.
Median accepted error was 1.78 source pixels, with a 5.99 px mean
against 7.26 px for the stationary control on the same samples. The worst
accepted hoof error was 42.24 px. On the unfolding left forehoof transition,
two views rejected the point and the surviving view had an 18.28 px error.
The synthetic translation check was within 0.44 px on three scored points
across differently cropped inputs. The held-out rig test shows a small
benefit from the gated tracks at the seed-only label budget.

Keep the independent hulls as the real-clip shadow baseline. The joint fit
gives a way to test a deformation that preserves more of the existing limb
surface around the fitted bones.

## Deform the stand surface with the fitted joints

`deform_horse.py` binds the vertices of the full stand hull to the torso and
the four fitted legs. A bone frame uses the horse's lateral axis to keep its
twist consistent. The skinning weights feather across the hip and knee and
fall off outside the legs. The mesh follows the same joint positions used by
the capsules, with identical triangle indices for all poses in a fit.

```sh
horse_deform() {
    python3 scripts/mobile3d/deform_horse.py "$1" \
        --clip "$work/horse-stand/manifest.json" scripts/mobile3d/horse-stand-rig-landmarks.json \
        --clip "$work/horse-trot/manifest.json" scripts/mobile3d/horse-trot-rig-landmarks.json \
        --clip "$work/horse-gallop/manifest.json" scripts/mobile3d/horse-gallop-rig-landmarks.json \
        --out "$2"
}

horse_deform "$work/horse-fit-all" "$work/horse-deformed-all"
for facing in 3 4 5 6 7; do
    horse_deform "$work/horse-fit-manual-$facing" "$work/horse-deformed-$facing"
done
python3 scripts/mobile3d/preview.py "$work/horse-trot/manifest.json" \
    "$work/horse-deformed-all/action-0" --out "$work/trot-deformed-preview"
python3 scripts/mobile3d/validate_horse_fit.py --out "$work/horse-synthetic-deformed.json"
```

Each held-out row averages 25 pose/view pairs from fits that withheld the
scored direction from calibration and all geometry and joint fitting.

| Clip | Mesh | Whole silhouette IoU | Hoof-region IoU |
|---|---|---:|---:|
| Trot | Independent hulls | 71.64% | 61.42% |
| Trot | Capsule rig | 72.36% | 43.16% |
| Trot | Deformed stand hull | 70.02% | 53.97% |
| Gallop | Independent hulls | 72.25% | 61.34% |
| Gallop | Capsule rig | 69.40% | 38.26% |
| Gallop | Deformed stand hull | 66.07% | 45.90% |

The deformed surface recovered hoof coverage relative to capsules and still
lost to the independent hulls. With all views available, the trot shadow
had 92.76% mean adjacent-mask IoU and a 93.01% loop seam, compared with
88.23% and 88.13% for independent hulls. Its average area stayed close to
that baseline, 2,813 versus 2,802 pixels under the fixed light. On gallop,
mean adjacent IoU rose from 87.88% to 89.20%, while average area fell from
3,069 to 2,792 pixels. The two-angle previews cover all original poses
and four cycles with sweeping light.

The 99th-percentile edge stretched up to 3.81 times its rest length in
the held-out gallop fits. Stretched areas and the unanimated tail are
visible at novel angles. The synthetic shadow IoUs over 20 pose/light
pairs were 76.00% for hulls, 80.66% for capsules, and 76.30% for the
deformed hull. That fixture has capsule legs and provides exact landmarks
and bone lengths.

Use the independent hulls as the real-clip baseline. The deformed
surface demonstrates the stability of a shared topology, with enough
hoof coverage restored to make a local refinement worth measuring.
