# uocf

`uocf` (Ultima Online Client Files) reads and writes the files of the Classic, Enhanced and Kingdom Reborn clients: UOP packages, maps and statics, art, animations, tile data, hues, sounds, texts and more. It also converts a facet from one client to another and patches client executables. It works on client files only and knows nothing of the `.uddp` packages.

- **You want a program:** see the [tools guide](../../tools/README.md), the [editor](../../tools/uocf-editor-gui/README.md) or [`uocf-cli`](../../tools/uocf-cli/README.md).
- **You want to use the library:** read the module table below, then `cargo doc -p uocf --no-deps`.
- **You want a file format:** the module documentation describes each one. The larger notes are listed [at the end](#format-notes).

Most formats can be written back, but not all: look for a `write`, `encode` or `_edit` function or module beside the reader.

## Modules

| Module | What it does |
|---|---|
| `uop_container` | Reads and writes `.uop` packages: tables, path hashes, compression, the hash dictionary, searches for unknown names |
| `classic` | The Classic files, `.mul` and `.idx` as well as `*LegacyMUL.uop`, and conversion between the two |
| `enhanced` | The Enhanced files, and the Kingdom Reborn ones that share their format |
| `kr` | What only Kingdom Reborn has: its facet squares, `StaticChunk.uop`, the Classic to KR land table |
| `animation_sequence` | `AnimationSequence.uop`: timing, aliases and movement actions, with edits and a scan of a whole client |
| `audio` | Identifies, decodes, checks and converts sounds and music of all three clients |
| `client` | Client executables: version, facet sizes, login server and encryption, and patched copies |
| `facet_convert` | One facet between Classic, Enhanced and Kingdom Reborn, with the checks for the target client. `uocf-cli facet convert` and the Maps tab of the editor call it. |
| `map_edition` | The two editions of a facet's map: the standard files and the `x` files |
| `image_export` | Writes BMP, PNG and WebP without losing colours, and reads edited images back |
| `world_z` | The z range of the world: client files hold 8 bits, Dynamapper's packages 10 |
| `ec_material_axes` | Which package and family an Enhanced texture path belongs to |
| `utils` | Bundled files, safe replacement of output files, small helpers |

`classic` and `enhanced` are split by subject:

| Folder | `classic` | `enhanced` |
|---|---|---|
| `animation/` | Mobile frames, animated items, body definitions | Frames, `AnimationDefinition.uop`, bodies, paperdoll |
| `audio/`, `sound/` | Sounds, music, their tables | Sound packages and the KR sound table |
| `graphics/` | Art, land textures, lights, hues | Textures, DDS and TGA writers, hues |
| `maps/` | Maps, statics, DIF patches, radar and world map images | Facet sectors and packages, radar, waypoints |
| `multis/`, `structures/` | Multis | Multis and custom housing |
| `tables/`, `metadata/`, `strings/` | Texts, skills, professions, `.def` files | `tileart.uop`, `GameData.uop`, texts, the string dictionary |
| `ui/` | Gumps, fonts, help, paperdoll rules | |
| `land/` | | `TerrainDefinition.uop` and the land routing |
| `effects/` | | Effect definitions, Chaos scripts, effect textures |
| `formats/`, `packages/` | Shared layouts, `.vd` files, verdata patches, MUL and UOP conversion | Edits and checks of single package entries |

`classic::tiledata` stands on its own. Shorter paths such as `uocf::classic::map` also work.

## Names in UOP packages

A UOP package stores the hash of each file name, not the name. There are two ways back:

- **The name follows a pattern.** Animation frames are `build/animationframe/{body:06}/{action:02}.bin` (`build/animationlegacyframe/...` in the Classic Client). The readers hash the name of the body and action they want.
- **The dictionary knows it.** `assets/Dictionary.dic` maps hashes to names, for every tool. Find it with `utils::bundled_files::HASH_DICTIONARY`, never by a path of your own: release packages carry it in `shared/`.

The dictionary has nothing to do with the client's own `string_dictionary.uop`, which is a table of texts.

## Features

| Feature | Adds |
|---|---|
| `tile_mappings_builder` | The table of an older KR converter, where the [unverified land routes](src/kr/facet/KR_FACET_MAPPINGS.md) come from |
| `profiling` | Nothing in this crate; Dynamapper's own `profiling` feature sets it |

## Notes

- Messages go through the `log` facade. The program supplies the backend: `uot-logging` in the tools, its own console logger in Dynamapper.
- Functions return `color-eyre` reports, and a few have their own error type.
- The tests in `tests/real_files` need real client files and are ignored by default. Each says in its `#[ignore]` text which variables to set.

## Format notes

- [Enhanced and Kingdom Reborn files](src/enhanced/ENHANCED_CLIENT_FILES.md)
- [Kingdom Reborn land mapping](src/kr/facet/KR_FACET_MAPPINGS.md) and its [bundled data](assets/kr/README.md)
- [Login server settings](../../tools/uo-client-patcher-gui/docs/LOGIN_SERVER.md), [encryption and KR login](../../tools/uo-client-patcher-gui/docs/ENCRYPTION.md)
- Which files are covered: [Classic](../../docs/agent_notes/cc_file_coverage.md), [Enhanced and KR](../../docs/agent_notes/ec_uop_coverage.md)
