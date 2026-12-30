# Mobile mesh experiment

This workflow fits a mesh per source pose from native UDDP exports or from a
decoded set of independently drawn sprite facings. It compares mesh projections
against the source sprites and previews ground shadows. Generated frames, meshes,
and reports belong in a scratch directory. The offline Python tools use NumPy,
Pillow, and SciPy.

## Export and reconstruct a clip

```sh
work=/tmp/uodynamapper-mobile3d
pack_dir="${UDD_PACKAGE_DIR:-$HOME/test/uddp}"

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
frame is recorded separately from an image with coverage. Fold preparation
keeps slots skipped in all retained views in the manifest and fits the playable
slots. Reconstruct fits the five native world directions 3–7 by default. It
records incomplete poses and exports each accepted pose as OBJ and as a NumPy
archive with the triangle mesh, view projections and pivots.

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

## Import independent facings and frame positions

For Diablo-style sprites or any pack with independently authored facings,
decode the original crops as RGBA PNGs and write a version 2 frame manifest.
Each facing has an explicit orthographic azimuth. Use the actual angle for each
view, even when the directions are unevenly spaced or numbered in a different
order. Use the same camera elevation and vertical scale across the clip.
At zero azimuth, world X points to screen right and Y points away from the
camera. Positive azimuth rotates the camera's right axis from +X toward +Y.

The example shows one view record. Add one for each independent direction.

```json
{
  "schema_version": 2,
  "family": "custom",
  "body": 1,
  "action": 0,
  "package_hash64": "7ef88aecd7427324",
  "views": [
    {
      "direction": 7,
      "azimuth_deg": 180,
      "mirrored": false,
      "frame_seconds": 0.1,
      "slots": [
        {
          "slot": 0,
          "status": "present",
          "playback_index": 0,
          "png": "facing-7/pose-0.png",
          "size": [40, 56],
          "origin_px": [3, -48]
        }
      ]
    }
  ]
}
```

- Record the local sprite pack identity in `package_hash64` and use consistent
  `family`, `body` and `action` identifiers. Use distinct integer direction
  IDs from 0 to 255. An azimuth can occur once per turn. Import both sides when
  they are independently authored. Exclude mirrored copies.
- Use the same `slot` across views for the same pose. Use zero-based
  `playback_index` values for display order and `frame_seconds` for the
  original frame interval. Mark absent images as `missing` or `skipped`.
- Give `size` as width and height in original pixels. Resolve PNG paths relative
  to the manifest. Set `origin_px` to the signed integer position of the PNG's
  upper-left edge relative to the projected actor origin, with +X right and +Y
  down. The example puts the actor origin at crop coordinate `[-3, 48]`.
  Preserve this per-frame placement even when the actor origin lies outside the
  crop. Use the original reference point consistently when a frame is trimmed.

Pass the manifest to `reconstruct.py`, `preview.py`, or the fold tools in the
same way as a UDDP export. Full fitting needs at least three complete, distinct
views per pose. A leave-one-out fold needs at least four source views. Use
`--directions` with the actual facing IDs in fold preparation and scoring.
A separate calibration clip must use the same facing IDs and azimuths. For
initial registration, compare asymmetric features across views before fitting
or using the meshes at free-camera angles.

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

## Check whether RIFE can supply motion constraints

```sh
cargo run -p udd-devtools-cli --features dev-tool-tests,mobile-flow \
    --bin udd-devtools-cli -- mobile-flow "$work/horse-trot/manifest.json" \
    --cyclic --output "$work/horse-flow"
python3 scripts/mobile3d/score_motion.py "$work/horse-flow/manifest.json" \
    "$work/horse-camera.json" scripts/mobile3d/horse-trot-motion-landmarks.json \
    --out "$work/horse-motion.json"
```

The flow manifest gives the pivot-relative card origin and padded width and
height per facing, plus the endpoint slots for each pair. The files referenced
by `planes` hold five consecutive planes of little-endian `f32`, each
row-major with the card dimensions. They contain X/Y backward to the first
endpoint, X/Y backward to the second, and merged alpha. The inferred position
at either endpoint is the midpoint sample's pixel center plus its backward
flow. The observed displacement is their difference. `--cyclic` adds the
final-to-first pair. The exporter uses the stride tool's RIFE model and its
bilinear final warp.

The motion check uses neighbors whose projected points are covered at both
endpoints. It fits a 3D displacement from consistent source-view samples, then
scores it in a withheld direction against the manual landmark displacement.
The scorer also includes stationary and manual-fit controls. A focused
`uot-gpu-compute` regression test recovers a known (4, −3) pixel translation
with different endpoint crops and checks the reverse pair across the loop seam.

```sh
cargo test -p uot-gpu-compute clip_flow_recovers_translation_between_different_crops -- --ignored
```

In the horse's first trot transition, the muzzle had a mean error of 0.96 px
across four held-out views. The stationary control had 1.84 px error and the
manual-fit control 0.91 px. Each fore hoof had only one eligible direction,
too few for a 3D fit. On direction 3 the unfolding hoof actually moved 19 px
down in pivot-relative coordinates, while the otherwise consistent RIFE
samples moved 0.32 px. The real-clip run used Mesa llvmpipe. These observations
cover one manually marked transition. Keep RIFE as a gated correspondence cue
where multiple views agree. For this trot, use independent shadow meshes as
the current control and prioritize an articulated shape fit for the forelegs.

The follow-up [horse articulation experiment](ARTICULATION.md) compares a
shared rig, sparse manual seeds, and CoTracker3 against the independent hulls.

The [Enhanced daemon wing experiment](DAEMON.md) compares thin articulated
membranes with independent hulls and a clipped-body control, with direction
5 withheld from both calibration and fitting.

The [shared sculpt experiment](SCULPT.md) tests smooth membranes against
known 3D surfaces, carries a frozen wing prior to a separate native action,
and measures gated neural motion cues and coverage-protected torso fusion.

The [lower-body experiment](LEGS.md) compares articulated feet, measured
widths and motion-registered contours using the same upper-body controls.

The [attachment repair](TAIL_REPAIR.md) reconnects a locally severed tail
where retained evidence supports a route and tests it on native and known geometry.

The [Stygian flight baseline](DRAGON.md) compares the renderer and fitted
cameras across five native holdouts, including wing- and tail-tip regions.
The [Classic humanoid baselines](HUMANOIDS.md) measure a zombie walk and a
liche walk, including visible staff caps.
