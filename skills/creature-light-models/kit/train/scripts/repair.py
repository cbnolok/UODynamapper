"""Give the burnt (cut) channels of the Enhanced frames back. Linear light, 1.0 = the limit at which a channel was cut; results lie above 1 and have to be brought into range afterwards (even.py). Alpha is never changed.

One rule, three passes. Two neighbouring texels are linked strongly unless brightness or colour steps between them (an edge of paint). In each pass the colour and brightness of the good texels are
spread along the links (one sparse system), then the texels of that pass are rebuilt and count as good in the next one: one cut channel, two, three.
  one cut      from the two channels left: the body's table says the third; what the table gets wrong on the connected good texels is added.
  two cut      the channel left gives the brightness, the connected paint the ratios.
  three cut    the connected paint gives the ratios; the brightness rises until every channel is over the limit.
No channel is rebuilt further over the limit than the client's own exposure can have put it (cap): paint that would need more is paler than what it is connected to.
White paint needs no rule of its own: its own unburnt texels are grey, so grey is what is spread to it. Dyed texels (people's hue mask) are left alone by the caller's mask."""
import numpy as np
from scipy import ndimage, sparse
from scipy.sparse.linalg import splu
EPS = 0.004                             # keeps the logarithm of black finite
P = dict(
    cut=250,                            # a channel from this code on is cut
    pre=0.7,                            # blur before links are measured, texels
    sig_y=0.12, sig_c=0.10,             # steps of ln brightness and of ln channel ratios that count as an edge of paint
    reach=0.025,                        # how far good texels average, body heights
    cap=0.8,                            # ln: the furthest over the limit (the client's exposure is 2.5 times the KR one, ln 0.9)
    hold=2e-4, near=0.1,                # pull of burnt texels towards staying as they are; share of reachable paint from which a texel is wholly rebuilt
    # only for the comparison of ways
    table=1.0, carry=1.0, fill=1, passes=3, lift=1, form=0.0, iters=0,   # iters: conjugate gradient steps instead of the exact solution
)
LEAK = 1e-5                             # what passes any edge
BINS = np.linspace(-3, 3, 121); MIN_CODE = 110  # the table's ln ratios; darkest texels that fill it


def blur(x, w, s):
    g = lambda q: ndimage.gaussian_filter(q, (s, s, 0), mode='constant'); w = w[..., None]; return g(x * w) / np.maximum(g(w), 1e-9)


def body_table(frames, lin_of, p):
    """For each channel c, by the ln ratio of the other two: the usual ln(c / mean of the other two), from bright texels of the body that have no cut channel. Shape (3, 121)."""
    V = []
    for im in frames: mx = im[..., :3].max(-1); V.append(np.log(lin_of(im)[(im[..., 3] >= 255) & (mx < p['cut']) & (mx >= MIN_CODE)] + EPS))
    V = np.concatenate(V) if V else np.zeros((0, 3)); T = np.zeros((3, len(BINS))); g = lambda q: ndimage.gaussian_filter1d(q, 2.0, mode='constant')
    for c in range(3):
        a, b = (c + 1) % 3, (c + 2) % 3; i = np.clip(np.round((V[:, a] - V[:, b] - BINS[0]) / (BINS[1] - BINS[0])).astype(int), 0, len(BINS) - 1); n = g(np.bincount(i, minlength=len(BINS)).astype(float)); s = g(np.bincount(i, V[:, c] - (V[:, a] + V[:, b]) / 2, minlength=len(BINS))); ok = n > 3
        if ok.any(): T[c] = np.interp(np.arange(len(BINS)), np.nonzero(ok)[0], s[ok] / n[ok])
    return T


