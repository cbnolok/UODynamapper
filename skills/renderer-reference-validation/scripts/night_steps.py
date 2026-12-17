#!/usr/bin/env python3
"""The night step by step in one launch, and cold starts: what the harness's fixed views cannot show.

  night_steps.py record LABEL --binary BIN [--tree TREE] [--style STYLE] [--replace]
  night_steps.py cold LABEL --binary BIN [--tree TREE] [--style STYLE] [--replace]
  night_steps.py compare LABEL_A LABEL_B

record takes each style through STEPS in one launch: the light covers, smaller and larger windows, day and night again,
a far zoom. Every step changes one thing and keeps a picture. They find what a change leaves behind: lights drawn for
the window's old size, the mask of the old cover, a night that comes back without its lights.

cold starts each style with an empty driver cache, so that every pipeline has to compile, and asks for another state as
soon as the world draws: another light cover (cold-cover), or the night after a start by day (cold-night). It keeps a
picture of that state and prints for each start:

  world_s     seconds from the launch until the world was drawn; the app holds it back until the window's own
              pipelines are ready, but 10 s at most: a start that came to this limit is marked "drawn anyway"
  answer_ms   the longest wait for an answer after the change; the app answers once a frame, so about 20
  frame_ms    the longest frame after the change; about 130 is the start's own
  compiled_s  seconds from the change until the last pipeline was ready; 0: nothing compiled, so nothing was tested

A pipeline compiled in the middle of a frame freezes the app: answer_ms and frame_ms then count seconds.

compare prints the cold starts of both labels, then what 'visual_harness.py where' tells of their pictures. Look at the
lowest step that differs first. Two runs of one binary can differ on a few pixels in the zoom-10 steps.

The runs are labels of visual_harness.py, the pictures LABEL/caps/STEP/STYLE.TIME.ART-LAND.webp: its where, crop and
clean take them. record needs about two minutes a style, cold about one. Both run all four styles, or those that
--style names; give it once for each.
"""
import argparse
import contextlib
import itertools
import sys
import time
import uuid
from dataclasses import dataclass
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import frame_benchmark as fb  # noqa: E402
import visual_harness as vh  # noqa: E402
from pose_fixtures import PLACES  # noqa: E402

sys.path.insert(0, str(vh.PREVIEW.parent))
import preview  # noqa: E402

X, Y, Z, MAP = PLACES['lamps']
LARGE, MIDDLE, SMALL = (1900, 1000), (1500, 900), (1200, 750)
# The steps in their order: name, window, time of day, light cover and zoom.
STEPS = (
    ('01-start-uod', LARGE, 'night', 'uod', 1.0),
    ('02-cover-classicuo', LARGE, 'night', 'classicuo', 1.0),
    ('03-cover-clients', LARGE, 'night', 'clients', 1.0),
    ('04-cover-uod', LARGE, 'night', 'uod', 1.0),
    ('05-small-uod', SMALL, 'night', 'uod', 1.0),
    ('06-small-classicuo', SMALL, 'night', 'classicuo', 1.0),
    ('07-middle-classicuo', MIDDLE, 'night', 'classicuo', 1.0),
    ('08-middle-uod', MIDDLE, 'night', 'uod', 1.0),
    ('09-middle-day', MIDDLE, 'afternoon', 'uod', 1.0),
    ('10-back-day', LARGE, 'afternoon', 'uod', 1.0),
    ('11-back-night-uod', LARGE, 'night', 'uod', 1.0),
    ('12-zoom-10-uod', LARGE, 'night', 'uod', 10.0),
    ('13-zoom-10-small-uod', SMALL, 'night', 'uod', 10.0),
)
# The cold starts: name, then the time of day and light cover the app starts with and those it is asked for.
COLD_STARTS = (('cold-cover', ('night', 'uod'), ('night', 'classicuo')),
               ('cold-night', ('afternoon', 'uod'), ('night', 'uod')))
COLD_FIGURES = ('world_s', 'answer_ms', 'frame_ms', 'compiled_s')
RESIZE_TIMEOUT_SECONDS = 10
# What the app logs when it stops holding the world back (render/world_draw_hold.rs), and what it logs instead when it
# does so at its limit, the window's own pipelines still not ready.
WORLD_DRAWS = 'the world draws'
DRAWN_ANYWAY = f'{WORLD_DRAWS} anyway'
WORLD_TIMEOUT_SECONDS = 60
# How long a cold start is watched after the change, and at most while pipelines still compile: the last one is ready
# after about 10 s, on a busy machine later.
WATCH_SECONDS = 20
WATCH_LIMIT_SECONDS = 150
POLL_SECONDS = 0.05


