"""The renderer in a KWin of its own: a virtual screen nobody sees, with XWayland and the real GPU.

Its window can be grabbed and recorded at full speed, which the windows on an inactive desktop refuse (BadMatch). KWin
and the program get config and data folders inside the run's folder, so neither reads nor writes the user's.

Drive the program through its own control socket. Clicks and keys sent with xdotool are not dependable here: KWin asks
for leave first (XwaylandEisNoPrompt), and with it a GUI took the first click but missed later ones (2026-12-19).
"""
import math
import os
import re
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
# The grabbed frames ffmpeg may hold while its encoder catches up, so that a slow frame to encode delays no grab.
GRAB_QUEUE_FRAMES = 256
# ffmpeg's input dump gives the time of the first grab, in seconds of the wall clock (x11grab stamps each frame so).
GRAB_START = re.compile(r'\bstart: (\d+\.\d+)')
BYTES_PER_PIXEL = 3
# Every frame of a video once, as frame_hashes and fold read them. By default ffmpeg doubles or drops frames to an even
# rate for rawvideo, and framemd5 drops a frame on the same millisecond as the one before, which two grabs can be.
EVERY_FRAME = ('-fps_mode', 'passthrough')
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

    def record(self, path, seconds, window, fps=FPS, box=None):
        """Starts recording the window, or the box (left, top, width, height) of it, for "seconds" at fps grabs a
        second into a lossless .mkv. Pass the result to finish()."""
        area = [] if box is None else ['-grab_x', str(box[0]), '-grab_y', str(box[1]),
                                       '-video_size', f'{box[2]}x{box[3]}']
        return subprocess.Popen(
            ['ffmpeg', '-y', '-nostats', '-loglevel', 'info', '-thread_queue_size', str(GRAB_QUEUE_FRAMES),
             '-f', 'x11grab', '-draw_mouse', '0', '-framerate', str(fps), '-window_id', window, *area,
             '-i', self.display, '-t', f'{seconds:.3f}', '-c:v', 'libx264rgb', '-qp', '0', '-preset', 'ultrafast',
             str(path)], env=dict(os.environ, DISPLAY=self.display),
            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)

    @staticmethod
    def finish(recording):
        """Waits for the recording; returns the wall clock time (time.time()) of its first frame, or None."""
        try:
            _, errors = recording.communicate(timeout=FFMPEG_SLACK_SECONDS)
        except subprocess.TimeoutExpired:
            recording.kill()
            recording.communicate()
            raise KwinError('ffmpeg did not finish the recording') from None
        if recording.returncode:
            raise KwinError(f'the recording failed: {errors.strip()[-2000:]}')
        start = GRAB_START.search(errors)
        return float(start.group(1)) if start else None


def frame_hashes(path):
    """A hash of each frame of a video: equal neighbours are a picture that did not change."""
    result = subprocess.run(['ffmpeg', '-v', 'error', '-i', str(path), *EVERY_FRAME, '-f', 'framemd5', '-'], check=True,
                            stdin=subprocess.DEVNULL, capture_output=True, text=True)
    return [line.rpartition(',')[2].strip() for line in result.stdout.splitlines() if not line.startswith('#')]


def frame_times(path):
    """The time of each frame of a video, in seconds from its first."""
    result = subprocess.run(['ffprobe', '-v', 'error', '-select_streams', 'v:0', '-show_entries', 'frame=pts_time',
                             '-of', 'csv=p=0', str(path)], check=True, stdin=subprocess.DEVNULL, capture_output=True,
                            text=True)
    times = [float(value) for value in result.stdout.replace(',', ' ').split()]
    return [value - times[0] for value in times]


def video_size(path):
    result = subprocess.run(['ffprobe', '-v', 'error', '-select_streams', 'v:0', '-show_entries',
                             'stream=width,height', '-of', 'csv=p=0', str(path)], check=True,
                            stdin=subprocess.DEVNULL, capture_output=True, text=True)
    width, height = result.stdout.strip().split(',')[:2]
    return int(width), int(height)


def runs(hashes):
    """The runs of equal neighbours: (index of the first, length) of each."""
    found = []
    for index, value in enumerate(hashes):
        if found and value == hashes[found[-1][0]]:
            found[-1][1] += 1
        else:
            found.append([index, 1])
    return [tuple(run) for run in found]


def fold_counts(lengths, slow):
    """The frames of the clip each run of equal grabs makes, when the grabs were slow times as many as the frames the
    build drew: one for every slow grabs, rounded, and at least one, so that no frame the build drew is lost."""
    return [max(1, math.floor(length / slow + 0.5)) for length in lengths]


def fold(grab, path, starts, counts, fps):
    """Writes path, a lossless .mkv at fps: the grab's frame at each index of starts, counts times each."""
    width, height = video_size(grab)
    size = width * height * BYTES_PER_PIXEL
    # rawvideo calls a frame on the same millisecond as the one before an error, and writes it all the same.
    decoder = subprocess.Popen(['ffmpeg', '-v', 'fatal', '-i', str(grab), *EVERY_FRAME, '-f', 'rawvideo', '-pix_fmt',
                                'rgb24', '-'], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE)
    encoder = subprocess.Popen(['ffmpeg', '-v', 'error', '-y', '-f', 'rawvideo', '-pix_fmt', 'rgb24', '-s',
                                f'{width}x{height}', '-r', str(fps), '-i', '-', '-c:v', 'libx264rgb', '-qp', '0',
                                '-preset', 'ultrafast', str(path)], stdin=subprocess.PIPE)
    wanted = dict(zip(starts, counts))
    index = 0
    try:
        while len(frame := decoder.stdout.read(size)) == size:
            encoder.stdin.write(frame * wanted.get(index, 0))
            index += 1
    finally:
        decoder.stdout.close()
        encoder.stdin.close()
        failed = decoder.wait() or encoder.wait()
    if failed:
        raise KwinError(f'folding {grab} into {path} failed')


def frames_in_span(lengths, span):
    """The least and the most frames of the given lengths that end within a time "span" long that starts at the end of
    one of them (span and lengths in one unit): what the build drew while a recording showed a span."""
    ends = [0.0]
    for length in lengths:
        ends.append(ends[-1] + length)
    counts = []
    last = 0
    for first, start in enumerate(ends):
        if start + span > ends[-1]:
            break
        while last + 1 < len(ends) and ends[last + 1] <= start + span:
            last += 1
        counts.append(last - first)
    return (min(counts), max(counts)) if counts else None


def longest_still(hashes):
    """The length of the longest run of equal neighbours, in frames."""
    longest = run = 0
    previous = None
    for value in hashes:
        run = run + 1 if value == previous else 1
        longest = max(longest, run)
        previous = value
    return longest

