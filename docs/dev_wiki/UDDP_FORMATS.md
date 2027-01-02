# UDDP Package Formats

UODynamapper does not read the client files while it draws. The packers convert them once into `.uddp` packages, and Dynamapper and the tools read those. A package holds many entries: metadata tables, and textures already in a format the GPU takes (RGBA8888, BC1 or BC7).

This page is the reference for what is inside each package, byte by byte. Read [ASSET_PIPELINE.md](ASSET_PIPELINE.md) for how the client data becomes these tables, and the [`udd-cli` guide](../../tools/udd-conv-cli/README.md) for how to pack.

**CC**, **EC** and **KR** stand for the Classic, Enhanced and Kingdom Reborn clients.

## Contents

The general part comes first: [the container](#the-container), [versions](#versions), [compression](#compression) and [Kingdom Reborn sections](#kingdom-reborn-sections). Then one section per package:

| Section | Package | Holds | Packed by (`udd-cli pack ...`) |
|---|---|---|---|
| [1](#1-mapnuddp) | `mapN.uddp` | Land cells of facet N | `pack-map`, `pack-map-statics` |
| [1.2](#12-staticsnuddp) | `staticsN.uddp` | Statics of facet N | `pack-statics`, `pack-map-statics` |
| [1.3](#13-huesuddp) | `hues.uddp` | Hue strips, the only hue source | `pack-hues` |
| [2](#2-tilemetauddp) | `tilemeta.uddp` | Tile properties, item textures, lights, animations, paperdoll tables | `pack-tilemeta`, `pack-ec-textures --tilemeta-output` |
| [3.3](#33-mobile_anim_ccuddp) | `mobile_anim_cc.uddp` | Classic mobile frames and body routing | `pack-mobile-anims` |
| [3.4](#34-mobile_anim_ecuddp) | `mobile_anim_ec.uddp` | Enhanced mobile frames and body routing | `pack-ec-mobile-anims` |
| [4](#4-world_lightsuddp) | `world_lights.uddp` | Classic `light.mul` masks | `pack-lights` |
| [5](#5-paperdoll_ecuddp) | `paperdoll_ec.uddp` | Enhanced paperdoll frames | `pack-ec-paperdoll` |
| [6](#6-multisuddp) | `multis.uddp` | Houses, boats and other multis | `pack-multis` |
| [7.2](#72-tex_art_ccuddp) | `tex_art_cc.uddp` | Classic art atlas | `pack-art` |
| [7.3](#73-tex_art_ecuddp) | `tex_art_ec.uddp` | Enhanced art atlas | `pack-ec-textures` |
| [7.4](#74-tex_land_ccuddp) | `tex_land_cc.uddp` | Classic texmap atlas | `pack-texmaps` |
| [7.5](#75-tex_land_ecuddp) | `tex_land_ec.uddp` | Enhanced land texture atlas and its routing | `pack-ec-textures` |
| [8](#8-gumps_ccuddp-and-gumps_ecuddp) | `gumps_cc.uddp`, `gumps_ec.uddp` | Interface art | `pack-gumps`, `pack-ec-gumps` |
| [9](#9-tex_aux_ecuddp) | `tex_aux_ec.uddp` | Enhanced masks, water inputs, light sprites | `pack-ec-tex-aux` |
| [10](#10-effects_ecuddp) | `effects_ec.uddp` | Enhanced particle effects | `pack-ec-effects` |
| [11](#11-kr_deltauddp) | `kr_delta.uddp` | KR client files as a delta over EC; read by the packers only | `make-kr-delta` |

All values are little-endian. All records are packed without padding unless a table shows it. The Rust types are in [`lib/udd-assets`](../../lib/udd-assets/README.md) and the container is [`lib/udd-container`](../../lib/udd-container/README.md).

## The container

A `.uddp` file is, in this order: the header, the dictionary table, the index, the compression dictionaries, and the payloads in the order the packer added them. There is no padding, and payloads are not aligned. All offsets are absolute. An index by path hash or by sparse id is sorted by that key, because the reader looks entries up by binary search.

### Header (48 bytes)

| Offset | Type | Name | Description |
|---|---|---|---|
| 0x00 | `[u8; 4]` | `magic` | `UDDP`, or `UDPI` for a patch package |
| 0x04 | `u16` | `version_major` | 1 |
| 0x06 | `u16` | `version_minor` | 0 |
| 0x08 | `u8` | `lookup_mode` | 0 by path hash, 1 by dense id, 2 by sparse id |
| 0x09 | `u8` | reserved | |
| 0x0A | `u16` | `dict_count` | Dictionaries in the table |
| 0x0C | `u32` | `file_count` | Entries in the index |
| 0x10 | `u64` | `dict_table_offset` | |
| 0x18 | `u64` | `index_offset` | |
| 0x20 | `u64` | `blob_offset` | Where the dictionaries and payloads start |
| 0x28 | `u64` | `package_hash64` | XXH64 (seed 0) of the whole file with these 8 bytes zero |

A dictionary record is 20 bytes: `u8` data type, `u8` codec, `u16` reserved, `u64` offset, `u32` size, `u32` reserved.

### Index entries

The lookup mode decides the entry:

| Mode | Entry | Used by |
|---|---|---|
| Path hash | `u64 path_hash64`, locator (24 bytes) | Most packages, whose entries have paths such as `metadata/slots.bin` |
| Dense id | locator (16 bytes); the id is the position | `mapN.uddp`, `staticsN.uddp` |
| Sparse id | `u32 id`, `u32` reserved, locator (24 bytes) | `gumps_cc.uddp`, `gumps_ec.uddp` |

The path hash is XXH64 (seed 0) of the path, with `\` turned into `/`, repeated `/` joined and a leading `./` removed. Case counts. `udd-cli tool hash-path` prints it.

A **locator** is 16 bytes: `u32 raw_size`, `u32 meta`, `u64 pos`.

| Field | Bits | Meaning |
|---|---|---|
| `meta` | 0-5 | Data type (`DataType`: art, map, gump, metadata, ...) |
| | 6-7 | Low two bits of the codec |
| | 8-15 | Top 8 bits of the size delta |
| | 16 | The Zstd payload is several independent frames |
| | 17 | High bit of the codec |
| | 18-31 | Reserved, zero |
| `pos` | 0-39 | Payload offset |
| | 40-63 | Low 24 bits of the size delta |

The size delta is the raw size minus the stored size. A payload that would not shrink is stored as it is. A reader refuses a package with a reserved bit set or an unknown codec.

A package can be 1 TiB long, and one raw entry must be below 4 GiB.

### Codecs

| Id | Codec | Payload |
|---:|---|---|
| 0 | `None` | The bytes as they are |
| 1 | `ZstdNoDict` | Zstd, in one frame or in independent frames |
| 2 | `ZstdTypeDict` | Zstd with the dictionary of the entry's data type |
| 3 | `Lz4Hc` | One LZ4 block, no size prefix |
| 4 | `Bc7FieldsZstd` | The BC7 field split, then one Zstd frame |
| 5 | `Bc7FieldsLz4Hc` | The BC7 field split, then one LZ4 block, no size prefix |

### BC7 field split

BC7 stores a texture in blocks of 16 bytes, each in one of 8 modes. The split puts fields of one kind side by side, which compresses better. Any bytes survive the round trip, but only BC7 blocks shrink. For `n` whole blocks the split stream is:

1. The mode map: one byte a block, 0 to 7, or 8 for a block whose first byte is 0 (a reserved mode).
2. For each mode in turn, the prefix record of each of its blocks: the bits between the mode bits and the index bits, padded with zeros to whole bytes.
3. For each mode in turn, the index record of each of its blocks: 45, 46, 29, 30, 78, 62, 63 and 30 bits for modes 0 to 7, padded the same way.
4. The reserved-mode blocks, 16 bytes each.
5. The bytes left over when the size is not a multiple of 16.

The mode map alone gives the length of every part, so a reader can check the stream first. It can also join only the blocks of one rectangle (`udd_container::bc7_fields::FieldsPage`). Dynamapper reads one animation clip from a large page that way.

### Texture container (`UDT1`)

Each BC7 image of `tex_aux_ec.uddp` carries its own header of 20 bytes, because its size is not in an atlas table: magic `UDT1`, `u16` version (1), `u16` format, `u32` width, `u32` height, `u32` payload length. Formats are 1 RGBA8, 2 BC7 and 3 BC1, all sRGB (`VramTextureFormat`).

### Patch packages (`.uddpi`)

A `.uddpi` is a package with the magic `UDPI` and dense ids that turns one package into another. Entry 0 is the manifest; the others are whole replacement payloads. Only the library makes and applies patches so far (`UddpiBuilder` and `UddpiApplier` in `udd-container`): no program has a command for it, and Dynamapper does not read them.

| Part | Layout |
|---|---|
| Manifest header (32 bytes) | `PMAN`, `u16` 1, `u16` 0, `u64 old_package_hash64`, `u64 new_package_hash64`, `u32 record_count`, `u32 target_lookup_mode` |
| Record by path (32 bytes) | `u64 path_hash64`, `u64 old_file_hash64`, `u64 new_file_hash64`, `u32 payload_file_id`, `u32 new_raw_size` |
| Record by id (32 bytes) | `u32 id`, `u32 payload_file_id`, `u64 old_file_hash64`, `u64 new_file_hash64`, `u32 new_raw_size`, `u32` reserved |

## Versions

Every binary table starts with a 4-byte magic and a `u32` version, except where its section says otherwise. A reader accepts only the current version. For any other it fails with "package version N is not supported; repack with the current udd-cli". There are no readers for older layouts.

Every version is 1 today. The constants are next to the readers:

| Package | Magic of the versioned entries | Constant |
|---|---|---|
| Container | `UDDP`, `UDPI`; patch manifest `PMAN` | `UDDP_VERSION_MAJOR`, `PMAN_VERSION_MAJOR` |
| `mapN.uddp` | `UMAP` (covers the chunks too) | `MAP_METADATA_VERSION` |
| `staticsN.uddp` | `USTA` (covers the chunks too) | `STATICS_METADATA_VERSION` |
| `hues.uddp` | `HUPK` (covers the package) | `HUES_FORMAT_VERSION` |
| `tilemeta.uddp` | `TMTR` (covers the package), `TMIL`, `TMTA`, `TMCP`, `TMIA`, `TMOV` | `TILEMETA_FORMAT_VERSION` |
| `mobile_anim_cc.uddp` | `MAPG`, `MAAN`, `MAFR`, `MABD` | `MOBILE_ANIM_CC_METADATA_VERSION` |
| `mobile_anim_ec.uddp` | `MEPG`, `MEAN`, `MEFR`, `MEBD`, `MEIT`, `MESH` | `MOBILE_ANIM_EC_METADATA_VERSION` |
| Both mobile packages | `MOST`, `MOSS`, `MOUP` | `MOBILE_STRIDES_VERSION`, `MOBILE_STRIDE_SOURCES_VERSION`, `MOBILE_UPSCALED_FRAMES_VERSION` |
| `world_lights.uddp` | `WLSL` | `WORLD_LIGHTS_METADATA_VERSION` |
| `paperdoll_ec.uddp` | `PDFR`, `PDDD` | `PAPERDOLL_EC_METADATA_VERSION` |
| `multis.uddp` | `MLTI` | `MULTIS_FORMAT_VERSION` |
| `tex_art_cc.uddp` | `CAPG`, `CASL` | `TEX_ART_CC_METADATA_VERSION` |
| `tex_art_ec.uddp` | `EAPG`, `EASL`; KR section `AREQ` | `TEX_ART_EC_METADATA_VERSION` |
| `tex_land_cc.uddp` | `CTXP`, `CTXS` | `TEX_LAND_CC_METADATA_VERSION` |
| `tex_land_ec.uddp` | `ELPG`, `ELSL`; KR section `ELSO`, `ELEQ` | `TEX_LAND_EC_METADATA_VERSION` |
| | `ELTP`; `terrain_overrides.json`; KR section `ELGR` | `TEX_LAND_EC_TERRAIN_PROVENANCE_VERSION`, `TERRAIN_OVERRIDES_SCHEMA_VERSION`, `TEX_LAND_EC_GRUNGE_VERSION` |
| `gumps_cc.uddp`, `gumps_ec.uddp` | `GAPG`, `GASL`; `GSHC` | `GUMP_ATLAS_METADATA_VERSION`, `SHARED_CLASSIC_GUMP_TABLE_VERSION` |
| `tex_aux_ec.uddp` | `AXSL` (covers the package); KR section `AXEQ` | `TEX_AUX_EC_METADATA_VERSION` |
| `effects_ec.uddp` | every `EF..` table | `EFFECTS_EC_METADATA_VERSION` |
| | system blobs `PSCH`, `PSNF` | `CHAOS_DESC_VERSION`, `NIF_DESC_VERSION`, `DESC_CODEC_VERSION` |
| `kr_delta.uddp` | `KRDL` | `KR_DELTA_FORMAT_VERSION` |
| BC7 images of `tex_aux_ec.uddp` | `UDT1` | `VRAM_TEXTURE_CONTAINER_VERSION` |

`udd-cli tool validate` checks the hash of a package, decodes every entry and runs the package's own reader. For packages that depend on each other, such as lights and their textures, it also checks the package beside it.

## Compression

### Defaults per package

| Package | Pixels or data | Codec | Why |
|---|---|---|---|
| `mapN.uddp` | Chunks | Zstd 19 | Smallest, and it decodes as fast as level 7 |
| `staticsN.uddp` | Chunks | Zstd 7 | Higher levels save about 3 % and decode 5 to 10 % slower |
| `tex_art_cc`, `tex_art_ec`, `tex_land_ec`, `tex_aux_ec` | BC7 | Zstd 19 | The GPU reads BC7 as it is, a quarter of the video memory of RGBA8888 |
| `tex_land_cc` | RGBA8888 | Zstd 19 | BC7 would be larger on disk and visibly worse, so the packer refuses it |
| Mobile animation pages | BC7 | Field split and Zstd 17 (codec 4) | About 8 % smaller than plain Zstd, and a clip joins only its own blocks |
| Grey masks of `mobile_anim_cc` | Data | Zstd 17 | The level of its pages |
| Single gumps, Classic | RGBA8888 | Zstd 19 | BC1 loses the exact greys that hues need and shows on enlarged coloured buttons and icons |
| Single gumps, Enhanced | BC7; BC1 for those in Classic colours | Zstd 19 | BC7 keeps soft alpha |
| Paperdoll gump pages, body gumps, `paperdoll_ec` frames | RGBA8888 | Zstd 19 (single body gumps too) | The clients hue exact greys, which block compression loses. No option changes it, and the validator refuses a lossy one |
| `effects_ec` textures | BC7; BC1 and BC3 sources as they are | Zstd 7 | |
| `effects_ec` systems | Data | Automatic: Zstd, with a dictionary when one pays | Many small blobs |
| Everything else | Data | Zstd 7 | |

A gump, art or land atlas page is stored in one of three ways, and the builder keeps the best:

- as one LZ4 block (codec 3) when that is at most 20 % larger than Zstd, because LZ4 decodes about four times as fast;
- as independent Zstd frames of 128 pixel rows, which a reader decodes on several threads, for a large page that decodes slowly;
- as one Zstd frame otherwise.

Map and statics chunks are compressed one by one, without a dictionary. Groups of chunks would save about 4 MB a facet, but every read would then decode 8 to 24 chunks to get one.

Details and figures are in [atlas_page_compression.md](../agent_notes/atlas_page_compression.md) and, for the field split, in [bc7_anim_supercompression.md](../agent_notes/bc7_anim_supercompression.md).

### Packer options

| Option | Effect |
|---|---|
| `--raw` | RGBA8888 instead of BC7 or BC1. Atlas pages are then stored uncompressed: add `--zstd=19` for lossless pages that are also compressed. Single gumps keep Zstd 19; the Classic ones are lossless without it too. |
| `--bc7` | BC7 without a compression pass, unless `--zstd` is given too. Enhanced land and Enhanced gumps keep Zstd 19. |
| `--bc1` | Classic single gumps as BC1 with Zstd 19: a smaller package with a small loss. |
| `--bc7-rdo` | BC7 altered to compress better, a loss that cannot be undone. Off by default: at the default strength most packages do not get smaller. Like `--bc7`, it needs `--zstd` for the compression pass, except for Enhanced land. |
| `--zstd=LEVEL` | Another Zstd level. A bare `--zstd` keeps the default level, but for art and auxiliary textures it means level 7 after `--raw`, `--bc7` or `--bc7-rdo`. |
| `--stored` | Map and statics chunks uncompressed: the fastest to read, about 6.6 times (map) and 2.8 times (statics) as large |
| `--page-coding` | Mobile pages: `fields-zstd` (default), `zstd` or `fields-lz4hc` |
| `--bc7-quality` | Mobile pages, GPU encoder: `fast` (default), `veryfast` or `ultrafast` |
| `--bc7-lossy` | Mobile pages: `lossless` (default), `minimal`, `slight` or `moderate`, for smaller packages at some loss of quality |
| `--bc-encode-device` | Where BC7 and BC1 are encoded: `auto` (the GPU when there is one), `cpu` or `gpu` |

`pack-ec-textures` has the format options twice more, as `--art-...` and `--land-...`, for one of its two packages.

### Why BC7 for textures

The clients store most textures as DXT1, which has one bit of alpha. BC7 takes twice the space of DXT1 before compression, but it keeps soft alpha (water, foliage), keeps the detail an upscale adds, and gives every page one format, which a texture array needs.

## Kingdom Reborn sections

`tilemeta.uddp`, `tex_art_ec.uddp`, `tex_land_ec.uddp` and `tex_aux_ec.uddp` can each hold the Kingdom Reborn version of themselves in one entry, `kr/package.uddp`. It is a whole package of the same layout, version and reader, stored uncompressed so that it is read in place. The packers build it from [`kr_delta.uddp`](#11-kr_deltauddp) or from a KR client folder.

| Section of | Content | Reader |
|---|---|---|
| `tilemeta.uddp` | Complete KR tables | `TileMetaPackage::kr_tilemeta` |
| `tex_art_ec.uddp`, `tex_aux_ec.uddp` | Only the images KR draws differently | `kr_overlay` |
| `tex_land_ec.uddp` | Complete tables, but only the land pages KR draws differently | `TexLandEcPackage::kr_land` |

The last three are **overlays**: what they leave out is read from the package around them. The entry `metadata/ec_equivalents.bin` lists the ids they leave out:

| Part | Layout |
|---|---|
| Header (8 bytes) | Magic `AREQ` (art), `AXEQ` (auxiliary) or `ELEQ` (land), `u32` version |
| Record (8 bytes), sorted by id | `u32 id` (art id, texture key or land texture id), `f32 difference` from the EC image, in 8-bit levels |

- An id that is neither in the section nor in the list has no image.
- The art reader refuses a section that both holds and lists an id. The auxiliary one may leave its reserved keys to the outer package.
- `udd-cli tool validate` checks that every listed id is in the outer package.

How the packers compare the two clients is in [kr_sections_in_ec_packages.md](../agent_notes/kr_sections_in_ec_packages.md).

---

## 1. `mapN.uddp`

The land of facet N, in chunks of 32 x 32 tiles. Lookup is by dense id. Ids run down the columns: `chunk_x * height_chunks + chunk_y`. One metadata record follows the last chunk.

A chunk is 1024 cells of 4 bytes, row by row:

| Offset | Type | Name | Description |
|---|---|---|---|
| 0x00 | `u16` | `r` | Land id |
| 0x02 | `u16` | `g` | `(z + 128) mod 2^16`. A reader takes `(g as i16) - 128`. |

The z of a cell is from -512 to 511 (10 bits). The Classic files only reach -128 to 127; the wider range is for custom maps.

### 1.1 Map Metadata Record

| Offset | Type | Name | Description |
|---|---|---|---|
| 0x00 | `[u8; 4]` | `magic` | `UMAP` |
| 0x04 | `u32` | `version` | 1; it covers the chunk layout too |
| 0x08 | `u32` | `map_id` | Facet number |
| 0x0C | `u32` | `width_tiles` | |
| 0x10 | `u32` | `height_tiles` | |
| 0x14 | `u32` | `chunk_count` | Chunks before this record |
| 0x18 | `i16` | `min_z` | Lowest z of the land and statics |
| 0x1A | `i16` | `max_z` | Highest z of the land and statics |

Dynamapper takes the size of the map from this record. It sets the range of heights it streams and draws from `min_z` and `max_z`.

A record of 24 bytes, without the two z fields, is also valid. It means -128 to 127, so a writer of a map with other heights must write both fields.

### 1.2 `staticsN.uddp`

The statics (placed items) of facet N, in the same chunks and with the same ids as the map. A chunk is an array of 8-byte records. A chunk without statics is an empty entry.

| Offset | Type | Name | Description |
|---|---|---|---|
| 0x00 | `u16` | `graphic` | Item id |
| 0x02 | `u8` | `x` | Tile within the chunk |
| 0x03 | `u8` | `y` | Tile within the chunk |
| 0x04 | `i16` | `z` | -512 to 511; the reader refuses anything else |
| 0x06 | `u16` | `hue` | |

The last entry is the metadata record: `USTA`, `u32` version, `u32 map_id`, `u32 chunk_count`. Dynamapper checks that the facet and the chunk count match the loaded map.

### 1.3 `hues.uddp`

The only source of hues at run time. It is built from the Classic `hues.mul` or the Enhanced `Hues.uop`.

| Entry | Content |
|---|---|
| `metadata/package.bin` | `HUPK`, `u32` version |
| `metadata/hues.csv` | One row per hue: `hue_id,name,table_start,table_end,texture_column,texture_row,palette_width_pixels,flags`. Bit 0 of `flags`: the hue exists. |
| `textures/hues.rgba8888` | 1024 x 1024 RGBA8888. Each hue is a strip of 256 texels, and texel `x` is the colour for a source pixel whose red byte is `x`. |

`hues.mul` has 32 colours a hue. `--hue-ramp` says how they fill the 256 texels: `linear` (the default, as in the Enhanced client's file) or `flat`.

---

## 2. `tilemeta.uddp`

Everything the renderer and the paperdolls need to know about a tile, from the Classic `tiledata.mul` and the Enhanced `tileart.uop`. The tables with fixed records are read without a copy.

| Entry | Content |
|---|---|
| `metadata/land.bin` | Array of [`TileMetaLandTile`](#21-tilemetalandtile), by land id |
| `metadata/items.bin` | Array of [`TileMetaItemTile`](#22-tilemetaitemtile), by item id |
| `metadata/item_lights.bin` | [Light sprites](#23-tilemetaitemlight) of the items |
| `metadata/item_texture_refs_index.bin`, `metadata/item_texture_refs.bin` | [Texture references](#24-item-texture-references) of the items |
| `metadata/item_materials.json` | The shader material of each item, block by block. An item whose block 0 is `UOWaterShader` is drawn as water (`uses_water_shader`). |
| `metadata/item_animations.bin` | [Frame lists](#25-item-animations) of animated items |
| `metadata/item_definitions.bin`, `metadata/classic_paperdoll.bin` | [Paperdoll tables](#26-paperdoll-tables) |
| `metadata/tileart_records.bin` | [Every `tileart.uop` record](#27-raw-tileart-records), byte for byte |
| `metadata/overrides.bin` | Optional: [what the overrides changed](#28-tilemeta-overrides) |
| `kr/package.uddp` | Optional: the [Kingdom Reborn section](#kingdom-reborn-sections) |

All entries but the two optional ones are required.

The KR section is built the same way from `tiledata.mul` and the KR `tileart.uop`. Two things differ. The sampling starts of its items follow the art each item is drawn from, KR's or the Enhanced one. Its Enhanced animation table is empty, because the KR client files the packers read hold no animation definitions.

### 2.1 `TileMetaLandTile`

40 bytes, aligned to 8.

| Offset | Type | Name | Description |
|---|---|---|---|
| 0x00 | `u32` | `tile_id` | Land id |
| 0x04 | `u16` | `texture_id` | Texmap id |
| 0x06 | `u8` | `tile_type` | Always 0 |
| 0x07 | `u8` | padding | |
| 0x08 | `u64` | `flags` | `TaeFlag` bits, from `tiledata.mul` |
| 0x10 | `[u8; 4]` | `radar_color` | RGBA |
| 0x14 | `[u8; 20]` | `name` | ASCII, ends at the first zero |

### 2.2 `TileMetaItemTile`

64 bytes, aligned to 8.

| Offset | Type | Name | Description |
|---|---|---|---|
| 0x00 | `u32` | `tile_id` | Item id |
| 0x04 | `u8` | `weight` | |
| 0x05 | `u8` | `quality` | Layer of a wearable item, or light id of a light source |
| 0x06 | `u8` | `quantity` | |
| 0x07 | `u8` | `hue_extra` | |
| 0x08 | `u64` | `flags` | `TaeFlag` bits: the Classic and the Enhanced flags merged in one mask |
| 0x10 | `u16` | `anim_id` | Body drawn when the item is worn |
| 0x12 | `u8` | `stacking_offset` | |
| 0x13 | `u8` | `value` | |
| 0x14 | `i8` | `height` | |
| 0x15 | `u8` | `_pad1` | Visual kind: 0 regular art, 1 surface-like |
| 0x16 | `u16` | `ec_art_flags` | Bit 0 `USE_NEW_ART`, bit 1 `ANIMATED`; see below |
| 0x18 | `[u8; 4]` | `radar_color` | RGBA |
| 0x1C | `[u8; 20]` | `name` | ASCII, ends at the first zero |
| 0x30 | `u32` | `ec_texture_id` | Texture of the Enhanced art |
| 0x34 | `i16` x 2 | `ec_start_x`, `ec_start_y` | Where the trimmed `tex_art_ec` image starts in that texture |
| 0x38 | `u32` | `cc_texture_id` | Texture of the Classic art |
| 0x3C | `i16` x 2 | `cc_start_x`, `cc_start_y` | The same start for the Classic art |

- `USE_NEW_ART`: the official Enhanced client draws this item with the new art, and all others with classic-looking art. Dynamapper ignores the bit. It draws the Enhanced art wherever the package has it, then the Classic art.
- `ANIMATED`: the Enhanced client plays the item's frames.
- A crop of the source texture at `ec_start`, with the size of the item's atlas slot, gives exactly the pixels of the slot. The hue masks of Enhanced sprites rely on it. See [tex_art_ec_trimming.md](rendering/tex_art_ec_trimming.md).
- An item is a light source when `flags & 0x00800000` is set. Classic draws it with light `quality` of [`world_lights.uddp`](#4-world_lightsuddp), and the hue of the placed static colours the light.

### 2.3 `TileMetaItemLight`

The light sprites of the Enhanced and KR clients. An item has one when the shader block 3 of its `tileart.uop` record names a texture; the light-source flag plays no part. The entry is `TMIL`, `u32` version, `u32` count, then 20-byte records sorted by item:

| Offset | Type | Name | Description |
|---|---|---|---|
| 0x00 | `u32` | `tile_id` | Item id |
| 0x04 | `u32` | `light_texture_entry` | `TerrainTexture.uop` entry; the image is in [`tex_aux_ec.uddp`](#9-tex_aux_ecuddp) |
| 0x08 | `f32` | `scale` | The sprite is drawn at `scale * sqrt(2) / 66` world units per pixel |
| 0x0C | `f32` | `offset_x` | World units along the camera's right |
| 0x10 | `f32` | `offset_y` | World units along the camera's up |

The geometry is explained in [light_sprite_proposal.md](../agent_notes/light_sprite_proposal.md).

### 2.4 Item texture references

An Enhanced item can use several textures: its art, masks, noise, water maps. `item_texture_refs_index.bin` has one span per item: `u32 start`, `u16 len`, `u16` padding. `item_texture_refs.bin` is `TMTR`, `u32` version, then the 24-byte references:

| Offset | Type | Name | Description |
|---|---|---|---|
| 0x00 | `u32` | `texture_id` | |
| 0x04 | `u8` | `texture_type` | Logical family: 1 world art, 2 legacy art, 3 enhanced art, 4 textures, 5 effects, 6 system textures, 7 shader resources |
| 0x05 | `u8` | `block_index` | Shader block of the `tileart.uop` record |
| 0x06 | `u8` | `item_index` | Position in the block |
| 0x07 | `u8` | `flags` | 1 not the main texture of its block; 2 the texture `ec_texture_id` names |
| 0x08 | `f32` | `texture_stretch` | |
| 0x0C | `u8` | `source_kind` | How the client loads it: 0 as usual, 2 repeating past its edges; with any other value it loads nothing |
| 0x0D | `u8` | `physical_package` | 1 `Texture`, 2 `LegacyTexture`, 3 `TerrainTexture`, 4 `EffectTexture`, 5 `SystemTextures`, 6 `ShaderResources` |
| 0x0E | `u8` | `stable_role` | What the shader uses it for; see below |
| 0x0F | `u8` | reserved | |
| 0x10 | `u32` | `sampler_index` | The client never reads it |
| 0x14 | `u32` | `uv_set` | |

Roles: 1 base, 2 second base, 3 blend alpha, 4 coverage alpha, 5 noise, 6 hue mask, 7 water bump, 8 water reflection, 9 fourth water stage, 10 light, 11 unused. 0 is unknown in all three lists. The role follows from the shader's name and the position of the texture; the table is in [ENHANCED_CLIENT_FILES.md](../../lib/uocf/src/enhanced/ENHANCED_CLIENT_FILES.md), section 5.

### 2.5 Item animations

`metadata/item_animations.bin` lists the frames of every animated item, from `animdata.mul` for Classic and `AnimationDefinition.uop` for Enhanced. It is `TMIA`, `u32` version, three `u32` counts (Classic records, Enhanced records, frame ids), then:

| Part | Layout |
|---|---|
| Classic record (12 bytes) | `u32 tile_id`, `u32 first_frame`, `u8 frame_count` (1 to 64), `u8 frame_interval` and `u8 phase` in ticks of 100 ms, `u8 start_index` |
| Enhanced record (16 bytes) | `u32 tile_id`, `u32 first_frame`, `u32 frame_count`, `f32 frame_interval` in seconds |
| Frame id | `u32` item id |

Each table is sorted by item. Equal frame lists are stored once, for both clients. An interval of 0 is valid. How the Classic client counts the ticks is in [classic_item_animation.md](../client_research/ghidra-item-animation/results/classic_item_animation.md).

A folder without its source file gives an empty table, with a warning.

### 2.6 Paperdoll tables

`metadata/item_definitions.bin` holds the parts of `tileart.uop` that both paperdolls read (`uocf::enhanced::paperdoll`, `uocf::classic::ui::paperdoll_gump`). It has no magic. After a `u32` count come records of variable length, sorted by entry id:

1. `u32` entry id.
2. `u8` presence mask. Bits 0 to 4: layer, appearance, race, gender and paperdoll of the first property list. Bits 5 and 6: appearance and paperdoll of the second. Bit 7: the stored tile id differs from the entry id.
3. `u8` number of filters.
4. `u32` stored tile id, only with bit 7.
5. `u32` per property present, in bit order.
6. The filters, each a `u8` kind and its rows:

| Kind | Meaning | Rows |
|---:|---|---|
| 0 | Appearance by body type of the wearer | `u16` count, then `u32` body type, `u32` appearance |
| 1 | Appearance by gender of the wearer | `u8` gender, `u32` appearance |
| 2 | Animation by body type of the wearer; only the Classic paperdoll reads it | As kind 0 |

`metadata/classic_paperdoll.bin` holds the other tables of the Classic paperdoll: `TMCP`, `u32` version, four `u32` counts, then the four parts, each sorted by its first field.

| Part | Record |
|---|---|
| Bodies `mobtypes.txt` marks for UOP frames | `u32` body |
| `Equipconv.def` | `u32` body, `u32` equipment, `i32` converted id, `i32` gump, `u32` hue |
| `gump.def` | `u32` gump, `u32` hue, `u32` first target, `u32` target count |
| Targets of `gump.def` | `u32` gump |

### 2.7 Raw tileart records

`metadata/tileart_records.bin` keeps every `tileart.uop` record as the client stores it, so no field is lost to the tables above. It is `TMTA`, `u32` version, `u32` count, then an index of 16-byte records (`u64` hash of the file name, `u32` entry id or `u32::MAX`, `u32` length), then the record bytes in the same order. The index is sorted by entry id, records without an id last. `TileMetaTileArtRecords::parse(entry_id)` decodes one.

### 2.8 Tilemeta overrides

[`TilemetaOverrides.kdl`](../../dynamapper/assets/cc_ec_convtables/TilemetaOverrides.kdl) holds reviewed corrections to the Enhanced flags and lights: `add` and `remove` for flags, `kr-light` to take the light of the KR section. The packers apply it at the end; `udd-cli tool apply-tilemeta-overrides` applies a file to a finished package. The KR section is never changed.

`metadata/overrides.bin` keeps the values from before, so a second run starts from the clients' values again:

| Part | Layout |
|---|---|
| Header | `TMOV`, `u32` version, `u64` digest of the overrides file (XXH64 of its normalised text; comments and layout do not count) |
| Flags | `u32` count, then `u32` item id, `u64` flags before |
| Lights | `u32` count, then `u32` 1 if the item had a light, and its `TileMetaItemLight` before |

The corrections fit the Enhanced and KR art. For items drawn with Classic art, Dynamapper undoes them in memory (`TileMetaPackage::without_overrides`).

---

## 3. Mobile animations

`mobile_anim_cc.uddp` and `mobile_anim_ec.uddp` hold the frames of creatures, people and worn items in atlas pages. This part is common to both:

- A frame is stored without its transparent border. `center_x` and `center_y` are moved by what was cut, so the frame stays where the client draws it.
- The gutter around a frame repeats its edge pixels (see [gutters](#71-atlas-pages)).
- Before packing, each body's frames pass the cleanup filter that [`MobileFrameFilters.kdl`](../../dynamapper/assets/cc_ec_convtables/MobileFrameFilters.kdl) gives it: `none`, `highlight` or `median`. It changes only the colour of solid texels. After an edit of the table the package must be packed again.
- In `mobile_anim_ec.uddp` the light the client painted into the creatures is then evened, for the bodies [`MobileCreatureLight.kdl`](../../dynamapper/assets/cc_ec_convtables/MobileCreatureLight.kdl) does not leave out ([what it does](ASSET_PIPELINE.md#the-light-of-enhanced-creatures)). Only colours change, never alpha or the hue mask, and nothing in the package tells whether it was done. People and worn items keep the client's light.
- `metadata/pages.bin` starts with a 26-byte header: magic, `u32` version, `u32` atlas width, `u32` atlas height, `u32` gutter, `u8` pixel format (0 RGBA8888, 1 BC7), `u8` packing mode (0 tightest, 1 aligned to BC7 blocks), `u32` page count. The other tables start with magic, `u32` version, `u32` count.
- Pages are `pages/NNNNN.rgba8888` or `pages/NNNNN.bc7`.
- A page index of `u32::MAX` and a page frame index of `u16::MAX` mean that the frame is missing.

Classic frames store 5 directions and mirror the other 3 (`classic_stored_direction`).

### 3.1 Measured Strides

`metadata/strides.bin`, optional, in both packages: how far a body's planted feet travel in one cycle of its walk and run. Dynamapper paces those cycles by it, so feet do not slide ([mobile_animation_motion.md](../agent_notes/mobile_animation_motion.md#walk-pace)). Without a stride a clip keeps the client's timing.

The entry is `MOST`, `u32` version, `u32` count, then 30-byte records sorted by body and action:

| Type | Name | Description |
|---|---|---|
| `u32` | `body_id` | |
| `u16` | `action_id` | |
| `u64` | `clip_hash` | Hash of the three clips measured. The stride applies only while it still matches. |
| `f32` | `stride_tiles` | The median of the three below; NaN when the clip gave no usable stride |
| `f32` x 3 | `facing_tiles` | The stride facing south, south-west and west (server directions 4, 5, 6); NaN when nothing was measured |

A stride of 1 is 44 pixels on screen, whatever the facing. A step along a screen diagonal covers 31.1 pixels, so there Dynamapper counts sqrt(2) times as many tiles a cycle.

`clip_hash` (`stride_clip_hash`) is the XXH64 (seed 0) of the three clips. For each facing it takes `u8` 0 when there are no frames, else `u8` 1, `u8 mirrored`, `u32 frame_count`, and for each frame `u16 width`, `u16 height`, `i32 anchor_x`, `i32 anchor_y` and the straight-alpha RGBA. Empty and skipped frames do not count.

`metadata/stride_sources.bin`, which the packers write, ties each clip to the client frames it came from. A repack can then keep a stride when only the filter or the encoding changed. It is `MOSS`, `u32` version, `u32` count, then 22-byte records: `u32 body_id`, `u16 action_id`, `u64 clip_hash`, `u64 source_hash`. `source_hash` is computed as `clip_hash`, but each frame is replaced by the hash of the client's own frame, before any filter, trim or scale. The renderer does not read this entry.

Both entries are stored uncompressed. `udd-cli tool strides` measures, exports, imports and checks strides.

### 3.2 Packed 2x Frames

Optional, off by default, and not recommended: Dynamapper makes the same 2x frames at run time ([mobile_animation_motion.md](../agent_notes/mobile_animation_motion.md#ahead-of-time-instead-of-at-run-time-measured-2026-11-22)). Packed frames spare it that work and make the package larger. The packers write them with `--prescale`, or `--prescale-max-side` for all bodies up to a size; `udd-cli tool prescale-mobile-anims` adds them to a finished package. [`MobilePrescale.kdl`](../../dynamapper/assets/cc_ec_convtables/MobilePrescale.kdl) lists the bodies.

`metadata/upscaled_frames.bin` is a 30-byte header, the page records, then the frame records sorted by frame:

| Part | Layout |
|---|---|
| Header | `MOUP`, `u32` version, `u8` scale (2), `u8` border (2), `u8` pixel format, `u8` reserved, `u32` atlas width, `u32` atlas height, `u16` gutter (0), `u32` page count, `u32` frame count |
| Page record (8 bytes) | `u32 used_width`, `u32 used_height` |
| Frame record (16 bytes) | `u32` index of the 1x frame record, `u32` page, `u16 x`, `u16 y`, `u16 width`, `u16 height` |

Pages are `upscaled_pages/NNNNN.rgba8888` or `.bc7`. A 2x frame is the 1x frame with a transparent border of 2 texels on each side, doubled: `(width + 4) * 2` by `(height + 4) * 2`, with its anchor at `(anchor + 2) * 2`. It starts on a BC7 block and takes whole blocks. The 1x pages, records, strides and grey masks do not change. A clip is drawn from packed frames only when all its frames have them.

### 3.3 `mobile_anim_cc.uddp`

Built from `anim*.mul`, `AnimationFrame*.uop`, `Body.def`, `Bodyconv.def`, `mobtypes.txt` and `AnimationSequence.uop`.

| Entry | Magic | Record |
|---|---|---|
| `metadata/pages.bin` | `MAPG` | 24 bytes: `u32 page_index`, `u32 frame_count`, `u32 atlas_width`, `u32 atlas_height`, `u32 used_width`, `u32 used_height` |
| `metadata/animations.bin` | `MAAN` | 22 bytes, one per body, action and stored direction |
| `metadata/frames.bin` | `MAFR` | 24 bytes: `u32 animation_index`, `u16 frame_index`, `u32 page_index`, `u16 page_frame_index`, `u16 x`, `u16 y`, `u16 width`, `u16 height`, `i16 center_x`, `i16 center_y` |
| `metadata/bodies.bin` | `MABD` | 28 bytes, one per body the server can send |
| `masks/NNNNN.bin` | none | The grey masks of page `NNNNN`, below |

**Animation record**

| Type | Name | Description |
|---|---|---|
| `u16` | `body_id` | Body that owns the frames |
| `u16` | `action_id` | |
| `u8` | `direction` | |
| `u8` | `file_index` | 0 for `anim.mul`, 1 for `anim2.mul`, ... |
| `u32` | `source_index` | |
| `u32` | `frame_start` | First frame record |
| `u16` | `frame_count` | |
| `u16` | `flags` | Bit 14: from `AnimationFrame*.uop` |
| `f32` | `fps` | Speed the client's animation sequence gives; 0 (`NO_SEQUENCE_FPS`) when there is none, which plays at 80 ms a frame |

**Body record.** The packer follows the client's routing files once and stores the answer. A body without a record draws nothing.

| Type | Name | Description |
|---|---|---|
| `u16` | `body_id` | Body the server sends |
| `u16` | `frames_body_id` | Body whose frames it uses |
| `u8` | `file_index` | File of those frames; 0 for UOP frames |
| `u8` | `flags` | 1 UOP frames; 2 `mobtypes.txt` marks this body itself for UOP frames |
| `u8` | `group_type` | Action layout: 0 monster, 1 sea monster, 2 animal, 3 human, 4 equipment |
| `i8` | `mount_height` | From `Bodyconv.def` |
| `u32` | `mob_type_flags` | From `mobtypes.txt`; bit 31 set when the body has a row |
| `u16` | `hue` | From `Body.def` |
| `u16` | `move_action_set` | Index of a set below; 0xFFFF for none |
| `u16` x 6 | `movement_actions` | Stand, walk and run, on foot and then mounted |

`bodies.bin` has a 16-byte header: magic, version, body count, set count. The move action sets follow the bodies, 18 bytes each: `u16` actions for war, peace and mounted, each for stand, walk and run, 0xFFFF where the sequence has none. The rules behind them are in [classic_frames.md](../client_research/ghidra-classic-frames/results/classic_frames.md#movement-actions).

**Grey masks.** A hue has 32 colours, and Classic picks one by the 5-bit red of a texel. A partial hue changes only the grey texels. BC7, the cleanup filter and upscaling do not keep exact greys, so the packer stores which texels are grey: opaque, with red, green and blue equal in the 5 bits the client stores. It looks at the client's own frame, before the filter and any upscale. Every page has an entry `masks/NNNNN.bin`:

- First one byte per frame, in the order of `page_frame_index`: 0 when no opaque texel is grey, 1 when all are, 2 when the frame has a mask. Zeros fill up to a multiple of 4 bytes.
- Then the masks of the frames with a 2, in the same order and laid out as those of [Classic art](#72-tex_art_ccuddp), at the size the page stores the frame.

To draw a grey texel, take `v`, the rounded mean of the red, green and blue the page gives. Without a hue the texel is `(v, v, v)`; with one it is entry `min(31, (v + 4) >> 3)` of the hue. The other texels keep the page's colour under a partial hue; a full hue picks theirs by their red.

In a frame upscaled by the packer, a texel has the bit of the client texel it lies over. Where the upscale widened the outline of a frame with a mask, that client texel is transparent, so the bit is 0. The [packed 2x frames](#32-packed-2x-frames) have no masks of their own: a texel there uses the bit of the 1x texel it lies over, and 0 in the border.

A package without these entries is older than the masks and still reads. Dynamapper does not hue mobiles yet, so it does not read them.

### 3.4 `mobile_anim_ec.uddp`

Built from `AnimationFrame*.uop`, `AnimationSequence.uop` and the creature records of `tileart.uop`. The client's own rules are in [uosa_animation.md](../client_research/ghidra-animation/results/uosa_animation.md).

| Entry | Magic | Record |
|---|---|---|
| `metadata/pages.bin` | `MEPG` | 25 bytes: as the Classic page record, then `u8 flags` (1: the page has a hue mask) |
| `metadata/animations.bin` | `MEAN` | 43 bytes, sorted by body, action and direction |
| `metadata/frames.bin` | `MEFR` | 34 bytes |
| `metadata/bodies.bin` | `MEBD` | 44 bytes, sorted by body |
| `metadata/items.bin` | `MEIT` | Item rows of `EcMobileAnimations.kdl`: after the count, `u32` length of the strings; 21-byte records; the strings |
| `metadata/source_hints.bin` | `MESH` | 15 bytes: `i32 item_id`, `u16 action_id`, `u8 uop_index`, `u32 block_index`, `u32 file_index` |
| `masks/NNNNN.r8` | | Hue mask of a page, one byte a texel |

An item record is `i32 item_id`, `i16 item_type`, `i16 layer`, `u8 flags`, `u32 name_start`, `u16 name_len`, `u32 source_hint_start`, `u16 source_hint_count`. Flags: 1 male, 2 female, 4 gargoyle.

**Animation record**

| Type | Name | Description |
|---|---|---|
| `u32` | `body_id` | Body the server sends |
| `u16` | `action_id` | |
| `u8` | `direction` | 0 to 7 |
| `u32` | `frame_start` | First frame record |
| `u16` | `frame_count` | |
| `u16` | `flags` | 1 mirrored, 2 no sequence, 4 undirected, 8 stand action |
| `u32` | `source_body_id` | Body that owns the frames |
| `u16` | `resolved_action_id` | Action whose frames are shown |
| `u16` | `alias_action_id` | Alias in the sequence; 0xFFFF for a plain action |
| `u16` | `resolved_action_id_no_flying` | The same with flying animations off |
| `f32` | `fps` | |
| `f32` | `fps_no_flying` | |
| `u32` | `skipped_frame_mask` | Bit `i`: frame `i` is not shown |
| `i8` x 2 | `rider_offset_x`, `rider_offset_y` | Where a rider sits when this body is the mount |
| `i16` x 2 | `extra_offset_x`, `extra_offset_y` | Offset of every layer |

- Each action has 8 records. Directions 0 to 2 are mirrored: they point at the frames of direction `6 - direction`, drawn flipped about the anchor.
- A frame the client files lack keeps its place in the count, with a missing page index.
- A body with no sequence (flag 2) gets its actions from the frames themselves, at 16 frames a second. Its frames are split in 5 directions when their count allows. Otherwise every direction shows them all (flag 4).
- An action the sequence lacks falls back to the lowest plain action. `resolve_animation` does that and picks the flying or no-flying record.

**Frame record**

| Type | Name | Description |
|---|---|---|
| `u32` | `animation_index` | |
| `u16` | `frame_index` | |
| `u16` | `source_frame_index` | 0xFFFF when the client files lack the frame |
| `u16` | `source_action` | |
| `u16` | `source_frame_number` | |
| `u32` | `page_index` | |
| `u16` | `page_frame_index` | |
| `u16` x 4 | `x`, `y`, `width`, `height` | |
| `i16` x 2 | `center_x`, `center_y` | The anchor |
| `u8` | `hue_mode` | 0 no pixel takes a hue, 1 every pixel does, 2 those the page mask marks with 255 |
| `u8` x 3 | `shadow_min`, `shadow_mean`, `shadow_max` | Inverse luminance of the source palette, for the shadow hue 0x4001 |

A hued pixel takes texel `red` of the hue strip and keeps its alpha. The shadow hue, the look of a dead bonded pet, turns every pixel black with an alpha that depends on its colour and the three statistics.

**Body record**

| Type | Name | Description |
|---|---|---|
| `u32` | `body_id` | Body the server sends |
| `u32` | `sequence_id` | Animation sequence it plays |
| `u32` | `frames_body_id` | Body whose frames it uses |
| `u32` | `appearance_body_id` | Body the client asks for |
| `u16` | `forced_hue` | Hue of a ghost, whatever hue the mobile has |
| `u16` | `flags` | 1 ghost, 2 frames of body 0 because the appearance has none, 4 no creature record, 8 no sequence, 16 has a race, 32 has a gender |
| `u32` | `sequence_stored_id` | A worn item is drawn only when its body type equals this |
| `u8` | `race` | Valid with flag 16 |
| `u8` | `gender` | Valid with flag 32 |
| `u16` x 9 | `move_actions` | War, peace and mounted, each for stand, walk and run; 0xFFFF for none |

**Layer positions.** On foot every layer sits at `(extra.x, extra.y - 15)` from the anchor. Mounted, the mount sits at the rider's offset plus its own, and the rider's layers add the mount's rider offset. `mobile_layer_offsets(body, mount)` computes both. The y of these offsets points up on the screen.

The package does not carry the effects of a sequence's frames, such as footstep sounds. The particle effects of frames are in [`effects_ec.uddp`](#10-effects_ecuddp).

---

## 4. `world_lights.uddp`

The light masks of the Classic `light.mul`, patched by `verdata.mul` when asked. Classic draws them as lights on the world, and its local lights of land and statics read them. The other three styles draw the light sprites of the Enhanced and KR clients, which are in [`tex_aux_ec.uddp`](#9-tex_aux_ecuddp). Their local lights read `light.mul` only when **Local Lights** is set to it.

| Entry | Content |
|---|---|
| `metadata/slots.bin` | `WLSL`, `u32` version, `u32` count, then one record per light id |
| `lights/NNNNNNNN.i8` | One signed byte per pixel, rows from the top, -31 to 31. Positive values light and negative ones darken. |

### 4.1 `WorldLightSlotRecord`

10 bytes.

| Offset | Type | Name | Description |
|---|---|---|---|
| 0x00 | `u32` | `light_id` | |
| 0x04 | `u16` | `flags` | Bit 0: the light exists |
| 0x06 | `u16` | `width` | Pixels |
| 0x08 | `u16` | `height` | Pixels |

A light has no colour of its own. The hue of the placed static gives it one. See [CLIENT_NIGHT_LIGHTING_AND_SHADOWS.md](rendering/CLIENT_NIGHT_LIGHTING_AND_SHADOWS.md).

---

## 5. `paperdoll_ec.uddp`

The frames of the Enhanced client's paperdoll, male and female, decoded without loss from `Paperdoll.uop`. It also holds what each robe or other covering item hides, which the packer measures. `--report FILE` writes that measurement.

| Entry | Content |
|---|---|
| `metadata/frames.bin` | `PDFR`: the sets and the frame records |
| `frames/SS/NNNNN.rgba8888` | Straight-alpha RGBA of frame `NNNNN` of set `SS` |
| `frames/SS/NNNNN.r8` | Hue mask of a frame with hue mode 2: 255 where a pixel takes the hue |
| `metadata/dress_decisions.bin` | `PDDD`: what each covering item hides |

`frames.bin` is the magic, `u32` version, `u32` set count (2). Then per set: `i16` x0, y0, x1, y1 of the source file's box, and `u8` minimum, mean, maximum inverse luminance of its palette, `u8` reserved. Then a `u32` frame count and 12-byte records sorted by set and number:

| Offset | Type | Name | Description |
|---|---|---|---|
| 0x00 | `u8` | `set` | 0 male, 1 female |
| 0x01 | `u8` | `hue_mode` | 0 none, 1 all pixels, 2 masked |
| 0x02 | `u16` | `frame_number` | The number the paperdoll looks up |
| 0x04 | `i16` x 2 | `x`, `y` | Where pixel (0, 0) goes from the paperdoll's anchor |
| 0x08 | `u16` x 2 | `width`, `height` | |

**Dress decisions.** In the client, the edges of a shirt or trousers show past a robe. Dynamapper takes off the garments a covering item hides. The packer draws each player body with and without each garment and counts the texels that vanish more than 16 texels away from the item. A garment with 1,600 or more such texels is in plain view, and is kept.

`dress_decisions.bin` is the magic, `u32` version, `u32` mask of the layers the decisions cover, `u32` count, then per decision, sorted by item and body: `u32` item id, `u16` body, `u16` kept count, and per kept garment `u32` item id, `u32` texels in view. Rules in `PaperdollOverrides.kdl` come before a decision; `udd-cli tool export-kdl` writes the decisions in that form.

The hues come from `hues.uddp`. Only a `hues.uddp` built from the Enhanced `Hues.uop` gives the Enhanced client's exact colours.

---

## 6. `multis.uddp`

The multis: houses, boats, tents, each a list of item tiles placed around an anchor. The packer reads the Classic `MultiCollection.uop`, else `multi.mul` and `multi.idx`. It reads the Enhanced `MultiCollection.uop` when no Classic folder is given. With both folders it packs the Classic one and warns of each multi that differs. Without this package Dynamapper cannot place multis.

The only entry, `metadata/multis.bin`, starts with:

| Offset | Type | Name | Description |
|---|---|---|---|
| 0x00 | `[u8; 4]` | `magic` | `MLTI` |
| 0x04 | `u32` | `version` | 1 |
| 0x08 | `u32` | `source` | 1 Classic `MultiCollection.uop`, 2 `multi.mul`, 3 Enhanced `MultiCollection.uop` |
| 0x0C | `u32` | `multi_count` | |

Then each multi, sorted by id: `u32` id, `u32` part count, and its parts in the order of the source:

| Offset | Type | Name | Description |
|---|---|---|---|
| 0x00 | `u16` | `item_id` | |
| 0x02 | `i16` | `x` | Tiles east of the anchor |
| 0x04 | `i16` | `y` | Tiles south of the anchor |
| 0x06 | `i16` | `z` | Height above the anchor |
| 0x08 | `u32` | `flags` | Bit 0 clear: the client does not draw the part |
| 0x0C | `u32` | `flag2` | Second dword of a 16-byte `multi.mul` record, or second flag byte of a UOP entry |
| 0x10 | `u32` | `string_id_count` | |
| 0x14 | `u32` x count | `string_ids` | Tags of a UOP part, such as `house_door`: indices into `string_dictionary.uop`. None from a `multi.mul`. |

Nothing follows the last multi.

---

## 7. Art and land atlases

Four packages hold world textures in atlas pages of a fixed size. Classic and Enhanced images never share a package. Neither do art, land and auxiliary images: an image used both as art and as land is stored in both packages.

### 7.1 Atlas pages

The four packages share these entries:

| Entry | Content |
|---|---|
| `metadata/pages.bin` | 26-byte header, then the page records |
| `metadata/slots.bin` | 25-byte header, then one slot record per id |
| `pages/NNNNN.rgba8888` or `.bc7` | The pixels of a page, or its BC7 blocks |

The header of `pages.bin` is magic, `u32` version, `u32` atlas width, `u32` atlas height, `u32` gutter, `u8` pixel format (0 RGBA8888, 1 BC7), `u8` packing mode (0 tightest, 1 aligned to BC7 blocks), `u32` count. The header of `slots.bin` is the same without the pixel format.

**Page record (16 bytes)**

| Offset | Type | Name | Description |
|---|---|---|---|
| 0x00 | `u32` | `page_index` | |
| 0x04 | `u32` | `tile_count` | Images on the page |
| 0x08 | `u32` | `used_width` | |
| 0x0C | `u32` | `used_height` | |

**Slot record of land (20 bytes) and art (28 bytes)**

| Offset | Type | Name | Description |
|---|---|---|---|
| 0x00 | `u32` | id | Item id for art, slot id for land |
| 0x04 | `u32` | `page_index` | `u32::MAX` when missing |
| 0x08 | `u16` | `page_tile_index` | `u16::MAX` when missing |
| 0x0A | `u16` | `flags` | 1 present, 2 land, 4 static; 8 has a meaning per package |
| 0x0C | `u16` x 4 | `x`, `y`, `width`, `height` | Rectangle on the page, in stored pixels |
| 0x14 | `u16` | `upscale_factor` | Art only. Divide the size by it to get the size drawn. 1 when not upscaled. |
| 0x16 | `u16` | `upscale_algorithm` | Art only. 0 for none; the other numbers are listed in `upscale_algorithm_name` (`lib/udd-assets/src/textures/tex_art_cc.rs`) |
| 0x18 | `i16` x 2 | `draw_offset_x`, `draw_offset_y` | Art only. Where to draw, in pixels before the upscale |

Upscale factor and offsets are per slot because one package can mix sizes, and items can share pixels but not their place.

**Gutters.** Each image has a gap around it, so that filtering and block compression do not mix neighbours. With BC7, images and gaps are rounded up to blocks of 4 x 4 pixels, so no block holds two images.

- Land and mobile atlases fill the gap with the edge pixels of the image. They can be sampled with a linear filter.
- Art atlases do not promise that. Dynamapper samples them with the nearest texel; a renderer that filters art must stay inside the rectangle.

### 7.2 `tex_art_cc.uddp`

Classic art, one slot per art id. Magics `CAPG` and `CASL`. The packer needs the `tiledata.mul` of the same client folder. The x draw offset is minus half the width, and y is 0.

**Grey masks.** Classic hues only the grey texels of an item with the PartialHue flag, and BC7 does not keep exact greys. So the packer stores which texels are grey. A slot with flag 8 has a mask in `masks/NNNNN.bin`, the entry of its page. A mask is `height` rows of `ceil(width / 32)` `u32` words, one bit per texel, the first texel in the lowest bit; 1 means opaque and grey. The masks follow each other in the order of the slot table. An item that is grey all over has no mask and is hued whole.

### 7.3 `tex_art_ec.uddp`

Enhanced art from `Texture.uop`, one slot per item id. Magics `EAPG` and `EASL`. The slot of an item without Enhanced art is empty (flag 1 is clear), and Dynamapper takes its Classic art.

An image is cut twice before it is packed: first to the window its `tileart.uop` record gives, then to its visible pixels. The draw offsets make up for the second cut.

`metadata/sprite_geometry.json` gives, for every slot in use, the source texture and the scales, windows and offsets of its `tileart.uop` record.

**Stand-ins for effects.** The Enhanced client shows some items, such as waterfalls, by a particle effect alone: their texture is blank. `Texture.uop` still holds a painted picture for many of them. Slots from 0x10000 on hold those pictures, so that Dynamapper can draw them as animation frames, without effects (187 in the current client's, 170 pictures on two pages of their own). Their entry in `sprite_geometry.json` has `stands_in_for`, the item it is for; `TexArtEcPackage::effect_stand_in(id)` finds the slot. An animated item has a picture for each of its frames, or none at all.

They are not the client's pixels: `pack-ec-textures` repairs the waterfalls, lava falls, bursts and swamp ripples so that they join and blend into the land ([Render style rules](rendering/STYLE_RULES.md), section 1). Only the bubbles stay as they came. To show another repair, pack again. Two ids with the same picture share its place on the page, but none shares that of an item: three parts of a lava fall (0x1A2D, 0x1A32, 0x1A43) and the later frames of others have a repaired stand-in beside the client's picture in the item's own slot.

How they are chosen and placed is in the module documentation of `lib/udd-conv/src/textures/effect_stand_ins.rs`, how they are repaired in `stand_in_repair.rs` beside it.

### 7.4 `tex_land_cc.uddp`

The Classic texmaps, one slot per texmap id. Magics `CTXP` and `CTXS`. Pages are always lossless.

### 7.5 `tex_land_ec.uddp`

The Enhanced land textures from `Texture.uop`, and the tables that choose them. Magics `ELPG` and `ELSL`. A slot is a material of `TerrainDefinition.uop`, an alias of one, or a texture.

| Entry | Content |
|---|---|
| `metadata/terrain_provenance.bin` | Which texture each material uses, layer by layer |
| `metadata/transcode.bin` | Text of `TerrainTranscode.kdl`, the table that turns a land id into a material. The renderer reads only this copy. |
| `metadata/terrain_overrides.json` | The reviewed texture replacements of `EcTerrainOverrides.kdl`, as packed |
| `metadata/legacy_terrain_map.csv` | The client's own table from Classic to Enhanced land |
| `metadata/source_materials.json` | Every terrain definition, for the tools |
| `textures/grunge.rgba8888` | KR section only, optional: KR's grunge texture |

**Layers.** A material draws several textures. Its layer class says what each is:

| Role | Default material | Bump material | Water |
|---:|---|---|---|
| 0 | Base | Base | Second colour |
| 1 | Detail | Detail | |
| 2 | Mask | Mask | |
| 3 | | Luminance bump | Distortion (du/dv) |
| 4 | | Environment map | Main colour, animated |

The distortion map is a plain unsigned texture, for example `01000013.dds` of KR's `Texture.uop`. The shaders read red and green as offsets from 0 to 1, as the client does, and the bump layer reads blue as brightness. It is not a normal map.

**Terrain provenance** is `ELTP`, `u32` version, `u32` count, then 50-byte records, one per texture a material names:

| Type | Name | Description |
|---|---|---|
| `u32` | `material_id` | |
| `i32` | `material_name_id` | |
| `u32` | `alias_count_index` | |
| `u32` | `alias_slot_id` | |
| `u64` | `alias_tile_flags` | |
| `u32` | `selected_texture_id` | |
| `u32` | `canonical_slot_id` | |
| `u32` | `selected_layer_index` | |
| `f32` | `selected_texture_repetition` | |
| `u32` | `primary_texture_id` | |
| `u32` | `primary_layer_index` | |
| `u8` | `layer_class` | 0 default, 1 bump, 2 water |
| `u8` | `selected_layer_role` | Its own numbers, not the roles above: 0 unused, 1 base, 2 detail, 3 mask, 4 luminance bump, 5 environment map, 6 distortion, 7 second colour of water, 8 main colour of water; 255 for an override or a missing layer |

**The KR section.** Its definitions, routes and slots are complete, but its pages hold only the land textures KR draws differently. A slot with flag 8 (`SLOT_FLAG_BASE_PAGE`) is on a page of the package around it. A slot table with such slots has the magic `ELSO`. The atlas size, gutter, packing mode and page format must be those of the outer package. `TexLandEcPackage::kr_land` joins the two, so the renderer sees one ordinary package.

The grunge entry is a 17-byte header (`ELGR`, `u32` version, `u32` width, `u32` height, `u8` format, always 0) and RGBA8888 rows. The Client Grunge shader setting reads it. Without it, the Enhanced image in `tex_aux_ec.uddp` is used.

---

## 8. `gumps_cc.uddp` and `gumps_ec.uddp`

Gumps are the images of the interface. Lookup is by sparse id. A gump is stored in one of two ways:

- a **single gump** is an entry of its own, whose id is the gump id;
- the **paperdoll equipment gumps**, 50001 to 69999, share atlas pages.

| Sparse id | Entry |
|---|---|
| gump id | A single gump |
| 0xE000_0000 | Page manifest `GAPG` |
| 0xE000_0001 | Slot manifest `GASL` |
| 0xE000_0002 | Shared Classic gump table `GSHC`, optional |
| from 0xF000_0000 | Atlas pages, RGBA8888 |

Both manifests are always there. Their header is magic, `u32` version, `u32` atlas width, `u32` atlas height, `u32` gutter, `u32` count. A page record is `u32 page_index`, `u32 gump_count`, `u32 used_width`, `u32 used_height`.

**Slot record (28 bytes)**

| Offset | Type | Name | Description |
|---|---|---|---|
| 0x00 | `u32` | `gump_id` | |
| 0x04 | `u32` | `page_index` | |
| 0x08 | `u16` | `page_gump_index` | |
| 0x0A | `u16` x 4 | `x`, `y`, `width`, `height` | Rectangle on the page, in stored pixels |
| 0x12 | `u16` | `upscale_factor` | |
| 0x14 | `u16` x 2 | `offset_x`, `offset_y` | Where the stored part starts in the whole gump, before the upscale |
| 0x18 | `u16` x 2 | `canvas_width`, `canvas_height` | Size of the whole gump, before the upscale |

The page holds only the visible part of a gump. `GumpImage::canvas_rgba` gives the whole gump back.

**Single gump**

| Offset | Type | Name | Description |
|---|---|---|---|
| 0x00 | `u32` | `width` | |
| 0x04 | `u32` | `height` | |
| 0x08 | `u8` | `pixel_format` | 0 RGBA8888, 1 BC1, 2 BC7 with premultiplied colour |
| 0x09 | bytes | pixels | None for a gump of 0 x 0 |

One package can mix the formats. By default Classic gumps are RGBA8888; `pack-gumps --bc1` stores them as BC1. Enhanced gumps are BC7, except those in Classic colours (alpha 0 or 255, and the low 3 bits of every opaque channel clear), which are BC1. The paperdoll body gumps 12 to 15, 665 and 666 stay RGBA8888, because the clients hue only their exact greys.

**Enhanced paperdoll gumps.** The Enhanced client ignores the alpha of these gumps. It skips the texels that have the colour of the first texel, and then the pure black ones. The packer applies that rule once and stores the result as alpha 255 or 0, so a reader only blends. Large dark glow areas, which the client draws as a patch, are left out.

### 8.1 Shared Classic gump table

Most Classic gumps are also in the Enhanced files. `pack-ec-gumps --share-with gumps_cc.uddp` leaves out of `gumps_ec.uddp`:

- each single gump that `gumps_cc.uddp` draws the same;
- each paperdoll equipment gump that `gumps_cc.uddp` has at the same size.

Dynamapper then takes them from `gumps_cc.uddp`. The table lists them: `GSHC`, `u32` version, `u32` count, then 12-byte records sorted by gump, `u32 gump_id` and `u64 image_hash`.

The hash is the XXH64 (seed 0) of the `gumps_cc` image: `u32` width, `u32` height, `u16` upscale factor, then the RGBA of the whole gump. Dynamapper checks it when it first draws a gump, and `udd-cli tool validate` checks them all.

---

## 9. `tex_aux_ec.uddp`

The Enhanced images that are neither art nor land: hue masks, noise, water maps, light sprites. They are single images, not atlases. The packer takes the list from the [texture references](#24-item-texture-references) of a finished `tilemeta.uddp`, which it needs (`--tilemeta`).

| Entry | Content |
|---|---|
| `metadata/slots.bin` | `AXSL`, `u32` version, then 12-byte records sorted by texture id |
| `textures/xxxxxxxx` | The image of one id, 8 hexadecimal digits: RGBA8888, or BC7 in a [`UDT1` container](#texture-container-udt1) |
| `metadata/water_primary_extents.bin` | `u32` id, `u32` width, `u32` height, sorted, no header: the full size in the client of each water item's main image |

**Slot record (12 bytes)**

| Offset | Type | Name | Description |
|---|---|---|---|
| 0x00 | `u32` | `texture_id` | Texture id, or a reserved key |
| 0x04 | `u16` | `width` | |
| 0x06 | `u16` | `height` | |
| 0x08 | `u8` | `logical_family` | 1 world art, 4 textures (atmosphere maps and light sprites), 6 system textures (missing texture) |
| 0x09 | `u8` | `stable_role` | As in the texture references |
| 0x0A | `u8` | `pixel_format` | 0 RGBA8888, 1 BC7 |
| 0x0B | `u8` | `flags` | 1: the client files lack this image; read the missing texture instead |

Keys from 0x80000000 on are reserved. No client texture can have such an id.

| Key | Image |
|---|---|
| 0xFFFFFFFF | The client's own missing-texture image (`missing.tga`) |
| 0x80000000 + 20, 21, 22 | Atmosphere maps: day, night, night sight. Dynamapper starts its night lighting from the night map. |
| 0x80000000 + N | Light sprite: entry N of `TerrainTexture.uop`, for each one `item_lights.bin` names |

The atmosphere maps and light sprites are always RGBA8888 at their original size. The missing texture and the atmosphere maps are required. `udd-cli tool validate` checks the light sprites against the `tilemeta.uddp` beside the package; Dynamapper does not draw the lights whose sprite is missing, and logs a warning.

---

## 10. `effects_ec.uddp`

The particle effects of the Enhanced client: fires, fountains, spells. It holds:

- the effect definitions, as trees flattened into tables;
- every particle system they reach, from Chaos scripts (`.ems`) and Gamebryo scenes (`.nif`), compiled by [`particle-sim`](../../lib/ec-effects/particle-sim/README.md);
- the textures of those systems, ready for the GPU.

It is made for playing effects, not for turning them back into `.ems` or `.nif` files. The same client always gives the same bytes. The client's own rules are in [uosa_effects.md](../client_research/ghidra-effects/results/uosa_effects.md).

### 10.1 Tables

Every `metadata/*.bin` starts with 16 bytes: magic, `u32` version, `u32` record count, `u32` record size. An index of `u32::MAX` means none.

| Entry | Magic | Record |
|---|---|---|
| `metadata/package.bin` | `EFPK` | `u32 chaos_desc_version`, `u32 nif_desc_version`, `u32 desc_codec_version`. The reader refuses a package compiled with other versions. |
| `metadata/strings.bin` | `EFST` | `u32 offset`, `u32 len`; the UTF-8 bytes follow the records |
| `metadata/collection.bin` | `EFCO` | `u32 collection_id`, `u32 list_first`, `u32 list_count`, sorted |
| `metadata/tileart.bin` | `EFTA` | `u32 tile_id`, `u32 list_first`, `u32 list_count`, sorted |
| `metadata/sequence_frames.bin` | `EFSF` | `u32 sequence_id`, `u16 action_id`, `u16 frame`, `u32 list_first`, `u32 list_count`, sorted |
| `metadata/def_nodes.bin` | `EFDN` | `u8 type_key`, `u8 flags`, `u16` reserved, `u32 param`, `u32 first`, `u32 count` |
| `metadata/def_lists.bin` | `EFDL` | `u32` node index; a list is a run of them |
| `metadata/def_branches.bin` | `EFDB` | `u32 key`, `u32 list_first`, `u32 list_count` |
| `metadata/def_params.bin` | `EFDP` | `u32` parameter word |
| `metadata/systems.bin` | `EFSY` | `u32 name`, `u8 kind`, `u8 flags`, `u16 dep_count`, `u32 dep_first`, sorted by name |
| `metadata/deps.bin` | `EFDE` | `u32`: bit 31 set and a system index, or a texture index |
| `metadata/textures.bin` | `EFTX` | `u32 name`, `u16 width`, `u16 height`, `u8 format`, `u8 mip_count`, `u8 flags`, `u8 source`, sorted by name |
| `systems/NNNNN.chaos`, `systems/NNNNN.nif` | `PSCH`, `PSNF` | Compiled system `NNNNN` of `systems.bin`; the layout is in the module documentation of `particle_sim::codec` |
| `textures/NNNNN.tex` | | Texture `NNNNN` of `textures.bin`, all mip levels, largest first |

### 10.2 Definition trees

An effect starts from one of three tables: the collection (by the effect id of a server packet), an item, or a frame of an animation sequence. Each gives a list of nodes.

| Type | Parameters at `param` | `first` and `count` |
|---|---|---|
| Particle (0) | System index, offset x, offset y, camera offset, scale, duration, attach mode, `field_3c` | |
| Sound (1) | Sound id, `value_08` | |
| RoundRobin (2) | | A list |
| PositionOffset (7) | 16 `i8`: x and y for each direction from north | |
| Wait (10) | Shortest and longest delay in ms | A list |
| Lod (11) | | Branches: key is the level, ascending |
| PropertyFlag (12) | Mask low, mask high, property, first and count of the default list | Branches: key is the case, ascending |
| Earthquake (15) | Amplitude, duration, frequency, each an `f64` with the low word first | |
| Random (16) | | Branches in file order: key is the weight, an `f32` |
| UserPreference (17) | Mask | A list |

| Node flag | Meaning |
|---:|---|
| 1 | The effect loops |
| 2 | It takes the object's hue. Only `.nif` effects can. |
| 4 | The wait is aligned |
| 8 | PropertyFlag tests a property; clear means a flag mask |

- A particle node without a system plays nothing, as in the client.
- When the client files give a level or a case twice, the last one is kept.
- A moving effect of packet 0xC7 explodes with collection `(N - 1) & 0xffff` of its explode field.
- Effects of animation frames are found under the action asked for, not the one an alias leads to.

### 10.3 Systems

A system is named by its file name in lower case, without the folder. `system_by_name` and `texture_by_name` search by it. `kind` is 1 for Chaos and 2 for NIF.

| System flag | Meaning |
|---:|---|
| 1 | Missing: the client has no such file and plays nothing |
| 2 | It did not compile |
| 4 | It compiled with warnings |
| 8 | A definition names it; clear when only another system uses it |

Missing and failed systems have no payload. A Chaos system depends on its textures and on the `.nif` files of its mesh sequences. A NIF depends on all its textures, environment maps included. Textures stored inside a NIF are named `<nif name>#<index>`. EMITTER sequences are not simulated and not packed.

### 10.4 Textures

| Field | Values |
|---|---|
| `format` | 0 none, 1 RGBA8, 2 BC7, 3 BC1, 4 BC3. All are `Unorm`, not sRGB, as in the client. |
| `flags` | 1 from inside a NIF, 2 opaque, 4 mip levels from the source, 8 missing, 16 format not decoded, 32 decoding failed. The last three have no payload. |
| `source` | 0 none, 1 TGA, 2 DDS, 3 pixels inside a NIF, 4 a `.nif` texture file |

- DXT1 and DXT5 sources stay as BC1 and BC3 when their size is a multiple of 4.
- Other sources decode to RGBA8, and become BC7 when their size is a multiple of 4, unless `--raw` is given. A texel with alpha 0 still has alpha 0 after the decode (`encode_to_bc7_keeping_clear_texels`): many effects add their whole colour wherever alpha is not exactly 0, and the texels under alpha 0 are not black.
- Sources are decoded, and mip levels made, exactly as the client's engine does it. The rules are in the comments of the decoders in `lib/udd-conv/src/effects_ec.rs` and in `lib/ec-effects/particle-sim/src/mips.rs`.

### 10.5 What the package leaves to the reader

The package holds what a reader cannot work out. The rest is left out on purpose: storing it would save less than 0.5 ms per effect in the median, and stored values would go wrong without a warning when the simulator is corrected ([the study](../agent_notes/proposals/2026-12-23-effects-storage-format.md), sections 2 and 4).

[`effect-player`](../../lib/ec-effects/effect-player/README.md) does this work for Dynamapper, and the effect inspector uses its rules. What it works out, and what another reader would have to:

- **which systems an entry plays**: walk over its nodes, which can choose by the object's hue, by the detail level, at random or in turns. Nodes without a system and systems without a payload play nothing, and a placed item leaves out nodes with attach mode 2 (projectiles only);
- **a running effect at first sight**: simulate about 7 s before the first frame, or a fountain starts empty. An effect that a packet starts begins at zero instead;
- **the extent on screen**, for culling: the box of the frames seen so far. A later frame of an effect with random numbers can still leave the box of the 7 s;
- **whether it draws nothing**: no triangle in any frame of the 7 s;
- **the size of the buffers**: from each frame, as the number of sprites varies;
- **whether all copies look the same**: a NIF without particle systems draws no random numbers;
- **the texture arrays**: the textures are stored one by one. `effect-player` lays them into six arrays, one for each format and size of a layer, where a smaller texture repeats until it fills its layer;
- **the hue**, for the few hued effects: the colours are in `hues.uddp`; a node only says that its system takes the hue of its object.

Whether an effect ends is stored: node flag 1 is clear.

### 10.6 Packer report

`pack-ec-effects --report FILE` writes every finding, one line each: errors (sources that do not decode, definitions the client cannot play), warnings (missing files, EMITTER sequences) and notes (client files nothing uses). `--strict` stops on an error. Files the client itself lacks are only warnings.

---

## 11. `kr_delta.uddp`

The six Kingdom Reborn client files the packers read, stored as a difference from the Enhanced ones. It ships with the tools, so packing KR data needs no KR client. Dynamapper does not read it. `udd-cli pack make-kr-delta` makes it from the two client folders.

The files are `TerrainDefinition.uop`, `tileart.uop`, `string_dictionary.uop` (rebuilt byte for byte), and `Texture.uop`, `TerrainTexture.uop`, `SystemTextures.uop` (where a texture KR only compressed again becomes the Enhanced one).

| Entry | Content |
|---|---|
| `metadata/kr_delta.bin` | The manifest |
| `files/NAME/layout.bin` | Every byte of file NAME that is not an entry: header, tables, gaps |
| `files/NAME/stored.bin` | The entries stored here, one after another |

The manifest is `KRDL`, `u32` version, two descriptions of the KR and Enhanced clients (`u16` length and UTF-8, for information), and a `u32` file count. Per file: its name (`u8` length and UTF-8), `u64` length, `u64` XXH64 of the whole file, `u32` entry count. Per entry: `u8` source and `u64` XXH64 of its bytes.

| Source | The entry's bytes |
|---:|---|
| 0 | The Enhanced entry of the same name, identical |
| 1 | The Enhanced entry in place of one KR only compressed again |
| 2 | In `stored.bin`, decompressed |
| 3 | In `stored.bin`, exactly as the client stores them |
