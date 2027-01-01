# udd-conv-gui

This window converts your Ultima Online client files into the packages (`.uddp`) that Dynamapper needs. It does the work
of [`udd-cli`](../udd-conv-cli/README.md) without a command line. Start `udd-conv-gui`; the window opens on
**Quick Convert**, which is enough for most users.

## Quick Convert

1. Choose the **Classic Client** folder, the **Enhanced Client** folder, or both. The Enhanced folder is the one that
   holds `Texture.uop`.
2. Choose the **Output UDDP folder**.
3. Press **Create everything** when you have both clients. With one client, press its button and then
   **Create metadata**.

| Button | Needs | Builds |
| --- | --- | --- |
| **Convert Classic textures** | Classic | Art, land, gumps, creatures and light shapes of the Classic Client |
| **Convert Enhanced textures** | Enhanced | Art, land, gumps, creatures, paperdoll and effects of the Enhanced Client. With a Classic folder also the auxiliary textures, which need the metadata of both clients: press **Create metadata** first |
| **Create metadata** | either | Hues and multis; with a Classic folder also tile metadata, maps and statics. With both clients the Enhanced data is included |
| **Create everything** | both | All of the above, in the right order |

Dynamapper needs at least the tile metadata, one map and the Classic land, so the Classic Client folder is required to
run it. The [asset pipeline](../../docs/dev_wiki/ASSET_PIPELINE.md#packages) lists what each package is for.

Quick Convert uses fixed settings: compact texture formats (Classic land and gumps are lossless), no upscaling, standard
maps, no patch files. Settings on the other tabs do not change it, except the Kingdom Reborn folder and the choice
between CPU and GPU.

The window asks before it replaces existing packages. **Stop** ends the run; packages already finished stay. A stopped
job leaves no half-written package.

Copy the packages into the `uddp` folder beside `dynamapper`, or choose that folder as the output.

## Sources

The folders the other tabs read and write.

| Field | Meaning |
| --- | --- |
| **Classic Client (CC)**, **Enhanced Client (EC)** | Client installation folders |
| **Kingdom Reborn Client (KR)** | Optional. Without it, the Kingdom Reborn data comes from a file shipped with the converter; the packages are the same |
| **Dynamapper Routing Files** | Optional. A folder with your own conversion tables, such as `EcMobileAnimations.kdl` or `TerrainTranscode.kdl`. Start from a copy of the shipped `shared/cc_ec_convtables`: a job stops when a table it needs is not in your folder. Without a folder, the shipped ones are used |
| **Allow conversion without EcMobileAnimations.kdl** | Packs Enhanced creatures even when that table is missing |
| **Input UDDP Folder** | Where jobs that need `tilemeta.uddp` look for it. **Link to Output** keeps it equal to the output folder |
| **Output UDDP Folder** | Where packages are written |

## Assets

One card for each package, except maps. Set its options, then press **Pack Asset**. The card shows which client file it
reads and its progress; **Stop** ends the job.

The bar at the top holds settings for all cards:

- **Classic patch files**: apply `verdata.mul`, map difs or static difs. Off by default.
- **Upscale profile**: a file with filter chains per kind of image. See
  [Upscale Profiles](../udd-conv-cli/UPSCALE_PROFILES.md).
- **Validate packages after packing**: reads each new package back and checks it.

| Section | Cards |
| --- | --- |
| **Shared Metadata** | Tile Metadata |
| **Hues, Lights and Multis** | Hues, World Lights, Multis |
| **Classic Client** | Classic Art, Classic Texmaps (land), Classic Mobile Animations |
| **Enhanced Client** | Enhanced Art, Enhanced Land, Enhanced Auxiliary Textures, Enhanced Mobile Animations, Enhanced Effects, Enhanced Paperdoll |
| **Gumps** | Classic Gumps, Enhanced Gumps; **Pack Classic + Enhanced** builds both |

Options found on several cards:

| Option | Meaning |
| --- | --- |
| **Output Format** | **Raw+zstd** is lossless; **BC7** and **Supercompressed BC7+zstd** are smaller in video memory. For gumps it is called **Single Gumps**: RGBA8888, which is lossless and the default for Classic, or BC1 (Classic) and BC7 (Enhanced, its default). Classic Texmaps are always lossless |
| **Zstd Level** | Higher is smaller and slower to pack |
| **BC7 Encode**, **BC7 RDO** | Device (Auto, CPU, GPU), and whether to give up some quality for a smaller file |
| Upscale filter | One filter for each kind of picture. The Enhanced Land card enlarges textures of 64 and 128 pixels to 256 unless you choose **No Upscaling**; all other cards start with **No Upscaling**. On the art and land cards, the magnifier opens the **Upscale Preview**, with the original beside the result |
| **Findings Report** | Writes what the packer found to a text file (Enhanced Land, Effects and Paperdoll) |

The two Mobile Animations cards (creatures and characters) have more:

| Option | Meaning |
| --- | --- |
| **Page Coding** | Split + Zstd is the smallest, Split + LZ4 HC the fastest to load |
| **BC7 Lossy** | From Lossless to Moderate: smaller files, less exact colours |
| **BC7 Quality** | Fast is the most careful, UltraFast the quickest |
| **Creature Light** | Enhanced only. **Even painted light**, on by default, evens the hard light painted into the creatures ([what it does](../../docs/dev_wiki/ASSET_PIPELINE.md#the-light-of-enhanced-creatures)). `MobileCreatureLight.kdl` in the routing folder replaces the shipped list of exceptions |
| **Measure Strides** | After packing, measures how far each creature walks in one step cycle, so that its feet do not slide: off, only changed clips, or all |
| **Prescale 2x** | Stores double-size frames. Not recommended: Dynamapper makes them while it runs |

On the Enhanced Gumps card, **Share with gumps_cc** leaves out the pictures the Classic package already has. Pack the
Classic gumps first, and keep both packages together. **Extracted Gumpart Folder** packs gump pictures from a folder, for
example ones you edited, instead of the client's `Interface.uop`.

The [`udd-cli` reference](../udd-conv-cli/README.md#udd-cli-pack) explains the same options in more detail.

## World

Maps, statics and overview pictures (RadarMap), one card for each facet from 0 to 5. **ALL** builds the three together.
**View** opens an overview picture already built; it can show only those in **Supercompressed BC7+zstd**. The RadarMap
needs `tilemeta.uddp` in the input folder.

| Setting | Meaning |
| --- | --- |
| **RadarMap texture compression** | RGBA8, BC7, or BC7 with Zstd |
| **Classic patch files** | `verdata.mul`, map difs, static difs |
| **Map edition** | **Standard**, or **Variant**: the alternative `x` files of facets 0, 1, 2 and 5. A missing `x` file is an error |
| **Validate packages after packing** | As on the Assets tab |

Not sure whether your client uses its dif files? **Client dif usage** reads the client program and tells you. It changes
nothing by itself.

## Tools

- **Inspect & Extract**: select a package, then show its information, unpack it, export its tables as CSV, or export the
  paperdoll decisions as `PaperdollOverrides.kdl`.
- **Validate Packages**: check files or whole folders.
- **Virtual Path Hash**: the hash of an entry path.
- **Compare Packages**: the differences between two packages.

To look at the pictures inside a package, use [uddp-inspector-gui](../uddp-inspector-gui/README.md).

## Logs and settings

The **Logs** panel shows a `[TASK]` heading for each package, its format, and what went wrong if it failed. Turn
**Hide verbose packaging logs** off before a run for more detail. **Export log…** saves everything to a text file.

Settings are saved in `udd_conv_gui_config.toml` beside the program. The environment variable `UDD_CONV_GUI_CONFIG`
names another file.

## What only the command line does

Every job runs the same code as its `udd-cli` command and writes the same default file name. The command line also:

- chains several upscale filters without a profile, and sets atlas page sizes;
- writes textures without any compression (`--raw` alone);
- edits packages and builds the research reports.

<details>
<summary><b>Command by command</b></summary>

`udd-cli pack`:

| Command | Where in the window | Only on the command line |
| --- | --- | --- |
| `pack-tilemeta` | Assets, Tile Metadata | `--use-ec-radarcol`, `--kr-delta` |
| `pack-art` | Assets, Classic Art | `--mul` |
| `pack-texmaps` | Assets, Classic Texmaps | - |
| `pack-mobile-anims`, `pack-ec-mobile-anims` | Assets, the Mobile Animations cards | `--strides-from`. The tables come from the routing folder |
| `pack-ec-textures` | Assets, Enhanced Art and Enhanced Land, two jobs | `--tilemeta-output`, `--tilemeta-use-ec-radarcol`, `--kr-delta`, `--upscale-64-size` to `--upscale-512-size`. The land tables come from the routing folder |
| `pack-ec-tex-aux` | Assets, Enhanced Auxiliary Textures | `--kr-delta`; `--tilemeta` is always the input folder's |
| `pack-gumps`, `pack-ec-gumps` | Assets, Gumps | - |
| `pack-lights`, `pack-multis`, `pack-hues` | Assets | - |
| `pack-ec-effects`, `pack-ec-paperdoll` | Assets | - |
| `pack-map`, `pack-statics`, `pack-map-statics` | World | `--zstd`, `--stored`. `--uop` is `map_preferences` in the settings file |
| `pack-radar` | World, RadarMap | `--output`. `--zstd-level` is `radar_zstd` in the settings file |
| `make-kr-delta` and the report commands | - | all |

`udd-cli tool`:

| Command | Where in the window | Only on the command line |
| --- | --- | --- |
| `info`, `hash-path` | Tools | - |
| `validate` | Tools, and after packing | - |
| `extract`, `export-csv`, `export-kdl`, `diff` | Tools | `--output`, `--kind`, `--tilemeta` |
| `strides` | Assets, **Measure Strides**: measuring after packing | all else. [uddp-inspector-gui](../uddp-inspector-gui/README.md) also measures |
| `replace`, `rebuild`, `import-csv`, `apply-tilemeta-overrides`, `prescale-mobile-anims` | - | all |

</details>
