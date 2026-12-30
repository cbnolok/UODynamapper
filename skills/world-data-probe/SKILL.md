---
name: world-data-probe
description: Look up what the Ultima Online map files hold - the land and statics of a cell or rectangle with their z, tile height, name and flags, how often a graphic is placed, and where a place is that shows a given case (a light source, a roof over a floor, a wall rising through a floor, a static under the land). Use it whenever a task needs map coordinates, statics, tiledata flags or a test view, instead of writing a parser for the MUL or UOP files.
---

# World data probe

Three commands of `uocf-cli` answer questions about the map. Do not write a Python parser for these files: the
commands already handle the dif files, map editions, map sizes, MUL and UOP containers and tiledata layouts.

| Question | Command |
| --- | --- |
| What is at this place? Where is the nearest X? | `facet list-area` |
| How often is X placed? Where is it densest? | `facet count-statics` |
| Where does X share a cell with Y, above or below it? | `facet find-cells` |

## Before you start

- Run everything from the repository root. The first run builds the tool (about a minute); `cargo run` does it.
- Shell variables and functions do not survive between tool calls. **Start every call with this block**; the
  recipes below leave it out. Their `#   ` lines show what the command printed (`...`: lines left out here):

```sh
CC='/mnt/dati/_proj_local/_uo_clients/_Ultima Online Classic'
facet() { cargo run -q -p uocf-cli -- facet "$@"; }
```

