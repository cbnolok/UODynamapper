"""Guards for paired_timing.py: its turns, its rounds, its figures, and that both apps close whatever happens; no
application or desktop required."""
import argparse
import contextlib
import importlib.util
import io
import json
from pathlib import Path
import signal
import tempfile
import unittest
from unittest.mock import MagicMock, patch

spec = importlib.util.spec_from_file_location('paired_timing', Path(__file__).with_name('paired_timing.py'))
paired = importlib.util.module_from_spec(spec)
spec.loader.exec_module(paired)

REF = paired.REFERENCE_MHZ


def row(number, view, before, after, mhz=REF):
    """A row of the builds a and b, a turn each: `before` and `after` are the opaque pass's ms, the fog takes 1 ms."""
    turns = [{'label': label, 'mhz': mhz, 'passes': {'opaque': ms, 'fog': 1.0}}
             for label, ms in (('a', before), ('b', after))]
    return {'pair': ['a', 'b'], 'style': 'kr', 'art': 'cc', 'land': 'kr', 'time': 'afternoon', 'camera': 'orthographic',
            'window': '1900x1000', 'view': view, 'place': [1, 2, 3, 0], 'round': number,
            'statics': {'a': 100, 'b': 100}, 'turns': turns}


class TurnTests(unittest.TestCase):
    def test_both_builds_take_every_place_of_a_cycle_alike(self):
        self.assertEqual([''.join(paired.turn_order('ab', cycle)) for cycle in range(3)], ['abba', 'baab', 'abba'])

    def test_pass_means_sum_the_views_and_count_a_missing_pass_as_nothing(self):
        dumps = [{'opaque': {'gpu': [1.0, 0.5]}, 'fog': {'gpu': [0.4]}}, {'opaque': {'gpu': [2.5]}}]
        self.assertEqual(paired.pass_means(dumps), {'opaque': 2.0, 'fog': 0.2})


class RoundTests(unittest.TestCase):
    def test_a_round_times_only_the_views_the_file_lacks(self):
        views = [(row(0, name, 1, 1), name) for name in ('near', 'far')]
        rows = [row(1, 'near', 1, 1), row(2, 'far', 1, 1), row(1, 'far', 1, 1) | {'style': 'classic'}]
        self.assertEqual(paired.missing(rows, views, 1), [(1, views[1])])
        self.assertEqual(paired.missing(rows, views, 2), [(0, views[0])])
        self.assertEqual(paired.missing(rows, views, 3), list(enumerate(views)))


class RunTests(unittest.TestCase):
    def test_a_failed_view_is_tried_once_a_round_and_named_at_the_end(self):
        views, tried = [(row(0, name, 1, 1), name) for name in ('near', 'far')], []
        with tempfile.TemporaryDirectory() as folder, patch.object(paired, 'views_of', return_value=views), \
                patch.object(paired.signal, 'signal'):
            out = Path(folder) / 'out.json'

            def time_views(args, todo, number):
                """Times one view a launch; the far one fails in round 1."""
                view = todo[0][1][0]
                tried.append((number, view['view']))
                if tried[-1] == (1, 'far'):
                    return [view]
                out.write_text(json.dumps(paired.read_rows(out) + [view | {'round': number}]))
                return []

            with patch.object(paired, 'time_views', time_views), \
                    self.assertRaisesRegex(SystemExit, '^incomplete rounds: 1;'):
                paired.run(argparse.Namespace(out=out, variant=[], rounds=2))
        self.assertEqual(tried, [(1, 'near'), (1, 'far'), (2, 'near'), (2, 'far')])

    def test_two_views_of_one_name_are_refused(self):
        variants = [part for label in 'ab' for part in ('--variant', label, 'binary', 'tree')]
        views = ['--view', 'city:1,2,3:1,5', '--view', 'city:4,5,6:5']
        with patch.object(paired.sys, 'argv', ['paired_timing.py', 'run', 'out.json', *variants, *views]), \
                patch.object(paired, 'run') as run, contextlib.redirect_stderr(io.StringIO()) as said, \
                self.assertRaises(SystemExit):
            paired.main()
        self.assertIn('same name and zoom', said.getvalue())
        run.assert_not_called()


