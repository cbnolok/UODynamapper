# uot-image-postprocess

Enlarges and sharpens images on the CPU, and keeps the result on the palette of the original. `udd-conv` runs these filters when it packs art, and the editor previews them. All input and output is RGBA8888.

To use the filters from `udd-cli`, with every pass name and good starting points, read [Palette-safe upscaling](../../../docs/dev_wiki/rendering/PALETTE_SAFE_UPSCALING.md). This page is about the library.

## Filters (`upscaling`)

`UpscaleFilter` enlarges by a fixed factor:

| Family | Filters | Factors |
|---|---|---|
| Resampling | Nearest, bilinear, Catmull-Rom, Lanczos3, Jinc2 (normal, sharp, sharper, sharpest) | 2, 3, 4 |
| AMD FSR 1 | EASU, EASU and RCAS | 2, 3, 4 |
| Pixel art | EPX, xBRZ, HQx (simple and true), LQx, ScaleFX, OmniScale | 2, 3, 4 |
| | Super-xBR, 2xSaI, Super2xSaI, SuperEagle | 2 |
| | MMPX | 2, 4 |
| Edge reconstruction | Kopf-Lischinski depixelization | 2, 3, 4 |
| | NEDI, Cheap Upscaling Triangulation (CUT 1, 2, 3) | 2 |

`EnhancementFilter` keeps the size: vibrance, saturation, warm and green boosts, local Laplacian clarity, contrast enhancement, adaptive log contrast, unsharp mask, high-pass sharpening, ScaleFX smart deblur and guest(r) deblur.

- `apply_upscale_passes` runs a list of passes of both kinds. `apply_filter_passes` takes only upscale filters.
- Guest(r) deblur is a port of the Libretro shader with its default parameters. Unlike the shader, it keeps the alpha of the image. ScaleFX smart deblur is a simpler pass whose strength you can set.

The filters that run while Dynamapper draws are not here: see `dynamapper/assets/shaders/world/pixel_art_filters.wesl`.

## Palette protection (`palette`)

A smooth filter makes colours the art never had. `palette_safe_upscale` takes them out again:

1. It takes the palette of the source, or one you give, and turns each pixel into a colour of that palette or a transparent pixel. Colour hidden in transparent pixels is dropped.
2. A `PaletteScaler` enlarges the image. `RgbaFilterScaler` wraps any `UpscaleFilter`.
3. Where the source is transparent the result is transparent too. No pixel is half transparent.
4. Each opaque pixel snaps to a palette colour.

It also returns `PaletteDiagnostics`: colours per stage, pixels that were off the palette, dither cells, timings.

`PaletteUpscaleConfig` sets the details:

| Setting | Choices |
|---|---|
| `snap_mode` | `StrictSnap`: nearest source colour. `ExpandedPalette`: also a number of averages of two source colours. `RampAwareSnap`: stay in the colour ramp of the pixel, when the palette has ramps. `NoSnap`: for comparison. |
| `dither_policy` | `ReinsertCheckerboard` draws two-colour checkerboards again at the new size. The other values only count them, or ignore them (`Off`). |
| `transparency` | Which pixels count as transparent, and where the output's alpha comes from |

The same input always gives the same output. Test it with `cargo test -p uot-image-postprocess palette::`.

The sources of the algorithms are in [CREDITS.md](../../../CREDITS.md).
