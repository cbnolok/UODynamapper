#!/usr/bin/env python3
"""Fit a shared Classic horse shadow mesh to calibrated native sprite views.

The stand hull supplies the upper body. Its rigid transform and four two-link
legs are fitted to each pose. Leg lengths and cross sections are shared by all
actions. The output preserves topology within each experiment. The legs overlap
the torso at their roots, so the mesh is intended for silhouette and shadow
evaluation. Landmark coordinates are PNG pixel edges with half-integer centers.
"""

import argparse
from dataclasses import dataclass
from itertools import combinations
import json
import math
from pathlib import Path
from types import SimpleNamespace

import numpy as np
from scipy import ndimage, optimize

from preview import Canvas, intersection_over_union, rasterize
from reconstruct import NATIVE_DIRECTIONS, carve, read_clip, surface_nets, write_mesh
from share_shape import excluded_camera, score


HORSE = 200
TROT_ACTION = 0
GALLOP_ACTION = 1
STAND_ACTION = 2
CORE_FLOOR = 18.0
BODY_CENTER = np.array([0.0, 0.0, 26.0])
TORSO_MIN = np.array([-13.0, -19.0, 19.0])
TORSO_MAX = np.array([13.0, 20.0, 37.0])
ALIGN_MARGIN = 3.0
MAX_SHIFT = 8.0
MAX_PITCH = math.radians(22.5)
CORE_SPARSE_STRIDE = 3
LANDMARK_WEIGHT = 1.5
SHAPE_WEIGHT = 2.0
POSE_PRIOR_WEIGHT = 0.11
GROUND_WEIGHT = 3.0
GROUND_MARK_TOLERANCE = 2.0
BONE_SAMPLE_FRACTIONS = np.linspace(0.15, 0.95, 6)
FIT_MARGIN = 0.8
OUTSIDE_FIELD_PX = 16.0
MAX_LEG_EVALUATIONS = 100
MIN_BONE_NORM = 1e-8
HOOVES_ROI_RADIUS = 8.0
TRACK_REPROJECTION_LIMIT = 3.0
SIDES = 10
REACH_PERCENTILE = 90
REACH_PADDING = 1.0
LEG_NAMES = ("left_fore", "right_fore", "left_hind", "right_hind")


@dataclass(frozen=True)
class Leg:
    root: tuple
    joint: tuple
    hoof: tuple
    radii: tuple


# Sides are named as they appear in facing 3, consistent with the earlier marks.
FORE = Leg((5.6, -20.0, 25.0), (5.8, -23.0, 12.5), (6.2, -25.0, 2.0), (3.3, 1.65, 1.9))
HIND = Leg((6.3, 17.0, 25.0), (6.4, 20.0, 11.5), (6.7, 17.5, 2.0), (4.8, 1.85, 1.9))


def points_for_leg(name):
    template = FORE if name.endswith("fore") else HIND
    side = -1 if name.startswith("left") else 1
    return np.array([template.root, template.joint, template.hoof]) * [side, 1, 1], template.radii


def move_body(points, transform):
    x, y, z = (points - BODY_CENTER).T
    c, s = math.cos(transform[3]), math.sin(transform[3])
    return np.column_stack((x, c * y - s * z, s * y + c * z)) + BODY_CENTER + transform[:3]


def field_values(field, points, origin, step):
    return ndimage.map_coordinates(field, ((points - origin) / step).T, order=1, mode="constant", cval=OUTSIDE_FIELD_PX)


def fit_torso(reference_field, field, axes, origin, step):
    low = np.maximum(0, np.ceil((TORSO_MIN - origin) / step).astype(int))
    high = np.minimum(reference_field.shape, np.floor((TORSO_MAX - origin) / step).astype(int) + 1)
    window = tuple(slice(a, b, CORE_SPARSE_STRIDE) for a, b in zip(low, high, strict=True))
    reference = reference_field[window]
    close = np.abs(reference) < ALIGN_MARGIN
    if not close.any():
        raise ValueError("the reference torso has no surface samples within its fit box")
    samples = np.stack(np.meshgrid(*(axis[s] for axis, s in zip(axes, window, strict=True)), indexing="ij"), axis=-1)[close]
    limits = np.array([MAX_SHIFT, MAX_SHIFT, MAX_SHIFT, MAX_PITCH])

    def residual(parameters):
        mapped = move_body(samples, parameters)
        return np.r_[field_values(field, mapped, origin, step) - reference[close], parameters / limits]

    return optimize.least_squares(residual, np.zeros(4), bounds=(-limits, limits), loss="soft_l1").x


