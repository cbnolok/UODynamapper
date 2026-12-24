# Static height and legacy pixel calibration

How raw Z and source pixels become screen pixels, and proof that statics stand where the clients put them. One raw Z is
four screen pixels at zoom 1, legacy art pixels are square on screen, and no sprite is drawn too high.

## Units

| Quantity | Value | Source |
|---|---|---|
| Source pixel, camera plane | `0.021427423 * descriptor_scale` world units | `UOSA.exe` `0x459b00` |
| Legacy source pixel (scale 1.5) | `0.032141134` | the same |
| One raw Z in the client | `0.12856454`, four legacy pixels | `UOSA.exe` `0x4598d0` |
| One raw Z in Dynamapper | 4/44 world Y | `UO_Z_TO_WORLD_SCALE` |
| Legacy upright pixel in Dynamapper | `sqrt(2)/44` across in XZ, 1/44 up in world Y | |
| Vertical lens stretch, both cameras | `sqrt(3)` | `render/view/camera.rs` |

At zoom 1, one tile in X moves `(22,-22)` screen pixels and one in Y `(-22,-22)`. The conversion is in
`dynamapper/src/world/coords.rs` and `assets/shaders/world/uo_coords.wesl`; terrain, statics, draw priority, lights and
hover geometry all use it.

**Going back to map coordinates, divide by the factor and round.** Casting world Y straight to an integer returned
scaled render heights as logical Z.

## Measured against the client rule

Fourteen isolated statics on map 0 (plants, cacti, a rock, Z from -1 to 24) were captured with statics on and off, and
their source silhouettes fitted to the difference. The rules, for a tile whose north vertex is at the focus:

- **Classic:** left `(X-Y)*22 - floor(W/2)`, bottom `(X+Y)*22 - 4Z + 22`. From ClassicUO `ee79d7ebc1cc`
  (`GameObject.cs:152-153`, `View.cs:118-122`), a reimplementation, so evidence for Classic only.
- **Legacy art in EC:** the same when `x_off = 22 - floor(W/2)` and `y_off = 0`
  ([trace](../client_research/ghidra-legacy-art-scale/results/uosa_legacy_art_scale.md)).
- **World art in EC:** left `south.x - 22 + x_off * s/1.5`, bottom `south.y + y_off * s/1.5`, y growing down.

| View | Fitted | Offset from the rule |
|---|---|---|
| Classic, CC art | 14 of 14 | 0,0 |
| Enhanced, CC art | 14 of 14 | 0,0 |
| KR, world art | 14 of 14 | dx 0..+1, dy -1..+1 (rounding of the comparison silhouette) |

Empty rows at the bottom of an image make a sprite look as if it floats: the Classic fern 3235 has 21 of them, and KR art
reproduces that through its `y_off`. Land was checked on one tile only, the stone at `(754,1320,10)`, to about 2 pixels;
thirteen others were too noisy to fit.

**Known gap.** Classic art in Enhanced uses the Classic offsets. The EC records shift `x_off` by 1 to 4 pixels in about
3300 records and `y_off` by 1 to 2 in about 170; those are not applied, and would need the packages to carry the legacy
windows.
