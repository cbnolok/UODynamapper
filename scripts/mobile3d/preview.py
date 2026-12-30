#!/usr/bin/env python3
"""Reproject reconstructed mobile meshes and compare two flat-plane shadow casters.

Requires NumPy, SciPy and Pillow. The input directory contains the pose-*.npz
meshes from reconstruct.py. The source manifest supplies 1× sprites and timing.
"""
import argparse
from dataclasses import dataclass
import json
import math
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFilter
from scipy import ndimage

from frame_manifest import MANIFEST_VERSION, frame_pivot, read_native, select_directions
from reconstruct import camera


TILE_SCREEN_WIDTH = 44
CARD_NEAR_VERTEX = TILE_SCREEN_WIDTH / 2
WORLD_UNITS_PER_HORIZONTAL_PIXEL = math.sqrt(2) / TILE_SCREEN_WIDTH
CARD_HEIGHT_PER_PIXEL = 1 / math.sqrt(2)
ART_HEIGHT_BIAS = 0.002 / WORLD_UNITS_PER_HORIZONTAL_PIXEL
REFERENCE_SUN_RUN = math.sqrt(2) / 2.5
MAX_SUN_RUN_RATIO = 4.0
AFTERNOON_SHADOW_LENGTH = 0.44
SIDE_LIGHT_AZIMUTH_DEG = 117
SIDE_LIGHT_ELEVATION_DEG = 40
SWEEP_CYCLES = 4
DEFAULT_VIEWS = (4, 6)
MAX_CANVAS_PIXELS = 4_000_000
RASTER_SAMPLE_BATCH = 262_144
TRIANGLE_AREA_EPSILON = 1e-10
PIXEL_EDGE_EPSILON = 1e-9
SHADOW_PADDING = 8
SHADOW_BLUR_PX = 0.7
SHADOW_OPACITY = 144
GRID_WORLD_STEP = 1 / WORLD_UNITS_PER_HORIZONTAL_PIXEL
HALF_FACING_STEP_DEG = 22.5
LOW_MESH_VIEW_DEG = 12.0
MESH_PREVIEW_ZOOM = 2
MESH_PREVIEW_COLOR = np.array([147, 191, 176])


@dataclass(frozen=True)
class Canvas:
    origin: np.ndarray
    size: tuple[int, int]

    @classmethod
    def enclosing(cls, points, padding):
        points = np.concatenate(points)
        lo = np.floor(points.min(axis=0)).astype(int) - padding
        hi = np.ceil(points.max(axis=0)).astype(int) + padding
        size = tuple(map(int, hi - lo))
        if min(size) <= 0 or math.prod(size) > MAX_CANVAS_PIXELS:
            raise ValueError(f"unusable preview canvas {size}; check projection and mesh units")
        return cls(lo, size)


@dataclass(frozen=True)
class Pose:
    slot: int
    vertices: np.ndarray
    faces: np.ndarray
    projection: dict
    view_forward: dict
    pivots: dict
    fitted: set
    alpha_cutoff: int
    azimuth_offset_deg: float
    azimuth_sign: int

    @classmethod
    def load(cls, path):
        slot = int(path.stem.removeprefix("pose-"))
        with np.load(path) as data:
            directions = data["directions"].tolist()
            return cls(
                slot,
                data["vertices"],
                data["faces"],
                dict(zip(directions, data["projection"], strict=True)),
                dict(zip(directions, data["view_forward"], strict=True)),
                dict(zip(directions, data["pivots_px"], strict=True)),
                set(data["fit_directions"].tolist()),
                int(data["alpha_cutoff"].item()),
                float(data["azimuth_offset_deg"].item()),
                int(data["azimuth_sign"].item()),
            )


def cross_2d(a, b):
    return a[..., 0] * b[..., 1] - a[..., 1] * b[..., 0]


