#!/usr/bin/env python3
"""The locks and the housekeeping of a machine that several agents share.

  status                                 who holds the two locks, the heavy jobs running, the free memory and disk
  run [--timing OWNER] [--preview] -- COMMAND...
                                         run COMMAND holding the timing marker, the preview lock or both
  leftovers --under DIR [--kill]         the session daemons that GUI previews started under DIR left behind

The two locks, always taken in this order:

  BENCHMARK_RUNNING   the timing marker: a file that exists while somebody times frames, loads or packs, or loads the
                      CPU or GPU hard. Its first line says who, when and "pid N", the process that will delete it.
  preview.lock        a flock(2) lock: one GPU window at a time, held for one launch.

The renderer's harness and profiler take them by themselves, through this module: never wrap those in "run". A command
started by "run" is told what its parent holds (DYNAMAPPER_LOCKS_HELD), and one that asks for a lock it would wait on
for ever fails with an error instead.

"run" exits with COMMAND's status; a usage error or a refused lock is status 2.
"""
import argparse
import contextlib
import fcntl
import os
import re
import shutil
import signal
import subprocess
import sys
import time
from pathlib import Path

SCRATCH = Path(os.environ.get('UODYNAMAPPER_SCRATCH') or Path.home() / 'rust-target/uodynamapper-scratch').expanduser().absolute()
BENCHMARK_LOCK = SCRATCH / 'BENCHMARK_RUNNING'
PREVIEW_LOCK = SCRATCH / 'preview.lock'
BENCHMARK_POLL_SECONDS = 2
# How long the marker stays free after a release, so the next run of a chain does not retake it before the agents
# waiting for it see it free.
BENCHMARK_RELEASE_PAUSE_SECONDS = 10
MARKER_PID = re.compile(r'\bpid\s*[=:]?\s*(\d+)', re.IGNORECASE)
# The locks the parent holds, for a command "run" started: names of HELD_TIMING and HELD_PREVIEW.
HELD_ENV = 'DYNAMAPPER_LOCKS_HELD'
HELD_TIMING, HELD_PREVIEW = 'timing', 'preview'
USAGE_STATUS = 2
SIGNAL_STATUS = 128
STOP_SECONDS = 30

# The jobs that disturb a timing or wait for the same locks: by program name, or by the script an interpreter runs.
HEAVY_PROGRAMS = ('cargo', 'rustc', 'dynamapper', 'udd-cli', 'ffmpeg')
HEAVY_SCRIPTS = ('visual_harness.py', 'frame_profile.py', 'frame_benchmark.py', 'hp_measure.py', 'capture_views.py',
                 'preview.py', 'scripted_capture.py', 'state_stress.py', 'shared_machine.py', 'paired_timing.py')
ARGS_SHOWN = 150
# The programs a preview's session leaves behind, about nine a launch.
LEFTOVER_NAMES = ('dbus-', 'xdg-', 'at-spi', 'knighttimed', 'sleep')
# An orphan belongs to init or to the user's service manager, which adopts the processes below it.
ADOPTERS = ('systemd', 'init')
GIB = 1 << 30
# Below these the machine is close to a failed build or a killed job.
LOW_DISK_GIB = 10
LOW_MEMORY_GIB = 8


class LockError(RuntimeError):
    """A lock that can never be had: the caller already holds it, or holds the inner one."""


def log(message):
    print(message, file=sys.stderr, flush=True)


def held():
    return set(filter(None, os.environ.get(HELD_ENV, '').split(',')))


def refuse_nested(*locks):
    taken = held() & set(locks)
    if taken:
        raise LockError(f'this command runs under "shared_machine.py run", which already holds the '
                        f'{" and ".join(sorted(taken))} lock: it would wait for its own parent. Start it directly, it '
                        f'takes the locks by itself.')


def marker_pid(text):
    """The PID the marker's first line names, or None."""
    match = MARKER_PID.search(text.splitlines()[0] if text else '')
    return int(match.group(1)) if match else None


def pid_alive(pid):
    return Path(f'/proc/{pid}').exists()


def read_marker():
    """The marker's text, or None when there is none."""
    try:
        return BENCHMARK_LOCK.read_text()
    except FileNotFoundError:
        return None


