#!/usr/bin/env python3
"""Test a shared torso on exported horse clips using native-view holdouts.

The first training clip supplies the canonical torso pose and calibration
landmarks. Both variants use the fixed grid recorded by reconstruct.py.
Standalone output includes complete-cycle meshes for the shadow preview and
per-pose reprojection scores for both holdout protocols.
"""

import argparse
from itertools import product
import json
import math
from pathlib import Path
from types import SimpleNamespace

import numpy as np
from scipy import ndimage

import calibrate
from preview import Canvas, contour_distances, intersection_over_union, rasterize, rectangle
from reconstruct import NATIVE_DIRECTIONS, carve, read_clip, surface_nets, write_mesh


DEFAULT_TORSO_BOUNDS = (-13, -20, 14, 13, 17, 38)
TORSO_FEATHER = 5.0
MAX_SHIFT = 3.0
SHIFT_PENALTY = 0.02
CONTOUR_LIMIT = 4.0
PRIOR_WEIGHT = 0.65
REPROJECTION_PADDING = 1


def torso_weights(axes, bounds):
    def axis_weight(axis, lo, hi):
        x = np.clip(np.minimum(axis - lo, hi - axis) / TORSO_FEATHER, 0, 1)
        return x * x * (3 - 2 * x)

    x, y, z = [axis_weight(axis, lo, hi) for axis, lo, hi in zip(axes, bounds[:3], bounds[3:], strict=True)]
    return x[:, None, None] * y[None, :, None] * z[None, None, :]


def torso_region(weights, radius):
    occupied = np.nonzero(weights)
    if not occupied[0].size:
        raise ValueError("the grid has no samples inside the torso bounds")
    region = tuple(slice(int(axis.min()), int(axis.max()) + 1) for axis in occupied)
    if any(part.start < radius or part.stop + radius > size for part, size in zip(region, weights.shape, strict=True)):
        raise ValueError("the torso is too close to the grid boundary to register")
    return region


def registration(source, reference, weights, region, radius, step):
    """Translation in grid samples that puts the source in the reference pose."""
    weight = weights[region]
    target = reference[region]
    total_weight = weight.sum()

    def cost(delta):
        footprint = tuple(slice(part.start - d, part.stop - d) for part, d in zip(region, delta, strict=True))
        residual = source[footprint] - target
        travel_penalty = SHIFT_PENALTY * sum((d * step) ** 2 for d in delta)
        return np.sum(residual ** 2 * weight) / total_weight + travel_penalty

    return min(product(range(-radius, radius + 1), repeat=weights.ndim), key=cost)


def shifted(field, delta, outside):
    return ndimage.shift(field, delta, order=0, prefilter=False, cval=outside)


def prior_field(fields, weights, region, radius, step):
    reference = fields[0]
    offsets = [(0, 0, 0)]
    offsets.extend(registration(field, reference, weights, region, radius, step) for field in fields[1:])
    aligned = [shifted(field, delta, CONTOUR_LIMIT) for field, delta in zip(fields, offsets, strict=True)]
    return np.median(aligned, axis=0), offsets


def apply_prior(field, prior, weights, region, radius, step):
    clipped = np.clip(field, -CONTOUR_LIMIT, CONTOUR_LIMIT)
    to_canonical = registration(clipped, prior, weights, region, radius, step)
    to_target = tuple(-d for d in to_canonical)
    local_prior = shifted(prior, to_target, CONTOUR_LIMIT)
    mix = PRIOR_WEIGHT * shifted(weights, to_target, 0)
    result = field.copy()
    supported = mix > 0
    result[supported] = clipped[supported] + mix[supported] * (local_prior[supported] - clipped[supported])
    return result, to_target, supported


def shape_fields(poses, fit, axes, step, margin):
    for slot, pose in sorted(poses.items()):
        if not all(direction in pose for direction in fit):
            raise ValueError(f"slot {slot} is missing one of the selected fit directions {fit}")
        yield slot, carve(axes, step, [pose[direction] for direction in fit], margin)


