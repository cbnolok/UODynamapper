#!/usr/bin/env python3
"""Build matched per-pose hulls with each native direction held out in turn."""

import argparse
import json
from pathlib import Path
from types import SimpleNamespace

import numpy as np

from calibrate import RENDERER_UP_COEFFICIENT, calibrate, observations
from frame_manifest import FRAME_IMAGE_FIELDS, read_native, select_directions, view_azimuth
from reconstruct import (
    DEFAULT_ALPHA, DEFAULT_MARGIN_PX, DEFAULT_RESOLUTION, MAX_RESOLUTION,
    MIN_FIT_VIEWS, MIN_RESOLUTION, RENDERER_PITCH_DEG, RENDERER_VERTICAL_SCALE,
    clip_bounds, read_clip, reconstruct,
)


MODELS = ("renderer", "calibrated")
IDENTITY_FIELDS = ("family", "body", "package_hash64", "flying_enabled")


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2, allow_nan=False) + "\n")


def retained_manifest(original, input_path, holdout):
    views = []
    for view in original["views"]:
        slots = []
        for slot in view["slots"]:
            if view["direction"] == holdout:
                slots.append({**slot, "status": "missing", **dict.fromkeys(k for k in FRAME_IMAGE_FIELDS if k in slot)})
            elif slot["status"] == "present":
                slots.append({**slot, "png": str(input_path.parent / slot["png"])})
            else:
                slots.append(slot)
        views.append({**view, "slots": slots})
    return {**original, "views": views}


def camera_marks(marks, calibration_manifest, holdout):
    views = {v["direction"]: v for v in calibration_manifest["views"]}
    usable, omitted = [], []
    for mark in marks:
        row = {**mark, "pixels": {d: uv for d, uv in mark["pixels"].items() if int(d) != holdout}}
        sample = observations(row, views) if row["pixels"] else np.empty((0, 5))
        if len(sample) >= 2 and np.linalg.matrix_rank(sample[:, 1:3]) == 2:
            usable.append(row)
        else:
            omitted.append({"slot": row["slot"], "name": row["name"], "retained_views": list(row["pixels"])})
    return usable, omitted


def fit_fold(args, source, calibration_source, marks, holdout):
    retained = tuple(d for d in select_directions(source, None) if d != holdout)
    fitting_manifest = retained_manifest(source, args.source.resolve(), holdout)
    root = args.out / f"fold-{holdout}"
    root.mkdir(parents=True, exist_ok=False)
    train = root / "retained.json"
    write_json(train, fitting_manifest)
    parameters = {"renderer": (RENDERER_PITCH_DEG, RENDERER_VERTICAL_SCALE)}
    if "calibrated" in args.models:
        calibration_manifest = retained_manifest(calibration_source, args.calibration_source.resolve(), holdout)
        kept, omitted = camera_marks(marks, calibration_manifest, holdout)
        calibration = calibrate(calibration_manifest, kept, RENDERER_UP_COEFFICIENT)
        write_json(root / "retained-landmarks.json", kept)
        write_json(root / "omitted-landmarks.json", omitted)
        write_json(root / "camera.json", calibration)
        parameters["calibrated"] = calibration["pitch_degrees"], calibration["vertical_scale"]
    configs = {name: SimpleNamespace(manifest=train, alpha=DEFAULT_ALPHA, azimuth_sign=1, azimuth_offset=0.,
                                     exclude_direction=[holdout], margin=DEFAULT_MARGIN_PX,
                                     slot=[], resolution=args.resolution,
                                     pitch=parameters[name][0], vertical_scale=parameters[name][1])
               for name in args.models}
    ranges = []
    for cfg in configs.values():
        poses, states = read_clip(train, cfg)
        cfg.slot = [slot for slot, status in states.items()
                    if any(status.get(direction) != "skipped" for direction in retained)]
        if not cfg.slot:
            raise ValueError(f"fold {holdout}: no playable slots")
        incomplete = [slot for slot in cfg.slot if tuple(sorted(poses.get(slot, ()))) != retained]
        if incomplete:
            raise ValueError(f"fold {holdout}: missing retained silhouette at slots {incomplete}")
        ranges.append(clip_bounds([poses[slot] for slot in cfg.slot], retained, cfg.margin))
    bounds = (np.array(args.bounds).reshape(2, 3) if args.bounds else
              np.vstack((np.min([r[0] for r in ranges], axis=0), np.max([r[1] for r in ranges], axis=0))))
    write_json(root / "shared-bounds.json", bounds.tolist())
    for name, cfg in configs.items():
        cfg.out = root / name
        cfg.bounds = bounds.ravel().tolist()
        reconstruct(cfg)
        report = json.loads((cfg.out / "report.json").read_text())
        if not report["poses"] or any(row["status"] != "ok" for row in report["poses"]):
            raise ValueError(f"fold {holdout} {name}: incomplete or truncated mesh sequence")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("source", "out"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    parser.add_argument("--landmarks", type=Path, help="required when fitting a calibrated camera")
    parser.add_argument("--calibration-source", type=Path)
    parser.add_argument("--directions", nargs="+", type=int, help="held-out direction IDs (default: all native views)")
    parser.add_argument("--models", nargs="+", choices=MODELS, default=MODELS)
    parser.add_argument("--resolution", type=int, default=DEFAULT_RESOLUTION)
    parser.add_argument("--bounds", type=float, nargs=6)
    args = parser.parse_args()
    args.calibration_source = args.calibration_source or args.source
    try:
        if not MIN_RESOLUTION <= args.resolution <= MAX_RESOLUTION:
            raise ValueError(f"resolution must be in [{MIN_RESOLUTION}, {MAX_RESOLUTION}]")
        if args.bounds and (not np.isfinite(args.bounds).all() or np.any(np.subtract(args.bounds[3:], args.bounds[:3]) <= 0)):
            raise ValueError("bounds need finite increasing limits on each axis")
        source, calibration_source = read_native(args.source), read_native(args.calibration_source)
        if any(source.get(key) != calibration_source.get(key) for key in IDENTITY_FIELDS):
            raise ValueError("calibration and fit must use the same local body and package route")
        azimuths = {v["direction"]: view_azimuth(v) for v in source["views"]}
        if azimuths != {v["direction"]: view_azimuth(v) for v in calibration_source["views"]}:
            raise ValueError("calibration and fit must use the same direction IDs and azimuths")
        if len(azimuths) <= MIN_FIT_VIEWS:
            raise ValueError(f"a holdout needs at least {MIN_FIT_VIEWS} other source directions")
        if "calibrated" in args.models and not args.landmarks:
            raise ValueError("--landmarks is required for the calibrated camera")
        marks = json.loads(args.landmarks.read_text()) if args.landmarks else []
        for holdout in select_directions(source, args.directions):
            fit_fold(args, source, calibration_source, marks, holdout)
    except (OSError, KeyError, TypeError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
