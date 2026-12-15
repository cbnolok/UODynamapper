#!/usr/bin/env python3
"""Hidden-pixel measurement (docs/agent_notes/hidden_pixel_work.md): per scene and style, the render diagnostics (pipeline statistics and GPU pass
times, HPDIAG line of the scratch build) with statics on and off, and optional captures for the marker diffs.
Also the base of the renderer-profiling skill's launches: HpLaunch (diagnostics on, uncapped, vsync off, extra
environment), the shared BENCHMARK_RUNNING marker and LaunchArgs.

  hp_measure.py run OUT.json --label L --binary BIN --tree TREE [--env K=V ...] [--style ...] [--scene ...]
                [--capture] [--no-off] [--sample S] [--bench [--owner NAME]]

A build without the prototype's HPDIAG line gives the GPU time of its render diagnostics' summary line instead
(`RENDER_SUMMARY`): its total as `render/total/elapsed_gpu`, so hp_summary.py --gpu reads it, the rest under `dev/`.
"""
import argparse
import contextlib
import json
import os
import re
import statistics
import sys
import time
from pathlib import Path

REPO = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(REPO / 'skills/renderer-reference-validation/scripts'))
import visual_harness as vh  # noqa: E402
import frame_benchmark as fb  # noqa: E402

# The preview helper refuses more than 300 s: a launch measures at most SCENES_PER_LAUNCH scenes of one map (a map's
# seven scenes with statics on and off took about 175 s).
SCENES_PER_LAUNCH = 8

SCRATCH = Path('/home/claudio/rust-target/uodynamapper-scratch')
# Launch directories, sockets and outputs: HP_SCRATCH, by default a folder of the shared scratch.
ROOT = Path(os.environ.get('HP_SCRATCH', SCRATCH / 'hidden-pixels'))
# The shared timing lock (agent-rules.md): created for each timed launch only, with the owner, date and PID.
BENCHMARK_LOCK = SCRATCH / 'BENCHMARK_RUNNING'
BENCHMARK_POLL_SECONDS = 2
# How long a launch waits after releasing it (agent-rules.md), so the next launch of a chain, in this process or the
# next, does not retake it before the agents waiting for it see it free.
BENCHMARK_RELEASE_PAUSE_SECONDS = 10
BENCHMARK_OWNER = 'hidden-pixels agent (hidden pixel work: prototype timings)'
WINDOW = (1900, 1000)
TIME_OF_DAY = 'afternoon'
WARMUP_SECONDS = 3.0
DEFAULT_SAMPLE_SECONDS = 5.0
SAMPLE_INTERVAL_SECONDS = 0.5
# (name, map, x, y, z, zoom, world_rendering settings)
SCENES = (
    ('city-britain', 1, 1496, 1628, 10, 1.0, {}),
    ('yew-forest', 1, 620, 1020, 0, 1.0, {}),
    ('deceit-dungeon', 1, 5317, 742, 0, 1.0, {}),
    ('ter-mur-hall', 5, 664, 3427, 15, 0.75, {'show_only_player_floor': True}),
    ('britain-house-zcut', 1, 1409, 1596, 30, 1.0, {'show_only_player_floor': True}),
    ('land-mountains', 1, 2542, 488, -5, 1.0, {}),
    ('trammel-overview', 1, 2550, 2025, 0, 50.0, {}),
    ('cave-black', 1, 2557, 499, 0, 1.0, {'show_only_player_floor': True, 'cave_surroundings': 'black'}),
)
DIAGNOSTICS = (('enable_render_diagnostics', True), ('dump_to_console', True), ('dump_interval_sec', 1.0),
               ('log_render_breakdown', True))


def benchmark_owner_alive(text):
    """Whether the lock's PID runs: None when its first line names none."""
    match = re.search(r'\bpid\s*[=:]?\s*(\d+)', text.splitlines()[0] if text else '', re.IGNORECASE)
    return None if not match else Path(f'/proc/{match.group(1)}').exists()


