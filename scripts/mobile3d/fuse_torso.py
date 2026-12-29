#!/usr/bin/env python3
"""Fuse the neutral torso across poses with retained-view coverage protection."""
import argparse
from pathlib import Path

import numpy as np
from scipy import ndimage

from compare_native_folds import write_json
from fit_horse import field_values
from hand_proxy import read_json
from preview import Canvas, rasterize
from reconstruct import NATIVE_DIRECTIONS, surface_nets, write_mesh
from torso_proxy import TRUNK_FADE, TRUNK_Z_MAX, TRUNK_Z_MIN, torso_field, trunk_samples
from wing_articulation import ground_sections
from wing_proxy import core_field, merge, mesh_loss, prepare_views, read_fold


CANONICAL_HALFWIDTH = 72.0
CANONICAL_HALFHEIGHT = 44.0
CONTOUR_CHANGE_LIMIT = 7.0
CONFIDENCE_SIGMA = 5.0
ATTACHMENT_RADIUS = 6.0
ATTACHMENT_FADE = 6.0
TEMPORAL_BLEND = 0.85
RECOVERY_CORE_PX = 0.5
RECOVERY_FADE_PX = 2.5


def sample_field(field, origin, step, points, outside):
    coords = np.moveaxis((points - origin) / step, -1, 0)
    return ndimage.map_coordinates(field, coords, order=1, mode="constant", cval=outside)


def smoothstep(values):
    weight = np.clip(values, 0.0, 1.0)
    return weight * weight * (3.0 - 2.0 * weight)


def canonical_grid(step):
    bounds = np.array((CANONICAL_HALFWIDTH, CANONICAL_HALFWIDTH, CANONICAL_HALFHEIGHT))
    extent = np.ceil(bounds / step).astype(int)
    coords = tuple(np.arange(-count, count + 1) * step for count in extent)
    points = np.stack(np.meshgrid(*coords, indexing="ij"), axis=-1)
    return points, -extent * step


def fuse(fields, centres, origin, step):
    points, local_origin = canonical_grid(step)
    sample = np.stack([sample_field(field, origin, step, points + centre, CONTOUR_CHANGE_LIMIT)
                       for field, centre in zip(fields, centres, strict=True)])
    sample = np.clip(sample, -CONTOUR_CHANGE_LIMIT, CONTOUR_CHANGE_LIMIT)
    median = np.median(sample, axis=0)
    mad = np.median(np.abs(sample - median), axis=0)
    confidence = np.exp(-0.5 * (mad / CONFIDENCE_SIGMA) ** 2)
    return median, confidence, local_origin


def retarget(field, core, centre, canon, axes, step, mounts):
    # Restrict the replacement to cross-sections above the pelvis and below
    # the neck. Use the same signed contour geometry in the protected sockets.
    ix = np.flatnonzero(abs(axes[0] - centre[0]) <= CANONICAL_HALFWIDTH)
    iy = np.flatnonzero(abs(axes[1] - centre[1]) <= CANONICAL_HALFWIDTH)
    iz = np.flatnonzero((axes[2] > TRUNK_Z_MIN) & (axes[2] < TRUNK_Z_MAX))
    band = np.ix_(ix, iy, iz)
    world = np.stack(np.meshgrid(axes[0][ix], axes[1][iy], axes[2][iz], indexing="ij"), axis=-1)
    local = world - centre
    median, confidence, local_origin = canon
    reference = sample_field(median, local_origin, step, local, CONTOUR_CHANGE_LIMIT)
    confidence = sample_field(confidence, local_origin, step, local, 0.0)
    vertical_fade = np.minimum(world[..., 2] - TRUNK_Z_MIN, TRUNK_Z_MAX - world[..., 2])
    mount_dist = np.min(np.linalg.norm(world[..., None, :] - mounts, axis=-1), axis=-1)
    weight = (TEMPORAL_BLEND * confidence * smoothstep(vertical_fade / TRUNK_FADE)
              * smoothstep((mount_dist - ATTACHMENT_RADIUS) / ATTACHMENT_FADE))
    old = field[band]
    delta = np.clip(reference - old, -CONTOUR_CHANGE_LIMIT, CONTOUR_CHANGE_LIMIT)
    result = field.copy()
    result[band] = np.maximum(core[band], old + weight * delta)
    return result, band, world


def keep_observed_foreground(original, trimmed, band, world, posed, old_torso, new_torso, suffix):
    """Reduce cuts whose retained-view projections lost source foreground."""
    weight = np.zeros(world.shape[:-1])
    for view in posed.values():
        canvas = Canvas(np.zeros(2), view.mask.shape[::-1])

        def silhouette(mesh):
            return rasterize(mesh[0] @ view.projection.T + view.pivot, mesh[1], canvas)

        lost = view.mask & silhouette(old_torso) & ~(silhouette(new_torso) | silhouette(suffix))
        if not lost.any():
            continue
        distance = ndimage.distance_transform_edt(~lost)
        px = world @ view.projection.T + view.pivot - 0.5
        screen = np.moveaxis(px[..., ::-1], -1, 0)
        separation = ndimage.map_coordinates(distance, screen, order=1, mode="constant",
                                              cval=RECOVERY_CORE_PX + RECOVERY_FADE_PX)
        weight = np.maximum(weight, 1.0 - smoothstep((separation - RECOVERY_CORE_PX) / RECOVERY_FADE_PX))
    after = trimmed[band]
    trimmed[band] = after - np.maximum(0.0, after - original[band]) * weight


