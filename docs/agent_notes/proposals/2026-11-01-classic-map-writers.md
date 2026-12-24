# Classic map and statics writers: file layout and decisions (2026-11-01)

How the shipped map, statics and dif files are laid out, and what the writers in `lib/uocf` do with it. The writers are
built: `uocf-cli facet convert`, `facet patch-classic`, `mul-convert` and the Maps view of `uocf-editor-gui` use them
(through `uocf::facet_convert` and `lib/uocf/src/classic/maps/`). Two facts carry the design:

- **The modern files (7.0.20 to 2024) have one layout**, so rewriting a whole file gives every shipped map and
  statics file back byte for byte. Each rule below holds on every block and index entry of the three modern clients.
- **The old files (Mondain's Legacy, UO Gold) do not.** Their block headers and index `extra` fields hold arbitrary
  values, and Mondain's Legacy `statics*.mul` has blocks out of order and dead bytes.

Still open is the editing path in dynamapper ("option C"): `.uddp` to Classic export, or dirty blocks in uocf's
`MapPlane` (its `block_as_mut` edits the block cache, nothing writes a block back, and an evicted block loses its
edit). See `docs/TODO.md`, Deferred.

## Decisions (the user, 2026-11-01)

1. **Old clients:** a valid modern-layout rewrite. Gold and ML maps come back with the block index as header and
   the statics in the modern layout; cells and statics are the same.
2. **Difs:** baked into the base map, every id applied, a later one winning (the client's rule for duplicates), since
   the client has applied no dif file since 6.0.14.3. A dif writer exists too (`classic/maps/dif_files.rs`).
3. **`x` editions:** an edit goes to one named edition (`--map-edition`, `--target-edition`).
4. **Statics order:** an added static goes after its cell's statics, keeping the (y, x) order.
5. **Containers:** a client gets its own container by default (`--container auto` from `--target-client`); the
   tool can write MUL, UOP or both.
6. **Editor path:** open (option C).
7. **Stale delimiters are a warning** with their count, not a loss: the delimiter rule rebuilds them from the same
   land. `--allow-lossy` is needed only for real losses.
8. **KR materials and subtypes other than the land map's stay a real loss** behind `--allow-lossy`; a sidecar that
   keeps them is deferred (`docs/TODO.md`).
9. **The fp client's stale UOP bytes stay as they are** ([figures](../cc_file_coverage.md#terms)).

## Measured layout

Read from every map, statics and dif file of five clients: Classic (2024, map UOPs), Classic fp (map UOPs), 7.0.20
(map MULs), Mondain's Legacy (ML) and UO Gold. None of the five has a `verdata.mul`, so nothing was measured for it.

### Map blocks (`mapN.mul`, `mapNLegacyMUL.uop`)

Each block is 196 bytes: a `u32` header, then 64 cells of `u16` tile id and `i8` z. The blocks are stored column
by column, as uocf reads them.

| | Classic, Classic fp, 7.0.20 | Mondain's Legacy, UO Gold |
|---|---|---|
| Block header | the block index, in every block | arbitrary: 54,415 distinct values in Gold map0's 393,216 blocks, 119,600 in Mondain's Legacy map0's 458,752; 1 equals the index |
| `mapN.mul` length | exactly blocks × 196 | same |
| Facet sizes (blocks) | map0/1 458,752 (896 columns of 512 blocks); map2 57,600; map3 81,920; map4 32,761; map5 81,920 | Gold map0 393,216 (6144 wide) |

`mapNLegacyMUL.uop` holds the same blocks, uncompressed, in entries `build/mapNlegacymul/%08d.dat` of 4,096
blocks, plus **one trailing block** (`UOP_MAP_TRAILING_BLOCKS`):

- When the facet fills whole entries (map0, map1, map3, map5), the trailing block is a 196-byte entry of its own,
  and it is a **copy of the last block**.
- Otherwise (map2: 257 blocks in the last entry; map4: 4,090), the trailing block ends the last entry, and it is
  **all zeros**.
- The entries are not stored in index order in the file: the data offsets do not ascend, except in Classic fp
  `map0x`. An unchanged package already saves back byte for byte (`SaveLayout::Preserve`,
  `uop_package_unchanged_save`). A writer that replaces the changed entries' payloads keeps everything else.

So a modern map block is fully determined by its cells and its index, and both containers can be written exactly.
In the old clients the header is lost: uocf's `MapBlock` does not keep it, and a write puts the block index there.
Gold's `map4.mul` is the odd one: 30,845 of its 32,761 blocks hold 999, most others an arbitrary value, 1 its own
index. What the client does with a header is not traced.

### Statics (`staidxN.mul` + `staticsN.mul`)

Each index entry is 12 bytes, one per map block in map order: `u32` lookup, `u32` length, `u32` extra. Each
record is 7 bytes: `u16` graphic, `u8` x, `u8` y, `i8` z, `u16` hue.

| | Classic, Classic fp, 7.0.20 (every file, `x` editions included) | Mondain's Legacy | UO Gold |
|---|---|---|---|
| Empty block | lookup, length and extra all `0xFFFFFFFF` | lookup and length `0xFFFFFFFF`; extra varies | same as Mondain's Legacy |
| `extra` of a non-empty block | always `0xAAAAAAAA` | arbitrary (119,145 distinct values in staidx0) | arbitrary (115,966 distinct) |
| Data order | in index order, back to back, from offset 0 | statics0: 2,151 in order, 114,519 backwards, 10 gaps; 325,675 dead bytes | in index order, back to back (but `statics4.mul` is not always in block order, seen 2026-11-05) |
| Dead or shared bytes | none, nothing after the last block | dead bytes in statics0, 2, 3 and 4 | none |
| Records in a block | sorted by (y, x) in every multi-record block; within a cell the order is not by z (only about 9% of blocks are (x, y, z) sorted), so it must be kept | not sorted | not sorted |

So a modern statics pair is fully determined by each block's record list, in its order: an empty block is
`0xFFFFFFFF` × 3; a non-empty block takes the running offset, the length and `0xAAAAAAAA`. The old files are
rewritten in that layout, which is valid but not byte for byte.

### The `x` editions

The client picks `map0x`/`staidx0x`/`statics0x` (and the 1, 2 and 5 editions) only through the server flag
(`g_UseFacetVariants`, `ghidra-classic-facets`). The editions are separate files of the same layout:

| Client | `map0x` vs `map0` | `map1x` vs `map1` | `map2x`, `map5x` |
|---|---|---|---|
| Classic (2024) | identical | identical | identical |
| Classic fp | 13,325 blocks differ | identical | identical |
| 7.0.20 | 5,080 blocks differ | 89 blocks differ | absent |

The `staidx0x`/`staidx1x` editions differ from the base files in every client that has them (their data
lengths differ). `staidx2x`/`staidx5x` of the Classic clients have the base files' sizes and counts; their bytes
were not compared.
A writer treats an edition as one more file; an edit goes to the one the caller names.

### Difs and verdata

- **Dif files.** `mapdiflN` holds `u32` block ids and `mapdifN` the 196-byte blocks. `stadiflN` holds the ids,
  `stadifiN` 12-byte index entries, and `stadifN` the records, back to back in index order in every file.
- **Duplicate ids.** Ids repeat: Gold `mapdifl1` has 14,359 ids, of which 10,135 are distinct; the 2024 client's
  `stadifl1` has 10,931 ids, of which 7,910 are distinct.
- **How the client applies them.** It maps each id to its record with `operator[]`, so a later duplicate wins.
  It applies only as many ids as the server's 0xBF/0x18 count. It has applied none since 6.0.14.3
  (`docs/client_research/ghidra-classic-facets/results/classic_facets.md`, Q3).
- **Verdata.** It can also patch map and statics files (uocf's `MapPlane::with_verdata`,
  `StaticsReader::with_verdata`).

## What a round trip keeps

Checked by `lib/uocf/tests/real_files/classic_map_writers.rs` (all `#[ignore]`).

- **MUL and UOP write-back.** 7.0.20 and 2024: every map and statics file byte for byte (2024's map UOPs with the
  shipped package as template). fp: statics byte for byte; map0, map1 and map1x match an unchanged save, not the
  original (decision 9). Gold, ML: only the block headers of the maps differ.
- **Difs.** Baked Gold and ML facets 0 to 2 equal the dif-applying readers.
- **EC facet → Classic → EC.** Lossless but for delimiters that are not the ones the rule derives from the
  neighbours (stale copies; the builder rewrites them by the rule): facet0 13,884 squares, 0x 13,995, 1 22,848, 1x
  23,260, 2 and 2x 1,138, 3 198, 4 195, 5 and 5x 105,977. The Classic facets from the EC base editions equal the
  2024 client's files cell for cell and static for static; the 0x and 1x editions differ in content (38,821 and
  35,970 cells).
- **KR facet → Classic → KR.** Squares whose material or subtype is not the shipped land map's: facet0 9,608,
  facet1 10,013, facet2 7, facet3 2,665, facet4 1,065; stale delimiters 23, 14, 0, 4, 0.
- **Classic → EC → Classic and Classic → KR → Classic.** Lossless on every facet of the 2024 and 7.0.20 clients.
- **Sizes.** UO Gold's Felucca and Trammel are 6144x4096 (Trammel is map0 with the facet-1 difs); ML's 7168x4096.
  The added strip of ML is land 0x244 at z 0 where it is empty, the fill a grow writes. Gold → 7168 → Gold is
  equal; ML → 6144 is refused (259,645 land cells and 21,204 statics outside) and drops them with `--crop`.

## World map images

The 7.0.x clients draw `facetNN.mul` in the map item gump. They read it without bounds checks, tile (x, y) at column x
of row y (`docs/client_research/ghidra-classic-map-image`), so a map that is resized or edited while its image is not
draws the wrong tiles, or stale ones. Both map tools write the image with the map.

- **The rule** of `classic/maps/facet_image_render.rs`: a tile takes the radarcol colour of its highest static (else
  its land), with every channel shifted by the land slope. It is an approximation, not the shipped bytes: 84-95% of a
  facet's pixels exact, 94-99% within one 5-bit step.
- **`patch-classic`** re-renders the edited tile, and the tiles left of and above it when its land z changed.
- **`convert --to classic`, with a `--target-client` whose executable names `facetNN.mul`.** `--facet-image`
  picks what is written:
  - `update` (default): the target's image byte for byte when the map is the target's; the differing tiles
    re-rendered on the target's image when the content differs; the whole image rendered, with a line saying it
    is an approximation, when the sizes differ or there is no image;
  - `keep`: the target's image as it is;
  - `regenerate`: the whole image rendered;
  - `none`: no image.

  `keep` and `none` refuse an image whose size is not the map's. Bit-15 (black) pixels of unchanged tiles are
  kept. A variant edition leaves the image alone unless `regenerate`, because the shipped images follow the standard
  edition: where the two differ, 2024 Felucca's image matches the standard render at 7,802 tiles and the variant at
  129 (Trammel 1,504 and 25; 7.0.20 Felucca 245,194 and 118).
