# udd-conv-gui

`udd-conv-gui` is a graphical frontend for building UODynamapper runtime
packages. It wraps the `udd-conv-cli` packing logic (`udd-cli pack` commands) in an
egui/eframe interface and lets users configure and run conversion jobs without
using the command line.

## Quick Convert

On the first screen, choose the client installation folders and an output folder. Select the Enhanced Client folder that contains `Texture.uop`.

- **Convert Classic textures** builds Classic art, land, mobile animations, gumps, and world light masks.
  Its Classic gumps and mobile animations come from the Classic Client folder only. On the Assets tab, the Classic
  Gumps card can take the gumps from the Enhanced client's copy (`gumpartLegacyMUL.uop`) instead.
- **Convert Enhanced textures** builds Enhanced art, land, mobile animations, gumps, effects, and paperdolls. For auxiliary textures, configure both clients and run **Create metadata** first. The converter reads `tilemeta.uddp` from the output folder.
- **Create metadata** builds hues, multis and, with a Classic Client folder, tile metadata, maps, and statics. Add an Enhanced Client folder to include Enhanced data in the tile metadata and palettes, and to compare the multis with the Classic ones.
- **Create everything** requires both clients and builds the full set in dependency order.

The batch uses BC7 and BC1 where supported and Zstd by default. The packer can choose faster-decoding LZ4 HC for atlas pages that stay within its size threshold. Native formats remain in use for packages such as the Classic texmaps and paperdoll frames. Quick Convert disables upscaling, upscale profiles, and optional filters. The other tabs keep their manual job settings.

For radar images, use the World tab. The Enhanced packages can use the bundled Kingdom Reborn delta or the optional Kingdom Reborn folder chosen in Sources.

The log marks each output with a `[TASK]` heading, then reports the pixel format and processing options where applicable. After writing a UDDP, it lists the codecs actually used, including any nested Kingdom Reborn entries. **Hide verbose packaging logs** is on by default. Turn it off before a run to include detailed Kingdom Reborn comparisons and per-garment paperdoll decisions. **Export log…** saves all collected messages to a timestamped text file.

Stop requests cancellation, and packages that were already completed stay in the output folder. The converter asks before replacing existing outputs.

## Features

- Configure source client paths (Classic Client or Enhanced Client installation
  directories) via a file picker.
- Select the currently supported GUI pack jobs for tile metadata, hues, world
  lights, art, land textures, mobile animations, Enhanced effects, the Enhanced
  paperdoll, gumps, maps,
  statics, and radar output.
- Use an optional upscale profile file for the existing image pack jobs. See
  [`../udd-conv-cli/UPSCALE_PROFILES.md`](../udd-conv-cli/UPSCALE_PROFILES.md).
- Run conversion jobs in the background with live progress reporting and a
  Stop button. A stopped job leaves no package file behind.
- Validate packages as `udd-cli tool validate` does, from the Tools tab or after
  each packing job (Validate packages after packing, off by default).
- Persist settings across sessions (eframe persistence).

## GUI / CLI Surface

`udd-conv-gui` is a curated frontend over the conversion libraries, not a full
replacement for every `udd-cli pack` and `udd-cli tool` command. Use the GUI for common
interactive conversion and inspection workflows. Use the CLI for batch scripts,
advanced mutation, and pack jobs not yet exposed in the GUI.

Every GUI job calls the same `udd-conv` functions as its CLI command. The GUI
reads the sources from the Sources tab, writes into its output folder under the
CLI's default file names, and reads `tilemeta.uddp` from its input folder.
Yes means the GUI offers every option of the command, apart from the image job
gaps below. Partial lists the other flags the GUI does not offer.

Two gaps apply to the image jobs, and the rows below leave them out:

- The GUI sets one upscale filter per slot, where the CLI chains repeated
  `--upscale-pass` style flags. An upscale profile can still chain passes.
- The GUI has no uncompressed RGBA8888 output (`--raw` without `--zstd`) for
  the atlas and texture jobs. Its lossless choice is RGBA8888 with Zstd.

### `udd-cli pack`

