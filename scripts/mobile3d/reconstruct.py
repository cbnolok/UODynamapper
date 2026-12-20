#!/usr/bin/env python3
"""Reconstruct an exported UDDP clip as a sequence of triangle meshes.

Requires NumPy, Pillow and SciPy. One visual hull per original frame slot,
in a common body-local space: X right, Y away for direction 3 at zero
azimuth, Z up. All three axes use horizontal source pixels as units.

Each pose-NNN.npz contains vertices [N,3], faces [M,3], and projections for
present views in 'directions' order. 'fit_directions' excludes holdouts.
In view i, pixel-edge coordinates are vertices @ projection[i].T +
pivots_px[i], with X right, Y down. Pixel centres are half-integers.
The pivots include the display-layer offset relative to the ground
anchor. Smaller vertices @ view_forward[i] are closer to the camera.
The default lens comes from the map renderer and is a calibration prior.
"""

import argparse
from dataclasses import dataclass
from itertools import combinations
import json
import math
from pathlib import Path
from time import perf_counter

import numpy as np
from PIL import Image
from scipy import ndimage


MANIFEST_VERSION = 1
REPORT_VERSION = 1
NATIVE_DIRECTIONS = (3, 4, 5, 6, 7)
DEGREES_PER_DIRECTION = 45
RENDERER_PITCH_DEG = math.degrees(math.atan(1 / math.sqrt(2)))
RENDERER_VERTICAL_SCALE = math.sqrt(3)
DEFAULT_ALPHA = 128
DEFAULT_MARGIN_PX = 0.65
DEFAULT_RESOLUTION = 96
MIN_RESOLUTION = 16
MAX_RESOLUTION = 256
GRID_PADDING = 2
SAMPLE_SLICE = 16
MIN_FIT_VIEWS = 3
PIXEL_CENTER = 0.5
BOUNDS_EPS = 1e-8


@dataclass(frozen=True)
class Silhouette:
    mask: np.ndarray
    pivot: np.ndarray
    projection: np.ndarray
    forward: np.ndarray

    def bounds(self):
        y, x = np.nonzero(self.mask)
        lo = np.array([x.min(), y.min()]) - self.pivot
        hi = np.array([x.max() + 1, y.max() + 1]) - self.pivot
        return lo, hi


def camera(azimuth_deg, pitch_deg, vertical_scale):
    a, b = np.radians((azimuth_deg, pitch_deg))
    right = np.array([np.cos(a), np.sin(a), 0.0])
    away = np.array([-np.sin(a), np.cos(a), 0.0])
    up = np.array([0.0, 0.0, 1.0])
    projection = np.stack((right, -vertical_scale * (away * np.sin(b) + up * np.cos(b))))
    return projection, away * np.cos(b) - up * np.sin(b)


def read_clip(path, args):
    manifest = json.loads(path.read_text())
    if manifest["schema_version"] != MANIFEST_VERSION:
        raise ValueError(f"{path}: unsupported frame manifest version")
    views = manifest["views"]
    directions = tuple(sorted(view["direction"] for view in views))
    if directions != NATIVE_DIRECTIONS or any(view["mirrored"] for view in views):
        raise ValueError(f"{path}: expected the five native directions {NATIVE_DIRECTIONS}")

    poses, states = {}, {}
    for view in views:
        direction = view["direction"]
        angle = args.azimuth_offset + args.azimuth_sign * DEGREES_PER_DIRECTION * view["azimuth_step"]
        projection, forward = camera(angle, args.pitch, args.vertical_scale)
        offset = np.asarray(view["offset_px"], dtype=np.float64)
        for frame in view["slots"]:
            slot, status = frame["slot"], frame["status"]
            state = states.setdefault(slot, {})
            if direction in state or status not in {"present", "missing", "skipped"}:
                raise ValueError(f"{path}: invalid or duplicate slot {slot} direction {direction}")
            state[direction] = status
            if status != "present":
                continue
            image_path = path.parent / frame["png"]
            with Image.open(image_path) as image:
                if list(image.size) != frame["size"] or "A" not in image.getbands():
                    raise ValueError(f"{image_path}: expected RGBA sprite of size {frame['size']}")
                mask = np.asarray(image.getchannel("A")) >= args.alpha
            if not mask.any():
                state[direction] = "empty"
                continue
            pivot = np.asarray(frame["anchor_px"], dtype=np.float64) - offset
            poses.setdefault(slot, {})[direction] = Silhouette(mask, pivot, projection, forward)
    if not states:
        raise ValueError(f"{path}: no frame slots")
    return poses, states


