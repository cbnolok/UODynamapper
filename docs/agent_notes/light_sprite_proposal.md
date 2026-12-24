# Light sprites as the Enhanced and KR clients draw them

The trace of how both clients place and draw their light sprites, the census of the data, and what is still uncertain.
Dynamapper draws them from the clients' data: KR-like and Enhanced since 2026-11-12, UOD-Painterly since 2026-11-14
(33fa5dd4). Classic draws `light.mul`. How the renderer does it is in
[CLIENT_NIGHT_LIGHTING_AND_SHADOWS.md](../dev_wiki/rendering/CLIENT_NIGHT_LIGHTING_AND_SHADOWS.md#light-sprites); the package
entries are in [UDDP_FORMATS.md](../dev_wiki/UDDP_FORMATS.md) sections 2.3 and 9.

Evidence: the KR atmosphere research P3.3
([uokr_atmosphere.md](../client_research/ghidra-kr-atmosphere/results/uokr_atmosphere.md)) and two scripts in
[`ghidra-kr-atmosphere/`](../client_research/ghidra-kr-atmosphere/README.md): `LightSpriteProbe20261112.java` traces both
binaries in Ghidra, `light_sprite_census.py` counts the data of section 3. KR addresses are in `UOKR.exe` 2.58.0.6, EC
addresses in `UOSA.exe` 4.0.102.3.

## 1. Decisions

- **No hue on the sprites, and no light for items that have only the flag** (user, 2026-11-12), as in the clients.
- **EC's data serves every style and art source**, entry 17 included. Placement comes from the map position and the
  tileart alone, never from the art image.
- **The data is required:** a tilemeta without `metadata/item_lights.bin` is refused with the message to repack, and
  `pack-ec-tex-aux` fails when a named light texture is missing. There is no fallback to `light.mul` in these styles; a
  texture absent from the installed `tex_aux_ec.uddp` draws nothing, with one warning.
- **Land and statics take local light as an option of ours.** The clients light only through the composite.

## 2. What the clients do

Both clients run the same code. EC's definition vtable sits 4 bytes later than KR's and its sprite descriptor 8 bytes
later; the definition's field offsets are identical.

| Step | KR | EC | Status |
|---|---|---|---|
| Component created | 0x00569cb0, at 0x0056a09c: when definition vt+0x38 (light shader name) is not null | `CreateComponents` 0x005befd0, at 0x005bf3f6: definition vt+0x3c (`GetLightShaderName` 0x00842940) not null | confirmed |
| Place the sprite | `PlaceLightSprite` 0x00438a80 (`UOObjectComponentLighting`, vtable slot +4) | `UOObjectComponentLighting::Initialize` 0x00449740 (vtable 0x00c9fdfc, slot +4) | confirmed |
| Texture location | `LightingTextureFileLocation` 0x00438680: the definition's block-3 name, else object vt+0x60 | 0x00449330: the same | confirmed |
| Quad | `BuildSpriteQuad` 0x00442430 | `BuildImageWindowQuad` 0x00459b00, through `BuildSpriteGeometry` 0x0045a080 | confirmed |
| Base point | `PlaceSprite` 0x004422b0 with the object's map position | `SetSpriteMapPosition` 0x004598d0 with (0, 0, 0); the object's node carries the position (U3) | confirmed |
| Pixel scale K | 0.021427423 at 0x00b87024 | the same value at 0x00d051d8 | confirmed |
| Light fields | definition +0x6c scale, +0x70 unused, +0x74 offset x, +0x78 offset y. Getters 0x004b56f0..0x004b5720 (vt+0x3c..+0x48); parser stores at 0x007be0ce..0x007be0eb | the same offsets. Getters `GetLightScale` 0x004c94e0 .. `GetLightOffsetY` 0x004c9510 (vt+0x40..+0x4c) | confirmed |

### 2.1 Which objects get a light

An object gets a light sprite when its tileart **shader block 3 names a texture**. The LightSource tile flag
(0x00800000) plays no part (confirmed in both clients); the two overlap only partly, see section 3.

The texture is block 3, map 0: `Data\Textures\000000NN_<name>.tga`, which is `TerrainTexture.uop`
`build/terraintexture/%08d.dds` entry NN. Every name matches an entry (confirmed); the lookup itself was not traced
(probable). The name order is the definition's block-3 name, then object vt+0x60; the fallback never runs for a light,
because the component exists only when the name does.

### 2.2 Material and colour

`UOSpriteShader` with one map, the light texture, so no grunge. The descriptor's colour is white and its hue 0: the light
is the texture's own RGBA, whatever hue the placed item has (confirmed).

### 2.3 Geometry

The sprite descriptor (KR offsets; EC adds 8 from +0x3c on):

```text
window  x0 = y0 = 0,  x1 = W,  y1 = H                 (W, H: texture size, texture vt+0x48 / vt+0x4c)
anchor  ox = 22 - W/2  (integer, SAR),  oy = 0
scale   s  = tileart light_scale                       (descriptor +0x3c; EC +0x44)
```

`BuildSpriteQuad` and `BuildImageWindowQuad` work in the camera frame, X = view, Y = up, Z = right; K = sqrt(2)/66:

```text
left   = ox * s * K              right = left   + floor(W * s) * K
bottom = -oy * s * K = 0         top   = bottom + floor(H * s) * K
u = x / W,  v = 1 - y / H
```

The corners are rotated by the camera rotation M (KR `[[0x00c9dc70]+0x68]+0x2c`; EC `[g_UOWorldViewer+0x7c]+0x2c`). The
base point is the static's: `(x + 0.5, 0, -y - 1.5)`, moved by z * Zu along the viewer's up column (viewer +0x24 in EC),
with Zu = 0.12856454 per UO z.

Both clients then add the light offsets, rotated by the same M (KR 0x00438d43..0x00438dbc, rotation 0x0083aab0; EC
0x00449972..0x00449a31):

```text
position += M * (0, offset_y, offset_x)
```

**offset_x** is camera right and **offset_y** camera up, both in **world units**, not scaled by K or by the light scale.

So the light's centre is 22 * s * K to the right of the base, plus offset_x. At s = 1.5 that is the tile's near vertex
(x + 1, y + 1); at the common s = 2 it is 0.24 further right. The bottom edge sits at the base and the sprite rises
floor(H * s) * K before offset_y. Worked example, the lantern 2594 (texture 1, 256 pixels square, s = 2, offsets
(0, -4.5)): 10.97 world units wide, centred at about (x + 1.167, y + 0.833) and 0.99 units above the base along camera
up, 0.697 in world Y.

### 2.4 Batch and composite

`BuildLightBatch` 0x00438ee0 turns the z test and z write off and sends the sprites to render group 0x00c931b4. They
blend SRCALPHA / INVSRCALPHA over the night map, which gives B, and the composite is
`out = clamp(4 * (c * level + B * (1 - level)) * scene)`. Lights therefore show only through the composite, scaled by
1 - level; they are never drawn into the scene (confirmed).

## 3. The data

Census over both clients' `tileart.uop`. The shipped EC package holds 1,042 records and 29 textures (25 of 256x256, 4 of
128x128); the EC column below counts 1040.

