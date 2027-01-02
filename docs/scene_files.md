# Scene files

A scene places items, multis, mobiles, lights and effects over the maps, from hand-written text files. It is a folder
with up to six files, `map0.kdl` to `map5.kdl`: the file's name gives the map (0 Felucca, 1 Trammel, 2 Ilshenar,
3 Malas, 4 Tokuno, 5 Ter Mur). Other files in the folder are ignored, so a README can sit next to them.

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
// map0.kdl: placed on Felucca, in the street south of the Britain bank
base "world"
items {
    - 0x0EED 1426 1694 0               // gold coins
    - 0x09D0 1427 1694 0 0x0021 0x20   // an apple, hued, movable
    fill 0x0519 1440 1693 1445 1698 0  // a floor: 36 tiles
    stack 0x0E3D 1436 1694 0 9 3       // crates at z 0, 3, 6 and 9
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
    - 0x0190 1428 1694 0               // a man facing north, on foot
    - 0x0190 1430 1694 0 4 0x00C8      // a man facing south, riding a horse
    at 1520 1620 7 {
        - 0x0191 1 1 0 2 0 0x0021      // a woman on the first house's floor, at 1521,1621,7, facing east, hued
    }
}
lights {
    - 1 1430 1698 0                    // a lamp's warm glow
    - 1 1432 1698 0 0x0021             // the same, hued
    - 1 1434 1698 0 0 2                // the same, twice as bright
    - 29 1440 1702 0 texture=28 scale=1.5  // a candle's light drawn as a green lantern's in the sprite styles
    at 1520 1620 7 {
        - 2 1 2 10                     // a lamp in the first house, at 1521,1622,17
    }
}
effects {
    - 1436 1698 0 effect=0x19AB        // a fire, for as long as the scene is loaded
    - 1438 1698 0 parteffect=5005 every=5  // a healing's particles, every 5 seconds
    to 1438 1700 0 1446 1700 0 effect=0x36D4 speed=7 every=3 explode-parteffect=4019  // a fireball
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

### `lights`

One row per light, a light with no item to give it, standing on its cell:

| Row | Values | Places |
|---|---|---|
| `-` | `light_id x y z [hue [intensity]] [texture=N] [scale=S]` | one light, at `x y z` |
| `at` | `x y z { rows }` | the rows inside, their cells and z counted from `x y z` |

- `light_id` is the light's number in the Classic client's `light.mul`, as tiledata gives a light source's: 1 and 2
  the round glows of most lamps, 29 a candle's, 40 a window's. The shipped client has 0 to 55, all but 43. Dynamapper
  reads the lights from `world_lights.uddp` (`udd-cli pack pack-lights`); without it no light can be placed.
- `hue` tints the light, 0 (none, the default) keeps its own colour. The clients never tint the light textures of the
  Enhanced and KR-like styles; a scene does.
- `intensity` is how bright it is, a number above 0 and at most 4: 1 (the default) as it comes, 0.5 half as strong,
  2 twice as bright. Give a `hue` before it, 0 for none.
- `texture=N` and `scale=S`, written after the values in either order, choose what Enhanced, KR-like and UOD-Painterly
  draw: one of the 30 light textures of the Enhanced client (`TerrainTexture.uop`, read from `tex_aux_ec.uddp`), at a
  scale from 0.25 to 8 (how many of the client's pixels a texture pixel covers, as the tileart's light scale). Left off,
  each is the light id's, from `LightIdSprites.kdl` (below). The textures: 1 a warm glow, 2 the lamp posts', 3 and 4 the
  window beams (falling to the lower left and the lower right), 6 red, 7 a candle's, 8 and 9 the sconces', 10 a fire
  field's, 11 to 15 green and cyan, 17 a faint gold, 23 and 29 grey, 25 to 28 the coloured lanterns' (purple, blue, red,
  green), 32 to 35 small stained glass, 36 to 40 coloured glows. Classic always draws `light_id`.
- A light has no tiles: walking, the floor cut and the light cover never see it. Roofs, walls and floors cover it as
  they cover a lamp's light.
- There are no flags, `fill` or `stack` for lights, and no properties on `at`.

### `effects`

One row per effect: a fire, a healing's sparkles, a fireball that flies from one place to another.

| Row | Values | Places |
|---|---|---|
| `-` | `x y z` and what it plays | one effect, standing at `x y z` |
| `to` | `x y z x2 y2 z2` and what it plays | one that flies from `x y z` to `x2 y2 z2` |
| `at` | `x y z { rows }` | the rows inside, their cells and z counted from `x y z`, a flight's end too |

What it plays is written after the numbers, as `name=value` in any order:

| Name | Row | Meaning | Left out |
|---|---|---|---|
| `effect` | both | the animated item, as tiledata numbers it: 0x19AB a fire, 0x3709 a flame strike, 0x36D4 a fireball | no item |
| `parteffect` | `-` | the particle effect of the Enhanced client, as servers number it: 5005, 5052 | the item's own particles, if it has any |
| `hue` | both | the hue it is drawn in | 0, its own colours |
| `duration` | `-` | how long it lasts, 1 to 255 ticks of 1/20 second | as long as it goes by itself, see below |
| `mode` | both | how the item's pictures blend with what is behind them, 0 to 7 | 0, they cover it |
| `every` | both | the seconds from one start to the next, 0.1 to 3600 | see below |
| `speed` | `to` | how fast it flies, 0 to 255: most spells have 5 | must be given |
| `explode-parteffect` | `to` | an explosion at the end of the flight, with this particle effect | no explosion |

- A `-` row needs `effect`, `parteffect` or both; a `to` row needs `effect`, as the clients let only items fly.
- The styles show the two differently, as the settings "Show Effects As" and "Effect Frames" say: Classic draws the
  pictures of the item, the other styles those, the particles or both. Arrows and bolts always fly as their picture. A
  row with `parteffect` alone shows its particles in every style but Classic, where it shows nothing.
- **How often it plays.** With `every` it starts anew at each interval; a start that is still going then plays to its
  end beside the new one, at most four at once. Without `every` an effect that goes on by itself, such as a fire, burns
  for as long as the scene is loaded, and one that ends, such as an explosion or a flight, starts again as soon as it is
  over. With `every` a fire burns for one pass of its pictures, about a second, unless `duration` says longer; leave
  `every` out for one that burns on.
- An effect plays only while it is near the view, and starts anew when the view comes back. A flight counts as near by
  the cell it starts from. Of more than 64 near the view, the 64 nearest to its middle play.
- With "Animate Them" off in Options every row shows one still picture, a flight halfway.
- "Show Only the Player's Floor" hides the effects of the floors it cuts away, a flight while it is over one.
- A `parteffect` that the effects package lacks is no error: the row shows its item, or nothing without one, and the
  log says so once. Where the particles would show nothing, as with a hue they are not made for, the item shows too.
- There are no flags, `fill` or `stack` for effects, and no properties on `at`. A row gives no light and no sound.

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
- a light's `light_id` is not one of `light.mul`'s ("light 43 is not one of light.mul's lights: world_lights.uddp has
  no shape 43"), or no `world_lights.uddp` is loaded; its `intensity` is 0 or less or above 4; its `texture` is not
  one of the 30 light textures (checked when `tex_aux_ec.uddp` is loaded, which the sprite styles draw them from); its
  `scale` lies outside 0.25 to 8; the error points at the value refused;
- an effect has neither `effect` nor `parteffect` ("an effect needs `effect`, an animated item, or `parteffect`, a
  particle effect"); its `effect` lies past tiledata's items; its `duration` is 0, its `mode` past 7 or its `every`
  outside 0.1 to 3600 ("`every` 0 is not 0.1 to 3600 seconds"); a flight has no `effect` or no `speed`, or ends where
  it starts; the error points at the value refused, else at the row;
- it places more than 65,536 objects, items, multis, mobiles, lights and effects together, a multi counting as one;
- its objects make more than 2,097,152 tiles, the most a map holds, an item counting as one tile and a multi as one per
  part, a mobile, a light or an effect as none ("map 0 would hold more than 2097152 placed tiles"); the error points at
  the row that crosses it.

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
past them a warning names how many mobiles near the view are left out. An edited `mobiles` row changes that mobile alone,
as for the other sections.

Placed lights draw in every style, at night, in caves and wherever the lights show:

- **Classic** draws the `light.mul` light `light_id`, as a lamp of that light standing on the cell at that z draws
  it, at the light's own size. `texture` and `scale` change nothing here. Its intensity is drawn in steps of 1/16.
- **Enhanced, KR-like and UOD-Painterly** draw the light texture of the row, or the light id's, at its scale, its light
  over the cell, as they draw an item's light sprite. Every `light_id` has a texture and a scale in
  `assets/runtime_specs/lights/LightIdSprites.kdl`: the ids that items use take the pairing most of their items have in
  the Enhanced client, the others the warm glow (texture 1) or a window beam, sized as the `light.mul` light. A copy of
  the file under `cache/runtime_specs/lights/` takes its place at the next start.
- **Hue and intensity** work in every style: a hued light shines in the hue's colour, the texture's brightness kept;
  an intensity below 1 makes it fainter, above 1 brighter.
- **Dark lights**, 31 to 36, take light away and make the night darker around them, in every style. Classic draws their
  `light.mul` shape's darkening alone. The Enhanced client has no light texture that darkens, so the other styles draw
  the same `light.mul` shape as a sprite that takes light away, at Classic's size (`dark=true scale=1.5` in
  `LightIdSprites.kdl`). A `texture=N` of the row's own draws that light texture instead, which lights. A hue does not
  tint a dark light. An intensity below 1 makes it fainter, above 1 darker. Like the other lights, they show at night
  and in caves, not by day.

An edited `lights` row changes that light alone, as for the other sections.

Placed effects are drawn over the frame as spells are, in the order of their cell. An edited `effects` row starts that
effect anew, and the others play on. Clear in the Effects window (F5) leaves them.

Not yet: a mobile's hue; caves that a placed roof makes.
