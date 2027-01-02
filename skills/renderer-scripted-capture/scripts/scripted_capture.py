#!/usr/bin/env python3
"""Drive one launch of the renderer through a plan of steps: pictures, sweeps, recordings, status and pointer queries.

  scripted_capture.py PLAN.toml LABEL --binary BIN [--tree TREE] [--virtual] [--out DIR] [--replace] [--keep-work]
  scripted_capture.py PLAN.toml --check          read the plan and stop

The plan says where and what, the command line which build: run one plan with the old and the new binary, then compare
the two folders (clips.py). The results go to DIR/LABEL: a file per named step and run.json, the log of the steps.

A plan (read strictly: an unknown key is an error):

  start = [1496, 1628, 10, 1]   x, y, z, map (required)
  zoom = 1.0
  style = "enhanced"            classic, enhanced, kr or painterly
  time = "afternoon"            morning, afternoon, night or cave
  art = "ec"                    the texture sources, by default the style's usual ones
  land = "ec"
  camera = "orthographic"       or "perspective"
  window = [1280, 800]
  pose = { position = [1409.5, 6, 1596.5], turn = [30, -10, 0] }    frees the camera; look_at instead of turn
  player = { body = 400, mount = 0 }                                draws the player, hidden otherwise
  inspect = true                turns the cursor inspector on, for pick to name statics
  scene = "DIR"                 the build's --scene DIR (relative to the plan's folder): placed items, lights, multis
  recording = { fps = 120, slow_motion = 8, box = [l, t, w, h] }   how record steps grab, by default 30 fps, the
                                window, slow_motion 1. slow_motion = k (2 to 10, fps a multiple of it): the build
                                draws fps / k frames a second and walks k times slower, hold and record last k times
                                longer, and record folds each k grabs into a frame: every frame the build drew, once,
                                at fps; for more fps than the shared machine draws evenly in real time
  [settings.world_rendering]    overrides, as a fixture's: also settings.graphics, settings.style, settings.preset
  steps = [ ... ]               (required) each one of:

  { teleport = [x, y, z, map] }      { zoom = 2.0 }      { style = "kr" }      { time = "night" }
  { sources = ["cc", "ec"] }         { set = { show_only_player_floor = true } }
  { pose = { position = [x, height, y], turn = [yaw, pitch, roll] } }
  { mobiles = [ { x = 1409, y = 1596, z = 30, body = 12, facing = 3 } ] }   test mobiles, instead of those before:
                                     within the land chunks in view and a chunk past them (MOBILE_MIRROR_MARGIN_CHUNKS),
                                     as only those are drawn and counted
  { effects = [ { kind = "on", target = "player", parteffect = 5030 }, { spell = 29, target = { mobile = 0 } } ] }
                                     requested effects, instead of those before: the fields of play_effect or
                                     cast_spell; an end is "player", { x, y, z } or { mobile = N } of the last mobiles.
                                     hold_secs = 0.5 shows one still, 0.5 s old, until the next effects step
  { hold = { keys = ["KeyD"], seconds = 3 } }                       walk, then wait for the new place
  { tap = "F2" }                     { click = [250, 350] }         { wait = 1.5 }
  { capture = "name" }                                              a stable picture: name.png (with player, one picture)
  { sweep = { name = "n", frames = 60, zoom = [4, 0.6] } }          n/000.png ...; or position = [[..], [..]]
  { record = { name = "n", seconds = 6, keys = ["KeyD"], lead = 1 } }   n.mkv at the recording's fps, --virtual only;
                                     effects = [ ... ] plays these once the lead is over
  { status = "name" }                                               the control status: name.json
  { pick = { name = "n", points = [[640, 400]] } }                  what is under those window pixels: n.json

Every step that changes the view waits until the scene is ready. The launch follows the preview rules: Desktop 4
through the exact-PID helper, or with --virtual a private KWin; private settings and cache; the shared preview lock;
water, lava, fog drift and the animated items frozen ([settings.world_rendering] animate_static_items = true plays the
items); the first picture after each change discarded.

Exit status: 0 done, 1 done with problems (listed, and in run.json), 2 failed.
"""
import argparse
import bisect
import collections
import json
import os
import shutil
import sys
import time
import tomllib
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
sys.path[:0] = [str(HERE), str(REPO / 'skills/renderer-reference-validation/scripts')]
import frame_benchmark as fb  # noqa: E402
import private_kwin as pk  # noqa: E402
import visual_harness as vh  # noqa: E402

DEFAULT_OUT = vh.SCRATCH_ROOT / 'scripted-capture'
PLAN_KEYS = {'start', 'zoom', 'style', 'time', 'art', 'land', 'camera', 'window', 'pose', 'player', 'inspect',
             'scene', 'recording', 'settings', 'steps'}
