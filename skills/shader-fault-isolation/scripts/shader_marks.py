#!/usr/bin/env python3
"""Mark what a shader does with flat colours, and read the marks back from a picture.

  tree OUT_TREE --marks NAME|FILE.toml ...   a copy of a checkout's assets (links) with the marked shaders
      [--tree CHECKOUT] [--set FILE:SECTION.KEY=VALUE ...]
  check [--tree CHECKOUT]                    do the marks of this skill still fit the shaders?
  colours PNG ... [--box X,Y,W,H]            the share of each mark colour, and where it is
  at X,Y [X,Y ...] PNG [PNG ...] [--radius N]
                                             pixels (or the squares around them) in several pictures
  cells PNG --start X,Y [--zoom Z] --at X,Y [...]
                                             the map cell that drew a pixel, from a picture of the marks "cells"
  influence BASE WITHOUT MARKED --colour NAME [--out PNG] [--levels N]
                                             where taking something away changes the picture though it is not drawn there

A marks file is a list of exact text replacements; each `old` must occur once in its file:

  [[edit]]
  file = "shaders/world/land/main.wesl"     # below dynamapper/assets
  old = "  out.color = land_color(in);"
  new = \"\"\"...\"\"\"

Run a build with the marked shaders by giving OUT_TREE as --tree to scripted_capture.py or visual_harness.py. The
checkout itself is never edited. Exit status: 0 done, 1 a mark does not fit or something was not found, 2 bad arguments.
"""
import argparse
import sys
import tomllib
from pathlib import Path

import numpy as np
from PIL import Image

SCRIPT = Path(__file__).resolve()
SKILLS = SCRIPT.parents[2]
REPO = SKILLS.parent
MARKS = SCRIPT.parents[1] / 'marks'
sys.path.insert(0, str(SKILLS / 'renderer-profiling/scripts'))
sys.path.insert(0, str(SKILLS / 'renderer-reference-validation/scripts'))
import frame_profile  # noqa: E402
import visual_harness as vh  # noqa: E402

# A channel this near 0 or 255 is a mark's: fog and dithering move one by a few levels.
MARK_LEVELS = 12
COLOURS = {'red': (1, 0, 0), 'green': (0, 1, 0), 'blue': (0, 0, 1), 'yellow': (1, 1, 0), 'magenta': (1, 0, 1),
           'cyan': (0, 1, 1), 'white': (1, 1, 1), 'black': (0, 0, 0)}
CELL_STEP, CELL_BASE, CELLS = 8, 4, 32
CELL_KINDS = {60: 'land', 124: 'ground static', 188: 'upright static', 252: 'mobile'}
# Half a cell's width and half its height on screen at zoom 1, in pixels.
CELL_HALF_PIXELS = 22
# A coded channel may be off by this much and still be read.
CELL_LEVELS = 2
INFLUENCE_LEVELS = 4
SHOWN_PLACES = 3


class MarkError(Exception):
    """A marks file that cannot be used, or does not fit the shaders."""


def marks_file(name):
    path = MARKS / f'{name}.toml'
    if path.is_file():
        return path
    if Path(name).is_file():
        return Path(name)
    raise MarkError(f'{name}: no such marks; the skill has {", ".join(sorted(p.stem for p in MARKS.glob("*.toml")))}, '
                    'or give the path of a .toml file')


def read_marks(path):
    try:
        edits = tomllib.loads(path.read_text())['edit']
    except (tomllib.TOMLDecodeError, KeyError) as error:
        raise MarkError(f'{path}: not a list of [[edit]] tables: {error}') from error
    for number, edit in enumerate(edits, 1):
        if set(edit) != {'file', 'old', 'new'}:
            raise MarkError(f'{path}, edit {number}: needs exactly the keys file, old and new')
    return edits


def apply_marks(assets, names):
    """The marked text of every file the marks change: {path below assets: text}."""
    texts = {}
    for name in names:
        path = marks_file(name)
        for number, edit in enumerate(read_marks(path), 1):
            rel, old = edit['file'], edit['old']
            if rel not in texts:
                if not (assets / rel).is_file():
                    raise MarkError(f'{path}, edit {number}: no file {assets / rel}')
                texts[rel] = (assets / rel).read_text()
            count = texts[rel].count(old)
            if count != 1:
                raise MarkError(f'{path}, edit {number}: its `old` text occurs {count} times in {rel}, not once. Open '
                                f'that file, find the line that does this now, and correct `old`:\n{old}')
            texts[rel] = texts[rel].replace(old, edit['new'])
    return texts


