#!/usr/bin/env python3
"""Labelled lossless clips and figures from scripted_capture.py's results.

  clips.py side OUT.mp4 [--box L,T,W,H] [--scale N] [--start S] [--seconds S] [--repeat N] LABEL=PATH ...
      The panels side by side. PATH is a recording (name.mkv) or a folder of frames (a sweep). Recordings with a
      name.json start at the same moment, the one the keys went down; --start counts from it and may be negative.
      The clip has the recordings' fps (their name.json; all the same), 30 for frames.
  clips.py flip OUT.png [--box L,T,W,H] [--scale N] [--ms MS] LABEL=PICTURE.png ...
      A picture that flips between the panels (APNG): for differences of a few pixels, which side by side hides.
  clips.py stats [--box L,T,W,H] LABEL=PATH ...
      Grain and crawl of the frames: grain is the spread of the luma less its 3x3 mean, crawl the mean change between
      two frames once the whole-pixel movement is taken out. For "does it shimmer more than before".

The box is in window pixels, the same for every panel; scaling is nearest neighbour, so a pixel stays a pixel. Clips are
x264 qp 0 in yuv444p. One over 30 MiB is cut into parts (NAME-1of2.mp4): make the box or the time smaller
rather than send parts.
"""
import argparse
import itertools
import json
import subprocess
import sys
from pathlib import Path

import numpy as np
from PIL import Image

REPO = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(REPO / 'skills/renderer-profiling/scripts'))
import before_after_video as bav  # noqa: E402

GAP = 6
GAP_COLOR = (24, 24, 24)
LABEL_COLOR = (235, 235, 235)
DEFAULT_FLIP_MS = 1000
LUMA = (0.2126, 0.7152, 0.0722)


class ClipError(Exception):
    pass


def parse_box(text):
    try:
        box = tuple(int(part) for part in text.split(','))
    except ValueError:
        box = ()
    if len(box) != 4 or min(box) < 0 or 0 in box[2:]:
        raise argparse.ArgumentTypeError('must be LEFT,TOP,WIDTH,HEIGHT in pixels')
    return box


def parse_panel(text):
    label, separator, path = text.partition('=')
    if not (separator and label and path):
        raise argparse.ArgumentTypeError('must be LABEL=PATH')
    return label, Path(path)


def crop(image, box, scale=1):
    """The box of the image, scaled; None is the whole image."""
    if box:
        left, top, width, height = box
        if left + width > image.width or top + height > image.height:
            raise ClipError(f'the box {box} leaves the picture, {image.width}x{image.height}')
        image = image.crop((left, top, left + width, top + height))
    return image.resize((image.width * scale, image.height * scale), Image.NEAREST) if scale != 1 else image


def video_size(path):
    result = subprocess.run(['ffprobe', '-v', 'error', '-select_streams', 'v:0', '-show_entries',
                             'stream=width,height', '-of', 'csv=p=0', str(path)], capture_output=True, text=True)
    if result.returncode:
        raise ClipError(f'{path}: {result.stderr.strip()}')
    width, height = result.stdout.strip().split(',')[:2]
    return int(width), int(height)


def frames(path, start=0.0, seconds=None):
    """The frames of a recording, from "start" seconds after the keys went down, or of a folder of pictures."""
    if path.is_dir():
        for png in sorted(path.glob('*.png')):
            yield Image.open(png).convert('RGB')
        return
    if not path.is_file():
        raise ClipError(f'{path}: no such recording or folder')
    notes = path.with_suffix('.json')
    pressed = json.loads(notes.read_text()).get('pressed', 0.0) if notes.is_file() else 0.0
    width, height = video_size(path)
    command = ['ffmpeg', '-v', 'error', '-ss', f'{max(pressed + start, 0):.3f}', '-i', str(path)]
    if seconds is not None:
        command += ['-t', f'{seconds:.3f}']
    # Passthrough: each frame of the recording once, never doubled or dropped to an even rate.
    process = subprocess.Popen([*command, '-fps_mode', 'passthrough', '-f', 'rawvideo', '-pix_fmt', 'rgb24', '-'],
                               stdout=subprocess.PIPE, stdin=subprocess.DEVNULL)
    try:
        while len(data := process.stdout.read(width * height * 3)) == width * height * 3:
            yield Image.frombytes('RGB', (width, height), data)
    finally:
        # The reader may stop before the recording's end.
        process.kill()
        process.stdout.close()
        process.wait()


def panel_fps(paths):
    """The frames a second of the panels' recordings, as their name.json give it; FPS for folders of frames."""
    found = set()
    for path in paths:
        notes = path.with_suffix('.json')
        found.add(json.loads(notes.read_text()).get('fps', bav.FPS) if path.is_file() and notes.is_file() else bav.FPS)
    if len(found) != 1:
        raise ClipError(f'the panels differ in fps: {", ".join(map(str, sorted(found)))}')
    return found.pop()


