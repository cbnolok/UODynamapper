#!/usr/bin/env python3
"""Known 3D surfaces, joint positions and foot contacts for an original biped."""

import argparse
from itertools import product
from dataclasses import dataclass
from pathlib import Path
import subprocess
import sys

import numpy as np
from PIL import Image

from compare_native_folds import (
    BACKGROUND, EXCESS, HELPER, MISSING, REFERENCE, mask_metrics, mean_scores, write_json,
)
from preview import Canvas, above_ground, rasterize
from reconstruct import (
    DEFAULT_MARGIN_PX, DEGREES_PER_DIRECTION, NATIVE_DIRECTIONS, Silhouette,
    camera, carve, grid, mesh_diagnostics, surface_nets,
)
from validate_wing_sculpt import surface_errors
from wing_proxy import merge


PHASES = 8
ORIGIN_OFFSET = np.array([59.0, 110.0])
RASTER_SIZE = (118, 158)
GRID_BOX = np.array([[-36.0, -48.0, -12.0], [36.0, 48.0, 94.0]])
TRUTH_RESOLUTION = 111
TRUTH_GRID_OFFSET = np.array([0.23, 0.37, 0.31])
CANDIDATE_RESOLUTION = 58
PITCH = 27.0
STRETCH = 1.24
HOLDOUT = 4
RETAINED = tuple(d for d in NATIVE_DIRECTIONS if d != HOLDOUT)
NOVEL = ((22.5, 12.0), (112.5, 52.0), (220.0, 15.0), (305.0, 64.0))
REVIEW = ((1, 45.0, PITCH), (2, *NOVEL[0]), (5, *NOVEL[2]), (7, *NOVEL[3]))
SIDES = (-1, 1)
BONES = (19.8, 19.0)
HIP_SEPARATION = 8.6
HIP_HEIGHT = 39.5
ANKLE_HEIGHT = 6.4
STRIDE_SWING = 12.0
FOOT_CLEARANCE = 8.2
FOOT_HALF_WIDTH = 5.85
FOOT_HALF_LENGTH = 10.1
FOOT_HALF_HEIGHT = 3.35
FOOT_SHIFT = 3.15
FOOT_PROFILE_POWER = 4.0
LOWER_CEILING = 33.0
SOLE_BAND_PX = 0.9
MAX_TRUTH_SOLE_RESIDUAL = 0.6
SCORE_PADDING = 4
POSITION_EPS = 1.0e-8
PROXY_RADII = np.array([7.4, 5.2, 3.2, 5.85, 3.35])


Mesh = tuple[np.ndarray, np.ndarray]


@dataclass
class Fixture:
    joints: np.ndarray
    truth: list[Mesh]
    true_legs: list[Mesh]
    retained: list[dict[int, Silhouette]]
    axes: tuple[np.ndarray, ...]
    origin: np.ndarray
    step: float
    body_fields: list[np.ndarray]
    hull_fields: list[np.ndarray]
    body_meshes: list[Mesh]
    contacts: np.ndarray
    sole_z: np.ndarray
    mesh_sole_z: np.ndarray
    overlap: list[dict]


def smooth_min(a, b, amount):
    blend = np.maximum(0.0, amount - np.abs(a - b))
    return np.minimum(a, b) - blend * blend / (4.0 * amount)


def body_field(points, phase):
    sway = np.array([1.2 * np.sin(phase), 0.8 * np.cos(phase), 1.1 * np.sin(phase * 2)])
    ellipsoids = (
        ((0.0, 0.7, 42.0), (14.2, 10.6, 9.5)),
        ((0.0, -1.0, 54.0), (15.0, 8.5, 14.0)),
        ((0.0, -4.1, 66.0), (9.1, 7.2, 9.7)),
        ((0.0, -6.5, 76.0), (8.2, 7.0, 8.6)),
    )
    field = np.full(points.shape[:-1], np.inf)
    for centre, radii in ellipsoids:
        q = (points - (sway + centre)) / radii
        level = (np.linalg.norm(q, axis=-1) - 1.0) * min(radii)
        field = smooth_min(field, level, 2.8)
    return field