def clip_bounds(poses, fit_directions, margin):
    """Bound the union of each pose's hull via the fitted silhouette rectangles."""
    normals, limits = [], []
    for direction in fit_directions:
        rectangles = [pose[direction].bounds() for pose in poses]
        lo = np.min([rectangle[0] for rectangle in rectangles], axis=0)
        hi = np.max([rectangle[1] for rectangle in rectangles], axis=0)
        projection = poses[0][direction].projection
        normals.extend((projection, -projection))
        limits.extend((hi + margin, -lo + margin))
    normals = np.vstack(normals)
    limits = np.concatenate(limits)

    # A vertex of this bounded convex polytope meets three non-parallel planes.
    planes = np.array(list(combinations(range(len(normals)), 3)))
    systems = normals[planes]
    independent = np.abs(np.linalg.det(systems)) > BOUNDS_EPS
    vertices = np.linalg.solve(systems[independent], limits[planes[independent], None])[..., 0]
    valid = (vertices @ normals.T <= limits + BOUNDS_EPS).all(axis=1)
    if not valid.any():
        raise ValueError("the clip's silhouette bounds have no common volume")
    return vertices[valid].min(axis=0), vertices[valid].max(axis=0)


def grid(bounds, resolution):
    minimum, maximum = bounds
    step = (maximum - minimum).max() / (resolution - 1 - 2 * GRID_PADDING)
    shape = np.ceil((maximum - minimum) / step - BOUNDS_EPS).astype(int) + 1 + 2 * GRID_PADDING
    origin = minimum - step * GRID_PADDING
    axes = tuple((start + np.arange(count) * step).astype(np.float32)
                 for start, count in zip(origin, shape))
    return axes, origin, step


def carve(axes, step, silhouettes, margin):
    """Sample max projected signed contour distance minus margin on the common grid."""
    field = np.full(tuple(map(len, axes)), -np.inf, dtype=np.float32)
    x, y = axes[0][:, None, None], axes[1][None, :, None]
    for view in silhouettes:
        # Leave space for the margin and an edge crossing between adjacent samples.
        max_step_px = step * np.linalg.norm(view.projection, axis=0).max()
        pad = math.ceil(margin + max_step_px) + GRID_PADDING
        mask = np.pad(view.mask, pad)
        distance = (ndimage.distance_transform_edt(~mask) -
                    ndimage.distance_transform_edt(mask)).astype(np.float32)
        distance -= PIXEL_CENTER * np.sign(distance)
        p, q = view.projection
        u = p[0] * x + p[1] * y + (view.pivot[0] + pad - PIXEL_CENTER)
        v_base = q[0] * x + q[1] * y + (view.pivot[1] + pad - PIXEL_CENTER)
        for start in range(0, len(axes[2]), SAMPLE_SLICE):
            part = slice(start, start + SAMPLE_SLICE)
            v = v_base + q[2] * axes[2][None, None, part]
            coords = np.broadcast_arrays(v, u)
            sampled = ndimage.map_coordinates(distance, coords, order=1, mode="constant",
                                               cval=float(max(distance.shape)))
            np.maximum(field[:, :, part], sampled - margin, out=field[:, :, part])
    return field