def wait_benchmark_free(say=log):
    """Wait until nobody holds the marker. One whose PID is dead is removed; one that names no PID is waited for."""
    reported = None
    while (text := read_marker()) is not None:
        pid = marker_pid(text)
        if pid is not None and not pid_alive(pid):
            # Read again: another waiter may have removed it and taken the marker since.
            if read_marker() == text:
                BENCHMARK_LOCK.unlink(missing_ok=True)
                say(f'  BENCHMARK_RUNNING of a dead PID removed: {text.strip()}')
            continue
        if text != reported:
            say(f'  waiting for BENCHMARK_RUNNING: {text.strip()}')
            reported = text
        time.sleep(BENCHMARK_POLL_SECONDS)


@contextlib.contextmanager
def benchmark_hold(owner, say=log):
    """Hold the timing marker as "owner" (who and what for)."""
    # The marker is the outer lock: a holder of the preview lock must not wait for it.
    refuse_nested(HELD_TIMING, HELD_PREVIEW)
    BENCHMARK_LOCK.parent.mkdir(parents=True, exist_ok=True)
    while True:
        wait_benchmark_free(say)
        # Stamped when created, not when the wait began: created exclusively, never over another's.
        mine = f'{" ".join(owner.split())} {time.strftime("%Y-%m-%d %H:%M:%S")} pid {os.getpid()}\n'
        try:
            with open(BENCHMARK_LOCK, 'x') as lock:
                lock.write(mine)
            break
        except FileExistsError:
            continue
    try:
        yield
    finally:
        if read_marker() == mine:
            BENCHMARK_LOCK.unlink(missing_ok=True)
        time.sleep(BENCHMARK_RELEASE_PAUSE_SECONDS)