@dataclass(frozen=True)
class Step(vh.Capture):
    """A capture in a window of its own size."""
    window: tuple


@dataclass(frozen=True)
class ColdStart(vh.Capture):
    """A capture whose state is asked for while the app, started in the state of another one, still compiles."""
    start: vh.Capture


def view(name, style, time_of_day, cover, zoom=1.0):
    """The fields of a harness capture of the lamps in one state."""
    fixture = vh.Fixture(name=name, guards='night steps', tier='full', tags=(), map=MAP, x=X, y=Y, z=Z, zoom=zoom,
                         camera='orthographic', times=(time_of_day,), styles=(), sources={}, quick_sources={},
                         settings={'style': {'light_cover': cover}}, tolerance=None)
    return fixture, style, time_of_day, *fb.STYLE_SOURCES[style]


def resize_script(pid, now, window):
    """A KWin script that gives the window of the process 'pid' the size 'window' inside its borders. Both sizes are the
    app's logical pixels, which need not be KWin's units: 'now', the app's present size, tells how many make one."""
    return f"""const app = workspace.windowList().find(w => Number(w.pid) === {int(pid)});
if (app) {{
    const frame = app.frameGeometry, client = app.clientGeometry;
    const unit = client.width / {now[0]};
    app.frameGeometry = {{
        x: frame.x, y: frame.y,
        width: frame.width - client.width + {window[0]} * unit,
        height: frame.height - client.height + {window[1]} * unit,
    }};
}}
"""


@contextlib.contextmanager
def kwin_script(path):
    """Run a script in KWin for the length of the block; what KWin refuses is an error of the harness."""
    import dbus
    try:
        with preview.running_script(dbus.SessionBus(), path, f'night-steps-{uuid.uuid4().hex}'):
            yield
    except (dbus.DBusException, preview.KWinError) as error:
        raise vh.HarnessError(f'KWin: {error}') from error


class StepsLaunch(vh.Launch):
    """One launch per style, through the steps in their order."""

    @staticmethod
    def plan(captures, live):
        return [list(steps) for _, steps in itertools.groupby(captures, key=lambda step: step.style)]

    def size(self):
        return tuple(round(side) for side in self.request({'command': 'status'})['window']['logical_size'])

    def resize(self, window):
        script = self.dir / 'resize.js'
        script.write_text(resize_script(self.preview_value('pid'), self.size(), window))
        deadline = time.monotonic() + RESIZE_TIMEOUT_SECONDS
        with kwin_script(script):
            while self.size() != window:
                if time.monotonic() > deadline:
                    raise vh.HarnessError(f'the window is {self.size()}, KWin did not make it {window}')
                time.sleep(POLL_SECONDS)

    def switch(self, capture, state):
        changed = super().switch(capture, state)
        self.window = capture.window
        # The size is asked of the app: the resize for an earlier step may have missed its own.
        if self.size() == self.window:
            return changed
        self.resize(self.window)
        return True

    def run(self):
        """A new launch must not take the steps that are left when this one ends early: it would come to them from
        another state. The harness reports them as missing."""
        return super().run()[0], []


class ColdLaunch(vh.Launch):
    """One launch per cold start, its figures in the manifest with its other records."""

    @staticmethod
    def plan(captures, live):
        return [[capture] for capture in captures]

    def __init__(self, ctx, launch_id, captures, live):
        # The settings the app starts with are those of the first capture it is given.
        super().__init__(ctx, launch_id, [captures[0].start], live)
        self.captures = captures
        self.record['captures'] = [captures[0].key]
        self.longest_answer = 0.0
        cache = self.dir / 'driver-cache'
        cache.mkdir()
        self.env = {'MESA_SHADER_CACHE_DIR': str(cache)}

    def request(self, command):
        began = time.monotonic()
        answer = super().request(command)
        self.longest_answer = max(self.longest_answer, time.monotonic() - began)
        return answer

    def start(self):
        super().start()
        self.wait_for_world()
        self.record['cold'] = {'world_s': round(time.monotonic() - self.started, 1)} | self.change_state() | {
            'drawn_anyway': DRAWN_ANYWAY in self.app_log_text()}

    def wait_for_world(self):
        deadline = time.monotonic() + WORLD_TIMEOUT_SECONDS
        while WORLD_DRAWS not in self.app_log_text():
            if time.monotonic() > deadline:
                raise vh.HarnessError(f'{self.id}: the app never logged "{WORLD_DRAWS}"')
            time.sleep(POLL_SECONDS)

    def app_log_text(self):
        path = self.app_log()
        return path.read_text(errors='replace') if path and path.exists() else ''

    def change_state(self):
        """Ask for the capture's state and watch the app until its pipelines are compiled."""
        capture = self.captures[0]
        asked = time.monotonic()
        self.switch(capture, vh.live_state(self.ctx.files, capture.start))
        longest_frame = compiled = passed = 0.0
        waiting = 0
        while passed < WATCH_SECONDS or (waiting and passed < WATCH_LIMIT_SECONDS):
            time.sleep(POLL_SECONDS)
            status = self.request({'command': 'status'})
            passed = time.monotonic() - asked
            longest_frame = max(longest_frame, status.get('longest_frame_ms') or 0.0)
            waiting = status['control']['waiting_pipelines']
            if waiting:
                compiled = passed
        return {'answer_ms': round(self.longest_answer * 1e3), 'frame_ms': round(longest_frame),
                'compiled_s': round(compiled, 1)}


