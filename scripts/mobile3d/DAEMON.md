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
