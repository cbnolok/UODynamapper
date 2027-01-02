#!/usr/bin/env python3
"""Control an opt-in Unix Dynamapper preview without activating its window."""
import argparse
import itertools
import json
import math
from pathlib import Path
import socket
import tempfile
import time

# A runtime switch (preset, sources, set) is settled only after this many frames: the systems that follow a settings
# change run on the next update, and Bevy requests the pipelines it needs only when it draws with them.
MIN_FRAMES_AFTER_SWITCH = 5
# The snapshots in a row that must agree before a scene counts as settled.
STABLE_SNAPSHOTS = 3
SCENE_POLL_SECONDS = 0.1
# The percentiles of a summary of frame times, and the lengths from which a frame counts as a hitch
# (LONG_FRAME_THRESHOLDS in diagnostics/frame_rate.rs).
FRAME_TIME_PERCENTILES = (50, 95, 99)
LONG_FRAMES_MS = (33, 66, 100)
# The summary lists this many of the frames at least this many times as long as the median one.
HITCHES_LISTED = 12
HITCH_MEDIANS = 2
# How often a client reads the frame times; the app keeps the last 8192.
FRAME_TIME_POLL_SECONDS = 1.0
# An `after` no frame number reaches: the reply holds no frame time, only the count.
PAST_EVERY_FRAME = 2 ** 63


def busy(values, *names):
    """The given status values that are not zero, false or missing, each as a text: what readiness still waits for."""
    return [f'{name} {values[name]}' for name in names if values.get(name)]


def switch_waits(status):
    """What a runtime switch still waits for; nothing in a build without the switch commands (no status.control)."""
    control = status.get('control')
    if control is None:
        return []
    settings = control.get('settings') or {}
    applied = control.get('applied_sources') or {}
    waits = (busy(control, 'waiting_pipelines') + busy(status.get('render') or {}, 'uniforms_dirty')
             + busy(status.get('terrain') or {}, 'pending_bakes'))
    if control['frames_since_switch'] < MIN_FRAMES_AFTER_SWITCH:
        waits.append(f'frames_since_switch {control["frames_since_switch"]}')
    if applied.get('land') != settings.get('land_texture_source'):
        waits.append(f'the land source {settings.get("land_texture_source")}')
    if settings.get('enable_statics') and applied.get('art') != settings.get('art_texture_source'):
        waits.append(f'the art source {settings.get("art_texture_source")}')
    return waits


def switch_settled(status):
    """The readiness a runtime switch adds."""
    return not switch_waits(status)


def land_waits(status):
    """What keeps the land from drawing the view's chunks alone, each with the view's mesh: a chunk that waits for
    its mesh, one of another chunk scale or LOD (a scale handoff, or a LOD the swap of the zoom's frame has not
    reached), a chunk sync with something queued, or a page the land page atlas loads (or a source switch's atlas). A
    binary from before stale_mesh_chunks, chunk_sync_pending and land_pages reports them as none."""
    terrain = status.get('terrain') or {}
    pages = busy(terrain.get('land_pages') or {}, 'pending')
    return (busy(terrain, 'unbuilt_chunks', 'stale_mesh_chunks', 'chunk_sync_pending')
            + [f'land_pages.{text}' for text in pages])


def land_settled(status):
    return not land_waits(status)


def mobiles_waits(status):
    """The layers of drawn mobiles that still wait for their clip, in-betweens or 2x frames; none in a build without
    status.mobiles."""
    return [f'mobiles.{text}' for text in busy(status.get('mobiles') or {}, 'waiting_layers')]


def mobiles_settled(status):
    return not mobiles_waits(status)


def effects_waits(status):
    """What keeps the particle effects from showing: that they are wanted and still loading, or requested ones that
    are not prepared yet. None in a build without status.effects."""
    return [f'effects.{text}' for text in busy(status.get('effects') or {}, 'loading', 'requests_waiting')]


def scene_waits(status, position, statics=True, empty_view=False):
    """What the scene at `position` [x, y, z, map] still waits for, as texts; empty once a single snapshot shows it
    ready. Without `statics` (turned off in the settings) only the land counts. A view must have statics in it unless
    it may be an `empty_view`, as a free camera's: no visible chunk also means that nothing was collected yet."""
    position = list(position)
    waits = [f'{name} {status.get(name)} instead of {position}' for name in ('position', 'rendered_position')
             if status.get(name) != position]
    terrain, art = status.get('terrain'), status.get('art')
    if not terrain or (statics and not art):
        return waits + ['the first terrain or art snapshot']
    waits += busy(terrain, 'metadata_pending')
    if terrain['metadata_revision'] != terrain['submitted_metadata_revision']:
        waits.append(f'metadata_revision {terrain["metadata_revision"]}, submitted '
                     f'{terrain["submitted_metadata_revision"]}')
    waits += land_waits(status) + switch_waits(status)
    if statics:
        # The chunks still building off the frame; a binary from before those builds reports none.
        waits += busy(art, 'atlas_misses', 'pending_pages', 'pending_chunk_builds')
        if art['map_id'] != position[3]:
            waits.append(f'the statics of map {position[3]}')
        if not (art['visible_chunks'] or empty_view):
            waits.append('visible statics chunks')
        waits += mobiles_waits(status) + effects_waits(status)
    return waits


