# Land Textures And Transition Tiles

Where the ground's pictures come from in the Classic, Enhanced (EC) and Kingdom Reborn (KR) clients, which source draws a
land id in Dynamapper, and which cells never blend. Read it before touching terrain textures, land routing or transitions.

## Ground sources and transitions

- **Map land and placed statics are separate.** The map gives a land id and a height per cell; ground-like statics
  (cobblestones, grass patches, shorelines) are items on top. They differ in ownership, geometry and order, and one never
  replaces the other. All clients share the same map tiles.
- The Classic client draws repeatable ground textures (texmaps) and land art, and relies on transition artwork placed by
  hand. When it takes land art and when a texmap, for flat and sloped cells, is not verified: do not quote the usual
  flat-versus-sloped explanation as its rule.
- The Enhanced and KR clients blend terrain textures themselves, so the placed transitions are not needed there, though
  the shared map keeps them.

In Dynamapper the transitions follow the land's texture source, not the lighting style:
[the two controls](../../agent_notes/terrain_transition_controls.md), the
[fade of ground statics](../../agent_notes/ec_static_ground_transitions.md) and the
[liquid banks](../../agent_notes/ec_liquid_bank_transitions.md). These are engine improvements, not proof of what the
clients do. A blend must not discard placed artwork or change logical tile ids.

## EC ownership and routing

What a cell or item belongs to is decided by its record, not by its look. A walkable floor, bridge, roof or shoreline item
stays item art even when it is drawn as a material surface; a shared WorldArt image, a low id or a flat shape does not
make it land.

| File | Owns |
|---|---|
| `tileart.uop` | item records, shader blocks and image windows per item |
| `TerrainDefinition.uop` | terrain materials, their layers and parameters |
| `GameData.uop`, `legacyterrainmap.csv` | the route from a Classic land id to an EC material and subtype |
| `Texture.uop` | the EC WorldArt images |
| `string_dictionary.uop` | the client's strings (not the tools' UOP name dictionary) |

- **Routing.** `tex_land_ec.uddp` embeds the client's CSV and the `TerrainTranscode.kdl` overlay; the runtime reads those
  copies, not loose files ([details](../../agent_notes/ec_source_terrain_routing.md)). KR has no such CSV: its land is built
  from KR's own TerrainDefinition, and its routes were measured on its facets
  ([ASSET_PIPELINE.md](../ASSET_PIPELINE.md)).
- **Roles** come from the layer's shader class and the item's position, never from names, stretch or likeness.
  `Rotated` and stretch change how an item is drawn; they do not make it land.
- `TerrainDefinition`'s `legacy_land_id` has no reader in the client. A table keyed by it named the wrong material on 57
  of its 239 keys, and no tile ever reached the shader paths that read it; both were removed on 2026-11-06.
- Some materials repeat one texture as items 0 and 1, so the packer writes one provenance record **per item**. With one
  record per texture, 83 tiles lost item 0's stretch, and cave walls repeated every 11.6 cells instead of 5.
- Ten land ids have a texture but no material: 103, 109-112, 128 and 16380-16383. No facet places them. For an unrouted id
  the client draws material 0 (`BuildChunkFromSector` `0x005e2f00`, `LegacyTerrainMap_Lookup` `0x00403410`).

### Fallback chain

The user's design of 2026-11-12, in `dynamapper/src/render/assets/land/routing.rs`:

1. the selected land source;
2. if that is EC or KR, the other of the two;
3. Classic: its texmap or, as the Classic client does, its land art;
4. a magenta and black checker, for an id that no source has.

Classic selected never borrows EC or KR land. `LandRoutes.kdl` stands in front of this chain. Each load or source switch
logs one summary of the rerouted ids, and a missing selected package also shows a notice in the window and a mark in
Preferences. EC and KR cells blend with each other through the coverage; their border with Classic or missing cells is a
hard edge.

### Land that never blends

- **Black land** (0x1AE and 0x1DB, the cave mouths' openings, and the void 0x244; `is_black_land`) never blends, in any
  source, as KR draws a cave floor's jagged edge against the opening.
- **Cave exit frames** (0x1D3-0x1DA, 0x7EC-0x7F1, 0x834-0x839, 0x8C1-0x8C6; `is_cave_exit_frame`) are rock around a black
  opening in the Classic texmaps, and all black in EC and KR (materials 44, 45 and 154). They do not blend **on the mouth of
  the player's cave only**, so that the dirt below a steep frame does not stretch up its black. Everywhere else they do,
  and the opening fades softly into the rock.

In the player's cave the opening is see-through: the land leaves those cells out, and the cave mouth veil draws them
blended over what lies behind, darker toward the outside, under the entrance arches in front. This holds in every style.
Seen from outside, and in other caves, nothing changes. The rules and their numbers are in
[STYLE_RULES.md](STYLE_RULES.md), the mechanism in `dynamapper/src/render/terrain/cave_mouth_veil.rs`.

## Related documents

- [EC evidence map](EC_WORLD_SPACE_UV_EVIDENCE_MAP.md): the client's texture coordinates and their proof limits.
- [Water and terrain trace](../../agent_notes/ec_original_water_code.md): coverage, layer order and liquids in the client.
- [Stack cache](../../agent_notes/ec_terrain_stack_cache.md): how Dynamapper caches the blended layers.
- [UDDP formats](../UDDP_FORMATS.md): package layouts and role tables.
- [EC sprite geometry](../../agent_notes/ec_sprite_descriptor_geometry.md) and [art trimming](tex_art_ec_trimming.md): item
  windows, scale and placement.