def wait_benchmark_free():
    reported = None
    while BENCHMARK_LOCK.exists():
        try:
            text = BENCHMARK_LOCK.read_text()
        except OSError:
            continue
        if benchmark_owner_alive(text) is False:
            vh.log(f'  BENCHMARK_RUNNING of a dead PID removed: {text.strip()}')
            BENCHMARK_LOCK.unlink(missing_ok=True)
            continue
        if text != reported:
            vh.log(f'  waiting for BENCHMARK_RUNNING: {text.strip()}')
            reported = text
        time.sleep(BENCHMARK_POLL_SECONDS)


@contextlib.contextmanager
def benchmark_hold(enabled):
    if not enabled:
        yield
        return
    while True:
        wait_benchmark_free()
        # Stamped when created, not when the wait began: created exclusively (noclobber), never over another's.
        mine = f'{BENCHMARK_OWNER} {time.strftime("%Y-%m-%d %H:%M:%S")} pid {os.getpid()}\n'
        try:
            with open(BENCHMARK_LOCK, 'x') as lock:
                lock.write(mine)
            break
        except FileExistsError:
            continue
    try:
        yield
    finally:
        try:
            if BENCHMARK_LOCK.read_text() == mine:
                BENCHMARK_LOCK.unlink()
        except OSError:
            pass
        time.sleep(BENCHMARK_RELEASE_PAUSE_SECONDS)


def fixture(scene):
    name, map_id, x, y, z, zoom, world = scene
    return vh.Fixture(name=name, guards='hidden pixels', tier='full', tags=(), map=map_id, x=x, y=y, z=z,
                      zoom=zoom, camera='orthographic', times=(TIME_OF_DAY,), styles=(), sources={},
                      quick_sources={}, settings={'world_rendering': dict(world)}, tolerance=None)


# A dev build's render diagnostics, once a second: "Render | total gpu 5.45 ms | main3d 4.05 ms | ... | frag main3d
# 7.51M | ...". Its fields: a name, a number and a unit, ms or M (millions).
RENDER_SUMMARY = 'Render | total gpu'
RENDER_FIELD = re.compile(r'^(.*?)\s+(-?[0-9.]+)\s*(ms|M)?$')
ANSI_ESCAPE = re.compile(r'\x1b\[[0-9;]*m')
MILLION = 1e6


def parse_render_summary(text):
    """The dev build's render summary lines, each a dump: the total GPU time as `render/total/elapsed_gpu`, every other
    field as `dev/<name>`."""
    dumps = []
    for line in text.splitlines():
        line = ANSI_ESCAPE.sub('', line)
        at = line.find(RENDER_SUMMARY)
        if at < 0:
            continue
        values = {}
        for field in line[at + len('Render |'):].split('|'):
            match = RENDER_FIELD.match(field.strip())
            if not match:
                continue
            name = match.group(1).replace(' ', '_')
            value = float(match.group(2)) * (MILLION if match.group(3) == 'M' else 1.0)
            values['render/total/elapsed_gpu' if name == 'total_gpu' else f'dev/{name}'] = value
        if values:
            dumps.append(values)
    return dumps


def parse_hpdiag(text):
    """The prototype's HPDIAG lines, each a dump; a dev build's render summaries where there are none."""
    dumps = []
    for line in text.splitlines():
        at = line.find('HPDIAG')
        if at < 0:
            continue
        values = {}
        for token in line[at + len('HPDIAG'):].split():
            path, _, value = token.partition('=')
            try:
                values[path] = float(value)
            except ValueError:
                pass
        if values:
            dumps.append(values)
    return dumps or parse_render_summary(text)


def medians(dumps):
    keys = sorted({key for dump in dumps for key in dump})
    return {key: statistics.median([dump[key] for dump in dumps if key in dump]) for key in keys}