| | KR | EC |
|---|---|---|
| Items with a light texture | 599 | 1040 |
| … that also have the LightSource flag | 512 | 943 |
| LightSource flag without a light texture | 79 | 166 |
| Light textures used (`TerrainTexture` entries) | 1–4, 6–9, 11–15, 17 | the same, plus 10 (firefield), 23, 25–29 (coloured lanterns, DragonLamp), 32–35 (stained glass), 37–40 (coloured glows) |
| `light_scale` | 2.0 ×454, 1.0 ×72, 1.5 ×39, 1.6 ×24, 0.75 ×5, 5.0 ×4, 1.25 ×1 | 2.0 ×864, 1.0 ×93, 1.5 ×39, 1.6 ×33, 0.75 ×5, 5.0 ×4, 1.25 ×2 |
| `offset_x` (world units) | -5.0 .. 2.0; -5.0 on 384 items | -5.0 .. 2.0; -5.0 ×378, 0.0 ×210, -0.1 ×179 |
| `offset_y` (world units) | -11.5 .. 0.0; -4.0 on 408 items | -11.5 .. 0.0; -4.0 ×407, -4.5 ×207, -5.1 ×135 |
| field +0x70 | 0 everywhere | 0 everywhere |

- **Agreement:** 597 items have a light in both clients, and 585 of them agree on texture, scale and offsets. EC moved
  some offsets (2576, 2577, 10922, 11518 and 15 had offset_x -5 or 1.75 in KR and 0 in EC) and changed 15764–15770 from
  KR's Sconce 8 or 9 at 1.5 to light_generic at 2.0. 443 items are lit in EC only; four of them exist in KR without a
  light (2188, 3511, 11520, 11696).
- **Textures:** all DXT5 without mips. Entries 1–15 are byte-identical in the two clients; 17 (GoldGlow) differs and is
  very faint in both (alpha at most 56 or 61); 23–40 are EC only, with 24, 30 and 31 unused and 36 absent.
- **Centring:** the alpha centroids sit at 0.48–0.52 of the width, except the windows (3 peaks at 0.64, 4 at 0.35).
  CandleA 7 sits at 0.59 down and light_post 2 peaks high, at 0.23.
- **EC lantern colours:** purple (162, 74, 241), blue (0, 81, 173), red (195, 69, 68), green (90, 211, 112).

| Texture, scale, (offset_x, offset_y) | EC items | What they are |
|---|---|---|
| 1, 2.0, (-5, -4) | 376 | blank light-source items, lava, fireplaces, hearths, stained glass, soulstones |
| 1, 2.0, (0, -4.5) | 112 | lanterns, among them 2594 |
| 27 / 28, 2.0, (-0.1, -5.1) | 73 / 51 | EC coloured lanterns |
| 3, 1.0, (-1.35, -3); 4, 1.0, (1.75, -3) | 16; 19 | window lights, south and east |

## 8. Uncertain points

The section and its item numbers are cited by the client research, so they stay as they are.

| # | Point | Status |
|---|---|---|
| U1 | The offsets (-5, -4) of 376 EC items put the glow about 4.06 world units to the left of the item (`22 * 2 * K - 5`). Both binaries do so and no later step moves it back. EC night screenshots show no detached glow that can be tied to such an item, nor disprove one. Dynamapper centres these sprites on the item by default (`centre_on_items`); off, it follows the clients. | reading confirmed, effect not seen on a screenshot |
| U2 | Texture v orientation, v = 1 - y/H at the top edge. It matters only for the asymmetric textures 2, 3, 4 and 7. | probable |
| U3 | EC passes (0, 0, 0) as the map position and lets the component's node carry the object's: the event handler 0x00449e30 copies the object's vt+0x38 position into the node (+0x50..+0x58), without a base offset. The base point is (x + 0.5, -y - 1.5) once, as in KR. | confirmed |
| U4 | Draw order of overlapping lights inside the batch (`BuildLightBatch` sort key). Ours is Bevy's transparent order. | unknown |
| U5 | Sampler of the light map: linear, clamp. | probable |
| U6 | Descriptor mode +0x38 = 3 (EC +0x40). No visible effect expected. | unknown |
