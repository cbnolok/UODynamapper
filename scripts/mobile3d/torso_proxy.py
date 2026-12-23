#!/usr/bin/env python3
"""Fit a shared torso envelope and separate wing roots on retained EC views.

Compare two interventions using the same fitted distal wing geometry. The first
limits the body hull's depth through the trunk. The second also replaces the
proximal membrane with two tapered articulated segments.
"""

import argparse
from dataclasses import dataclass
import json
from pathlib import Path

import numpy as np
from scipy import ndimage

from fit_horse import capsule
from reconstruct import NATIVE_DIRECTIONS, surface_nets, write_mesh
from wing_proxy import (
    FALSE_POSITIVE_WEIGHT, HELD_OUT, THICKNESS, core_field, descend, merge, mesh_loss,
    prepare_views, read_fold, wing,
)


TRUNK_Z_MIN = 20.0
TRUNK_Z_MAX = 84.0
TRUNK_FADE = 16.0
BOUNDARY_EXPANSION = 4.0
SPINE_BAND = (43.0, 60.0)
SPINE_HALFWIDTH = 18.0
TORSO_START = np.array([43.0, 36.0, 0.0])
TORSO_MIN = np.array([31.0, 16.0, -16.0])
TORSO_MAX = np.array([58.0, 62.0, 16.0])
TORSO_STEPS = (8.0, 4.0, 2.0)
DEPTH_PRIOR_WEIGHT = 0.035
SHOULDER_WIDTH = 0.38
SHOULDER_BACK = 0.38
SHOULDER_HEIGHT = 56.0
SHOULDER_SAMPLE_HEIGHT = 10.0
LOWER_BONE_FRACTION = 0.55
ELBOW_VERTICAL_BEND = 4.0
WRIST_RADIUS_SCALE = 0.55
ELBOW_RADIUS_SCALE = 0.80
ROOT_RADII = (2.5, 3.5, 4.5, 5.5)


@dataclass
class PoseData:
    slot: int
    field: np.ndarray
    samples: np.ndarray
    centre: np.ndarray
    views: list
    sample_pixels: list
    joints: np.ndarray


def trunk_plane(z):
    """Expand the ellipse smoothly at the pelvis and neck joins."""
    ramp = np.clip(np.minimum(z - TRUNK_Z_MIN, TRUNK_Z_MAX - z) / TRUNK_FADE, 0.0, 1.0)
    return 1.0 + BOUNDARY_EXPANSION * (1.0 - ramp)


def ellipse_score(x, y, z, centre, shape):
    radius_x, radius_y, offset_y = shape
    return np.hypot((x - centre[0]) / radius_x, (y - centre[1] - offset_y) / radius_y) - trunk_plane(z)


def torso_field(field, axes, centre, shape):
    result = field.copy()
    indices = np.flatnonzero((axes[2] > TRUNK_Z_MIN) & (axes[2] < TRUNK_Z_MAX))
    band = slice(indices[0], indices[-1] + 1)
    x, y, z = (axes[0][:, None, None], axes[1][None, :, None], axes[2][None, None, band])
    distance = ellipse_score(x, y, z, centre, shape) * min(shape[:2])
    np.maximum(result[:, :, band], distance, out=result[:, :, band])
    return result


def trunk_samples(field, axes):
    samples = np.stack([axis[index] for axis, index in zip(axes, np.nonzero(field < 0), strict=True)], axis=1)
    spine = samples[(abs(samples[:, 0]) < SPINE_HALFWIDTH) & (samples[:, 2] > SPINE_BAND[0])
                    & (samples[:, 2] < SPINE_BAND[1])]
    if not len(spine):
        raise ValueError("no support in the central trunk")
    return samples, np.median(spine, axis=0)


def prepare(slot, pose, axes, step, margin, joints, wing_shape):
    field = core_field(pose, axes, step, margin)
    samples, centre = trunk_samples(field, axes)
    wings = merge(wing(points, wing_shape, THICKNESS) for points in joints)
    views = prepare_views(pose, wings)
    pixels = []
    for view in views:
        uv = np.floor(samples @ view.projection.T + view.pivot - view.canvas.origin).astype(np.int32)
        width, height = view.canvas.size
        in_frame = np.all((uv >= 0) & (uv < (width, height)), axis=1)
        pixels.append(np.where(in_frame, uv[:, 1] * width + uv[:, 0], -1))
    return PoseData(slot, field, samples, centre, views, pixels, joints)


def sample_loss(data, shape):
    x, y, z = data.samples.T
    kept = ((z <= TRUNK_Z_MIN) | (z >= TRUNK_Z_MAX)
            | (ellipse_score(x, y, z, data.centre, shape) <= 0))
    loss = []
    for view, pixels in zip(data.views, data.sample_pixels, strict=True):
        body = np.zeros_like(view.mask)
        body.flat[pixels[kept & (pixels >= 0)]] = True
        mask = ndimage.binary_closing(body) | view.core  # fixed distal wing mask
        missing = np.count_nonzero(view.mask & ~mask)
        extra = np.count_nonzero(mask & ~view.mask)
        loss.append((missing + FALSE_POSITIVE_WEIGHT * extra) / view.mask.sum())
    return float(np.mean(loss))