PLAN_REQUIRED = ('start', 'steps')
INSPECT_KEY = 'KeyI'
INPUT_TIMEOUT_SECONDS = 30
PICK_TIMEOUT_SECONDS = 60
# After the inspector or the pointer moves: its label follows a frame or two later.
POINTER_SETTLE_SECONDS = 0.4
# Between a sweep step's change and its picture.
SWEEP_STEP_SECONDS = 0.25
MAX_SWEEP_FRAMES = 600
MAX_SECONDS = 120
DEFAULT_LEAD_SECONDS = 1.0
# The preview helper closes the window after PREVIEW_SECONDS: no step starts later than this before that.
PREVIEW_MARGIN_SECONDS = 20
# The private screen is larger than the window by this much: one that fills the screen comes up maximized.
SCREEN_MARGIN = (120, 100)
# A walking view changes every frame. After this long to set off, a picture that holds still this long has frozen:
# about one recording in eight did while the app ran on.
SET_OFF_SECONDS = 0.5
FROZEN_SECONDS = 0.5
MAX_RECORD_FPS = 240
# The slowest walker: user_preferences' movement_speed_multiplier takes 0.1 at least.
MAX_SLOW_MOTION = 10
# A folded recording may differ by a frame at each end of the span it is checked over from the frames the build drew.
FOLD_SLACK_FRAMES = 1
US_PER_SECOND = 1_000_000
MS_PER_SECOND = 1000
US_PER_MS = 1000
DEFAULT_RECORDING = {'fps': pk.FPS, 'slow_motion': 1, 'box': None}


class PlanError(vh.HarnessError):
    pass


# ----------------------------------------------------------------------------------------------------------------
# The plan
# ----------------------------------------------------------------------------------------------------------------

def need(condition, where, message):
    if not condition:
        raise PlanError(f'{where}: {message}')


def is_number(value):
    return isinstance(value, (int, float)) and not isinstance(value, bool)


def is_int(value):
    return isinstance(value, int) and not isinstance(value, bool)


def numbers(value, count, where, shape):
    need(isinstance(value, list) and len(value) == count and all(map(is_number, value)), where, f'must be {shape}')
    return value


def table(value, where, required, optional=()):
    need(isinstance(value, dict), where, f'must be a table with {", ".join((*required, *optional))}')
    for key in value:
        need(key in required or key in optional, where,
             f'unknown key "{key}"; allowed: {", ".join((*required, *optional))}')
    for key in required:
        need(key in value, where, f'lacks "{key}"')
    return value


def choice(value, allowed, where):
    need(value in allowed, where, f'{value!r} is not one of {", ".join(allowed)}')
    return value


def place(value, where):
    need(isinstance(value, list) and len(value) == 4 and all(map(is_int, value)), where, 'must be [x, y, z, map]')
    x, y, z, map_id = value
    need(0 <= x < vh.MAX_COORD and 0 <= y < vh.MAX_COORD and vh.MIN_Z <= z <= vh.MAX_Z and 0 <= map_id <= vh.MAX_MAP,
         where, f'out of range (x and y 0..{vh.MAX_COORD - 1}, z {vh.MIN_Z}..{vh.MAX_Z}, map 0..{vh.MAX_MAP})')


def zoom(value, where):
    need(is_number(value) and vh.MIN_ZOOM <= value <= vh.MAX_ZOOM, where,
         f'must be a number from {vh.MIN_ZOOM} to {vh.MAX_ZOOM}')


def seconds(value, where):
    need(is_number(value) and 0 < value <= MAX_SECONDS, where, f'must be a number of seconds, at most {MAX_SECONDS}')


def pose(value, where):
    table(value, where, ('position',), ('turn', 'look_at'))
    numbers(value['position'], 3, where, '[x, height, y] in position')
    need(not ('turn' in value and 'look_at' in value), where, 'takes turn or look_at, not both')
    for key, shape in (('turn', '[yaw, pitch, roll] in turn'), ('look_at', '[x, height, y] in look_at')):
        if key in value:
            numbers(value[key], 3, where, shape)


def key_names(value, where):
    need(isinstance(value, list) and all(isinstance(key, str) and key for key in value), where,
         'must be a list of key names such as "KeyD"')


def check_name(value, where):
    need(isinstance(value, str) and vh.NAME_PATTERN.match(value), where,
         f'the name {value!r} is not lower-case words joined by "-"')


def point(value, where):
    numbers(value, 2, where, '[x, y] in window pixels')


def check_hold(value, where):
    table(value, where, ('keys', 'seconds'))
    key_names(value['keys'], where)
    need(value['keys'], where, 'needs a key')
    seconds(value['seconds'], where)


def check_sweep(value, where):
    table(value, where, ('name', 'frames'), ('zoom', 'position'))
    need(('zoom' in value) != ('position' in value), where, 'needs zoom = [from, to] or position = [[..], [..]]')
    need(is_int(value['frames']) and 2 <= value['frames'] <= MAX_SWEEP_FRAMES, where,
         f'frames must be 2 to {MAX_SWEEP_FRAMES}')
    if 'zoom' in value:
        for end in numbers(value['zoom'], 2, where, '[from, to] in zoom'):
            zoom(end, where)
    else:
        need(isinstance(value['position'], list) and len(value['position']) == 2, where,
             'position must be two [x, height, y]')
        for end in value['position']:
            numbers(end, 3, where, 'two [x, height, y] in position')


