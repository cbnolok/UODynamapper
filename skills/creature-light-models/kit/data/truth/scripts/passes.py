"""Reads one rendered EXR and mixes the lights. All maths in linear light; a texel is the alpha-weighted mean of its subpixels."""
import json
import numpy as np

LUMA = np.array((.2126, .7152, .0722))


def encode(x):
    x = np.clip(x, 0, 1); return np.where(x <= .0031308, x * 12.92, 1.055 * np.maximum(x, 1e-9) ** (1 / 2.4) - .055)


def linear(x):
    return np.where(x <= .04045, x / 12.92, ((x + .055) / 1.055) ** 2.4)


def down(x, n):
    h, w = x.shape[0] // n, x.shape[1] // n; return x.reshape(h, n, w, n, -1).mean((1, 3))


def read(path):
    """dict of maps at subpixels, divided by coverage: a, paint, n (x right, y up, z viewer), shine, sunE (matte), gloss, sunC, sky; and the json"""
    g = json.load(open(path[:-4] + '.json')); import OpenEXR; f = OpenEXR.File(path); d = {}
    for p in f.parts:
        for k, v in p.channels.items(): d[k.split('.')[1]] = np.nan_to_num(np.asarray(v.pixels, np.float32)); 
    a = np.clip(d['Combined'][..., 3], 0, 1); q = np.maximum(a, 1e-3)[..., None]; N = d['nrm'][..., :3] / q; B = np.array((g['right'], g['up'], g['back'])).T
    m = lambda k, i=0: np.maximum(d[k][..., i] / q[..., 0], 0)   # red: matte, green: gloss
    return dict(a=a, paint=np.maximum(d['paint'][..., :3] / q, 0), n=N @ B, shine=d['shine'] / q[..., 0], sunE=m('Combined_sunE'), gloss=m('Combined_sunE', 1), sunC=m('Combined_sunC'), sky=m('Combined_sky')), g


def texels(s, over, key, amb, exposure, spec, camb):
    """The finished texels: alpha, enhanced (linear, unclipped), albedo, normal, shade, gloss, classic, cshade"""
    a = s['a'][..., None]; W = lambda x: down((x if x.ndim == 3 else x[..., None]) * a, over); al = down(a, over); q = np.maximum(al, 1e-6)
    sh = exposure * (key * s['sunE'] + amb * s['sky']); gl = exposure * spec * s['shine'] * s['gloss']; cs = (1 - camb) * s['sunC'] + camb * s['sky']
    n = W(s['n']); n = n / np.maximum(np.linalg.norm(n, axis=-1, keepdims=True), 1e-6)
    return dict(alpha=al[..., 0], enhanced=W(s['paint'] * sh[..., None] + gl[..., None]) / q, albedo=W(s['paint']) / q, normal=n, shade=(W(sh) / q)[..., 0], gloss=(W(gl) / q)[..., 0], classic=W(s['paint'] * cs[..., None]) / q, cshade=(W(cs) / q)[..., 0])
