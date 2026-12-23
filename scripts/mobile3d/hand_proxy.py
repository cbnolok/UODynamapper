#!/usr/bin/env python3
"""Compare seated arm meshes, a fixed-length joint refit and neutral palms."""

import argparse
from itertools import product
import json
from pathlib import Path

import numpy as np
from scipy import ndimage
from scipy.optimize import least_squares

from arm_proxy import ARM_JOINTS, arm_mesh, arm_tracks, seat_arms
from fit_horse import capsule
from preview import Canvas, rasterize
from reconstruct import NATIVE_DIRECTIONS, surface_nets, write_mesh
from torso_proxy import torso_field, trunk_samples
from wing_proxy import (
    FALSE_POSITIVE_WEIGHT, HELD_OUT, SIDES, THICKNESS, WALK_ACTION, core_field, fit,
    merge, prepare_views, read_fold, seeds, wing,
)


JOINT_WEIGHTS = (0.6, 0.8, 1.5)
SINGLE_VIEW_WEIGHT = 0.4
POSE_TETHER = 0.25
POSE_SMOOTH = 0.12
ROBUST_SCALE = 2.0
MAX_EVALUATIONS = 240
PALM_LENGTHS = (3.0, 5.0, 7.0)
PALM_RADII = (2.0, 3.0, 4.0)
PALM_TAPER = 0.7
WRIST_RADIUS_PX = 10
STAND_ACTION = 25
VARIANTS = ("rigged", "refit", "palm")


def shoulder_cells(field, shoulders, origin, step):
    """Trilinear interpolation stays negative inside any selected cell."""
    inside = field < 0
    cells = np.logical_and.reduce([
        inside[tuple(slice(start, stop + start - 1) for start, stop in zip(corner, field.shape))]
        for corner in product(range(2), repeat=3)
    ])
    centers = origin + (np.argwhere(cells) + 0.5) * step
    if not len(centers):
        raise ValueError("the retained trunk contains no complete shoulder cell")
    nearer = centers[np.argmin(np.sum((centers[:, None] - shoulders) ** 2, axis=2), axis=0)]
    return nearer - step / 2, nearer + step / 2


def joint_positions(parameters, lengths):
    yaw, pitch = parameters[:, 3:].reshape(-1, 2, 2).transpose(2, 0, 1)
    directions = np.stack((np.cos(yaw) * np.cos(pitch), np.sin(yaw) * np.cos(pitch), np.sin(pitch)), axis=-1)
    shoulders = parameters[:, None, :3]
    return np.concatenate((shoulders, shoulders + np.cumsum(directions * lengths[:, None], axis=1)), axis=1)


def refit_side(initial, lengths, lower, upper, observations, cyclic):
    bones = np.diff(initial, axis=1)
    angles = np.stack((np.arctan2(bones[..., 1], bones[..., 0]),
                       np.arctan2(bones[..., 2], np.linalg.norm(bones[..., :2], axis=-1))), axis=-1)
    state = np.column_stack((np.clip(initial[:, 0], lower, upper), angles.reshape(len(initial), -1)))
    bounds = (np.column_stack((lower, np.full_like(state[:, 3:], -np.inf))).ravel(),
              np.column_stack((upper, np.full_like(state[:, 3:], np.inf))).ravel())
    if not observations:
        raise ValueError("no retained observations for the arm refit")
    slots, joints, projection, target, weights = map(np.asarray, zip(*observations, strict=True))

    def residual(parameters):
        points = joint_positions(parameters.reshape(state.shape), lengths)
        projected = np.einsum("nij,nj->ni", projection, points[slots, joints])
        bend = (np.roll(points, 1, axis=0) - 2 * points + np.roll(points, -1, axis=0)
                if cyclic else np.diff(points, n=2, axis=0))
        return np.concatenate((((projected - target) * weights[:, None]).ravel(),
                               ((points - initial) * POSE_TETHER).ravel(), (bend * POSE_SMOOTH).ravel()))

    result = least_squares(residual, state.ravel(), bounds=bounds, loss="soft_l1",
                           f_scale=ROBUST_SCALE, max_nfev=MAX_EVALUATIONS, x_scale="jac")
    return joint_positions(result.x.reshape(state.shape), lengths), {
        "converged": result.success, "evaluations": result.nfev, "cost": result.cost,
        "optimality": result.optimality,
        "retained_observations": len(observations),
    }


def observations_for(marks, poses, used, omitted):
    accepted = {(row["slot"], row["name"]) for row in used}
    single = {(row["slot"], row["name"]) for row in omitted if len(row["views"]) == 1}
    names = {f"{side} arm {joint}": (si, ji)
             for si, side in enumerate(SIDES) for ji, joint in enumerate(ARM_JOINTS)}
    observations = [[] for _ in SIDES]
    wrists = []
    for mark in marks:
        slot, name = mark["slot"], mark["name"]
        identity = slot, name
        if identity not in accepted and identity not in single:
            continue
        side, joint = names[name]
        weight = JOINT_WEIGHTS[joint] * (1 if identity in accepted else SINGLE_VIEW_WEIGHT)
        for direction, pixel in mark["pixels"].items():
            view = poses[slot].get(int(direction))
            if view is None:
                continue
            observations[side].append((slot, joint, view.projection, np.subtract(pixel, view.pivot), weight))
            if ARM_JOINTS[joint] == "wrist":
                wrists.append((slot, int(direction), np.asarray(pixel)))
    return observations, wrists