def fit_torso(poses, initial=TORSO_START, lower=TORSO_MIN, upper=TORSO_MAX):
    def loss(shape):
        silhouette = np.mean([sample_loss(pose, shape) for pose in poses])
        depth_prior = DEPTH_PRIOR_WEIGHT * (shape[1] / TORSO_MAX[1]) ** 2
        return silhouette + depth_prior

    return descend(initial, lower, upper, TORSO_STEPS, loss)


def root_joints(data, shape):
    x, y, z = data.samples.T
    inside = ellipse_score(x, y, z, data.centre, shape) < 0
    shoulders = data.samples[inside & (np.abs(z - SHOULDER_HEIGHT) <= SHOULDER_SAMPLE_HEIGHT)]
    if not len(shoulders):
        raise ValueError(f"pose {data.slot}: no retained shoulder samples")
    radius_x, radius_y, bias_y = shape
    result = []
    for sign, (_, wrist, tip) in zip((-1, 1), data.joints, strict=True):
        target = np.array([data.centre[0] + sign * SHOULDER_WIDTH * radius_x,
                           data.centre[1] + bias_y + SHOULDER_BACK * radius_y,
                           SHOULDER_HEIGHT])
        # Seat the root inside retained body geometry before fitting its radius.
        seed = shoulders[np.argmin(np.sum((shoulders - target) ** 2, axis=1))]
        result.append(np.stack((seed, wrist, tip)))
    return np.stack(result)


def wing_with_roots(joints, shape, radius):
    root, wrist, tip = joints
    elbow = root + LOWER_BONE_FRACTION * (wrist - root)
    elbow[2] -= ELBOW_VERTICAL_BEND
    panel = wing(np.stack((elbow, wrist, tip)), shape, THICKNESS)
    upper = capsule(root, elbow, radius, ELBOW_RADIUS_SCALE * radius)
    lower = capsule(elbow, wrist, ELBOW_RADIUS_SCALE * radius, WRIST_RADIUS_SCALE * radius)
    return merge((panel, upper, lower))


def run(args):
    _, _, camera, poses, retained, axes, origin, step, margin = read_fold(args)
    fit = json.loads(args.wing_fit.read_text())
    if (fit["fit_directions"] != list(retained)
            or Path(fit["camera_input"]).resolve() != args.camera.resolve()
            or Path(fit["hull_input"]).resolve() != args.hulls.resolve()):
        raise ValueError("the wing fit must use this fold's calibrated camera and retained directions")
    slots = sorted(poses)
    if [row["slot"] for row in fit["poses"]] != slots:
        raise ValueError("the wing fit must contain the same pose slots")
    wing_shape = fit["shared_shape"]
    data = [prepare(slot, poses[slot], axes, step, margin, np.array(row["fitted_joints"]), wing_shape)
            for slot, row in zip(slots, fit["poses"], strict=True)]
    shape = fit_torso(data)
    bodies = [surface_nets(torso_field(pose.field, axes, pose.centre, shape), origin, step) for pose in data]
    roots = [root_joints(pose, shape) for pose in data]
    views = [prepare_views(poses[slot], body) for slot, body in zip(slots, bodies, strict=True)]

    def root_mesh(joints, radius):
        return merge(wing_with_roots(side, wing_shape, radius) for side in joints)

    radius_losses = {r: float(np.mean([mesh_loss(root_mesh(joints, r), view)
                                       for joints, view in zip(roots, views, strict=True)])) for r in ROOT_RADII}
    radius = min(radius_losses, key=radius_losses.get)
    args.out.mkdir(parents=True, exist_ok=True)
    for name in ("torso", "roots"):
        (args.out / name).mkdir()
    details = []
    for pose, body, joints, view in zip(data, bodies, roots, views, strict=True):
        fixed_wings = merge(wing(side, wing_shape, THICKNESS) for side in pose.joints)
        rooted_wings = root_mesh(joints, radius)
        for name, wings in (("torso", fixed_wings), ("roots", rooted_wings)):
            mesh = merge((body, wings))
            write_mesh(args.out / name / f"pose-{pose.slot:03}", *mesh, poses[pose.slot], retained, camera)
        details.append({"slot": pose.slot, "torso_centre": pose.centre.tolist(),
                        "seated_wing_joints": joints.tolist(),
                        "torso_retained_loss": mesh_loss(fixed_wings, view),
                        "roots_retained_loss": mesh_loss(rooted_wings, view)})
    (args.out / "torso-fit.json").write_text(json.dumps({
        "fit_directions": retained, "holdout": args.holdout, "torso_radius_x_y_bias_y": shape.tolist(),
        "root_radius": radius, "root_radius_retained_losses": radius_losses, "poses": details,
    }, indent=2, allow_nan=False) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--holdout", type=int, choices=NATIVE_DIRECTIONS, default=HELD_OUT)
    for name in ("manifest", "camera", "hulls", "wing-fit", "out"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    run(parser.parse_args())


if __name__ == "__main__":
    main()
