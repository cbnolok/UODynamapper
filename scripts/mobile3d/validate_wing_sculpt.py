#!/usr/bin/env python3
"""Known-geometry benchmark for a pair of articulated generic membranes."""

import argparse
from dataclasses import dataclass
from pathlib import Path
import subprocess
import sys

import numpy as np
from PIL import Image
from scipy.interpolate import CubicSpline
from scipy.spatial import cKDTree
from scipy.spatial.transform import Rotation

from compare_native_folds import (
    BACKGROUND, EXCESS, HELPER, MISSING, REFERENCE, mask_metrics, mean_scores, write_json,
)
from preview import Canvas, rasterize
from reconstruct import (
    DEFAULT_MARGIN_PX, Silhouette, camera, carve, grid, mesh_diagnostics, surface_nets,
)
from wing_articulation import fit_membrane
from wing_proxy import SHAPE_START, THICKNESS, FitView, merge, prepare_views, wing


PHASES = 8
SPAN_INTERVALS = 32
CHORD_INTERVALS = 8
THUMB_FRACTION = 3 / 8
WING_SPAN = 90.0
CHORD_DIRECTION = np.array([0.07, 0.63, -0.78])
CAMBER_NORMAL = np.cross(np.array([1.0, 0.0, 0.0]), CHORD_DIRECTION)
CAMBER_NORMAL /= np.linalg.norm(CAMBER_NORMAL)
LEADING_FRACTIONS = (0.0, 5 / 32, THUMB_FRACTION, 23 / 32, 1.0)
LEADING_SWEEP = (0.0, -3.0, -1.0, 6.0, 4.0)
LEADING_RISE = (0.0, 12.0, 16.0, 22.0, 9.0)
WING_ROOT = (10.0, 1.5, 56.0)
BODY_CENTRE = np.array([0.0, 0.0, 37.0])
BODY_RADII = np.array([17.0, 15.0, 37.0])
BODY_STEP = 2.0
BODY_PAD = 2
PITCH = 32.0
VERTICAL_SCALE = 1.0
FIT_AZIMUTHS = (0.0, 45.0, 90.0, 135.0)
HOLDOUT = (180.0, PITCH)
NOVEL = ((22.5, 12.0), (112.5, 55.0), (202.5, 15.0), (270.0, 65.0))
RESOLUTION = 121
HULL_BOUNDS = np.array([[-132, -120, -48], [132, 120, 144]])
FIT_PAD = 6
SCORE_PAD = 2
SURFACE_SEED = 93
SURFACE_SAMPLES = 12_000
REVIEW_PHASES = (1, 4)
REVIEW_ELEVATIONS = (HOLDOUT, NOVEL[0], NOVEL[2], NOVEL[3])


Mesh = tuple[np.ndarray, np.ndarray]


@dataclass
class Fixture:
    points: np.ndarray
    shape: np.ndarray
    bodies: list[Mesh]
    views: list[list[FitView]]
    native: list[dict[int, Silhouette]]
    true_wings: list[Mesh]
    overlap_px: list[dict[str, int]]


def base_body():
    axis = [np.arange(-rad - BODY_PAD * BODY_STEP, rad + (BODY_PAD + 1) * BODY_STEP, BODY_STEP)
            for rad in BODY_RADII]
    x, y, z = np.ix_(*[samples / radius for samples, radius in zip(axis, BODY_RADII, strict=True)])
    field = np.sqrt(x * x + y * y + z * z) - 1
    return surface_nets(field, np.array([samples[0] for samples in axis]) + BODY_CENTRE, BODY_STEP)


def panel_geometry(midsurface, thickness):
    rows, cols, _ = midsurface.shape
    # The leading and trailing edges share a single vertex at either end.
    last = (rows - 2) * cols + 1
    ids = np.empty((rows, cols), dtype=int)
    ids[0] = 0
    ids[-1] = last
    ids[1:-1] = np.arange(1, last).reshape(rows - 2, cols)
    vertices = np.concatenate((midsurface[:1, 0], midsurface[1:-1].reshape(-1, 3), midsurface[-1:, 0]))
    half = np.concatenate((thickness[:1, 0], thickness[1:-1].ravel(), thickness[-1:, 0]))
    a, b = ids[:-1, :-1], ids[1:, :-1]
    c, d = ids[1:, 1:], ids[:-1, 1:]
    faces = np.vstack((np.stack((a, b, c), axis=-1).reshape(-1, 3), np.stack((a, c, d), axis=-1).reshape(-1, 3)))
    faces = faces[np.all(np.diff(np.sort(faces), axis=1) != 0, axis=1)]
    boundary = np.concatenate((ids[:, 0], ids[-2:0:-1, -1]))
    end = np.roll(boundary, -1)
    lift = half[:, None] * CAMBER_NORMAL
    cap = np.vstack((np.c_[end, boundary, boundary + len(vertices)],
                     np.c_[end, boundary + len(vertices), end + len(vertices)]))
    return np.vstack((vertices + lift, vertices - lift)), np.vstack((faces, faces[:, ::-1] + len(vertices), cap))


