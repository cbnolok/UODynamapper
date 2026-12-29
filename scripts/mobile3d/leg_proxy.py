#!/usr/bin/env python3
"""Fit neutral articulated legs and rebuild the lower body on retained views."""

import argparse
from itertools import combinations
from pathlib import Path

import numpy as np
from scipy import ndimage
from scipy.optimize import least_squares

from compare_native_folds import write_json
from fit_horse import field_values
from fuse_torso import fuse, keep_observed_foreground, protected_field, read_suffix, smoothstep
from hand_proxy import read_json, refit_side, seated_cells
from reconstruct import NATIVE_DIRECTIONS, surface_nets, write_mesh
from torso_proxy import torso_field, trunk_samples
from wing_proxy import SIDES, core_field, descend, line_fit, merge, mesh_loss, prepare_views, read_fold


JOINTS = ("hip", "knee", "ankle", "toe")
JOINT_WEIGHTS = (0.50, 0.85, 1.35, 1.10)
SINGLE_VIEW_WEIGHT = 0.35
TRACK_WEIGHT = 0.5
DEFAULT_LENGTHS = np.array([16., 18., 10.])
LENGTH_LIMITS = np.array([[8., 7., 4.], [34., 30., 23.]])
HIP_LATERAL = 12.0
HIP_HEIGHT = 34.0
KNEE_FORWARD = 4.0
KNEE_RATIO = 0.47
FOOT_FORWARD = 9.0
FOOT_DROP = 3.0
RADIUS_START = np.array([8.5, 6.5, 4.0, 6.0, 3.6])
RADIUS_BOUNDS = np.array([[5., 3.5, 2.0, 3.5, 2.0], [13.5, 10.5, 7.0, 11., 6.5]])
RADIUS_STEPS = (2.5, 1.25)
RADIUS_TETHER = 0.010
HEEL_LENGTH_RATIO = 0.30
INSTEP_THICKNESS_RATIO = 0.85
SOLE_RADIUS_RATIO = 0.46
MIN_LATERAL_NORM = 0.05
MIN_FOOT_SPAN = 1e-6
CLEARANCE = 5.0
PATCH_UPPER_Z = 46.0
PATCH_FADE = 6.0
CUT_BELOW_HIP = 5.0
JOIN_RADIUS = 3.0
RETAINED_CONTOUR_MARGIN = 1.0
UP_AXIS = np.array([0., 0., 1.])
MIDFOOT = 0.6
SCAN_INTERVAL = 0.5
SCAN_LIMIT_PX = 22.0
MIN_TRACE_PX = 3.0
MAX_TRACE_PX = 16.0
MAX_WIDTH_RATIO = 2.5
MIN_GUIDE_LENGTH_PX = 5.0
FOOT_SIZE_PRIOR = 0.1



def agree_on_point(mark, pixels, manifest_views, camera):
    """Keep the largest consistent subset of native observations for one joint."""
    for count in range(len(pixels), 1, -1):
        accepted = []
        for directions in combinations(pixels, count):
            candidate = {direction: pixels[direction] for direction in directions}
            point, error, valid = line_fit({**mark, "pixels": candidate}, manifest_views, camera)
            if valid:
                accepted.append((point, error, candidate))
        if accepted:
            return min(accepted, key=lambda row: row[1])
    return None, None, {}


