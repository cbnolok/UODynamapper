# Source-specific terrain transition controls

How the two terrain transition settings work, and why the Classic one blends as it does. `cc_terrain_transitions` (off by
default) and `ec_terrain_transitions` (on) are **Graphics settings**, not preset values: they follow the texture source of
the land, whatever the style or the time of day, and survive a preset change or reset. A static ground patch of Enhanced
art follows the EC one even over Classic land.

A saved file without one of them takes the bundled TOML's value; if both lack it, loading fails. The shader reads them as
`terrain_transition_flags`: bit 0 turns Classic transitions **on**, bit 1 turns Enhanced ones **off**, so zero is the
default policy.

## Classic terrain

`land/cc_transitions.wesl` blends Classic texmaps across a cell's edges and corners. This is an option of ours: the Classic
client draws hard tile edges and relies on hand-drawn transition texmaps and placed art.

- **Which edges blend.** Each texmap's mean colour along its four sides, an eighth of the texmap deep, is stored at load
  (`cc_texmap_edge_colors`, lookup role 7, `LAND_PAGE_LOOKUP_ROLE_CC_EDGE_COLORS`). Two cells blend only where their facing
  sides differ, from `CC_TRANSITION_SEAM_MIN` up to full strength at `CC_TRANSITION_SEAM_FULL`; diagonal neighbours compare
  corner colours.
  - The hand-drawn transitions (grass to dirt 0x79-0x8C, path edges 0x8E-0xA7, sand to grass 0x1D-0x4B) cannot be told by
    name or flag. Their sides are painted to match their neighbours, so this test leaves them alone, and a material's
    variants too.
  - Blending every change of slot, as before 2026-11-26, smeared cobblestone variants and authored transitions into
    streaks.
- **The border** lies on the shared edge, moved by world-space noise and softened. The weights depend on the world position
  alone, so both cells agree, and the inner tenth around a cell's centre is always its own texture.
- **The neighbour is mirrored** across the shared edge (`1 - uv`), so its texels next to the seam face the owner. Clamping
  smears the edge row across the band; repeating brings the far side of a non-tiling transition texmap to the seam.
- **What never blends:** wet and liquid cells, black land, Classic land art, missing texmaps, and built surfaces
  (`BUILT_LAND_NAMES` in `render/assets/land/cache.rs`: brick, flagstone, marble, planks, tile and so on, by tiledata name).
  Their patterns end at the cell's edge: blending smeared Britain's brick borders into the flagstones, and the Enhanced
  Client keeps floors hard too. Cobblestone roads are not on the list; they have no pattern to break.
- A cell without a seam returns its exact colour and evaluates no noise.

## Enhanced terrain and ground patches

The EC setting gates the ordered material coverage, the fallback blend of neighbours and the
[fade of ground statics](ec_static_ground_transitions.md). It does not touch item masks, the blends inside a material or
the overlap margin of items.

With it off, the [liquid bank rules](ec_liquid_bank_transitions.md) still hold: level lava must not climb a raised quad, so
the unblended path shades the dry bank material with the same bank weight.
