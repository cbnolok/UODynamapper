# Scene files

A scene places items, multis and mobiles over the maps, from hand-written text files. It is a folder with up to six
files, `map0.kdl` to `map5.kdl`: the file's name gives the map (0 Felucca, 1 Trammel, 2 Ilshenar, 3 Malas, 4 Tokuno,
5 Ter Mur). Other files in the folder are ignored, so a README can sit next to them.

An example ships in [scene_example/map0.kdl](scene_example/map0.kdl).

## Loading a scene

- **At the start:** `dynamapper --scene <folder>` (or `--scene=<folder>`). A path that is not a folder stops the
  program before its window opens; an error inside a file does not. A folder with none of `map0.kdl` to `map5.kdl` is
  refused with a message, here and in the window.
- **In the program:** the World Scene window (F4) has a "Scene folder" section: write the folder's path, then Load,
  Reload (every file read again) or Unload. It lists each map file with its objects and base, or its error.
- **From a script** (Linux and macOS): the control channel's `load_scene` and `unload_scene`
  ([how to use the channel](../scripts/dev-helpers/renderer/README.md)).

The folder last loaded is loaded again at the next start, unless `--scene` names another. Unload forgets it. A folder
that is gone by then gives a warning and is forgotten. A webmap export (`DYNAMAPPER_EXPORT_JOB`) loads no scene: its
tiles would hold objects that nothing records, so `--scene` stops it and `load_scene` is refused.

Every file of the folder loads at once, so a teleport to another map shows its scene with no wait.

## Editing while it runs

The loaded folder is watched. A saved file is read again within a second:

- an edited row changes only its object, and every other object stays as it was;
- growing a `fill` adds only the new cells;
- **an error keeps what the map showed:** the message goes to the game window, the World Scene window and the log, and
  the next good save applies normally (a half-written save is caught the same way);
- a deleted file removes its objects and shows its map's statics again;
- each file stands alone: an error in one leaves the others loaded.

An object moved through the control channel stays where it was moved until its row changes; one removed through the
control channel comes back at the next save of its file. The file is the truth for its rows.

## The format