def collect_tracks(marks, poses, manifest_views, camera):
    indices = {f"{side} leg {joint}": (si, ji)
               for si, side in enumerate(SIDES) for ji, joint in enumerate(JOINTS)}
    tracks = [[{} for _ in JOINTS] for _ in SIDES]
    observations = [[] for _ in SIDES]
    decisions = []
    manual = {(row["slot"], row["name"]) for row in marks if not row.get("tracked")}
    for mark in marks:
        slot, name = mark["slot"], mark["name"]
        tracked = mark.get("tracked", False)
        if tracked and (slot, name) in manual:
            continue
        side, joint = indices[name]
        pixels = {d: point for d, point in mark["pixels"].items() if int(d) in poses[slot]}
        record = {"slot": slot, "name": name, "retained": sorted(map(int, pixels)), "tracked": tracked}
        if len(pixels) >= 2:
            point, error, pixels = agree_on_point(mark, pixels, manifest_views, camera)
            record.update(rms_px=error, accepted=sorted(map(int, pixels)))
            if pixels:
                tracks[side][joint][slot] = point
        decisions.append(record)
        weight = JOINT_WEIGHTS[joint] * (1 if len(pixels) >= 2 else SINGLE_VIEW_WEIGHT)
        if tracked:
            weight *= TRACK_WEIGHT
        for direction, pixel in pixels.items():
            view = poses[slot][int(direction)]
            observations[side].append((slot, joint, view.projection, np.subtract(pixel, view.pivot), weight))
    return tracks, observations, decisions


def interpolate(samples, fallback, cyclic):
    if not samples:
        return fallback
    slots = sorted(samples)
    residual = np.stack([samples[slot] - fallback[slot] for slot in slots])
    period = len(fallback) if cyclic else None
    clock = np.arange(len(fallback))
    return fallback + np.column_stack([np.interp(clock, slots, values, period=period) for values in residual.T])


def seed_tracks(by_side, centres, cyclic):
    seeds, length_samples = [], [[], [], []]
    for sign, tracks in zip((-1, 1), by_side, strict=True):
        hips, knees, ankles, toes = tracks
        hip = centres.copy()
        hip[:, 0] += sign * HIP_LATERAL
        hip[:, 2] = HIP_HEIGHT
        hip = interpolate(hips, hip, cyclic)
        if not ankles:
            raise ValueError(f"{SIDES[len(seeds)]} leg needs a triangulated ankle in at least one retained pose")
        ankle = interpolate(ankles, hip - UP_AXIS * DEFAULT_LENGTHS[:2].sum(), cyclic)
        bend = hip + KNEE_RATIO * (ankle - hip) + [0.0, -KNEE_FORWARD, 0.0]
        knee = interpolate(knees, bend, cyclic)
        toe = interpolate(toes, ankle + [0.0, -FOOT_FORWARD, -FOOT_DROP], cyclic)
        seeds.append(np.stack((hip, knee, ankle, toe), axis=1))
        for index, (first, second) in enumerate(zip(tracks[:-1], tracks[1:], strict=True)):
            length_samples[index].extend(np.linalg.norm(first[slot] - second[slot])
                                         for slot in first.keys() & second.keys())
    lengths = [np.median(values) if values else guess for values, guess in zip(length_samples, DEFAULT_LENGTHS)]
    return np.stack(seeds, axis=1), np.clip(lengths, *LENGTH_LIMITS), list(map(len, length_samples))


def fit_leg_poses(marks, poses, manifest_views, calibration, fields, centres, origin, step, cyclic, fixed=None):
    tracks, observations, decisions = collect_tracks(marks, poses, manifest_views, calibration)
    seeds, learned, counts = seed_tracks(tracks, np.asarray(centres), cyclic)
    lengths = learned if fixed is None else np.asarray(fixed)
    cells = [seated_cells(field, joints[:, 0], origin, step) for field, joints in zip(fields, seeds, strict=True)]
    lower, upper = np.moveaxis(np.asarray(cells), 1, 0)
    fitted = [refit_side(seeds[:, side], lengths, lower[:, side], upper[:, side], rows, cyclic)
              for side, rows in enumerate(observations)]
    result = np.stack([points for points, _ in fitted], axis=1)
    if not np.allclose(np.linalg.norm(np.diff(result, axis=2), axis=-1), lengths):
        raise ValueError("the leg fit changed a fixed length")
    hip_field = np.stack([field_values(field, joints[:, 0], origin, step)
                          for field, joints in zip(fields, result, strict=True)])
    if (hip_field >= 0).any():
        raise ValueError("an articulated hip lies outside the retained body")
    return result, {
        "seed_joints": seeds.tolist(), "lengths": lengths.tolist(), "length_samples": counts,
        "decisions": decisions, "solver": [stats for _, stats in fitted], "hip_field": hip_field.tolist(),
    }


