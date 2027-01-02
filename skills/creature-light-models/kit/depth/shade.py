"""The soft shade that a body part throws on what lies behind it, found from depth and kept steady through the clip. Numbers only: no network here, no files.

1  one depth range for the whole clip; then one scale and one shift per frame, so that neighbouring frames agree where the motion says they show the same skin
2  the depth is averaged with the frame before and after, carried along the motion; a texel that is hidden there has no say
3  edge strength = the step of the depth beyond what the slope around it explains; lifted or lowered half-way to what the neighbours show there
4  thin lines out of it (two thresholds, runs of 5 texels at least); on the further side of each line a shade that fades over about 2 texels
5  the shade is averaged with the neighbours' shade, carried the same way
An edge belongs to the part in front, so steps 3 and 5 carry with the motion of the nearer side."""
import numpy as np
from scipy import ndimage

THRESHOLD = .35                                   # full strength of a line, as a share of twice STEP. .35 finds more, .5 is right more often
STRENGTH = .45                                    # how much the shade darkens where it is 1, in linear light
COLOUR = .12                                      # how much more colour the paint gets where it is darkened by .6, as painters do
LUMA = np.array([.2126, .7152, .0722])
STEP, TOP = .045, 1.5                             # step of depth (share of the clip's range) at which depth did best alone; where the strength stops to grow
FINE, WIDE, SLOPE = .5, 3., .5                    # blurs for the step and for the slope around it, and the slope's share that is taken off
AGREE, LIKE = 1., .25                             # there and back again: error in texels that is still trusted; difference of depth that is
MATCH = .5                                        # how far the strength follows the neighbours
FADE = 2.2                                        # width of the shade, texels
RIM, RUN = 2, 5                                   # no line within 2 texels of the silhouette; shortest line
HARD = 250                                        # alpha from which a texel is no fringe
FEW = 64                                          # a frame with fewer solid texels gets no shade
ROUNDS = 12                                       # of the fit of scales and shifts
LAST_STEP = 1.1                                   # see repeats()
EIGHT = np.ones((3, 3), int)


def solid(im): return im[..., 3] >= HARD
def inner(m): return (ndimage.distance_transform_edt(np.pad(m, 1)) > RIM)[1:-1, 1:-1]
def over_edge(x, m): i = ndimage.distance_transform_edt(~m, return_distances=False, return_indices=True); return x[i[0], i[1]]      # the body's values carried over its silhouette
def slopes(x, blur): q = ndimage.gaussian_filter(x, blur); return ndimage.sobel(q, 1) / 8, ndimage.sobel(q, 0) / 8


def repeats(facings):
    """Does the clip repeat, so that its last frame is followed by its first? Yes, when that step is not larger than the largest of the others; mean over the facings. A walk gives .5 to 1, a fall or a blow 1.2 to 1.7."""
    R = []
    for frames in facings:
        if len(frames) < 3: return False
        l, u = (max(f.pivot[i] for f in frames) for i in (0, 1)); w, h = l + max(f.im.shape[1] - f.pivot[0] for f in frames), u + max(f.im.shape[0] - f.pivot[1] for f in frames); C = []
        for f in frames: c = np.zeros((h, w, 4)); y, x = u - f.pivot[1], l - f.pivot[0]; q = f.im / 255.; c[y:y + q.shape[0], x:x + q.shape[1]] = np.dstack((q[..., :3] * q[..., 3:], q[..., 3])); C.append(c)
        d = [np.abs(a - b).mean() for a, b in zip(C, C[1:] + C[:1])]; R.append(d[-1] / max(max(d[:-1]), 1e-9))
    return bool(R) and float(np.mean(R)) <= LAST_STEP


class Clip:
    """The frames of one facing and how they lie over each other. motion: [(next, previous)] as nets.Motion gives it"""
    def __init__(s, frames, motion, loop):
        s.n, s.loop = len(frames), loop; s.pivot = [f.pivot for f in frames]; s.m = [solid(f.im) for f in frames]; s.ok = [inner(m) for m in s.m]; s.step = {}; s.sure = {}
        for i, mv in enumerate(motion):
            for d, q in zip((1, -1), mv): q = q.astype(float); s.step[i, d] = over_edge(q, s.m[i] & np.isfinite(q[..., 0]))
    def other(s, i, d): j = i + d; j = j % s.n if s.loop else j if 0 <= j < s.n else None; return None if j == i else j
    def sides(s, i): return [(d, s.other(i, d)) for d in (-1, 1) if s.other(i, d) is not None]
    def sample(s, x, i, j, mv, order=1, fill=np.nan):
        """Values of a map x of frame j at the places that the texels of frame i move to"""
        Y, X = np.indices(s.m[i].shape); at = (Y + mv[..., 1] - s.pivot[i][1] + s.pivot[j][1], X + mv[..., 0] - s.pivot[i][0] + s.pivot[j][0]); f = lambda q: ndimage.map_coordinates(q.astype(float), at, order=order, mode='constant', cval=fill); return f(x) if x.ndim == 2 else np.stack([f(x[..., k]) for k in range(x.shape[2])], -1)
    def trust(s, i, d):
        """1 where a texel of frame i is seen in the neighbour too: there and back again ends where it began"""
        if (i, d) not in s.sure: a = s.step[i, d]; j = s.other(i, d); b = s.sample(s.step[j, -d], i, j, a); e = np.where(np.isfinite(b[..., 0]), np.hypot(*(a + np.nan_to_num(b)).transpose(2, 0, 1)), 99.); s.sure[i, d] = np.exp(-(e / AGREE) ** 2) * s.m[i]
        return s.sure[i, d]
    def bring(s, x, i, d): j = s.other(i, d); return s.sample(over_edge(x[j], s.m[j]), i, j, s.step[i, d])


