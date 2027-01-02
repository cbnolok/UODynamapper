"""Measures of one clip's light: used by score.py (result against source) and stats.py (Enhanced against Classic)."""
import numpy as np
from scipy import ndimage
from common import *

EDGE_CUT = 2.0        # texels left out at the silhouette (Classic outline, Enhanced rim)
SLOW = 1 / 16         # sigma of the slow variation, in body heights: about half a limb's width
CLIP = 250
NEAR_CLIP = 240
EPS = 0.01            # floor added to linear luminance before a logarithm


def body_height(c):
    h = []
    for v in c:
        for _, im, _ in c[v]:
            y = np.nonzero((im[..., 3] >= 128).any(1))[0]; h.append(y[-1] - y[0] + 1)
    return float(np.median(h))


def frame_measures(im, H, slow=SLOW):
    """One frame's measures; None when the interior is too small."""
    solid = im[..., 3] >= SOLID_ALPHA
    m = interior(im, EDGE_CUT)
    if m.sum() < 60:
        return None
    lin = linear(im[..., :3]); Y = lin @ LUMA; L = lstar(Y)
    sl = nblur(L, m, slow * H)
    sY = nblur(Y, m, slow * H)
    ys, xs = np.nonzero(m)
    top, bot = ys.min(), ys.max(); h = (bot - ys) / max(bot - top, 1)
    x = (xs - xs.mean()) / H
    A = np.stack((h, x, np.ones_like(h)), 1)
    q, *_ = np.linalg.lstsq(A, L[m], rcond=None)
    s = sl[m]
    hi, lo = Y[m][h > 2 / 3], Y[m][h < 1 / 3]
    # local contrast: rms of the fine part around each texel, and how much it differs over the body
    fine = np.where(m, L - nblur(L, m, 1.5), 0)
    loc = np.sqrt(np.maximum(nblur(fine ** 2, m, slow * H), 0))[m]
    mx = im[..., :3].max(-1)[solid]
    lb = lab(lin[m]); C = np.hypot(lb[..., 1], lb[..., 2])
    rgb = im[..., :3][m].astype(float); sat = 1 - rgb.min(-1) / np.maximum(rgb.max(-1), 1)
    p = np.percentile(s, [5, 95]); pY = np.percentile(sY[m], [5, 95])
    return dict(L=L[m].mean(), spread=L[m].std(), slow=s.std(), slow_range=p[1] - p[0], slow_ratio=pY[1] / max(pY[0], 1e-4), slow_cv=sY[m].std() / max(sY[m].mean(), 1e-4),
                height=q[0], side=q[1], height_r2=np.corrcoef(h, s)[0, 1] ** 2, topbot=hi.mean() / max(lo.mean(), 1e-4) if len(hi) and len(lo) else np.nan,
                clip=100 * (mx >= CLIP).mean(), near=100 * (mx >= NEAR_CLIP).mean(), white=100 * (L[m] > 90).mean(), dark=100 * (L[m] < 10).mean(),
                contrast=loc.mean(), contrast_spread=loc.std(), chroma=C.mean(), chroma_spread=C.std(), sat=100 * sat.mean())


def edges(im, density=0.04, cut=4):
    """Strongest interior brightness edges: the step across them, and the depth of a dark line on them, in L*."""
    m = interior(im, cut)
    n = int(density * m.sum())
    if n < 2:
        return None
    solid = im[..., 3] >= SOLID_ALPHA
    L = lstar(luminance(im[..., :3])); b = nblur(L, solid, 1.0)
    gy, gx = np.gradient(b); g = np.hypot(gx, gy); g[~m] = 0
    ux, uy = gx / np.maximum(g, 1e-6), gy / np.maximum(g, 1e-6)
    yy, xx = np.indices(g.shape)
    at = lambda f, d: ndimage.map_coordinates(f, [yy + d * uy, xx + d * ux], order=1, mode='nearest')
    peak = m & (g >= at(g, 1)) & (g >= at(g, -1))
    v = g[peak]
    if len(v) < 2:
        return None
    pick = peak & (g >= np.sort(v)[-min(n, len(v))])
    P = np.stack([at(L, d)[pick] for d in range(-3, 4)], 1)
    light, dark = P[:, 5:].mean(1), P[:, :2].mean(1)
    floor = P[:, 2:5].min(1)
    return dict(edge_step=np.abs(light - dark).mean(), line_depth=(np.minimum(light, dark) - floor).mean(),
                line_share=100 * ((np.minimum(light, dark) - floor) > 5).mean(), edge_ratio=np.exp(np.abs(np.log((np.maximum(light, 1)) / np.maximum(dark, 1)))).mean())


