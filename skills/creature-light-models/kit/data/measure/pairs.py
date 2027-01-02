"""Per clip: which texels of two facings show the same body point, and which texels lie on a limb's edge, from the silhouettes alone.
Writes pairs/<clip>.npz: pairs int16 [n, 7] = slot index, facing, y, x, other facing, y, x; limb int16 [m, 4] = slot index, facing, y, x."""
import sys
from concurrent.futures import ProcessPoolExecutor
import numpy as np
from common import *
from geom import *
from synth import PITCH, estimate
from geocache import picks

OUT = Path(__file__).parent / 'pairs'
SLOTS = 3
NEAR = 3.0            # texels between the two facings' hull points
FACE = 0.3            # least cosine to the viewer in both facings
LIMIT = 40000
STEP_IN_DEPTH = 0.06  # of the body height: a jump in depth that counts as a limb's edge


def build(clip):
    c = load_clip(clip)
    ks = picks(min(len(c[v]) for v in VIEWS), SLOTS)
    pitch = PITCH[clip[:2]]
    P, E, ious = [], [], []
    H = np.median([c[v][k][1].shape[0] for v in VIEWS for k in ks])
    for k in ks:
        sils = {v: (c[v][k][1][..., 3] >= 128, c[v][k][2]) for v in VIEWS}
        G = estimate(sils, pitch, 2.0)
        ok = {v: interior(c[v][k][1], 2.5) & G[v]['hit'] for v in VIEWS}
        ious += [G[v]['hit'].sum() / sils[v][0].sum() for v in VIEWS]
        for i, v in enumerate(VIEWS):
            f = axes_of(v, pitch)[2]
            d = np.where(G[v]['hit'], G[v]['P'] @ f, np.nan)
            jump = ndimage.maximum_filter(np.nan_to_num(d, nan=-1e6), 3) - ndimage.minimum_filter(np.nan_to_num(d, nan=1e6), 3)
            e = ok[v] & (jump > STEP_IN_DEPTH * H) & (jump < 1e5)
            ys, xs = np.nonzero(e); E.append(np.stack((np.full(len(ys), k), np.full(len(ys), v), ys, xs), 1))
            ys, xs = np.nonzero(ok[v]); p = G[v]['P'][ys, xs]; nw = to_world(G[v]['mix'][ys, xs], v, pitch)
            for w in VIEWS[i + 1:]:
                r, u, fw = axes_of(w, pitch); m2, p2 = sils[w]
                x = np.floor(p @ r + p2[0]).astype(int); y = np.floor(-(p @ u) + p2[1]).astype(int)
                g = (x >= 0) & (y >= 0) & (x < m2.shape[1]) & (y < m2.shape[0])
                g[g] &= ok[w][y[g], x[g]]
                j = np.nonzero(g)[0]
                n1 = nw[j] + to_world(G[w]['mix'][y[j], x[j]], w, pitch)
                n1 /= np.maximum(np.linalg.norm(n1, axis=1, keepdims=True), 1e-9)
                good = (np.linalg.norm(p[j] - G[w]['P'][y[j], x[j]], axis=1) < NEAR) & (to_camera(n1, v, pitch)[:, 2] > FACE) & (to_camera(n1, w, pitch)[:, 2] > FACE)
                j = j[good]
                P.append(np.stack((np.full(len(j), k), np.full(len(j), v), ys[j], xs[j], np.full(len(j), w), y[j], x[j]), 1))
    P = np.concatenate(P).astype(np.int16); E = np.concatenate(E).astype(np.int16)
    if len(P) > LIMIT: P = P[np.sort(np.random.default_rng(0).choice(len(P), LIMIT, replace=False))]
    OUT.mkdir(exist_ok=True)
    np.savez_compressed(OUT / f'{clip}.npz', ks=np.array(ks), pairs=P, limb=E)
    return clip, len(P), len(E), float(np.mean(ious))

if __name__ == '__main__':
    clips = [g(f, n) for f in ('ec', 'cc') for n in ALL for g in (stand, walk)]
    with ProcessPoolExecutor(4) as ex:
        for r in ex.map(build, clips): print('%-18s pairs %6d limb-edge texels %5d hull covers %.3f' % r, flush=True)