def leg_pose(phase, side):
    gait = phase if side < 0 else phase + np.pi
    swing = np.sin(gait)
    lift = FOOT_CLEARANCE * max(0.0, swing)
    planted = swing <= POSITION_EPS
    yaw = side * (0.17 + 0.13 * np.sin(gait - 0.3))
    forward = np.array([np.sin(yaw), -np.cos(yaw), 0.0])
    lateral = np.array([np.cos(yaw), np.sin(yaw), 0.0])
    hip = np.array([side * HIP_SEPARATION + 1.2 * np.sin(phase), 0.8 * np.cos(phase),
                    HIP_HEIGHT + 1.1 * np.sin(phase * 2)])
    ankle = np.array([side * (HIP_SEPARATION + 0.6 * np.sin(gait)), STRIDE_SWING * np.cos(gait),
                      ANKLE_HEIGHT + lift])
    displacement = ankle - hip
    distance = np.linalg.norm(displacement)
    if not abs(BONES[0] - BONES[1]) < distance < sum(BONES):
        raise ValueError(f"fixture ankle out of reach at phase {phase} side {side}")
    line = displacement / distance
    bend = forward + np.array([side * 0.16, 0.0, 0.0])
    bend -= (bend @ line) * line
    bend /= np.linalg.norm(bend)
    along = (BONES[0] ** 2 - BONES[1] ** 2 + distance ** 2) / (2 * distance)
    knee = hip + along * line + np.sqrt(BONES[0] ** 2 - along ** 2) * bend
    centre = ankle + FOOT_SHIFT * forward + np.array([0.0, 0.0, FOOT_HALF_HEIGHT - ANKLE_HEIGHT])
    toe = centre + FOOT_HALF_LENGTH * forward
    return np.stack((hip, knee, ankle, toe)), centre, forward, lateral, planted, lift


def bent_bone(points, start, end, lateral, profile, bow):
    """Elliptical loft with rounded ends and a varying sagittal radius."""
    line = end - start
    length = np.linalg.norm(line)
    direction = line / length
    across = lateral - (lateral @ direction) * direction
    across /= np.linalg.norm(across)
    sagittal = np.cross(direction, across)
    q = points - start
    along = q @ direction
    t = np.clip(along / length, 0.0, 1.0)
    belly = 4.0 * t * (1.0 - t)
    width, depth = (np.interp(t, [0.0, 0.42, 1.0], radii) for radii in profile)
    w = (q @ across) / width
    d = (q @ sagittal - bow * belly) / depth
    end_offset = (along - t * length) / np.minimum(width, depth)
    return (np.sqrt(w * w + d * d + end_offset * end_offset) - 1.0) * np.minimum(width, depth)


def leg_field(points, pose):
    joints, centre, forward, lateral, _, _ = pose
    hip, knee, ankle, _ = joints
    thigh_profile = ((6.9, 8.0, 5.5), (7.4, 8.9, 5.2))
    calf_profile = ((5.2, 5.9, 3.25), (5.0, 6.7, 3.8))
    thigh = bent_bone(points, hip, knee, lateral, thigh_profile, 1.3)
    calf = bent_bone(points, knee, ankle, lateral, calf_profile, -1.65)
    q = points - centre
    along = (q @ forward) / FOOT_HALF_LENGTH
    # The outer foot widens toward the metatarsal area and narrows at its heel.
    width = FOOT_HALF_WIDTH * (1.0 + 0.18 * np.clip(along, -1.0, 1.0))
    across = ((q @ lateral) - 0.65 * np.clip(along, -1.0, 1.0) ** 2) / width
    z = q[..., 2] / FOOT_HALF_HEIGHT
    level = np.abs(along) ** FOOT_PROFILE_POWER + np.abs(across) ** FOOT_PROFILE_POWER + np.abs(z) ** FOOT_PROFILE_POWER
    foot = (level ** (1.0 / FOOT_PROFILE_POWER) - 1.0) * FOOT_HALF_HEIGHT
    return smooth_min(smooth_min(thigh, calf, 2.9), foot, 2.0)


