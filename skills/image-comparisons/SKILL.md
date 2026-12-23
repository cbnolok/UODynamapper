---
name: image-comparisons
description: Compose registered local PNG panels into a labelled comparison sheet or synchronized lossless WebP. Use to present image variants, sprite or mesh overlays, and phase-by-phase comparisons from an existing capture or offline experiment.
---

# Image comparisons

Use the helper after capture or rendering. For live Dynamapper scenes and recordings, use
[renderer-scripted-capture](../renderer-scripted-capture/SKILL.md).

## Register panels before composing

- Match the view, projection, phase, scale and pivot within a column. For a sprite and a projection, put both on the
  same pixel grid and keep enough padding to show excess coverage. Anchor a shared crop to the same origin for
  every method. A tight crop on each result can conceal a shifted silhouette.
- Score the original, registered pixels before adding labels or enlarging. For silhouette overlays, show the
  reference-only and prediction-only pixels in distinct colors and state the legend.
- Include useful comparators and identify fitted or withheld views where the distinction affects interpretation.
  Use the same lighting and projection to compare animated shadow masks. Inspect the transition and loop seam
  in motion whenever the question involves movement.

## Render the comparison

Rows identify methods. Columns are visible view or phase names in the desired order. Image paths are relative to
the manifest. The Pillow helper checks that all panels in each column share a pixel canvas.

```json
{
  "caption": "Withheld direction 5 | white match, blue missing, orange excess",
  "columns": ["Pose 0", "Pose 1"],
  "rows": [
    {"label": "Hull", "images": ["panels/hull-0.png", "panels/hull-1.png"]},
    {"label": "Proxy", "images": ["panels/proxy-0.png", "panels/proxy-1.png"]}
  ],
  "fps": 9
}
```

```sh
python3 -B skills/image-comparisons/scripts/compare_images.py "$run/panels.json" \
    --png "$run/comparison.png" --webp "$run/comparison.webp" --scale 2
```

Omit `--webp` and timing for still comparisons. A loop uses one column per frame and requires one fixed pixel
canvas across all phases. Use `fps` for constant cadence or `durations_ms` for one positive integer per phase.
FPS is converted by rounding cumulative frame boundaries. The helper decodes the written WebP bytes to check
phase count, durations and infinite-loop metadata. Integer scaling affects the presentation only.

Open the PNG and inspect the first phase, the phase showing the difference and the seam of any loop. Link the
comparison beside the source or run manifest and native-pixel metrics when reporting an experiment. These
artifacts should make the source, pose, view and comparison methods identifiable without the chat history.
