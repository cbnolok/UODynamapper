# Ultima Online tools

These programs work with the files of Ultima Online. One group opens, edits and converts the original files of the **Classic**, **Enhanced** and **Kingdom Reborn** clients, and needs nothing else of the project. The other builds and checks the **UDDP packages** that the map renderer, Dynamapper, reads.

## Install

Download the archive ending in `-tools` for your platform from the [latest snapshot](https://github.com/cbnolok/UODynamapper/releases/tag/main-latest) and unpack it. The programs are in `UODynamapper-tools/bin/`. To build them yourself, see [Build from source](../docs/DEVELOPER_SETUP.md).

- Keep the folder together. The programs load libraries from `bin/`, and tables, file names and neural network models from `shared/`.
- Do not mix files of two releases.
- On Linux, the programs with a window need the ALSA library (`libasound.so.2`).

Programs ending in `-gui` open a window. The others are for the command line, and `--help` lists their commands.

## Tool index

| Task | Tool | Guide |
| --- | --- | --- |
| Look into client files, and edit them | `uocf-editor-gui` | [Editor](uocf-editor-gui/README.md) |
| Convert, export and edit client files from the command line | `uocf-cli` | [Client-file commands](uocf-cli/README.md) |
| Unpack, change or build a UOP package | `uoppackage-cli` | [UOP packages](uoppackage-cli/README.md) |
| Find the names of the files in UOP packages | `uop-dict-populator-gui` | [Dictionary builder](uop-dict-populator-gui/README.md) |
| Change the map sizes, login server or encryption of a client | `uo-client-patcher-gui` | [Client patcher](uo-client-patcher-gui/README.md) |
| Build the packages for Dynamapper | `udd-conv-gui`, `udd-cli pack` | [Converter](udd-conv-gui/README.md) · [Packing commands](udd-conv-cli/README.md#udd-cli-pack) |
| Look into those packages, or edit them | `uddp-inspector-gui`, `udd-cli tool` | [Inspector](uddp-inspector-gui/README.md) · [Package commands](udd-conv-cli/README.md#udd-cli-tool) |
| Turn a map into a web page | `webmap-export-cli` | [Web map export](webmap-export-cli/README.md) |

## Inspect and edit client assets

**`uocf-editor-gui`** browses art, multis (objects made of many tiles, such as ships), maps, gumps (interface pictures), hues, fonts, sounds, texts and tile data, and can draw a multi with another client's art. Edit tile flags, land materials, multi parts, animated items, colours, glyphs and more, and save copies of the changed files. Export pictures one by one or all at once, without losing colours. [Editor views](uocf-editor-gui/README.md#views) · [Image export formats](uocf-editor-gui/README.md#image-export)

| Classic multi with Kingdom Reborn art | Enhanced tileart editing |
| --- | --- |
| [![Classic ship multi assembled with Kingdom Reborn world art](docs/images/tool-classic-multi-kr-art.webp)](uocf-editor-gui/README.md) | [![Editable Enhanced ankh tile record with texture bounds and offsets](docs/images/tool-tileart-editing.webp)](uocf-editor-gui/README.md#views) |

**Creature animations.** Play them at the client's own timing, and edit the speed, the frame counts and the skipped frames. Compare a rider with a mount, check a whole client for errors, export and replace frames, and preview upscaling. [Animation sequence guide](uocf-editor-gui/README.md#animation-sequences) · [Sprite upscaling examples](../docs/SHOWCASE.md#sprite-upscaling)

**Enhanced and Kingdom Reborn effects.** Browse and edit particle effects with their scripts, 3D scenes and textures. Play a preview, and export it as pictures or as a glTF model. [Effects guide](uocf-editor-gui/README.md#effects)

<details>
<summary>Client archives, multi parts, palettes, and strings</summary>

| Explore a UOP archive | Enhanced multi with Classic sprites |
| --- | --- |
| Browse the archive tree and preview a world art sprite. | Inspect a ship's component parts with Classic art selected. |
| [![UOP package explorer with the entry tree and a world art sprite](docs/images/tool-uop-explorer.webp)](docs/images/tool-uop-explorer.webp) | [![Enhanced multi collection assembled with Classic ship sprites](docs/images/tool-enhanced-multi-classic-art.webp)](docs/images/tool-enhanced-multi-classic-art.webp) |

| Classic hue palettes | Enhanced localized strings |
| --- | --- |
| Inspect a hue ramp and see how it applies to a sprite. | Look up localized entries by ID or text. |
| [![Classic hue list, color ramp, and dyed sprite preview](docs/images/tool-classic-hues.webp)](docs/images/tool-classic-hues.webp) | [![Enhanced localized string entries and detail pane](docs/images/tool-enhanced-strings.webp)](docs/images/tool-enhanced-strings.webp) |

</details>

<details>
<summary>Creature frames, animation timing, upscaling, and effects</summary>

| Classic UOP creature animation | Enhanced Animation Sequence |
| --- | --- |
| Browse creature bodies, actions, and directions with a frame preview. | Inspect client action aliases and frame timing alongside the sprite. |
| [![Dragon frame with its body and action tree in the UOP animation viewer](docs/images/tool-uop-animation.webp)](docs/images/tool-uop-animation.webp) | [![Enhanced creature sprite and frame grid above its sequence action table](docs/images/tool-animation-sequences.webp)](docs/images/tool-animation-sequences.webp) |

| Animation upscaling | Particle effects |
| --- | --- |
| Compare a Classic creature frame at native and upscaled resolution. | Play an Enhanced fireworks effect and inspect its particle parts and diagnostics. |
| [![Classic sprite frame upscaling in UOCF Editor](../docs/images/showcase/anim-upscale-editor.webp)](../docs/images/showcase/anim-upscale-editor.webp) | [![Enhanced fireworks definition, particle simulation and validation diagnostics](docs/images/tool-effect-preview.webp)](docs/images/tool-effect-preview.webp) |

</details>

**`uocf-cli`** does the same kind of work from the command line and in scripts. It covers maps, treasure maps, art and textures, hues, animations and their timing, animated items, sounds and music, texts, house pieces, package entries, and the client's executable and login server. It can also search a map, for example for every place that holds a given item. [Client-file commands](uocf-cli/README.md) · [Library guide](../lib/uocf/README.md)

If you know UOFiddler, MulPatcher, LegacyMULConverter-N, UOETE, UOEMC, huesmul2uop or UOPTool, you will find much of their work here.

## Build, inspect, and edit UDDP packages

**Quick Convert** is the converter's opening page. Build packages from your configured Classic or Enhanced clients with BC7 or BC1 textures, lossless Classic land and gumps, Zstd or adaptive LZ4, and no upscaling or filters. [Quick Convert guide](udd-conv-gui/README.md#quick-convert)

- **Build runtime packages** with `udd-conv-gui` or `udd-cli pack`. Convert maps and statics, texture atlases, creature animations, user interface assets, and metadata. Choose compression and upscaling for supported assets. Enhanced packages can include Kingdom Reborn terrain and material sections. [Converter guide](udd-conv-gui/README.md) · [Asset pipeline](../docs/dev_wiki/ASSET_PIPELINE.md)
- **Inspect converted data** with `uddp-inspector-gui`. Browse raw entries and virtual texture or material slots, inspect atlas pages and gumps, and preview packaged creature animations and effects. Export images as BMP, PNG, or WebP, or extract the bytes as stored in the package. [Inspector guide and screenshots](uddp-inspector-gui/README.md)
- **Edit or check a package** with `udd-cli tool`. Extract or replace an entry, round-trip supported metadata as CSV, compare packages, and validate rebuilt files. The stride tools measure how much ground a creature covers in one step cycle, so that its feet do not slide, and export, import or check those values. [Package commands](udd-conv-cli/README.md#udd-cli-tool)

<details>
<summary>Packaged textures, gumps, animations, and effects</summary>

| Classic terrain texture | Enhanced texture entries |
| --- | --- |
| Look up a Classic terrain tile by ID and see its atlas page and pixel rectangle. | Browse Enhanced texture entries and preview the selected texture. |
| [![A Classic grass tile preview with its atlas location and size](docs/images/tool-uddp-classic-atlas.webp)](docs/images/tool-uddp-classic-atlas.webp) | [![UDDP Inspector showing Enhanced texture entries and a selected texture preview](docs/images/tool-uddp-texture-inspector.webp)](docs/images/tool-uddp-texture-inspector.webp) |

| Classic creature animation | Classic gumps |
| --- | --- |
| Play a packaged creature clip and inspect its frame and atlas metadata. | Select a gump by ID in Virtual mode to preview it and see how it is stored. |
| [![Classic creature animation with atlas storage and playback details](docs/images/tool-uddp-animation-inspector.webp)](docs/images/tool-uddp-animation-inspector.webp) | [![Classic gump 10 and its package storage details in the UDDP Inspector](docs/images/tool-uddp-classic-gumps.webp)](docs/images/tool-uddp-classic-gumps.webp) |

Preview an Enhanced fire texture at a selected mip level and see which particle effects use it. The other tabs list definitions, sequence frames, and particle systems.

[![Enhanced effects texture list with a selected fire texture and its mip controls](docs/images/tool-uddp-effects.webp)](docs/images/tool-uddp-effects.webp)

</details>

## Web map export

`webmap-export-cli` draws a map, or a part of it, through Dynamapper and makes a web page of it that zooms and pans. [Usage, output and limits](webmap-export-cli/README.md)

## Developer tools

These programs are for work on the project, are built from source only, and are not in the release archives.

| Tool | Use |
| --- | --- |
| [`uocf-devtools-cli`](uocf-devtools-cli/README.md) | Research on the original client files |
| [`udd-devtools-cli`](udd-devtools-cli/README.md) | Comparisons and diagnostics of converted packages |
| `uot-shader-probe` | Compiles one of the renderer's shaders without the program, to read the graphics driver's report on it |
