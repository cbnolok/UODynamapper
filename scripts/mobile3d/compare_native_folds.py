#!/usr/bin/env python3
"""Compare already fitted models in native held-out sprite views.

Each fold contains model folders of pose-NNN.npz archives. Optional regional
circles are measured at native pixel centers from an independent source spec.
"""

import argparse
import json
from pathlib import Path
from statistics import mean
import subprocess
import sys

import numpy as np
from PIL import Image, ImageDraw

from preview import (
    AFTERNOON_SHADOW_LENGTH, PIXEL_EDGE_EPSILON, SIDE_LIGHT_AZIMUTH_DEG, SIDE_LIGHT_ELEVATION_DEG,
    Canvas, above_ground, contour_distances, intersection_over_union, rasterize, rectangle, shadow_step,
    source_image,
)
from reconstruct import DEGREES_PER_DIRECTION, DEFAULT_ALPHA, MANIFEST_VERSION, NATIVE_DIRECTIONS, camera


HELPER = Path(__file__).resolve().parents[2] / "skills/image-comparisons/scripts/compare_images.py"
CANVAS_PAD = 2
BACKGROUND = (21, 25, 30)
REFERENCE = (198, 208, 212)
MISSING = (106, 154, 233)
EXCESS = (240, 144, 84)
REGION = (223, 208, 135)


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2, allow_nan=False) + "\n")


def mesh(path, directions, azimuths, pivots, holdout):
    with np.load(path) as data:
        if tuple(sorted(data["fit_directions"])) != directions or tuple(sorted(data["directions"])) != directions:
            raise ValueError(f"{path}: archive must contain only the retained direction set {directions}")
        pitch, stretch = float(data["pitch_deg"]), float(data["vertical_scale"])
        offset, sign = float(data["azimuth_offset_deg"]), int(data["azimuth_sign"])
        projections = {d: camera(offset + sign * azimuths[d], pitch, stretch)[0]
                       for d in (*directions, holdout)}
        recorded = data["directions"].tolist()
        if (not np.allclose(data["projection"], [projections[d] for d in recorded],
                            rtol=0, atol=PIXEL_EDGE_EPSILON)
                or not np.array_equal(data["pivots_px"], [pivots[d] for d in recorded])
                or data["alpha_cutoff"].item() != DEFAULT_ALPHA):
            raise ValueError(f"{path}: projection, pivot or alpha differs from the native fit")
        vertices, faces = data["vertices"], data["faces"]
    if not len(vertices) or not len(faces) or not np.isfinite(vertices).all():
        raise ValueError(f"{path}: empty or invalid mesh")
    return vertices, faces, projections[holdout]


def mask_metrics(target, actual):
    return {"iou": intersection_over_union(target, actual),
            "missing_px": int((target & ~actual).sum()), "excess_px": int((actual & ~target).sum()),
            "reference_px": int(target.sum())}


def masks_and_panels(geometries, alpha, pivot, regions):
    screens = {name: vertices @ projection.T + pivot
               for name, (vertices, _, projection) in geometries.items()}
    canvas = Canvas.enclosing([rectangle(alpha.shape[::-1]), *screens.values()], CANVAS_PAD)
    expected = np.zeros(canvas.size[::-1], dtype=bool)
    u, v = -canvas.origin
    expected[v:v + alpha.shape[0], u:u + alpha.shape[1]] = alpha
    yy, xx = np.indices(expected.shape)
    circles = []
    for reg in regions:
        x, y = np.asarray(reg["center_px"]) - canvas.origin
        radius = reg["radius_px"]
        selected = (xx + 0.5 - x) ** 2 + (yy + 0.5 - y) ** 2 <= radius ** 2
        if radius <= 0 or not np.any(expected & selected):
            raise ValueError(f"region misses foreground: {reg}")
        circles.append((reg["part"], selected, (x - radius, y - radius, x + radius, y + radius)))
    metrics, panels = {}, {}
    for name, vertices in screens.items():
        prediction = rasterize(vertices, geometries[name][1], canvas)
        whole = mask_metrics(expected, prediction)
        mean_error, p95_error = contour_distances(expected, prediction)
        whole.update(mean_contour_px=mean_error, p95_contour_px=p95_error)
        by_part = [{"part": part, **mask_metrics(expected & region, prediction & region)}
                   for part, region, _ in circles]
        metrics[name] = {"whole": whole, "regions": by_part}
        rgb = np.full((*expected.shape, 3), BACKGROUND, dtype=np.uint8)
        rgb[expected & prediction] = REFERENCE
        rgb[expected & ~prediction] = MISSING
        rgb[prediction & ~expected] = EXCESS
        panel = Image.fromarray(rgb)
        draw = ImageDraw.Draw(panel)
        for part, _, outline in circles:
            draw.ellipse(outline, outline=REGION)
            draw.text(outline[:2], part, fill=REGION)
        panels[name] = panel
    return metrics, panels


