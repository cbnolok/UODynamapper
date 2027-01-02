"""Known bodies (capsules and ellipsoids) seen by the two cameras: how wrong are the normals, and what does that do to a light fit?"""
import numpy as np
from common import *
from geom import *

PITCH = {'ec': 45.0, 'cc': 26.6}


def capsule(P, a, b, ra, rb):
    a, b = np.array(a, float), np.array(b, float); ab = b - a
    t = np.clip(((P - a) @ ab) / (ab @ ab), 0, 1)
    return np.linalg.norm(P - a - t[..., None] * ab, axis=-1) - (ra + (rb - ra) * t)


def ellipsoid(P, c, r):
    c, r = np.array(c, float), np.array(r, float)
    q = np.linalg.norm((P - c) / r, axis=-1)
    return (q - 1) * r.min()


def human(P, s):
    p = P / s
    parts = [ellipsoid(p, (0, 0, 62), (13, 8, 16)), ellipsoid(p, (0, 0, 45), (10, 7.5, 9)), ellipsoid(p, (0, -1, 86), (6, 6.5, 8)),
             capsule(p, (12, 0, 72), (20, -2, 54), 4.5, 3.5), capsule(p, (20, -2, 54), (19, -12, 40), 3.5, 2.8),
             capsule(p, (-12, 0, 72), (-20, 2, 54), 4.5, 3.5), capsule(p, (-20, 2, 54), (-22, -6, 38), 3.5, 2.8),
             capsule(p, (6, 0, 42), (8, -8, 22), 6, 4.5), capsule(p, (8, -8, 22), (8, -3, 3), 4.5, 3),
             capsule(p, (-6, 0, 42), (-7, 3, 22), 6, 4.5), capsule(p, (-7, 3, 22), (-8, 8, 3), 4.5, 3)]
    return np.min(parts, 0) * s


def beast(P, s):
    p = P / s
    parts = [ellipsoid(p, (0, 4, 34), (11, 26, 12)), capsule(p, (0, -20, 38), (0, -34, 54), 7, 5), capsule(p, (0, -34, 54), (0, -46, 46), 5, 3),
             capsule(p, (7, -16, 28), (7, -18, 2), 4, 2.5), capsule(p, (-7, -16, 28), (-7, -8, 3), 4, 2.5),
             capsule(p, (7, 24, 28), (7, 28, 2), 4.5, 2.5), capsule(p, (-7, 24, 28), (-7, 18, 3), 4.5, 2.5), capsule(p, (0, 30, 40), (0, 38, 16), 2.5, 1.5)]
    return np.min(parts, 0) * s


def ogre(P, s):
    p = P / s
    parts = [ellipsoid(p, (0, 0, 55), (22, 17, 24)), ellipsoid(p, (0, -8, 84), (8, 9, 10)), ellipsoid(p, (0, 3, 72), (24, 12, 12)),
             capsule(p, (24, 0, 74), (34, -4, 50), 9, 7), capsule(p, (34, -4, 50), (32, -14, 34), 7, 5),
             capsule(p, (-24, 0, 74), (-34, 0, 50), 9, 7), capsule(p, (-34, 0, 50), (-33, -8, 32), 7, 5),
             capsule(p, (11, 0, 38), (14, -8, 20), 9, 7), capsule(p, (14, -8, 20), (15, -5, 3), 7, 5),
             capsule(p, (-11, 0, 38), (-13, 5, 20), 9, 7), capsule(p, (-13, 5, 20), (-14, 6, 3), 7, 5)]
    return np.min(parts, 0) * s

BODIES = {'human': (human, 0.8), 'beast': (beast, 1.3), 'ogre': (ogre, 1.1)}


def truth(body, pitch):
    fn, s = BODIES[body]
    lo, hi = np.array([-70., -70, -4]), np.array([70., 70, 110]); 
    ax = [np.arange(lo[i], hi[i] + 1) for i in range(3)]
    P = np.stack(np.meshgrid(*ax, indexing='ij'), -1)
    vol = np.stack([fn(P[i], s) for i in range(P.shape[0])]).astype(np.float32)
    grad = np.gradient(vol)
    out = {}
    for v in VIEWS:
        shape, piv = (190, 160), np.array([80., 130.])
        hit, pts, nw = raycast(vol, lo, 1.0, v, pitch, shape, piv, 1, grad)
        ys, xs = np.nonzero(hit); a, b, c, d = ys.min(), ys.max() + 1, xs.min(), xs.max() + 1
        sl = np.s_[a:b, c:d]
        out[v] = dict(mask=hit[sl], piv=piv - (c, a), P=pts[sl], n=to_camera(nw[sl], v, pitch))
    return out


def ang(a, b):
    return np.degrees(np.arccos(np.clip((a * b).sum(-1), -1, 1)))


def unit(n):
    return n / np.maximum(np.linalg.norm(n, axis=-1, keepdims=True), 1e-9)


def estimate(sils, pitch, sigma=1.5, infl=True):
    """Per view: hull normals, inflation normals and their mean, in camera axes; plus the hull's points."""
    f, o, st = hull(sils, pitch)
    vol, grad = smooth_volume(f, sigma)
    res = {}
    for v, (m, p) in sils.items():
        hit, P, nw = raycast(vol, o, st, v, pitch, m.shape, p, 1, grad)
        nh = to_camera(nw, v, pitch)
        ni, h = inflate(m)
        res[v] = dict(mask=m, piv=p, hit=hit & m, P=P, hull=nh, infl=ni, mix=unit(np.where(hit[..., None], nh + ni, ni)))
    return res

if __name__ == '__main__':
    for fam in ('ec', 'cc'):
        for body in BODIES:
            T = truth(body, PITCH[fam])
            sils = {v: (T[v]['mask'], T[v]['piv']) for v in VIEWS}
            size = max(m.shape[0] for m, _ in sils.values())
            line = f'{fam} {body} height {size}px: '
            for sg in (1.0, 2.0, 3.0):
                E = estimate(sils, PITCH[fam], sg)
                for k in ('hull', 'infl', 'mix') if sg == 1.0 else ('hull', 'mix'):
                    e = np.concatenate([ang(E[v][k], T[v]['n'])[E[v]['hit'] & T[v]['mask']] for v in VIEWS])
                    d = np.concatenate([(E[v][k] - T[v]['n'])[E[v]['hit'] & T[v]['mask']] for v in VIEWS])
                    t = np.concatenate([T[v]['n'][E[v]['hit'] & T[v]['mask']] for v in VIEWS])
                    ee = np.concatenate([E[v][k][E[v]['hit'] & T[v]['mask']] for v in VIEWS])
                    c = [np.corrcoef(ee[:, i], t[:, i])[0, 1] for i in range(3)]
                    line += f'\n   s{sg:.0f} {k}: median {np.median(e):.1f} p90 {np.percentile(e, 90):.1f} deg, corr x {c[0]:.2f} y {c[1]:.2f} z {c[2]:.2f}'
            line += f"\n   front texels only: median {np.median(ang(np.array([0, 0, 1.]), np.concatenate([T[v]['n'][T[v]['mask']] for v in VIEWS]))):.1f} (a normal that always faces the viewer)"
            print(line)
