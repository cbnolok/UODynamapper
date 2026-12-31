#!/usr/bin/env python3
"""Frame profile of the renderer (skills/renderer-profiling/SKILL.md): per style and scene, the wall-clock frame
time, every render pass's GPU time, the GPU busy share, the CPU time per thread and the long frames.

  frame_profile.py run OUT.json --label L --binary BIN [--tree TREE] [LAUNCH OPTIONS]
  frame_profile.py ab OUT.json --variant LABEL BIN TREE --variant LABEL BIN TREE [...] [--rounds N] [LAUNCH OPTIONS]
  frame_profile.py report OUT.json [--baseline LABEL] [--label L ...] [--passes N]
  frame_profile.py probe-tree OUT_TREE [--tree TREE] [--set FILE:SECTION.KEY=VALUE ...] [--replace REL=FILE ...]
  LAUNCH OPTIONS: [--style ...] [--scene ...] [--camera C] [--window WxH] [--cap FPS] [--no-diag] [--walk]
                  [--nightfalls N] [--toggle KEY=VALUE ...] [--env K=V ...]
                  [--perf DIR [--perf-event EVENT | --perf-stat]] [--sample S] [--no-bench]

`run` makes one launch per style through the visual harness's preview rules (Desktop 4, isolated settings, the
preview lock) and visits the scenes through the control socket. Per scene, after the warm-up, it samples:
- frame_ms and fps: wall clock over the app's frame counter (status.total_frames);
- passes: the median GPU ms of each pass of the log's "Render passes" line, one figure per view, first dump dropped;
- busy: the mean of amdgpu's gpu_busy_percent;
- cpu_ms: the process's CPU time a frame, from /proc/PID/task/*/schedstat; threads: the busiest threads;
- long: the frames over 33, 66 and 100 ms (status.long_frames) during the sample;
- frame_times: the percentiles, the longest and the hitches of every single frame (control.py's frame_time_summary),
  missing with a binary from before the control command frame_times;
- counters (--perf-stat): the instructions, cycles and CPU ms a frame that perf counted during the sample, empty when
  it was too short to hold one of perf's intervals of a second;
- nightfalls (--nightfalls): the longest frame, in ms, after each turn to night and to day.
Rows append to OUT.json, so interleaved runs can share it. Labels use lowercase letters, digits, '-', '_' and '.'.

`ab` launches several variants in turn, every style with every variant once a round, the order of the variants turned
from round to round, so that the machine's drift favours none. Each row gets its `round`; rounds added to a file go on
from its last one. A failed launch does not stop it: it names them at the end and exits with 1.

`report` prints per label the medians of the frame, the GPU sum and the costliest passes, with the deltas against a
baseline label. `paired difference` is the mean over the rounds of label minus baseline +- the standard error of that
mean; one that is not clearly larger than its error is noise.

`probe-tree` makes a symlink farm of TREE's dynamapper/assets with chosen files replaced: a tree for --tree that
differs from TREE in one setting or shader.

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
# The times of day --nightfalls turns between, and the scenes that also come at night, as NAME-night.
DAY, NIGHT = 'afternoon', 'night'
NIGHT_SCENES = ('zoomout-britain', 'trammel-overview')
gp.SCENES += tuple((f'{scene[0]}-night', *scene[1:6], NIGHT, *scene[7:]) for scene in gp.SCENES
                   if scene[0] in NIGHT_SCENES)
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
# How long after each turn of --nightfalls the longest frame is looked for, and how often the status is asked for it
# with a binary that has no frame times (its longest frame is that of the last half second).
NIGHTFALL_SECONDS = 3.0
LONGEST_FRAME_POLL_SECONDS = 0.2
DEFAULT_ROUNDS = 3
# The render diagnostics off, as the shipped settings have them, for CPU figures at a cap.
DIAGNOSTICS_OFF = (('enable_render_diagnostics', False), ('dump_to_console', False), ('log_render_breakdown', False))
DEFAULT_PERF_EVENT = 'cpu-clock:u -F 997'
PERF_CALL_GRAPH = 'dwarf,16384'
# --perf-stat: the events counted, each with its name in a sample's counters.
PERF_COUNTERS = {'task-clock:u': 'cpu_ms', 'instructions:u': 'instructions', 'cycles:u': 'cycles'}
PERF_STAT_INTERVAL_MS = 1000
# report: the passes shown by default, costliest in the baseline first.
DEFAULT_REPORT_PASSES = 8
# report: passes cheaper than this in the baseline are left out.
MIN_REPORT_PASS_MS = 0.05
METRIC_WIDTH = 34
CELL_WIDTH = 24
# report: a label whose statics count differs from the baseline's by more than this share gets a warning.
STATICS_MISMATCH_SHARE = 0.1


# -- run and ab -----------------------------------------------------------------------------------------------------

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


def perf_control(launch, command):
    """Has the perf of a launch carry out `command`. `launch` is the path that its files begin with."""
    # Opened without waiting for a reader: perf that died with the app fails the launch instead of hanging the script.
    with open(os.open(f'{launch}.ctl', os.O_WRONLY | os.O_NONBLOCK), 'w') as ctl:
        ctl.write(command + '\n')
    with open(f'{launch}.ack') as ack:
        ack.readline()


def perf_wrapper(args, name):
    """A launcher script that runs the binary with perf beside it, its counting off until perf_control enables it. The
    binary takes the script's PID, by which the preview helper knows the window that goes to the unseen desktop. perf
    ends with it."""
    files = args.perf.resolve() / name
    files.parent.mkdir(parents=True, exist_ok=True)
    # Fifos of its own: the perf of the launch before may still write its file.
    ctl, ack = Path(f'{files}.ctl'), Path(f'{files}.ack')
    for fifo in (ctl, ack):
        if not fifo.exists():
            os.mkfifo(fifo)
    control = f'--control fifo:{ctl},{ack}'
    if args.perf_stat:
        perf = (f'LC_ALL=C perf stat -I {PERF_STAT_INTERVAL_MS} -x, -D -1 {control} -e {",".join(PERF_COUNTERS)} '
                f'-o {files}.stat')
    else:
        perf = (f'perf record -q -D -1 {control} -e {args.perf_event} --user-callchains '
                f'--call-graph {PERF_CALL_GRAPH} -o {files}.data')
    wrapper = Path(f'{files}.sh')
    # perf answers the ping once it watches the process: it misses no thread of the binary, nor what it loads.
    wrapper.write_text(f'#!/bin/sh\n{perf} -p $$ &\necho ping > {ctl}\nread -r _ < {ack}\n'
                       f'exec {args.app_binary} "$@"\n')
    wrapper.chmod(0o755)
    return wrapper


def size_of(path):
    return path.stat().st_size if path and path.exists() else 0


def text_since(path, begin):
    """What was written to a file after its first `begin` bytes."""
    return path.read_bytes()[begin:].decode(errors='replace') if path and path.exists() else ''


def counts_a_frame(text, frame_ms):
    """The counters of a sample from the lines perf stat wrote during it: per event the median of its intervals' rates,
    times the frame. The first interval, cut by the start, only tells when the second begins; the one the end cuts is
    written later."""
    counts = {event: [] for event in PERF_COUNTERS}
    for line in text.splitlines():
        end, count, _, event = (line.split(',') + [''] * 3)[:4]
        # A stopped counter writes <not counted>.
        if event in counts and not count.startswith('<'):
            counts[event].append((float(end), float(count)))
    rates = {event: [count / (end - begin) for (begin, _), (end, count) in zip(found, found[1:])]
             for event, found in counts.items()}
    return {PERF_COUNTERS[event]: statistics.median(found) * frame_ms / 1e3 for event, found in rates.items() if found}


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
        self.has_frame_times = True

    def frame_times(self):
        """control.FrameTimes from now on; None with a binary from before the command, which refuses it."""
        if self.has_frame_times:
            try:
                return self.control.FrameTimes(self.socket, vh.REQUEST_TIMEOUT_SECONDS)
            except RuntimeError as error:
                self.has_frame_times = False
                vh.log(f'  no frame times from this binary: {str(error).split(",")[0]}')
        return None

    def watch(self, seconds):
        """The GPU's busy shares over the next `seconds` and, if the binary has them, the length of every frame."""
        busy, lengths, frames = [], [], self.frame_times()
        begin = read = time.monotonic()
        while (now := time.monotonic()) - begin < seconds:
            if frames and now - read >= self.control.FRAME_TIME_POLL_SECONDS:
                lengths += frames.read()
                read = now
            time.sleep(BUSY_INTERVAL_SECONDS)
            try:
                busy.append(int(fb.GPU_BUSY.read_text()))
            except (OSError, ValueError):
                pass
        return busy, (lengths + frames.read()) if frames else None

    def longest_frame_after(self, command):
        """The longest frame, in ms, in the seconds after a control command."""
        frames = self.frame_times()
        self.request(command)
        if frames:
            time.sleep(NIGHTFALL_SECONDS)
            return max(frames.read())
        longest, end = 0.0, time.monotonic() + NIGHTFALL_SECONDS
        while time.monotonic() < end:
            time.sleep(LONGEST_FRAME_POLL_SECONDS)
            longest = max(longest, self.request({'command': 'status'}).get('longest_frame_ms') or 0.0)
        return longest

    def nightfalls(self, status):
        """Turns the scene to night and back, a night scene to day and back: the longest frame, in ms, after each turn
        to night and to day."""
        style, own = status['render']['preset'].split('.')
        statics = status['control']['settings']['enable_statics']
        longest = {NIGHT: [], DAY: []}
        for time_of_day in (DAY if own == NIGHT else NIGHT, own) * self.args.nightfalls:
            self.control.wait_for_scene(self.socket, vh.SCENE_WAIT_SECONDS, statics=statics)
            # Without frame times the first reading after the turn is of the half second before it, which must be quiet.
            time.sleep(vh.SETTLE_SECONDS)
            turn = {'command': 'preset', 'style': style, 'time': time_of_day}
            longest[time_of_day].append(self.longest_frame_after(turn))
        return longest

    def sample(self, seconds):
        if self.pid is None:
            self.pid = find_pid(self.socket, self.args.app_binary)
        path = self.app_log()
        begin = size_of(path)
        if self.args.walk:
            x, y, z, map_id = self.request({'command': 'status'})['position']
            self.request({'command': 'key', 'key': WALK_KEY, 'state': 'press'})
            time.sleep(WALK_LEAD_SECONDS)
        perf = self.args.perf and self.args.perf.resolve() / self.id
        counts = Path(f'{perf}.stat') if self.args.perf_stat else None
        counts_begin = size_of(counts)
        if perf:
            perf_control(perf, 'enable')
        s0 = self.request({'command': 'status'})
        t0 = time.monotonic()
        c0 = thread_times(self.pid)
        busy, lengths = self.watch(seconds)
        s1 = self.request({'command': 'status'})
        t1 = time.monotonic()
        c1 = thread_times(self.pid)
        if perf:
            perf_control(perf, 'disable')
        if self.args.walk:
            self.request({'command': 'key', 'key': WALK_KEY, 'state': 'release'})
            # Back to where the walk began, once the key is up: the toggles and the nightfalls belong there, and a next
            # scene of the same cell gets no teleport from Launch.switch.
            self.control.wait_for_input(self.socket, vh.REQUEST_TIMEOUT_SECONDS)
            self.request({'command': 'teleport', 'x': x, 'y': y, 'z': z, 'map': map_id})
        frames = s1['total_frames'] - s0['total_frames']
        wall_ms = (t1 - t0) * 1e3
        cpu = {}
        for tid, (name, ms) in c1.items():
            spent = ms - c0.get(tid, (name, 0.0))[1]
            if spent > 0:
                cpu[f'{name}:{tid}'] = spent / frames
        dumps = gp.parse_passes(text_since(path, begin))
        long_before = s0.get('long_frames') or {}
        extra = {}
        if lengths is not None:
            extra['frame_times'] = self.control.frame_time_summary(lengths)
        if counts:
            extra['counters'] = counts_a_frame(text_since(counts, counts_begin), wall_ms / frames)
        if self.args.nightfalls:
            extra['nightfalls'] = self.nightfalls(s1)
        return {'passes': gp.pass_medians(dumps[1:] or dumps), 'dumps': len(dumps),
                'frame_ms': wall_ms / frames, 'fps': frames / wall_ms * 1e3,
                'busy': statistics.mean(busy) if busy else None,
                'cpu_ms': sum(cpu.values()), 'cpu_pct': sum(cpu.values()) * frames / wall_ms * 100,
                'threads': dict(sorted(cpu.items(), key=lambda item: -item[1])[:TOP_THREADS]),
                'long': {k: v - long_before.get(k, 0) for k, v in (s1.get('long_frames') or {}).items()},
                'size': (s1.get('window') or {}).get('logical_size'),
                'pos': [s0.get('position'), s1.get('position')], 'art': s1.get('art'),
                'terrain': s1.get('terrain')} | extra


