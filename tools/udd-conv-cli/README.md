# udd-conv-cli

`udd-conv-cli` is the command-line backend for building and managing UODynamapper
runtime packages. It builds one binary, `udd-cli`, with two command groups: `udd-cli pack` and `udd-cli tool`
(for example `udd-cli pack pack-art`, `udd-cli tool validate`).

## udd-cli pack

Converts Classic Client and Enhanced Client source assets into `.uddp` runtime
packages consumed by Dynamapper and the other tools at runtime.

### Packing commands

| Command | Output package | Source |
| ------- | -------------- | ------ |
| `pack-art` | `tex_art_cc.uddp` | Classic `art.mul` / `artidx.mul` |
| `pack-texmaps` | `tex_land_cc.uddp` | Classic `texmaps.mul` |
| `pack-mobile-anims` | `mobile_anim_cc.uddp` | Classic `anim*.mul` / `anim*.idx` |
| `pack-ec-mobile-anims` | `mobile_anim_ec.uddp` | EC `AnimationFrame*.uop` |
| `pack-ec-textures` | `tex_art_ec.uddp`, `tex_land_ec.uddp` | EC art and land in one pass, each with its Kingdom Reborn section (below); with `--tilemeta-output`, also `tilemeta.uddp` and its section |
| `pack-ec-tex-aux` | `tex_aux_ec.uddp` | EC auxiliary textures named by `tilemeta.uddp`, the missing-texture fallback and the night maps, with the Kingdom Reborn section (needs `--ccdir`, and a `tilemeta.uddp` holding its section) |
| `pack-ec-effects` | `effects_ec.uddp` | EC particle effects: definitions, Chaos and NIF systems, textures |
| `pack-ec-paperdoll` | `paperdoll_ec.uddp` | EC 3D paperdoll frames (`Paperdoll.uop`), lossless, and what each dress-layer item takes off (see below); hued with `hues.uddp` |
| `pack-tilemeta` | `tilemeta.uddp` | CC tiledata + EC tileart; with both `--ccdir` and `--ecdir`, also the Kingdom Reborn section |
| `make-kr-delta` | `kr_delta.uddp` | the Kingdom Reborn client files the packers read, as a delta over the Enhanced Client (`--krdir`, `--ecdir`); the tools ship it as `lib/uocf/assets/kr/kr_delta.uddp` |
| `pack-map` | `mapX.uddp` | Classic `mapX.mul` |
| `pack-statics` | `staticsX.uddp` | Classic `staticsX.mul` |
| `pack-map-statics` | `mapX.uddp` + `staticsX.uddp` | Combined map+statics pass |
| `pack-lights` | `world_lights.uddp` | CC light.mul lights, their signed intensities (`--ccdir`) |
| `pack-multis` | `multis.uddp` | multi definitions: the Classic `MultiCollection.uop`, else `multi.mul` (`--use-verdata` patches it), compared with the EC `MultiCollection.uop` when `--ecdir` is given too, or that file alone without `--ccdir` |
| `pack-hues` | `hues.uddp` | Classic `hues.mul` (`--hue-ramp linear`, the default, or `flat`) or EC `hues.uop` |
| `pack-gumps` | `gumps_cc.uddp` | Classic `gumpart.mul` / `gumpidx.mul`, or `gumpartLegacyMUL.uop` (`--uop` reads it first), from one client folder: `--ccdir`, the Classic client, or `--ecdir`, the Enhanced client's copy of the Classic gumps, not both; a folder without gumps is an error, not filled from the other client |
| `pack-ec-gumps` | `gumps_ec.uddp` | EC `interface.uop` gumpart; `--share-with <gumps_cc.uddp>` leaves out the single gumps that package draws the same and the paperdoll gumps it has at the same size, so the package then needs it |
| `pack-radar` | `facet0X.dds` | Classic map and statics radar image |

### Kingdom Reborn sections

