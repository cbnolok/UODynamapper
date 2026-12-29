#!/usr/bin/env python3
"""Fit one smooth neutral wing shape across poses, with bounded local motion."""

import argparse
from dataclasses import dataclass
from pathlib import Path
from statistics import mean

import numpy as np
from scipy.optimize import least_squares

from compare_native_folds import write_json
from hand_proxy import read_json
from reconstruct import NATIVE_DIRECTIONS, write_mesh
from wing_articulation import INNER_BLEND, INNER_TRAILING, OUTER_TRAILING, SLEEVE_TRAILING, ground_sections
from wing_proxy import (
    EDGE, MIN_NORMAL_LENGTH, PANEL, SIDES, THICKNESS, descend, line_fit, merge, mesh_loss,
    prepare_views, read_fold, wing_panel,
)


CONTROL_COUNT = 8
PARAMETERS = 7
LEADING_BOW = 3
FIXED_JOINTS = (0, 2, 4)
SUBDIVISION_LEVELS = 2
MOVE_LIMIT = 0.18
SHARED_STEPS = (0.12, 0.06, 0.03)
POSE_LIMIT = 0.08
POSE_STEPS = (0.06, 0.03, 0.015)
SHARED_TETHER = 0.020
POSE_TETHER = 0.018
POSE_SMOOTH = 0.012
MIN_PROJECTED_AREA = 0.12
JOINT_STEPS_PX = 16.0
JOINT_TETHER = 0.25
JOINT_SMOOTH = 0.35
JOINT_ROBUST_PX = 2.0
DISTAL_JOINTS = ("thumb", "tip")
TRACK_WEIGHT = 0.5
PRIOR_SCALES = (1.0, 0.875, 0.75, 0.625, 0.5, 0.375, 0.25, 0.125, 0.0)


def subdivide(weights, triangles, boundary):
    """Refine the open panel while retaining its three landmark vertices."""
    opposites = {}
    neighbors = [set() for _ in weights]
    for a, b, c in triangles:
        for i, j, opposite in ((a, b, c), (b, c, a), (c, a, b)):
            opposites.setdefault(tuple(sorted((i, j))), []).append(opposite)
            neighbors[i].add(j)
            neighbors[j].add(i)
    refined = weights.copy()
    for prev, current, next_ in zip(np.roll(boundary, 1), boundary, np.roll(boundary, -1), strict=True):
        if current not in FIXED_JOINTS:
            refined[current] = 0.75 * weights[current] + 0.125 * (weights[prev] + weights[next_])
    exterior = set(boundary)
    for vertex, adjacent in enumerate(neighbors):
        if vertex in exterior:
            continue
        valence = len(adjacent)
        beta = 3 / 16 if valence == 3 else 3 / (8 * valence)
        refined[vertex] = (1 - valence * beta) * weights[vertex] + beta * weights[sorted(adjacent)].sum(axis=0)

    midpoints, extra = {}, []
    for (a, b), other in opposites.items():
        midpoints[a, b] = len(weights) + len(extra)
        edge = weights[a] + weights[b]
        extra.append(0.5 * edge if len(other) == 1 else 0.375 * edge + 0.125 * weights[other].sum(axis=0))

    def midpoint(a, b):
        return midpoints[min(a, b), max(a, b)]

    faces = []
    for a, b, c in triangles:
        ab, bc, ca = midpoint(a, b), midpoint(b, c), midpoint(c, a)
        faces.extend(((a, ab, ca), (ab, b, bc), (ca, bc, c), (ab, bc, ca)))
    rim = [point for a, b in zip(boundary, np.roll(boundary, -1), strict=True) for point in (a, midpoint(a, b))]
    return np.vstack((refined, extra)), np.asarray(faces), np.asarray(rim)


def panel_topology():
    weights, triangles, rim = np.eye(CONTROL_COUNT), PANEL, EDGE[:, 0]
    for _ in range(SUBDIVISION_LEVELS):
        weights, triangles, rim = subdivide(weights, triangles, rim)
    count = len(weights)
    a, b = rim, np.roll(rim, -1)
    skirt = np.vstack((np.c_[b, a, a + count], np.c_[b, a + count, b + count]))
    shell_faces = np.vstack((triangles, triangles[:, ::-1] + count, skirt))
    return weights, triangles, rim, shell_faces


