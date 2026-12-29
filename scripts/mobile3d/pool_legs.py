#!/usr/bin/env python3
"""Pool retained-view lower-limb contours in the fitted joint coordinate frames."""

import argparse
from pathlib import Path

import numpy as np
from scipy import ndimage

from compare_native_folds import write_json
from fuse_torso import keep_observed_foreground, smoothstep
from hand_proxy import read_json
from leg_proxy import CLEARANCE, JOIN_RADIUS, PATCH_FADE, PATCH_UPPER_Z, cut_legs, patch_grid, prepare_body
from reconstruct import NATIVE_DIRECTIONS, surface_nets, write_mesh
from wing_proxy import merge, read_fold


LATERAL = np.array([1., 0., 0.])
FALLBACK = np.array([0., 1., 0.])
PROFILE_LIMITS = (13., 11., 11.)
PROFILE_PADDING = 4.
MIN_AXIS_PROJECTION = 0.15
HULL_TOLERANCE = 1.0
CLIP_DISTANCE = 6.0


def bone_coordinates(points, side):
    frames = []
    for start, stop in zip(points[:-1], points[1:], strict=True):
        tangent = stop - start
        tangent /= np.linalg.norm(tangent)
        cross = LATERAL - (tangent @ LATERAL) * tangent
        if np.linalg.norm(cross) < MIN_AXIS_PROJECTION:
            cross = FALLBACK - (tangent @ FALLBACK) * tangent
        cross /= np.linalg.norm(cross)
        normal = np.cross(tangent, cross)
        frames.append((start, np.column_stack((tangent, side * cross, normal))))
    return frames


def coordinate_grid(length, width, step):
    dimensions = np.array([[-width, -width, -width], [length + width, width, width]])
    lower = np.floor(dimensions[0] / step) * step - PROFILE_PADDING
    upper = np.ceil(dimensions[1] / step) * step + PROFILE_PADDING
    return tuple(np.arange(lo, hi + step, step) for lo, hi in zip(lower, upper, strict=True))


def interpolate(field, points, origin, step):
    coords = np.moveaxis((points - origin) / step, -1, 0)
    return ndimage.map_coordinates(field, coords, order=1, mode="constant", cval=CLIP_DISTANCE)


def fit_pooled(joints, lengths, fields, origin, step):
    axes = [coordinate_grid(span, width, step) for span, width in zip(lengths, PROFILE_LIMITS, strict=True)]
    grids = [np.stack(np.meshgrid(*grid, indexing="ij"), axis=-1) for grid in axes]
    collected = [[], [], []]
    for pose, raw in zip(joints, fields, strict=True):
        for limb, side in zip(pose, (-1, 1), strict=True):
            for i, (start, basis) in enumerate(bone_coordinates(limb, side)):
                points = grids[i]
                length, width = lengths[i], PROFILE_LIMITS[i]
                projected = interpolate(raw, points @ basis.T + start, origin, step)
                distance = points.copy()
                distance[..., 0] -= np.clip(points[..., 0], 0, length)
                envelope = np.linalg.norm(distance, axis=-1) - width
                collected[i].append(np.clip(np.maximum(projected, envelope), -CLIP_DISTANCE, CLIP_DISTANCE))
    profiles = [np.median(records, axis=0).astype(np.float32) for records in collected]
    return profiles, [np.array([axis[0] for axis in grid]) for grid in axes]


