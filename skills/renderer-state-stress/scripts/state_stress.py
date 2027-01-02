#!/usr/bin/env python3
"""Does a long session leave anything behind? Map switches, loading races and idling, against fresh launches.

  state_stress.py tour LABEL --binary BIN [--style S] [--zoom Z] [--cycles N] [--stops NAME ...]
      One launch goes round the maps N times. For each switch: the seconds until the view was complete, the longest
      frame and the memory. In the last round it keeps a picture of every stop, then launches anew at each stop and
      compares: the two must be equal, whatever the session saw before.
  state_stress.py race LABEL --binary BIN [--style S] [--case land|small-map] [--gaps S ...]
      Switches to a far view of another map and leaves it for a third one while it still loads, after several delays;
      compares with a fresh launch there.
  state_stress.py idle LABEL --binary BIN [--style S] [--zoom Z] [--stop NAME] [--away NAME]
      Stands still past the idle eviction, then goes away as long and comes back: the picture must be equal all three
      times; prints what the eviction gave back and the longest frame while it ran.
  state_stress.py scene LABEL --binary BIN --scene DIR --edited DIR --stop NAME [--style S] [--zoom Z] [--cycles N]
                     [--effect-display frames|particles|both]
      Loads a scene folder (docs/scene_files.md) at the stop, saves the map files of --edited over it while it plays,
      and unloads it, N times. The view with the edited scene must equal a fresh launch's, and the view after the
      unloading the one before the loading; prints the longest frame and the memory of each step.
  state_stress.py stops                          the known stops

Also: --tree CHECKOUT (whose shaders and settings the build runs with), --out DIR, --time T, --replace. A stop is a
name of the list or x,y,z,map. Every launch runs unseen in a private KWin and takes the preview lock. The results go to
DIR/LABEL: the pictures and result.json.

Exit status: 0 nothing found, 1 something to look at (the lines marked FOUND), 2 the run failed.
"""
import argparse
import contextlib
import json
import os
import shutil
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
sys.path.insert(0, str(REPO / 'skills/renderer-scripted-capture/scripts'))
import scripted_capture as sc  # noqa: E402

vh, pk = sc.vh, sc.pk
DEFAULT_OUT = vh.SCRATCH_ROOT / 'state-stress'
# x, y, z, map. Map 0's is a mine's mouth, inside a cave, the others the towns with the most statics, lights and roofs.
STOPS = {
    'minoc-mine-felucca': (2557, 499, 0, 0),
    'luna': (992, 528, -50, 3),
    'ilshenar': (776, 1144, -30, 2),
    'zento': (688, 1264, 25, 4),
    'royal-city': (664, 3427, 15, 5),
    'minoc-mine': (2557, 499, 0, 1),
    'britain': (1495, 1697, 0, 1),
}
DEFAULT_TOUR = ('minoc-mine', 'minoc-mine-felucca', 'luna', 'ilshenar', 'zento', 'royal-city', 'britain')
# A race: where the session settles, the view of another map that it leaves while it loads, and where it goes. "land"
# goes to the same cells of a third map, which look nothing like it; "small-map" to a map without the cells that were
# loading. At this zoom the view left was seen to load for 0.4 to 1.8 s (2026-12-19); one of the map the session stood
# on loaded within a frame, too fast to be left.
RACES = {
    'land': ((1495, 1697, 0, 1), (688, 1264, 25, 0), (688, 1264, 25, 4)),
    'small-map': ((1495, 1697, 0, 1), (2557, 499, 0, 0), (688, 1264, 25, 4)),
}
RACE_ZOOM = 20.0
DEFAULT_GAPS = (0.0, 0.1, 0.3, 0.6)
# The app drops what has been unread for IDLE_WORLD_DATA_TIMEOUT, 60 s, and looks every 5 s (world.rs).
IDLE_SECONDS = 75
IDLE_POLL_SECONDS = 5
# How long a scene is watched after each step: past the longest effect of a row, 255 ticks of 50 ms.
SCENE_SECONDS = 14
# How long a saved map file may take to show in status.placed.
SAVED_SECONDS = 10
SAVED_POLL_SECONDS = 0.1
MAP_FILES = 'map[0-5].kdl'
EFFECT_DISPLAYS = ('frames', 'particles', 'both')
# Two pictures are equal when at most this share of the pixels differs by more than this many levels, as the harness
# judges its fixtures.
PIXEL_LEVELS = 4
CHANGED_PCT = 0.01
# A frame this long is a hitch that shows. At zoom 1 the switches of the default tour took 37 ms at most; a first visit
# at zoom 20 took up to 290 ms (2026-12-19, dev at 68a04b5a).
HITCH_MS = 100.0
# What the process may grow by between the second round and the last one before it counts as a leak. The default tour
# moved by -23 to +8 MiB on that day, single readings by 50.
GROWTH_MIB = 60
KIB_PER_MIB = 1 << 10
UNIT_KIB = {'KiB': 1, 'MiB': 1 << 10, 'GiB': 1 << 20}


