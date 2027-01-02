"""Synthetic normals for the Enhanced frames, the baked light taken out, a Classic-like one put back. Linear light throughout.
Camera axes: x screen right, y screen up, z towards the viewer. No tangent space: a normal is stored as the camera sees it."""
import sys
from dataclasses import dataclass, replace
from pathlib import Path
import numpy as np
from scipy import ndimage
from scipy.sparse import csc_matrix
from scipy.sparse.linalg import splu
sys.path.insert(0, str(Path(__file__).resolve().parent.parent / 'measure'))
from common import LUMA, SOLID_ALPHA, VIEWS, encode, linear, load_clip, lstar, nblur, FRAMES, GROUND, lab      # noqa
from geom import hull, inflate, raycast, smooth_volume, to_camera                                       # noqa

PITCH_EC = 45.0
BODY_ALPHA = 128
EPS = 0.004


def unit(n):
    return n / np.maximum(np.linalg.norm(n, axis=-1, keepdims=True), 1e-9)


@dataclass
class P:
    # baked light (measured on the development creatures) and the light put back
    l_ec: tuple = (-0.40, 0.78, 0.48)
    a_ec: float = 0.15
    l_cc: tuple = (-0.03, 0.24, 0.97)
    a_cc: float = 0.0
    g_cc: float = 1.7         # exponent on the Classic shading: 1 = the measured light on perfect normals, more makes up for normals that are too flat
    # geometry
    geom: str = 'split'       # flat, infl, split, hull, mix (infl + hull), smix (split + hull)
    edge_lo: float = 6.0      # L* per texel at which an inner edge starts to split the body, and is whole
    edge_hi: float = 16.0
    edge_mu: float = 0.3      # how deep a whole edge cuts the inflated body
    soften: float = 1.0
    # refinement by the shading
    refine: bool = True
    base: float = 1.2         # blur that parts shading from fine detail, texels
    reach: float = 10.0        # texels over which the picture's own gradients are believed before the geometry
    sig_y: float = 0.22       # ln step per texel above which a brightness step is paint, not shading
    sig_c: float = 0.10       # chromaticity step per texel, the same
    floor: float = 0.0005       # what is left of a link across a paint edge
    clip_lo: float = 232.0    # largest channel from which a texel counts as burnt out, and wholly
    clip_hi: float = 252.0
    clip_keep: float = 0.25    # weight left to a burnt texel's own brightness
    # one paint, one brightness: a table per body, filled from all its frames
    even: float = 0.7         # share of the way to the paint's usual brightness, 0 = no table
    paint_c: float = 0.03     # width in chromaticity within which two texels are the same paint
    paint_a: float = 0.45     # width in ln brightness, the same
    paint_steps: int = 3
    paint_max: float = 0.8    # largest correction, ln
    # picture
    k: float = 0.58           # exposure of the Classic light
    detail: float = 1.15      # contrast of the fine part, 1 = as in the source
    to_viewer: float = 0.3    # pull of the turned normal towards the viewer
    n_blur: float = 0.7       # last smoothing of the normals, texels
    max_turn: float = 40.0    # degrees by which the shading may turn a normal
    min_z: float = 0.2
    burnt_form: float = 0.6   # share of the shape's own shading left in burnt texels, for the normal only
    glow: float = 0.35        # softness of the shoulder that turns more than full light into a normal


def smoothstep(a, b, x):
    t = np.clip((x - a) / (b - a), 0, 1)
    return t * t * (3 - 2 * t)


class Grid:
    """5-point systems on the texels of a mask: (diag + sum w (f_i - f_j)) f = rhs, texels outside held at zero with weight 1 where dirichlet."""
    def __init__(self, mask):
        self.m = mask
        self.idx = -np.ones(mask.shape, int); self.ys, self.xs = np.nonzero(mask); self.n = len(self.ys); self.idx[mask] = np.arange(self.n)
        i = self.idx
        self.h = [(i[:, :-1][q], i[:, 1:][q]) for q in [(i[:, :-1] >= 0) & (i[:, 1:] >= 0)]][0]
        self.v = [(i[:-1][q], i[1:][q]) for q in [(i[:-1] >= 0) & (i[1:] >= 0)]][0]
        self.a = np.concatenate((self.h[0], self.v[0])); self.b = np.concatenate((self.h[1], self.v[1]))

    def solver(self, diag, w):
        n, a, b = self.n, self.a, self.b
        d = diag + np.bincount(a, w, n) + np.bincount(b, w, n)
        r = np.arange(n)
        return splu(csc_matrix((np.concatenate((d, -w, -w)), (np.concatenate((r, a, b)), np.concatenate((r, b, a)))), shape=(n, n)),
                    permc_spec='MMD_AT_PLUS_A', diag_pivot_thresh=0, options=dict(SymmetricMode=True))

    def full(self, f, fill=0.0):
        o = np.full(self.m.shape + f.shape[1:], fill, float); o[self.m] = f
        return o


