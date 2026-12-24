# UODynamapper and UOClientFiles Tools

UODynamapper draws the world of Ultima Online: every map, live, with day and night, creatures, caves and buildings you can look into. It is written in Rust with Bevy, and has four render styles: **Classic**, **Enhanced**, **KR-like** (after the Kingdom Reborn client) and **UOD-Painterly**, its own.

It reads **UDDP packages**, which the included converter makes from your Classic and Enhanced clients. The other tools open, edit and convert the original client files, and work without the renderer.

![KR-like rendering of Britain at night, with lamplight across the square](docs/images/showcase/kr-like-britain-night.webp)

*Britain at night in KR-like style, with Enhanced art and Kingdom Reborn terrain.* [More night scenes](docs/SHOWCASE.md#local-lighting-after-dark)

## Quick start

1. Download the app and tools archives for your platform from the [latest snapshot](https://github.com/cbnolok/UODynamapper/releases/tag/main-latest) and unpack them: `.7z` on Windows, `.tar.xz` on Linux and macOS. Keep `assets/` beside `dynamapper`.
2. Open `udd-conv-gui` from the tools. On **Quick Convert**, choose your client folders and set the output to `uddp/` in the app folder.
   - With the Classic Client only: run **Create metadata**, then **Convert Classic textures**.
   - With the Classic and Enhanced clients: run **Create everything**. It includes the Kingdom Reborn terrain.
3. Start `dynamapper` from its folder. Move with **WASD** and zoom with the mouse wheel. Press **F2** to choose the art and land you converted, and **F3** to choose a style.

Something wrong? See [troubleshooting](docs/USER_TROUBLESHOOTING.md). For features newer than the downloads, [build from source](docs/DEVELOPER_SETUP.md).

## Four render styles

Britain's square in the same afternoon light and from the same camera position.

| Classic | Enhanced |
| --- | --- |
| ![Britain square in Classic style](docs/images/showcase/britain-classic.webp) | ![Britain square in Enhanced style](docs/images/showcase/britain-enhanced.webp) |
| Classic art and terrain | Enhanced art and terrain |

| KR-like | UOD-Painterly |
| --- | --- |
| ![Britain square in KR-like style](docs/images/showcase/britain-kr-like.webp) | ![Britain square in UOD-Painterly style](docs/images/showcase/britain-uod-painterly.webp) |
| Enhanced art, Kingdom Reborn terrain | Enhanced art and terrain |

**Art and terrain mix freely.** Here Classic buildings and trees stand on Kingdom Reborn ground. [Compare the combinations](docs/SHOWCASE.md#mixing-classic-art-with-enhanced-and-kr-terrain)

[![Britain square with Classic art over Kingdom Reborn terrain](docs/images/showcase/britain-classic-art-kr-land.webp)](docs/SHOWCASE.md#mixing-classic-art-with-enhanced-and-kr-terrain)

## Smooth creatures

**New poses between the original frames.** A neural network (RIFE) draws one or three new frames in each gap, on your GPU while you play. [More frame comparisons](docs/SHOWCASE.md#rife-frame-interpolation)

[![Enhanced daemon walking in four panels labeled Original frames, Crossfade, RIFE ×2, and RIFE ×4](docs/images/showcase/anim-rife-daemon-loop.webp)](docs/SHOWCASE.md#rife-frame-interpolation)

**Feet that stay on the ground.** Walks and runs play at the pace of the distance covered, for riders and their mounts too. [See the human and wyrm walks](docs/SHOWCASE.md#animation-timing-and-measured-strides)

[![Enhanced human riding a horse with client timing on the left and ground-matched strides on the right](docs/images/showcase/anim-stride-horse-loop.webp)](docs/SHOWCASE.md#animation-timing-and-measured-strides)

**Sharper sprites.** Upscale creatures while you zoom in, or compare filters in the editor and pack the result. [Upscaling comparisons](docs/SHOWCASE.md#sprite-upscaling)

[![UOCF Editor comparing a Classic animation frame with its upscaled preview](docs/images/showcase/anim-upscale-editor.webp)](docs/SHOWCASE.md#sprite-upscaling)

## Explore the world

| [Cave entrances](docs/SHOWCASE.md#cave-entrances) | [Floor and room views](docs/SHOWCASE.md#floor-and-room-views) |
| --- | --- |
| ![Moss-covered cave entrance north of Britain](docs/images/showcase/world-cave-outside.webp) | ![An exposed room with neighboring roofs still visible](docs/images/showcase/world-floor-building.webp) |

| [Zoom range](docs/SHOWCASE.md#zoom-range) | [Paperdolls](docs/SHOWCASE.md#paperdolls) | [Live settings](docs/SHOWCASE.md#live-settings) |
| --- | --- | --- |
| ![Britain at the wide end of the camera zoom range](docs/images/showcase/world-zoom-wide.webp) | ![Two Enhanced paperdoll rendering modes](docs/images/showcase/ui-paperdolls.webp) | ![Shading Controls over Britain at night](docs/images/showcase/ui-settings.webp) |

Also in the program:

- **Walk or teleport:** go on foot or on horseback, up stairs and over bridges, or [jump to any place](docs/USER_GUIDE.md#move-around).
- **Cameras:** the game's flat view or perspective, following the player or [free](docs/USER_GUIDE.md#cameras).
- **Day, night and light level:** lamps, fires and windows light their surroundings, and roofs and walls can hold the light back. [World Scene](docs/USER_GUIDE.md#world-scene-f4)
- **Seasons:** spring to winter, desolation, or [a profile of your own](docs/USER_GUIDE.md#seasons).
- **Scene files:** place items, houses, boats, creatures and lights from a text file, and see each save at once. [Scene files](docs/scene_files.md)
- **Tile inspector:** press **I** to read the land, the items and the object [under the cursor](docs/USER_GUIDE.md#overlays-and-the-tile-inspector).
- **Script control:** on Linux and macOS, drive the program and take captures [from a script](scripts/dev-helpers/renderer/README.md).

## Tools

- **Convert:** `udd-conv-gui` and `udd-cli` build the packages, with compression and upscaling to choose. [Converter guide](tools/udd-conv-gui/README.md)
- **Look into and edit client files:** `uocf-editor-gui` and `uocf-cli` open Classic, Enhanced and Kingdom Reborn files: maps, multis, art, animations, sounds, gumps, hues and more. [Editor guide](tools/uocf-editor-gui/README.md)
- **Export a web map:** `webmap-export-cli` turns a region into a zoomable web page. [Web map export](tools/webmap-export-cli/README.md)

[All tools, with screenshots](tools/README.md)

## Documentation

**Use:** [User guide](docs/USER_GUIDE.md) · [Keybindings](docs/keybindings.md) · [Scene files](docs/scene_files.md) · [Troubleshooting](docs/USER_TROUBLESHOOTING.md) · [Showcase](docs/SHOWCASE.md)

**Develop:** [Build from source](docs/DEVELOPER_SETUP.md) · [Workspace components](docs/dev_wiki/WORKSPACE_COMPONENTS.md) · [Asset pipeline](docs/dev_wiki/ASSET_PIPELINE.md) · [UDDP formats](docs/dev_wiki/UDDP_FORMATS.md) · [UOCF library](lib/uocf/README.md)

[Every page](docs/README.md) · [Roadmap](docs/TODO.md)

## License and credits

Released under the [Apache license](LICENSE). See [credits and references](CREDITS.md) for the sources of file formats and algorithms. Ultima Online's own files are not included: you need your own client.

The Windows packages of releases include Microsoft's DirectX Shader Compiler (`dxcompiler.dll`), which is not under the Apache license: its terms, and the notices of its parts, are in `docs/dxc/`. Without it DirectX 12 is off and the app and the tools use Vulkan.