`tex_art_ec.uddp`, `tex_land_ec.uddp`, `tilemeta.uddp` and `tex_aux_ec.uddp` each hold the Kingdom Reborn package of
their layout as one nested entry, `kr/package.uddp` (`docs/dev_wiki/UDDP_FORMATS.md`): the land, the tile data, and
the item art and material textures. The land, item art and material texture sections are overlays over the package
holding them: they store only the textures KR draws differently from the Enhanced Client (beyond
`kr_items::TextureUse::threshold`: 17 levels through the windows of a texture drawn only as sprites, 8 over the whole
of any other) and list the others, which are drawn from that package. The packers
rebuild the Kingdom Reborn client files from the shipped `kr_delta.uddp` over `--ecdir`; `--krdir` takes it from a Kingdom Reborn client folder instead, and `--kr-delta` from another `kr_delta.uddp`; the packages are the same.
The rebuild works in a folder beside the output, removed afterwards. `pack-ec-textures --kr-land-report FILE` writes
the client of every Kingdom Reborn terrain definition, texture and route. Packages of the earlier layout,
`tex_land_kr.uddp`, `tilemeta_kr.uddp`, `tex_art_kr.uddp` and `tex_aux_kr.uddp` (`pack-kr-land`, removed), are
not read: repack the Enhanced packages and remove them.

Without a format flag the packers write block-compressed textures with Zstd, RDO off: the art,
Enhanced land and auxiliary texture pages BC7 with Zstd 19, the mobile animation pages BC7 in
the BC7 field split with Zstd 17 (below), the single gumps BC1 (Classic) or BC7 (Enhanced) with Zstd 19, and the effects textures
BC7; `--zstd=LEVEL` picks another level. `--raw --zstd=19` (`--art-raw`, `--land-raw` in
`pack-ec-textures`) writes the lossless RGBA8888 pages, and `--raw` the lossless single gumps
and effects textures. Classic land (`pack-texmaps`), the gump paperdoll atlas pages and
`pack-ec-paperdoll` stay lossless.

### Mobile animation page coding

`pack-mobile-anims` and `pack-ec-mobile-anims` code their pages' compression pass as
`--page-coding` says (the 2x pages of `--prescale` too):

- `fields-zstd`, the default: each BC7 page split into its blocks' fields (container codec 4,
  `docs/dev_wiki/UDDP_FORMATS.md`), then Zstd at `--zstd=LEVEL` or 17. The packages are 7 to 9 %
  smaller than with plain Zstd 9 (Classic 8.3 %, Enhanced 7.4 % at 17; 8.7 % and 7.8 % at 19 for about twice the
  extra pack time), and Dynamapper joins only the blocks of the clips it draws.
- `fields-lz4hc`: the split, then LZ4 HC (codec 5), which takes no `--zstd` level: about 5 %
  larger than plain Zstd 9, and 2.4 times as fast to decode as plain Zstd 9.
- `zstd`: plain Zstd of the blocks, as before 2026-11-26.

RGBA8888 pages (`--raw --zstd`) are not split: `fields-zstd` writes them with plain Zstd and
`fields-lz4hc` with plain LZ4 HC. `--bc7` and `--raw` without `--zstd` have no pass to code, so
they refuse `--page-coding`. A repack keeps the measured strides either way; the measurements
are in `docs/agent_notes/bc7_anim_supercompression.md`.

### Mobile animation BC7 conditioning

`pack-mobile-anims` and `pack-ec-mobile-anims` condition their BC7 pages after the encode
(and `--bc7-rdo`) and before the page coding, as `--bc7-lossy` says, so that the page coding
finds more to share. Each step keeps every texel's alpha exactly as encoded, so silhouettes stay
the same, and keeps a block's colour error over its frame's visible texels within a few levels
of the encode's; the pages decode as any BC7 page, and the package format and readers are
unchanged.

- `lossless`, the default: the blocks as encoded.
- `minimal`: decent compression and the best quality with minimal loss. A block takes the
  endpoints of an earlier block, or the index bits of an earlier block of its mode (one at the
  same place in an adjacent frame of its clip among them), so that one of its records repeats in
  the field split, within 3 levels (`fields:30:3`). The packages are about 9 % (Classic) and 8 %
  (Enhanced) smaller under `fields-zstd` at the default `--bc7-quality fast`.
- `slight`: a slight quality loss. Colour endpoints are rounded to multiples of 4, then whole
  earlier blocks are reused where a model of Zstd prices them cheaper (`coarse:2:2+zrdo:30:4.5`):
  about 13 % and 12 % smaller.
