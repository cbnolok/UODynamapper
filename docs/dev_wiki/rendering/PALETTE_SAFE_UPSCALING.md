# Palette-Safe Upscaling

How to enlarge Classic art while packing it with `udd-cli pack` without inventing colours. Read it before you add
upscale passes to a repack. The renderer does not need any of this: it filters and upscales the art at run time.

Classic sprites, gumps and land tiles use a few hand-picked colours each: short ramps for skin, cloth, metal and
shadow, checkerboard dither, and hard edges against transparency. A smooth filter blends neighbours into colours that
were never in the picture, which blurs outlines, greys the ramps and turns the dither into a flat tone. A palette
**snap** pass after the filter puts every pixel back on the picture's own colours, so you keep the better shape of the
filter and the colours of the original.

## In short

Put a snap pass right after the filter:

```bash
udd-cli pack pack-art --ccdir /path/to/classic \
  --upscale-pass bilinear2x \
  --upscale-pass palette-snap-strict
```

Passes run in the order given. A filter directly followed by a snap pass is one step. The palette is always taken from
the original picture, not from the result of an earlier pass, so a long chain does not drift.

## Snap passes

| Pass | What it does | When |
| --- | --- | --- |
| `palette-snap-strict` | Each opaque pixel takes the nearest colour of the source picture. | The default choice: outlines, icons, sprites. |
| `palette-snap-expanded-8`, `-16`, `-32` | The same, with up to 8, 16 or 32 extra colours, each the average of two source colours. | Terrain and gradients that strict snapping makes blocky. |
| `palette-dither-reinsert-checkerboard` | Strict, then the two-colour checkerboards of the source are drawn again at the new size. Pixels beside transparency are left alone. | Mobiles and other art with dithered shading. |
| `palette-snap-ramp-aware` | Meant to stay inside the colour ramp of the source pixel. The converter does not work out the ramps yet, so the result is the same as strict. | No reason to prefer it today. |

A snap pass alone is valid too: it keeps the size and only changes colours. To see what snapping takes away, pack the
same art without the snap pass and compare.

**Transparency.** The colour hidden in fully transparent pixels is ignored, so it cannot bleed into the borders. After a
snap the picture has only fully opaque and fully transparent pixels, and its outline is the source's outline enlarged.
Do not snap art with soft edges or translucent parts, such as much of the Enhanced art: any alpha above 0 becomes solid.

## Filters

| Family | Pass names | Character |
| --- | --- | --- |
| Nearest | `nearest2x`, `3x`, `4x` | exact pixels, larger |
| Smooth resampling | `bilinear2x`–`4x`, `catmull-rom2x`–`4x`, `lanczos3-2x`–`4x`, `jinc2-2x`–`4x` and its `jinc2-sharp`, `-sharper`, `-sharpest` variants | soft, from smoother to crisper |
| AMD FSR 1 | `fsr-easu2x`–`4x`, `fsr-easu-rcas2x`–`4x` (with sharpening) | edge-aware, good for terrain |
| Pixel-art scalers | `epx2x`–`4x`, `xbr2x`–`4x` (xBRZ), `super-xbr2x`, `hq2x-simple`, `hq2x-true` (2x to 4x), `lq2x`–`4x`, `mmpx2x`, `mmpx4x`, `scale-fx2x`–`4x`, `omni-scale2x`–`4x`, `two-sai2x`, `super-sai2x`, `super-eagle2x` | rebuild diagonals and curves |
| Edge reconstruction | `nedi2x`, `cut1-2x`, `cut2-2x`, `cut3-2x`, `kl-depixelize2x`–`4x` (Kopf-Lischinski) | follow edges, slower |

There are also passes that keep the size and change the look: `vibrance`, `saturation`, `selective-warm`,
`selective-green`, `local-laplacian-clarity`, `contrast-enhance`, `adaptive-log-contrast`, `unsharp-mask`,
`high-pass-sharpen`, `scale-fx-smart-deblur` and `guestr-deblur`. Put them after the snap: a snap that follows them
takes their colours away again. `udd-cli pack <command> --help` lists every accepted name.

## Flags by command

Each flag can be repeated to build a chain.

| Command | Flags |
| --- | --- |
| `pack-art`, `pack-mobile-anims`, `pack-ec-mobile-anims`, `pack-ec-tex-aux` | `--upscale-pass` |
| `pack-texmaps` | `--upscale-64-pass`, `--upscale-128-pass` (by texture size) |
| `pack-ec-textures` | `--art-upscale-pass`; `--upscale-64-pass`, `-128-`, `-256-`, `-512-` for the land |
| `pack-gumps`, `pack-ec-gumps` | `--paperdoll-upscale-pass`, `--single-upscale-pass` (all other gumps) |

```bash
udd-cli pack pack-texmaps --ccdir /path/to/classic \
  --upscale-64-pass xbr2x --upscale-64-pass palette-snap-strict \
  --upscale-128-pass fsr-easu2x --upscale-128-pass palette-snap-expanded-16
```

To give each kind of asset its own chain, or one item a chain of its own, pass a file with `--upscale-profile`
(all these commands but `pack-ec-tex-aux`). Its format is in
[UPSCALE_PROFILES.md](../../../tools/udd-conv-cli/UPSCALE_PROFILES.md).

You can try a chain before packing: the UOCF editor previews upscale passes on the open image and copies them as
command-line text.

## Starting points

Matters of taste, not of fidelity to a client. Compare a few pictures before you repack a whole set.

| Art | Try |
| --- | --- |
| Small humanoid sprites | `xbr2x` or `bilinear2x`, then `palette-snap-strict` |
| Dithered shading | an edge-aware scaler, then `palette-dither-reinsert-checkerboard` |
| Terrain and ground tiles | `fsr-easu2x` or `xbr2x`, then `palette-snap-expanded-16` |
| Gumps and icons | `bilinear2x` or `xbr2x`, then `palette-snap-strict`; expanded only where the source is already antialiased |

## For developers

`uot-image-postprocess` holds the filters (`upscaling`) and the palette model and snapping (`palette`);
`apply_upscale_passes` in `lib/udd-conv/src/upscaling/upscale_pipeline.rs` runs a chain and pairs a filter with the snap
after it. The path is deterministic: no random dithering. Tests: `cargo test -p uot-image-postprocess palette::` and
`cargo test -p udd-conv upscale_pipeline`.
