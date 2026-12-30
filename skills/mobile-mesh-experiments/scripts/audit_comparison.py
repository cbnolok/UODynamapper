#!/usr/bin/env python3
"""Check the registered archives, holdouts, invariant bands and decoded previews."""

import argparse
import json
from pathlib import Path
import sys

import numpy as np
from PIL import Image

MOBILE_TOOLS = Path(__file__).resolve().parents[3] / "scripts/mobile3d"
sys.path.insert(0, str(MOBILE_TOOLS))

from compare_native_folds import mesh
from frame_manifest import FRAME_IMAGE_FIELDS, frame_pivot, view_azimuth
from prepare_native_folds import read_native


IDENTITY = ("schema_version", "package_hash64", "family", "body", "action", "flying_enabled")


def require(ok, message):
    if not ok:
        raise ValueError(message)


def validate_split(source, source_path, filtered_path, holdout):
    filtered = read_native(filtered_path)
    require(all(filtered.get(key) == source.get(key) for key in IDENTITY),
            f"{filtered_path}: mismatch with scoring clip identity")
    views = {v["direction"]: v for v in source["views"]}
    require({v["direction"] for v in filtered["views"]} == views.keys(),
            f"{filtered_path}: direction set differs from scoring clip")
    for candidate in filtered["views"]:
        direction = candidate["direction"]
        original = views[direction]
        require({k: v for k, v in original.items() if k != "slots"}
                == {k: v for k, v in candidate.items() if k != "slots"},
                f"{filtered_path}: direction {direction} metadata differs")
        require(len(candidate["slots"]) == len(original["slots"]), f"{filtered_path}: slot count differs")
        for before, after in zip(original["slots"], candidate["slots"], strict=True):
            if direction == holdout:
                require(after["status"] != "present" and all(after.get(key) is None for key in FRAME_IMAGE_FIELDS),
                        f"{filtered_path}: direction {holdout} still contains a source frame or crop")
            else:
                expected = before.copy()
                if before["status"] == "present":
                    expected["png"] = str((source_path.parent / before["png"]).resolve())
                    after = {**after, "png": str((filtered_path.parent / after["png"]).resolve())}
                require(expected == after, f"{filtered_path}: retained direction {direction} slot {before['slot']} differs")
    return views


def decoded_preview(folder, count, fps):
    for name in ("comparison.png", "shadows.png"):
        with Image.open(folder / name) as panel:
            panel.load()
    if not fps or count < 2:
        return None
    clock = [round(index * 1000 / fps) for index in range(count + 1)]
    with Image.open(folder / "motion.webp") as loop:
        require(loop.n_frames == count and loop.info.get("loop") == 0, f"{folder}: wrong WebP count or loop flag")
        for index, (first, last) in enumerate(zip(clock[:-1], clock[1:], strict=True)):
            loop.seek(index)
            loop.load()
            require(loop.info.get("duration") == last - first, f"{folder}: wrong WebP duration at phase {index}")
    return {"phases": count, "duration_ms": clock[-1]}


def triangle_bands(geometry, below, above):
    points, faces, _ = geometry
    triangles = points[faces]
    height = triangles[..., 2]
    selected = np.zeros(len(faces), dtype=bool)
    if below is not None:
        selected |= (height <= below).all(axis=1)
    if above is not None:
        selected |= (height >= above).all(axis=1)
    return triangles[selected]


