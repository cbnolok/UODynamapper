#!/usr/bin/env python3
"""Random free camera poses around known places, as a fixtures file for the regression harness.

  pose_fixtures.py OUT.toml --place NAME [...] --count N [--seed S] [--low] [--camera CAMERA] [--time TIME]

  visual_harness.py record before --fixtures OUT.toml --window 1900x1000 --binary <old dynamapper>
  visual_harness.py compare before after --fixtures OUT.toml --binary <new dynamapper>

The fixed views see each place from one side. Turned and low cameras find what those cannot: surfaces at one depth
whose order changes with the view, cards the near plane cuts, light masks that fit the isometric view alone.

Every other pose looks at the place from 12 to 150 tiles away, turned any way, so a few look up from under the ground;
the rest stand among the things there, up to 4.5 units over the ground, and look around. With --low every pose stands
0.3 to 2.5 units over the ground and looks up from the isometric view's slope, so that plants, walls and their shadows
fill the picture.

Each place gets N poses, each captured once in all four styles. The same arguments write the same file, a larger
--count keeps the first poses, another --seed gives others. No pixel may differ by more than one level. Compare two runs
of one binary first: they show which poses do not repeat that well by themselves.
"""
import argparse
import math
import random
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import frame_benchmark  # noqa: E402
import visual_harness as vh  # noqa: E402

# Name: (x, y, z, map) of the place the poses are around, and what stands there.
PLACES = {
    'slate': (1488, 1686, 20, 1),   # Britain: houses on a slope under slate and shingle roofs
    'house': (1409, 1596, 30, 1),   # Britain: a house of several floors on the river bank
    'yew': (620, 1020, 0, 0),       # the Yew forest: dense foliage
    'keep': (1333, 1597, 50, 1),    # inside Britain's keep: stacked walls, floors and battlements
    'mine': (2557, 499, 0, 1),      # the mouth of the Minoc mine: cave floor, rock walls, the hill over them
    'termur': (676, 3515, -14, 5),  # Ter Mur: tall buildings below height 0
    'field': (2112, 791, 0, 1),     # open land west of Yew
    'lamps': (1476, 1706, 0, 1),    # Britain: lamp posts and shop windows
    'shore': (1447, 1790, -5, 1),   # the shore south of Britain: sea, banks and land
    'deceit': (5183, 727, 0, 1),    # the swamp by Deceit: flat pieces turned in the ground plane
}
# World units: a tile is one unit, and so are 11 steps of the map's z.
Z_TO_WORLD = 4 / 44
# The isometric view's right, up and back axes (x, height, y), from which a pose's turn starts.
ISOMETRIC_AXES = tuple(tuple(v / math.hypot(*axis) for v in axis) for axis in ((1, 0, -1), (-1, 2, -1), (1, 1, 1)))
# How far above its ground a place is looked at.
FOCUS_HEIGHT = 0.5
# Poses that look at the place: the distances are drawn evenly by ratio, so near and far views come up as often.
DISTANCE = (12.0, 150.0)
AROUND_TURN = (-180, 180), (-35, 35), (-15, 15)
# Every other one of them is turned right, where the row a wall's cap is moved back to comes nearer than the wall
# (art/depth.wesl).
RIGHT_TURN = (-75, -20), (-15, 15)
# Poses among the things of the place, and those of --low: the tiles around it and the heights they stand in.
AMONG_TILES, AMONG_HEIGHT, AMONG_TURN = 7.0, (0.3, 4.5), ((-180, 180), (-10, 50))
LOW_TILES, LOW_HEIGHT, LOW_TURN = 12.0, (0.3, 2.5), ((-180, 180), (0, 40))
DECIMALS = 3


def even_by_ratio(rng, low, high):
    return math.exp(rng.uniform(math.log(low), math.log(high)))


def back_axis(yaw, pitch):
    """The direction from what the camera looks at to the camera. Roll does not change it."""
    yaw, pitch = math.radians(yaw), math.radians(pitch)
    amounts = math.cos(pitch) * math.sin(yaw), -math.sin(pitch), math.cos(pitch) * math.cos(yaw)
    return [sum(amount * axis[i] for amount, axis in zip(amounts, ISOMETRIC_AXES)) for i in range(3)]


