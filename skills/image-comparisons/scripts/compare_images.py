#!/usr/bin/env python3
"""Lay out registered PNG panels as a comparison sheet and optional WebP loop."""
import argparse
from dataclasses import dataclass
from fractions import Fraction
from io import BytesIO
import json
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont, features


PAD = 8
LINE = 20
BACKGROUND = (21, 25, 30)
FOREGROUND = (235, 239, 242)
MAX_WEBP_DURATION = (1 << 24) - 1
MAX_WEBP_DIMENSION = (1 << 14) - 1
FONT = ImageFont.load_default()


@dataclass(frozen=True)
class Comparison:
    caption: str
    columns: list[str]
    labels: list[str]
    panels: list[list[Image.Image]]
    inputs: set[Path]
    durations_ms: list[int] | None


def unique_object(items):
    result = {}
    for key, value in items:
        if key in result:
            raise ValueError(f"duplicate JSON key {key!r}")
        result[key] = value
    return result


def fields(obj, required, optional=()):
    if not isinstance(obj, dict):
        raise ValueError("expected a JSON object")
    missing = set(required) - obj.keys()
    unknown = obj.keys() - set(required) - set(optional)
    if missing or unknown:
        raise ValueError(f"missing keys {sorted(missing)}, unknown keys {sorted(unknown)}")


def label(value, field):
    if not isinstance(value, str) or not value.strip() or any(ch in value for ch in "\r\n"):
        raise ValueError(f"{field} must be a non-empty single line of text")
    return value


def durations(config, count):
    if "fps" in config and "durations_ms" in config:
        raise ValueError("use fps or durations_ms")
    if "fps" in config:
        fps = config["fps"]
        if type(fps) not in (int, float) or not 0 < fps <= 1000:
            raise ValueError("fps must be a number above 0 and at most 1000")
        frame_ms = 1000 / Fraction(str(fps))
        ends = [round(index * frame_ms) for index in range(count + 1)]
        times = [end - start for start, end in zip(ends[:-1], ends[1:])]
    else:
        times = config.get("durations_ms")
        if "durations_ms" not in config:
            return None
    if (not isinstance(times, list) or len(times) != count
            or any(type(ms) is not int or not 1 <= ms <= MAX_WEBP_DURATION for ms in times)):
        raise ValueError(f"provide {count} integer frame durations between 1 and {MAX_WEBP_DURATION} ms")
    return times


def load_comparison(path):
    data = json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_object)
    fields(data, ("caption", "columns", "rows"), ("fps", "durations_ms"))
    caption = label(data["caption"], "caption")
    if not isinstance(data["columns"], list) or not data["columns"]:
        raise ValueError("columns must contain phase labels")
    if not isinstance(data["rows"], list) or not data["rows"]:
        raise ValueError("rows must contain comparison methods")
    columns = [label(col, "column label") for col in data["columns"]]
    inputs = {path.resolve()}
    labels, panels = [], []
    for row in data["rows"]:
        fields(row, ("label", "images"))
        name = label(row["label"], "row label")
        images = row["images"]
        if not isinstance(images, list) or len(images) != len(columns):
            raise ValueError(f"{name}: provide one PNG per column")
        decoded = []
        for phase, image in zip(columns, images, strict=True):
            image = Path(label(image, "image path"))
            if image.is_absolute():
                raise ValueError(f"{name} / {phase}: image paths are relative to the manifest")
            source = (path.parent / image).resolve()
            inputs.add(source)
            with Image.open(source) as raw:
                if raw.format != "PNG" or raw.is_animated:
                    raise ValueError(f"{source}: expected a single PNG frame")
                decoded.append(raw.convert("RGBA"))
        labels.append(name)
        panels.append(decoded)
    for phase, column in zip(columns, zip(*panels, strict=True), strict=True):
        if any(image.size != column[0].size for image in column):
            raise ValueError(f"{phase}: PNG panels must share a pixel canvas")
    return Comparison(caption, columns, labels, panels, inputs, durations(data, len(columns)))


def text_width(text):
    return FONT.getbbox(text)[2]