def landmark_rows(pose, marks, name, fit):
    return [(pose[d].projection, np.asarray(marks[d][name]) - pose[d].pivot)
            for d in fit if d in marks and name in marks[d]]


def agree_across_views(pose, offered, seeds, fit):
    """Keep automatic observations supported by two or more fitted views."""
    filtered = {direction: dict(points) for direction, points in seeds.items() if direction in fit}
    names = {name for direction in fit for name in offered.get(direction, {})}
    for name in names:
        directions = [d for d in fit if name in offered.get(d, {})]
        rows = landmark_rows(pose, offered, name, directions)
        if len(rows) < 2:
            continue
        matrices, positions = map(np.asarray, zip(*rows, strict=True))
        best = (0, -math.inf)
        accepted = []
        for pair in combinations(range(len(rows)), 2):
            point, rank_three = triangulate([rows[i] for i in pair], np.zeros(3))
            if not rank_three:
                continue
            errors = np.linalg.norm(matrices @ point - positions, axis=1)
            inliers = errors <= TRACK_REPROJECTION_LIMIT
            count = int(inliers.sum())
            if count < 2:
                continue
            # A user-supplied seed is trusted independently of tracker output.
            if any(not good and name in seeds.get(d, {}) for d, good in zip(directions, inliers, strict=True)):
                continue
            candidate = (count, -float(errors[inliers].mean()))
            if candidate > best:
                best, accepted = candidate, [d for d, good in zip(directions, inliers, strict=True) if good]
        for d in accepted:
            filtered.setdefault(d, {}).setdefault(name, offered[d][name])
    return filtered


def triangulate(rows, initial):
    if not rows:
        return initial, False
    projections, pixels = zip(*rows, strict=True)
    matrix, target = np.vstack(projections), np.concatenate(pixels)
    if np.linalg.matrix_rank(matrix) == 3:
        return np.linalg.lstsq(matrix, target, rcond=None)[0], True
    # Keep the seed along the unobserved axis when there is just one view.
    return initial + np.linalg.lstsq(matrix, target - matrix @ initial, rcond=None)[0], False


def seed_leg(name, pose, marks, fit, transform):
    rest, radii = points_for_leg(name)
    start = move_body(rest, transform)
    rows = [landmark_rows(pose, marks, name + suffix, fit) for suffix in ("_joint", "_hoof")]
    solved = [triangulate(row, initial) for row, initial in zip(rows, start[1:], strict=True)]
    return start, rows, np.vstack((start[0], *(point for point, _ in solved))), [good for _, good in solved], radii


def shared_lengths(seeds):
    results = {}
    for kind in ("fore", "hind"):
        samples = [[], []]
        reaches = []
        rest, _ = points_for_leg("right_" + kind)
        rest_lengths = np.linalg.norm(np.diff(rest, axis=0), axis=1)
        for key, legs in seeds.items():
            # The target action may contribute pose evidence later, but it does not set bone dimensions.
            if key[0] == TROT_ACTION:
                continue
            for name in LEG_NAMES:
                if not name.endswith(kind):
                    continue
                _, _, position, good, _ = legs[name]
                if good[-1]:
                    reaches.append(float(np.linalg.norm(position[-1] - position[0])))
                segment_lengths = np.linalg.norm(np.diff(position, axis=0), axis=1)
                for i, enough in enumerate((good[0], all(good))):
                    if enough and 0.65 * rest_lengths[i] < segment_lengths[i] < 1.45 * rest_lengths[i]:
                        samples[i].append(segment_lengths[i])
        lengths = [float(np.median(values)) if values else float(rest_lengths[i]) for i, values in enumerate(samples)]
        if reaches and not any(samples):
            # Long, nearly extended poses constrain total reach. Allocate it
            # between the segments using the starting proportions.
            reach = np.percentile(reaches, REACH_PERCENTILE) + REACH_PADDING
            lengths = (rest_lengths * np.clip(reach / rest_lengths.sum(), 0.9, 1.35)).tolist()
        results[kind] = {"lengths": lengths, "segment_observations": list(map(len, samples)),
                         "reach_observations": len(reaches)}
    return results