def drawn_turn(rng, yaw, pitch, roll=None):
    """A turn drawn from its ranges, in degrees from the isometric view; one without a range for roll has none."""
    return rng.uniform(*yaw), rng.uniform(*pitch), rng.uniform(*roll) if roll else 0.0


def wide_pose(rng, index, x, ground, y):
    """The position and turn of one pose of the wide range."""
    if index % 2:
        position = (x + rng.uniform(-AMONG_TILES, AMONG_TILES), ground + rng.uniform(*AMONG_HEIGHT),
                    y + rng.uniform(-AMONG_TILES, AMONG_TILES))
        return position, drawn_turn(rng, *AMONG_TURN)
    turn = drawn_turn(rng, *(AROUND_TURN if index % 4 else RIGHT_TURN))
    distance = even_by_ratio(rng, *DISTANCE)
    focus = x, ground + FOCUS_HEIGHT, y
    return [at + distance * back for at, back in zip(focus, back_axis(*turn[:2]))], turn


def low_pose(rng, x, ground, y):
    """The position and turn of one pose of --low."""
    position = (x + rng.uniform(-LOW_TILES, LOW_TILES), ground + even_by_ratio(rng, *LOW_HEIGHT),
                y + rng.uniform(-LOW_TILES, LOW_TILES))
    return position, drawn_turn(rng, *LOW_TURN)


def place_poses(place, count, seed, low):
    x, y, z, _ = PLACES[place]
    # The middle of the tile.
    x, ground, y = x + 0.5, z * Z_TO_WORLD, y + 0.5
    rng = random.Random(f'{seed}/{place}/{"low" if low else "wide"}')
    return [low_pose(rng, x, ground, y) if low else wide_pose(rng, index, x, ground, y) for index in range(count)]


def fixtures_text(places, count, seed, low, camera, time_of_day):
    arguments = f'--place {" ".join(places)} --count {count} --seed {seed}{" --low" if low else ""} ' \
                f'--camera {camera} --time {time_of_day}'
    sources = ', '.join(f'{style} = ["{"/".join(pair)}"]' for style, pair in frame_benchmark.STYLE_SOURCES.items())
    lines = ['# Random free camera poses for the regression harness (scripts/visual_harness.py), made by',
             f'#   pose_fixtures.py OUT.toml {arguments}', '', '[defaults]',
             f'times = ["{time_of_day}"]', f'styles = {vh.toml_literal(list(vh.STYLES))}', 'zoom = 1.0',
             f'camera = "{camera}"',
             f'tolerance = {{ pixel_threshold = {vh.ROUNDING_LEVELS}, changed_pct = 0.0 }}',
             f'sources = {{ {sources} }}', f'quick_sources = {{ {sources} }}']
    for place in places:
        x, y, z, map_id = PLACES[place]
        for index, pose in enumerate(place_poses(place, count, seed, low)):
            position, turn = ([round(value, DECIMALS) for value in values] for values in pose)
            lines += ['', '[[fixture]]', f'name = "{place}{"-low" if low else ""}-{index:02d}"',
                      'guards = "A random pose: depth ties, near plane cuts, light masks in a turned view."',
                      'tier = "quick"', f'map = {map_id}', f'x = {x}', f'y = {y}', f'z = {z}',
                      f'pose = {{ position = {vh.toml_literal(position)}, turn = {vh.toml_literal(turn)} }}']
    return '\n'.join(lines) + '\n'


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('out', type=Path, metavar='OUT.toml')
    parser.add_argument('--place', required=True, nargs='+', choices=PLACES, metavar='NAME', help=', '.join(PLACES))
    parser.add_argument('--count', required=True, type=vh.positive(int), metavar='N', help='poses for each place')
    parser.add_argument('--seed', type=int, default=0, metavar='S', help='another number, other poses (default 0)')
    parser.add_argument('--low', action='store_true', help='stand close to the ground, among plants and walls')
    parser.add_argument('--camera', choices=vh.CAMERAS, default='orthographic', help='default: %(default)s')
    parser.add_argument('--time', choices=vh.TIMES, default='afternoon', help='default: %(default)s')
    args = parser.parse_args()
    places = list(dict.fromkeys(args.place))
    args.out.write_text(fixtures_text(places, args.count, args.seed, args.low, args.camera, args.time))
    vh.log(f'{args.out}: {len(places) * args.count} poses, {len(places) * args.count * len(vh.STYLES)} captures')
    return 0


if __name__ == '__main__':
    sys.exit(main())