def inner_edges(rgb8, mask, p):
    """0..1 on strong inner edges of the brightness, at least 1.5 texels inside the silhouette."""
    L = nblur(lstar(linear(rgb8) @ LUMA), mask, 0.7)
    L = np.where(mask, L, 0)
    gx, gy = np.zeros(L.shape), np.zeros(L.shape)
    gx[:, 1:-1] = (L[:, 2:] - L[:, :-2]) / 2; gy[1:-1] = (L[2:] - L[:-2]) / 2
    inside = ndimage.distance_transform_edt(np.pad(mask, 1))[1:-1, 1:-1] > 2.0
    return np.where(inside, smoothstep(p.edge_lo, p.edge_hi, np.hypot(gx, gy)), 0)


def inflated(mask, cut=None, mu=0.0, soften=1.0):
    """The body puffed up like a balloon: h = sqrt(F), laplace F = -4, F = 0 on the silhouette (a disc gives a hemisphere). 'cut' lowers F on inner edges."""
    m = np.pad(mask, 1); g = Grid(m)
    outside = np.zeros(m.shape)
    for ax, s in ((0, 1), (0, -1), (1, 1), (1, -1)):
        outside += np.roll(~m, s, ax)
    diag = outside[m].astype(float)
    if cut is not None: diag = diag + mu * np.pad(cut, 1)[m]
    F = g.full(g.solver(diag, np.ones(len(g.a))).solve(np.full(g.n, 4.0)))
    gy, gx = np.gradient(F)
    nrm = np.stack((-gx, gy, 2 * np.sqrt(np.maximum(F, 0))), -1)
    if soften: nrm = np.stack([ndimage.gaussian_filter(nrm[..., k] * m, soften) for k in range(3)], -1)
    return unit(nrm)[1:-1, 1:-1]


def hull_normals(masks, pitch=PITCH_EC, sigma=2.0):
    """{view: (mask, pivot)} of one pose -> {view: (hit, normals)} from the smoothed visual hull."""
    f, o, st = hull(masks, pitch)
    vol, grad = smooth_volume(f, sigma)
    out = {}
    for v, (m, piv) in masks.items():
        hit, _, nw = raycast(vol, o, st, v, pitch, m.shape, piv, 1, grad)
        out[v] = (hit & m, to_camera(nw, v, pitch).astype(np.float32))
    return out


def geometry(im, p, hulln=None):
    """First guess of the normals of one frame, before the shading is looked at."""
    m = im[..., 3] >= BODY_ALPHA
    if p.geom == 'flat':
        return np.broadcast_to(np.array([0, 0, 1.0]), m.shape + (3,)).copy()
    if p.geom in ('split', 'smix'):
        n = inflated(m, inner_edges(im[..., :3], m, p), p.edge_mu, p.soften)
    else:
        n = inflated(m, soften=p.soften)
    if p.geom in ('hull', 'mix', 'smix'):
        hit, nh = hulln
        n = np.where(hit[..., None], nh if p.geom == 'hull' else n + nh, n)
    return unit(n)


def shade(n, l, a):
    return a + (1 - a) * np.maximum(n @ unit(np.array(l)), 0)