def make_tree(args):
    assets = args.tree.resolve() / 'dynamapper/assets'
    texts = apply_marks(assets, args.marks)
    frame_profile.probe_tree(argparse.Namespace(tree=args.tree, out=args.out, replace=[], set=args.set))
    for rel, text in texts.items():
        target = args.out.resolve() / 'dynamapper/assets' / rel
        target.unlink()
        target.write_text(text)
        print(f'{rel}: marked')
    return 0


def check(args):
    bad = 0
    for path in sorted(MARKS.glob('*.toml')):
        try:
            texts = apply_marks(args.tree.resolve() / 'dynamapper/assets', [path.stem])
            print(f'{path.stem}: fits ({", ".join(texts)})')
        except MarkError as error:
            bad += 1
            print(f'{path.stem}: DOES NOT FIT: {error}')
    return 1 if bad else 0


def mark_mask(image, colour):
    """Where `image` (height x width x 3) has the mark `colour`."""
    wanted = np.array(COLOURS[colour]) * 255
    return (np.abs(image.astype(int) - wanted) <= MARK_LEVELS).all(axis=-1)


def colour_name(rgb):
    for name in COLOURS:
        if mark_mask(np.array(rgb).reshape(1, 1, 3), name)[0, 0]:
            return name
    return ''


def numbers(text, count, what):
    try:
        values = tuple(int(part) for part in text.split(','))
    except ValueError:
        values = ()
    if len(values) != count:
        raise argparse.ArgumentTypeError(f'{text}: needs {what}')
    return values


def point(text):
    return numbers(text, 2, 'X,Y')


def box(text):
    return numbers(text, 4, 'X,Y,WIDTH,HEIGHT')


def colours(args):
    for path in args.png:
        image = vh.png_rgb(path)
        x0, y0 = 0, 0
        if args.box:
            x0, y0, width, height = args.box
            image = image[y0:y0 + height, x0:x0 + width]
        if not image.size:
            raise MarkError(f'{path}: the box lies outside the picture')
        print(path)
        rest = 100.0
        for name in COLOURS:
            mask = mark_mask(image, name)
            count = int(mask.sum())
            if not count:
                continue
            share = 100.0 * count / mask.size
            rest -= share
            rows, columns = np.nonzero(mask)
            print(f'  {name:8} {share:6.2f} %  {count:8} pixels  in x {columns.min() + x0}-{columns.max() + x0}, '
                  f'y {rows.min() + y0}-{rows.max() + y0}')
        print(f'  {"no mark":8} {max(rest, 0.0):6.2f} %')
    return 0


def pixel(image, path, x, y):
    height, width = image.shape[:2]
    if not (0 <= x < width and 0 <= y < height):
        raise MarkError(f'{x},{y} lies outside {path} ({width} x {height})')
    return tuple(int(value) for value in image[y, x])


def at(args):
    points, paths = [], []
    for word in args.where:
        try:
            points.append(point(word))
        except argparse.ArgumentTypeError:
            paths.append(Path(word))
    if not points or not paths:
        raise MarkError('at needs a pixel X,Y or more, and a picture or more')
    for path in paths:
        image = vh.png_rgb(path)
        print(path)
        for x, y in points:
            pixel(image, path, x, y)
            for row in range(max(y - args.radius, 0), min(y + args.radius + 1, image.shape[0])):
                columns = range(max(x - args.radius, 0), min(x + args.radius + 1, image.shape[1]))
                values = [pixel(image, path, column, row) for column in columns]
                print(f'  {columns[0]},{row}: ' + ' | '.join(
                    f'{red:3},{green:3},{blue:3} {colour_name((red, green, blue)):7}' for red, green, blue in values))
    return 0