def curved_wing(turn, side):
    u = np.linspace(0, 1, SPAN_INTERVALS + 1)
    v = np.linspace(0, 1, CHORD_INTERVALS + 1)[None, :]
    leading = np.column_stack((u * WING_SPAN, CubicSpline(LEADING_FRACTIONS, LEADING_SWEEP)(u),
                               CubicSpline(LEADING_FRACTIONS, LEADING_RISE)(u)))
    sinusoid = np.sin(np.pi * u)
    width = np.clip(sinusoid, 0, None) ** 0.9 * (20 + 15 * u) * (1 + 0.12 * np.cos(4 * np.pi * u))
    phase = turn + side * 0.62
    # Tapered cross sections follow a swept leading edge. Bow and twist vary
    # independently of the three exact joint seeds supplied to the fitter.
    bow = sinusoid[:, None] * np.sin(np.pi * v) * (5.0 + 1.3 * np.sin(phase))
    twist = np.sin(2 * np.pi * u)[:, None] * v ** 2 * (3.5 + 2.0 * np.cos(phase))
    surface = (leading[:, None] + (width[:, None] * v)[..., None] * CHORD_DIRECTION
               + (bow + twist)[..., None] * CAMBER_NORMAL)
    half_thickness = np.broadcast_to((0.72 - 0.37 * u)[:, None], surface.shape[:2])
    vertices, faces = panel_geometry(surface, half_thickness)
    swing = (14 * np.sin(phase + 0.2), -21 * np.cos(phase), 12 * np.sin(phase - 0.3))
    rotation = Rotation.from_euler("zyx", swing, degrees=True)
    reflection = np.array([side, 1, 1])
    root = np.asarray(WING_ROOT) * reflection
    if side < 0:
        faces = faces[:, ::-1]
    anchors = leading[[0, round(SPAN_INTERVALS * THUMB_FRACTION), SPAN_INTERVALS]]
    return (rotation.apply(vertices) * reflection + root, faces), rotation.apply(anchors) * reflection + root


def compiled_view(meshes, azimuth, elevation):
    projection, forward = camera(azimuth, elevation, VERTICAL_SCALE)
    screens = [vertices @ projection.T for vertices, _ in meshes]
    canvas = Canvas.enclosing(screens, FIT_PAD)
    masks = [rasterize(screen, mesh[1], canvas) for screen, mesh in zip(screens, meshes, strict=True)]
    return Silhouette(np.logical_or.reduce(masks), -canvas.origin, projection, forward), {
        "wing_body_ray_overlap_px": int((masks[0] & (masks[1] | masks[2])).sum()),
        "wing_overlap_px": int((masks[1] & masks[2]).sum()),
    }


def build_fixture():
    body = base_body()
    bodies, points, views, native, ground_truth, overlap = [], [], [], [], [], []
    for phase in np.linspace(0, 2 * np.pi, PHASES, endpoint=False):
        shift = np.array([0.0, 0.0, 1.8 * np.cos(phase)])
        posed_body = (body[0] + shift, body[1])
        pairs = [curved_wing(phase, side) for side in (-1, 1)]
        wings = [(vertices + shift, faces) for (vertices, faces), _ in pairs]
        anchors = np.stack([joints + shift for _, joints in pairs])
        fit, counts = {}, []
        for view_id, azimuth in enumerate(FIT_AZIMUTHS):
            fit[view_id], count = compiled_view((posed_body, *wings), azimuth, PITCH)
            counts.append(count)
        bodies.append(posed_body)
        points.append(anchors)
        native.append(fit)
        views.append(prepare_views(fit, posed_body))
        ground_truth.append(merge(wings))
        overlap.append({name: sum(row[name] for row in counts) for name in counts[0]})
    return Fixture(np.stack(points), SHAPE_START.copy(), bodies, views, native, ground_truth, overlap)