def gpu_sum(sample):
    return sum(sum(entry.get('gpu', [])) for entry in sample['passes'].values())


def log_sample(style, scene, name, s):
    busiest = list(s['threads'].items())[:LOG_THREADS]
    threads = ' '.join(f"{thread.split(':')[0][:14]}={ms:.2f}" for thread, ms in busiest)
    vh.log(f"  {style:9} {scene:18} {name[:22]:22} fps {s['fps']:6.1f} ms {s['frame_ms']:6.2f} "
           f"gpu {gpu_sum(s):6.2f} busy {s['busy'] or 0:3.0f} cpu/f {s['cpu_ms']:6.2f} "
           f"cpu% {s['cpu_pct']:4.0f} {s['size']} {s['long']} | {threads}")
    if hitches := s.get('frame_times', {}).get('hitches'):
        vh.log(f"    long frames: {', '.join(f'{ms:.0f} ms at {at:.1f} s' for at, ms in hitches)}")
    for time_of_day, longest in s.get('nightfalls', {}).items():
        vh.log(f"    longest frame after each turn to {time_of_day}: {' '.join(f'{ms:.1f}' for ms in longest)} ms")


def prepare(args):
    """Ends the script on a label, a binary or a tree that cannot work, and sets what the launches share."""
    vh.label_dir(hp.ROOT, args.label)  # raises on a label the harness cannot use
    args.app_binary = args.binary.resolve()
    for path in (args.app_binary, args.tree / 'dynamapper/assets'):
        if not path.exists():
            sys.exit(f'{args.label}: no {path}')
    if args.perf_stat and not args.perf:
        sys.exit('--perf-stat needs --perf DIR')
    # The rows are written after each launch: a missing folder must not lose the first one's.
    args.out.parent.mkdir(parents=True, exist_ok=True)
    sockets = hp.ROOT / 'sk'
    sockets.mkdir(parents=True, exist_ok=True)
    vh.tempfile.tempdir = str(sockets)
    hp.WINDOW = tuple(int(v) for v in args.window.split('x'))