def mesh(field, origin, step):
    inside = field < 0
    if not inside.any() or any(np.take(inside, [0, -1], axis=axis).any() for axis in range(inside.ndim)):
        raise ValueError("an evaluated field was empty or truncated on the shared grid")
    return surface_nets(field, origin, step)


def score(vertices, faces, view):
    projected = vertices @ view.projection.T + view.pivot
    height, width = view.mask.shape
    canvas = Canvas.enclosing((rectangle((width, height)), projected), REPROJECTION_PADDING)
    actual = rasterize(projected, faces, canvas, vertices @ view.forward)
    expected = np.zeros_like(actual)
    x, y = -canvas.origin
    expected[y:y + height, x:x + width] = view.mask
    mean, p95 = contour_distances(expected, actual)
    return {
        "iou": intersection_over_union(expected, actual), "mean_contour_px": mean, "p95_contour_px": p95,
        "missing_px": int((expected & ~actual).sum()), "extra_px": int((actual & ~expected).sum()),
    }


def excluded_camera(manifest, landmarks, direction, camera):
    views = {view["direction"]: view for view in manifest["views"]}
    selected, discarded = [], []
    for landmark in landmarks:
        reduced = {**landmark, "pixels": {key: value for key, value in landmark["pixels"].items()
                                         if int(key) != direction}}
        rows = calibrate.observations(reduced, views)
        if len(rows) >= 2 and np.linalg.matrix_rank(rows[:, 1:3]) == 2:
            selected.append(reduced)
        else:
            discarded.append(landmark["name"])
    result = calibrate.calibrate(manifest, selected, camera.vertical_scale * math.cos(math.radians(camera.pitch)))
    fold_camera = SimpleNamespace(**vars(camera))
    fold_camera.pitch = result["pitch_degrees"]
    fold_camera.vertical_scale = result["vertical_scale"]
    return fold_camera, discarded