- `moderate`: a moderate quality loss (`coarse:2:4+zrdo:100:6`): about 21 % and 18 % smaller.

The steps work on every BC7 block mode, so the CPU encode (`--bc-encode-device cpu`) saves about
as much. The conditioning runs on each page's own encode task, so the output is the same at any
thread count. The 2x pages of `--prescale` are not conditioned. RGBA8888 pages (`--raw`) have no
BC7 blocks: they take only `lossless`, and a lossy level with `--raw` is refused. The chains are
those of the study in `docs/agent_notes/bc7_anim_supercompression.md`.

### Mobile animation BC7 encode quality

`pack-mobile-anims` and `pack-ec-mobile-anims` encode their BC7 pages on the GPU at the
profile `--bc7-quality` names; every other packer's BC7 pages take `ultrafast`.

- `fast`, the default (since 2026-11-28): the fewest blocks washed across a change of hue,
  such as the Enhanced daemon's hooves going from orange to grey, which SPAN 2x shows as pale
  patches with straight edges. Against `ultrafast` it takes a sixth to two fifths off that
  error, for about 14 % more bytes and two minutes more on the Enhanced pack (2145 MiB in
  451 s, lossless, against 1890 MiB in 320 s).
- `veryfast`: up to a third off, for about 6 % more bytes.
- `ultrafast`: the CPU encoder's quality, as before 2026-11-28.

The CPU encoder (`--bc-encode-device cpu`, or a GPU fallback) has one search, about
`ultrafast`'s, and ignores the choice. The 2x pages of `--prescale` take `ultrafast`, and
`--raw` refuses the option. The measurements are in
`docs/agent_notes/mobile_animation_motion.md`, "Pale patches on the hooves at SPAN 2x".

### Enhanced paperdoll: what a robe takes off

`pack-ec-paperdoll` also reads `tileart.uop` and `string_dictionary.uop` and measures,
for every dress-layer item (robes, dresses, tabards, epaulets...) on each player body
(human, elf and gargoyle, male and female), which of the garments the client draws
beneath it in the slots torso, legs, skirt, arms, chest and abovechest Dynamapper's
paperdolls take off, because only their edges would show past the item. The decisions
are stored in the package (`docs/dev_wiki/UDDP_FORMATS.md` section 5): the garments
each item keeps on each body. The log gets one line per item and body, naming the
garments kept (the first 8, the most in view first), then a summary:

```
paperdoll_ec: 0x1F03 robe, human male: takes off 81 of the 81 garments drawn beneath it; keeps none.
paperdoll_ec: 0xA412 tabard, human male: takes off 39 of the 147 garments drawn beneath it; keeps 0x279A Hakama (22,889 texels beyond the edge), ... and 100 more.
paperdoll_ec: 72 dress-layer items measured on 6 bodies: 113 decisions keep none of the garments drawn beneath the item, 259 some, 0 all, 0 measure none; ...
```

`--report <file>` writes every finding to a text file, one `info:` or `warning:` line
each, as `pack-ec-effects` does: the largest garment of each slot on each body, each
decision, each slot not measured and why, and one line per garment measured with its
texels near the edge and beyond it, whether it is kept, and where a slot rule (the
largest garment deciding its slot) would decide otherwise. A `warning:` line
is a body that could not be measured.
`PaperdollOverrides.kdl` in Dynamapper's `runtime_specs/paperdoll` (the user's copy in
`cache/runtime_specs/paperdoll`) overrides a decision.

Output paths (`--output`, `--art-output`, `--land-output`, `--map-output`, ...) and the
default file names above resolve against the current working directory, like any
command-line tool; absolute paths are used as given. Packers never write into
`--ccdir` / `--ecdir` unless an output path explicitly points there. `pack-radar --outdir`
puts the output file name in that folder instead.

### Prescaled 2x mobile frames (not recommended)

