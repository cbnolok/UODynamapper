#!/usr/bin/env python3
"""Stills of fixed views and a zoom sweep, for a before/after clip (before_after_video.py) of a visual change.

  capture_views.py LABEL --binary BIN [--tree TREE] [--style STYLE] [--time TIME] [--camera C] [--window WxH]
                   [--view NAME:X,Y,Z:ZOOM,ZOOM,... ...] [--sweep X,Y,Z:FROM:TO:FRAMES | --no-sweep] [--out DIR]

One launch through the visual harness's preview rules (Desktop 4, isolated settings, the preview lock, water, lava
and fog drift frozen). Each view is captured once the frame is stable, as OUT/LABEL/NAME-zZOOM.png; the sweep is
FRAMES captures from zoom FROM to TO, geometric steps, as OUT/LABEL/sweep/NNN.png. Run it once with the before
binary and tree and once with the after ones, then give the two folders to before_after_video.py.
"""
import argparse
import os
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
DEFAULT_SCRATCH = Path('/home/claudio/rust-target/uodynamapper-scratch/renderer-profiling')
os.environ.setdefault('HP_SCRATCH', str(DEFAULT_SCRATCH))
sys.path[:0] = [str(HERE), str(REPO / 'skills/renderer-reference-validation/scripts')]
import gp_measure as gp  # noqa: E402
import hp_measure as hp  # noqa: E402
import visual_harness as vh  # noqa: E402
import frame_benchmark as fb  # noqa: E402

MAP = 1
DEFAULT_VIEWS = ('city:1496,1628,10:0.5,1,2', 'mountains:2542,488,-5:0.5,1,2', 'field:2111,810,0:0.5,1,2')
DEFAULT_SWEEP = '2542,488,-5:4:0.6:90'
# Waits for the first frame after a launch and after each switch, on top of the readiness.
FIRST_FRAME_SECONDS = 3.0
SETTLE_SECONDS = 2.0
# Between a sweep step's zoom change and its capture.
SWEEP_STEP_SECONDS = 0.25


def position(text):
    x, y, z = (int(v) for v in text.split(','))
    return x, y, z


def view(text):
    name, place, zooms = text.split(':')
    return name, position(place), tuple(float(zoom) for zoom in zooms.split(','))


def sweep(text):
    place, start, end, frames = text.split(':')
    return position(place), float(start), float(end), int(frames)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('label')
    parser.add_argument('--binary', type=Path, required=True)
    parser.add_argument('--tree', type=Path, default=REPO)
    parser.add_argument('--style', default='painterly', choices=tuple(fb.STYLE_SOURCES))
    parser.add_argument('--time', default='afternoon', choices=vh.TIMES)
    parser.add_argument('--camera', default='orthographic', choices=vh.CAMERAS)
    parser.add_argument('--window', default='1900x1000')
    parser.add_argument('--view', action='append', type=view, metavar='NAME:X,Y,Z:ZOOM,...',
                        help=f'map {MAP}; default {" ".join(DEFAULT_VIEWS)}')
    parser.add_argument('--sweep', type=sweep, default=sweep(DEFAULT_SWEEP), metavar='X,Y,Z:FROM:TO:FRAMES',
                        help=f'default {DEFAULT_SWEEP}')
    parser.add_argument('--no-sweep', action='store_true')
    parser.add_argument('--out', type=Path, default=DEFAULT_SCRATCH / 'views')
    args = parser.parse_args()
    views = args.view or [view(text) for text in DEFAULT_VIEWS]
    out = args.out / args.label
    out.mkdir(parents=True, exist_ok=True)
    sockets = hp.ROOT / 'sk'
    sockets.mkdir(parents=True, exist_ok=True)
    vh.tempfile.tempdir = str(sockets)
    hp.WINDOW = tuple(int(v) for v in args.window.split('x'))
    launch_args = hp.LaunchArgs(args.binary, args.tree)
    launch_args.window = hp.WINDOW
    ctx = vh.Context(launch_args, f'views-{args.label}')
    art, land = fb.STYLE_SOURCES[args.style]

    def capture(name, place, zoom):
        scene = (name, MAP, *place, zoom, args.time, {})
        return vh.Capture(gp.fixture(scene, args.camera), args.style, args.time, art, land)

    captures = [capture(f'{name}-z{zoom:g}', place, zoom) for name, place, zooms in views for zoom in zooms]
    launch = vh.Launch(ctx, f'views-{args.label}', captures, live=True)
    with launch.preview_lock():
        launch.start()
        try:
            launch.wait_ready(captures[0])
            state = vh.live_state(ctx.files, captures[0])
            time.sleep(FIRST_FRAME_SECONDS)
            launch.capture_png(launch.staging / 'first.png')  # the first capture after a launch is discarded
            for c in captures:
                launch.switch(c, state)
                launch.wait_ready(c)
                time.sleep(SETTLE_SECONDS)
                png, _, stable = launch.capture_stable(c)[:3]
                (out / f'{c.fixture.name}.png').write_bytes(Path(png).read_bytes())
                vh.log(f'  {c.fixture.name} stable {stable}')
            if not args.no_sweep:
                place, start, end, frames = args.sweep
                s = capture('sweep', place, start)
                launch.switch(s, state)
                launch.wait_ready(s)
                time.sleep(FIRST_FRAME_SECONDS)
                (out / 'sweep').mkdir(exist_ok=True)
                for i in range(frames):
                    zoom = start * (end / start) ** (i / max(frames - 1, 1))
                    launch.request({'command': 'set', 'key': 'zoom', 'value': zoom})
                    time.sleep(SWEEP_STEP_SECONDS)
                    png = launch.capture_png(launch.staging / f'sweep{i:03}.png')
                    (out / 'sweep' / f'{i:03}.png').write_bytes(png.read_bytes())
            vh.log(f'errors: {launch.log_errors()}')
        finally:
            launch.stop()
    print(out)


if __name__ == '__main__':
    main()