def mesh_field(field, origin, step):
    if any((np.take(field, (0, -1), axis=axis) < 0).any() for axis in range(3)):
        raise ValueError("occupied samples touch the fixture field boundary")
    return surface_nets(field, origin, step)


# Six tetrahedra with a common cube diagonal. This disambiguates cells
# where the sampled body and leg surfaces nearly touch.
CUBE_CORNERS = np.array(list(product((0, 1), repeat=3)))
TETRAHEDRA = ((0, 4, 6, 7), (0, 6, 2, 7), (0, 2, 3, 7),
              (0, 3, 1, 7), (0, 1, 5, 7), (0, 5, 4, 7))


def reference_surface(field, origin, step):
    shape = np.array(field.shape) - 1
    slices = [tuple(slice(start, start + size) for start, size in zip(corner, shape, strict=True))
              for corner in CUBE_CORNERS]
    samples = np.stack([field[region] for region in slices], axis=-1)
    active = np.argwhere((samples.min(axis=-1) < 0) & (samples.max(axis=-1) >= 0))
    cubes = active[:, None] + CUBE_CORNERS
    corners_px = field[tuple(np.moveaxis(cubes, -1, 0))]
    keys, vertices, faces, offset = [], [], [], 0
    for tet in TETRAHEDRA:
        tetra = cubes[:, tet]
        values = corners_px[:, tet]
        case = (values < 0) @ np.array([1, 2, 4, 8])
        for signed in range(1, 15):
            active = case == signed
            if not active.any():
                continue
            inside = np.array([i for i in range(4) if (signed >> i) & 1])
            outside = np.array([i for i in range(4) if not (signed >> i) & 1])
            if len(inside) == 2:
                start, end = inside[[0, 0, 1, 1]], outside[[0, 1, 1, 0]]
                triangles = np.array([[0, 1, 2], [0, 2, 3]])
            else:
                start = np.repeat(inside, len(outside))
                end = np.tile(outside, len(inside))
                triangles = np.array([[0, 1, 2]])
            grid, scalar = tetra[active], values[active]
            a, b = grid[:, start], grid[:, end]
            t = scalar[:, start] / (scalar[:, start] - scalar[:, end])
            point = a + t[..., None] * (b - a)
            outward = grid[:, outside].mean(axis=1) - grid[:, inside].mean(axis=1)
            area = np.cross(point[:, 1] - point[:, 0], point[:, 2] - point[:, 0])
            indices = np.broadcast_to(triangles, (len(grid), len(triangles), 3)).copy()
            reverse = np.sum(outward * area, axis=1) < 0
            indices[reverse] = indices[reverse, :, ::-1]
            indices += (offset + np.arange(len(grid)) * len(start))[:, None, None]
            edge = np.column_stack((np.ravel_multi_index(a.reshape(-1, 3).T, field.shape),
                                    np.ravel_multi_index(b.reshape(-1, 3).T, field.shape)))
            keys.append(np.sort(edge, axis=1))
            vertices.append(point.reshape(-1, 3))
            faces.append(indices.reshape(-1, 3))
            offset += point.shape[0] * point.shape[1]
    _, first, remapped = np.unique(np.vstack(keys), axis=0, return_index=True, return_inverse=True)
    return (origin + step * np.vstack(vertices)[first]).astype(np.float32), remapped[np.vstack(faces)]


def posed_view(mesh, azimuth, elevation):
    projection, forward = camera(azimuth, elevation, STRETCH)
    vertices, faces = mesh
    screen = vertices @ projection.T + ORIGIN_OFFSET
    if np.any(screen.min(axis=0) < 1.0) or np.any(screen.max(axis=0) > np.array(RASTER_SIZE) - 1.0):
        raise ValueError("fixture camera cuts the source silhouette")
    return rasterize(screen, faces, Canvas(np.zeros(2), RASTER_SIZE)), projection, forward