WEIGHTS, TRIANGLES, RIM, SHELL_FACES = panel_topology()


def triangle_normals(vertices):
    corners = vertices[TRIANGLES]
    return np.cross(corners[:, 1] - corners[:, 0], corners[:, 2] - corners[:, 0])


@dataclass
class Panel:
    surface: np.ndarray
    displacements: np.ndarray
    orientation: np.ndarray
    min_area: np.ndarray

    @classmethod
    def from_pose(cls, joints, shape, handedness):
        base, normal = wing_panel(joints, shape)
        length = np.linalg.norm(normal)
        if length <= MIN_NORMAL_LENGTH:
            raise ValueError("degenerate span or trailing edge")
        span = joints[2] - joints[1]
        span_length = np.linalg.norm(span)
        normal /= length
        chord = np.cross(normal, span / span_length)
        # Displacement coefficients use fractions of the length from thumb to tip.
        axes = np.stack((chord, handedness * normal)) * span_length
        controls = (INNER_TRAILING, OUTER_TRAILING, LEADING_BOW)
        weights = WEIGHTS[:, controls].copy()
        weights[:, 0] += INNER_BLEND * WEIGHTS[:, SLEEVE_TRAILING]
        motions = (weights[:, :, None, None] * axes).reshape(len(WEIGHTS), PARAMETERS - 1, 3)
        surface = WEIGHTS @ base
        distance = np.linalg.norm(surface[:, None] - surface[RIM], axis=-1).min(axis=1)
        camber = distance / distance.max()
        camber_motion = camber[:, None] * axes[1]
        derivatives = np.concatenate((motions, camber_motion[:, None, :]), axis=1)
        orientation = triangle_normals(surface)
        min_area = MIN_PROJECTED_AREA * np.sum(orientation ** 2, axis=1)
        return cls(surface, derivatives, orientation, min_area)

    def mesh(self, coefficients):
        surface = self.surface + np.einsum("ijk,j->ik", self.displacements, coefficients)
        normals = triangle_normals(surface)
        if np.any(np.sum(normals * self.orientation, axis=1) < self.min_area):
            return None
        summed = np.zeros_like(surface)
        for corner in TRIANGLES.T:
            np.add.at(summed, corner, normals)
        norm = np.linalg.norm(summed, axis=1)
        if (norm < MIN_NORMAL_LENGTH).any():
            return None
        lift = (THICKNESS / 2) * summed / norm[:, None]
        return np.vstack((surface + lift, surface - lift)), SHELL_FACES


def refit_landmarks(initial, poses, manifest_views, calibration, marks, cyclic, tracks=()):
    """Regularize pose corrections using retained thumb and tip observations."""
    joints = initial.copy()
    counts = {}
    weighted_marks = [(row, 1.0) for row in marks]
    weighted_marks.extend((row, TRACK_WEIGHT) for row in tracks)
    for side_index, side in enumerate(SIDES):
        for joint_index, joint in enumerate(DISTAL_JOINTS, start=1):
            name = f"{side} wing {joint}"
            rows = []
            for record, weight in weighted_marks:
                if record["name"] != name:
                    continue
                slot = record["slot"]
                pixels = {d: point for d, point in record["pixels"].items() if int(d) in poses[slot]}
                if len(pixels) < 2:
                    continue
                _, _, accepted = line_fit({**record, "pixels": pixels}, manifest_views, calibration)
                if not accepted:
                    continue
                for direction, pixel in pixels.items():
                    view = poses[slot][int(direction)]
                    rows.append((slot, view.projection, np.subtract(pixel, view.pivot), weight))
            counts[name] = len(rows)
            if not rows:
                continue
            slots, projection, target, weights = map(np.asarray, zip(*rows, strict=True))
            seed = initial[:, side_index, joint_index]

            def residual(displacement):
                delta = displacement.reshape(seed.shape)
                projected = np.einsum("nij,nj->ni", projection, (seed + delta)[slots])
                acceleration = (np.roll(delta, -1, axis=0) - 2 * delta + np.roll(delta, 1, axis=0)
                                if cyclic else np.diff(delta, n=2, axis=0))
                return np.concatenate((((projected - target) * weights[:, None]).ravel(), JOINT_TETHER * displacement,
                                       JOINT_SMOOTH * acceleration.ravel()))

            result = least_squares(residual, np.zeros(seed.size), bounds=(-JOINT_STEPS_PX, JOINT_STEPS_PX),
                                   loss="soft_l1", f_scale=JOINT_ROBUST_PX)
            if not result.success:
                raise ValueError(f"{name}: landmark refit did not converge")
            joints[:, side_index, joint_index] = seed + result.x.reshape(seed.shape)
    return joints, counts


