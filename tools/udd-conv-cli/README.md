# udd-conv-cli

This crate builds `udd-cli`, the command-line tool for UDDP packages (`.uddp`), the converted files Dynamapper reads.
It has two groups of commands:

- [`udd-cli pack`](#udd-cli-pack) converts Ultima Online client files into packages.
- [`udd-cli tool`](#udd-cli-tool) inspects, checks and edits packages.

This page lists every command and every option worth knowing. `udd-cli pack <command> --help` prints the full text of one
command. For a window with the same functions, see [udd-conv-gui](../udd-conv-gui/README.md). For the order in which to
build a full set, and what each package is for, see the
[asset pipeline](../../docs/dev_wiki/ASSET_PIPELINE.md).

The options name three clients: the Classic Client (CC, `--ccdir`), the Enhanced Client (EC, `--ecdir`) and Kingdom Reborn
(KR, `--krdir`, never required). Each takes the client's folder.

```sh
udd-cli pack pack-art --ccdir /path/to/cc --output uddp/tex_art_cc.uddp
udd-cli tool validate uddp
```

From a source checkout, write `just run-bin-release udd-cli` in place of `udd-cli`.

## udd-cli pack

### Packages

| Command | Default output | Needs | Contents |
| --- | --- | --- | --- |
| `pack-art` | `tex_art_cc.uddp` | CC, or the EC folder's Classic files | Classic land and item art |
| `pack-texmaps` | `tex_land_cc.uddp` | CC | Classic ground textures |
| `pack-mobile-anims` | `mobile_anim_cc.uddp` | CC | Classic creature, character and equipment animations |
| `pack-gumps` | `gumps_cc.uddp` | CC or EC, not both | Classic gumps (interface and paperdoll pictures) |
| `pack-lights` | `world_lights.uddp` | CC | Classic light shapes |
| `pack-hues` | `hues.uddp` | CC or EC | Hues (the colour ramps that dye items and creatures) |
| `pack-multis` | `multis.uddp` | CC or EC | Multis (the parts of houses and boats) |
| `pack-tilemeta` | `tilemeta.uddp` | CC, EC or both | Names, flags, heights and material data of tiles and items |
| `pack-map` | `mapN.uddp` | CC, `--map-id N` | Land of one facet (map) |
| `pack-statics` | `staticsN.uddp` | CC, `--map-id N` | Statics (placed items) of one facet |
| `pack-map-statics` | both of the above | CC, `--map-id N` | Both in one pass |
| `pack-ec-textures` | `tex_art_ec.uddp`, `tex_land_ec.uddp` | EC | Enhanced item art and ground textures, each with its Kingdom Reborn section |
| `pack-ec-tex-aux` | `tex_aux_ec.uddp` | CC, EC, `--tilemeta` | Masks, liquid inputs, light sprites and night maps, with the Kingdom Reborn section |
| `pack-ec-mobile-anims` | `mobile_anim_ec.uddp` | EC | Enhanced animations |
| `pack-ec-gumps` | `gumps_ec.uddp` | EC | Enhanced gumps |
| `pack-ec-paperdoll` | `paperdoll_ec.uddp` | EC | Frames of the Enhanced 3D paperdoll |
| `pack-ec-effects` | `effects_ec.uddp` | EC | Enhanced particle effects |
| `pack-radar` | `facet0N.dds` | CC, `--map-id N`, a `tilemeta.uddp` | Overview picture of one facet; an image, not a package |
| `make-kr-delta` | `kr_delta.uddp` | EC, KR | Kingdom Reborn data the packers start from; one is shipped with the tools |

Every command takes `--output`, except `pack-ec-textures` (`--art-output`, `--land-output`) and `pack-map-statics`
(`--map-output`, `--statics-output`). Relative paths start at the current directory. Nothing is written into a client folder
unless an output path points there.

### Format and compression

The defaults suit Dynamapper: compact, and loaded by the GPU as they are. Change them for lossless pages or a different
size.

| Assets | Default | Lossless |
| --- | --- | --- |
| Classic and Enhanced art, Enhanced land, auxiliary textures | BC7, Zstd 19 | `--raw --zstd=19` |
| Mobile animations | BC7 with split fields, Zstd 17 | `--raw --zstd=17` |
| Classic single gumps | lossless, Zstd 19; `--bc1` for a smaller package | - |
| Enhanced single gumps | BC7, Zstd 19 | `--raw` |
| Effects | BC7, Zstd 7 | `--raw` |
| Classic land, paperdoll gumps, Enhanced paperdoll frames | always lossless, Zstd 19 | - |
| Maps; statics | always lossless; Zstd 19; Zstd 7 | - |
| Hues, lights, multis | always lossless, Zstd 7 | - |

BC1 and BC7 are texture formats a GPU reads directly; they lose a little quality. Zstd is a lossless pass on top.

| Option | Commands | Effect |
| --- | --- | --- |
| `--raw` | textures, animations, gumps, effects | Uncompressed RGBA pixels, lossless |
| `--bc7` | the same, except `pack-gumps` | The default texture format, spelled out |
| `--bc1` | `pack-gumps` | Classic single gumps as BC1: about half the size, with a small loss. An upscale filter's soft edges become hard |
| `--bc7-rdo` | art, Enhanced land, auxiliary textures, animations | BC7 that gives up some quality to compress better. `--bc7-rdo-lambda` (`0.05`) sets how much, `--bc7-rdo-lookback-blocks` (`64`, `128`, `256`) how far it searches |
| `--zstd`, `--zstd=LEVEL` | every package | Zstd level |
| `--stored` | maps, statics | No compression: maps about 6.6 times as large, statics 2.8 times |
| `--no-compression` | lights, multis, hues | No compression |
| `--bc-encode-device` | all | Where BC7 pages and BC1 gumps are encoded: `auto` (GPU, else CPU), `cpu`, `gpu` |
| `--bc7-rdo-device` | all | The same choice for the RDO step |
| `--atlas-width`, `--atlas-height`, `--gutter` | art, Classic land, animations | Page size and the space around each picture. `pack-ec-textures` has them with an `--art-` or `--land-` prefix |

A texture format flag alone drops the Zstd pass of art, auxiliary textures and animations; for land only `--raw` does.
Add `--zstd=LEVEL` to keep one: `--raw --zstd=19`. Gumps and effects always keep theirs. Each package can have its own
format.

An art or land page is stored as LZ4 instead of Zstd when that costs at most 20 % more space, because it loads faster.

### Classic patch files

Older clients ship patches beside the main files. They are ignored unless asked for.

| Option | Applies |
| --- | --- |
| `--use-verdata` | `verdata.mul`. It patches MUL files only, never a UOP file |
| `--include-map-difs`, `--include-static-difs` | The facet's `mapdif*` and `stadif*` files |
| `--map-edition variant` | Reads the alternative facet files (`map0x`, `statics0x`, ...) of facets 0, 1, 2 and 5 instead of the standard ones. A missing file is an error |

The map, statics and radar commands take all four. The other Classic packers take `--use-verdata`, except
`pack-mobile-anims` and `pack-hues`. Facet 1 of a client without a `map1` file is always built from facet 0 and its
patches.

### Classic art, land, gumps and hues

| Command | Option | Effect |
| --- | --- | --- |
| `pack-art` | `--mul` | Reads `art.mul` before `artLegacyMUL.uop` |
| `pack-gumps`, `pack-map`, `pack-map-statics`, `pack-radar` | `--uop` | Reads the UOP file before the MUL one |
| `pack-hues` | `--hue-ramp linear` or `flat` | Smooth steps between a Classic hue's 32 colours (the default), or none. Enhanced hues are copied as they are |

- `pack-art` needs the `tiledata.mul` of the folder it takes the art from.
- `pack-texmaps` refuses `--bc7`: Classic land stays lossless.
- `pack-gumps --ecdir` packs the copy of the Classic gumps in the Enhanced client.
- `pack-multis` takes the Classic `MultiCollection.uop`, else `multi.mul`. With both folders it also reports where the Enhanced
  client differs.

### Enhanced art and land

`pack-ec-textures` reads the shared client files once for all its outputs.

| Option | Effect |
| --- | --- |
| `--tilemeta-output FILE` | Also writes `tilemeta.uddp`. Needs `--ccdir` |
| `--tilemeta-use-ec-radarcol` | Takes the overview map colours from the Enhanced client instead of `radarcol.mul` (`--use-ec-radarcol` in `pack-tilemeta`) |
| `--art-raw`, `--art-bc7`, `--art-bc7-rdo`, `--art-zstd` | Format of the art alone |
| `--land-raw`, `--land-bc7`, `--land-bc7-rdo`, `--land-zstd` | Format of the land alone |
| `--land-transcode-kdl FILE` | Another `TerrainTranscode.kdl`, the table from Classic land ids to Enhanced materials |
| `--land-terrain-overrides-kdl FILE` | Another `EcTerrainOverrides.kdl`, the corrections to terrain materials |

Both tables are embedded in `tex_land_ec.uddp`. Repack it after an edit.

### Kingdom Reborn sections

`tex_art_ec`, `tex_land_ec`, `tilemeta` and `tex_aux_ec` each carry a Kingdom Reborn section with what that client draws
differently. You do not need the Kingdom Reborn client: the packers rebuild its data from the shipped
`kr_delta.uddp` and your Enhanced Client.

| Option | Effect |
| --- | --- |
| `--krdir DIR` | Reads a Kingdom Reborn client instead. The packages come out the same |
| `--kr-delta FILE` | Uses another delta, made with `make-kr-delta` |
| `--kr-land-report FILE` | `pack-ec-textures`: lists which client each terrain definition, texture and route came from |

`pack-tilemeta` writes its section only when it has both `--ccdir` and `--ecdir`. `pack-ec-tex-aux` needs a `--tilemeta`
package that holds one.

### Mobile animations

Mobiles are the creatures and characters that move. These options belong to `pack-mobile-anims` and
`pack-ec-mobile-anims`.

| Option | Values | Effect |
| --- | --- | --- |
| `--page-coding` | `fields-zstd` (default), `fields-lz4hc`, `zstd` | How BC7 pages are compressed. The first is the smallest, the second decodes fastest and takes no `--zstd` level, the third is plain Zstd |
| `--bc7-lossy` | `lossless` (default), `minimal`, `slight`, `moderate` | Trades colour precision for size: about 9, 13 and 21 % smaller for Classic, 8, 12 and 18 % for Enhanced. Outlines stay exact |
| `--bc7-quality` | `fast` (default), `veryfast`, `ultrafast` | How carefully the GPU encodes. `ultrafast` is smaller and quicker, but colours can bleed at sharp changes. The CPU encoder ignores it |
| `--strides-from` | package | Keeps the measured strides of an earlier package. The package being replaced is always checked |
| `--stride-cache` | `MobileStrides.tsv` | Fills in strides measured before. Default: the shipped table |
| `--frame-filters-kdl` | `MobileFrameFilters.kdl` | Which clean-up filter each body's frames get. Default: the shipped table |
| `--creature-light-kdl` | `MobileCreatureLight.kdl` | Enhanced only: which creatures get the light painted into their frames evened, and how ([what it does](../../docs/dev_wiki/ASSET_PIPELINE.md#the-light-of-enhanced-creatures)). Default: the one in `--tables`, else the shipped table |
| `--no-creature-light` | - | Enhanced only: keeps the client's light in every frame. A full pack is much quicker without the evening |
| `--tables` | folder or file | Enhanced only: the folder with `EcMobileAnimations.kdl` (names, kinds and layers of the bodies), `MobileFrameFilters.kdl` and `MobileCreatureLight.kdl`. Default: the shipped ones. `--ec-mobile-animations-kdl` names the first file alone |
| `--prescale` | - | Also stores double-size frames for the bodies `MobilePrescale.kdl` lists. Not recommended: Dynamapper makes the same frames while it runs, and the package grows a lot |
| `--prescale-max-side` | pixels | The same, also for every body whose frames are at most this large |
| `--prescale-kdl` | `MobilePrescale.kdl` | Another list |

A stride is the ground a mobile covers in one cycle of its walk or run. Dynamapper uses it to keep the feet from
sliding. New clips have none until you [measure them](#strides).

### Enhanced gumps, paperdoll and effects

| Command | Option | Effect |
| --- | --- | --- |
| `pack-ec-gumps` | `--share-with gumps_cc.uddp` | Leaves out the gumps that package already has. The result is smaller and needs that `gumps_cc.uddp` beside it |
| `pack-ec-gumps` | `--max-id` (`99999`) | Highest gump number to look for |
| `pack-ec-paperdoll` | `--report FILE` | Lists, for each robe, dress or tabard, which garments beneath it are hidden on each body |
| `pack-ec-effects` | `--report FILE` | Lists everything found while reading the effects |
| `pack-ec-effects` | `--strict` | Fails when a finding is an error |

`pack-ec-paperdoll` decides which garments a robe covers by measuring the pictures. To change a decision, see
`export-kdl` below.

### Overview map

`pack-radar` draws one facet in small, one colour a tile.

| Option | Effect |
| --- | --- |
| `--uddpdir DIR` | Folder with `tilemeta.uddp`. Default: the current directory |
| `--outdir DIR`, `--output NAME` | Where to write, and the file name |
| `--format` | `bc7` (default) or `rgba8` as DDS, `bc7ktx2` as KTX2 |
| `--zstd-level` (`3`) | Compression of the KTX2 file |

### Upscale profiles

Packages hold pictures at client size, with one exception: `pack-ec-textures` enlarges the Enhanced ground textures of 64
and 128 pixels to 256 with FSR. `--upscale-64-algo none --upscale-128-algo none` turns that off.

| Option | Commands |
| --- | --- |
| `--upscale-pass FILTER`, repeated for a chain | `pack-art`, both animation packers, `pack-ec-tex-aux` |
| `--art-upscale-pass` | `pack-ec-textures` |
| `--upscale-64-pass`, `--upscale-128-pass` | `pack-texmaps`, `pack-ec-textures` (also `-256-` and `-512-`), by source size |
| `--upscale-64-algo`, `--upscale-64-size` and so on | `pack-ec-textures`: one filter and the size to reach |
| `--paperdoll-upscale-pass`, `--single-upscale-pass` | both gump packers |
| `--upscale FILTER` | `pack-art`, `pack-texmaps`, `pack-ec-textures` (art): a single filter |
| `--upscale-profile FILE` | all of the above but `pack-ec-tex-aux` |

A profile is a TOML or KDL file with filter chains per kind of image and for single ids. Its format, the filter names and
their parameters are in [UPSCALE_PROFILES.md](UPSCALE_PROFILES.md).

### Research reports

These commands do not build packages. They write reports on the materials of the Enhanced Client, for work on the
converter.

<details>
<summary><b>The 14 report commands</b></summary>

All need `--ecdir`, except `audit-land-routing-kdl`, and take `--output`.

| Command | Default output | Reports |
| --- | --- | --- |
| `audit-ec-material-refs` | `ec_material_owner_refs.csv` | Textures named by `tileart.uop` and `TerrainDefinition.uop` |
| `inventory-ec-support-textures` | two CSV files and a summary | What `TerrainTexture.uop` and `EffectTexture.uop` hold. Outputs: `--terrain-output`, `--effect-output`, `--summary-output` |
| `report-ec-material-baseline` | `ec_material_baseline.md` | How the converter classifies materials |
| `audit-ec-terrain-primary-selection` | `ec_terrain_primary_selection.json` | Which texture each terrain material uses first, and why |
| `report-ec-terrain-practical-review` | `ec_terrain_practical_review.json` | The short list of terrain materials that need a decision |
| `audit-ec-terrain-overrides` | `ec_terrain_overrides_audit.json` | `EcTerrainOverrides.kdl` checked against the client |
| `audit-land-routing-kdl` | `land_routing_audit.json` | A routing table (`--routing`) checked against a `--tex-land-ec` package |
| `audit-ec-surface-redirection` | `ec_surface_redirection.json` | Items drawn with ground textures. Needs `--tilemeta` and `--ec-land` |
| `write-ec-effect-meta-manifest` | `ec_effect_meta_manifest.json` | The effect data by owner |
| `write-ec-abnormality-report` | `ec_abnormality_report.csv` | Records that break the usual rules. Needs `--tilemeta` |
| `write-tileart-owner-audit` | `tileart_owner_audit.csv` | Item records and the textures they own |
| `write-terrain-definition-owner-audit` | `terrain_definition_owner_audit.csv` | The same for terrain definitions |
| `write-terrain-definition-review` | `terrain_definition_review.json` | Terrain definitions with their layers, for review |
| `write-tileart-liquid-surface-report` | `tileart_liquid_surface_report.json` | Items with a liquid surface |

</details>

## udd-cli tool

| Command | What it does |
| --- | --- |
| `info FILE` | Shows the structure of a package |
| `validate PATH...` | Checks packages, or folders of them (see [below](#check-packages)) |
| `diff LEFT RIGHT` | Compares two packages, or two exported CSV files |
| `extract FILE` | Unpacks a package into the folder `<name>.extract`: art and Enhanced land as PNG pages with CSV tables, multis and tile metadata as CSV, any other package as its raw entries with a `records.csv` |
| `replace FILE --path P --new-file F` | Replaces one entry, named by its path in the package |
| `rebuild FILE` | Writes the package again with the same contents |
| `hash-path PATH` | Prints the hash a package stores for an entry path |
| `export-csv FILE`, `import-csv FILE --csv F` | Edit package tables as CSV (see [below](#edit-tables-as-csv)) |
| `export-kdl FILE` | Writes what a `paperdoll_ec.uddp` hides beneath each robe as a `PaperdollOverrides.kdl`, to edit and give to Dynamapper. It names the items from the `tilemeta.uddp` beside it, or `--tilemeta` |
| `apply-tilemeta-overrides FILE` | Applies `TilemetaOverrides.kdl`, the corrections to Enhanced item flags and lights, to a packed `tilemeta.uddp`. The packers already do this; use it after editing the file. The package must have been built from both clients. `--overrides` names another file |
| `strides ...` | Measures and moves walk and run strides (see [below](#strides)) |
| `prescale-mobile-anims PACKAGE` | Adds double-size frames to a packed animation package, as `pack --prescale` does. Options: `--max-side`, `--kdl`, `--bc7-rdo-lambda`, `--compare`. Not recommended |

Commands that write take `--output`. Without it they write a new file beside the package, such as
`tex_art_cc.replaced.uddp`. Only `prescale-mobile-anims` and `strides measure`, `import` and `sources` replace the package
itself. `strides export` and `cache-export` print their table. `replace` and `rebuild` compress Zstd entries again at level
7, so the new file can be larger than the packed one.

### Check packages

```sh
udd-cli tool validate uddp
```

A folder is searched with its subfolders. For each package the command checks the container and its hash, decodes every
entry, and opens the package with the reader Dynamapper uses. It also compares packages in the same folder: shared gumps
with `gumps_cc`, item lights and multis with `tilemeta`, animated items with `tex_art_cc`. A paperdoll gump stored as BC1
or BC7 fails. The command exits with an error when any package fails.

The kind comes from the file name up to the first dot, so `tex_land_ec.rebuilt.uddp` is checked as `tex_land_ec`.

### Edit tables as CSV

Only `tex_art_cc`, `tex_art_ec` and `tex_land_ec` can be edited this way.

1. `udd-cli tool export-csv tex_art_cc.uddp` writes `tex_art_cc.slots.csv`, one row for each picture.
2. Edit values in the rows. Do not add or remove rows.
3. `udd-cli tool import-csv tex_art_cc.uddp --csv tex_art_cc.slots.csv` writes `tex_art_cc.csv-imported.uddp`.

For `tex_land_ec` the default table is `--kind terrain-provenance`, which says which texture each terrain material uses;
`--kind slots` gives the pictures. The import refuses a changed set of rows, a rectangle outside its page, and a texture
paired with two different slots.

### Strides

```sh
udd-cli tool strides measure changed uddp/mobile_anim_cc.uddp uddp/mobile_anim_ec.uddp
```

| Command | What it does |
| --- | --- |
| `measure changed FILE...` | Measures the clips that are new or whose frames changed, and stores the result in the package |
| `measure full FILE...` | Measures every clip |
| `status FILE` | Counts the clips measured, changed, new and removed. `--list` names those to measure |
| `inspect FILE --body N --action N` | Shows how one clip was measured. `--facing`, `--pair`; `--strip DIR` writes pictures |
| `export FILE` | Writes the strides as a tab-separated table |
| `import FILE --table T` | Reads such a table. Rows whose frames have changed are skipped; `--trust-unhashed` accepts rows without a frame hash |
| `sources FILE... --ccdir DIR --ecdir DIR` | Records in an older package which client frames each clip was made from, so that a repack can keep its strides |
| `cache-export FILE...` | Writes `MobileStrides.tsv`, the table the packers fill new packages from. `--merge` adds other tables |

`measure` rewrites a package only when a stride changed. `--output DIR` writes the packages elsewhere, `--report DIR`
writes a table for each, and `--body N` limits the work to some bodies. The default `--method planted-foot` follows the
standing foot and runs on the CPU. `--method flow` estimates motion on the GPU; it measures the walk of human bodies too
short.