class Spread:
    """f with (weight + links) f = weight * x: what the good texels say, spread along the links"""
    def __init__(self, m, w, hold, right, down, iters=0):
        self.m = m; k = np.full(m.shape, -1); k[m] = np.arange(m.sum()); self.w = w[m]; n = len(self.w); I, J, L = [], [], []
        for l, a, b in ((right, k[:, 1:], k[:, :-1]), (down, k[1:], k[:-1])): s = (a >= 0) & (b >= 0); I.append(a[s]); J.append(b[s]); L.append(l[s])
        I, J, L = map(np.concatenate, (I, J, L)); d = self.w + hold[m] + 1e-9 + np.bincount(I, L, n) + np.bincount(J, L, n)
        self.iters = int(iters); A = sparse.csc_matrix((np.concatenate((d, -L, -L)), (np.concatenate((np.arange(n), I, J)), np.concatenate((np.arange(n), J, I)))), (n, n))
        if self.iters: self.A, self.inv = A.tocsr(), (1 / d)[:, None]; return
        self.lu = splu(A, permc_spec='MMD_AT_PLUS_A', diag_pivot_thresh=0, options=dict(SymmetricMode=True))
    def __call__(self, x):
        out = np.zeros(x.shape); b = x[self.m] * self.w[:, None]
        if not self.iters: out[self.m] = self.lu.solve(b); return out
        f = np.zeros_like(b); r = b.copy(); z = self.inv * r; s = z.copy(); rz = (r * z).sum(0)
        for _ in range(self.iters): q = self.A @ s; a = rz / np.maximum((s * q).sum(0), 1e-30); f += a * s; r -= a * q; z = self.inv * r; t = (r * z).sum(0); s = z + t / np.maximum(rz, 1e-30) * s; rz = t
        out[self.m] = f; return out


def links(X, cut, p):
    """Between neighbours: the largest step of any channel (for a cut channel that is the least it can be), and how unlike the steps are of the channels that neither texel has cut"""
    for ax in (1, 0):
        d = np.diff(X, axis=ax); c = cut[:, 1:] | cut[:, :-1] if ax else cut[1:] | cut[:-1]; y = np.abs(d).max(-1); r = np.maximum(np.where(c, -9, d).max(-1) - np.where(c, 9, d).min(-1), 0)
        yield LEAK + (1 - LEAK) * np.exp(-(y / p['sig_y']) ** 2 - (r / p['sig_c']) ** 2)


def repair(im, lin, body, p, locked=None, light=None):
    """im: RGBA codes; lin: the same in linear light; body: dict(H, table); locked: texels to leave alone; light: ln of the light on the form, for the fill (tried, not used).
    Returns linear light without an upper end, and the number of cut channels."""
    al = im[..., 3] / 255.0; m = im[..., 3] > 0; cut = (im[..., :3] >= p['cut']) & m[..., None]; n = cut.sum(-1); n0 = n
    if locked is not None: n = np.where(locked, 0, n)
    if not n.any(): return lin.copy(), n0
    X = np.log(lin + EPS); right, down = links(np.log(blur(lin, al, p['pre']) + EPS), cut, p); weight = al / (p['reach'] * body['H']) ** 2; good = ~cut.any(-1) & m; s = 0 if light is None else p['form'] * light
    usual = np.stack([np.interp(X[..., a] - X[..., b], BINS, body['table'][c]) + (X[..., a] + X[..., b]) / 2 for c, a, b in ((0, 1, 2), (1, 2, 0), (2, 0, 1))], -1); first = X; trust = np.where(good, 1.0, 0)
    for step in (1, 2, 3):
        todo = n == step if p['passes'] == 3 else n * (step == 1) > 0
        if not todo.any() or (step == 3 and not p['fill']): continue
        v = Spread(m, trust * weight, np.where(trust > 0, 0, p['hold']), right, down, p['iters'])(np.dstack((X, X.mean(-1) - s, first - usual, np.ones(n.shape)))); near = v[..., 7]; v = v / np.maximum(near, 1e-9)[..., None]; w = np.minimum(near / p['near'], 1)
        ratio = v[..., :3] - v[..., :3].mean(-1, keepdims=True); k = (~cut).sum(-1); level = np.where(k > 0, np.where(cut, 0, X - ratio).sum(-1) / np.maximum(k, 1), v[..., 3] + s)
        if step == 3 or p['passes'] == 1: ratio = np.where((k == 0)[..., None], ratio * np.minimum(1, p['cap'] / np.maximum(np.ptp(ratio, axis=-1), 1e-6))[..., None], ratio); level = np.where(k == 0, level + p['lift'] * np.maximum(-ratio.min(-1) - level, 0), level)
        new = level[..., None] + ratio
        if step == 1 and p['table']: new = usual + p['carry'] * w[..., None] * v[..., 4:7]; w = np.ones_like(w)
        new = np.where(cut, np.clip(new, 0, np.maximum(p['cap'], X)) if p['lift'] else new, X); X = np.where(todo[..., None], X + w[..., None] * (new - X), X); trust = np.where(todo, w, trust)
    out = lin.copy(); out[n > 0] = np.maximum(np.exp(X[n > 0]) - EPS, 0); return out, n0
