"""Even out the baked light of the Enhanced creatures without normals. Linear light throughout; alpha is never touched.

1. Once per BODY, over all its frames: a histogram of (ln brightness, ln R/G, ln B/G). One paint seen under changing light is a column in it: the same
   colour from dark to bright. Every cell climbs (mean shift) to the most common brightness of its column; that is the usual brightness of its paint.
   Two paints with a gap between them, a black mane and a tan coat, keep two summits. Nothing here depends on a single frame.
2. Per texel: light = ln brightness minus the usual brightness of its paint, held within what the baked light can do, then blurred inside the silhouette.
3. The blurred light is divided out; exposure and a shoulder for highlights follow; the colour that the light added is taken out; the rim and the inner
   shadows get a little darker, as in the Classic art."""
import json
from pathlib import Path
import numpy as np
from PIL import Image
from scipy import ndimage

LUMA = np.array([0.2126, 0.7152, 0.0722])
FLOOR = 0.01                 # added to linear brightness before a logarithm
CHROMA_FLOOR = 0.003         # the same for the colour ratios
MIN_COLOUR = 0.3             # least share of a texel's colour that survives the colour correction
SOLID = 250
_T = np.arange(256) / 255.0
TO_LINEAR = np.where(_T <= 0.04045, _T / 12.92, ((_T + 0.055) / 1.055) ** 2.4)

# lengths marked H are in body heights
P = dict(
    pre=1.0,                                        # blur before a texel is looked up in the table, texels
    paint_l=0.35, paint_c=0.15,                     # width of the mean shift in ln brightness and in the ln colour ratios
    limit=0.6,                                      # most the baked light brightens or darkens, ln (measured: 0.27 to 0.89 of full, +-0.6)
    common=0.35, common_hi=0.08, doubt=0.25,        # cells rarer than this share of their summit count less (darker than it / brighter than it)
    slow=0.03,                                      # blur of the light, H
    k=0.95,                                         # share of the light divided out
    tilt=0.4,                                       # ln gain per H from the screen's left to its right: what is left of the light from the left
    exposure=0.80, knee=0.25, white=0.74,           # linear gain; the shoulder starts at knee and never reaches white
    colour=0.8, colour_limit=0.5, colour_blur=0.8,  # share of the light's own colour taken out, its limit in ln, blur in texels
    recover=0.8, recover_reach=0.06, recover_tol=0.45,  # burnt-out texels take the colour of their surroundings: share, reach H, most distant colour in ln
    crease=0.3, crease_reach=0.025,                 # what is darker than its surroundings (H) is darkened further
    rim=0.35, rim_width=0.02,                       # darkening at the silhouette, and how fast it fades, H
    sat=0.92,                                       # on the ln colour ratios
)

L_LO, L_STEP, L_N = -4.7, 0.15, 33                  # the histogram's axes
C_LO, C_STEP, C_N = -2.4, 0.12, 41


def encode(lin):
    lin = np.clip(lin, 0, 1)
    return np.where(lin <= 0.0031308, lin * 12.92, 1.055 * lin ** (1 / 2.4) - 0.055)


def nblur(x, w, sigma):
    """Gaussian blur of x under weight w: no colour crosses the silhouette."""
    d = np.maximum(ndimage.gaussian_filter(w, sigma, mode='constant'), 1e-9)
    if x.ndim == 3:
        return np.stack([ndimage.gaussian_filter(x[..., k] * w, sigma, mode='constant') / d for k in range(x.shape[2])], -1)
    return ndimage.gaussian_filter(x * w, sigma, mode='constant') / d


def ratios(lin):
    f = CHROMA_FLOOR
    return np.stack((np.log((lin[..., 0] + f) / (lin[..., 1] + f)), np.log((lin[..., 2] + f) / (lin[..., 1] + f))), -1)


def features(im, p):
    b = nblur(TO_LINEAR[im[..., :3]], im[..., 3] / 255.0, p['pre'])
    return np.concatenate((np.log(b @ LUMA + FLOOR)[..., None], ratios(b)), -1)


def cell(q):
    return ((q - (L_LO, C_LO, C_LO)) / (L_STEP, C_STEP, C_STEP)).clip(0, (L_N - 1.001, C_N - 1.001, C_N - 1.001))


