# Static ground patches and map terrain

How ground statics (cobblestones, grass or dirt patches laid as items) fade into the map land at their edges, and which
sides stay hard. The fade is an **engine improvement**, not a recovered client rule. The code is
`dynamapper/src/render/statics/static_surface.rs` (eligibility and neighbours, on each rebuild of a static chunk) and
`dynamapper/assets/shaders/world/art/surface_blend.wesl` (the ramp).

Example: map 0 (2518,561) has land 3 at Z 0 under cobblestones 1301-1304 (WorldArt 2000090, repetition 8,
`UOSpriteShader`) and grass 6018-6021 (2000010, repetition 10, `UOStaticTerrainShader`), all with world UVs (`uv_set=1`).
They are item art, not land routed wrongly.

The client draws such an item on its camera quad: tileart bit 34 (`Rotated`) takes the branch `0x45a080` of `UOSA.exe`
(callers `0x42cbc0`, `0x449740`, `0x4592e0`), which builds no neighbour coverage. That shows the geometry, not that the
client blends nowhere else ([the quad](ec_original_water_code.md#original-camera-and-height-domain)).

## Which items fade

Every style that draws Enhanced art, or Classic art over Enhanced land, fades them, Classic included. The EC terrain
transition setting turns it off ([controls](terrain_transition_controls.md)).

An item qualifies with a land-type art slot, height 0, the `Rotated` flag, a primary WorldArt base with world UVs and a
finite positive repetition, at the map's own raw height. Bridges, wet tiles, roofs, foliage, NoDraw, local-UV art and
**impassable** pieces do not: the lava rims (0x1327-0x134D) draw their whole cell as the KR client does (KR
`Schermata_20261114_073402.png`, fixture `lava-rim-crust`), and faded they let dirt show between lava and crust.

Cells with the same source image, repetition and Z are one patch. Two different materials side by side each fade to the
**map**, not into each other.

## Which sides stay hard

A side is closed, so not faded, when:

- **a wall or surface static** (flags 0x10, 0x200) stands there across the patch's Z, or starts at most
  `CLOSING_STATIC_Z_REACH` (2) above it. Fading left a 0.82-cell band of map between a town's cobblestones and its walls;
  the KR client draws them up to the wall (Minoc 2476,408, `Schermata_20261114_072854.png`);
- **a door or a Transparent static** (0x20000000, 0x4) stands there. A third of the doors and gates have no Wall flag
  (0x824-0x86D, 0x241F-0x2426), and Transparent marks signposts, sconces, lantern posts and rails at a building's edge:
  the cobblestones beside the signpost 0x0B98 at Minoc 2448,415 showed the same green band. Plants, barrels and other
  decoration leave the side open;
- **the land beside it meets the patch cell's own land with a hard edge** (`EcTerrainParams::meets_with_hard_edge`): the
  upper of the two materials has coverage exponent 0. Doorways without a door static (Minoc 2476,404) and a stone hall's
  floor inside its walls (2471,y) showed a band of grass there. Land outside the coverage (Classic texmaps, black land)
  decides nothing.

## The ramp

The fade reaches 0.82 of a cell, as the terrain's own transition does; the first version's 0.3 cell looked like a hard
edge at normal zoom. When both sides of an axis are open, and at a missing diagonal, each ramp ends at the half cell:
two 0.82 ramps multiplied would make a one-cell path or a lone tile translucent at its centre. Shared edges stay opaque,
so no tile grid appears.
