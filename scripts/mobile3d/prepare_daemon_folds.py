#!/usr/bin/env python3
"""Prepare and carve the five native leave-one-direction-out daemon folds."""

import argparse
import json
from pathlib import Path
import subprocess
import sys

from calibrate import RENDERER_UP_COEFFICIENT, calibrate
from reconstruct import NATIVE_DIRECTIONS
from wing_proxy import DAEMON_BODY, WALK_ACTION


HERE = Path(__file__).resolve().parent
STAND_ACTION = 25
HULL_BOUNDS = (-144, -144, -48, 144, 144, 144)
GRID_RESOLUTION = 149
STAND_MARKS = HERE / "daemon-stand-landmarks.json"
WALK_MARKS = HERE / "daemon-walk-wing-landmarks.json"


def read_source(path, action):
    document = json.loads(path.read_text())
    if (document["family"], document["body"], document["action"]) != ("ec", DAEMON_BODY, action):
        raise ValueError(f"{path}: expected the Enhanced daemon's action {action}")
    views = document["views"]
    if tuple(sorted(view["direction"] for view in views)) != NATIVE_DIRECTIONS or any(v["mirrored"] for v in views):
        raise ValueError(f"{path}: expected five native views")
    return document


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2, allow_nan=False) + "\n")


def remove_direction(marks, direction):
    return [{**mark, "pixels": {d: uv for d, uv in mark["pixels"].items() if int(d) != direction}}
            for mark in marks]


def walk_input(walk, source, direction):
    views = []
    for view in walk["views"]:
        slots = []
        for frame in view["slots"]:
            if view["direction"] == direction:
                slots.append({**frame, "status": "missing", "png": None, "anchor_px": None, "size": None})
            elif frame["status"] == "present":
                slots.append({**frame, "png": str(source.parent / frame["png"])})
            else:
                slots.append(frame)
        views.append({**view, "slots": slots})
    return {**walk, "views": views}


def run(args):
    stand = read_source(args.stand, STAND_ACTION)
    walk = read_source(args.walk, WALK_ACTION)
    if walk["package_hash64"] != stand["package_hash64"]:
        raise ValueError("stand and walk must use the same local animation package")
    stand_marks = json.loads(STAND_MARKS.read_text())
    walk_marks = json.loads(WALK_MARKS.read_text())
    for direction in sorted(set(args.directions)):
        folder = args.out / f"fold-{direction}"
        folder.mkdir(parents=True, exist_ok=False)
        stand_input = {**stand, "views": [v for v in stand["views"] if v["direction"] != direction]}
        marks = remove_direction(stand_marks, direction)
        camera = calibrate(stand_input, marks, RENDERER_UP_COEFFICIENT)
        write_json(folder / "camera.json", camera)
        write_json(folder / "stand-marks.json", marks)
        write_json(folder / "wing-marks.json", remove_direction(walk_marks, direction))
        walk_manifest = folder / "walk-fit-input.json"
        write_json(walk_manifest, walk_input(walk, args.walk.resolve(), direction))
        subprocess.run(
            [sys.executable, "-B", str(HERE / "reconstruct.py"), str(walk_manifest),
             "--exclude-direction", str(direction), "--pitch", str(camera["pitch_degrees"]),
             "--vertical-scale", str(camera["vertical_scale"]), "--bounds", *map(str, HULL_BOUNDS),
             "--resolution", str(GRID_RESOLUTION), "--out", str(folder / "hulls")],
            check=True,
        )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("stand", "walk", "out"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    parser.add_argument("--directions", nargs="+", type=int, choices=NATIVE_DIRECTIONS, default=NATIVE_DIRECTIONS)
    run(parser.parse_args())


if __name__ == "__main__":
    main()