class HpLaunch(vh.Launch):
    def __init__(self, ctx, launch_id, captures, env, args):
        super().__init__(ctx, launch_id, captures, live=True)
        self.env, self.args = env, args
        prefs = self.dir / 'assets/settings/user_preferences.toml'
        prefs.write_text(vh.toml_set(prefs.read_text(), 'performance', 'frame_limit_enabled', False)[0])
        graphics = self.dir / 'assets/settings/graphics.toml'
        graphics.write_text(vh.toml_set(graphics.read_text(), 'graphics', 'vsync', False)[0])
        world = self.dir / 'assets/settings/world_rendering.toml'
        text = world.read_text()
        for key, value in DIAGNOSTICS:
            text = vh.toml_set(text, 'diagnostics', key, value)[0]
        world.write_text(text)
        if getattr(args, 'no_fog', False):
            presets = self.dir / 'cache/settings/shaders/land.toml'
            text = presets.read_text()
            for style in vh.STYLES:
                for period in vh.TIMES:
                    text = vh.toml_set(text, f'{style}.{period}.lighting', 'enable_fog', 0, required=False)[0]
            presets.write_text(text)

    def start(self):
        saved = {key: os.environ.get(key) for key in self.env}
        os.environ.update(self.env)
        try:
            super().start()
        finally:
            for key, value in saved.items():
                if value is None:
                    os.environ.pop(key, None)
                else:
                    os.environ[key] = value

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
            time.sleep(SAMPLE_INTERVAL_SECONDS)
        text = path.read_bytes()[begin:].decode(errors='replace') if path and path.exists() else ''
        dumps = parse_hpdiag(text)
        # The first dump may straddle the switch.
        status = self.request({'command': 'status'})
        return {'diag': medians(dumps[1:] or dumps), 'dumps': len(dumps),
                'first': dumps[0] if dumps else {}, 'last': dumps[-1] if dumps else {},
                'art': status.get('art'), 'terrain': status.get('terrain'),
                'frame_ms': statistics.median(frames) if frames else None,
                'gpu_busy': statistics.median(busy) if busy else None}

    def shot(self, name):
        # The app clears a pending capture once it sees the file: the discard goes only after the next capture.
        base = self.staging
        discard = self.capture_png(base / f'{name}.discard.png')
        time.sleep(0.3)
        path = self.capture_png(base / f'{name}.png')
        discard.unlink(missing_ok=True)
        return str(path)

    def measure(self):
        results = []
        # BENCHMARK_RUNNING outside, the preview lock inside (agent-rules.md).
        with benchmark_hold(self.args.bench), self.preview_lock():
            self.start()
            try:
                self.wait_ready(self.captures[0])
                state = vh.live_state(self.ctx.files, self.captures[0])
                for capture in self.captures:
                    f = capture.fixture
                    self.switch(capture, state)
                    status = self.wait_ready(capture)
                    time.sleep(WARMUP_SECONDS)
                    row = {'scene': f.name, 'style': capture.style, 'on': self.sample(self.args.sample)}
                    if self.args.capture:
                        row['png_on'] = self.shot(f'{f.name}.{capture.style}.on')
                    if not self.args.no_off:
                        self.request({'command': 'set', 'key': 'enable_statics', 'value': False})
                        state['settings']['enable_statics'] = False
                        self.wait_terrain([f.x, f.y, f.z, f.map])
                        time.sleep(WARMUP_SECONDS)
                        row['off'] = self.sample(self.args.sample)
                        if self.args.capture:
                            row['png_off'] = self.shot(f'{f.name}.{capture.style}.off')
                    results.append(row)
                    on = row['on']
                    vh.log(f"  {f.name} {capture.style}: frame {on['frame_ms']} ms, dumps {on['dumps']}, "
                           f"keys {len(on['diag'])}")
            finally:
                self.stop()
        return results


WALK_SCENE = ('walk-field', 1, 2111, 817, 0, 1.0, {})
WALK_KEY = 'KeyW'
WALK_SECONDS = 20.0


