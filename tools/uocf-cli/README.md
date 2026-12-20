# uocf-cli

`uocf-cli` contains asset-level tooling built on top of `uocf`.

## Commands

- `export-anim-patch`: export animation payloads as single-entry `.vd` files or
  Michelangelo/UOAnimTool `.uop` patch streams.
- `hues mul-to-uop` / `hues uop-to-mul`: convert Classic `hues.mul` to an Enhanced
  Client `Hues.uop` (EA's layout; `--hue-ramp linear` (default, EA's) or `flat`) and
  back. Packages written by `mul-to-uop` carry `build/hues/huesmul_metadata.bin`, so
  `uop-to-mul` gives back the identical `hues.mul`; EA's packages give exact colours
  with defaulted table start/end, names and group headers.
- `classicanim export` / `classicanim import`: Classic mobile frames of one body and
  action, from an `AnimationFrame*.uop` `animationlegacyframe` entry or the five direction
  entries of an `anim*.idx` / `anim*.mul` pair, as RGBA PNGs plus `classicanimation.kdl`
  (anchors, frame numbers, palettes), and back into copies of the files (absolute output
  paths; MUL: `--output` idx and `--mul-output`, changed entries appended; UOP: a changed
  frames-per-direction needs `--sequence` and `--sequence-output`). Alpha 0 or 255 only.
- `sequence dump <AnimationSequence.uop> <body> [--json]`: one sequence entry (Classic,
  Enhanced Client, or Kingdom Reborn next to `UOKR.exe`; `--dialect` to force). Each action
  shows what it plays: the resolved action's frame count and fps, the cycle (shown frames /
  fps, skipped frames passed over), alias, skipped frames, frame effects and non-zero
  offsets. Then the groups with their stand/walk/run actions, parent, default action,
  transitions and typed actions.
- `sequence set <in.uop> <out.uop> <body> <action> [--fps F] [--frame-count N]
  [--alias A|none] [--skip i,j|none]`: write a copy with one action edited (absolute paths,
  never the source; the entry keeps its dialect and compression). A frame count is refused
  on an alias, or below a frame effect or skipped frame. The frame file's numbering depends
  on it: direction d holds frames (d - 3) * N + 1 onwards.
- `sequence scan <client dir> <report.md>`: check `AnimationSequence.uop` against the
  `AnimationFrame*.uop` packages. It reports frame counts against the frames stored, aliases
  the client resolves to the lowest plain action, plain actions without a frame file, frame
  bodies without a sequence, and rider / mount cycle mismatches. A markdown report is written,
  with a TSV beside it (`report.tsv`). Sequences pair with frame bodies through the
  `tileart.uop` creature placeholders when the folder has them. Each finding is marked `own`,
  `placeholder` (another body drawn with the sequence: it plays only the actions it has frames
  for) or `fallback` (body 0). Riders are the race placeholders' sequences with a mounted
  group (or 400 without placeholders). Mounts are horses 200 and 204, ostard 210, llama 220,
  and every other sequence with a mounted group. The report must be outside the client
  folder.
- `classic-image export` / `classic-image import`: one Classic art (statics: item id +
  0x4000) or gump id as a PNG, from `artidx.mul`/`art.mul`, `artLegacyMUL.uop`,
  `gumpidx.mul`/`gumpart.mul` or `gumpartLegacyMUL.uop` (`--container` when both are
  there), and an image back into copies in `--output-dir`: encoded as the shipped records
  (land 44x44 with an opaque diamond; alpha 0 or 255; 5 bits per channel; opaque black as
  0x0001), a MUL record appended to the data copy, a UOP entry replaced or added;
  `--allow-resize` for another size than the record's.