def wing_pair(panels, coefficients):
    meshes = [panel.mesh(shape) for panel, shape in zip(panels, coefficients, strict=True)]
    return None if any(mesh is None for mesh in meshes) else merge(meshes)


def fit_wings(points, shape, views, *, fixed=None, cyclic=True, attenuate=False):
    """Return shared and locally adjusted wing-only meshes on matched poses."""
    panels = [tuple(Panel.from_pose(joints, shape, side)
                    for joints, side in zip(phase, (-1, 1), strict=True)) for phase in points]
    if len(panels) != len(views):
        raise ValueError("every phase needs retained silhouette views")

    def as_pair(vector):
        return np.broadcast_to(vector, (len(SIDES), PARAMETERS))

    def measured(panel, coefficients, targets):
        mesh = wing_pair(panel, coefficients)
        return mesh_loss(mesh, targets) if mesh is not None else np.inf

    def shape_cost(vector):
        loss = mean(measured(panel, as_pair(vector), target)
                    for panel, target in zip(panels, views, strict=True))
        return loss + SHARED_TETHER * np.mean((vector / MOVE_LIMIT) ** 2)

    initial = np.zeros(PARAMETERS)
    if fixed is None:
        shared = descend(initial, initial - MOVE_LIMIT, initial + MOVE_LIMIT, SHARED_STEPS, shape_cost)
    else:
        shared = np.asarray(fixed, dtype=float)
        if shared.shape != initial.shape or not np.isfinite(shared).all() or np.any(abs(shared) > MOVE_LIMIT):
            raise ValueError("invalid frozen wing dimensions")

    zero = np.zeros((len(SIDES), PARAMETERS))
    offsets = np.zeros((len(panels), *zero.shape))
    shared_meshes, fitted_meshes, details = [], [], []
    for slot, (panel, target) in enumerate(zip(panels, views, strict=True)):
        scales = []
        for side in panel:
            scale = next((value for value in (PRIOR_SCALES if attenuate else (1.0,))
                          if side.mesh(value * shared) is not None), None)
            if scale is None:
                raise ValueError(f"the shared wing shape folds at slot {slot}")
            scales.append(scale)
        pose_shape = shared * np.asarray(scales)[:, None]
        indices = np.array([slot - 1, slot + 1])
        indices = indices % len(panels) if cyclic else np.clip(indices, 0, len(panels) - 1)
        neighbors = offsets[indices].mean(axis=0)

        def pose_cost(delta):
            loss = measured(panel, pose_shape + delta, target)
            return (loss + POSE_TETHER * np.mean((delta / POSE_LIMIT) ** 2)
                    + POSE_SMOOTH * np.mean(((delta - neighbors) / POSE_LIMIT) ** 2))

        delta = descend(zero, zero - POSE_LIMIT, zero + POSE_LIMIT, POSE_STEPS, pose_cost)
        offsets[slot] = delta
        base, adjusted = wing_pair(panel, pose_shape), wing_pair(panel, pose_shape + delta)
        shared_meshes.append(base)
        fitted_meshes.append(adjusted)
        details.append({"adjustment": delta.tolist(), "prior_scale": scales, "shared_loss": mesh_loss(base, target),
                        "adjusted_loss": mesh_loss(adjusted, target)})
    return shared_meshes, fitted_meshes, {"shared_shape": shared.tolist(), "poses": details}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--holdout", type=int, choices=NATIVE_DIRECTIONS, required=True)
    for name in ("manifest", "camera", "hulls", "articulation", "out"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    parser.add_argument("--freeze", type=Path)
    parser.add_argument("--wing-marks", type=Path, help="refit retained thumb and tip marks before sculpting")
    parser.add_argument("--track-marks", type=Path, help="additional gated observations from retained-frame tracking")
    parser.add_argument("--attenuate", action="store_true", help="reduce a frozen prior only where it would fold")
    parser.add_argument("--open-clip", action="store_true")
    args = parser.parse_args()
    if args.track_marks and not args.wing_marks:
        parser.error("--track-marks requires manual --wing-marks")
    if args.attenuate and not args.freeze:
        parser.error("--attenuate applies to a frozen shape")
    action = read_json(args.manifest)["action"]
    manifest_views, calibration, camera, poses, retained, _, _, _, _ = read_fold(args, action)
    sculpt_input = read_json(args.articulation / "articulation.json")
    rows = sculpt_input["poses"]
    slots = sorted(poses)
    if (sculpt_input["action"] != action or sculpt_input["fit_directions"] != list(retained)
            or Path(sculpt_input["camera"]).resolve() != args.camera.resolve()
            or Path(sculpt_input["source"]).resolve() != args.manifest.resolve()
            or [row["slot"] for row in rows] != slots):
        raise ValueError("the seated wing rig must match the source, camera and retained directions")
    fixed = None
    if args.freeze:
        old = read_json(args.freeze)
        if (old["fit_directions"] != list(retained) or old["action"] == action
                or old["base_shape"] != sculpt_input["dimensions"]["wing_shape"]
                or old["package_hash64"] != sculpt_input["package_hash64"]
                or bool(old.get("landmark_observations")) != bool(args.wing_marks)):
            raise ValueError("the frozen sculpture must come from another action with matching source and dimensions")
        fixed = old["shared_shape"]
    bodies = []
    for slot in slots:
        with np.load(args.articulation / "body" / f"pose-{slot:03}.npz") as archive:
            bodies.append((archive["vertices"], archive["faces"]))
    targets = [prepare_views(poses[slot], body) for slot, body in zip(slots, bodies, strict=True)]
    joints = np.array([row["seated_joints"] for row in rows])
    observations = None
    if args.wing_marks:
        tracks = read_json(args.track_marks) if args.track_marks else []
        joints, observations = refit_landmarks(joints, poses, manifest_views, calibration,
                                              read_json(args.wing_marks), not args.open_clip, tracks=tracks)
    shared, adaptive, report = fit_wings(joints, sculpt_input["dimensions"]["wing_shape"], targets,
                                        fixed=fixed, cyclic=not args.open_clip, attenuate=args.attenuate)
    for kind, sequence in (("shared", shared), ("adaptive", adaptive)):
        (args.out / kind).mkdir(parents=True, exist_ok=False)
        for slot, body, wings in zip(slots, bodies, sequence, strict=True):
            mesh = merge((body, wings))
            if not np.array_equal(ground_sections(body), ground_sections(mesh)):
                raise ValueError(f"{kind} mesh changes the ground silhouette at slot {slot}")
            write_mesh(args.out / kind / f"pose-{slot:03}", *mesh, poses[slot], retained, camera)
    write_json(args.out / "sculpt.json", {
        **report, "action": action, "fit_directions": retained, "package_hash64": sculpt_input["package_hash64"],
        "base_shape": sculpt_input["dimensions"]["wing_shape"], "open_clip": args.open_clip,
        "frozen_from": str(args.freeze.resolve()) if args.freeze else None, "joints": joints.tolist(),
        "landmark_observations": observations, "tracks": str(args.track_marks.resolve()) if args.track_marks else None,
    })


if __name__ == "__main__":
    main()
