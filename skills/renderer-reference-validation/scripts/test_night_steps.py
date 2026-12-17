"""Guards for night_steps.py: its launches, the resizing of the window, the figures of a cold start; no application or
desktop required."""
import argparse
import contextlib
import importlib.util
import io
from pathlib import Path
import re
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

spec = importlib.util.spec_from_file_location('night_steps', Path(__file__).with_name('night_steps.py'))
night_steps = importlib.util.module_from_spec(spec)
spec.loader.exec_module(night_steps)
vh = night_steps.vh


def recorded(*arguments):
    """What a command hands to the harness, which records nothing here: its arguments, the captures, the launch type."""
    with patch.object(vh, 'record', return_value={'errors': []}) as record, patch.object(vh, 'LOWPRIO'), \
            patch.object(vh, 'supports_switching', return_value=True), patch.object(night_steps, 'print_cold'):
        night_steps.main([*arguments, '--binary', __file__])
    harness, _, captures, _, launch_type = record.call_args.args
    return harness, captures, launch_type


class Clock:
    """The time as night_steps.py uses it; it passes only while somebody sleeps."""
    now = 0.0

    def monotonic(self):
        return self.now

    def sleep(self, seconds):
        self.now += seconds


class LaunchTests(unittest.TestCase):
    def setUp(self):
        self.clock = Clock()
        self.enterContext(patch.object(night_steps, 'time', self.clock))
        self.folder = Path(self.enterContext(tempfile.TemporaryDirectory()))

    def launch(self, launch_type, captures, answer):
        """A launch that starts no app and gets its answers from `answer`."""
        ctx = argparse.Namespace(window=night_steps.LARGE, work=self.folder, sockets=self.folder, label='a',
                                 files=vh.SettingsFiles(vh.REPO / 'dynamapper/assets'), packages=None,
                                 control=Mock(request=lambda socket, command, timeout: answer(command)))
        with patch.object(vh, 'write_run_settings') as self.settings:
            return launch_type(ctx, 'l001', captures, True)

    def test_each_style_goes_through_all_steps_in_one_launch(self):
        harness, captures, launch_type = recorded('record', 'a', '--style', 'kr', '--style', 'classic')
        launches = launch_type.plan(captures, True)
        self.assertEqual([launch[0].style for launch in launches], ['kr', 'classic'])
        for launch in launches:
            self.assertEqual([step.fixture.name for step in launch], [name for name, *_ in night_steps.STEPS])
        self.assertEqual(harness.window, captures[0].window)
        self.assertEqual(harness.chunk_seconds, vh.LAUNCH_BUDGET_SECONDS)
        # The steps that a launch did not come to are no work for another one.
        with patch.object(vh.Launch, 'run', return_value=({'01-start-uod': {}}, captures[1:])):
            self.assertEqual(self.launch(launch_type, launches[0], None).run(), ({'01-start-uod': {}}, []))

    def test_window_is_resized_by_the_steps_that_change_it_alone(self):
        _, steps, launch_type = recorded('record', 'a', '--style', 'enhanced')
        app, resized = argparse.Namespace(size=night_steps.LARGE), []

        @contextlib.contextmanager
        def kwin(path):
            script = path.read_text()
            self.assertIn('Number(w.pid) === 4242', script)
            self.assertIn(f'client.width / {app.size[0]};', script)
            asked = tuple(int(side) for side in re.findall(r'\+ (\d+) \* unit', script))
            resized.append(asked)
            app.size = missed.get(asked, asked)
            yield

        launch = self.launch(launch_type, steps, lambda command: {
            'changed': False, 'window': {'logical_size': [side + 0.2 for side in app.size]}})
        launch.preview_value = {'pid': 4242}.get
        state, missed = vh.live_state(launch.ctx.files, steps[0]), {}
        with patch.object(night_steps, 'kwin_script', kwin):
            for before, step in zip([steps[0], *steps], steps):
                self.assertEqual(launch.switch(step, state), step.window != before.window)
                self.assertEqual((app.size, launch.window), (step.window, step.window))
            self.assertEqual(resized, [night_steps.SMALL, night_steps.MIDDLE, night_steps.LARGE, night_steps.SMALL])
            missed = {night_steps.LARGE: (1899, 1000)}
            with self.assertRaisesRegex(vh.HarnessError, r'the window is \(1899, 1000\), KWin did not make it'):
                launch.switch(steps[0], state)
            # The next step is not taken in that window, though its own size is the one from before.
            launch.switch(steps[-1], state)
            self.assertEqual(app.size, steps[-1].window)

    def test_cold_start_begins_in_another_state_with_an_empty_driver_cache(self):
        _, captures, launch_type = recorded('cold', 'a', '--style', 'kr')
        self.assertEqual([[start.fixture.name for start in launch] for launch in launch_type.plan(captures, True)],
                         [['cold-cover'], ['cold-night']])
        launch = self.launch(launch_type, captures[1:], None)
        started = self.settings.call_args.args[2]
        self.assertEqual((started.time, captures[1].time), ('afternoon', 'night'))
        self.assertEqual(launch.captures, captures[1:])
        self.assertEqual(launch.record['captures'], ['cold-night/kr.night.ec-kr'])
        self.assertEqual(list(Path(launch.env['MESA_SHADER_CACHE_DIR']).iterdir()), [])

    def cold_figures(self, compiled_at, logged='ready after 1 s: the world draws.'):
        """The figures of a start whose world draws after 3 s, as `logged` says, whose change freezes one frame for
        2.5 s and whose last pipeline is ready at `compiled_at` on the clock."""
        _, captures, launch_type = recorded('cold', 'a', '--style', 'kr')

        def answer(command):
            self.assertGreaterEqual(self.clock.now, 3)
            self.clock.sleep(2.5 if command['command'] == 'preset' else 0.02)
            return {'changed': True, 'longest_frame_ms': 2600.4 if self.clock.now < 6 else None,
                    'control': {'waiting_pipelines': 4 if self.clock.now < compiled_at else 0}}

        def start(launch):
            launch.started = self.clock.now

        launch = self.launch(launch_type, captures[1:], answer)
        launch.app_log_text = lambda: logged if self.clock.now >= 3 else 'starting'
        with patch.object(vh.Launch, 'start', start):
            launch.start()
        return launch.record['cold']

    def test_cold_start_is_watched_until_its_last_pipeline(self):
        figures = self.cold_figures(compiled_at=40)
        self.assertAlmostEqual(figures.pop('compiled_s'), 40 - 3, delta=0.15)
        self.assertEqual(figures, {'world_s': 3.0, 'answer_ms': 2500, 'frame_ms': 2600, 'drawn_anyway': False})
        self.assertLess(self.clock.now, 41)

    def test_cold_start_tells_a_world_that_was_drawn_at_the_limit(self):
        self.assertTrue(self.cold_figures(0, 'not ready after 10 s: the world draws anyway.')['drawn_anyway'])

    def test_cold_start_without_pipelines_or_without_end_is_watched_for_a_fixed_time(self):
        for compiled_at, compiled, watched in ((0, 0, night_steps.WATCH_SECONDS),
                                               (1e6, night_steps.WATCH_LIMIT_SECONDS, night_steps.WATCH_LIMIT_SECONDS)):
            self.clock.now = 0.0
            self.assertAlmostEqual(self.cold_figures(compiled_at)['compiled_s'], compiled, delta=0.15)
            self.assertAlmostEqual(self.clock.now, 3 + watched, delta=0.15)

    def test_cold_start_whose_world_never_draws_fails(self):
        _, captures, launch_type = recorded('cold', 'a', '--style', 'kr')
        launch = self.launch(launch_type, captures[:1], None)
        with self.assertRaisesRegex(vh.HarnessError, 'never logged "the world draws"'):
            launch.wait_for_world()


