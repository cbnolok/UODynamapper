#!/usr/bin/env python3
"""Per-pass GPU profile: per scene and style, the frame time and every render pass's GPU time and pipeline statistics
("Render passes" line of the render diagnostics dump). Written for docs/agent_notes/gpu_frame_profile.md; the
renderer-profiling skill's frame_profile.py builds on its scenes, parser and launch.

  gp_measure.py run OUT.json --label L --binary BIN --tree TREE [--style ...] [--scene ...] [--camera C]
                [--toggle KEY=VALUE ...] [--env K=V ...] [--sample S] [--bench]

--toggle samples each scene again after each control-socket `set` (e.g. enable_statics=false), then restores it.
"""
import argparse
import fcntl
import json
import os
import re
import statistics
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
# Launch directories and sockets: HP_SCRATCH (hp_measure.py), by default this study's folder of the shared scratch.
os.environ.setdefault('HP_SCRATCH', '/home/claudio/rust-target/uodynamapper-scratch/gpu-profile')
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(REPO / 'skills/renderer-reference-validation/scripts'))
import hp_measure as hp  # noqa: E402
import visual_harness as vh  # noqa: E402
import frame_benchmark as fb  # noqa: E402

hp.BENCHMARK_OWNER = 'gpu-profile agent (GPU frame profile: per-pass timings)'
# Every launch's environment unless --env overrides it. Without immediate presents the hidden window can follow the
# compositor's refresh, which pinned frame times at 16.67 ms on 2026-12-07 while the GPU timings stayed valid.
DEFAULT_ENV = {'MESA_VK_WSI_PRESENT_MODE': 'immediate'}
# (name, map, x, y, z, zoom, time, world settings)
SCENES = (
    ('city-britain', 1, 1496, 1628, 10, 1.0, 'afternoon', {}),
    ('land-mountains', 1, 2542, 488, -5, 1.0, 'afternoon', {}),
    ('dagger-isle-snow', 1, 4086, 590, 0, 1.0, 'afternoon', {}),
    ('city-britain-night', 1, 1496, 1628, 10, 1.0, 'night', {}),
    ('zoomout-britain', 1, 1496, 1628, 10, 4.9, 'afternoon', {}),
    ('trammel-overview', 1, 2550, 2025, 0, 50.0, 'afternoon', {}),
    ('water-docks', 1, 1500, 1750, 0, 1.0, 'afternoon', {}),
    ('mobiles-planter', 1, 1480, 1702, 0, 1.0, 'afternoon', {},
     ({'x': 1480, 'y': 1702, 'z': 0, 'body': 86, 'facing': 4}, {'x': 1482, 'y': 1702, 'z': 0, 'body': 200, 'facing': 3})),
)
PASSES_LINE = 'Render passes'
COUNT = re.compile(r'^(-?[0-9.]+)([KM]?)$')
SCALE = {'': 1.0, 'K': 1e3, 'M': 1e6}
PASS_FIELD = re.compile(r'^(\S+) ([0-9.+-]+) ms(?: \((.*)\))?$')
STAT_FIELD = re.compile(r'^(.*?) ([0-9.KM+-]+)$')


def parse_count(text):
    match = COUNT.match(text)
    return float(match.group(1)) * SCALE[match.group(2)] if match else None


def parse_passes(text):
    dumps = []
    for line in text.splitlines():
        line = hp.ANSI_ESCAPE.sub('', line)
        at = line.find(PASSES_LINE)
        if at < 0:
            continue
        passes = {}
        for field in line[at + len(PASSES_LINE):].split(' | ')[1:]:
            match = PASS_FIELD.match(field.strip())
            if not match:
                continue
            entry = {'gpu': [float(v) for v in match.group(2).split('+')]}
            for stat in (match.group(3) or '').split(', '):
                stat_match = STAT_FIELD.match(stat.strip())
                if stat_match:
                    entry[stat_match.group(1)] = [parse_count(v) for v in stat_match.group(2).split('+')]
            passes[match.group(1)] = entry
        dumps.append(passes)
    return dumps


def pass_medians(dumps):
    out = {}
    for name in sorted({name for dump in dumps for name in dump}):
        stats = {}
        for stat in sorted({stat for dump in dumps if name in dump for stat in dump[name]}):
            views = max(len(dump[name][stat]) for dump in dumps if name in dump and stat in dump[name])
            stats[stat] = [statistics.median([dump[name][stat][view] for dump in dumps
                                              if name in dump and stat in dump[name]
                                              and len(dump[name][stat]) > view and dump[name][stat][view] is not None]
                                             or [0.0]) for view in range(views)]
        out[name] = stats
    return out


def fixture(scene, camera):
    name, map_id, x, y, z, zoom, _, world = scene[:8]
    mobiles = tuple(dict(mobile, mount=0, clip_secs=0.0) for mobile in (scene[8] if len(scene) > 8 else ()))
    return vh.Fixture(name=name, guards='gpu profile', tier='full', tags=(), map=map_id, x=x, y=y, z=z,
                      zoom=zoom, camera=camera, times=(scene[6],), styles=(), sources={},
                      quick_sources={}, settings={'world_rendering': dict(world)}, tolerance=None, mobiles=mobiles)