def compile_views(body, left, right, mesh):
    retained, overlap = {}, []
    for direction in RETAINED:
        azimuth = DEGREES_PER_DIRECTION * (direction - NATIVE_DIRECTIONS[0])
        b, projection, forward = posed_view(body, azimuth, PITCH)
        l, _, _ = posed_view(left, azimuth, PITCH)
        r, _, _ = posed_view(right, azimuth, PITCH)
        mask, _, _ = posed_view(mesh, azimuth, PITCH)
        retained[direction] = Silhouette(mask, ORIGIN_OFFSET.copy(), projection, forward)
        overlap.append({"direction": direction, "leg_overlap_px": int((l & r).sum()),
                        "body_and_leg_overlap_px": int((b & (l | r)).sum())})
    return retained, overlap


def build_fixture():
    fine_axes, fine_origin, fine_step = grid(GRID_BOX, TRUTH_RESOLUTION)
    # Offset from exact axis-aligned sole crossings in the original fixture.
    fine_axes = tuple(axis + shift for axis, shift in zip(fine_axes, TRUTH_GRID_OFFSET, strict=True))
    fine_origin += TRUTH_GRID_OFFSET
    axes, origin, step = grid(GRID_BOX, CANDIDATE_RESOLUTION)
    if not (np.isclose(fine_step, 1.0) and np.isclose(step, 2.0)):
        raise ValueError(f"unexpected grid spacing {fine_step} / {step}")
    fine_points = np.stack(np.meshgrid(*fine_axes, indexing="ij"), axis=-1)
    points = np.stack(np.meshgrid(*axes, indexing="ij"), axis=-1)
    joints, truth, truth_legs, retained, body_fields, hull_fields, bodies = [], [], [], [], [], [], []
    contacts, sole, mesh_sole, overlap = [], [], [], []
    for phase in np.linspace(0.0, 2 * np.pi, PHASES, endpoint=False):
        poses = tuple(leg_pose(phase, side) for side in SIDES)
        fine_body = body_field(fine_points, phase)
        fine_legs = [leg_field(fine_points, pose) for pose in poses]
        body_mesh = reference_surface(fine_body, fine_origin, fine_step)
        legs = [reference_surface(field, fine_origin, fine_step) for field in fine_legs]
        mesh = reference_surface(smooth_min(fine_body, np.minimum(*fine_legs), 3.1), fine_origin, fine_step)
        views, overlaps = compile_views(body_mesh, *legs, mesh)
        joints.append(np.stack([pose[0] for pose in poses]))
        truth.append(mesh)
        truth_legs.append(merge(legs))
        retained.append(views)
        body_fields.append(body_field(points, phase))
        hull_fields.append(carve(axes, step, views.values(), DEFAULT_MARGIN_PX))
        bodies.append(body_mesh)
        contacts.append([pose[-2] for pose in poses])
        sole.append([pose[-1] for pose in poses])
        mesh_sole.append([float(part[0][:, 2].min()) for part in legs])
        overlap.append(overlaps)
    return Fixture(np.stack(joints), truth, truth_legs, retained, axes, origin, step,
                   body_fields, hull_fields, bodies, np.array(contacts), np.array(sole), np.array(mesh_sole), overlap)


def body_cut(mesh, height):
    vertices, faces = mesh
    transformed = vertices.copy()
    transformed[:, 2] = height - transformed[:, 2]
    clipped, faces = above_ground(transformed, faces)
    clipped[:, 2] = height - clipped[:, 2]
    if not len(faces):
        return clipped[:0], faces
    used, remapped = np.unique(faces, return_inverse=True)
    return clipped[used], remapped.reshape(faces.shape)


def target_masks(meshes, azimuth, pitch, clip=False):
    if clip:
        meshes = [body_cut(mesh, LOWER_CEILING) for mesh in meshes]
    projection, _ = camera(azimuth, pitch, STRETCH)
    screens = [mesh[0] @ projection.T for mesh in meshes]
    canvas = Canvas.enclosing(screens, SCORE_PADDING)
    return [rasterize(screen, mesh[1], canvas) for screen, mesh in zip(screens, meshes, strict=True)]


