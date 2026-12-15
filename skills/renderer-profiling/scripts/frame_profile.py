#!/usr/bin/env python3
"""Frame profile of the renderer (skills/renderer-profiling/SKILL.md): per style and scene, the wall-clock frame
time, every render pass's GPU time, the GPU busy share, the CPU time per thread and the long frames.

  frame_profile.py run OUT.json --label L --binary BIN [--tree TREE] [--style ...] [--scene ...] [--camera C]
                   [--window WxH] [--cap FPS] [--no-diag] [--walk] [--toggle KEY=VALUE ...] [--env K=V ...]
                   [--perf DIR [--perf-event EVENT | --perf-stat]] [--sample S] [--no-bench]
  frame_profile.py report OUT.json [--baseline LABEL] [--label L ...] [--passes N]
  frame_profile.py probe-tree OUT_TREE [--tree TREE] [--set FILE:SECTION.KEY=VALUE ...] [--replace REL=FILE ...]

`run` makes one launch per style through the visual harness's preview rules (Desktop 4, isolated settings, the
preview lock) and visits the scenes through the control socket. Per scene, after the warm-up, it samples:
- frame_ms and fps: wall clock over the app's frame counter (status.total_frames);
- passes: the median GPU ms of each pass of the log's "Render passes" line, one figure per view, first dump dropped;
- busy: the mean of amdgpu's gpu_busy_percent;
- cpu_ms: the process's CPU time a frame, from /proc/PID/task/*/schedstat; threads: the busiest threads;
- long: the frames over 33, 66 and 100 ms (status.long_frames) during the sample.
Rows append to OUT.json, so interleaved runs can share it. Labels use lowercase letters, digits, '-', '_' and '.'.

`report` prints per label the medians of the frame, the GPU sum and the costliest passes, with the deltas against a
baseline label. `probe-tree` makes a symlink farm of TREE's dynamapper/assets with chosen files replaced: a tree for
--tree that differs from TREE in one setting or shader.

Launch directories and sockets go under $HP_SCRATCH, by default
/home/claudio/rust-target/uodynamapper-scratch/renderer-profiling; OUT.json goes where you say.
"""
import argparse
import json
import os
import shutil
import statistics
import sys
import time
import tomllib
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
DEFAULT_SCRATCH = '/home/claudio/rust-target/uodynamapper-scratch/renderer-profiling'
os.environ.setdefault('HP_SCRATCH', DEFAULT_SCRATCH)
sys.path[:0] = [str(HERE), str(REPO / 'skills/renderer-reference-validation/scripts')]
import gp_measure as gp  # noqa: E402
import hp_measure as hp  # noqa: E402
import visual_harness as vh  # noqa: E402
import frame_benchmark as fb  # noqa: E402

hp.BENCHMARK_OWNER = 'renderer-profiling frame_profile.py'
# A player's run: every core at normal priority, not the harness's low-priority wrapper.
vh.LOWPRIO = Path('/nonexistent')

# The open field west of Yew, the walking field of the renderer-reference-validation skill.
gp.SCENES = gp.SCENES + (('open-field', 1, 2111, 810, 0, 1.0, 'afternoon', {}),)
DEFAULT_SCENES = ('city-britain', 'land-mountains', 'zoomout-britain')
STYLES = ('classic', 'enhanced', 'kr', 'painterly')
DEFAULT_WINDOW = '1900x1000'
DEFAULT_SAMPLE_SECONDS = 8.0
BUSY_INTERVAL_SECONDS = 0.25
TOP_THREADS = 14
LOG_THREADS = 6
WALK_KEY = 'KeyW'
# The walk starts this long before the sample, so the sample sees steady walking.
WALK_LEAD_SECONDS = 1.0
# The render diagnostics off, as the shipped settings have them, for CPU figures at a cap.
DIAGNOSTICS_OFF = (('enable_render_diagnostics', False), ('dump_to_console', False), ('log_render_breakdown', False))
DEFAULT_PERF_EVENT = 'cpu-clock:u -F 997'
PERF_CALL_GRAPH = 'dwarf,16384'
PERF_STAT_EVENTS = 'task-clock:u,instructions:u,cycles:u'
PERF_STAT_INTERVAL_MS = 1000
# report: the passes shown by default, costliest in the baseline first.
DEFAULT_REPORT_PASSES = 8
# report: passes cheaper than this in the baseline are left out.
MIN_REPORT_PASS_MS = 0.05
METRIC_WIDTH = 34
# report: a label whose statics count differs from the baseline's by more than this share gets a warning.
STATICS_MISMATCH_SHARE = 0.1