def surface_nets(field, origin, step):
    """Average edge crossings per grid cell and triangulate with outward winding."""
    inside = field < 0
    basis = np.eye(3, dtype=int)
    adjacent_cells, crossings = [], []
    for axis in range(3):
        edge, side, top = np.roll(basis, -axis, axis=0)
        lower = np.argwhere(np.diff(inside, axis=axis))
        start = field[tuple(lower.T)]
        end = field[tuple((lower + edge).T)]
        t = start / (start - end)
        points = lower + t[:, None] * edge
        offsets = np.array([-side - top, -top, np.zeros(3, dtype=int), -side])
        cells = lower[:, None, :] + offsets
        backward = start >= 0
        cells[backward] = cells[backward, ::-1]
        adjacent_cells.append(cells.reshape(-1, 3))
        crossings.append(np.repeat(points, 4, axis=0))

    _, indices = np.unique(np.vstack(adjacent_cells), axis=0, return_inverse=True)
    indices = indices.reshape(-1)
    weights = np.bincount(indices)
    coords = np.zeros((len(weights), 3), dtype=np.float64)
    np.add.at(coords, indices, np.vstack(crossings))
    vertices = origin + step * coords / weights[:, None]
    quads = indices.reshape(-1, 4)
    faces = np.vstack((quads[:, (0, 1, 2)], quads[:, (0, 2, 3)]))
    return vertices.astype(np.float32), faces.astype(np.uint32)


def mesh_diagnostics(vertices, faces):
    corners = vertices[faces]
    cross = np.cross(corners[:, 1] - corners[:, 0], corners[:, 2] - corners[:, 0])
    edges = np.vstack((faces[:, (0, 1)], faces[:, (1, 2)], faces[:, (2, 0)]))
    _, incidence = np.unique(np.sort(edges, axis=1), axis=0, return_counts=True)
    return {
        "vertices": len(vertices),
        "triangles": len(faces),
        "degenerate_triangles": int((cross == 0).all(axis=1).sum()),
        "boundary_edges": int((incidence == 1).sum()),
        "non_manifold_edges": int((incidence > 2).sum()),
        "bounds": [vertices.min(axis=0).tolist(), vertices.max(axis=0).tolist()],
    }


def write_mesh(stem, vertices, faces, pose, fit_directions, args):
    with stem.with_suffix(".obj").open("w") as file:
        file.write("# Body-local X right, Y away, Z up. Units: horizontal source pixels.\n")
        np.savetxt(file, vertices, fmt="v %.6f %.6f %.6f")
        np.savetxt(file, faces + 1, fmt="f %d %d %d")
    directions = sorted(pose)
    views = [pose[direction] for direction in directions]
    np.savez_compressed(stem.with_suffix(".npz"), vertices=vertices, faces=faces,
                        directions=np.array(directions, dtype=np.uint8),
                        fit_directions=np.array(fit_directions, dtype=np.uint8),
                        projection=np.stack([view.projection for view in views]),
                        pivots_px=np.stack([view.pivot for view in views]),
                        view_forward=np.stack([view.forward for view in views]),
                        alpha_cutoff=args.alpha, pitch_deg=args.pitch, vertical_scale=args.vertical_scale,
                        azimuth_sign=args.azimuth_sign, azimuth_offset_deg=args.azimuth_offset)