def launch(args, style, number=None):
    """One launch of one style, its rows appended to OUT.json. `number` is its round in `ab`, where every round has
    launch folders and perf files of its own. Returns the launch's name if it failed."""
    scenes = [scene for scene in gp.SCENES if scene[0] in args.scene]
    env = gp.DEFAULT_ENV | dict(item.split('=', 1) for item in args.env)
    art, land = fb.STYLE_SOURCES[style]
    launch_id = f'{args.label}-{style}-{args.camera[:5]}' + (f'-r{number}' if number else '')
    binary = perf_wrapper(args, launch_id) if args.perf else args.app_binary
    launch_args = hp.LaunchArgs(binary, args.tree)
    launch_args.window = hp.WINDOW
    ctx = vh.Context(launch_args, f'fp-{args.label}')
    captures = [vh.Capture(gp.fixture(scene, args.camera), style, scene[6], art, land) for scene in scenes]
    vh.log(launch_id)
    rows, failed = [], None
    try:
        for row in ProfileLaunch(ctx, launch_id, captures, env, args).measure():
            for key in ('on', *args.toggle):
                log_sample(style, row['scene'], key, row[key])
            row.update(label=args.label, camera=args.camera, window=args.window, cap=args.cap, walk=args.walk,
                       no_diag=args.no_diag, env=env, tree=str(args.tree), binary=str(args.app_binary))
            if number:
                row['round'] = number
            rows.append(row)
    except Exception as error:  # noqa: BLE001 - one failed launch must not lose the others
        vh.log(f'  FAILED {launch_id}: {error!r}')
        failed = launch_id
    gp.append_rows(args.out, rows)
    return failed