def fit_leg(seed, lengths, field, origin, step, ground):
    reference, rows, initial, _, radii = seed
    unit = np.diff(initial, axis=0)
    norms = np.linalg.norm(unit, axis=1, keepdims=True)
    expected = np.diff(reference, axis=0)
    unit = np.divide(unit, norms, out=expected / np.linalg.norm(expected, axis=1, keepdims=True),
                     where=norms > MIN_BONE_NORM)
    root = initial[0]

    def pose(vector):
        directions = vector.reshape((2, 3))
        norms = np.maximum(np.linalg.norm(directions, axis=1), MIN_BONE_NORM)
        bones = directions * (lengths / norms)[:, None]
        return np.vstack((root, root + np.cumsum(bones, axis=0))), norms

    def residual(vector):
        joints, norms = pose(vector)
        samples = joints[:-1, None, :] + np.diff(joints, axis=0)[:, None, :] * BONE_SAMPLE_FRACTIONS[None, :, None]
        distance = field_values(field, samples.reshape(-1, 3), origin, step)
        terms = [(np.ravel(joints[1:] - reference[1:]) * POSE_PRIOR_WEIGHT),
                 SHAPE_WEIGHT * np.maximum(distance - FIT_MARGIN, 0), norms - 1]
        terms.extend(LANDMARK_WEIGHT * (projection @ joint - target)
                     for joint, views in zip(joints[1:], rows, strict=True) for projection, target in views)
        if ground:
            terms.append(np.array([GROUND_WEIGHT * (joints[-1, 2] - radii[-1])]))
        return np.concatenate(terms)

    fit = optimize.least_squares(residual, unit.ravel(), loss="soft_l1", f_scale=2.0, max_nfev=MAX_LEG_EVALUATIONS)
    return pose(fit.x)[0]


def capsule(a, b, r_a, r_b):
    """Make consistently wound ends and rings around an articulated segment."""
    axis = b - a
    axis /= np.linalg.norm(axis)
    direction = np.eye(3)[np.argmin(np.abs(axis))]
    side = np.cross(direction, axis)
    side /= np.linalg.norm(side)
    front = np.cross(axis, side)
    angle = np.linspace(0, 2 * math.pi, SIDES, endpoint=False)
    radial = np.cos(angle)[:, None] * side + np.sin(angle)[:, None] * front
    diagonal = math.sqrt(0.5)
    rings = [(a - axis * r_a * diagonal, r_a * diagonal), (a, r_a), (b, r_b),
             (b + axis * r_b * diagonal, r_b * diagonal)]
    vertices = np.vstack((a - axis * r_a, *(center + radial * radius for center, radius in rings), b + axis * r_b))
    tip = len(vertices) - 1
    faces = []
    for i in range(SIDES):
        j = (i + 1) % SIDES
        faces.extend(((0, j + 1, i + 1), (tip, tip - SIDES + i, tip - SIDES + j)))
        for ring in range(len(rings) - 1):
            low, high = 1 + ring * SIDES, 1 + (ring + 1) * SIDES
            faces.extend(((low + i, low + j, high + j), (low + i, high + j, high + i)))
    return vertices, np.asarray(faces, dtype=np.uint32)


