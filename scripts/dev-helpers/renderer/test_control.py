"""Readiness guards for native captures; no application or desktop required."""
import copy
import importlib.util
from pathlib import Path
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('control', Path(__file__).with_name('control.py'))
control = importlib.util.module_from_spec(spec)
spec.loader.exec_module(control)


class SceneReadinessTests(unittest.TestCase):
    def test_pick_wait_rejects_stale_pixel_and_accepts_an_empty_visible_hit(self):
        ready = {'picking': {'ready': True, 'pixel': [20, 40]},
                 'input': {'pointer': [10, 20]}, 'window': {'scale_factor': 2}}
        pending = copy.deepcopy(ready)
        pending['picking']['ready'] = False
        stale = copy.deepcopy(ready)
        stale['picking']['pixel'] = [19, 40]
        with patch.object(control, 'request', side_effect=[pending, stale, ready, ready]) as request, \
                patch.object(control.time, 'sleep'):
            self.assertEqual(control.wait_for_pick('/unused', 10), ready)
            self.assertEqual(request.call_count, 4)

    def test_terrain_ready_does_not_admit_pending_or_changing_art(self):
        ready = {'position': [2834, 987, 0, 0], 'rendered_position': [2834, 987, 0, 0],
                 'terrain': {'metadata_pending': False, 'metadata_revision': 8,
                             'submitted_metadata_revision': 8},
                 'art': {'map_id': 0, 'visible_chunks': 16, 'atlas_misses': 0,
                         'pending_pages': 0, 'emitted_instances': 100}}
        missing = copy.deepcopy(ready)
        missing['art']['atlas_misses'] = 2
        pending = copy.deepcopy(ready)
        pending['art']['pending_pages'] = 1
        building = copy.deepcopy(ready)
        building['art']['pending_chunk_builds'] = 3
        changed = copy.deepcopy(ready)
        changed['art']['emitted_instances'] = 99
        sequence = [missing, pending, building, changed, ready, ready, ready]
        with patch.object(control, 'request', side_effect=sequence) as request, patch.object(control.time, 'sleep'):
            self.assertEqual(control.wait_for_scene('/unused', 10, ready['position']), ready)
            self.assertEqual(request.call_count, len(sequence))

    def test_unsettled_scene_times_out(self):
        with patch.object(control.time, 'monotonic', side_effect=[0, 0, 2]), \
                patch.object(control.time, 'sleep'), \
                patch.object(control, 'request', return_value={'position': [0, 0, 0, 0]}):
            with self.assertRaisesRegex(TimeoutError, 'rendered_position None.*first terrain or art snapshot'):
                control.wait_for_scene('/unused', 1)

    def test_waits_name_what_is_unsettled_and_only_the_art_needs_statics_in_view(self):
        position = [1409, 1596, 30, 1]
        ready = {'position': position, 'rendered_position': position,
                 'terrain': {'metadata_pending': False, 'metadata_revision': 8, 'submitted_metadata_revision': 8,
                             'unbuilt_chunks': 0, 'land_pages': {'pending': 0}},
                 'art': {'map_id': 1, 'visible_chunks': 16, 'atlas_misses': 0, 'pending_pages': 0},
                 'effects': {'loading': False, 'requests_waiting': 0},
                 'control': {'frames_since_switch': 9, 'waiting_pipelines': 0,
                             'settings': {'land_texture_source': 'ec', 'art_texture_source': 'ec',
                                          'enable_statics': True},
                             'applied_sources': {'land': 'ec', 'art': 'ec'}}}
        self.assertEqual(control.scene_waits(ready, position), [])
        busy = copy.deepcopy(ready)
        busy['terrain']['land_pages']['pending'] = 2
        busy['art'].update(pending_pages=3, visible_chunks=0)
        busy['effects']['requests_waiting'] = 1
        busy['control'].update(frames_since_switch=1, waiting_pipelines=4)
        busy['control']['applied_sources']['art'] = 'cc'
        land = ['land_pages.pending 2', 'waiting_pipelines 4', 'frames_since_switch 1', 'the art source ec']
        effects = 'effects.requests_waiting 1'
        self.assertEqual(control.scene_waits(busy, position, empty_view=True), land + ['pending_pages 3', effects])
        self.assertEqual(control.scene_waits(busy, position)[-2:], ['visible statics chunks', effects])
        self.assertEqual(control.scene_waits(busy, position, statics=False), land)
        self.assertEqual(control.scene_waits(ready, [1, 2, 3, 0])[0], f'position {position} instead of [1, 2, 3, 0]')


class FrameTimeTests(unittest.TestCase):
    def test_every_frame_is_read_once_over_replies_of_any_size_and_a_dropped_one_is_an_error(self):
        kept = {number: number * 1000 for number in range(3, 12)}

        def answer(_, command, __):
            after, first = command['after'], max(command['after'] + 1, min(kept))
            lengths = [kept[number] for number in range(first, min(first + 4, max(kept) + 1))]
            return {'first_frame': first, 'frame_us': lengths, 'total_frames': max(kept)} if after < max(kept) else {
                'first_frame': after + 1, 'frame_us': [], 'total_frames': max(kept)}

        with patch.object(control, 'request', side_effect=answer):
            frames = control.FrameTimes('/unused')
            self.assertEqual(frames.read(), [])
            kept.update({number: number * 1000 for number in range(12, 22)})
            self.assertEqual(frames.read(), [float(number) for number in range(12, 22)])
            self.assertEqual(frames.read(), [])
            frames.last = 1
            with self.assertRaisesRegex(RuntimeError, '1 frame times were dropped'):
                frames.read()

    def test_summary_takes_percentiles_of_the_frames_and_counts_the_hitches(self):
        summary = control.frame_time_summary([10.0] * 98 + [40.0, 120.0])
        self.assertEqual((summary['frames'], summary['p50_ms'], summary['p99_ms'], summary['longest_ms']),
                         (100, 10.0, 40.0, 120.0))
        self.assertAlmostEqual(summary['mean_ms'], 11.4)
        self.assertEqual([summary[f'over_{limit}_ms'] for limit in control.LONG_FRAMES_MS], [2, 1, 1])
        self.assertEqual(summary['hitches'], [[0.98, 40.0], [1.02, 120.0]])
        self.assertEqual(control.frame_time_summary([]), {'frames': 0})


if __name__ == '__main__':
    unittest.main()
