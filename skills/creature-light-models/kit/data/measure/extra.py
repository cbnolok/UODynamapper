"""Outline, fine against slow contrast, and what 'same' reads on known bodies."""
import json
from common import *
from measures import *
from scipy.stats import wilcoxon
from geom import *
from synth import *
S = json.load(open('stats.json'))
for g, t in ((stand, 'stand'), (walk, 'walk')):
    e = np.array([S[g('ec', n)]['all']['contrast'] / S[g('ec', n)]['all']['slow'] for n in ALL]); c = np.array([S[g('cc', n)]['all']['contrast'] / S[g('cc', n)]['all']['slow'] for n in ALL])
    print(t, f'fine / slow: Enhanced median {np.median(e):.2f} Classic {np.median(c):.2f}, Enhanced lower in {(e < c).sum()}/16 p {wilcoxon(e, c).pvalue:.4f}')
for f in ('ec', 'cc'):
    R = []
    for n in ALL:
        c = load_clip(stand(f, n)); a = [[], [], [], []]
        for v in VIEWS:
            for _, im, _ in c[v]:
                sol = im[..., 3] >= SOLID_ALPHA; d = ndimage.distance_transform_edt(np.pad(sol, 1))[1:-1, 1:-1]; L = lstar(luminance(im[..., :3]))
                for i, (lo, hi) in enumerate(((0.5, 1.2), (1.2, 2.3), (2.3, 3.3), (4, 99))):
                    q = (d > lo) & (d <= hi)
                    if q.any(): a[i].append(L[q].mean())
        R.append([np.mean(x) for x in a])
    R = np.array(R); print(f, 'mean L* of the solid texels 1, 2 and 3 from the silhouette, and deeper than 4: median over 16 creatures', np.median(R, 0).round(1), 'rim 1 / deep in linear light', np.median([((r[0] + 16) / (r[3] + 16)) ** 3 for r in R]).round(2))
for fam in ('ec', 'cc'):
    for body in BODIES:
        T = truth(body, PITCH[fam]); E = estimate({v: (T[v]['mask'], T[v]['piv']) for v in VIEWS}, PITCH[fam], 2.0)
        az, el = np.radians((-28, 55)); lt = np.array([np.sin(az) * np.cos(el), np.sin(el), np.cos(az) * np.cos(el)]); lw = to_world(lt[None], 4, PITCH[fam])[0]
        out = []
        for mode in ('cam', 'body'):
            c = {}; D_ = 0.75
            for v in VIEWS:
                nt = T[v]['n']; s = np.maximum(nt @ lt, 0) if mode == 'cam' else np.maximum(to_world(nt, v, PITCH[fam]) @ lw, 0)
                y = 0.7 * (1 - D_ + D_ * s) * T[v]['mask']; g = np.round(encode(y) * 255).astype(np.uint8)
                c[v] = [(0, np.dstack((g, g, g, T[v]['mask'] * 255)).astype(np.uint8), T[v]['piv'])]
            P = []
            for i, v in enumerate(VIEWS):
                ys, xs = np.nonzero(interior(c[v][0][1], 2.5) & E[v]['hit']); p = E[v]['P'][ys, xs]
                for w in VIEWS[i + 1:]:
                    r, u, _ = axes_of(w, PITCH[fam]); q = T[w]['piv']; x = np.floor(p @ r + q[0]).astype(int); y = np.floor(-(p @ u) + q[1]).astype(int)
                    ok = interior(c[w][0][1], 2.5) & E[w]['hit']; g = (x >= 0) & (y >= 0) & (x < ok.shape[1]) & (y < ok.shape[0]); g[g] &= ok[y[g], x[g]]
                    g[g] &= np.linalg.norm(p[g] - E[w]['P'][y[g], x[g]], axis=1) < 3
                    P.append(np.stack((np.zeros(g.sum()), np.full(g.sum(), v), ys[g], xs[g], np.full(g.sum(), w), y[g], x[g]), 1))
            r = agreement(c, dict(pairs=np.concatenate(P).astype(int), ks=np.array([0])), 2.0); out.append(f"{mode} same {r['same_point']:.2f} rms {r['same_point_rms']:.1f}")
        print('known body, no paint,', fam, body, 'light fixed to the', ' / '.join(out))