class KWinScriptTests(unittest.TestCase):
    def setUp(self):
        self.dbus = Mock(DBusException=type('DBusException', (Exception,), {}))
        self.kwin = self.dbus.Interface.return_value
        self.kwin.loadScript.return_value = 7
        self.enterContext(patch.dict(sys.modules, {'dbus': self.dbus}))

    def test_refusals_are_errors_of_the_harness(self):
        self.kwin.loadScript.return_value = -1
        with self.assertRaisesRegex(vh.HarnessError, 'KWin rejected resize.js'), night_steps.kwin_script('resize.js'):
            self.fail('the block ran without its script')
        self.kwin.run.assert_not_called()
        self.dbus.SessionBus.side_effect = self.dbus.DBusException('no bus')
        with self.assertRaisesRegex(vh.HarnessError, 'KWin: no bus'), night_steps.kwin_script('resize.js'):
            self.fail('the block ran without its script')


class CommandTests(unittest.TestCase):
    def test_binary_without_the_switch_commands_is_refused(self):
        with patch.object(vh, 'record') as record, self.assertRaisesRegex(vh.HarnessError, 'the switch commands'):
            night_steps.main(['record', 'a', '--binary', __file__])
        record.assert_not_called()

    def test_compare_prints_each_cold_start_of_both_labels_then_the_pictures(self):
        starts = ['cold-night/kr.night.ec-kr', 'cold-cover/kr.night.ec-kr']
        manifests = {label: {'launches': [{'captures': ['01-start-uod/kr.night.ec-kr']}] + [
            {'captures': [key], 'cold': {'world_s': 1.7, 'answer_ms': answer, 'frame_ms': 129, 'compiled_s': 10.2,
                                         'drawn_anyway': label == 'b'}}
            for key in starts]} for label, answer in (('a', 20), ('b', 2740))}
        with patch.object(vh, 'load_manifest', lambda root, label: manifests[label]), \
                patch.object(vh, 'main', return_value=0) as harness, \
                contextlib.redirect_stdout(io.StringIO()) as out:
            self.assertEqual(night_steps.main(['compare', 'a', 'b']), 0)
        self.assertEqual([line.split() for line in out.getvalue().splitlines()], [
            ['world_s', 'answer_ms', 'frame_ms', 'compiled_s', 'cold', 'start'],
            ['1.7', '20', '129', '10.2', starts[1], 'in', 'a'],
            ['1.7', '2740', '129', '10.2', starts[1], 'in', 'b', 'drawn', 'anyway'],
            ['1.7', '20', '129', '10.2', starts[0], 'in', 'a'],
            ['1.7', '2740', '129', '10.2', starts[0], 'in', 'b', 'drawn', 'anyway']])
        self.assertEqual(harness.call_args.args[0][:3], ['where', 'a', 'b'])


if __name__ == '__main__':
    unittest.main()
