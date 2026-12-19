#!/usr/bin/env python3
"""Tests of the marks and of reading them back. Nothing is launched: python3 -I -B FILE"""
import contextlib
import io
import sys
import tempfile
import unittest
from pathlib import Path

import numpy as np
from PIL import Image

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shader_marks as sm  # noqa: E402

ASSETS = sm.REPO / 'dynamapper/assets'


class Marks(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory(dir=sm.vh.SCRATCH_ROOT)
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)

    def run_command(self, *words):
        args = sm.parser().parse_args([str(word) for word in words])
        return args.run(args)

    def picture(self, name, image):
        path = self.folder / name
        Image.fromarray(image.astype(np.uint8)).save(path)
        return path

    def test_the_marks_of_the_skill_fit_the_shaders(self):
        for path in sm.MARKS.glob('*.toml'):
            sm.apply_marks(ASSETS, [path.stem])

    def test_a_mark_that_does_not_fit_names_its_file_and_count(self):
        marks = self.folder / 'mine.toml'
        marks.write_text('[[edit]]\nfile = "shaders/world/srgb.wesl"\nold = "fn "\nnew = "x"\n')
        with self.assertRaises(sm.MarkError) as caught:
            sm.apply_marks(ASSETS, [str(marks)])
        self.assertIn('2 times in shaders/world/srgb.wesl', str(caught.exception))

    def test_a_marked_tree_leaves_the_checkout_alone(self):
        source = ASSETS / 'shaders/world/land/main.wesl'
        before = source.read_bytes()
        self.assertEqual(self.run_command('tree', self.folder / 'marked', '--marks', 'surfaces'), 0)
        marked = self.folder / 'marked/dynamapper/assets/shaders/world/land/main.wesl'
        self.assertFalse(marked.is_symlink())
        self.assertNotEqual(marked.read_bytes(), before)
        self.assertEqual(source.read_bytes(), before)
        self.assertTrue((self.folder / 'marked/dynamapper/assets/shaders/world/srgb.wesl').is_symlink())

    def test_cells_are_read_back(self):
        near = (1495, 1625)
        for x, y in ((1495, 1625), (1480, 1640), (1510, 1610)):
            rgb = (x % 32 * 8 + 4, y % 32 * 8 + 4, 188)
            self.assertEqual(sm.decode_cell(rgb, near), ('upright static', x, y))
        self.assertIsNone(sm.decode_cell((4, 4, 90), near))
        self.assertIsNone(sm.decode_cell((8, 4, 188), near))

    def test_a_pixel_gives_about_its_cell_up_to_the_corners(self):
        size, start = (1280, 800), (1495, 1628)
        self.assertEqual(sm.expected_cell(640, 400, size, start, 1.0), start)
        # Cell 1489,1627, one step right on screen is x + 1 and y - 1.
        self.assertEqual(sm.expected_cell(530, 246, size, start, 1.0), (1489, 1627))
        self.assertEqual(sm.expected_cell(640 + 11, 400, size, start, 4.0), (1496, 1627))
        # A corner lies over 16 cells away, where the code alone would give a wrong cell.
        self.assertEqual(sm.expected_cell(1280, 800, size, start, 1.0)[0] - start[0], 24)

    def test_at_takes_several_pixels_and_pictures(self):
        image = np.zeros((4, 4, 3))
        image[1, 2] = (255, 0, 255)
        path = self.picture('a.png', image)
        shown = io.StringIO()
        with contextlib.redirect_stdout(shown):
            self.assertEqual(self.run_command('at', '2,1', '0,0', path, path, '--radius', 1), 0)
        self.assertEqual(shown.getvalue().count('magenta'), 2 * 1)
        self.assertEqual(shown.getvalue().count('  0,0: '), 2 * 1)
        with self.assertRaises(sm.MarkError):
            self.run_command('at', path)

    def test_colours_and_influence(self):
        base = np.full((10, 10, 3), 100)
        without = base.copy()
        without[0:2, 0:2] = 120
        without[5, 5] = 120
        marked = np.zeros((10, 10, 3))
        marked[0:2, 0:2] = (250, 3, 255)
        self.assertEqual(int(sm.mark_mask(marked, 'magenta').sum()), 4)
        self.assertEqual(sm.colour_name((250, 3, 255)), 'magenta')
        self.assertEqual(sm.colour_name((100, 3, 255)), '')
        out = self.folder / 'out.png'
        self.assertEqual(self.run_command('influence', self.picture('a.png', base), self.picture('b.png', without),
                                          self.picture('c.png', marked), '--colour', 'magenta', '--out', out), 0)
        shown = sm.vh.png_rgb(out)
        self.assertEqual(int((shown == (255, 0, 0)).all(axis=-1).sum()), 1)
        self.assertEqual(tuple(shown[5, 5]), (255, 0, 0))


if __name__ == '__main__':
    unittest.main()
