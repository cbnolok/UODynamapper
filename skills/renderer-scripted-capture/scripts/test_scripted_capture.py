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

    def test_recording_and_scene(self):
        plan = self.plan(START + 'steps = [ { wait = 1 } ]')
        self.assertEqual(plan['recording'], {'fps': pk.FPS, 'slow_motion': 1, 'box': None})
        self.assertNotIn('scene', plan)
        (self.folder / 'scene').mkdir()
        plan = self.plan(START + 'scene = "scene"\nrecording = { fps = 120, slow_motion = 8, box = [0, 0, 1280, 800] }'
                                 '\nsteps = [ { wait = 1 } ]')
        self.assertEqual(plan['scene'], str((self.folder / 'scene').resolve()))
        self.assertEqual(plan['recording'], {'fps': 120, 'slow_motion': 8, 'box': [0, 0, 1280, 800]})
        self.refused(START + 'scene = "none"\nsteps = [ { wait = 1 } ]', 'scene', 'not a folder')
        for recording, words in (('{ slow_motion = 11 }', ('slow_motion', '10')),
                                 ('{ fps = 120, slow_motion = 7 }', ('multiple',)),
                                 ('{ fps = 120.0 }', ('whole',)),
                                 ('{ box = [100, 0, 1280, 800] }', ('leaves', '1280x800')),
                                 ('{ box = [0, 0, 0, 10] }', ('left, top, width, height',)),
                                 ('{ rate = 5 }', ('unknown key "rate"',))):
            self.refused(START + f'recording = {recording}\nsteps = [ {{ wait = 1 }} ]', 'recording', *words)
        self.refused(START + 'recording = { slow_motion = 2 }\nsteps = [ { wait = 1 } ]\n'
                             '[settings.graphics]\nvsync = true', 'vsync')

    def test_the_view_takes_the_styles_own_sources(self):
        view = sc.View(self.plan(START + 'style = "kr"\nsteps = [ { wait = 1 } ]'))
        self.assertEqual((view.capture().art, view.capture().land), sc.fb.STYLE_SOURCES['kr'])
        view.art = 'cc'
        self.assertEqual(view.capture().art, 'cc')


