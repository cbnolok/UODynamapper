"""Same body point seen in two facings: its paint cancels in the ratio of brightness, so only a light fixed to the camera can change it.
Regress the difference of ln(brightness) on the difference of the two identifiable components of the normal
(screen right, and horizontal towards the viewer). The vertical part of a light is the same under both hypotheses."""
import sys, json
from concurrent.futures import ProcessPoolExecutor
import numpy as np
from common import *
from geom import *
from geocache import geometry
from synth import PITCH, BODIES, truth, estimate

NEAR = 3.0
FACE = 0.25


def pairs(get, ks, pitch):
    """get(v,k) -> logb, ok mask, camera normal, points, pivot. Returns arrays dlog, da (right), dq (towards viewer), dn (all)."""
    D, A, Q, N1, N2, PV = [], [], [], [], [], []
    for k in ks:
        G = {v: get(v, k) for v in VIEWS}
        for i, v in enumerate(VIEWS):
            lb, ok, n, P, piv = G[v]
            nw = to_world(n, v, pitch)
            ys, xs = np.nonzero(ok)
            for w in VIEWS[i + 1:]:
                lb2, ok2, n2, P2, piv2 = G[w]
                r, u, f = axes_of(w, pitch)
                p = P[ys, xs]
                x = np.floor(p @ r + piv2[0]).astype(int); y = np.floor(-(p @ u) + piv2[1]).astype(int)
                g = (x >= 0) & (y >= 0) & (x < ok2.shape[1]) & (y < ok2.shape[0])
                g[g] &= ok2[y[g], x[g]]
                a, b, x, y = ys[g], xs[g], x[g], y[g]
                g = (np.linalg.norm(P[a, b] - P2[y, x], axis=1) < NEAR)
                a, b, x, y = a[g], b[g], x[g], y[g]
                w1 = nw[a, b] + to_world(n2[y, x], w, pitch); w1 /= np.maximum(np.linalg.norm(w1, axis=1, keepdims=True), 1e-9)
                n1c, n2c = to_camera(w1, v, pitch), to_camera(w1, w, pitch)
                g = (n1c[:, 2] > FACE) & (n2c[:, 2] > FACE)
                D.append((lb[a, b] - lb2[y, x])[g]); N1.append(n1c[g]); N2.append(n2c[g]); PV.append(np.full(g.sum(), w - v))
    return map(np.concatenate, (D, N1, N2, PV))


def stats(D, N1, N2, PV, pitch, light=None):
    dn = N1 - N2
    b = np.radians(pitch)
    q = dn[:, 2] * np.cos(b) - dn[:, 1] * np.sin(b)          # horizontal, towards the viewer
    X = np.stack((dn[:, 0], q), 1)
    c, *_ = np.linalg.lstsq(X, D, rcond=None)
    r = 1 - ((D - X @ c) ** 2).sum() / (D ** 2).sum()
    out = dict(n=len(D), right=c[0], toward=c[1], r2=r, rms=float(np.sqrt((D ** 2).mean())))
    if light is not None:
        l, d = np.array(light[0]), light[1]
        s = lambda n: np.log(1 - d + d * np.maximum(n @ l, 0) + 0.02)
        p = s(N1) - s(N2)
        out['slope'] = float((p @ D) / (p @ p)); out['corr'] = float((p @ D) / np.sqrt((p @ p) * (D @ D)))
    return out


def job(a):
    clip, light = a
    if clip.startswith('synth'):
        _, fam, body, mode = clip.split(':'); pitch = PITCH[fam]
        T = truth(body, pitch); E = estimate({v: (T[v]['mask'], T[v]['piv']) for v in VIEWS}, pitch, 2.0)
        az, el = np.radians((-30, 55)); lt = np.array([np.sin(az) * np.cos(el), np.sin(el), np.cos(az) * np.cos(el)])
        lw = to_world(lt[None], 4, pitch)[0]
        def get(v, k):
            nt = T[v]['n']; s = np.maximum(nt @ lt, 0) if mode == 'cam' else np.maximum(to_world(nt, v, pitch) @ lw, 0)
            m = T[v]['mask']; b_ = nblur(0.35 + 0.65 * s, m, 1.5)
            ok = (ndimage.distance_transform_edt(np.pad(m, 1))[1:-1, 1:-1] > 2.5) & E[v]['hit']
            return np.log(np.maximum(b_, 1e-3)), ok, E[v]['mix'], E[v]['P'], T[v]['piv']
        ks = [0]; light = (lt, 0.65)
    else:
        pitch = PITCH[clip[:2]]
        c, ks, z = geometry(clip)
        def get(v, k):
            im = c[v][k][1]
            y = nblur(luminance(im[..., :3]), im[..., 3] >= SOLID_ALPHA, 1.5)
            return np.log(y + 0.005), interior(im, 2.5) & z[f'{v}_{k}_hit'], z[f'{v}_{k}_mix'], z[f'{v}_{k}_P'], c[v][k][2]
    D, N1, N2, PV = pairs(get, ks, pitch)
    return clip, stats(D, N1, N2, PV, pitch, light)

if __name__ == '__main__':
    L = {r[0]: (r[4]['cam_l'], r[4]['cam_D']) for r in json.load(open('light.json'))}
    jobs = [(f'synth:{f}:{b}:{m}', None) for f in ('ec', 'cc') for b in BODIES for m in ('cam', 'body')]
    jobs += [(g(f, n), L[g(f, n)]) for f in ('ec', 'cc') for n in DEV for g in (stand, walk)]
    with ProcessPoolExecutor(4) as ex:
        for clip, s in ex.map(job, jobs):
            print(f"{clip:22s} pairs {s['n']:6d} rms dln {s['rms']:.2f} | light right {s['right']:+.2f} towards viewer {s['toward']:+.2f} R2 {s['r2']:.2f} | against the fitted camera light: slope {s['slope']:+.2f} corr {s['corr']:+.2f}")
