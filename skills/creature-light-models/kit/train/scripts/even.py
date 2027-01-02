"""Copy of data/mix/mix.py that also takes frames in linear light with values above 1 (argument rebuilt), as repair.py gives them. Its own text follows.
Even out the baked light of the Enhanced mobiles, second version: one small table per body, a cheap normal made of the silhouette, no neighbouring frame, no other facing.
Linear light; 'ln' is the natural logarithm; alpha is only a weight and is never changed. H is the body's height in texels."""
import json
from pathlib import Path
import numpy as np
from PIL import Image
from scipy import ndimage

LUMA = np.array([0.2126, 0.7152, 0.0722])
EPS = 0.004                                        # keeps the logarithm of black finite
_T = np.arange(256) / 255.0
TO_LINEAR = np.where(_T <= 0.04045, _T / 12.92, ((_T + 0.055) / 1.055) ** 2.4)

P = dict(
    pre=1.2,                                       # blur that parts light from fine detail, texels
    side=0.25, up=0.45, dome_a=0.05, dome_b=0.12,  # light predicted from the cheap normal, ln per unit: from the screen's left, from above; the two blurs of the silhouette it comes from, H
    reach=0.15, sig_y=0.16, sig_c=0.035, floor=0.0005, iters=1.0,     # edge-stopping mean: reach in H; steps of ln brightness and of colour share that count as an edge of paint; what passes any edge; solver steps in H
    burnt_lo=232, burnt_hi=252,                    # largest channel from which a texel counts as burnt out, and wholly
    even=0.9, steps=3, step_max=0.8,               # share of the way to the paint's usual brightness, look-ups to find it, longest way, ln
    paint_c=0.03, paint_a=0.45,                    # how unlike two texels of one paint may be: colour share, ln brightness
    shadow=0.4, light_burnt=0.25,                  # share of the light kept where it is darker than usual, and where it is burnt; other highlights go
    detail=0.15,                                   # fine contrast added
    recolour=1.0, near_lo=0.05, near_hi=0.35,      # burnt texels: share of the way to the unburnt paint they are connected to in this frame; share of unburnt paint in reach from which that is done, and wholly
    real=0.35,                                     # weight of the unburnt texels of a burnt texel's colour in the body: they say that it is a paint of its own
    white_lo=0.01, white_hi=0.06,                  # distance from grey, in colour shares, at which a texel counts as white, and as coloured
    free_grey=0,                                   # 1: burnt texels that are exactly grey may take the colour too
    rim=0.0, rim_width=0.02,                       # darkening at the silhouette (mix had 0.35), and its width in H: the game draws its own line, and this one greys horns, claws and thin limbs
    outline=0.0, outline_dark=0.85,                # darkening of the outermost texel, its share at outline 1
    tone=0.0, tone_gain=0.6,                       # towards Classic: ln brightness taken off at tone 1
    strength=1.0,                                  # 0 = the source
)
STEP_C, STEP_A, LOW_A = 0.02, 0.1, -6.0            # table steps in the red and green shares and in ln brightness; lowest ln brightness
SIZE = (51, 51, 80)
SAMPLE = 4                                         # every so many frames of a body fill its table


def encode(lin): return np.where(lin <= 0.0031308, lin * 12.92, 1.055 * np.maximum(lin, 1e-9) ** (1 / 2.4) - 0.055)


def smoothstep(a, b, x):
    t = np.clip((x - a) / (b - a), 0, 1); return t * t * (3 - 2 * t)


def off_grey(share): return np.sqrt(((share - 1 / 3) ** 2).sum(-1))


def blur(x, w, s):
    """Gaussian blur of x under weight w: nothing crosses the silhouette."""
    g = lambda q: ndimage.gaussian_filter(q, (s, s) + (0,) * (q.ndim - 2), mode='constant'); d = np.maximum(g(w), 1e-9)
    return g(x * w) / d if x.ndim == 2 else g(x * w[..., None]) / d[..., None]


class Mean:
    """The f with (lam + Laplacian of the links) f = lam x: a mean over reach texels that stops at edges, by conjugate gradient."""
    def __init__(self, m, lam, right, down, n):
        self.lam, self.r, self.d, self.n = np.where(m, lam, 0), right, down, n
        self.diag = self.lam + 1e-12; self.diag[:, 1:] += right; self.diag[:, :-1] += right; self.diag[1:] += down; self.diag[:-1] += down
    def mul(self, x):
        y = self.diag[..., None] * x; r, d = self.r[..., None], self.d[..., None]
        y[:, 1:] -= r * x[:, :-1]; y[:, :-1] -= r * x[:, 1:]; y[1:] -= d * x[:-1]; y[:-1] -= d * x[1:]; return y
    def __call__(self, x, start=None):
        """x: h w c"""
        x = x * self.lam[..., None]; f = np.zeros_like(x) if start is None else start.copy(); r = x - self.mul(f); inv = 1 / self.diag[..., None]; z = inv * r; s = z.copy(); rz = (r * z).sum((0, 1))
        for _ in range(self.n):
            q = self.mul(s); a = rz / np.maximum((s * q).sum((0, 1)), 1e-30); f += a * s; r -= a * q; z = inv * r; n = (r * z).sum((0, 1)); s = z + n / np.maximum(rz, 1e-30) * s; rz = n
        return f


