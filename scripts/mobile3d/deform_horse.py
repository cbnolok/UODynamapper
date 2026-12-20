#!/usr/bin/env python3
"""Use the fitted horse joints to deform the original stand-hull surface."""

import argparse
from dataclasses import dataclass
import json
from pathlib import Path
from types import SimpleNamespace

import numpy as np

from fit_horse import HORSE, LEG_NAMES, STAND_ACTION, move_body, read_marks, score_legs
from reconstruct import read_clip, write_mesh
from share_shape import score


STAND_SLOT = 0
BODY_LATERAL = np.array([1.0, 0.0, 0.0])
LATERAL_EPSILON = 1e-6
HIP_BLEND_PX = (-9.0, -2.0)
KNEE_BLEND_PX = (-2.5, 2.5)
LEG_FALLOFF_PX = (4.0, 10.0)
LEG_COMPETITION_PX = 2.0
MIN_EDGE_PX = 0.25
EDGE_STRETCH_PERCENTILES = (1, 50, 95, 99)


@dataclass(frozen=True)
class SurfaceBinding:
    leg_weights: np.ndarray
    shin_weights: np.ndarray


def smoothstep(values, lo, hi):
    t = np.clip((values - lo) / (hi - lo), 0.0, 1.0)
    return t * t * (3 - 2 * t)


def segment_distances(vertices, a, b):
    bone = b - a
    t = np.clip((vertices - a) @ bone / (bone @ bone), 0.0, 1.0)
    return np.linalg.norm(vertices - (a + t[:, None] * bone), axis=1)


def bind_surface(vertices, rest_joints):
    """Assign smooth weights using only the stand geometry and stand joints."""
    distance_lists, hip_weights, shin_weights = [], [], []
    for name in LEG_NAMES:
        root, knee, hoof = np.asarray(rest_joints[name])
        distance_lists.append(np.minimum(segment_distances(vertices, root, knee),
                                         segment_distances(vertices, knee, hoof)))
        hip_weights.append(1 - smoothstep(vertices[:, 2] - root[2], *HIP_BLEND_PX))
        shin_weights.append(1 - smoothstep(vertices[:, 2] - knee[2], *KNEE_BLEND_PX))
    distances = np.stack(distance_lists, axis=1)
    distance_sq = distances ** 2
    # Nearby bones compete for a point. Normalize before applying the torso and
    # distance falloffs so uncovered points continue to follow the body.
    weight = np.exp(-(distance_sq - distance_sq.min(axis=1, keepdims=True)) / (2 * LEG_COMPETITION_PX ** 2))
    weight /= weight.sum(axis=1, keepdims=True)
    weight *= np.stack(hip_weights, axis=1) * (1 - smoothstep(distances, *LEG_FALLOFF_PX))
    return SurfaceBinding(weight, np.stack(shin_weights, axis=1))


def segment_basis(a, b):
    axis = b - a
    axis /= np.linalg.norm(axis)
    lateral = BODY_LATERAL - (BODY_LATERAL @ axis) * axis
    length = np.linalg.norm(lateral)
    if length <= LATERAL_EPSILON:
        # A bone parallel to X has no usable projected body-lateral axis.
        reference = np.eye(3)[np.argmin(np.abs(axis))]
        lateral = reference - (reference @ axis) * axis
        length = np.linalg.norm(lateral)
    lateral /= length
    return np.column_stack((lateral, np.cross(axis, lateral), axis))


def move_segment(vertices, rest, target):
    rotation = segment_basis(*target) @ segment_basis(*rest).T
    return (vertices - rest[0]) @ rotation.T + target[0]


def deform_surface(vertices, binding, rest_joints, target_joints, body_transform):
    """Blend rigid bone transforms while keeping the stand triangle indices."""
    result = move_body(vertices, body_transform) * (1 - binding.leg_weights.sum(axis=1, keepdims=True))
    for i, name in enumerate(LEG_NAMES):
        used = binding.leg_weights[:, i] > 0
        rest, target = np.asarray(rest_joints[name]), np.asarray(target_joints[name])
        upper = move_segment(vertices[used], rest[:2], target[:2])
        lower = move_segment(vertices[used], rest[1:], target[1:])
        shin = binding.shin_weights[used, i, None]
        result[used] += (upper + shin * (lower - upper)) * binding.leg_weights[used, i, None]
    return result.astype(np.float32)