def run(args):
    prepare(args)
    for style in args.style:
        launch(args, style)


def ab(args):
    labels = [label for label, _, _ in args.variant]
    if len(labels) < 2 or len(set(labels)) < len(labels):
        sys.exit('ab needs two --variant or more, each with a label of its own')
    variants = [argparse.Namespace(**vars(args) | {'label': label, 'binary': Path(binary),
                                                   'tree': Path(tree).resolve()})
                for label, binary, tree in args.variant]
    for variant in variants:
        prepare(variant)
    rows = json.loads(args.out.read_text()) if args.out.exists() else []
    first = 1 + max((row.get('round', 0) for row in rows), default=0)
    failed = []
    for number in range(first, first + args.rounds):
        turn = (number - 1) % len(variants)
        for style in args.style:
            for variant in variants[turn:] + variants[:turn]:
                failed.append(launch(variant, style, number))
    failed = [name for name in failed if name]
    if failed:
        sys.exit(f'failed launches: {" ".join(failed)}')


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


def figure(group, name, scale=1.0):
    """The metric `name` of a group only some samples have, such as their counters; a list's median."""
    def value(sample):
        found = (sample.get(group) or {}).get(name)
        found = median(found) if isinstance(found, list) else found
        return None if found is None else found * scale
    return value


