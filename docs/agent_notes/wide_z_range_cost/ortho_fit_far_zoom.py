"""The orthographic depth range at zoom 50 in tall windows: what fitting it to the view does to the tie levels.

camera.rs `orthographic_depth_range` keeps near/far at -+1000 while they hold the view and widens them past that, as at
zoom 50 in a 2880 x 1692 window (-+1182) or 3840 x 2160 (-+1489). This runs depth_precision.py's f32 emulation of
art/depth.wesl (logical height -> view z from the camera -> projected depth, each operation rounded, and with fused
multiply-adds) over the logical points such a view shows: every row it can show, at the screen's centre column and at
its left and right edges, where the view z's terms are largest. It reports, over adjacent tie levels, the exact
separation of one level in units in the last place (ulp) of the depth, the least separation found, and the share of the
pairs that collide (one depth) or invert.

Run: python3 -I -B ortho_fit_far_zoom.py
"""
import os
import sys

import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import depth_precision as dp  # noqa: E402

F = np.float32
SQRT2 = np.sqrt(2.0)
SQRT3 = np.sqrt(3.0)
SQRT6 = np.sqrt(6.0)
STEPS = 264.0
Z_HALF = 128
ZOOM = 50.0
# camera.rs: ORTHO_WIDTH_SCALE_FACTOR, ORTHO_SIGHT_DEPTH_PER_VIEW_HEIGHT and the margin for the client files' z band,
# sqrt 3 x (the tallest sprite, 591 px, over z 127, down to z -128) + the camera's offset 5 sqrt 3.
ORTHO_WIDTH_SCALE_FACTOR = 1.7320508
TALLEST_SPRITE = 591.0 / 44.0
HEIGHT_MARGIN = SQRT3 * (127 * dp.UO_Z_TO_WORLD + TALLEST_SPRITE + 128 * dp.UO_Z_TO_WORLD) + 5.0 * SQRT3
SCREEN_COLUMNS = (-1.0, 0.0, 1.0)
ROW_SAMPLES = 1201


def view_size(width_px, height_px):
    """Half the view's width and height in view units at ZOOM."""
    return (0.5 * width_px / dp.ORTHO_SIZE_FACTOR * ZOOM,
            0.5 * height_px / ORTHO_WIDTH_SCALE_FACTOR / dp.ORTHO_SIZE_FACTOR * ZOOM)


def fitted_reach(height_px):
    return max(1000.0, view_size(1.0, height_px)[1] * SQRT2 + HEIGHT_MARGIN)


def depths(width_px, height_px, reach, focus, player_z, fma):
    half_w, half_h = view_size(width_px, height_px)
    # A screen row v view units from the centre: x + y = sqrt 6 v on level ground.
    rows = int(np.ceil(half_h * SQRT6 + dp.PX_PER_Z * 2 * Z_HALF / dp.PX_PER_ROW)) + 2
    player = np.array([focus[0] + dp.CAMERA_FRACTION, player_z * dp.UO_Z_TO_WORLD, focus[1] + dp.CAMERA_FRACTION])
    cam = dp.fl(player + np.ones(3) / SQRT3 * (dp.ORTHO_OFFSET * SQRT3))
    axis = dp.fl(np.ones(3) / SQRT3)
    pz = np.unique(np.concatenate([np.round(np.linspace(-Z_HALF - 2, Z_HALF + 1, dp.PZ_SAMPLES)), [-2.0, 0.0, 1.0]]))
    r = np.unique(np.round(np.linspace(-rows, rows, min(2 * rows + 1, ROW_SAMPLES))))
    # A screen column u view units from the centre: x - y = sqrt 2 u.
    cols = np.round(np.array(SCREEN_COLUMNS) * half_w * SQRT2)
    R, C = np.meshgrid(r, cols, indexing='ij')
    a = np.floor((R + C) / 2.0)
    cx = (np.floor(focus[0]) + a).ravel()
    cy = (np.floor(focus[1]) + R - a).ravel()
    rcp = 1.0 / (2.0 * reach)
    projection = (F(rcp), F(rcp * reach), F(0.0), F(1.0))
    X, P, T = np.meshgrid(cx, pz, np.arange(dp.TIE_LEVELS), indexing='ij')
    Y, _, _ = np.meshgrid(cy, pz, np.arange(dp.TIE_LEVELS), indexing='ij')
    d = dp.depth_of(dp.view_z(X, Y, dp.logical_height(P, T, STEPS), cam, axis, fma), projection, fma)
    return d, rcp


def stats(d, rcp, inside_fixed=None):
    a = d[:, :, :-1].ravel()
    b = d[:, :, 1:].ravel()
    keep = np.ones(a.size, dtype=bool) if inside_fixed is None else inside_fixed
    a, b = a[keep], b[keep]
    sep = (b.astype(np.float64) - a.astype(np.float64)) / np.spacing(np.maximum(a, b)).astype(np.float64)
    level_view = 1.0 / (dp.TIE_LEVELS * STEPS) / SQRT3
    worst_ulp = float(np.max(np.spacing(np.concatenate([a, b]))))
    return dict(pairs=a.size, level_ulps=level_view * rcp / worst_ulp, min_sep=float(sep.min()),
                collide=float(np.mean(sep == 0)), invert=float(np.mean(sep < 0)))


def main():
    focuses = {'near origin (100,100)': (100.0, 100.0), 'Britain (1496,1628)': (1496.0, 1628.0),
               'far corner (7100,4050)': (7100.0, 4050.0)}
    windows = [(1900, 1000), (2880, 1692), (3840, 2160)]
    print('| window | near/far | pairs | 1 level in ulps (exact, coarsest depth) | min adjacent separation, ulps | '
          'collisions | inversions |')
    print('|---|---|---:|---:|---:|---:|---:|')
    for width_px, height_px in windows:
        reach = fitted_reach(height_px)
        cases = [('-+1000, the pairs inside it', 1000.0, True)] if reach > 1000.0 else []
        cases.append((f'-+{reach:.0f}' + (' (fitted)' if reach > 1000.0 else ''), reach, False))
        if reach > 1000.0:
            cases.append((f'-+{reach:.0f}, the same pairs', reach, True))
        for label, case_reach, only_inside in cases:
            worst = None
            for focus in focuses.values():
                for player_z in (0.0, Z_HALF - 1.0):
                    for fma in (False, True):
                        inside = None
                        if only_inside:
                            fixed, _ = depths(width_px, height_px, 1000.0, focus, player_z, fma)
                            fa, fb = fixed[:, :, :-1].ravel(), fixed[:, :, 1:].ravel()
                            inside = (fa >= 0) & (fa <= 1) & (fb >= 0) & (fb <= 1)
                        d, rcp = depths(width_px, height_px, case_reach, focus, player_z, fma)
                        res = stats(d, rcp, inside)
                        if worst is None or res['min_sep'] < worst['min_sep'] or \
                                res['collide'] + res['invert'] > worst['collide'] + worst['invert']:
                            worst = res
            print(f"| {width_px} x {height_px} | {label} | {worst['pairs']} | {worst['level_ulps']:.2f} | "
                  f"{worst['min_sep']:.0f} | {100 * worst['collide']:.3f} % | {100 * worst['invert']:.3f} % |")


if __name__ == '__main__':
    main()