def protected_field(original, core, centre, canonical, axes, step, origin, mounts, posed, old_torso, suffix):
    field, band, world = retarget(original, core, centre, canonical, axes, step, mounts)
    keep_observed_foreground(original, field, band, world, posed, old_torso, surface_nets(field, origin, step), suffix)
    return field


def read_suffix(archive_path, torso):
    with np.load(archive_path) as data:
        vertices, faces = data["vertices"], data["faces"]
    count = len(torso[0])
    if not (np.array_equal(vertices[:count], torso[0]) and np.array_equal(faces[:len(torso[1])], torso[1])):
        raise ValueError(f"{archive_path}: retained-view torso did not replay exactly")
    suffix = vertices[count:], faces[len(torso[1]):]
    if np.any(suffix[1] < count):
        raise ValueError(f"{archive_path}: some appendage faces share torso indices")
    return (vertices, faces), (suffix[0], suffix[1] - count)


def run(args):
    record = read_json(args.articulation)
    hands = read_json(args.hands)
    action = record["action"]
    _, _, camera, poses, retained, axes, origin, step, margin = read_fold(args, action)
    slots = sorted(poses)
    if hands["dimensions"] != record["dimensions"] or not all(
        data["action"] == action and data["fit_directions"] == list(retained)
        and Path(data["camera"]).resolve() == args.camera.resolve()
        and [row["slot"] for row in data["poses"]] == slots
        for data in (hands, record)
    ):
        raise ValueError("the archived hand/wing fit does not match the retained torso inputs")

    cores, fields, centres, mounts, suffixes, originals = [], [], [], [], [], []
    for slot, wing_pose, hand_pose in zip(slots, record["poses"], hands["poses"], strict=True):
        core = core_field(poses[slot], axes, step, margin)
        _, centre = trunk_samples(core, axes)
        field = torso_field(core, axes, centre, record["dimensions"]["torso_shape"])
        arms = np.array(hand_pose["refitted"])[:, 0]
        wing_roots = np.array(wing_pose["seated_joints"])[:, 0]
        occupied_mounts = np.concatenate((arms, wing_roots))
        if (field_values(field, occupied_mounts, origin, step) >= 0).any():
            raise ValueError(f"pose {slot}: a mount lies outside the original torso")
        original, suffix = read_suffix(args.meshes / f"pose-{slot:03}.npz", surface_nets(field, origin, step))
        cores.append(core)
        fields.append(field)
        centres.append(centre)
        mounts.append(occupied_mounts)
        suffixes.append(suffix)
        originals.append(original)

    args.out.mkdir(parents=True, exist_ok=False)
    canonical = fuse(fields, centres, origin, step)
    validated = []
    for i, slot in enumerate(slots):
        old_torso = surface_nets(fields[i], origin, step)
        field = protected_field(fields[i], cores[i], centres[i], canonical, axes, step, origin, mounts[i],
                                poses[slot], old_torso, suffixes[i])
        mount_before = field_values(fields[i], mounts[i], origin, step)
        mount_after = field_values(field, mounts[i], origin, step)
        if not np.array_equal(mount_before, mount_after):
            raise ValueError(f"pose {slot}: shared torso changed a mount's contour field")
        torso = surface_nets(field, origin, step)
        model = merge((torso, suffixes[i]))
        if not np.array_equal(ground_sections(model), ground_sections(originals[i])):
            raise ValueError(f"pose {slot}: shared torso changed the ground sections")
        write_mesh(args.out / f"pose-{slot:03}", *model, poses[slot], retained, camera)

        targets = prepare_views(poses[slot], suffixes[i])
        source_inside = fields[i] < 0
        target_inside = field < 0
        validated.append({"slot": slot, "centre": centres[i].tolist(), "protected_mounts": len(mount_before),
                          "added_samples": int(np.count_nonzero(target_inside & ~source_inside)),
                          "removed_samples": int(np.count_nonzero(source_inside & ~target_inside)),
                          "retained_loss_before": mesh_loss(old_torso, targets),
                          "retained_loss_after": mesh_loss(torso, targets)})
    write_json(args.out / "torso-fusion.json", {
        "fit_directions": retained, "action": action, "source": str(args.manifest.resolve()),
        "camera": str(args.camera.resolve()), "reference_meshes": str(args.meshes.resolve()), "poses": validated,
    })


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--holdout", type=int, choices=NATIVE_DIRECTIONS, required=True)
    for name in ("manifest", "camera", "hulls", "articulation", "hands", "meshes", "out"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    run(parser.parse_args())


if __name__ == "__main__":
    main()