def parse_stop(text):
    if text in STOPS:
        return text, STOPS[text]
    try:
        where = [int(part) for part in text.split(',')]
        sc.place(where, 'stop')
    except (ValueError, sc.PlanError) as error:
        raise argparse.ArgumentTypeError(f'{text!r} is neither x,y,z,map nor one of {", ".join(STOPS)}') from error
    return 'at-' + '-'.join(str(part).replace('-', 'm') for part in where), tuple(where)


# ----------------------------------------------------------------------------------------------------------------
# The process
# ----------------------------------------------------------------------------------------------------------------

def app_pid(launch):
    """The process of the launch's binary that holds this launch's control socket."""
    mark = f'DYNAMAPPER_CONTROL_SOCKET={launch.socket}'.encode()
    for proc in Path('/proc').iterdir():
        if proc.name.isdigit():
            with contextlib.suppress(OSError):
                if (mark in (proc / 'environ').read_bytes().split(b'\0')
                        and os.readlink(proc / 'exe') == str(launch.ctx.binary)):
                    return int(proc.name)
    raise vh.HarnessError('the app\'s process was not found')


def status_memory(text):
    """The figures of /proc/PID/status, in MiB: anonymous is what the app allocated, file the packages it mapped."""
    fields = dict(line.split(':', 1) for line in text.splitlines() if ':' in line)
    return {name: int(fields[key].split()[0]) // KIB_PER_MIB
            for name, key in (('anonymous', 'RssAnon'), ('file', 'RssFile')) if key in fields}


def gpu_memory(texts):
    """The VRAM and the GPU's system memory (GTT) of a process, in MiB, from its fdinfo files; a client with several
    files counts once."""
    clients = {}
    for text in texts:
        fields = {key.strip(): value.strip() for key, _, value in (line.partition(':') for line in text.splitlines())}
        if 'drm-client-id' in fields:
            clients[fields.get('drm-pdev'), fields['drm-client-id']] = fields
    total = {'vram': 0, 'gtt': 0}
    for fields in clients.values():
        for region in total:
            number, _, unit = fields.get(f'drm-total-{region}', '0 KiB').partition(' ')
            total[region] += int(number) * UNIT_KIB.get(unit, 1 / KIB_PER_MIB)
    return {region: round(value / KIB_PER_MIB) for region, value in total.items()}


def memory(pid):
    texts = []
    for entry in Path(f'/proc/{pid}/fdinfo').iterdir():
        with contextlib.suppress(OSError):
            texts.append(entry.read_text())
    return status_memory(Path(f'/proc/{pid}/status').read_text()) | gpu_memory(texts)


# ----------------------------------------------------------------------------------------------------------------
# The sessions
# ----------------------------------------------------------------------------------------------------------------

class Report:
    """The run's rows and findings, kept in result.json as they come."""

    def __init__(self, args, folder):
        self.path = folder / 'result.json'
        self.data = {'command': args.command, 'binary': str(args.binary), 'sha256': vh.file_sha256(args.binary),
                     'tree': vh.git_state(args.tree), 'style': args.style, 'time': args.time, 'rows': [],
                     'findings': []}

    def row(self, text, **values):
        self.data['rows'].append(values)
        print(text, flush=True)
        self.save()

    def found(self, text):
        self.data['findings'].append(text)
        print(f'  FOUND: {text}', flush=True)
        self.save()

    def save(self):
        self.path.write_text(json.dumps(self.data, indent=1, default=str))


