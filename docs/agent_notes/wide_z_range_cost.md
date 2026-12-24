# The 10-bit world z: what it costs and what it leaves

The world's z is 10 bits wide, -512..511 (`uocf::world_z`), against the client files' -128..127. The user chose it on
2026-11-28 for custom maps, and the renderer has held it since 2026-11-29. It costs no memory, one ALU op per land
metadata read that keeps the payload, and no depth precision. A map within the client files' z must render pixel for
pixel as before. This note holds the reasons for that width, the draw order's depth precision, the streaming pad and the
depth range at far zoom.

| | 9-bit | 10-bit (chosen) | i16 |
|---|---|---|---|
| Land metadata atlas, `Rg16Uint`, 16 MiB a page | fits | fits, with one bit of R left | does not fit: +100 % as `Rg32Uint`, +25 % with an `R8Uint` beside it |
| Land pixel shader | nothing | one AND per read that keeps the payload, 0 VGPRs | twice the bytes at each height tap |
| Streaming | the i8 pad holds it | the i8 pad holds it | about 5,970 tiles of pad: needs z bounds per chunk |
| Depth | as with i8 | as with i8 | 31-36 % of adjacent levels invert: needs a rework |

i16 buys range nobody can see: 10 bits already span 4,092 px on screen, four window heights at zoom 1. The figures are
static analysis and emulation; no frame time was measured.

## Streaming footprint

A cell at z c shows where the ground at z 0 does, c/11 tiles nearer the view's bottom edge along each axis, and the
tallest static art, 591 px, reaches 591/44 = 13.4 tiles further. The follow view lays its chunks on the ground at z 0
(`compute_visible_chunks`), so the pad must hold:

- max z/11 + 13.4 = 59.9 tiles on the near side;
- -min z/11 = 46.5 tiles on the far side.

Both fit the 64 tiles that chunk scales 1 and 2 have; larger scales have more
(`footprint.rs`, test `the_follow_view_pad_holds_the_world_z`). The player's z does not enter. The free camera projects
onto the lowest and highest land of the map's own z band.

A symmetric pad of 128 tiles would have cost 122 chunks instead of 50 at zoom 1 and 296 instead of 174 at zoom 4
(1900 x 1000).

## Depth key precision

Every depth writer uses the key `L = row + (priority z + tie/9) / S`, with S = 264 (`PRIORITY_Z_STEPS_PER_ROW`; the rule
is in [DEPTH_SCALE_AND_KR_CLIENT.md](../dev_wiki/rendering/DEPTH_SCALE_AND_KR_CLIENT.md)). One tie level is
1/(9·264·√3) = 2.43e-4 view units. The orthographic range of ±1000 has a coarsest step of 2^-24 of depth, 1.19e-4 view
units, so a level is **2.04 ulps**. The light scene's tolerance, 0.45 levels, relies on adjacent levels staying distinct.

If z might never cross a row, S would have to exceed the priority range: about 520 at 9 bits, 1032 at 10. That halves or
quarters a level. The emulation gives, for orthographic ±1000 at zoom 1-20, over three map positions and the extreme
player z:

| z, S | One level | Adjacent pairs that collide |
|---|---|---|
| i8, 9-bit or 10-bit, S 264 | 2.04 ulps | 0 |
| 9-bit, S 520 | 1.03 ulps | 0.07-2.1 % |
| 10-bit, S 520 | 1.03 ulps | 0.36-2.6 % |
| 10-bit, S 1032 | 0.52 ulps | 24-30 % |
| i16, S 264 | broken | 28-36 %, and 31-36 % invert |

**Option A, in use: keep S = 264 and let z cross rows.** It matters only for two objects that overlap on screen.

- **Sprites.** A farther object wins wrongly only when it is more than S·d z above a nearer one d rows in front. It then
  stands 22d + 4·264d = 1,078d px higher on screen, and the tallest static art is 591 px.
- **Land.** A cell's corner would have to rise about 256 z above the cell's average inside the cell.

**Option B, in use for the perspective camera since 2026-11-28: map the view z linearly over the range the camera can
show.** The infinite projection merged adjacent levels already with i8 (`perspective_depth.py`, 1900 x 1000, worst case):

| Zoom | Collisions before | One level now, ulps | Least separation now, ulps | Now on a map of the full 10-bit band |
|---|---:|---:|---:|---|
| 0.25 | 0 % | 27.5 | 26 | 8.7 ulps, no collision |
| 1 | 0 % | 23.5 | 22 | 8.6 ulps, no collision |
| 4 | 0 % | 15.5 | 14 | 7.4 ulps, no collision |
| 10 | 0.20 % | 8.8 | 8 | 5.4 ulps, no collision |
| 20 | 20.3 % | 5.1 | 4 | 3.8 ulps, no collision |
| 50 | 66.2 % | 2.3 | 1 | 1.9 ulps, 0.01 % collide |