def mesh_pose(core, transform, legs):
    core_vertices, core_faces = core
    vertices, faces = [move_body(core_vertices, transform)], [core_faces]
    offset = len(core_vertices)
    for joints, radii in legs:
        for a, b, r_a, r_b in zip(joints[:-1], joints[1:], radii[:-1], radii[1:], strict=True):
            positions, triangles = capsule(a, b, r_a, r_b)
            vertices.append(positions)
            faces.append(triangles + offset)
            offset += len(positions)
    return np.vstack(vertices).astype(np.float32), np.vstack(faces)


def checked_surface(field, origin, step):
    inside = field < 0
    if not inside.any() or any(np.take(inside, [0, -1], axis=axis).any() for axis in range(3)):
        raise ValueError("the geometry is empty or touches the grid border")
    return surface_nets(field, origin, step)


def score_legs(mesh_data, view, marks):
    centers = [point for name, point in marks.items() if name.endswith("_hoof")]
    if not centers:
        return None
    vertices, faces = mesh_data
    height, width = view.mask.shape
    canvas = Canvas(np.zeros(2), (width, height))
    prediction = rasterize(vertices @ view.projection.T + view.pivot, faces, canvas)
    yy, xx = np.ogrid[:height, :width]
    region = np.zeros_like(view.mask)
    for x, y in centers:
        region |= (xx + 0.5 - x) ** 2 + (yy + 0.5 - y) ** 2 <= HOOVES_ROI_RADIUS ** 2
    return intersection_over_union(view.mask & region, prediction & region)


