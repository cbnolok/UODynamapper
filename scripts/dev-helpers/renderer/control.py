#!/usr/bin/env python3
"""Control an opt-in Unix Dynamapper preview without activating its window."""
import argparse
import json
from pathlib import Path
import socket
import tempfile
import time

# A runtime switch (preset, sources, set) is settled only after this many frames: the systems that follow a settings
# change run on the next update, and Bevy requests the pipelines it needs only when it draws with them.
MIN_FRAMES_AFTER_SWITCH = 5


def switch_settled(status):
    """The readiness a runtime switch adds; true for a build without the switch commands (no status.control)."""
    control = status.get('control')
    if control is None:
        return True
    settings = control.get('settings') or {}
    applied = control.get('applied_sources') or {}
    render = status.get('render') or {}
    terrain = status.get('terrain') or {}
    return (control['frames_since_switch'] >= MIN_FRAMES_AFTER_SWITCH
            and not control.get('waiting_pipelines')
            and not render.get('uniforms_dirty')
            and not terrain.get('pending_bakes')
            and applied.get('land') == settings.get('land_texture_source')
            and (applied.get('art') == settings.get('art_texture_source') or not settings.get('enable_statics')))


def land_settled(status):
    """Whether the land draws the view's chunks alone, each with the view's mesh: none waits for its mesh, none of
    another chunk scale or LOD stands (a scale handoff, or a LOD the swap of the zoom's frame has not reached) and
    the chunk sync has nothing queued, and the land page atlas loads no page (nor a source switch's atlas). A binary
    from before stale_mesh_chunks, chunk_sync_pending and land_pages reports them as none."""
    terrain = status.get('terrain') or {}
    return (not terrain.get('unbuilt_chunks') and not terrain.get('stale_mesh_chunks')
            and not terrain.get('chunk_sync_pending') and not (terrain.get('land_pages') or {}).get('pending'))


def mobiles_settled(status):
    """Whether every drawn mobile shows its final frames: no layer waits for its clip, in-betweens or 2x frames; true
    for a build without status.mobiles."""
    return not (status.get('mobiles') or {}).get('waiting_layers')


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


def wait_for_scene(endpoint, timeout, position=None):
    """Wait for matching and settled terrain, art and mobiles, and a settled runtime switch, across three stable
    snapshots."""
    deadline = time.monotonic() + timeout
    stable = 0
    previous = None
    while True:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise TimeoutError('terrain and art did not settle')
        status = request(endpoint, {'command': 'status'}, remaining)
        if position is None:
            position = status.get('position')
        terrain = status.get('terrain')
        art = status.get('art')
        if (position is not None and status.get('position') == list(position)
                and status.get('rendered_position') == list(position) and terrain and art
                and not terrain['metadata_pending']
                and terrain['metadata_revision'] == terrain['submitted_metadata_revision'] and land_settled(status)
                and art['map_id'] == position[3] and art['visible_chunks'] > 0
                and art['atlas_misses'] == 0 and art['pending_pages'] == 0
                # The chunks still building off the frame; a binary from before those builds reports none.
                and art.get('pending_chunk_builds', 0) == 0 and switch_settled(status) and mobiles_settled(status)):
            fingerprint = scene_fingerprint(status)
            stable = stable + 1 if fingerprint == previous else 1
            previous = fingerprint
            if stable >= 3:
                return status
        else:
            stable = 0
            previous = None
        time.sleep(0.1)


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