def scene_fingerprint(status):
    """What must hold still across the stable snapshots: the scene's collections, light buffers and switch."""
    art = status.get('art') or {}
    control = status.get('control') or {}
    return (tuple(status.get('position') or ()), (status.get('terrain') or {}).get('metadata_revision'),
            art.get('emitted_instances'), art.get('visible_chunks'), art.get('digest'),
            (status.get('static_lights') or {}).get('instances'), (status.get('static_lights') or {}).get('digest'),
            (status.get('client_light_sprites') or {}).get('instances'),
            (status.get('client_light_sprites') or {}).get('digest'),
            json.dumps(status.get('z_view'), sort_keys=True), control.get('switch_serial'),
            json.dumps(status.get('mobiles'), sort_keys=True))


def request(endpoint, command, timeout):
    with tempfile.TemporaryDirectory(prefix='dynamapper-ctl-') as directory:
        with socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM) as client:
            client.bind(str(Path(directory) / 'reply.sock'))
            client.settimeout(timeout)
            client.sendto(json.dumps(command).encode(), str(endpoint))
            result = json.loads(client.recv(16384))
    if not result.get('ok'):
        raise RuntimeError(result.get('error', 'invalid control response'))
    return result


def png_complete(path):
    try:
        with path.open('rb') as stream:
            if stream.read(8) != b'\x89PNG\r\n\x1a\n':
                return False
            stream.seek(-12, 2)
            return stream.read(12) == b'\x00\x00\x00\x00IEND\xaeB`\x82'
    except (FileNotFoundError, OSError):
        return False


def wait_for_input(endpoint, timeout):
    deadline = time.monotonic() + timeout
    while True:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise TimeoutError('input did not finish')
        status = request(endpoint, {'command': 'status'}, remaining)
        if not status['input']['queued_frames']:
            return status
        time.sleep(0.01)


def wait_for_scene(endpoint, timeout, position=None, statics=True, empty_view=False):
    """Wait for matching and settled terrain, art and mobiles, and a settled runtime switch, across three stable
    snapshots (`scene_waits` says what `statics` and `empty_view` change). The timeout's error names what it waited
    for."""
    deadline = time.monotonic() + timeout
    stable = 0
    previous = None
    waits = ['an answer']
    while True:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise TimeoutError('the scene did not settle: ' + (', '.join(waits) or 'it kept changing'))
        status = request(endpoint, {'command': 'status'}, remaining)
        if position is None:
            position = status.get('position')
        waits = ['a position'] if position is None else scene_waits(status, position, statics, empty_view)
        if not waits:
            fingerprint = scene_fingerprint(status)
            stable = stable + 1 if fingerprint == previous else 1
            previous = fingerprint
            if stable >= STABLE_SNAPSHOTS:
                return status
        else:
            stable = 0
            previous = None
        time.sleep(SCENE_POLL_SECONDS)


class FrameTimes:
    """Every frame's length in milliseconds by the app's own clock, from the moment this is made: each `read` returns
    the frames since the one before. The app keeps the last 8192, so read every few seconds."""

    def __init__(self, endpoint, timeout=30):
        self.endpoint, self.timeout = endpoint, timeout
        self.last = self.ask(PAST_EVERY_FRAME)['total_frames']

    def ask(self, after):
        return request(self.endpoint, {'command': 'frame_times', 'after': after}, self.timeout)

    def read(self):
        lengths = []
        while True:
            reply = self.ask(self.last)
            if reply['first_frame'] > self.last + 1:
                dropped = reply['first_frame'] - self.last - 1
                raise RuntimeError(f'{dropped} frame times were dropped before they were read')
            lengths += [length / 1000 for length in reply['frame_us']]
            self.last += len(reply['frame_us'])
            if self.last >= reply['total_frames']:
                return lengths


