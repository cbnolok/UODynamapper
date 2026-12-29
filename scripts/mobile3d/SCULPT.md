# Shared wing sculpt and action transfer

Run [sculpt_wings.py](sculpt_wings.py) after the [seated wing fit](DAEMON.md#seated-roots-and-flexible-wing-membranes).
It extracts no materials. The body and seated wing roots come from the earlier
fit. Two levels of subdivision refine the wing surface. The root, thumb and tip
stay pinned during subdivision. Three edge controls and an interior camber
control share normalized proportions across both wings and across poses.
Local adjustments can add motion with a penalty on both magnitude and changes
between neighboring poses. The tool can refit the thumb and tip against
retained marks before it estimates the surface.

The `shared` export uses the common shape. The `adaptive` export adds local
motion. Both export the previous body and palm geometry with a neutral thin
wing shell. A fold check rejects candidate triangle collapse or reversal relative
to the subdivided panel. `--freeze` carries a learned prior to a distinct
action under the same fold camera. Strict transfer rejects a prior that folds.
`--attenuate` reduces its contribution only on wings where it fails the
geometric check. The fit report records every scale.

## Known geometry

The [fixture](validate_wing_sculpt.py) uses original curved membranes and an
ellipsoid body. It supplies exact articulation points and body geometry to
the wing models. The independent hull receives the same four masks.
It tests eight poses at four unobserved azimuth/elevation pairs, plus a fifth
direction at the training elevation. The 3D error averages a bidirectional
nearest surface distance from area-weighted wing samples.

| Method | Whole IoU at training elevation, withheld direction | Novel-angle whole IoU | Novel-angle wing IoU outside body | Mean wing surface error |
|---|---:|---:|---:|---:|
| Visual hull | 87.21% | 82.25% | 73.43% | |
| Previous panel | 83.73% | 69.30% | 52.05% | 7.39 px |
| Per-pose flex | 81.09% | 78.44% | 64.35% | 3.71 px |
| Shared smooth shape | 80.96% | 81.28% | 68.65% | 2.00 px |
| Shared shape and local motion | 83.64% | 84.43% | 73.79% | 1.50 px |

The hull has no isolated wing mesh for the surface-distance score. This
fixture establishes recovery under known articulation. Native daemon sprites
provide no ground truth for hidden surfaces or novel elevations.

```sh
OPENBLAS_NUM_THREADS=1 python3 -B scripts/mobile3d/validate_wing_sculpt.py \
    --fit-shared --out "$run/known-geometry"
```

## Held-out daemon results

The run clip is action 24. Direction 3 and direction 4 were withheld in
separate fits. The action-27 clip was selected before its measurements. It
has 11 native poses at 9 fps, with a different frame span and motion. Its
direction-4 fit uses a camera and base rig frozen from the earlier folds.
Only the four retained action-27 views drive pose and local motion. The wider
clip requires more grid space at the positive X bound. We extend that bound
from 144 to 156, using only retained silhouette extents and keeping 2-pixel
spacing. Both wing methods strictly rejected some poses with the frozen
sculpt prior. The manual version required attenuation on three of 22 wing
instances and the tracking version on two.

| Clip and held-out fold | Hull whole IoU | Previous flex whole / membrane IoU | Smooth adaptive whole / membrane IoU | With landmark refit whole / membrane IoU |
|---|---:|---:|---:|---:|
| Run, direction 3 | 43.08% | 50.25% / 59.14% | 51.12% / 50.95% | 49.48% / 30.17% |
| Run, direction 4 | 73.24% | 63.30% / 58.65% | 63.26% / 53.06% | 64.64% / 49.50% |
| Action 27, direction 4 | 62.77% | 60.31% / 74.60% | 60.45% / 69.74% | 60.88% / 68.32% |
| Action 27 with gated tracks, direction 4 | 62.77% | 60.31% / 74.60% | | 61.43% / 70.31% |
| Action 27 with tracks and shared torso, direction 4 | 62.77% | 60.31% / 74.60% | | 62.29% / 70.74% |

The shared-only output reached 52.19% whole IoU on run direction 3.
Landmark refitting reduced mean withheld tip error from 6.88 to 2.43 px on
run direction 3, from 6.83 to 2.08 px on direction 4, and from 5.30 to
1.71 px on action 27. The point error and local membrane overlap measure
different properties. In particular, closing the landmark error did
little to resolve the distal contour in direction 3.

CoTracker3 follows seeded points between native poses. It ran on action 27's
retained views only. It returned 54 visible foreground tracks among 76
non-seed manual checks. Median error was 2.04 px on accepted checks, with
five errors over 5 px. [The gate](gate_wing_tracks.py) requires three
retained views with at most 2.5 px triangulation RMS and leaves manual
marks in place. Seven new pose-landmark records contributed 25 extra
image observations at half the manual weight. Their effect is measured
against the same frozen prior with only manual marks.

The [torso fit](fuse_torso.py) aligns the retained torso fields by
translation, fuses their median contour, and feathers the result into
each pose. It preserves the shoulder and wing attachment fields, and
undoes cuts where they remove source foreground in retained views. On
action 27 it removes 169.6 excess pixels per pose and adds 38.3 missing
pixels relative to the tracked sculpt. Whole IoU improves on ten of
eleven poses. Coverage in the six marked torso circles remains at
88.41% for both variants. The same torso fit with the previous flexible
wing gives 61.17% whole and 75.11% membrane IoU. The experiment leaves
per-pose torso topology.

All 130 compared pose archives preserved the source body and ground
sections. Their 260 wing shells share topology and pass edge-incidence and
area checks. The fixed-light WebP previews decode to 8 or 11 phases at
the original cadence. The smooth model provides a template for novel
angles and animation. Native coverage is still limited, especially at
the membrane. Evaluate another action and creature and improve the contour
and body joins before using it as a full creature mesh.

## Reproduce the daemon fits

Start with [the hand and wing comparisons](DAEMON.md) and local exported
Enhanced action 24 and 27. For action 27, replace the run arm and wing marks
with the [action-27 arms](daemon-action27-arm-landmarks.json) and
[wings](daemon-action27-wing-landmarks.json). Hold out direction 4 before
any fit and then use the walk hand-fit as a parent with `--open-clip`.
For this package and camera, reconstruct action 27 at resolution 155 with
bounds `-144 -144 -48 156 144 144` and the 0.65-pixel margin. Use
`wing_articulation.py` on these inputs to prepare the seated control.

Set `fold` to an input folder with its retained manifest, camera and hulls.
Set `articulated` to the corresponding seated wing fit folder.

```sh
python3 -B scripts/mobile3d/sculpt_wings.py --holdout 4 \
    --manifest "$fold/retained.json" --camera "$fold/camera.json" --hulls "$fold/hulls" \
    --articulation "$articulated" --wing-marks scripts/mobile3d/daemon-run-wing-landmarks.json \
    --out "$run/run-sculpt"
```

For the new action, use the action-27 retained fold and marks, and add
`--open-clip --freeze "$run/run-sculpt/sculpt.json" --attenuate`.
To test the neural pose cue, map the manual wing marks to
`slot → direction → landmark → [x,y]` for [the offline tracker](ARTICULATION.md#optional-cotracker3).
Run the tracker on directions 3, 5, 6 and 7 using the filtered action-27
manifest. Pass its predictions to the gate and use the accepted observations
with `sculpt_wings.py --track-marks`.

```sh
python3 -B scripts/mobile3d/gate_wing_tracks.py \
    --manifest "$fold/retained.json" --camera "$fold/camera.json" \
    --manual scripts/mobile3d/daemon-action27-wing-landmarks.json \
    --tracks "$run/tracks.json" --out "$run/gated-tracks.json"
```

Score the fitted mesh folders with [the native comparison tool](compare_native_folds.py)
and the [frozen action-27 circles](daemon-action27-wing-torso-regions.json).
To apply torso fusion to the tracked variant, pass its combined body and
wing archives as `--meshes` and use the same held-out split and calibration.

```sh
python3 -B scripts/mobile3d/fuse_torso.py --holdout 4 \
    --manifest "$fold/retained.json" --camera "$fold/camera.json" --hulls "$fold/hulls" \
    --articulation "$articulated/articulation.json" --hands "$hand/hand-fit.json" \
    --meshes "$run/tracked-sculpt/adaptive" --out "$run/fused"
```

The local run at `target/mobile3d-sculpt.xmmxMSW5` records precise
commands, source provenance and generated previews.