class PreviewLock:
    """The preview lock (the same flock(2) lock as "flock preview.lock"), held around one launch only."""

    def __init__(self, say=log):
        self.say = say

    def __enter__(self):
        refuse_nested(HELD_PREVIEW)
        PREVIEW_LOCK.parent.mkdir(parents=True, exist_ok=True)
        self.stream = open(PREVIEW_LOCK, 'a')
        began = time.monotonic()
        try:
            fcntl.flock(self.stream, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            self.say('  waiting for the preview lock (another agent is capturing)')
            fcntl.flock(self.stream, fcntl.LOCK_EX)
        self.waited = round(time.monotonic() - began, 2)
        return self

    def __exit__(self, *_):
        fcntl.flock(self.stream, fcntl.LOCK_UN)
        self.stream.close()


# ----------------------------------------------------------------------------------------------------------------
# Processes
# ----------------------------------------------------------------------------------------------------------------

def processes():
    """(pid, parent pid, name, arguments, working folder) of every process that can be read."""
    found = []
    for entry in Path('/proc').iterdir():
        if not entry.name.isdigit():
            continue
        try:
            stat = (entry / 'stat').read_text()
            args = (entry / 'cmdline').read_bytes().decode(errors='replace').split('\0')[:-1]
            cwd = os.readlink(entry / 'cwd')
        except OSError:
            continue
        # The name is in parentheses and may hold spaces and parentheses itself.
        name, rest = stat[stat.index('(') + 1:stat.rindex(')')], stat[stat.rindex(')') + 2:].split()
        found.append((int(entry.name), int(rest[1]), name, args, cwd))
    return found


def heavy(name, args):
    if any(name == program or name.startswith(f'{program}-') for program in HEAVY_PROGRAMS):
        return True
    return any(Path(arg).name in HEAVY_SCRIPTS for arg in args)


def leftovers(table, folder):
    """The orphaned session daemons of "table" whose working folder is "folder" or lies under it."""
    names = {pid: name for pid, _, name, _, _ in table}
    root = str(folder)
    return [row for row in table
            if (row[4] == root or row[4].startswith(root + '/')) and row[2].startswith(LEFTOVER_NAMES)
            and (row[1] == 1 or names.get(row[1]) in ADOPTERS)]


def preview_holder():
    """The PID that holds the preview lock, or None (/proc/locks names the file by device and inode)."""
    try:
        inode = PREVIEW_LOCK.stat().st_ino
        lines = Path('/proc/locks').read_text().splitlines()
    except OSError:
        return None
    for line in lines:
        fields = line.split()
        if '->' not in fields and fields[1] == 'FLOCK' and fields[5].rpartition(':')[2] == str(inode):
            return int(fields[4])
    return None


# ----------------------------------------------------------------------------------------------------------------
# Commands
# ----------------------------------------------------------------------------------------------------------------

def shown(args):
    text = ' '.join(args)
    return text if len(text) <= ARGS_SHOWN else text[:ARGS_SHOWN] + '...'


def status():
    text = read_marker()
    if text is None:
        print('timing marker: free')
    else:
        pid = marker_pid(text)
        state = 'names no PID: ask before removing it' if pid is None else 'in use' if pid_alive(pid) else \
            f'STALE, pid {pid} is dead: the next timed run removes it'
        print(f'timing marker: {state}: {text.strip()}')
    table = processes()
    arguments = {pid: args for pid, _, _, args, _ in table}
    holder = preview_holder()
    print('preview lock: free' if holder is None else
          f'preview lock: held by pid {holder}: {shown(arguments.get(holder, ["(gone)"]))}')
    jobs = [row for row in table if heavy(row[2], row[3]) and row[0] != os.getpid()]
    print(f'heavy jobs: {len(jobs)}')
    for pid, _, _, args, _ in jobs:
        print(f'  {pid}: {shown(args)}')
    memory = next(int(line.split()[1]) * 1024 for line in Path('/proc/meminfo').read_text().splitlines()
                  if line.startswith('MemAvailable:')) / GIB
    disk_path = next(path for path in (SCRATCH, *SCRATCH.parents) if path.is_dir())
    disk = shutil.disk_usage(disk_path).free / GIB
    print(f'memory available: {memory:.1f} GiB' + ('  LOW' if memory < LOW_MEMORY_GIB else ''))
    print(f'disk free for the scratch folder: {disk:.1f} GiB' + ('  LOW' if disk < LOW_DISK_GIB else ''))
    print(f'load: {" ".join(f"{value:.1f}" for value in os.getloadavg())} on {os.cpu_count()} CPUs')
    return 0


def run(args):
    """COMMAND under the locks. A signal that ends this process ends COMMAND first, so no lock outlives its run."""
    locks = [name for name, wanted in ((HELD_TIMING, args.timing), (HELD_PREVIEW, args.preview)) if wanted]
    env = os.environ | {HELD_ENV: ','.join(sorted(held() | set(locks)))}

    def interrupted(number, _):
        raise SystemExit(SIGNAL_STATUS + number)

    for number in (signal.SIGTERM, signal.SIGHUP, signal.SIGINT):
        signal.signal(number, interrupted)
    timing = benchmark_hold(args.timing) if args.timing else contextlib.nullcontext()
    with timing, PreviewLock() if args.preview else contextlib.nullcontext():
        child = subprocess.Popen(args.command, env=env)
        try:
            code = child.wait()
        finally:
            if child.poll() is None:
                child.terminate()
                try:
                    child.wait(STOP_SECONDS)
                except subprocess.TimeoutExpired:
                    child.kill()
                    child.wait()
    return code if code >= 0 else SIGNAL_STATUS - code


def clean(args):
    folder = args.under.resolve()
    scratch = SCRATCH.resolve()
    if folder == scratch or scratch not in folder.parents:
        raise LockError(f'--under must name your own folder inside {SCRATCH}, not {folder}')
    found = leftovers(processes(), folder)
    for pid, _, _, arguments, cwd in found:
        if args.kill:
            with contextlib.suppress(ProcessLookupError):
                os.kill(pid, signal.SIGTERM)
        print(f'{"stopped" if args.kill else "left over"} {pid}: {shown(arguments)}  ({cwd})')
    print(f'{len(found)} left over' + (', stopped' if args.kill and found else ''))
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    actions = parser.add_subparsers(dest='action', required=True)
    actions.add_parser('status', help='who holds the locks, the heavy jobs, the free memory and disk')
    runner = actions.add_parser('run', help='run a command holding the locks')
    runner.add_argument('--timing', metavar='OWNER', help='hold the timing marker: who you are and what you time')
    runner.add_argument('--preview', action='store_true', help='hold the preview lock: the command opens a GPU window')
    runner.add_argument('command', nargs=argparse.REMAINDER, metavar='-- COMMAND')
    cleaner = actions.add_parser('leftovers', help='the session daemons previews left behind')
    cleaner.add_argument('--under', type=Path, required=True, help='your own scratch folder')
    cleaner.add_argument('--kill', action='store_true', help='stop them')
    args = parser.parse_args()
    if args.action == 'status':
        return status()
    if args.action == 'leftovers':
        return clean(args)
    if args.command[:1] == ['--']:
        args.command = args.command[1:]
    if not args.command or not (args.timing or args.preview):
        runner.error('needs --timing OWNER, --preview or both, and a COMMAND after --')
    return run(args)


if __name__ == '__main__':
    try:
        sys.exit(main())
    except (LockError, OSError) as error:
        log(f'shared_machine.py: {error}')
        sys.exit(USAGE_STATUS)