# -- run ------------------------------------------------------------------------------------------------------------

def find_pid(socket, binary):
    """The app's PID: the process running `binary` whose environment names this launch's control socket."""
    for proc in Path('/proc').iterdir():
        if not proc.name.isdigit():
            continue
        try:
            if os.readlink(proc / 'exe') == str(binary) and str(socket).encode() in (proc / 'environ').read_bytes():
                return int(proc.name)
        except OSError:
            pass
    raise RuntimeError(f'no process of {binary} with the control socket {socket}')


def perf_control(directory, command):
    with open(directory / 'ctl', 'w') as ctl:
        ctl.write(command + '\n')
    with open(directory / 'ack') as ack:
        ack.readline()


def perf_wrapper(args, name):
    """A launcher script that runs the binary under perf, its counting off until perf_control enables it."""
    d = args.perf.resolve()
    d.mkdir(parents=True, exist_ok=True)
    for fifo in ('ctl', 'ack'):
        if not (d / fifo).exists():
            os.mkfifo(d / fifo)
    wrapper = d / f'{name}.sh'
    control = f'--control fifo:{d}/ctl,{d}/ack'
    if args.perf_stat:
        # perf stat does not pass the harness's stop on to the app: the wrapper does.
        wrapper.write_text(
            f'#!/bin/sh\nLC_ALL=C perf stat -I {PERF_STAT_INTERVAL_MS} -x, -D -1 {control} -e {PERF_STAT_EVENTS} '
            f'-o {d}/{name}.stat -- {args.app_binary} "$@" &\n'
            'p=$!\ntrap \'pkill -TERM -P $p; kill -TERM $p\' TERM INT HUP\nwait $p\n')
    else:
        wrapper.write_text(
            f'#!/bin/sh\nexec perf record -q -D -1 {control} -e {args.perf_event} --user-callchains '
            f'--call-graph {PERF_CALL_GRAPH} -o {d}/{name}.data -- {args.app_binary} "$@"\n')
    wrapper.chmod(0o755)
    return wrapper


def thread_times(pid):
    """Per thread of the process: its name and its CPU time so far, in ms."""
    out = {}
    for task in Path(f'/proc/{pid}/task').iterdir():
        try:
            name = (task / 'comm').read_text().strip()
            out[int(task.name)] = (name, int((task / 'schedstat').read_text().split()[0]) / 1e6)
        except OSError:
            pass
    return out


