# Retained-view tail attachment repair

The earlier torso envelope can sever a posterior fragment that was joined
in the pre-envelope silhouette field. This repair starts from the archived
neutral body, retraces the tail inside the pre-envelope field, and adds a
local bridge. It exports the inherited wing, arm, and palm meshes with the
repaired body. [Repair tool](tail_repair.py)

The fitter triangulates the apex and the shaft-to-tip junction from the
retained native views. It starts at the seated or estimated posterior
attachment. A six-neighbor path favors the interior of matching retained
silhouettes and keeps a gap around other detached components. A local
radius limited by source support restores the connection. It leaves
already connected poses alone and skips an unsupported route. The
optional expanded guide tries wider bounded corridors while keeping the
same occupancy, height, detour and unrelated-component constraints.
The wider bridge control changes the radius of the patch around the
route. It uses the same fitted landmarks.

## Action results

| Clip and held-out view | Model | Whole IoU | Tail tip IoU | Tail shaft IoU |
|---|---|---:|---:|---:|
| Action 24, direction 3 | Preserved body | 49.48% | 14.55% | 27.49% |
| | Evidence-limited bridge | 50.01% | 52.54% | 43.62% |
| Action 24, direction 4 | Preserved body | 64.64% | 41.01% | 37.99% |
| | Evidence-limited bridge | 65.60% | 69.52% | 70.11% |
| Action 27, direction 4 | Calibrated hull | 62.77% | 74.14% | 70.10% |
| | Preserved body | 62.29% | 47.57% | 28.96% |
| | Body before torso cut | 60.91% | 77.32% | 71.58% |
| | Evidence-limited bridge | 63.51% | 68.22% | 69.22% |
| | Expanded guide | 63.92% | 74.13% | 80.96% |
| | Expanded guide with bend marks | 63.99% | 74.10% | 83.09% |

The strict route repaired seven of eleven action-27 poses. Two were
already connected and two had a path outside the initial guide. Both
failed routes connected inside the 18-pixel corridor. The strict route
already restored the connection visible in the pose-4 off-axis comparison.
The bend marks supplied a small additional gain in shaft overlap.
The foot and torso control scores were identical across all local
variants. The real meshes have no off-axis ground truth.
[Source and fit workflow](SCULPT.md#reproduce-the-daemon-fits)

## Known geometry

The original six-pose fixture has a curved tail, a cut connection, and
an injected nearby decoy. Five poses have supporting silhouettes for the
connection. The sixth has a deliberate dropout in one retained raster.
The bridge recovered all five supported connections and left every decoy
detached. It added no occupied sample outside the retained support and
left the unsupported pose unchanged. At unseen camera angles outside the
known torso projection, IoU rose from 78.50% for the damaged control to
83.30% for the narrow patch and 80.44% for the wider patch. The fixture
supplies exact 3D guides and known shape. [Validator](validate_tail_repair.py)

## Reproduce

Use the filtered action-24 or action-27 inputs and archived upper-body
mesh. Action 27 uses the same fused torso as the [sculpt study](SCULPT.md).
The final inputs are [action-24 marks](daemon-run-tail-landmarks.json),
[action-27 marks](daemon-action27-tail-landmarks.json), and [action-27 marks with bend](daemon-action27-tail-bend-landmarks.json).

```sh
export OPENBLAS_NUM_THREADS=1
python3 -B scripts/mobile3d/tail_repair.py --holdout 4 \
    --manifest "$fold/retained.json" --camera "$fold/camera.json" --hulls "$fold/hulls" \
    --articulation "$articulated/articulation.json" --meshes "$current" \
    --marks scripts/mobile3d/daemon-action27-tail-landmarks.json \
    --fusion "$fused/torso-fusion.json" --hands "$hand/hand-fit.json" \
    --open-clip --expand-guide --out "$run/repair"
python3 -B scripts/mobile3d/validate_tail_repair.py --repair --out "$run/known-geometry"
```

Score native views with [action-24 circles](daemon-run-tail-regions.json)
or [action-27 circles](daemon-action27-tail-regions.json). The local run
index at `target/mobile3d-tail-repair.noGjj7zU` links the comparisons,
source audits and exact archive checks.
