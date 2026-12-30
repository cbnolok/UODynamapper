#!/usr/bin/env python3
"""Fit sprite foreshortening from matched landmarks in native animation views.

The JSON input is a list of records with a source "slot", landmark "name",
optional "ground" boolean and "pixels" mapping world direction to [u, v].
Coordinates are in the original PNG crop, with pixel centers at half-integers.
Mark ground only when the landmark is known to touch the play plane.
"""

import argparse
import json
import math
from pathlib import Path

import numpy as np

from frame_manifest import frame_pivot, read_native, view_azimuth

RENDERER_AWAY_COEFFICIENT = 1.0
RENDERER_UP_COEFFICIENT = math.sqrt(2.0)


def observations(landmark, views):
    rows = []
    for direction, pixel in sorted(landmark["pixels"].items()):
        view = views[int(direction)]
        slot = next((frame for frame in view["slots"] if frame["slot"] == landmark["slot"]), None)
        if slot is None or slot["status"] != "present":
            raise ValueError(f"{landmark['name']}: direction {direction} has no image at slot {landmark['slot']}")
        u, v = pixel
        width, height = slot["size"]
        if not (0 <= u < width and 0 <= v < height):
            raise ValueError(f"{landmark['name']}: {pixel} falls outside direction {direction}'s {width}×{height} crop")
        pivot_x, pivot_y = frame_pivot(view, slot)
        angle = math.radians(view_azimuth(view))
        rows.append((int(direction), math.cos(angle), math.sin(angle), u - pivot_x, pivot_y - v))
    return np.array(rows, dtype=float).reshape(-1, 5)


def fit_landmark_xy(landmark, rows):
    directions, cosines, sines, u, v_up = rows.T
    right = np.column_stack((cosines, sines))
    xy, _, rank, _ = np.linalg.lstsq(right, u, rcond=None)
    if rank != 2:
        raise ValueError(f"{landmark['name']}: select at least two non-opposite directions")
    away = np.column_stack((-sines, cosines)) @ xy
    return directions, xy, right @ xy - u, away, v_up


def calibrate(manifest, landmarks, up_coefficient):
    if not landmarks:
        raise ValueError("mark at least one landmark across native views")
    views = {view["direction"]: view for view in manifest["views"]}
    fitted = []
    fit_away, fit_v = [], []
    for landmark in landmarks:
        directions, xy, u_error, away, v_up = fit_landmark_xy(landmark, observations(landmark, views))
        ground = landmark.get("ground", False)
        fitted.append((landmark, directions, xy, u_error, away, v_up, ground))
        # A free landmark height contributes the same intercept to each view.
        fit_away.extend(away if ground else away - away.mean())
        fit_v.extend(v_up if ground else v_up - v_up.mean())
    away_vector, v_vector = np.array(fit_away), np.array(fit_v)
    denominator = away_vector @ away_vector
    if denominator <= np.finfo(float).eps:
        raise ValueError("the landmarks have no depth variation across these views")
    coefficient = (away_vector @ v_vector) / denominator
    if coefficient <= 0:
        raise ValueError(f"fitted away coefficient {coefficient:.3f} is nonpositive; check direction order and matches")

    def residuals(away_coefficient):
        samples = []
        squared_u_error, squared_v_error = [], []
        for landmark, directions, xy, u_error, away, v_up, ground in fitted:
            relative_v = v_up - away_coefficient * away
            height = 0.0 if ground else relative_v.mean() / up_coefficient
            v_error = relative_v - up_coefficient * height
            squared_u_error.extend(u_error ** 2)
            squared_v_error.extend(v_error ** 2)
            samples.append({
                "slot": landmark["slot"],
                "name": landmark["name"],
                "position": [*xy, height],
                "errors_px": {str(int(direction)): [du, dv]
                              for direction, du, dv in zip(directions, u_error, v_error, strict=True)},
            })
        return {
            "u_rms_px": math.sqrt(np.mean(squared_u_error)),
            "v_rms_px": math.sqrt(np.mean(squared_v_error)),
            "landmarks": samples,
        }

    return {
        "away_coefficient": coefficient,
        "up_coefficient": up_coefficient,
        "pitch_degrees": math.degrees(math.atan2(coefficient, up_coefficient)),
        "vertical_scale": math.hypot(coefficient, up_coefficient),
        "fit": residuals(coefficient),
        "renderer_away": residuals(RENDERER_AWAY_COEFFICIENT),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("landmarks", type=Path)
    parser.add_argument("--out", type=Path, help="write the JSON report here, or to stdout if omitted")
    parser.add_argument("--up-coefficient", type=float, default=RENDERER_UP_COEFFICIENT,
                        help="pixels per model unit parallel to world up (default sqrt(2))")
    args = parser.parse_args()
    if not math.isfinite(args.up_coefficient) or args.up_coefficient <= 0:
        parser.error("--up-coefficient must be finite and positive")
    try:
        report = calibrate(read_native(args.manifest, full_uo_set=False), json.loads(args.landmarks.read_text()),
                           args.up_coefficient)
        output = json.dumps(report, indent=2, allow_nan=False) + "\n"
        if args.out:
            args.out.write_text(output)
        else:
            print(output, end="")
    except (OSError, KeyError, TypeError, ValueError) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
