#!/usr/bin/env python3
"""Reconnect a separated neutral tail inside retained silhouette evidence."""

import argparse
from pathlib import Path

import numpy as np
from scipy import ndimage, sparse
from scipy.sparse.csgraph import dijkstra
from scipy.spatial import cKDTree

from compare_native_folds import write_json
from hand_proxy import read_json
from leg_proxy import agree_on_point, prepare_body
from reconstruct import NATIVE_DIRECTIONS, surface_nets, write_mesh
from wing_proxy import merge, read_fold


APEX = "tail apex"
MIDDLE = "tail middle"
BASE = "tail base"
BEND = "tail bend"
LANDMARKS = (APEX, MIDDLE, BASE, BEND)
VERTICAL_LIMITS = (4.0, 46.0)
REAR_BASE_OFFSET = 16.0
BASE_HEIGHT = 28.0
GUIDE_RADIUS = 12.0
EXPANDED_RADII = (18.0, 24.0)
TIP_SNAP_LIMIT = 9.0
BASE_SNAP_LIMIT = 14.0
MEDIAL_WEIGHT = 1.0
GUIDE_WEIGHT = 0.06
MAX_DETOUR = 1.9
NARROW_RADIUS = (2.5, 4.5)
WIDE_RADIUS = (4.0, 7.0)


def nearest(points, mask, target, limit):
    indices = np.argwhere(mask)
    if not len(indices):
        return None, None
    samples = points[tuple(indices.T)]
    squared = np.sum((samples - target) ** 2, axis=1)
    closest = int(np.argmin(squared))
    distance = float(np.sqrt(squared[closest]))
    return (tuple(indices[closest]) if distance <= limit else None), distance


def guide_distance(points, knots):
    distances = []
    for first, last in zip(knots[:-1], knots[1:], strict=True):
        edge = last - first
        direction = points - first
        length_sq = edge @ edge
        nearest_on_edge = (np.clip(np.sum(direction * edge, axis=-1) / length_sq, 0.0, 1.0)
                           if length_sq > 0 else np.zeros(points.shape[:-1]))
        distances.append(np.linalg.norm(direction - nearest_on_edge[..., None] * edge, axis=-1))
    return np.minimum.reduce(distances)


def graph_path(domain, cost, start, end):
    nodes = np.argwhere(domain)
    ids = np.full(domain.shape, -1, dtype=np.int32)
    ids[tuple(nodes.T)] = np.arange(len(nodes), dtype=np.int32)
    pairs, weights = [], []
    for axis in range(domain.ndim):
        first = [slice(None)] * domain.ndim
        second = first.copy()
        first[axis] = slice(None, -1)
        second[axis] = slice(1, None)
        first, second = tuple(first), tuple(second)
        edges = domain[first] & domain[second]
        pairs.append(np.column_stack((ids[first][edges], ids[second][edges])))
        weights.append((cost[first][edges] + cost[second][edges]) / 2)
    a, b = np.concatenate(pairs).T
    graph = sparse.csr_matrix((np.concatenate(weights), (a, b)), shape=(len(nodes), len(nodes)))
    source, target = ids[start], ids[end]
    distance, predecessor = dijkstra(graph, directed=False, indices=source, return_predecessors=True)
    if not np.isfinite(distance[target]):
        return None
    route = [target]
    while route[-1] != source:
        route.append(predecessor[route[-1]])
    return tuple(nodes[route].T)


def connected(mask, first, last):
    labels, _ = ndimage.label(mask)
    return bool(labels[first] and labels[first] == labels[last])