def footprint(truth, fitted):
    meshes = [body_cut(mesh, SOLE_BAND_PX) for mesh in (truth, fitted)]
    screens = [vertices[:, :2] for vertices, _ in meshes]
    canvas = Canvas.enclosing(screens, SCORE_PADDING)
    a, b = [rasterize(screen, mesh[1], canvas) for screen, mesh in zip(screens, meshes, strict=True)]
    return mask_metrics(a, b)


def evaluate(fixture, meshes):
    """Score full meshes against truth and isolate output below the pelvis."""
    exposures = {
        "retained": tuple((DEGREES_PER_DIRECTION * (direction - NATIVE_DIRECTIONS[0]), PITCH)
                          for direction in RETAINED),
        "heldout": ((DEGREES_PER_DIRECTION * (HOLDOUT - NATIVE_DIRECTIONS[0]), PITCH),),
        "novel": NOVEL,
    }
    by_group = {group: [] for group in exposures}
    spatial = []
    for slot, (truth, predicted) in enumerate(zip(fixture.truth, meshes, strict=True)):
        spatial.append({"slot": slot, "lower_surface": surface_errors(body_cut(truth, LOWER_CEILING),
                                                                     body_cut(predicted, LOWER_CEILING)),
                        "footprint": footprint(truth, predicted),
                        "minimum_model_z": float(predicted[0][:, 2].min())})
        for group, angles in exposures.items():
            for azimuth, pitch in angles:
                b, true_mask, prediction = target_masks((fixture.body_meshes[slot], truth, predicted), azimuth, pitch)
                lower, lower_prediction = target_masks((truth, predicted), azimuth, pitch, clip=True)
                by_group[group].append({"slot": slot, "azimuth_deg": azimuth, "elevation_deg": pitch,
                                        "whole": mask_metrics(true_mask, prediction),
                                        "outside_body": mask_metrics(true_mask & ~b, prediction & ~b),
                                        "lower": mask_metrics(lower, lower_prediction)})
    return {"summary": {
                group: {"count": len(rows),
                        **{key: mean_scores([row[key] for row in rows]) for key in ("whole", "outside_body", "lower")}}
                for group, rows in by_group.items()},
            "surfaces": {"mean": mean_scores([row["lower_surface"] for row in spatial]),
                         "footprint": mean_scores([row["footprint"] for row in spatial]), "phases": spatial},
            "cameras": by_group}


def comparison(out, fixture, candidates):
    panels = {label: [] for label in candidates}
    columns = []
    for slot, azimuth, pitch in REVIEW:
        columns.append(f"Pose {slot} | {azimuth:g}° az / {pitch:g}° el")
        meshes = [fixture.truth[slot], *(sequence[slot] for sequence in candidates.values())]
        expected, *fitted = target_masks(meshes, azimuth, pitch, clip=True)
        for label, prediction in zip(panels, fitted, strict=True):
            pixels = np.full((*expected.shape, 3), BACKGROUND, dtype=np.uint8)
            pixels[expected & prediction] = REFERENCE
            pixels[expected & ~prediction] = MISSING
            pixels[prediction & ~expected] = EXCESS
            filename = f"panel_{len(panels[label])}_{list(panels).index(label)}.png"
            panels[label].append(filename)
            Image.fromarray(pixels).save(out / filename)
    spec = out / "comparison.json"
    write_json(spec, {
        "caption": "Original biped below the pelvis | White match, blue missing, orange excess",
        "columns": columns, "rows": [{"label": label, "images": names} for label, names in panels.items()],
    })
    subprocess.run([sys.executable, "-B", str(HELPER), str(spec), "--png", str(out / "comparison.png")],
                   check=True)