`pack-mobile-anims` and `pack-ec-mobile-anims` accept `--prescale` (the bodies
`MobilePrescale.kdl` lists as `always`; `--prescale-kdl` reads another copy) and
`--prescale-max-side <PIXELS>` (also each body whose largest frame is at most that size,
but those listed as `never`): the package then also holds the SPAN 2x frames of those
bodies, beside its 1x frames, which Dynamapper draws instead of upscaling them at run
time. Off by default: Dynamapper makes the same frames at run time, and the package grows
a lot (the Classic bodies of at most 48 pixels a side add 41 % to a BC7 Classic package,
127 % to one of RGBA pages).
`udd-cli tool prescale-mobile-anims` does the same to a package already packed.

### Upscale profiles

Image packers that support upscale passes also accept `--upscale-profile
<file.toml|file.kdl>`. A profile can set ordered pass chains per image type and
override them for a specific type/family/id target.
See [Palette-Safe Upscaling](../../docs/dev_wiki/rendering/PALETTE_SAFE_UPSCALING.md)
for the purpose, pass ordering, palette snap modes, and recommended defaults.

Supported image types are `art_land`, `art_items`, `gumps_equip`,
`gumps_non_equip`, `cc_mobile_animation_frames`,
`ec_mobile_animation_frames`, `cc_land_textures`, and `ec_land_textures`.
Mobile animation overrides use `family = body_id` and `id = source_frame_index`.
Other overrides use the asset id as `id`.
See [UPSCALE_PROFILES.md](UPSCALE_PROFILES.md) for the full profile format,
target resolution rules, tunable parameters, and practical examples.

```toml
[art_items]
passes = [
  { filter = "bilinear2x" },
  { filter = "vibrance30", factor = 0.35 },
  { filter = "unity-contrast-enhance35", intensity = 0.4, threshold = 0.08, blur_spread = 2.5 },
]

[[overrides]]
image_type = "art_items"
id = 4000
passes = [{ filter = "nearest2x" }]
```

```kdl
cc_mobile_animation_frames {
    pass "xbr2x"
    pass "local-laplacian-clarity25" radius=3 amount=0.25
}

override type="cc_mobile_animation_frames" family=42 id=3 {
    pass "nearest2x"
    pass "adaptive-log-contrast80" radius=3 gamma=0.8
}
```

### EC material audit commands

Development commands for auditing and validating EC material routing before
packaging. These produce JSON or KDL reports rather than `.uddp` packages:

- `audit-ec-material-refs`: audit direct EC material texture references
  from `tileart.uop` and `TerrainDefinition.uop`.
- `inventory-ec-support-textures`: inventory `TerrainTexture.uop` and
  `EffectTexture.uop` support resources.
- `report-ec-material-baseline`: write a developer baseline report for current
  EC material heuristics and metadata axes.
- `audit-ec-terrain-primary-selection`: write a JSON audit of
  `TerrainDefinition` primary texture selection and layer reasoning.
- `report-ec-terrain-practical-review`: write a short JSON queue of terrain material
  decisions needed before runtime use.
- `audit-ec-terrain-overrides`: validate `EcTerrainOverrides.kdl` against
  source-derived `TerrainDefinition` evidence.
- `audit-land-routing-kdl`: validate a terrain routing KDL against a
  `tex_land_ec.uddp` package.
- `audit-ec-surface-redirection`: write a JSON audit of surface-like art
  redirection through tilemeta and `tex_land_ec` provenance.

## udd-cli tool

Inspects, extracts, and edits `.uddp` and `.uddpi` package files.

### Commands