The files are [KDL](https://kdl.dev), read strictly: anything the format does not know is an error that names its line
and column.

```kdl
// map0.kdl: placed on Felucca, around the Britain bank
base "world"
items {
    - 0x0EED 1410 1600 0               // gold coins
    - 0x09D0 1411 1600 0 0x0021 0x20   // an apple, hued, movable
    fill 0x0519 1400 1590 1405 1595 0  // a floor: 36 tiles
    stack 0x0E3D 1420 1600 0 9 3       // crates at z 0, 3, 6 and 9
    at 1500 1600 10 {
        - 0x0E3D 0 0 0                 // at 1500,1600,10
        - 0x09D0 0 0 6                 // at 1500,1600,16
        fill 0x0519 -2 -2 2 2 0        // 1498..1502 x 1598..1602, z 10
        /- - 0x0EED 1 1 0              // switched off
    }
}
multis {
    - 0x0064 1520 1620 0               // a small stone and plaster house
    at 1530 1620 0 {
        - 0x0064 0 0 0 0x0021          // another, at 1530,1620,0, hued
    }
}
mobiles {
    - 0x0190 1412 1600 0               // a man facing north, on foot
    - 0x0190 1413 1600 0 4 0x00C8      // a man facing south, riding a horse
    at 1520 1620 7 {
        - 0x0191 1 1 0 2 0 0x0021      // a woman on the first house's floor, at 1521,1621,7, facing east, hued
    }
}
```

`//` starts a comment, `/* */` encloses one, and `/-` before a row switches it off. Numbers are decimal, hexadecimal
(`0x0EED`), octal (`0o17`) or binary (`0b101`), and may be negative. Each section is given at most once.

### `base`

What the scene stands on:

- `base "world"` (the default): the land, the map's statics and the scene;
- `base "land"`: the land and the scene; the map's statics are hidden, and the caves drawn over the map with them.

`base "flat"` is reserved and refused for now. Removing the file or unloading the scene shows the statics again.

### `items`

One row per item, or per group of items:

| Row | Values | Places |
|---|---|---|
| `-` | `id x y z [hue [flags]]` | one item |
| `fill` | `id x1 y1 x2 y2 z [hue [flags]]` | one item on every cell from `x1,y1` to `x2,y2`, row by row; the smaller corner first; at most 4096 cells |
| `stack` | `id x y z1 z2 step [hue [flags]]` | items at `z1`, `z1 + step`, ... up to `z2`; `step` 1 or more, `z1` not above `z2`; at most 256 items |
| `at` | `x y z { rows }` | the rows inside, their cells and z counted from `x y z` |

- `id` is the item's graphic, as tiledata numbers it.
- `hue` is 0 for none.
- `flags` is the protocol's flags byte, 0 when left out. 0x80 (hidden) draws the item in the hidden hue 0x038E; the
  other bits are kept for later.
- `at` blocks do not nest. Their corner lies inside the map, and every cell and z inside them is checked where it
  lands: "x lands on 6145 (the `at` on line 9 plus 4646), past the map's width 6144".

### `multis`

One row per multi (a house, a boat, a tent: every building the client files define as parts):

| Row | Values | Places |
|---|---|---|
| `-` | `id x y z [hue]` | one multi, anchored at `x y z` |
| `at` | `x y z { rows }` | the rows inside, their anchors counted from `x y z` |

- `id` is the multi's number in the client's multi definitions, which Dynamapper reads from `multis.uddp`
  (`udd-cli pack pack-multis`). Without that package no multi can be placed.
- Each part stands at the anchor plus its own offsets, on its own cell; its z is the anchor's plus its own.
- `hue` is 0 for none; every part takes it.
- There are no flags, `fill` or `stack` for multis.
- The parts the definitions mark as not drawn, which the clients leave out, show only with Show Hidden Multi Parts
  (F2 → Graphics → World & Input).
  Shown, they also cut the floor view, cover lights and roof the mobiles under them as the drawn parts do; walking
  never stands on them.

### `mobiles`

One row per mobile, standing still:

| Row | Values | Places |
|---|---|---|
| `-` | `body x y z [facing [mount [hue]]]` | one mobile, standing at `x y z` |
| `at` | `x y z { rows }` | the rows inside, their cells and z counted from `x y z` |

- `body` is the body's animation id, as the clients number it: 0x0190 a man, 0x0191 a woman, 0x00C8 a horse. 0 is
  refused.
- `facing` is 0 (north) clockwise to 7 (north-west): 1 north-east, 2 east, 3 south-east, 4 south, 5 south-west,
  6 west. 0 when left out.
- `mount` is the body of the mount ridden, 0 (on foot) when left out.
- `hue` is 0 for none. It is kept but not drawn yet: every mobile draws in its own colours.
- `z` is where it stands: on a placed house's floor, the house's z plus the floor's own (7 for the house 0x0064).
- There are no flags, `fill` or `stack` for mobiles. Each one shows the first frame of its standing clip and never
  moves.

### Checks

A file is refused, and the map keeps what it showed, when:

- its map is not open, or has no statics package;
- a cell lies outside the map;
- a z lies outside the map's band, -128 to 127 for the client files ("z 128 is outside map 0's -128..=127");
- an item's `id` lies past tiledata's items;
- a multi's `id` has no parts in `multis.uddp`, or no `multis.uddp` is loaded;
- a part of a multi, drawn or not, lands outside the map or its band ("multi 0x0064 has a part on the cell 6144,201,
  outside the map's 6144x4096 cells"); the error points at the multi's `id`;
- a mobile's `body` is 0 ("a mobile needs a body: body 0 is none"), or its `facing` is past 7 ("facing 8 is not a
  direction: facings run from 0 (north) to 7 (north-west)");
- it places more than 65,536 objects, items, multis and mobiles together, a multi counting as one;
- its objects make more than 2,097,152 tiles, the most a map holds, an item counting as one tile and a multi as one per
  part, a mobile as none ("map 0 would hold more than 2097152 placed tiles"); the error points at the row that crosses
  it.

The control channel's commands make the same checks, with the same messages. The tiles are counted for the map, not
the file: the objects the control channel placed on it count too, so a file within the bound can still be refused when
it is applied, with the same message and no line.

## How placed objects draw

Placed items and multis' parts draw as the map's statics do: a multi's parts before the statics of their cell, items
after them. Walking, the floor cut ("Show Only the Player's Floor"; with "Only the Player's Building" it keeps to the
footprint of the multi the player stands in), the light cover, the lights (a part that is a lamp gives its light) and
the mobiles' shadows see them, and the cursor inspector lists their tiles as `placed #<id> scene flags 0x<byte>`; the
object under the cursor, when it is a part, adds a line naming its multi:
`multi 0x0064 placed #<id> scene at 1520,1620,0 hue 0x0000`. Of equal tiles on one cell and z, the one placed last draws
on top, so an edited row draws on top of its cell's equals until the scene is loaded again.

Placed mobiles draw as the player's mobile does, with the same art source, sharpening and 2x frames, near the view
only: when the view leaves them, as after a teleport away, they are dropped, and drawn again when it comes back. At most
64 frames of mobiles draw at once (a rider and its mount are two), the player's first, then the nearest it in view;
past them a warning names how many mobiles in view are left out. An edited `mobiles` row changes that mobile alone, as
for the other sections.

Not yet: lights in a scene file; a mobile's hue; caves that a placed roof makes.
