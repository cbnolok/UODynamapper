"""f32 emulation of the perspective camera's draw-order depth, today's against the fix.

Today: the logical point's view z from the camera (art/depth.wesl logical_view_z_from), through the infinite
projection, depth = 0.1 / -view z. The fix (dynamapper/src/render/view/camera/perspective/depth.rs): the view z from
an origin near what the camera shows (perspective_depth_origin), mapped linearly onto 0 to a power of two over the
range the camera can show (PerspectiveView::needed_range, PerspectiveDepth::keep, PerspectiveView::fit). Both over the
logical points a 1900x1000 follow camera can show at zoom 0.25 to 50 (MAX_ZOOM), at three map positions and the
lowest, the middle and the highest player z, with plain rounding and with fused multiply-adds. Reports how far apart
adjacent tie levels land in units in the last place (ulp) of the depth, and how many adjacent pairs collide (equal
depth) or invert, or lie within the light scene's tolerance of each other (art/light_scene.wesl light_scene_drawn takes
a fragment that near the drawn depth for the one drawn), plus the fit's range width, one level in ulps and the lens's
near plane.

The range follows the map's z band (depth.rs PerspectiveView::z_band), the client files' -128..127 unless two
arguments name another, such as the world's whole 10-bit z: the land's heights, the priority z sampled, the logical
height's reach, the cave lift and the player's heights follow it.

Run: python3 -I -B perspective_depth.py [z_min z_max]
"""
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import numpy as np  # noqa: E402
from depth_precision import (F, SQRT3, TIE_LEVELS, UO_Z_TO_WORLD, PX_PER_Z, PX_PER_ROW, CAMERA_FRACTION,  # noqa: E402
                             PZ_SAMPLES, ROW_SAMPLES, ORTHO_SIZE_FACTOR, fl, view_z, height_steps, depth_of,
                             PERSPECTIVE_NEAR, PERSPECTIVE_FOV)

STEPS = 264.0
WINDOW = (1900.0, 1000.0)
# camera.rs ORTHO_WIDTH_SCALE_FACTOR, the lens's vertical stretch.
LENS_STRETCH = np.sqrt(3.0)
# depth.rs constants.
ORIGIN_RISE = F(1.7320508)
TALLEST_SPRITE_WORLD = 591.0 / 44.0
LOGICAL_HEIGHT_REACH = 0.5
PRIORITY_Z_PAST_BAND = 3.0
CAVE_LIFT_MIN_VIEW_RISE = 0.1
LOGICAL_POINT_MARGIN = 3.0
RANGE_SLACK = 1.0 / 8.0
# art/light_scene.wesl LIGHT_SCENE_DEPTH_TOLERANCE_LEVELS.
LIGHT_SCENE_TOLERANCE_LEVELS = 0.45
# MapZBounds::CLIENT_FILES; ClassicUO's priority z reaches 2 under the lowest z and 2 over the highest.
CLIENT_FILES_BAND = (-128, 127)
PRIORITY_Z_UNDER_BAND, PRIORITY_Z_OVER_BAND = 2, 2


def orbit_distance(zoom):
    return WINDOW[1] * zoom / (2.0 * np.tan(PERSPECTIVE_FOV / 2.0) * ORTHO_SIZE_FACTOR)


def follow_basis():
    """Bevy's looking_at from (1, 1, 1): right, up and back (the view z axis)."""
    back = np.ones(3) / SQRT3
    right = np.cross([0.0, 1.0, 0.0], back)
    right /= np.linalg.norm(right)
    return right, np.cross(back, right), back


