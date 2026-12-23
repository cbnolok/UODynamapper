#!/usr/bin/env python3
"""Measure held-out wrist points and silhouette apertures on a matched daemon fit."""

import argparse
from pathlib import Path
from statistics import mean

import numpy as np
from scipy import ndimage

from compare_native_folds import mesh, score_fold, summary, write_json
from hand_proxy import VARIANTS, WRIST_RADIUS_PX, read_json
from prepare_native_folds import read_native
from preview import Canvas, rasterize, source_image
from reconstruct import DEGREES_PER_DIRECTION, DEFAULT_ALPHA, NATIVE_DIRECTIONS
from wing_proxy import SIDES


GAP_MIN_PIXELS = 24
GAP_HEIGHT_FRACTION = 0.75
GAP_CONTEXT_RADIUS = 4
MODEL_LABELS = dict(zip(("hulls", *(f"compare/{name}" for name in VARIANTS)),
                        ("Hull", "Current rig", "Joint refit", "Refit + palm"), strict=True))


def wrist_regions(marks):
    return [{"direction": int(direction), "slot": mark["slot"], "side": side,
             "part": "wrist", "center_px": pixel, "radius_px": WRIST_RADIUS_PX}
            for mark in marks for side in SIDES if mark["name"] == f"{side} arm wrist"
            for direction, pixel in mark["pixels"].items()]


def enclosed_gaps(source):
    """Select large enclosed openings wholly in the upper 75% of the silhouette."""
    labels, _ = ndimage.label(~source)
    height, width = source.shape
    foreground_y = np.nonzero(source)[0]
    max_y = foreground_y.min() + (foreground_y.max() + 1 - foreground_y.min()) * GAP_HEIGHT_FRACTION
    gaps = np.zeros_like(source)
    for index, (y, x) in enumerate(ndimage.find_objects(labels), 1):
        if x.start == 0 or y.start == 0 or x.stop == width or y.stop == height or y.stop > max_y:
            continue
        component = labels[y, x] == index
        if component.sum() >= GAP_MIN_PIXELS:
            gaps[y, x] |= component
    return gaps


def score_details(args, document, regions, holdout):
    views = {view["direction"]: view for view in document["views"]}
    directions = tuple(d for d in NATIVE_DIRECTIONS if d != holdout)
    frames = {d: {f["slot"]: f for f in view["slots"] if f["status"] == "present"} for d, view in views.items()}
    azimuths = {d: DEGREES_PER_DIRECTION * v["azimuth_step"] for d, v in views.items()}
    root = args.run / f"fold-{holdout}"
    fit = read_json(root / "compare/hand-fit.json")
    if (fit["holdout"] != holdout or fit["fit_directions"] != list(directions)
            or fit["action"] != document["action"] or fit["package_hash64"] != document["package_hash64"]):
        raise ValueError(f"{root}: wrong fit or a non-withheld camera")
    points, gaps = [], []
    for row in fit["poses"]:
        slot = row["slot"]
        sprite, pivot = source_image(args.source, views[holdout], frames[holdout][slot])
        alpha = np.asarray(sprite.getchannel("A")) >= DEFAULT_ALPHA
        aperture = enclosed_gaps(alpha)
        context = alpha & (ndimage.distance_transform_edt(~aperture) <= GAP_CONTEXT_RADIUS) if aperture.any() else None
        pivots = {d: np.subtract(frames[d][slot]["anchor_px"], views[d]["offset_px"]) for d in directions}
        marked = [region for region in regions if (region["direction"], region["slot"]) == (holdout, slot)]
        for model in MODEL_LABELS:
            if model == "hulls" and context is None:
                continue
            vertices, faces, projection = mesh(root / model / f"pose-{slot:03}.npz", directions, azimuths, pivots, holdout)
            if context is not None:
                actual = rasterize(vertices @ projection.T + pivot, faces, Canvas(np.zeros(2), sprite.size))
                gaps.append({"direction": holdout, "slot": slot, "model": model,
                             "aperture_px": int(aperture.sum()), "filled_px": int((actual & aperture).sum()),
                             "context_recall": float((actual & context).sum() / context.sum())})
            if model not in ("compare/rigged", "compare/refit"):
                continue
            key = "current" if model == "compare/rigged" else "refitted"
            for region in marked:
                wrist = np.array(row[key])[SIDES.index(region["side"]), -1]
                error = np.linalg.norm(projection @ wrist + pivot - region["center_px"])
                points.append({"direction": holdout, "slot": slot, "model": model,
                               "side": region["side"], "error_px": float(error)})
    return points, gaps


def averages(folds, points, gaps):
    frames = [pose for fold in folds for pose in fold["poses"]]
    report = {}
    for model in MODEL_LABELS:
        errors = [point["error_px"] for point in points if point["model"] == model]
        if model == "compare/palm":
            errors = [point["error_px"] for point in points if point["model"] == "compare/refit"]
        rows = [gap for gap in gaps if gap["model"] == model]
        area = sum(row["aperture_px"] for row in rows)
        report[model] = {
            **summary(frames, model),
            "wrist_points": {"count": len(errors), "mean_px": mean(errors), "p95_px": float(np.percentile(errors, 95))}
            if errors else None,
            "gaps": {"poses": len(rows), "aperture_px": area,
                     "pooled_fill": sum(row["filled_px"] for row in rows) / area,
                     "context_recall": mean(row["context_recall"] for row in rows)}
            if area else None,
        }
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("source", "run", "out", "arm-marks"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    parser.add_argument("--directions", nargs="+", type=int, choices=NATIVE_DIRECTIONS, default=NATIVE_DIRECTIONS)
    args = parser.parse_args()
    document = read_native(args.source)
    regions = wrist_regions(read_json(args.arm_marks))
    args.out.mkdir(parents=True, exist_ok=False)
    write_json(args.out / "wrist-regions.json", regions)
    folds = {}
    points, gaps = [], []
    for holdout in sorted(set(args.directions)):
        folds[holdout] = score_fold(args, document, regions, MODEL_LABELS, holdout)
        fold_points, fold_gaps = score_details(args, document, regions, holdout)
        points.extend(fold_points)
        gaps.extend(fold_gaps)
        folds[holdout]["summary"] = averages([folds[holdout]], fold_points, fold_gaps)
    write_json(args.out / "metrics.json", {
        "source": str(args.source.resolve()), "models": MODEL_LABELS, "folds": folds,
        "wrist_points": points, "gaps": gaps, "summary": averages(folds.values(), points, gaps),
    })


if __name__ == "__main__":
    main()
