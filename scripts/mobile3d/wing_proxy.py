#!/usr/bin/env python3
"""Compare a generic articulated wing membrane with a per-pose silhouette hull.

The body is the retained-view hull with peripheral wing lobes clipped away.
Each replacement wing has two leading segments, a fixed surface topology and
one thickness. Fit inputs contain only the four retained native raster views.
"""

import argparse
from dataclasses import dataclass
import json
from pathlib import Path
from types import SimpleNamespace

import numpy as np

from calibrate import observations
from preview import Canvas, rasterize
from reconstruct import (
    DEFAULT_ALPHA, NATIVE_DIRECTIONS, carve, read_clip,
    surface_nets, write_mesh,
)


HELD_OUT = 5
DAEMON_BODY = 9
WALK_ACTION = 22
SIDES = ("left", "right")
WING_MARKS = {f"{side} wing {point}" for side in SIDES for point in ("thumb", "tip")}
CORE_CUTOFF_HEIGHT = 49.0
CORE_FULL_HALFWIDTH = 50.0
CORE_HEAD_HALFWIDTH = 18.0
CORE_TAPER_START = 55.0
CORE_TAPER = 0.85
ROOT_X = 15.0
ROOT_Y = 15.0
ROOT_Z = 55.0
ROOT_FOLLOW = 0.24
SEED_TIP_QUANTILE = 98.4
MIN_TIP_HEIGHT = 43.0
MARK_ERROR_LIMIT = 4.0
FIT_SAMPLE_STEP = 2
FIT_PADDING = 8
FALSE_POSITIVE_WEIGHT = 1.25
SHAPE_STEPS = (8.0, 4.0, 2.0)
POSE_STEPS = (4.0, 2.0, 1.0)
MAX_POSE_SHIFT = 10.0
POSE_TETHER = 0.012
POSE_SMOOTH = 0.005
THICKNESS = 1.25
REFERENCE_SPAN = 78.0
MIN_NORMAL_LENGTH = 1e-8
# drop, trailing depth, leading-edge bow height, leading-edge depth
SHAPE_START = np.array([31.0, 12.0, 12.0, 0.0])
SHAPE_BOUNDS = np.array([[14., -32., 0., -30.], [65., 55., 36., 30.]])
PANEL = np.array([(0, 1, 7), (1, 2, 7), (2, 3, 6), (3, 4, 5),
                  (3, 5, 6), (2, 6, 7)], dtype=np.int32)
EDGE = np.column_stack((np.arange(8), np.roll(np.arange(8), -1)))


@dataclass
class FitView:
    canvas: Canvas
    mask: np.ndarray
    core: np.ndarray
    projection: np.ndarray
    pivot: np.ndarray


def line_fit(landmark, views, camera):
    rows = observations(landmark, views)
    _, cosine, sine, u, v_up = rows.T
    away, up = camera["away_coefficient"], camera["up_coefficient"]
    horizontal = np.column_stack((cosine, sine, np.zeros(len(rows))))
    vertical = np.column_stack((-away * sine, away * cosine, np.full(len(rows), up)))
    point, _, rank, _ = np.linalg.lstsq(np.vstack((horizontal, vertical)), np.r_[u, v_up], rcond=None)
    error = float(np.sqrt(np.mean((horizontal @ point - u) ** 2 + (vertical @ point - v_up) ** 2)))
    return point, error, rank == 3 and error <= MARK_ERROR_LIMIT