def check_record(value, where):
    table(value, where, ('name', 'seconds'), ('keys', 'lead', 'effects'))
    if 'effects' in value:
        check_effects(value['effects'], where)
    seconds(value['seconds'], where)
    key_names(value.get('keys', []), where)
    need(is_number(value.get('lead', 0)) and 0 <= value.get('lead', 0) <= MAX_SECONDS, where, 'lead is in seconds')


def check_recording(value, window):
    where = 'recording'
    table(value, where, (), ('fps', 'slow_motion', 'box'))
    for key, default in DEFAULT_RECORDING.items():
        value.setdefault(key, default)
    fps, slow, box = value['fps'], value['slow_motion'], value['box']
    need(is_int(fps) and 0 < fps <= MAX_RECORD_FPS, where, f'fps must be a whole number, at most {MAX_RECORD_FPS}')
    need(is_int(slow) and 1 <= slow <= MAX_SLOW_MOTION, where, f'slow_motion must be a whole 1 to {MAX_SLOW_MOTION}')
    need(fps % slow == 0, where, 'fps must be a multiple of slow_motion: the build draws fps / slow_motion a second')
    if box is not None:
        need(isinstance(box, list) and len(box) == 4 and all(map(is_int, box)) and min(box) >= 0 and min(box[2:]) > 0,
             where, 'box must be [left, top, width, height] in window pixels')
        need(box[0] + box[2] <= window[0] and box[1] + box[3] <= window[1], where,
             f'the box leaves the {window[0]}x{window[1]} window')


def check_pick(value, where):
    table(value, where, ('name', 'points'))
    need(isinstance(value['points'], list) and value['points'], where, 'needs a point')
    for item in value['points']:
        point(item, where)


def mobile_list(value, where):
    """The mobiles as the fixtures file reads them, with its defaults; an empty list removes those before."""
    if value == []:
        return ()
    try:
        return vh.FixtureFile('plan', '').mobile_list(value, where, 0)
    except vh.HarnessError as error:
        raise PlanError(str(error).removeprefix('plan:0: ')) from error


def check_mobiles(value, where):
    mobile_list(value, where)


def effect_list(value, where, mobiles):
    """The requested effects as the fixtures file reads them, held or not; an empty list ends those before."""
    if value == []:
        return ()
    try:
        return vh.FixtureFile('plan', '').effect_list(value, where, 0, mobiles, held=False)
    except vh.HarnessError as error:
        raise PlanError(str(error).removeprefix('plan:0: ')) from error


def check_effects(value, where):
    # The runner checks again with the number of mobiles there are at its step.
    effect_list(value, where, vh.MAX_FIXTURE_MOBILES)


def check_set(value, where):
    need(isinstance(value, dict) and value, where, 'must be a table of settings, such as { caves = false }')


STEPS = {
    'teleport': place, 'zoom': zoom,
    'style': lambda value, where: choice(value, vh.STYLES, where),
    'time': lambda value, where: choice(value, vh.TIMES, where),
    'sources': lambda value, where: check_sources(value, where),
    'set': check_set, 'pose': pose, 'mobiles': check_mobiles, 'effects': check_effects, 'hold': check_hold,
    'tap': lambda value, where: key_names([value], where),
    'click': point, 'wait': seconds, 'capture': check_name, 'sweep': check_sweep, 'record': check_record,
    'status': check_name, 'pick': check_pick,
}


def check_sources(value, where):
    need(isinstance(value, list) and len(value) == 2, where, 'must be [art, land]')
    choice(value[0], vh.ART_SOURCES, where)
    choice(value[1], vh.LAND_SOURCES, where)


def step_name(kind, value):
    """The name of the file a step writes, or None."""
    if kind in ('capture', 'status'):
        return value
    return value['name'] if kind in ('sweep', 'record', 'pick') else None


