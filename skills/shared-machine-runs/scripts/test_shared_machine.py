#!/usr/bin/env python3
"""Offline tests of shared_machine.py: the locks on files of a temporary folder, the process table on made-up rows."""
import argparse
import contextlib
import io
import os
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shared_machine as sm  # noqa: E402


def dead_pid():
    child = subprocess.Popen(['true'])
    child.wait()
    return child.pid


class Locks(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.said = []
        for name, value in (('SCRATCH', self.folder), ('BENCHMARK_LOCK', self.folder / 'BENCHMARK_RUNNING'),
                            ('PREVIEW_LOCK', self.folder / 'preview.lock'), ('BENCHMARK_POLL_SECONDS', 0.01),
                            ('BENCHMARK_RELEASE_PAUSE_SECONDS', 0)):
            patcher = patch.object(sm, name, value)
            patcher.start()
            self.addCleanup(patcher.stop)
        environment = patch.dict(os.environ)
        environment.start()
        self.addCleanup(environment.stop)
        os.environ.pop(sm.HELD_ENV, None)

    def test_the_marker_names_its_owner_and_goes(self):
        with sm.benchmark_hold('me\nand my task', self.said.append):
            text = sm.BENCHMARK_LOCK.read_text()
            self.assertEqual(len(text.splitlines()), 1)
            self.assertTrue(text.startswith('me and my task '))
            self.assertEqual(sm.marker_pid(text), os.getpid())
        self.assertFalse(sm.BENCHMARK_LOCK.exists())

    def test_the_marker_goes_when_the_run_fails(self):
        with self.assertRaises(ValueError), sm.benchmark_hold('me', self.said.append):
            raise ValueError
        self.assertFalse(sm.BENCHMARK_LOCK.exists())

    def test_a_dead_marker_is_removed(self):
        sm.BENCHMARK_LOCK.write_text(f'another agent pid {dead_pid()}\n')
        with sm.benchmark_hold('me', self.said.append):
            self.assertIn('me', sm.BENCHMARK_LOCK.read_text())
        self.assertIn('dead PID removed', self.said[0])

    def wait_for_another(self, text):
        sm.BENCHMARK_LOCK.write_text(text)
        taken = threading.Event()

        def hold():
            with sm.benchmark_hold('me', self.said.append):
                taken.set()

        thread = threading.Thread(target=hold)
        thread.start()
        self.assertFalse(taken.wait(0.1))
        self.assertEqual(sm.BENCHMARK_LOCK.read_text(), text)
        sm.BENCHMARK_LOCK.unlink()
        self.assertTrue(taken.wait(5))
        thread.join()

    def test_a_live_marker_is_waited_for(self):
        self.wait_for_another(f'another agent pid {os.getpid()}\n')

    def test_a_marker_without_a_pid_is_waited_for(self):
        self.wait_for_another('another agent\n')

    def test_the_marker_of_another_is_left(self):
        with sm.benchmark_hold('me', self.said.append):
            sm.BENCHMARK_LOCK.write_text('another agent pid 1\n')
        self.assertEqual(sm.BENCHMARK_LOCK.read_text(), 'another agent pid 1\n')

    def test_the_preview_lock_names_its_holder(self):
        self.assertIsNone(sm.preview_holder())
        with sm.PreviewLock(self.said.append):
            self.assertEqual(sm.preview_holder(), os.getpid())
        self.assertIsNone(sm.preview_holder())

    def test_a_lock_the_parent_holds_is_refused(self):
        for name, lock in ((sm.HELD_PREVIEW, sm.PreviewLock), (sm.HELD_TIMING, lambda: sm.benchmark_hold('me')),
                           (sm.HELD_PREVIEW, lambda: sm.benchmark_hold('me'))):
            os.environ[sm.HELD_ENV] = name
            with self.assertRaises(sm.LockError), lock():
                pass
        # The marker is the outer lock: the preview lock is taken inside it.
        os.environ[sm.HELD_ENV] = sm.HELD_TIMING
        with sm.PreviewLock(self.said.append):
            pass

    def run_command(self, *command, timing=None, preview=False):
        return sm.run(argparse.Namespace(timing=timing, preview=preview, command=list(command)))

    def test_run_holds_the_locks_and_passes_the_status(self):
        check = (f'grep -q "me .* pid {os.getpid()}" {sm.BENCHMARK_LOCK} && test "$' + sm.HELD_ENV
                 + '" = preview,timing && exit 7')
        self.assertEqual(self.run_command('sh', '-c', check, timing='me', preview=True), 7)
        self.assertFalse(sm.BENCHMARK_LOCK.exists())

    def test_run_reports_a_killed_command(self):
        self.assertEqual(self.run_command('sh', '-c', 'kill -9 $$', preview=True), sm.SIGNAL_STATUS + 9)

    def test_a_signal_ends_the_command_and_the_hold(self):
        ready = self.folder / 'ready'
        child_pid = self.folder / 'child'
        script = (f'import sys; sys.path.insert(0, {str(Path(sm.__file__).parent)!r})\n'
                  'import shared_machine as sm\nfrom pathlib import Path\n'
                  f'folder = Path({str(self.folder)!r})\n'
                  'sm.BENCHMARK_LOCK, sm.BENCHMARK_RELEASE_PAUSE_SECONDS = folder / "BENCHMARK_RUNNING", 0\n'
                  f'sys.argv = ["x", "run", "--timing", "me", "--", "sh", "-c", "echo $$ > {child_pid}; '
                  f'touch {ready}; exec sleep 60"]\nsys.exit(sm.main())')
        process = subprocess.Popen([sys.executable, '-I', '-B', '-c', script])
        deadline = time.monotonic() + 10
        while not ready.exists() and time.monotonic() < deadline:
            time.sleep(0.01)
        process.terminate()
        self.assertEqual(process.wait(10), sm.SIGNAL_STATUS + 15)
        self.assertFalse(sm.BENCHMARK_LOCK.exists())
        self.assertFalse(sm.pid_alive(int(child_pid.read_text())))

    def test_leftovers_takes_only_a_folder_inside_the_scratch(self):
        for folder in (self.folder, self.folder.parent):
            with self.assertRaises(sm.LockError):
                sm.clean(argparse.Namespace(under=folder, kill=False))
        with contextlib.redirect_stdout(io.StringIO()) as out:
            sm.clean(argparse.Namespace(under=self.folder / 'mine', kill=False))
        self.assertEqual(out.getvalue(), '0 left over\n')


class Processes(unittest.TestCase):
    def test_leftovers_are_orphans_of_the_folder(self):
        table = [(1, 0, 'systemd', [], '/'), (900, 1, 'systemd', [], '/'), (950, 1, 'zsh', [], '/'),
                 (10, 1, 'dbus-daemon', [], '/s/mine/work'), (11, 900, 'xdg-desktop-por', [], '/s/mine'),
                 (12, 950, 'dbus-daemon', [], '/s/mine'), (13, 1, 'dbus-daemon', [], '/s/mine-too'),
                 (14, 1, 'dynamapper', [], '/s/mine')]
        self.assertEqual([row[0] for row in sm.leftovers(table, Path('/s/mine'))], [10, 11])

    def test_heavy_jobs(self):
        self.assertTrue(sm.heavy('cargo', ['cargo', 'build']))
        self.assertTrue(sm.heavy('dynamapper-old', []))
        self.assertTrue(sm.heavy('python3', ['python3', '-B', 'skills/x/scripts/visual_harness.py', 'record']))
        self.assertFalse(sm.heavy('zsh', ['zsh', '-c', 'grep cargo']))

    def test_the_own_process_is_in_the_table(self):
        rows = {row[0]: row for row in sm.processes()}
        self.assertEqual(rows[os.getpid()][1], os.getppid())
        self.assertEqual(rows[os.getpid()][4], os.getcwd())


if __name__ == '__main__':
    unittest.main()
