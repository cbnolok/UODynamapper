#!/usr/bin/env python3
"""Track seeded UDDP sprite landmarks with the pinned offline CoTracker3 model.

The annotations and output map original slots to native directions to named
[u, v] points in PNG edge coordinates. The optional report scores later
manual observations and records which frames supplied the seeds.
"""

import argparse
from dataclasses import dataclass
import hashlib
import json
import math
from pathlib import Path

import numpy as np
from PIL import Image


MODEL_REVISION = "82e02e8029753ad4ef13cf06be7f4fc5facdda4d"
CHECKPOINT_SHA256 = "2670d4562ed69326dda775a26e54883925cd11b6fc9b24cb7aa9f8078bce7834"
OFFLINE_WINDOW = 60
MODEL_ASPECT = (4, 3)
BACKGROUND_RGB = (128, 128, 128)
PADDING = 8
PIXEL_CENTER = 0.5
MIN_ALPHA = 128
MIN_FRAMES = 2
DEFAULT_THREADS = 4
MANIFEST_VERSION = 1


@dataclass(frozen=True)
class Frame:
    slot: int
    image: Image.Image
    pivot: tuple[int, int]

    def contains(self, point):
        x, y = map(float, point)
        if not (0 <= x < self.image.width and 0 <= y < self.image.height):
            return False
        return self.image.getpixel((math.floor(x), math.floor(y)))[3] >= MIN_ALPHA


def read_frames(path, view):
    present = sorted((entry for entry in view["slots"] if entry["status"] == "present"),
                     key=lambda entry: entry["playback_index"])
    if [entry["playback_index"] for entry in present] != list(range(len(present))):
        raise ValueError(f"direction {view['direction']} playback indices must be consecutive")
    if len({entry["slot"] for entry in present}) != len(present):
        raise ValueError(f"direction {view['direction']} repeats a source slot")
    frames = []
    for entry in present:
        image_path = path.parent / entry["png"]
        with Image.open(image_path) as source:
            if list(source.size) != entry["size"] or "A" not in source.getbands():
                raise ValueError(f"{image_path} does not match its RGBA manifest entry")
            image = source.convert("RGBA")
        pivot = tuple(anchor - offset for anchor, offset in
                      zip(entry["anchor_px"], view["offset_px"], strict=True))
        frames.append(Frame(entry["slot"], image, pivot))
    return frames


def align_frames(frames):
    """Return one pivot-relative canvas per pose and each crop's origin on it."""
    starts = -np.asarray([frame.pivot for frame in frames], dtype=int)
    ends = starts + np.asarray([frame.image.size for frame in frames])
    minimum = starts.min(axis=0) - PADDING
    extent = ends.max(axis=0) + PADDING - minimum
    scale = max(math.ceil(length / axis) for length, axis in zip(extent, MODEL_ASPECT, strict=True))
    size = np.asarray(MODEL_ASPECT) * scale
    origins = starts - minimum + (size - extent) // 2
    video = []
    for frame, origin in zip(frames, origins, strict=True):
        canvas = Image.new("RGB", tuple(size), BACKGROUND_RGB)
        canvas.paste(frame.image, tuple(origin), frame.image.getchannel("A"))
        video.append(np.asarray(canvas))
    return np.stack(video), origins


