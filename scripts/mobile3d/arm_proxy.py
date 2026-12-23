#!/usr/bin/env python3
"""Compare a narrower daemon trunk with and without separate arm capsules.

The torso width is constrained by multi-view shoulder marks. Each variant
keeps the already fitted wings. Arm radii are shared across the ten poses,
with a separate test for seated shoulders and fixed bone lengths.
"""

import argparse
from dataclasses import replace
import json
from pathlib import Path

import numpy as np
from scipy import ndimage

from fit_horse import capsule
from reconstruct import NATIVE_DIRECTIONS, surface_nets, write_mesh
from torso_proxy import TORSO_MAX, TORSO_MIN, fit_torso, prepare, torso_field
from wing_proxy import (
    HELD_OUT, SIDES, THICKNESS, line_fit, merge, mesh_loss, prepare_views, read_fold, wing,
)


ARM_JOINTS = ("shoulder", "elbow", "wrist")
ELBOW_FRACTION = 0.54
ELBOW_SIDE = 3.0
ELBOW_DEPTH = -6.0
MIN_TORSO_WIDTH = 17.0
MAX_TORSO_WIDTH = 35.0
SHOULDER_WIDTH_TOLERANCE = 6.0
INITIAL_ARM_RADIUS = 6.0
ARM_RADII = (4.5, 6.0, 7.5, 9.0)
ELBOW_TAPER = 0.77
WRIST_TAPER = 0.56
MIN_BEND = 1e-4


def arm_tracks(slots, manifest_views, camera, marks, retained, cyclic=True):
    by_name, taken, omitted = {}, [], []
    names = {f"{side} arm {joint}" for side in SIDES for joint in ARM_JOINTS}
    for record in marks:
        if record["name"] not in names or record["slot"] not in slots:
            raise ValueError(f"unknown arm landmark: {record['name']} at pose {record['slot']}")
        pixels = {d: point for d, point in record["pixels"].items() if int(d) in retained}
        check = {"name": record["name"], "slot": record["slot"], "views": sorted(map(int, pixels))}
        if len(pixels) < 2:
            omitted.append({**check, "reason": "one view or no view"})
            continue
        position, error, accepted = line_fit({**record, "pixels": pixels}, manifest_views, camera)
        if not accepted:
            omitted.append({**check, "rms_px": error, "reason": "rank or reprojection"})
            continue
        by_name.setdefault(record["name"], {})[record["slot"]] = position
        taken.append({**check, "rms_px": error})

    def interpolate(samples):
        anchors = np.array(sorted(samples))
        positions = np.stack([samples[slot] for slot in anchors])
        period = len(slots) if cyclic else None
        return np.column_stack([np.interp(slots, anchors, axis, period=period) for axis in positions.T])

    results = []
    for side, sign in zip(SIDES, (-1, 1), strict=True):
        required = (f"{side} arm shoulder", f"{side} arm wrist")
        if any(name not in by_name for name in required):
            raise ValueError(f"{side} arm needs a triangulated shoulder and wrist in the retained views")
        shoulder, wrist = (interpolate(by_name[name]) for name in required)
        # Preserve a neutral bend through occlusion. Observed elbow offsets
        # are interpolated relative to the moving shoulder-to-wrist segment.
        guide = shoulder + ELBOW_FRACTION * (wrist - shoulder)
        samples = by_name.get(f"{side} arm elbow", {})
        if samples:
            elbow = guide + interpolate({slot: p - guide[slot] for slot, p in samples.items()})
        else:
            elbow = guide + np.array([sign * ELBOW_SIDE, ELBOW_DEPTH, 0.0])
        results.append(np.stack((shoulder, elbow, wrist), axis=1))
    return np.stack(results, axis=1), taken, omitted


def arm_mesh(joints, radius):
    return merge(
        segment
        for shoulder, elbow, wrist in joints
        for segment in (
            capsule(shoulder, elbow, radius, ELBOW_TAPER * radius),
            capsule(elbow, wrist, ELBOW_TAPER * radius, WRIST_TAPER * radius),
        )
    )


def locked_bend(shoulder, elbow, wrist, lengths):
    """Keep the observed bend side while enforcing both shared bone lengths."""
    axis = wrist - shoulder
    distance = np.linalg.norm(axis)
    if distance <= MIN_BEND:
        raise ValueError("the tracked shoulder and wrist coincide")
    axis /= distance
    upper, lower = lengths
    distance = np.clip(distance, abs(upper - lower) + MIN_BEND, upper + lower - MIN_BEND)
    along = (upper ** 2 - lower ** 2 + distance ** 2) / (2 * distance)
    bend = elbow - shoulder
    bend -= (bend @ axis) * axis
    if np.linalg.norm(bend) <= MIN_BEND:
        bend = np.cross(axis, np.eye(3)[np.argmin(np.abs(axis))])
    bend *= np.sqrt(max(0.0, upper ** 2 - along ** 2)) / np.linalg.norm(bend)
    return np.stack((shoulder, shoulder + along * axis + bend, shoulder + distance * axis))


