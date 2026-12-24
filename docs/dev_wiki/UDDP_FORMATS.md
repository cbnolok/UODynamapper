# UODynamapper Package (UDDP) Custom Formats

UDDP packages collect converted client assets in a container designed for compact storage and runtime streaming. They can hold textures in GPU-ready formats, including uncompressed images and block-compressed formats such as BC1 and BC7, alongside metadata needed to access them. This avoids parsing the original client files during normal map rendering.

This document describes the structure of custom binary `.uddp` formats used by UODynamapper for fast parsing/ram/vram upload and fast rendering. All `.uddp` files are packaged using the core `UddpBuilder` and compressed (typically with `ZstdNoDict`), containing multiple virtual files (metadata tables and texture payloads).

The container is laid out as the header, the dictionary table and the index, back to back, then the blob region: the dictionaries (by data type) and every payload in key order, with no padding, to the end of the file (`lib/udd-container/tests/uddp_layout.rs`). Payloads are not aligned, so a reader that needs aligned records copies them; the `*_cow` reads borrow uncompressed payloads at any offset. `udd-cli tool validate` decodes every entry and runs each package's own reader.

Each index entry's locator holds a 32-bit metadata word (`Meta32`, `lib/udd-container/src/uddp/support.rs`): bits 0–5 the data type, bits 6–7 the low two bits of the payload's codec and bit 17 its high bit, bits 8–15 the top byte of the size delta (raw size minus stored size; the builder stores a payload uncompressed when it would not shrink), bit 16 whether a Zstd payload is independent frames, and bits 18–31 reserved, zero. A reader refuses to open a package whose locator sets a reserved bit or names a codec it doesn't know (6 or 7), and a dictionary that names a split codec. The codecs (`Codec`):

| Id | Codec | Payload |
|---:|---|---|
| 0 | `None` | the bytes as they are |
| 1 | `ZstdNoDict` | Zstd, one frame or independent frames (bit 16) |
| 2 | `ZstdTypeDict` | Zstd with the dictionary of the entry's data type |
| 3 | `Lz4Hc` | one LZ4 block (HC), no size prefix |
| 4 | `Bc7FieldsZstd` | the BC7 field split of the bytes (below), then one Zstd frame of it |
| 5 | `Bc7FieldsLz4Hc` | the BC7 field split of the bytes, then one LZ4 block (HC level 12) of it, no size prefix |

The BC7 field split (`udd_container::bc7_fields`, since 2026-11-26) reorders a payload of 16-byte BC7 blocks so that the fields of one kind lie together, which an entropy coder finds more of; any bytes round-trip, but only BC7 blocks shrink, so the packers ask for it on BC7 mobile animation pages alone. With `n` whole blocks and a tail of `raw_size mod 16` bytes, the split stream is, back to back:

1. the mode map: `n` bytes, block `i`'s mode 0–7 (the position of the lowest set bit of its first byte), or 8 for a block whose first byte is 0 (a reserved mode);
2. for each mode 0 to 7 in turn, the prefix record of each of its blocks in block order: the block's bits between its mode bits and its index bits (partition, rotation, index selector, endpoints, p-bits), little-endian, in `ceil(bits / 8)` bytes, the unused high bits zero;
3. for each mode 0 to 7 in turn, the index record of each of its blocks: the block's colour and alpha index bits (45, 46, 29, 30, 78, 62, 63 and 30 bits for modes 0 to 7), likewise padded to whole bytes;
4. the reserved-mode blocks whole, 16 bytes each, in block order;
5. the tail as it is.

Its length follows from the map alone, so a reader checks the whole map and the stream's length before reading any block, and the padding bits of each record it joins; a split is at most 18 bytes a block (its map byte and the 17 bytes of records of a mode 0, 4, 5 or 6 block). `inverse` joins the whole payload; `FieldsPage` keeps a page split and joins only the blocks of a rectangle of it, counting each mode's blocks before each row once, which is how Dynamapper reads a clip's frames from a BC7 mobile animation page without rebuilding the page (`udd_assets::animation::mobile_pages`). `UddpReader::read_bc7_fields_by_path_hash` returns the split stream of a codec 4 or 5 entry, `read_file_by_path_hash` its bytes joined.

The container header (version 1.0) and every binary metadata manifest carry a version. Readers accept only the current one and reject any other with "package version N is not supported; repack with the current udd-cli": there are no readers for older layouts. A version lives only in its entry's header, never in the entry's name.

Every format was reset to version 1 on 2026-11-12, and the packages were repacked; no reader accepts an earlier layout. The versioned entries:

