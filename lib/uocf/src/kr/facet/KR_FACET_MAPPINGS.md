# Kingdom Reborn land mapping

A square of a Kingdom Reborn (KR) facet stores three things about its land:

- the **material**, a `TerrainDefinition` id;
- the **subtype**, which alias of the material it is (0, 1 or 2);
- the Classic land id.

The KR client draws from the material and subtype, and does not read the Classic id ([uokr_facets.md](../../../../../docs/client_research/ghidra-facets/results/uokr_facets.md)). So the two directions differ:

| Conversion | Needs a mapping |
|---|---|
| KR to Classic or Enhanced | No. `facet_decoder` takes the stored Classic id and keeps every static. |
| Classic or Enhanced to KR | Yes. `facet_encoder` asks `KrLandMap` for the material and subtype of each Classic id. |

A trip through Classic does not always give the original KR square back, because several material and subtype pairs share one Classic id. The converter reports such losses and wants explicit permission for them.

## Where the routes come from

`KrLandMap::shipped()` joins two tables embedded in the library. No Classic id is in both; if one were, the verified route would win.

| File in [`assets/kr/`](../../../assets/kr/README.md) | Routes | Source |
|---|---:|---|
| `mappings.bin` | 1,556 | Verified. Counted over all 69,746,240 squares of the shipped KR facets 0 to 4. |
| `mappings_unverified.bin` | 1,133 | Not verified. Ids that no shipped KR facet uses, from the table of an older converter (Manawydan's; `get_tile_map` in `tile_mappings_builder.rs`). |

`KrLandMap::shipped_verified()` reads only the first.

A verified route is the most frequent material and the most frequent subtype of that Classic id, chosen separately; a tie goes to the smaller value. That is one canonical choice, not an exact inverse:

- the material matches 99.9995 % of the squares: only Classic 2444 and 2446 have two;
- the subtype matches 99.967 %: 64 ids have more than one.

A Classic id in neither table stops the conversion, unless the caller names a land to use instead (`KrLandMap::with_fallback`, `uocf-cli facet ... --kr-fallback-land`). Later Classic clients added such ids.

Do not move a route from the unverified file to the verified one without evidence from a KR facet.

## Why no client file replaces the table

| Source | Why it is not enough |
|---|---|
| `UOKR.exe` | Holds no such table. It reads the material and subtype from each square. |
| KR `TerrainDefinition.uop` | Names a Classic id for only 182 of the verified routes, and 3 of those differ |
| KR `GameData.uop` | Has no land table |
| Enhanced `legacyterrainmap.csv` | Differs from the KR facets on 250 of the 1,533 ids they share |

The older converter also has a list of allowed statics (`get_statics_table`). Never filter statics with it: it lacks graphics that the shipped KR facets use, such as 3674 and 6345.

## Binary format (`KRLM`, version 1)

Little-endian, without padding. `KrLandMap::from_binary` reads it and refuses a wrong header, a wrong length, and ids that repeat or are out of order. `to_binary` writes it.

| Offset | Type | Value |
|---|---|---|
| 0 | 4 bytes | `KRLM` |
| 4 | `u16` | Version, 1 |
| 6 | `u16` | Record size, 5 |
| 8 | `u32` | Record count |
| 12 | records | `u16` Classic id, `u16` material, `u8` subtype, sorted by Classic id |

## Check it

The ignored test `kr_facet_sectors_reencode_identically_and_follow_the_rules` (`tests/real_files/kr_facet_client_files.rs`) derives the verified routes again from a KR client and compares them with the bundled file. To make the file again, see [`assets/kr/`](../../../assets/kr/README.md#regenerate-the-land-routes).
