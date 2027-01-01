#!/usr/bin/env python3
"""Tests of the plan reader, the recording checks and the clip maker. Nothing is launched: python3 -I -B FILE"""
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import numpy as np
from PIL import Image

sys.path.insert(0, str(Path(__file__).resolve().parent))
import clips  # noqa: E402
import private_kwin as pk  # noqa: E402
import scripted_capture as sc  # noqa: E402

START = 'start = [1496, 1628, 10, 1]\n'


class Plans(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory(dir=sc.vh.SCRATCH_ROOT)
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)

    def plan(self, text):
        path = self.folder / 'plan.toml'
        path.write_text(text)
        return sc.read_plan(path)

    def refused(self, text, *words):
        with self.assertRaises(sc.PlanError) as caught:
            self.plan(text)
        for word in words:
            self.assertIn(word, str(caught.exception))

    def test_defaults_and_every_kind_of_step(self):
        plan = self.plan(START + """
            pose = { position = [1409.5, 6, 1596.5], turn = [30, -10, 0] }
            steps = [
              { teleport = [10, 10, 0, 0] }, { zoom = 2.0 }, { style = "kr" }, { time = "night" },
              { sources = ["cc", "kr"] }, { set = { caves = true } }, { pose = { position = [1, 2, 3] } },
              { mobiles = [ { x = 1, y = 2, z = 3, body = 12, facing = 0 } ] }, { hold = { keys = ["KeyD"], seconds = 1 } },
              { effects = [ { kind = "on", target = { mobile = 0 }, parteffect = 5030 },
                            { spell = 29, hold_secs = 1 } ] },
              { tap = "F2" }, { click = [1, 2] }, { wait = 1 }, { capture = "a" },
              { sweep = { name = "b", frames = 2, zoom = [1, 2] } },
              { sweep = { name = "c", frames = 2, position = [[1, 2, 3], [4, 5, 6]] } },
              { record = { name = "d", seconds = 2, effects = [ { spell = 29 } ] } }, { status = "e" },
              { pick = { name = "f", points = [[1, 2]] } } ]""")
        self.assertEqual({kind for step in plan['steps'] for kind in step}, set(sc.STEPS))
        self.assertEqual((plan['style'], plan['time'], plan['zoom'], plan['inspect']),
                         ('enhanced', 'afternoon', 1.0, False))
        self.assertTrue(sc.needs_recorder(plan))
        for kind in sc.STEPS:
            self.assertTrue(callable(getattr(sc.Runner, kind)), kind)

    def test_the_error_names_the_step(self):
        self.refused(START + 'steps = [ { wait = 1 }, { zoom = 900 } ]', 'step 2 (zoom)')
        self.refused(START + 'steps = [ { jump = 1 } ]', 'step 1', 'unknown step "jump"', 'teleport')
        self.refused(START + 'steps = [ { capture = "a" }, { status = "a" } ]', 'step 2', 'taken')
        self.refused(START + 'steps = [ { hold = { keys = [], seconds = 1 } } ]', 'needs a key')
        self.refused(START + 'steps = [ { capture = "../a" } ]', 'lower-case')
        self.refused(START + 'steps = [ { effects = [ { kind = "on" } ] } ]', 'step 1 (effects)', '"target"')
        self.refused(START + 'steps = [ { record = { name = "a", seconds = 1, effects = [ { spell = -1 } ] } } ]',
                     'step 1 (record)', '"spell" -1')
        self.refused(START + 'steps = [ { mobiles = [ { x = 1, y = 1, z = 0, body = 12 } ] } ]', 'step 1 (mobiles)',
                     'facing')

    def test_plans_that_cannot_run(self):
        self.refused('steps = [ { wait = 1 } ]', 'lacks "start"')
        self.refused(START + 'steps = []', 'a step')
        self.refused(START + 'speed = 1\nsteps = [ { wait = 1 } ]', 'unknown key "speed"')
        self.refused(START + 'window = [2880, 1692]\nsteps = [ { wait = 1 } ]', 'maximized')
        self.refused(START + 'steps = [ { pose = { position = [1, 2, 3] } } ]', 'frees the camera')
        self.refused(START + 'camera = "perspective"\npose = { position = [1, 2, 3] }\nsteps = [ { zoom = 2 } ]',
                     'no zoom')
        self.refused(START + 'player = { body = 9 }\nsteps = [ { mobiles = [] } ]', 'player')

    def test_the_view_takes_the_styles_own_sources(self):
        view = sc.View(self.plan(START + 'style = "kr"\nsteps = [ { wait = 1 } ]'))
        self.assertEqual((view.capture().art, view.capture().land), sc.fb.STYLE_SOURCES['kr'])
        view.art = 'cc'
        self.assertEqual(view.capture().art, 'cc')


class Recordings(unittest.TestCase):
    def test_longest_still(self):
        self.assertEqual(pk.longest_still([]), 0)
        self.assertEqual(pk.longest_still(list('abcd')), 1)
        self.assertEqual(pk.longest_still(list('abbbca')), 3)


class Clips(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory(dir=sc.vh.SCRATCH_ROOT)
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.noise = np.random.default_rng(1).integers(0, 256, (90, 120)).astype(float)

    def test_crawl_takes_the_movement_out(self):
        a, b = self.noise[10:70, 10:90], self.noise[7:67, 15:95]
        self.assertEqual(clips.shift_between(a, b), (3, -5))
        self.assertEqual(clips.crawl(a, b), 0)
        self.assertGreater(clips.crawl(a, np.random.default_rng(2).permuted(a)), 20)

    def test_grain(self):
        self.assertEqual(clips.grain(np.full((9, 9), 7.0)), 0)
        self.assertGreater(clips.grain(self.noise), 20)

    def test_a_box_outside_the_picture_is_refused(self):
        with self.assertRaises(clips.ClipError):
            clips.crop(Image.new('RGB', (10, 10)), (5, 5, 6, 1))

    def test_side_and_flip(self):
        for name, color in (('a', (200, 0, 0)), ('b', (0, 200, 0))):
            (self.folder / name).mkdir()
            for index in range(3):
                Image.new('RGB', (200, 100), color).save(self.folder / name / f'{index:03}.png')
        a, b = self.folder / 'a', self.folder / 'b'
        clips.main(['side', str(self.folder / 'ab.mp4'), '--repeat', '2', '--box', '0,0,100,80', '--scale', '2',
                    f'A={a}', f'B={b}'])
        self.assertEqual(clips.video_size(self.folder / 'ab.mp4'), (2 * 200 + clips.GAP, 160))
        self.assertEqual(len(list(clips.frames(self.folder / 'ab.mp4'))), 6)
        clips.main(['flip', str(self.folder / 'ab.png'), f'A={a / "000.png"}', f'B={b / "000.png"}'])
        with Image.open(self.folder / 'ab.png') as flip:
            self.assertEqual(flip.n_frames, 2)


if __name__ == '__main__':
    unittest.main()