def needed_range(camera, axis, origin, band):
    """PerspectiveView::needed_range for the follow camera on a map of the z band `band`: its far and near ends, and how
    much of the near end is the cave lift (art/depth.wesl cave_lift), which only lifted cave statics reach."""
    land_low, land_high = band[0] * UO_Z_TO_WORLD, band[1] * UO_Z_TO_WORLD
    right, up, back = follow_basis()
    tan_half = np.tan(PERSPECTIVE_FOV / 2.0)
    half = (tan_half * WINDOW[0] / WINDOW[1], tan_half / LENS_STRETCH)
    camera_view_z = float(np.dot(axis, camera - origin))
    high = land_high + TALLEST_SPRITE_WORLD
    # depth.rs logical_height_reach.
    reach = max((max(-band[0], band[1]) + PRIORITY_Z_PAST_BAND) / STEPS, LOGICAL_HEIGHT_REACH) * abs(axis[1])
    far, near = np.inf, -np.inf
    for cx in (-1.0, 1.0):
        for cy in (-1.0, 1.0):
            ray = cx * half[0] * right + cy * half[1] * up - back
            to = sorted([(land_low - camera[1]) / ray[1], (high - camera[1]) / ray[1]])
            first, last = max(float(PERSPECTIVE_NEAR), to[0]), to[1]
            if first > last:
                continue
            for depth in (first, last):
                real = camera_view_z - depth
                logical = real - (camera[1] + depth * ray[1]) * axis[1]
                far = min(far, real, logical - reach)
                near = max(near, real, logical + reach)
    # mesh_material.rs cave_lift_z: the band's span.
    lift = (band[1] - band[0] + 1) * UO_Z_TO_WORLD / max(abs(axis[1]), CAVE_LIFT_MIN_VIEW_RISE)
    return far - LOGICAL_POINT_MARGIN, near + lift + LOGICAL_POINT_MARGIN, lift


def fit(camera, axis, origin, player, far, near):
    """PerspectiveView::fit in f32: the map (scale, offset) and the lens's row (constant, numerator)."""
    camera_view_z = F(np.dot(axis, camera - origin))
    focus_depth = F(max(min(max(np.dot(axis, camera - player), camera_view_z - near), camera_view_z - far),
                        PERSPECTIVE_NEAR))
    width = F(near - far)
    focus_view_z = camera_view_z - focus_depth
    behind_focus = max(focus_view_z - F(far), focus_depth)
    top = F(2.0 ** np.floor(np.log2(min(1.0, float(PERSPECTIVE_NEAR * width / (focus_depth * behind_focus))))))
    scale = top / width
    offset = -F(far) * scale
    tangent = scale * (camera_view_z - F(2.0) * focus_depth) + offset
    if tangent <= 0:
        row = (tangent, scale * focus_depth * focus_depth)
    else:
        row = (F(0.0), (scale * focus_view_z + offset) * focus_depth)
    return scale, offset, top, row