- `facet convert`: one facet between Classic (`mapN.mul` and/or `mapNLegacyMUL.uop`, with
  `staidxN.mul`/`staticsN.mul`), Enhanced Client and Kingdom Reborn `facetN.uop`, in any
  direction. Classic difs are baked into the map (`--difs`, a later id winning). The target
  size comes from `--target-client` (its executable's size table) or `--size WxH`; a smaller
  size is refused when content lies outside it unless `--crop`, a larger one is filled with
  land 0x244 at z 0 (the shipped maps' void; `--fill-land`/`--fill-z`). `--target-client`
  also picks the Classic container and checks the ids against its `tiledata.mul`. A facet
  package with data the Classic files cannot hold (KR materials and subtypes other than the
  land map's, graphics or hues above 0xFFFF, missing sectors) is refused unless
  `--allow-lossy`; stale delimiters only warn, with their count, since the delimiter rule
  rebuilds them. For a bigger map in an old client, patch its size table with
  `uo-client-patcher-gui` instead. The output folder cannot be a source folder or the target
  client's, whose files have the names of the ones written. Each file written is whole or
  not there: a failed write leaves the file it would replace.
  With `--to classic` and a `--target-client` that draws the world map images (7.0.x:
  its executable names `facetNN.mul`), the facet's image is written too. The client reads
  it without bounds checks, tile (x, y) at column x of row y, so an image of another size
  than the map draws the wrong tiles. `--facet-image`:
  - `update` (default): the target's image when the map is the target's, byte for byte;
    the tiles that differ from the target's map re-rendered by the slope rule otherwise;
    the whole image rendered when the sizes differ or the target has none;
  - `keep`: the target's image as it is;
  - `regenerate`: the whole image rendered;
  - `none`: no image.

  `keep` and `none` are refused when the target's image is not the map's size. A whole
  rendered image is an approximation: about 94 % of pixels match the shipped style. The
  rule takes the radarcol colour of the highest static (else the land) and shifts every
  channel by the land slope. Bit-15 (black) pixels of unchanged tiles are kept. A
  variant edition leaves the image alone unless `regenerate`: the shipped images follow
  the standard edition.
- `facet patch-classic`: edit one cell of one Classic edition (land, z, statics added after
  the cell's, removed or changed) and write it in the same container to `-o`. When the
  folder has the facet's `facetNN.mul` (with `radarcol.mul` and `tiledata.mul`), the
  edited tile is re-rendered into a copy in `-o`, as are the tiles left of and above it
  when its land z changed. Only those rows change; the pixels touched are reported.
- `facet list-area`: the statics of `--rect X0,Y0,X1,Y1` (corners included), of `--near X,Y
  --radius N` or of the whole facet, each with its z, graphic, tile height, name, flags, hue
  and the z of its land; `--land` lists the land cells too. Filters combine: `--graphic` ids
  or ranges, `--flag` (all of them) and `--without-flag`, `--name` and `--not-name`, `--z`
  and `--height` (`20`, `20..40`, `20..`, `..-5`). `--near` sorts by distance, `--limit N`
  keeps the first ones and `--one-per SIDE` one a square of the map.
- `facet count-statics`: how often each graphic is placed, with the same area and filters,
  or with `--squares SIDE` how many statics each square of the map holds.
- `facet find-cells`: the statics that pass those filters and share their cell with another
  static (`--other-flag`, `--other-graphic`, ..., `--other-dz` for its z less the static's,
  `--other-inside` for a z between the static's base and top) or stand at a given z from
  the land (`--land-dz`, the land's z less the static's).

  These three read a Classic client folder or files, with the difs `facet convert` would
  bake (`--difs`), or an Enhanced Client or Kingdom Reborn package (`--uop`, with a Classic
  `--tiledata`). Records go to stdout, as text or with `--json` one object a line; what was
  read and the totals go to stderr. Flags have the names of the Enhanced Client's tileart,
  whose bits are those of `tiledata.mul`. The recipes are in
  [the world-data-probe skill](../../skills/world-data-probe/SKILL.md).
- `mul-convert extract|pack <directory> [--output-dir <directory>]`: convert the art,
  gump, sound, multi, and map files found in the directory. Multi extraction writes a
  High Seas `multi.mul` / `multiidx.mul` pair and the loose `housing.bin` when present.
  Packing reads `housing.bin` beside the MUL pair and accepts both legacy and High Seas
  MUL records. Use `--multi-layout legacy|high-seas` to choose the record size explicitly.
  `pack --uop-template-dir <original UOP directory>` keeps map layout, original gump
  path aliases, and multi data without a MUL equivalent, including part string tags.
- `housing export <MultiCollection.uop|housing.bin> <directory>`: generate the seven
  Classic housing tables and `housing-extra.kdl` from the binary catalog. The tables
  use the catalog's row and slot assignments.
- `housing pack <directory> <housing.bin>`: rebuild the binary from the seven tables.
  Add `--base <MultiCollection.uop>` and give a UOP output path to replace `housing.bin`
  in a copy of the package, preserving the other entries.
- `housing export-kdl <MultiCollection.uop|housing.bin> <housing.kdl>`: export the
  complete catalog to the same lossless single-file format as the editor GUI.
- `housing pack-kdl <housing.kdl> <housing.bin>`: rebuild the binary from one KDL
  file. Use `--base <MultiCollection.uop>` with a UOP output path to write a copy
  of the package containing the rebuilt catalog.

Edit ordinary rows in the generated `.txt` files. The companion keeps values that
the table columns cannot express, including some tooltip IDs and exceptional slot
lists. For example, `table 1 { row category=0 tooltip=1021826; }` assigns the first
stairs row its localized tooltip. The file starts with `version 1`. Row keys use
the category and style from the text table, and style defaults to zero. If a row
with companion data is deleted or renumbered, update its companion key too.
The ordered recipes in the companion use `column` for a value read from the text row
and `slot` for a binary-only slot and ID. Clearing a text slot also clears its shadowed
duplicates. The text row order becomes the order of the records in the rebuilt catalog.
The seven tables can also be packed by themselves, with missing tooltip IDs set to
zero. `suppinfo.txt` and the multi geometry are separate client data.

Supported animation sources:

- `classic-mul`: reads raw blocks from `anim*.idx` / `anim*.mul`.
- `cc-animation-frame`: reads Classic Client `AnimationFrame*.uop` entries
  (`build/animationlegacyframe/{body}/{group}.bin`, `--body` and `--group`).
- `ec-animation-frame`: reads Enhanced Client `AnimationFrame*.uop` entries
  (`build/animationframe/{body}/{group}.bin`, `--body` and `--group`).

Example:

```sh
uocf-cli export-anim-patch \
  --source classic-mul \
  --idx anim.idx \
  --mul anim.mul \
  --block 7 \
  --format vd \
  --output body_7.vd
```

Use `--format michelangelo-uop` for the old Michelangelo/UOAnimTool patch
stream. This is not a modern Mythic UOP package.