def audit_fold(args, source, source_path, holdout, stats, model_labels, filtered, camera):
    views = validate_split(source, source_path, filtered, holdout)
    directions = tuple(sorted(set(views) - {holdout}))
    if camera:
        record = json.loads(camera.read_text())
        require(all(str(holdout) not in mark["errors_px"] for mark in record["fit"]["landmarks"]),
                f"{camera}: calibration contains withheld observations")
    frames = {d: {f["slot"]: f for f in v["slots"] if f["status"] == "present"} for d, v in views.items()}
    azimuths = {d: view_azimuth(v) for d, v in views.items()}
    slots = sorted(frames[holdout], key=lambda slot: frames[holdout][slot]["playback_index"])
    require(slots == [row["slot"] for row in stats["poses"]], f"direction {holdout}: score omits or reorders phases")

    for slot in slots:
        pivots = {d: frame_pivot(views[d], frames[d][slot]) for d in directions}
        geometries = {}
        for model in model_labels:
            folder = Path(model)
            require(folder.parts and not folder.is_absolute() and ".." not in folder.parts, f"invalid model path {model}")
            archive = args.run / f"fold-{holdout}" / folder / f"pose-{slot:03}.npz"
            geometry = mesh(archive, directions, azimuths, pivots, holdout)
            vertices, faces, _ = geometry
            require(vertices.ndim == 2 and faces.ndim == 2 and vertices.shape[1] == faces.shape[1] == 3
                    and np.issubdtype(faces.dtype, np.integer) and np.all(faces >= 0) and np.all(faces < len(vertices)),
                    f"{archive}: invalid vertex or triangle arrays")
            if camera:
                with np.load(archive) as data:
                    require(float(data["pitch_deg"]) == record["pitch_degrees"]
                            and float(data["vertical_scale"]) == record["vertical_scale"],
                            f"{archive}: projection differs from the declared camera")
            geometries[model] = geometry
        if args.check_model:
            baseline = triangle_bands(geometries[args.control], args.below, args.above)
            require(len(baseline) > 0, f"direction {holdout} pose {slot}: empty invariant band in control")
            for model in args.check_model:
                patch = triangle_bands(geometries[model], args.below, args.above)
                require(np.array_equal(baseline, patch), f"direction {holdout} pose {slot} {model}: invariant band changed")
    return {"archives": len(slots) * len(model_labels), "band_checks": len(slots) * len(args.check_model),
            "camera_landmarks_checked": bool(camera),
            "preview": decoded_preview(args.score / f"fold-{holdout}", len(slots), stats["preview_fps"]),
            "whole_iou": {model: data["whole"]["iou"] for model, data in stats["summary"].items()}}


def keyed_paths(rows):
    paths = {}
    for value, path in rows:
        direction = int(value)
        require(direction not in paths, f"duplicate direction {direction}")
        paths[direction] = Path(path)
    return paths


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("run", "score", "out"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    parser.add_argument("--fit-manifest", nargs=2, action="append", required=True, metavar=("DIRECTION", "FILE"))
    parser.add_argument("--camera", nargs=2, action="append", default=[], metavar=("DIRECTION", "FILE"))
    parser.add_argument("--control")
    parser.add_argument("--check-model", action="append", default=[])
    parser.add_argument("--below", type=float)
    parser.add_argument("--above", type=float)
    args = parser.parse_args()

    try:
        manifests, cameras = keyed_paths(args.fit_manifest), keyed_paths(args.camera)
        score = json.loads((args.score / "metrics.json").read_text())
        source_path = Path(score["source"])
        source = read_native(source_path)
        require(source["package_hash64"] == score["package_hash64"], "scored package hash differs from current source")
        folds = {int(d): fold for d, fold in score["folds"].items()}
        require(set(folds) == manifests.keys() and cameras.keys() <= set(folds), "provide manifests for every scored fold")
        if args.check_model:
            require(args.control in score["models"] and set(args.check_model) <= score["models"].keys(),
                    "choose scored models for the control and invariant check")
            require(args.below is not None or args.above is not None, "provide --below or --above for an invariant check")
        results = {d: audit_fold(args, source, source_path, d, stats, score["models"], manifests[d], cameras.get(d))
                   for d, stats in folds.items()}
        args.out.write_text(json.dumps({"score": str(args.score.resolve()), "folds": results}, indent=2,
                                       allow_nan=False) + "\n")
    except (OSError, KeyError, TypeError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