A colliding pair falls back to its draw order within a chunk batch. That hid most of it: the harness fixtures
`britain-perspective-zoom-{10,20,50}-draw-order` changed 2 pixels at zoom 10 and none at 20 and 50. Only pairs across
batches or passes could flip.

Rejected:

- **Fewer tie levels.** 5 instead of 9 give 1.8 times the precision, but 6,669 statics then share the last rank instead of
  246.
- **The KR client's row weight, S = 35.4.** 15.2 ulps a level, and no z range ever needs more. But z then crosses rows by
  design, against the rule the user accepted on 2026-11-16 for every style: the nearer row always wins. It would be a
  decision about a style.
- **An integer key in the depth's bits.** The normal floats in (0, 1] give 2^29.98 ordered values, and i16 at zoom 20 needs
  2^27.8, so this is the one option that carries i16. Every depth writer and reader would have to use it: the light scene,
  the picking, the player's cube.

### The orthographic range at zoom 50 in tall windows

The view's top and bottom edges show the ground half the view's height times √2 beyond and before the player along the
line of sight. At zoom 50 that lies past ±1000 in a window over about 1,510 px tall. Until 2026-12-17 70-85 px stayed
empty along both edges at 2880 x 1692.

`orthographic_depth_range` (`render/view/camera.rs`) keeps ±1000 while it holds the view, so a window up to about
1,415 px tall is bit for bit as before at every zoom. Past that it takes half the view's height times √2, plus √3 times the
span of heights the camera can show, plus the camera's offset, 5√3. The last two are 72 units on a map within the client
files' z. The range widens from zoom 50 at 1,415 px, zoom 42 at 1692 px and zoom 33 at 2160 px.

**The near end needs nearly all of that margin.** A land triangle with a vertex past the near plane is dropped whole, and at
zoom 50 the land's quads, 32 cells a side, reach 2 × 32 / √3 = 37 units nearer than the ground along the bottom edge. In
the worst case they take 68.4 of the 72.1 units, which a unit test checks. A cave's lifted fragments are left out: they can
pass the near end by about 10 units (about 110 on a map of the full 10-bit band), and there only the draw order sorts them.

What the wider range costs the tie levels (`ortho_fit_far_zoom.py`, zoom 50, worst case; nothing inverts):

| Window | Near/far | One level, ulps | Pairs that collide |
|---|---|---:|---:|
| 1900 x 1000 | ±1000 | 2.04 | 0.004 %, at the screen's edge columns |
| 2880 x 1692 | ±1182 | 1.72 | 0.069 % |
| 3840 x 2160 | ±1489 | 1.37 | 1.635 % |

The light scene's tolerance stays under one ulp in all of them. The user approved the pictures on 2026-12-19.

## Formats for custom maps

No client file can carry a wide z: every Classic, EC and KR map format stores a signed byte. Custom maps come from editors
that write our packages. [UDDP_FORMATS.md](../dev_wiki/UDDP_FORMATS.md) has the layouts:

- `mapN.uddp` stores `(z + 128) mod 2^16`, the bytes it held before for an i8 z, so those packages stay valid;
- `staticsN.uddp` stores an i16 z, so packages from before 2026-11-29 must be repacked;
- the map's record carries `min_z` and `max_z`. The free camera, the cursor's ray, the cave lift and the perspective range
  follow them, which keeps a map within i8 as it was. A record without them means -128..127.

**Stealing bits in the Classic MUL files was rejected.** The land id's 2 spare bits and the 5 spare bits of a static's x and
y would hold a 10-bit z, but every reader that does not know it sees land ids from 0x4000 or x from 8, and a vanilla
client draws garbage. A wide variant of the Classic files (4-byte cells, 8-byte statics) is not excluded; it would take
map 0's cells from 89.9 to 119.3 MB.

Cells and statics never travel in the protocol. What does, and the deferred design for a server that sends a wide z, is in
[wide_z_extension.md](../protocol/wide_z_extension.md).

## Scripts

In [`wide_z_range_cost/`](wide_z_range_cost/), run with `python3 -I -B`; all but the last need NumPy:

- `perspective_depth.py [MIN_Z MAX_Z]`: the perspective camera's depth before and after its fix. Rerun it when
  `perspective/depth.rs` or `art/depth.wesl` changes the map.
- `depth_precision.py`: the depth key at other z widths, values of S and fits.
- `ortho_fit_far_zoom.py`: the same emulation at zoom 50 in tall windows.
- `footprint_chunks.py`: the follow view's chunk counts for a given pad.
