# KR-like tuned toward the KR reference screenshots

Why KR-like's chroma knee and ambient have the values they have, and what is still open. The aim was to make KR-like
feel like the KR screenshots in `docs/images/kr_reference/`. Two preset values came out of it; the night composite, the
client shadows and the sun stayed as the client has them.

## What the screenshots can prove

- None of the shots can be placed on the map, so region types (grass, foliage, stone, water) are compared by content,
  in boxes drawn by hand (`REFERENCE_BOXES`, `VIEW_BOXES` in the script).
- All are daylight, so they say nothing about the night composite. Some were post-processed.
- The client has no bloom, HDR, grading, vignette or fog
  ([uokr_atmosphere.md](../client_research/ghidra-kr-atmosphere/results/uokr_atmosphere.md) section 7). A remaining
  difference is texture data or post-processing, not a missing effect.

[`scripts/dev-helpers/renderer/krlike_reference_tuning.py`](../../scripts/dev-helpers/renderer/krlike_reference_tuning.py)
measures the boxes, launches preset variants and mocks up grading on captures; the mock-up matches the shader to about
0.12 level on average.

## Water: ambient 0.146

The client draws its water layer unlit. Dynamapper multiplies water by ambient plus the wrapped Lambert, 0.854 with the
sun at 45 degrees, so `ambient_strength = 0.146` makes the factor 1. Under per-vertex land it lights nothing but water.
With per-pixel land it also adds to the land.

Higher values are wrong: at 0.8 water on KR land matches the shots, but on EC land it is 1.8 times too bright.

## The chroma knee (implemented)

`apply_chroma_knee` in `postprocess/color_grading.wesl`, with `grade_chroma_knee = 0.55` and `grade_chroma_slope = 0` in
all four `[kr.*]` periods. The KR textures and art are 0.5 to 0.65 saturated on grass and foliage, the shots about 0.33,
while stone, wood and ground already match. So only vivid colours are compressed.

- **Definition.** In linear light, relative chroma `c = (max - min) / max`. Above the knee K it becomes
  `K + (c - K) * m`, by mixing toward the Rec. 709 luma, which keeps luma and hue. It acts before the tonemap and the
  night composite.
- **Off means knee 1.** The shader tests `knee >= 1`, not `c <= knee`, because a saturation above 1 can drive a channel
  negative and then `c` exceeds 1. The other three styles have knee 1, slope 1.

RMS saturation error against the shots, over grass, foliage, stone, wood and ground:

| Grading | KR land | EC land | CC land |
|---|---|---|---|
| saturation 0.8 | 0.086 | 0.083 | 0.120 |
| knee 0.6, slope 0 | 0.048 | 0.040 | 0.067 |
| **knee 0.55, slope 0** | 0.041 | 0.031 | 0.042 |
| knee 0.55, slope 0.1 | 0.044 | 0.037 | 0.057 |
| knee 0.5, slope 0 | 0.051 | 0.043 | 0.033 |

Plain saturation below 0.8 pays for the greens with stone, wood and water. Vibrance cannot single out the greens: its
mask is about 1 for every colour in these scenes.

## Where the knee applies (user, 2026-11-18)

**On the land, the statics that continue it, and the foliage. Not on other statics.** `land_grade_flag` sets
`STATIC_FLAG_LAND_GRADE` from the tile data the static is drawn by; the rule is in
[STYLE_RULES.md](../dev_wiki/rendering/STYLE_RULES.md) section 1.

- On everything, the knee greyed saturated furniture: a Britain shop counter and the Minoc hall's tables took the
  floor's colour. No global value fixes that without losing the land: with the knee off at night the grass goes from
  0.30 to 0.75 saturation.
- On the land alone, the trees became too vivid, so the foliage kept it:

| Region (HSV saturation) | Knee on all | Land only | Land and foliage | Shots |
|---|---|---|---|---|
| Yew trees | 0.364 | 0.587 | 0.365 | 0.330 |
| Britain trees | 0.367 | 0.550 | 0.367 | 0.330 |
| Trinsic sandstone wall | 0.244 | 0.267 | 0.267 | 0.337 |
| Trinsic bridge wood | 0.347 | 0.373 | 0.373 | 0.381 |

## Open questions

- **Water on KR land** is darker than in the shots (luma 26 against 41). The water texture `01000017_cube3` has luma 24
  in KR's `Texture.uop` and 43 in EC's, so the KR client we have draws its sea as dark as we do, and the shot most likely
  shows a build that carried the brighter texture. Proposal, not decided: let the Kingdom Reborn land section take EC's
  texture for the water material, which is a data change. The other route is a water gain per land source, a new setting.
- **Snow** is 224 here and 145, slightly blue, in the closed-beta shot. The KR snow textures are 213 to 245, so the final
  client should be near white too, and the shot probably shows other textures. Nothing was changed.
- **Foliage** is 12 to 13 levels brighter than in the shots, with the grunge on. No setting dims the art alone.