def pooled_patch(field, core, profiles, profile_origins, pose, axes, step):
    padding = max(PROFILE_LIMITS) + CLEARANCE + JOIN_RADIUS + 2 * step
    bounds, points = patch_grid(axes, pose, padding)
    cut = cut_legs(field, bounds, points, pose)
    local = np.full(points.shape[:-1], CLIP_DISTANCE)
    for limb, side in zip(pose, (-1, 1), strict=True):
        for i, (start, basis) in enumerate(bone_coordinates(limb, side)):
            posed = (points - start) @ basis
            sample = interpolate(profiles[i], posed, profile_origins[i], step)
            np.minimum(local, sample, out=local)
    np.maximum(local, core[bounds] - HULL_TOLERANCE, out=local)
    old = cut[bounds]
    blend = np.maximum(JOIN_RADIUS - abs(local - old), 0) / JOIN_RADIUS
    replacement = np.minimum(old, local) - JOIN_RADIUS / 4 * blend ** 2
    fade = smoothstep((PATCH_UPPER_Z - points[..., 2]) / PATCH_FADE)
    output = field.copy()
    output[bounds] += fade * (replacement - field[bounds])
    return output, bounds, points


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--holdout", type=int, choices=NATIVE_DIRECTIONS, required=True)
    for name in ("manifest", "camera", "hulls", "articulation", "meshes", "legs", "out"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    for name in ("hands", "fusion", "freeze"):
        parser.add_argument(f"--{name}", type=Path)
    args = parser.parse_args()
    source = read_json(args.manifest)
    action = source["action"]
    _, _, camera, poses, retained, axes, origin, step, margin = read_fold(args, action)
    leg_fit = read_json(args.legs)
    if (leg_fit["action"] != action or leg_fit["fit_directions"] != list(retained)
            or leg_fit["package_hash64"] != source["package_hash64"]
            or Path(leg_fit["camera"]).resolve() != args.camera.resolve()
            or [row["slot"] for row in leg_fit["poses"]] != sorted(poses)):
        raise ValueError("the legs must reuse the calibrated fit and pose indices")
    joints = np.array([r["joints"] for r in leg_fit["poses"]])
    fields, _, cores, suffixes = prepare_body(args, poses, axes, origin, step, margin)
    if args.freeze:
        old = read_json(args.freeze / "pooled.json")
        if (old["lengths"] != leg_fit["lengths"] or old["step"] != step or old["action"] == action
                or old["fit_directions"] != list(retained) or old["package_hash64"] != source["package_hash64"]
                or Path(old["camera"]).resolve() != args.camera.resolve()):
            raise ValueError("the frozen profile must match the transfer fit dimensions and holdout")
        with np.load(args.freeze / "profiles.npz") as archive:
            profiles = [archive[f"profile_{i}"] for i in range(len(PROFILE_LIMITS))]
            profile_origins = archive["origins"]
    else:
        profiles, profile_origins = fit_pooled(joints, leg_fit["lengths"], cores, origin, step)
    args.out.mkdir(parents=True, exist_ok=False)
    for key in ("pooled", "supported"):
        (args.out / key).mkdir()
    for slot, leg, body, core, suffix in zip(sorted(poses), joints, fields, cores, suffixes, strict=True):
        patch, bounds, points = pooled_patch(body, core, profiles, profile_origins, leg, axes, step)
        write_mesh(args.out / "pooled" / f"pose-{slot:03}", *merge((surface_nets(patch, origin, step), suffix)),
                   poses[slot], retained, camera)
        keep_observed_foreground(body, patch, bounds, points, poses[slot], surface_nets(body, origin, step),
                                 surface_nets(patch, origin, step), suffix)
        upper = axes[2] >= PATCH_UPPER_Z
        if not np.array_equal(body[..., upper], patch[..., upper]):
            raise ValueError(f"pose {slot}: pooled contours changed the upper-body field")
        write_mesh(args.out / "supported" / f"pose-{slot:03}", *merge((surface_nets(patch, origin, step), suffix)),
                   poses[slot], retained, camera)
    np.savez_compressed(args.out / "profiles.npz", origins=profile_origins,
                        **{f"profile_{i}": field for i, field in enumerate(profiles)})
    write_json(args.out / "pooled.json", {
        "action": action, "fit_directions": retained, "lengths": leg_fit["lengths"], "step": step,
        "camera": str(args.camera.resolve()), "package_hash64": source["package_hash64"],
        "freeze": str(args.freeze.resolve()) if args.freeze else None,
    })


if __name__ == "__main__":
    main()
