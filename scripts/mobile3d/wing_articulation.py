#!/usr/bin/env python3
"""Compare seated wing roots and bounded trailing-edge motion on a daemon transfer clip."""

import argparse
from pathlib import Path

import numpy as np

from arm_proxy import arm_mesh
from compare_native_folds import write_json
from fit_horse import field_values
from hand_proxy import palms, read_json
from reconstruct import NATIVE_DIRECTIONS, surface_nets, write_mesh
from torso_proxy import torso_field, trunk_samples
from wing_proxy import (
    HELD_OUT, MIN_NORMAL_LENGTH, PANEL, THICKNESS, core_field, descend, membrane_shell,
    merge, mesh_loss, prepare_views, read_fold, transfer_poses, wing, wing_panel,
)


ROOT_LIMIT = 8.0
ROOT_STEPS = (4.0, 2.0, 1.0)
ROOT_SEATING_STEPS = 0.5
EDGE_LIMIT = 12.0
EDGE_STEPS = (6.0, 3.0, 1.5)
EDGE_TETHER = 0.012
EDGE_SMOOTH = 0.006
INNER_BLEND = 0.35
OUTER_TRAILING = 5
INNER_TRAILING = 6
SLEEVE_TRAILING = 7
MIN_FACE_RATIO = 0.15


def seat_roots(roots, field, origin, step):
    interior = np.argwhere(field < -ROOT_SEATING_STEPS * step)
    if not len(interior):
        raise ValueError("the narrow torso contains no interior samples for wing roots")
    samples = origin + interior * step
    seeded = roots.copy()
    for side, root in enumerate(roots):
        if field_values(field, root[None], origin, step)[0] < -ROOT_SEATING_STEPS * step:
            continue
        seeded[side] = samples[np.argmin(np.sum((samples - root) ** 2, axis=1))]
    return seeded


def pose_roots(points, shape, views, field, origin, step):
    original = points[:, 0]
    start = seat_roots(original, field, origin, step)
    candidate = points.copy()

    def cost(roots):
        if (field_values(field, roots, origin, step) >= 0).any():
            return np.inf
        candidate[:, 0] = roots
        return mesh_loss(merge(wing(side, shape, THICKNESS) for side in candidate), views)

    roots = descend(start, start - ROOT_LIMIT, start + ROOT_LIMIT, ROOT_STEPS, cost)
    candidate[:, 0] = roots
    return candidate


def face_normals(panel):
    faces = panel[PANEL]
    return np.cross(faces[:, 1] - faces[:, 0], faces[:, 2] - faces[:, 0])


def edge_basis(points, normal):
    span = points[2] - points[1]
    normal = normal / np.linalg.norm(normal)
    chord = np.cross(normal, span / np.linalg.norm(span))
    return np.stack((chord, normal))


def bend_membrane(panel, basis, offsets):
    inner, outer = offsets @ basis
    adjusted = panel.copy()
    adjusted[OUTER_TRAILING] += outer
    adjusted[INNER_TRAILING] += inner
    adjusted[SLEEVE_TRAILING] += INNER_BLEND * inner
    return adjusted


def fit_membrane(points, shape, views, previous):
    panels, normals = zip(*(wing_panel(side, shape) for side in points), strict=True)
    if min(np.linalg.norm(normal) for normal in normals) <= MIN_NORMAL_LENGTH:
        raise ValueError("degenerate span or trailing edge")
    bases = [edge_basis(side, normal) for side, normal in zip(points, normals, strict=True)]
    reference = np.array([face_normals(panel) for panel in panels])
    min_area = MIN_FACE_RATIO * np.sum(reference ** 2, axis=-1)

    def geometry(offsets):
        bent = [bend_membrane(panel, basis, offset)
                for panel, basis, offset in zip(panels, bases, offsets, strict=True)]
        orientation = np.sum(np.array([face_normals(panel) for panel in bent]) * reference, axis=-1)
        if np.any(orientation < min_area):
            return None
        return merge(membrane_shell(panel, normal, THICKNESS) for panel, normal in zip(bent, normals, strict=True))

    def cost(offsets):
        mesh = geometry(offsets)
        if mesh is None:
            return np.inf
        tether = np.mean((offsets / EDGE_LIMIT) ** 2)
        smooth = np.mean(((offsets - previous) / EDGE_LIMIT) ** 2)
        return mesh_loss(mesh, views) + EDGE_TETHER * tether + EDGE_SMOOTH * smooth

    offsets = descend(np.zeros_like(previous), np.full_like(previous, -EDGE_LIMIT),
                      np.full_like(previous, EDGE_LIMIT), EDGE_STEPS, cost)
    return geometry(offsets), offsets