def side_by_side(images, labels):
    if len({image.size for image in images}) != 1:
        raise ClipError('the panels differ in size: ' + ', '.join(f'{i.width}x{i.height}' for i in images))
    width, height = images[0].size
    sheet = Image.new('RGB', (len(images) * (width + GAP) - GAP, height), GAP_COLOR)
    for index, (image, label) in enumerate(zip(images, labels)):
        sheet.paste(image, (index * (width + GAP), 0))
        bav.tag(sheet, label, LABEL_COLOR, index * (width + GAP) + 16)
    return sheet


def command_side(args):
    labels = [label for label, _ in args.panels]
    fps = panel_fps([path for _, path in args.panels])

    def sheets():
        sources = [frames(path, args.start, args.seconds) for _, path in args.panels]
        for images in zip(*sources):
            yield side_by_side([crop(image, args.box, args.scale) for image in images], labels)

    first = next(sheets(), None)
    if first is None:
        raise ClipError('a panel has no frame in that time')
    count = sum(1 for _ in sheets())
    # A unit, the least that a split keeps together, is a second of the clip.
    unit_frames = max(1, fps // args.repeat)

    def unit(begin):
        return lambda: ((sheet.tobytes(), args.repeat)
                        for sheet in itertools.islice(sheets(), begin, begin + unit_frames))

    args.out.parent.mkdir(parents=True, exist_ok=True)
    units = [unit(begin) for begin in range(0, count, unit_frames)]
    bav.encode_limited(args.out.parent, args.out.stem, first.size, units, bav.DEFAULT_MAX_MIB * bav.MIB, fps)
    print(f'{count} frames, {count * args.repeat / fps:.1f} s at {fps} fps, {first.width}x{first.height}')


def command_flip(args):
    images = [bav.tag(crop(Image.open(path).convert('RGB'), args.box, args.scale), label, LABEL_COLOR)
              for label, path in args.panels]
    if len({image.size for image in images}) != 1:
        raise ClipError('the pictures differ in size')
    args.out.parent.mkdir(parents=True, exist_ok=True)
    images[0].save(args.out, save_all=True, append_images=images[1:], duration=args.ms, loop=0)
    print(f'{args.out}: {args.out.stat().st_size / bav.MIB:.1f} MiB, {len(images)} pictures')


def grain(luma):
    """The spread of what a 3x3 mean takes away, in levels."""
    height, width = luma.shape
    mean = sum(luma[1 + dy:height - 1 + dy, 1 + dx:width - 1 + dx] for dy in (-1, 0, 1) for dx in (-1, 0, 1)) / 9
    return float(np.std(luma[1:-1, 1:-1] - mean))


def shift_between(a, b):
    """The whole-pixel (down, right) movement of the picture from a to b, by phase correlation."""
    spectrum = np.fft.rfft2(b - b.mean()) * np.conj(np.fft.rfft2(a - a.mean()))
    surface = np.fft.irfft2(spectrum / np.maximum(np.abs(spectrum), 1e-9), a.shape)
    peak = np.unravel_index(np.argmax(surface), surface.shape)
    return tuple(int(p) if p <= size // 2 else int(p) - size for p, size in zip(peak, surface.shape))


def crawl(a, b):
    """The mean change from a to b, in levels, where they overlap once the movement is taken out."""
    down, right = shift_between(a, b)
    height, width = a.shape
    moved = b[max(down, 0):height + min(down, 0), max(right, 0):width + min(right, 0)]
    still = a[max(-down, 0):height + min(-down, 0), max(-right, 0):width + min(-right, 0)]
    return float(np.mean(np.abs(moved - still)))


def command_stats(args):
    print(f'{"":24} frames  grain (least-most)   crawl')
    for label, path in args.panels:
        grains, crawls, previous = [], [], None
        for image in frames(path):
            luma = np.asarray(crop(image, args.box), dtype=np.float64) @ np.array(LUMA)
            grains.append(grain(luma))
            if previous is not None:
                crawls.append(crawl(previous, luma))
            previous = luma
        if not grains:
            raise ClipError(f'{path}: no frame')
        print(f'{label:24} {len(grains):6}  {np.mean(grains):5.2f} ({min(grains):.2f}-{max(grains):.2f})'
              f'   {np.mean(crawls) if crawls else 0:5.2f}')


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest='command', required=True)
    for name, run in (('side', command_side), ('flip', command_flip), ('stats', command_stats)):
        command = commands.add_parser(name)
        command.set_defaults(run=run)
        if name != 'stats':
            command.add_argument('out', type=Path)
            command.add_argument('--scale', type=int, default=1)
        command.add_argument('--box', type=parse_box)
        if name == 'side':
            command.add_argument('--start', type=float, default=0.0)
            command.add_argument('--seconds', type=float)
            command.add_argument('--repeat', type=int, default=1, help='video frames for each frame (a sweep: 2 or 3)')
        if name == 'flip':
            command.add_argument('--ms', type=int, default=DEFAULT_FLIP_MS)
        command.add_argument('panels', type=parse_panel, nargs='+', metavar='LABEL=PATH')
    args = parser.parse_args(argv)
    args.run(args)


if __name__ == '__main__':
    try:
        main()
    except (ClipError, OSError) as error:
        print(f'clips.py: {error}', file=sys.stderr)
        sys.exit(2)