def cheap_light(im, p, H):
    """ln of the light from the screen's left and from above on a body as round as its blurred silhouette, mean 0 over the frame."""
    s = np.pad((im[..., 3] >= 128).astype(float), 2); gx = gy = 0
    for w in (p['dome_a'] * H, p['dome_b'] * H):
        y, x = np.gradient(ndimage.gaussian_filter(s, w, mode='constant')); gx = gx - x * w * 1.25; gy = gy + y * w * 1.25      # 1.25: a straight edge gives 1/2 per width
    n = np.maximum(np.hypot(gx, gy), 1); gx, gy = (q[2:-2, 2:-2] for q in (gx / n, gy / n)); m = im[..., 3] >= 128             # normal to the right and up
    f = -p['side'] * gx + p['up'] * gy; return f - (f[m].mean() if m.any() else 0)


def look(im, p, H, rebuilt=None):
    """What one frame says by itself: blurred colour b, cheap light s, ln brightness y of b without s, colour shares ch, trust q (0 = burnt out), and a = the mean of y within one paint."""
    al = im[..., 3] / 255.0; m = im[..., 3] > 0; lin = TO_LINEAR[im[..., :3]] if rebuilt is None else rebuilt
    b = np.maximum(blur(lin, al, p['pre']), 0); s = cheap_light(im, p, H); y = np.where(m, np.log(b @ LUMA + EPS) - s, 0); ch = b / (b.sum(-1, keepdims=True) + 0.02)
    q = blur(1 - smoothstep(p['burnt_lo'], p['burnt_hi'], im[..., :3].max(-1).astype(float)), al, 0.6) if rebuilt is None else np.ones(al.shape)
    link = lambda ax: p['floor'] + (1 - p['floor']) * np.exp(-(np.diff(y, axis=ax) / p['sig_y']) ** 2 - (np.diff(ch, axis=ax) ** 2).sum(-1) / p['sig_c'] ** 2)
    g = Mean(m, al / (p['reach'] * H) ** 2, np.where(m[:, 1:] & m[:, :-1], link(1), 0), np.where(m[1:] & m[:-1], link(0), 0), int(p['iters'] * H))
    return dict(m=m, al=al, lin=lin, b=b, s=s, y=y, ch=ch, q=q, g=g, a=g(y[..., None], y[..., None])[..., 0])


def body_tables(frames, p, rebuilt=None):
    """frames: every RGBA frame of the body.
    H; usual: the usual ln brightness of a paint, by (red share, green share, ln brightness); burnt: by the red and green shares, how likely a burnt texel of such a colour is burnt paint and not a pale paint."""
    rebuilt = rebuilt or [None] * len(frames); keep = [(im, r) for im, r in zip(frames, rebuilt) if (im[..., 3] >= 128).any()]; frames = [im for im, _ in keep]; H = float(np.median([np.ptp(np.nonzero((im[..., 3] >= 128).any(1))[0]) + 1 for im in frames]))
    n, sy = np.zeros(SIZE), np.zeros(SIZE); good, bad = np.zeros(SIZE[:2]), np.zeros(SIZE[:2])
    for im, r in keep[::1 if rebuilt[0] is not None else SAMPLE]:
        d = look(im, p, H, r); s = im[..., 3] >= 128; q = d['q'][s]
        i = tuple(np.clip(np.round(v).astype(int), 0, k - 1) for v, k in zip((d['ch'][s][:, 0] / STEP_C, d['ch'][s][:, 1] / STEP_C, (d['a'][s] - LOW_A) / STEP_A), SIZE))
        np.add.at(n, i, 1); np.add.at(sy, i, d['a'][s]); np.add.at(good, i[:2], q); np.add.at(bad, i[:2], 1 - q)
    f = lambda t: ndimage.gaussian_filter(t, [p['paint_c'] / STEP_C] * 2 + [p['paint_a'] / STEP_A] * (t.ndim - 2), mode='constant'); tiny = 1e-6 * n.sum(); good, bad = f(good), f(bad)
    return dict(H=H, usual=(f(sy) + tiny * (LOW_A + STEP_A * np.arange(SIZE[2]))) / (f(n) + tiny), burnt=bad / (bad + p['real'] * good + tiny), cells=int((n > 0).sum()))


def at(table, *place): return ndimage.map_coordinates(table, place, order=1, mode='nearest')