def read_plan(path):
    """The plan, checked; every error names its place."""
    try:
        plan = tomllib.loads(Path(path).read_text())
    except tomllib.TOMLDecodeError as error:
        raise PlanError(f'{path}: {error}') from error
    for key in plan:
        need(key in PLAN_KEYS, path, f'unknown key "{key}"; allowed: {", ".join(sorted(PLAN_KEYS))}')
    for key in PLAN_REQUIRED:
        need(key in plan, path, f'lacks "{key}"')
    place(plan['start'], 'start')
    plan.setdefault('zoom', 1.0)
    zoom(plan['zoom'], 'zoom')
    for key, default, allowed in (('style', 'enhanced', vh.STYLES), ('time', 'afternoon', vh.TIMES),
                                  ('camera', 'orthographic', vh.CAMERAS), ('art', None, vh.ART_SOURCES),
                                  ('land', None, vh.LAND_SOURCES)):
        plan.setdefault(key, default)
        if plan[key] is not None:
            choice(plan[key], allowed, key)
    plan.setdefault('window', list(vh.DEFAULT_WINDOW))
    need(isinstance(plan['window'], list) and len(plan['window']) == 2 and all(map(is_int, plan['window'])),
         'window', 'must be [width, height]')
    need(0 < plan['window'][0] <= vh.MAX_WINDOW_WIDTH and 0 < plan['window'][1] <= vh.MAX_WINDOW_HEIGHT, 'window',
         f'must be at most {vh.MAX_WINDOW_WIDTH} x {vh.MAX_WINDOW_HEIGHT}: a larger one comes up maximized')
    if 'pose' in plan:
        pose(plan['pose'], 'pose')
    if 'player' in plan:
        table(plan['player'], 'player', ('body',), ('mount',))
    plan.setdefault('inspect', False)
    need(isinstance(plan['inspect'], bool), 'inspect', 'must be true or false')
    if 'scene' in plan:
        need(isinstance(plan['scene'], str) and plan['scene'], 'scene', 'must be the path of a scene folder')
        plan['scene'] = str((Path(path).parent / plan['scene']).resolve())
        need(Path(plan['scene']).is_dir(), 'scene', f'{plan["scene"]} is not a folder')
    check_recording(plan.setdefault('recording', {}), plan['window'])
    groups = ('world_rendering', 'graphics', 'style', 'preset')
    for group, values in table(plan.setdefault('settings', {}), 'settings', (), groups).items():
        need(isinstance(values, dict), f'settings.{group}', 'must be a table')
    need(plan['recording']['slow_motion'] == 1 or not plan['settings'].get('graphics', {}).get('vsync'),
         'recording', 'slow_motion needs vsync off: the frame limiter that paces it runs only then')
    need(isinstance(plan['steps'], list) and plan['steps'], 'steps', 'must be a list with a step in it')
    names = set()
    for number, step in enumerate(plan['steps'], 1):
        where = f'step {number}'
        need(isinstance(step, dict) and len(step) == 1, where, 'must be a table with one key, the kind of the step')
        (kind, value), = step.items()
        need(kind in STEPS, where, f'unknown step "{kind}"; allowed: {", ".join(STEPS)}')
        where = f'{where} ({kind})'
        STEPS[kind](value, where)
        name = step_name(kind, value)
        if name is not None:
            check_name(name, where)
            need(name not in names, where, f'the name "{name}" is taken by an earlier step')
            names.add(name)
        moves_camera = kind == 'pose' or (kind == 'sweep' and 'position' in value)
        need(not moves_camera or 'pose' in plan, where, 'needs a pose at the top of the plan, which frees the camera')
        zooms = kind == 'zoom' or (kind == 'sweep' and 'zoom' in value)
        need(not (zooms and 'pose' in plan and plan['camera'] == 'perspective'), where,
             'the free perspective camera has no zoom: move it with pose')
        need(not (kind == 'mobiles' and 'player' in plan), where, 'test mobiles need the player hidden: drop player')
    return plan


def needs_recorder(plan):
    return any('record' in step for step in plan['steps'])


# ----------------------------------------------------------------------------------------------------------------
# The launches
# ----------------------------------------------------------------------------------------------------------------

class VirtualLaunch(vh.Launch):
    """The harness's launch in a private KWin instead of on Desktop 4: the window can be recorded."""

    def start(self):
        screen = tuple(size + margin for size, margin in zip(self.ctx.window, SCREEN_MARGIN))
        command = ([str(vh.LOWPRIO)] if vh.LOWPRIO.is_file() else []) + [str(self.ctx.binary), *self.arguments]
        self.kwin = pk.PrivateKwin(command, self.dir, screen,
                                   dict(self.env) | {'DYNAMAPPER_CONTROL_SOCKET': str(self.socket)})
        self.kwin.start()
        self.child = self.kwin.child
        self.started = time.monotonic()
        while not self.socket.exists():
            self.kwin.check_alive()
            if time.monotonic() - self.started > vh.SOCKET_TIMEOUT_SECONDS:
                raise vh.HarnessError(f'{self.id}: the control socket never appeared')
            time.sleep(vh.SOCKET_POLL_SECONDS)

    def stop(self):
        if getattr(self, 'kwin', None):
            self.kwin.stop()
        self.child = None
        self.socket.unlink(missing_ok=True)

    def app_log(self):
        return self.kwin.app_log


class LaunchArgs:
    """What vh.Context reads of a command line."""

    def __init__(self, out, window, binary, tree, packages):
        self.root, self.window, self.binary, self.tree, self.packages = out, tuple(window), binary, tree, packages


