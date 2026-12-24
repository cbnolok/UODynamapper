# uocf-editor-gui

`uocf-editor-gui` opens the original client files of Ultima Online in a window: you look at them, export them, and edit
many of them. It reads three client families: Classic, Enhanced Client and Kingdom Reborn. Nothing has to be converted
first.

[`uocf-cli`](../uocf-cli/README.md) does much of the same from the command line.

## First steps

1. Start `uocf-editor-gui`.
2. Open `File > Search Paths...` and set the folders of the clients you have: `CC Path` (Classic), `KR Path` and
   `EC Path`. `Dictionary (.dic)` is the list of known file names inside packages; a bundled one is used by default.
3. Choose a tab. The buttons `MUL`, `CC UOP`, `KR UOP` and `EC UOP` choose the source on the tabs that have more than
   one. A grey button says in its tooltip what is missing.

To look at a single package without setting folders, use `File > Open UOP...`.

Useful everywhere:

- `Go to` takes a decimal id or a hexadecimal one, such as `0x0E75`.
- `Shift` + wheel or `Ctrl` + wheel zooms an image, and the plain wheel scrolls.
- The Enhanced Client and Kingdom Reborn are open one at a time. Changing between them reloads the tabs.

**Edits never change the opened files.** Every save writes a copy that you name. `Save active file changes`, at the
bottom, saves the edits of the tab you are on. The editor asks before it drops edits that are not saved. The official
patcher downloads edited package entries again and deletes added ones, so use the copies in a client folder that the
patcher never runs on.

## Views

Some tabs appear only when the files they need are loaded.