def patch_tail(field, evidence, axes, tip, middle=None, base=None, *, wide=False, bend=None, expand=False):
    """Repair one tail attachment while retaining the other occupied regions."""
    if field.shape != evidence.shape or field.shape != tuple(map(len, axes)):
        raise ValueError("the body and evidence fields need the same grid")
    if tip is None:
        return field, {"status": "no_tail_landmark", "voxels_added": 0}
    labels, _ = ndimage.label(field < 0)
    counts = np.bincount(labels.ravel())
    if len(counts) <= 1:
        return field, {"status": "no_body", "voxels_added": 0}
    body_id = np.argmax(counts[1:]) + 1
    step = float(axes[0][1] - axes[0][0])
    if base is None:
        main = np.argwhere(labels == body_id)
        centre = np.median(np.column_stack([axis[i] for axis, i in zip(axes, main.T, strict=True)]), axis=0)
        base = np.array([centre[0], centre[1] + REAR_BASE_OFFSET, BASE_HEIGHT])
    guide = np.array([point for point in (base, bend, middle, tip) if point is not None])
    search_radii = (GUIDE_RADIUS, *EXPANDED_RADII) if expand else (GUIDE_RADIUS,)
    pad = BASE_SNAP_LIMIT + max(search_radii) + max(WIDE_RADIUS) + step
    lo = guide.min(axis=0) - pad
    hi = guide.max(axis=0) + pad
    slices = tuple(slice(*np.searchsorted(axis, (left, right))) for axis, left, right in zip(axes, lo, hi, strict=True))
    points = np.stack(np.meshgrid(*(axis[region] for axis, region in zip(axes, slices, strict=True)),
                                  indexing="ij"), axis=-1)
    current, allowed = field[slices], evidence[slices]
    local_labels = labels[slices]
    vertical = (points[..., 2] >= VERTICAL_LIMITS[0]) & (points[..., 2] <= VERTICAL_LIMITS[1])
    support = (allowed < 0) & vertical
    root, base_error = nearest(points, support & (local_labels == body_id), base, BASE_SNAP_LIMIT)
    apex, tip_error = nearest(points, support, tip, TIP_SNAP_LIMIT)
    details = {"voxels_added": 0, "base_snap_px": base_error, "tip_snap_px": tip_error}
    if root is None:
        return field, {**details, "status": "unsupported_root"}
    if apex is None:
        return field, {**details, "status": "unsupported_tip"}

    apex_id = local_labels[apex]
    if apex_id == body_id:
        return field, {**details, "status": "already_connected"}

    # Leave a one-voxel barrier around every pre-existing unrelated component.
    foreign = (local_labels != 0) & (local_labels != body_id) & (local_labels != apex_id)
    barrier = ndimage.binary_dilation(foreign)
    guide[0], guide[-1] = points[root], points[apex]
    distance = guide_distance(points, guide)
    domain = support & ~barrier
    if not (domain[root] and domain[apex]):
        return field, {**details, "status": "unrelated_component_at_endpoint"}
    inside_depth = ndimage.distance_transform_edt(allowed < 0) * step
    cost = 1.0 + MEDIAL_WEIGHT / (step + inside_depth) + GUIDE_WEIGHT * distance
    route = None
    for guide_limit in search_radii:
        route = graph_path(domain & (distance <= guide_limit), cost, root, apex)
        if route is not None:
            break
    if route is None:
        checks = {"pre_cut": connected(allowed < 0, root, apex),
                  "height_band": connected(support, root, apex),
                  "without_unrelated_components": connected(support & ~barrier, root, apex)}
        return field, {**details, "status": "unsupported_path", "path_checks": checks}
    route_points = points[route]
    route_length = (len(route_points) - 1) * step
    direct = np.linalg.norm(np.diff(guide, axis=0), axis=1).sum()
    if route_length > MAX_DETOUR * max(direct, step):
        return field, {**details, "status": "excessive_detour", "path_px": route_length}

    minimum, maximum = WIDE_RADIUS if wide else NARROW_RADIUS
    radius = np.clip(inside_depth[route] + step / 2, minimum, maximum)
    near = vertical & ~barrier & (distance <= guide_limit + maximum)
    nearest_distance, index = cKDTree(route_points).query(points[near])
    influence = nearest_distance - radius[index]
    update = current.copy()
    update[near] = np.minimum(current[near], np.maximum(allowed[near], influence))
    changed = (update < 0) & ~(current < 0)
    trial = field.copy()
    trial[slices] = update
    relabel, _ = ndimage.label(trial < 0)
    local = relabel[slices]
    root_id = local[root]
    if local[apex] != root_id or (local[foreign] == root_id).any() or not changed.any():
        return field, {**details, "status": "disconnected_or_unrelated_patch"}
    return trial, {
        **details, "status": "repaired", "voxels_added": int(changed.sum()),
        "detached_voxels": int(counts[apex_id]) if apex_id else 0, "path_px": float(route_length),
        "guide_radius_px": guide_limit,
        "route": route_points.tolist(), "base": points[root].tolist(), "tip": points[apex].tolist(),
    }