def turn_to(n, S, p):
    """The least rotation of n, in the plane of n and the baked light, that makes the baked light's shading S."""
    l = unit(np.array(p.l_ec)); c0 = n @ l
    c = (S - p.a_ec) / (1 - p.a_ec)
    c = np.clip(np.maximum(c, np.minimum(c0, 0)), -1, 1)               # below the ambient light nothing is known: the guess stands
    t0 = np.arccos(np.clip(c0, -1, 1)); lim = np.radians(p.max_turn)   # further than this it is paint or a cast shadow, not form
    c = np.cos(np.clip(np.arccos(c), np.maximum(t0 - lim, 0), np.minimum(t0 + lim, np.pi)))
    z = np.array([0, 0, 1.0])
    side = unit(n - c0[..., None] * l + p.to_viewer * (z - l[2] * l))  # where the guess leaves it open, darker means turned to the viewer, not away
    n = unit(c[..., None] * l + np.sqrt(np.maximum(1 - c * c, 0))[..., None] * side)
    n[..., 2] = np.maximum(n[..., 2], p.min_z)                         # what is seen faces the viewer
    return unit(n)


CB, AB, A0 = 0.02, 0.1, -6.0      # table steps in chromaticity and ln brightness, lowest ln brightness
TABLE = (51, 51, 80)


def paint_table(samples, p):
    """samples: [(chroma (N,2), ln paint (N,))] of a whole body -> table of the usual ln brightness of the paint near (r share, g share, ln brightness)."""
    M = np.zeros(TABLE); A = np.zeros(TABLE)
    for ch, a in samples:
        i = tuple(np.clip(np.round(q).astype(int), 0, n - 1) for q, n in zip((ch[:, 0] / CB, ch[:, 1] / CB, (a - A0) / AB), TABLE))
        np.add.at(M, i, 1); np.add.at(A, i, a)
    s = (p.paint_c / CB, p.paint_c / CB, p.paint_a / AB)
    m, b = (ndimage.gaussian_filter(q, s, mode='constant') for q in (M, A))
    own = A0 + AB * np.arange(TABLE[2])[None, None]
    eps = 1e-6 * M.sum()
    return (b + eps * own) / (m + eps)                                 # one step of a mean shift along the brightness


def usual(table, ch, a, p):
    t = a
    for _ in range(p.paint_steps):
        t = ndimage.map_coordinates(table, [ch[:, 0] / CB, ch[:, 1] / CB, (t - A0) / AB], order=1, mode='nearest')
    return a + np.clip(t - a, -p.paint_max, p.paint_max)


def body_state(clips, p, every=1, hulls=None):
    """The table of one body from all its clips' frames."""
    if not p.refine or not p.even: return None
    q = replace(p, even=0.0); S = []
    for c in clips:
        for v in c:
            for k, (_, im, _) in list(enumerate(c[v]))[::every]:
                d = decompose(im, geometry(im, p, hulls and hulls[(v, k)]), q); S.append((d['ch'], d['a']))
    return paint_table(S, p)