def run(args):
    reference = json.loads(args.grid_report.read_text())
    fixed = reference["grid"]
    step = fixed["step"]
    origin = np.asarray(fixed["origin"])
    axes = tuple((start + np.arange(size) * step).astype(np.float32)
                 for start, size in zip(origin, fixed["shape"], strict=True))
    if step <= 0 or not math.isfinite(step):
        raise ValueError("the common grid needs a positive finite step")
    camera = SimpleNamespace(alpha=reference["alpha_cutoff"], pitch=reference["pitch_deg"],
                             vertical_scale=reference["vertical_scale"], azimuth_offset=reference["azimuth_offset_deg"],
                             azimuth_sign=reference["azimuth_sign"])
    if camera.azimuth_offset != 0 or camera.azimuth_sign != 1:
        raise ValueError("the landmark calibration requires the standard native direction basis")
    margin = reference["margin_px"]
    landmarks = json.loads(args.landmarks.read_text())
    all_paths = [*args.train, args.target]
    manifests = [json.loads(path.read_text()) for path in all_paths]
    stand = manifests[0]
    identity = {(item["family"], item["body"], item["package_hash64"]) for item in manifests}
    if len(identity) != 1 or len({item["action"] for item in manifests}) != len(manifests):
        raise ValueError("use distinct actions of the same packaged body")
    spans = [{view["source_frame_start"] for view in item["views"]} for item in manifests]
    if any(a & b for index, a in enumerate(spans) for b in spans[index + 1:]):
        raise ValueError("the training and target clips share a native frame span")

    weights = torso_weights(axes, args.torso)
    radius = math.floor(MAX_SHIFT / step)
    region = torso_region(weights, radius)
    args.out.mkdir(parents=True)
    report = {
        "target": str(args.target), "training": list(map(str, args.train)),
        "grid": fixed, "torso_bounds": args.torso, "torso_feather": TORSO_FEATHER,
        "torso_prior_weight": PRIOR_WEIGHT, "max_shift": MAX_SHIFT, "shift_penalty": SHIFT_PENALTY,
        "contour_distance_limit": CONTOUR_LIMIT, "folds": [],
    }

    def clips(fold_camera):
        return [read_clip(path, fold_camera)[0] for path in all_paths]

    def build_prior(training, fit):
        fields = [np.clip(field, -CONTOUR_LIMIT, CONTOUR_LIMIT) for clip in training
                  for _, field in shape_fields(clip, fit, axes, step, margin)]
        if not fields:
            raise ValueError("no training shapes")
        return prior_field(fields, weights, region, radius, step)

    def fold(name, target, training_fit, target_fit, holdout, fold_camera, prior, dropped=()):
        canonical, offsets = prior
        output = args.out / (f"{name}-{holdout}" if holdout is not None else name)
        (output / "independent").mkdir(parents=True)
        (output / "shared").mkdir()
        result = {
            "protocol": name, "holdout": holdout, "training_fit_directions": training_fit,
            "target_fit_directions": target_fit, "pitch_deg": fold_camera.pitch,
            "vertical_scale": fold_camera.vertical_scale,
            "calibration_dropped_landmarks": list(dropped),
            "training_to_canonical_voxel_offsets": offsets, "poses": [],
        }
        for slot, field in shape_fields(target, target_fit, axes, step, margin):
            combined, delta, supported = apply_prior(field, canonical, weights, region, radius, step)
            changed = (field < 0) != (combined < 0)
            assert not (changed & ~supported).any()
            pose = target[slot]
            row = {
                "slot": slot, "canonical_to_target_voxel_offset": delta,
                "changed_occupied_samples": int(changed.sum()),
                "changed_occupied_samples_outside_torso": int((changed & ~supported).sum()),
            }
            for name, implicit in (("independent", field), ("shared", combined)):
                vertices, faces = mesh(implicit, origin, step)
                write_mesh(output / name / f"pose-{slot:03}", vertices, faces, pose, target_fit, fold_camera)
                row[name] = {direction: score(vertices, faces, view) for direction, view in pose.items()}
            result["poses"].append(row)
        report["folds"].append(result)
        print(f"{output}: {len(result['poses'])} matched poses", flush=True)

    calibrated = clips(camera)
    full_prior = build_prior(calibrated[:-1], NATIVE_DIRECTIONS)
    fold("full", calibrated[-1], NATIVE_DIRECTIONS, NATIVE_DIRECTIONS, None, camera, full_prior)
    for direction in NATIVE_DIRECTIONS:
        fit = tuple(d for d in NATIVE_DIRECTIONS if d != direction)
        fold("target-only", calibrated[-1], NATIVE_DIRECTIONS, fit, direction, camera, full_prior)
        strict_camera, dropped = excluded_camera(stand, landmarks, direction, camera)
        strict_clips = clips(strict_camera)
        strict_prior = build_prior(strict_clips[:-1], fit)
        fold("camera-excluded", strict_clips[-1], fit, fit, direction, strict_camera, strict_prior, dropped)

    result_path = args.out / "report.json"
    result_path.write_text(json.dumps(report, indent=2, allow_nan=False) + "\n")
    print(result_path)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("target", type=Path, help="target clip manifest")
    parser.add_argument("--train", type=Path, required=True, action="append",
                        help="training clip manifest (repeatable, canonical stand first)")
    parser.add_argument("--landmarks", type=Path, required=True, help="calibration landmarks for the first training clip")
    parser.add_argument("--grid-report", type=Path, required=True, help="reconstruct.py report specifying the common grid")
    parser.add_argument("--torso", type=float, nargs=6, default=DEFAULT_TORSO_BOUNDS,
                        metavar=("X0", "Y0", "Z0", "X1", "Y1", "Z1"))
    parser.add_argument("--out", type=Path, required=True, help="new directory for matched meshes and measurements")
    args = parser.parse_args()
    if not all(map(math.isfinite, args.torso)) or any(lo >= hi for lo, hi in zip(args.torso[:3], args.torso[3:])):
        parser.error("torso bounds must be finite and increasing along each axis")
    try:
        run(args)
    except (OSError, KeyError, TypeError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
