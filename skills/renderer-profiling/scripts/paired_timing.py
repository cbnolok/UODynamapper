#!/usr/bin/env python3
"""The GPU cost of a change, finer than `frame_profile.py ab` (skills/renderer-profiling/SKILL.md): two builds open at
once, one stopped (SIGSTOP) while the other is timed, in turns of about two seconds.

  paired_timing.py run OUT.json --variant LABEL BINARY TREE [PACKAGES] --variant LABEL BINARY TREE [PACKAGES]
                   --view NAME:X,Y,Z:ZOOM,... [--view ...] [--map N] [--style ...] [--art SOURCE] [--land SOURCE]
                   [--time TIME] [--camera C] [--window WxH] [--rounds N] [--cycles N]
  paired_timing.py report OUT.json [--mhz MHZ] [--passes N]

`run` times every view in every style once a round, each round with fresh launches of both builds, under one hold of the
timing marker and the preview lock per pair of launches. In a view the builds A and B take turns A B B A, B A A B, ...,
so the machine's drift falls on both alike. Each view is appended to OUT.json as soon as it is timed, and one the file
already has in a round is not timed again: the same command goes on where a run stopped, and a higher --rounds adds
rounds. A view that fails is left out of its round, and the others go on. It ends with status 1 if a round lacks a view
or the machine went on battery, and it closes both apps and releases the locks however it ends.

`report` prints, per style, B minus A in GPU ms: the mean over the rounds and its 95 % interval, for every view and
over all views, in total, for the costliest passes and for the others. Every turn's times are scaled to one GPU clock
(ms x MHz / reference); the last column is unscaled.

Launch folders and sockets go under $HP_SCRATCH, as frame_profile.py's.
"""
import argparse
import contextlib
import json
import os
import signal
import statistics
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import frame_profile as fp  # noqa: E402
import capture_views as cv  # noqa: E402
gp, hp, vh, fb = fp.gp, fp.hp, fp.vh, fp.fb
sm = hp.sm

hp.BENCHMARK_OWNER = 'renderer-profiling paired_timing.py'
AC_ONLINE = Path('/sys/class/power_supply/ACAD/online')
GPU = fb.GPU_BUSY.parent
CLOCK = next((GPU / 'hwmon').glob('*/freq1_input'), None)
MIB = 1 << 20
STOP_SIGNALS = (signal.SIGINT, signal.SIGTERM, signal.SIGHUP)
# How often the app logs its render passes, and the fewest dumps a turn's mean may rest on.
DUMP_SECONDS = 0.2
MIN_DUMPS = 3
# After both apps show the view; after one is woken; the timed part of a turn; between two readings of the clock.
READY_SECONDS = 1.5
SETTLE_SECONDS = 0.45
TURN_SECONDS = 1.6
CLOCK_POLL_SECONDS = 0.05
TURNS_A_CYCLE = 4
DEFAULT_CYCLES = 2
MAX_CYCLES = 8
DEFAULT_ROUNDS = 5
# Switching both apps to a view and waiting for it. A view that may not end before the preview helper closes the apps
# goes to the next pair of launches.
SWITCH_SECONDS = 20
REFERENCE_MHZ = 2300
DEFAULT_REPORT_PASSES = 2
# Two-sided 95 % points of Student's t for 1, 2, ... degrees of freedom; past the last, that one, a little too wide.
T95 = (12.71, 4.303, 3.182, 2.776, 2.571, 2.447, 2.365, 2.306, 2.262, 2.228)
# What makes two rows one table of the report; with the view, what makes them the same timing in two rounds.
TABLE_KEYS = ('pair', 'style', 'art', 'land', 'time', 'camera', 'window')
VIEW_KEYS = (*TABLE_KEYS, 'view', 'place')
VIEW_WIDTH = 20
CELL_WIDTH = 26


# -- run ------------------------------------------------------------------------------------------------------------

class TurnLaunch(gp.GpLaunch):
    pid = None

    def __init__(self, *args):
        super().__init__(*args)
        self.state = vh.live_state(self.ctx.files, self.captures[0])
        world = self.dir / 'assets/settings/world_rendering.toml'
        world.write_text(vh.toml_set(world.read_text(), 'diagnostics', 'dump_interval_sec', DUMP_SECONDS)[0])

    def open(self):
        self.start()
        self.wait_ready(self.captures[0])
        self.pid = fp.find_pid(self.socket, self.args.app_binary)

    def close(self):
        """Ends the app, stopped or not, dead or never started."""
        if self.pid:
            with contextlib.suppress(ProcessLookupError):
                os.kill(self.pid, signal.SIGCONT)
        self.stop()

    def turn(self):
        time.sleep(SETTLE_SECONDS)
        begin, clocks, end = fp.size_of(self.app_log()), [], time.monotonic() + TURN_SECONDS
        while time.monotonic() < end:
            clocks.append(int(CLOCK.read_text()) / 1e6)
            time.sleep(CLOCK_POLL_SECONDS)
        # The first dump covers frames from before the turn.
        dumps = gp.parse_passes(fp.text_since(self.app_log(), begin))[1:]
        if len(dumps) < MIN_DUMPS:
            raise vh.HarnessError(f'{self.id}: only {len(dumps)} dumps of the render passes in a turn')
        return {'mhz': statistics.mean(clocks), 'passes': pass_means(dumps)}


