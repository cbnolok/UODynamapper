# EC hue palettes, sprite hue masks and item shader families

How the Enhanced Client (EC) colours a hued sprite, where the hue strips come from, which item shader families its
`tileart.uop` really reaches, and how to check each. All three are settled; the client's `UOSprite.psh` formula below is
what `shaders/world/art/hue.wesl` implements.

## Palette source

- `udd-cli pack pack-hues --ecdir <EC> --output <packages>/hues.uddp` packs the EC colours. With `--ccdir` too, the
  Classic `hues.mul` wins, so give the EC folder alone for the EC colours.
- The renderer hues only when `hues.uddp` is in its package folder: a preview without it cannot test hues.
- The official archive is `Hues.uop`. Its bitmaps are 256x2: row 0 is the gradient, row 1 a solid preview swatch. Reading
  row `height / 2` therefore gives flat recolouring without sprite detail.
- In the fp client all 3,000 converted 256-pixel strips equal the rows of `build/hues/hues.dds` exactly in RGBA bytes.
  `cargo run -p uocf-devtools-cli --example inspect_ec_hues` exports the bitmaps and the native atlas to repeat this.
- The 32 colours of a Classic hue ramp linearly by default, as in EA's atlas (`HueRampMode`);
  `--hue-ramp flat` keeps blocks of 8 texels.

## The client's sprite hue

`Shaders.uop` holds plaintext `data/shaders/uosprite.psh` and `.vsh`, not only compiled programs. The name hash of the
pixel source is `0xa2e9963e6d9a7e50`. The standard EC and fp shader archives share SHA-256
`11ec3cdb361812a321835dd898b3b042476149e0a5823be914db4cbe6b029920`. The rule:

- Source 0 is sampled at the sprite UV. With a nonzero hue, its **encoded red** picks the position in the hue strip, over
  `255/1024` of the 1024-square hue atlas. The shader's comment says "luminance", but the expression reads red.
- The hue's alpha multiplies the sprite's alpha.
- With `HAS_HUEMASK_TEX`, the **alpha** of source 2 mixes the original colour and the hued one. Without it the hue
  replaces the whole sprite. On an unhued sprite the mask does nothing; it is never coverage, normal detail or foam.
- The vertex RGB modulation is a separate operation of that shader.
- `UOSpriteUI.psh` uses `256/1024`; do not take the world formula from it.

Our art atlas is sRGB, so the shader has to recover the encoded red before the lookup and keep the mask's alpha linear.

In `UOSA.exe` (4.0.102.3, SHA-256 in [the water trace](ec_original_water_code.md)):

- `UOSpriteShaderHLSL`: constructor `0x593ba0`, vtable `0xcb425c`. Its setup `0x593fd0` calls `0x593b30` for
  `UOSprite.psh` and `0x593ad0` for `UOSprite.vsh`.
- Vtable slot `+0x1c` (`0x5940e0`) reads shader-map elements 0 and 2 and the base map, binds them at object offsets
  `+0x120`, `+0x140`, `+0x160`, sets presence values at `+0x180` and `+0x1a0`, and clears render state 194
  (SRGBWRITEENABLE).
- The effects shader has separate constructors: FFP `0x58e350`, HLSL `0x58ec40`. `0x41df40` is a procedural quad builder
  that selects `UOEffectsShader` with texturing, alpha and vertex-colour properties. Its decompilation has unresolved
  register and stack arguments, so it does not show who owns a shoreline.

## Item shader families in `tileart.uop`

Block 0 (the EC art) of the fp client's 40,426 tileart entries reaches three families only:

| Shader | Owners | Texture refs per sampler |
|---|---:|---|
| `UOSpriteShader` | 14,626 | 0: 14,625; 1: 11,563; 2: 347 |
| `UOStaticTerrainShader` | 341 | 0/1/2: 341 each; 3: 311 |
| `UOWaterShader` | 322 | 0/1/2: 322 each; 3: 190 |

- None names `UOEffectsShader` or an unknown shader. Effects come from the effect definitions, not from these samplers.
- The 347 sampler-2 refs of sprites (300 distinct paths) are the hue masks above.
- 37 unnamed block-1 materials and the sprite materials of blocks 1 to 3 are other art sets, not extra EC layers.
- A block counts as a material only with `has_texture=1`. A nonzero block marker alone also counts blank blocks.
- The counts belong to that bundle. Count again with `ec_research --client <client> items --summary`
  ([how to run it](../client_research/water/README.md)).

## Sprite mask crops and auxiliary coverage

`dynamapper/src/render/assets/ec_item_surface/hue_mask.rs` crops each mask by the art slot's native extent and tilemeta's
trimmed source origin (`ec_start_x/y`), undoing the atlas upscale. The art is trimmed, so a mask read with quad-local
0..1 would be shifted. In the originals (fp client) the base and mask images have the same size for all 312 owners that
have both.

In the packages of the canonical client (`_Ultima Online Enhanced`), 11,673 sprites are admitted and all 340 declared
masks resolve, as 313 distinct crops. Nine of them sample the client's magenta `missing.tga`, because `Texture.uop`
lacks their images: 2003211, 2003212, 20003979, 20004038 and 20004039
([how absent sources are packed](tex_aux_ec_coverage.md)). No other id is guessed for them and no KR image stands in.

Places on map 0 that show masked hues:

| Items | Near | Hue |
|---|---|---|
| Flowers 3211, 3213 | (7038,391) | 40, 30 |
| Vines 3308, 3309 | (7064,726) | 1175 |
| Chairs | (6404,2600) | 1157 |

Tools (cargo examples): `find_hued_statics` of `udd-conv-cli` scans a map for hued statics, and its
`inspect_ec_sprite_hue_crops` repeats the runtime's own gates and says why a declared mask is unavailable.
`inspect_ec_texture_extents` of `uocf-devtools-cli` checks that images exist and their sizes, without exporting pixels.
