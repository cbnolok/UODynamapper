# Water and ground statics that continue the land

Classic coasts draw water twice: as wet land cells and as flat statics on top. This note says how the two look like one
surface, which other statics take the land's style, and which streaks and strips are painted by the artists, not seams.

## One flat water

- **Fog is applied once**, by `effects/fog_pass.wesl` over the composed frame. Do not bring back fog in a material: applied
  twice, it made land and static water differ in KR-like.
- **Flat wet Classic land samples its `art.mul` diamond**, not the square texmap, when the cell's four corners have the same
  height. Sloped wet land keeps the texmap, and Enhanced land is not touched. The fills 0x1797-0x179C have the same pixels as
  the land diamonds (0x1797 and land 0xA8).
- **Both use the level-surface light**, `albedo * (ambient + diffuse * wrapped_lambert(up, light))`: the seabed's normals
  must not shade a flat surface.
- **In KR-like both take the same grunge**, and neither takes the terrain's transition grime or its land-light decals.
- **Keep a flat static's own alpha, UVs and variant.** Taking UVs from the world cell was tried and rejected: it made
  transparent corners opaque and drew repeated chevrons. A generic fill over sparse shoreline art loses painted detail.
- **Reflection coordinates** are camera-based and shared by land and static liquids. They fade from zoom 10 to 20, where the
  projection stretches into spokes.

## Statics that continue the land take its style

The user's rule of 2026-11-14: a static that continues the land is drawn in the land's style, whatever the art source, but an
item that also serves as an ordinary floor keeps its art source. `static_continues_land` in `render/statics/static_source.rs`
decides from the data:

- the item's Enhanced kind is a land liquid (261 items: water and foam 0x1796-0x17B2 and 0x346E-0x34D2, acid 0x2E02-0x2E39,
  lava 0x12EE-0x131C, 0x2B3E-0x2B65, 0x3296-0x3299, 0x343C-0x354B), or a surface with a base texture that a terrain material
  draws (576 items: grass, dirt, snow, swamp, lava fields);
- and it is **not NoShoot** (tiledata 0x2000). Every built-floor family that shares a terrain texture (cobblestones, pavers,
  marble, slate, bricks, flagstones, tiles, cave floor, stone roof) carries that flag, and no natural family does. Over all
  maps those floors lie at their cell's land z on land of the same texture in 0-4 % of their placements (cobblestones 151 of
  44,310); the rest are raised, roofed or on other land.

| Land | What such a static draws |
|---|---|
| Classic | its Classic art, if it exists. Enhanced water over a Classic land atlas would be near-black, since its payload indexes the land pages |
| Enhanced | its Enhanced kind, if tex_art_ec has the image, even with Classic art selected |
| Kingdom Reborn | KR's item (848 statics: the 837 above and 11 that continue the land only by KR's data, swamp 0x3236-0x323F and lava 0x343B); one that KR lacks keeps its Enhanced kind and is logged once |

With Classic art over Enhanced or KR land, the land's own wet cells keep the Enhanced liquid.

KR's items come from the KR sections of the Enhanced packages (`lib/udd-conv/src/kr_sections.rs`). KR's tileart defines all
837 items. For 836 the shader (207 `UOStaticTerrainShader`, 260 `UOWaterShader`, 369 `UOSpriteShader`), the texture
references, the repetitions and the masks are Enhanced's; 0x34D2 is a sprite there (art 5703 and grunge). What differs:

- **Images.** Of the 271 textures those items use, 259 are byte-identical. Other art in KR: 2000010/2000011 (Grass_A/B, EC
  Grass_C), 2000020/2000021 (Dirt_A/B), 2000040 (Forest_A), 2000130 (Cave_Floor_A), 2001540 (Dirt_Rocks_A), 1000006,
  1000045. The same art graded differently: 1000017 darker, 1000003, 2000103 brighter.
- **Scrolling.** 58 records differ only in Tweaks: acid 0x2E02 onward scrolls about 8x faster in KR (`[-0.1, 0.01]` against
  `[-0.012, 0.0012]`), some lava 2x (0x12EF `[-0.015, 0, -0.02]` against `[-0.0075, 0, -0.01]`).

## Authored, not seams

- **Coast mark** at (1447,1790,-5) on map 0: item 6061, painted water detail.
- **Minoc river streaks**, map 0 around (2542,490,-5). The pale curved streak is foam: statics 0x179F, 0x17A0, 0x17AC, 0x17AF
  along y 489 (x 2539-2543) and 0x17A3, 0x17A4 down x 2542 (y 490-499), which Classic `art.mul` draws too. The dark diagonal
  band in KR-like is the static shadow of the bridge's north railing (0x085D, 0x0860 at z 30, y 498), long because the
  seabed below is at z -15; the KR client also casts static shadows on water. Pale glints that move with the camera are the
  reflection.
- **The strip along the Minoc long house** (2461,445, map 1) is another terrain: grass land 0x03-0x06 in a band beside
  cobblestones, with forest land 0xC4-0xD7 around it. KR's own `facet1.uop` stores the same two materials there (1 and 4;
  `uocf-cli facet dump-cell`), so the KR client draws the band too. In all four styles and three land sources its cells match
  the same grass away from the house within 2-3 levels of luma. No change was made.
