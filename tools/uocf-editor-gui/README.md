# uocf-editor-gui

`uocf-editor-gui` is a graphical inspector and editor for Ultima Online source formats.
It reads directly from Classic Client and Enhanced Client installation files
without requiring prior conversion, and is the primary tool for exploring raw
UO asset data during development and research.

## Views

| View | Content |
| ---- | ------- |
| Convert | Whole-file Classic MUL ↔ UOP conversion for art, gumps, sound, multis and each map edition. Run one row or all ready rows. |
| UOP Explorer | Browse any `.uop` package with optional `.dic` dictionary resolution. |
| CC Art | Classic Client art tiles (`art.mul` / `artidx.mul`). |
| CC Tiledata | Classic Client `tiledata.mul` land and item tile metadata. |
| Tile Metadata | Combined CC tiledata and EC tileart metadata (switchable source): the table on top and the record below, in groups of editable fields and flag checkboxes, with `Edit` to change them. Saves a copy of `tiledata.mul` or `tileart.uop`. A tileart record's fields include its appearance filters, texture blocks and effects (as KDL text), and it ends with its textures and their bounding boxes, which follow the image windows. |
| Animations | Mobile animations from CC `anim*.mul`, CC or EC `AnimationFrame*.uop`; per action, Export frames (PNGs plus KDL) and Replace frames (into copies of the files). The Sequence panel shows and edits the body's `AnimationSequence.uop` entry (see [Animation sequences](#animation-sequences)). |
| Animated items | One tab with a switch: `AnimationDefinition.uop` (Enhanced Client, Kingdom Reborn) and `animdata.mul` (Classic), with the frames played in the chosen art source and hue. `Edit` changes an `animdata.mul` record and saves a copy. |
| Gumps | CC or EC gump art (switchable source), and the Enhanced Client's own interface images: the DDS and TGA files of `Interface.uop` outside `gumpart`, by folder, with export and replace. |
| Multis | Multi-tile structures from CC or EC sources. `Edit` on the `multi.mul` view changes, adds or deletes parts, adds a multi, and saves a copy of `multi.mul` and its index. |
| Housing | Edit the customization catalog from `MultiCollection.uop` or `housing.bin`, or exchange it as full KDL or as Classic text tables with `housing-extra.kdl`. |
| Hues | CC `hues.mul` or EC `hues.uop` hue tables (switchable source). `Edit` changes a hue's colours and name (`hues.mul` also its table start and end) and saves a copy; a saved `Hues.uop` changes only the edited hues, by the chosen ramp (interpolated or flat). `Convert` writes the file on the tab in the other format. |
| Clilocs | Classic Client `Cliloc.*` and Enhanced Client `LocalizedStrings.uop` localized string tables. |
| Terrain Definition | EC `TerrainDefinition.uop` material entries and texture references. `Edit TerrainDefinition.uop` opens the same editor as the UOP Explorer: every definition, saved to a copy of the package. |
| String Dictionary | EC `string_dictionary.uop` string table. `Edit` changes a string or adds one (other files name a string by its index, so none can be removed); it saves a copy of the package. |
| Audio | Classic Client `sound.mul` / `soundidx.mul` or `soundLegacyMUL.uop` audio entries, Enhanced Client `Audio.uop`, Classic music (`Music/Digital/Config.txt`, its MP3 files, and any MIDI files of the `Music` folder). A Classic slot can be replaced, renamed or added, and an `Audio.uop` entry replaced or added, each into a copy of the loaded files. |
| Fonts | Classic `fonts.mul` and `unifont*.mul` glyphs. `Edit` draws a glyph pixel by pixel, sets its size and fields, imports or exports it as an image, adds or removes a Unicode glyph, and saves a copy of each changed file. |
| Def files | The Classic remap `.def` files, `bodyconv.def`, `Equipconv.def`, `Sound.def`, `Music.def`, `speech.mul`, `skills.mul` and `skillgrp.mul` as tables. `Edit` changes, adds or removes a row and saves a copy of each changed file; lines not edited keep their bytes. |
| Multimap | The loaded `Multimap.rle`, and multimaps generated from a DDS, a KTX2 or a client's radar. `Edit` replaces the loaded image with a BMP or PNG and saves a copy; `Save RLE...` and `Export` save the selected image. |
| Maps | A Classic facet drawn in radar colours, with the land and statics of a tile. `Convert and save a facet` writes a whole facet from a Classic folder or a facet package to Classic MUL, Classic UOP, an Enhanced Client facet or a Kingdom Reborn facet, at the size of a target client's table or a size you give, with the world map image and the radar image where they apply, into a folder other than the source's and the target client's. There is no tile painter. |

Most views support switching between Classic Client and Enhanced Client sources
where both exist.

