#!/usr/bin/env python3
"""The shade against the truth set, from what depth/run.py --truth --keep stored.

    python depth/score.py truth                                      tuning bodies, walk, facings 4 and 5
    python depth/score.py truth --judging --threshold 0.35 0.5       the six judging bodies, when the settings are fixed

Two lines for each threshold: every frame by itself, and steady (the neighbours' say included).
line P R F   of the lines drawn, the share on a true part edge; of the true part edges, the share found; both in one number
blink        of the true edges that last from a frame to the next, the share drawn in only one of the two
shade P R F  the same for the amount of shade, against the shade that the true depth gives
flick        change of the shade from frame to frame on the same skin, divided by the mean shade. The shade of the true depth has .52, because limbs do move
Bodies are added up, not averaged: one with few edges counts for little. The truth is depth/truth/BODY.npz: part (edge of a body part, gap of 3 texels of depth or more), fold (smaller ones, not asked for), depth, and rest (the place of each texel on the resting body)."""
import os
for v in ('OMP_NUM_THREADS', 'OPENBLAS_NUM_THREADS'): os.environ.setdefault(v, '1')
import argparse, sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path
HERE = Path(__file__).resolve().parent; sys.path[:0] = [str(HERE), str(HERE.parent)]
import numpy as np
from scipy import ndimage
from scipy.spatial import cKDTree
from kitlib import JUDGING, TRUTH, TUNING, WORK, load_clip, wait_if_paused
import shade as SH

TRUE_STEP = .06                                  # step of the true depth from which its shade is full
SAME = 1.5                                       # two texels show the same skin when their places on the resting body are this close


def near(m): return ndimage.binary_dilation(m, np.ones((3, 3), bool))
def over(a, b): return a / max(b, 1e-9)
def f1(p, r): return 2 * p * r / max(p + r, 1e-9)


def true_motion(f, g, rf, rg, mf, mg):
    """Where the texels of frame f went in frame g, and which of them are seen there, from the places on the resting body"""
    q = np.argwhere(np.isfinite(rg[..., 0]) & mg); m = np.isfinite(rf[..., 0]) & mf; p = np.argwhere(m); d, i = cKDTree(rg[tuple(q.T)]).query(rf[m], k=6); w = (d < 3) / (d + .05) ** 2; seen = d[:, 0] < SAME; mv = ((q[i] * w[..., None]).sum(1) / np.maximum(w.sum(1), 1e-9)[:, None] - g.pivot[::-1]) - (p - f.pivot[::-1])
    if seen.any() and not seen.all(): mv[~seen] = mv[seen][cKDTree(rf[m][seen]).query(rf[m][~seen])[1]]
    out = np.full(m.shape + (2,), np.nan); out[m] = mv[:, ::-1]; s = np.zeros(m.shape, bool); s[m] = seen; return out, s


def body(job):
    tag, b, act, views, ts = job; T = np.load(HERE / 'truth' / f'{b}.npz'); C = load_clip(f'ec-{b}-{act}', TRUTH / 'frames'); R = {(t, s): np.zeros(13) for t in ts for s in (0, 1)}
    for v in views:
        wait_if_paused(); F = C[v]; n = len(F); p = WORK / 'shade' / tag / f'ec-{b}-{act}' / f'view-{v}.npz'
        if not p.exists(): raise SystemExit(f'{p} is missing: python depth/run.py --truth --keep --tag {tag}')
        Z = np.load(p); D = [Z[f'depth{f.slot}'] for f in F]; M = [(Z[f'next{f.slot}'], Z[f'prev{f.slot}']) for f in F]; part, fold, dep, rest = ([T[f'{act}-{v}-{f.slot}.{k}'] for f in F] for k in ('part', 'fold', 'depth', 'rest')); m = [SH.solid(f.im) for f in F]; ok = [SH.inner(q) for q in m]
        true = [np.where(np.isfinite(d), -d.astype(float), np.nanmin(-d[q])) for d, q in zip(dep, m)]; ranged = [(d - np.percentile(d[q], 1)) / np.ptp(np.percentile(d[q], (1, 99))) for d, q in zip(true, m)]; want = []
        for d, q, o in zip(ranged, m, ok): s, g = SH.strength(d, q); want.append(SH.behind(d, q, s, g, TRUE_STEP / (2 * SH.STEP), o)[1])
        mv = [true_motion(F[i], F[(i + 1) % n], rest[i].astype(float), rest[(i + 1) % n].astype(float), m[i], m[(i + 1) % n]) for i in range(n)]; c = SH.Clip(F, [], True)
        for t, steady in R:
            r = SH.shade(F, D, M if steady else None, True, t); q = R[t, steady]
            for i, (l, z) in enumerate(r):
                j = (i + 1) % n; l = l & ok[i]; e = part[i] & ok[i]; q[:4] += (l.sum(), (l & near(part[i])).sum(), e.sum(), (e & near(l)).sum())
                at = lambda x: np.nan_to_num(c.sample(x, i, j, np.nan_to_num(mv[i][0], nan=-99), 0)) > .5; u = mv[i][1] & ok[i]; last = part[i] & u & at(near(part[j])) & at(ok[j]); x, y = near(l)[last], at(near(r[j][0] & ok[j]))[last]; q[4:6] += ((x ^ y).sum(), last.sum())
                w = np.nan_to_num(c.sample(r[j][1], i, j, np.nan_to_num(mv[i][0], nan=-99), 1)); u &= at(ok[j]); o = ok[i]; q[6:] += (np.abs(z - w)[u].sum(), ((z + w) / 2)[u].sum(), np.minimum(z, ndimage.maximum_filter(want[i], 3))[o].sum(), z[o].sum(), np.minimum(want[i], ndimage.maximum_filter(z, 3))[o].sum(), want[i][o].sum(), o.sum())
    return R


if __name__ == '__main__':
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter); ap.add_argument('tag'); ap.add_argument('--judging', action='store_true'); ap.add_argument('--act', default='22', choices=('22', '25')); ap.add_argument('--views', type=int, nargs='+', default=[4, 5]); ap.add_argument('--threshold', type=float, nargs='+', default=[SH.THRESHOLD]); ap.add_argument('--jobs', type=int, default=3); a = ap.parse_args(); B = JUDGING if a.judging else TUNING
    with ProcessPoolExecutor(a.jobs) as ex: R = list(ex.map(body, [(a.tag, b, a.act, a.views, a.threshold) for b in B]))
    print(f'{a.tag}: {" ".join(B)}; {"walk" if a.act == "22" else "stand"}, facings {" ".join(map(str, a.views))}'); print(f'{"":26s}line  P    R    F   blink   shade  P    R    F   flick   share of the body drawn on')
    for t in a.threshold:
        for s in (0, 1):
            q = sum(r[t, s] for r in R); P, Rc, p, c = over(q[1], q[0]), over(q[3], q[2]), over(q[8], q[9]), over(q[10], q[11]); print(f'threshold {t:<4g} {("by itself", "steady")[s]:10s}     {P:.2f} {Rc:.2f} {f1(P, Rc):.2f}   {over(q[4], q[5]):.2f}         {p:.2f} {c:.2f} {f1(p, c):.2f}   {over(q[6], q[7]):.2f}   {100 * over(q[0], q[12]):.1f} %', flush=True)
