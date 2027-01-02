"""Deliberately bad (and one deliberately simple good) results, to prove that score.py tells them apart. python badresults.py KIND CLIP... -> test/KIND"""
import sys, shutil
import numpy as np
from common import *
from measures import *

OUT = Path(__file__).parent / 'test'

def save(kind, clip, png, im):
    p = OUT / kind / clip / png; p.parent.mkdir(parents=True, exist_ok=True); Image.fromarray(im).save(p)

def write_out(kind, clip):
    m = json.loads((FRAMES / clip / 'manifest.json').read_text()); rng = np.random.default_rng(3)
    c = load_clip(clip); H = body_height(c)
    if kind == 'delight':
        from synth import PITCH, estimate      # the family's fitted light divided out, with the rough normals of this very pose
        fam = clip[:2]; o_ = next(d for f, kw, sp, d in json.load(open(Path(__file__).parent / 'pooled.json')) if f == fam and not kw and sp == 'lin')
        L_, D_ = np.array(o_['l']), o_['D']
        N_ = []
        for k in range(min(len(c[v]) for v in VIEWS)):
            E = estimate({v: (c[v][k][1][..., 3] >= 128, c[v][k][2]) for v in VIEWS}, PITCH[fam], 2.0); N_.append({v: E[v]['mix'] for v in VIEWS})
    for vi, v in enumerate(m['views']):
        slots = [s for s in v['slots'] if s['status'] == 'present']
        for t, (s, (_, im, piv)) in enumerate(zip(slots, c[v['direction']])):
            lin = linear(im[..., :3]); solid = im[..., 3] >= SOLID_ALPHA; a = im[..., 3].copy()
            if kind == 'same': o = lin
            elif kind == 'gain': o = lin * 0.7
            elif kind == 'blur': o = nblur(lin, im[..., 3] / 255.0, 1.2)
            elif kind == 'flicker': o = lin * np.exp(rng.normal(0, 0.08))
            elif kind == 'patchflicker':   # a smooth gain field drawn anew for every frame
                f = ndimage.gaussian_filter(rng.normal(size=a.shape), H / 10, mode='reflect'); o = lin * np.exp(0.15 * f / f.std())[..., None]
            elif kind == 'facinggain': o = lin * np.exp((0.25, -0.25, 0.25, -0.25, 0.25)[vi])
            elif kind == 'alpha': o = lin; a[::7, ::5] = np.where(a[::7, ::5] > 0, a[::7, ::5] - 1, 0)
            elif kind == 'grey': o = np.repeat((lin @ LUMA)[..., None], 3, -1)
            elif kind == 'flat':      # local mean brightness forced to the clip's: even, but by blurring the light only
                Y = lin @ LUMA; g = np.median(Y[solid]) / np.maximum(nblur(Y, solid, H / 16), 0.01); o = lin * np.where(solid, g, 1)[..., None]
            elif kind == 'delight':
                s_ = 1 - D_ + D_ * np.maximum(N_[min(t, len(N_) - 1)][v['direction']] @ L_, 0); o = lin * (0.62 / s_)[..., None]
            elif kind == 'noise': o = lin * np.exp(rng.normal(0, 0.1, a.shape))[..., None]
            out = np.dstack((np.round(encode(o) * 255).astype(np.uint8), a)); out[a == 0, :3] = im[a == 0, :3]
            save(kind, clip, s['png'], out)

if __name__ == '__main__':
    for clip in sys.argv[2:]: write_out(sys.argv[1], clip)