def ground_sections(mesh):
    vertices, faces = mesh
    triangles = vertices[faces]
    height = triangles[..., 2]
    return triangles[(height.min(axis=1) <= 0) & (height.max(axis=1) >= 0)]


def run(args):
    manifest = read_json(args.manifest)
    action = manifest["action"]
    views, calibration, camera, poses, retained, axes, origin, step, margin = read_fold(args, action)
    hands = read_json(args.hands / "hand-fit.json")
    slots = sorted(poses)
    if (hands["action"] != action or hands["holdout"] != args.holdout
            or hands["fit_directions"] != list(retained) or hands["package_hash64"] != manifest["package_hash64"]
            or Path(hands["camera"]).resolve() != args.camera.resolve()
            or [row["slot"] for row in hands["poses"]] != slots):
        raise ValueError("the palm control must match the retained run poses and camera")

    dimensions = hands["dimensions"]
    shape = dimensions["wing_shape"]
    fields, trunks = [], []
    for slot in slots:
        field = core_field(poses[slot], axes, step, margin)
        _, centre = trunk_samples(field, axes)
        field = torso_field(field, axes, centre, dimensions["torso_shape"])
        fields.append(field)
        trunks.append(surface_nets(field, origin, step))
    baseline = transfer_poses(poses, trunks, views, calibration, read_json(args.wing_marks), args.hulls,
                              retained, shape, not hands["open_clip"])

    for model in ("body", "root", "membrane"):
        (args.out / model).mkdir(parents=True, exist_ok=False)
    details = []
    previous = np.zeros((2, 2, 2))
    for slot, trunk, field, joints, row in zip(slots, trunks, fields, baseline, hands["poses"], strict=True):
        arms = np.asarray(row["refitted"])
        arm_segments = arm_mesh(arms, dimensions["arm_radius"])
        palms_mesh = palms(arms, *dimensions["palm"])
        old_wing = [wing(side, shape, THICKNESS) for side in joints]
        old = merge((trunk, *old_wing, arm_segments, palms_mesh))
        stem = f"pose-{slot:03}"
        with np.load(args.hands / "palm" / (stem + ".npz")) as archived:
            if not (np.array_equal(old[0], archived["vertices"]) and np.array_equal(old[1], archived["faces"])):
                raise ValueError(f"{stem}: the archived palm control did not replay exactly")
        body = merge((trunk, arm_segments, palms_mesh))
        targets = prepare_views(poses[slot], body)
        rooted = pose_roots(joints, shape, targets, field, origin, step)
        rooted_mesh = merge(wing(side, shape, THICKNESS) for side in rooted)
        membrane, offsets = fit_membrane(rooted, shape, targets, previous)
        previous = offsets
        seated_levels = field_values(field, rooted[:, 0], origin, step)
        if np.any(seated_levels >= 0):
            raise ValueError(f"{stem}: a root lies outside the retained torso")
        contact = ground_sections(old)
        for model, result in (("body", body), ("root", merge((body, rooted_mesh))),
                              ("membrane", merge((body, membrane)))):
            if not np.array_equal(contact, ground_sections(result)):
                raise ValueError(f"{stem}: {model} modifies triangles at the ground")
            write_mesh(args.out / model / stem, *result, poses[slot], retained, camera)

        details.append({
            "slot": slot, "baseline_joints": joints.tolist(), "seated_joints": rooted.tolist(),
            "old_root_field": field_values(field, joints[:, 0], origin, step).tolist(),
            "new_root_field": seated_levels.tolist(), "edge_offsets": offsets.tolist(),
            "retained_loss": {name: mesh_loss(model, targets)
                              for name, model in (("palm", merge(old_wing)), ("root", rooted_mesh), ("membrane", membrane))},
        })
    write_json(args.out / "articulation.json", {
        "source": str(args.manifest.resolve()), "camera": str(args.camera.resolve()), "fit_directions": retained,
        "package_hash64": manifest["package_hash64"], "withheld_direction": args.holdout,
        "action": action, "dimensions": dimensions, "poses": details,
    })


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--holdout", type=int, choices=NATIVE_DIRECTIONS, default=HELD_OUT)
    for name in ("manifest", "camera", "hulls", "hands", "wing-marks", "out"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    run(parser.parse_args())


if __name__ == "__main__":
    main()
