# The Enhanced Client's water and terrain drawing

How the Enhanced Client (EC) composes water, terrain coverage and static-terrain items, traced in its executable: stages,
texture transforms, coordinate streams, coverage bytes, layer order, camera and color domain. Dynamapper implements these
rules; the last lines of each section say where, and [Not established](#not-established) lists what the trace leaves open.

- Executable: the standard client's `UOSA.exe` 4.0.102.3, SHA-256
  `5a5e9dc536c836d1bf10b6f86bb88f61a6ae078f519d4060d3bc47aecbebad50`. Every address belongs to that build.
- The analysis is static. The decompiler drops register arguments and mistypes some floats, so stage constants, source
  bindings and append orders below were read in the x86 disassembly.
- The later study [uosa_terrain_layers.md](../client_research/ghidra-terrain-layers/results/uosa_terrain_layers.md) binds
  every terrain layer class to its stages.

## Reproducible search

The PE, Ghidra and query helpers are described in [docs/client_research](../client_research/README.md). Start from the
material names in the data, not from a guessed address: material 5 of `TerrainDefinition.uop` names
`UOWaterTerrainLayer`, shoreline item 6038 of `tileart.uop` names `UOWaterShader`.

1. `strings -t x UOSA.exe` finds `UOWaterShader` at file offset `0x8a0538` and `UOWaterTerrainLayer` at `0x8a08c4`.
2. `VA = section_VA + file_offset - section_file_offset` (`objdump -h`). `.rdata` starts at file offset `0x813000`, VA
   `0xc13000`, so the string is at `0xca0538`. Adding `0x400000` works for these sections only; it is no PE rule.
3. Search `.text` for the little-endian address (`38 05 ca 00`). A match is a candidate reference, not a function entry:
   disassemble from a known entry, or plausible nonsense comes out.
4. The reference at `0x59b8e3` is in the constructor `0x59b8d0`, which installs vtable `0xcb46bc`. Its slot `+0xa0` is the
   draw method `UOWaterShader::SetupTextureStages`, `0x59bbd0` to `0x59d004`.
5. The terrain name's reference at `0x4616e9` leads through the factory to constructor `0x460190`, vtable `0xca0a5c` and
   draw method `0x5988a0` (slot `+4`), which sets up the same bump and environment operation.
6. Other vtables come from the MSVC type descriptors through their complete-object locators:
   `.?AVUOTerrainDefinitionBinaryFactory@@` at `0xde6d3c` (vtable `0xca5e14`; its slot `+0x04`, `0x845b04`, calls the
   reader `0x845c25`) and `.?AVUOTerrainShader@@` at `0xdeeea8` (vtable `0xcb4534`; slot `+0x1c` is the pass count,
   `+0xa0` the per-pass layer driver).

## What the item drawing method establishes

| Source | Image of material 5 and item 6038 | Role |
| --- | --- | --- |
| 0 | 1000013, `water_alpha` | Bump: displaces the lookup of source 2 |
| 1 | 2000051, `water` | Surface for hardware without the bump stage; it also defines the item's image window |
| 2 | 1000017, `cube3` | Surface, sampled after the displacement |
| 3 | item-specific, optional | [Fourth stage](#fourth-source-operations) |

- `cube3` is an ordinary 256x256 2D DDS without cubemap caps. A name proves no cubemap and no reflection pass.
- The engine names the integer parameters `Technique` (`0x45db3b`) and the floats `Tweaks` (`0x45dbe6`), attached as
  extra data; the draw method looks them up at `0x59bd0c` and `0x59bd76`. They are `technique` and `tweaks` in our tileart
  reader, `techniques` and `tweaks` in the TerrainDefinition one.
- Source 0 is bound at `0x59be80`-`0x59be8d`. Its color operation is `0x16` (22, `D3DTOP_BUMPENVMAP`) at `0x59bead`, with an
  identity bump matrix.
- Source 2 is bound at `0x59c289`-`0x59c2a3`, after the bump stage, and modulated by the diffuse light. Its default
  coordinate generation is `0x30000` (`0x59c3b9`), `D3DTSS_TCI_CAMERASPACEREFLECTIONVECTOR`.
- The capability branch at `0x59be2a`/`0x59be48` sends weak hardware to `0x59c6b7`, which uses source 1. Sources 1 and 2
  are never blended.
- **Alpha does not come from the reflection.** The bump stage (`0x59c1e3`-`0x59c283`) selects the texture's alpha
  (`ALPHAOP=2`, `ALPHAARG1=2`) and the reflection stage (`0x59c418`-`0x59c437`) keeps the current one (`ALPHAARG1=1`). So
  without a fourth stage the alpha is the bump map's.
- Terrain's texture vector holds its generated coverage first, so its positions are the serialized ones plus one.

State names were checked against Microsoft's
[texture operations](https://learn.microsoft.com/en-us/windows/win32/direct3d9/d3dtextureop) and
[coordinate generation](https://learn.microsoft.com/en-us/windows/win32/direct3d9/automatically-generated-texture-coordinates).

### Technique and Tweaks

Technique[0] selects the coordinates of source 2: 0 the reflection vector, 1 and 2 explicit streams
([below](#technique-2-selects-an-owner-specific-stream)). Technique[1] selects the fourth stage. Tweaks[0..2] is the scroll
velocity of the bump UV, Tweaks[2..4] the one of the fourth source. Terrain materials:

| Material | Technique[0] | Technique[1] | Tweaks[0..2] |
| --- | ---: | ---: | --- |
| 5 water | 0 | 1 | -0.01, 0.0 |
| 10 lava | 1 | 2 | -0.0075, 0.0 |
| 49 acid | 2 | 1 | -0.012, 0.0012 |
| 53 stars | 0 | 2 | -0.02, -0.015 |
| 70 swamp | 0 | 3 | -0.005, 0.0025 |

Item 6038 has zero Tweaks of its own, so an item that shares a terrain material's images takes the terrain's velocity in
Dynamapper, which avoids a visible border between land and static water. That the client's clocks agree is not proven.

## Texture transforms and unsigned bump sampling

Each source gets a transform with zero translation and rotation, scale `1 / texture_repetition`, pivot (0.5, 0.5) and mode
2: the first at `0x45dfe2`-`0x45e099`, the others at `0x45e527`-`0x45e59f`. The binder `0x58dfc0` calls the builder
`0x692760` (mode 2 starts at `0x69279a`) and `0x58e0c0` copies the affine rows into a `D3DTTFF_COUNT2` matrix:

```text
u_out = u_in / repetition + translation_x
v_out = 1 - v_in / repetition - translation_y
```

- **A reflection vector multiplies the constants.** The copier puts them in the matrix's **third** row
  (`0x58e12e`-`0x58e14d`) and leaves the fourth row zero. A set of two coordinates has 1 as its third component; a
  generated reflection vector R has its own, which depends on the other two because R has unit length. Until
  2027-01-01 the shader added 1 instead. In `ec_liquid_environment_uv`:

  ```text
  u_out = R.x / repetition
  v_out = R.z - R.y / repetition      R.z = sqrt(1 - R.x² - R.y²)
  ```

  R.z is 1 at the reflection's centre and less away from it. This moves the bright patch of the swamp and the sea to
  where the client's screenshots have it: the correlation of the luminance over the water rises from 0.07 to 0.98 in the
  swamp and from 0.05 to 0.82 at sea
  ([evidence](../client_research/ghidra-terrain-layers/README.md#liquid-coordinates-and-filters)).
- There is no `reflection.xy * 0.5 + 0.5`: the reflection vector enters this transform as it is, with all three
  components. A bump source's scroll changes the translation, before the vertical reversal.
- **Addressing.** Source 2 is forced to mode 3 at `0x59c28d`; `0x58dfc0` passes the bits to `0x74d4e0`. By the
  initialization at `0x756b38`-`0x756b72`, mode 0 clamps both axes and mode 3 wraps both. Item masks of repetition 1 clamp;
  the loader wraps other repetitions, or a set bit 3 of its geometry flags.
- **The bump map is unsigned.** Images 1000013 and 1000017 are DXT1, not DuDv formats; the red and green of 1000013 span
  107-181 and 109-178. With the identity matrix the sampled RG is added as it is. Expanding it as `RG * 2 - 1` is wrong.

Microsoft's [bump formulas](https://learn.microsoft.com/en-us/windows/win32/direct3d9/bump-mapping-formulas) and DXVK's
[fixed-function fragment shader](https://github.com/doitsujin/dxvk/blob/master/src/d3d9/shaders/d3d9_fixed_function_frag.glsl)
agree: the previous stage's XY goes through the matrix without a signed expansion.

The loaders give no signed format either. The ordinary `D3DXCreateTextureFromFileInMemory` thunk `0xb63ba8` is called at
`0x771c8d` in `0x771af0`, from `0x770b90` (NiSourceTexture; `0x774a80` is NiSourceCubeMap). It rejects an input outside the
signed bump formats when pixel preference 4 asks for them, and never reinterprets a DXT1 file. The Ex thunk `0xbd65f6`
(IAT `0xc13504`) has one caller, `0xaecd2e` in the scratch loader `0xaecc3d` (one mip, `D3DPOOL_SCRATCH`). Which branch the
water textures took at run time was not observed.

## Fourth-source operations

The item method branches on Technique[1] at `0x59c479`:

| Technique[1] | RGB | Alpha | Code |
| --- | --- | --- | --- |
| 1 | current x texture | texture alpha | `0x59c59f`-`0x59c623` |
| 2 | texture x texture alpha + current x (1 - texture alpha) | current alpha | `0x59c506`-`0x59c58f` |
| other | current + texture | texture alpha | `0x59c489`-`0x59c623` |

- Its stages begin at `0x59c43c`. Tweaks[2..4] gives the source's translation (`0x59c44f`-`0x59c474`). The branches for
  weak hardware start at `0x59c8ec`.
- The state setter `0x74c260` preserves ECX and EDX: `0x59c609` sets ALPHAOP (4) to SELECTARG1 (2), then
  `0x59c61c`-`0x59c623` set ALPHAARG1 (5) to TEXTURE (2). Do not derive the alpha from the RGB operation.
- "Other" also sets property flag bit 0 and writes a time-dependent value to the alpha property's byte `+0x1a`
  (`0x59c48f`-`0x59c4e3`). Its meaning and waveform are not traced, and Dynamapper does not reproduce it.
- Item 6038 has zero Technique, so its sparse fourth image is added to RGB and gives the item's alpha: the coverage is
  authored per item. 6038 uses image 6038 there, 6057 uses 2100014; the first three sources have `uv_set=1`, the fourth
  `uv_set=0`. The same number in an item's legacy or enhanced block is another physical image.

`ec_item_liquid.wesl` composes this stage for the items that share a terrain material.

## Local UV construction is separate from the texture transform

- `0x45e1e4`-`0x45e1f8` copies tileart's `uv_set` into the low flag byte of the shader map, and `0x58dfc0` passes it on as
  `D3DTSS_TEXCOORDINDEX` (cache field `+0xe8` = `0xbc + 11 * 4`). It is a coordinate-set index, not a flag or a role.
- The local set is already reversed: the camera quad `0x45a080` writes (0,1), (1,1), (0,0), (1,0) at `0x45a364`-`0x45a3c6`,
  and the image-window builder `0x459b00` writes `1 - image_y / image_height`. The collector `0x45cd80` copies these pairs
  and adds the item's position to the separate world-plane pairs (`0x45d7b2`-`0x45d8b0`). So a local V enters the transform
  as `1 - v`, and its second reversal gives the authored mask back. The world convention there flips every shoreline.

The packed map confirms the orientation: over the 29x29 cells around the coast at map 0 (1445,1790), the mean difference
between the alpha edges of neighbouring masks is 0.005164075 as authored and 0.022726467 reversed, the lowest of all eight
rotations and reflections. `compare_mask_edges.py` repeats it ([how](../client_research/water/README.md)).

## Active liquid sources can agree while fallback masks differ

Acid border items (11778, 11786, 11809, 11816; map 0 around (6512,464)) have these block-0 sources:

| Sampler | Source | Repetition | UV set |
| --- | --- | ---: | ---: |
| 0 | 1000012, lava normal | 12 | 1 |
| 1 | item-specific 1011778 / 1011786 / 1011809 / 1011816 | 1 | 0 |
| 2 | 2000490, acid surface | 8 | 1 |
| 3 | item-specific coverage 11778 / 11786 / 11809 / 11816 | 1 | 0 |

- The normal branch uses 0 and 2. Requiring sampler 1 to equal material 49's fallback (2000490) rejected these items and
  drew blue water in the acid.
- An item therefore joins a terrain material either by all three images, or by images 0 and 2 with equal repetitions,
  Technique[0] and Tweaks[0..2] (`source_liquid_payload_for_item`). The images alone are not enough: materials 168 and 169
  have acid's images and scroll at `[-0.1, 0.01]`; acid is `[2,1,0,0]`, `[-0.012,0.0012,0,0]`.
- Graphic 8612, 54 times in that place, is flagged `NoDraw` (`0x200000000`) and its art is image 8600 `NO_DRAW` (65x65, black
  with green lettering). Drawing and picking skip that flag.

## Terrain coverage is generated from neighboring material ownership

The loader `0x461800` builds the layer (`0x4616e0`), calls the coverage generator `0x461060` at `0x461845` and appends its
image through layer slot `+0x10` at `0x461909`. Only then does it load each serialized source (`0x4613b0`) and append it at
`0x461965`. So vector index 0 is the coverage and the material's sources follow at 1, 2 and 3.

In the normal water branch `0x59925b`-`0x5993c2` binds index 0 after the bump and surface stages and selects its alpha,
keeping the current RGB (COLOROP=SELECTARG1, COLORARG1=CURRENT, ALPHAOP=SELECTARG1, ALPHAARG1=TEXTURE).

### Coverage exponent, edge tests and byte conversion

The reader `0x845c25` reads the name, the material id and three floats; the stores at `0x845cde`-`0x845cf5` put the id at
`+0x30` and the floats at `+0x34`, `+0x38`, `+0x3c`. The one at `+0x38` is the coverage exponent `b`
(`TerrainDefinitionEntry.coverage_exponent`). It is independent of the repetition and of Tweaks. `0x461060` writes one
byte per cell of the 32x32 chunk, the same in all four channels:

| The requested material | Byte |
| --- | --- |
| owns the cell | 255 |
| otherwise owns at least one cardinal neighbor | trunc(255 x 0.949999988079071^b) |
| otherwise owns at least one diagonal neighbor | trunc(255 x 0.6000000238418579^b) |
| otherwise | 0 |

- The bases are doubles at `0xd05278` and `0xd05270`, the multiplier at `0xd04ef0`; `0xbd6860` is the power function (x87
  path `0xbd690a`). Both conversions **truncate** (`OR 0xc00`, `fistp`), whatever the decompiler's `ROUND` says.
- `b <= 0` gives zero neighbor bytes: binary ownership.
- For positive `b`, a cell on the chunk's edge counts as owned only if the cell across the edge is owned too; at a corner
  all three outer cells must be. The neighbor expansion then reads that 32x32 field only, horizontally for `0 < x < 31`,
  vertically for `0 < y < 31`, diagonally with both. It neither clamps nor looks across the chunk's edge.

| Material | b | Cardinal / diagonal byte |
| --- | ---: | --- |
| 5 water | 0 | 0 / 0 |
| 49 acid | 1 | 242 / 153 |
| 10 lava | 5 | 197 / 19 |
| 70 swamp | 0.15 | 253 / 236 |

The sparse acid variants 168 and 169 have `b=5`: equal images do not make two layers equal.

### Layer order and coverage coordinates

- The builder `0x461ae0` sorts the layers (call at `0x462993`, comparator `0x5996d0`) by the signed key of their slot
  `+0x08`, ascending. The key is the material id (setter `0x4600e0`), and for water **1000 x the material id** (setter
  `0x4601e0`). Getter `0x4600d0` returns `+0x04`; `0x46181f`-`0x46182f` supplies the definition's own id. Sorting by raw id,
  by water flag or by texture is wrong.
- `0x596c80` caps the passes at **49**. `0x596ce0` picks the entry (`+0x38`) and passes the pass index to the layer.
- **Pass 0 has no coverage.** Water tests the index at `0x59919c`. The default layer's body `0x5974f0` (and `0x597b50` on
  weak hardware, both called by `0x597210` through slots `+0x40` and `+0x44`) tests it at `0x5979f0` and takes the diffuse
  alpha in pass 0, the coverage alpha later.
- The mesh writes `(world_x, -world_y)` to one stream and the chunk-local `(x/32, y/32)` to the other
  (`0x461fde`-`0x4620f3`), without a half-texel offset. The coverage uses the second, clamped, without a transform.
- The filter of the coverage follows `b`: point for `b == 0`, bilinear without mips otherwise (`0x4618d7`-`0x4618fd`;
  binder `0x58e021` to `0x74d530`; triples at `0xe16648` and `0xe16654`, written by `0x756990`). The state cache `0x74c390`
  counts slots from zero, and the flush `0x74c6df` maps slots 4, 5, 6 through `0xda8658` to MAGFILTER, MINFILTER,
  MIPFILTER (5, 6, 7) for `SetSamplerState` (device slot `+0x114`).

Some chunks need many layers: the interior of the one with swamp (1872,2416) has 15, the bridge (2834,987) 9, lava
(5744,2928) 5, acid (6512,464) 3. A compositor that keeps a handful of neighbors cannot draw the swamp.

To model a chunk's bytes without the renderer, export it with the example `inspect_ec_terrain_coverage` and run
`docs/client_research/water/terrain_coverage.py` ([commands](../client_research/water/README.md)). The renderer does it in
`land/coverage.wesl`; how it caches the result is in [the stack cache note](ec_terrain_stack_cache.md).

### Signed world coordinates

- The terrain builder appends `(map_x, -map_y)` to stream 0 at `0x461e80`-`0x461ed5` and the other corners through
  `0x461fdd`. The sign is a subtraction from zero, not an image flip. The chunk's placement `0x462fb0` stores the negative Y
  in its geometry origin too (`0x46308a`-`0x4630ac`, floats that the decompiler types as integers).
- Items use the same axes: the position setter `0x4598d0` keeps the map X/Y at `+0x4c/+0x50` and builds X and Z from X and
  negative Y (`0x45999b`-`0x4599e7`). `0x459b00` makes the world pairs from the local geometry, X minus 0.5 and Z plus 0.5
  (`0x459f2d`-`0x45a058`), and the collector adds the translation. The camera quad's variant `0x45a930` adds X and negative Y
  at `0x45a969`-`0x45a99f`.

Bevy's world Z is the positive map Y, so our shared liquid sampler converts to `(x, -z)` before the transform. With
repetition `r` and translation `(tx, ty)` the wrapped domain is `(x/r + tx, y/r - ty)`. Solid terrain samples positive map
coordinates and needs no reversal.

### Technique 2 selects an owner-specific stream

The item's jump table `0x59d008`, indexed by `Technique[0] - 1` at `0x59c2a8`-`0x59c2bb`, leads to `0x59c2c2` (1: the source's
own UV set) and `0x59c322` (2: TEXCOORDINDEX set to zero, `0x59c334`). Terrain's table `0x5996b4` leads to `0x598f01` and
`0x598f20` (zero written at `0x598f2c`).

| Input | Terrain | Item ground |
| --- | --- | --- |
| Stream 0, chosen by Technique 2 | signed world `(x,-y)` | local art `(u,1-v)` |
| World stream of the liquid sources | signed world `(x,-y)` | signed world plane |
| Generated coverage | chunk-local `(x/32,y/32)` | none |
| Reflection | camera-space reflection vector, XYZ | the same |

Acid item 11778 (`[2,1,0,0]`) shows the difference: sharing material 49's images must not replace its local stream 0 with
the terrain's.

## Liquid filtering and original sampler state

`0x58e021` takes the filter index from `(map_flags >> 8) & 0xf`: 0 is point, 1 linear, both without mips.

- Terrain sources: `0x4613b0` starts from `0x3100` (`0x4613dd`) and applies `(flags & 0xf1ff) | 0x3100`
  (`0x461590`-`0x46159c`), so linear and wrapping.
- An item's first source: linear when any of the low-word masks `0x10000000`, `0x200`, `0x10` or the high-word mask `0x20` is
  set (`0x45df69`-`0x45dfc2`), otherwise point.
- An item's other sources start from `0x3100` too, but the authored-source branch clears the filter with `AND ECX,0xf0ff` at
  `0x45e231`: point. Do not read their filter from the constructor.

Dynamapper filters every liquid source, in every style and whatever Texture Smoothness is (since 2027-01-01): the
terrain's as the client does, the item water's and the foam's unlike it, because a pool of land and item water would
otherwise show a border. Before, Enhanced read the bump unfiltered, and each of its texels showed as a diamond of several
pixels. The snow's bump and environment maps (`sample_ec_bump_environment`), which the client filters as the terrain's
liquids, are always filtered too.

In our sampler (`ec_liquid_sample`, for land and items) colors and bump data are interpolated as the encoded values,
wrapped borders of a packed image need explicit taps inside its slot, and unit masks clamp. The ignored GPU test
`liquid_sampling_gpu_preserves_data_and_source_edges` runs the composed WESL for these cases.

## Reflection generation and missing vertex normals

The reflection coordinates are made **per vertex**, by the fixed-function pipeline, and the meshes have no normals:

- `UOWaterShader`'s pass entry (slot `+0x28`) `0x749ea0` dispatches to the pass (vtable `0xcd396c`, slot `+4`) `0x7453d0`. The
  pass constructor `0x746290` leaves the shader fields empty and the water constructor only attaches stages through
  `0x745170`. The branch `0x7455cf`-`0x7455f3` then calls `SetVertexShader(NULL)` (device slot `+0x170`) and selects the
  vertex format through `0x58e230` or `0x58e270`.
- Terrain creates its geometry with `0x688710` at `0x4625c4`, with a zero normal pointer (`0x4625b4`, `0x4625bf`; geometry data
  `+0x24`). Items go `0x45cd80`, `0x45ccc0`, `0x66c260`, `0x67f7e0` and pass zero at `0x67f7f2`.
- The format builder `0x76d1b0` adds `D3DFVF_NORMAL` (`0x10`) only for a nonzero pointer, and the upload `0x76d270` copies
  normals only then. The CPU normals used for the terrain's vertex colors are not an uploaded stream.

With a zero normal `reflect(normalize(view_position), normal)` is `normalize(view_position)`, as Wine's
[fixed-function generator](https://github.com/wine-mirror/wine/blob/master/dlls/wined3d/glsl_shader.c) and DXVK's
[vertex shader](https://github.com/doitsujin/dxvk/blob/master/src/d3d9/shaders/d3d9_fixed_function_vert.vert) compute it.
So the shader takes the XY of the normalized view position at the vertices and interpolates it without normalizing again
in the fragment, where the third component follows from the unit length. Reflecting about an assumed upward normal per
fragment is wrong in direction and interpolation.

## Static terrain materials and native item masks

`UOStaticTerrainShader` (constructor `0x595680`, vtable `0xcb446c`, draw method `0x595a00` at slot `+0xa0`) is a material of four
sources. In the normal branch (`shader+0x38 == 0`, more than three stages):

| Stage | Input | Operation |
| --- | --- | --- |
| 0 | source 1 | keep its RGB in `D3DTA_TEMP` |
| 1 | source 2 | select its alpha, keep the current RGB |
| 2 | source 0 | `BLENDCURRENTALPHA` of its RGB over TEMP |
| 3 | source 3 | multiply RGB by the diffuse light; alpha is texture alpha times diffuse alpha |

So the RGB before lighting is `mix(source1.rgb, source0.rgb, source2.a)`, and source 3 is the coverage. Without source 3 the
alpha is the diffuse one, not source 2's. Weak hardware uses source 0 with source 3's coverage.

**The source order is 1, 2, 0, 3**, which the decompiler hides: the binder `0x58dfc0` takes the source in EAX, the UV set in
ECX and the stage on the stack. `0x595a00` keeps sources 0, 1, 2, 3 at `[esp+0x30]`, `[esp+0x18]`, `[esp+0x1c]`,
`[esp+0x10]`. At call `0x595b71` the push before it makes `[esp+0x1c]` source 1; `0x595c88` loads source 2, `0x595de7` source
0, `0x595faa` source 3. Test it with sources of different RGB and alpha: a positional guess also looks plausible.

Lava crust items 12937, 12941, 12943 and 12949 are the example. Sources 0 and 1 are the same grey rock (2000103,
`Lava_Grey`, repetition 4, UV set 1), sources 2 and 3 item-specific 64x64 `mask_lava` images (repetition 1, set 0). Drawing
source 0 alone gives grey rectangles.

The auxiliary array **pads** native texels into the top left of its 256x256 layers (`pad_aux_rgba`); it does not resize them.
Read as resized images, the masks fall into the transparent padding.

### Authored crust geometry and edge treatment

Art-owned EC surfaces flagged `Rotated` are drawn on the client's camera quad ([below](#original-camera-and-height-domain))
with its overlap margin, in the default isometric view. Perspective and rotated views keep the horizontal cell.

- The Enhanced and KR-like styles fade the coverage by up to 1.5 screen pixels at the quad's edge, kept inside that margin.
  This is our styling, not the client's. The margin is about 1.3 pixels at zoom 1 and narrows as the view zooms out: a fade
  of 1.5 pixels at every zoom reached into the cell and drew stripes over Britain's walkway tops from zoom 4 out
  (2026-12-08).
- The fade belongs only where that quad is drawn. Other EC surfaces have no margin, and a fade there showed the land and
  items under a floor along every cell edge (Britain's shop floor, items 1309-1312).
- Do not turn all liquid quads to the camera: camera-facing background water covered parts of the bridge stairs under our
  depth model, and a global depth replacement broke the order of walls and stairs. Both were tried and removed.

## Original camera and height domain

- The camera constructor `0x471580` builds a row-major matrix equal to `Rz(pi/2) * Rx(pi/4 - 0.001) * Rz(0.05)`; its columns
  are direction, up and right. `0x668f10` multiplies its stack matrix by the one in EDX: the reverse order gives a plausible
  but wrong basis. `0x459b00` transforms camera-plane `(0, up, right)` with it, which confirms the storage order.
- The camera stands 10 units back along the direction column (update `0x470180`). Orthographic zoom changes the frustum, not
  this distance.
- A map position is `(mapX, 0, -mapY)`. Item placement `0x4598d0` adds the raw height times `0.12856454` along the camera's
  **up**, plus `(0.5, 0, -1.5)`. Terrain (`0x460650`) uses the same height vector with a small priority shift along the
  direction. So height moves a thing up the screen without the depth change of our world-Y relief.
- An item with flag `+0x3c & 4` (tileart `Rotated`, bit 34) gets the camera quad `0x45a080`: `(right, up)` corners
  `(0.707105,1.4742099)`, `(1.4742099,0.707105)`, `(-0.06,0.707105)`, `(0.707105,-0.06)` with UVs `(0,1)`, `(1,1)`, `(0,0)`,
  `(1,0)`. They include a small overlap. It is not a billboard of any size and not a NIF mesh.

`ec_liquid_camera.wesl` rebuilds this view for the reflection in the default orthographic view, with the client's distance
of 10. Perspective and rotated free cameras use their own view.

### Ordinary sprite windows and legacy artwork

`UOTileArt::BuildSpriteDescriptor` (`0x4592e0`; the name is probable) chooses the window:

| Branch | Mode | Window and scale |
| --- | ---: | --- |
| explicit legacy | 0 | the legacy image, window and scale |
| `UseNewArt` (`0x80000`) | 1 | the world-art window with 1 added to its end coordinates; 44x44 without world art |
| enhanced tile art | 2 | the legacy scale x `0.6666667`, the legacy window ends x 1.5 |

`0x45a080` passes the scale (descriptor `+0x44`) to `0x459b00`, which uses `0.021427423` world units per scaled source pixel
on **both** camera-plane axes. The horizontal offset is `offset_x * scale * 0.021427423`, the bottom one
`-offset_y * scale * 0.021427423`; the opposite corners add the rounded scaled width and height. So a sprite is camera-plane
geometry with square pixels, not an upright card, and its raw Z is a separate shift of `0.12856454` per unit. Neither value
is a collision height.

Dynamapper's projection matches this with a vertical lens of sqrt(3) and 1/44 world Y per legacy pixel against sqrt(2)/44
in the horizontal plane; a unit of Z is 4/44 world Y, the client's four legacy pixels. Two matched legacy oaks confirmed the
aspect ([static height calibration](static_height_calibration.md)).

The EC references of 2026-10-26 in `docs/images/ec_reference/` show **classic object artwork**, as the user confirmed.
Compare them with Classic art over EC land; another tree or roof with the EC art is not a selector defect.

## Texture color domain: direct sampler-state evidence

The client filters, blends and writes **encoded** RGB, without any sRGB conversion:

- The texture-stage flush `0x74d9f0` sets the sampler state in `0xda8680` to zero for every bound texture. The table at
  `0xda8658` holds the sampler enums 1 to 13 and `0xda8680` is 11, `D3DSAMP_SRGBTEXTURE`.
- The pass binder `0x745640` calls the sampler groups' flush `0x74c6a0` first and the texture stages' flush after it, so the
  zero is final. It also clears render state `0xc2` (194, `D3DRS_SRGBWRITEENABLE`) through device slot `+0xe4`.

So the EC page and auxiliary arrays are `Rgba8Unorm` (or `Bc7RgbaUnorm`), liquids and static terrain blend encoded values, and
the finished RGB is converted to linear once (`texture_color_rgb`) before our lighting and postprocessing. The Classic page
arrays stay `Rgba8UnormSrgb`; a value read from an sRGB atlas is encoded again first (`texture_data_rgb`). Alpha is linear in
both. Do not hide a mismatch here with a tint.

## Direct item water without a terrain proxy

61 surface items use `UOWaterShader` without a matching terrain material: 4651..4654, 5701 and the sparse blood variants within
7367..7442 (that range holds other families too). They draw their own sources 0, 2 and 3 (`ec_item_surface/water.rs`,
`ec_item_water.wesl`); source 1 alone is the old hardware's picture. All 61 have zero Tweaks, so blood lies still. Texture
coordinate modes other than Technique[0] 0, 1 and 2 are refused.

- **Ordinary windows** (`0x459b00`) divide source pixels by the full size of the primary image, and our atlas is trimmed.
  Sampling the support maps over quad-local 0..1 shrank blood 4651. The right UV is
  `authored_uv = (ec_start + quad_uv * native_slot_extent) / primary_source_extent`. The primary size comes from
  `metadata/water_primary_extents.bin` of `tex_aux_ec` ([format](tex_aux_ec_coverage.md)); never take it from another map.
- **`Rotated` items** (`0x45a080`) have literal unit UVs, also when the art is trimmed. Item 7379, a 64x28 crop of a 64x64
  image, must sample its whole fourth image.

## Not established

- The alpha property's threshold waveform of the default fourth stage.
- That item and terrain water share one clock in the client.
- The upload format the water textures really got at run time.
- Pixel parity: our terrain LOD and reconstructed item quads triangulate differently from the client, and no matching
  client screenshot of blood exists.
- Whether [nifly](https://github.com/ousnius/nifly) and [NifSkope](https://github.com/niftools/nifskope), which the user
  suggested for inspecting the client's NIF files, read this client's NIF version and custom blocks.
