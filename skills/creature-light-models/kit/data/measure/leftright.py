"""No geometry at all: facings 3 (front) and 7 (back). Mirror the body about its axis and compare the brightness of left and right.
A light fixed to the camera keeps its side in both facings, one fixed to the body swaps it."""
import numpy as np
from common import *

def side(im, piv):
    m = interior(im, 2.0); y = luminance(im[..., :3])
    H, W = m.shape
    best = None
    solid = im[..., 3] >= 128
    for c2 in range(int(2 * piv[0]) - 12, int(2 * piv[0]) + 13):      # axis that mirrors the silhouette best
        x = np.arange(W); xm = c2 - 1 - x; ok = (xm >= 0) & (xm < W)
        if ok.sum() < 6: continue
        a, b = solid[:, x[ok]], solid[:, xm[ok]]
        i = (a & b).sum() / max((a | b).sum(), 1) - 0.002 * abs(c2 - 2 * piv[0])
        if best is None or i > best[0]: best = (i, c2)
    c2 = best[1]; x = np.arange(W); xm = c2 - 1 - x; ok = (xm >= 0) & (xm < W) & (x < xm)
    a = m[:, x[ok]] & m[:, xm[ok]]
    l, r = y[:, x[ok]][a], y[:, xm[ok]][a]
    return np.log(l.mean() / r.mean()), best[0]

for f in ('ec', 'cc'):
    A = []
    for n in ALL:
        row = []
        for g in (stand, walk):
            c = load_clip(g(f, n))
            for v in (3, 7):
                row.append(np.mean([side(im, p)[0] for _, im, p in c[v]]))
        A.append(row); print(f'{f} {n:10s} ln(left/right) stand front {row[0]:+.2f} back {row[1]:+.2f}  walk front {row[2]:+.2f} back {row[3]:+.2f}')
    A = np.array(A)
    print(f, 'mean', A.mean(0).round(3), 'left brighter in', (A > 0).sum(0), 'of', len(A), ' same side front and back: stand', int((A[:, 0] * A[:, 1] > 0).sum()), 'walk', int((A[:, 2] * A[:, 3] > 0).sum()),
          ' (front+back)/2', A.reshape(-1, 2).mean().round(3), '+-', (A.reshape(-1, 2).mean(1).std(ddof=1) / np.sqrt(len(A) * 2)).round(3), ' (front-back)/2', ((A[:, 0::2] - A[:, 1::2]) / 2).mean().round(3))
