"""Shared loading and colour helpers for the light measurements. Linear light unless a name says otherwise."""
import json, os
from pathlib import Path
import numpy as np
from PIL import Image
from scipy import ndimage

ROOT = Path(__file__).resolve().parents[1]        # the data folder
FRAMES = ROOT / 'frames'
VIEWS = (3, 4, 5, 6, 7)
SOLID_ALPHA = 250
GROUND = (96, 104, 72)
DEV = ['ogre', 'lizardman', 'horse', 'daemon', 'human']
HELD = ['orc', 'troll', 'ettin', 'lich', 'bear', 'wolf', 'cow', 'dragon', 'gargoyle4', 'wyrm', 'humanf']
ALL = DEV + HELD
PEOPLE = ('human', 'humanf')
ANIMALS = ('horse', 'bear', 'wolf', 'cow')
LUMA = np.array([0.2126, 0.7152, 0.0722])


def stand(family, name):
    if family == 'ec':
        return f'ec-{name}-25'
    return f"cc-{name}-{4 if name in PEOPLE else 2 if name in ANIMALS else 17}"


def walk(family, name):
    return f"{family}-{name}-{22 if family == 'ec' else 0}"


_T = np.arange(256) / 255.0
TO_LINEAR = np.where(_T <= 0.04045, _T / 12.92, ((_T + 0.055) / 1.055) ** 2.4)


def linear(rgb8):
    return TO_LINEAR[rgb8]


def encode(lin):
    lin = np.clip(lin, 0, 1)
    return np.where(lin <= 0.0031308, lin * 12.92, 1.055 * lin ** (1 / 2.4) - 0.055)


def luminance(rgb8):
    return linear(rgb8) @ LUMA


def lstar(y):
    y = np.asarray(y)
    return np.where(y > 216 / 24389, 116 * np.cbrt(y) - 16, y * 24389 / 27)


_M = np.array([[0.4124564, 0.3575761, 0.1804375], [0.2126729, 0.7151522, 0.0721750], [0.0193339, 0.1191920, 0.9503041]])
_W = _M.sum(axis=1)


def lab(lin):
    t = (lin @ _M.T) / _W
    f = np.where(t > 216 / 24389, np.cbrt(np.maximum(t, 0)), (t * 24389 / 27 + 16) / 116)
    return np.stack((116 * f[..., 1] - 16, 500 * (f[..., 0] - f[..., 1]), 200 * (f[..., 1] - f[..., 2])), -1)


def load_clip(clip, root=FRAMES):
    """{view: [(slot, rgba uint8, pivot xy)]}; the pivot is the ground anchor in pixel-edge crop coordinates."""
    d = Path(root) / clip
    m = json.loads((d / 'manifest.json').read_text())
    out = {}
    for v in m['views']:
        rows = []
        for s in v['slots']:
            if s['status'] != 'present':
                continue
            im = np.asarray(Image.open(d / s['png']).convert('RGBA'))
            piv = np.subtract(s['anchor_px'], v['offset_px']).astype(float)
            rows.append((s['slot'], im, piv))
        out[v['direction']] = rows
    return out


def nblur(x, w, sigma):
    """Normalized Gaussian blur of x (H,W[,C]) under weight w: no colour crosses the silhouette."""
    d = ndimage.gaussian_filter(w.astype(float), sigma, mode='constant')
    if x.ndim == 3:
        n = np.stack([ndimage.gaussian_filter(x[..., k] * w, sigma, mode='constant') for k in range(x.shape[2])], -1)
        return n / np.maximum(d, 1e-9)[..., None]
    return ndimage.gaussian_filter(x * w, sigma, mode='constant') / np.maximum(d, 1e-9)


def interior(rgba, margin):
    m = np.pad(rgba[..., 3] >= SOLID_ALPHA, 1)
    if margin <= 0:
        return m[1:-1, 1:-1]
    return (ndimage.distance_transform_edt(m) > margin)[1:-1, 1:-1]
