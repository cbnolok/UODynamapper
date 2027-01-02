# Depth Scale: Dynamapper and the KR Client

How Dynamapper decides which static, mobile, shadow or land surface lies in front, how the Kingdom Reborn client decides
it, and where the two disagree. Dynamapper follows ClassicUO's draw order in every style and in both cameras: **the
nearer diagonal row always wins, whatever the heights; within a row the priority z decides**.

The KR client weighs a diagonal step as **35.4** priority z units, so there a static more than 35.4 z above a nearer one
draws over it.

Related: [KR static shadows](CLIENT_NIGHT_LIGHTING_AND_SHADOWS.md#kr-static-shadows), the client trace in
[`uokr_atmosphere.md` P3.4](../../client_research/ghidra-kr-atmosphere/results/uokr_atmosphere.md#p34-sprite-shadow-geometry),
and [wide_z_range_cost.md](../../agent_notes/wide_z_range_cost.md) for what a wider z range costs in precision.

## Decision (2026-11-16, accepted by the user on 2026-11-16)

One draw-order rule for every style (Classic, Enhanced, KR-like, UOD-Painterly), identical in the isometric and the
perspective camera: ClassicUO's. Reasons:

- Neither client adds a static's full height to its priority. When Dynamapper did, a wall 20 high covered the table one
  row in front of it (the Minoc hall's log wall 0x0092 over the tables 0x0B72 and 0x0B73).
- With a geometric scale, 11 z per row, a raised static drew over a nearer one.
- A floor laid on a wall's top must cover the wall. A cell's land, flat quads and ground art therefore take one depth for
  the whole cell, as ClassicUO draws them as whole objects in the cell's row.

Trees, roofs and floors have no offset of their own: no client has one.

## Dynamapper: ClassicUO's draw order (2026-11-16)

### The rule

ClassicUO (`Map.cs AddGameObject`, `GameScene` draw) draws the cells by diagonal row and, within a cell, by priority z:

- **Statics:** priority z = tile z, - 1 for Background, + 1 when the tiledata height is not 0, + 1 for MultiMovable.
  Surface adds nothing (ClassicUO has that line commented out). `resolve_priority_z_units`.
- **Land:** its average z - 2 (z - 1 for the tile, - 1 again when it is added to the cell). The average z is
  `Land.AverageZ`: the mean of the corner pair along the diagonal that rises less.
- **Mobiles:** z + 1, over the statics of the same cell and priority.
- **Equal priority z in one cell:** the later static draws over the earlier one.

Dynamapper turns that into one logical distance (`logical_draw_distance` in
`dynamapper/src/render/statics/static_placement.rs`, and `dynamapper/assets/shaders/world/art/depth.wesl`):

```text
L = row + (priority z + tie level / PRIORITY_TIE_LEVELS_PER_Z) / PRIORITY_Z_STEPS_PER_ROW
    PRIORITY_Z_STEPS_PER_ROW = 264   (> the priority z range, -130..129: z never crosses a row)
    PRIORITY_TIE_LEVELS_PER_Z = 9
```

- **The row** is x + y of the point: an upright sprite's anchor (CC art anchors at (1, 1), EC art at (0.5, 1.5), so both
  add 2). The land, the flat quads, the ground art and the projected shadows take their cell's anchor, the cell's corner
  + (1, 1) (`CELL_DEPTH_ANCHOR`). The authored EC camera quads (`flat_quad` 3, such as the EC cobblestones) stand as
  cards at the EC art's anchor (`sprite_depth_anchor`).
- **In a turned view** (the free camera) x and y no longer weigh alike, and two anchors of one row part. Turned toward
  the x axis, the EC anchor lies behind (1, 1): until 2026-12-25 the land of its own cell covered the Enhanced art
  there, steps, rocks and cobblestones, and the crests and feet of the falls. Such a view orders that art, its client
  shadow and its moved wall cap at its cell's anchor (`upright_depth_anchor`). Turned toward the y axis the EC anchor
  lies nearer than the cell's, and stays, as in the isometric view.
- **The tie level** is 0 for the land, the flat quads (`flat_quad` 1 and 2) and the ground art. Upright sprites take
  1..8: 1 + 2 × min(rank, 3) + (x mod 2), with rank the sprite's place among the statics of its cell and priority z
  (`assign_sprite_tie_levels`). The x parity separates equal statics of neighbouring cells in one row, whichever chunk
  batch draws first. A KR client shadow takes its caster's level - 1.
- **The depth** is that of the logical point `(x, (priority z + level / 9) / 264, y)`. The view direction runs along
  (1, 1, 1), so its view z is L / √3 plus a constant, and the depth is monotonic in L in both cameras.
- **CPU and GPU take the same function** (`static_depth_key`, f64). `dynamapper/src/render/statics/depth_tests.rs` checks
  that they order every pair alike down to adjacent tie levels, in both cameras and at zooms 1 to 50.
- **The scale is one parameter.** `PRIORITY_Z_STEPS_PER_ROW` (shader and CPU together) at 35.4 weighs a row as KR does.
  There is no preset or settings key.

### Who writes which depth

| Surface | Depth |
|---|---|
| Upright sprites, KR client shadows | One constant depth over the card, made in the vertex shader. |
| Flat quads, ground art | One constant depth at their cell's anchor. |
| Land | Its cell's depth at the average z - 2, in the fragment shader. A coarser LOD mesh first moves its fragment along the line of sight onto the full-detail surface (`land_full_detail_point`): otherwise the seabed's cell won pixels over the sea in front of it, as chevrons along the shore from zoom 4 on. |
| Projected shadows | The cell each fragment falls on, at the caster's base z - 0.5, level 0. |
| Pick pass, light scene | The same depth. The light scene accepts a drawn depth within 0.45 tie levels (`LIGHT_SCENE_DEPTH_TOLERANCE_LEVELS`). |
| Caves drawn over the map | Lifted toward the camera in view z (`cave_lifted_view_z`), so the lift holds in both cameras. |

- **Declared bounds.** The land and the sprites carry a conservative depth in their clip z and declare that the fragment's
  comes no nearer (`@early_depth_test(less_equal)`), so the GPU rejects hidden fragments before shading them
  ([the art's early depth test](../../agent_notes/gpu_frame_profile.md#the-arts-early-depth-test)). A moved wall cap in a
  turned view and a projected shadow can come nearer, so their bound is the near plane.
- **Equal depths must be made alike.** The sums that make a depth name their fused products (`fma`): left to the compiler,
  one shader fuses them and another does not, and the two depths come out a unit in the last place apart. The light scene
  then misses the static it should clip.
- **An NDC bias is no tie-breaker in perspective.** Perspective depth is about near / distance, so a constant NDC offset
  grows with the square of the distance: at distance 90 and near 0.1 a tie ordinal of 16 at 1e-6 each moved a stair behind
  a point half a world unit farther. Separate ties in view z, as the tie levels do.

### Wall caps

A wall's card is drawn for the isometric view. Off the screen's centre a perspective ray meets the wall's top up to a pixel
or two past the cell's far edge, in the farther row, and the Enhanced art's tops overhang their cell in every camera, up to
a quarter of a cell (`WALL_CAP_OVERHANG_CELLS`). There the floor laid on the top lost to the nearer wall, as lines and
dashes along the floor's edges. Those cap fragments take the row their line of sight meets the top in, at the top's z - 2
and the highest tie level (`wall_cap_row_shift`, `wall_cap_priority_z`).

Only walls with a floor laid on their top in the farther row move their caps: a Surface or Bridge in the cell west or north
whose top is the wall's (`wall_cap_meets_floor_flag`, the instance bit `STATIC_FLAG_CAP_MEETS_FLOOR`). Moving them all let
the next wall up cover the caps: dashes under eaves and on palisades. Fixtures:
`britain-castle-wall-walk-perspective-wall-tops`, `britain-house-gable-palisade-perspective`,
`britain-slate-roofs-ec-wall-overhang`.

### The cameras' depth ranges

- World axes: x = UO x, z = UO y, y up. A UO z unit is `UO_Z_TO_WORLD_SCALE` = 4/44 world units
  (`dynamapper/src/world/coords.rs`, `HEIGHT_SCALE` in the art shaders).
- **Orthographic:** the camera sits at (5, 5, 5) from the player (`PlayerCamera::BASE_OFFSET_FROM_PLAYER`), view direction
  (-1, -1, -1) / √3. The depth range is 1000 units either way along the line of sight, wider only where the view reaches
  past it, from zoom 50 in a window about 1,415 px tall (`orthographic_depth_range`;
  [the precision it leaves](../../agent_notes/wide_z_range_cost.md#the-orthographic-range-at-zoom-50-in-tall-windows)).
- **Perspective:** the depth is linear in view z (`dynamapper/src/render/view/camera/perspective/depth.rs`). Through the
  usual infinite projection adjacent tie levels took one depth in 0.2 % of the pairs at zoom 10, 20 % at zoom 20 and 66 %
  at zoom 50.
  - The origin is the camera moved along its view axis by √3 times its height, rounded to whole world units
    (`perspective_depth_origin`). The range is what the camera can show (`needed_range`), widened by 1/8 on each side and
    kept until it no longer holds the view or is over 1.5 times as wide, so a walk keeps the map.
  - In a 1900 x 1000 window a level is 27 units in the last place at zoom 0.25, 9 at 10, 5 at 20 and 2.3 at 50, and no
    adjacent pair collides (`docs/agent_notes/wide_z_range_cost/perspective_depth.py`).
  - What the hardware rasterises with its real depth (the player's cube, the hovered static's gizmo) goes through a lens
    whose depth row is fitted to the map, tangent to it at the player.

### Ties between batches

- **Transparent batches.** The meshes of the static batches hold only placeholder corners, so every batch has the same
  AABB centre, (0.5, 0, 0.5), and Bevy's distance sort leaves them in insertion order. That order changes when chunks leave
  and come back, and tree edges then differed with the route walked. `dynamapper/src/render/statics/transparent_order.rs`
  breaks those ties: ground before upright art, then map, chunk (gy, gx, scale) and band.
- **Opaque batches** at one depth are won by the one submitted last. That is why equal statics of neighbouring cells need
  different tie levels even when they lie in different chunks: the planks of graphic 1993 at (2820,991) and (2819,992)
  swapped with the order in which their chunks spawned.

### Cases that look wrong and are not

- **Bridge is walkable volume, not a floor.** Surface (`0x200`) alone does not make a flat floor, and Bridge (`0x400`)
  marks stairs and stone blocks, which stay `Regular` in `resolve_static_depth_class`.
- **Grass edges over cobbles in Classic** (0x1782..0x1785 and 0x0CBB over 0x0515..0x0518; map 1, 2512,555) are the original
  order: the cobbles are Background, z - 1, and the grass in the same cell is z. Only Classic shows it, as the other
  styles draw that grass as an Enhanced land-style quad.

## The KR client

The client is UOKR.exe and its engine is Gamebryo. The trace is in P3.4, under "Depth order", "Stencil" and "Main scene pass".

- **Camera:** `Rz(-π/2) Rx(0.001 - π/4) Rz(-0.05)`, orthographic, near 8 and far 12 (0x0045ae50). Its view direction is V = (-0.0354, 0.9988, 0.0353), the vector at `[0x00c9dc70] + 0xc`.
- **Sprite base point:** (x + 0.5, 0, -(y + 1.5)) + z Zu U, from `UOSprite::PlaceSprite` 0x004422b0. Here U is camera up, V · U = 0, and Zu = 0.12856454. The base point alone gives a depth of -0.0354 x - 0.0353 y, with no z term.
- **Priority bias:** the sprite component `UOObjectComponentSprite` 0x00435120 adds a bias at 0x0043518a..0x00435216 and stores it in the descriptor's +0x60..+0x68 at 0x00435377..0x0043537f. `UOSprite::BuildSpriteBatch` 0x004454c0 adds it to every corner:

  ```text
  b = -0.001 A - 1e-5 B          -0.001 at 0x00b4f310, 1e-5 at 0x00b86de8;  bias = b V
  A = vfunc +0xdc, 0x00561c00 = z + 0x80 + (height (+0x3c) > 0) + (flags & 0x8000 and not +0xd0) - Background (+0x38 & 1)
  B = vfunc +0xe4, 0x00561c70 = UOObject +0x70, an ordinal (unidentified)
  ```

  A is the classic priority (z, plus 1 when the item has height, minus 1 for Background), the same quantity as our `priority_z_units` up to the height term. Net:

  ```text
  depth ≈ -0.0354 (x + y) - 0.001 A        (smaller = nearer)
  ```

  So one diagonal step is worth 0.0354 / 0.001 = **35.4 priority units**. The bias is a fixed choice in the client, independent of the camera's geometry. B separates equal A by 1/100 of a unit.
- **Terrain:** 0x00448de0, called from `UOTerrain::BuildTerrainMesh` 0x0044b7f0, biases each vertex by V · (-0.001 (z' + 127) + 2e-5). Here z' is the lower of the vertex's corner and its south corner. A terrain cell therefore sits about one priority unit behind a sprite standing at the same z in that cell, on the same 35.4 scale.
- **Shadows:**
  - The sprite component writes the same bias it gave the caster into the shadow descriptor that the placement 0x00440e50 returns (call at 0x004353cd, stores at 0x004353e4..0x004353ea). The refresh path 0x00435630 recomputes it from the caster (stores at 0x00435760..0x0043576a).
  - The placement adds ε = 1e-4 along V, 0.1 priority units.
  - A wall's shift, client world (-1, 0, +1), adds V · (-1, 0, 1) = +0.0707, two diagonal steps back.
  - So a shadow sorts at its caster's priority depth, just behind it, not at the ground under it.
  - It goes into the chunk's batch slot 3 (`0x0043cf40` with EAX = 3). It carries no z-buffer bits (+0x38 = 0x41), so the default z test applies.
- **Main scene pass 0x00459e00** draws the render groups in this order:
  1. 0x00c931a0, terrain;
  2. 0x00c931a4;
  3. 0x00c931ac;
  4. 0x00c931a8;
  5. 0x00c931b8, mobiles;
  6. optionally 0x00c931bc (weather) and 0x00c931c4 (foliage);
  7. 0x00c931cc.

  When the pass's +0x88 is set, a pre-pass draws 0x00c931a4, 0x00c931ac and 0x00c931c8 (the circle of transparency) first.

  The shadow effect `UOShadowPostProcessEffect::Render` 0x0043fe10 runs after the scene, before the lighting effect. It draws its list into a screen-sized buffer S against the scene's depth.
- **Stencil:** 0x00440a50 gives shadows test ALWAYS, reference 1, pass REPLACE (0x00c933f0; ZERO for Roof or Bridge casters, 0x00c93410). Mobile shadows (0x00425180) get the same. Ordinary sprites get GREATER 0xff with INCREMENT (0x00c933e8 / 0x00c93414).
  - The stencil serves the circle of transparency (`UOStencilEffect`, 0x00416db0 and 0x00417480), which writes 0xff where it cuts through, so the covered sprites fail their GREATER test.
  - An ALWAYS test never rejects a shadow fragment, so the stencil has no say in which surfaces get a shadow.
  - Dynamapper has no circle of transparency and nothing to reproduce.

## Where the two disagree

### Raised sprites

Take a raised sprite A, dz priority units above a sprite B that stands d diagonal steps nearer the viewer. A wins the
pixels they share when:

| | A in front when |
|---|---|
| Dynamapper | never: d > 0 decides |
| KR client | dz > 35.4 d |
| ClassicUO exactly | dz > 100 d (its key is (x + y) + 0.01 (127 + priority z)) |

| Case | dz | d | Result |
|---|---|---|---|
| Items on a table, small stacks, a crate on a crate | 0..10 | 0..1 | Same answer everywhere. |
| An upper-floor wall against the ground floor's wall one cell nearer | ≈ 20 | 1 | Dynamapper and KR: the lower wall in front. |
| A roof (+30..+40 over the floor walls) | 30..40 | 1..3 | Dynamapper: the nearer row. KR: the roof in front at 1 step when dz > 35.4. |
| Towers and battlements (+40 and more) | 40+ | 1..3 | KR: the raised sprite in front up to dz / 35.4 steps. Dynamapper: the nearer row. |

A raised sprite is drawn higher up the screen, so many of these pairs never share a pixel.

Pair survey over map 1's MUL statics, all 8,292,065 pairs one or two diagonal steps apart:

| Height term and scale | Disagrees with KR | of them at the same z | Disagrees with ClassicUO |
|---|---|---|---|
| **ClassicUO's rule, rows dominate (in use)** | 129,431 | 0 | 609 |
| Full height, 11 z per row | 786,936 | 238,699 | 915,578 |
| Height capped at 10, 11 z per row | 735k | 125k | |
| + 1 for a height, 11 z per row | 785k | 132k | |

- The 609 left against ClassicUO are its 0.01 per z crossing rows.
- The largest groups left against KR: Background against Background one step apart with dz 21..40 (22,368 pairs), a roof
  against Background with dz > 40 (13,792), Background against a wall with dz 21..40 (12,071).
- Groups of statics with one cell and one priority z, by size: 1: 2,765,200; 2: 71,017; 3: 4,571; 4: 736; 5: 140; 6: 44;
  7: 6. 246 statics (0.009 %) lie beyond the 4 ranks and share the last rank's level.

### Shadow reach

A KR client shadow sorts at its caster's depth, one tie level behind. In Dynamapper it darkens lower receivers in the
caster's row or behind it, never a row in front. In the client it reaches up to dz / 35.4 steps in front, so a high
caster's shadow falls a little farther forward there. In the caster's own row the two match.

The caster's z belongs in that depth. Without it (tried 2026-11-12) every raised caster's shadow sank behind the floor it
stands on, and the shadows vanished from wall-walks, upper floors and terraces.

### What moving to 35.4 would cost

In KR-like the shadows' reach and the stacking of raised sprites would match the client. Against it: only KR's rule is
traced (Classic and UOD-Painterly follow the Classic client, the Enhanced client's is untraced), so the scale would have to
be a per-style uniform; z would cross rows, so `depth_tests.rs` and the survey need redoing; and all four styles need a
full visual check.

### Benchmark

What the rule costs, measured on 2026-11-16 in a 1900 x 1000 window at zoom 0.5 in the afternoon, against the geometric
scale before it:

- **KR-like**, GPU-bound: + 3.5 to 4 % of the frame on land (map 1, 2542,488, statics off) and + 2 % in a city
  (1496,1628). The cost is the land's depth written in the fragment shader. The cell's average z passes as a flat varying;
  read from the atlas per fragment it cost twice as much.
- **Classic**, not GPU-bound: within about 3 %.

The land's declared bound gained nothing while the land drew first. It pays since 2026-12-04, when the opaque statics began
to draw before the land ([hidden_pixel_work.md](../../agent_notes/hidden_pixel_work.md), option 1): the land behind them
fails the test before it is shaded. The land's pipeline tests `Greater`, so at exactly a static's depth the static stays.

[`frame_benchmark.py`](../../../skills/renderer-reference-validation/SKILL.md#frame-time-benchmark) repeats the measurement
with these views.

## Open items

- **The player cube** keeps its rasterised depth, so at a high z it can draw over statics several rows in front of it.
- **The perspective light scene at zoom 50:** a level is 2.3 units in the last place there, and 0.05 % of adjacent pairs
  come within the light scene's tolerance, where a neighbour's fragment may pass for the one drawn.
- **A free or rotated perspective camera** is row-dominant only near the (1, 1, 1) direction: the logical points are
  projected along the camera's own view axis.
- **Statics beyond four ranks** (246 on map 1) share the last tie level and keep their order only within their chunk batch.
- **An EC and a CC sprite** of one cell and priority z keep their emission order.
- **The land's depth export** could go only if each quad of the full-detail mesh owned its vertices, so that a constant
  per-vertex depth is the cell's; the coarser meshes and the banks would still write it. Not attempted.
- **A moved wall cap in perspective** still loses to a static rising over the wall's top in that row (a merlon beside a
  wall-walk's floor tile). A wall whose floor belongs to a multi in the neighbouring block keeps the hairline of its cap,
  as the flag reads the map statics of the blocks west and north and a multi's own parts. Neither shows in the fixtures.
- **EC cave rock faces** are ordered by row (the Minoc mine fixtures, all EC styles). Not checked against an EC client
  capture.
- **ClassicUO's non-stretched land.** ClassicUO keeps the bare z for a land with no texmap or a wet land without a texture;
  Dynamapper stretches every land and takes the average z. They differ only on sloped cells of such land.
- **UOObject +0x70** (KR): the B tie-break ordinal is unidentified. It could be a serial, a load order or a list index.
- **Stencil value 1** (KR): whether any pass after the shadow effect reads the 1 that shadows write is not traced.
- **Render groups 0x00c931a4, 0x00c931ac and 0x00c931a8** (KR): their contents in the main scene pass are not identified.