def paint_table(hist, p):
    """Per cell: ln brightness and the two ln ratios of its paint's summit, the drift of that paint's colour at the cell's own brightness;
    and how common the cell is beside its summit."""
    sc = np.array((p['paint_l'] / L_STEP, p['paint_c'] / C_STEP, p['paint_c'] / C_STEP), np.float32)
    occ = np.argwhere(hist > 0).astype(np.float32); hw = hist[hist > 0].astype(np.float32)
    todo = np.argwhere(ndimage.binary_dilation(hist > 0, iterations=1)); x = todo.astype(np.float32)

    def shift(x, sc):
        out, den = np.empty_like(x), np.empty(len(x), np.float32)
        for i in range(0, len(x), 512):
            d = (x[i:i + 512, None] - occ[None]) / sc; k = np.exp(-0.5 * (d * d).sum(-1)) * hw
            den[i:i + 512] = k.sum(1); out[i:i + 512] = (k @ occ) / np.maximum(k.sum(1), 1e-20)[:, None]
        return out, den

    y, den0 = shift(x, sc); act = np.arange(len(x))
    for _ in range(80):
        z, _d = shift(y[act], sc); mv = np.abs(z - y[act]).max(1); y[act] = z; act = act[mv > 0.01]
        if not len(act): break
    _, den1 = shift(y, sc)
    r = x.copy(); sc2 = sc * np.array((0.7, 1.3, 1.3), np.float32)      # the same climb with the brightness held: the paint's colour at this brightness
    for _ in range(25): r[:, 1:] = shift(r, sc2)[0][:, 1:]
    T = np.full(hist.shape + (5,), np.nan); D = np.zeros(hist.shape); i = tuple(todo.T)
    T[i] = np.concatenate((np.array((L_LO, C_LO, C_LO)) + y * np.array((L_STEP, C_STEP, C_STEP)), (r - y)[:, 1:] * C_STEP), 1)
    D[i] = den0 / np.maximum(den1, 1e-20)
    return T, D


def paint_light(im, body, p):
    """The slow light map (ln), the light of each single texel, the table's row of each texel, and the colour the light added (two ln ratios)."""
    w = im[..., 3] / 255.0; q = features(im, p); g = cell(q); T, D = body['table']
    t = T[tuple(np.moveaxis(np.round(g).astype(int), -1, 0))]; miss = np.isnan(t[..., 0])
    t = np.where(miss[..., None], np.concatenate((q, 0 * q[..., 1:]), -1), t)
    d = np.where(miss, 0, ndimage.map_coordinates(D, np.moveaxis(g, -1, 0), order=1))
    L = p['limit'] * np.tanh((q[..., 0] - t[..., 0]) / p['limit'])
    d = np.minimum(d / np.where(L > 0, p['common_hi'], p['common']), 1)
    sig = max(p['slow'] * body['H'], 0.7); c = w * d; blur = lambda a: ndimage.gaussian_filter(a, sig)
    cl = p['colour_limit']; drift = nblur(cl * np.tanh(t[..., 3:] / cl) * d[..., None], w, p['colour_blur'])
    return blur(c * L) / np.maximum(blur(np.maximum(c, p['doubt'] * w)), 1e-9), L * d, t, drift


def shoulder(x, p):
    k, m = p['knee'], p['white']
    return np.where(x < k, x, k + (m - k) * (1 - np.exp(-(np.maximum(x, k) - k) / (m - k))))