def run(args):
    reference = json.loads(args.grid_report.read_text())
    fixed = reference["grid"]
    step = fixed["step"]
    origin = np.asarray(fixed["origin"])
    axes = tuple((start + np.arange(size) * step).astype(np.float32)
                 for start, size in zip(origin, fixed["shape"], strict=True))
    camera = SimpleNamespace(alpha=reference["alpha_cutoff"], pitch=reference["pitch_deg"],
                             vertical_scale=reference["vertical_scale"], azimuth_offset=reference["azimuth_offset_deg"],
                             azimuth_sign=reference["azimuth_sign"])
    fit = tuple(d for d in NATIVE_DIRECTIONS if d != args.exclude_direction)
    source_paths = {}
    marks, reference_marks, manifests = {}, {}, {}
    for source, annotations in args.clip:
        path = Path(source)
        manifest = json.loads(path.read_text())
        action = manifest["action"]
        if manifest["family"] != "cc" or manifest["body"] != HORSE or action in manifests:
            raise ValueError("supply a distinct Classic horse action with each --clip")
        manifests[action], source_paths[action] = manifest, path
        marks[action] = read_marks(Path(annotations))
        reference_marks[action] = marks[action]
    if set(manifests) != {TROT_ACTION, GALLOP_ACTION, STAND_ACTION}:
        raise ValueError("supply the horse's stand, trot and gallop")
    identity = {manifest["package_hash64"] for manifest in manifests.values()}
    if len(identity) != 1:
        raise ValueError("use a single source package for all actions")
    seeds_only = first_marks(marks[TROT_ACTION]) if args.seed_only or args.tracked_trot else None
    tracks = read_marks(args.tracked_trot) if args.tracked_trot else None
    contacts = json.loads(args.contacts.read_text()) if args.contacts else {}
    dropped = []
    if args.exclude_direction:
        calibration = json.loads(args.stand_calibration.read_text())
        camera, dropped = excluded_camera(manifests[STAND_ACTION], calibration, args.exclude_direction, camera)
    poses, fields = {}, {}
    for action, path in source_paths.items():
        sequence, _ = read_clip(path, camera)
        for slot, pose in sorted(sequence.items()):
            if any(d not in pose for d in fit):
                raise ValueError(f"action {action} slot {slot} lacks a fitting view")
            poses[action, slot] = pose
            fields[action, slot] = carve(axes, step, [pose[d] for d in fit], reference["margin_px"])
    if seeds_only is not None:
        marks[TROT_ACTION] = {
            slot: (agree_across_views(pose, tracks.get(slot, {}), seeds_only.get(slot, {}), fit)
                   if tracks is not None else seeds_only.get(slot, {}))
            for (action, slot), pose in poses.items() if action == TROT_ACTION
        }
    reference_field = fields[STAND_ACTION, 0]
    core = checked_surface(np.maximum(reference_field, CORE_FLOOR - axes[2]), origin, step)
    transforms = {key: fit_torso(reference_field, field, axes, origin, step) for key, field in fields.items()}
    seeds = {key: {name: seed_leg(name, pose, marks[key[0]].get(key[1], {}), fit, transforms[key])
                   for name in LEG_NAMES} for key, pose in poses.items()}
    dimensions = shared_lengths(seeds)
    args.out.mkdir(parents=True)
    report = {"fit_directions": fit, "held_out_direction": args.exclude_direction, "pitch_deg": camera.pitch,
              "vertical_scale": camera.vertical_scale, "dimensions": dimensions, "dropped_calibration_marks": dropped,
              "tracked_trot": str(args.tracked_trot) if args.tracked_trot else None, "seed_only": args.seed_only, "poses": []}
    for key, field in fields.items():
        action, slot = key
        pose = poses[key]
        planted = contacts.get(str(action), {}).get(str(slot))
        if action == STAND_ACTION:
            planted = LEG_NAMES
        elif planted is None or args.exclude_direction:
            planted = [name for name, (_, _, initial, good, radii) in seeds[key].items()
                       if good[-1] and abs(initial[-1, 2] - radii[-1]) <= GROUND_MARK_TOLERANCE]
        legs = {}
        for name, seed in seeds[key].items():
            lengths = np.asarray(dimensions[name.rsplit("_", 1)[1]]["lengths"])
            legs[name] = fit_leg(seed, lengths, field, origin, step, name in planted), seed[-1]
        articulated = mesh_pose(core, transforms[key], legs.values())
        independent = checked_surface(field, origin, step)
        row = {"action": action, "slot": slot, "body_transform": transforms[key].tolist(),
               "landmark_count": sum(len(points) for d, points in marks[action].get(slot, {}).items() if d in fit),
               "planted": list(planted), "joints": {name: joints.tolist() for name, (joints, _) in legs.items()},
               "measurements": {}}
        for label, mesh_data in (("independent", independent), ("articulated", articulated)):
            output = args.out / f"action-{action}" / label
            output.mkdir(exist_ok=True, parents=True)
            write_mesh(output / f"pose-{slot:03}", *mesh_data, pose, fit, camera)
            row["measurements"][label] = {}
            for direction, view in pose.items():
                result = score(*mesh_data, view)
                result["hoof_region_iou"] = score_legs(mesh_data, view, reference_marks[action].get(slot, {}).get(direction, {}))
                row["measurements"][label][direction] = result
        report["poses"].append(row)
    (args.out / "report.json").write_text(json.dumps(report, indent=2, allow_nan=False) + "\n")
    print(f"Fitted {len(poses)} poses in {args.out}")


def read_marks(path):
    return {int(slot): {int(direction): points for direction, points in views.items()}
            for slot, views in json.loads(path.read_text()).items()}


def first_marks(marks):
    seen = set()
    result = {}
    for slot, views in sorted(marks.items()):
        for direction, points in views.items():
            for name, point in points.items():
                if (direction, name) not in seen:
                    result.setdefault(slot, {}).setdefault(direction, {})[name] = point
                    seen.add((direction, name))
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--clip", metavar=("MANIFEST", "LANDMARKS"), nargs=2, action="append", required=True)
    parser.add_argument("--grid-report", type=Path, required=True)
    parser.add_argument("--stand-calibration", type=Path, required=True)
    parser.add_argument("--contacts", type=Path)
    tracking = parser.add_mutually_exclusive_group()
    tracking.add_argument("--tracked-trot", type=Path)
    tracking.add_argument("--seed-only", action="store_true", help="use only the first annotated trot point per view and name")
    parser.add_argument("--exclude-direction", type=int, choices=NATIVE_DIRECTIONS)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    try:
        run(args)
    except (OSError, KeyError, TypeError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
