"""Training samples from data/*.npz: paint, light, exposure, blur, palette are mixed anew each time, without rendering. numpy and scipy only.
A sample is GROUP frames of one body: two facings, two neighbouring steps each. Light linear; the same paint and exposure for the whole group."""
import glob, json, os
import numpy as np
from PIL import Image
from scipy import ndimage
HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SURVEY = HERE + '/data/survey.tsv'         # burnt share of every real creature, in percent: one, two, three channels at 250 or more
LUMA = np.array((.2126, .7152, .0722), np.float32); CUT = 250; CUT_LIN = ((CUT / 255 + .055) / 1.055) ** 2.4
# what real bodies never leave, as measured: key and ambient of the Enhanced light; how blurred or sharpened the real frames are against renders
KEY = (.70, .82); BLUR, SHARPEN = (.0, .45), (.0, .45); BIG = 176      # longest side of a picture in texels, larger ones are cropped


def encode(x): x = np.clip(x, 0, 1); return np.where(x <= .0031308, x * 12.92, 1.055 * np.maximum(x, 1e-9) ** (1 / 2.4) - .055)
def linear(x): return np.where(x <= .04045, x / 12.92, ((x + .055) / 1.055) ** 2.4)


def noise(P, scale, rng):
    L = rng.uniform(-1, 1, (16, 16, 16)).astype(np.float32); q = P / np.asarray(scale, np.float32) + 50.37; i = np.floor(q).astype(int); f = q - i; f = f * f * (3 - 2 * f); r = 0.
    for a in (0, 1):
        for b in (0, 1):
            for c in (0, 1): r = r + (f[:, 0] if a else 1 - f[:, 0]) * (f[:, 1] if b else 1 - f[:, 1]) * (f[:, 2] if c else 1 - f[:, 2]) * L[(i[:, 0] + a) % 16, (i[:, 1] + b) % 16, (i[:, 2] + c) % 16]
    return r


def colour(rng, lo=.03, hi=.6):
    import colorsys
    h = rng.normal(.07, .035) if rng.random() < .6 else rng.random(); return np.array(colorsys.hsv_to_rgb(h % 1, rng.beta(1.5, 1.8), 1), np.float32) * np.exp(rng.uniform(np.log(lo), np.log(hi)))


def repaint(P, rng):
    """A new paint for places P on the resting body: cloth and armour regions with sharp borders, then belly, spots, bands or patches"""
    size = np.ptp(P, 0).max() + 1; n = int(rng.integers(1, 8)); S = P[rng.integers(len(P), size=n)]; A = np.exp(rng.normal(0, .5, (n, 3))); d = np.stack([(np.abs(P - s) * a).sum(1) if rng.random() < .5 else np.linalg.norm((P - s) * a, axis=1) for s, a in zip(S, A)], 1) + size * .05 * noise(P, size * .08, rng)[:, None]
    C = np.stack([colour(rng) for _ in range(n)]); c = C[d.argmin(1)]
    for _ in range(int(rng.integers(0, 3))):
        k = rng.integers(4); two = colour(rng)
        if k == 0: w = noise(P, rng.uniform(3, 9), rng) > rng.uniform(.1, .5)
        elif k == 1: v = rng.normal(size=3); v /= np.linalg.norm(v); w = np.sin(P @ v / rng.uniform(1.2, 4.5) + 2 * noise(P, 12, rng)) > rng.uniform(-.3, .8)
        elif k == 2: w = noise(P, rng.uniform(12, 30), rng) > 0
        else: z = (P[:, 2] - P[:, 2].min()) / (np.ptp(P[:, 2]) + 1); w = np.clip((rng.uniform(.3, .7) - z) * 4, 0, 1)
        c = c + (two - c) * (w * rng.uniform(.4, 1))[:, None]
    return c