def relight(im, body, p, rebuilt=None):
    """rebuilt: linear light of im with its burnt channels given back, values above 1 allowed: then nothing counts as burnt and no colour is replaced here"""
    H = body['H']; d = look(im, p, H, rebuilt); al, lin, y, ch, q, a = (d[k] for k in ('al', 'lin', 'y', 'ch', 'q', 'a')); r, g = ch[..., 0] / STEP_C, ch[..., 1] / STEP_C; Y = lin @ LUMA
    t = a
    for _ in range(int(p['steps'])): t = at(body['usual'], r, g, (t - LOW_A) / STEP_A)
    base = a + p['even'] * np.clip(t - a, -p['step_max'], p['step_max'])           # what the paint's brightness here should be
    light = np.where(d['m'], y - base, 0)
    gain = (np.where(light < 0, p['shadow'], p['light_burnt'] * (1 - q)) - 1) * light - d['s'] + p['detail'] * (np.log(Y + EPS) - np.log(d['b'] @ LUMA + EPS))
    # burnt texels take the colour of the unburnt paint they are connected to in this frame; without any they stay as they are
    w = p['recolour'] * at(body['burnt'], r, g) * (1 - q); out, free = lin, None
    if not p['free_grey']: w = w * smoothstep(p['white_lo'], p['white_hi'], off_grey(ch))      # exactly grey texels must stay grey: no hard edge around them
    if w.max() > 0.01:
        v = d['g'](np.dstack((np.log(d['b'] + EPS), np.ones(y.shape))) * q[..., None]); paint = np.clip(v[..., :3] / np.maximum(v[..., 3:], 1e-6), np.log(EPS), 0); w = w * smoothstep(p['near_lo'], p['near_hi'], v[..., 3])
        out = lin * np.exp(w[..., None] * (paint - np.log(d['b'] + EPS))); out = out * (Y / np.maximum(out @ LUMA, 1e-6))[..., None]        # only the ratios of the channels change
        if p['free_grey']: e = np.exp(paint); free = (w > 0) & (off_grey(e / e.sum(-1, keepdims=True)) > p['white_lo'])                      # beside grey paint they stay grey
    dist = ndimage.distance_transform_edt(np.pad(im[..., 3] >= 128, 1))[1:-1, 1:-1]                    # 1 on the outermost solid texels
    k = np.exp(gain - p['tone'] * p['tone_gain']) * (1 - p['rim'] * np.exp(-np.maximum(dist - 1, 0) / (p['rim_width'] * H))) * (1 - p['outline'] * p['outline_dark'] * np.clip(2 - dist, 0, 1))
    if rebuilt is not None: free = np.ones(y.shape, bool)                            # a rebuilt texel is grey only if its paint is: no lock needed
    return write(im, shoulder(lin + p['strength'] * (out * k[..., None] - lin)) if rebuilt is not None else lin + p['strength'] * (out * k[..., None] - lin), free if p['strength'] else None)


KNEE = 0.75


def shoulder(x):
    """Into the range without cutting: from KNEE on the largest channel bends towards 1, and the others keep their ratio to it"""
    m = np.maximum(x.max(-1), 1e-9); t = np.where(m > KNEE, KNEE + (1 - KNEE) * (1 - np.exp(-(np.maximum(m, KNEE) - KNEE) / (1 - KNEE))), m); return x * (t / m)[..., None]


def write(im, out, free=None):
    """To 8 bit. Too bright texels move towards their own grey. Exactly grey texels stay exactly grey but for those in free, coloured ones never become grey."""
    Y = out @ LUMA; mx = out.max(-1); t = np.where(mx > 1, (1 - Y) / np.maximum(mx - Y, 1e-6), 1)[..., None]; out = Y[..., None] + (out - Y[..., None]) * np.clip(t, 0, 1)
    rgb = im[..., :3]; grey = rgb.max(-1) == rgb.min(-1); lock = grey if free is None else grey & ~free; out[lock] = Y[lock][:, None]
    r = im.copy(); v = im[..., 3] > 0; r[..., :3][v] = np.round(encode(np.clip(out[v], 0, 1)) * 255).astype(np.uint8)
    yy, xx = np.nonzero(v & ~grey & (r[..., :3].max(-1) == r[..., :3].min(-1))); c = rgb[yy, xx].argmax(-1); k = r[yy, xx, c]
    r[yy, xx, c] = np.where(k < 255, k + 1, k); z = k == 255; r[yy[z], xx[z], rgb[yy[z], xx[z]].argmin(-1)] = 254
    return r


def clip_frames(d):
    """(file name, RGBA) of every present frame of an exported clip."""
    d = Path(d)
    for v in json.loads((d / 'manifest.json').read_text())['views']:
        for s in v['slots']:
            if s['status'] == 'present': yield s['png'], np.asarray(Image.open(d / s['png']).convert('RGBA'))


def siblings(clip):
    """Every exported clip of the same body beside this one: the table belongs to the whole body."""
    clip = Path(clip).resolve(); key = lambda f: tuple(json.loads(f.read_text())[k] for k in ('family', 'body')); k = key(clip / 'manifest.json')
    return [f.parent for f in sorted(clip.parent.glob(clip.name.rsplit('-', 1)[0] + '-*/manifest.json')) if key(f) == k]