def rasterize(vertices, faces, canvas, depth=None, face_indices=False):
    """Sample triangle coverage at pixel centers, with an optional nearest-depth test."""
    width, height = canvas.size
    result = np.zeros(width * height, dtype=bool)
    owner = np.full(width * height, len(faces), dtype=np.intp) if face_indices else None
    if len(faces) == 0:
        return (owner if face_indices else result).reshape(height, width)

    triangles = vertices[faces] - canvas.origin
    minimum = np.maximum(0, np.ceil(triangles.min(axis=1) - 0.5).astype(int))
    maximum = np.minimum((width - 1, height - 1), np.floor(triangles.max(axis=1) - 0.5).astype(int))
    sizes = np.maximum(0, maximum - minimum + 1)
    a, b, c = triangles.transpose(1, 0, 2)
    ab, ac = b - a, c - a
    area = cross_2d(ab, ac)
    counts = np.where(np.abs(area) > TRIANGLE_AREA_EPSILON, sizes.prod(axis=1), 0)
    ends = np.cumsum(counts)
    nearest = np.full(width * height, np.inf) if depth is not None else None
    begin = 0
    while begin < len(faces):
        first_sample = ends[begin - 1] if begin else 0
        end = max(begin + 1, int(np.searchsorted(ends, first_sample + RASTER_SAMPLE_BATCH, side="right")))
        face = np.repeat(np.arange(begin, end), counts[begin:end])
        sample = np.arange(first_sample, ends[end - 1]) - (ends[face] - counts[face])
        x = minimum[face, 0] + sample % sizes[face, 0]
        y = minimum[face, 1] + sample // sizes[face, 0]
        offset = np.stack((x + 0.5, y + 0.5), axis=1) - a[face]
        weight_b = cross_2d(offset, ac[face]) / area[face]
        weight_c = cross_2d(ab[face], offset) / area[face]
        weight_a = 1.0 - weight_b - weight_c
        inside = np.minimum(np.minimum(weight_a, weight_b), weight_c) >= -PIXEL_EDGE_EPSILON
        pixel = y[inside] * width + x[inside]
        if depth is None:
            result[pixel] = True
        else:
            face_index = face[inside]
            tested_faces = faces[face_index]
            weights = np.stack((weight_a[inside], weight_b[inside], weight_c[inside]), axis=1)
            distance = (depth[tested_faces] * weights).sum(axis=1)
            if owner is not None:
                owner[pixel[distance < nearest[pixel]]] = len(faces)
            np.minimum.at(nearest, pixel, distance)
            if owner is not None:
                closest = distance == nearest[pixel]
                np.minimum.at(owner, pixel[closest], face_index[closest])
        begin = end
    if owner is not None:
        return owner.reshape(height, width)
    if nearest is not None:
        result = np.isfinite(nearest)
    return result.reshape(height, width)


def rectangle(size):
    width, height = size
    return np.array([[0, 0], [width, height]])


def intersection_over_union(a, b):
    union = np.count_nonzero(a | b)
    return np.count_nonzero(a & b) / union if union else None


def contour_distances(a, b):
    a_edge = a & ~ndimage.binary_erosion(a)
    b_edge = b & ~ndimage.binary_erosion(b)
    if not (a_edge.any() and b_edge.any()):
        return None, None
    distances = np.concatenate(
        (ndimage.distance_transform_edt(~a_edge)[b_edge], ndimage.distance_transform_edt(~b_edge)[a_edge])
    )
    return float(distances.mean()), float(np.percentile(distances, 95))


def source_image(manifest_path, view, slot):
    with Image.open(manifest_path.parent / slot["png"]) as image:
        if image.size != tuple(slot["size"]) or "A" not in image.getbands():
            raise ValueError(f"{slot['png']} does not match its RGBA manifest entry")
        sprite = image.convert("RGBA")
    return sprite, np.asarray(frame_pivot(view, slot))