@contextlib.contextmanager
def session(args, report, folder, name, where, zoom, **world):
    """A launch at a place, ready, with the settings `world` of world_rendering; gives the runner of
    scripted_capture.py. What the app logged as an error is found."""
    plan = {'start': list(where), 'zoom': zoom, 'style': args.style, 'time': args.time, 'art': None, 'land': None,
            'camera': 'orthographic', 'window': list(vh.DEFAULT_WINDOW), 'inspect': False, 'steps': [],
            'settings': {'world_rendering': {'show_only_player_floor': True} | world}}
    launch = sc.open_launch(args.out, f'{args.label}-{name}', plan['window'], args.binary, args.tree, args.packages,
                            sc.View(plan).capture(), virtual=True)
    runner = sc.Runner(launch, plan, folder, virtual=True)
    with launch.preview_lock():
        try:
            launch.start()
            runner.begin()
            yield runner
        except (*vh.VIEW_ERRORS, pk.KwinError) as error:
            log = launch.app_log()
            if log.exists():
                shutil.copyfile(log, folder / f'{name}.app.log')
            gone = '' if launch.kwin and launch.kwin.alive() and launch.responsive() else ' and the app is gone'
            report.found(f'{name}: {error}{gone}; see {name}.app.log')
            raise
        finally:
            launch.stop()
            for line in launch.log_errors():
                report.found(f'{name}: the app logged: {line}')
            shutil.rmtree(launch.ctx.work, ignore_errors=True)
    for text in runner.problems:
        report.found(f'{name}: {text}')


def send_teleport(runner, where):
    x, y, z, map_id = where
    runner.launch.request({'command': 'teleport', 'x': x, 'y': y, 'z': z, 'map': map_id})
    runner.view.position = list(where)
    runner.state['position'] = list(where)
    runner.stale = True


def go(runner, where):
    """Teleports and waits until the view is complete: the seconds it took and the longest frame meanwhile."""
    frames = runner.launch.control.FrameTimes(runner.launch.socket)
    began = time.monotonic()
    send_teleport(runner, where)
    runner.launch.wait_ready(runner.view.capture())
    return round(time.monotonic() - began, 2), round(max(frames.read(), default=0.0), 1)


def stand(runner, seconds):
    """Stands still; the longest frame meanwhile."""
    frames, longest = runner.launch.control.FrameTimes(runner.launch.socket), 0.0
    deadline = time.monotonic() + seconds
    while (left := deadline - time.monotonic()) > 0:
        time.sleep(min(left, IDLE_POLL_SECONDS))
        longest = max([longest, *frames.read()])
    return round(longest, 1)


def picture(runner, name):
    runner.settle()
    runner.capture(name)


def same_picture(report, folder, name, reference):
    a, b = (vh.png_rgb(folder / f'{part}.png') for part in (reference, name))
    stats = vh.diff_stats(a, b, PIXEL_LEVELS)
    text = (f'{stats["changed_pixels"]} pixels differ by more than {PIXEL_LEVELS} levels, the most by '
            f'{stats["max_delta"]}')
    equal = stats['changed_pct'] <= CHANGED_PCT
    report.row(f'{name} against {reference}: {"equal" if equal else "DIFFERENT"}, {text}', name=name,
               reference=reference, equal=equal, **stats)
    if not equal:
        report.found(f'{name}.png is not {reference}.png: {text}')


def memory_text(values):
    return '  '.join(f'{name} {values.get(name, 0):5}' for name in ('anonymous', 'file', 'vram', 'gtt'))


def growth(rows):
    """How much each figure grew at the same stop from the second round to the last: the first round still fills the
    caches. None with fewer than three rounds."""
    rounds = sorted({row['round'] for row in rows})
    if len(rounds) < 3:
        return None
    by_round = {number: {row['stop']: row['memory'] for row in rows if row['round'] == number} for number in rounds}
    early, late = by_round[rounds[1]], by_round[rounds[-1]]
    stops = [stop for stop in early if stop in late]
    return {name: round(sum(late[stop][name] - early[stop][name] for stop in stops) / len(stops))
            for name in early[stops[0]]}


# ----------------------------------------------------------------------------------------------------------------
# The commands
# ----------------------------------------------------------------------------------------------------------------

def command_tour(args, report, folder):
    stops = dict(args.stops)
    if len(stops) < 2:
        raise vh.HarnessError('a tour needs two stops or more')
    rows = []
    with session(args, report, folder, 'tour', next(iter(stops.values())), args.zoom) as runner:
        pid = app_pid(runner.launch)
        print('round stop                  ready s  longest frame ms  memory, MiB')
        for number in range(1, args.cycles + 1):
            for index, (stop, where) in enumerate(stops.items()):
                first = number == 1 and index == 0
                ready, longest = (None, None) if first else go(runner, where)
                row = {'round': number, 'stop': stop, 'ready_s': ready, 'longest_ms': longest, 'memory': memory(pid)}
                rows.append(row)
                report.row(f'{number:5} {stop:21} {"start" if first else ready:>7}  {"" if first else longest:>16}  '
                           f'{memory_text(row["memory"])}', **row)
                if longest and number > 1 and longest > HITCH_MS:
                    report.found(f'round {number}, {stop}: a frame of {longest} ms')
                if number == args.cycles:
                    picture(runner, f'{stop}-toured')
    report_growth(report, growth(rows))
    for stop, where in stops.items():
        with session(args, report, folder, f'fresh-{stop}', where, args.zoom) as runner:
            picture(runner, f'{stop}-fresh')
        same_picture(report, folder, f'{stop}-toured', f'{stop}-fresh')