def one_range(D, c): v = np.concatenate([d[m] for d, m in zip(D, c.m)]); lo, hi = np.percentile(v, (1, 99)); return [(d - lo) / max(hi - lo, 1e-9) for d in D]


def agree(D, c):
    """Step 1: least squares, outliers held down; the mean scale stays 1, the mean shift 0"""
    n = c.n; P = []
    for i in range(n):
        j = c.other(i, 1)
        if j is not None: w = c.trust(i, 1); b = c.bring(D, i, 1); u = (w > .3) & np.isfinite(b); P += [(i, j, D[i][u], b[u], w[u])] if u.any() else []
    S = np.r_[np.ones(n), np.zeros(n)]
    for _ in range(ROUNDS):
        A = np.zeros((2 * n + 2, 2 * n + 2)); y = np.zeros(2 * n + 2)
        for i, j, a, b, w in P: r = S[i] * a + S[n + i] - S[j] * b - S[n + j]; w = w / np.maximum(np.abs(r), .01) / len(a); J = np.stack((a, np.ones_like(a), -b, -np.ones_like(b))); k = [i, n + i, j, n + j]; A[np.ix_(k, k)] += (J * w) @ J.T
        A[np.arange(n), np.arange(n)] += 1e-3; A[np.arange(n, 2 * n), np.arange(n, 2 * n)] += 1e-9; y[:n] += 1e-3; A[2 * n, :n] = A[:n, 2 * n] = 1; y[2 * n] = n; A[2 * n + 1, n:2 * n] = A[n:2 * n, 2 * n + 1] = 1; S = np.linalg.solve(A, y)[:2 * n]
    return [S[i] * d + S[n + i] for i, d in enumerate(D)]


def averaged(D, c):
    """Step 2"""
    out = []
    for i in range(c.n):
        s, t = D[i].copy(), np.ones(D[i].shape)
        for d, _ in c.sides(i): b = c.bring(D, i, d); w = c.trust(i, d) * np.isfinite(b); b = np.nan_to_num(b); w = w * np.exp(-((b - D[i]) / LIKE) ** 2); s += b * w; t += w
        out.append(s / t)
    return out


def strength(d, m):
    """Step 3, first half: (strength, (gy, gx) across the edge towards the nearer side)"""
    d = over_edge(d, m); f, c = slopes(d, FINE), slopes(d, WIDE); return np.clip((np.hypot(*f) - SLOPE * np.hypot(*c)) / (2 * STEP), 0, TOP), (f[1], f[0])


def nearer(d, x, m, r):
    """For every texel the value of x at the nearest thing (largest depth) within r texels"""
    z = np.where(m, d, -9.); H, W = z.shape; P = np.pad(z, r, constant_values=-9.); best = np.full(z.shape, -99.); out = x.copy(); V = np.pad(x, ((r, r), (r, r), (0, 0)), 'edge')
    for y in range(-r, r + 1):
        for q in range(-r, r + 1):
            if y * y + q * q > r * r + 1: continue
            p = P[r + y:r + y + H, r + q:r + q + W]; u = p > best; best = np.where(u, p, best); out[u] = V[r + y:r + y + H, r + q:r + q + W][u]
    return out


def carry(X, c, D, i, d, r, grow=0):
    """Map X of the neighbour seen from frame i, and how far it can be trusted"""
    j = c.other(i, d); a = nearer(D[i], c.step[i, d], c.m[i], r); x = ndimage.maximum_filter(X[j], 2 * grow + 1) if grow else X[j]; return c.sample(np.where(c.m[j], x, 0), i, j, a, 1, 0.), nearer(D[i], c.trust(i, d)[..., None], c.m[i], r)[..., 0]


