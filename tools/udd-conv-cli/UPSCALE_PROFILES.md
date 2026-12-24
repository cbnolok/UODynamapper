# Upscale Profiles

An upscale profile tells `udd-cli pack` which image filters to run on which pictures while it packs them. Use one when a
single filter for a whole package is too coarse: to double items but not land, to brighten only the creatures, or to
treat one picture differently.

```sh
udd-cli pack pack-art --ccdir /path/to/cc --upscale-profile my-profile.toml
```

`--upscale-profile` takes a TOML or KDL file. These commands accept it: `pack-art`, `pack-texmaps`, `pack-ec-textures`,
`pack-mobile-anims`, `pack-ec-mobile-anims`, `pack-gumps` and `pack-ec-gumps`. The converter window has the same choice in
its **Assets** tab.

## Example

```toml
# Every item: double it, then sharpen its detail a little.
[art_items]
passes = [
  { filter = "xbr2x" },
  { filter = "local-laplacian-clarity", radius = 3, amount = 0.25 },
]

# Paperdoll equipment: double it without smoothing.
[gumps_equip]
passes = [{ filter = "nearest2x" }]

# One item gets its own chain.
[[overrides]]
image_type = "art_items"
id = 4000
passes = [{ filter = "nearest2x" }, { filter = "saturation", factor = 1.15 }]

# One frame of one body.
[[overrides]]
image_type = "cc_mobile_animation_frames"
family = 400
id = 12
passes = [{ filter = "xbr2x" }, { filter = "vibrance" }]
```

The same profile in KDL:

```kdl
art_items {
    pass "xbr2x"
    pass "local-laplacian-clarity" radius=3 amount=0.25
}

gumps_equip {
    pass "nearest2x"
}

override type="art_items" id=4000 {
    pass "nearest2x"
    pass "saturation" factor=1.15
}

override type="cc_mobile_animation_frames" family=400 id=12 {
    pass "xbr2x"
    pass "vibrance"
}
```

A profile is checked strictly. An unknown key, image type or filter, or a parameter the filter does not have, stops the
packer with an error that names the place.

## Image types

| Type | Pictures | `id` in an override |
| --- | --- | --- |
| `art_land` | Land tiles in the art packages | Art tile id |
| `art_items` | Items and statics in the art packages | Art tile id |
| `gumps_equip` | Paperdoll equipment | Gump id |
| `gumps_non_equip` | All other gumps | Gump id |
| `cc_mobile_animation_frames` | Classic creature and character frames | Frame index |
| `ec_mobile_animation_frames` | Enhanced creature and character frames | Frame index |
| `cc_land_textures` | Classic ground textures | Texmap id |
| `ec_land_textures` | Enhanced ground textures | Enhanced texture id |

For the two animation types, `family` in an override is the body id. Without it, the override applies to that frame of
every body.

## Which passes a picture gets

1. The last override that matches it.
2. Otherwise the passes of its image type.
3. Otherwise the `--upscale...` options of the command.

An empty list, `passes = []`, means no filter at all: the command's options are not used either.

## Order of the passes

Passes run in the order written. A filter whose name ends in `2x`, `3x` or `4x` enlarges the picture; all others keep its size.

1. Enlarge first.
2. Repair next: a palette snap, or `palette-dither-reinsert-checkerboard`, directly after the filter that enlarged.
3. Change colour and contrast last, so that the enlarging filter does not magnify the change.

## Filters

Names are the same as for `--upscale-pass`. `udd-cli pack pack-art --help` prints them all.

### Enlarging

| Filter | Sizes | Character |
| --- | --- | --- |
| `nearest` | `2x` `3x` `4x` | Hard pixels, no change of colour |
| `bilinear`, `catmull-rom` | `2x` `3x` `4x` | Smooth, general purpose |
| `lanczos3-`, `jinc2-` | `2x` `3x` `4x` | Smooth and sharper; also `jinc2-sharp`, `jinc2-sharper`, `jinc2-sharpest` |
| `fsr-easu`, `fsr-easu-rcas` | `2x` `3x` `4x` | Follows edges; the second also sharpens. Good for Enhanced art |
| `xbr`, `scale-fx`, `omni-scale`, `epx`, `kl-depixelize`, `lq` | `2x` `3x` `4x` | Made for pixel art. Good for Classic art |
| `hq2x-simple`, `hq3x-simple`, `hq4x-simple`; `hq2x-true`, `hq3x-true`, `hq4x-true` | in the name | Made for pixel art |
| `mmpx` | `2x` `4x` | Made for pixel art |
| `super-xbr2x`, `super-sai2x`, `two-sai2x`, `super-eagle2x`, `nedi2x`, `cut1-2x`, `cut2-2x`, `cut3-2x` | in the name | Other smoothing scalers |

Write the size directly after the name: `xbr2x`, `lanczos3-3x`, `jinc2-sharp4x`.

### Palette

| Filter | Effect |
| --- | --- |
| `palette-snap-strict` | Returns every pixel to a colour of the original picture |
| `palette-snap-ramp-aware` | The same, keeping to the colour ramps of the original |
| `palette-snap-expanded-8`, `-16`, `-32` | The same, with that many extra in-between colours |
| `palette-dither-reinsert-checkerboard` | Restores two-colour checkerboard shading that the enlarging filter smoothed away |

They take no parameters.

### Colour, contrast and sharpness

| Filter | Parameters and defaults | Effect |
| --- | --- | --- |
| `vibrance` | `factor` 0.3 | More colour, mostly where there is little. Try 0.2 to 0.4 |
| `saturation` | `factor` 1.25 | More colour everywhere; 1 changes nothing |
| `selective-warm` | `factor` 0.3 | Strengthens warm colours, such as skin |
| `selective-green` | `factor` 0.3 | Strengthens greens |
| `local-laplacian-clarity` | `radius` 3, `amount` 0.25 | Local contrast. The first choice when limbs merge into the body |
| `contrast-enhance` | `intensity` 0.35, `threshold` 0.08, `blur_spread` 2.5 | Contrast, leaving flat areas alone |
| `adaptive-log-contrast` | `radius` 3, `gamma` 0.8 | Evens out uneven light; a lower gamma is stronger |
| `unsharp-mask` | `radius` 1, `amount` 0.35 | Plain sharpening |
| `high-pass-sharpen` | `radius` 2, `strength` 0.18 | Sharpens fine detail |
| `scale-fx-smart-deblur` | `deblur_offset` 0.6, `deblur_strength` 0.55, `smart_deblur` 0.4 | Removes blur, made to follow `scale-fx` |
| `guestr-deblur` | none | Removes blur |

A parameter left out keeps its default. A parameter on any other filter is an error.

## Starting point for creatures

This chain doubles Classic creatures and sets their limbs apart from the body:

```toml
[cc_mobile_animation_frames]
passes = [
  { filter = "xbr2x" },
  { filter = "local-laplacian-clarity" },
  { filter = "vibrance" },
]
```