class Bodies:
    def __init__(self, names, share=.45, seed=0, hard=.4, hint=False):
        """share: how often the paint is replaced; hard: how often the burnt share is drawn evenly up to 35 % instead of from the survey"""
        self.Z = {}; self.share, self.hard, self.hint = share, hard, hint
        for n in names:
            z = np.load(f'{HERE}/data/{n}.npz'); self.Z[n] = {k: z[k] for k in z.files if k != 'info'}
        self.names = list(names); t = np.genfromtxt(SURVEY, names=True, delimiter='\t'); self.survey = (t['ec1'] + t['ec2'] + t['ec3']) / 100; self.survey = self.survey[(t['texels'] > 250) & (self.survey < .6)]

    def sample(self, rng, name=None):
        name = name or self.names[rng.integers(len(self.names))]; Z = self.Z[name]; keys = [k[:-5] for k in Z if k.endswith('.next')]; views = sorted({k.split('-')[1] for k in keys}); vs = rng.choice(views, 2, replace=len(views) < 2); F = []
        for v in vs: k = rng.choice([int(q.split('-')[0]) for q in keys if q.split('-')[1] == v]); F += [(f'{k}-{v}', Z[f'{k}-{v}.next']), (f'{k + 1}-{v}', None)]
        return self.mix([Z[f + '.maps'].astype(np.float32) for f, _ in F], [n for _, n in F], rng, name)

    def mix(self, M, nexts, rng, name=''):
        # paint
        own = [m[..., 1:4] for m in M]; on = [m[..., 0] > 0 for m in M]; rest = []
        for m, o in zip(M, on):
            bad = (m[..., 12] > 900) | ~o; r = m[..., 12:15]
            if bad.all(): rest.append(r * 0)
            else: i = ndimage.distance_transform_edt(bad, return_distances=False, return_indices=True); rest.append(r[i[0], i[1]])
        P = np.concatenate([r[o] for r, o in zip(rest, on)]); A = np.concatenate([a[o] for a, o in zip(own, on)]); mode = rng.random()
        if mode < self.share or A.std() < .004: A = repaint(P, rng)
        elif mode < self.share + .3:
            R = np.eye(3) * rng.uniform(.6, 1) + rng.dirichlet((1, 1, 1), 3) * rng.uniform(0, .7); A = A @ R.T.astype(np.float32) * np.exp(rng.normal(0, .25, 3)); g = A @ LUMA; A = g[:, None] + (A - g[:, None]) * rng.uniform(.3, 1.3)
        A = np.maximum(A, .004); l = np.exp(np.log(A @ LUMA).mean()); A = A * np.exp(np.clip(np.log(np.exp(rng.uniform(np.log(.05), np.log(.4))) / l), -1.2, 1.2)); g = rng.uniform(1.2, 2.6) * np.exp(rng.normal(0, .35, 3)); A = A * np.exp(rng.uniform(0, .5) * noise(P, g, rng) + rng.uniform(0, .25) * noise(P, g * 2.7, rng))[:, None]
        if rng.random() < .3: A = A * np.exp(.12 * np.stack([noise(P, 5, rng) for _ in range(3)], 1))
        A = np.clip(A, .003, .9); own = []; i = 0
        for o in on: q = np.zeros((*o.shape, 3), np.float32); n = o.sum(); q[o] = A[i:i + n]; i += n; own.append(q)
        # light and exposure
        key = rng.uniform(*KEY); s = rng.uniform(.05, .9); tint = np.exp(rng.normal(0, .02, 3)).astype(np.float32); lit = [a * (key * m[..., 4:5] + (1 - key) * m[..., 5:6]) * tint for a, m in zip(own, M)]; gl = [s * m[..., 7:8] * np.ones(3, np.float32) for m in M]; top = np.concatenate([(a + b)[m[..., 0] > .9].max(-1) for a, b, m in zip(lit, gl, M)])
        want = rng.uniform(0, .35) if rng.random() < self.hard else self.survey[rng.integers(len(self.survey))]; e = CUT_LIN / max(np.quantile(top, 1 - want), 1e-3) if want > .0005 else rng.uniform(.3, 1) / max(np.quantile(top, .999), 1e-3); e = float(np.clip(e, .4, 9))
        true = [(a + b) * e for a, b in zip(lit, gl)]; blur, sharp, before = (rng.uniform(*BLUR), 0.) if rng.random() < .6 else (0., rng.uniform(*SHARPEN)), 0, rng.random() < .5; blur, sharp = blur
        def soften(x, al):
            w = (al > 0).astype(np.float32)
            if blur > .25 or sharp > .02:
                b = blur if blur > .25 else .8; d = np.maximum(ndimage.gaussian_filter(w, b), 1e-3); q = np.stack([ndimage.gaussian_filter(x[..., c] * w, b) for c in range(3)], -1) / d[..., None]; x = q if blur > .25 else np.maximum(x + sharp * (x - q), 0)
            return x * w[..., None]
        pics = [encode(soften(t, m[..., 0]) if before else t) for t, m in zip(true, M)]; pics = [p if before else np.clip(soften(p, m[..., 0]), 0, 1) for p, m in zip(pics, M)]; pics = [np.round(p * 255).astype(np.uint8) for p in pics]
        if rng.random() < .8:
            q = np.concatenate([p[o] for p, o in zip(pics, on)]); q = np.asarray(Image.fromarray(q[None]).quantize(int(rng.integers(96, 257)), method=Image.Quantize.MEDIANCUT, dither=Image.Dither.NONE).convert('RGB'))[0]; i = 0
            for p, o in zip(pics, on): n = o.sum(); p[o] = q[i:i + n]; i += n
        out = []
        for m, a, t, p, nx in zip(M, own, true, pics, nexts): out.append(dict(pic=p, alpha=np.round(m[..., 0] * 255).astype(np.uint8), true=t.astype(np.float32) / e, want=(a * (.5 * m[..., 6:7] + .5 * m[..., 5:6])).astype(np.float32), n=m[..., 8:11], depth=m[..., 11], part=m[..., 15], next=nx))
        if self.hint:          # what the procedural way makes of the same pictures: burnt colour rebuilt (linear, above 1 where cut), and evened
            import classic
            for f, h in zip(out, zip(*classic.hints([np.dstack((f['pic'], f['alpha'])) for f in out]))): f['hint'] = np.concatenate((h[0], classic.TO[h[1][..., :3]]), -1).astype(np.float32) * (f['alpha'] > 0)[..., None]
        return dict(name=name, e=e, frames=out)


