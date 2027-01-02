"""Fit b = albedo * (A + D * max(n.l, 0)) in linear light on interior texels. A + D = 1 (the albedo takes the scale)."""
import sys, json
from concurrent.futures import ProcessPoolExecutor
import numpy as np
from scipy.cluster.vq import kmeans2
from common import *
from geom import *
from geocache import geometry
from synth import PITCH, BODIES, truth, estimate, unit

MARGIN = 2.5          # texels cut from the silhouette: outline and antialiased rim
BLUR = 1.0
SHARE = np.array([0.02, 0.05, 0.1, 0.15, 0.2, 0.25, 0.3, 0.35, 0.4, 0.45, 0.5, 0.55, 0.6, 0.65, 0.7, 0.75, 0.8, 0.85, 0.9, 0.95, 1.0])   # diffuse share D
MAXN = 24000


def dirs(n=700):
    i = np.arange(n) + 0.5
    ph = np.arccos(1 - 2 * i / n); th = np.pi * (1 + 5 ** 0.5) * i
    return np.stack((np.cos(th) * np.sin(ph), np.sin(th) * np.sin(ph), np.cos(ph)), -1)

DIRS = dirs()


def samples(clip, which='mix'):
    c, ks, z = geometry(clip)
    col, nc, vw, P, hgt, clipd = [], [], [], [], [], []
    for k in ks:
        for v in VIEWS:
            im = c[v][k][1]
            m = interior(im, MARGIN) & z[f'{v}_{k}_hit']
            lin = nblur(linear(im[..., :3]), im[..., 3] >= SOLID_ALPHA, BLUR)
            col.append(lin[m]); nc.append(z[f'{v}_{k}_{which}'][m]); vw.append(np.full(m.sum(), v))
            clipd.append((im[..., :3].max(-1) >= 250)[m]); P.append(z[f'{v}_{k}_P'][m])
    return dict(col=np.concatenate(col), n=np.concatenate(nc).astype(float), v=np.concatenate(vw), clip=np.concatenate(clipd), P=np.concatenate(P))


def thin(S, seed=0):
    n = len(S['v'])
    if n > MAXN:
        i = np.random.default_rng(seed).choice(n, MAXN, replace=False)
        S = {k: q[i] for k, q in S.items()}
    return S


def paints(col, k):
    """Paint classes from chromaticity only (r/(r+g+b), g/(r+g+b)), never from brightness."""
    if k == 1:
        return np.zeros(len(col), int)
    s = col.sum(1, keepdims=True) + 0.01
    x = (col / s)[:, :2]
    np.random.seed(0)
    _, lab_ = kmeans2(x, k, minit='++', seed=0, iter=30)
    return lab_


def solve(b, sh, cl, K):
    """Best albedo per class for shading sh; returns residual sum and albedos."""
    num = np.bincount(cl, b * sh, K); den = np.bincount(cl, sh * sh, K)
    r = num / np.maximum(den, 1e-12)
    return (b * b).sum() - (num * r).sum(), r


def fit(b, n, cl, K, refine=True):
    best = (np.inf,)
    for l in DIRS:
        s = np.maximum(n @ l, 0)
        for d in SHARE[::3]:
            e, r = solve(b, 1 - d + d * s, cl, K)
            if e < best[0]: best = (e, l, d, r)
    if refine:
        rng = np.random.default_rng(1); step = 0.12
        for it in range(240):
            l = unit(best[1] + rng.normal(0, step, 3)); d = float(np.clip(best[2] + rng.normal(0, step), 0, 1))
            e, r = solve(b, 1 - d + d * np.maximum(n @ l, 0), cl, K)
            if e < best[0]: best = (e, l, d, r)
            if it % 40 == 39: step *= 0.6
    return best


def sh2(n):
    x, y, z = n.T
    return np.stack((np.ones_like(x), x, y, z, x * y, y * z, x * z, x * x - y * y, 3 * z * z - 1), -1)


def r2(e, b):
    return 1 - e / ((b - b.mean()) ** 2).sum()


def world(n, v, pitch):
    out = np.zeros_like(n)
    for w in VIEWS:
        i = v == w
        out[i] = to_world(n[i], w, pitch)
    return out


def azel(l):
    """Direction towards the light in camera axes: azimuth from the viewer (positive = screen right), elevation on the screen."""
    return float(np.degrees(np.arctan2(l[0], l[2]))), float(np.degrees(np.arcsin(np.clip(l[1], -1, 1))))