`File > Search Paths` names three client folders: Classic (`MUL` and `CC UOP`),
Kingdom Reborn (`KR UOP`) and Enhanced Client (`EC UOP`). An Enhanced Client
folder that holds a Kingdom Reborn client (`UOKR.exe`) is read as `KR UOP` while
no Kingdom Reborn folder is set. The tabs show one of the two Enhanced-format
clients at a time, since their files name entries of each other; choosing the
other one's button reloads every tab from its folder (unsaved edits hold it
back). Multimap reads each client's `facetNN.dds` from its own folder.

## Convert Classic files

Open **Convert**, choose a source and output folder, and select **UOP to MUL** or
**MUL to UOP**. **Convert All** processes every ready row in that direction. Use
**Convert** on a row to process just that asset and its companion files. Standard
and `x` maps are separate rows. Incomplete MUL pairs show the missing filename.
The multis row extracts `housing.bin` when present and uses it beside the MUL
pair when packing.

When packing, an optional original UOP folder preserves map layouts, historical
gump path aliases, and multi metadata. The **Multi MUL layout** control overrides
auto-detection for multis. The panel asks before replacing existing outputs and
shows the result of each job. It uses the same conversion code as `uocf-cli mul-convert`.

## Image export

Every tab that shows a sprite or a texture (Art, with the texmap of a land
tile, Gumps and the interface images, Animations, Fonts, Multimap, the image
entries of the UOP Explorer, the texture files of Effects, the Classic image
import window) has the same `Export` menu: a format (BMP, PNG or WebP) and
`Save image as ...`. The formats keep the stored pixels:

| Image | BMP | PNG | WebP |
| ----- | --- | --- | ---- |
| Classic art, gumps, texmaps (16-bit colours) | 16-bit X1R5G5B5, the stored words bit for bit | RGBA; each 5-bit channel widened as `(c << 3) \| (c >> 2)`, colour 0 transparent in art and gumps (a land tile: only outside the diamond), opaque black in a texmap | lossless, the PNG's pixels |
| Classic animation frames (a 256-colour palette) | 8-bit with the palette | 8-bit paletted, index 0 transparent | lossless RGBA (the encoder has no palette mode) |
| Enhanced and decoded textures | 32-bit with alpha | lossless RGBA | lossless RGBA |

An exported Classic art or gump file imports back through `Import` to the same
record. The image is saved as stored; `As shown (hued)` applies the hue the view draws with (art statics,
Enhanced art, animation frames), and is greyed where the view draws no hue.

The bulk exports write every image into a folder you pick, on a worker thread
with a progress bar and `Cancel`: `Export all shown` on the Art and Gumps lists,
the UOP Explorer's entries and the Effects files (their images and textures,
decoded), the texmaps of the land tiles the Art list shows, and `Export action`
and `Export body` on Animations. Files are named by id, such as `land_0x0003`
(a land tile, by its land id), `item_0x0E75` (an item, by its item id),
`gump_0x0064`, `texmap_0x0003` (by texture id) and `anim_400_a0_d3_f01` (body,
action, direction, frame), or by path with separators and dots as `_`
(`build_worldart_00001234_dds`, `fizzle_tga`), and a file of the same name in
the folder is replaced.

## Binary

```
uocf-editor-gui
```

## Asset metadata

### EC/KR animation frame mapping

EC and KR animation data lives in `AnimationFrame*.uop` packages (six files each, numbered 1–6).
The UOP index stores hashed filenames; the path format is:

```
build/animationframe/{body_id:06}/{action_id:02}.bin   (EC/KR)
build/animationlegacyframe/{body_id:06}/{action_id:02}.bin   (CC inside AnimationFrame*.uop)
```

Because both `body_id` and `action_id` are encoded in the virtual path, both values are recovered by hash enumeration: `uocf::enhanced::animationframe::AnimationFrame::animationframe_hash(body_id, action_id)` is computed for all `body_id` in `0..2048` and `action_id` in `0..100` and matched against hashes present in each package. This is the same approach used for the Classic Client (`uocf::classic::animationframe_cc::AnimationFrameCc::animationframe_hash`). No external XML or dictionary file is required.

### Animation sequences

The Sequence panel below the Animations frames shows the shown body's `AnimationSequence.uop`
entry. The entry comes from the selected source's folder: the Classic folder for MUL and CC UOP,
the Enhanced or KR folder for the others. It is read in that folder's format (Enhanced layout, or
Kingdom Reborn next to `UOKR.exe`). The panel has four tabs:

- **Actions**: one row per action, with:
  - frame count, and the frames per direction its frame file stores;
  - fps, and cycle seconds (shown frames / fps; skipped frames take no time);
  - alias, and the action it plays;
  - skipped frames, frame effects and offsets (in tooltips).

  Rows are highlighted when:
  - the stored frames differ from the frame count (yellow);
  - an alias points at another alias or at a missing action (orange): the client plays the lowest
    plain action instead;
  - a plain action has no frame file (red).

  Clicking a row selects that action. The editor beside the table changes the fps, the frame count
  (with a warning: the frame file's numbering depends on it), the alias and the skipped frames.
- **Groups**: war 0, peace 1, mounted 2, flying 3, 4, 5 and seated 6, each with:
  - stand, walk and run actions (editable) and their alternates;
  - default action, parent chain and transitions;
  - typed actions (collapsible).
- **Rider / mount**: the shown body as a rider (group 2) beside a mount body (the brown horse 200
  at first). The mount uses group 2 when its sequence has one, else group 1. For each movement it
  shows actions, frames, fps and cycle, and flags cycles that differ.
- **Client scan**: the same whole-client check as `uocf-cli sequence scan`, run in the background
  on the source's folder. It writes a markdown report and a TSV beside it (outside the client
  folder) and shows the summary.

For UOP sources with the entry loaded, the player plays at the requested action's sequence timing:
the resolved action's fps, passing over skipped frames. MUL sources keep the fixed preview rate.

Edits are kept per entry until reverted. `Save edited entries...` writes one copy of the source
package with all its edited entries, in the source's format, through the same code as
`uocf-cli sequence set`. The source package is refused as the target. Edited entries not yet saved
hold a tab switch, a reload or closing the app behind the "Unsaved changes" question, like the
other editors; its Save asks for one copy per package with edits.

### Reference XML files

The `assets/` directory ships XML files originally derived from EC Super Viewer:

| File | Content |
| ---- | ------- |
| `AnimationsCollection - EC.xml` | Per-body action/layer/sex metadata for the Enhanced Client. |
| `AnimationsCollection - KR.xml` | Same for Kingdom Reborn. |
| `AnimationsCollection.xml` | Original base version, kept as reference. |

These files are **not** used by any runtime code. They document creature type, layer, and MaleOnly/FemaleOnly constraints that are not stored in the UOP binaries and may be useful for future display features. They must be distributed alongside the binary in the end-user artifact.

### MultiCollection

Multi-tile structure data (`MultiCollection.uop`) is decoded directly from its binary format by `uocf::enhanced::multis::MultiCollection`. No XML metadata is required.

## Notes

- Configure client paths in the application settings panel.
- Upscale preview is available for art tiles using the uot-image-postprocess
  upscaling algorithms, including color-only vibrance, saturation, selective
  hue boosts, and local-contrast clarity passes.
- Audio playback is supported in the Audio view. MIDI files are listed with what they declare, and are not played.
- See [lib/uocf](../../lib/uocf/README.md) for the underlying parser library.

## Screenshots

### Main View: UOP Explorer
![UOP Explorer](docs/images/uocf_editor_uop_explore.png)

<details>
<summary><b>Click to expand individual view screenshots</b></summary>

#### Client Art & Tiledata
| Classic Client Tiledata | Enhanced Client Tile Art | Kingdom Reborn Art |
| ---------------------- | ------------------------ | ------------------ |
| ![CC Tiledata](docs/images/uocf_editor_tiledata_cc.png) | ![EC Tile Art](docs/images/uocf_editor_tileart_ec.png) | ![KR Art](docs/images/uocf_editor_art_kr.png) |

#### Localized Strings & Dictionaries
| Classic Client Clilocs | Enhanced Client Localized Strings | Enhanced Client String Dictionary |
| ---------------------- | --------------------------------- | --------------------------------- |
| ![CC Clilocs](docs/images/uocf_editor_clilocs_cc.png) | ![EC Localized Strings](docs/images/uocf_editor_localizedstrings_ec.png) | ![EC String Dictionary](docs/images/uocf_editor_string_dict_ec.png) |

#### Hues & Palettes
![CC Hues](docs/images/uocf_editor_hues_cc.png)

#### Animations & Multi-Tile Structures
| Classic Client UOP Animations | Classic animation frame upscaling |
| ----------------------------- | ------------------------------- |
| ![CC UOP Animations](docs/images/uocf_editor_uop_anim_cc.png) | ![UOCF Editor comparing a Classic dragon frame and its 2× upscale](../../docs/images/showcase/anim-upscale-editor.webp) |

| Classic Client Multi (KR Art) | Enhanced Client Multi (CC Sprites) |
| ----------------------------- | ---------------------------------- |
| ![CC Multi w/ KR Art](docs/images/uocf_editor_multi_cc_w_kr_art.png) | ![EC Multi w/ CC Sprites](docs/images/uocf_editor_multicollection_ec_w_cc_sprites.png) |

</details>