def command_race(args, report, folder):
    start, far, other = RACES[args.case]
    with session(args, report, folder, 'fresh', other, RACE_ZOOM) as runner:
        picture(runner, 'fresh')
    for gap in args.gaps:
        name = f'gap-{round(gap * 1000)}ms'
        with session(args, report, folder, name, start, RACE_ZOOM) as runner:
            send_teleport(runner, far)
            time.sleep(gap)
            waits = runner.launch.control.scene_waits(runner.launch.request({'command': 'status'}), list(far))
            ready, longest = go(runner, other)
            report.row(f'{name}: left while waiting for {", ".join(waits) or "NOTHING"}; ready after {ready} s, '
                       f'longest frame {longest} ms', gap_s=gap, waits=waits, ready_s=ready, longest_ms=longest)
            if not waits:
                print('  the far view was complete already, so this gap tested nothing: use shorter ones')
            picture(runner, name)
        same_picture(report, folder, name, 'fresh')


def command_idle(args, report, folder):
    (stop, where), (_, away) = args.stop, args.away
    with session(args, report, folder, 'idle', where, args.zoom) as runner:
        pid = app_pid(runner.launch)

        def step(text, longest=None):
            values = memory(pid)
            report.row(f'{text:22} longest frame ms {longest or "":>6}  MiB: {memory_text(values)}', step=text,
                       longest_ms=longest, memory=values)

        picture(runner, f'{stop}-before')
        step('arrived')
        longest = stand(runner, IDLE_SECONDS)
        step(f'still for {IDLE_SECONDS} s', longest)
        if longest > HITCH_MS:
            report.found(f'a frame of {longest} ms while standing still')
        picture(runner, f'{stop}-idled')
        go(runner, away)
        step('went away')
        stand(runner, IDLE_SECONDS)
        step(f'away for {IDLE_SECONDS} s')
        _, longest = go(runner, where)
        step('came back', longest)
        picture(runner, f'{stop}-back')
    for name in (f'{stop}-idled', f'{stop}-back'):
        same_picture(report, folder, name, f'{stop}-before')


def load_scene(runner, folder):
    """Loads the scene folder and waits until its view is complete."""
    maps = runner.launch.request({'command': 'load_scene', 'path': str(folder.resolve())})['maps']
    refused = [entry for entry in maps if 'error' in entry]
    if refused:
        raise vh.HarnessError(f'{folder}: {refused}')
    runner.launch.wait_ready(runner.view.capture())


def save_scene(runner, edited, folder):
    """Saves the map files of `edited` over those of the loaded `folder` and waits until the app has read them."""
    revision = lambda: runner.launch.request({'command': 'status'})['placed']['revision']
    before, deadline = revision(), time.monotonic() + SAVED_SECONDS
    for path in sorted(edited.glob(MAP_FILES)):
        shutil.copyfile(path, folder / path.name)
    while revision() == before:
        if time.monotonic() > deadline:
            raise vh.HarnessError(f'the app has not read the files of {edited} saved over {folder}')
        time.sleep(SAVED_POLL_SECONDS)
    runner.launch.wait_ready(runner.view.capture())


def animate(runner, on):
    """The animated items and the placed effects: they move, or stand still for a picture."""
    runner.launch.request({'command': 'set', 'key': 'animate_static_items', 'value': on})