def assess_silhouettes(poses, views, sprite_at, output):
    results = []
    worst = {}
    for pose in poses:
        for direction, projection in pose.projection.items():
            sprite, pivot = sprite_at(direction, pose.slot)
            if not np.allclose(pivot, pose.pivots[direction], rtol=0, atol=PIXEL_EDGE_EPSILON):
                raise ValueError(f"slot {pose.slot}, direction {direction}: mesh and sprite pivots differ")
            projected = pose.vertices @ projection.T + pivot
            bounds = Canvas.enclosing((rectangle(sprite.size), projected), 1)
            actual = rasterize(projected, pose.faces, bounds, pose.vertices @ pose.view_forward[direction])
            expected = np.zeros_like(actual)
            width, height = sprite.size
            x, y = -bounds.origin
            expected[y:y + height, x:x + width] = np.asarray(sprite.getchannel("A")) >= pose.alpha_cutoff
            group = "fit" if direction in pose.fitted else "holdout"
            mean, p95 = contour_distances(expected, actual)
            result = {
                "slot": pose.slot,
                "direction": direction,
                "playback_index": views[direction]["slots"][pose.slot]["playback_index"],
                "group": group,
                "iou": intersection_over_union(expected, actual),
                "source_area_px": int(expected.sum()),
                "missing_area_px": int((expected & ~actual).sum()),
                "excess_area_px": int((actual & ~expected).sum()),
                "symmetric_mean_contour_px": mean,
                "symmetric_p95_contour_px": p95,
            }
            results.append(result)
            if result["iou"] is not None and (group not in worst or result["iou"] < worst[group]["iou"]):
                worst[group] = result
                save_comparison(sprite, expected, actual, bounds, output / f"worst-{group}.png")
    return results, worst


def save_comparison(sprite, expected, actual, canvas, path):
    width, height = canvas.size
    sheet = Image.new("RGB", (3 * width, height + 24), (25, 30, 36))
    sheet.paste(sprite, (-canvas.origin[0], 24 - canvas.origin[1]), sprite)
    sheet.paste(Image.fromarray(actual).convert("RGB"), (width, 24))
    difference = np.full((height, width, 3), (25, 30, 36), dtype=np.uint8)
    difference[expected & actual] = (220, 226, 226)
    difference[expected & ~actual] = (240, 98, 80)
    difference[actual & ~expected] = (58, 187, 174)
    sheet.paste(Image.fromarray(difference), (2 * width, 24))
    draw = ImageDraw.Draw(sheet)
    for index, label in enumerate(("Source", "Mesh", "Missing / excess")):
        draw.text((index * width + 3, 5), label, fill="white")
    sheet.save(path)


