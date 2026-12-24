#!/usr/bin/env python3
"""Lossless before/after clips of two capture_views.py folders, for the user's visual review.

  before_after_video.py BEFORE_DIR AFTER_DIR --out DIR [--before-name TEXT] [--after-name TEXT]
                        [--hold FRAMES] [--repeats N] [--magnify N] [--centre-on-change] [--max-mib MIB]

- DIR/before-after.mp4: each view common to both folders, the before and after stills alternating, each held HOLD
  frames and shown REPEATS times, then the same with the centre enlarged MAGNIFY times (nearest neighbour), or with
  --centre-on-change the place that changed the most.
- DIR/zoom.mp4, when both folders have a sweep/: the two zoom sweeps side by side, centre crops.

Both are x264 qp0 in yuv444p (lossless). A clip over --max-mib (30 MiB by default, the most a file sent to the user
may take) is encoded again in parts, NAME-1of3.mp4 and so on, each under the limit. It also prints per view the
mean and 99th-percentile difference, the share of pixels off by more than 8 levels and a sharpness figure (the mean
horizontal gradient), before -> after.
"""
import argparse
import math
import re
import subprocess
import sys
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFont

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / 'skills/renderer-reference-validation/scripts'))
from visual_harness import most_changed_box  # noqa: E402

FPS = 30
DEFAULT_HOLD = 36
DEFAULT_REPEATS = 2
DEFAULT_MAGNIFY = 3
DEFAULT_MAX_MIB = 30
# The enlarged crop's centre, off the window's centre so it does not sit on the player.
CROP_OFFSET = 120
# Each sweep frame shown this many video frames.
SWEEP_REPEAT = 2
ZOOM_SIZE = (1280, 720)
ZOOM_GAP = 4
CHANGED_LEVELS = 8
FONT_PATH = Path('/usr/share/fonts/TTF/DejaVuSans-Bold.ttf')
FONT_SIZE = 26
COLORS = {'before': (255, 190, 90), 'after': (130, 230, 150)}
MIB = 1 << 20


def font():
    return ImageFont.truetype(str(FONT_PATH), FONT_SIZE) if FONT_PATH.is_file() else ImageFont.load_default(FONT_SIZE)


def tag(image, text, color, x=16):
    draw = ImageDraw.Draw(image)
    width = draw.textlength(text, font=FONT)
    draw.rectangle((x - 8, 10, x + width + 8, 48), fill=(0, 0, 0))
    draw.text((x, 14), text, font=FONT, fill=color)
    return image


def encode(path, size, units, fps=FPS):
    """Encode the frames of every unit (a callable yielding (frame bytes, repeat)) into one lossless mp4 at fps."""
    process = subprocess.Popen(['ffmpeg', '-v', 'error', '-y', '-f', 'rawvideo', '-pix_fmt', 'rgb24',
                                '-s', f'{size[0]}x{size[1]}', '-r', str(fps), '-i', '-', '-c:v', 'libx264',
                                '-preset', 'medium', '-qp', '0', '-pix_fmt', 'yuv444p', str(path)],
                               stdin=subprocess.PIPE)
    for unit in units:
        for frame, repeat in unit():
            process.stdin.write(frame * repeat)
    process.stdin.close()
    if process.wait() != 0:
        raise SystemExit(f'ffmpeg failed on {path}')