def seeds(slots, manifest_views, camera, marks, hull_dir, retained, cyclic=True):
    accepted, rejected, points = [], [], {}
    for mark in marks:
        if not set(map(int, mark["pixels"])) <= set(retained):
            raise ValueError(f"{mark['name']}: unexpected landmark direction")
        if mark["name"] not in WING_MARKS:
            continue
        point, error, usable = line_fit(mark, manifest_views, camera)
        record = {"slot": mark["slot"], "name": mark["name"], "rms_px": error}
        (accepted if usable else rejected).append(record)
        if usable:
            points.setdefault(mark["name"], {})[mark["slot"]] = point

    def track(name):
        samples = points.get(name, {})
        if not samples:
            return None
        clock = np.array(sorted(samples))
        values = np.stack([samples[slot] for slot in clock])
        period = len(slots) if cyclic else None
        return np.column_stack([np.interp(slots, clock, axis, period=period) for axis in values.T])

    result = []
    for side, sign in zip(SIDES, (-1, 1), strict=True):
        thumb = track(f"{side} wing thumb")
        if thumb is None:
            raise ValueError(f"no usable marks for {side} wing thumb")
        tip = track(f"{side} wing tip")
        if tip is None:
            tip = []
            for slot in slots:
                with np.load(hull_dir / f"pose-{slot:03}.npz") as hull:
                    vertices = hull["vertices"]
                upper = vertices[vertices[:, 2] > MIN_TIP_HEIGHT]
                outward = sign * upper[:, 0]
                tip.append(np.median(upper[outward >= np.percentile(outward, SEED_TIP_QUANTILE)], axis=0))
            tip = np.array(tip)
        root = np.array([sign * ROOT_X, ROOT_Y, ROOT_Z]) + ROOT_FOLLOW * (thumb - thumb.mean(axis=0))
        result.append(np.stack((root, thumb, tip), axis=1))
    return np.stack(result, axis=1), accepted, rejected


def wing_panel(points, shape):
    root, thumb, tip = points
    span = tip - thumb
    scale = np.linalg.norm(span) / REFERENCE_SPAN
    drop = np.array([0., shape[1], -shape[0]]) * scale
    leading = np.array([0., shape[3], shape[2]]) * scale
    sleeve = thumb - root
    panel = np.array([
        root,
        root + 0.61 * sleeve + np.array([0., -4., 1.]),
        thumb,
        thumb + 0.46 * span + leading,
        tip,
        thumb + 0.70 * span + 0.60 * drop,
        thumb + 0.22 * span + drop,
        root + 0.24 * sleeve + 0.34 * drop,
    ])
    return panel, np.cross(span, drop)


def membrane_shell(panel, normal, thickness):
    normal_length = np.linalg.norm(normal)
    if normal_length <= MIN_NORMAL_LENGTH:
        raise ValueError("degenerate span or trailing edge")
    lift = normal * (thickness / (2 * normal_length))
    # Keep one topology and outward face winding for either orientation.
    area = np.cross(panel[PANEL[:, 1]] - panel[PANEL[:, 0]], panel[PANEL[:, 2]] - panel[PANEL[:, 0]]).sum(axis=0)
    if area @ lift < 0:
        lift *= -1
    skirt = np.vstack((np.c_[EDGE[:, 1], EDGE[:, 0], EDGE[:, 0] + len(panel)],
                       np.c_[EDGE[:, 1], EDGE[:, 0] + len(panel), EDGE[:, 1] + len(panel)]))
    return np.vstack((panel + lift, panel - lift)), np.vstack((PANEL, PANEL[:, ::-1] + len(panel), skirt))


def wing(points, shape, thickness):
    panel, normal = wing_panel(points, shape)
    return membrane_shell(panel, normal, thickness)


def merge(meshes):
    vertices, faces, offset = [], [], 0
    for v, f in meshes:
        vertices.append(v)
        faces.append(f + offset)
        offset += len(v)
    return np.vstack(vertices), np.vstack(faces)


def core_field(pose, axes, step, margin):
    field = carve(axes, step, pose.values(), margin)
    x, z = np.abs(axes[0][:, None, None]), axes[2][None, None, :]
    limit = np.maximum(CORE_HEAD_HALFWIDTH, CORE_FULL_HALFWIDTH - CORE_TAPER * np.maximum(0., z - CORE_TAPER_START))
    np.maximum(field, np.minimum(z - CORE_CUTOFF_HEIGHT, x - limit), out=field)
    return field


