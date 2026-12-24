# EC terrain filter footprints

Two traps when changing how the Enhanced land samples its textures. The rule that holds today: the fragment takes the
derivatives of the unwrapped world position once, before any material branch, and passes them down as `LandGradients`
(`land/sampling.wesl`); each texture divides them by its own repetition.

- **Never call `fwidth`, `dpdx` or `dpdy` inside the shading calls.** Material selection and the coverage loop differ
  between neighbouring fragments, and WGSL requires
  [uniform control flow](https://gpuweb.github.io/gpuweb/wgsl/#uniformity) for derivatives. It compiles anyway, and the
  result then depends on which fragments reach the call.
- **Do not differentiate wrapped UVs.** Each repetition would look like a huge footprint.
- **Equal lookup records do not prove an equal picture.** When the ownership cache was read directly instead of through
  private arrays, every record and alpha bit stayed identical, yet filtered captures changed by up to 35 levels (26 by
  linear filtering alone, 14 by blur alone; at most 1 with both off). The derivatives were the cause. Compare filtered
  captures as well as records.
- **Pausing the water does not freeze a capture.** Fog drifts on its own clock: a warm-up of 20 s instead of 8 s changed
  up to 5 levels over wide areas. Freeze the fog drift too, as the
  [visual harness](../../skills/renderer-reference-validation/SKILL.md#regression-harness) does.
