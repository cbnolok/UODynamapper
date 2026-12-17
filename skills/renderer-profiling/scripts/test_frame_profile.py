"""Guards for the figures of frame_profile.py that a wrong edit would change unseen; no application or desktop
required."""
import argparse
import importlib.util
import json
from pathlib import Path
import unittest
from unittest.mock import MagicMock, Mock, patch

spec = importlib.util.spec_from_file_location('frame_profile', Path(__file__).with_name('frame_profile.py'))
frame_profile = importlib.util.module_from_spec(spec)
spec.loader.exec_module(frame_profile)


def interval(end, count):
    """What perf stat writes at `end` seconds, with one count for all its events."""
    return ''.join(f'     {end},{count},,{event},1000,100.00,,\n' for event in frame_profile.PERF_COUNTERS)


class CounterTests(unittest.TestCase):
    def test_counts_a_frame_are_the_median_rate_without_the_interval_cut_by_the_start(self):
        # 100, 110 and 300 a second; the third interval is of two seconds.
        text = '# started on a day\n\n' + interval(4.0, '<not counted>') + interval(5.0, 10) + interval(6.0, 100)
        text += interval(8.0, 220) + interval(9.0, 300)
        self.assertEqual(frame_profile.counts_a_frame(text, 20.0), {'cpu_ms': 2.2, 'instructions': 2.2, 'cycles': 2.2})

    def test_a_sample_without_a_whole_interval_has_no_counts(self):
        self.assertEqual(frame_profile.counts_a_frame(interval(4.0, '<not counted>') + interval(5.0, 10), 20.0), {})


class ToggleTests(unittest.TestCase):
    def test_each_toggle_is_sampled_alone_and_set_back(self):
        # A launch over two scenes whose app is a dictionary of settings.
        shipped = {'enable_statics': True, 'covered_sun': 0.4}
        app = dict(shipped)
        launch = MagicMock(captures=[Mock(), Mock()])
        launch.args = argparse.Namespace(bench=False, sample=1.0, toggle=['enable_statics=false', 'covered_sun=0.0'])
        launch.settings_in_force = lambda: dict(app)
        launch.request = lambda command: app.update({command['key']: command['value']})
        launch.sample = lambda seconds: {'settings': dict(app), 'frame_ms': 1.0, 'dumps': 0, 'passes': {}}
        with patch.object(frame_profile.time, 'sleep'), patch.object(frame_profile.vh, 'live_state'), \
                patch.object(frame_profile.vh, 'log'):
            rows = frame_profile.ProfileLaunch.measure(launch)
        for row in rows:
            self.assertEqual(row['on']['settings'], shipped)
            self.assertEqual(row['enable_statics=false']['settings'], shipped | {'enable_statics': False})
            self.assertEqual(row['covered_sun=0.0']['settings'], shipped | {'covered_sun': 0.0})
        # The wait before each sample knows whether there are statics to wait for.
        waits = [call.kwargs['statics'] for call in launch.control.wait_for_scene.call_args_list]
        self.assertEqual(waits, [False, True] * len(launch.captures))


class PairedDifferenceTests(unittest.TestCase):
    @staticmethod
    def samples(*rounds):
        return [{'round': number, 'frame_ms': value} for number, value in rounds]

    def paired(self, base, samples):
        return [(before['frame_ms'], after['frame_ms']) for before, after in frame_profile.pairs(base, samples)]

    def test_samples_pair_by_round_and_by_their_place_without_one(self):
        base = self.samples((1, 10), (2, 20), (3, 30))
        self.assertEqual(self.paired(base, self.samples((3, 31), (1, 11))), [(30, 31), (10, 11)])
        self.assertEqual(self.paired(base, self.samples((4, 41))), [])
        self.assertEqual(self.paired(base, self.samples((None, 11), (None, 21))), [(10, 11), (20, 21)])
        # Rounds of `ab` added to launches of `run`.
        base, samples = self.samples((None, 1), (1, 10), (2, 20)), self.samples((None, 2), (2, 21))
        self.assertEqual(self.paired(base, samples), [(20, 21), (1, 2)])

    def test_difference_is_the_mean_over_the_pairs_with_its_standard_error(self):
        def difference(samples):
            return frame_profile.paired_difference(self.samples((1, 10), (2, 20)), samples, lambda s: s['frame_ms'])

        self.assertEqual(difference(self.samples((2, 22), (1, 11))), '+1.500 +- 0.500')
        self.assertIsNone(difference(self.samples((1, 11), (3, 22))))
        self.assertIsNone(difference(self.samples((1, 11), (2, None))))


class RoundTests(unittest.TestCase):
    def ab(self, rounds, rows=(), failing=()):
        """The launches of `ab` with three variants and two styles, in their order, without any launch."""
        self.launched = []

        def launch(args, style, number):
            self.launched.append(f'{args.label}-{style}-r{number}')
            return self.launched[-1] if self.launched[-1] in failing else None

        out = Mock(**{'exists.return_value': bool(rows), 'read_text.return_value': json.dumps(rows)})
        args = argparse.Namespace(out=out, variant=[(label, 'binary', 'tree') for label in 'abc'], rounds=rounds,
                                  style=['kr', 'classic'])
        with patch.object(frame_profile, 'prepare'), patch.object(frame_profile, 'launch', launch):
            frame_profile.ab(args)

    def test_every_variant_takes_every_place_in_turn(self):
        self.ab(rounds=3)
        self.assertEqual([name[0] for name in self.launched if 'kr' in name], list('abcbcacab'))

    def test_rounds_go_on_from_the_file_and_a_failed_launch_stops_none(self):
        with self.assertRaisesRegex(SystemExit, '^failed launches: c-kr-r3$'):
            self.ab(rounds=1, rows=[{'round': 2}, {}], failing=['c-kr-r3'])
        self.assertEqual(self.launched, ['c-kr-r3', 'a-kr-r3', 'b-kr-r3',
                                         'c-classic-r3', 'a-classic-r3', 'b-classic-r3'])


if __name__ == '__main__':
    unittest.main()