def prepare_views(pose, body):
    result = []
    for view in pose.values():
        mask = np.pad(view.mask[::FIT_SAMPLE_STEP, ::FIT_SAMPLE_STEP], FIT_PADDING)
        canvas = Canvas(np.full(2, -FIT_PADDING), tuple(mask.shape[::-1]))
        projection = view.projection / FIT_SAMPLE_STEP
        pivot = (view.pivot + (FIT_SAMPLE_STEP - 1) / 2) / FIT_SAMPLE_STEP
        body_mask = rasterize(body[0] @ projection.T + pivot, body[1], canvas)
        result.append(FitView(canvas, mask, body_mask, projection, pivot))
    return result


def mesh_loss(mesh, views):
    vertices, faces = mesh
    loss = []
    for view in views:
        masked = view.core | rasterize(vertices @ view.projection.T + view.pivot, faces, view.canvas)
        missing = np.count_nonzero(view.mask & ~masked)
        extra = np.count_nonzero(masked & ~view.mask)
        loss.append((missing + FALSE_POSITIVE_WEIGHT * extra) / view.mask.sum())
    return float(np.mean(loss))


def view_loss(points, shape, views):
    return mesh_loss(merge(wing(joints, shape, THICKNESS) for joints in points), views)


def descend(initial, lower, upper, steps, cost):
    result, score = initial.copy(), cost(initial)
    for step in steps:
        for index in np.ndindex(initial.shape):
            for sign in (-1, 1):
                attempt = result.copy()
                attempt[index] = np.clip(attempt[index] + sign * step, lower[index], upper[index])
                if attempt[index] == result[index]:
                    continue
                new = cost(attempt)
                if new < score:
                    result, score = attempt, new
    return result


def fit(points, data, fixed_shape=None, cyclic=True):
    def shape_cost(shape):
        return np.mean([view_loss(p, shape, views) for p, views in zip(points, data, strict=True)])

    shape = (descend(SHAPE_START, *SHAPE_BOUNDS, SHAPE_STEPS, shape_cost)
             if fixed_shape is None else np.asarray(fixed_shape))
    delta = np.zeros_like(points[:, :, 1:])
    lower = np.full(delta[0].shape, -MAX_POSE_SHIFT)
    upper = np.full(delta[0].shape, MAX_POSE_SHIFT)
    for slot, views in enumerate(data):
        neighbors = np.array([slot - 1, slot + 1])
        neighbors = neighbors % len(data) if cyclic else np.clip(neighbors, 0, len(data) - 1)
        neighbors = delta[neighbors].mean(axis=0)

        def pose_cost(displacement):
            joints = points[slot].copy()
            joints[:, 1:] += displacement
            tether = np.mean((displacement / MAX_POSE_SHIFT) ** 2)
            smooth = np.mean(((displacement - neighbors) / MAX_POSE_SHIFT) ** 2)
            return view_loss(joints, shape, views) + POSE_TETHER * tether + POSE_SMOOTH * smooth

        delta[slot] = descend(delta[slot], lower, upper, POSE_STEPS, pose_cost)
    adjusted = points.copy()
    adjusted[:, :, 1:] += delta
    return adjusted, shape


def transfer_poses(poses, trunks, manifest_views, calibration, marks, hulls, retained, shape, cyclic):
    filtered = [{**mark, "pixels": {d: uv for d, uv in mark["pixels"].items() if int(d) in retained}}
                for mark in marks]
    slots = sorted(poses)
    points, _, _ = seeds(slots, manifest_views, calibration, [mark for mark in filtered if mark["pixels"]],
                         hulls, retained, cyclic)
    view_data = [prepare_views(poses[slot], trunk) for slot, trunk in zip(slots, trunks, strict=True)]
    adjusted, _ = fit(points, view_data, fixed_shape=shape, cyclic=cyclic)
    return adjusted