def tapered_segment(points, start, end, lower, upper):
    axis = end - start
    delta = points - start
    position = np.clip(np.sum(delta * axis, axis=-1) / (axis @ axis), 0.0, 1.0)
    return np.linalg.norm(delta - position[..., None] * axis, axis=-1) - (lower + (upper - lower) * position)


def foot_shape(ankle, toe, width, thickness, rounded=False):
    if rounded:
        # The ankle center sits above the continuation of the foot.
        instep = ankle - UP_AXIS * (INSTEP_THICKNESS_RATIO * thickness)
        if np.linalg.norm(toe - instep) > MIN_FOOT_SPAN:
            ankle = instep
    axis = toe - ankle
    length = np.linalg.norm(axis)
    forward = axis / length
    lateral = np.cross(forward, UP_AXIS)
    if np.linalg.norm(lateral) < MIN_LATERAL_NORM:
        lateral = np.cross(forward, [0.0, 1.0, 0.0])
    lateral /= np.linalg.norm(lateral)
    up = np.cross(lateral, forward)
    heel = ankle - HEEL_LENGTH_RATIO * axis
    return (heel + toe) / 2, np.column_stack((forward, lateral, up)), np.array([np.linalg.norm(toe - heel) / 2,
                                                                             width, thickness])


def signed_leg(points, joints, radii, rounded=False):
    hip, knee, ankle, toe = joints
    thigh, joint, shank, foot_width, foot_thickness = radii
    upper = tapered_segment(points, hip, knee, thigh, joint)
    lower = tapered_segment(points, knee, ankle, joint, shank)
    centre, basis, size = foot_shape(ankle, toe, foot_width, foot_thickness, rounded)
    local = (points - centre) @ basis
    if rounded:
        fillet = SOLE_RADIUS_RATIO * size.min()
        offset = abs(local) - size + fillet
        foot = np.linalg.norm(np.maximum(offset, 0), axis=-1) + np.minimum(offset.max(axis=-1), 0) - fillet
    else:
        foot = (np.linalg.norm(local / size, axis=-1) - 1) * size.min()
    return np.minimum(np.minimum(upper, lower), foot)


def leg_field(axes, joints, radii, rounded=False):
    """Signed field of the paired tapered legs and oriented neutral feet."""
    points = np.stack(np.meshgrid(*axes, indexing="ij"), axis=-1)
    return np.minimum(*(signed_leg(points, side, radii, rounded) for side in joints))


def patch_grid(axes, joints, padding):
    lo = joints.reshape(-1, 3).min(axis=0) - padding
    hi = joints.reshape(-1, 3).max(axis=0) + padding
    hi[2] = min(hi[2], PATCH_UPPER_Z)
    slices = tuple(slice(*np.searchsorted(axis, (a, b))) for axis, a, b in zip(axes, lo, hi, strict=True))
    points = np.stack(np.meshgrid(*(axis[part] for axis, part in zip(axes, slices, strict=True)), indexing="ij"),
                      axis=-1)
    return slices, points


def cut_legs(field, bounds, points, joints):
    raw = field.copy()
    pocket = np.minimum(*(np.maximum(signed_leg(points, side, RADIUS_START) - CLEARANCE,
                                      points[..., 2] - side[0, 2] + CUT_BELOW_HIP) for side in joints))
    cut = np.maximum(raw[bounds], -pocket)
    fade = smoothstep((PATCH_UPPER_Z - points[..., 2]) / PATCH_FADE)
    raw[bounds] += fade * (cut - raw[bounds])
    return raw


