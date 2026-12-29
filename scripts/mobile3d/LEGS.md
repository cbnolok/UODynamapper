# Lower-body shape and pose transfer

The articulation fit estimates two neutral legs from native hip, knee,
ankle and toe marks. It seats the hips inside the shared torso and uses
one set of bone lengths across the clip. It preserves the archived upper
body, wings, arms and palms. A bounded cut around the legs provides a
control for local shape replacement. A second variant restores source
foreground lost in the retained projections.

The leg proxy uses tapered segments and either an ellipsoid foot or a
rounded, flatter sole. The solver can measure foot width directly from
clear cross-sections perpendicular to the retained ankle-toe guides.
The pooled model instead registers retained contour fields in local frames
on the bones and takes their median across poses and sides. It uses the
same fitted motion and bounded cut. Either model can use dimensions trained
on a distinct action. [Leg fit](leg_proxy.py) · [Contour pooling](pool_legs.py)

## Known geometry

The original biped fixture has eight poses, an independently modeled body,
curved legs, broad feet and known sole height. Four orthographic masks train
the hull and pooled contours. Candidate leg fits receive exact joints and
the true body. Reference surfaces use a 1-pixel grid and a tetrahedral
surface extractor. Candidate surfaces use a 2-pixel grid. The novel-angle
metric measures 32 pose-camera pairs at azimuths and elevations absent
from the fit. Footprint IoU measures a near-ground band under the feet.
[Fixture and evaluator](validate_leg_fit.py)

| Variant | Lower IoU at novel angles | Mean lower-surface distance | Near-ground footprint IoU |
|---|---:|---:|---:|
| Independent hull | 73.09% | 1.86 px | 85.76% |
| Ellipsoid feet, exact joints | 73.80% | 1.45 px | 0.00% |
| Rounded sole, exact joints | 83.68% | 1.00 px | 74.61% |
| Pooled contours, exact joints | 81.80% | 1.45 px | 89.14% |

The ellipsoids sit too high in the fixture. The rounded sole improves
novel-angle coverage and surface distance. Pooling improves the measured
footprint with the help of known pose and body geometry. Those geometry
references are absent from the daemon sprites.

## Native-view results

The development clip is Enhanced body 9 action 24. Directions 3 and 4
are scored in separate fits with the same four retained views used in
the previous wing comparison. The transfer clip is action 27. It uses
the action-24 direction-4 dimensions, the same calibrated camera, and
its own retained views for pose. Its upper-body control includes the
shared torso and tracked wing sculpt. The scored direction has one
visible foot. The other foot is obscured in the annotated poses.
Source circles include any nearby silhouette coverage.
[Action-24 marks](daemon-run-leg-landmarks.json) · [Action-27 marks](daemon-action27-leg-landmarks.json)

| Clip and held-out view | Control foot IoU | Rounded-sole replacement | Width measured from native views | Pooled contours | Measured width with retained support |
|---|---:|---:|---:|---:|---:|
| Action 24, direction 3 | 74.22% | 60.57% | 71.54% | 75.38% | 74.44% |
| Action 24, direction 4 | 86.43% | 64.74% | 71.27% | 81.71% | 84.32% |
| Action 27, direction 4 | 89.58% | 56.26% | 72.81% | 83.82% | 88.67% |

Each row scores six foot regions. On action 27, cutting the original
geometry alone reduced foot IoU to 16.46%. The replacement with measured
width restores nearly half the resulting missing pixels compared with
the rounded sole. The support-preserving version returns whole IoU
to 62.30%, close to 62.29% for the control. The original control remains
the stronger foot mesh in this fold. The mean direction-4 ankle error
after the fixed-length fit is 4.68 px on action 24 and 3.41 px on action 27.
These sprites provide no direct ground plane or sole-contact reference.

The optional CoTracker comparison on action 27 accepts 63 of 64 tested
non-seed observations. Their median error is 3.58 px versus 3.61 px for a
stationary pivot-relative seed. Eighteen accepted results miss their mark
by more than 5 px. Fourteen unmarked pose-landmark records pass the
three-view consistency gate. Adding them at half projection-residual
weight reduces measured-width replacement foot IoU from 72.81% to 71.88%.
Keep manual leg observations as the control for this clip.

The structural audit covers 265 candidate pose archives across three
folds. The upper triangles and inherited mesh suffixes match their
archives exactly. Fixed dimensions survive transfer. The fixed-light
previews decode to eight or eleven phases at 9 fps, with no measured
shadow truth. The lower geometry and ground footprint vary by design.

## Reproduce

Start with the filtered manifests, calibrated hulls and matched upper
body controls from the wing and sculpt runs. Set `fold` to a folder
with `retained.json`, `camera.json` and `hulls`. Use the articulated
fit record and a matched archive. The comparison works on any
compatible action-24 or action-27 fold.
[Upper-body preparation](SCULPT.md#reproduce-the-daemon-fits)

```sh
export OPENBLAS_NUM_THREADS=1
python3 -B scripts/mobile3d/leg_proxy.py --holdout 4 \
    --manifest "$fold/retained.json" --camera "$fold/camera.json" --hulls "$fold/hulls" \
    --articulation "$articulated/articulation.json" --meshes "$current" \
    --marks scripts/mobile3d/daemon-run-leg-landmarks.json \
    --rounded-sole --measure-feet --out "$run/legs"
```

On action 27 substitute the action-27 source marks and add
`--open-clip --freeze "$training/legs/legs.json"`. To use the fused
torso archive, also pass its `--fusion …/torso-fusion.json` and the
matching `--hands …/hand-fit.json`. To test pooled contours, pass the
same source and model folders to `pool_legs.py`, use the corresponding
`--legs …/legs.json`, and freeze a folder with the action-24 pooled
profiles for transfer.

```sh
python3 -B scripts/mobile3d/validate_leg_fit.py --proxy --pool --out "$run/known-geometry"
```

Score native views with `compare_native_folds.py` and the matching
source-only circles. Use identical crop pivots, dimensions, and station
of the light across variants. The local run at
`target/mobile3d-legs.Z273QS9m` contains the exact splits,
provenance, overlays, off-axis renders, neural experiment, and decoded
playback checks.
[Action-24 scoring regions](daemon-run-leg-regions.json) · [Action-27 scoring regions](daemon-action27-leg-regions.json)