- The client folders are in `/mnt/dati/_proj_local/_uo_clients/`. **Never write there, never run an `.exe` from there.**
- Use `_Ultima Online Classic` (2024) unless the task names another client. The others: `Ultima Online Gold` (before
  7.0, with difs), `_Ultima Online Enhanced` (EC) and `UO - Old KR`: both hold `facetN.uop` packages, read with `--uop` and not `--client-dir` ([below](#another-client)).
- `--facet` is the map number: 0 Felucca, 1 Trammel, 2 Ilshenar, 3 Malas, 4 Tokuno, 5 Ter Mur. It is required.
- All options: `facet list-area --help`.

## How to read the output

```text
1495,1625 z   40 0x013A h 20 window               Wall|Impassable|Window|ArticleA|LightSource  land z 10
^ x,y     ^ base ^ graphic ^ tile height, name    ^ tile flags                                 ^ z of the land there
```

A hue is shown when it is not 0, a distance when you give `--near`. Records go to stdout. What was read and the
totals go to stderr; **always read the "Reading ..." line**: it names the facet, edition, size, difs and file.

## Recipes

### What is at this place?

One cell, with its land (a larger `--radius` takes the square around it):

```sh
facet list-area --client-dir "$CC" --facet 1 --near 1495,1625 --radius 0 --land
#   1495,1625 land z   10  0x0401 dirt                   distance 0
#   ...
#   1495,1625 z   40 0x04BA h  0 wooden boards        Background|Surface|NoShoot  land z 10  distance 0
#   1495,1625 z   40 0x013A h 20 window               Wall|Impassable|Window|ArticleA|LightSource  land z 10  distance 0
#   ...
```

Only the lights of a rectangle, corners included:

```sh
facet list-area --client-dir "$CC" --facet 1 --rect 1490,1620,1500,1630 --flag LightSource
#   1495,1625 z   40 0x013A h 20 window               Wall|Impassable|Window|ArticleA|LightSource  land z 10
```

Filters, all of which must hold: `--graphic 0x013A,0x0B00..0x0B05`, `--flag Wall,Window` (all of them), `--without-flag`,
`--name`, `--not-name`, `--z`, `--height`. A range is `20`, `20..40`, `20..` or `..-5`, ends included. A wrong flag name
prints all the valid ones.

### Where is the nearest place with X?

Without `--rect` or `--radius` the whole map is searched. `--near` sorts by distance, `--one-per 32` keeps one result for
each 32x32 square, so the results are different places and not neighbouring tiles:

```sh
facet list-area --client-dir "$CC" --facet 1 --flag LightSource --without-flag Wall --not-name nodraw \
  --near 1495,1625 --one-per 32 --limit 3
#   1491,1636 z   31 0x0A0C h 15 wall torch           Transparent|ArticleA|LightSource|Animation  land z 20  distance 11
#   1510,1638 z   30 0x0A07 h 15 wall torch           Transparent|ArticleA|LightSource|Animation  land z 20  distance 15
#   1476,1699 z    3 0x0B24 h 15 lamp post            Impassable|LightSource|ArtUsed  land z 0  distance 74
```

### How often is a graphic placed, and where are the most?

Add `--rect` for one area. Without `--graphic` it lists every graphic, the most placed first. `--squares` counts by square
of the map instead, and prints each as a `--rect` to paste into `list-area`:

```sh
facet count-statics --client-dir "$CC" --facet 1 --graphic 0x013A,0x013B
#        308 0x013B h 20 window               Wall|Impassable|Window|ArticleA|LightSource
#        283 0x013A h 20 window               Wall|Impassable|Window|ArticleA|LightSource
facet count-statics --client-dir "$CC" --facet 1 --flag Roof --squares 64 --limit 2
#       1773 --rect 576,2176,639,2239
#       1612 --rect 576,2112,639,2175
```

### Which cells hold X over, under or inside Y?

The plain options choose the static; the `--other-...` options choose a second static **on the same cell**.
`--other-dz` is the other's z less the static's: `..-20` is 20 or more below it, `1..` is above its base.
`--other-inside` is a z above the static's base and below its top. `--land-dz` is the land's z less the static's: `5..` is a
static whose base is 5 or more under the land, `..-40` one 40 or more over it.

```sh
# A roof 20 or more above a floor:
facet find-cells --client-dir "$CC" --facet 1 --flag Roof --other-flag Background,Surface --other-dz ..-20 \
  --near 1495,1625 --one-per 64 --limit 1
#   1477,1611 z   49 0x05A9 h  3 thatch roof          NoShoot|ArticleA|ArtUsed|Roof  land z 20  distance 18
#       with z   20 0x0AE6 h  0                      Background|Surface  dz -29
# A static that rises through a floor:
facet find-cells --client-dir "$CC" --facet 1 --height 1.. --not-name nodraw --other-flag Background,Surface \
  --other-height 0 --other-inside --near 1495,1625 --one-per 64 --limit 1
#   1493,1625 z   38 0x0865 h  6 wooden fence         Wall|Impassable|ArticleA  land z 10  distance 2
#       with z   40 0x04BA h  0 wooden boards        Background|Surface|NoShoot  dz +2
# A static whose base is under the land:
facet find-cells --client-dir "$CC" --facet 1 --land-dz 5.. --not-name nodraw --near 1495,1625 --one-per 64 --limit 1
#   1508,1612 z    5 0x1366 h  2 rock                 Impassable|ArticleA  land z 10  distance 13
```

For a tall static whose base is well below a floor, wherever its top is, take `--height 15..` and `--other-dz 15..` in place
of `--height 1..` and `--other-inside` in the second command.

### A question about neighbouring cells

`find-cells` looks at one cell at a time. For neighbours, save one area with `--json` (an object a line) and test it. This
one lists the lights with no static on the three cells in front of them (towards the viewer: greater x and y):

```sh
S=$(mktemp -d "${UODYNAMAPPER_SCRATCH:-$HOME/rust-target/uodynamapper-scratch}/world-data-XXXXXX")
facet list-area --client-dir "$CC" --facet 1 --rect 1400,1600,1500,1700 --json > "$S/area.jsonl"
python3 -I -B - "$S/area.jsonl" <<'EOF'
import json, sys
statics = [json.loads(line) for line in open(sys.argv[1])]
taken = {(s['x'], s['y']) for s in statics}
for s in statics:
    front = [(s['x'] + 1, s['y']), (s['x'], s['y'] + 1), (s['x'] + 1, s['y'] + 1)]
    if 'LightSource' in s['flags'] and not taken.intersection(front):
        print(s['x'], s['y'], s['z'], hex(s['graphic']), s['name'])
EOF
rm -r "$S"
#   1476 1699 3 0xb24 lamp post
#   1485 1699 3 0xb24 lamp post
```

The keys: `kind x y z graphic hue height name flags land_z`, `distance` with `--near`, `others` from `find-cells`; a land
record (`--land`) has `land`, the land id, in place of the graphic. A cell on the edge of the area has neighbours you did
not read: take the area a cell wider than you need.

### Another client

Enhanced Client and Kingdom Reborn packages go to `--uop`. They have no `tiledata.mul`, so name the Classic one.
Gold's Trammel is made of `map0` and difs; the tool does that by itself:

```sh
EC='/mnt/dati/_proj_local/_uo_clients/_Ultima Online Enhanced'
facet list-area --uop "$EC/facet1.uop" --tiledata "$CC/tiledata.mul" --facet 1 --rect 1490,1620,1500,1630 --flag LightSource
#   1495,1625 z   40 0x013A h 20 window               Wall|Impassable|Window|ArticleA|LightSource  land z 10
GOLD='/mnt/dati/_proj_local/_uo_clients/Ultima Online Gold'
facet count-statics --client-dir "$GOLD" --facet 1 --limit 1
#     427923 0x1796 h  0 water                Background|Impassable|Wet
```

## Turn a found place into a renderer view

The renderer takes a player position: x and y, the facet as `map`, and the z the player **stands on**. That is the
land's z, or the z of a floor (a static with `Surface`; add its height, half of it for a `Bridge`), not the z of the lamp or
roof you found. List the cells around the place (`--radius 2 --land`) and take one with a floor and no `Impassable` static:
beside the window of the first recipe, 1495,1624 at z 40.

- **A repeatable view**: add a `[[fixture]]` to
  [fixtures.toml](../renderer-reference-validation/fixtures.toml), whose header explains every key:

```toml
[[fixture]]
name = "britain-window-light-z40"
guards = "The light of a window on an upper floor."
tier = "full"
map = 1
x = 1495
y = 1624
z = 40
times = ["night"]
```

  `python3 -I -B skills/renderer-reference-validation/scripts/visual_harness.py list --tier full --only NAME` checks that
  it is read, without starting the renderer. Then record it as [that skill](../renderer-reference-validation/SKILL.md#regression-harness) says.
- **A look with one launch**: a plan with `start = [1495, 1624, 40, 1]` and a `capture` step, as
  [renderer-scripted-capture](../renderer-scripted-capture/SKILL.md) says; it also takes all the styles and zooms.
- **In a running preview**: the `teleport X Y --z Z --map FACET` command of `control.py`, then
  `wait-ready` and `capture`: [how to start the preview and send them](../../scripts/dev-helpers/renderer/README.md).

## Mistakes to avoid

- **z is the base, height is the tile's.** The top is z + height: a wall at z 40 with height 20 ends at 60, where the
  next floor lies. A floor has height 0.
- **Map 0 and map 1 are different files.** They look alike but differ in thousands of statics. Always say which facet
  a coordinate is for; the renderer's fixtures in Britain are on map 1.
- **Difs.** Leave `--difs` alone: the tool reads from `client.exe` whether that client applies them. The 2024 client
  ships `stadif` files and never applies them, so `--difs bake` gives a map it does not show. Gold does apply them.
- **Editions.** Maps 0, 1, 2 and 5 have a second edition (`map1x...`), which only some servers select. The default is
  the standard one; `--map-edition variant` reads the other.
- **Sizes and tiledata** differ between clients: maps 0 and 1 are 7168 cells wide in newer ones and 6144 in Gold. The tool
  finds both in the client's folder. A rectangle outside the map is an error, not an empty answer.
- **Flag names** are the Enhanced Client's; other tools name `ArtUsed`, `UseNewArt`, `Ignored` and `Mongen` otherwise or
  not at all. A flag says what the tile table says, not what the art shows: many windows have `LightSource`.
- **Tiles named `nodraw`** are never drawn. Leave them out with `--not-name nodraw` when you look for something to see.
- **Only the map is here.** Player houses and the items a server adds are not in these files.
- Without `--limit` a search of a whole map can print millions of lines. Count first, or set a limit.

## Check an answer

1. Read the "Reading ..." line: right facet, edition, size and client?
2. List the place again by itself (first recipe) and compare z, height and flags with what you claim.
3. "0 statics found" for one cell may be right: add `--land` to see that the cell was read. For a search it is an answer
   only if the filter is right: try it where you know one is (the window at 1495,1625 on facet 1), or drop the filters one
   by one.
4. Ask a second source: the `--uop` recipe. The EC's standard maps hold the statics of the 2024 Classic client's.
5. Report the command with the coordinates, so that the next reader can run it again.