class ProfileLaunch(gp.GpLaunch):
    def __init__(self, *args):
        super().__init__(*args)
        if self.args.cap:
            prefs = self.dir / 'assets/settings/user_preferences.toml'
            text = vh.toml_set(prefs.read_text(), 'performance', 'frame_limit_enabled', True)[0]
            prefs.write_text(vh.toml_set(text, 'performance', 'target_fps', self.args.cap)[0])
        if self.args.no_diag:
            world = self.dir / 'assets/settings/world_rendering.toml'
            text = world.read_text()
            for key, value in DIAGNOSTICS_OFF:
                text = vh.toml_set(text, 'diagnostics', key, value)[0]
            world.write_text(text)
        self.pid = None

    def sample(self, seconds):
        if self.pid is None:
            self.pid = find_pid(self.socket, self.args.app_binary)
        path = self.app_log()
        begin = path.stat().st_size if path and path.exists() else 0
        if self.args.walk:
            self.request({'command': 'key', 'key': WALK_KEY, 'state': 'press'})
            time.sleep(WALK_LEAD_SECONDS)
        if self.args.perf:
            perf_control(self.args.perf.resolve(), 'enable')
        busy = []
        s0 = self.request({'command': 'status'})
        t0 = time.monotonic()
        c0 = thread_times(self.pid)
        while time.monotonic() - t0 < seconds:
            time.sleep(BUSY_INTERVAL_SECONDS)
            try:
                busy.append(int(fb.GPU_BUSY.read_text()))
            except (OSError, ValueError):
                pass
        s1 = self.request({'command': 'status'})
        t1 = time.monotonic()
        c1 = thread_times(self.pid)
        if self.args.perf:
            perf_control(self.args.perf.resolve(), 'disable')
        if self.args.walk:
            self.request({'command': 'key', 'key': WALK_KEY, 'state': 'release'})
        frames = s1['total_frames'] - s0['total_frames']
        wall_ms = (t1 - t0) * 1e3
        cpu = {}
        for tid, (name, ms) in c1.items():
            spent = ms - c0.get(tid, (name, 0.0))[1]
            if spent > 0:
                cpu[f'{name}:{tid}'] = spent / frames
        text = path.read_bytes()[begin:].decode(errors='replace') if path and path.exists() else ''
        dumps = gp.parse_passes(text)
        long_before = s0.get('long_frames') or {}
        return {'passes': gp.pass_medians(dumps[1:] or dumps), 'dumps': len(dumps),
                'frame_ms': wall_ms / frames, 'fps': frames / wall_ms * 1e3,
                'busy': statistics.mean(busy) if busy else None,
                'cpu_ms': sum(cpu.values()), 'cpu_pct': sum(cpu.values()) * frames / wall_ms * 100,
                'threads': dict(sorted(cpu.items(), key=lambda item: -item[1])[:TOP_THREADS]),
                'long': {k: v - long_before.get(k, 0) for k, v in (s1.get('long_frames') or {}).items()},
                'size': (s1.get('window') or {}).get('logical_size'),
                'pos': [s0.get('position'), s1.get('position')], 'art': s1.get('art'), 'terrain': s1.get('terrain')}


def gpu_sum(sample):
    return sum(sum(entry.get('gpu', [])) for entry in sample['passes'].values())


def run(args):
    vh.label_dir(hp.ROOT, args.label)  # raises on a label the harness cannot use, before any launch
    sockets = hp.ROOT / 'sk'
    sockets.mkdir(parents=True, exist_ok=True)
    vh.tempfile.tempdir = str(sockets)
    hp.WINDOW = tuple(int(v) for v in args.window.split('x'))
    args.app_binary = args.binary.resolve()
    scenes = [scene for scene in gp.SCENES if scene[0] in args.scene]
    env = gp.DEFAULT_ENV | dict(item.split('=', 1) for item in args.env)
    for style in args.style:
        art, land = fb.STYLE_SOURCES[style]
        launch_id = f'{args.label}-{style}-{args.camera[:5]}'
        binary = perf_wrapper(args, launch_id) if args.perf else args.app_binary
        launch_args = hp.LaunchArgs(binary, args.tree)
        launch_args.window = hp.WINDOW
        ctx = vh.Context(launch_args, f'fp-{args.label}')
        captures = [vh.Capture(gp.fixture(scene, args.camera), style, scene[6], art, land) for scene in scenes]
        vh.log(launch_id)
        rows = []
        try:
            for row in ProfileLaunch(ctx, launch_id, captures, env, args).measure():
                for key in ('on', *args.toggle):
                    s = row[key]
                    threads = ' '.join(f"{name.split(':')[0][:14]}={ms:.2f}"
                                       for name, ms in list(s['threads'].items())[:LOG_THREADS])
                    vh.log(f"  {style:9} {row['scene']:18} {key[:22]:22} fps {s['fps']:6.1f} ms {s['frame_ms']:6.2f} "
                           f"gpu {gpu_sum(s):6.2f} busy {s['busy'] or 0:3.0f} cpu/f {s['cpu_ms']:6.2f} "
                           f"cpu% {s['cpu_pct']:4.0f} {s['size']} {s['long']} | {threads}")
                row.update(label=args.label, camera=args.camera, window=args.window, cap=args.cap, walk=args.walk,
                           no_diag=args.no_diag, env=env, tree=str(args.tree), binary=str(args.app_binary))
                rows.append(row)
        except Exception as error:  # noqa: BLE001 - one failed launch must not lose the others
            vh.log(f'  FAILED {launch_id}: {error!r}')
        gp.append_rows(args.out, rows)


# -- report ---------------------------------------------------------------------------------------------------------

