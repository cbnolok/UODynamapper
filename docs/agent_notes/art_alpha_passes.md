# Art alpha passes and the transparent-pass edge colour

How statics, ground statics and mobiles reach the screen with fractional alpha. Each texel is drawn in exactly one of
two passes, no tap blends a transparent texel's colour into an edge, and the transparent pass writes straight colour.

## The two passes

`art/main.wesl` and `art/ground.wesl` draw each sprite twice, with two materials built in
`render/statics/statics_draw.rs`:

| Pass | Phase | Texels kept (texel alpha times instance opacity) |
|---|---|---|
| `PASS_MODE_OPAQUE` | `AlphaMode::Opaque`: before the land, depth written, no blend | at or above the cutoff, 0.5 |
| `PASS_MODE_TRANSPARENT` | `AlphaMode::Blend`: sorted, no depth write, `src * a + dst * (1 - a)` | from 0.0001 up to the cutoff |

Item surfaces, blend surfaces, filtered wide water and explicitly translucent art (instance opacity below one,
[classic static translucency](classic_static_translucency.md)) raise the cutoff to 0.9999, so everything not fully
opaque blends. At ordinary sprite edges the fractional alpha comes from the EC art's own alpha, from BC7's edge texels,
and from the client filter of KR-like and UOD-Painterly. Classic art under the pixel-art filter has binary alpha.

## Which taps filter sprite art

No path takes a straight-alpha, hardware-linear sample of sprite art or of mobile frames, because the packages store
black under transparent texels. The art pages and the mobile frame atlases sample nearest (Bevy's default sampler here).

- **Pixel-art filter** (`art_texture_filter = 0`: Classic, Enhanced): the centre of the nearest texel, or a 3 x 3 box
  of nearest texels blended premultiplied once a screen pixel spans two texels or more
  (`PIXEL_ART_BOX_MIN_FOOTPRINT_TEXELS`).
- **Client filter** (`art_texture_filter = 1`: KR-like, UOD-Painterly): loads the texels and blends them premultiplied
  (693a1e76), the emulated mip box included.
- `enable_linear_filtering` reaches land and EC item surfaces only.

Nearest taps must go through `pixel_art_atlas_nearest_uv` (`pixel_art_filters.wesl`), not a seam filter. It rounds the
texel position to 1/256 of a texel and taps the texel's centre inside the sprite's rectangle, for two reasons:

- The draw and the 1x1 pick pass interpolate uvs that differ in their last bits. Without the rounding they can take
  different texels where a pixel centre lies on a texel edge (one column in five at zoom 0.4).
- A mirrored mobile card puts the frame's right edge on its screen-left side. A uv clamped to `uv_max` read the column
  past the frame, the gutter, which still holds the texels of whatever its page held before: a pale line beside the
  wing tips of the Enhanced daemon and kirin. `render/mobiles/frame_atlas/nearest_uv_tests.rs` guards it on the GPU.

## Straight colour, not `rgb * a * 2`

The transparent pass writes straight RGB. The clients blend straight in one pass: the KR client's sprite alpha property
uses the state block at 0x00c933ec, SRCALPHA / INVSRCALPHA with an alpha test GREATER
([uokr_atmosphere.md](../client_research/ghidra-kr-atmosphere/results/uokr_atmosphere.md)). With the cut at one half,
our two passes together give that blend.

From be44e69c until 2026-11-22 the pass wrote `rgb * a * 2`. Do not bring it back: the weights sum below one, so a fringe
below alpha one half loses up to an eighth of its colour to black, a dark contour round every canopy (fringe over ring
luminance 0.85 to 0.88, against 0.94 to 0.96 straight). The coverage remap `min(2a, 1)` was tried too: it outlines the
canopies with a brighter rim (1.01 to 1.06). An EC client screenshot could not decide between the three; the blend
state does.