def analyse(zoom, focus, player_z, fma, mode, band):
    span = band[1] - band[0] + 1
    rows = int(np.ceil(WINDOW[1] / 2.0 / PX_PER_ROW * zoom * 1.5 + PX_PER_Z * span / PX_PER_ROW)) + 2
    distance = orbit_distance(zoom)
    player = np.array([focus[0] + CAMERA_FRACTION, player_z * UO_Z_TO_WORLD, focus[1] + CAMERA_FRACTION])
    axis64 = np.ones(3) / SQRT3
    camera = fl(fl(player) + fl(axis64 * distance))
    axis = fl(axis64)
    origin = fl(camera - np.round(fl(axis * fl(camera[1] * ORIGIN_RISE))))
    need = needed_range(camera.astype(np.float64), axis.astype(np.float64), origin.astype(np.float64), band)
    pz_low, pz_high = band[0] - PRIORITY_Z_UNDER_BAND, band[1] + PRIORITY_Z_OVER_BAND
    pz = np.unique(np.concatenate([np.round(np.linspace(pz_low, pz_high, PZ_SAMPLES)), [-2.0, 0.0, 1.0]]))
    r = np.unique(np.round(np.linspace(-rows, rows, min(2 * rows + 1, ROW_SAMPLES))))
    cx = np.floor(focus[0]) + np.floor(r / 2.0)
    cy = np.floor(focus[1]) + r - np.floor(r / 2.0)
    X, P, T = np.meshgrid(cx, pz, np.arange(TIE_LEVELS), indexing='ij')
    Y, _, _ = np.meshgrid(cy, pz, np.arange(TIE_LEVELS), indexing='ij')
    height = height_steps(P, T, fma)
    # The logical points the camera can show: inside the needed range short of its margins and the cave lift (depth.rs's
    # tests check that every point the view shows is inside the range).
    u = ((X - origin[0]) + (height / STEPS - origin[1]) + (Y - origin[2])) / SQRT3
    visible = np.all((u >= need[0] + LOGICAL_POINT_MARGIN) & (u <= need[1] - need[2] - LOGICAL_POINT_MARGIN), axis=2)
    info = ''
    level_view_z = F(axis[1] / (TIE_LEVELS * STEPS))
    if mode == 'today':
        d = depth_of(view_z(X, Y, height, STEPS, camera, axis, fma), (F(0.0), PERSPECTIVE_NEAR, F(-1.0), F(0.0)), fma)

        def depth_distance(a, b):
            # The view z of a depth through the infinite projection: near / -depth.
            return np.abs(fl(PERSPECTIVE_NEAR / b) - fl(PERSPECTIVE_NEAR / a))
    else:
        pad = RANGE_SLACK * (need[1] - need[0])
        far, near = need[0] - pad, need[1] + pad
        scale, offset, top, row = fit(camera, axis, origin, fl(player), far, near)
        u32 = view_z(X, Y, height, STEPS, origin, axis, fma)
        if fma:
            d = (np.float64(scale) * u32.astype(np.float64) + np.float64(offset)).astype(np.float32)
        else:
            d = (fl(scale * u32) + offset).astype(np.float32)
        level = (1.0 / (TIE_LEVELS * STEPS) / SQRT3) * float(scale) / float(np.spacing(F(top * 0.75)))
        info = (near - far, level, float(row[1] / (1.0 - row[0])), float(row[0]))

        def depth_distance(a, b):
            # art/depth.wesl depth_view_z_distance.
            return fl(np.abs(fl(a - b)) / scale)
    d = d[visible]
    a = d[:, :-1].ravel()
    b = d[:, 1:].ravel()
    sep = (b.astype(np.float64) - a.astype(np.float64)) / np.spacing(np.maximum(a, b)).astype(np.float64)
    within = depth_distance(a, b) <= fl(LIGHT_SCENE_TOLERANCE_LEVELS * level_view_z)
    return float(sep.min()), float(np.mean(sep == 0)), float(np.mean(sep < 0)), info, float(np.mean(within))


def main():
    band = (int(sys.argv[1]), int(sys.argv[2])) if len(sys.argv) == 3 else CLIENT_FILES_BAND
    print(f'z band {band[0]}..{band[1]}')
    focuses = {'origin': (100.0, 100.0), 'Britain': (1496.0, 1628.0), 'far corner': (7100.0, 4050.0)}
    print('| depth | zoom | min sep, ulps | collisions | inversions | within the light tolerance | range width '
          '| 1 level, ulps | near plane |')
    print('|---|---:|---:|---:|---:|---:|---:|---:|---:|')
    for mode in ('today', 'fix'):
        for zoom in (0.25, 1.0, 4.0, 10.0, 20.0, 50.0):
            worst = None
            for focus in focuses.values():
                # The lowest a walker stands, the middle and the highest.
                for player_z in (band[0] + 1.0, 0.0, float(band[1])):
                    for fma in (False, True):
                        res = analyse(zoom, focus, player_z, fma, mode, band)
                        if worst is None or res[1] + res[2] + res[4] > worst[1] + worst[2] + worst[4] \
                                or res[0] < worst[0]:
                            worst = res
            extra = '| | | |' if not worst[3] else f'| {worst[3][0]:.0f} | {worst[3][1]:.1f} | {worst[3][2]:.3f} |'
            print(f'| {mode} | {zoom:g} | {worst[0]:.0f} | {100 * worst[1]:.2f} % | {100 * worst[2]:.2f} % '
                  f'| {100 * worst[4]:.2f} % {extra}')


if __name__ == '__main__':
    main()