def samples_of(row):
    """The row's samples: the scene as launched, then one per --toggle, named LABEL[KEY=VALUE]."""
    yield row['label'], row['on']
    for key, value in row.items():
        if '=' in key and isinstance(value, dict) and 'passes' in value:
            yield f"{row['label']}[{key}]", value


def median(values):
    values = [v for v in values if v is not None]
    return statistics.median(values) if values else None


def report(args):
    rows = json.loads(args.out.read_text())
    groups, labels = {}, []
    for row in rows:
        key = (row['style'], row['scene'], row.get('camera', 'orthographic'), row.get('window', DEFAULT_WINDOW),
               row.get('cap') or 0, bool(row.get('walk')))
        for label, sample in samples_of(row):
            if args.label and row['label'] not in args.label:
                continue
            if label not in labels:
                labels.append(label)
            groups.setdefault(key, {}).setdefault(label, []).append(sample)
    if not labels:
        sys.exit('no rows of the chosen labels')
    baseline = args.baseline or labels[0]
    for (style, scene, camera, window, cap, walk), by_label in groups.items():
        shown = [label for label in labels if label in by_label]
        base = by_label.get(baseline)
        print(f"\n{style} {scene} {camera} {window} {f'cap {cap}' if cap else 'uncapped'}{' walking' if walk else ''}"
              f"{'' if base else f' (no {baseline} here: no deltas)'}")
        print(' ' * METRIC_WIDTH + ''.join(f'{f"{label} (n={len(by_label[label])})":>24}' for label in shown))
        metrics = [('frame ms', lambda s: s.get('frame_ms')), ('GPU sum ms', gpu_sum),
                   ('GPU busy %', lambda s: s.get('busy', s.get('gpu_busy'))),
                   ('CPU ms a frame', lambda s: s.get('cpu_ms'))]
        reference = base or by_label[shown[0]]
        costs = {name: median([sum(s['passes'][name].get('gpu', [])) for s in reference if name in s['passes']])
                 for name in {name for s in reference for name in s['passes']}}
        top = sorted((name for name in costs if costs[name] >= MIN_REPORT_PASS_MS), key=lambda name: -costs[name])
        top = top[:args.passes]
        metrics += [(name, lambda s, name=name: sum(s['passes'].get(name, {}).get('gpu', [0.0]))) for name in top]
        for title, value in metrics:
            line = f'{title[:METRIC_WIDTH - 1]:{METRIC_WIDTH}}'
            base_value = median([value(s) for s in base]) if base else None
            spreads = f'{"  launches max-min":{METRIC_WIDTH}}'
            for label in shown:
                values = [x for x in (value(s) for s in by_label[label]) if x is not None]
                v = median(values)
                if v is None:
                    cell = '-'
                elif label == baseline or base_value is None:
                    cell = f'{v:.2f}'
                else:
                    cell = f'{v:.2f} {v - base_value:+.2f}'
                    if title == 'frame ms' and base_value:
                        cell += f' {(v / base_value - 1) * 100:+.1f}%'
                line += f'{cell:>24}'
                spreads += f'{f"{max(values) - min(values):.2f}" if len(values) > 1 else "-":>24}'
            print(line)
            if title == 'frame ms':
                print(spreads)
        statics = {label: median([(s.get('art') or {}).get('emitted_instances') for s in by_label[label]])
                   for label in shown}
        base_statics = statics.get(baseline)
        for label, count in statics.items():
            if base_statics and (not count or abs(count / base_statics - 1) > STATICS_MISMATCH_SHARE):
                print(f'  WARNING: {label} drew {count} static instances against {baseline}\'s {base_statics}: '
                      'does the binary match the tree?')


# -- probe-tree -----------------------------------------------------------------------------------------------------

def materialize(source, target):
    """Replace the farm's symlink at `target` with a real copy of `source`."""
    target.unlink()
    shutil.copyfile(source, target)