def measured_edges(vertices, faces):
    edges = np.vstack((faces[:, (0, 1)], faces[:, (1, 2)], faces[:, (2, 0)]))
    edges = np.unique(np.sort(edges, axis=1), axis=0)
    lengths = np.linalg.norm(vertices[edges[:, 1]] - vertices[edges[:, 0]], axis=1)
    keep = lengths >= MIN_EDGE_PX
    if not keep.any():
        raise ValueError("the reference has no sufficiently long edges to measure")
    return edges[keep], lengths[keep]


def path_to_pose(root, action, slot):
    return root / f"action-{action}" / "independent" / f"pose-{slot:03}.npz"


def confirm_projection(file, pose, fit):
    with np.load(file) as baseline:
        directions = sorted(pose)
        if (directions != baseline["directions"].tolist()
                or list(fit) != baseline["fit_directions"].tolist()
                or not np.allclose([pose[d].projection for d in directions], baseline["projection"])
                or not np.array_equal([pose[d].pivot for d in directions], baseline["pivots_px"])):
            raise ValueError(f"{file} has different views, pivots, or fit directions from the supplied clip")


def run(args):
    fit = json.loads((args.fit / "report.json").read_text())
    fit_directions = tuple(fit["fit_directions"])
    poses = {(row["action"], row["slot"]): row for row in fit["poses"]}
    stand = poses[STAND_ACTION, STAND_SLOT]
    rest_joints = stand["joints"]
    reference = path_to_pose(args.fit, STAND_ACTION, STAND_SLOT)
    with np.load(reference) as ref:
        if list(fit_directions) != ref["fit_directions"].tolist():
            raise ValueError(f"{reference} uses different fit directions from the pose report")
        vertices, faces = ref["vertices"], ref["faces"]
        camera = SimpleNamespace(alpha=int(ref["alpha_cutoff"].item()), pitch=fit["pitch_deg"],
                                 vertical_scale=fit["vertical_scale"], azimuth_offset=float(ref["azimuth_offset_deg"]),
                                 azimuth_sign=int(ref["azimuth_sign"]))
    binding = bind_surface(vertices, rest_joints)
    edges, edge_lengths = measured_edges(vertices, faces)
    details = {
        "reference": str(reference), "fit_directions": fit_directions, "held_out_direction": fit["held_out_direction"],
        "vertices": len(vertices), "triangles": len(faces), "ground_units": "horizontal source pixels",
        "edge_stretch_percentiles": EDGE_STRETCH_PERCENTILES, "poses": [],
    }
    args.out.mkdir(parents=True)
    actions = set()
    for source, annotations in args.clip:
        path = Path(source)
        manifest = json.loads(path.read_text())
        if manifest["family"] != "cc" or manifest["body"] != HORSE:
            raise ValueError(f"{path} is not a Classic horse export")
        action = manifest["action"]
        if action in actions:
            raise ValueError(f"repeated clip action {action}")
        actions.add(action)
        sequence, _ = read_clip(path, camera)
        marks = read_marks(Path(annotations))
        output = args.out / f"action-{action}"
        output.mkdir()
        for slot, pose in sorted(sequence.items()):
            previous = poses[action, slot]
            confirm_projection(path_to_pose(args.fit, action, slot), pose, fit_directions)
            moved = deform_surface(vertices, binding, rest_joints, previous["joints"], previous["body_transform"])
            if not np.isfinite(moved).all():
                raise ValueError(f"action {action} slot {slot} produced invalid geometry")
            write_mesh(output / f"pose-{slot:03}", moved, faces, pose, fit_directions, camera)
            stretch = np.linalg.norm(moved[edges[:, 1]] - moved[edges[:, 0]], axis=1) / edge_lengths
            scores = {}
            for direction, view in pose.items():
                entry = score(moved, faces, view)
                entry["hoof_region_iou"] = score_legs((moved, faces), view, marks.get(slot, {}).get(direction, {}))
                scores[direction] = entry
            details["poses"].append({
                "action": action, "slot": slot, "minimum_z": float(moved[:, 2].min()),
                "edge_stretch": np.percentile(stretch, EDGE_STRETCH_PERCENTILES).tolist(),
                "measurements": {**previous["measurements"], "deformed": scores},
            })
    (args.out / "report.json").write_text(json.dumps(details, indent=2, allow_nan=False) + "\n")
    print(f"Deformed {len(details['poses'])} poses in {args.out}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fit", type=Path, help="directory produced by fit_horse.py")
    parser.add_argument("--clip", metavar=("MANIFEST", "LANDMARKS"), nargs=2, action="append", required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    try:
        run(args)
    except (OSError, KeyError, TypeError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
