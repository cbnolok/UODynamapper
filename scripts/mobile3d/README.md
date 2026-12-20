# Mobile mesh experiment

This workflow exports native mobile animation frames from a local UDDP package,
fits a mesh per source pose, and compares its projected shadow with the mobile
sprite card on a flat receiver. Generated frames, meshes, and reports belong in
a scratch directory. The offline Python tools use NumPy, Pillow, and SciPy.

## Export and reconstruct a clip

```sh
work=/tmp/uodynamapper-mobile3d
pack_dir=/home/claudio/test/uddp

cargo run -p udd-devtools-cli --features dev-tool-tests,mobile-frames \
    --bin udd-devtools-cli -- mobile-frames cc "$pack_dir/mobile_anim_cc.uddp" \
    --body 200 --action 0 --output "$work/horse-trot"

python3 scripts/mobile3d/reconstruct.py "$work/horse-trot/manifest.json" \
    --out "$work/horse-meshes"
python3 scripts/mobile3d/preview.py "$work/horse-trot/manifest.json" "$work/horse-meshes" \
    --out "$work/horse-preview"
```

For Enhanced daemon walk, use family `ec`, package `mobile_anim_ec.uddp`, body
9, and action 22. Use fresh output directories for each experiment. The exporter
keeps source slot ordinals and playback indices. A missing or skipped source
frame is recorded separately from an image with coverage. Reconstruct fits the
five native world directions 3–7 by default. It records incomplete poses and
exports each accepted pose as OBJ and as a NumPy archive with the triangle mesh,
view projections and pivots.

Each pose uses the same clip-wide grid in horizontal source pixels. The basis
is X right, Y away, and Z up with direction 3 as the front view. The default
camera projects one model unit away or right to one screen pixel, and one unit
up to √2 pixels. This is the renderer's model-to-screen conversion. The asset
camera can be fitted with `calibrate.py` from landmarks measured on the
original crops. It holds the vertical coefficient fixed and reports
reprojection residuals for both the fitted and renderer foreshortening.
Pass the output `pitch_degrees` and `vertical_scale` to `reconstruct.py` as
`--pitch` and `--vertical-scale`.

Use `--exclude-direction 5` with a separate mesh directory to test a held-out
side view. Preview scores both fitted and held-out views. It rasterizes mesh
triangles in source crop space and reports foreground intersection, missing and
extra pixels, and contour distances. Its fixed-light and light-sweep WebP loops
show the sprite with the projected card and projected mesh at the same light
angle and opacity. Check the worst reprojection and the feet and appendages
through the full cycle.

## Reproduce the calibrated comparison

Export the Classic horse stand (action 2) and Enhanced daemon stand (action
25) with the same command as the walk exports. Calibrate on stand slot 0
before looking at the walk results.

```sh
python3 scripts/mobile3d/calibrate.py "$work/horse-stand/manifest.json" \
    scripts/mobile3d/horse-stand-landmarks.json --out "$work/horse-camera.json"
python3 scripts/mobile3d/calibrate.py "$work/daemon-stand/manifest.json" \
    scripts/mobile3d/daemon-stand-landmarks.json --out "$work/daemon-camera.json"
```

In the horse stand, three selected hooves were treated as ground contacts and
the muzzle as a free-height point. In the daemon stand, two wing thumbs were
treated as free-height points. The held-up coefficient is √2 for both bodies.
The fit reduced the landmark vertical RMS from 13.06 to 1.03 source pixels
for the horse and from 4.83 to 0.56 for the daemon. The resulting elevations and
stretches apply to these clips and package builds. The landmark fit cannot
determine world height scale independently.

```sh
python3 scripts/mobile3d/reconstruct.py "$work/horse-trot/manifest.json" \
    --pitch 17.0336373055 --vertical-scale 1.47909720049 \
    --bounds -32 -64 -24 32 64 72 --resolution 133 --out "$work/horse-calibrated"
python3 scripts/mobile3d/reconstruct.py "$work/daemon-walk/manifest.json" \
    --pitch 26.725984135 --vertical-scale 1.583368764 \
    --bounds -144 -144 -48 144 144 144 --resolution 149 --out "$work/daemon-calibrated"
```

Use the same bounds and resolution with the default camera for the renderer
prior. Use them with each native direction excluded in turn for the horse
and with direction 5 excluded for the daemon. Use `preview.py --silhouettes-only`
when scoring a fold. The standalone calibration uses the stand views,
including the pose direction held out from the locomotion fit.

| Clip | Poses | Mesh triangles per pose | Mean native silhouette IoU, renderer camera | Mean native silhouette IoU, fitted camera | Mean held-out IoU, fitted camera |
|---|---:|---:|---:|---:|---:|
| Classic horse trot | 5 | 23,916–25,864 | 73.3% | 88.5% | 71.8% across five folds |
| Enhanced daemon walk | 10 | 29,320–32,784 | 75.7% | 91.9% | 64.2% on direction 5 |

The worst held-out horse silhouette reached 69.0% IoU. The worst daemon
silhouette in direction 5 was pose 5 at 59.0%. The dominant error was excess
area. The fixed-light loops show the mesh cast reaching the horse's hooves
where the card cast separated, and larger solid patches on both casters.
The large patches can inflate consecutive-mask IoU, so that measure alone
cannot establish temporal quality or physical shadow accuracy. The angle
previews show ridges and thickened appendages that remain after camera fitting.
Some meshes have non-manifold edges. This is a credible baseline for studying
shadow casters. Free-angle surface quality and production shadow integration
require further evidence.

## Test shape sharing across horse actions

Export the Classic gallop (action 1). The experiment registers a small torso
region from the stand and gallop with translations up to three model pixels,
then builds a median contour field. It blends that field into each trot pose
inside a feathered box. The remaining pose geometry comes from the original
independent hull. The torso settings are fixed across all folds.

```sh
python3 scripts/mobile3d/share_shape.py "$work/horse-trot/manifest.json" \
    --train "$work/horse-stand/manifest.json" --train "$work/horse-gallop/manifest.json" \
    --landmarks scripts/mobile3d/horse-stand-landmarks.json \
    --grid-report "$work/horse-calibrated/report.json" --out "$work/horse-shared-shape"
python3 scripts/mobile3d/preview.py "$work/horse-trot/manifest.json" \
    "$work/horse-shared-shape/full/independent" --out "$work/horse-independent-preview"
python3 scripts/mobile3d/preview.py "$work/horse-trot/manifest.json" \
    "$work/horse-shared-shape/full/shared" --out "$work/horse-shared-preview"
```

| Evaluation across 25 slot/view pairs | Independent | Shared torso |
|---|---:|---:|
| All five views in the target fit | 88.51% | 88.41% |
| Withhold the target view, retain it in training | 71.79% | 71.89% |
| Withhold the direction from target, training, and calibration | 71.64% | 71.62% |

These are mean silhouette IoUs. Average consecutive shadow-mask IoU,
including the loop seam, was 88.23% independent and 88.26% shared under
the fixed light. Mean shadow area changed by about two pixels out of 2,802.
The torso prior changed hundreds of occupied samples per pose, entirely
within its support. This experiment provides little evidence that sharing
the rigid torso improves the trot. An articulated prior would have to be
tested in the regions the current hull struggles with, especially limbs.
