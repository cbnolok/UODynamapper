# Replay and audit a mobile mesh comparison

Use this pass for a named clip, existing fitter, and known controls.
The operator can own the run through the report. Method selection,
landmark identity, and whether a gain justifies a new default still need
review when the evidence is ambiguous. Use the
[decision tree](decision-tree.md) to choose the next experiment when the
replay exposes a new failure.

## Inputs to hand over

Give the operator the native source manifest, the directions withheld,
the filtered manifest and camera for each fold, the annotated marks
and scoring regions if relevant, and the control and candidate folders
or exact commands that create them. Include any geometry that is
supposed to remain identical and the order of the source phases. A
job with these inputs does not need the previous conversation.

Use a fresh output directory for each fit or scoring pass. Paths and
labels in the commands below are examples. Substitute the selected
folders and source. Keep model folder arguments relative to each
`fold-N` directory. Run from the repository root with the Python
environment used by the fitter.

## Execute and check

1. Confirm the manifest identity and complete slot coverage. Run the
   source audit on **manual** marks and independent regions. It checks
   native coordinates and foreground support. Inspect one annotated
   frame per direction for feature identity. Keep an ambiguous point
   absent and report it. Do not recover it from a candidate prediction.
2. Use the existing fitter and its filtered inputs. Check that the
   expected archive exists for every eligible slot before scoring.
   Record the exact command and the fitting manifest path and hash for
   each candidate. Supply the manifest the fitter consumed to the audit.
   If candidates consumed different manifests or cameras in a fold,
   check each set of inputs. A clean replacement manifest verifies only
   that file.
   For an action transfer, confirm identical frozen dimensions or the
   explicitly allowed adjustments in the fit record.
3. Score via `compare_native_folds.py`. Include the archived proxy
   and an independent hull when available. Run the comparison audit.
   Open the labelled comparison and inspect the largest change and
   the loop seam.
4. Report the valid pose and region counts, overlap, missing and
   excess pixels, any skipped poses, and the invariant checks. Link
   the metrics and the actual preview. A score change or a passed
   audit cannot establish unseen geometry. Use a known-shape fixture
   when a claim depends on unseen angles or physical contacts.

```sh
python3 -B skills/mobile-mesh-experiments/scripts/audit_source.py \
    --source "$source" --marks "$marks" --regions "$regions" \
    --out "$work/source-audit.json"

python3 -B scripts/mobile3d/compare_native_folds.py \
    --source "$source" --run "$work" --regions "$regions" --directions 4 \
    --model hulls 'Calibrated hull' --model control 'Archived proxy' \
    --model fit/bridge 'Repaired proxy' --out "$work/score"

python3 -B skills/mobile-mesh-experiments/scripts/audit_comparison.py \
    --run "$work" --score "$work/score" \
    --fit-manifest 4 "$fold/retained.json" --camera 4 "$fold/camera.json" \
    --control control --check-model fit/bridge --below 2 --above 48 \
    --out "$work/comparison-audit.json"
```

Repeat `--fit-manifest` and `--camera` for additional scored directions.
Use the geometry options only for variants with a declared invariant.
They verify exact ordered triangle coordinates entirely within the
requested Z bands. The example uses the band for the daemon tail repair.
Omit these options for a comparison whose variants intentionally change
that geometry. A camera file enables checking calibration landmarks
and archive pitch and scale. The audit always checks frame identity,
retained crop pivots, archive direction metadata, and decoded preview
timing.

## Decide whether to proceed

| Evidence | Operator action |
|---|---|
| An input file is missing, a path points to a different export, or a previous run ended with a known setup error | Resolve the intended existing path or rerun the documented setup in a fresh directory. |
| A source mark misses alpha, the feature is occluded, or retained views disagree | Flag the observation. Use the documented visibility or consistency gate and report the resulting coverage. |
| An archive leaks a held-out view, changes a declared invariant, or omits poses | Restore the intended split or inputs and rerun. Keep the failed diagnostic. |
| A known-shape fixture improves and a native region regresses | Report both with matched controls. Preserve the current default until the tradeoff is reviewed. |
| A new part, surface prior, or fallback changes what the fitter can infer | Hand over the actual failing pose, projections, and scores for model-design review. |

## Handoff for another model

Give the next operator the active objective, commit, run directory,
complete commands, JSON validation report, and one representative
image. Name the completed stage and the specific unverified invariant
or residual. Keep the native comparison and quantitative report as
source files instead of transcribing measured values from memory.