def encode_limited(out, name, size, units, limit, fps=FPS):
    """Encode units into OUT/NAME.mp4, or into parts each under `limit` bytes when the whole is larger."""
    whole = out / f'{name}.mp4'
    encode(whole, size, units, fps)
    if whole.stat().st_size <= limit:
        print(f'{whole}: {whole.stat().st_size / MIB:.1f} MiB')
        return
    parts = math.ceil(whole.stat().st_size / limit)
    while True:
        chunk = math.ceil(len(units) / parts)
        groups = [units[i:i + chunk] for i in range(0, len(units), chunk)]
        paths = [out / f'{name}-{i + 1}of{len(groups)}.mp4' for i in range(len(groups))]
        for path, group in zip(paths, groups):
            encode(path, size, group, fps)
        if all(path.stat().st_size <= limit for path in paths) or chunk == 1:
            break
        for path in paths:
            path.unlink()
        parts += 1
    whole.unlink()
    for path in paths:
        size_mib = path.stat().st_size / MIB
        print(f'{path}: {size_mib:.1f} MiB' + ('  OVER THE LIMIT: shorten --hold or the views' if size_mib * MIB > limit
                                               else ''))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('before', type=Path)
    parser.add_argument('after', type=Path)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--before-name', default='BEFORE')
    parser.add_argument('--after-name', default='AFTER')
    parser.add_argument('--hold', type=int, default=DEFAULT_HOLD, help='video frames per still (%(default)s)')
    parser.add_argument('--repeats', type=int, default=DEFAULT_REPEATS)
    parser.add_argument('--magnify', type=int, default=DEFAULT_MAGNIFY)
    parser.add_argument('--centre-on-change', action='store_true',
                        help='enlarge the place that changed the most instead of the centre')
    parser.add_argument('--max-mib', type=float, default=DEFAULT_MAX_MIB)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    limit = int(args.max_mib * MIB)
    sides = (('before', args.before, args.before_name), ('after', args.after, args.after_name))

    def load(folder, name):
        return Image.open(folder / name).convert('RGB')

    views = sorted({p.name for p in args.before.glob('*.png')} & {p.name for p in args.after.glob('*.png')})
    if not views:
        raise SystemExit('no still common to both folders')
    width, height = load(args.before, views[0]).size
    units = []
    for name in views:
        a, b = load(args.before, name), load(args.after, name)
        diff = np.abs(np.asarray(a, int) - np.asarray(b, int))
        sharp = [np.abs(np.diff(np.asarray(image.convert('L'), float), axis=1)).mean() for image in (a, b)]
        print(f'{name:24} mean {diff.mean():.2f} p99 {np.percentile(diff.max(2), 99):.0f} max {diff.max()}  '
              f'>{CHANGED_LEVELS}: {(diff.max(2) > CHANGED_LEVELS).mean() * 100:.1f}%  '
              f'detail {sharp[0]:.2f} -> {sharp[1]:.2f}')
        # capture_views.py names a still VIEW-zZOOM.
        zoomed = re.fullmatch(r'(.+)-z([\d.]+)', Path(name).stem)
        view, zoom = zoomed.groups() if zoomed else (Path(name).stem, '')
        crop_w, crop_h = width // args.magnify, height // args.magnify
        if args.centre_on_change:
            box = most_changed_box(diff.max(2), crop_w, crop_h)
        else:
            left, top = (width - crop_w) // 2 + CROP_OFFSET, (height - crop_h) // 2 + CROP_OFFSET
            box = (left, top, left + crop_w, top + crop_h)
        for crop, note in ((None, ''), (box, f', enlarged {args.magnify}x')):
            def unit(name=name, crop=crop, note=note, view=view, zoom=zoom):
                for _ in range(args.repeats):
                    for side, folder, title in sides:
                        image = load(folder, name)
                        if crop:
                            image = image.crop(crop).resize((width, height), Image.NEAREST)
                        text = f'{title}   {view}' + (f', zoom {zoom}' if zoom else '') + note
                        yield tag(image, text, COLORS[side]).tobytes(), args.hold
            units.append(unit)
    encode_limited(args.out, 'before-after', (width, height), units, limit)

    frames = sorted({p.name for p in (args.before / 'sweep').glob('*.png')}
                    & {p.name for p in (args.after / 'sweep').glob('*.png')})
    if not frames:
        return
    zw, zh = ZOOM_SIZE
    half = zw // 2 - ZOOM_GAP // 2

    def sweep_frame(name):
        image = Image.new('RGB', ZOOM_SIZE)
        for (side, folder, title), x in zip(sides, (0, zw // 2 + ZOOM_GAP // 2)):
            still = load(folder / 'sweep', name)
            w, h = still.size
            image.paste(still.crop(((w - half) // 2, (h - zh) // 2, (w - half) // 2 + half, (h + zh) // 2)), (x, 0))
            tag(image, title, COLORS[side], x + 16)
        return image.tobytes(), SWEEP_REPEAT

    units = [lambda name=name: iter([sweep_frame(name)]) for name in frames]
    encode_limited(args.out, 'zoom', ZOOM_SIZE, units, limit)


FONT = font()

if __name__ == '__main__':
    main()