def sample_surface(mesh):
    vertices, faces = mesh
    triangles = vertices[faces]
    edge_a, edge_b = (triangles[:, corner] - triangles[:, 0] for corner in (1, 2))
    area = np.linalg.norm(np.cross(edge_a, edge_b), axis=1)
    rng = np.random.default_rng(SURFACE_SEED)
    ids = rng.choice(len(faces), SURFACE_SAMPLES, p=area / area.sum())
    u, v = rng.random((2, SURFACE_SAMPLES))
    u, v = np.where(u + v > 1, 1 - u, u), np.where(u + v > 1, 1 - v, v)
    return triangles[ids, 0] + u[:, None] * edge_a[ids] + v[:, None] * edge_b[ids]


def surface_errors(truth, candidate):
    target, prediction = sample_surface(truth), sample_surface(candidate)
    missing = cKDTree(prediction).query(target)[0]
    extra = cKDTree(target).query(prediction)[0]
    both = np.concatenate((missing, extra))
    return {"symmetric_mean": float(both.mean()), "symmetric_p95": float(np.percentile(both, 95)),
            "truth_to_fit_mean": float(missing.mean()), "fit_to_truth_mean": float(extra.mean())}


def camera_masks(body, truth, candidate, azimuth, elevation, body_known=True):
    meshes = body, truth, candidate
    projection, _ = camera(azimuth, elevation, VERTICAL_SCALE)
    screen = [mesh[0] @ projection.T for mesh in meshes]
    canvas = Canvas.enclosing(screen, SCORE_PAD)
    body_mask, true_mask, model_mask = [rasterize(pixels, mesh[1], canvas)
                                       for pixels, mesh in zip(screen, meshes, strict=True)]
    whole = body_mask | model_mask if body_known else model_mask
    return body_mask, true_mask, model_mask, whole


def evaluate(fixture, meshes, *, wing_only=True):
    groups = {"fit": tuple((azimuth, PITCH) for azimuth in FIT_AZIMUTHS), "holdout": (HOLDOUT,), "novel": NOVEL}
    result = {key: [] for key in groups}
    surface = []
    for slot, (body, truth, mesh) in enumerate(zip(fixture.bodies, fixture.true_wings, meshes, strict=True)):
        if wing_only:
            surface.append(surface_errors(truth, mesh))
        for group, angles in groups.items():
            for azimuth, elevation in angles:
                b, true_wings, fit_wings, whole = camera_masks(body, truth, mesh, azimuth, elevation, wing_only)
                result[group].append({
                    "slot": slot, "azimuth_deg": azimuth, "elevation_deg": elevation,
                    "whole": mask_metrics(b | true_wings, whole),
                    "outside_body": mask_metrics(true_wings & ~b, fit_wings & ~b),
                })
    return {
        "summary": {
            group: {"count": len(rows),
                    **{label: mean_scores([item[label] for item in rows]) for label in ("whole", "outside_body")}}
            for group, rows in result.items()
        },
        "cameras": result,
        "surface": {"summary": mean_scores(surface), "phases": surface} if wing_only else None,
    }


def visual_hulls(fixture):
    all_points = np.concatenate([mesh[0] for meshes in (fixture.bodies, fixture.true_wings) for mesh in meshes])
    # Choose a fixture-sized search box beforehand for every control pose.
    # This conservative box may be much wider than the sculpted volume.
    if np.any(all_points.min(axis=0) < HULL_BOUNDS[0]) or np.any(all_points.max(axis=0) > HULL_BOUNDS[1]):
        raise ValueError("the preset fixture box excludes some true geometry")
    axes, origin, step = grid(HULL_BOUNDS, RESOLUTION)
    meshes = []
    for observations in fixture.native:
        field = carve(axes, step, observations.values(), DEFAULT_MARGIN_PX)
        if any(np.any(np.take(field, (0, -1), axis) < 0) for axis in range(3)):
            raise ValueError("the fixture hull touches the grid boundary")
        meshes.append(surface_nets(field, origin, step))
    return meshes