def stack(groups, size=None):
    """Frames of all groups in one batch, centred on a common size that is a multiple of 16; next becomes an index into the flat batch"""
    fr = [f for g in groups for f in g['frames']]; H, W = (min(BIG, 16 * -(-max(f['pic'].shape[i] for f in fr) // 16)) for i in (0, 1)) if size is None else size; B = len(fr); z = lambda *c: np.zeros((B, H, W, *c), np.float32); o = dict(pic=z(3), alpha=z(), true=z(3), want=z(3), n=z(3), depth=z(), part=z(), next=np.full((B, H, W), -1, np.int64)); place = []; o.update(dict(hint=z(6)) if 'hint' in fr[0] else {})
    for i, f in enumerate(fr):
        h, w = f['pic'].shape[:2]; sy, sx = max(0, (h - H) // 2), max(0, (w - W) // 2); dy, dx = max(0, (H - h) // 2), max(0, (W - w) // 2); hh, ww = min(h, H), min(w, W); place.append((sy, sx, dy, dx, hh, ww, w))
        for k in o:
            if k != 'next': o[k][i, dy:dy + hh, dx:dx + ww] = f[k][sy:sy + hh, sx:sx + ww]
    for i, f in enumerate(fr):
        if f['next'] is None: continue
        sy, sx, dy, dx, hh, ww, _ = place[i]; n = f['next'][sy:sy + hh, sx:sx + ww]; ty, tx, ey, ex, h2, w2, wn = place[i + 1]; y, x = n // wn - ty, n % wn - tx; ok = (n >= 0) & (y >= 0) & (x >= 0) & (y < h2) & (x < w2); o['next'][i, dy:dy + hh, dx:dx + ww] = np.where(ok, ((i + 1) * H + y + ey) * W + x + ex, -1)
    o['pic'] /= 255; o['alpha'] /= 255; o['e'] = np.repeat([g['e'] for g in groups], [len(g['frames']) for g in groups]).astype(np.float32); o['group'] = np.repeat(np.arange(len(groups)), [len(g['frames']) for g in groups]); return o