def bc5(s):
    """What a BC5 block keeps of x and y: 8 levels between the smallest and largest of 4x4 texels, ends in 8 bits; z follows from the length."""
    h, w = s.shape[:2]; q = np.pad(s[..., :2], ((0, -h % 4), (0, -w % 4), (0, 0)), mode='edge')
    b = q.reshape(q.shape[0] // 4, 4, q.shape[1] // 4, 4, 2)
    lo, hi = (np.round(f(b, axis=(1, 3), keepdims=True) * 127) / 127 for f in (np.min, np.max))
    t = np.round((b - lo) / np.maximum(hi - lo, 1e-9) * 7) / 7
    xy = (lo + t * (hi - lo)).reshape(q.shape)[:h, :w]
    return np.dstack((xy, np.sqrt(np.maximum(1 - (xy ** 2).sum(-1), 0))))


def coarse(n, m, f, pack=False):
    """The normals averaged to 1/f of the size over body texels and read back bilinearly, as a sampler would."""
    H, W = m.shape; h, w = -(-H // f), -(-W // f)
    q = np.zeros((h * f, w * f, 4)); q[:H, :W, :3] = np.where(m[..., None], n, 0); q[:H, :W, 3] = m
    s = q.reshape(h, f, w, f, 4).sum((1, 3))
    far = ndimage.distance_transform_edt(s[..., 3] == 0, return_distances=False, return_indices=True)      # empty texels take the nearest normal
    s = unit(s[..., :3])[tuple(far)]
    if pack: s = bc5(s)
    yy, xx = np.meshgrid((np.arange(H) + 0.5) / f - 0.5, (np.arange(W) + 0.5) / f - 0.5, indexing='ij')
    return unit(np.stack([ndimage.map_coordinates(s[..., k], [yy, xx], order=1, mode='nearest') for k in range(3)], -1))


def decompose(im, n0, p, state=None):
    """Normals refined by the shading, and the paint. Returns dict: n, lin (own colour), albedo (H,W,3), S (baked shading removed)."""
    m = im[..., 3] >= BODY_ALPHA; rgb = im[..., :3]
    lin = linear(rgb); Y = lin @ LUMA
    S0 = shade(n0, p.l_ec, p.a_ec)
    if not p.refine:
        return dict(n=n0, albedo=lin / S0[..., None], S=S0, m=m)
    w0 = im[..., 3] / 255.0 * m
    lb = nblur(lin, w0, p.base); Yb = lb @ LUMA
    mx = rgb.max(-1).astype(float)
    grey = (mx - rgb.min(-1)) <= 4
    q = 1 - smoothstep(p.clip_lo, p.clip_hi, mx)                       # 1: colour believed, 0: burnt out
    q = np.where(m, ndimage.gaussian_filter(q * m, 0.6) / np.maximum(ndimage.gaussian_filter(m.astype(float), 0.6), 1e-6), 1)
    g = Grid(m)
    y = np.log(Yb + EPS)[m]; s0 = np.log(S0)[m]
    ch = (lb / (lb.sum(-1, keepdims=True) + 0.02))[m]
    dy = y[g.a] - y[g.b]; dc = np.linalg.norm(ch[g.a] - ch[g.b], axis=-1)
    w = p.floor + (1 - p.floor) * np.exp(-(dy / p.sig_y) ** 2 - (dc / p.sig_c) ** 2)
    lam = (p.clip_keep + (1 - p.clip_keep) * q[m]) / p.reach ** 2
    sol = g.solver(lam, w)
    a = sol.solve(lam * (y - s0))                                      # ln paint, slow part
    a1 = a if state is None or not p.even else a + p.even * (usual(state, ch, a, p) - a)
    S = np.exp(y - a1)
    # a burnt texel only says that it faces the light: near full light, with a little of the shape's own form
    Sn = q[m] * soft_one(S, p.glow) + (1 - q[m]) * (1 - p.burnt_form * (1 - np.exp(s0)))
    n = turn_to(n0, g.full(Sn, 1.0), p)
    n = unit(nblur(n, m, p.n_blur)) if p.n_blur else n
    # colour of the burnt texels from the unburnt ones of the same paint
    lc = np.log(lb + EPS)[m]
    A = np.stack([sol.solve(lam * (lc[:, k] - s0)) for k in range(3)], -1)
    fill = np.exp(A); fill *= (np.exp(a1) / np.maximum(fill @ LUMA, 1e-6))[:, None]
    fine = np.exp((p.detail - 1) * (np.log(Y + EPS)[m] - y))
    alb = lin[m] * (fine / S)[:, None]
    qq = q[m][:, None]
    mixc = alb * qq + (1 - qq) * fill * ((alb @ LUMA) / np.maximum(np.exp(a1), 1e-6))[:, None]
    mixc = np.where(grey[m][:, None], alb, mixc)
    return dict(n=n, albedo=g.full(mixc), S=g.full(S, 1.0), m=m, q=q, ch=ch[:, :2], a=a)


def soft_one(x, w):
    """x below 1 - w, then a smooth shoulder that reaches 1 only at infinity."""
    k = 1 - w
    return np.where(x > k, k + w * (1 - np.exp(-np.maximum(x - k, 0) / w)), x)


def relight(im, d, p, n=None):
    """The Classic light on the paint. Texels outside the body (thin rim) take the gain of the nearest body texel. Alpha is copied."""
    n = d['n'] if n is None else n
    out = d['albedo'] * (p.k * shade(n, p.l_cc, p.a_cc) ** p.g_cc)[..., None]
    lin = linear(im[..., :3])
    rim = (im[..., 3] > 0) & ~d['m']
    if rim.any():
        g = (nblur(out, d['m'], 1.0) + 1e-4) / (nblur(lin, d['m'], 1.0) + 1e-4)
        far = ndimage.distance_transform_edt(~d['m'], return_distances=False, return_indices=True)
        out[rim] = lin[rim] * g[tuple(far)][rim]
    return write(im, out)


def write(im, out):
    r = im.copy(); q = im[..., 3] > 0
    r[..., :3][q] = np.round(encode(out[q]) * 255).astype(np.uint8)
    return r