def comparison(out, fixture, candidates):
    panels = {label: [] for label in candidates}
    columns = []
    for phase, (azimuth, elevation) in zip(REVIEW_PHASES * 2, REVIEW_ELEVATIONS, strict=True):
        columns.append(f"Pose {phase} | {azimuth:g}° az / {elevation:g}° el")
        body = fixture.bodies[phase]
        truth = fixture.true_wings[phase]
        projection, _ = camera(azimuth, elevation, VERTICAL_SCALE)
        posed_meshes = {label: (meshes[phase], wing_only) for label, (meshes, wing_only) in candidates.items()}
        canvas = Canvas.enclosing([mesh[0] @ projection.T
                                   for mesh in (body, truth, *(row[0] for row in posed_meshes.values()))], SCORE_PAD)
        body_mask = rasterize(body[0] @ projection.T, body[1], canvas)
        expected = body_mask | rasterize(truth[0] @ projection.T, truth[1], canvas)
        for label, (mesh, wing_only) in posed_meshes.items():
            actual = rasterize(mesh[0] @ projection.T, mesh[1], canvas)
            if wing_only:
                actual |= body_mask
            pixels = np.full((*expected.shape, 3), BACKGROUND, dtype=np.uint8)
            pixels[expected & actual] = REFERENCE
            pixels[expected & ~actual] = MISSING
            pixels[actual & ~expected] = EXCESS
            panels[label].append(Image.fromarray(pixels))
    rows = []
    for row, (label, images) in enumerate(panels.items()):
        paths = []
        for column, panel in enumerate(images):
            image = Path("panels") / f"model-{row}-angle-{column}.png"
            (out / image).parent.mkdir(exist_ok=True)
            panel.save(out / image)
            paths.append(str(image))
        rows.append({"label": label, "images": paths})
    spec_path = out / "comparison.json"
    write_json(spec_path, {"caption": "Synthetic wing fixture | white agreement, blue missing, orange excess",
                          "columns": columns, "rows": rows})
    subprocess.run([sys.executable, "-B", str(HELPER), str(spec_path), "--png", str(out / "comparison.png")], check=True)


def validate_fixture(fixture):
    sides = len(fixture.points[0])
    assert fixture.points.shape == (PHASES, sides, 3, 3)
    assert all(len(views) == len(FIT_AZIMUTHS) for views in fixture.views)
    assert all(count["wing_body_ray_overlap_px"] for count in fixture.overlap_px)
    check_topology(fixture.true_wings)
    identity = evaluate(fixture, fixture.true_wings)
    for group in identity["summary"].values():
        assert group["whole"]["iou"] == 1 and group["outside_body"]["iou"] == 1
    assert identity["surface"]["summary"]["symmetric_mean"] == 0
    return identity


def check_topology(meshes):
    results = []
    for mesh in meshes:
        checks = mesh_diagnostics(*mesh)
        assert not any(checks[key] for key in ("boundary_edges", "non_manifold_edges", "degenerate_triangles"))
        results.append(checks)
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--fit-shared", action="store_true")
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=False)
    fixture = build_fixture()
    identity = validate_fixture(fixture)
    baseline = [merge(wing(side, fixture.shape, THICKNESS) for side in points) for points in fixture.points]
    fitted, previous = [], np.zeros((2, 2, 2))
    for points, views in zip(fixture.points, fixture.views, strict=True):
        mesh, previous = fit_membrane(points, fixture.shape, views, previous)
        fitted.append(mesh)
    hulls = visual_hulls(fixture)
    candidates = {"Ground truth": (fixture.true_wings, True), "Visual hull": (hulls, False),
                  "Previous wing": (baseline, True), "Per-pose flex": (fitted, True)}
    if args.fit_shared:
        from sculpt_wings import fit_wings

        shared, adaptive, report = fit_wings(fixture.points, fixture.shape, fixture.views)
        candidates.update({"Shared smooth": (shared, True), "Shared + local motion": (adaptive, True)})
        write_json(args.out / "fit.json", report)
    topology = {name: check_topology(meshes) for name, (meshes, wing_only) in candidates.items() if wing_only}
    write_json(args.out / "structural.json", {"wing_meshes": topology, "hull_grid_bounds_clear": True})
    scores = {"true_mesh_checks": identity["summary"], "fitting_azimuths": FIT_AZIMUTHS,
              "native_holdout": HOLDOUT, "novel_angles": NOVEL, "training_overlap": fixture.overlap_px,
              "scores": {name: evaluate(fixture, meshes, wing_only=wing_only)
                         for name, (meshes, wing_only) in candidates.items()
                         if name != "Ground truth"}}
    write_json(args.out / "metrics.json", scores)
    comparison(args.out, fixture, candidates)


if __name__ == "__main__":
    main()
