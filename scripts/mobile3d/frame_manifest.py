"""Read native sprite facings and register each crop to the actor origin."""

import json
import math


MANIFEST_VERSION = 1
EXPLICIT_MANIFEST_VERSION = 2
NATIVE_DIRECTIONS = (3, 4, 5, 6, 7)
DEGREES_PER_DIRECTION = 45
DEGREES_PER_TURN = 360
AZIMUTH_EPSILON_DEG = 1e-8
MAX_DIRECTION_ID = 255  # Stored as uint8 in mesh archives.
FRAME_IMAGE_FIELDS = ("png", "size", "anchor_px", "origin_px")


def view_azimuth(view):
    if "azimuth_deg" in view:
        return view["azimuth_deg"] % DEGREES_PER_TURN
    return DEGREES_PER_DIRECTION * view["azimuth_step"]


def frame_pivot(view, frame):
    """Location of the projected actor origin in crop pixel-edge coordinates."""
    if frame.get("origin_px") is not None:
        x, y = frame["origin_px"]
        return -x, -y
    return tuple(anchor - offset for anchor, offset in
                 zip(frame["anchor_px"], view["offset_px"], strict=True))


def read_native(path, *, full_uo_set=True):
    manifest = json.loads(path.read_text())
    version = manifest["schema_version"]
    if version not in (MANIFEST_VERSION, EXPLICIT_MANIFEST_VERSION):
        raise ValueError(f"{path}: unsupported frame manifest version {version}")
    views = manifest["views"]
    ids = [view["direction"] for view in views]
    if (not ids or any(type(d) is not int or not 0 <= d <= MAX_DIRECTION_ID for d in ids)
            or len(ids) != len(set(ids))):
        raise ValueError(f"{path}: expected distinct integer direction IDs in [0, {MAX_DIRECTION_ID}]")
    if any(view["mirrored"] is not False for view in views):
        raise ValueError(f"{path}: expected unmirrored native views")
    if version == MANIFEST_VERSION:
        if full_uo_set and tuple(sorted(ids)) != NATIVE_DIRECTIONS:
            raise ValueError(f"{path}: expected the five native directions {NATIVE_DIRECTIONS}")
        return manifest

    angles = []
    for view in views:
        direction = view["direction"]
        angle = view.get("azimuth_deg")
        if type(angle) not in (int, float) or not math.isfinite(angle):
            raise ValueError(f"{path}: direction {direction} needs a finite azimuth_deg")
        angle = view_azimuth(view)
        if any(abs(math.remainder(angle - other, DEGREES_PER_TURN)) <= AZIMUTH_EPSILON_DEG for other in angles):
            raise ValueError(f"{path}: direction {direction} repeats camera azimuth {angle} degrees")
        angles.append(angle)
        check_explicit_frames(path, view)
    return manifest


def check_explicit_frames(path, view):
    direction = view["direction"]
    seconds = view.get("frame_seconds")
    if type(seconds) not in (int, float) or not math.isfinite(seconds) or seconds <= 0:
        raise ValueError(f"{path}: direction {direction} needs positive frame_seconds")
    slots, playback = set(), set()
    for frame in view["slots"]:
        slot = frame["slot"]
        if type(slot) is not int or slot < 0 or slot in slots:
            raise ValueError(f"{path}: direction {direction} has invalid or duplicate slot {slot}")
        slots.add(slot)
        status = frame["status"]
        if status not in {"present", "missing", "skipped"}:
            raise ValueError(f"{path}: direction {direction} slot {slot} has unknown status {status}")
        if status != "present":
            continue
        index = frame.get("playback_index")
        if type(index) is not int or index < 0 or index in playback:
            raise ValueError(f"{path}: direction {direction} slot {slot} has invalid or duplicate playback_index")
        playback.add(index)
        origin = frame.get("origin_px")
        if not isinstance(origin, list) or len(origin) != 2 or any(type(p) is not int for p in origin):
            raise ValueError(f"{path}: direction {direction} slot {slot} needs two integer origin_px coordinates")


def select_directions(manifest, requested):
    available = {view["direction"] for view in manifest["views"]}
    selected = available if requested is None else set(requested)
    if selected - available:
        raise ValueError(f"unknown source directions: {sorted(selected - available)}")
    return tuple(sorted(selected))