def pass_means(dumps):
    """The mean GPU ms of each pass over the dumps, its views summed; a dump without the pass counts as 0."""
    return {name: statistics.mean(sum(dump[name]['gpu']) if name in dump else 0.0 for dump in dumps)
            for name in sorted({name for dump in dumps for name in dump})}


def let_run(apps, label=None):
    """Wakes the app `label` and stops the other, or wakes both."""
    for name, app in apps.items():
        os.kill(app.pid, signal.SIGCONT if label in (None, name) else signal.SIGSTOP)


def turn_order(pair, cycle):
    a, b = pair[::-1] if cycle % 2 else pair
    return a, b, b, a


def missing(rows, views, number):
    """The views, each with its place in the list, that the rows do not have in round `number`."""
    done = [[row[key] for key in VIEW_KEYS] for row in rows if row['round'] == number]
    return [(index, view) for index, view in enumerate(views) if [view[0][key] for key in VIEW_KEYS] not in done]


def read_rows(out):
    return json.loads(out.read_text()) if out.exists() else []


def require_ac():
    if AC_ONLINE.read_text().strip() != '1':
        sys.exit('on battery, where the GPU is slower: plug in and give the same command again')


def time_views(args, todo, number):
    """One launch of each build: times the views of `todo`, as many as fit in a launch, and appends each to OUT.json.
    Returns the views that failed."""
    order = args.variants if number % 2 else args.variants[::-1]
    captures = [capture for _, (_, capture) in todo]
    apps, failed = {}, []
    # BENCHMARK_RUNNING outside, the preview lock inside (the shared-machine-runs skill); the apps close before both.
    with hp.benchmark_hold(True), sm.PreviewLock(vh.log), contextlib.ExitStack() as closing:
        vh.log(f'round {number}: {" ".join(variant.label for variant in order)}, {len(todo)} views to time')
        for variant in order:
            launch_args = hp.LaunchArgs(variant.app_binary, variant.tree)
            launch_args.window, launch_args.packages = hp.WINDOW, variant.packages
            # Only now, under both locks: it rewrites the launch's folder, which another run with the label may use.
            app = TurnLaunch(vh.Context(launch_args, f'pt-{variant.label}'), f'{variant.label}-r{number}', captures,
                             gp.DEFAULT_ENV, variant)
            apps[variant.label] = app
            closing.callback(app.close)
            app.open()
        view_seconds = SWITCH_SECONDS + args.cycles * TURNS_A_CYCLE * (SETTLE_SECONDS + TURN_SECONDS)
        last_start = min(app.started for app in apps.values()) + vh.PREVIEW_SECONDS - view_seconds
        for index, (view, capture) in todo:
            if capture is not captures[0] and time.monotonic() > last_start:
                break
            try:
                time_view(args, apps, view, capture, number, index)
            except Exception as error:  # noqa: BLE001 - one failed view must not lose the others
                vh.log(f'  FAILED round {number}, {view["style"]} {view["view"]}: {error!r}')
                failed.append(view)
    return failed