def save_mesh_angles(pose, output):
    """Render the exported geometry from directions between and beyond the source views."""
    panels = []
    triangles = pose.vertices[pose.faces]
    normals = np.cross(triangles[:, 1] - triangles[:, 0], triangles[:, 2] - triangles[:, 0])
    normal_lengths = np.linalg.norm(normals, axis=1, keepdims=True)
    normals /= np.maximum(normal_lengths, TRIANGLE_AREA_EPSILON)
    for angle, elevation in ((3 * HALF_FACING_STEP_DEG, math.degrees(math.atan(1 / math.sqrt(2)))),
                             (9 * HALF_FACING_STEP_DEG, LOW_MESH_VIEW_DEG)):
        azimuth = pose.azimuth_offset_deg + pose.azimuth_sign * angle
        projection, forward = camera(azimuth, elevation, 1)
        screen = pose.vertices @ projection.T * MESH_PREVIEW_ZOOM
        canvas = Canvas.enclosing((screen,), SHADOW_PADDING)
        face = rasterize(screen, pose.faces, canvas, pose.vertices @ forward, face_indices=True)
        visible = face != len(pose.faces)
        visible_normals = normals[face[visible]]
        visible_normals *= np.where(visible_normals @ forward > 0, -1, 1)[:, None]
        light = -forward - projection[0] - projection[1]
        light /= np.linalg.norm(light)
        brightness = 0.23 + 0.77 * np.maximum(visible_normals @ light, 0)
        pixels = np.full((*face.shape, 3), (25, 30, 36), dtype=np.uint8)
        pixels[visible] = brightness[:, None] * MESH_PREVIEW_COLOR
        panels.append((Image.fromarray(pixels), azimuth, elevation))

    header = 23
    minimum_width = 145
    sheet = Image.new("RGB", (sum(max(panel.width, minimum_width) for panel, _, _ in panels),
                             max(panel.height for panel, _, _ in panels) + header), (25, 30, 36))
    draw = ImageDraw.Draw(sheet)
    left = 0
    for panel, azimuth, elevation in panels:
        width = max(panel.width, minimum_width)
        draw.text((left + 5, 5), f"Pose {pose.slot}    {azimuth % 360:g}° / {elevation:.0f}°", fill="white")
        sheet.paste(panel, (left + (width - panel.width) // 2, header))
        left += width
    sheet.save(output / "mesh-angles.png")


def shadow_step(azimuth, elevation, length):
    azimuth, elevation = np.deg2rad((azimuth, elevation))
    run = 1.0 / math.tan(elevation)
    ratio = min(run / REFERENCE_SUN_RUN, MAX_SUN_RUN_RATIO)
    return -np.array((math.cos(azimuth), math.sin(azimuth))) * length * ratio


def above_ground(vertices, faces):
    """Clip the mesh to the light-facing side of the ground receiver."""
    face_heights = vertices[faces, 2]
    kept = faces[np.all(face_heights >= 0, axis=1)]
    new_vertices = []
    new_faces = []
    for triangle in vertices[faces[(face_heights.min(axis=1) < 0) & (face_heights.max(axis=1) > 0)]]:
        polygon = []
        for a, b in zip(np.roll(triangle, 1, axis=0), triangle, strict=True):
            if (a[2] > 0) != (b[2] > 0):
                polygon.append(a + (b - a) * (a[2] / (a[2] - b[2])))
            if b[2] > 0:
                polygon.append(b)
        start = len(vertices) + len(new_vertices)
        new_vertices.extend(polygon)
        new_faces.extend((start, start + i, start + i + 1) for i in range(1, len(polygon) - 1))
    if new_faces:
        vertices = np.concatenate((vertices, new_vertices))
        kept = np.concatenate((kept, new_faces))
    return vertices, kept


def card_projection(ground_projection, pivot, height, step):
    """Pixel edges on a regular mobile card mapped to the receiver in display pixels."""
    right, near = ground_projection
    # mobile_card_bounds places the card at the near vertex and raises the sprite
    # 22 px relative to the cell center. The shadow shader clamps at the vertices.
    top = max((CARD_NEAR_VERTEX + pivot[1]) * CARD_HEIGHT_PER_PIXEL + ART_HEIGHT_BIAS, 0)
    bottom = max(top - height * CARD_HEIGHT_PER_PIXEL, 0)
    origin = -right * pivot[0] + near * CARD_NEAR_VERTEX + step * top
    per_pixel = np.stack((right, step * ((bottom - top) / height)), axis=1)
    return ground_projection @ per_pixel, ground_projection @ origin


def card_mask(alpha, matrix, origin, canvas):
    if abs(np.linalg.det(matrix)) <= TRIANGLE_AREA_EPSILON:
        return np.zeros(canvas.size[::-1], dtype=bool)
    inverse = np.linalg.inv(matrix)
    # Pillow samples destination pixel centers and expects an edge-coordinate transform.
    transform = np.column_stack((inverse, inverse @ (canvas.origin - origin))).flatten().tolist()
    return np.asarray(alpha.transform(canvas.size, Image.Transform.AFFINE, transform, Image.Resampling.NEAREST)) != 0


def shadow_panel(canvas, projection):
    ground = Image.new("RGB", canvas.size, (157, 167, 162))
    draw = ImageDraw.Draw(ground)
    corners = rectangle(canvas.size) + canvas.origin
    world_bounds = np.array([[x, y] for x in corners[:, 0] for y in corners[:, 1]]) @ np.linalg.inv(projection).T
    lo = np.floor(world_bounds.min(axis=0) / GRID_WORLD_STEP).astype(int)
    hi = np.ceil(world_bounds.max(axis=0) / GRID_WORLD_STEP).astype(int)
    for dim in range(2):
        for cell in range(lo[dim], hi[dim] + 1):
            line = np.empty((2, 2))
            line[:, dim] = cell
            line[:, 1 - dim] = lo[1 - dim], hi[1 - dim]
            screen = (line * GRID_WORLD_STEP) @ projection.T - canvas.origin
            draw.line([tuple(point) for point in screen], fill=(145, 154, 150))
    center = -canvas.origin
    draw.line((center[0] - 3, center[1], center[0] + 3, center[1]), fill=(111, 121, 116))
    draw.line((center[0], center[1] - 3, center[0], center[1] + 3), fill=(111, 121, 116))
    return ground


def composite_shadow(ground, mask, sprite, pivot, canvas):
    image = ground.copy()
    alpha = Image.fromarray(mask.astype(np.uint8) * SHADOW_OPACITY).filter(ImageFilter.GaussianBlur(SHADOW_BLUR_PX))
    image.paste((21, 28, 24), (0, 0, *canvas.size), alpha)
    image.paste(sprite, tuple(np.rint(-pivot - canvas.origin).astype(int)), sprite)
    return image


def preview_frames(poses, directions, sprite_at, azimuths, elevation, length, output):
    """Render a fixed-light loop and a longer loop with a full light sweep."""
    layouts = []
    fixed_stats = {direction: [] for direction in directions}
    for direction in directions:
        frames = []
        for pose in poses:
            sprite, pivot = sprite_at(direction, pose.slot)
            vertices, faces = above_ground(pose.vertices, pose.faces)
            # The renderer's ground plane has one projected pixel per horizontal
            # model unit on both axes. Asset calibration may fit another pitch.
            horizontal = pose.projection[direction][:, :2]
            projection = horizontal / np.linalg.norm(horizontal, axis=1, keepdims=True)
            frames.append((pose, sprite, pivot, projection, vertices, faces))
        # Size one canvas per facing using all poses and the entire light sweep.
        bounds = [np.zeros((1, 2))]
        for frame_index, (_, sprite, pivot, projection, vertices, faces) in enumerate(frames):
            for azimuth in (azimuths[0], *azimuths[1 + frame_index::len(frames)]):
                step = shadow_step(azimuth, elevation, length)
                matrix, origin = card_projection(projection, pivot, sprite.height, step)
                width, height = sprite.size
                bounds.append(np.array([[0, 0], [width, 0], [0, height], [width, height]]) @ matrix.T + origin)
                if len(faces):
                    bounds.append((vertices[:, :2] + vertices[:, 2, None] * step) @ projection.T)
            bounds.append(rectangle(sprite.size) - pivot)
        canvas = Canvas.enclosing(bounds, SHADOW_PADDING)
        layouts.append((direction, canvas, shadow_panel(canvas, frames[0][3]), frames))

    header = 23
    width = max(canvas.size[0] for _, canvas, _, _ in layouts)
    sheet_height = header + sum(header + canvas.size[1] for _, canvas, _, _ in layouts)
    if 2 * width * sheet_height > MAX_CANVAS_PIXELS:
        raise ValueError("the combined shadow preview is too large")
    sheets = []
    previous_masks = {}
    first_masks = {}
    fixed_count = len(poses)
    for index in range(fixed_count + len(azimuths) - 1):
        slot_index = index % fixed_count
        fixed = index < fixed_count
        azimuth = azimuths[0] if fixed else azimuths[1 + index - fixed_count]
        step = shadow_step(azimuth, elevation, length)
        sheet = Image.new("RGB", (2 * width, sheet_height), (25, 30, 36))
        draw = ImageDraw.Draw(sheet)
        draw.text((6, 4), "Sprite card shadow", fill="white")
        draw.text((width + 6, 4), "Mesh shadow", fill="white")
        row = header
        for direction, canvas, ground, frames in layouts:
            pose, sprite, pivot, projection, vertices, faces = frames[slot_index]
            matrix, origin = card_projection(projection, pivot, sprite.height, step)
            alpha = sprite.getchannel("A").point([0 if x < pose.alpha_cutoff else 255 for x in range(256)])
            card = card_mask(alpha, matrix, origin, canvas)
            mesh = rasterize(
                (vertices[:, :2] + vertices[:, 2, None] * step) @ projection.T, faces, canvas
            )
            if fixed:
                previous = previous_masks.get(direction)
                fixed_stats[direction].append({
                    "slot": pose.slot,
                    "card_area_px": int(card.sum()),
                    "mesh_area_px": int(mesh.sum()),
                    "mesh_card_iou": intersection_over_union(mesh, card),
                    "card_iou_with_previous": intersection_over_union(previous[0], card) if previous else None,
                    "mesh_iou_with_previous": intersection_over_union(previous[1], mesh) if previous else None,
                    "mesh_below_ground_vertices": int((pose.vertices[:, 2] < 0).sum()),
                    "mesh_min_vertex_height": float(pose.vertices[:, 2].min()),
                })
                previous_masks[direction] = card, mesh
                if slot_index == 0:
                    first_masks[direction] = card, mesh
            draw.text((6, row + 4), f"Direction {direction}    Pose {pose.slot}    Light {azimuth % 360:.0f}°", fill="white")
            for column, mask in enumerate((card, mesh)):
                image = composite_shadow(ground, mask, sprite, pivot, canvas)
                sheet.paste(image, (column * width + (width - canvas.size[0]) // 2, row + header))
            row += header + canvas.size[1]
        sheets.append(sheet)
        if fixed and index == 0:
            sheet.save(output / "shadow-first.png")
    for direction in directions:
        first, last = first_masks[direction], previous_masks[direction]
        fixed_stats[direction][0]["card_iou_with_previous"] = intersection_over_union(last[0], first[0])
        fixed_stats[direction][0]["mesh_iou_with_previous"] = intersection_over_union(last[1], first[1])
    return sheets[:fixed_count], sheets[fixed_count:], fixed_stats


def save_loop(path, frames, frame_seconds):
    # Round cumulative time so a 9 fps cycle does not round every pose the same way.
    ends = np.rint(np.arange(len(frames) + 1) * frame_seconds * 1000).astype(int)
    frames[0].save(path, save_all=True, append_images=frames[1:], duration=np.diff(ends).tolist(), loop=0, lossless=True)


def shadow_report(args, poses, views, sprite_at):
    playback_slots = {
        direction: [slot["slot"] for slot in sorted(
            (slot for slot in views[direction]["slots"].values() if slot["status"] == "present"),
            key=lambda slot: slot["playback_index"],
        )]
        for direction in args.direction
    }
    primary_direction = args.direction[0]
    primary = views[primary_direction]
    by_slot = {pose.slot: pose for pose in poses if all(d in pose.projection for d in args.direction)}
    available_slots = [slot for slot in playback_slots[primary_direction] if slot in by_slot]
    unrepresented = [slot for slot in playback_slots[primary_direction] if slot not in by_slot]
    shadow_poses = [by_slot[slot] for slot in available_slots]
    frame_seconds = primary["frame_seconds"]
    directions_complete = not unrepresented and all(
        playback_slots[direction] == available_slots
        and math.isclose(views[direction]["frame_seconds"], frame_seconds)
        for direction in args.direction
    )
    shadow_stats = {}
    if shadow_poses:
        azimuths = [args.azimuth, *(args.azimuth + np.linspace(0, 360, SWEEP_CYCLES * len(shadow_poses), endpoint=False))]
        fixed, sweep, shadow_stats = preview_frames(
            shadow_poses, args.direction, sprite_at, azimuths, args.elevation, args.shadow_length, args.out
        )
        save_loop(args.out / "shadow-fixed.webp", fixed, frame_seconds)
        save_loop(args.out / "shadow-sweep.webp", sweep, frame_seconds)
        coverage = "complete cycle" if directions_complete else "partial clip"
        print(f"Rendered {coverage}, {len(shadow_poses)} poses in views {list(args.direction)}.")
    return {
        "complete_cycle": directions_complete,
        "missing_primary_playback_slots": unrepresented,
        "frame_seconds": frame_seconds,
        "alpha_filter": "Both displayed masks use the same blur and opacity. Geometry comparison uses hard masks.",
        "card_geometry": "Near-vertex billboard, per-vertex height clamp and UOD-Painterly shadow step. "
                         "Both casters are displayed with the renderer's ground scale. "
                         "Runtime alpha filtering, ellipse fade and world depth are outside this flat-plane test.",
        "fixed_light_azimuth_deg": args.azimuth,
        "light_elevation_deg": args.elevation,
        "shadow_length": args.shadow_length,
        "fixed_light_frames": shadow_stats,
    }


def run(args):
    manifest = read_native(args.manifest, full_uo_set=False)
    views = {view["direction"]: view for view in manifest["views"]}
    sprites = {}
    for direction, view in views.items():
        view["slots"] = {slot["slot"]: slot for slot in view["slots"]}
        for slot, metadata in view["slots"].items():
            if metadata["status"] == "present":
                sprites[direction, slot] = source_image(args.manifest, view, metadata)

    def sprite_at(direction, slot):
        return sprites[direction, slot]

    poses = [Pose.load(path) for path in args.meshes.glob("pose-*.npz")]
    if not poses:
        raise ValueError(f"no pose meshes found in {args.meshes}")
    poses.sort(key=lambda pose: pose.slot)
    args.out.mkdir(parents=True, exist_ok=True)
    scores, worst = assess_silhouettes(poses, views, sprite_at, args.out)
    report = {
        "body": manifest["body"],
        "action": manifest["action"],
        "family": manifest["family"],
        "silhouettes": scores,
        "worst_by_iou": worst,
    }
    print(f"Scored {len(scores)} slot/view pairs from {len(poses)} meshes.")
    if not args.silhouettes_only:
        if args.direction:
            select_directions(manifest, args.direction)
        elif manifest["schema_version"] == MANIFEST_VERSION:
            args.direction = DEFAULT_VIEWS
        else:
            args.direction = tuple(sorted(poses[0].projection)[:len(DEFAULT_VIEWS)])
        worst_slot = worst["fit"]["slot"] if "fit" in worst else poses[0].slot
        save_mesh_angles(next(pose for pose in poses if pose.slot == worst_slot), args.out)
        report["shadow"] = shadow_report(args, poses, views, sprite_at)
    (args.out / "report.json").write_text(json.dumps(report, indent=2, allow_nan=False) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("meshes", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--silhouettes-only", action="store_true", help="skip the shadow animation renders")
    parser.add_argument("--direction", type=int, action="append",
                        help="source facing for the shadow comparison (repeatable)")
    parser.add_argument("--azimuth", type=float, default=SIDE_LIGHT_AZIMUTH_DEG,
                        help="degrees from +X toward +Y in the reconstruction basis")
    parser.add_argument("--elevation", type=float, default=SIDE_LIGHT_ELEVATION_DEG)
    parser.add_argument("--shadow-length", type=float, default=AFTERNOON_SHADOW_LENGTH)
    args = parser.parse_args()
    args.direction = tuple(dict.fromkeys(args.direction or ()))
    if not (math.isfinite(args.azimuth) and 0 < args.elevation < 90
            and math.isfinite(args.shadow_length) and args.shadow_length > 0):
        parser.error("provide a finite azimuth, elevation in (0, 90), and positive shadow length")
    try:
        run(args)
    except (OSError, KeyError, TypeError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