| Command | GUI | Not in the GUI |
| ------- | --- | -------------- |
| `pack-tilemeta` | Partial: Assets, Tile Metadata | `--use-ec-radarcol` |
| `pack-art` | Partial: Assets, Classic Art | `--mul` (the GUI reads `artLegacyMUL.uop` first), `--atlas-width`, `--atlas-height`, `--gutter` |
| `pack-texmaps` | Partial: Assets, Classic Texmaps | `--atlas-width`, `--atlas-height`, `--gutter` |
| `pack-mobile-anims` | Partial: Assets, Classic Mobile Animations | `--frame-filters-kdl` and `--prescale-kdl` (routing folder or bundled copy only), `--atlas-width`, `--atlas-height`, `--gutter` |
| `pack-ec-textures` | Partial: Assets, Enhanced Art and Enhanced Land, as two jobs (`--krdir` is the Sources tab's Kingdom Reborn folder, else the shipped delta; `--kr-land-report` is the Enhanced Land card's Findings Report cell; the Kingdom Reborn land is packed as an overlay over the land the job just wrote) | `--kr-delta`, `--tilemeta-output`, `--tilemeta-use-ec-radarcol`, `--land-transcode-kdl` and `--land-terrain-overrides-kdl` (the GUI reads them from the routing folder, else the bundled copies), the art and land atlas sizes and gutters |
| `pack-ec-mobile-anims` | Partial: Assets, Enhanced Mobile Animations | `--tables`, `--ec-mobile-animations-kdl`, `--frame-filters-kdl` and `--prescale-kdl` (routing folder or bundled copy only), `--atlas-width`, `--atlas-height`, `--gutter` |
| `pack-ec-tex-aux` | Partial: Assets, Enhanced Auxiliary Textures | `--tilemeta` (always the input folder's `tilemeta.uddp`), `--kr-delta` |
| `make-kr-delta` | CLI only | |
| `pack-gumps` | Yes: Assets, Classic Gumps (the Client choice is `--ccdir` or `--ecdir`) | |
| `pack-ec-gumps` | Yes: Assets, Enhanced Gumps (`--share-with` is the output folder's `gumps_cc.uddp`) | |
| `pack-map` | Partial: World, Map | `--zstd`, `--stored`; `--uop` only in the settings file (`map_preferences`) |
| `pack-statics` | Partial: World, Statics | `--zstd`, `--stored` |
| `pack-map-statics` | Partial: World, ALL, which also builds the radar | `--map-output`, `--statics-output`, `--zstd`, `--stored`; `--uop` only in the settings file |
| `pack-radar` | Partial: World, RadarMap | `--zstd-level` and `--uop` only in the settings file (`radar_zstd`, `map_preferences`); `--output` |
| `pack-lights` | Yes: Assets, World Lights (`--use-verdata` is the overview's verdata.mul) | |
| `pack-multis` | Yes: Assets, Multis (`--use-verdata` is the overview's verdata.mul) | |
| `pack-hues` | Yes: Assets, Hues (the hue ramp is greyed out when the source is an Enhanced `Hues.uop`, which is copied as it is) | |
| `pack-ec-effects` | Yes: Assets, Enhanced Effects | |
| `pack-ec-paperdoll` | Yes: Assets, Enhanced Paperdoll (`--report` is the Findings Report cell; per-item decisions also appear when verbose packaging logs are enabled) | |
| `audit-ec-material-refs` | CLI only | |
| `inventory-ec-support-textures` | CLI only | |
| `report-ec-material-baseline` | CLI only | |
| `audit-ec-terrain-primary-selection` | CLI only | |
| `report-ec-terrain-practical-review` | CLI only | |
| `audit-ec-terrain-overrides` | CLI only | |
| `audit-land-routing-kdl` | CLI only | |
| `audit-ec-surface-redirection` | CLI only | |
| `write-ec-effect-meta-manifest` | CLI only | |
| `write-ec-abnormality-report` | CLI only | |
| `write-tileart-owner-audit` | CLI only | |
| `write-terrain-definition-owner-audit` | CLI only | |
| `write-terrain-definition-review` | CLI only | |
| `write-tileart-liquid-surface-report` | CLI only | |

The global `--bc-encode-device` and `--bc7-rdo-device` are the BC7 Encode and
BC7 RDO device combos (Auto, CPU, GPU) on the BC7 cards: art, land, the
auxiliary textures and the mobile animations. The encode combo appears with a
BC7 format, and the RDO combo is beside the RDO settings. The encode device is
also the BC1 Encode combo on the gump cards packing lossy: their single
Classic gumps are BC1. Auto encodes both on the GPU when there is one, else on
the CPU, which also takes over when the GPU fails; GPU puts both on the GPU and
fails without one. The GPU's BC7 pages come out about as small after Zstd, with
blocks of their own, two to three times as fast. Both choices are
shared by every job, Quick Convert included, and each job sets them when it
starts. They are saved as `bc_encode_device` and `bc7_rdo_device`. An older
settings file without them loads both as Auto, the CLI's default.

The mobile animation cards' **Page Coding** is `--page-coding`: Split + Zstd (the default, at
the card's Zstd level, 17 by default), Split + LZ4 HC (the level unused) or plain Zstd. It is
saved as `page_coding_mobile_anim_cc` and `page_coding_mobile_anim_ec` (`FieldsZstd`,
`FieldsLz4Hc`, `Zstd`); Quick Convert always packs Split + Zstd at level 17.

Their **BC7 Lossy** is `--bc7-lossy`: how much the BC7 pages are conditioned after the encode,
before the page coding, so they code smaller, each texel's alpha kept. Lossless (the default
since 2026-11-28: the blocks as encoded), Minimal (decent compression and the best quality with
minimal loss, the package about 9 % Classic and 8 % Enhanced smaller at the default BC7 Quality;
the default until 2026-11-28), Slight (a slight quality loss, about 13 % and 12 %) or Moderate (a
moderate quality loss, about 21 % and 18 %). It is saved as `bc7_lossy_mobile_anim_cc` and
`bc7_lossy_mobile_anim_ec` (`Lossless`, `Minimal`, `Slight`, `Moderate`); a card writing raw RGBA8
pages ignores it, and Quick Convert always packs the default, Lossless.

Their **BC7 Quality** is `--bc7-quality`: how hard the GPU encoder searches each BC7 block.
Fast (the default since 2026-11-28) washes the fewest blocks across a change of hue, such as the
Enhanced hooves' orange to grey that SPAN 2x shows as pale patches. VeryFast is in between.
UltraFast is the CPU encoder's quality, which the art and land pages take. It is saved as
`bc7_quality_mobile_anim_cc` and `bc7_quality_mobile_anim_ec` (`UltraFast`, `VeryFast`, `Fast`).
The CPU encoder ignores it, as does a card writing raw RGBA8 pages, and Quick Convert always packs
the default, Fast.

When an upscale profile is selected in the GUI, it is loaded at conversion start
and used only for image targets that match the profile. Existing GUI upscale
filter controls remain the fallback for unmatched targets.

### `udd-cli tool`

| Command | GUI | Not in the GUI |
| ------- | --- | -------------- |
| `info` | Yes: Tools | |
| `extract` | Partial: Tools | `--output` (the GUI extracts next to the package) |
| `hash-path` | Yes: Tools | |
| `replace` | CLI only | |
| `rebuild` | CLI only | |
| `export-csv` | Partial: Tools | `--kind` (always `auto`), `--output` |
| `export-kdl` | Partial: Tools, Export Paperdoll Overrides | `--tilemeta`, `--output` (the GUI names the items from the `tilemeta.uddp` beside the package and writes next to it) |
| `apply-tilemeta-overrides` | CLI only (packing tilemeta with its Kingdom Reborn section applies the bundled file) | |
| `import-csv` | CLI only | |
| `validate` | Yes: Tools, Validate Packages; also Validate packages after packing (Assets and World) | |
| `diff` | Partial: Tools | `--kind` (always `auto`) |

## Binary

```
udd-conv-gui
```

## Notes

- Requires a valid Classic Client or Enhanced Client installation as the source.
- Produced `.uddp` packages should be placed in, or linked into, the Dynamapper
  `assets/` tree as described in
  [docs/dev_wiki/ASSET_PIPELINE.md](../../docs/dev_wiki/ASSET_PIPELINE.md).
- Stop ends a job from its progress callbacks, before its package file is
  created. A stop asked once the package is being assembled lets the job finish,
  so no partial package is left.
- For scripted or automated builds, prefer `udd-cli pack` from
  [`udd-conv-cli`](../udd-conv-cli/README.md) directly.