| Tab | What you see | What you can change |
|---|---|---|
| Home | The log of what was loaded and what failed, with a button to export it | |
| Convert | Whole Classic files between MUL and UOP: see [Convert Classic files](#convert-classic-files) | |
| UOP Explorer | The packages that have no tab of their own, their entries, and a view of the selected entry. `File > Open UOP...` shows any package here | Extract or replace any entry, and edit text entries in place; Lua and XML are checked as you type. `LegacyTerrain.uop` and the Enhanced Client's `waypoint.uop` have their own editors |
| Art | Land and item pictures of any source, with the texture of a land tile. `Hue Options` recolours them | Import an image into the Classic files |
| Multis | Objects made of many tiles, such as houses and ships. They can be drawn with another client's art | The parts of `multi.mul` and `MultiCollection.uop`. Add a multi, and in `MultiCollection.uop` also delete one |
| Housing | The pieces a player can choose when customizing a house | The pieces, with validation and a preview. Exchange them as KDL or as the Classic text tables |
| Animated items | Fires, fountains and the like, playing | `AnimationDefinition.uop` and `animdata.mul` |
| Effects | Particle effects, playing: see [Effects](#effects) | Effects, particle scripts and 3D scenes |
| Multimap | The world map of treasure maps (`Multimap.rle`), and new ones drawn from the map of any client | Replace the image, or generate one |
| Hues | The colour tables that recolour items and creatures | Colours and names. `Convert` writes the other format |
| CliLocs | The numbered texts of the game | The texts of `LocalizedStrings.uop`, here or as KDL files. Classic `Cliloc` files are only shown: edit them with [`uocf-cli strings`](../uocf-cli/README.md#texts) |
| Tile Metadata | The name, flags and properties of each tile, from `tiledata.mul` or `tileart.uop` | Every field and flag. A tileart record also has its filters, textures and effects |
| Gumps | Pictures of the user interface, and the [paperdoll](#paperdoll) | Import an image into the Classic files. Replace the Enhanced Client's own interface images |
| Animations | Creatures and equipment, playing: see [Animations](#animations) | Frames and timing |
| Terrain Def | The land materials of `TerrainDefinition.uop` | Every definition |
| String Dict | `string_dictionary.uop`, the names other files refer to by number | Change or add a string. None can be removed, because the numbers would shift |
| Audio | Sounds and music, with playback. MIDI files are listed but not played | Replace, rename or add sounds; add music; edit the Classic music list (`Config.txt`) |
| Maps | A Classic map in radar colours, with the land and statics of the tile you click | Convert and save a whole map: see [Maps](#maps) |
| Fonts | The glyphs of `fonts.mul` and `unifont*.mul` | Draw a glyph pixel by pixel, import one, or add and remove Unicode glyphs |
| Def files | The Classic `.def` tables, skills and speech files | Change, add or remove rows |

## Effects

Effects are the particles, sounds and 3D scenes that the Enhanced Client and Kingdom Reborn play, for example for a
spell or on an item. The tab reads two packages: `EffectDefinitionCollection.uop` says what an effect plays, and
`EffectTexture.uop` holds its scripts, scenes and textures. `Guide` opens a help window that explains each kind of
effect and field.

**Choose an effect** on the left:

- `Collection` lists the effects that a server can start. `Packet effect` finds the one that a value in the server's
  effect packet (0xC7) plays.
- `TileArt` lists the effects of items. You can play them here, and edit them in `Tile Metadata`.
- `Files` lists the scripts (`.ems`), 3D scenes (`.nif`) and textures of `EffectTexture.uop`.

**Edit it** in the middle. An effect is a tree of definitions: particles, sounds, waits, random choices and more. Add,
duplicate, move or remove them, and change their fields. A script opens as text, and a 3D scene as a tree of blocks with
its animation curves. `Undo` is `Ctrl+Z` and `Redo` is `Ctrl+Y`.

**Watch it** on the right. Drag to move the view, right-drag to turn it, zoom with `Shift` or `Ctrl` + wheel, and
double-click to reset it.

- `Settings` changes the speed, length, loop, movement, hue, camera and light of the preview.
- `Parts` lists what plays, and why something does not.
- `Export` writes the frames as PNG files, a contact sheet, or a glTF model (`.glb`).

The preview is this tool's own simulation, so the game can look different.

`Validation` at the bottom lists the problems it finds; click one to go to it. The two packages are saved separately,
and `Export KDL...` and `Import KDL...` exchange the collection as text.

## Animations

Choose a source, a body (creature or equipment) and an action. The player uses the client's own timing for UOP sources,
and a fixed speed for `anim*.mul`.

- `Export frames...` writes the action as PNG files with a KDL file for the frame numbers and anchor points.
- `Replace frames...` reads such a folder, edited, into a copy of the package.
- `Patch Export` writes a `.vd` file, or the patch format of the old UOAnimTool.

### Animation sequences

The Sequence panel under the frames shows the body's entry of `AnimationSequence.uop`, which sets the timing.

| Tab | Content |
|---|---|
| Actions | For each action: frames, frames per second, duration, skipped frames, and its **alias**, the action whose frames it borrows. Edit them beside the table |
| Groups | Which actions a creature uses to stand, walk and run, in peace, in war, mounted, flying or seated. The movement actions can be edited |
| Rider / mount | A rider and a mount side by side. Marks the movements whose durations differ |
| Client scan | Checks every sequence of the client and writes a report, as `uocf-cli sequence scan` does |

Colours in `Actions` mark a problem:

- **yellow**: the stored frames differ from the frame count;
- **orange**: the alias points to a missing action or to another alias;
- **red**: the action has no frames.

If you change a frame count, replace the frames too, since their numbering depends on it. `Save edited entries...`
writes one copy of the package with all your edits.

## Paperdoll

The Gumps tab can dress a character. Choose a body and its hue, add a row for each worn item with its slot, item id and
hue, and press `Render`. With `EC UOP` it uses the paperdoll pictures of the Enhanced Client.

## Convert Classic files

1. Open `Convert`, and choose the source and output folders.
2. Choose `UOP to MUL` or `MUL to UOP`.
3. Press `Convert` on one row, or `Convert All` for every row that is ready.

A row that is not ready names the missing file. The editor asks before it replaces existing files.

For `MUL to UOP`, give the folder of the original packages if you have it. It keeps the layout of the maps, extra gump
names and some data of the multis, which the MUL files cannot hold. `Multi MUL layout` sets the record size of the
multis when it is not detected.

## Maps

`Convert and save a facet` writes a whole map as Classic MUL, Classic UOP, Enhanced Client or Kingdom Reborn, with its
world map image. The size is the one a target client expects, or one you enter. The output folder must not be a client
folder that takes part in the conversion. [uocf-cli](../uocf-cli/README.md#convert-a-map) explains the choices, and can
also edit single tiles, which this tab cannot.

## Image export

Art, Gumps, Animations, Multimap, Fonts, the UOP Explorer and the texture files of Effects have the same `Export` menu.
Choose a format, then `Save image as ...`:

| Image | BMP | PNG | WebP |
|---|---|---|---|
| Classic art, gumps and land textures | 16-bit, the exact stored colours | RGBA | Lossless RGBA |
| Classic animation frames | 8-bit with the palette | 8-bit with the palette | Lossless RGBA |
| Enhanced Client and Kingdom Reborn images | 32-bit with alpha | RGBA | Lossless RGBA |

No format loses colours, and an exported Classic picture imports back unchanged. `As shown (hued)` applies the hue of
the view; it is grey where the view uses none.

To export many at once, use `Export all shown` in Art, Gumps, the UOP Explorer and the files of Effects, or
`Export action...` and `Export body...` in Animations. The files are named by id, such as `item_0x0E75`. A file of the
same name in the folder is replaced.

`Upscale Preview`, in the menu bar, compares the selected picture with an enlarged one. Add steps to try the scaling and
colour filters that the project uses. `Copy CLI Values` copies your choice for the command-line converters.

## Screenshots

![UOP Explorer with the packages, the entries and the selected image](docs/images/uocf_editor_uop_explore.png)

<details>
<summary><b>More views</b></summary>

| Classic tile data | Enhanced Client tile data | Kingdom Reborn art |
|---|---|---|
| ![Classic tile data](docs/images/uocf_editor_tiledata_cc.png) | ![Enhanced Client tile data](docs/images/uocf_editor_tileart_ec.png) | ![Kingdom Reborn art](docs/images/uocf_editor_art_kr.png) |

| Classic texts | Enhanced Client texts | String dictionary |
|---|---|---|
| ![Classic texts](docs/images/uocf_editor_clilocs_cc.png) | ![Enhanced Client texts](docs/images/uocf_editor_localizedstrings_ec.png) | ![String dictionary](docs/images/uocf_editor_string_dict_ec.png) |

| Hues | Classic animations | Upscale preview |
|---|---|---|
| ![Classic hues](docs/images/uocf_editor_hues_cc.png) | ![Classic animations](docs/images/uocf_editor_uop_anim_cc.png) | ![A Classic dragon frame and its enlarged version](../../docs/images/showcase/anim-upscale-editor.webp) |

| Classic multi with Kingdom Reborn art | Enhanced Client multi with Classic art |
|---|---|
| ![Classic multi with Kingdom Reborn art](docs/images/uocf_editor_multi_cc_w_kr_art.png) | ![Enhanced Client multi with Classic art](docs/images/uocf_editor_multicollection_ec_w_cc_sprites.png) |

</details>