def patch_legs(original, cut, hull, bounds, points, joints, radii, protect, rounded):
    model = cut.copy()
    old = model[bounds]
    parts = np.minimum(*(signed_leg(points, side, radii, rounded) for side in joints))
    if protect:
        parts = np.maximum(parts, hull[bounds] - RETAINED_CONTOUR_MARGIN)
    blend = np.maximum(JOIN_RADIUS - abs(old - parts), 0) / JOIN_RADIUS
    replacement = np.minimum(old, parts) - JOIN_RADIUS / 4 * blend ** 2
    fade = smoothstep((PATCH_UPPER_Z - points[..., 2]) / PATCH_FADE)
    model[bounds] = original[bounds] + fade * (replacement - original[bounds])
    return model


def suggest_radii(joints, axes, step, views, rounded):
    clips = []
    padding = RADIUS_BOUNDS[1].max() + JOIN_RADIUS + 2 * step
    for pose in joints:
        low = pose.reshape(-1, 3).min(axis=0) - padding
        high = pose.reshape(-1, 3).max(axis=0) + padding
        crop = tuple(axis[(axis >= lo) & (axis <= hi)] for axis, lo, hi in zip(axes, low, high, strict=True))
        clips.append((crop, np.array([axis[0] for axis in crop])))

    def loss(shape):
        if not shape[0] >= shape[1] >= shape[2]:
            return np.inf
        residual = [mesh_loss(surface_nets(leg_field(crop, pose, shape, rounded), origin, step), target)
                    for (crop, origin), pose, target in zip(clips, joints, views, strict=True)]
        return float(np.mean(residual) + RADIUS_TETHER * np.mean((shape / RADIUS_START - 1) ** 2))

    return descend(RADIUS_START, *RADIUS_BOUNDS, RADIUS_STEPS, loss)


def support_widths(mask, ankle, toe):
    screen = np.subtract(toe, ankle)
    length = np.linalg.norm(screen)
    if length < MIN_GUIDE_LENGTH_PX:
        return None
    normal = np.array([-screen[1], screen[0]]) / length
    mid = ankle + MIDFOOT * screen
    alpha = mask.astype(float)
    if ndimage.map_coordinates(alpha, (mid - 0.5)[::-1, None], order=1)[0] < 0.5:
        return None
    clock = np.arange(SCAN_INTERVAL, SCAN_LIMIT_PX + SCAN_INTERVAL, SCAN_INTERVAL)
    widths = []
    for sign in (-1, 1):
        trace = mid + sign * clock[:, None] * normal
        pixels = ndimage.map_coordinates(alpha, (trace - 0.5)[:, ::-1].T, order=1)
        ends = np.flatnonzero(pixels < 0.5)
        if not len(ends):
            return None
        widths.append(clock[ends[0]])
    if (min(widths) < MIN_TRACE_PX or max(widths) > MAX_TRACE_PX
            or max(widths) / min(widths) > MAX_WIDTH_RATIO):
        return None
    return normal, sum(widths)


def measure_foot_width(poses, marks, joints, radii):
    observations = []
    locations = {(row["slot"], row["name"]): row["pixels"] for row in marks}
    for slot, pose in poses.items():
        for side, label in enumerate(SIDES):
            ankle = locations.get((slot, f"{label} leg ankle"), {})
            toe = locations.get((slot, f"{label} leg toe"), {})
            for facing, view in pose.items():
                direction = str(facing)
                if direction not in ankle or direction not in toe:
                    continue
                measurement = support_widths(view.mask, ankle[direction], toe[direction])
                if measurement is None:
                    continue
                across, width = measurement
                observations.append((slot, side, facing, across @ view.projection, width))
    if not observations:
        return radii, {"observations": [], "before_rms_px": None, "after_rms_px": None}

    def predictions(sizes):
        widths = []
        for slot, side, facing, row, reference in observations:
            _, basis, size = foot_shape(*joints[slot, side, 2:], *sizes, rounded=True)
            fillet = SOLE_RADIUS_RATIO * size.min()
            width = (abs(row @ basis) @ (size - fillet) + fillet * np.linalg.norm(row)) * 2
            widths.append(width)
        return np.array(widths)

    initial = np.asarray(radii[-2:])
    reference = np.array([row[-1] for row in observations])
    fit = least_squares(lambda size: np.r_[predictions(size) - reference, FOOT_SIZE_PRIOR * (size - initial)], initial,
                        bounds=(RADIUS_BOUNDS[0, -2:], RADIUS_BOUNDS[1, -2:]), loss="soft_l1", f_scale=2.0)
    if not fit.success:
        raise ValueError("fit of transverse foot dimensions did not converge")
    return np.r_[radii[:3], fit.x], {"observations": [
        {"slot": slot, "side": SIDES[side], "direction": facing, "width_px": width}
        for slot, side, facing, _, width in observations],
        "before_rms_px": float(np.sqrt(np.mean((predictions(initial) - reference) ** 2))),
        "after_rms_px": float(np.sqrt(np.mean((predictions(fit.x) - reference) ** 2)))}