| Package | Versioned entries (magic) | Version constant |
|---|---|---|
| every `.uddp` / `.uddpi` | container header (`UDDP`, `UDPI`), patch manifest (`PMAN`) | `UDDP_VERSION_MAJOR`.`MINOR`, `PMAN_VERSION_MAJOR`.`MINOR` = 1.0 |
| `mapN.uddp` | final map metadata record (`UMAP`), for the whole package, chunks included | `MAP_METADATA_VERSION` = 1 |
| `staticsN.uddp` | final statics metadata record (`USTA`), for the whole package, chunks included | `STATICS_METADATA_VERSION` = 1 |
| `hues.uddp` | `metadata/package.bin` (`HUPK`), for the whole package | `HUES_FORMAT_VERSION` = 1 |
| `tilemeta.uddp` and its Kingdom Reborn section | `metadata/item_texture_refs.bin` (`TMTR`), for the whole package; `metadata/tileart_records.bin` (`TMTA`); `metadata/classic_paperdoll.bin` (`TMCP`); `metadata/item_animations.bin` (`TMIA`) | `TILEMETA_FORMAT_VERSION` = 1 |
| the Kingdom Reborn sections of `tex_art_ec.uddp`, `tex_aux_ec.uddp` | the `tex_art_ec.uddp` and `tex_aux_ec.uddp` manifests; `metadata/ec_equivalents.bin` (`AREQ`, `AXEQ`) | as `tex_art_ec.uddp` and `tex_aux_ec.uddp` |
| `tex_art_cc.uddp` | `metadata/pages.bin` (`CAPG`), `metadata/slots.bin` (`CASL`) | `TEX_ART_CC_METADATA_VERSION` = 1 |
| `tex_art_ec.uddp` | `metadata/pages.bin` (`EAPG`), `metadata/slots.bin` (`EASL`) | `TEX_ART_EC_METADATA_VERSION` = 1 |
| `tex_land_cc.uddp` | `metadata/pages.bin` (`CTXP`), `metadata/slots.bin` (`CTXS`) | `TEX_LAND_CC_METADATA_VERSION` = 1 |
| `tex_land_ec.uddp` and its Kingdom Reborn section | `metadata/pages.bin` (`ELPG`), `metadata/slots.bin` (`ELSL`; the section's `ELSO`); `metadata/terrain_provenance.bin` (`ELTP`); `metadata/terrain_overrides.json` (`schema_version`); the section's `metadata/ec_equivalents.bin` (`ELEQ`, at `TEX_LAND_EC_METADATA_VERSION`) and optional `textures/grunge.rgba8888` (`ELGR`) | `TEX_LAND_EC_METADATA_VERSION`, `TEX_LAND_EC_TERRAIN_PROVENANCE_VERSION`, `TERRAIN_OVERRIDES_SCHEMA_VERSION`, `TEX_LAND_EC_GRUNGE_VERSION` = 1 |
| `gumps_cc.uddp`, `gumps_ec.uddp` | atlas page and slot manifests (`GAPG`, `GASL`); shared Classic gump table (`GSHC`) | `GUMP_ATLAS_METADATA_VERSION`, `SHARED_CLASSIC_GUMP_TABLE_VERSION` = 1 |
| `mobile_anim_cc.uddp` | page, animation, frame and server body manifests (`MAPG`, `MAAN`, `MAFR`, `MABD`) | `MOBILE_ANIM_CC_METADATA_VERSION` = 1 |
| `mobile_anim_ec.uddp` | page, animation, frame, item, source hint and body manifests (`MEPG`, `MEAN`, `MEFR`, `MEIT`, `MESH`, `MEBD`) | `MOBILE_ANIM_EC_METADATA_VERSION` = 1 |
| `mobile_anim_cc.uddp`, `mobile_anim_ec.uddp` | optional `metadata/strides.bin` (`MOST`), `metadata/stride_sources.bin` (`MOSS`) | `MOBILE_STRIDES_VERSION`, `MOBILE_STRIDE_SOURCES_VERSION` = 1 |
| `mobile_anim_cc.uddp`, `mobile_anim_ec.uddp` | optional `metadata/upscaled_frames.bin` (`MOUP`) and its `upscaled_pages/` | `MOBILE_UPSCALED_FRAMES_VERSION` = 1 |
| `paperdoll_ec.uddp` | `metadata/frames.bin` (`PDFR`), `metadata/dress_decisions.bin` (`PDDD`) | `PAPERDOLL_EC_METADATA_VERSION` = 1 |
| `world_lights.uddp` | slot manifest (`WLSL`) | `WORLD_LIGHTS_METADATA_VERSION` = 1 |
| `tex_aux_ec.uddp` | `metadata/slots.bin` (`AXSL`), for the whole package | `TEX_AUX_EC_METADATA_VERSION` = 1 |
| `effects_ec.uddp` | every manifest (`EFPK`, `EFST`, `EFCO`, `EFTA`, `EFSF`, ...); `metadata/package.bin` holds the versions of the system blobs (`PSCH`, `PSNF`) | `EFFECTS_EC_METADATA_VERSION`, `CHAOS_DESC_VERSION`, `NIF_DESC_VERSION`, `DESC_CODEC_VERSION` = 1 |
| BC7 payloads | VRAM texture container (`UDT1`) | `VRAM_TEXTURE_CONTAINER_VERSION` = 1 |

A header is a 4-byte magic then a `u32` version. Packer and reader share one version constant per format, defined next to the reader in `udd-assets`. The map and statics chunks carry no header of their own: the final metadata record of their package versions them, as `TMTR` versions every `tilemeta.uddp` entry.

The current implementation still uses a unified `flags` field in `tilemeta.uddp`, but the active design direction is to separate CC and EC metadata fields more explicitly when the schema is bumped. Treat the tables below as the current wire format, not the final semantic model.

For EC-specific content, remember that the UOP source set is mixed and semantic:

- `Texture.uop` and `LegacyTexture.uop` are shared texture pools.
- `tileart.uop` carries static-art ownership, per-entry clip windows, shader/type hints, and EC item/static metadata.
- `TerrainDefinition.uop` carries land/material ownership, aliases, selected textures, and runtime slot relationships.
- `string_dictionary.uop` is a string resource package and are not visual art sources.

---

## 1. `mapN.uddp`

Classic map packages use dense ids for 32x32-tile map chunks, then one final dense-id metadata record after the chunk records.

A chunk is 1024 cells of 4 bytes, row by row (`[Rg16u; 32 * 32]`, 4096 bytes before compression):

| Offset | Type | Name | Description |
|--------|------|------|-------------|
| 0x00 | `u16` | `r` | Classic land id. |
| 0x02 | `u16` | `g` | The cell's z as `(z + 128) mod 2^16` (`udd_assets::map_metadata::encode_map_cell_z`); a reader takes `(g as i16) - 128` and rejects a z outside the world's range. |

The z lies within the world's 10-bit range, -512..=511 (`uocf::world_z`). For the `i8` z of the client files, `g` is the biased byte with a zero high byte: the bytes the packages held when `g` was a biased `i8` and a zero flags byte, so those packages read unchanged.

### 1.1 Map Metadata Record

The final dense id has data type `Metadata` and stores:

| Offset | Type | Name | Description |
|--------|------|------|-------------|
| 0x00 | `u32` | `magic` | ASCII `UMAP`. |
| 0x04 | `u32` | `version` | `MAP_METADATA_VERSION` (1). It versions the chunk layout too. |
| 0x08 | `u32` | `map_id` | Facet id, matching `mapN.uddp`. |
| 0x0C | `u32` | `width_tiles` | Map width in tiles. |
| 0x10 | `u32` | `height_tiles` | Map height in tiles. |
| 0x14 | `u32` | `chunk_count` | Number of 32x32 chunk records before the metadata record. |
| 0x18 | `i16` | `min_z` | The lowest z of the map's land and statics. |
| 0x1A | `i16` | `max_z` | The highest z of the map's land and statics. |

Runtime loading requires this metadata; map dimensions are no longer configured through TOML.

The packer takes `min_z` and `max_z` from the land and, when the facet has them, the statics; the renderer's z band follows them: the free camera's streaming, the cave lift and the perspective camera's depth range. A record must hold `min_z <= max_z`, both within the world's range. A record of 24 bytes, without the z bounds, was written before them: it declares the client files' range, -128..=127, so those packages read unchanged. A writer of a map with any z outside the client files' range must therefore write the bounds; without them the renderer takes the map as within -128..=127.

The version was a `u16` followed by a zero `u16` until 2026-11-12. Version 1 has the same bytes either way, so map packages written before then still load.

### 1.2 `staticsN.uddp`

Dense ids hold the 32x32-tile statics chunks: arrays of 8-byte `StaticTile` records (`u16` graphic, `u8` x and y offsets within the chunk, `i16` z, `u16` hue, little endian). The z lies within the world's range, -512..=511; a reader rejects a record outside it. Packages from before the 10-bit z held an `i8` z and a zero padding byte there, which reads wrong for a negative z: repack them. An empty chunk is an empty entry. The ids run column-major like the map's: `chunk_x * height_chunks + chunk_y`.

The final dense id (= the chunk count) has data type `Metadata` and stores:

| Offset | Type | Name | Description |
|--------|------|------|-------------|
| 0x00 | `u32` | `magic` | ASCII `USTA`. |
| 0x04 | `u32` | `version` | `STATICS_METADATA_VERSION` (1). It versions the chunk layout too. |
| 0x08 | `u32` | `map_id` | Facet id, matching `staticsN.uddp`. |
| 0x0C | `u32` | `chunk_count` | Number of chunk records before the metadata record. |

`udd_assets::map_metadata::read_statics_package_metadata` checks the record. Dynamapper also checks that the map id and the chunk count match the loaded map; a package without the record fails with the repack message.

### 1.3 `hues.uddp`

- `metadata/package.bin`: magic `HUPK`, then `u32` `HUES_FORMAT_VERSION` (1), which versions the whole package. A package without it, or of another version, fails with the repack message.
- `metadata/hues.csv`: one row per hue slot; the loader checks the column header.
- `textures/hues.rgba8888`: the hue strips, `HUES_TEXTURE_WIDTH` x `HUES_TEXTURE_HEIGHT` RGBA8888.

---

## 2. `tilemeta.uddp`

This package merges Classic Client (CC) physical tile properties and Enhanced Client (EC) rendering definitions into a zero-copy, tightly packed binary.

The current wire format stores CC and EC texture-window fields side by side, but CC and EC behavior flags are still collapsed into one unified bitmask. Future work may split those fields so classic behavior and EC behavior can be preserved independently.
The long-term schema direction is to keep CC and EC ownership/behavior separate in the wire format instead of relying on runtime inference.

**Virtual Files:**

- `metadata/land.bin`: Dense array of `TileMetaLandTile` structs.
- `metadata/items.bin`: Dense array of `TileMetaItemTile` structs.
- `metadata/item_texture_refs_index.bin` and `metadata/item_texture_refs.bin`: the per-item span table and the EC tileart texture refs. `item_texture_refs.bin` starts with the package's version header, magic `TMTR` and `u32` `TILEMETA_FORMAT_VERSION` (1), then holds the `TileMetaItemTextureRef` records (24 bytes each); the loader rejects another magic or version and asks for a repack. `stable_role` is the shader input the item feeds, from the block's shader name and the item position (`EcMaterialStableRole::for_texture_position`; the table is in `lib/uocf/src/enhanced/ENHANCED_CLIENT_FILES.md` §5). Byte 0x0F is reserved (zero). Flags: `AUXILIARY` (1) = the item is not at its block's primary position (1 for `UOWaterShader`, else 0); `PRIMARY_SELECTED` (2) = the block-0 item `ec_texture_id` comes from, or a block-1/2 item with the same id.
- `metadata/item_materials.json`: per-item shader block material. `TileMetaPackage::uses_water_shader(art_id)` reads it: the block-0 material is `UOWaterShader` (322 items in the shipped client), which makes the item wet in Enhanced mode.
- `metadata/item_lights.bin`: the items' light sprites, required. Magic `TMIL`, `u32` `TILEMETA_FORMAT_VERSION` (1), `u32` count, then one `TileMetaItemLight` per item whose tileart shader block 3 names a light texture, sorted by unique `tile_id` (§2.3). Read it with `TileMetaPackage::item_light(tile_id)` or `item_lights()`; the loader rejects a package without it, or with another magic or version, with the message to repack.
- `metadata/item_definitions.bin`: the `tileart.uop` records the paperdolls read (`TileMetaItemDefinitions`, read by `uocf::enhanced::paperdoll` and `uocf::classic::paperdoll_gump`): every record from 10,000,000 and every item record with a tileart property the paperdoll reads, an appearance filter, or a tiledata layer. Little-endian: a `u32` count, then per record, ascending by entry id: `u32` entry id (the id of its `build/tileart/%08d.bin` name, by which the client finds it), `u8` presence mask, `u8` filter count, the stored tile id (`u32`, only when presence bit 7 says it differs from the entry id: 25 shipped records), one `u32` per present property (bits 0..6: props1 Layer 6, Appearance 8, Race 9, Gender 10, Paperdoll 11; props2 Appearance 8, Paperdoll 11), then the filters: `u8` kind 0 (by owner body type: `u16` row count, rows of `u32` body type and `u32` appearance), 1 (by owner gender: `u8` gender, `u32` appearance) or 2 (animation by owner body type, the rows of kind 0). The Enhanced paperdoll skips kind 2; the Classic one reads it as the switch from the tiledata anim to tileart's appearance (`GetAnimationAppearance`). The shipped client gives 4,022 records, 47 KB raw (46 KB before the kind 2 filters).
- `metadata/classic_paperdoll.bin`: the Classic client's tables its paperdoll gump reads besides tileart (`TileMetaClassicPaperdoll`, read by `uocf::classic::paperdoll_gump`), required, from the Classic folder the tile data comes from: the bodies `mobtypes.txt` flags 0x10000 (UOP frames), the `Equipconv.def` rows and the `gump.def` rows, each as the client uses it (the last `Equipconv.def` row of a body and equipment, the first `gump.def` row of a gump). A Classic folder without a file gives an empty table, with a warning. Little-endian: magic `TMCP`, `u32` `TILEMETA_FORMAT_VERSION` (1), `u32` counts of the bodies, the `Equipconv.def` rows, the `gump.def` rows and the `gump.def` targets; then the bodies (`u32`, ascending), 20-byte `TileMetaEquipConvRow`s (`u32` body, `u32` equipment, `i32` converted id, `i32` gump column, `u32` hue; ascending by body and equipment), 16-byte `TileMetaGumpDefRow`s (`u32` gump, `u32` hue, `u32` first target, `u32` target count; ascending by gump) and the targets (`u32`, as the client reads them). `TileMetaPackage::classic_paperdoll()` reads it; the loader refuses a package without it, or with another magic or version, unsorted rows or targets out of range, with the message to repack. The shipped Classic client gives 300 bodies, 104 `Equipconv.def` rows and 31 `gump.def` rows of one target each, 3.9 KB raw (2026-11-27).
- `metadata/item_animations.bin`: the frame lists of the items that animate (`TileMetaItemAnimations`), required: every `animdata.mul` record with a frame count, from the Classic folder the tile data comes from (with `verdata.mul`'s patches when they are asked for), and every item entry of the Enhanced folder's `AnimationDefinition.uop`, by the item id in the entry's name. Little-endian: magic `TMIA`, `u32` `TILEMETA_FORMAT_VERSION` (1), `u32` counts of the Classic records, the Enhanced records and the frame ids; then 12-byte `TileMetaClassicItemAnimation`s (`u32` tile id, `u32` first frame, `u8` frame count from 1 to 64, `u8` frame interval in the client's ticks of 100 ms, `u8` phase in ticks, `u8` start index, the last three as the file has them; [how the client counts them](../client_research/ghidra-item-animation/results/classic_item_animation.md)), 16-byte `TileMetaEnhancedItemAnimation`s (`u32` tile id, `u32` first frame, `u32` frame count, `f32` frame interval in seconds), each table ascending by tile id, and the frame ids (`u32` item ids, without the 0x4000 of Classic art ids), each record's `first frame .. first frame + frame count`. Equal lists are stored once, for both clients. An interval of 0 exists in both clients. Records of items `tiledata.mul` does not flag as animated are kept. `TileMetaPackage::item_animations()` reads it (`classic_animation(tile_id)`, `enhanced_animation(tile_id)`, and `classic_frames` and `enhanced_frames` for a record's list); the loader refuses a package without it, or with another magic or version, with the message to repack, and one with unsorted records, frames out of range, ids past 0xFFFF or an interval that is negative or no number. A folder without its file gives an empty table, with a warning. Left out: the entry 10000400 of `AnimationDefinition.uop`, which is no item; the fields equal in all its entries (start and second set 0, value 0.0, no next set) and the stored id, another than the name's in three (7905, 7923, 18153); an `animdata.mul` record whose frames are no list of item ids, with a warning (Ultima Online Gold's 0x140C says 157 frames). An entry with several frame sets or a frame effect, which no client has, fails the packing, and so does one with no frames, a frame id past 0xFFFF or an interval that is negative or no number. The shipped clients give 1,101 records each and 8,899 frame ids in 1,074 lists, 66 KB raw, and the same list for every item but 0x1FEB (2026-12-22).
- `metadata/tileart_records.bin`: every `tileart.uop` record byte for byte, required, so no field of the client's tile definitions is lost to the tables above (world and legacy art scales, rotation, body type, house join bits, the second flag word, facing, the full sampling offsets, stack aliases, sitting, effects, appearance filters). Little-endian: magic `TMTA`, `u32` `TILEMETA_FORMAT_VERSION` (1), `u32` count, then one 16-byte `TileMetaTileArtRecordIndex` per record (`u64` file-name hash, `u32` entry id, or `u32::MAX` for a record whose name is not a `build/tileart/%08d.bin` id, `u32` byte length), sorted by entry id with the unnamed records last by hash, then the records' bytes in the same order. `TileMetaPackage::tileart_records()` reads it; `TileMetaTileArtRecords::record(entry_id)` returns a record's bytes and `parse(entry_id)` the `TileArtEntry` `uocf` reads from them. The loader refuses a package without it, or whose lengths do not fill the entry or whose index is not sorted, with the message to repack. The shipped Enhanced Client gives about 70,000 records.

#### The Kingdom Reborn section

`tilemeta.uddp` may hold the Kingdom Reborn tile definitions as a nested package (`kr/package.uddp`, section 2; `TileMetaPackage::kr_tilemeta`), written by `pack-ec-textures --tilemeta-output` and `pack-tilemeta` (`udd_conv::kr_sections`, `udd_conv::kr_items`): the `tilemeta.uddp` layout, version and reader, built the same way from the Classic `tiledata.mul` and `radarcol.mul` and the Kingdom Reborn `tileart.uop` (record version 3, whose flags `uocf` moves to the Enhanced layout). Its tileart records keep KR's bytes, and its texture refs, materials (shader, technique, tweaks) and item lights are KR's. Its sampling starts follow the alpha trim of the art each item is drawn from: the Kingdom Reborn art section for the items that overlay holds, `tex_art_ec.uddp` for the items it leaves to it. Besides those trims nothing in it comes from the Enhanced Client. Its item animations are the Classic ones alone: `kr_delta.uddp` holds no `AnimationDefinition.uop`, so the Enhanced table is empty.

#### The tilemeta overrides