def time_view(args, apps, view, capture, number, index):
    """Times one view, the one at `index` of all, with both apps open, and appends it to OUT.json."""
    pair = [variant.label for variant in args.variants]
    require_ac()
    let_run(apps)
    for app in apps.values():
        app.switch(capture, app.state)
    statics = {}
    for label, app in apps.items():
        status = app.wait_ready(capture)
        if problems := app.verify(capture, status):
            raise vh.HarnessError(f'{label}: {"; ".join(problems)}')
        statics[label] = status['art']['emitted_instances']
    time.sleep(READY_SECONDS)
    turns = []
    for cycle in range(args.cycles):
        for label in turn_order(pair, number + index + cycle):
            let_run(apps, label)
            turns.append({'label': label} | apps[label].turn())
    require_ac()
    row = view | {'round': number, 'first': next(iter(apps)), 'statics': statics, 'turns': turns,
                  'builds': {v.label: [str(v.app_binary), str(v.tree), str(v.packages)] for v in args.variants}}
    gp.append_rows(args.out, [row])
    memory = [int((GPU / f'mem_info_{kind}_used').read_text()) // MIB for kind in ('vram', 'gtt')]
    vh.log(f"  {view['style']:9} {view['view']:{VIEW_WIDTH}} {pair[0]} {side(row, pair[0], gpu_ms):6.3f} ms, "
           f"{pair[1]} - {pair[0]} {difference(row, gpu_ms):+.3f} at {REFERENCE_MHZ} MHz | clock "
           f"{statistics.mean(turn['mhz'] for turn in turns):.0f} MHz, statics "
           f"{' '.join(map(str, statics.values()))}, VRAM {memory[0]} MiB, GTT {memory[1]} MiB")


def scene_name(name, zoom):
    return f'{name}-z{zoom:g}'


def views_of(args):
    """Every view in every style: what identifies its rows, and its capture for the launches."""
    pair = [variant.label for variant in args.variants]
    found = []
    for style in args.style:
        art, land = (chosen or usual for chosen, usual in zip((args.art, args.land), fb.STYLE_SOURCES[style]))
        for name, place, zooms in args.view:
            for zoom in zooms:
                scene = (scene_name(name, zoom), args.map, *place, zoom, args.time, {})
                view = {'pair': pair, 'style': style, 'art': art, 'land': land, 'time': args.time,
                        'camera': args.camera, 'window': args.window, 'view': scene[0], 'place': [*place, args.map]}
                found.append((view, vh.Capture(gp.fixture(scene, args.camera), style, args.time, art, land)))
    return found


def run(args):
    args.variants = []
    for label, binary, tree, *packages in args.variant:
        variant = argparse.Namespace(**vars(args) | {
            'label': label, 'binary': Path(binary), 'tree': Path(tree).resolve(), 'perf': None, 'perf_stat': False,
            'packages': Path(*packages or [vh.DEFAULT_PACKAGES]).resolve()})
        try:
            fp.prepare(variant)
        except vh.HarnessError as error:
            sys.exit(str(error))
        if not variant.packages.is_dir():
            sys.exit(f'{label}: no {variant.packages}')
        args.variants.append(variant)
    views = views_of(args)

    def interrupted(number, _):
        # Once: a second Ctrl+C must not cut the closing of the apps short.
        for other in STOP_SIGNALS:
            signal.signal(other, signal.SIG_IGN)
        raise SystemExit(sm.SIGNAL_STATUS + number)

    for number in STOP_SIGNALS:
        signal.signal(number, interrupted)
    incomplete = []
    for number in range(1, args.rounds + 1):
        failed = []
        try:
            while todo := [(index, found) for index, found in missing(read_rows(args.out), views, number)
                           if found[0] not in failed]:
                failed += time_views(args, todo, number)
        except Exception as error:  # noqa: BLE001 - one failed launch must not lose the other rounds
            vh.log(f'  FAILED round {number}: {error!r}')
        if missing(read_rows(args.out), views, number):
            incomplete.append(str(number))
    if incomplete:
        sys.exit(f'incomplete rounds: {" ".join(incomplete)}; the same command times what they lack')
    vh.log(f'{args.out}: every view has its {args.rounds} rounds')


# -- report ---------------------------------------------------------------------------------------------------------

def gpu_ms(turn, names=None, mhz=REFERENCE_MHZ):
    """A turn's GPU ms, of the passes `names` or of all, scaled to the clock `mhz`, or as measured without one."""
    ms = sum(ms for name, ms in turn['passes'].items() if names is None or name in names)
    return ms * turn['mhz'] / mhz if mhz else ms


def side(row, label, value):
    return statistics.mean(value(turn) for turn in row['turns'] if turn['label'] == label)


def difference(row, value):
    a, b = row['pair']
    return side(row, b, value) - side(row, a, value)


def interval(values):
    """The mean and the half width of its 95 % interval, None for a single value."""
    if len(values) < 2:
        return statistics.mean(values), None
    t = T95[min(len(values) - 1, len(T95)) - 1]
    return statistics.mean(values), t * statistics.stdev(values) / len(values) ** 0.5


def cell(rounds, value):
    """B minus A over the rounds, each a list of rows whose mean counts as one value; * when the interval is off 0."""
    mean, half = interval([statistics.mean(difference(row, value) for row in rows) for rows in rounds])
    if half is None:
        return f'{mean:+.3f} +-  ?    '
    return f'{mean:+.3f} +-{half:.3f} {"*" if abs(mean) > half else " "}'


def whole_rounds(views):
    """The rows of each round that has every view, by round."""
    rounds = {}
    for rows in views.values():
        for row in rows:
            rounds.setdefault(row['round'], []).append(row)
    return [rows for _, rows in sorted(rounds.items()) if len(rows) == len(views)]


def report(args):
    tables = {}
    for row in read_rows(args.out):
        key = tuple(json.dumps(row[key]) for key in TABLE_KEYS)
        tables.setdefault(key, {}).setdefault(row['view'], []).append(row)
    if not tables:
        sys.exit(f'no rows in {args.out}')
    for views in tables.values():
        rows = [row for found in views.values() for row in found]
        (a, b), style, art, land, *rest = (rows[0][key] for key in TABLE_KEYS)
        clocks = [turn['mhz'] for row in rows for turn in row['turns']]
        costs = {}
        for turn in (turn for row in rows for turn in row['turns']):
            for name, ms in turn['passes'].items():
                costs[name] = costs.get(name, 0.0) + ms
        top = sorted(costs, key=costs.get, reverse=True)[:args.passes]
        columns = [('all passes', lambda turn: gpu_ms(turn, None, args.mhz)),
                   *((name, lambda turn, name=name: gpu_ms(turn, (name,), args.mhz)) for name in top),
                   ('other passes', lambda turn: gpu_ms(turn, costs.keys() - set(top), args.mhz)),
                   ('all passes, unscaled', lambda turn: gpu_ms(turn, None, None))]
        print(f'\n{style}, art {art}, land {land}, {" ".join(rest)}: {b} minus {a}, GPU ms at {args.mhz} MHz '
              f'(the clock was {min(clocks):.0f}-{max(clocks):.0f})')
        print(f"{'view':{VIEW_WIDTH}}{'rounds':>6}{a[:9]:>10}"
              + ''.join(f'{name[:CELL_WIDTH - 2]:>{CELL_WIDTH}}' for name, _ in columns))
        lines = [(view, [[row] for row in found]) for view, found in views.items()]
        for view, rounds in [*lines, ('all views', whole_rounds(views))]:
            if rounds:
                base = statistics.mean(side(row, a, columns[0][1]) for found in rounds for row in found)
                print(f'{view[:VIEW_WIDTH - 1]:{VIEW_WIDTH}}{len(rounds):6}{base:10.3f}'
                      + ''.join(f'{cell(rounds, value):>{CELL_WIDTH}}' for _, value in columns))
        for view, found in views.items():
            before, after = (statistics.median(row['statics'][label] for row in found) for label in (a, b))
            if abs(after - before) > fp.STATICS_MISMATCH_SHARE * before:
                print(f'  WARNING: {view}: {a} drew {before:.0f} static instances, {b} {after:.0f}: does each binary '
                      f'match its tree?')


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest='command', required=True)
    p = sub.add_parser('run', help='time two builds against each other; rows append to OUT')
    p.add_argument('out', type=Path)
    p.add_argument('--variant', action='append', nargs='+', required=True, metavar='LABEL BINARY TREE [PACKAGES]',
                   help="a label, its binary, the checkout with its shaders and its package folder (default "
                   f'{vh.DEFAULT_PACKAGES}); give it twice, the "before" first')
    p.add_argument('--view', action='append', type=cv.view, required=True, metavar='NAME:X,Y,Z:ZOOM,...',
                   help='a place and one or more zooms, each a view (repeatable)')
    p.add_argument('--map', type=int, default=cv.MAP, help='the map of every --view (default %(default)s)')
    p.add_argument('--style', nargs='+', default=list(fp.STYLES), choices=fp.STYLES)
    p.add_argument('--art', choices=vh.ART_SOURCES, help="default the style's usual source")
    p.add_argument('--land', choices=vh.LAND_SOURCES, help="default the style's usual source")
    p.add_argument('--time', default=fp.DAY, choices=vh.TIMES)
    p.add_argument('--camera', default='orthographic', choices=vh.CAMERAS)
    p.add_argument('--window', default=fp.DEFAULT_WINDOW, help='WxH (default %(default)s)')
    p.add_argument('--rounds', type=int, default=DEFAULT_ROUNDS,
                   help='the rounds OUT shall have at the end, those it already has included (default %(default)s)')
    p.add_argument('--cycles', type=int, default=DEFAULT_CYCLES, choices=range(1, MAX_CYCLES + 1),
                   help='A B B A cycles a view in each round (default %(default)s)')
    p = sub.add_parser('report', help='B minus A with 95 %% intervals')
    p.add_argument('out', type=Path)
    p.add_argument('--mhz', type=int, default=REFERENCE_MHZ, help='the clock to scale to (default %(default)s)')
    p.add_argument('--passes', type=int, default=DEFAULT_REPORT_PASSES, help='costliest passes shown')
    args = parser.parse_args()
    if args.command == 'report':
        return report(args)
    if [len(variant) in (3, 4) for variant in args.variant] != [True, True] or args.variant[0][0] == args.variant[1][0]:
        parser.error('run needs two --variant LABEL BINARY TREE [PACKAGES], each with a label of its own')
    names = [scene_name(name, zoom) for name, _, zooms in args.view for zoom in zooms]
    if len(set(names)) < len(names):
        parser.error('two views have the same name and zoom, which the report would take for one: rename one')
    run(args)


if __name__ == '__main__':
    main()