def frame_time_summary(lengths):
    """The mean, the percentiles and the longest of some frame times in milliseconds, and the hitches among them: how
    many frames took longer than each limit, and the longest of those far over the median one, each as the seconds
    since the first frame and its length. Hitches at a steady pace have one cause."""
    ordered = sorted(lengths)
    if not ordered:
        return {'frames': 0}
    summary = {'frames': len(ordered), 'mean_ms': sum(ordered) / len(ordered)}
    for percentile in FRAME_TIME_PERCENTILES:
        summary[f'p{percentile}_ms'] = ordered[math.ceil(percentile / 100 * len(ordered)) - 1]
    summary['longest_ms'] = ordered[-1]
    ends = itertools.accumulate(lengths)
    hitches = [[(end - length) / 1000, length] for end, length in zip(ends, lengths)
               if length >= HITCH_MEDIANS * summary['p50_ms']]
    summary['hitches'] = sorted(sorted(hitches, key=lambda hitch: -hitch[1])[:HITCHES_LISTED])
    return summary | {f'over_{limit}_ms': sum(length > limit for length in ordered) for limit in LONG_FRAMES_MS}


def sample_frame_times(endpoint, seconds, timeout=30):
    """The length in milliseconds of every frame of the next `seconds`."""
    frames = FrameTimes(endpoint, timeout)
    lengths, deadline = [], time.monotonic() + seconds
    while (left := deadline - time.monotonic()) > 0:
        time.sleep(min(left, FRAME_TIME_POLL_SECONDS))
        lengths += frames.read()
    return lengths


