"""Normals per clip: writes cache/<clip>.npz with, per view and slot, hull and inflated normals in camera axes and hull points."""
import sys
from concurrent.futures import ProcessPoolExecutor
import numpy as np
from common import *
from geom import *
from synth import PITCH, estimate

CACHE = Path(__file__).parent / 'cache'
SIGMA = 2.0


def picks(n, want):
    return sorted(set(np.linspace(0, n - 1, min(n, want)).round().astype(int).tolist()))


def geometry(clip, want=3):
    p = CACHE / f'{clip}.npz'
    c = load_clip(clip)
    n = min(len(c[v]) for v in VIEWS)
    ks = picks(n, want)
    if p.exists():
        z = np.load(p)
        if z['ks'].tolist() == ks:
            return c, ks, z
    out = {'ks': np.array(ks)}
    pitch = PITCH[clip[:2]]
    for k in ks:
        sils = {v: (c[v][k][1][..., 3] >= 128, c[v][k][2]) for v in VIEWS}
        E = estimate(sils, pitch, SIGMA)
        for v in VIEWS:
            e = E[v]
            out[f'{v}_{k}_hit'] = e['hit']
            for q in ('P', 'hull', 'infl', 'mix'):
                out[f'{v}_{k}_{q}'] = e[q].astype(np.float32)
    CACHE.mkdir(exist_ok=True)
    np.savez(p, **out)
    return c, ks, np.load(p)


def job(clip):
    c, ks, z = geometry(clip)
    a, h, tot = [], 0, 0
    for k in ks:
        for v in VIEWS:
            hit = z[f'{v}_{k}_hit']; m = c[v][k][1][..., 3] >= 128
            d = np.degrees(np.arccos(np.clip((z[f'{v}_{k}_hull'] * z[f'{v}_{k}_infl']).sum(-1), -1, 1)))
            a.append(d[hit]); h += hit.sum(); tot += m.sum()
    a = np.concatenate(a)
    return clip, ks, h / tot, np.median(a), np.percentile(a, 90)

if __name__ == '__main__':
    names = sys.argv[1].split(',') if len(sys.argv) > 1 else DEV
    clips = [g(f, n) for f in ('ec', 'cc') for n in names for g in (stand, walk)]
    with ProcessPoolExecutor(4) as ex:
        for clip, ks, h, med, p90 in ex.map(job, clips):
            print(f'{clip:20s} slots {ks} hull covers {100 * h:.1f}% of the body; hull against inflation: median {med:.1f}, p90 {p90:.1f} deg')
