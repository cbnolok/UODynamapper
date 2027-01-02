"""Camera pitch per clip: the hull of the five silhouettes must project back onto them. True orthographic pixels."""
import sys, json
from concurrent.futures import ProcessPoolExecutor
import numpy as np
from common import *
from geom import *

def score(args):
    fam, name, pitch, sign = args
    res = []
    clip = load_clip(stand(fam, name))
    W = load_clip(walk(fam, name))
    for c, slots in ((clip, (0,)), (W, (0, 4))):
        for k in slots:
            if any(k >= len(c[v]) for v in VIEWS): continue
            sils = {v: (c[v][k][1][..., 3] >= 128, c[v][k][2]) for v in VIEWS}
            f, o, st = hull(sils, pitch, sign, step=1.5)
            occ = f < 0
            pts = np.argwhere(occ) * st + o
            ious = []
            for v in VIEWS:
                m, p = sils[v]
                r, u, _ = axes_of(v, pitch, sign)
                x = np.floor(pts @ r + p[0]).astype(int); y = np.floor(-(pts @ u) + p[1]).astype(int)
                ok = (x >= 0) & (y >= 0) & (x < m.shape[1]) & (y < m.shape[0])
                q = np.zeros(m.shape, bool); q[y[ok], x[ok]] = True
                q = ndimage.binary_closing(np.pad(q, 2), iterations=1)[2:-2, 2:-2]
                ious.append((q & m).sum() / (q | m).sum())
            res.append(np.mean(ious))
    return fam, name, pitch, sign, float(np.mean(res))

if __name__ == '__main__':
    jobs = [(f, n, p, s) for f in ('ec', 'cc') for n in ALL for p in range(10, 66, 5) for s in (1, -1)]
    with ProcessPoolExecutor(4) as ex:
        out = list(ex.map(score, jobs, chunksize=4))
    T = {}
    for f, n, p, s, v in out: T.setdefault((f, n, s), {})[p] = v
    for k, d in sorted(T.items()):
        b = max(d, key=d.get)
        print(k, 'best', b, ' '.join(f'{p}:{v:.3f}' for p, v in d.items()))
    json.dump([list(o) for o in out], open('pitch.json', 'w'))