def relight(im, body, p, piv, s=None, drift=None):
    """im: RGBA uint8, piv: the ground anchor in the picture. s and drift may be handed in, as when they are read from a stored map."""
    if s is None: s, _, _, drift = paint_light(im, body, p)
    H = body['H']; w = im[..., 3] / 255.0
    lin = TO_LINEAR[im[..., :3]]; Y = lin @ LUMA; l = np.log(Y + FLOOR); col = ratios(lin)
    # brightness: the light divided out, then exposure and shoulder on the slow part, so that the detail is not flattened
    dl = -p['k'] * s + p['tilt'] * (np.arange(im.shape[1]) + 0.5 - piv[0]) / H
    yb = np.maximum(np.exp(nblur(l + dl, w, 1.0)) - FLOOR, 1e-4)
    gain = np.exp(dl) * shoulder(yb * p['exposure'], p) / yb
    gain = gain * np.exp(p['crease'] * np.clip(nblur(l, w, 0.6) - nblur(l, w, max(p['crease_reach'] * H, 1.2)), -0.8, 0))
    # colour: the light's own colour goes; burnt-out texels take the colour around them when it is not another paint's
    c2 = col - p['colour'] * drift
    c2 = col * np.maximum(c2 / np.where(np.abs(col) < 1e-6, 1e-6, col), MIN_COLOUR)
    hot = np.clip((lin.max(-1) - 0.6) / 0.35, 0, 1); own = nblur(col, w, 0.7)
    near = nblur(col, w * (1 - hot) * (Y > 0.02) + 1e-6, p['recover_reach'] * H)
    c2 = c2 + (p['recover'] * hot * np.exp(-((near - own) ** 2).sum(-1) / p['recover_tol'] ** 2))[..., None] * (near - own)
    c2 = c2 * p['sat']
    # back to rgb of brightness y0
    r = np.exp(c2[..., 0]); b = np.exp(c2[..., 1]); o = np.stack((r, np.ones_like(r), b), -1); y0 = Y * gain; f = CHROMA_FLOOR * gain
    rgb = np.maximum(o * ((y0 + f) / (o @ LUMA))[..., None] - f[..., None], 0); rgb *= (y0 / np.maximum(rgb @ LUMA, 1e-6))[..., None]
    mx = rgb.max(-1); t = np.where(mx > 0.98, (0.98 - y0) / np.maximum(mx - y0, 1e-6), 1)[..., None]      # out of range: towards its own grey
    rgb = y0[..., None] + (rgb - y0[..., None]) * np.clip(t, 0, 1)
    grey = im[..., :3].max(-1) == im[..., :3].min(-1); rgb[grey] = y0[grey][:, None]
    # the rim
    dist = ndimage.distance_transform_edt(np.pad(im[..., 3] >= 128, 1))[1:-1, 1:-1]
    rgb *= (1 - p['rim'] * np.exp(-np.maximum(dist - 1, 0) / (p['rim_width'] * H)))[..., None]
    out = np.dstack((np.round(encode(rgb) * 255).astype(np.uint8), im[..., 3]))
    # exactly grey texels are the ones the game tints by hue: grey stays grey, coloured stays coloured
    y, x = np.nonzero(~grey & (out[..., :3].max(-1) == out[..., :3].min(-1))); c = im[y, x, :3].argmax(-1)
    v = out[y, x, c]; out[y, x, c] = np.where(v < 255, v + 1, v); z = v == 255; out[y[z], x[z], (c[z] + 1) % 3] = 254
    e = im[..., 3] == 0; out[e, :3] = im[e, :3]
    return out


def clip_frames(d):
    """direction, file name, RGBA, ground anchor in the picture"""
    m = json.loads((Path(d) / 'manifest.json').read_text())
    for v in m['views']:
        for s in v['slots']:
            if s['status'] == 'present':
                yield v['direction'], s['png'], np.asarray(Image.open(Path(d) / s['png']).convert('RGBA')), np.subtract(s['anchor_px'], v['offset_px']).astype(float)


def siblings(clip_dir):
    """Every exported clip of the same body of the same package: the whole creature the values are taken from."""
    clip_dir = Path(clip_dir).resolve(); m = json.loads((clip_dir / 'manifest.json').read_text()); key = (m['family'], m['body'])
    out = []
    for f in sorted(clip_dir.parent.glob('*/manifest.json')):
        if f.parent.name.split('-')[0] != clip_dir.name.split('-')[0]: continue
        o = json.loads(f.read_text())
        if (o['family'], o['body']) == key: out.append(f.parent)
    return out


def body_values(clip_dir, p, every=2):
    """What belongs to the whole creature: its height (median over the frames of all its clips) and the table of its paints."""
    H = []; hist = np.zeros((L_N, C_N, C_N))
    for d in siblings(clip_dir):
        for i, (_, _, im, _) in enumerate(clip_frames(d)):
            if i % every: continue
            y = np.nonzero((im[..., 3] >= 128).any(1))[0]
            if not len(y): continue
            H.append(y[-1] - y[0] + 1)
            np.add.at(hist, tuple(np.round(cell(features(im, p)[im[..., 3] >= SOLID])).astype(int).T), 1.0)
    return dict(H=float(np.median(H)), table=paint_table(hist / hist.sum(), p))