def palms(joints, length, radius):
    return merge(
        capsule(wrist, wrist + length * (wrist - elbow) / np.linalg.norm(wrist - elbow),
                radius, PALM_TAPER * radius)
        for _, elbow, wrist in joints
    )


def fit_palms(meshes, joints, poses, wrists):
    if not wrists:
        raise ValueError("no retained wrists for the palm fit")
    context = []
    for slot, direction, pixel in wrists:
        view = poses[slot][direction]
        lo = np.floor(pixel - WRIST_RADIUS_PX).astype(int)
        size = (2 * WRIST_RADIUS_PX + 1,) * 2
        canvas = Canvas(lo, size)
        yy, xx = np.indices(size)
        x, y = xx + lo[0], yy + lo[1]
        circle = (x + .5 - pixel[0]) ** 2 + (y + .5 - pixel[1]) ** 2 <= WRIST_RADIUS_PX ** 2
        visible = circle & (x >= 0) & (y >= 0) & (x < view.mask.shape[1]) & (y < view.mask.shape[0])
        target = np.zeros(size, dtype=bool)
        target[visible] = view.mask[y[visible], x[visible]]
        vertices, faces = meshes[slot]
        base = rasterize(vertices @ view.projection.T + view.pivot, faces, canvas)
        context.append((slot, view, canvas, circle, target, base))

    losses = []
    for length, radius in [(0., 0.), *product(PALM_LENGTHS, PALM_RADII)]:
        models = [palms(pose, length, radius) for pose in joints] if radius else None
        loss = []
        for slot, view, canvas, circle, target, base in context:
            mask = base
            if models is not None:
                vertices, faces = models[slot]
                mask = base | rasterize(vertices @ view.projection.T + view.pivot, faces, canvas)
            missing = (target & ~mask).sum()
            extra = (circle & mask & ~target).sum()
            loss.append((missing + FALSE_POSITIVE_WEIGHT * extra) / max(target.sum(), 1))
        losses.append({"length": length, "radius": radius, "loss": float(np.mean(loss))})
    best = min(losses[1:], key=lambda row: row["loss"])
    return [best["length"], best["radius"]], losses


def read_json(path):
    return json.loads(path.read_text())


def baseline(args, slots, fields, axes, origin, step, poses, manifest_views, camera, retained, marks, parent):
    if parent is None:
        arm_fit = read_json(args.arm_fit)
        wing_fit = read_json(args.wing_fit)
        for fit_record, key in ((arm_fit, "holdout"), (wing_fit, "excluded_direction")):
            if (fit_record["fit_directions"] != list(retained) or fit_record[key] != args.holdout
                    or [row["slot"] for row in fit_record["poses"]] != slots):
                raise ValueError("the parent arm and wing fits must match the current fold")
        if (Path(wing_fit["camera_input"]).resolve() != args.camera.resolve()
                or Path(wing_fit["hull_input"]).resolve() != args.hulls.resolve()):
            raise ValueError("the parent wing fit must match the current calibration and retained hulls")
        bodies = []
        for slot in slots:
            with np.load(args.arm_fit.parent / "split" / f"pose-{slot:03}.npz") as split:
                bodies.append((split["vertices"], split["faces"]))
        return (bodies, np.array([row["seated_joint_positions"] for row in arm_fit["poses"]]),
                arm_fit["marks_used"], arm_fit["marks_omitted"])

    shape = parent["dimensions"]["wing_shape"]
    wing_marks = [{**mark, "pixels": {d: uv for d, uv in mark["pixels"].items() if int(d) in retained}}
                  for mark in read_json(args.wing_marks)]
    points, _, _ = seeds(slots, manifest_views, camera, [mark for mark in wing_marks if mark["pixels"]],
                         args.hulls, retained, not args.open_clip)
    trunks = [surface_nets(field, origin, step) for field in fields]
    view_data = [prepare_views(poses[slot], trunk) for slot, trunk in zip(slots, trunks, strict=True)]
    adjusted, _ = fit(points, view_data, fixed_shape=shape, cyclic=not args.open_clip)
    bodies = [merge((trunk, *(wing(side, shape, THICKNESS) for side in joints)))
              for trunk, joints in zip(trunks, adjusted, strict=True)]
    tracks, used, omitted = arm_tracks(slots, manifest_views, camera, marks, retained, not args.open_clip)
    seated, _ = seat_arms(tracks, fields, axes, origin, step, parent["dimensions"]["segment_lengths"])
    return bodies, seated, used, omitted