def probe_tree(args):
    source = args.tree.resolve() / 'dynamapper/assets'
    target = args.out.resolve() / 'dynamapper/assets'
    if target.exists():
        sys.exit(f'{target} exists: remove it with rm -r or pick another OUT_TREE')
    for directory, _, files in os.walk(source):
        rel = Path(directory).relative_to(source)
        (target / rel).mkdir(parents=True, exist_ok=True)
        for name in files:
            (target / rel / name).symlink_to(Path(directory) / name)
    for spec in args.replace:
        rel, _, file = spec.partition('=')
        if not (source / rel).is_file() or not Path(file).is_file():
            sys.exit(f'--replace {spec}: {source / rel} and {file} must both be files')
        materialize(Path(file), target / rel)
        print(f'{rel}: replaced by {file}')
    for spec in args.set:
        rel, _, assignment = spec.partition(':')
        dotted, _, literal = assignment.partition('=')
        section, _, key = dotted.rpartition('.')
        path = target / rel
        if path.is_symlink():
            materialize(source / rel, path)
        value = tomllib.loads(f'v = {literal}')['v']
        text, done = vh.toml_set(path.read_text(), section, key, value, required=False)
        if not done:
            sys.exit(f'--set {spec}: no "{key}" in [{section}] of {rel}')
        path.write_text(text)
        print(f'{rel}: [{section}] {key} = {literal}')
    print(f'probe tree: {args.out.resolve()} (pass it as --tree)')


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest='command', required=True)
    p = sub.add_parser('run', help='launch and sample; rows append to OUT')
    p.add_argument('out', type=Path)
    p.add_argument('--label', required=True)
    p.add_argument('--binary', type=Path, required=True, help='a dynamapper binary')
    p.add_argument('--tree', type=Path, default=REPO, help='the checkout whose dynamapper/assets the launch copies '
                   '(shaders and settings); default this checkout')
    p.add_argument('--env', action='append', default=[], metavar='K=V', help='extra environment for the app')
    p.add_argument('--style', nargs='+', default=list(STYLES), choices=STYLES)
    p.add_argument('--scene', nargs='+', default=list(DEFAULT_SCENES), choices=[s[0] for s in gp.SCENES])
    p.add_argument('--camera', default='orthographic', choices=vh.CAMERAS)
    p.add_argument('--toggle', action='append', default=[], metavar='KEY=VALUE',
                   help='sample each scene again after this control-socket `set`, e.g. enable_statics=false')
    p.add_argument('--window', default=DEFAULT_WINDOW, help='WxH; 2880x1692 for fullscreen on this laptop')
    p.add_argument('--cap', type=int, default=0, metavar='FPS', help='frame limiter on at FPS (default uncapped)')
    p.add_argument('--no-diag', action='store_true', help='render diagnostics off (no pass times): CPU figures')
    p.add_argument('--walk', action='store_true', help=f'hold {WALK_KEY} (walk north) while sampling')
    p.add_argument('--perf', type=Path, metavar='DIR', help='run under perf, recording only while sampling')
    p.add_argument('--perf-event', default=DEFAULT_PERF_EVENT, help='perf record -e (default %(default)s)')
    p.add_argument('--perf-stat', action='store_true', help='perf stat counters instead of perf record samples')
    p.add_argument('--sample', type=float, default=DEFAULT_SAMPLE_SECONDS, help='seconds per scene')
    p.add_argument('--bench', action=argparse.BooleanOptionalAction, default=True,
                   help='hold the shared BENCHMARK_RUNNING marker per launch (--no-bench for untimed launches)')
    p = sub.add_parser('report', help='per-label medians and deltas')
    p.add_argument('out', type=Path)
    p.add_argument('--baseline', help='the label the deltas are against (default the first)')
    p.add_argument('--label', action='append', help='only these labels (repeatable)')
    p.add_argument('--passes', type=int, default=DEFAULT_REPORT_PASSES, help='costliest passes shown')
    p = sub.add_parser('probe-tree', help='a symlink farm of TREE/dynamapper/assets with files replaced')
    p.add_argument('out', type=Path, metavar='OUT_TREE')
    p.add_argument('--tree', type=Path, default=REPO)
    p.add_argument('--set', action='append', default=[], metavar='FILE:SECTION.KEY=VALUE',
                   help='e.g. settings/shaders/land.toml:painterly.afternoon.effects.enable_grunge=0')
    p.add_argument('--replace', action='append', default=[], metavar='REL=FILE',
                   help='e.g. shaders/world/land/main.wesl=/path/to/edited.wesl')
    args = parser.parse_args()
    if args.command == 'run':
        run(args)
    elif args.command == 'report':
        report(args)
    else:
        probe_tree(args)


if __name__ == '__main__':
    main()
