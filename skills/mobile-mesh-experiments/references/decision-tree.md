# Sprite-to-mesh decision tree

Use this tree to choose the next experiment on a creature or its equipment,
from source export through an offline result and, when requested, runtime
validation. Read the branch that matches the current evidence. The cases
in the linked reports are examples and their thresholds are clip-specific.

```mermaid
flowchart TD
    A["1 Define the requested result"] --> B["2 Verify the source and freeze evaluation"]
    B --> C["3 Calibrate and replay the baseline"]
    C --> D["4 Identify the failure and choose one intervention"]
    D --> E["5 Compare and audit"]
    E -->|"Input or control failure"| B
    E -->|"Hypothesis fails or scores disagree"| D
    E -->|"Evidence supports the candidate"| F["6 Validate transfer or deliver within scope"]
    F -->|"Authorized runtime work"| G["7 Validate this renderer or package use"]
    F -->|"Offline deliverable"| H["Record outcome and hand off"]
    G --> H
```

## 1. Define the requested result

| Request | Start here |
|---|---|
| Replay a named clip with an established fitter | Use the [operator pass](operator-pass.md). Verify the archived inputs and controls, then go to **5**. |
| Resume an experiment | Open the last commit and run index. Check each promised artifact and the status of any named job. Resume at the first unverified stage. If a job is still running, observe its existing handle. |
| Fit a new anatomy, action, or equipment part | State the visible defect or desired behavior. Start at **2** for the relevant source and baseline. |
| Improve a mesh for shadow casting or native-view lighting | Identify the target light, poses, contacts, and regions where fidelity matters. Start with a per-pose hull and compare geometry or aligned depth and normals for that use. |
| Produce a free-camera model | Identify the novel angles, motions, and material requirements. Add off-axis shape and animation evidence to the acceptance criteria. Use authorized assets or original neutral geometry for reconstruction experiments. |
| Reconstruct static art | Route to the static-art study when it is in scope. A single-view furniture model needs different evidence and hypotheses from a mobile animation. |

Describe the primary comparison, the control to preserve, and hard
invariants before opening withheld scores. For example, an attachment
test can require a connected part, bounded source-supported changes, and
exact geometry outside a declared band. Use original or authorized
materials and keep local client references in the run workspace.

## 2. Verify the source and freeze evaluation