`dynamapper/assets/cc_ec_convtables/TilemetaOverrides.kdl` holds the developers' reviewed corrections to the Enhanced tables (`udd_assets::tilemeta_overrides`): `items <ids and "0xA..0xB" ranges> { add <flags>; remove <flags>; kr-light }`, flags by `TaeFlag` name or bit number, `kr-light` copying the item's light record from the Kingdom Reborn section. Each entry gives its reason in a comment. The packers apply the bundled file once they have nested the Kingdom Reborn section (`udd_conv::tilemeta_overrides`, called from `udd_conv::kr_sections`), changing `metadata/items.bin` flags and `metadata/item_lights.bin`; `udd-cli tool apply-tilemeta-overrides` applies a file to a packed package. The Kingdom Reborn section itself is not changed. The corrections were measured against the Enhanced and Kingdom Reborn art, so they apply only where an item is drawn with that art: the renderer keeps the clients' tables, rebuilt from the record below (`TileMetaPackage::without_overrides`, `TileMetaPackageRes::for_art`), for the items drawn with Classic art, in every style. `flags` being the unified bitmask, the Classic depth classes, flat geometry and `light.mul` lights of those items would otherwise read them too.

- `metadata/overrides.bin`: optional, present when the overrides were applied (`TileMetaPackage::overrides_record`, `TileMetaOverridesRecord`). Little-endian: magic `TMOV`, `u32` `TILEMETA_FORMAT_VERSION` (1), `u64` digest (xxh64, seed 0, of the file's normalised text: one line per entry with its ids sorted and its operations' flags as one mask, so comments, layout and flag names against numbers do not change it), `u32` count and per item whose flags the overrides changed (`u32` tile id, `u64` flags before them), `u32` count and per item whose light they changed (`u32` presence, 1 when the item had a light, then a `TileMetaItemLight`, zero but for its tile id when it had none), both sorted by unique tile id. Applying overrides again first restores those values, so the tables depend only on the file applied last. `udd-cli tool validate` fails a `tilemeta` with a Kingdom Reborn section whose digest is missing or differs from the bundled file's.

### 2.1 `TileMetaLandTile` Struct (48 Bytes, 8-Byte Aligned)

Represents terrain data.

| Offset | Type | Name | Description |
|--------|------|------|-------------|
| 0x00 | `u32` | `tile_id` | The graphic ID of the land tile. |
| 0x04 | `u16` | `texture_id` | The texture index. |
| 0x06 | `u8` | `tile_type` | Routing type (0=Standard, 1=Solid, 2=Liquid). |
| 0x07 | `u8` | `_pad1` | Padding to maintain alignment. |
| 0x08 | `u64` | `flags` | The 64-bit unified `TaeFlag` bitmask. This is the current wire format, but CC and EC flag semantics are treated separately in the planned schema. |
| 0x10 | `[u8; 4]` | `radar_color` | RGBA values representing minimap colors. |
| 0x14 | `[u8; 20]`| `name` | Null-terminated classic ASCII name. |

### 2.2 `TileMetaItemTile` Struct (64 Bytes, 8-Byte Aligned)

Represents static map items and artwork.

| Offset | Type | Name | Description |
|--------|------|------|-------------|
| 0x00 | `u32` | `tile_id` | The graphic ID of the item. |
| 0x04 | `u8` | `weight` | Item weight. |
| 0x05 | `u8` | `quality` | Item quality (or Layer / Light ID). |
| 0x06 | `u8` | `quantity` | Stack amount or equipment struct ID. |
| 0x07 | `u8` | `hue_extra` | Supplementary hue data. |
| 0x08 | `u64` | `flags` | The 64-bit unified `TaeFlag` bitmask. This is the current wire format, but CC and EC flag semantics are treated separately in the planned schema. |
| 0x10 | `u16` | `anim_id` | Animation mapping ID. |
| 0x12 | `u8` | `stacking_offset` | Visual Z-offset when stacked. |
| 0x13 | `u8` | `value` | Item value. |
| 0x14 | `i8` | `height` | Z-buffer physical height. |
| 0x15 | `u8` | `_pad1` | Padding. |
| 0x16 | `u16` | `ec_art_flags` | `TILEMETA_ITEM_EC_ART_FLAG_*` from the tileart record. Bit 0 (`USE_NEW_ART`): `flags2` has `UseNewArt` (bit 19), so the official EC draws the block-0 KR art (`tex_art_ec`); otherwise it draws classic-style art. 795 items in the shipped client. Read it with `TileMetaItemTile::uses_new_art` or `TileMetaPackage::uses_new_art(art_id)`. Informational client data: the renderer deliberately ignores it. The flag is off for almost every item, including items whose KR art the client still packs, so the client disabled that art on purpose; Enhanced mode draws KR art wherever `tex_art_ec` has a slot, then the Classic art, then magenta. The `UseNewArt`-named bit in `flags` is not it: `flags` merges the Classic tiledata flags and the tileart `flags1`. Bit 1 (`ANIMATED`, `TileMetaItemTile::ec_animated`): the official EC draws the item with the frames of its `AnimationDefinition.uop` record: `Animation` (bit 24) in `flags1`, or in `flags2` without `UseNewArt`. It draws the others as they stand. |
| 0x18 | `[u8; 4]` | `radar_color` | RGBA minimap colors. |
| 0x1C | `[u8; 20]`| `name` | Null-terminated classic ASCII name. |
| 0x30 | `u32` | `ec_texture_id` | EC Texture slot ID. |
| 0x34 | `i16` | `ec_start_x` | X sampling-window start for EC: the start of the trimmed `tex_art_ec` image in the source texture (the tileart start shifted by the left trim). |
| 0x36 | `i16` | `ec_start_y` | Y sampling-window start for EC: the start of the trimmed `tex_art_ec` image in the source texture (the tileart start shifted by the top trim). |
| 0x38 | `u32` | `cc_texture_id` | CC Fallback texture slot ID. |
| 0x3C | `i16` | `cc_start_x` | X bounding box start for CC. |
| 0x3E | `i16` | `cc_start_y` | Y bounding box start for CC. |

Art draw offsets are package-local metadata in `tex_art_cc.uddp` and `tex_art_ec.uddp`. EC art is always alpha-trimmed: the `tex_art_ec` draw offsets keep placement, and `ec_start_x`/`ec_start_y` locate the trimmed image in its source texture, so a source-space crop at that start with the slot's extent gives the slot's pixels (the EC sprite hue masks rely on it). Tiles not packed from their `Texture.uop` texture keep the tileart start. See `docs/dev_wiki/rendering/tex_art_ec_trimming.md`.

Future work is expected to keep the original source texture intact for EC art and let runtime sampling windows handle subrect selection, so cropped packing here should be understood as the current behavior, not the final target.
When the schema is eventually widened, the CC texture coordinates, EC texture coordinates, and the CC/EC flags should be split into explicit fields rather than compressed into one mixed record layout.

The Classic static lights use this item metadata: `flags & 0x00800000` marks a light-source static, `quality` is interpreted as the world light id, and the placed static hue id can tint the light mask through the configured runtime hue source. KR-like, Enhanced and UOD-Painterly draw the clients' light sprites of §2.3 instead.

### 2.3 `TileMetaItemLight` Struct (20 Bytes)

One item's light sprite, as the KR and Enhanced clients create it: an object gets one when its tileart shader block 3 names a texture (the LightSource flag plays no part). The packer reads block 3, map 0 (`Data\Textures\000000NN_<name>.tga`, which is `TerrainTexture.uop` entry NN) and the record's light fields. The shipped EC tileart gives 1,042 items and 29 distinct textures; the textures are in `tex_aux_ec.uddp` (§2.5).

| Offset | Type | Name | Description |
|--------|------|------|-------------|
| 0x00 | `u32` | `tile_id` | The item's graphic id. |
| 0x04 | `u32` | `light_texture_entry` | The `TerrainTexture.uop` entry of the light texture. |
| 0x08 | `f32` | `scale` | Tileart light scale: the sprite is the texture at K * scale world units per pixel, K = sqrt(2) / 66. |
| 0x0C | `f32` | `offset_x` | Tileart light offset along the camera's right, in world units. |
| 0x10 | `f32` | `offset_y` | Tileart light offset along the camera's up, in world units. |

The geometry and its sources are in `docs/agent_notes/light_sprite_proposal.md` §2.3.

---

## 2. `tex_art_cc.uddp`, `tex_art_ec.uddp`, `tex_land_ec.uddp`, and related EC texture packages

These are GPU texture atlases packed into fixed-size pages to avoid texture array limits.
`tex_art_cc` packages Classic Art sprites, `tex_art_ec` packages Enhanced Client Art sprites from the shared EC texture pass, and `tex_land_ec` packages Enhanced Client Terrain Textures from the same pass.

EC textures are split three ways: land (`tex_land_ec`), art (`tex_art_ec`), and auxiliary layers and masks (`tex_aux_ec`, section 2.5).
Avoid BC7 RDO for art and mobile-animation sprites unless a specific asset class has been visually validated. Plain BC7 is a GPU-ready storage format; RDO is a separate lossy entropy-reduction pass that permanently changes BC7 block bytes and cannot be undone by the runtime.

Current EC packing semantics:

