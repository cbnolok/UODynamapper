# What the Kingdom Reborn sections hold, and how a difference is measured

`tilemeta`, `tex_art_ec`, `tex_land_ec` and `tex_aux_ec` each nest the Kingdom Reborn (KR) version of themselves in
`kr/package.uddp`. This note says what ends up in those sections on the shipped clients, and why the packers compare
images the way they do. How to pack them is in [ASSET_PIPELINE](../dev_wiki/ASSET_PIPELINE.md#kingdom-reborn-sections),
their layout in [UDDP_FORMATS](../dev_wiki/UDDP_FORMATS.md#kingdom-reborn-sections). The code is
`lib/udd-conv/src/textures/kr_items.rs`, `textures/tex_land_kr.rs` and `kr_sections.rs`.

All counts are from the KR client whose buildinfo says 2.53.0.2, against the Enhanced Client (EC) the packages are built
from. Another EC gives other counts.

## Almost all KR art is EC art

Every entry of KR's `Texture.uop` is in the EC's under the same name: byte-identical, or the same image compressed again
(same size, DDS format and header, other DXT blocks). So the image sections are overlays that hold only what KR draws
differently.

| Section | Packed | A full KR package would be |
|---|---|---|
| Item art | 240 slots on 1 page, 1.5 MB | 13,052 slots on 9 pages, 58 MB |
| Land | 32 of 207 textures on 2 pages, 3.9 MB | 17.4 MB |
| Auxiliary | 22 of 664 keys, 0.9 MB | 646 textures, 5 MB |
| Tile data | complete, every tileart record byte for byte (`metadata/tileart_records.bin`) | the same |

`kr_delta.uddp` (2.6 MB) stores 48 of the 9,348 textures of KR's `Texture.uop`. With the whole-image threshold alone it
would store 78. 8,425 of the entries are world art drawn only as sprites.

`--krdir` and the delta give byte-identical packages, because a client folder is first turned into a delta in memory. A
texture within its threshold is therefore rebuilt as the EC's own, and the overlays list it with a difference of 0, not
with its measured noise.

## Two measures, two thresholds

| Measure | Used for | Threshold |
|---|---|---|
| `image_difference`, whole image | terrain and material textures (ids from 2,000,000), textures some record uses as a mask, land, auxiliary and light textures | `KR_IMAGE_EQUIVALENCE_THRESHOLD`, 8 levels |
| `visible_difference`, through each window an item shows, the largest counting | world art drawn only as sprites | `KR_SPRITE_EQUIVALENCE_THRESHOLD`, 17 levels |

Levels are 8-bit. Images of different sizes never count as equal.

- `image_difference` is the larger of two means: the colour difference over the texels both images draw, and the alpha
  difference over all texels.
- `visible_difference` first multiplies colour by alpha and averages each texel with its neighbours (3x3), then divides by
  the coverage. Compressing an image again moves texels inside a 4x4 block but keeps their mean, so the noise cancels.

**Why one measure is not enough.** By `image_difference`, 98 % of the shared world-art textures differ by under 5 levels,
and up to 8 only block edges and alpha fringes differ. Between 8 and about 28, some small or translucent sprites are still
only noise: rune stones 3676 to 3688, gas traps 4410, morning glories, gems, arcane circles. No threshold separates them
from a real change there. By `visible_difference` those 46 items measure 3.1 to 15.5 and the real changes 18.4 and above.

**What KR really draws differently** are ground textures: grass, dirt, forest, cobbles, cave floor, lava. They are 1000003,
1000006, 1000017, 1000045, 2000010 to 2000280 and 2001540, at 19.7 to 127 levels over the whole image.

**Closest to the whole-image threshold:** world art 3258 (7.86) and material 20009080 (7.75) are left out, material
20003203 (8.02) is kept.

## Items

241 of the 13,053 items with world art differ: 190 by their image, 38 that the EC lacks, 13 that name another texture. One
of them gets no slot, because KR's `Texture.uop` lacks its texture.

51 of the 241 are kept for another reason than their image. They keep KR's record, offsets and descriptor, but are drawn
with the EC's pixels where the texture is within the threshold.

Other facts of the KR tile data:

- Its item animations are those of the Classic `animdata.mul`; the Enhanced table is empty.
- The acid scrolls ten times as fast as in the EC data.

**Windows.** 215 EC records name KR's image at KR's scale, but with the window of their Classic-style art. The packers give
them KR's window, so they are not differences ([study](../client_research/world-art-windows/README.md)).

**Borrowed art.** An item can borrow the world art of another item through such a copied window. When that window cuts more
than 2 % of the image's alpha (`COPIED_WINDOW_MAX_CUT_SHARE`), the item gets no slot and is drawn with its Classic art.

| Items | Cut | Result |
|---|---|---|
| Ship pieces 0xA432, 0xA440 | 30.6 % | Classic art |
| Orchids 0xA645 to 0xA648 | 52.9 % | Classic art |
| Glow pieces 0xA1FE to 0xA201 | none | keep their slots |
| 0x25A6; 0x25F8 to 0x25FC | 9.5 %; 15.7 to 23.0 % | only without a KR source, since KR's windows repair them |

## Land

Each input comes from KR where it has one, else from the EC.

- **Definitions:** 191 from KR, 10 from the EC. 140 of the KR ones differ, mostly in alias counts and coverage exponents.
- **Textures:** 198 from KR, 9 from the EC, none of those for a KR definition. Texture 1000003 is used by definitions of
  both clients; KR's image is packed. The 32 packed textures differ by 17 to 127 levels.
- **Routes:** KR has no `legacyterrainmap.csv`. The 1,556 land ids measured on its facets (`mappings.bin`,
  `KrLandMap::shipped_verified`) replace the EC's routes. They are also dropped from the section's copy of
  `TerrainTranscode.kdl`, which would win over the CSV: 520 of its ids are dropped, 149 kept.
- **Grunge:** KR's texture differs by 19.75 levels, so the section has its own `textures/grunge.rgba8888`.

## Auxiliary textures

- 9,152 references to KR's Classic-style art are not packed. KR's `TileArtLegacy.uop` holds only TGA sources, and the KR
  client never opens it.
- 6 ids that KR's `Texture.uop` lacks read the missing texture instead.