def seat_arms(arms, fields, axes, origin, step, lengths=None):
    if lengths is None:
        lengths = np.median(np.linalg.norm(np.diff(arms, axis=2), axis=-1), axis=0)
    seated = []
    for joints, field in zip(arms, fields, strict=True):
        support = np.stack([axis[index] for axis, index in zip(axes, np.nonzero(field < 0), strict=True)], axis=1)
        shoulders = joints[:, 0]
        level = ndimage.map_coordinates(field, ((shoulders - origin) / step).T, order=1, mode="constant",
                                        cval=np.inf)
        anchors = shoulders.copy()
        for side in np.flatnonzero(level >= 0):
            nearest = np.argmin(np.sum((support - shoulders[side]) ** 2, axis=1))
            anchors[side] = support[nearest]
        seated.append(np.stack([locked_bend(anchor, elbow, wrist, bones)
                                for anchor, (_, elbow, wrist), bones in zip(anchors, joints, lengths, strict=True)]))
    return np.stack(seated), lengths


def run(args):
    manifest_views, calibration, camera, poses, retained, axes, origin, step, margin = read_fold(args)
    wing_fit = json.loads(args.wing_fit.read_text())
    torso_fit = json.loads(args.torso_fit.read_text())
    if (wing_fit["fit_directions"] != list(retained) or torso_fit["fit_directions"] != list(retained)
            or Path(wing_fit["camera_input"]).resolve() != args.camera.resolve()
            or Path(wing_fit["hull_input"]).resolve() != args.hulls.resolve()):
        raise ValueError("the parent fits must use the same calibration and retained views")
    slots = sorted(poses)
    if [row["slot"] for row in wing_fit["poses"]] != slots:
        raise ValueError("the fitted wings and arms must share pose slots")
    arms, taken, omitted = arm_tracks(slots, manifest_views, calibration,
                                     json.loads(args.arm_marks.read_text()), retained)
    wing_shape = wing_fit["shared_shape"]
    data = [prepare(slot, poses[slot], axes, step, margin, np.array(row["fitted_joints"]), wing_shape)
            for slot, row in zip(slots, wing_fit["poses"], strict=True)]
    wings = [merge(wing(side, wing_shape, THICKNESS) for side in pose.joints) for pose in data]
    widths = np.abs(arms[:, :, 0, 0] - np.array([pose.centre[0] for pose in data])[:, None])
    width = np.clip(np.median(widths), MIN_TORSO_WIDTH, MAX_TORSO_WIDTH)
    start = np.array(torso_fit["torso_radius_x_y_bias_y"])
    start[0] = width
    lower, upper = TORSO_MIN.copy(), TORSO_MAX.copy()
    lower[0] = max(MIN_TORSO_WIDTH, width - SHOULDER_WIDTH_TOLERANCE)
    upper[0] = min(MAX_TORSO_WIDTH, width + SHOULDER_WIDTH_TOLERANCE)
    views = [prepare_views(poses[slot], merge((wing_mesh, arm_mesh(joints, INITIAL_ARM_RADIUS))))
             for slot, wing_mesh, joints in zip(slots, wings, arms, strict=True)]
    shape = fit_torso([replace(pose, views=view) for pose, view in zip(data, views, strict=True)],
                      start, lower, upper)
    fields = [torso_field(pose.field, axes, pose.centre, shape) for pose in data]
    bodies = [merge((surface_nets(field, origin, step), wing_mesh))
              for field, wing_mesh in zip(fields, wings, strict=True)]
    seated, lengths = seat_arms(arms, fields, axes, origin, step)
    arm_views = [prepare_views(poses[slot], body) for slot, body in zip(slots, bodies, strict=True)]
    losses = {radius: float(np.mean([mesh_loss(arm_mesh(joints, radius), view)
                                    for joints, view in zip(arms, arm_views, strict=True)]))
              for radius in ARM_RADII}
    radius = min(losses, key=losses.get)

    for name in ("split", "arms", "rigged"):
        (args.out / name).mkdir(parents=True, exist_ok=False)
    for slot, body, joints, locked in zip(slots, bodies, arms, seated, strict=True):
        for name, result in (("split", body), ("arms", merge((body, arm_mesh(joints, radius)))),
                             ("rigged", merge((body, arm_mesh(locked, radius))))):
            write_mesh(args.out / name / f"pose-{slot:03}", *result, poses[slot], retained, camera)
    (args.out / "arm-fit.json").write_text(json.dumps({
        "fit_directions": retained, "holdout": args.holdout,
        "torso_radius_x_y_bias_y": shape.tolist(), "arm_radius": radius,
        "retained_arm_radius_losses": losses, "marks_used": taken, "marks_omitted": omitted,
        "shared_rigged_segment_lengths": lengths.tolist(),
        "poses": [{"slot": slot, "joint_positions": joints.tolist(), "seated_joint_positions": locked.tolist()}
                  for slot, joints, locked in zip(slots, arms, seated, strict=True)],
    }, indent=2, allow_nan=False) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--holdout", type=int, choices=NATIVE_DIRECTIONS, default=HELD_OUT)
    for name in ("manifest", "camera", "hulls", "wing-fit", "torso-fit", "arm-marks", "out"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    run(parser.parse_args())


if __name__ == "__main__":
    main()
