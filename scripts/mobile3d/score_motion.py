#!/usr/bin/env python3
"""Test RIFE motion in held-out native views using manually matched landmarks.

Each landmark JSON record has name, first_slot, next_slot, and pixels.
The pixels map direction to [first_crop_xy, next_crop_xy] in PNG edge coordinates.
The second landmark is used for scoring, never for finding the RIFE match.
"""

import argparse
import json
from pathlib import Path

import numpy as np
from PIL import Image
from scipy import ndimage

from reconstruct import DEGREES_PER_DIRECTION, camera


MIN_ALPHA = 0.5
SAMPLE_RADIUS_PX = 2.5
MAX_MOTION_SPREAD_PX = 2.5
MIN_SAMPLES = 3
MAX_CONDITION = 8.0
PLANES = 5


def frame_pixels(source, view, slot):
    frame = next((record for record in view["slots"] if record["slot"] == slot), None)
    if not frame or frame["status"] != "present":
        raise ValueError(f"direction {view['direction']} lacks source slot {slot}")
    pivot = np.subtract(frame["anchor_px"], view["offset_px"])
    with Image.open(source / frame["png"]) as sprite:
        coverage = np.asarray(sprite.getchannel("A"), dtype=float) / 255
    return pivot, coverage


def coverage_at(alpha, pixels):
    # PNG half-integer centers correspond to integer array coordinates.
    return ndimage.map_coordinates(alpha, pixels[..., ::-1].reshape(-1, 2).T - 0.5,
                                   order=1, mode="constant", cval=0).reshape(pixels.shape[:-1])


def correspondences(directory, view, pair, first, second):
    width, height = view["size"]
    planes = np.fromfile(directory / pair["planes"], dtype="<f4").reshape(PLANES, height, width)
    first_flow = planes[:2].transpose(1, 2, 0)
    next_flow = planes[2:4].transpose(1, 2, 0)
    yy, xx = np.indices((height, width))
    center = np.stack((xx, yy), axis=-1) + 0.5 + view["origin_px"]
    p0, p1 = center + first_flow, center + next_flow
    keep = ((planes[4] >= MIN_ALPHA) &
            (coverage_at(first[1], p0 + first[0]) >= MIN_ALPHA) &
            (coverage_at(second[1], p1 + second[0]) >= MIN_ALPHA))
    return p0[keep], (p1 - p0)[keep]


def observed_flow(point, samples, displacements):
    nearby = np.linalg.norm(samples - point, axis=1) < SAMPLE_RADIUS_PX
    points = displacements[nearby]
    count = len(points)
    if count < MIN_SAMPLES:
        return None, count, None
    delta = np.median(points, axis=0)
    spread = float(np.sqrt(np.mean(np.sum((points - delta) ** 2, axis=1))))
    return delta if spread <= MAX_MOTION_SPREAD_PX else None, count, spread


def movement(projections, vectors):
    if len(vectors) < 2:
        return None
    result, _, rank, singular = np.linalg.lstsq(np.vstack(projections), np.concatenate(vectors), rcond=None)
    return result if rank == 3 and singular[0] <= MAX_CONDITION * singular[-1] else None


def motion_report(manifest_file, calibration_file, landmarks_file):
    flow = json.loads(manifest_file.read_text())
    if flow["schema_version"] != 1:
        raise ValueError("unsupported motion manifest")
    source = Path(flow["source_manifest"])
    sprite = json.loads(source.read_text())
    calibration = json.loads(calibration_file.read_text())
    sprites = {view["direction"]: view for view in sprite["views"]}
    views = {view["direction"]: view for view in flow["views"]}
    pairs = {(view["direction"], pair["first_slot"], pair["next_slot"]): pair
             for view in views.values() for pair in view["pairs"]}
    matches = json.loads(landmarks_file.read_text())
    cache = {}
    rows = []
    for match in matches:
        projections, observed, reference, reliability = {}, {}, {}, {}
        for key, (start, end) in match["pixels"].items():
            direction = int(key)
            first_slot, next_slot = match["first_slot"], match["next_slot"]
            token = (direction, first_slot, next_slot)
            view = sprites[direction]
            angle = DEGREES_PER_DIRECTION * view["azimuth_step"]
            projections[direction], _ = camera(angle, calibration["pitch_degrees"], calibration["vertical_scale"])
            if token not in cache:
                first = frame_pixels(source.parent, view, first_slot)
                second = frame_pixels(source.parent, view, next_slot)
                samples, delta = correspondences(manifest_file.parent, views[direction], pairs[token], first, second)
                cache[token] = first[0], second[0], samples, delta
            first_pivot, next_pivot, samples, delta = cache[token]
            point = np.subtract(start, first_pivot)
            reference[direction] = np.subtract(end, next_pivot) - point
            fit, count, spread = observed_flow(point, samples, delta)
            if fit is not None:
                observed[direction] = fit
            reliability[direction] = {
                "samples": count, "spread_px": spread, "rife_delta_px": None if fit is None else fit.tolist(),
                "reference_delta_px": reference[direction].tolist(),
            }

        errors = []
        for held, actual in reference.items():
            inputs = [d for d in observed if d != held]
            training = [projections[d] for d in inputs]
            predicted = movement(training, [observed[d] for d in inputs])
            # Use the same directions for the manual control and the flow estimate.
            manual = movement(training, [reference[d] for d in inputs])
            if predicted is None or manual is None:
                continue
            project = projections[held]
            errors.append({
                "held_out_direction": held, "fit_directions": inputs,
                "rife_error_px": float(np.linalg.norm(project @ predicted - actual)),
                "stationary_error_px": float(np.linalg.norm(actual)),
                "manual_error_px": float(np.linalg.norm(project @ manual - actual)),
            })
        rows.append({"name": match["name"], "first_slot": match["first_slot"], "next_slot": match["next_slot"],
                     "samples_by_direction": reliability, "holdouts": errors})
    return {"body": sprite["body"], "action": sprite["action"], "adapter": flow["adapter"],
            "correspondence_radius_px": SAMPLE_RADIUS_PX, "landmarks": rows}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("flow_manifest", type=Path)
    parser.add_argument("calibration", type=Path)
    parser.add_argument("landmarks", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    try:
        report = motion_report(args.flow_manifest, args.calibration, args.landmarks)
        args.out.write_text(json.dumps(report, indent=2, allow_nan=False) + "\n")
    except (OSError, KeyError, TypeError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