def print_cold(root, labels):
    """The figures of the labels' cold starts, the same start of each label one below the other."""
    rows = [(launch['captures'][0], label, launch['cold']) for label in labels
            for launch in vh.load_manifest(root, label)['launches'] if 'cold' in launch]
    if rows:
        vh.log(' '.join(f'{name:>10}' for name in COLD_FIGURES) + '  cold start')
    for key, label, cold in sorted(rows, key=lambda row: row[0]):
        vh.log(' '.join(f'{cold[name]:10}' for name in COLD_FIGURES) + f'  {key} in {label}'
               + ('  drawn anyway' if cold['drawn_anyway'] else ''))


def record(args, captures, launch_type):
    """Record the captures as a label of the harness, in one launch for all that belongs together."""
    if not (args.binary.is_file() and vh.supports_switching(args.binary)):
        raise vh.HarnessError(f'{args.binary} is no dynamapper binary with the switch commands')
    harness = vh.parser().parse_args([
        'record', args.label, '--binary', str(args.binary), '--tree', str(args.tree), '--root', str(args.root),
        '--window', f'{LARGE[0]}x{LARGE[1]}', '--chunk-seconds', str(vh.LAUNCH_BUDGET_SECONDS),
        *(['--replace'] if args.replace else [])])
    manifest = vh.record(harness, args.label, captures, Path(__file__).resolve(), launch_type)
    print_cold(args.root, [args.label])
    return 2 if manifest['errors'] else 0


def command_record(args):
    return record(args, [Step(*view(name, style, *state), window) for style in args.style or vh.STYLES
                         for name, window, *state in STEPS], StepsLaunch)


def command_cold(args):
    # A player's start: every core at normal priority, not the harness's low-priority wrapper.
    vh.LOWPRIO = Path('/nonexistent')
    return record(args, [ColdStart(*view(name, style, *asked), vh.Capture(*view(name, style, *start)))
                         for style in args.style or vh.STYLES for name, start, asked in COLD_STARTS], ColdLaunch)


def command_compare(args):
    print_cold(args.root, (args.label_a, args.label_b))
    return vh.main(['where', args.label_a, args.label_b, '--root', str(args.root)])


def main(argv=None):
    stored = argparse.ArgumentParser(add_help=False)
    stored.add_argument('--root', type=Path, default=vh.DEFAULT_ROOT, help='where the labels are (default %(default)s)')
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest='command', required=True)
    for name, text in (('record', 'a picture of every step, one launch per style'),
                       ('cold', 'starts with an empty driver cache, two per style')):
        run = commands.add_parser(name, parents=[stored], help=text)
        run.add_argument('label')
        run.add_argument('--binary', type=Path, required=True, help='the dynamapper binary to run')
        run.add_argument('--tree', type=Path, default=vh.REPO,
                         help='the checkout whose dynamapper/assets it runs with (default: this repository)')
        run.add_argument('--style', action='append', choices=vh.STYLES, help='repeatable; default: all four')
        run.add_argument('--replace', action='store_true', help='overwrite an existing label')
    compare = commands.add_parser('compare', parents=[stored], help='what differs between two labels')
    compare.add_argument('label_a')
    compare.add_argument('label_b')
    args = parser.parse_args(argv)
    args.root = args.root.resolve()
    return {'record': command_record, 'cold': command_cold, 'compare': command_compare}[args.command](args)


if __name__ == '__main__':
    try:
        sys.exit(main())
    except vh.HarnessError as error:
        print(f'error: {error}', file=sys.stderr)
        sys.exit(2)
