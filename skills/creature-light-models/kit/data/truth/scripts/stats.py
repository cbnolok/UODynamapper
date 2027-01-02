"""stats.py [NAME...] : the light measures of measure/measures.py on the mixed pictures, beside the median and range of the sixteen Enhanced creatures (measure/stats.json)."""
import json, os, sys; H = os.path.dirname(os.path.abspath(__file__)); T = os.path.dirname(H); R = os.path.dirname(T); sys.path[:0] = [H, R + '/measure']
import numpy as np
import compose as K, common, measures as ms
KEYS = [('H', 'H', 0), ('L', 'L', 0), ('slow', 'slow', 1), ('slow_ratio', 'ratio', 1), ('height', 'height', 0), ('side', 'side', 0), ('topbot', 'topbot', 1), ('clip', 'clip', 1), ('near', 'near', 1), ('white', 'white', 1), ('dark', 'dark', 1), ('contrast', 'fine', 1), ('fs', 'f/s', 2), ('edge_step', 'edge', 0), ('line_depth', 'line', 1), ('chroma', 'chroma', 1), ('chroma_spread', 'c.spr', 1), ('sat', 'sat', 0), ('rimL', 'rim', 2)]


def rim(C):
    """Linear brightness of the outermost solid texels over that of the texels 3 to 5 further in"""
    from scipy import ndimage
    a, b = [], []
    for v in C:
        for _, im, _ in C[v]:
            s = im[..., 3] >= 250; d = ndimage.distance_transform_cdt(np.pad(s, 1), 'chessboard')[1:-1, 1:-1]; Y = common.luminance(im[..., :3]); a.append(Y[d == 1].mean()); b.append(Y[(d >= 3) & (d <= 5)].mean())
    return np.mean(a) / np.mean(b)


def measure(C):
    m, _ = ms.clip_measures(C); m['fs'] = m['contrast'] / m['slow']; m['rimL'] = rim(C); return m


def line(t, m): return f'{t:18s}' + ' '.join(f'{m[k]:7.{p}f}' for k, _, p in KEYS)


def real():
    S = []
    for n in common.ALL: S.append(measure(common.load_clip(f'ec-{n}-22')))
    return S


if __name__ == '__main__':
    f = T + '/work/real-22.json'
    if not os.path.exists(f): json.dump(real(), open(f, 'w'), default=float)
    S = json.load(open(f)); print(' ' * 18 + ' '.join(f'{n:>7s}' for _, n, _ in KEYS)); q = lambda p: {k: float(np.nanpercentile([s[k] for s in S], p)) for k, *_ in KEYS}
    print(line('Enhanced median', q(50))); print(line('Enhanced 10 %', q(10))); print(line('Enhanced 90 %', q(90))); A = []
    for n in sys.argv[1:] or [k for k in K.LOOK if os.path.exists(f'{T}/basis/{k}.npz')]:
        D = K.load(n); C = {}
        for (a, v, k), (M, piv) in D.items():
            if a == 'walk' and k % 2 == 0: r = K.mix(M, K.LOOK[n]); C.setdefault(v, []).append((k, K.rgba(r['enhanced'], r['alpha']), piv.astype(float)))
        K.palette([im for v in C for _, im, _ in C[v]]); A.append(measure(C)); print(line(n, A[-1]))
    print(line('median', {k: float(np.nanmedian([a[k] for a in A])) for k, *_ in KEYS}))