def analyse(b, n, v, cl, K, pitch):
    out = {}
    base = ((b - b.mean()) ** 2).sum()
    mu = np.bincount(cl, b, K) / np.maximum(np.bincount(cl, minlength=K), 1)
    out['paint'] = 1 - ((b - mu[cl]) ** 2).sum() / base
    one = np.zeros(len(b), int)
    e, l, d, r = fit(b, n, one, 1); out['light_only'] = r2(e, b)
    e, l, d, r = fit(b, n, cl, K); out['cam'] = r2(e, b); out['cam_l'] = l.tolist(); out['cam_D'] = d
    nw = world(n, v, pitch)
    e, lw, dw, rw = fit(b, nw, cl, K); out['body'] = r2(e, b); out['body_l'] = lw.tolist(); out['body_D'] = dw
    # any light that depends on the normal only: second order harmonics times a class albedo (upper bound, camera axes)
    H = sh2(n); w = mu[cl][:, None] * H
    q, *_ = np.linalg.lstsq(w, b, rcond=None); out['any_cam'] = 1 - ((b - w @ q) ** 2).sum() / base
    out['per_view'] = {}
    for w_ in VIEWS:
        i = v == w_
        if i.sum() < 200: continue
        e, lv, dv, _ = fit(b[i], n[i], cl[i], K)
        out['per_view'][w_] = (*azel(lv), dv, lv.tolist())
    # hold one facing out
    hold = {}
    for w_ in VIEWS:
        i = v == w_; j = ~i
        if i.sum() < 200: continue
        mj = np.bincount(cl[j], b[j], K) / np.maximum(np.bincount(cl[j], minlength=K), 1)
        res = {'paint': ((b[i] - mj[cl[i]]) ** 2).sum()}
        for tag, nn in (('cam', n), ('body', nw)):
            e, lx, dx, rx = fit(b[j], nn[j], cl[j], K)
            res[tag] = ((b[i] - rx[cl[i]] * (1 - dx + dx * np.maximum(nn[i] @ lx, 0))) ** 2).sum()
        hold[w_] = {t: 1 - x / ((b[i] - b[i].mean()) ** 2).sum() for t, x in res.items()}
        hold[w_]['gain_cam'] = 1 - res['cam'] / res['paint']; hold[w_]['gain_body'] = 1 - res['body'] / res['paint']
    out['hold'] = hold
    return out


def job(a):
    clip, space, K, noclip = a
    if clip.startswith('synth'):
        _, fam, body, mode = clip.split(':')
        T = truth(body, PITCH[fam]); E = estimate({v: (T[v]['mask'], T[v]['piv']) for v in VIEWS}, PITCH[fam], 2.0)
        rng = np.random.default_rng(0); bs, ns, vs = [], [], []
        # true light: 30 degrees to the screen left, 55 up, ambient 0.35
        az, el = np.radians((-30, 55)); lt = np.array([np.sin(az) * np.cos(el), np.sin(el), np.cos(az) * np.cos(el)])
        lw = to_world(lt[None], 4, PITCH[fam])[0]
        for v in VIEWS:
            hit = (ndimage.distance_transform_edt(np.pad(T[v]['mask'], 1))[1:-1, 1:-1] > MARGIN) & E[v]['hit']
            nt = T[v]['n']; s = np.maximum(nt @ lt, 0) if mode == 'cam' else np.maximum(to_world(nt, v, PITCH[fam]) @ lw, 0)
            bs.append((0.35 + 0.65 * s)[hit]); ns.append(E[v]['mix'][hit]); vs.append(np.full(hit.sum(), v))
        b, n, v = map(np.concatenate, (bs, ns, vs)); cl = np.zeros(len(b), int); K = 1
        return clip, space, K, noclip, analyse(b * 0.5, n, v, cl, K, PITCH[fam])
    S = samples(clip)
    if noclip: S = {k: q[~S['clip']] for k, q in S.items()}
    S = thin(S)
    y = S['col'] @ LUMA
    b = y if space == 'lin' else encode(y) if space == 'enc' else lstar(y)
    cl = paints(S['col'], K)
    return clip, space, K, noclip, analyse(b, S['n'], S['v'], cl, K, PITCH[clip[:2]])


def show(r):
    clip, space, K, nc, o = r
    a, e = azel(np.array(o['cam_l'])); lw = np.array(o['body_l'])
    pv = ' '.join(f"{w}:{x[0]:+.0f}/{x[1]:+.0f}/{x[2]:.2f}" for w, x in o['per_view'].items())
    ho = ' '.join(f"{w}:{h['gain_cam']:+.2f}/{h['gain_body']:+.2f}" for w, h in o['hold'].items())
    print(f"{clip:22s} {space} K{K}{' noclip' if nc else ''} R2 paint {o['paint']:.2f} light {o['light_only']:.2f} both cam {o['cam']:.2f} body {o['body']:.2f} any {o['any_cam']:.2f}"
          f" | cam az {a:+.0f} el {e:+.0f} D {o['cam_D']:.2f} | body az {np.degrees(np.arctan2(lw[0], -lw[1])):+.0f} el {np.degrees(np.arcsin(lw[2])):+.0f} D {o['body_D']:.2f}\n      per view az/el/D {pv}\n      held-out gain over paint cam/body {ho}")

if __name__ == '__main__':
    jobs = [(f'synth:{f}:{b}:{m}', 'lin', 1, False) for f in ('ec', 'cc') for b in BODIES for m in ('cam', 'body')]
    clips = [g(f, n) for f in ('ec', 'cc') for n in DEV for g in (stand, walk)]
    jobs += [(c, 'lin', 1 if 'human' in c else 4, False) for c in clips]
    with ProcessPoolExecutor(4) as ex:
        out = []
        for r in ex.map(job, jobs):
            show(r); out.append(r)
    json.dump(out, open('light.json', 'w'))