def clip_measures(c, H=None, slow=SLOW, with_edges=True):
    H = H or body_height(c)
    rows, per_view = [], {}
    for v in c:
        r = []
        for _, im, _ in c[v]:
            a = frame_measures(im, H, slow)
            if a is None: continue
            if with_edges: a.update(edges(im) or {})
            r.append(a)
        if r: per_view[v] = {k: float(np.nanmean([a[k] for a in r if k in a])) for k in set().union(*r)}
        rows += r
    keys = set().union(*rows)
    out = {k: float(np.nanmean([a[k] for a in rows if k in a])) for k in keys}
    out['H'] = H
    return out, per_view


PAIRS = Path(__file__).parent / 'pairs'


def pair_file(clip):
    p = PAIRS / f'{clip}.npz'
    if not p.exists():
        import pairs
        pairs.build(clip)
    return np.load(p)


def fill_out(L, keep):
    """Texels outside keep take the nearest kept value, so that no outline enters a filter."""
    i = ndimage.distance_transform_edt(~keep, return_distances=False, return_indices=True)
    return L[tuple(i)]


def limb_measures(c, z):
    """On the limbs' edges known from the silhouettes (+-2 texels): how much darker than its surroundings the seam is, and how deep the dark
    line in it (closing 5x5 minus the picture), against the same two figures over the whole interior. In L*."""
    E, ks = z['limb'], z['ks'].tolist()
    seam, line, seam0, line0 = [], [], [], []
    for v in c:
        for k in ks:
            e = E[(E[:, 0] == k) & (E[:, 1] == v)]
            if k >= len(c[v]): continue
            im = c[v][k][1]; m = interior(im, 2.5)
            if m.sum() < 60: continue
            L = fill_out(lstar(luminance(im[..., :3])), interior(im, 1.5))
            hat = ndimage.maximum_filter(ndimage.grey_closing(L, size=(5, 5)) - L, 5)
            low = ndimage.minimum_filter(nblur(L, interior(im, 1.5), 0.7), 5) - nblur(L, interior(im, 1.5), 4)
            seam0.append(low[m]); line0.append(hat[m])
            if len(e):
                seam.append(low[e[:, 2], e[:, 3]]); line.append(hat[e[:, 2], e[:, 3]])
    if not seam: return {}
    s, l, s0, l0 = (float(np.concatenate(q).mean()) for q in (seam, line, seam0, line0))
    return dict(limb_seam=s, limb_seam_all=s0, limb_line=l, limb_line_all=l0)


def agreement(c, z, sigma):
    """The same body point in two facings: share of the variance of L* they have in common (1 = same brightness in every facing), and the rms difference."""
    p, ks = z['pairs'], z['ks'].tolist()
    a, b = np.full(len(p), np.nan), np.full(len(p), np.nan)
    pool = []
    for v in c:
        for k in ks:
            if k >= len(c[v]): continue
            im = c[v][k][1]; m = interior(im, 1.5)
            L = nblur(lstar(luminance(im[..., :3])), m, sigma)
            i = (p[:, 0] == k) & (p[:, 1] == v); a[i] = L[p[i, 2], p[i, 3]]
            i = (p[:, 0] == k) & (p[:, 4] == v); b[i] = L[p[i, 5], p[i, 6]]
    ok = np.isfinite(a + b); a, b = a[ok], b[ok]
    if len(a) < 300: return dict(same_point=np.nan, same_point_rms=np.nan, pairs=len(a))
    var = np.concatenate((a, b)).var()
    d = ((a - b) ** 2).mean()
    return dict(same_point=float(1 - d / (2 * var)), same_point_rms=float(np.sqrt(d)), pairs=len(a))