def run(args):
    manifest = read_json(args.manifest)
    parent = read_json(args.frozen_fit) if args.frozen_fit else None
    action = manifest["action"] if parent else WALK_ACTION
    manifest_views, calibration, camera, poses, retained, axes, origin, step, margin = read_fold(args, action)
    if parent:
        if (action in (WALK_ACTION, STAND_ACTION, parent["action"]) or parent["fit_directions"] != list(retained)
                or parent["package_hash64"] != manifest["package_hash64"]
                or Path(parent["camera"]).resolve() != args.camera.resolve()):
            raise ValueError("transfer must use a new action and the matching frozen package and fold camera")
        dimensions = parent["dimensions"].copy()
    else:
        arm_fit, wing_fit = read_json(args.arm_fit), read_json(args.wing_fit)
        dimensions = {"segment_lengths": arm_fit["shared_rigged_segment_lengths"],
                      "torso_shape": arm_fit["torso_radius_x_y_bias_y"],
                      "arm_radius": arm_fit["arm_radius"], "wing_shape": wing_fit["shared_shape"]}

    slots = sorted(poses)
    fields = []
    for slot in slots:
        field = core_field(poses[slot], axes, step, margin)
        _, centre = trunk_samples(field, axes)
        fields.append(torso_field(field, axes, centre, dimensions["torso_shape"]))
    marks = read_json(args.arm_marks)
    bodies, current, used, omitted = baseline(args, slots, fields, axes, origin, step, poses,
                                              manifest_views, calibration, retained, marks, parent)
    observations, wrists = observations_for(marks, poses, used, omitted)
    lower, upper = np.moveaxis(np.array([shoulder_cells(field, joints[:, 0], origin, step)
                                         for field, joints in zip(fields, current, strict=True)]), 1, 0)
    lengths = np.asarray(dimensions["segment_lengths"])
    solutions = [refit_side(current[:, side], lengths[side], lower[:, side], upper[:, side], rows, not args.open_clip)
                 for side, rows in enumerate(observations)]
    refitted = np.stack([result for result, _ in solutions], axis=1)
    levels = np.stack([ndimage.map_coordinates(field, ((joints[:, 0] - origin) / step).T, order=1)
                       for field, joints in zip(fields, refitted, strict=True)])
    length_error = float(np.max(np.abs(np.linalg.norm(np.diff(refitted, axis=2), axis=-1) - lengths)))
    if np.any(levels >= 0) or not np.allclose(np.linalg.norm(np.diff(refitted, axis=2), axis=-1), lengths):
        raise ValueError("the refit violates shoulder containment or fixed lengths")
    radius = dimensions["arm_radius"]
    refit_meshes = [merge((body, arm_mesh(joints, radius))) for body, joints in zip(bodies, refitted, strict=True)]
    losses = None
    if parent is None:
        dimensions["palm"], losses = fit_palms(refit_meshes, refitted, poses, wrists)

    for name in VARIANTS:
        (args.out / name).mkdir(parents=True, exist_ok=False)
    for slot, body, original, amended, model in zip(slots, bodies, current, refitted, refit_meshes, strict=True):
        meshes = (merge((body, arm_mesh(original, radius))), model,
                  merge((model, palms(amended, *dimensions["palm"]))))
        for name, result in zip(VARIANTS, meshes, strict=True):
            write_mesh(args.out / name / f"pose-{slot:03}", *result, poses[slot], retained, camera)

    report = {
        "action": action, "package_hash64": manifest["package_hash64"], "fit_directions": retained,
        "holdout": args.holdout, "camera": str(args.camera.resolve()), "open_clip": args.open_clip,
        "frozen_fit": str(args.frozen_fit.resolve()) if parent else None, "dimensions": dimensions,
        "palms_retained_loss": losses, "refit": dict(zip(SIDES, (stats for _, stats in solutions), strict=True)),
        "joint_length_error_max": length_error, "highest_shoulder_field": float(levels.max()),
        "poses": [{"slot": slot, "current": a.tolist(), "refitted": b.tolist()}
                  for slot, a, b in zip(slots, current, refitted, strict=True)],
    }
    (args.out / "hand-fit.json").write_text(json.dumps(report, indent=2, allow_nan=False) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--holdout", type=int, choices=NATIVE_DIRECTIONS, default=HELD_OUT)
    for name in ("manifest", "camera", "hulls", "arm-marks", "out"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    choice = parser.add_mutually_exclusive_group(required=True)
    choice.add_argument("--arm-fit", type=Path)
    choice.add_argument("--frozen-fit", type=Path)
    parser.add_argument("--wing-fit", type=Path)
    parser.add_argument("--wing-marks", type=Path)
    parser.add_argument("--open-clip", action="store_true")
    args = parser.parse_args()
    if (args.arm_fit and not args.wing_fit) or (args.frozen_fit and not args.wing_marks):
        parser.error("walk fitting requires --wing-fit and transfer requires --wing-marks")
    run(args)


if __name__ == "__main__":
    main()
