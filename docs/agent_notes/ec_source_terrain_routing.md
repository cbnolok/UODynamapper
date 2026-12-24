# EC terrain routing: which material a land id draws

The Enhanced Client (EC) maps Classic land ids to its terrain materials with a table in `GameData.uop`. This note says
where it is, what is not a source for it, and which images must never go through it. The fallback between land sources is
in [the terrain guide](../dev_wiki/rendering/LAND_TEXTURES_AND_TRANSITIONS.md); how the client blends the materials is in
[the water and terrain trace](ec_original_water_code.md).

## The source table

`GameData.uop` holds `data/gamedata/legacyterrainmap.csv`, columns `legacyId,newId,newSubType`: Classic land id to EC
material and authored subtype.

- `LegacyTerrain.uop` is **not** that table. It holds XML `terrainType` records (`id`, `name`, `texMap`, flags), and its
  `texMap` is no WorldArt id: land 203 is forest, WorldArt 203 is a wall.
- The aliases of `TerrainDefinition.uop` (`legacy_land_id`) are not it either; the client never reads them.
- The standard and fp clients have different route counts. Take the CSV from the same client as the rest of the
  conversion, and hardcode no count.
- For an id without a route the client draws material 0 (`BuildChunkFromSector` `0x005e2f00`, when
  `LegacyTerrainMap_Lookup` `0x00403410` returns null).

## In the package and at run time

- `uocf::enhanced::legacy_terrain_map` reads the CSV and keeps it verbatim; the packer embeds it as
  `metadata/legacy_terrain_map.csv` in `tex_land_ec.uddp`.
- `TexLandEcPackage` starts from it and applies the embedded `TerrainTranscode.kdl` (`metadata/transcode.bin`, always
  packed) as an explicit policy overlay. `source_terrain_map()` still gives the original routes and subtypes.
- The Kingdom Reborn land has no such CSV: its routes are measured on its facets (`udd-conv`, `textures/tex_land_kr.rs`).
- `metadata/source_materials.json` keeps every original material with its layers, Technique and Tweaks. For water, sources
  0, 1 and 2 are bump, fallback and surface, not base, detail and mask.

The example `inspect_ec_terrain_coverage` exports a chunk's routes and materials, with an optional routing KDL. A complete
census of slots does not prove that every overlay route matches the client's picture. In
`inspect_ec_tile_surface_signals`, trust the raw signals only: its `runtime_slot` and `renderer_decision` lines come from
an old resolver that sends every surface-like item to the land, not from the live draw route.

## Art stays art

- **An art slot wins over terrain routing.** `Surface` flags on stairs, bridges and furniture do not turn an art graphic
  into a land id. Item 1993 is wooden-plank art; looked up as land it gives unrelated terrain.
- **Check which reference is primary** (`PRIMARY_SELECTED`) before reading packed pixels. Shoreline item 6038 packs source
  1000013 (a bump map), while the visible surface is source 2000051: support pixels must never be drawn as colour
  ([the rule](tex_aux_ec_coverage.md#which-ref-is-primary)).
- **Item water** keeps its own fourth image and parameters even when it shares a terrain material's images
  ([matching rule](ec_original_water_code.md#active-liquid-sources-can-agree-while-fallback-masks-differ)); its shader data
  is `metadata/item_materials.json` of tilemeta.
- Black wedges reading "no draw" are item 8612's diagnostic art, not missing terrain. Drawing and picking skip its NoDraw
  flag.