def wait_for_pick(endpoint, timeout):
    """Wait for a GPU reply for the injected pointer, including an empty hit."""
    deadline = time.monotonic() + timeout
    previous = None
    while True:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise TimeoutError('visible-object query did not finish')
        status = request(endpoint, {'command': 'status'}, remaining)
        pick = status.get('picking')
        pointer = status.get('input', {}).get('pointer')
        scale = status.get('window', {}).get('scale_factor')
        if pick and pointer is not None and scale is not None:
            pixel = [int(value * scale) for value in pointer]
            if pick['ready'] and pick['pixel'] == pixel:
                # The GPU reply is drained before the inspector text updates.
                # Observe a second ready frame before returning its label.
                fingerprint = (tuple(pixel), tuple(status.get('rendered_position') or []))
                if fingerprint == previous:
                    return status
                previous = fingerprint
            else:
                previous = None
        time.sleep(0.05)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--socket', type=Path, required=True)
    parser.add_argument('--timeout', type=float, default=30)
    actions = parser.add_subparsers(dest='command', required=True)
    teleport = actions.add_parser('teleport')
    teleport.add_argument('x', type=int)
    teleport.add_argument('y', type=int)
    teleport.add_argument('--z', type=int, default=0)
    teleport.add_argument('--map', type=int, default=0)
    actions.add_parser('status')
    actions.add_parser('wait-ready', help='Wait for stable terrain and sprite readiness before capture')
    actions.add_parser('readiness', help='What the scene still waits for before it is ready, from one snapshot')
    frames = actions.add_parser('frame-times', help='Time every frame for some seconds: mean, percentiles, longest, '
                                'hitches')
    frames.add_argument('seconds', type=float)
    actions.add_parser('wait-pick', help='Wait for visible-object picking at the app-only pointer')
    capture = actions.add_parser('capture')
    capture.add_argument('path', type=Path)
    key = actions.add_parser('key', help='Send a named Bevy KeyCode, for example F2 or ControlLeft')
    key.add_argument('key')
    key.add_argument('--state', choices=['tap', 'press', 'release'], default='tap')
    key.add_argument('--text', help='Optional logical text produced by this key')
    text = actions.add_parser('text', help='Type text into the current app input field')
    text.add_argument('text')
    pointer = actions.add_parser('pointer', help='Move the app-only pointer in logical window pixels')
    pointer.add_argument('x', type=float)
    pointer.add_argument('y', type=float)
    click = actions.add_parser('click')
    click.add_argument('x', type=float)
    click.add_argument('y', type=float)
    click.add_argument('--button', choices=['left', 'right', 'middle', 'back', 'forward'], default='left')
    click.add_argument('--state', choices=['tap', 'press', 'release'], default='tap')
    scroll = actions.add_parser('scroll', help='Scroll horizontal/vertical line deltas at the app pointer')
    scroll.add_argument('x', type=float)
    scroll.add_argument('y', type=float)
    actions.add_parser('reset-input', help='Discard pending input and release controller-held keys/buttons')
    preset = actions.add_parser('preset', help='Switch the render style and time of day, as the Render Style and '
                                'Time of Day buttons do')
    preset.add_argument('style', help='classic, enhanced, kr or painterly')
    preset.add_argument('time', help='morning, afternoon, night or cave')
    sources = actions.add_parser('sources', help='Switch the art and land texture sources, as the preferences do')
    sources.add_argument('art', help='cc or ec')
    sources.add_argument('land', help='cc, ec or kr')
    actions.add_parser('reload-land', help='Drop the cached map blocks and statics chunks; the statics digest must '
                       'not change after wait-ready')
    pose = actions.add_parser('free-camera-pose', help='Place the free camera ([window] free_camera) exactly')
    pose.add_argument('position', type=float, nargs=3, metavar=('X', 'HEIGHT', 'Y'),
                      help='world units: the map\'s x, the height (4/44 a z unit), the map\'s y')
    aim = pose.add_mutually_exclusive_group()
    aim.add_argument('--turn', type=float, nargs=3, metavar=('YAW', 'PITCH', 'ROLL'),
                     help='degrees from the isometric view, about the camera\'s own axes')
    aim.add_argument('--look-at', type=float, nargs=3, metavar=('X', 'HEIGHT', 'Y'), help='the point it looks at')
    spawn = actions.add_parser('spawn-mobile', help='Place a standing test mobile on the player\'s map')
    spawn.add_argument('x', type=int)
    spawn.add_argument('y', type=int)
    spawn.add_argument('body', type=int)
    spawn.add_argument('--z', type=int, default=0)
    spawn.add_argument('--mount', type=int, default=0, help='the mount body, 0 for none')
    spawn.add_argument('--facing', type=int, default=0, help='0 north, clockwise to 7 north-west')
    spawn.add_argument('--clip-secs', type=float, help='the time into its standing clip it is held at (default 0)')
    actions.add_parser('clear-mobiles', help='Remove every mobile spawn-mobile placed')
    setting = actions.add_parser('set', help='Set one whitelisted setting, for example set show_only_player_floor true')
    setting.add_argument('key')
    setting.add_argument('value', help='a JSON value such as true or 1.5; a bare word such as black is a string')
    args = parser.parse_args()
    command = {'command': args.command}
    if args.command == 'readiness':
        status = request(args.socket, {'command': 'status'}, args.timeout)
        waits = scene_waits(status, status.get('position') or [])
        print(json.dumps({'ready': not waits, 'waits_for': waits}))
        return
    if args.command == 'frame-times':
        print(json.dumps(frame_time_summary(sample_frame_times(args.socket, args.seconds, args.timeout))))
        return
    if args.command == 'free-camera-pose':
        command.update(command='free_camera_pose', position=args.position)
        command.update({key: value for key, value in (('turn', args.turn), ('look_at', args.look_at)) if value})
    if args.command == 'teleport':
        command.update(x=args.x, y=args.y, z=args.z, map=args.map)
    if args.command == 'capture':
        command['path'] = str(args.path.resolve())
    if args.command == 'key':
        command.update(key=args.key, state=args.state)
        if args.text is not None:
            command['text'] = args.text
    if args.command == 'text':
        command['text'] = args.text
    if args.command in ['pointer', 'click', 'scroll']:
        command.update(x=args.x, y=args.y)
    if args.command == 'click':
        command.update(button=args.button, state=args.state)
    if args.command == 'reset-input':
        command['command'] = 'reset_input'
    if args.command == 'reload-land':
        command['command'] = 'reload_land'
    if args.command == 'spawn-mobile':
        command.update(command='spawn_mobile', x=args.x, y=args.y, z=args.z, body=args.body, mount=args.mount,
                       facing=args.facing)
        if args.clip_secs is not None:
            command['clip_secs'] = args.clip_secs
    if args.command == 'clear-mobiles':
        command['command'] = 'clear_mobiles'
    if args.command == 'preset':
        command.update(style=args.style, time=args.time)
    if args.command == 'sources':
        command.update(art=args.art, land=args.land)
    if args.command == 'set':
        try:
            value = json.loads(args.value)
        except json.JSONDecodeError:
            value = args.value
        command.update(key=args.key, value=value)
    result = (wait_for_scene(args.socket, args.timeout) if args.command == 'wait-ready'
              else wait_for_pick(args.socket, args.timeout) if args.command == 'wait-pick'
              else request(args.socket, command, args.timeout))
    if args.command in ['key', 'text', 'pointer', 'click', 'scroll', 'reset-input']:
        # Acknowledgement means queued. Drain press/release frames; UI animation,
        # settings saves and GPU uploads may still need settling before capture.
        wait_for_input(args.socket, args.timeout)
        result['input_queue_empty'] = True
    if args.command == 'capture':
        path = Path(command['path'])
        deadline = time.monotonic() + args.timeout
        while not png_complete(path):
            if time.monotonic() >= deadline:
                raise TimeoutError(f'capture did not finish: {path}')
            time.sleep(0.05)
        result['capture_complete'] = str(path)
    print(json.dumps(result))


if __name__ == '__main__':
    try:
        main()
    except (OSError, ValueError, RuntimeError, TimeoutError) as error:
        raise SystemExit(str(error)) from error