def prepare_body(args, poses, axes, origin, step, margin):
    record = read_json(args.articulation)
    shape = record["dimensions"]["torso_shape"]
    slots = sorted(poses)
    cores, fields, centres = [], [], []
    for slot in slots:
        core = core_field(poses[slot], axes, step, margin)
        _, centre = trunk_samples(core, axes)
        cores.append(core)
        fields.append(torso_field(core, axes, centre, shape))
        centres.append(centre)
    if args.fusion:
        fused = read_json(args.fusion)
        if (fused["action"] != record["action"] or fused["fit_directions"] != record["fit_directions"]
                or Path(fused["camera"]).resolve() != args.camera.resolve()
                or Path(fused["source"]).resolve() != args.manifest.resolve()):
            raise ValueError("the fused torso comes from a different action or fold")
        reference = Path(fused["reference_meshes"])
        hands = read_json(args.hands)
        if (hands["action"] != record["action"] or hands["fit_directions"] != record["fit_directions"]
                or hands["dimensions"] != record["dimensions"]):
            raise ValueError("the hand fit does not match the fused torso and wing mounts")
        canonical = fuse(fields, centres, origin, step)
    else:
        reference = args.meshes
    suffixes = []
    for slot in slots:
        file = f"pose-{slot:03}.npz"
        torso = surface_nets(fields[slot], origin, step)
        _, suffix = read_suffix(reference / file, torso)
        if args.fusion:
            mounts = np.concatenate((np.array(hands["poses"][slot]["refitted"])[:, 0],
                                     np.array(record["poses"][slot]["seated_joints"])[:, 0]))
            fields[slot] = protected_field(fields[slot], cores[slot], centres[slot], canonical, axes, step, origin,
                                           mounts, poses[slot], torso, suffix)
            fused_mesh = surface_nets(fields[slot], origin, step)
            replayed, _ = read_suffix(args.meshes / file, fused_mesh)
            expected = merge((fused_mesh, suffix))
            if not all(np.array_equal(a, b) for a, b in zip(replayed, expected, strict=True)):
                raise ValueError(f"pose {slot}: fused-body control failed to replay")
        suffixes.append(suffix)
    return fields, centres, cores, suffixes


