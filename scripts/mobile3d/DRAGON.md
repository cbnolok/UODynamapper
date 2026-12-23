# Stygian dragon flight baseline

Enhanced body 826 action 19 supplies ten native flight poses at 9 FPS from
BC7 package `30e7c0187cc60b6e`. All five native source spans are distinct.
The flight-enabled route displays a layer offset of (0, −110) source
pixels. The flight-disabled route has 14 poses and needs its own study.

Each fold withheld one original direction from camera calibration, grid
bounds, and hull fitting. [Landmarks](dragon-flight-landmarks.json) mark
visible wing wrists and tail points at sampled phases. With only retained
views, the fitted elevation ranged from 27.03° to 27.46°. The vertical
landmark residual was 3.35–4.25 px across the folds. With the renderer
projection it was 29.09–36.04 px. Both hulls used the same bounds and
voxel spacing within each fold. Bounds enclose the retained projections
under both cameras. All 100 hulls completed at resolution 177.

| Held-out measurement | Renderer camera | Calibrated camera |
|---|---:|---:|
| Whole silhouette IoU, 50 poses/views | 51.42% | 69.81% |
| Mean silhouette contour distance | 21.08 px | 11.53 px |
| Wing-tip region IoU, 25 visible regions | 15.21% | 58.72% |
| Tail-tip region IoU, 24 visible regions | 3.34% | 53.17% |
| Mean fixed-light ground-shadow area | 43,286 px | 65,974 px |
| Shadow overlap between adjacent poses | 61.31% | 63.47% |

The [regional circles](dragon-flight-regions.json) were selected from the
source frames before comparing the projected candidates. They measure
visible pixel neighborhoods and can include overlapping parts. Calibration
recovered far more of both tips, with excess coverage around both tips
still present. Mean whole IoU at direction 5 reached 83.97%. At direction
7 it reached 48.57%. Excess area remained the main error after calibration
and the hulls have non-manifold edges. The larger cast under the fitted
camera shows that consecutive-shadow overlap alone gives limited evidence
of shape or motion fidelity. The clip supplies no measured shadow truth.

## Reproduce

Export the native clip with the `mobile-frames` command in the
[mobile mesh README](README.md#export-and-reconstruct-a-clip). Use NumPy,
Pillow and SciPy from the repository root.

```sh
export OPENBLAS_NUM_THREADS=1
source=/tmp/uodynamapper-mobile3d/exports/ec-stygian-flight/manifest.json
run=target/my-dragon-flight
python3 -B scripts/mobile3d/prepare_native_folds.py \
    --source "$source" --landmarks scripts/mobile3d/dragon-flight-landmarks.json \
    --resolution 177 --out "$run/fit"
python3 -B scripts/mobile3d/compare_native_folds.py \
    --source "$source" --run "$run/fit" \
    --regions scripts/mobile3d/dragon-flight-regions.json \
    --model renderer "Renderer camera" --model calibrated "Calibrated camera" \
    --out "$run/comparison"
```

A replay of direction 5 using the shared preparation script reproduced
all 20 hull archives exactly. Each scored fold has a labelled native
comparison, fixed-light ground masks, and a 10-frame WebP loop. The
decoded loops run for 1,111 ms and repeat indefinitely.

## Articulated tail experiment

A follow-up used retained side-view shaft traces and a triangulated
terminal point to place a neutral tapered chain on each flight pose.
It compared the calibrated hull, the same hull with a bounded posterior
cut, and the cut plus the chain. All 50 calibrated hull meshes replayed
exactly before edits. The tip IoU over 24 held-out regions was 53.17% for
the hull, 4.22% for the cut alone, and 32.69% with the chain. Shaft IoU
over 29 regions was 76.83%, 43.83%, and 63.30% respectively. The chain
reduced average tip excess from 208.2 to 167.2 pixels and increased
missing foreground from 62.9 to 160.5. Whole IoU fell from 69.81%
to 69.41% with the combined mesh.

Keep the calibrated hull for this clip. The round cross-section misses
the terminal blade in side views, and end-on views provide little shaft
evidence. The result gives no direct evidence about the hidden tail
attachment. The reproducible fit, traces, registered comparisons and
mesh and WebP checks are in
`target/mobile3d-joint-refit.RXfj5Cg7/tail/README.md`.
