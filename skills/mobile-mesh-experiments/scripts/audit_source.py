#!/usr/bin/env python3
"""Check manual landmark and scoring-circle registration against a native export."""

import argparse
from collections import Counter
import json
from pathlib import Path
import sys

import numpy as np

MOBILE_TOOLS = Path(__file__).resolve().parents[3] / "scripts/mobile3d"
sys.path.insert(0, str(MOBILE_TOOLS))

from prepare_native_folds import read_native
from preview import source_image
from reconstruct import DEFAULT_ALPHA


PIXEL_CENTER = 0.5


def audit(source, marks, regions):
    manifest = read_native(source)
    slots = {(v["direction"], f["slot"]): (v, f) for v in manifest["views"]
             for f in v["slots"] if f["status"] == "present"}
    masks = {}

    def mask_at(direction, slot):
        key = direction, slot
        if key not in slots:
            raise ValueError(f"direction {direction} pose {slot}: source frame is absent")
        if key not in masks:
            sprite, _ = source_image(source, *slots[key])
            masks[key] = np.asarray(sprite.getchannel("A")) >= DEFAULT_ALPHA
        return masks[key]

    counts, landmarks = Counter(), Counter()
    seen = set()
    for row in marks:
        slot, name = row["slot"], row["name"]
        if (slot, name) in seen or not row["pixels"]:
            raise ValueError(f"pose {slot} {name}: duplicate or empty landmark")
        seen.add((slot, name))
        for facing, uv in row["pixels"].items():
            direction = int(facing)
            mask = mask_at(direction, slot)
            point = np.asarray(uv, dtype=float)
            if point.shape != (2,) or not np.isfinite(point).all() or np.any(point % 1 != PIXEL_CENTER):
                raise ValueError(f"direction {direction} pose {slot} {name}: expected a native pixel center")
            x, y = np.floor(point).astype(int)
            if not (0 <= y < mask.shape[0] and 0 <= x < mask.shape[1] and mask[y, x]):
                raise ValueError(f"direction {direction} pose {slot} {name}: {uv} is outside source foreground")
            landmarks[name] += 1
            counts[direction] += 1

    coverage = []
    for row in regions:
        direction, slot = row["direction"], row["slot"]
        mask = mask_at(direction, slot)
        x, y = row["center_px"]
        radius = row["radius_px"]
        if not np.isfinite((x, y, radius)).all() or radius <= 0:
            raise ValueError(f"direction {direction} pose {slot}: invalid scoring circle")
        py, px = np.ogrid[:mask.shape[0], :mask.shape[1]]
        covered = (px + PIXEL_CENTER - x) ** 2 + (py + PIXEL_CENTER - y) ** 2 <= radius ** 2
        foreground = int((covered & mask).sum())
        if not foreground:
            raise ValueError(f"direction {direction} pose {slot} {row['part']}: circle misses source foreground")
        coverage.append({"direction": direction, "slot": slot, "part": row["part"],
                         "foreground_px": foreground, "background_px_in_crop": int((covered & ~mask).sum())})
    return {"source": str(source.resolve()), "package_hash64": manifest["package_hash64"],
            "alpha_cutoff": DEFAULT_ALPHA, "marks_by_direction": dict(sorted(counts.items())),
            "marks_by_name": dict(sorted(landmarks.items())), "regions": coverage}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, required=True)
    parser.add_argument("--marks", type=Path)
    parser.add_argument("--regions", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    if not (args.marks or args.regions):
        parser.error("provide --marks, --regions, or both")
    try:
        marks = json.loads(args.marks.read_text()) if args.marks else []
        regions = json.loads(args.regions.read_text()) if args.regions else []
        args.out.write_text(json.dumps(audit(args.source, marks, regions), indent=2, allow_nan=False) + "\n")
    except (OSError, KeyError, TypeError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
