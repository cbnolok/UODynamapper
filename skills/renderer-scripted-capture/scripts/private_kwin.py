"""The renderer in a KWin of its own: a virtual screen nobody sees, with XWayland and the real GPU.

Its window can be grabbed and recorded at full speed, which the windows on an inactive desktop refuse (BadMatch). KWin
and the program get config and data folders inside the run's folder, so neither reads nor writes the user's.

Drive the program through its own control socket. Clicks and keys sent with xdotool are not dependable here: KWin asks
for leave first (XwaylandEisNoPrompt), and with it a GUI took the first click but missed later ones (2026-12-19).
"""
import os
import shlex
import shutil
import signal
import subprocess
import time
from pathlib import Path

START_TIMEOUT_SECONDS = 30
WINDOW_TIMEOUT_SECONDS = 60
STOP_SECONDS = 10
POLL_SECONDS = 0.2
FPS = 30
# How long ffmpeg may take past the clip's own length.
FFMPEG_SLACK_SECONDS = 60
PROGRAMS = ('dbus-run-session', 'kwin_wayland', 'xdotool', 'ffmpeg')


class KwinError(RuntimeError):
    pass


class PrivateKwin:
    def __init__(self, command, folder, screen, env=None):
        """Runs "command" (a list) with "folder" as its working folder, on a virtual screen of "screen" pixels."""
        missing = [name for name in PROGRAMS if shutil.which(name) is None]
        if missing:
            raise KwinError(f'not installed: {", ".join(missing)}')
        self.command, self.folder, self.screen = [str(part) for part in command], Path(folder), screen
        self.env = dict(env or {})
        self.child = self.display = self.out = None

    @property
    def app_log(self):
        return self.folder / 'app.log'

    @property
    def kwin_log(self):
        return self.folder / 'kwin.log'

    def start(self):
        env = {key: value for key, value in os.environ.items() if key not in ('DISPLAY', 'WAYLAND_DISPLAY')}
        for key, name in (('XDG_CONFIG_HOME', 'config'), ('XDG_DATA_HOME', 'data')):
            (self.folder / name).mkdir(parents=True, exist_ok=True)
            env[key] = str(self.folder / name)
        env['TMPDIR'] = str(self.folder)
        env |= self.env
        display = self.folder / 'display'
        display.unlink(missing_ok=True)
        # KWin runs this script once XWayland is up, with its DISPLAY. The command is written into it because KWin starts
        # each of its own arguments as a program. Without WAYLAND_DISPLAY the program opens an X11 window, which xdotool
        # finds and ffmpeg can grab.
        holder = self.folder / 'holder.sh'
        holder.write_text('#!/bin/sh\n'
                          'cd "$(dirname "$0")" || exit 1\n'
                          'echo "$DISPLAY" > display.new && mv display.new display\n'
                          'unset WAYLAND_DISPLAY\n'
                          f'exec {shlex.join(self.command)} > app.log 2>&1\n')
        holder.chmod(0o755)
        self.out = open(self.kwin_log, 'w')
        self.child = subprocess.Popen(
            ['dbus-run-session', '--', 'kwin_wayland', '--virtual', '--xwayland', '--no-lockscreen',
             '--width', str(self.screen[0]), '--height', str(self.screen[1]),
             '--socket', f'private-kwin-{os.getpid()}', '--', str(holder)],
            cwd=self.folder, env=env, stdin=subprocess.DEVNULL, stdout=self.out, stderr=subprocess.STDOUT,
            start_new_session=True)
        deadline = time.monotonic() + START_TIMEOUT_SECONDS
        while not display.exists():
            self.check_alive()
            if time.monotonic() > deadline:
                raise KwinError(f'KWin gave no display; see {self.kwin_log}')
            time.sleep(POLL_SECONDS)
        self.display = display.read_text().strip()

    def alive(self):
        return self.child is not None and self.child.poll() is None

    def check_alive(self):
        if not self.alive():
            raise KwinError(f'KWin ended early; see {self.kwin_log} and {self.app_log}')

    def stop(self):
        """Ends KWin's whole process group: the program, XWayland and the session daemons with it."""
        if self.child is None:
            return
        for number in (signal.SIGTERM, signal.SIGKILL):
            try:
                os.killpg(self.child.pid, number)
            except ProcessLookupError:
                break
            try:
                self.child.wait(STOP_SECONDS)
            except subprocess.TimeoutExpired:
                continue
            if number == signal.SIGTERM:
                # dbus-run-session may be gone before its children: give them the same moment, then end the group.
                time.sleep(POLL_SECONDS)
        self.out.close()
        self.child = None

    def run(self, *command, **options):
        return subprocess.run([str(part) for part in command], env=dict(os.environ, DISPLAY=self.display),
                              stdin=subprocess.DEVNULL, capture_output=True, text=True, **options)

    def window(self):
        """The id of the program's window, once it is shown."""
        deadline = time.monotonic() + WINDOW_TIMEOUT_SECONDS
        while True:
            found = self.run('xdotool', 'search', '--onlyvisible', '--name', '.').stdout.split()
            if found:
                return found[-1]
            self.check_alive()
            if time.monotonic() > deadline:
                raise KwinError(f'no window on {self.display}; see {self.app_log}')
            time.sleep(POLL_SECONDS)

    def window_size(self, window):
        """Its width and height in pixels."""
        values = dict(line.split('=', 1) for line in
                      self.run('xdotool', 'getwindowgeometry', '--shell', window, check=True).stdout.split())
        return int(values['WIDTH']), int(values['HEIGHT'])

    def record(self, path, seconds, window):
        """Starts recording the window for "seconds" into a lossless .mkv. Pass the result to finish()."""
        return subprocess.Popen(
            ['ffmpeg', '-y', '-loglevel', 'error', '-f', 'x11grab', '-draw_mouse', '0', '-framerate', str(FPS),
             '-window_id', window, '-i', self.display, '-t', f'{seconds:.3f}', '-c:v', 'libx264rgb', '-qp', '0',
             '-preset', 'ultrafast', str(path)], env=dict(os.environ, DISPLAY=self.display),
            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)

    @staticmethod
    def finish(recording):
        try:
            _, errors = recording.communicate(timeout=FFMPEG_SLACK_SECONDS)
        except subprocess.TimeoutExpired:
            recording.kill()
            recording.communicate()
            raise KwinError('ffmpeg did not finish the recording') from None
        if recording.returncode:
            raise KwinError(f'the recording failed: {errors.strip()}')


def frame_hashes(path):
    """A hash of each frame of a video: equal neighbours are a picture that did not change."""
    result = subprocess.run(['ffmpeg', '-v', 'error', '-i', str(path), '-f', 'framemd5', '-'], check=True,
                            stdin=subprocess.DEVNULL, capture_output=True, text=True)
    return [line.rpartition(',')[2].strip() for line in result.stdout.splitlines() if not line.startswith('#')]


def longest_still(hashes):
    """The length of the longest run of equal neighbours, in frames."""
    longest = run = 0
    previous = None
    for value in hashes:
        run = run + 1 if value == previous else 1
        longest = max(longest, run)
        previous = value
    return longest