def mean_scores(rows):
    if not rows:
        return None
    return {name: mean(values) for name in rows[0]
            if (values := [row[name] for row in rows if row[name] is not None])}


def summary(frames, model):
    parts = {}
    for frame in frames:
        for reg in frame[model]["regions"]:
            parts.setdefault(reg["part"], []).append({k: v for k, v in reg.items() if k != "part"})
    return {"pose_count": len(frames), "whole": mean_scores([frame[model]["whole"] for frame in frames]),
            "regions": {part: {"count": len(rows), **mean_scores(rows)} for part, rows in parts.items()}}


def shadows(sequence):
    sun = shadow_step(SIDE_LIGHT_AZIMUTH_DEG, SIDE_LIGHT_ELEVATION_DEG, AFTERNOON_SHADOW_LENGTH)
    projections = {name: [] for name in sequence[0]}
    for frame in sequence:
        for name, (vertices, faces, _) in frame.items():
            vertices, faces = above_ground(vertices, faces)
            projections[name].append((vertices[:, :2] + vertices[:, 2, None] * sun, faces))
    canvas = Canvas.enclosing([p for series in projections.values() for p, _ in series], CANVAS_PAD)
    reports, panels = {}, {}
    for name, poses in projections.items():
        masks = [rasterize(p, faces, canvas) for p, faces in poses]
        adjacent = [iou for a, b in zip(masks[:-1], masks[1:], strict=True)
                    if (iou := intersection_over_union(a, b)) is not None]
        areas = [int(mask.sum()) for mask in masks]
        reports[name] = {"areas_px": areas, "mean_area_px": mean(areas),
                         "mean_adjacent_iou": mean(adjacent) if adjacent else None,
                         "seam_iou": intersection_over_union(masks[-1], masks[0])}
        panels[name] = [Image.fromarray(np.where(mask[..., None], REFERENCE, BACKGROUND).astype(np.uint8))
                        for mask in masks]
    return reports, panels


def compose(out, stem, caption, labels, panels, slots, fps=None):
    rows = []
    for model, images in panels.items():
        paths = []
        for slot, image in zip(slots, images, strict=True):
            path = Path(f"{stem}-panels") / model / f"slot-{slot:03}.png"
            (out / path).parent.mkdir(parents=True, exist_ok=True)
            image.save(out / path)
            paths.append(str(path))
        rows.append({"label": labels[model], "images": paths})
    spec = {"caption": caption, "columns": [f"Pose {slot}" for slot in slots], "rows": rows}
    command = [sys.executable, "-B", str(HELPER), str(out / f"{stem}.json"), "--png", str(out / f"{stem}.png")]
    if fps is not None and len(slots) > 1:
        spec["fps"] = fps
        command.extend(("--webp", str(out / "motion.webp")))
    write_json(out / f"{stem}.json", spec)
    subprocess.run(command, check=True)