def matched(S, c, D):
    """Step 3, second half"""
    out = []
    for i in range(c.n):
        own = ndimage.maximum_filter(S[i], 3); a, b = own.copy(), np.ones_like(own)
        for d, _ in c.sides(i): x, w = carry(S, c, D, i, d, 2, 1); a += w * x; b += w
        out.append(S[i] * (np.maximum(a / b, 1e-4) / np.maximum(own, 1e-4)) ** MATCH)
    return out


def lines(s, across, t, ok):
    """Ridge of the strength: larger than its neighbours across the edge, above t / 2, reaching t somewhere, 5 texels long"""
    gy, gx = across; k = np.round(np.arctan2(gy, gx) / (np.pi / 4)).astype(int) % 4; dy, dx = np.array([0, 1, 1, 1])[k], np.array([1, 1, 0, -1])[k]; Y, X = np.indices(s.shape); H, W = s.shape; at = lambda q: s[np.clip(Y + q * dy, 0, H - 1), np.clip(X + q * dx, 0, W - 1)]
    m = ok & (s > t / 2) & (s >= at(1)) & (s > at(-1)); l, n = ndimage.label(m, EIGHT)
    if not n: return m
    keep = (ndimage.maximum(s, l, np.arange(n + 1)) >= t) & (np.bincount(l.ravel(), minlength=n + 1) >= RUN); keep[0] = False; return keep[l]


def behind(d, m, s, across, t, ok):
    """Step 4: (lines, shade). A weak step gives a weak shade, so nothing switches on and off"""
    gy, gx = across; ln = lines(s, across, t, ok); w = np.where(ln, np.clip((s - t / 2) / (t * .8), .25, 1), 0); H, W = d.shape; out, mid = np.zeros_like(w), np.zeros_like(w)
    if not ln.any(): return ln, out
    l = np.maximum(np.hypot(gy, gx), 1e-9); ay, ax = np.round(gy / l).astype(int), np.round(gx / l).astype(int); Y, X = np.nonzero(w); z = over_edge(d, m); at = lambda q: z[np.clip(Y + q * ay[Y, X], 0, H - 1), np.clip(X + q * ax[Y, X], 0, W - 1)]; up, lo = at(1), at(-1); g = np.where(up >= lo, 1, -1); half = (up + lo) / 2
    front = z[Y, X] > half; yy, xx = np.where(front, Y - g * ay[Y, X], Y), np.where(front, X - g * ax[Y, X], X); u = (yy >= 0) & (xx >= 0) & (yy < H) & (xx < W); np.maximum.at(out, (yy[u], xx[u]), w[Y, X][u]); mid[yy[u], xx[u]] = half[u]; out = np.where(m, out, 0)
    if not out.any(): return ln, out
    far, i = ndimage.distance_transform_edt(out == 0, return_indices=True); return ln, np.where(m & (d < mid[i[0], i[1]]), ndimage.gaussian_filter(out[i[0], i[1]], 1.) * np.exp(-far ** 2 / (2 * FADE ** 2)), 0)


def steady(Z, c, D):
    """Step 5"""
    out = []
    for i in range(c.n):
        a, b = Z[i].copy(), np.ones_like(Z[i])
        for d, _ in c.sides(i): x, w = carry(Z, c, D, i, d, 3); a += w * x; b += w
        out.append(np.where(c.m[i], a / b, 0))
    return out


def drawn(linear, z):
    """The paint (linear light) with the shade z on it"""
    f = 1 - STRENGTH * z; l = linear * f[..., None]; y = (l @ LUMA)[..., None]; return np.clip(y + (l - y) * (1 + COLOUR * np.clip((1 - f) / .6, 0, 1))[..., None], 0, 1)


def shade(frames, depth, motion=None, loop=True, t=THRESHOLD):
    """[(lines, shade 0..1)] of the frames of one facing. motion None: every frame by itself. loop: the clip repeats, see repeats()"""
    use = [i for i, f in enumerate(frames) if solid(f.im).sum() >= FEW]; out = [(np.zeros(f.im.shape[:2], bool), np.zeros(f.im.shape[:2])) for f in frames]
    if not use: return out
    F = [frames[i] for i in use]; alone = motion is None or len(use) < len(frames)           # a frame without a body tears the clip apart: then every frame by itself
    c = Clip(F, [] if alone else motion, loop); D = one_range([depth[i].astype(float) for i in use], c)
    if not alone: D = one_range(averaged(agree(D, c), c), c)
    E = [strength(d, m) for d, m in zip(D, c.m)]; S = [e[0] for e in E]; S = S if alone else matched(S, c, D); O = [behind(d, m, s, e[1], t, ok) for d, m, s, e, ok in zip(D, c.m, S, E, c.ok)]; Z = [z for _, z in O]; Z = Z if alone else steady(Z, c, D)
    for i, (l, _), z in zip(use, O, Z): out[i] = l, z
    return out
