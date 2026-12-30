"""Exercise independently drawn facings through reconstruction and fold scoring."""

import json
import math
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

import numpy as np
from PIL import Image

from frame_manifest import FRAME_IMAGE_FIELDS, read_native
from preview import Canvas, rasterize
from track_landmarks import read_frames


TOOLS = Path(__file__).resolve().parent
AUDIT = TOOLS.parents[1] / "skills/mobile-mesh-experiments/scripts/audit_comparison.py"
ANGLES = {13: 0, 1: 43, 42: 90, 255: 137, 0: 180, 30: 228, 11: 270, 7: 315}
HOLDOUT = 0
SKIPPED_SLOT = 0
SLOTS = (9, 2, 14)
FRAME_SECONDS = 0.08
UP = math.sqrt(2)
BOX_CORNERS = np.array([(x, y, z) for x in range(2) for y in range(2) for z in range(2)])
BOX_QUADS = ((0, 1, 2, 3), (4, 5, 6, 7), (0, 1, 4, 5), (2, 3, 6, 7), (0, 2, 4, 6), (1, 3, 5, 7))
BOX_FACES = np.array([face for a, b, c, d in BOX_QUADS for face in ((a, b, d), (a, d, c))])


def project(points, angle):
    a = math.radians(angle)
    x, y, z = np.asarray(points).T
    return np.stack((math.cos(a) * x + math.sin(a) * y,
                     math.sin(a) * x - math.cos(a) * y - UP * z), axis=-1)


def draw_clip(root):
    views = []
    marks = {slot: {"slot": slot, "name": "torso", "pixels": {}} for slot in SLOTS}
    for direction, angle in ANGLES.items():
        slots = [{"slot": SKIPPED_SLOT, "status": "skipped"}]
        for index, slot in enumerate(SLOTS):
            low = [(7, -4, 0), (14, 1, 5 + index), (7, -6, 0)]
            high = [(18, 4, 13), (22 + index, 5, 10 + index), (11, -2, 6)]
            corners = [lo + BOX_CORNERS * np.subtract(hi, lo) for lo, hi in zip(low, high, strict=True)]
            screens = [project(points, angle) for points in corners]
            canvas = Canvas.enclosing(screens, 1 + (index + direction) % 3)
            mask = np.logical_or.reduce([rasterize(screen, BOX_FACES, canvas) for screen in screens])
            rgba = np.zeros((*mask.shape, 4), dtype=np.uint8)
            rgba[mask] = (180, 135, 105, 255)
            png = f"direction-{direction}-slot-{slot}.png"
            Image.fromarray(rgba).save(root / png)
            slots.append({"slot": slot, "status": "present", "playback_index": index, "png": png,
                          "size": list(canvas.size), "origin_px": canvas.origin.tolist()})
            marks[slot]["pixels"][str(direction)] = (project((12, 0, 6), angle) - canvas.origin).tolist()
        views.append({"direction": direction, "azimuth_deg": angle, "mirrored": False,
                      "frame_seconds": FRAME_SECONDS, "slots": slots})
    manifest = {"schema_version": 2, "family": "synthetic", "body": 1, "action": 0,
                "package_hash64": "0000000000000001", "views": views}
    (root / "manifest.json").write_text(json.dumps(manifest))
    (root / "marks.json").write_text(json.dumps(list(marks.values())))
    return manifest