def open_launch(out, label, window, binary, tree, packages, capture, virtual, arguments=()):
    """A launch that starts at "capture", with its sockets and work folders under "out"; "arguments" follow the
    binary on its command line."""
    if not binary.is_file():
        raise vh.HarnessError(f'--binary {binary}: no such file')
    if not vh.supports_switching(binary.resolve()):
        raise vh.HarnessError(f'{binary} is too old: it has no switch commands')
    if not virtual and 'DISPLAY' not in os.environ:
        raise vh.HarnessError('no DISPLAY: the preview needs the X11/XWayland display')
    ctx = vh.Context(LaunchArgs(out, window, binary, tree, packages), label)
    ctx.files.check_overrides(capture.fixture)
    ctx.sockets.mkdir(parents=True, exist_ok=True)
    if len(str(ctx.sockets)) + vh.CONTROL_REPLY_SUFFIX > vh.SUN_PATH_MAX:
        raise vh.HarnessError(f'--out is too long for Unix socket paths: {ctx.sockets}')
    vh.tempfile.tempdir = str(ctx.sockets)
    launch = (VirtualLaunch if virtual else vh.Launch)(ctx, 'run', [capture], live=True)
    launch.spawned = launch.played = False
    launch.arguments = tuple(arguments)
    return launch


class View:
    """What the plan shows now, as the harness's fixture and capture."""

    def __init__(self, plan):
        self.position, self.zoom = list(plan['start']), float(plan['zoom'])
        self.style, self.time, self.camera = plan['style'], plan['time'], plan['camera']
        self.art, self.land = plan['art'], plan['land']
        self.pose = plan.get('pose')
        self.settings = {group: dict(values) for group, values in plan['settings'].items()}
        self.mobiles = ()

    def capture(self, name='view'):
        x, y, z, map_id = self.position
        art, land = fb.STYLE_SOURCES[self.style]
        fixture = vh.Fixture(name=name, guards='a scripted capture', tier='full', map=map_id, x=x, y=y, z=z, tags=(),
                             times=(self.time,), styles=(self.style,), sources={}, quick_sources={}, zoom=self.zoom,
                             camera=self.camera, tolerance=None, settings=self.settings, mobiles=self.mobiles,
                             pose=self.pose)
        return vh.Capture(fixture, self.style, self.time, self.art or art, self.land or land)