def tail_tracks(marks, poses, manifest_views, camera, cyclic):
    accepted = {name: {} for name in LANDMARKS}
    decisions = []
    for mark in marks:
        name, slot = mark["name"], mark["slot"]
        if name not in accepted:
            raise ValueError(f"unknown tail landmark {name}")
        pixels = {d: point for d, point in mark["pixels"].items() if int(d) in poses[slot]}
        point, error, agreed = agree_on_point(mark, pixels, manifest_views, camera)
        decisions.append({"name": name, "slot": slot, "considered": sorted(map(int, pixels)),
                          "fit_directions": sorted(map(int, agreed)), "rms_px": error})
        if agreed:
            accepted[name][slot] = point

    slots = list(sorted(poses))
    tracks = []
    for name in LANDMARKS:
        samples = accepted[name]
        if len(samples) < 2:
            tracks.append([samples.get(slot) for slot in slots])
            continue
        keys = sorted(samples)
        components = np.array([samples[slot] for slot in keys]).T
        period = len(slots) if cyclic else None
        values = np.column_stack([np.interp(slots, keys, row, period=period) for row in components])
        # Do not extend an open clip outside its first and last observed anchors.
        tracks.append([value if cyclic or keys[0] <= slot <= keys[-1] else None
                       for slot, value in zip(slots, values, strict=True)])
    return list(zip(*tracks, strict=True)), decisions


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--holdout", type=int, choices=NATIVE_DIRECTIONS, required=True)
    for name in ("manifest", "camera", "hulls", "articulation", "meshes", "marks", "out"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    for name in ("fusion", "hands"):
        parser.add_argument(f"--{name}", type=Path)
    parser.add_argument("--open-clip", action="store_true")
    parser.add_argument("--expand-guide", action="store_true", help="retry a failed route in wider bounded corridors")
    args = parser.parse_args()
    if args.fusion and not args.hands:
        parser.error("--fusion requires the archived hand fit")
    manifest = read_json(args.manifest)
    action = manifest["action"]
    views, calibration, camera, poses, retained, axes, origin, step, margin = read_fold(args, action)
    articulation = read_json(args.articulation)
    if (articulation["fit_directions"] != list(retained) or articulation["action"] != action
            or articulation["package_hash64"] != manifest["package_hash64"]
            or Path(articulation["camera"]).resolve() != args.camera.resolve()):
        raise ValueError("the body control comes from a different action, camera or retained view set")
    fields, centres, evidence, suffixes = prepare_body(args, poses, axes, origin, step, margin)
    track, decisions = tail_tracks(read_json(args.marks), poses, views, calibration, not args.open_clip)
    if not any(cues[0] is not None for cues in track):
        raise ValueError("no retained pose has a triangulated tail apex")
    models = ("bridge", "wide")
    for model in models:
        (args.out / model).mkdir(parents=True, exist_ok=False)
    results = []
    for slot, prior, core, centre, suffix, cues in zip(sorted(poses), fields, evidence, centres, suffixes, track,
                                                       strict=True):
        tip, middle, base, bend = cues
        if base is None:
            base = np.array([centre[0], centre[1] + REAR_BASE_OFFSET, BASE_HEIGHT])
        row = {"slot": slot}
        for model in models:
            candidate, trace = patch_tail(prior, core, axes, tip, middle, base, wide=model == "wide",
                                          bend=bend, expand=args.expand_guide)
            mesh = merge((surface_nets(candidate, origin, step), suffix))
            write_mesh(args.out / model / f"pose-{slot:03}", *mesh, poses[slot], retained, camera)
            row[model] = trace
        results.append(row)
    write_json(args.out / "tail-repair.json", {
        "action": action, "package_hash64": manifest["package_hash64"], "fit_directions": retained,
        "camera": str(args.camera.resolve()), "open_clip": args.open_clip, "landmarks": decisions, "poses": results,
        "expand_guide": args.expand_guide,
    })


if __name__ == "__main__":
    main()
