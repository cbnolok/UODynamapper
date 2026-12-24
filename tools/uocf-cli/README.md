# uocf-cli

`uocf-cli` reads, converts and edits the original client files of Ultima Online from the command line. It covers three
client families: Classic (`.mul` files and `*LegacyMUL.uop` packages), Enhanced Client and Kingdom Reborn (`.uop`
packages). [`uocf-editor-gui`](../uocf-editor-gui/README.md) does much of the same in a window.

Editing commands write a copy and refuse the source file as the output, except `facet patch-cell`: give its output
another name. Several commands accept only a full path for the output; in the examples, `/work` stands for one.
`uocf-cli <group> <command> --help` lists every option.

The official patcher downloads edited package entries again and deletes added ones. Keep edited files in a copy of the
client that the patcher never runs on.

## Find a command

| Task | Command |
|---|---|
| Look up what a place of the map holds, or where a thing is placed | [`facet list-area`, `count-statics`, `find-cells`, `dump-cell`](#look-up-the-map) |
| Convert a map between Classic, Enhanced and Kingdom Reborn, or change its size | [`facet convert`](#convert-a-map) |
| Edit one cell of a map | [`facet patch-classic`, `facet patch-cell`](#edit-a-map) |
| Redraw a world map image, or edit the region names and borders | [`facet rebuild-radar`, `dump-def`, `patch-def`](#edit-a-map) |
| Make or read the map of a treasure map (`Multimap.rle`) | [`multimap`](#multimap) |
| Convert whole Classic files between MUL and UOP | [`mul-convert`](#mul-and-uop-files) |
| Export or import one Classic picture (art or gump) | [`classic-image`](#pictures-and-textures) |
| Replace a texture or an image of a package | [`uop replace-texture`, `uop replace-image`](#pictures-and-textures) |
| Replace or add any file of a package | [`uop replace-entry`, `uop add-entry`](#package-entries) |
| List the image formats of a client | [`image census`](#pictures-and-textures) |
| Convert hue tables | [`hues`](#hues) |
| Export or import creature animation frames | [`animframe`, `classicanim`](#animations) |
| Read, edit or check animation timing | [`sequence`](#animations) |
| Edit animated items | [`animdef`](#animations) |
| Make a `.vd` animation patch | [`export-anim-patch`](#animations) |
| List, export, replace or add sounds and music | [`audio`, `sound`](#sounds-and-music) |
| Edit the game's texts | [`strings`](#texts) |
| Edit the pieces of custom houses | [`housing`](#housing) |
| Change the map sizes or the login server of a client | [`exe`, `login`](#client-executables-and-login) |

## Maps and facets

A **facet** is one of the game's maps: 0 Felucca, 1 Trammel, 2 Ilshenar, 3 Malas, 4 Tokuno, 5 Ter Mur. A **static** is
an object placed on the map, such as a wall or a tree. Some facets have a second edition, the **x files** (`map0x`,
`facet0x`), which a server can select. `--map-edition variant` reads those.

### Look up the map

```sh
# The roofs around Britain's bank, nearest first
uocf-cli facet list-area --client-dir <client> --facet 0 --near 1434,1699 --radius 20 --flag Roof

# Which lamps stand in a rectangle, and how many of each
uocf-cli facet count-statics --client-dir <client> --facet 0 --rect 1400,1500,1700,1800 --name lamp

# Roofs with furniture or a floor at least 20 below them
uocf-cli facet find-cells --client-dir <client> --facet 0 --flag Roof --other-flag Surface --other-dz ..-20 --limit 10
```

Each line gives the cell, the height (z), the graphic, its name and flags, and the z of the land. The filters are the
same for the three commands, and combine:

| Filter | Keeps |
|---|---|
| `--rect X0,Y0,X1,Y1`, `--near X,Y --radius N` | An area. Without one, the whole facet |
| `--graphic` | Ids or ranges: `0x0B00..0x0B05` |
| `--flag`, `--without-flag` | Tile flags, such as `Roof` or `Background,Surface` |
| `--name`, `--not-name` | Text in the tile's name |
| `--z` | The z, as a value or a range: `20`, `20..40`, `20..`, `..-5` |
| `--height` | How tall the tile is, written the same way |

- `list-area --land` lists the land too, and `--one-per SIDE` prints one static for each square of that size.
- `count-statics --squares SIDE` counts by square of the map, to find the crowded places.
- `find-cells` looks for a second static in the same cell (`--other-...`), or compares with the land (`--land-dz`).
- `--json` prints one object a line. The totals go to the error output, so the list can be piped.

For an Enhanced Client or Kingdom Reborn map, give `--uop facet0.uop --tiledata tiledata.mul` in place of
`--client-dir`. `facet dump-cell` prints one cell of such a package as it is stored.

### Convert a map

```sh
uocf-cli facet convert --client-dir <Classic client> --facet 0 --to enhanced \
  --radarcol <Classic client>/radarcol.mul --output-dir converted
```

`--to` is `classic`, `enhanced` or `kr`. The source is a Classic folder, or a `facetN.uop` with `--uop`. The output goes
to a new folder, never into a client. For `--to classic`, `--container mul`, `uop` or `both` chooses the files to write;
with a `facetN.uop` as the source it is needed, unless you give `--target-client`.

- **Size.** `--target-client` takes the size the target's executable expects; `--size WxH` sets it by hand. A larger map
  is filled with empty land (`--fill-land`, `--fill-z`). A smaller one is refused if it would cut something, unless you
  add `--crop`. The client must expect the same size: see [exe patch](#client-executables-and-login).
- **Losses.** Enhanced and Kingdom Reborn maps can hold things that Classic files cannot. The command lists them and
  stops, unless you add `--allow-lossy`.
- **Dif files.** Some Classic clients keep map changes in `mapdif` and `stadif` files. By default they are included when
  the source client uses them; `--difs bake` and `--difs ignore` decide it by hand.
- **Kingdom Reborn.** Its map stores a ground material beside each Classic land tile. The command stops at a land tile
  without a known material, unless `--kr-fallback-land` names a land tile to use instead.
- **World map image.** Enhanced and Kingdom Reborn maps also get their `facetNN.dds`, in the colours of `radarcol.mul`.
  The command looks for that file in the source's and the target client's folder; `--radarcol` names another one. A
  Classic 7.0.x client given with `--target-client` gets its `facetNN.mul`: `--facet-image` can `keep` the target's,
  `update` the tiles that changed (the default), `regenerate` all of it, or write `none`. Redrawn tiles come close to
  the original style, but are not identical.

`facet from-classic` is an older, smaller command that only builds Enhanced or Kingdom Reborn maps from Classic ones. It
is the one to use when a client's `verdata.mul` must be applied (`--use-verdata`).

### Edit a map

`facet patch-classic` edits one cell of a Classic map, and `facet patch-cell` one cell of a `facetN.uop`:

```sh
uocf-cli facet patch-classic --client-dir <client> --facet 0 --x 1434 --y 1699 \
  --land 0x3EC --z 10 --add-static 0x0B24,10,0 --output-dir edited
```

Both take `--land`, `--z`, `--add-static GRAPHIC,Z,HUE`, `--set-static INDEX,GRAPHIC,Z,HUE` and `--remove-static INDEX`.
They can also update the world map image around the cell.

- `facet rebuild-radar` redraws the whole `facetNN.dds` of a package.
- `facet dump-def` prints `facets.uop`: the facets, their regions and the region borders. Names are shown as text
  numbers (clilocs). `facet patch-def` edits one facet or region of it.

### Multimap

`Multimap.rle` is the black and white world map that Classic draws on treasure maps. `multimap dds-to-rle` draws one
from an Enhanced Client map image, and `ktx2-to-rle` from a KTX2 texture:

```sh
uocf-cli multimap dds-to-rle --input facet00.dds --output multimap.rle
```

`--style classic` (the default) imitates the hand-drawn look, and `--style edge` traces the outlines. The `--source-...`
options pick a part of the image. `rle-to-image` and `image-to-rle` convert to and from a BMP or PNG, and `dds-to-image`
and `ktx2-to-image` unpack the source picture.

## MUL and UOP files

```sh
uocf-cli mul-convert extract <folder> --output-dir mul
uocf-cli mul-convert pack mul --output-dir uop --uop-template-dir <original UOP folder>
```

Converts the art, gump, sound, multi and map files it finds in the folder. A **multi** is an object made of many tiles,
such as a house or a ship.

- Without `--output-dir`, the files are written to the input folder.
- `--uop-template-dir` keeps what the MUL files cannot hold: the layout of the maps, extra gump names and some data of
  the multis. Use it when you have the original packages.
- `housing.bin`, the pieces of custom houses, is extracted beside the multis and packed from there.
- Multis have an older and a newer record size. The tool detects it; `--multi-layout legacy` or `high-seas` decides it
  by hand.

## Pictures and textures

```sh
uocf-cli classic-image export --ccdir <client> --kind gump --id 0x64 --output gump.png
uocf-cli classic-image import --ccdir <client> --kind gump --id 0x64 --image gump.png --output-dir /work/client
```

`classic-image` handles one Classic art or gump picture. A **gump** is a picture of the user interface. For
`--kind art`, ids below 0x4000 are land tiles; for an item, add 0x4000 to its id. Classic pictures have no partial
transparency and 5 bits per colour channel, so colours are rounded. `--container mul` or `uop` chooses the source when
the folder has both.

For packages:

- `uop replace-texture` replaces a DDS texture, and keeps its pixel format and mip levels.
- `uop replace-image` replaces an entry of another image format, such as a Classic gump inside a package.
- `image census <folder>` lists which image formats a client's packages use.

An image of another size than the original is refused unless you add `--allow-resize`.

## Package entries

```sh
uocf-cli uop replace-entry MainMisc.uop <entry> <file> --output /work/MainMisc.uop
```

`uop replace-entry` and `uop add-entry` put a file into a package. An entry is given by its name or by its hash. The
file must be of the kind the entry holds; where the tool knows the format, it checks the content too.
[`uoppackage-cli`](../uoppackage-cli/README.md) unpacks packages and replaces entries without these checks.

## Hues

A **hue** is a table of colours that recolours an item or a creature.

```sh
uocf-cli hues mul-to-uop --mul hues.mul --uop Hues.uop --base <original Hues.uop>
uocf-cli hues uop-to-mul --uop Hues.uop --mul hues.mul
```

- `--base` keeps the original table of every hue you did not edit. Use it when you have the original package, whose
  tables hold more shades than `hues.mul`.
- `--hue-ramp linear` (the default) blends between the 32 colours of a hue, and `flat` keeps them as steps. `flat` is
  refused together with `--base`.
- A package written by `mul-to-uop` converts back to an identical `hues.mul`. The official one gives exact colours, but
  default values for the table start and end and for the group headers.

## Animations

`animframe` exports one action of an Enhanced Client or Kingdom Reborn creature as PNG files, and imports the edited
folder. `classicanim` does the same for Classic frames, from `AnimationFrame*.uop` or from an `anim*.idx` with its
`anim*.mul` beside it:

```sh
uocf-cli animframe export AnimationFrame1.uop --body 400 --action 0 --output frames
uocf-cli animframe import AnimationFrame1.uop frames --output /work/AnimationFrame1.uop
```

A KDL text file beside the pictures holds the frame numbers and the anchor points. If the number of frames changes, the
timing must change too: give `--sequence` and `--sequence-output`. An import into `anim*.idx` writes two files:
`--output` names the `.idx` copy, and `--mul-output` the `.mul` copy.

`sequence` works on `AnimationSequence.uop`, which sets the speed and the frame count of each action:

- `sequence dump <package> <body>` prints what each action plays.
- `sequence set <package> <copy> <body> <action>` changes it, with `--fps`, `--frame-count`, `--alias` and `--skip`. An
  action with an **alias** plays the frames of another action.
- `sequence scan <client> <report.md>` checks a whole client: missing frames, broken aliases, and riders that do not
  move in step with their mounts. The report must be outside the client folder; a `.tsv` table is written beside it.

`set` and `scan` accept only full paths, for what they read too.

`animdef export` and `animdef import` turn `AnimationDefinition.uop`, the animated items such as fires and fountains,
into KDL text files and back.

`export-anim-patch` writes a `.vd` file (`--format vd`), or the old `.uop` patch format of UOAnimTool
(`--format michelangelo-uop`), for other tools:

```sh
uocf-cli export-anim-patch --source classic-mul --idx anim.idx --mul anim.mul --block 7 --format vd --output body_7.vd
```

| `--source` | Reads | Needs |
|---|---|---|
| `classic-mul` | `anim*.idx` and `anim*.mul` | `--idx`, `--mul`, `--block` |
| `cc-animation-frame` | Classic `AnimationFrame*.uop` | `--uop`, `--body`, `--group` |
| `ec-animation-frame` | Enhanced Client `AnimationFrame*.uop` | `--uop`, `--body`, `--group` |

## Sounds and music

`audio` works on `Audio.uop` and on Classic sounds; `sound` works on the Classic files only.

```sh
uocf-cli audio list --client <client>
uocf-cli audio export --client <client> --sound 41 --wav --output sounds
uocf-cli audio replace --uop Audio.uop --sound 41 --input new.mp3 --output /work/Audio.uop
uocf-cli sound import --ccdir <client> --slot 41 --input new.wav --output /work/client
```

- `audio export` takes one entry, or `--all`: `--sound` or `--music` for an id of `Audio.uop`, `--slot` or `--id` for a
  Classic sound. Files are written as stored; `--wav` adds a decoded WAV.
- `audio replace` and `audio add` take an MP3 for an MP3 entry and a WAV for a WAV entry. A new sound also needs
  `--table-path`, since the client plays only the sounds in its table.
- `sound import` takes a 16-bit mono WAV at 22050 Hz. `--convert` accepts other sample formats and MP3 at that rate. A
  new slot needs a `--name`.
- `audio census` writes a report of every sound of one or more clients.

There is no resampling and no MP3 encoder: convert the file first if the rate does not match.

## Texts

```sh
uocf-cli strings export LocalizedStrings.uop --language enu --output texts
uocf-cli strings import LocalizedStrings.uop texts/enu.kdl --output LocalizedStrings_new.uop
```

`strings` turns the numbered texts of the game (**clilocs**) into a KDL text file and back. It takes the Enhanced
Client's `LocalizedStrings.uop` or a Classic `Cliloc.enu`.

## Housing

The pieces a player can choose when customizing a house are in `housing.bin`, inside `MultiCollection.uop`.

```sh
uocf-cli housing export MultiCollection.uop tables
uocf-cli housing pack tables MultiCollection_new.uop --base MultiCollection.uop
```

- `export` writes the seven text tables that older Classic clients use, and `housing-extra.kdl` for what their columns
  cannot hold.
- `export-kdl` and `pack-kdl` use a single KDL file instead, the same one as the editor.
- With `--base`, the output is a copy of the package. Without it, the output is a `housing.bin`.

When you edit the tables:

- The order of the rows becomes the order of the pieces.
- `housing-extra.kdl` finds a row by its category and style. If you delete or renumber a row, change its key there too.
- `housing-extra.kdl` can be left out. The tooltips of the stairs, doors, floors and teleporters are then lost; the
  other tables hold their own.
- `suppinfo.txt` and the shapes of the multis are separate files, and are not changed.

## Client executables and login

These commands do the work of the [client patcher](../uo-client-patcher-gui/README.md) without a window.

| Command | What it does |
|---|---|
| `exe show <exe>` | Prints the map sizes, the login server and the encryption of a client. `--crypt-keys` adds the login keys |
| `exe check-data <exe> <client>` | Checks that the map files have the sizes the executable expects |
| `exe patch <exe> --output <copy>` | Writes a patched copy and its manifest. `--dry-run` only prints the changes |
| `login show <client>` | Prints the login server a client uses |
| `login set <client> --server HOST:PORT --output <file>` | Writes a new `login.cfg` for a Classic client |

For example, a client with a larger Malas and a local server:

```sh
uocf-cli exe patch UOSA.exe --size 3=4096x4096 --login-server 127.0.0.1:2593 --output UOSA_local.exe
```

`--size` takes multiples of 8. `--wrap` (Classic) sets where a map wraps around, and `--split` or `--no-split` moves or
removes the border at x = 5120 in Felucca and Trammel. The options for the login server and the encryption are explained
in [Login server](../uo-client-patcher-gui/docs/LOGIN_SERVER.md) and
[Encryption](../uo-client-patcher-gui/docs/ENCRYPTION.md).
