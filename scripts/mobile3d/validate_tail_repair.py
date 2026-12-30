#!/usr/bin/env python3
"""Known-geometry check for repairing a locally disconnected tapered tail."""

import argparse
from dataclasses import dataclass
from pathlib import Path
import subprocess
import sys

import numpy as np
from PIL import Image
from scipy import ndimage

from compare_native_folds import (
    BACKGROUND, EXCESS, HELPER, MISSING, REFERENCE, mask_metrics, mean_scores, write_json,
)
from preview import Canvas, rasterize
from reconstruct import DEFAULT_MARGIN_PX, Silhouette, camera, carve, grid, mesh_diagnostics, surface_nets
from validate_leg_fit import reference_surface


POSE_COUNT = 6
UNSUPPORTED_SLOT = POSE_COUNT - 1
GRID_BOX = np.array([[-48., -30., -12.], [48., 94., 64.]])
FIT_RESOLUTION = 67
TRUTH_RESOLUTION = 129
TRUTH_GRID_OFFSET = np.array([0.19, 0.37, 0.27])
TORSO_CENTRE = np.array([0., 0., 31.])
TORSO_RADII = np.array([17., 19., 19.])
TAIL_INTERVALS = 24
TAIL_ROOT = np.array([0., 12., 28.])
TAIL_LENGTH_Y = 66.
TAIL_ROOT_RADIUS = 6.7
TAIL_END_RADIUS = 2.85
TAIL_SWEEP_X = 17.
TAIL_SWEEP_Z = 9.
TAIL_BEND_X = 7.
TAIL_BEND_Z = 4.
GAP_Y = 28.
GAP_HALF_WIDTH = 5.
DECOY_AT = 6
DECOY_OFFSET = np.array([10.5, 0., 1.5])
DECOY_RADIUS = 2.8
TORSO_BLEND = 1.8
PITCH = 28.
STRETCH = 1.3
FIT_ANGLES = (0., 90., 135., 180.)
DROPOUT_ANGLE = 90.
HOLDOUT = (45., PITCH)
NOVEL = ((22.5, 12.), (112.5, 52.), (220., 15.), (305., 64.))
REVIEW = ((1, *HOLDOUT), (1, *NOVEL[0]), (3, *NOVEL[2]), (UNSUPPORTED_SLOT, *NOVEL[1]))
PAD_PX = 4
SIX_NEIGHBOURS = ndimage.generate_binary_structure(3, 1)


@dataclass
class Pose:
    truth: np.ndarray
    trimmed: np.ndarray
    evidence: np.ndarray
    oracle_support: np.ndarray
    mesh: tuple[np.ndarray, np.ndarray]
    body_mesh: tuple[np.ndarray, np.ndarray]
    retained: dict[int, Silhouette]
    tip: np.ndarray
    middle: np.ndarray
    root: np.ndarray
    decoy: np.ndarray
    supported: bool


@dataclass
class Fixture:
    axes: tuple[np.ndarray, ...]
    origin: np.ndarray
    step: float
    poses: list[Pose]


def tail_path(phase):
    t = np.linspace(0.0, 1.0, TAIL_INTERVALS + 1)
    x = TAIL_SWEEP_X * np.sin(phase + 0.2) * t ** 1.35 + TAIL_BEND_X * np.sin(2 * np.pi * t) * t
    y = TAIL_LENGTH_Y * t
    z = TAIL_SWEEP_Z * np.cos(phase - 0.25) * t ** 1.2 + TAIL_BEND_Z * np.sin(np.pi * t)
    return TAIL_ROOT + np.column_stack((x, y, z))


def swept_tail(points, path):
    radii = np.linspace(TAIL_ROOT_RADIUS, TAIL_END_RADIUS, len(path))
    field = np.full(points.shape[:-1], np.inf)
    for start, end, r_start, r_end in zip(path[:-1], path[1:], radii[:-1], radii[1:], strict=True):
        direction = end - start
        t = np.clip(np.einsum("...i,i->...", points - start, direction) / np.dot(direction, direction), 0.0, 1.0)
        centre = start + t[..., None] * direction
        radius = r_start + t * (r_end - r_start)
        np.minimum(field, np.linalg.norm(points - centre, axis=-1) - radius, out=field)
    return field


def surfaces(axes, path, decoy):
    points = np.stack(np.meshgrid(*axes, indexing="ij"), axis=-1)
    torso = (np.linalg.norm((points - TORSO_CENTRE) / TORSO_RADII, axis=-1) - 1.0) * TORSO_RADII.min()
    tail = swept_tail(points, path)
    mix = np.maximum(0.0, TORSO_BLEND - abs(torso - tail))
    true = np.minimum(torso, tail) - mix * mix / (4.0 * TORSO_BLEND)
    gap = GAP_HALF_WIDTH - abs(points[..., 1] - GAP_Y)
    cut = np.maximum(true, gap)
    residual = np.linalg.norm(points - decoy, axis=-1) - DECOY_RADIUS
    return torso.astype(np.float32), true.astype(np.float32), np.minimum(cut, residual).astype(np.float32)