class WalkLaunch(HpLaunch):
    def measure(self):
        results = []
        # BENCHMARK_RUNNING outside, the preview lock inside (agent-rules.md).
        with benchmark_hold(self.args.bench), self.preview_lock():
            self.start()
            try:
                capture = self.captures[0]
                f = capture.fixture
                self.wait_ready(capture)
                time.sleep(WARMUP_SECONDS)
                still = self.sample(self.args.sample)
                before = self.request({'command': 'status'})
                log_path = self.app_log()
                begin = log_path.stat().st_size
                self.request({'command': 'key', 'key': WALK_KEY, 'state': 'press'})
                pending, frames, last = [], [], None
                try:
                    end = time.monotonic() + WALK_SECONDS
                    while time.monotonic() < end:
                        status = self.request({'command': 'status'})
                        if status.get('frame_ms') and status.get('total_frames') != last:
                            frames.append(status['frame_ms'])
                            last = status.get('total_frames')
                        pending.append(((status.get('art') or {}).get('pending_chunk_builds'),
                                        (status.get('terrain') or {}).get('unbuilt_chunks')))
                        time.sleep(SAMPLE_INTERVAL_SECONDS)
                finally:
                    self.request({'command': 'key', 'key': WALK_KEY, 'state': 'release'})
                after = self.request({'command': 'status'})
                dumps = parse_hpdiag(log_path.read_bytes()[begin:].decode(errors='replace'))
                long_frames = {k: v - (before.get('long_frames') or {}).get(k, 0)
                               for k, v in (after.get('long_frames') or {}).items()}
                results.append({'scene': f.name, 'style': capture.style, 'on': still,
                                'walk': {'first': dumps[0] if dumps else {}, 'last': dumps[-1] if dumps else {},
                                         'diag': medians(dumps),
                                         'frame_ms': statistics.median(frames) if frames else None,
                                         'frames': frames, 'pending': pending, 'long_frames': long_frames,
                                         'longest_ms': after.get('longest_frame_ms'),
                                         'start': before.get('position'), 'end': after.get('position')}})
                vh.log(f"  walk {capture.style}: {before.get('position')} -> {after.get('position')}, "
                       f"long {long_frames}")
            finally:
                self.stop()
        return results


class LaunchArgs:
    def __init__(self, binary, tree):
        self.root, self.window, self.packages, self.binary, self.tree = (ROOT, WINDOW, Path(vh.DEFAULT_PACKAGES),
                                                                         binary, tree)


def run(args):
    sockets = ROOT / 'sk'
    sockets.mkdir(parents=True, exist_ok=True)
    vh.tempfile.tempdir = str(sockets)
    env = dict(item.split('=', 1) for item in args.env)
    rows = json.loads(args.out.read_text()) if args.out.exists() else []
    scenes = [scene for scene in SCENES if not args.scene or scene[0] in args.scene]
    if args.walk:
        scenes = [WALK_SCENE]
    # The app loads only the map it starts on: one launch per style and map.
    maps = sorted({scene[1] for scene in scenes})
    for style in args.style:
        art, land = fb.STYLE_SOURCES[style]
        groups = []
        for map_id in maps:
            on_map = [scene for scene in scenes if scene[1] == map_id]
            groups += [(map_id, index // SCENES_PER_LAUNCH, on_map[index:index + SCENES_PER_LAUNCH])
                       for index in range(0, len(on_map), SCENES_PER_LAUNCH)]
        for map_id, group, group_scenes in groups:
            ctx = vh.Context(LaunchArgs(args.binary, args.tree), f'hp-{args.label}')
            captures = [vh.Capture(fixture(scene), style, TIME_OF_DAY, art, land) for scene in group_scenes]
            launch_id = f'{args.label}-{style}-m{map_id}-g{group}'
            vh.log(launch_id)
            launch_class = WalkLaunch if args.walk else HpLaunch
            try:
                for row in launch_class(ctx, launch_id, captures, env, args).measure():
                    row.update({'label': args.label, 'env': env})
                    rows.append(row)
            except Exception as error:  # noqa: BLE001 - one failed launch must not lose the others
                vh.log(f'  FAILED {launch_id}: {error!r}')
            args.out.write_text(json.dumps(rows, indent=1))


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
    p.add_argument('--capture', action='store_true')
    p.add_argument('--no-off', action='store_true')
    p.add_argument('--sample', type=float, default=DEFAULT_SAMPLE_SECONDS)
    p.add_argument('--walk', action='store_true')
    p.add_argument('--bench', action='store_true', help='hold BENCHMARK_RUNNING for each launch')
    p.add_argument('--owner', help='who holds BENCHMARK_RUNNING: its first line names the agent and its task')
    p.add_argument('--no-fog', action='store_true', help='fog off in every preset (identity captures)')
    args = parser.parse_args()
    if args.owner:
        global BENCHMARK_OWNER
        BENCHMARK_OWNER = args.owner
    run(args)


if __name__ == '__main__':
    main()