class Runner:
    """Takes the steps one by one through a running launch."""

    def __init__(self, launch, plan, out, virtual):
        self.launch, self.plan, self.out, self.virtual = launch, plan, out, virtual
        # A plan that read_plan did not read, as state_stress.py's, records as one without "recording" does.
        self.recording = plan.get('recording', DEFAULT_RECORDING)
        # Real seconds for each second of the plan's walks and recordings.
        self.slow = self.recording['slow_motion']
        self.view = View(plan)
        self.discards = 0
        self.stale = True
        self.problems = []

    def begin(self):
        capture = self.view.capture()
        self.launch.wait_ready(capture)
        self.state = vh.live_state(self.launch.ctx.files, capture)
        if self.view.pose:
            self.send_pose()
        player = self.plan.get('player')
        if player:
            for key, value in (('hide_player', False), ('player_body', player['body']),
                               ('player_mount_body', player.get('mount', 0))):
                self.launch.request({'command': 'set', 'key': key, 'value': value})
        if self.plan['inspect']:
            self.key(INSPECT_KEY, 'tap')
        self.settle()

    def key(self, name, state):
        self.launch.request({'command': 'key', 'key': name, 'state': state})
        self.launch.control.wait_for_input(self.launch.socket, INPUT_TIMEOUT_SECONDS)

    def send_pose(self):
        self.launch.request({'command': vh.POSE_COMMAND} | self.view.pose)

    def settle(self):
        """Wait for the scene; the next picture is taken twice, for the first may be the one before the change."""
        capture = self.view.capture()
        self.launch.wait_ready(capture)
        time.sleep(vh.SETTLE_SECONDS)
        self.launch.wait_ready(capture)
        self.stale = True

    def switch(self):
        self.launch.switch(self.view.capture(), self.state)
        self.settle()

    def discard(self):
        if self.stale:
            self.discards += 1
            self.launch.capture_png(self.launch.staging / f'discard-{self.discards}.png')
            self.stale = False

    def follow_player(self):
        """After a walk the view is wherever the player got to."""
        self.view.position = list(self.launch.request({'command': 'status'})['position'])
        self.state['position'] = list(self.view.position)

    def problem(self, text):
        self.problems.append(text)
        vh.log(f'  PROBLEM: {text}')

    # -- steps ---------------------------------------------------------------------------------------------------
    def teleport(self, value):
        self.view.position = list(value)
        self.switch()

    def zoom(self, value):
        self.view.zoom = float(value)
        self.switch()

    def style(self, value):
        self.view.style = value
        self.switch()

    def time(self, value):
        self.view.time = value
        self.switch()

    def sources(self, value):
        self.view.art, self.view.land = value
        self.switch()

    def set(self, value):
        for key, setting in value.items():
            group = next((name for name, keys in vh.LIVE_SETTINGS.items() if key in keys), None)
            if group is None:
                self.launch.request({'command': 'set', 'key': key, 'value': setting})
            else:
                self.view.settings = self.view.settings | {
                    group: self.view.settings.get(group, {}) | {key: setting}}
        self.switch()

    def pose(self, value):
        self.view.pose = value
        self.send_pose()
        self.settle()

    def mobiles(self, value):
        self.view.mobiles = mobile_list(value, 'mobiles')
        self.launch.place_mobiles(self.view.capture())
        self.settle()

    def effects(self, value):
        self.play(value)
        self.settle()

    def play(self, effects):
        self.launch.play_effects(effect_list(effects, 'effects', len(self.view.mobiles)))

    def hold(self, value):
        self.press(value['keys'], value['seconds'] * self.slow)
        self.follow_player()
        self.settle()
        return {'position': self.view.position}

    def press(self, keys, duration):
        pressed = []
        try:
            for key in keys:
                self.key(key, 'press')
                pressed.append(key)
            time.sleep(duration)
        finally:
            for key in reversed(pressed):
                self.key(key, 'release')

    def tap(self, value):
        self.key(value, 'tap')
        time.sleep(vh.SETTLE_SECONDS)
        self.stale = True

    def click(self, value):
        self.launch.request({'command': 'click', 'x': float(value[0]), 'y': float(value[1]), 'button': 'left',
                             'state': 'tap'})
        self.launch.control.wait_for_input(self.launch.socket, INPUT_TIMEOUT_SECONDS)
        time.sleep(vh.SETTLE_SECONDS)
        self.stale = True

    def wait(self, value):
        time.sleep(value)

    def capture(self, name):
        self.discard()
        capture = self.view.capture(name)
        if 'player' in self.plan:
            # A body that is drawn moves even when it stands: no two pictures are equal, so one is taken.
            png = self.launch.capture_png(self.launch.staging / f'{name}.png')
            attempts, stable, difference = 1, None, None
        else:
            png, attempts, stable, difference = self.launch.capture_stable(capture)
        shutil.copyfile(png, self.out / f'{name}.png')
        if stable is False:
            self.problem(f'{name}: no two pictures in a row were equal, the last two differ by {difference}')
        for text in self.launch.verify(capture, self.launch.request({'command': 'status'})):
            self.problem(f'{name}: {text}')
        return {'file': f'{name}.png', 'attempts': attempts, 'stable': stable}

    def sweep(self, value):
        folder = self.out / value['name']
        folder.mkdir()
        self.discard()
        staging = self.launch.staging / value['name']
        staging.mkdir()
        last = value['frames'] - 1
        for index in range(value['frames']):
            part = index / last
            if 'zoom' in value:
                start, end = value['zoom']
                self.view.zoom = start * (end / start) ** part
                self.launch.request({'command': 'set', 'key': 'zoom', 'value': self.view.zoom})
                self.state['zoom'] = self.view.zoom
            else:
                start, end = value['position']
                self.view.pose = self.view.pose | {'position': [a + (b - a) * part for a, b in zip(start, end)]}
                self.send_pose()
            if index == 0:
                self.settle()
                self.discard()
            time.sleep(SWEEP_STEP_SECONDS)
            png = self.launch.capture_png(staging / f'{index:03}.png')
            shutil.copyfile(png, folder / png.name)
        self.settle()
        return {'folder': value['name'], 'frames': value['frames']}

    def record(self, value):
        kwin = self.launch.kwin
        window = kwin.window()
        fps, box = self.recording['fps'], self.recording['box']
        path = self.out / f'{value["name"]}.mkv'
        grab = path.with_suffix('.grab.mkv') if self.slow > 1 else path
        keys, lead = value.get('keys', []), value.get('lead', DEFAULT_LEAD_SECONDS if value.get('keys') else 0.0)
        effects = value.get('effects')
        drawn_before = self.launch.request({'command': 'status'}).get('total_frames', 0) if self.slow > 1 else None
        began = time.time()
        recording = kwin.record(grab, (lead + value['seconds']) * self.slow, window, fps, box)
        try:
            time.sleep(lead * self.slow)
            if effects is not None:
                self.play(effects)
            pressed_at = time.time()
            self.press(keys, value['seconds'] * self.slow)
        finally:
            grab_start = kwin.finish(recording)
        if grab_start is None or abs(grab_start - began) > pk.FFMPEG_SLACK_SECONDS:
            grab_start = began
        # Real seconds from the first grab.
        pressed = max(pressed_at - grab_start, 0.0)
        hashes = pk.frame_hashes(grab)
        result = {'file': path.name, 'fps': fps, 'slow_motion': self.slow, 'box': box,
                  'size': kwin.window_size(window), 'lead': lead, 'seconds': value['seconds']}
        if self.slow > 1:
            hashes, pressed, proof = self.fold(grab, path, hashes, pressed, value['seconds'] if keys else 0,
                                               drawn_before)
            result |= proof
        result |= {'frames': len(hashes), 'distinct_frames': len(set(hashes)),
                   'pressed': round(pressed, 3) if keys else 0.0}
        if keys:
            moving = hashes[round((pressed + SET_OFF_SECONDS) * fps):]
            still = pk.longest_still(moving) / fps
            result['longest_still_seconds'] = round(still, 2)
            if still > FROZEN_SECONDS:
                self.problem(f'{path.name}: the picture held still for {still:.1f} s while keys were held: the '
                             f'recording froze, or something stopped the player. Record it again.')
            self.follow_player()
            result['position'] = self.view.position
            self.settle()
        path.with_suffix('.json').write_text(json.dumps(result, indent=1))
        return result

    def fold(self, grab, path, hashes, pressed, moving_seconds, drawn_before):
        """Folds the slow grab into path, a frame for every slow_motion grabs of each run of equal ones, and deletes
        the grab. Returns the clip's frame hashes, the seconds into the clip the keys went down, and the figures that
        tell whether it holds every frame the build drew once: the frames the build drew in any span as long as the
        walk's, against the frames the clip has for the walk."""
        runs = pk.runs(hashes)
        counts = pk.fold_counts([length for _, length in runs], self.slow)
        fps = self.recording['fps']
        pk.fold(grab, path, [start for start, _ in runs], counts, fps)
        times = pk.frame_times(grab)
        grab.unlink()
        starts = [start for start, _ in runs]
        before = [0]
        for count in counts:
            before.append(before[-1] + count)

        def clip_frames_before(grab_index):
            return before[bisect.bisect_left(starts, grab_index)]

        folded = [hashes[start] for start, count in zip(starts, counts) for _ in range(count)]
        gaps = [later - earlier for earlier, later in zip(times, times[1:])]
        proof = {'grabs': len(hashes), 'grab_fps': round(len(gaps) / times[-1], 2) if gaps else None,
                 'longest_grab_gap_ms': round(max(gaps, default=0) * MS_PER_SECOND, 1)}
        if moving_seconds:
            first = bisect.bisect_left(times, pressed + SET_OFF_SECONDS * self.slow)
            last = min(bisect.bisect_left(times, pressed + moving_seconds * self.slow), len(times) - 1)
            walk = [length for start, length in runs if first <= start < last]
            proof['walk_runs'] = dict(sorted(collections.Counter(walk).items()))
            proof['walk_frames'] = clip_frames_before(last) - clip_frames_before(first)
            proof['walk_seconds'] = round(times[last] - times[first], 3)
            drawn = self.drawn_frames(drawn_before)
            walk_span = times[last] - times[first]
            span = pk.frames_in_span([us / US_PER_SECOND for us in drawn], walk_span) if drawn else None
            proof['drawn_in_walk_span'] = list(span) if span else None
            if drawn:
                # How evenly the walk moves: each frame moves as far as its length.
                lengths = [us / US_PER_MS for us in drawn]
                mean = sum(lengths) / len(lengths)
                spread = (sum((length - mean) ** 2 for length in lengths) / len(lengths)) ** 0.5
                proof['drawn_frame_ms'] = {'mean': round(mean, 2), 'sd': round(spread, 2), 'max': round(max(lengths), 2)}
            if span and not span[0] - FOLD_SLACK_FRAMES <= proof['walk_frames'] <= span[1] + FOLD_SLACK_FRAMES:
                self.problem(f'{path.name}: {proof["walk_frames"]} frames for the walk, but the build drew '
                             f'{span[0]} to {span[1]} in that time: frames were lost or doubled. Record it again.')
        return folded, clip_frames_before(bisect.bisect_left(times, pressed)) / fps, proof

    def drawn_frames(self, after):
        """The lengths in microseconds of the frames the build drew after the after-th, or None when it cannot tell."""
        lengths = []
        while True:
            try:
                reply = self.launch.request({'command': 'frame_times', 'after': after + len(lengths)})
            except vh.HarnessError:
                return None
            # The reply starts at the frame after the after-th; older ones have left its history.
            if reply.get('first_frame') != after + len(lengths) + 1:
                return None
            lengths += reply['frame_us']
            if not reply['frame_us'] or after + len(lengths) >= reply['total_frames']:
                return lengths

    def status(self, name):
        (self.out / f'{name}.json').write_text(
            json.dumps(self.launch.request({'command': 'status'}), indent=1))
        return {'file': f'{name}.json'}

    def pick(self, value):
        found = []
        for x, y in value['points']:
            self.launch.request({'command': 'pointer', 'x': float(x), 'y': float(y)})
            self.launch.control.wait_for_input(self.launch.socket, INPUT_TIMEOUT_SECONDS)
            if self.plan['inspect']:
                self.launch.control.wait_for_pick(self.launch.socket, PICK_TIMEOUT_SECONDS)
            time.sleep(POINTER_SETTLE_SECONDS)
            status = self.launch.request({'command': 'status'})
            found.append({'pixel': [x, y], 'terrain': status.get('terrain_cursor'),
                          'inspector': status.get('cursor_inspect') if self.plan['inspect'] else None})
        self.launch.request({'command': 'reset_input'})
        (self.out / f'{value["name"]}.json').write_text(json.dumps(found, indent=1))
        self.stale = True
        return {'file': f'{value["name"]}.json', 'points': len(found)}

    def run(self):
        """Every step in turn; returns their log. A step that fails ends the run, the log names it."""
        log = []
        for number, step in enumerate(self.plan['steps'], 1):
            (kind, value), = step.items()
            began = time.monotonic()
            if not self.virtual and began - self.launch.started > vh.PREVIEW_SECONDS - PREVIEW_MARGIN_SECONDS:
                raise vh.HarnessError(f'step {number}: the preview helper closes the window after '
                                      f'{vh.PREVIEW_SECONDS} s: split the plan, or run it with --virtual')
            try:
                result = getattr(self, kind)(value)
            except (*vh.VIEW_ERRORS, pk.KwinError) as error:
                gone = '' if self.launch.responsive() else ' (the app is gone)'
                raise vh.HarnessError(f'step {number} ({kind}): {error}{gone}') from error
            entry = {'step': number, 'kind': kind, 'value': value, 'seconds': round(time.monotonic() - began, 2)}
            log.append(entry | ({'result': result} if result else {}))
            vh.log(f'  {number}/{len(self.plan["steps"])} {kind} {json.dumps(value)}  {entry["seconds"]} s')
        return log


