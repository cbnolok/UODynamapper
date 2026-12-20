#!/usr/bin/env python3
"""Compare flat-ground shadows against a known, articulated synthetic clip."""

import argparse
import json
import math
from pathlib import Path

import numpy as np

from fit_horse import (CORE_FLOOR, LEG_NAMES, checked_surface, fit_leg, fit_torso, mesh_pose,
                       points_for_leg, seed_leg)
from preview import Canvas, above_ground, intersection_over_union, rasterize, shadow_step
from reconstruct import NATIVE_DIRECTIONS, Silhouette, camera, carve


WORLD_LIMITS = ((-36, 36), (-65, 65), (-10, 64))
CLIP_FRAMES = 5
SOURCE_SIZE = (144, 116)
SOURCE_PIVOT = np.array([72, 91])
PITCH = 17.0
VERTICAL_SCALE = math.sqrt(2) / math.cos(math.radians(PITCH))
HELD_DIRECTION = 5
MARGIN = 0.65
FIT_DIRECTIONS = tuple(d for d in NATIVE_DIRECTIONS if d != HELD_DIRECTION)
LIGHT_AZIMUTHS = (35, 115, 205, 295)
LIGHT_ELEVATION = 40
SHADOW_LENGTH = 0.44
Z_PLANT_EPSILON = 1e-6


def truth_core(axes, origin):
    x, y, z = np.ix_(*axes)
    ellipsoids = [
        ((0, 0, 25), (9, 27, 10)),
        ((0, -22, 33), (6.5, 11, 12)),
        ((0, -33, 42), (5, 9, 8)),
        ((0, -43, 42), (4.5, 8, 4)),
        ((0, 28, 26), (3.5, 9, 6)),
    ]
    field = np.minimum.reduce([((x-cx)/rx)**2 + ((y-cy)/ry)**2 + ((z-cz)/rz)**2 - 1
                               for (cx, cy, cz), (rx, ry, rz) in ellipsoids])
    return checked_surface(field, origin, 1)


def true_leg(name, phase):
    rest, radii = points_for_leg(name)
    root = rest[0]
    lengths = np.linalg.norm(np.diff(rest, axis=0), axis=1)
    ahead = math.sin(phase)
    lift = max(0, math.cos(phase))
    hoof = rest[-1] + [0.0, 3.2 * ahead, radii[-1] - rest[-1, 2] + 4.5 * lift]
    line = hoof - root
    distance = np.linalg.norm(line)
    # Keep the deliberately synthetic hoof path within two-link reach.
    direction = line / distance
    distance = min(distance, lengths.sum() - 0.05)
    hoof = root + distance * direction
    along = (lengths[0] ** 2 - lengths[1] ** 2 + distance ** 2) / (2 * distance)
    sagittal = np.array([0.0, direction[2], -direction[1]])
    sagittal /= np.linalg.norm(sagittal)
    offset = math.sqrt(max(0, lengths[0] ** 2 - along ** 2))
    joint = root + along * direction + offset * sagittal * (1 if name.endswith("fore") else -1)
    return np.vstack((root, joint, hoof)), radii


def synthetic_pose(core, index):
    phase = index * math.tau / CLIP_FRAMES
    legs = {name: true_leg(name, phase + (i % 3 != 0) * math.pi) for i, name in enumerate(LEG_NAMES)}
    mesh = mesh_pose(core, np.zeros(4), legs.values())
    pixels = Canvas(np.zeros(2), SOURCE_SIZE)
    views, marks = {}, {}
    for direction in NATIVE_DIRECTIONS:
        projection, forward = camera((direction - 3) * 45, PITCH, VERTICAL_SCALE)
        mask = rasterize(mesh[0] @ projection.T + SOURCE_PIVOT, mesh[1], pixels, mesh[0] @ forward)
        views[direction] = Silhouette(mask, SOURCE_PIVOT, projection, forward)
        marks[direction] = {}
        for name, (joints, _) in legs.items():
            if (direction == 3 and name.endswith("hind")) or (direction == 7 and name.endswith("fore")):
                continue
            joint, hoof = joints[1:] @ projection.T + SOURCE_PIVOT
            marks[direction][name + "_joint"] = joint
            marks[direction][name + "_hoof"] = hoof
    return mesh, views, marks, legs


def shadows(geometry, azimuth):
    step = shadow_step(azimuth, LIGHT_ELEVATION, SHADOW_LENGTH)
    clipped = [above_ground(*mesh) for mesh in geometry]
    points = [vertices[:, :2] + vertices[:, 2, None] * step for vertices, _ in clipped]
    canvas = Canvas.enclosing(points, 2)
    return [rasterize(projected, mesh[1], canvas) for projected, mesh in zip(points, clipped, strict=True)]


def run(output):
    axes = tuple(np.arange(lo, hi + 1, dtype=np.float32) for lo, hi in WORLD_LIMITS)
    origin = np.array([axis[0] for axis in axes])
    core = truth_core(axes, origin)
    clip = [synthetic_pose(core, index) for index in range(CLIP_FRAMES)]
    fields = [carve(axes, 1, [views[d] for d in FIT_DIRECTIONS], MARGIN) for _, views, _, _ in clip]
    reference = fields[0]
    fitted_core = checked_surface(np.maximum(reference, CORE_FLOOR - axes[2]), origin, 1)
    results = []
    for index, ((truth, views, marks, true_joints), field) in enumerate(zip(clip, fields, strict=True)):
        transform = fit_torso(reference, field, axes, origin, 1)
        fitted = {}
        for name, (joints, radii) in true_joints.items():
            length = np.linalg.norm(np.diff(joints, axis=0), axis=1)
            plant = abs(joints[-1, 2] - radii[-1]) < Z_PLANT_EPSILON
            seed = seed_leg(name, views, marks, FIT_DIRECTIONS, transform)
            fitted[name] = fit_leg(seed, length, field, origin, 1, plant), radii
        articulated = mesh_pose(fitted_core, transform, fitted.values())
        independent = checked_surface(field, origin, 1)
        scores = []
        for azimuth in LIGHT_AZIMUTHS:
            actual, baseline, rig = shadows((truth, independent, articulated), azimuth)
            scores.append({"light_azimuth": azimuth, "independent_iou": intersection_over_union(actual, baseline),
                           "articulated_iou": intersection_over_union(actual, rig)})
        hoof_error = {name: float(np.linalg.norm(joints[-1] - fitted[name][0][-1]))
                      for name, (joints, _) in true_joints.items()}
        results.append({"slot": index, "shadow": scores, "hoof_position_error": hoof_error})
    report = {"held_out_direction": HELD_DIRECTION, "known_lengths": True, "poses": results}
    output.write_text(json.dumps(report, indent=2, allow_nan=False) + "\n")
    print(output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    run(parser.parse_args().out)