| Command | Description |
| ------- | ----------- |
| `info` | Show structural information about a package. |
| `extract` | Extract package contents into a folder. |
| `hash-path` | Compute the xxh64 virtual-path hash used by path-addressed packages. |
| `replace` | Replace one logical path-addressed file and write a rebuilt package. |
| `rebuild` | Rebuild a package image while preserving its logical files. |
| `export-csv` | Export editable CSV metadata: the atlas slots of a `tex_art_cc`, `tex_art_ec` or `tex_land_ec` package (`--kind slots`), or the terrain provenance of a `tex_land_ec` (`--kind terrain-provenance`, its default). Any other package is refused. |
| `export-kdl` | Write what a `paperdoll_ec.uddp` decides beneath each dress-layer item as `PaperdollOverrides.kdl` covers (`<stem>.PaperdollOverrides.kdl` beside it, or `--output`), one cover per item and set of bodies keeping the same garments, with the items' names as comments from the `tilemeta.uddp` beside it (or `--tilemeta`). Used as Dynamapper's `PaperdollOverrides.kdl`, it decides each garment of the decisions' slots as the package does; its slot rules also take off the garments the packer could not measure, which the stored decisions leave on. |
| `apply-tilemeta-overrides` | Apply `TilemetaOverrides.kdl` (the bundled one in `cc_ec_convtables/`, or `--overrides`) to a packed `tilemeta.uddp` and write `<stem>.overridden.uddp` beside it (or `--output`, which may be the package itself). The overrides change the Enhanced item flags and lights; `kr-light` takes the light from the package's own Kingdom Reborn section, so no client folder is needed, and a package without that section is refused. A package the overrides were applied to before gets the clients' values back first. `pack-tilemeta` and the `pack` commands apply the bundled file whenever they nest the Kingdom Reborn section. |
| `import-csv` | Import CSV metadata edited after `export-csv` into a rebuilt package. Rows can be edited, not added or removed. The terrain provenance has a row per layer of each alias; a texture and its canonical slot stay a pair in every row. |
| `strides` | The mobiles' measured walk and run strides of a `mobile_anim_cc.uddp` or `mobile_anim_ec.uddp`. `strides measure changed\|full FILE...` measures them with RIFE on the GPU and stores them in the packages: it hashes every clip on all threads, starts the GPU only when a clip needs measuring, measures `changed` the clips whose frames are new or changed since their stride was measured (a clip sharing the frames of one kept or measured takes its measurement) or `full` every clip, drops the strides of clips gone, and rewrites a package only when its strides changed (in place through a `.partial` file, or into `--output DIR`); `--body N` (repeatable) measures only those bodies, `--report DIR` writes `mobile_strides_<cc\|ec>.tsv`. It prints each clip measured, then a summary and the timings. `strides export` / `import` write and read the strides as a tab-separated table (`import` skips rows whose hash no longer matches the frames; rows without one need `--trust-unhashed`), `strides status` counts the unchanged, changed, new and removed (`--list` names the clips to measure). `strides sources FILE... --ccdir DIR --ecdir DIR` records in packages packed before the entry existed the client frames each stride clip was made from (`metadata/stride_sources.bin`, which the packers write), by which a repack carries the strides over to new frames of the same client frames, such as after a `MobileFrameFilters.kdl` change; the strides are unchanged. |
| `prescale-mobile-anims` | Pack SPAN 2x frames made ahead of time into a `mobile_anim_cc.uddp` or `mobile_anim_ec.uddp`, beside its frames, replacing those it had (`--max-side`, `--kdl`, `--output`; `--compare` also reports how far the packed frames are from the run-time ones). Not recommended; see "Prescaled 2x mobile frames" above. |
| `diff` | Compare two packages or two metadata CSV files. |
| `validate` | Check that packages (or directories of them) open with this build's readers: container, package hash, every entry decoded with its codec and dictionary, and the package's own reader. A `gumps_ec` packed with `--share-with` is also checked, gump by gump, against the `gumps_cc.uddp` in its folder, or noted as depending on one when there is none. The Kingdom Reborn section of `tex_art_ec`, `tex_land_ec` and `tex_aux_ec` is read too, and fails when missing (a `tilemeta` without one is noted); a `tilemeta` with one must record the digest of this build's `TilemetaOverrides.kdl`, and fails with the `apply-tilemeta-overrides` command to run when it records none or another; each overlay must find every id it leaves to the package holding it (the land section also at that package's slot), and the Kingdom Reborn item lights their textures. The frames of a `tilemeta`'s item animations that have no art in the `tex_art_cc.uddp` in its folder are noted. A package of the earlier standalone Kingdom Reborn layout fails with the repack message. Exits non-zero when any fails. |

## Current Production Status

Both command groups are production-candidate tooling. They are exercised by the
conversion scripts under `scripts/uddconv/` and are the primary build path for
all Dynamapper runtime packages.

See [docs/dev_wiki/ASSET_PIPELINE.md](../../docs/dev_wiki/ASSET_PIPELINE.md)
for the full conversion workflow, package naming conventions, and CSV editing
rules.