# The rows of every table, then those of the figures only some samples have: the title and a sample's value.
METRICS = (('frame ms', lambda s: s.get('frame_ms')), ('GPU sum ms', lambda s: gpu_sum(s) if s['passes'] else None),
           ('GPU busy %', lambda s: s.get('busy', s.get('gpu_busy'))), ('CPU ms a frame', lambda s: s.get('cpu_ms')))
OPTIONAL_METRICS = (('M instructions a frame', figure('counters', 'instructions', 1 / hp.MILLION)),
                    ('p95 frame ms', figure('frame_times', 'p95_ms')),
                    ('p99 frame ms', figure('frame_times', 'p99_ms')),
                    ('longest frame ms', figure('frame_times', 'longest_ms')),
                    ('to night, longest frame ms', figure('nightfalls', NIGHT)),
                    ('to day, longest frame ms', figure('nightfalls', DAY)))
PAIRED_METRICS = ('frame ms', 'GPU sum ms', 'CPU ms a frame', 'M instructions a frame')


def pairs(base, samples):
    """The (baseline, label) samples to compare: of one round where both have one, else by their place in the file."""
    rounds = {s['round']: s for s in base if s['round']}
    if not (rounds and any(s['round'] for s in samples)):
        return list(zip(base, samples))
    unnumbered = ([s for s in group if not s['round']] for group in (base, samples))
    return [(rounds[s['round']], s) for s in samples if s['round'] in rounds] + list(zip(*unnumbered))


def paired_difference(base, samples, value):
    """The mean over the pairs of label minus baseline +- the standard error of that mean; None without two pairs."""
    values = [(value(before), value(after)) for before, after in pairs(base, samples)]
    differences = [after - before for before, after in values if None not in (before, after)]
    if len(differences) < 2:
        return None
    error = statistics.stdev(differences) / len(differences) ** 0.5
    return f'{statistics.mean(differences):+.3f} +- {error:.3f}'


def cell(title, value, base_value):
    if value is None:
        return '-'
    if base_value is None:
        return f'{value:.2f}'
    percent = f' {(value / base_value - 1) * 100:+.1f}%' if title == 'frame ms' and base_value else ''
    return f'{value:.2f} {value - base_value:+.2f}{percent}'