- `tex_art_ec.uddp` is keyed by tileart/static ownership and uses per-entry sampling windows. It holds only block-0 `WorldArt` images (`Texture.uop`): the KR art. An item without one has no slot; its Classic art is in `tex_art_cc.uddp`. No image of `LegacyTexture.uop` (the EC legacy-art set) is packed. `metadata/sprite_geometry.json` therefore has no source flag.
- **Stand-ins for an effect.** The slots of `tex_art_ec.uddp` from `TEX_ART_EC_ITEM_SLOTS` (0x10000) on, past the item ids, hold painted pictures for items the Enhanced Client shows by a particle effect alone (187 in the current client's, 170 pictures on two pages of their own after the items'). They are not the client's pixels: `pack-ec-textures` repairs those of the waterfalls, lava falls and swamp ripples so that they join and blend into the land, and only the bubbles stay as they came ([STYLE_RULES](rendering/STYLE_RULES.md) §1), so a package has to be packed anew to show another repair. The records of such items name the blank texture 5703 (`BLANK_WORLD_ART_TEXTURE`), and the item's own slot stays blank as before. Each stand-in's `sprite_geometry.json` entry has `stands_in_for`, the item or frame id it is drawn for, beside its texture, scales, window and draw offset; the reader refuses a slot past the item ids without it, and an item's slot with it. `TexArtEcPackage::effect_stand_in(id)` gives the slot. An item has a stand-in for each frame of its animation or none, so a reader need not check the frames. Two ids with the same picture share its place on the page, but none shares that of an item: three parts of a lava fall (0x1A2D, 0x1A32, 0x1A43) and the later frames of others have a repaired stand-in beside the picture in the item's own slot, which stays the client's. A package without stand-ins has 0x10000 slots and opens as before; the Kingdom Reborn section has none. How they are chosen and placed: `lib/udd-conv/src/textures/effect_stand_ins.rs`; how they are repaired: `stand_in_repair.rs` beside it.
- `tex_land_ec.uddp` reads terrain layer images from `Texture.uop` only. On the shipped client every TerrainDefinition and override layer id (207) resolves there; classic land comes from `tex_land_cc.uddp`.
- `tex_land_ec.uddp` is keyed by TerrainDefinition semantics and may pack sparse slot ids plus alias/provenance metadata.
- `tex_land_ec.uddp` also carries EC land material roles in the runtime lookup table: role `0` is base/diffuse, role `1` is detail, role `2` is mask/alpha, role `3` is the du/dv map (water) or luminance bump (bump layer), and role `4` is the water's main colour or the bump layer's environment map. These role entries point into the same page atlas and are selected by semantic material id, not by raw texture-id ranges. Which TerrainDefinition item fills a role depends on the material's layer class (default/bump: items 0, 1, 2 and, for bump, 3 and 4; water: item 1 is role 0, item 0 role 3, item 2 the animated main colour); see `docs/dev_wiki/ASSET_PIPELINE.md`.
- `metadata/terrain_provenance.bin` (magic `ELTP`, version 1): u32 version, u32 record count, then 50-byte records: u32 material id, i32 material name id, u32 alias index, u32 alias slot id, u64 alias tile flags, u32 selected texture id, u32 canonical slot id, u32 selected layer index, f32 selected stretch, u32 primary texture id, u32 primary layer index (item 0, or 1 for water), u8 layer class (`TerrainLayerClass`: 0 default, 1 bump, 2 water), u8 selected layer role (`TerrainLayerRole`, 255 for an override or a missing layer). There is one record per TerrainDefinition item that names a texture: a material that repeats a texture (item 0 and item 1 the same, as on 19 shipped materials such as Black and the cave exits) has a record for each item, last item first, so item 0 resolves; an override replaces every record of its texture.
- `tex_land_ec` has no terrain layer table: the detail and mask roles above draw a material's items 1 and 2, and `metadata/source_materials.json` keeps every TerrainDefinition item for the tools.
- **Kingdom Reborn sections.** `tex_art_ec.uddp`, `tex_land_ec.uddp`, `tilemeta.uddp` and `tex_aux_ec.uddp` each hold the Kingdom Reborn package of their layout as one entry, `kr/package.uddp` (`KR_SECTION_ENTRY_PATH`, `DataType::Metadata`): a whole UDDP package stored uncompressed, so `UddpReader::open_section` reads it in place, a reader over that entry's bytes of the outer package (memory-mapped or in memory, no copy); a compressed section is refused. `udd_assets::common::open_kr_section` opens it, `None` when the package has none, and `TexArtEcPackage::kr_overlay`, `TexAuxEcPackage::kr_overlay`, `TexLandEcPackage::kr_land` and `TileMetaPackage::kr_tilemeta` read it with the layout's own reader. The packers add it to the finished Enhanced package with `UddpBuilder::extend_package`, which copies the package's entries, dictionaries and payloads as they are, so the Enhanced entries are the same with or without it. A package holds one section; the section holds none. The standalone `tex_land_kr.uddp`, `tilemeta_kr.uddp`, `tex_art_kr.uddp` and `tex_aux_kr.uddp` of the earlier layout are not read.
- The Kingdom Reborn land section of `tex_land_ec.uddp` (`pack-ec-textures`) has the `tex_land_ec.uddp` layout, metadata versions and reader; only its content differs: Kingdom Reborn's terrain definitions, textures and facet land routes, with what Kingdom Reborn lacks from the Enhanced Client (see [ASSET_PIPELINE.md](ASSET_PIPELINE.md)). It is an overlay over the Enhanced land holding it, packed with it from the same Enhanced Client and with its options: its pages hold only the land textures whose image differs from the Enhanced Client's of the same id by more than `KR_IMAGE_EQUIVALENCE_THRESHOLD`, or that the Enhanced land lacks. Its definitions, terrain provenance, routes and slot table are complete, with the slot ids a full package would give, and `metadata/ec_equivalents.bin` (`EC_EQUIVALENTS_ENTRY_PATH`) lists the land texture ids it leaves to the Enhanced land, in the items' table layout with magic `ELEQ` (`TEX_LAND_EC_EQUIVALENTS_MAGIC`) and `TEX_LAND_EC_METADATA_VERSION` (1). The slot of a listed texture, and every land slot aliasing it, has the flag `SLOT_FLAG_BASE_PAGE` (8) and the Enhanced land's page index and rect of that texture. A slot table with such slots has the magic `ELSO` (`OVERLAY_SLOT_MANIFEST_MAGIC`) instead of `ELSL`, so a reader that predates the flag refuses it with an error rather than drawing those slots from pages the section does not hold; the reader refuses either magic on the other kind of table. `TexLandEcPackage::kr_land` refuses a section without the table, or whose atlas extent, gutter, packing mode or page format is not the Enhanced land's, with the repack message; otherwise it appends the Enhanced land's pages those slots lie on after the section's own, in ascending order, points the slots at them and clears the flag, and reads those pages from the package holding it (`own_page_count`, `base_page_index`). The runtime then sees an ordinary package, and a lookup is one slot read. A package with base-page slots and no table is refused. `udd-cli tool validate` checks that every listed texture is in the Enhanced land and that the section's slot of it is the Enhanced land's slot. It adds one optional entry, `textures/grunge.rgba8888` (`UDDP_GRUNGE_ENTRY_VPATH`): KR's grunge texture, `build/worldart/01000045.dds` in its `Texture.uop` (256x256 on the shipped client), when it differs from the Enhanced Client's image of that id by more than the threshold (it does on the shipped clients), with the page compression: a 17-byte header, magic `ELGR`, `u32` `TEX_LAND_EC_GRUNGE_VERSION` (1), `u32` width, `u32` height and `u8` pixel format (`PagePixelFormat`, always 0, RGBA8888), then the RGBA8888 rows. `encode_grunge_entry` and `decode_grunge_entry` write and read it, and `TexLandEcPackage::grunge_rgba` returns the image; the reader refuses an entry without the header (the headerless rows written until 2026-11-12), of another version, or whose pixels do not fill the header's size, with the repack message. The entry has its own version, as the terrain provenance does: the header changed only this entry, so `TEX_LAND_EC_METADATA_VERSION` stays 1. The Client Grunge shader setting reads it (KR-like's grunge on statics, see `art/client_grunge.wesl`); without it, the Enhanced Client's image of the id in `tex_aux_ec.uddp` stands in. The Enhanced land itself has no such entry.
- The Kingdom Reborn sections of `tex_art_ec.uddp` and `tex_aux_ec.uddp`, the Kingdom Reborn items (`pack-ec-textures`, `pack-ec-tex-aux`), are overlays over the package holding them: they have its layout, versions and reader, are built by the same packers from the Kingdom Reborn client files (the art in the Enhanced art's page format and the material textures in the Enhanced material textures', BC7 by default), and hold only the item world art and material textures Kingdom Reborn draws differently from the Enhanced Client (see [ASSET_PIPELINE.md](ASSET_PIPELINE.md) for the comparison). Each adds one entry, `metadata/ec_equivalents.bin` (`EC_EQUIVALENTS_ENTRY_PATH`), listing what it leaves to that package: an 8-byte header, magic `AREQ` (`TEX_ART_EC_EQUIVALENTS_MAGIC`) or `AXEQ` (`TEX_AUX_EC_EQUIVALENTS_MAGIC`) and `u32` version (the package's metadata version, 1), then 8-byte `EcEquivalentRecord`s (`u32` art id or texture key, `f32` measured image difference in 8-bit levels, 0 for an identical image, and for every image within the threshold, since the packers compare against Kingdom Reborn textures rebuilt from the delta) sorted by unique id. `encode_ec_equivalents` and `decode_ec_equivalents` write and read it, and `EcOverlayTable` holds it. A section is packed with the package holding it, from the same Enhanced Client, so it always reads through the build it was measured against and names no base. A package with the entry is an overlay (`is_overlay`): `overlay_slot(base, id)` returns its own slot, else the base's slot of a listed id, else none; an id neither held nor listed has no slot. The art reader refuses an overlay that both holds and lists an id; the aux overlay may leave its reserved keys (the missing texture, the atmosphere maps) to the base, and a missing-source alias it holds then reads the base's missing-texture image. `kr_overlay` refuses a section without the entry (a full package) with the repack message. `udd-cli tool validate` checks that every listed id is in the package holding it. They go with the tile data section of `tilemeta.uddp`, whose refs and sampling starts they follow; the renderer draws through them the statics that continue the Kingdom Reborn land. KR's legacy art (tileart block 1, `TileArtLegacy`) is not packed, as for the Enhanced Client: in the Enhanced Client it is the Classic art at 1:1 ([ghidra-legacy-art-scale](../client_research/ghidra-legacy-art-scale/README.md)), which `tex_art_cc.uddp` holds, and the renderer draws no legacy-art mode. The KR client never opens `TileArtLegacy.uop` (the TGA sources, `data/tileartlegacy/%d.tga`): it mounts `LegacyTexture.uop` and loads the legacy art as `build/tileartlegacy/%08d.dds` from there ([uosa_image_decoders.md](../client_research/ghidra-image-decoders/results/uosa_image_decoders.md)).
- `tex_aux_ec.uddp` holds the support images (masks, liquid and surface inputs) that tileart refs name but that do not belong to the art or land atlases (section 2.5). `ec_textures_layers.uddp` was the planned name for that third split.
- If a source texture is claimed by both art and land semantics, duplication across outputs is valid and should be decided by ownership, not by avoiding repeated ids.

Role 3 format note:

- Original EC/KR DDS images are source evidence for channel layout, not the runtime storage format. A known KR source sample, `/home/claudio/test/unpacks/kr_squared/01000013.dds` (the water du/dv, also the bump layer's item 3), is `256x256` unsigned DXT1, not a signed bump or two-channel normal format. UDDP packages repack those pixels into the land page atlas as RGBA8888 or BC7/BC7-RDO payloads. The shaders read red and green as du/dv offsets in `[0, 1]`, unexpanded, as the client's BUMPENVMAP stages consume the unsigned texel, and the bump layer reads blue as the luminance (255 in every shipped texel).

**Virtual Files:**

- `metadata/pages.bin`: Binary array of `PageRecord` structs representing page dimensions and occupancy.
- `metadata/slots.bin`: Binary array of `SlotRecord` structs indexed by `art_id` containing the UV mapping.
- `pages/{page_id}.rgba8888`: Raw RGBA8888 pixel payloads (compressed by Zstd via UDDP).
- `masks/{page_id}.bin` (`tex_art_cc.uddp` only): the grey masks of the page's partially hued items, see section 2.2. A page without one has no entry.

EC art is always cropped, per art entry, not per decoded source texture. The order is:

1. apply the tileart `start_x/start_y/end_x/end_y` clip rect for that art entry
2. alpha-trim inside that clipped rectangle

This rule matters because different art ids can reference the same source texture while sampling different sub-rectangles of it.
It also explains why `tileart.uop` must be treated as the source of entry-local EC art semantics rather than as a blunt texture-id list.
When the cropped payload is consumed as an atlas slot by the renderer, the `tex_art_ec` slot record preserves the original on-screen placement by applying the visual trim to EC draw offsets. BC7 output still keeps atlas allocation and stored page extents aligned to 4x4 blocks.

### 2.1 Atlas Gutters, Extrusion, and BC7 Alignment

Atlas packers distinguish three rectangles:

- **content rectangle**: the source pixels addressed by slot or frame metadata
- **allocation rectangle**: content plus padding/gutter reserved in the atlas allocator
- **stored page bounds**: the cropped `used_width x used_height` payload written into the package

The gutter is not part of logical art placement. It exists to keep texture filtering and block compression from seeing unrelated texels. If the runtime samples with linear filtering, applies UV perturbation, or the asset is a terrain/material surface, the packer must fill the allocation gutter by edge extrusion and include the extruded allocation in stored page bounds. Otherwise the stored page can crop back to transparent black and linear previewers or BC7 blocks can blend against black padding.

BC7-oriented atlas packing uses 4x4 alignment because BC7 encodes independent 4x4 pixel blocks. Content extents are rounded up to 4 pixels and the leading gutter is rounded up to 4 pixels. This prevents two unrelated assets from sharing one BC7 block and keeps row byte calculations valid for direct GPU upload. A greater gutter should be chosen only when the sampler can reach farther than one texel, such as mipmapping, strong UV animation, or post-upscale linear minification. For nearest-sampled masked sprites, a reserved but unextruded gutter can be valid because no filter footprint should cross the content edge.

Current package policy:

- Land/material atlases are filter-ready and edge-extrude allocation gutters.
- Mobile animation atlases edge-extrude allocation gutters, including BC7 alignment padding, because they are inspected and previewed as atlas textures and frequently have transparent silhouettes near frame edges.
- Static art sprite atlases reserve gutters for packing and BC7 block separation, but ordinary static sprite gutters are not a promise of filter-ready extrusion. Runtime world art uses nearest sampling for these masked sprites; a renderer that switches them to linear sampling must also make the package filter-ready or clamp sampling inside the content rectangle.

### 2.2 Metadata Structures

**Page Record (16 Bytes)**

| Offset | Type | Name | Description |
|--------|------|------|-------------|
| 0x00 | `u32` | `page_index` | The index of the atlas page. |
| 0x04 | `u32` | `tile_count` | Number of tiles packed into this page. |
| 0x08 | `u32` | `used_width` | Maximum X extent used in the page. |
| 0x0C | `u32` | `used_height`| Maximum Y extent used in the page. |

**Slot Record (28 Bytes)**

| Offset | Type | Name | Description |
|--------|------|------|-------------|
| 0x00 | `u32` | `art_id` | The graphic ID of the tile. |
| 0x04 | `u32` | `page_index` | The atlas page this tile resides in. `u32::MAX` if missing. |
| 0x08 | `u16` | `page_tile_idx`| The visual tile index on the page. |
| 0x0A | `u16` | `flags` | Bitmask (1=Present, 2=Land, 4=Static; `tex_art_cc.uddp` only: 8=Grey mask, the page's mask entry holds this slot's mask, see below; `tex_land_ec.uddp` only: 8=Base page, a slot of the Kingdom Reborn land section on the Enhanced land's page `page_index`, see section 2). |
| 0x0C | `u16` | `x` | X coordinate in the atlas page. |
| 0x0E | `u16` | `y` | Y coordinate in the atlas page. |
| 0x10 | `u16` | `width` | Width of the tile. |
| 0x12 | `u16` | `height` | Height of the tile. |
| 0x14 | `u16` | `upscale_factor` | Per-slot pixel upscale factor. Atlas coordinates and dimensions are physical pixels; renderer placement uses `width / upscale_factor` and `height / upscale_factor` in source-logical pixels. |
| 0x16 | `u16` | `upscale_algorithm` | Per-slot upscale algorithm code. `0` means none/native; nonzero values identify the build-time upscaler family. |
| 0x18 | `i16` | `draw_offset_x` | Source-specific X draw offset in logical pixels. |
| 0x1A | `i16` | `draw_offset_y` | Source-specific Y draw offset in logical pixels. |

`upscale_factor`, `upscale_algorithm`, and draw offsets are intentionally stored per slot because art packages may mix native, 2x, 3x, and 4x assets and aliased art ids may share pixels while keeping distinct placement. Missing or non-upscaled slots use factor `1` and algorithm `0`.

`tex_art_cc.uddp` holds one slot per Classic art id and no aliases. It is packed against the `tiledata.mul` of the Classic client folder the art comes from, which the packer requires (a folder without it is an error naming the folder): the Classic client takes every art id, flag and height from tiledata.mul and never reads `tileart.uop` for art ([ghidra-cc-tileart](../client_research/ghidra-cc-tileart/README.md)). The draw offsets are computed: x is minus half the art width, y is 0.

**Grey masks.** The Classic client hues only the grey texels (r5 == g5 == b5) of an item whose tiledata has PartialHue, a test BC7 does not keep, so the packer stores its answer. `masks/{page_id}.bin` holds, for each slot of the page with `SLOT_FLAG_GREY_MASK` (8), one bit per stored texel, 1 where the texel is opaque and grey: `height` rows of `ceil(width / 32)` little-endian `u32` words, a row's first texel in the lowest bit, the slots one after another in the slot table's order (by `art_id`). The bits are taken from the client's art before any upscaling; a texel of upscaled art has the bit of its nearest source texel. A slot has a mask when its item has PartialHue in the client's `tiledata.mul` and a texel that is not grey; an item grey all over has none and is hued whole, as is every item of a package without mask entries. Reader: `TexArtCcPackage::read_page_grey_masks`.

### 2.3 Gump Atlas Metadata

`gumps_cc.uddp` and `gumps_ec.uddp` can store paperdoll equipment gumps in atlas pages. Their atlas slot records also carry a per-slot `upscale_factor`. The stored page rectangle remains physical pixels; UI and paperdoll placement use logical dimensions derived by dividing physical width/height by the factor. Single-gump payloads without atlas slot metadata are treated as `upscale_factor = 1`.

An atlas gump is stored trimmed to its drawn texels (the user, 2026-11-06): the packer cuts the upscaled image to the bounding box of its texels with alpha above 0, widened to whole logical texels, and the slot keeps where that box starts in the original canvas and the canvas size, both in logical texels. A gump with no drawn texel keeps one transparent logical texel at 0,0. The slot manifest (`GASL`, id `0xE000_0001`) is a header of `u32` version, atlas width, atlas height, gutter and slot count, then 28 bytes per slot:

| Offset | Type | Field | Notes |
|---|---|---|---|
| 0x00 | `u32` | `gump_id` | |
| 0x04 | `u32` | `page_index` | |
| 0x08 | `u16` | `page_gump_index` | |
| 0x0A | `u16` x 4 | `x`, `y`, `width`, `height` | The stored texels on the page, physical; width and height are whole logical texels. |
| 0x12 | `u16` | `upscale_factor` | |
| 0x14 | `u16` x 2 | `offset_x`, `offset_y` | Where the stored texels start in the original canvas, logical. |
| 0x18 | `u16` x 2 | `canvas_width`, `canvas_height` | The original canvas, logical. |

The reader refuses a slot whose stored size is not whole logical texels or that runs past its canvas. `udd_assets::gumps::GumpImage` gives the stored texels (`stored_rect`, `stored_rgba`), the canvas size logical and physical, and the whole canvas padded with transparent texels (`canvas_rgba`, `into_whole`); a single gump is whole. Dynamapper's paperdoll composes each layer's stored texels at their offset, and every view of one gump on its own (Dynamapper's Open Gump, the inspector's preview, `read_gump_rgba`) shows its whole canvas.

In `gumps_ec` the Enhanced paperdoll gumps, the equipment gumps 50001..=69999 and the body gumps 12-15, 665 and 666, carry the Enhanced client's drawn rule in their alpha, baked at packing time before the upscale passes (`bake_enhanced_paperdoll_rule` in `lib/udd-conv/src/gumps/ec_gumps.rs`). `UOPaperdoll::DrawGumpLayer` (UOSA 0x00509b30) never reads alpha: it draws every texel whose R, G, B differ from texel 0's, and `UOPaperdoll::BuildImage` (0x0050c790) then makes pure black transparent. So a texel is stored as its colour with alpha 255 when its R, G, B differ from texel 0's and are not pure black, whatever alpha the art gave it (the clear handle of 50669, item 0x4067, and the trident of 60675 are drawn, and body 665's soft texels are opaque), and as transparent black otherwise. Two departures from the client: a pure black texel leaves the layers under it showing, where the client's canvas pass clears them too, and a glow region is left out: an 8-connected region of at least 1024 texels with alpha 0, not the key colour and no channel above 32, which only gumps 50322 and 60322 have (10,844 texels each) and which the client draws as a dark patch. A 256x256 gump, which `BuildImage` skips, is not baked, and Dynamapper still skips it; `gumps_cc` and the single gumps that are not paperdoll gumps are stored as decoded. On the shipped client (checked 2026-11-06 against packages packed before the rule was baked), each of the 1019 Enhanced paperdoll equipment gumps composed over body 12 or 13, and each of the 6 body gumps alone, comes out the same by the client's rule and by alpha blending, except the glow texels of 50322 and 60322 (21,688 in all); no drawn texel is pure black.

The page and slot manifests are version 1 (`GUMP_ATLAS_METADATA_VERSION`) and every gump package carries them, even one without atlas pages. A reader refuses another version or a missing manifest with a message to repack with the current `udd-cli`.

A single gump (data type `Gump`, sparse id = gump id) is:

| Offset | Type | Field | Notes |
|---|---|---|---|
| 0x00 | `u32` | `width` | |
| 0x04 | `u32` | `height` | |
| 0x08 | `u8` | `pixel_format` | 0 = RGBA8888, 1 = BC1, 2 = BC7 (`GumpPixelFormat`); any other value is an error. |
| 0x09 | bytes | pixels | RGBA8888 rows, BC1 blocks of `ceil(w/4) * ceil(h/4) * 8` bytes, or BC7 blocks of `ceil(w/4) * ceil(h/4) * 16` bytes. A 0x0 gump has no pixel bytes. |

Pixel formats can mix in one package, and each gump decodes by its own format byte. The lossy packs (the user, 2026-11-06), the default since 2026-11-22 (`--raw` packs the single gumps lossless RGBA8888): `pack-gumps` (`--bc1`) writes BC1 for every single Classic gump, and `pack-ec-gumps` (`--bc7`) writes BC7 for the single Enhanced gumps except those in the Classic colour space, which take BC1 as in `gumps_cc` (on the shipped clients, byte for byte the same payloads). A gump is in the Classic colour space when its alpha is only 0 or 255 and every opaque texel's R, G and B have their low 3 bits clear, as the Classic decoder's `c << 3` makes them (`is_in_classic_colour_space` in `lib/udd-conv/src/gumps/single_gumps.rs`); on the shipped client that is exactly the 2216 Classic gumps Interface.uop repeats, plus its 34 empty 0x0 gumps, which have no opaque texel. Less the body gumps 12-15 among the 2216, which stay RGBA8888 (below), 2246 single gumps take BC1, so a lossy `gumps_ec` mixes BC1, BC7 and RGBA8888 with no Classic file read. The test runs on the final pixels, so an interpolating upscale pass sends a gump to BC7. Each packer refuses the other's flag and lossy format. Paperdoll atlas pages stay lossless RGBA8888 in both, since both clients hue exact greys only, and so do the paperdoll body gumps, single gumps 12-15, 665 and 666 (`PAPERDOLL_BODY_GUMP_BY_BODY` in `lib/udd-conv/src/gumps/single_gumps.rs`, the clients' body-to-gump table); the packers log how many stayed RGBA8888. BC1 is straight colour with punch-through alpha at 0.5 (Classic gumps have no soft alpha). BC7 holds premultiplied colour, so soft alpha is kept. Readers decode either to straight RGBA8888 on the CPU, un-premultiplying BC7.

#### Shared Classic gump table

A `gumps_ec` can be packed standalone or sharing the Classic gumps with a `gumps_cc` (the user, 2026-11-06: "i'd keep the ability to both share cc gumps and pack them into ec gumps file"). `pack-ec-gumps --share-with <gumps_cc.uddp>` decodes, for each single Enhanced gump, the `gumps_cc` single gump of the same id and leaves the Enhanced gump out when the `gumps_cc` image draws the same as either the image this package would store (encoded and decoded) or the exact source, both after the same upscale passes. Drawing the same means the same width, height and upscale factor, the same alpha everywhere, and the same R, G and B wherever alpha is not 0; the paperdoll body gumps (12-15, 665, 666) must match byte for byte (`gump_images_draw_the_same` in `lib/udd-conv/src/gumps/single_gumps.rs`), and the check runs on the baked body gump this package would store. On the shipped clients that leaves out all 2216 Interface.uop repeats of Classic gumps: body gumps 12-15, whose colour under clear texels differs in the source, match once baked.

It also leaves out each paperdoll equipment gump (50001-69999, on the atlas pages) that `gumps_cc` has, single or on its atlas pages, at the same logical width and height as the Enhanced source gump before the bake and any upscale pass, whatever its pixels (the user, 2026-11-25; `shared_classic_paperdoll_gump` in `lib/udd-conv/src/gumps/ec_gumps.rs`). Interface.uop's copies of the Classic paperdoll gumps differ from `gumps_cc`'s by one 5-bit colour step or a few dark fringe texels at most, a difference given up so the Enhanced presets draw `gumps_cc`'s. On the patched Enhanced client (2026-11-25) that is 1298 of its 1306 paperdoll gumps; the 8 Enhanced-only ones, 69971-69985 odd, stay on the atlas pages.

The left-out gumps, single and paperdoll alike, are listed in one metadata entry, sparse id `0xE000_0002` (`SHARED_CLASSIC_GUMP_TABLE_ID`), which only a sharing `gumps_ec` carries:

| Offset | Type | Field | Notes |
|---|---|---|---|
| 0x00 | `[u8; 4]` | magic | `GSHC` |
| 0x04 | `u32` | `version` | 1 (`SHARED_CLASSIC_GUMP_TABLE_VERSION`); another version is refused with the message to repack. |
| 0x08 | `u32` | `count` | |
| 0x0C | `count` x 12 bytes | records | `u32 gump_id`, `u64 image_hash`, sorted by id with no repeats. |

`image_hash` is xxh64 with seed 0 (`gump_image_hash` in `lib/udd-assets/src/gumps.rs`) over the `gumps_cc` image the gump was checked against, decoded to straight RGBA8888: `u32 physical_width`, `u32 physical_height`, `u16 upscale_factor`, little endian, then every RGBA byte of the whole canvas (an atlas gump's trimmed margins transparent black), colour under clear texels included. The reader reads a listed id as absent, and refuses a package that both stores a gump (single or atlas) and lists it, or whose table is out of order or doesn't match its count. Dynamapper draws the listed gumps from the Classic source as Enhanced gumps and checks each one's hash the first time it serves it; `udd-cli tool validate` checks every hash against the `gumps_cc.uddp` beside the package.

### 2.4 Texture Compression Strategies (BC1 vs BC7 and Supercompression)

The `tex_land_ec.uddp` pipeline commonly utilizes **BC7** block compression. The original EC `Texture.uop` generally contains textures encoded in **DXT1 (BC1)** (4 bits per pixel), with some relying on **DXT5 (BC3)** (8 bits per pixel) for alpha transparency.

Storing the converted textures as BC7 within the UDDP package creates a file that is typically larger than the raw source UOP file. This quality/space trade-off is made for three critical reasons:

1. **Alpha Transparency**: DXT1 only supports 1-bit alpha. Standardizing on BC1 would destroy the smooth translucency of textures that originally used DXT5 (like water or foliage). BC7 supports high-quality, full 8-bit alpha.
2. **Upscaling Fidelity**: When using FSR or xBRZ upscaling options, the smooth details generated by the upscaler are far better preserved by BC7 than by re-compressing them back into the highly artifacted DXT1 format.
3. **Texture Array Uniformity**: Modern GPU renderers use `Texture2DArray` to pack multiple pages into a single draw-call pipeline. All layers in a texture array must share the exact same format. BC7 provides the best "highest common denominator" for mixing opaque and translucent terrain tiles.

To mitigate the inherent size increase of the 8bpp BC7 format, UODynamapper uses a **Supercompression** pass (applying `ZstdNoDict` compression on top of the BC7 payload). Even though BC7 is a fixed-rate GPU format, Zstd is highly effective at compressing the repeating, identical BC7 16-byte blocks that are generated for transparent or flat-color "empty space" regions within the atlas pages.

The BC7 encoder's alpha-plane search: see [`bc7_alpha_plane_search.md`](../agent_notes/bc7_alpha_plane_search.md).

The lossy Enhanced land build, the default (`pack-ec-textures`, or `--land-bc7`), is BC7 with the alpha-plane search, no RDO and straight colour, with page Zstd at level 19 (`BC7_LAND_PAGE_ZSTD_LEVEL`) unless `--zstd` names a level. The converter GUI's BC7 + Zstd takes the level of its Zstd setting, and its plain BC7 stores pages uncompressed. Pages are stored at the full atlas extent. The packer logs, per render role (base, detail, mask, normal), how many texels of the referenced textures have alpha below 255. Dynamapper uploads BC7 land pages as their blocks (`Bc7RgbaUnorm`, linear like the RGBA Enhanced pages) instead of decoding them; the format is read once from the first page record.

Classic land (`tex_land_cc.uddp`) stays lossless: `pack-texmaps` and the converter GUI refuse BC7 with the measured reason (`CLASSIC_LAND_LOSSY_REFUSAL`).

Lossless pages are RGBA8888 with plain Zstd 19 per payload (`LOSSLESS_PAGE_COMPRESSION`) unless the packer is given another level (`--zstd=LEVEL`): the land and gump paperdoll atlas pages, the `tex_art_cc` and `tex_art_ec` pages and the `tex_aux_ec` textures. Gumps and land took it on 2026-11-06, art and auxiliary textures the same day (the user: "Yes switch to zstd 19"); the measurements are in [`uddp_anim_format_requirements.md`](../agent_notes/uddp_anim_format_requirements.md). Since 2026-11-22 the packers default to block-compressed textures (the user: "at this point in the converter I'd always default to block compressed textures"), RDO off: the art, Enhanced land and auxiliary textures BC7 with Zstd 19 (`BC7_PAGE_COMPRESSION`), the mobile animation pages BC7 in the BC7 field split with Zstd 17 (codec 4, `MOBILE_ANIM_PAGE_COMPRESSION`, since 2026-11-26; Zstd 9 until then: the split with level 17 makes the packages about 8.3 % (Classic) and 7.4 % (Enhanced) smaller, 19 8.7 % and 7.8 % for twice the extra pack time, see [`bc7_anim_supercompression.md`](../agent_notes/bc7_anim_supercompression.md); `--page-coding` picks plain Zstd or the split with LZ4 HC, codec 5, and RGBA8888 pages take plain Zstd or LZ4 HC instead of the split; since 2026-11-28 the GPU encodes their BC7 blocks at Fast, the other pages' at UltraFast, `--bc7-quality ultrafast|veryfast|fast` (`udd_conv::atlas::bc_encode_device::MOBILE_ANIM_BC7_QUALITY`; the CPU encoder ignores it); since 2026-11-27 their BC7 blocks can also be conditioned after the encode and before the page coding, `--bc7-lossy minimal|slight|moderate` (`lossless`, no conditioning, the default since 2026-11-28; `minimal` before; `udd_conv::bc7_lossy`, `uot_texture_codecs::bc7::condition`), each texel's alpha kept, which changes only the blocks' bytes, not the format or the readers), the single gumps BC1 (Classic) or BC7 (Enhanced) with Zstd 19 and the effects textures BC7. The lossless pages take `--raw --zstd=19` (`--art-raw`, `--land-raw` in `pack-ec-textures`), and stay the default of Classic land, the gump paperdoll atlas pages and the paperdoll frames; the Kingdom Reborn material textures take the Enhanced ones' format, so that the renderer's auxiliary array, which holds both, keeps BC7 blocks (since 2026-11-22). The builder compresses payloads of 10 MiB or more side by side, one zstd job each. Atlas pages are stored with `CompressionFlag::ZstdOrLz4HcLevel` (`atlas_page_compression`): as one LZ4 HC block (Meta32 codec 3, `Codec::Lz4Hc`) when that is at most 20 % larger than one Zstd frame at the page's level, which only dense block-compressed pages reach, and otherwise as Zstd, in independent frames when they pay; see [`atlas_page_compression.md`](../agent_notes/atlas_page_compression.md).

### 2.5 `tex_aux_ec.uddp`

Holds the non-base support images (hue masks, terrain-surface masks, liquid inputs) that runtime consumers read through tilemeta texture refs. These are images that are not atlased. Each image is keyed by its source texture id, with one image per id; the first ref seen wins.

Contents:

- **Only the WorldArt family** (`EcMaterialLogicalFamily` 1, from `Texture.uop`). Every consumer reads block-0 WorldArt refs.
- **No TileArtLegacy or TileArtEnhanced images.** Those belong to the EC's legacy-art mode, which is not converted; Classic art comes from the Classic Client files (`tex_art_cc.uddp`). The packer counts the skipped refs as "unread family".
- **The client's missing-texture image.** When a texture request returns no data, the client substitutes `Data\SystemTextures\missing.tga` (`SystemTextures.uop`, a 256x256 TGA decoded by its extension). The package stores that image as a normal slot and payload under the reserved id `TEX_AUX_EC_MISSING_TEXTURE_ID` = `u32::MAX` (`0xFFFFFFFF`).
  - No real texture can take that id: the client formats tile texture paths with a signed `%08d`, so reachable ids stop at `i32::MAX`.
  - The slot has family `SystemTextures` (6) and role `Unknown` (0).
- **The client's atmosphere maps** (`TerrainTexture.uop`, `build/terraintexture/%08d.dds`): the day map (entry 20, loaded and never sampled by the clients), the night map (21) and the night-sight map (22), 256x256. The KR and Enhanced clients carry byte-identical copies; the packer reads the Enhanced one. Dynamapper's night composite starts its light buffer from the night map.
  - Each sits under the reserved key `TEX_AUX_EC_TERRAIN_TEXTURE_KEY_BASE | entry` = `0x80000000 | entry` (`tex_aux_ec_terrain_texture_key`), above every reachable tile id (`i32::MAX`) and below the missing-texture key.
  - The slots have family `Textures` (4) and role `Unknown` (0), and are always lossless RGBA8888 at native size, whatever format and upscale passes the package's other textures take: the composite samples the client's own texels.
  - They are required, like the missing-texture image: the reader refuses a package without one of them.
  - The packer rejects a tilemeta ref on any reserved key (`is_tex_aux_ec_reserved_key`: ids from `0x80000000`).
- **The light textures**: every `TerrainTexture.uop` entry the tilemeta's item lights name (§2.3), stored like the atmosphere maps: the same reserved keys, family `Textures` (4), lossless RGBA8888 at native size, but role `Light` (10). The shipped client gives 29 (1 to 4, 6 to 15, 17, 23, 25 to 29, 32 to 35, 37 to 40), 25 of 256x256 and 4 of 128x128.
  - They are required: the packer fails when one is missing, and `udd-cli tool validate` checks them against the `tilemeta.uddp` beside the package.
  - KR-like, Enhanced and UOD-Painterly draw them as the light sprites; a package packed against another tilemeta may lack some, and Dynamapper then warns once per texture and draws those lights without a sprite.

**Virtual Files:**

- `metadata/slots.bin`: magic `AXSL` and `u32` `TEX_AUX_EC_METADATA_VERSION` (1), which versions the whole package, then the array of `TexAuxEcSlotRecord`, sorted by `texture_id` (the atmosphere maps follow the tile ids and the missing-texture entry sorts last). `encode_tex_aux_ec_slots` and `decode_tex_aux_ec_slots` write and read it.
- `textures/{texture_id:08x}`: raw pixels for one slot, RGBA8888 or a BC7 container according to the slot's `pixel_format`.
- Missing-source aliases: each distinct referenced id of a packed family whose image the EC archive does not contain gets a slot record with `TEX_AUX_EC_SLOT_FLAG_MISSING_SOURCE`, and no payload of its own. Its pixels are the reserved missing-texture payload, stored once.
  - The alias keeps the ref's id, family and role, and copies the missing image's `width`, `height` and `pixel_format`.
  - A source that exists but fails to decode gets no alias: the client shows Gamebryo's default texture for those, not `missing.tga`.
  - The reader rejects a slot table without the reserved missing-texture and atmosphere map slots, or one not sorted by unique id, with the message to repack.

**`TexAuxEcSlotRecord` (12 Bytes)**

| Offset | Type | Name | Description |
|--------|------|------|-------------|
| 0x00 | `u32` | `texture_id` | Source texture id, or a reserved key (atmosphere map, missing texture). |
| 0x04 | `u16` | `width` | Image width in pixels. |
| 0x06 | `u16` | `height` | Image height in pixels. |
| 0x08 | `u8` | `logical_family` | `EcMaterialLogicalFamily`: 1 = WorldArt; 4 = Textures (atmosphere maps and light textures only); 6 = SystemTextures (missing-texture entry only). |
| 0x09 | `u8` | `stable_role` | `EcMaterialStableRole` of the first ref that named the id (from the block shader and the item position). |
| 0x0A | `u8` | `pixel_format` | 0 = RGBA8888, 1 = BC7. |
| 0x0B | `u8` | `flags` | `TEX_AUX_EC_SLOT_FLAG_*`. Bit 0 (`MISSING_SOURCE`): alias of the reserved missing-texture slot; read the payload `textures/ffffffff`. |

Tilemeta refs keep their true source ids; nothing is substituted at build time.

**Reading:**

- A normal lookup resolves a ref as the client does. `TexAuxEcPackage::slot_for_texture_id(id)` returns the packed slot or, for an absent source, its alias (`SlotInfo::is_missing_source`, `SlotInfo::payload_texture_id` = the reserved id, for caching). `load_rgba(id)` returns the alias's magenta pixels.
- `TexAuxEcPackage::missing_texture_slot()` returns the reserved slot itself, e.g. for art with no image in any package.
- `TexAuxEcPackage::load_terrain_texture_rgba(entry)` returns an atmosphere map's or a light texture's extent and RGBA8888 pixels (`EC_NIGHT_MAP_TERRAIN_TEXTURE_ENTRY` and its siblings, or an item light's `light_texture_entry`).
- `TexAuxEcPackage::load_bc7(id)` returns a BC7 slot's stored container (`Bc7RgbaUnormSrgb` blocks) without decoding, for a direct GPU upload; it refuses an RGBA slot. `TexAuxEcSlotRecord::is_bc7` tells the two apart.

---

## 3. Animation Atlas Trimming

`mobile_anim_cc.uddp` and `mobile_anim_ec.uddp` always trim fully transparent frame borders before atlas packing. The frame payload keeps only the non-empty visual bounds, while the existing frame `center_x`/`center_y` fields are shifted by the removed left/top transparent border so the original animation pivot remains stable. BC7 output still uses the existing 4x4-oriented allocation path, so trimmed frame rectangles reduce atlas occupancy without breaking block alignment.

Between decoding and the atlas blit (before any upscale), each frame goes through the cleanup filter its body gets in `MobileFrameFilters.kdl` (`dynamapper/assets/cc_ec_convtables/`; `udd_conv::animation::frame_filters`): `none`, `highlight` (a selective 3x3 median in clipped highlights, the Enhanced default) or `median` (the same everywhere; Classic defaults to `none`). It changes only the RGB of solid texels inside solid windows of one hue class, so alpha, the edges and the hue mask stay as decoded and the format is unchanged; a changed table needs a repack.

`mobile_anim_ec.uddp` also carries what drawing a moving, mounted mobile needs, in its v1 layout (record layouts in [`lib/udd-assets/README.md`](../../lib/udd-assets/README.md)):

- Body records (44 bytes) end with `u16 move_actions[3][3]`: the `GetMoveAction` result for groups war, peace and mounted and movements stand, walk and run. `NO_MOVE_ACTION` (0xFFFF) marks a group the sequence lacks.
- Animation records (43 bytes) end with `i8 rider_offset_x, i8 rider_offset_y, i16 extra_offset_x, i16 extra_offset_y`: the client's per-direction attachment and layer offsets, with the sequence defaults applied.

`mobile_anim_cc.uddp` stores the Classic client's routing of a server body already resolved: the packer (`udd_conv::animation::mobile_anim_cc::body_table`) replays it on `Body.def`, `Bodyconv.def`, `mobtypes.txt` and `AnimationSequence.uop`, and `metadata/bodies.bin` (`MABD`) holds one record per body the server can send that reaches frames. Its animation records (24 bytes, `MAAN`) end with `f32 fps`: on the UOP records of the `mobtypes.txt` 0x10000 (UOP) rows with a sequence, the sequence fps of the action, which the Classic client times them by (`CMobile_SetUopAction` 0x005b6580); 0 elsewhere, for the player's 80 ms. The resolution:

- The frames body applies `Body.def` once, then `Bodyconv.def` (a body and its `anim*.mul` file), or the UOP route for `mobtypes.txt` 0x10000 bodies; `server_body_animation` looks the frames up in that file.
- The movement actions are the Classic client's peace-mode stand, walk and run actions, on foot and mounted: a UOP body's sequence move actions (mounted group when riding and present, else peace), otherwise ClassicUO's rules on the `mobtypes.txt` type and flags, by choice (where the client's `GetMobileMulFrame` differs: [classic_frames.md](../client_research/ghidra-classic-frames/results/classic_frames.md#movement-actions)). `movement_action` reads them from the record.
- A body without a record reaches no frames: the reader draws nothing for it and gives it no movement action, hue or mount height.

After the header (magic `MABD`, `u32` version, `u32` body count, `u32` move action set count) come the body records (28 bytes, ascending by unique body id), then the move action sets (18 bytes each, `u16 move_actions[3][3]`, groups war, peace, mounted by movements stand, walk, run, `NO_MOVE_ACTION` where the sequence lacks one):

`u16 body_id, u16 frames_body_id, u8 file_index, u8 flags, u8 group_type, i8 mount_height, u32 mob_type_flags, u16 hue, u16 move_action_set, u16 movement_actions[2][3]`

- `frames_body_id` and `file_index` (`anim.mul` 0, `anim2.mul` 1, ...; 0 on the UOP route) name the animation records.
- `flags`: `BODY_FLAG_UOP_FRAMES` (1) for the UOP route, `BODY_FLAG_OWN_UOP_FRAMES` (2) when `mobtypes.txt` flags the body id itself.
- `group_type` (`MOB_TYPE_GROUP_*`) and `mob_type_flags` (bit 31 set for a row) are the action layout: the `mobtypes.txt` row of the `Body.def` graphic or the body, else the layout by id and file with flags 0.
- `hue` and `mount_height` come from the body's own `Body.def` and `Bodyconv.def` rows (0 without one).
- `move_action_set` indexes the sets: the sequence move actions of the layout body, for the `mobtypes.txt` 0x10000 rows with a sequence; equal sets are stored once, and `NO_MOVE_ACTION_SET` (0xFFFF) marks a body without one.
- `movement_actions[mounted][movement]` are the resolved actions above.

The loader refuses a package without the entry, or with another magic or version, a length that does not match the counts, unsorted bodies or a set index out of range, and asks to repack `mobile_anim_cc.uddp`. The shipped Classic client gives 1,031 bodies and 17 move action sets, 29,190 bytes raw, where the two routing tables it replaces (`MABR`, `MABT`) took 39,084 (8,672 and 30,412) (2026-11-28).
- `classic_stored_direction` maps the 8 directions to the 5 stored ones plus mirroring (ClassicUO `GetAnimDirection`; the client's tables at 0x007087dc and 0x007087fc agree).

Mobile animation atlas pages store edge-extruded allocation gutters, including BC7 alignment padding, so linear previewers and block compression do not sample transparent-black padding around frame edges. This is an on-disk package invariant, not a runtime repair step.

### 3.1 Measured Strides

Both packages may hold `metadata/strides.bin` (`MOST`, `MOBILE_STRIDES_VERSION` = 1, stored uncompressed): how far a body's planted feet travel in one cycle of its walk and run clips, which Dynamapper paces those cycles by ([mobile_animation_motion.md](../agent_notes/mobile_animation_motion.md#walk-pace)). Without the entry the package has no strides and every clip keeps the clients' timing. After the header comes `u32 count`, then the records (30 bytes) sorted by body and action:

`u32 body_id, u16 action_id, u64 clip_hash, f32 stride_tiles, f32 facing_tiles[3]`

`facing_tiles` are the strides measured on the facings south, south-west and west (server directions 4, 5, 6), `stride_tiles` their median, all in side tiles: the planted foot's screen travel over a cycle divided by the 44 px of a step along the screen's horizontal, whatever the facing (a step along a screen diagonal covers 31.1 px, so Dynamapper takes the square root of two times as many of them for a cycle); NaN where nothing measured, and a NaN `stride_tiles` records a clip measured without a usable stride. `clip_hash` (`udd_assets::animation::mobile_strides::stride_clip_hash`) is the XXH64, seed 0, of those three clips as the reader gives them (empty and skipped frames dropped), fed little-endian: per facing a `u8` 0 when it has no frames, else `u8` 1, `u8 mirrored`, `u32 frame_count` and per frame `u16 width, u16 height, i32 anchor_x, i32 anchor_y` and its straight-alpha RGBA. A stride applies only while the clip hashes the same; a repack keeps those whose frames did not change or are made from the same client frames (below) and drops the rest. `udd-cli tool strides measure` (and the inspector's and converter GUI's stride measurement, through `udd_conv::animation::mobile_strides`) writes the entry, `udd-cli tool strides` exports, imports and checks it, and all replace it by copying the package's other entries as stored.

The packers also write `metadata/stride_sources.bin` (`MOSS`, `MOBILE_STRIDE_SOURCES_VERSION` = 1, stored uncompressed): for every clip a stride is measured for that has frames, its `clip_hash` in the package next to the hash of the client frames it was made from. After the header comes `u32 count`, then the records (22 bytes) sorted by body and action:

`u32 body_id, u16 action_id, u64 clip_hash, u64 source_hash`

`source_hash` (`stride_source_hash`) is the XXH64, seed 0, of the same three clips fed as for `clip_hash`, but with each frame's fields and RGBA replaced by its `u64` digest (`source_frame_digest`): the XXH64, seed 0, of the client frame as the client's files hold it, decoded before the packer filters (`MobileFrameFilters.kdl`), trims, scales or encodes it, as `u16 width, u16 height, i32 center_x, i32 center_y` and its straight-alpha RGBA. None of those steps moves a foot, so a repack carries a stride over to the new frames, under their new `clip_hash`, when the replaced package's record of the clip has the stride's `clip_hash` and the same `source_hash` as the new one (`carry_strides`); a package without the entry keeps only strides whose clip hashes the same. The frames are followed back through the package's own records (`MobileAnimClips::clip_sources`: a Classic frame's `anim*.mul` animation or `AnimationFrame*.uop` entry and stored direction, an Enhanced frame's body and frame index among the body's `AnimationFrame*.uop` frames), so `udd-cli tool strides sources` records the entry in a package packed before it existed from the client folder it was packed from, its strides unchanged. The renderer does not read it.

### 3.2 Packed 2x Frames

Both packages may also hold 2x frames made ahead of time (`--prescale`, `--prescale-max-side`; `udd-cli tool prescale-mobile-anims` on a package already packed; `udd_conv::animation::mobile_prescale`), beside the 1x frames, which stay as they are: the 1x pages, records and strides do not change, and the reader and the strides read the 1x frames alone. Off by default and not recommended: Dynamapper makes the same 2x frames at run time (SPAN 2x, [mobile_animation_motion.md](../agent_notes/mobile_animation_motion.md#ahead-of-time-instead-of-at-run-time-measured-2026-11-22)); packed, they spare it the upscale of the chosen bodies at the cost of disk. The bodies are those `MobilePrescale.kdl` (`dynamapper/assets/cc_ec_convtables/`) lists as `always`, and with a maximum side every body whose largest stored frame is at most that many pixels wide and high, but those listed as `never`; a body is chosen with all of its stored frames.

`metadata/upscaled_frames.bin` (`MOUP`, `MOBILE_UPSCALED_FRAMES_VERSION` = 1, Zstd) is a 30-byte header, `[4] magic, u32 version, u8 scale (2), u8 border (2), u8 pixel_format, u8 reserved, u32 atlas_width, u32 atlas_height, u16 gutter (0), u32 page_count, u32 frame_count`, then `page_count` page records `u32 used_width, u32 used_height` (8 bytes) and `frame_count` frame records (16 bytes) sorted by `frame`:

`u32 frame, u32 page, u16 x, u16 y, u16 width, u16 height`

`frame` is the index of the 1x frame record (`MAFR`/`MEFR`); the rectangle is its 2x canvas in page `page`, `upscaled_pages/{page:05}.{rgba8888|bc7}` (the 1x pages' format, extent and encoding, the packer's compression and page coding). A canvas is the 1x frame with a transparent border of `border` texels on each side, at `scale`: `(width + 2 * border) * scale` by `(height + 2 * border) * scale`, its anchor `(anchor + border) * scale` from the 1x frame's, as Dynamapper's run-time upscale places it. Canvases start on 4-texel block corners and take whole blocks (no gutter), so a frame's BC7 blocks are its own. The pixels are SPAN's 2x upscale of the stored 1x frame as the page decodes, on the workspace of the frame's animation record (its largest frame's canvas, in 256-texel tiles past 260x260), alpha snapped at 0.5 for Classic: the run-time upscale's output but for the page encode. A frame record without a 2x record has none; a clip is drawn from packed 2x frames only when all its frames have them. A repack without `--prescale` drops the entry and pages, and the prescale tool replaces them.

---

## 4. `world_lights.uddp`

This package stores the lights of Classic `light.mul`/`lightidx.mul` (patched by `verdata.mul` when enabled), keyed by light id, each its signed intensities as stored: positive values light, negative ones darken, as the Classic client takes them (`CLIENT_NIGHT_LIGHTING_AND_SHADOWS.md`, Classic night lighting). `pack-lights` reads only the Classic folder (`--ccdir`). `dynamapper` loads it when present and, in Classic and UOD-Painterly, uses tilemeta light-source statics to place additive world light decals; the land and static local lights of every style read them too. The lights have no colour; the runtime recolors a light's lighting pixels from `hues.uddp` when the placed static has a nonzero hue id. The `hues.uddp` package is the single runtime hue source and may be built from Classic `hues.mul` or EC `hues.uop`.

The Enhanced and KR light sprites are not here: they are `TerrainTexture.uop` entries named by the tileart (§2.3), packed in `tex_aux_ec.uddp`. Until 2026-11-12 the packer also looked up every light id the Classic files lack in `TerrainTexture.uop` as `build/terraintexture/%08u.dds`, a name space that mixes the atmosphere maps and unrelated textures with the light ids. No entry of the shipped client has such a name, so the shipped packages held only the 55 `light.mul` lights; the packer no longer reads the Enhanced folder.

**Virtual Files:**

- `metadata/slots.bin`: Dense slot manifest indexed by light id.
- `lights/{light_id:08}.i8`: the light's intensities for present slots, one signed byte per pixel (`width * height`, rows top to bottom), -31 to 31 in the shipped file. Readers: `WorldLightsPackage::read_light_intensities`; a package without these entries (packed before 2026-11-16, RGBA masks) fails to load and is repacked.

### 4.1 `WorldLightSlotRecord` Struct (10 Bytes)

| Offset | Type | Name | Description |
|--------|------|------|-------------|
| 0x00 | `u32` | `light_id` | Dense light id. |
| 0x04 | `u16` | `flags` | Bit 0 means the light payload is present. |
| 0x06 | `u16` | `width` | Light mask width in pixels. |
| 0x08 | `u16` | `height` | Light mask height in pixels. |

---

## 5. `paperdoll_ec.uddp`

The frames of the Enhanced Client's 3D paperdoll: the male (`build/paperdoll/000001/00.bin`) and female (`01.bin`) AMOU sets of `Paperdoll.uop`, decoded losslessly, with what each dress-layer item takes off in Dynamapper's paperdolls, measured from the frames, `tileart.uop` and `string_dictionary.uop` (the names in the log). `udd-cli pack pack-ec-paperdoll --ecdir <EC>` writes it (lossless Zstd 19 by default; `--zstd=LEVEL` picks another level; `--report <file>` writes every finding of the dress-layer measurement, one line each). Reader: `udd_assets::PaperdollEcPackage`, which implements `uocf::enhanced::paperdoll::PaperdollFrames`, so the shared paperdoll lookup (`plan`) runs on it as on the client files, and `decode(frame, hue, tables)` gives the pixels `FrameSets::decode` gives from `Paperdoll.uop` and `Hues.uop` (tested on every frame of the 2024 client under table, partial and shadow hues). The hue tables come from `hues.uddp`, the single hue source (`HuesPackage::ec_hue_tables_of`): built from `Hues.uop` it holds the 3,000 tables of the client exactly; built from Classic `hues.mul` it holds the 32 colours spread by its ramp, and 365 (linear ramp) or 2,401 (flat) of the 3,000 differ from the Enhanced client's.

Only frames the paperdoll can find are stored: those whose action is their set's index (`UOAnimations::FindFrameEntry`), the first of a repeated number. EC 2024: 578 male and 577 female frames, 432 with a hue mask; 110 MiB raw, 8.2 MiB stored (the sources are 6.3 MB and 2.6 MB).

**Virtual Files:**

Both manifests carry version 1 (`PAPERDOLL_EC_METADATA_VERSION`); a package of another version is refused with a message to repack it. The hue tables come from `hues.uddp`.

- `metadata/frames.bin`: magic `PDFR`, `u32` version, `u32` set count (2); per set the header box of its AMOU file (`i16` x0, y0, x1, y1) and the shadow statistics of its palette (`u8` minimum, mean and maximum inverse luminance, `u8` reserved 0), which `SHADOW_HUE` normalizes against; `u32` frame count; then one 12-byte record per frame, ascending by (set, number):

  | Offset | Type | Name | Description |
  |--------|------|------|-------------|
  | 0x00 | `u8` | `set` | 0 male, 1 female. |
  | 0x01 | `u8` | `hue_mode` | `FRAME_HUE_NONE` (0): no pixel takes a hue; `FRAME_HUE_ALL` (1): every coded pixel does; `FRAME_HUE_MASKED` (2): the `.r8` mask marks them. As in `mobile_anim_ec.uddp`. |
  | 0x02 | `u16` | `frame_number` | The number the paperdoll looks up (body, `Paperdoll` or `Appearance` value). |
  | 0x04 | `i16` | `x` | Where pixel (0, 0) goes from the paperdoll anchor: `x0` of the frame box. |
  | 0x06 | `i16` | `y` | `y0` of the frame box. |
  | 0x08 | `u16` | `width` | Frame width. |
  | 0x0A | `u16` | `height` | Frame height. |

- `frames/SS/NNNNN.rgba8888` (`DataType::Paperdoll`, 16): the straight-alpha RGBA of frame `NNNNN` of set `SS` as `AnimationFrame::decode_frame` gives it, edge pixels carrying their coverage in alpha (the lit lantern 0xA15 is 375x306 with 85,894 partly transparent texels).
- `frames/SS/NNNNN.r8` (`DataType::Paperdoll`): the hue mask of a `FRAME_HUE_MASKED` frame, one byte per pixel, `HUE_MASK_HUEABLE` where the palette colour takes the hue, else 0.
- `metadata/dress_decisions.bin`: magic `PDDD`, `u32` version, `u32` slots (bit n set for layer n of `uocf::enhanced::paperdoll::SLOT_NAMES`, no bit past 25: the layers the decisions take garments off, torso, legs, skirt, arms, chest and abovechest), `u32` count, then per decision, ascending by (item id, body): `u32` item id, `u16` body (the number of the body frame the paperdoll draws: 400, 401, 605, 606, 666, 667), `u16` kept count, then per kept garment, ascending by id, `u32` item id and `u32` texels beyond the edge. Not client data: what the packer measured each dress-layer item to take off on each player body (`udd_conv::paperdoll_ec_dress`). The client draws the shirt, trousers, skirt, sleeves and chest pieces beneath a robe, and their edges show past it; for each garment of those slots the client draws beneath the item, the packer draws the body wearing it and the item, with and without the garment, and counts the texels that vanish where the item is not opaque, beyond 16 texels of the item. A garment is kept when 1,600 or more vanish there: it is in plain view. Dynamapper's paperdolls take off every garment of the slots that the client draws beneath a drawn item with a decision, except the garments it keeps and those the packer cannot measure (without a `tileart.uop` Layer or a frame for the body), then take the draw order again; without a decision, nothing. `PaperdollOverrides.kdl` overrides a decision: its garment rules (`show items=`, `hide items=`) beat its slot rules (`hide "<slot>"`), which beat the stored decision. EC 2024: 72 dress-layer items, 372 decisions (60 item and body pairs have no frame), 113 keeping none of the garments drawn beneath the item and 259 some; of the 61,120 garments measured, 9,770 are kept and 51,350 taken off. A slot rule (the largest garment deciding its slot) would take off 458 garments in plain view and keep 2,287 whose edges alone show; deciding each garment draws all of them as measured.

---

## 6. `multis.uddp`

This package holds the multi definitions of one client source, every field of it kept: for each multi (a house, a boat,
a tent), the item tiles that make it up, placed relative to its anchor (`udd_assets::multis`; packer
`udd_conv::multis`, `udd-cli pack pack-multis`). The source is the one ClassicUO reads in a UOP install: the Classic
folder's `MultiCollection.uop`, else its `multi.mul` and `multi.idx` (patched by `verdata.mul` with
`--use-verdata`; the UOP has no patches); the Enhanced folder's `MultiCollection.uop` only when no Classic folder is
given. With both folders the Enhanced file is read too and compared with the Classic source: each multi that differs is
warned of once, and the Classic one is packed. `dynamapper` builds its multi definitions from this package; without
it, it logs that multis cannot be placed until the package is packed.

The Classic and Enhanced `MultiCollection.uop` of the clients here (2026-12) are the same: 862 multis, 178,808 parts,
4,026 of them not drawn, 1,359 with a nonzero `flag2`, 3,914 string ids. The largest multi is 5250 (4,354 parts); the
farthest part lies 26 cells from its anchor (multi 5000), within `MULTI_PART_MAX_REACH` (32), a bound of sane
definitions: Dynamapper places each part on its own cell, so no reader depends on it, and `udd-cli tool validate` only
notes a part past it. With a `tilemeta.uddp` beside the package, validate fails unless every part's item id is an item
tile. The Classic `multi.mul` of the same install is older: 800 multis with parts, 62,177 parts, 540 multis unlike their
UOP definitions (62 of them only in the UOP).

**Virtual file:** `metadata/multis.bin` (`DataType::Multi`, 8), the only entry:

| Offset | Type | Name | Description |
|--------|------|------|-------------|
| 0x00 | `[u8; 4]` | `magic` | `MLTI`. |
| 0x04 | `u32` | `version` | `MULTIS_FORMAT_VERSION` = 1. |
| 0x08 | `u32` | `source` | `MultisSource`: 1 the Classic `MultiCollection.uop`, 2 the Classic `multi.mul`, 3 the Enhanced `MultiCollection.uop`. |
| 0x0C | `u32` | `multi_count` | The multis that follow. |

Then each multi, ascending by id, none twice: `u32` multi id, `u32` part count, and its parts in source order, each:

| Offset | Type | Name | Description |
|--------|------|------|-------------|
| 0x00 | `u16` | `item_id` | The item tile drawn. |
| 0x02 | `i16` | `x` | Cells east of the anchor. |
| 0x04 | `i16` | `y` | Cells south of the anchor. |
| 0x06 | `i16` | `z` | Height above the anchor. |
| 0x08 | `u32` | `flags` | A `multi.mul` record's flags as stored; for a UOP part `MULTI_PART_VISIBLE_FLAG` (1), or 0 when the entry marks it not drawn. Bit 0 clear: the client does not draw the part. |
| 0x0C | `u32` | `flag2` | The High Seas dword of a 16-byte `multi.mul` record (0 in a 12-byte one); for a UOP part, the entry's second flag byte. The record size is not kept: 0 stands for both layouts, so a 16-byte `multi.mul` whose High Seas dwords are all 0 reads back as a 12-byte one, with every field the same. |
| 0x10 | `u32` | `string_id_count` | The string ids that follow. |
| 0x14 | `u32` x count | `string_ids` | The string (cliloc) ids a UOP part lists, in order; none from `multi.mul`. |

No bytes follow the last multi. A UOP multi listed with no parts is kept; a `multi.mul` slot without data is not a
multi. A reader refuses another magic or version (with the repack message), an unknown source, ids out of order and
bytes left over (`MultisPackage::from_manifest_bytes`). The comparison of a Classic `multi.mul` with the Enhanced UOP
looks at the fields both hold (item id, x, y, z, drawn or not, `flag2`); two UOPs are compared on the string ids too.