def score_fold(args, document, regions, labels, holdout):
    view_by_direction = {view["direction"]: view for view in document["views"]}
    directions = tuple(d for d in NATIVE_DIRECTIONS if d != holdout)
    frames = {d: {f["slot"]: f for f in view["slots"] if f["status"] == "present"}
              for d, view in view_by_direction.items()}
    azimuths = {d: DEGREES_PER_DIRECTION * v["azimuth_step"] for d, v in view_by_direction.items()}
    view = view_by_direction[holdout]
    slots = sorted(frames[holdout], key=lambda slot: frames[holdout][slot]["playback_index"])
    if not slots:
        raise ValueError(f"direction {holdout}: no native evaluation frames")
    fold = args.run / f"fold-{holdout}"
    stats, sequence = [], []
    silhouettes = {name: [] for name in labels}
    for slot in slots:
        sprite, pivot = source_image(args.source, view, frames[holdout][slot])
        alpha = np.asarray(sprite.getchannel("A")) >= DEFAULT_ALPHA
        pivots = {d: np.subtract(frames[d][slot]["anchor_px"], view_by_direction[d]["offset_px"]) for d in directions}
        geometries = {model: mesh(fold / model / f"pose-{slot:03}.npz", directions, azimuths, pivots, holdout)
                      for model in labels}
        matched = [r for r in regions if (r["direction"], r["slot"]) == (holdout, slot)]
        report, panels = masks_and_panels(geometries, alpha, pivot, matched)
        stats.append({"slot": slot, **report})
        sequence.append(geometries)
        for model, panel in panels.items():
            silhouettes[model].append(panel)
    ground, panels = shadows(sequence)
    out = args.out / f"fold-{holdout}"
    out.mkdir()
    prefix = f"Body {document['body']} action {document['action']} | direction {holdout} held out"
    compose(out, "comparison", prefix + " | white match, blue missing, orange excess", labels, silhouettes, slots)
    fps = view["fps"]
    if not fps:
        # Classic manifests record playback in seconds and store zero in the fps field.
        fps = 1 / view["frame_seconds"] if view["frame_seconds"] else None
    compose(out, "shadows", prefix + " | fixed light, ground masks", labels, panels, slots, fps)
    return {"poses": stats, "summary": {name: summary(stats, name) for name in labels},
            "ground_shadows": ground, "preview_fps": fps}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("source", "run", "out"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    parser.add_argument("--regions", type=Path)
    parser.add_argument("--model", nargs=2, action="append", required=True, metavar=("FOLDER", "LABEL"))
    parser.add_argument("--directions", nargs="+", type=int, choices=NATIVE_DIRECTIONS, default=NATIVE_DIRECTIONS)
    args = parser.parse_args()
    source = json.loads(args.source.read_text())
    if (source["schema_version"] != MANIFEST_VERSION
            or sorted(v["direction"] for v in source["views"]) != list(NATIVE_DIRECTIONS)
            or any(v["mirrored"] for v in source["views"])):
        raise ValueError("the scoring manifest must contain the five original views")
    labels = dict(args.model)
    if len(labels) != len(args.model) or any(Path(name).is_absolute() or not Path(name).parts
                                            or ".." in Path(name).parts for name in labels):
        raise ValueError("models require distinct folders relative to the fold")
    regions = json.loads(args.regions.read_text()) if args.regions else []
    args.out.mkdir(parents=True, exist_ok=False)
    folds = {d: score_fold(args, source, regions, labels, d) for d in sorted(set(args.directions))}
    poses = [pose for fold in folds.values() for pose in fold["poses"]]
    report = {"source": str(args.source.resolve()), "package_hash64": source["package_hash64"],
              "regions": str(args.regions.resolve()) if args.regions else None, "models": labels,
              "folds": folds, "summary": {name: summary(poses, name) for name in labels},
              "ground_light": {"azimuth_deg": SIDE_LIGHT_AZIMUTH_DEG, "elevation_deg": SIDE_LIGHT_ELEVATION_DEG,
                               "length": AFTERNOON_SHADOW_LENGTH}}
    write_json(args.out / "metrics.json", report)


if __name__ == "__main__":
    main()