def nearest_cell(remainder, near):
    """The coordinate nearest to `near` that has this remainder modulo CELLS."""
    return near + (remainder - near + CELLS // 2) % CELLS - CELLS // 2


def decode_cell(rgb, near):
    """(kind, x, y) of a pixel of the marks "cells", or None where no mark was drawn or two were mixed."""
    kind = next((name for level, name in CELL_KINDS.items() if abs(rgb[2] - level) <= CELL_LEVELS), None)
    cell = []
    for value, middle in zip(rgb[:2], near):
        step = round((value - CELL_BASE) / CELL_STEP)
        if kind is None or not 0 <= step < CELLS or abs(value - CELL_BASE - CELL_STEP * step) > CELL_LEVELS:
            return None
        cell.append(nearest_cell(step, middle))
    return (kind, *cell)


def expected_cell(x, y, size, middle, zoom):
    """The map cell about where the isometric view shows pixel x,y of a `size` (width, height) picture, at the height of
    the `middle` cell. Another height moves it by one cell in x and y per 11 z, far less than the code's CELLS."""
    right = (x - size[0] / 2) * zoom / CELL_HALF_PIXELS
    down = (y - size[1] / 2) * zoom / CELL_HALF_PIXELS
    return round(middle[0] + (down + right) / 2), round(middle[1] + (down - right) / 2)


def cells(args):
    image = vh.png_rgb(args.png)
    size = image.shape[1], image.shape[0]
    missing = 0
    for x, y in args.at:
        rgb = pixel(image, args.png, x, y)
        found = decode_cell(rgb, expected_cell(x, y, size, args.start, args.zoom))
        missing += found is None
        print(f'{x},{y}: ' + (f'{found[0]} of cell {found[1]},{found[2]}' if found
                             else f'no cell ({rgb}): an edge, the blended pass or nothing drawn; try a pixel beside it'))
    return 1 if missing else 0


def influence(args):
    base, without, marked = (vh.png_rgb(path) for path in (args.base, args.without, args.marked))
    if not base.shape == without.shape == marked.shape:
        raise MarkError('the three pictures differ in size: take them with one plan')
    drawn = mark_mask(marked, args.colour)
    changed = np.abs(base.astype(int) - without.astype(int)).max(axis=-1) > args.levels
    hidden = changed & ~drawn
    print(f'drawn ({args.colour}): {int(drawn.sum())} pixels; changed without it: {int(changed.sum())}; '
          f'changed where it is not drawn: {int(hidden.sum())}')
    rows, columns = np.nonzero(hidden)
    for index in np.linspace(0, len(rows) - 1, min(SHOWN_PLACES, len(rows))).astype(int):
        print(f'  such as {columns[index]},{rows[index]}')
    if args.out:
        shown = (base * 0.6).astype(np.uint8)
        shown[drawn] = (0, 0, 160)
        shown[hidden] = (255, 0, 0)
        Image.fromarray(shown).save(args.out)
        print(f'{args.out}: red changed but not drawn there, blue drawn')
    return 0


def parser():
    top = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = top.add_subparsers(dest='command', required=True)
    p = commands.add_parser('tree', help='a tree with marked shaders')
    p.add_argument('out', type=Path, metavar='OUT_TREE')
    p.add_argument('--marks', nargs='+', default=[], metavar='NAME|FILE')
    p.add_argument('--tree', type=Path, default=REPO, help='the checkout the build was made from (default this one)')
    p.add_argument('--set', action='append', default=[], metavar='FILE:SECTION.KEY=VALUE',
                   help='as in frame_profile.py probe-tree')
    p.set_defaults(run=make_tree)
    p = commands.add_parser('check', help='do the marks of this skill fit?')
    p.add_argument('--tree', type=Path, default=REPO)
    p.set_defaults(run=check)
    p = commands.add_parser('colours', help='the share and place of each mark colour')
    p.add_argument('png', type=Path, nargs='+')
    p.add_argument('--box', type=box, metavar='X,Y,W,H')
    p.set_defaults(run=colours)
    p = commands.add_parser('at', help='one pixel in several pictures')
    p.add_argument('where', nargs='+', metavar='X,Y|PNG', help='pixels and pictures, as many as you like of each')
    p.add_argument('--radius', type=int, default=0)
    p.set_defaults(run=at)
    p = commands.add_parser('cells', help='the map cell that drew a pixel')
    p.add_argument('png', type=Path)
    p.add_argument('--start', type=point, required=True, metavar='X,Y', help="the plan's start: the cell in the middle")
    p.add_argument('--zoom', type=float, default=1.0, help="the view's zoom (default 1); not for a free camera")
    p.add_argument('--at', type=point, nargs='+', required=True, metavar='X,Y', help='pixels')
    p.set_defaults(run=cells)
    p = commands.add_parser('influence', help='changes where the thing taken away is not drawn')
    for name in ('base', 'without', 'marked'):
        p.add_argument(name, type=Path)
    p.add_argument('--colour', choices=COLOURS, required=True)
    p.add_argument('--levels', type=int, default=INFLUENCE_LEVELS)
    p.add_argument('--out', type=Path)
    p.set_defaults(run=influence)
    return top


def main():
    args = parser().parse_args()
    try:
        return args.run(args)
    except (MarkError, OSError) as error:
        print(f'shader_marks.py: {error}', file=sys.stderr)
        return 1


if __name__ == '__main__':
    sys.exit(main())