1. **Can the input be identified and decoded?** Record the package and
   hash, family, requested and resolved body/action, variant or flight
   flag, and source spans. Record direction, azimuth and mirror flag,
   source slot, playback index, interval, alpha, crop and anchor. If an
   alias, duplicate span, missing slot, or differing cadence explains
   the symptom, resolve it before modifying the fitter. If an essential
   source is unavailable, report the exact missing file or record.
   Preserve original slot indices when a clip skips a pose. Fit only
   playable slots. A skip in some retained views and a present image in
   others calls for a pose and visibility check before fitting.
   Use the native UO export for UDDP. For independently authored
   facings, record each actual azimuth and each signed crop placement.
   Confirm the same pose and anatomical side across views before
   treating them as one multiview sample.
   [Native export](../../../scripts/mobile3d/README.md#export-and-reconstruct-a-clip) ·
   [Explicit facing manifest](../../../scripts/mobile3d/README.md#import-independent-facings-and-frame-positions)
2. **How many independent observations describe the same pose?** Use
   native rasters that correspond to the same pose. A mirrored view can
   serve as a renderer check or an explicitly tested symmetry prior.
   RIFE frames, upscaled frames and generated views are derived inputs.
   Count their original sources when reasoning about support. If only a
   subset is comparable, run the common supported subset and state what
   remains unverified. If a location is ambiguous, leave the mark absent
   or flag it as a soft cue. Check alpha, side identity and the rank and
   residual of calibrated triangulation.
3. **What must remain unseen?** Reserve native directions for projection
   tests and a truly distinct action for shape transfer when that is the
   question. A known-geometry fixture reserves azimuths and elevations as
   well. Remove the scored images, pivots, marks, and their derivatives
   from the fit input. Compute bounds and choose models using retained
   and development data. If a previous score informed an adjustment,
   relabel that evaluation as development and obtain fresh evidence for
   an independent claim. Choose target and control regions from the
   source before opening predictions.
   [Fold preparation](../../../scripts/mobile3d/prepare_native_folds.py)

If the problem is source identity, frame indexing, changed pixel scale,
or ambiguous observation lineage, fix that here and repeat **2**. A
stronger geometry or neural prior will carry the source error forward.

## 3. Calibrate and replay the baseline

| Evidence | Decision and check |
|---|---|
| Stable offsets, a facing flip, vertical stretch, or disagreement across several well-marked parts | Check native pixel centers, signed crop placement, orientation, handedness, scale and slot correspondence. Compare renderer projection with a calibration fitted on retained observations, ideally from a separate calibration action with the same facing IDs and azimuths. Recheck held-out reprojection and use one camera per matched fold. [Held-out calibration and fold preparation](../../../scripts/mobile3d/prepare_native_folds.py) |
| The hull hits its bounds or the result changes with spacing | Derive sufficient bounds from the retained data, check boundary occupancy, and compare at matched physical resolution and alpha margin. Try a finer grid where thin features are comparable to the voxel size. Keep the earlier grid as a control if testing resolution is the question. |
| A native hull is available and the intended change is local | Replay the archived proxy and the per-pose hull with matched calibration, pivots, grid and lights. Validate the reference arrays or declared invariant before extracting or replacing parts. |
| There is no reliable baseline | Make a per-pose retained-view hull and inspect the exported mesh, silhouette, topology, and worst pose. A hull can establish a control for a visible feature and can leave depth, concavity and hidden structure underdetermined. [Hull reconstruction](../../../scripts/mobile3d/reconstruct.py) |

Once a reproducible baseline exists, compare the earliest failing
stage. If the artifact appears after a specific cut, warp or fit, start
there. If the baseline already fails, inspect the evidence for the
affected portion before changing the model.

## 4. Choose a method from the observed failure

### Pose, alignment, and temporal correspondence

- **Good local silhouette with a displaced joint or drifting contact.**
  Measure the point error separately. Compare the interpolated manual
  seed with a retained-view refit, using cross-view agreement and a
  seated root or plausible bone lengths where supported. If point fit
  improves and overlap falls, test limb width, orientation or shape
  separately. Use a labeled planted pose and known floor for contact
  accuracy. A wing or tail can define the lowest sprite pixel.
  [Leg evaluation](../../../scripts/mobile3d/LEGS.md)
- **Good marked poses with errors between them.** Start from sparse
  manual anchors and interpolation. Compare gated tracked points at
  unmarked slots using the same manual budget. Check visible endpoint
  correspondence, pivot and canvas offsets, rank across cameras, and
  disagreement before trusting a track. Keep held-out manual labels
  independent and record rejected samples. When using RIFE, its
  midpoint-to-endpoint flows must be converted to registered endpoint
  correspondences before estimating 3D motion. A merge logit or a smooth
  image is weak evidence on its own. If the tracked fit regresses on
  local visibility, contact, or motion, keep the manual control and use
  tracking only in regions where the matched experiment supports it.
  [RIFE motion checks](../../../scripts/mobile3d/README.md#check-whether-rife-can-supply-motion-constraints)
  · [Tracked landmark benchmark](../../../scripts/mobile3d/ARTICULATION.md#optional-cotracker3)
- **Good individual poses with temporal popping or topology changes.**
  Compare per-pose meshes, pose-registered shape pooling, and a
  fixed-topology warp where applicable. When bone correspondences
  align but body shape changes, a shared reference with bounded
  pose corrections is a testable prior. Measure motion in body-local
  coordinates, adjacency and seams, index correspondence, stretch
  and inverted faces. Use open playback for a one-shot action and
  cyclic constraints for a confirmed loop.
  [Shared sculpt](../../../scripts/mobile3d/SCULPT.md)

### Geometry and part separation

| Observable failure | First experiment | What decides the branch |
|---|---|---|
| A part detaches or disappears after an envelope, trim, or part replacement | Compare components before and after the operation. Restore a bounded path or patch from the retained pre-cut support when both endpoints and the route are credible. | Check connectivity, added volume, local coverage, and untouched control geometry. If no supported path exists, keep that pose unresolved and test a different prior or acquire evidence. [Tail repair](../../../scripts/mobile3d/TAIL_REPAIR.md) |
| A thin feature remains visible but is too broad, weak, or joined to surrounding volume | Use source-only point and contour regions. Compare the hull, local removal alone, and replacement. If shape motion is supported, fit measured widths, a tapered articulated part, or pose-registered contours. Preserve neighboring support as a matched control. | Compare missing and excess pixels for the feature and adjacent body. Check after motion and transfer. A primitive that lowers excess and erases real coverage stays experimental. [Feet](../../../scripts/mobile3d/LEGS.md) · [Stygian tail](../../../scripts/mobile3d/DRAGON.md#articulated-tail-experiment) |
| A wing or membrane misses its contour or looks planar at new angles | Establish attachment and control points separately from the membrane shape. Compare the previous panel, a shared subdivided surface, and bounded local flex. | Require measured contour gains for the target use, seated roots, and valid faces. Use novel-angle tests with known 3D truth for depth claims. [Wing sculpt](../../../scripts/mobile3d/SCULPT.md) |
| A hand, foot, or articulated limb loses coverage near an endpoint | Compare joint reprojection, local coverage, and the unchanged control. Fit a small local volume around wrists or feet, with bounds taken from independent source evidence. | Joint accuracy alone advances pose estimation. Shape promotion also needs local coverage and evidence for intended contact or motion. [Hands](../../../scripts/mobile3d/DAEMON.md#wrist-refit-and-neutral-palms) · [Legs](../../../scripts/mobile3d/LEGS.md) |
| A rigid prop is blurred into the character | Fit a shared rigid shape to consistent visible grip and endpoint cues. Compare transforms on the same shape, then compare shapes under the same transform if coverage remains weak. | A good transform can serve as an attachment estimate when replacing the whole prop still regresses. [Liche staff](../../../scripts/mobile3d/HUMANOIDS.md#rigid-liche-staff-experiment) |
| Large regions drift with pose but local parts are plausible | Align retained shape fields in body or part coordinates and compare the pooled field with the per-pose control. Protect known attachments and observed coverage during fusion. | Keep the pooled shape only for the supported regions and motions. A broad extrapolation needs a different action and anatomy to test. [Torso fusion and transfer](../../../scripts/mobile3d/SCULPT.md#held-out-daemon-results) |
| The surface matches native contours but free-camera views show implausible depth or missing anatomy | First separate observed surfaces from occluded or unconstrained areas. Try shared geometric shape, explicit component structure, or a known-shape test with similar occlusion. Add a learned prior only if that specific missing cue remains important. | A native silhouette score constrains the projection. Validate 3D surface and contact claims on known geometry or independent views. Export uncertain detail as a hypothesis. |

### Equipment registration and visibility

1. Resolve the item and wearer variant, including the actual action chosen for
   each layer. Match the body and item by view and source pose. Check the
   playback index, timing and original placement against a registered body
   overlay before fitting. Use one camera for the matched layers. Reserve the
   same views and poses for the body, equipment and attached landmarks.
2. Compare the item-only hull with the item drawn on its wearer. Item alpha
   can omit covered sections even in an exported equipment layer. If an
   expected cuff or shaft is absent where the wearer covers it, treat that
   region as unknown in the silhouette fit. Evidence for visibility can come
   from another view, a distinct pose, or an occlusion model. The projected
   wearer mask alone cannot establish which surface is in front.
3. For gloves, keep the hands separate where the observations distinguish
   them. Use wrist and cuff marks to fit in hand-local coordinates. Score
   each visible hand's coverage and wrist position through motion. For tiny
   crops, report foreground sample counts, missed and excess pixels, and
   sensitivity to alpha cutoff and local grid spacing before accepting a
   change. Check for detached cuffs and merging between the hands.
4. For a halberd or another rigid item, test one shared shape with a pose
   transform constrained by the observed grip, shaft and head. Check
   fixed length and connected geometry, then measure the visible shaft and
   head separately. Score grip alignment against the registered wearer and
   validate on an independent action. Track edge-on or occluded details as
   unknown until another observation supports them.

### Learned cues and more complex reconstruction

Choose the learned method for the defect above. A temporal tracker helps
with correspondence. A depth, normal, or generative shape prior can
propose surfaces where geometry is underconstrained. An offline
differentiable fit can refine an initialized shape against the retained
observations. Treat each proposed cue as a prior. Keep the classical
control, fit the same observations with and without the cue, and score
against real withheld views or independent known geometry. Keep
generated views and derived frame data in the fit lineage. Record the
model, version, settings, license or access conditions, and resource
cost where relevant. Do the smallest matched test that could justify the
new method before extending it across clips.

## 5. Compare, decide, and audit

Use the [operator pass](operator-pass.md) for executable source and
archive checks. Measure at native pixel centers with common registration.
For region overlap, report both foreground missed and excess predicted.
For a gap, also report nearby foreground recall. Inspect the worst pose,
any repaired or skipped pose, and the loop seam if cyclic. Record whether
scores refer to held-out source projections, known 3D truth, a fixed-light
shadow stability measure, or qualitative off-axis inspection.

| Outcome | Next action |
|---|---|
| Inputs, phase coverage, replay, or invariants fail | Return to **2** or **3**. Fix the specific mismatch, keep its diagnostic, and rerun. |
| A candidate improves the target metric and maintains the declared controls | Preserve it as a candidate. Go to **6** for an independent test appropriate to the requested result. |
| A whole score rises while an important region or contact regresses | Inspect those poses and separate the local failure from the aggregate gain. Keep the established control for that use until a matched local comparison resolves the tradeoff. Return to the corresponding branch in **4**. |
| Point error improves while shape coverage falls, or a fixture improves while native coverage falls | Record both results. Find the worst affected native phase and region. Return to **4** and isolate alignment, attachment or contour shape in one matched test. Use **6** when the next question is transfer between actions or bodies. |
| Variants are similar or all regress | Retain the simpler supported control. Change one hypothesis based on the residual, test a new cue or independent source if available, or record the unresolved ambiguity. |
| The result could be positive only by relaxing an invariant or fitting the scoring view | Preserve the failed comparison. Reassess the proposed use and evaluation split before changing either. |

## 6. Transfer or deliver the offline result

- **New action, same anatomy.** Verify distinct source spans. Freeze
  shape dimensions and the camera from the training fold. Fit the new
  pose using retained views, compare to the hull and previous proxy,
  and score the withheld native view. Test exact transfer first.
  If a shape folds or loses its attachment, record affected slots
  and test a bounded fallback separately. Count skipped or attenuated
  instances alongside scores.
- **New body or client family.** Re-export, calibrate, and establish
  its own hull and manual anchors. Reuse the method and tooling.
  Reuse numeric dimensions, view conventions, or fit thresholds only
  when the new source supports them. Validate on a distinct case
  before claiming the approach generalizes.
- **Offline output.** Record the validated scope and the remaining
  limitations. Include meshes or fitted parameters as requested, the
  quality evidence, and exact reproduce commands. Treat original
  content, locally derived assets, and synthetic test meshes according
  to their provenance. A partial clip or a known-shape test completes
  that experimental stage. Check the original goal independently before
  declaring the broader task complete.

Go to **7** only when the user requested integration and the evidence
supports the intended renderer use.
If the request is a full free-camera rollout and the only evidence is
native silhouettes or stable shadows, first test the method against a
known mesh at reserved angles. For production fidelity of the actual
target, obtain independent target-specific geometry or views and motion
references. Keep previews useful within their measured scope while that
evidence is outstanding.

## 7. Validate the authorized runtime use

| Use | Implementation choice and acceptance evidence |
|---|---|
| Hybrid shadow with the visible sprite | Use the least complex geometry that preserves the cast. Compare contact, thin appendages, facing, playback, and light sweeps. Verify which receiver surfaces the renderer actually supports and test duplicate shadows. |
| Native sprite lighting or occlusion | Validate registered depth or normals against the sprite pivot and coverage. Check discontinuities, alpha, normals after interpolation, occlusion ordering, and missing-data behavior. |
| Free-camera animated surface | Test multiple unseen azimuths and elevations, self-intersections, seams, topology, shading, joints, and motion extremes. Keep observed materials and unobserved surface hypotheses distinguishable. Use authorized material inputs. |
| Animated geometry format | Use per-pose meshes when correspondence is weak. Consider vertex animation or skinning when consistent topology or a rig is measured. Compare stored size, upload, residency, deformation error, and decode cost before choosing the format. |
| Package and renderer wiring | Validate source identity, axes, pivots, resolved actions, phase/index correspondence and versioned payload bounds. Verify fallback for missing, stale or invalid data, and keep gameplay state separate from render geometry. Use the same clip clock for sprites, geometry and shadows. Exercise all applicable interpolation modes, frame readiness, stop, direction changes and streaming. |

For changes in the renderer, follow the repository's screenshot
regression workflow and verify Classic, Enhanced, KR-like and
UOD-Painterly. Use the capture and profiling skills for exact replay
and matched cost measurements. An offline WebP illustrates the result
and the native runtime tests establish renderer behavior.
[Renderer reference validation](../../renderer-reference-validation/SKILL.md)
· [Scripted capture](../../renderer-scripted-capture/SKILL.md)
· [Profiling](../../renderer-profiling/SKILL.md)

## Handoff for a smaller model

Provide the numbered stage and matching branch, the evidence that chose
it, and one bounded experiment. Include actual paths to the source,
filtered folds, controls, failing poses, and complete commands. Specify
which metric and invariants decide success. When dividing work, give the
fitter the retained inputs and give the scorer the independent source
marks and regions. Record the verified scope,
the negative or mixed comparison with its retained control, or the named
missing evidence and the next check or design decision. Use the
[operator pass](operator-pass.md) to carry out that experiment and return
the JSON, previews, and reproduction commands.