def sheet(caption, columns, labels, panels, scale, min_column_width=0, max_dimension=None):
    gutter = max(map(text_width, labels)) + 2 * PAD
    column_widths = [max(panel.width * scale, text_width(phase), min_column_width)
                     for phase, panel in zip(columns, panels[0], strict=True)]
    row_height = max(panel.height for panel in panels[0]) * scale
    width = max(gutter + sum(pixels + PAD for pixels in column_widths), text_width(caption) + 2 * PAD)
    height = 2 * LINE + PAD + len(labels) * (row_height + PAD)
    if max_dimension is not None and max(width, height) > max_dimension:
        raise ValueError(f"animated canvas exceeds WebP's {max_dimension} pixel dimension limit")
    frame = Image.new("RGBA", (width, height), (*BACKGROUND, 255))
    draw = ImageDraw.Draw(frame)
    draw.text((PAD, PAD), caption, FOREGROUND, font=FONT)
    for row, name in enumerate(labels):
        y = 2 * LINE + PAD + row * (row_height + PAD)
        draw.text((PAD, y), name, FOREGROUND, font=FONT)
    x = gutter
    for col, phase in enumerate(columns):
        draw.text((x, LINE + PAD), phase, FOREGROUND, font=FONT)
        for row, images in enumerate(panels):
            y = 2 * LINE + PAD + row * (row_height + PAD)
            panel = images[col]
            if scale != 1:
                panel = panel.resize((panel.width * scale, panel.height * scale), Image.Resampling.NEAREST)
            frame.alpha_composite(panel, (x, y))
        x += column_widths[col] + PAD
    return frame.convert("RGB")


def encode_loop(comparison, scale):
    phases = comparison.columns
    times = comparison.durations_ms
    if len(phases) < 2 or times is None:
        raise ValueError("WebP requires two or more phases and fps or durations_ms")
    if any(panel.size != comparison.panels[0][0].size for panel in comparison.panels[0]):
        raise ValueError("animated phases must share a fixed pixel canvas")
    if not features.check("webp"):
        raise ValueError("Pillow needs WebP support to encode the loop")

    # Phase numbering preserves distinct frames even when their source panels match.
    headers = [f"{i}/{len(phases)}  {phase}" for i, phase in enumerate(phases, start=1)]
    label_width = max(map(text_width, headers))
    frames = [sheet(comparison.caption, [header], comparison.labels,
                    [[row[col]] for row in comparison.panels], scale, label_width, MAX_WEBP_DIMENSION)
              for col, header in enumerate(headers)]
    output = BytesIO()
    frames[0].save(output, "WEBP", save_all=True, append_images=frames[1:],
                   lossless=True, duration=times, loop=0)
    with Image.open(output) as decoded:
        if decoded.n_frames != len(frames) or decoded.info.get("loop") != 0:
            raise ValueError("encoded WebP has unexpected frame count or loop metadata")
        for index, expected in enumerate(times):
            decoded.seek(index)
            decoded.load()
            if decoded.info.get("duration") != expected:
                raise ValueError(f"encoded WebP has unexpected duration in phase {index + 1}")
    return output.getvalue()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("--png", type=Path, required=True, help="labelled comparison sheet")
    parser.add_argument("--webp", type=Path, help="optional synchronized lossless loop")
    parser.add_argument("--scale", type=int, default=1, help="integer nearest-neighbor panel enlargement")
    args = parser.parse_args()
    try:
        if args.scale < 1:
            raise ValueError("scale must be a positive integer")
        comparison = load_comparison(args.manifest)
        outputs = [path for path in (args.png, args.webp) if path is not None]
        resolved = {path.resolve() for path in outputs}
        if len(resolved) != len(outputs) or comparison.inputs & resolved:
            raise ValueError("outputs must be distinct and cannot replace input files")

        animation = encode_loop(comparison, args.scale) if args.webp else None
        image = sheet(comparison.caption, comparison.columns, comparison.labels, comparison.panels, args.scale)
        for path in outputs:
            path.parent.mkdir(parents=True, exist_ok=True)
        image.save(args.png, format="PNG")
        print(args.png)
        if args.webp:
            args.webp.write_bytes(animation)
            times = comparison.durations_ms
            print(f"{args.webp} ({len(times)} phases, {sum(times)} ms, infinite loop)")
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