class GpLaunch(hp.HpLaunch):
    # vh.Launch.place_mobiles reads it; the harness's own launch classes set it.
    spawned = False

    def sample(self, seconds):
        path = self.app_log()
        begin = path.stat().st_size if path and path.exists() else 0
        frames, busy, last = [], [], None
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            status = self.request({'command': 'status'})
            total = status.get('total_frames')
            if status.get('frame_ms') and total != last:
                frames.append(status['frame_ms'])
                last = total
            try:
                busy.append(int(fb.GPU_BUSY.read_text()))
            except (OSError, ValueError):
                pass
            time.sleep(hp.SAMPLE_INTERVAL_SECONDS)
        text = path.read_bytes()[begin:].decode(errors='replace') if path and path.exists() else ''
        dumps = parse_passes(text)
        summary = hp.parse_render_summary(text)
        status = self.request({'command': 'status'})
        # The first dump may straddle the switch.
        return {'passes': pass_medians(dumps[1:] or dumps), 'dumps': len(dumps), 'raw': dumps,
                'summary': hp.medians(summary[1:] or summary),
                'art': status.get('art'), 'mobiles': status.get('mobiles'),
                'static_lights': status.get('static_lights'),
                'frame_ms': statistics.median(frames) if frames else None, 'frames': frames,
                'gpu_busy': statistics.median(busy) if busy else None}

    def settings_in_force(self):
        """The value in force of every setting the control command `set` takes."""
        status = self.request({'command': 'status'})
        control = status['control']
        return status['render'] | control['settings'] | {'zoom': control['zoom']}

    def measure(self):
        results = []
        with hp.benchmark_hold(self.args.bench), self.preview_lock():
            try:
                # Inside the try: an app whose socket never came still runs, and must end before the next launch.
                self.start()
                self.wait_ready(self.captures[0])
                state = vh.live_state(self.ctx.files, self.captures[0])
                for capture in self.captures:
                    f = capture.fixture
                    log_path = self.app_log()
                    log_begin = log_path.stat().st_size if log_path and log_path.exists() else 0
                    self.switch(capture, state)
                    self.wait_ready(capture)
                    self.place_mobiles(capture)
                    time.sleep(hp.WARMUP_SECONDS)
                    row = {'scene': f.name, 'style': capture.style, 'time': capture.time, 'camera': f.camera,
                           'log': str(log_path), 'log_begin': log_begin, 'on': self.sample(self.args.sample)}
                    for toggle in self.args.toggle:
                        key, _, value = toggle.partition('=')
                        before = self.settings_in_force()
                        now = before | {key: json.loads(value)}
                        self.request({'command': 'set', 'key': key, 'value': now[key]})
                        # The statics that the toggle before this one took away have to be back too.
                        self.control.wait_for_scene(self.socket, vh.SCENE_WAIT_SECONDS, statics=now['enable_statics'])
                        time.sleep(hp.WARMUP_SECONDS)
                        row[toggle] = self.sample(self.args.sample)
                        # Set back at once: the next toggle is sampled without this one, the next scene without any.
                        self.request({'command': 'set', 'key': key, 'value': before[key]})
                    results.append(row)
                    on = row['on']
                    vh.log(f"  {f.name} {capture.style}: frame {on['frame_ms']} ms, dumps {on['dumps']}, "
                           f"passes {len(on['passes'])}")
            finally:
                self.stop()
        return results


def append_rows(out, new_rows):
    """Appends to the result file under a lock, re-reading it first: several runs may share it."""
    with open(out.with_suffix('.lock'), 'w') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        rows = json.loads(out.read_text()) if out.exists() else []
        out.write_text(json.dumps(rows + new_rows, indent=1))


def run(args):
    sockets = hp.ROOT / 'sk'
    sockets.mkdir(parents=True, exist_ok=True)
    vh.tempfile.tempdir = str(sockets)
    for style in args.style:
        rows = []
        art, land = fb.STYLE_SOURCES[style]
        scenes = [scene for scene in SCENES if (scene[0] in args.scene if args.scene else len(scene) <= 8)
                  and (scene[6] != 'night' or style != 'classic' or args.night_classic)]
        ctx = vh.Context(hp.LaunchArgs(args.binary, args.tree), f'gp-{args.label}')
        captures = [vh.Capture(fixture(scene, args.camera), style, scene[6], art, land) for scene in scenes]
        launch_id = f'{args.label}-{style}-{args.camera[:5]}'
        vh.log(launch_id)
        env = DEFAULT_ENV | dict(item.split('=', 1) for item in args.env)
        try:
            for row in GpLaunch(ctx, launch_id, captures, env, args).measure():
                row.update({'label': args.label, 'env': env, 'tree': str(args.tree)})
                rows.append(row)
        except Exception as error:  # noqa: BLE001 - one failed launch must not lose the others
            vh.log(f'  FAILED {launch_id}: {error!r}')
        append_rows(args.out, rows)


def main():
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest='command', required=True)
    p = sub.add_parser('run')
    p.add_argument('out', type=Path)
    p.add_argument('--label', required=True)
    p.add_argument('--binary', type=Path, required=True)
    p.add_argument('--tree', type=Path, required=True)
    p.add_argument('--env', action='append', default=[])
    p.add_argument('--style', nargs='+', default=['classic', 'enhanced', 'kr', 'painterly'])
    p.add_argument('--scene', nargs='*')
    p.add_argument('--camera', default='orthographic', choices=vh.CAMERAS)
    p.add_argument('--toggle', action='append', default=[])
    p.add_argument('--night-classic', action='store_true')
    p.add_argument('--sample', type=float, default=hp.DEFAULT_SAMPLE_SECONDS)
    p.add_argument('--bench', action='store_true')
    args = parser.parse_args()
    run(args)


if __name__ == '__main__':
    main()