class CloseTests(unittest.TestCase):
    """time_views with two apps that only record what happens to them."""

    def times(self, age=0, **failing):
        """The views that time_views says failed, of two, with apps started `age` seconds ago; `failing` names the
        method of the second app that raises, and what."""
        self.events, apps = [], []

        def launch(ctx, name, captures, env, args):
            app = MagicMock(pid=len(apps) + 1, started=paired.time.monotonic() - age)
            self.events.append(f'make {app.pid}')
            app.open.side_effect = lambda: self.events.append(f'open {app.pid}')
            app.close.side_effect = lambda: self.events.append(f'close {app.pid}')
            app.verify.return_value = []
            app.turn.return_value = {'mhz': REF, 'passes': {'opaque': 1.0}}
            if apps:
                app.configure_mock(**{f'{name}.side_effect': error for name, error in failing.items()})
            apps.append(app)
            return app

        @contextlib.contextmanager
        def hold(*_):
            self.events.append('hold')
            try:
                yield
            finally:
                self.events.append('release')

        self.signals = []
        with tempfile.TemporaryDirectory() as folder, patch.object(paired, 'TurnLaunch', launch), \
                patch.object(paired.vh, 'Context'), patch.object(paired.vh, 'log'), \
                patch.object(paired.time, 'sleep'), \
                patch.object(paired.hp, 'benchmark_hold', hold), patch.object(paired.sm, 'PreviewLock', hold), \
                patch.object(paired, 'require_ac'), patch.object(paired.Path, 'read_text', return_value='0'), \
                patch.object(paired.gp, 'append_rows') as append, \
                patch.object(paired.os, 'kill', lambda pid, number: self.signals.append((pid, number))):
            variants = [argparse.Namespace(label=label, app_binary='', tree='', packages='') for label in 'ab']
            args = argparse.Namespace(variants=variants, cycles=1, out=Path(folder) / 'out.json')
            views = [(index, (row(1, name, 1, 1), name)) for index, name in enumerate(('near', 'far'))]
            try:
                return [view['view'] for view in paired.time_views(args, views, 1)]
            finally:
                self.appended = len(append.call_args_list)

    def test_one_app_runs_in_each_turn_and_each_view_is_kept(self):
        self.assertEqual(self.times(), [])
        # A launch rewrites its folder when it is made: only under both locks, or it spoils another run's.
        self.assertEqual(self.events, ['hold', 'hold', 'make 1', 'open 1', 'make 2', 'open 2', 'close 2', 'close 1',
                                       'release', 'release'])
        self.assertEqual(self.appended, 2)
        both = [(1, signal.SIGCONT), (2, signal.SIGCONT)]
        first, second = [(1, signal.SIGCONT), (2, signal.SIGSTOP)], [(1, signal.SIGSTOP), (2, signal.SIGCONT)]
        # Round 1's first view starts with b, its second with a.
        self.assertEqual(self.signals, both + second + first + first + second + both + first + second + second + first)

    def test_views_that_do_not_fit_in_a_launch_wait_for_the_next_but_the_first_is_always_timed(self):
        self.times(age=paired.vh.PREVIEW_SECONDS)
        self.assertEqual(self.appended, 1)

    def test_a_view_that_fails_does_not_keep_the_next_from_being_timed(self):
        turn = {'mhz': REF, 'passes': {'opaque': 1.0}}
        self.assertEqual(self.times(turn=[RuntimeError, turn, turn]), ['near'])
        self.assertEqual(self.appended, 1)

    def test_both_apps_close_before_the_locks_go_whatever_fails(self):
        for failing in ({'open': RuntimeError}, {'turn': SystemExit}, {'wait_ready': KeyboardInterrupt},
                        {'close': RuntimeError}):
            with self.subTest(failing), self.assertRaises(tuple(failing.values())):
                self.times(**failing)
            self.assertEqual(self.events[-3:], ['close 1', 'release', 'release'])
            self.assertTrue('close' in failing or 'close 2' in self.events)


class ReportTests(unittest.TestCase):
    def test_interval_is_students(self):
        mean, half = paired.interval([1.0, 2.0, 3.0])
        self.assertEqual((mean, round(half, 3)), (2.0, 2.484))
        self.assertEqual(paired.interval([1.5]), (1.5, None))

    def test_a_turn_is_scaled_to_the_clock_unless_told_not_to(self):
        turn = {'mhz': REF / 2, 'passes': {'opaque': 3.0, 'fog': 1.0}}
        self.assertEqual(paired.gpu_ms(turn), 2.0)
        self.assertEqual(paired.gpu_ms(turn, ('fog',)), 0.5)
        self.assertEqual(paired.gpu_ms(turn, None, None), 4.0)

    def printed(self, rows, **options):
        with tempfile.TemporaryDirectory() as folder, contextlib.redirect_stdout(io.StringIO()) as out:
            path = Path(folder) / 'out.json'
            path.write_text(json.dumps(rows))
            paired.report(argparse.Namespace(**{'out': path, 'mhz': REF, 'passes': 1} | options))
        return out.getvalue()

    def test_report_pairs_within_a_round_and_leaves_an_incomplete_one_out_of_all_views(self):
        rows = [row(1, 'near', 2.0, 2.1), row(1, 'far', 4.0, 4.3), row(2, 'near', 3.0, 3.1), row(2, 'far', 5.0, 5.3),
                row(3, 'near', 2.0, 2.1)]
        near, far, whole = self.printed(rows).splitlines()[-3:]
        self.assertEqual(near.split(), ['near', '3', '3.333', '+0.100', '+-0.000', '*', '+0.100', '+-0.000', '*',
                                        '+0.000', '+-0.000', '+0.100', '+-0.000', '*'])
        self.assertEqual(far.split()[:5], ['far', '2', '5.500', '+0.300', '+-0.000'])
        self.assertEqual(whole.split()[:6], ['all', 'views', '2', '4.500', '+0.200', '+-0.000'])

    def test_report_warns_of_a_binary_that_draws_other_statics(self):
        odd = row(1, 'near', 1.0, 1.0) | {'statics': {'a': 100, 'b': 0}}
        self.assertIn('WARNING: near', self.printed([odd]))
        self.assertNotIn('WARNING', self.printed([row(1, 'near', 1.0, 1.0)]))


if __name__ == '__main__':
    unittest.main()