def run_plan(args, plan):
    out = args.out / args.label
    if out.exists():
        if not args.replace:
            raise vh.HarnessError(f'{out} exists: pass --replace or another label')
        shutil.rmtree(out)
    if needs_recorder(plan) and not args.virtual:
        raise vh.HarnessError('a record step needs --virtual: a window on an inactive desktop cannot be recorded')
    launch = open_launch(args.out, args.label, plan['window'], args.binary, args.tree, args.packages,
                         View(plan).capture(), args.virtual, ('--scene', plan['scene']) if 'scene' in plan else ())
    prefs = launch.dir / 'assets/settings/user_preferences.toml'
    text = prefs.read_text()
    if plan['inspect']:
        for key in ('show_overlay', 'show_cursor_inspect_overlay'):
            text = vh.toml_set(text, 'performance', key, True)[0]
    slow = plan['recording']['slow_motion']
    if slow > 1:
        # The frame limiter draws fps / slow frames a second, on a steady grid, and the walker goes slow times slower:
        # each frame moves as far as one at fps would, and is on screen long enough for every grab to see it.
        text = vh.toml_set(text, 'performance', 'frame_limit_enabled', True)[0]
        text = vh.toml_set(text, 'performance', 'target_fps', plan['recording']['fps'] // slow)[0]
        text = vh.toml_set(text, 'input', 'movement_speed_multiplier', 1 / slow)[0]
    prefs.write_text(text)
    out.mkdir(parents=True)
    record = {'plan': str(args.plan), 'label': args.label, 'virtual': args.virtual,
              'binary': {'path': str(launch.ctx.binary), 'sha256': vh.file_sha256(launch.ctx.binary)},
              'tree': vh.git_state(launch.ctx.tree), 'window': plan['window'], 'recording': plan['recording'],
              'scene': plan.get('scene'), 'steps': [], 'problems': []}
    failure = None
    runner = Runner(launch, plan, out, args.virtual)
    try:
        with launch.preview_lock():
            try:
                launch.start()
                runner.begin()
                record['steps'] = runner.run()
            except (*vh.VIEW_ERRORS, pk.KwinError) as error:
                failure = str(error)
            finally:
                launch.stop()
        errors = launch.log_errors()
        if errors:
            runner.problem(f'{len(errors)} error lines in the app log, first: {errors[0]}')
        app_log = launch.app_log()
        if app_log and app_log.exists():
            shutil.copyfile(app_log, out / 'app.log')
    finally:
        record.update(problems=runner.problems, failure=failure)
        (out / 'run.json').write_text(json.dumps(record, indent=1, default=str))
        if not args.keep_work:
            shutil.rmtree(launch.ctx.work, ignore_errors=True)
    if failure:
        raise vh.HarnessError(failure)
    print(f'{out}: {len(record["steps"])} steps, {len(runner.problems)} problems')
    return 1 if runner.problems else 0


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('plan', type=Path)
    parser.add_argument('label', nargs='?')
    parser.add_argument('--check', action='store_true', help='read the plan and stop')
    parser.add_argument('--binary', type=Path)
    parser.add_argument('--tree', type=Path, default=REPO, help="the checkout whose assets and shaders it runs with")
    parser.add_argument('--packages', type=Path, default=vh.DEFAULT_PACKAGES)
    parser.add_argument('--virtual', action='store_true', help='in a private KWin: needed by record')
    parser.add_argument('--out', type=Path, default=DEFAULT_OUT)
    parser.add_argument('--replace', action='store_true', help='delete the results of an earlier run of LABEL')
    parser.add_argument('--keep-work', action='store_true', help="keep the launch's folder")
    args = parser.parse_args()
    plan = read_plan(args.plan)
    if args.check:
        print(f'{args.plan}: {len(plan["steps"])} steps' + (', needs --virtual' if needs_recorder(plan) else ''))
        return 0
    if not (args.label and args.binary):
        parser.error('needs a LABEL and --binary')
    check_name(args.label, 'LABEL')
    return run_plan(args, plan)


if __name__ == '__main__':
    try:
        sys.exit(main())
    except (vh.HarnessError, pk.KwinError, OSError) as error:
        print(f'scripted_capture.py: {error}', file=sys.stderr)
        sys.exit(2)