class FrameManifestTest(unittest.TestCase):
    def run_tool(self, tool, *args, error=None):
        run = subprocess.run([sys.executable, "-B", str(TOOLS / tool), *map(str, args)],
                             text=True, capture_output=True)
        if error is None:
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
        else:
            self.assertNotEqual(run.returncode, 0)
            self.assertIn(error, run.stderr)

    def test_explicit_views_round_trip(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            document = draw_clip(root)
            manifest = root / "manifest.json"
            origin = document["views"][0]["slots"][1]["origin_px"]
            self.assertGreater(origin[0], 0)  # The actor origin is outside this crop.
            tracker_frames = read_frames(manifest, document["views"][0])
            self.assertEqual([frame.slot for frame in tracker_frames], list(SLOTS))
            self.assertEqual(tracker_frames[0].pivot, tuple(-p for p in origin))
            hulls, preview, folds, scores = (root / name for name in ("hulls", "preview", "folds", "scores"))
            self.run_tool("reconstruct.py", manifest, "--out", hulls, "--resolution", 32)
            with np.load(hulls / "pose-009.npz") as pose:
                np.testing.assert_array_equal(pose["fit_directions"], sorted(ANGLES))
                index = pose["directions"].tolist().index(13)
                np.testing.assert_array_equal(pose["pivots_px"][index], -np.asarray(origin))
                index = pose["directions"].tolist().index(255)
                np.testing.assert_allclose(pose["projection"][index], project(np.eye(3), ANGLES[255]).T)
            self.assertFalse((hulls / "pose-000.npz").exists())
            self.run_tool("preview.py", manifest, hulls, "--out", preview)
            shadow = json.loads((preview / "report.json").read_text())["shadow"]
            self.assertTrue(shadow["complete_cycle"])
            self.assertEqual([row["slot"] for row in shadow["fixed_light_frames"]["0"]], list(SLOTS))
            self.run_tool("prepare_native_folds.py", "--source", manifest, "--landmarks", root / "marks.json",
                          "--directions", HOLDOUT, "--models", "calibrated", "--resolution", 32, "--out", folds)
            fold = folds / f"fold-{HOLDOUT}"
            retained = read_native(fold / "retained.json")
            reserved = next(view for view in retained["views"] if view["direction"] == HOLDOUT)
            self.assertTrue(all(frame["status"] == "missing" for frame in reserved["slots"]))
            self.assertTrue(all(frame.get(key) is None for frame in reserved["slots"] for key in FRAME_IMAGE_FIELDS))
            camera = json.loads((fold / "camera.json").read_text())
            self.assertAlmostEqual(camera["away_coefficient"], 1.0)
            self.run_tool("compare_native_folds.py", "--source", manifest, "--run", folds, "--out", scores,
                          "--directions", HOLDOUT, "--model", "calibrated", "Hull")
            self.run_tool(AUDIT, "--run", folds, "--score", scores, "--out", root / "audit.json",
                          "--fit-manifest", HOLDOUT, fold / "retained.json", "--camera", HOLDOUT, fold / "camera.json")
            report = json.loads((scores / "metrics.json").read_text())["folds"][str(HOLDOUT)]
            self.assertEqual([row["slot"] for row in report["poses"]], list(SLOTS))
            self.assertGreater(report["summary"]["calibrated"]["whole"]["iou"], 0.75)
            self.assertEqual(report["preview_fps"], 1 / FRAME_SECONDS)

    def test_incomplete_retained_view_is_distinct_from_a_shared_skip(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            manifest = draw_clip(root)
            manifest["views"][0]["slots"][0]["status"] = "missing"
            source = root / "manifest.json"
            source.write_text(json.dumps(manifest))
            self.run_tool("prepare_native_folds.py", "--source", source, "--directions", HOLDOUT,
                          "--models", "renderer", "--out", root / "folds",
                          error=f"missing retained silhouette at slots [{SKIPPED_SLOT}]")

    def test_rejects_mirrors_and_duplicate_camera_angles(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            manifest = draw_clip(root)
            path = root / "manifest.json"
            manifest["views"][1]["mirrored"] = True
            path.write_text(json.dumps(manifest))
            with self.assertRaisesRegex(ValueError, "unmirrored"):
                read_native(path)
            manifest["views"][1].update(mirrored=False, azimuth_deg=360)
            path.write_text(json.dumps(manifest))
            with self.assertRaisesRegex(ValueError, "repeats camera azimuth"):
                read_native(path)


if __name__ == "__main__":
    unittest.main()