def print_row(title, cells, width):
    print(f'{title[:METRIC_WIDTH - 1]:{METRIC_WIDTH}}' + ''.join(f'{text:>{width}}' for text in cells))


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
            groups.setdefault(key, {}).setdefault(label, []).append(sample | {'round': row.get('round')})
    if not labels:
        sys.exit('no rows of the chosen labels')
    baseline = args.baseline or labels[0]
    for (style, scene, camera, window, cap, walk), by_label in groups.items():
        shown = [label for label in labels if label in by_label]
        base = by_label.get(baseline)
        print(f"\n{style} {scene} {camera} {window} {f'cap {cap}' if cap else 'uncapped'}{' walking' if walk else ''}"
              f"{'' if base else f' (no {baseline} here: no deltas)'}")
        heads = [f'{label} (n={len(by_label[label])})' for label in shown]
        width = max(CELL_WIDTH, *(len(head) + 1 for head in heads))
        print_row('', heads, width)
        samples = [s for label in shown for s in by_label[label]]
        metrics = [*METRICS, *((title, value) for title, value in OPTIONAL_METRICS
                               if median(map(value, samples)) is not None)]
        reference = base or by_label[shown[0]]
        costs = {name: median([sum(s['passes'][name].get('gpu', [])) for s in reference if name in s['passes']])
                 for name in {name for s in reference for name in s['passes']}}
        top = sorted((name for name in costs if costs[name] >= MIN_REPORT_PASS_MS), key=lambda name: -costs[name])
        top = top[:args.passes]
        metrics += [(name, lambda s, name=name: sum(s['passes'].get(name, {}).get('gpu', [0.0]))) for name in top]
        for title, value in metrics:
            values = [[v for v in map(value, by_label[label]) if v is not None] for label in shown]
            base_value = median([value(s) for s in base]) if base else None
            print_row(title, [cell(title, median(found), None if label == baseline else base_value)
                              for label, found in zip(shown, values)], width)
            if title == 'frame ms':
                print_row('  launches max-min', [f'{max(found) - min(found):.2f}' if len(found) > 1 else '-'
                                                 for found in values], width)
            if base and title in PAIRED_METRICS:
                differences = [paired_difference(base, by_label[label], value) if label != baseline else None
                               for label in shown]
                if any(differences):
                    print_row('  paired difference', [difference or '-' for difference in differences], width)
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


def add_launch_options(p):
    """The options `run` and `ab` share."""
    p.add_argument('--env', action='append', default=[], metavar='K=V', help='extra environment for the app')
    p.add_argument('--style', nargs='+', default=list(STYLES), choices=STYLES)
    p.add_argument('--scene', nargs='+', default=list(DEFAULT_SCENES), choices=[s[0] for s in gp.SCENES])
    p.add_argument('--camera', default='orthographic', choices=vh.CAMERAS)
    p.add_argument('--toggle', action='append', default=[], metavar='KEY=VALUE',
                   help='sample each scene again after this control-socket `set`, then set it back, '
                   'e.g. enable_statics=false')
    p.add_argument('--window', default=DEFAULT_WINDOW, help='WxH; 2880x1692 for fullscreen on this laptop')
    p.add_argument('--cap', type=int, default=0, metavar='FPS', help='frame limiter on at FPS (default uncapped)')
    p.add_argument('--no-diag', action='store_true', help='render diagnostics off (no pass times): CPU figures')
    p.add_argument('--walk', action='store_true', help=f'hold {WALK_KEY} (walk north) while sampling')
    p.add_argument('--nightfalls', type=int, default=0, metavar='N', help='after its sample, turn each scene N times '
                   'to night and back and keep the longest frame after each turn')
    p.add_argument('--perf', type=Path, metavar='DIR', help='run under perf, recording only while sampling')
    p.add_argument('--perf-event', default=DEFAULT_PERF_EVENT, help='perf record -e (default %(default)s)')
    p.add_argument('--perf-stat', action='store_true', help='perf stat counters instead of perf record samples')
    p.add_argument('--sample', type=float, default=DEFAULT_SAMPLE_SECONDS, help='seconds per scene')
    p.add_argument('--bench', action=argparse.BooleanOptionalAction, default=True,
                   help='hold the shared BENCHMARK_RUNNING marker per launch (--no-bench for untimed launches)')


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest='command', required=True)
    p = sub.add_parser('run', help='launch and sample; rows append to OUT')
    p.add_argument('out', type=Path)
    p.add_argument('--label', required=True)
    p.add_argument('--binary', type=Path, required=True, help='a dynamapper binary')
    p.add_argument('--tree', type=Path, default=REPO, help='the checkout whose dynamapper/assets the launch copies '
                   '(shaders and settings); default this checkout')
    add_launch_options(p)
    p = sub.add_parser('ab', help='launch several variants in turn, round after round; rows append to OUT')
    p.add_argument('out', type=Path)
    p.add_argument('--variant', action='append', nargs=3, required=True, metavar=('LABEL', 'BINARY', 'TREE'),
                   help="a label, its binary and its tree, as run's --label, --binary and --tree; twice or more")
    p.add_argument('--rounds', type=int, default=DEFAULT_ROUNDS, help='default %(default)s')
    add_launch_options(p)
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
    elif args.command == 'ab':
        ab(args)
    elif args.command == 'report':
        report(args)
    else:
        probe_tree(args)


if __name__ == '__main__':
    main()