def run(args):
    manifest = read_json(args.manifest)
    action = manifest["action"]
    views, calibration, camera, poses, retained, axes, origin, step, margin = read_fold(args, action)
    articulation = read_json(args.articulation)
    if (articulation["fit_directions"] != list(retained) or articulation["action"] != action
            or articulation["package_hash64"] != manifest["package_hash64"]
            or Path(articulation["camera"]).resolve() != args.camera.resolve()):
        raise ValueError("the body control comes from a different action, camera or retained view set")
    frozen = read_json(args.freeze) if args.freeze else None
    if frozen and (frozen["action"] == action or frozen["fit_directions"] != list(retained)
                   or frozen["package_hash64"] != manifest["package_hash64"]
                   or frozen.get("rounded_sole", False) != args.rounded_sole
                   or Path(frozen["camera"]).resolve() != args.camera.resolve()):
        raise ValueError("frozen proportions require a distinct action from the same package and camera")
    fields, centres, cores, suffixes = prepare_body(args, poses, axes, origin, step, margin)
    marks = read_json(args.marks)
    joints, report = fit_leg_poses(marks, poses, views, calibration, fields, centres, origin, step,
                                   not args.open_clip, frozen["lengths"] if frozen else None)
    boxes = []
    targets = []
    padding = RADIUS_BOUNDS[1].max() + CLEARANCE + JOIN_RADIUS + 2 * step
    for slot, leg, body, suffix in zip(sorted(poses), joints, fields, suffixes, strict=True):
        bounds, points = patch_grid(axes, leg, padding)
        cut = cut_legs(body, bounds, points, leg)
        context = merge((surface_nets(cut, origin, step), suffix))
        targets.append(prepare_views(poses[slot], context))
        boxes.append((bounds, points, cut))
    radii = suggest_radii(joints, axes, step, targets, args.rounded_sole) if not frozen else np.asarray(frozen["radii"])
    foot_width_fit = None
    if args.measure_feet:
        radii, foot_width_fit = measure_foot_width(poses, marks, joints, radii)
    kinds = ("cut", "replacement", "supported")
    for kind in kinds:
        (args.out / kind).mkdir(parents=True, exist_ok=False)
    details = []
    for slot, (bounds, points, cut) in enumerate(boxes):
        field, suffix = fields[slot], suffixes[slot]
        original = surface_nets(field, origin, step)
        replacement = patch_legs(field, cut, cores[slot], bounds, points, joints[slot], radii,
                                 protect=False, rounded=args.rounded_sole)
        supported = patch_legs(field, cut, cores[slot], bounds, points, joints[slot], radii,
                               protect=True, rounded=args.rounded_sole)
        keep_observed_foreground(field, supported, bounds, points, poses[slot], original,
                                 surface_nets(supported, origin, step), suffix)
        details.append({"slot": slot, "joints": joints[slot].tolist()})
        for kind, variant in zip(kinds, (cut, replacement, supported), strict=True):
            upper = axes[2] >= PATCH_UPPER_Z
            if not np.array_equal(field[..., upper], variant[..., upper]):
                raise ValueError(f"pose {slot}: {kind} changes the upper-body field")
            mesh = merge((surface_nets(variant, origin, step), suffix))
            write_mesh(args.out / kind / f"pose-{slot:03}", *mesh, poses[slot], retained, camera)
    write_json(args.out / "legs.json", {
        **report, "radii": radii.tolist(), "poses": details, "action": action,
        "fit_directions": retained, "camera": str(args.camera.resolve()), "package_hash64": manifest["package_hash64"],
        "freeze": str(args.freeze.resolve()) if frozen else None, "open_clip": args.open_clip,
        "rounded_sole": args.rounded_sole, "foot_width_fit": foot_width_fit,
    })


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--holdout", type=int, choices=NATIVE_DIRECTIONS, required=True)
    for name in ("manifest", "camera", "hulls", "articulation", "meshes", "marks", "out"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    parser.add_argument("--hands", type=Path)
    parser.add_argument("--fusion", type=Path)
    parser.add_argument("--freeze", type=Path)
    parser.add_argument("--open-clip", action="store_true")
    parser.add_argument("--rounded-sole", action="store_true", help="use a flat-bottomed rounded foot shell")
    parser.add_argument("--measure-feet", action="store_true", help="fit widths from retained native cross-sections")
    args = parser.parse_args()
    if args.measure_feet and (args.freeze or not args.rounded_sole):
        parser.error("--measure-feet needs --rounded-sole and an unfrozen fit")
    if args.fusion and not args.hands:
        parser.error("--fusion requires the archived hand fit")
    run(args)


if __name__ == "__main__":
    main()