def validate_fixture(fixture):
    if not fixture.contacts.any() or fixture.contacts.all():
        raise ValueError("the fixture must include planted and non-planted feet")
    contact_error = np.max(np.abs(fixture.mesh_sole_z[fixture.contacts]))
    if contact_error > MAX_TRUTH_SOLE_RESIDUAL:
        raise ValueError(f"sampled soles are too far above or below ground: {contact_error:.4f}")
    reach = np.max(np.abs(np.linalg.norm(np.diff(fixture.joints[:, :, :3], axis=2), axis=-1) - BONES))
    if reach > POSITION_EPS:
        raise ValueError(f"incorrect true bone lengths: deviation {reach}")
    if not all(any(row["leg_overlap_px"] > 0 for row in phase) for phase in fixture.overlap):
        raise ValueError("each phase should occlude at least one leg in a retained view")
    for slot, mesh in enumerate(fixture.truth):
        geometry = mesh_diagnostics(*mesh)
        if geometry["boundary_edges"] or geometry["non_manifold_edges"] or geometry["degenerate_triangles"]:
            raise ValueError(f"slot {slot}: invalid fixture mesh {geometry}")
    return {"joints": fixture.joints.tolist(), "contacts": fixture.contacts.tolist(),
            "intended_sole_z": fixture.sole_z.tolist(), "sampled_sole_z": fixture.mesh_sole_z.tolist(),
            "largest_planted_height_error_px": float(contact_error), "bone_length_max_error_px": float(reach),
            "occluded_rays": fixture.overlap, "fit_directions": RETAINED, "holdout_direction": HOLDOUT,
            "new_cameras": NOVEL, "truth_step_px": 1.0, "candidate_step_px": float(fixture.step)}


def run(args):
    fixture = build_fixture()
    geometry = validate_fixture(fixture)
    baseline = [mesh_field(field, fixture.origin, fixture.step) for field in fixture.hull_fields]
    results = {"Independent hull": baseline, "Truth oracle": fixture.truth}
    if args.proxy:
        from leg_proxy import leg_field as approximate_legs

        results["Known-joint leg proxy"] = [
            mesh_field(np.minimum(body, approximate_legs(fixture.axes, joints, PROXY_RADII)),
                       fixture.origin, fixture.step)
            for body, joints in zip(fixture.body_fields, fixture.joints, strict=True)
        ]
        results["Known-joint rounded sole"] = [
            mesh_field(np.minimum(body, approximate_legs(fixture.axes, joints, PROXY_RADII, rounded=True)),
                       fixture.origin, fixture.step)
            for body, joints in zip(fixture.body_fields, fixture.joints, strict=True)
        ]
    if args.pool:
        from pool_legs import fit_pooled, pooled_patch

        lengths = np.linalg.norm(np.diff(fixture.joints, axis=2), axis=-1).mean(axis=(0, 1))
        profiles, origins = fit_pooled(fixture.joints, lengths, fixture.hull_fields, fixture.origin, fixture.step)
        results["Known-joint pooled contours"] = [
            mesh_field(pooled_patch(body, hull, profiles, origins, joints, fixture.axes, fixture.step)[0],
                       fixture.origin, fixture.step)
            for body, hull, joints in zip(fixture.body_fields, fixture.hull_fields, fixture.joints, strict=True)
        ]
    score = {label: evaluate(fixture, meshes) for label, meshes in results.items()}
    for group in score["Truth oracle"]["summary"].values():
        if any(group[name]["iou"] != 1.0 for name in ("whole", "outside_body", "lower")):
            raise ValueError("the fixture failed oracle identity")
    if score["Truth oracle"]["surfaces"]["mean"]["symmetric_mean"] > POSITION_EPS:
        raise ValueError("the fixture oracle has nonzero surface error")
    args.out.mkdir(parents=True, exist_ok=False)
    write_json(args.out / "metrics.json", score)
    write_json(args.out / "geometry.json", geometry)
    comparison(args.out, fixture, results)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--proxy", action="store_true", help="evaluate the parent leg fitter with exact joints")
    parser.add_argument("--pool", action="store_true", help="evaluate pooled retained-view contours")
    run(parser.parse_args())
