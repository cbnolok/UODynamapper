#!/usr/bin/env python3
"""Compare two coordinates of the liquids' environment with the Enhanced Client's own screenshots
(results/uosa_terrain_layers.md): v = 1 - R.y / stretch, and v = R.z - R.y / stretch, unfiltered and filtered.

usage: reflection_fit.py IMAGES [REFERENCES]        (needs Pillow and numpy)

IMAGES holds 1000013.dds, 1000017.dds, 2000702.dds and 2000703.dds of the client, written by
  cargo run -p uocf-devtools-cli --example ec_research -- --client CLIENT images --output IMAGES \\
    1000013 1000017 2000702 2000703
REFERENCES is docs/images/ec_reference by default. Prints the correlation of the luminance over the water."""

from pathlib import Path
import sys

from PIL import Image, ImageFilter
import numpy as np

REFERENCES = Path(__file__).resolve().parents[2] / "images" / "ec_reference"
LUMINANCE = np.array([0.3, 0.59, 0.11])
# The client's view basis on the ground (dynamapper/assets/shaders/world/ec_liquid.wesl `ec_liquid_original_view`).
RIGHT, UP, DEPTH = (0.706399321, -0.707813534), (-0.706928952, -0.705516506), (-0.0353759324, -0.0353052512)
CAMERA_DISTANCE = 10.0
BUMP_STRETCH = 16.0
# The mask keeps the water away from what is not: the blur's radius in pixels and the share left.
MASK_BLUR, MASK_SHARE = 3, 0.93
# What one screenshot cannot tell, fitted once to it: the reflection's centre and the pixels a cell spans, and the
# bump's phase (the time and the place on the map), which each formula was given at its own best.
SCENES = {
    "swamp": dict(picture="20260517_130307.png", bump=2000703, environment=2000702, stretch=2.5,
        centre=(1174.07, 708.89), cell=54.3606, one=(-0.00273, 0.37782), depth=(0.49518, 0.36807),
        one_centre=(1181.85, 709.36), one_cell=54.3761,
        water=lambda r, g, b: (b > 0.52 * g + 0.01) & (b > 1.05 * r + 0.02) & (b > 0.03)),
    "sea": dict(picture="20260517_130409.png", bump=1000013, environment=1000017, stretch=1.0,
        centre=(1418.89, 729.50), cell=45.9868, one=(0.33376, 0.08284), depth=(0.55772, 0.93814),
        one_centre=(1419.22, 730.18), one_cell=46.0065,
        water=lambda r, g, b: (b > 1.25 * r) & (b > 1.05 * g) & (b > 0.12)),
}


def read(path):
    return np.asarray(Image.open(path).convert("RGB")).astype(np.float64) / 255.0


def tap(image, u, v, filtered):
    """`image` at the repeating coordinate (u, v): its nearest texel, or four blended."""
    height, width = image.shape[:2]
    offset = 0.5 if filtered else 0.0
    x, y = (u % 1) * width - offset, (v % 1) * height - offset
    column, row = np.floor(x).astype(int), np.floor(y).astype(int)
    texel = lambda down, across: image[(row + down) % height, (column + across) % width]
    if not filtered:
        return texel(0, 0)
    across, down = (x - column)[:, None], (y - row)[:, None]
    upper = texel(0, 0) * (1 - across) + texel(0, 1) * across
    lower = texel(1, 0) * (1 - across) + texel(1, 1) * across
    return upper * (1 - down) + lower * down


def liquid(scene, bump, environment, x, y, depth, filtered):
    """The liquid's luminance at the picture's points, with R.z (`depth`) or 1 as the v coordinate's constant."""
    centre, cell = (scene["centre"], scene["cell"]) if depth else (scene["one_centre"], scene["one_cell"])
    phase = scene["depth"] if depth else scene["one"]
    # Map x runs down right on the screen, map y down left; the picture's corner is the bump's origin.
    ripple = tap(bump, (x + y) / cell / BUMP_STRETCH + phase[0], (y - x) / cell / BUMP_STRETCH + phase[1], filtered)
    dx, dy = x - centre[0], y - centre[1]
    map_x, map_y = (dx + dy) / cell, (dy - dx) / cell
    right, up, away = (a * map_x + b * map_y for a, b in (RIGHT, UP, DEPTH))
    away = away + CAMERA_DISTANCE
    length = np.sqrt(right ** 2 + up ** 2 + away ** 2)
    constant = away / length if depth else 1.0
    stretch = scene["stretch"]
    return tap(environment, right / length / stretch + ripple[:, 0], constant - up / length / stretch + ripple[:, 1],
        filtered) @ LUMINANCE


def main():
    if len(sys.argv) not in (2, 3):
        sys.exit(__doc__)
    images = Path(sys.argv[1])
    references = Path(sys.argv[2]) if len(sys.argv) == 3 else REFERENCES
    for name, scene in SCENES.items():
        picture = read(references / scene["picture"])
        water = Image.fromarray((scene["water"](*np.moveaxis(picture, 2, 0)) * 255).astype(np.uint8))
        water = np.asarray(water.filter(ImageFilter.GaussianBlur(MASK_BLUR))) > MASK_SHARE * 255
        y, x = np.nonzero(water)
        bump, environment = (read(images / f"{scene[key]}.dds") for key in ("bump", "environment"))
        print(f"{name}: {scene['picture']}, {len(x)} pixels of water")
        for depth in (False, True):
            for filtered in (False, True):
                drawn = liquid(scene, bump, environment, x + 0.5, y + 0.5, depth, filtered)
                correlation = np.corrcoef(drawn, picture[water] @ LUMINANCE)[0, 1]
                print(f"  {'R.z' if depth else '1  '} {'filtered  ' if filtered else 'unfiltered'} {correlation:6.3f}")


if __name__ == "__main__":
    main()