def retained_views(mesh, supported):
    result = {}
    for azimuth in FIT_ANGLES:
        projection, forward = camera(azimuth, PITCH, STRETCH)
        screen = mesh[0] @ projection.T
        canvas = Canvas.enclosing([screen], PAD_PX)
        mask = rasterize(screen, mesh[1], canvas)
        if not supported and azimuth == DROPOUT_ANGLE:
            # At 90 degrees the horizontal screen axis is world Y. Lose this
            # strip in one retained raster to make the source bridge unrecoverable.
            columns = np.arange(canvas.size[0]) + canvas.origin[0] + 0.5
            mask[:, abs(columns - GAP_Y) <= GAP_HALF_WIDTH] = False
        result[int(azimuth)] = Silhouette(mask, -canvas.origin, projection, forward)
    return result


def build_fixture():
    axes, origin, step = grid(GRID_BOX, FIT_RESOLUTION)
    fine_axes, fine_origin, fine_step = grid(GRID_BOX, TRUTH_RESOLUTION)
    fine_axes = tuple(axis + shift for axis, shift in zip(fine_axes, TRUTH_GRID_OFFSET, strict=True))
    fine_origin += TRUTH_GRID_OFFSET
    poses = []
    for slot, phase in enumerate(np.linspace(0.0, 2 * np.pi, POSE_COUNT, endpoint=False)):
        path = tail_path(phase)
        root, middle, tip = path[[0, TAIL_INTERVALS // 2, -1]]
        decoy = path[DECOY_AT] + DECOY_OFFSET
        torso, truth, _ = surfaces(fine_axes, path, decoy)
        mesh = reference_surface(truth, fine_origin, fine_step)
        body_mesh = reference_surface(torso, fine_origin, fine_step)
        supported = slot != UNSUPPORTED_SLOT
        retained = retained_views(mesh, supported)
        _, truth, trimmed = surfaces(axes, path, decoy)
        evidence = carve(axes, step, retained.values(), DEFAULT_MARGIN_PX)
        poses.append(Pose(truth, trimmed, evidence, truth, mesh, body_mesh, retained, tip, middle, root, decoy,
                          supported))
    return Fixture(axes, origin, step, poses)


def axis_index(fixture, point):
    return tuple(np.rint((point - fixture.origin) / fixture.step).astype(int))


def connectivity(fixture, pose, candidate):
    labels, _ = ndimage.label(candidate < 0, structure=SIX_NEIGHBOURS)
    root, tip, decoy = [int(labels[axis_index(fixture, point)]) for point in (pose.root, pose.tip, pose.decoy)]
    return {"tail_connected": root > 0 and root == tip, "decoy_connected": root > 0 and root == decoy,
            "tip_present": tip > 0, "decoy_present": decoy > 0}


def compare_masks(meshes, azimuth, elevation):
    projection, _ = camera(azimuth, elevation, STRETCH)
    screen = [mesh[0] @ projection.T for mesh in meshes]
    canvas = Canvas.enclosing(screen, PAD_PX)
    return [rasterize(pixel, mesh[1], canvas) for pixel, mesh in zip(screen, meshes, strict=True)]


def candidate_mesh(fixture, field):
    if any((np.take(field, (0, -1), axis=axis) < 0).any() for axis in range(3)):
        raise ValueError("the candidate reaches the fixture grid boundary")
    return surface_nets(field, fixture.origin, fixture.step)


def evaluate(fixture, candidate_fields):
    exposure = {"retained_angles": [(a, PITCH) for a in FIT_ANGLES], "holdout": [HOLDOUT], "novel": NOVEL}
    phase_rows = []
    gap = (abs(fixture.axes[1] - GAP_Y) <= GAP_HALF_WIDTH)[None, :, None]
    for slot, (pose, field) in enumerate(zip(fixture.poses, candidate_fields, strict=True)):
        mesh = candidate_mesh(fixture, field)
        poses = {}
        for group, angles in exposure.items():
            angles_report = []
            for azimuth, elevation in angles:
                expected, actual, body = compare_masks((pose.mesh, mesh, pose.body_mesh), azimuth, elevation)
                angles_report.append({"azimuth": azimuth, "elevation": elevation, "whole": mask_metrics(expected, actual),
                                      "outside_body": mask_metrics(expected & ~body, actual & ~body)})
            poses[group] = angles_report
        target, actual = pose.truth < 0, field < 0
        old = pose.trimmed < 0
        restored = actual & ~old
        phase_rows.append({"slot": slot, "supported": pose.supported, **connectivity(fixture, pose, field),
                           "volume": mask_metrics(target, actual), "gap_volume": mask_metrics(target & gap, actual & gap),
                           "added_voxels": int(restored.sum()), "removed_voxels": int((old & ~actual).sum()),
                           "additions_outside_truth": int((restored & ~target).sum()),
                           "additions_outside_retained_hull": int((restored & (pose.evidence >= 0)).sum()),
                           "views": poses})
    supported = [row for row in phase_rows if row["supported"]]
    return {"supported_count": len(supported), "supported_connections": sum(row["tail_connected"] for row in supported),
            "decoy_connections": sum(row["decoy_connected"] for row in phase_rows),
            "supported_gap_volume": mean_scores([row["gap_volume"] for row in supported]),
            "supported_projections": {
                group: {region: mean_scores([entry[region] for row in supported for entry in row["views"][group]])
                        for region in ("whole", "outside_body")} for group in exposure
            }, "poses": phase_rows}


def comparison(fixture, fields, out):
    rows = {name: [] for name in fields}
    columns = []
    for index, (slot, azimuth, elevation) in enumerate(REVIEW):
        pose = fixture.poses[slot]
        observation = "supported" if pose.supported else "source gap"
        columns.append(f"Pose {slot} / {azimuth:g}°, {elevation:g}° / {observation}")
        meshes = [pose.mesh, *(candidate_mesh(fixture, sequence[slot]) for sequence in fields.values())]
        expected, *candidates = compare_masks(meshes, azimuth, elevation)
        for row, (name, mask) in enumerate(zip(rows, candidates, strict=True)):
            pixels = np.full((*expected.shape, 3), BACKGROUND, dtype=np.uint8)
            pixels[expected & mask] = REFERENCE
            pixels[expected & ~mask] = MISSING
            pixels[mask & ~expected] = EXCESS
            filename = f"panel_{row}_{index}.png"
            rows[name].append(filename)
            Image.fromarray(pixels).save(out / filename)
    spec = out / "comparison.json"
    write_json(spec, {"caption": "Original tail continuity fixture | White match, blue missing, orange excess",
                      "columns": columns, "rows": [{"label": name, "images": files} for name, files in rows.items()]})
    subprocess.run([sys.executable, "-B", str(HELPER), str(spec), "--png", str(out / "comparison.png")],
                   check=True)


def validate_fixture(fixture):
    for pose in fixture.poses:
        mesh_info = mesh_diagnostics(*pose.mesh)
        if mesh_info["boundary_edges"] or mesh_info["non_manifold_edges"] or mesh_info["degenerate_triangles"]:
            raise ValueError(f"the reference mesh must be closed and nondegenerate: {mesh_info}")
        truth = connectivity(fixture, pose, pose.truth)
        cut = connectivity(fixture, pose, pose.trimmed)
        hull = connectivity(fixture, pose, pose.evidence)
        if not truth["tail_connected"] or cut["tail_connected"] or cut["decoy_connected"]:
            raise ValueError(f"the synthetic cut or decoy did not separate the intended parts: {cut}")
        if not cut["tip_present"] or not cut["decoy_present"]:
            raise ValueError(f"the trimmed field omitted a probe: {cut}")
        if hull["tail_connected"] != pose.supported:
            raise ValueError(f"the retained evidence did not match the specified support case: {hull}")


def run(args):
    fixture = build_fixture()
    validate_fixture(fixture)
    fields = {"Cut and detached decoy": [pose.trimmed for pose in fixture.poses],
              "Retained visual hull": [pose.evidence for pose in fixture.poses]}
    reports = {}
    if args.repair:
        from tail_repair import patch_tail

        for label, support, wide in (("Hull-supported repair", "evidence", False),
                                      ("Wide hull-supported repair", "evidence", True),
                                      ("Exact-support repair", "oracle_support", False)):
            candidates, report = [], []
            for pose in fixture.poses:
                old = pose.trimmed.copy()
                evidence = getattr(pose, support)
                field, decision = patch_tail(pose.trimmed, evidence, fixture.axes, pose.tip, pose.middle, pose.root,
                                             wide=wide)
                if not np.array_equal(old, pose.trimmed):
                    raise ValueError("the repair mutated the input")
                if np.any((old < 0) & (field >= 0)) or np.any((old >= 0) & (field < 0) & (evidence >= 0)):
                    raise ValueError("the repair changed an occupied sample or added outside its evidence")
                candidates.append(field)
                report.append(decision)
            fields[label], reports[label] = candidates, report
    args.out.mkdir(parents=True, exist_ok=False)
    write_json(args.out / "metrics.json", {label: evaluate(fixture, candidate) for label, candidate in fields.items()})
    write_json(args.out / "repair.json", reports)
    comparison(fixture, fields, args.out)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--repair", action="store_true", help="compare the parent tail repair on the same fixture")
    run(parser.parse_args())