def view_tracks(path, view, annotations, model, torch):
    direction = str(view["direction"])
    frames = read_frames(path, view)
    if len(frames) < MIN_FRAMES:
        return {}, {"skipped": "fewer than two present frames"}
    seeds = {}
    for index, frame in enumerate(frames):
        for name, point in annotations.get(str(frame.slot), {}).get(direction, {}).items():
            if name not in seeds and frame.contains(point):
                seeds[name] = (index, np.asarray(point, dtype=float))
    if not seeds:
        return {}, {"skipped": "no manual seeds on the sprite foreground"}

    video, origins = align_frames(frames)
    queries = [[index, *(point + origins[index] - PIXEL_CENTER)] for index, point in seeds.values()]
    # CoTracker indexes pixel centers at integers and accepts RGB in [0, 255].
    tensor = torch.from_numpy(video).permute(0, 3, 1, 2).unsqueeze(0).float()
    query = torch.tensor([queries], dtype=torch.float32)
    has_late_seed = any(index > 0 for index, _ in seeds.values())
    with torch.inference_mode():
        tracks, visible = model(tensor, queries=query, backward_tracking=has_late_seed)
    points = tracks[0].cpu().numpy() - origins[:, None, :] + PIXEL_CENTER
    visibility = visible[0].cpu().numpy()

    accepted = {}
    comparisons = []
    for frame_index, frame in enumerate(frames):
        slot = str(frame.slot)
        references = annotations.get(slot, {}).get(direction, {})
        for track_index, (name, (seed_index, seed_point)) in enumerate(seeds.items()):
            point = points[frame_index, track_index]
            use = bool(visibility[frame_index, track_index]) and frame.contains(point)
            if use:
                accepted.setdefault(slot, {})[name] = point.tolist()
            if frame_index == seed_index or name not in references:
                continue
            reference = np.asarray(references[name])
            stationary = seed_point - np.asarray(frames[seed_index].pivot) + frame.pivot
            comparisons.append({"slot": frame.slot, "name": name, "accepted": use,
                                "error_px": math.dist(point, reference) if np.isfinite(point).all() else None,
                                "stationary_error_px": math.dist(stationary, reference)})
    return accepted, {"slots": [frame.slot for frame in frames],
                      "canvas_px": [video.shape[2], video.shape[1]],
                      "seed_slots": {name: frames[index].slot for name, (index, _) in seeds.items()},
                      "accepted_observations": sum(len(points) for points in accepted.values()),
                      "manual_comparisons": comparisons}


def load_model(checkpoint, threads):
    import torch
    from cotracker.predictor import CoTrackerPredictor

    with checkpoint.open("rb") as file:
        digest = hashlib.file_digest(file, "sha256").hexdigest()
    if digest != CHECKPOINT_SHA256:
        raise ValueError(f"{checkpoint} does not match the pinned CoTracker3 offline weights")
    torch.set_num_threads(threads)
    model = CoTrackerPredictor(checkpoint=None, window_len=OFFLINE_WINDOW)
    model.model.load_state_dict(torch.load(checkpoint, map_location="cpu", weights_only=True))
    return model.eval(), torch


def run(args):
    manifest = json.loads(args.manifest.read_text())
    annotations = json.loads(args.annotations.read_text())
    if manifest["schema_version"] != MANIFEST_VERSION:
        raise ValueError("unsupported UDDP frame manifest version")
    views = {view["direction"]: view for view in manifest["views"]}
    if len(views) != len(manifest["views"]) or any(view["mirrored"] for view in views.values()):
        raise ValueError("expected unique unmirrored native views")
    directions = sorted(set(args.direction or views))
    if not set(directions) <= views.keys():
        raise ValueError("requested direction is absent from the source manifest")

    model, torch = load_model(args.checkpoint, args.threads)
    predictions, report = {}, {}
    for direction in directions:
        key = str(direction)
        landmarks, report[key] = view_tracks(args.manifest, views[direction], annotations, model, torch)
        for slot, points in landmarks.items():
            predictions.setdefault(slot, {})[key] = points
        print(f"Direction {key}: {sum(len(points) for points in landmarks.values())} accepted points", flush=True)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(predictions, indent=2, allow_nan=False) + "\n")
    if args.report:
        args.report.parent.mkdir(parents=True, exist_ok=True)
        details = {"model": "cotracker3_offline", "revision": MODEL_REVISION,
                   "checkpoint_sha256": CHECKPOINT_SHA256, "torch": torch.__version__,
                   "seed_policy": "first manual foreground observation per landmark and direction",
                   "views": report}
        args.report.write_text(json.dumps(details, indent=2, allow_nan=False) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("annotations", type=Path)
    parser.add_argument("--checkpoint", type=Path, required=True, help="published scaled_offline.pth")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--report", type=Path)
    parser.add_argument("--direction", type=int, action="append", help="native direction, repeatable")
    parser.add_argument("--threads", type=int, default=DEFAULT_THREADS)
    args = parser.parse_args()
    if args.threads < 1:
        parser.error("--threads must be positive")
    try:
        run(args)
    except (OSError, ValueError, ImportError) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