def reconstruct(args):
    poses, states = read_clip(args.manifest, args)
    fit_directions = [direction for direction in NATIVE_DIRECTIONS if direction not in args.exclude_direction]
    slots = sorted(set(args.slot) if args.slot else states)
    invalid_slots = set(slots) - states.keys()
    if invalid_slots:
        raise ValueError(f"unknown frame slots: {sorted(invalid_slots)}")
    eligible = {slot: pose for slot, pose in poses.items() if all(direction in pose for direction in fit_directions)}
    if not eligible:
        raise ValueError(f"no slot contains all fit directions {fit_directions}")
    bounds = (np.array(args.bounds).reshape(2, 3) if args.bounds
              else clip_bounds(list(eligible.values()), fit_directions, args.margin))
    axes, origin, step = grid(bounds, args.resolution)
    if args.out.exists() and (any(args.out.glob("pose-*.*")) or (args.out / "report.json").exists()):
        raise ValueError(f"{args.out}: already contains a reconstruction")
    args.out.mkdir(parents=True, exist_ok=True)

    report = {
        "schema_version": REPORT_VERSION,
        "source_manifest": str(args.manifest.resolve()),
        "fit_directions": fit_directions,
        "alpha_cutoff": args.alpha,
        "margin_px": args.margin,
        "pitch_deg": args.pitch,
        "vertical_scale": args.vertical_scale,
        "azimuth_offset_deg": args.azimuth_offset,
        "azimuth_sign": args.azimuth_sign,
        "grid": {"origin": origin.tolist(), "step": step, "shape": list(map(len, axes))},
        "poses": [],
    }
    for slot in slots:
        statuses = {direction: states[slot].get(direction, "missing") for direction in NATIVE_DIRECTIONS}
        record = {"slot": slot, "views": statuses}
        report["poses"].append(record)
        if slot not in eligible:
            record["status"] = "incomplete"
            continue
        pose = eligible[slot]
        start = perf_counter()
        field = carve(axes, step, [pose[direction] for direction in fit_directions], args.margin)
        inside = field < 0
        if not inside.any():
            record["status"] = "empty"
            continue
        touched = [f"{axis_name}{side}"
                   for axis, axis_name in enumerate("xyz")
                   for index, side in ((0, " min"), (-1, " max"))
                   if inside.take(index, axis=axis).any()]
        if touched:
            record.update(status="truncated", touched_grid_faces=touched)
            continue

        vertices, faces = surface_nets(field, origin, step)
        stem = args.out / f"pose-{slot:03}"
        write_mesh(stem, vertices, faces, pose, fit_directions, args)
        record.update(mesh_diagnostics(vertices, faces))
        record.update(status="ok", mesh=stem.with_suffix(".npz").name,
                      occupied_samples=int(inside.sum()), occupied_components=ndimage.label(inside)[1],
                      seconds=perf_counter() - start)

    (args.out / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    count = sum(record["status"] == "ok" for record in report["poses"])
    print(f"Reconstructed {count}/{len(slots)} poses in {args.out}")
    return 0 if count else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--slot", type=int, action="append", default=[], help="original slot (repeatable)")
    parser.add_argument("--resolution", type=int, default=DEFAULT_RESOLUTION, help="samples on longest grid axis")
    parser.add_argument("--bounds", type=float, nargs=6, metavar=("X0", "Y0", "Z0", "X1", "Y1", "Z1"),
                        help="fixed bounds before padding, in world pixels")
    parser.add_argument("--pitch", type=float, default=RENDERER_PITCH_DEG, help="camera elevation in degrees")
    parser.add_argument("--vertical-scale", type=float, default=RENDERER_VERTICAL_SCALE)
    parser.add_argument("--azimuth-sign", type=int, choices=(-1, 1), default=1)
    parser.add_argument("--azimuth-offset", type=float, default=0.0, help="direction 3 azimuth in degrees")
    parser.add_argument("--alpha", type=int, default=DEFAULT_ALPHA, help="alpha cutoff in [1,255]")
    parser.add_argument("--margin", type=float, default=DEFAULT_MARGIN_PX, help="silhouette tolerance in pixels")
    parser.add_argument("--exclude-direction", type=int, choices=NATIVE_DIRECTIONS, action="append", default=[],
                        help="exclude a native view from fitting (repeatable)")
    args = parser.parse_args()
    if (not MIN_RESOLUTION <= args.resolution <= MAX_RESOLUTION or not 1 <= args.alpha <= 255 or
            not 0 < args.pitch < 90 or not 0 < args.vertical_scale < math.inf or
            not 0 <= args.margin < math.inf or not math.isfinite(args.azimuth_offset)):
        parser.error("invalid resolution, alpha cutoff, pitch, scale, margin or azimuth offset")
    if len(NATIVE_DIRECTIONS) - len(set(args.exclude_direction)) < MIN_FIT_VIEWS:
        parser.error(f"at least {MIN_FIT_VIEWS} fit directions are required")
    if args.bounds and (not all(map(math.isfinite, args.bounds)) or
                        any(lo >= hi for lo, hi in zip(args.bounds[:3], args.bounds[3:]))):
        parser.error("bounds must be finite and increasing along each axis")
    try:
        return reconstruct(args)
    except (OSError, KeyError, TypeError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    raise SystemExit(main())