def command_scene(args, report, folder):
    _, where = args.stop
    live = folder / 'scene'
    rows = []
    with session(args, report, folder, 'scene', where, args.zoom, effect_display=args.effect_display) as runner:
        pid = app_pid(runner.launch)
        picture(runner, 'before')
        steps = {
            'loaded': lambda: load_scene(runner, live),
            'edited': lambda: save_scene(runner, args.edited, live),
            'unloaded': lambda: runner.launch.request({'command': 'unload_scene'}),
        }
        animate(runner, True)
        print('round step        effects  longest frame ms  memory, MiB')
        for number in range(1, args.cycles + 1):
            shutil.copytree(args.scene, live, dirs_exist_ok=True)
            for step, change in steps.items():
                frames = runner.launch.control.FrameTimes(runner.launch.socket)
                change()
                longest = max([stand(runner, SCENE_SECONDS), *frames.read()])
                status = runner.launch.request({'command': 'status'})
                effects = (status.get('effects') or {}).get('placed', 0)
                row = {'round': number, 'stop': step, 'effects': effects, 'longest_ms': longest, 'memory': memory(pid)}
                rows.append(row)
                report.row(f'{number:5} {step:10} {effects:8}  {longest:16.1f}  {memory_text(row["memory"])}', **row)
                if number > 1 and longest > HITCH_MS:
                    report.found(f'round {number}, {step}: a frame of {longest} ms')
                if step == 'unloaded' and (left := status['placed']['objects'] or effects):
                    report.found(f'round {number}: {left} objects or effects are left of the unloaded scene')
                if number == args.cycles and step != 'loaded':
                    animate(runner, False)
                    picture(runner, step)
                    animate(runner, True)
    report_growth(report, growth(rows))
    with session(args, report, folder, 'fresh', where, args.zoom, effect_display=args.effect_display) as runner:
        load_scene(runner, args.edited)
        picture(runner, 'edited-fresh')
    same_picture(report, folder, 'edited', 'edited-fresh')
    same_picture(report, folder, 'unloaded', 'before')


def report_growth(report, grew):
    if grew is None:
        print('memory growth: needs --cycles 3 or more')
        return
    report.row('grew from round 2 to the last, the mean over the stops, MiB: ' + memory_text(grew), growth=grew)
    for name, value in grew.items():
        if name != 'file' and value > GROWTH_MIB:
            report.found(f'{name} memory grew by {value} MiB a stop: run more --cycles to see whether it goes on')


def parser():
    top = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = top.add_subparsers(dest='command', required=True)
    commands.add_parser('stops')
    for name, run in (('tour', command_tour), ('race', command_race), ('idle', command_idle),
                      ('scene', command_scene)):
        command = commands.add_parser(name)
        command.set_defaults(run=run)
        command.add_argument('label')
        command.add_argument('--binary', type=Path, required=True)
        command.add_argument('--tree', type=Path, default=REPO)
        command.add_argument('--packages', type=Path, default=vh.DEFAULT_PACKAGES)
        command.add_argument('--style', choices=vh.STYLES, default='enhanced')
        command.add_argument('--time', choices=vh.TIMES, default='night')
        command.add_argument('--out', type=Path, default=DEFAULT_OUT)
        command.add_argument('--replace', action='store_true')
        if name != 'race':
            command.add_argument('--zoom', type=float, default=1.0)
        if name in ('tour', 'scene'):
            command.add_argument('--cycles', type=int, default=3)
        if name == 'scene':
            command.add_argument('--scene', type=Path, required=True)
            command.add_argument('--edited', type=Path, required=True)
            command.add_argument('--stop', type=parse_stop, required=True)
            command.add_argument('--effect-display', choices=EFFECT_DISPLAYS, default='both')
        if name == 'tour':
            command.add_argument('--stops', type=parse_stop, nargs='+', default=[(s, STOPS[s]) for s in DEFAULT_TOUR])
        if name == 'race':
            command.add_argument('--case', choices=RACES, default='land')
            command.add_argument('--gaps', type=float, nargs='+', default=DEFAULT_GAPS)
        if name == 'idle':
            command.add_argument('--stop', type=parse_stop, default='minoc-mine')
            command.add_argument('--away', type=parse_stop, default='luna')
    return top


def main(argv=None):
    args = parser().parse_args(argv)
    if args.command == 'stops':
        for name, where in STOPS.items():
            print(f'{name:20} {",".join(map(str, where))}')
        return 0
    sc.check_name(args.label, 'LABEL')
    folder = args.out / args.label
    if folder.exists():
        if not args.replace:
            raise vh.HarnessError(f'{folder} exists: pass --replace or another label')
        shutil.rmtree(folder)
    args.binary = args.binary.resolve()
    if not args.binary.is_file():
        raise vh.HarnessError(f'--binary {args.binary}: no such file')
    folder.mkdir(parents=True)
    report = Report(args, folder)
    args.run(args, report, folder)
    findings = report.data['findings']
    print(f'{folder}: ' + (f'{len(findings)} findings' if findings else 'nothing found'))
    for text in findings:
        print(f'  {text}')
    return 1 if findings else 0


if __name__ == '__main__':
    try:
        sys.exit(main())
    except (*vh.VIEW_ERRORS, pk.KwinError) as error:
        print(f'state_stress.py: {error}', file=sys.stderr)
        sys.exit(2)