def read_fold(args, action=WALK_ACTION):
    manifest = json.loads(args.manifest.read_text())
    manifest_views = {view["direction"]: view for view in manifest["views"]}
    retained = tuple(direction for direction in NATIVE_DIRECTIONS if direction != args.holdout)
    if any(item["status"] == "present" for item in manifest_views[args.holdout]["slots"]):
        raise ValueError(f"remove direction {args.holdout} from the fit input before opening any sprites")
    if manifest["family"] != "ec" or (manifest["body"], manifest["action"]) != (DAEMON_BODY, action):
        raise ValueError(f"expected the Enhanced body {DAEMON_BODY} action {action}")
    calibration = json.loads(args.camera.read_text())
    if any(str(args.holdout) in mark["errors_px"] for mark in calibration["fit"]["landmarks"]):
        raise ValueError(f"calibration must also exclude direction {args.holdout}")
    camera = SimpleNamespace(azimuth_offset=0., azimuth_sign=1, pitch=calibration["pitch_degrees"],
                             vertical_scale=calibration["vertical_scale"], alpha=DEFAULT_ALPHA)
    poses, _ = read_clip(args.manifest, camera)
    slots = sorted(poses)
    if slots != list(range(len(slots))) or any(tuple(sorted(pose)) != retained for pose in poses.values()):
        raise ValueError("every contiguous pose must have all the retained native views")
    hull_report = json.loads((args.hulls / "report.json").read_text())
    if hull_report["fit_directions"] != list(retained):
        raise ValueError("the supplied hulls must use the four retained directions")
    if (hull_report["pitch_deg"], hull_report["vertical_scale"], hull_report["alpha_cutoff"]) != (
            camera.pitch, camera.vertical_scale, camera.alpha):
        raise ValueError("the fitted camera and alpha cutoff must agree with the baseline hull")
    grid_info = hull_report["grid"]
    origin, step = np.array(grid_info["origin"]), grid_info["step"]
    axes = tuple((start + np.arange(count) * step).astype(np.float32)
                 for start, count in zip(origin, grid_info["shape"], strict=True))
    return manifest_views, calibration, camera, poses, retained, axes, origin, step, hull_report["margin_px"]


def run(args):
    manifest_views, calibration, camera, poses, retained, axes, origin, step, margin = read_fold(args)
    slots = sorted(poses)
    marks = json.loads(args.landmarks.read_text())
    points, accepted, rejected = seeds(slots, manifest_views, calibration, marks, args.hulls, retained)
    bodies = [surface_nets(core_field(poses[slot], axes, step, margin), origin, step) for slot in slots]
    views = [prepare_views(poses[slot], body) for slot, body in zip(slots, bodies, strict=True)]
    adjusted, shape = fit(points, views)
    args.out.mkdir(parents=True, exist_ok=False)
    for name in ("core", "proxy"):
        (args.out / name).mkdir()
    results = []
    for index, (slot, body) in enumerate(zip(slots, bodies, strict=True)):
        replacements = [wing(joints, shape, THICKNESS) for joints in adjusted[index]]
        proxy = merge([body, *replacements])
        for name, mesh in (("core", body), ("proxy", proxy)):
            write_mesh(args.out / name / f"pose-{slot:03}", *mesh, poses[slot], retained, camera)
        results.append({
            "slot": slot, "initial_joints": points[index].tolist(), "fitted_joints": adjusted[index].tolist(),
            "retained_view_loss": view_loss(adjusted[index], shape, views[index]),
            "core_triangles": len(body[1]), "proxy_triangles": len(proxy[1]),
        })
    (args.out / "fit.json").write_text(json.dumps({
        "fit_directions": retained, "excluded_direction": args.holdout, "body": "clipped per-pose hull",
        "camera_input": str(args.camera), "hull_input": str(args.hulls),
        "thickness_model_px": THICKNESS, "shared_shape": shape.tolist(),
        "screen_landmarks_used": accepted, "screen_landmarks_rejected": rejected, "poses": results,
    }, indent=2, allow_nan=False) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--holdout", type=int, choices=NATIVE_DIRECTIONS, default=HELD_OUT)
    for name in ("manifest", "camera", "hulls", "landmarks", "out"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    run(parser.parse_args())


if __name__ == "__main__":
    main()