class Recordings(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory(dir=sc.vh.SCRATCH_ROOT)
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)

    def test_longest_still(self):
        self.assertEqual(pk.longest_still([]), 0)
        self.assertEqual(pk.longest_still(list('abcd')), 1)
        self.assertEqual(pk.longest_still(list('abbbca')), 3)

    def test_runs_and_their_frames(self):
        self.assertEqual(pk.runs(list('aabbbca')), [(0, 2), (2, 3), (5, 1), (6, 1)])
        # Grabs at four times the build's rate: a frame lasts 3 to 5 grabs, one drawn twice the same 8, and a frame
        # that came late is never lost.
        self.assertEqual(pk.fold_counts([4, 3, 5, 8, 1, 9], 4), [1, 1, 1, 2, 1, 2])

    def test_frames_in_span(self):
        self.assertEqual(pk.frames_in_span([10] * 10, 35), (3, 3))
        self.assertEqual(pk.frames_in_span([10, 30, 10, 10, 10, 10], 30), (1, 3))
        self.assertIsNone(pk.frames_in_span([10], 30))

    def grab(self, path, colors, fps, stamps=()):
        """A lossless video of a 16x8 frame of each colour; "stamps" are ffmpeg options that change their times."""
        data = b''.join(bytes(color) * (16 * 8) for color in colors)
        subprocess.run(['ffmpeg', '-v', 'error', '-y', '-f', 'rawvideo', '-pix_fmt', 'rgb24', '-s', '16x8', '-r',
                        str(fps), '-i', '-', *stamps, '-c:v', 'libx264rgb', '-qp', '0', '-preset', 'ultrafast',
                        str(path)], input=data, check=True)

    def test_two_grabs_on_one_millisecond_are_both_read(self):
        grab, colors = self.folder / 'same.grab.mkv', [(index, 0, 255 - index) for index in range(12)]
        # Grabs 8 ms apart in the 1 ms time base of a grab, the 6th on the millisecond of the 5th.
        self.grab(grab, colors, 1000, ('-vf', "setpts='8*N-if(eq(N,5),8,0)'", '-fps_mode', 'passthrough'))
        hashes = pk.frame_hashes(grab)
        self.assertEqual(len(hashes), len(colors))
        pk.fold(grab, self.folder / 'same.mkv', range(len(colors)), [1] * len(colors), 120)
        self.assertEqual(pk.frame_hashes(self.folder / 'same.mkv'), hashes)

    def test_a_slow_recording_folds_into_each_frame_the_build_drew_once(self):
        fps, slow, drawn_after = 8, 4, 100
        # The build drew 26 frames, the 11th twice the same; each lasted 4 grabs.
        drawn = [(index, 2 * index, 255 - index) for index in range(26)]
        drawn[11] = drawn[10]
        grab = self.folder / 'walk.grab.mkv'
        self.grab(grab, [color for color in drawn for _ in range(slow)], fps)

        class Launch:
            @staticmethod
            def request(command):
                after = command['after']
                return {'first_frame': after + 1, 'frame_us': [sc.US_PER_SECOND * slow // fps] * min(2, 130 - after),
                        'total_frames': 130}

        path = self.folder / 'plan.toml'
        path.write_text(START + f'recording = {{ fps = {fps}, slow_motion = {slow} }}\nsteps = [ {{ wait = 1 }} ]')
        runner = sc.Runner(Launch(), sc.read_plan(path), self.folder, True)
        # The keys went down 1 s into the grab and were held for 2.5 s of the clip (10 s of grabs).
        hashes, pressed, proof = runner.fold(grab, self.folder / 'walk.mkv', pk.frame_hashes(grab), 1.0, 2.5,
                                             drawn_after)
        self.assertFalse(grab.exists())
        self.assertEqual(pk.frame_hashes(self.folder / 'walk.mkv'), hashes)
        self.assertEqual(len(hashes), len(drawn))
        self.assertEqual(len(set(hashes)), len(drawn) - 1)
        # The keys went down on the 9th grab, in the 3rd frame drawn.
        self.assertEqual(pressed, 2 / fps)
        # From the set-off (2 s later) to the keys' release: 8 s, 16 frames of the build, one a run of 8 grabs.
        self.assertEqual(proof['walk_frames'], 16, proof)
        self.assertEqual(proof['drawn_in_walk_span'], [16, 16], proof)
        self.assertEqual(proof['walk_runs'], {4: 14, 8: 1})
        self.assertEqual(proof['drawn_frame_ms'], {'mean': 500, 'sd': 0, 'max': 500})
        self.assertEqual(runner.problems, [])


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

    def test_side_keeps_the_recordings_fps(self):
        fps = 120
        walk = self.folder / 'walk.mkv'
        Recordings.grab(None, walk, [(index, 0, 0) for index in range(12)], fps)
        walk.with_suffix('.json').write_text('{"fps": %d, "pressed": 0.0}' % fps)
        clips.main(['side', str(self.folder / 'w.mp4'), f'A={walk}', f'B={walk}'])
        rate = subprocess.run(['ffprobe', '-v', 'error', '-select_streams', 'v:0', '-show_entries',
                               'stream=r_frame_rate', '-of', 'csv=p=0', str(self.folder / 'w.mp4')],
                              capture_output=True, text=True, check=True).stdout.strip()
        self.assertEqual(rate, f'{fps}/1')
        (self.folder / 'still').mkdir()
        with self.assertRaises(clips.ClipError):
            clips.main(['side', str(self.folder / 'x.mp4'), f'A={walk}', f'B={self.folder / "still"}'])


if __name__ == '__main__':
    unittest.main()
