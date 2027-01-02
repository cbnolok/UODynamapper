#!/usr/bin/env python3
"""Tests of the figures and of the argument reading. Nothing is launched: python3 -I -B FILE"""
import argparse
import json
import sys
import tempfile
import unittest
from pathlib import Path

from PIL import Image

sys.path.insert(0, str(Path(__file__).resolve().parent))
import state_stress as ss  # noqa: E402

FDINFO = 'pos:\t0\ndrm-pdev:\t0000:62:00.0\ndrm-client-id:\t{client}\ndrm-total-vram:\t{vram}\ndrm-total-gtt:\t2048 KiB\n'


class Figures(unittest.TestCase):
    def test_status_memory(self):
        self.assertEqual(ss.status_memory('Name:\tx\nRssAnon:\t  2048 kB\nRssFile:\t1024 kB\n'),
                         {'anonymous': 2, 'file': 1})

    def test_a_client_open_twice_counts_once(self):
        texts = [FDINFO.format(client=7, vram='3 MiB'), FDINFO.format(client=7, vram='3 MiB'),
                 FDINFO.format(client=8, vram='1024 KiB'), 'pos:\t0\n']
        self.assertEqual(ss.gpu_memory(texts), {'vram': 4, 'gtt': 4})

    def test_growth_leaves_out_the_first_round(self):
        rows = [{'round': number, 'stop': stop, 'memory': {'anonymous': base + size}}
                for number, size in ((1, 0), (2, 100), (3, 130)) for stop, base in (('a', 10), ('b', 50))]
        self.assertEqual(ss.growth(rows), {'anonymous': 30})
        self.assertIsNone(ss.growth([row for row in rows if row['round'] < 3]))


class Pictures(unittest.TestCase):
    def test_a_different_picture_is_found_and_an_equal_one_is_not(self):
        with tempfile.TemporaryDirectory(dir=ss.vh.SCRATCH_ROOT) as name:
            folder = Path(name)
            binary = folder / 'binary'
            binary.write_bytes(b'x')
            options = argparse.Namespace(command='tour', binary=binary, tree=ss.REPO, style='kr', time='night')
            report = ss.Report(options, folder)
            image = Image.new('RGB', (100, 100), (10, 20, 30))
            image.save(folder / 'a.png')
            image.save(folder / 'b.png')
            image.paste((10, 20, 40), (0, 0, 5, 5))
            image.save(folder / 'c.png')
            ss.same_picture(report, folder, 'b', 'a')
            self.assertEqual(report.data['findings'], [])
            ss.same_picture(report, folder, 'c', 'a')
            self.assertEqual(len(report.data['findings']), 1)
            self.assertIn('25 pixels', json.loads((folder / 'result.json').read_text())['findings'][0])


class Arguments(unittest.TestCase):
    def test_stops(self):
        self.assertEqual(ss.parse_stop('luna'), ('luna', (992, 528, -50, 3)))
        name, where = ss.parse_stop('10,20,-5,1')
        self.assertEqual(where, (10, 20, -5, 1))
        ss.sc.check_name(name, 'stop')
        for bad in ('atlantis', '1,2,3', '1,2,3,99'):
            with self.assertRaises(argparse.ArgumentTypeError):
                ss.parse_stop(bad)

    def test_the_defaults_read(self):
        args = ss.parser().parse_args(['idle', 'x', '--binary', 'b'])
        self.assertEqual((args.stop[0], args.away[0], args.zoom), ('minoc-mine', 'luna', 1.0))
        self.assertGreater(len(ss.parser().parse_args(['tour', 'x', '--binary', 'b']).stops), 2)
        scene = ss.parser().parse_args(['scene', 'x', '--binary', 'b', '--scene', 's', '--edited', 'e',
                                        '--stop', 'luna'])
        self.assertEqual((scene.stop[0], scene.cycles, scene.zoom), ('luna', 3, 1.0))


class Scenes(unittest.TestCase):
    class Runner:
        """An app that reads what is saved after some looks at its status, and refuses a folder named `bad`."""
        def __init__(self, looks):
            self.launch, self.view, self.looks, self.ready = self, self, looks, 0

        def capture(self):
            return 'the view'

        def wait_ready(self, capture):
            self.ready += 1

        def request(self, command):
            if command['command'] == 'load_scene':
                return {'maps': [{'map': 0, 'error': 'line 1'} if command['path'].endswith('bad') else {'map': 0}]}
            self.looks -= 1
            return {'placed': {'revision': int(self.looks < 0)}}

    def test_a_saved_scene_is_waited_for(self):
        with tempfile.TemporaryDirectory(dir=ss.vh.SCRATCH_ROOT) as name:
            edited, live = Path(name) / 'edited', Path(name) / 'live'
            for folder in (edited, live):
                folder.mkdir()
            (edited / 'map1.kdl').write_text('new')
            (edited / 'README').write_text('not a map file')
            runner = self.Runner(3)
            ss.save_scene(runner, edited, live)
            self.assertEqual([path.name for path in live.iterdir()], ['map1.kdl'])
            self.assertEqual((runner.looks, runner.ready), (-1, 1))

    def test_a_scene_with_a_refused_file_ends_the_run(self):
        ss.load_scene(self.Runner(0), Path('good'))
        with self.assertRaises(ss.vh.HarnessError):
            ss.load_scene(self.Runner(0), Path('bad'))


if __name__ == '__main__':
    unittest.main()
