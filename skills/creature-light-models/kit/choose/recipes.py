"""From a network's map to an evened frame. All in linear light; alpha is never touched; each texel gets one factor for its three colours, so exact greys (the keys of the hue tables) stay exact greys.

  normals   frame / Enhanced light(n) * Classic light(n): the hard light is divided out and the soft one put in its place
  paint     frame * smooth(paint / frame), brightness only: the network says how dark the light has made a place, the frame keeps its own detail and colour
  shading   frame / smooth(shading)
  both      paint, then the Classic light of the normals
  with_mix  the evened frame of the mix (data/mix), moved part of the way to one of the results above, in the smooth part of its brightness only"""
import numpy as np
from kitlib import LUMA, SOLID, nblur, to_linear, to_srgb, unit

# Both lights were measured on real frames of the two clients (data/measure). Axes: x right, y up, z to the viewer.
ENHANCED, E_AMBIENT = unit(np.array((-.27, .82, .50))), .24       # brightness = .24 + .76 * max(n . l, 0)
CLASSIC, C_AMBIENT = unit(np.array((-.03, .24, .97))), .50        # brightness = .50 + .50 * max(n . l, 0)
SMOOTH_NORMALS, SMOOTH_PAINT, SMOOTH_SHADING = 0.0, 1.0, 0.7      # sigma in texels
FLOOR = 0.01                                                      # added before a logarithm
SHARE, SMOOTH_SHARE = 0.5, 2.0                                    # with_mix: how far, and the blur in texels; both found on the two tuning bodies with StableNormal turbo


def lit(n, l, ambient):
    return ambient + (1 - ambient) * np.maximum(n @ l, 0)


def smooth(g, w, sigma):
    return nblur(g, w, sigma) if sigma else np.where(w, g, 0)


def factor(kind, im, maps, sigma=None):
    """Logarithm of the factor for each texel. maps: normal (unit, right axes), albedo (linear), shading (linear)"""
    w = im[..., 3] >= SOLID; pick = lambda d: d if sigma is None else sigma; y = to_linear(im[..., :3] / 255) @ LUMA
    if kind == 'normals':
        n = maps['normal']; return smooth(np.log(lit(n, CLASSIC, C_AMBIENT)) - np.log(lit(n, ENHANCED, E_AMBIENT)), w, pick(SMOOTH_NORMALS))
    if kind in ('paint', 'both'):
        g = smooth(np.log(maps['albedo'] @ LUMA + FLOOR) - np.log(y + FLOOR), w, pick(SMOOTH_PAINT))
        return g + np.log(lit(maps['normal'], CLASSIC, C_AMBIENT)) if kind == 'both' else g
    if kind == 'shading':
        return smooth(-np.log(maps['shading'] @ LUMA + 0.03), w, pick(SMOOTH_SHADING))
    raise ValueError(kind)


def with_mix(im, evened, g, share=SHARE, sigma=SMOOTH_SHARE):
    """Logarithm of the factor for the mix's evened frame. g: what factor() gave for the source im. The mean brightness of the frame stays that of the mix, so that a network cannot make a walk flicker as a whole"""
    w = im[..., 3] >= SOLID
    if not w.any(): return np.zeros(w.shape)
    y, e = (to_linear(q[..., :3] / 255) @ LUMA for q in (im, evened)); d = smooth(g - np.log(e + FLOOR) + np.log(y + FLOOR), w, sigma); return np.where(w, share * (d - d[w].mean()), 0)


def steady(factors, frames):
    """The frames of one facing get the same mean correction. A network judges the brightness of the paint a little differently in each frame; without this a walk flickers"""
    m = [g[f[..., 3] >= SOLID].mean() for g, f in zip(factors, frames)]; return [g + np.mean(m) - q for g, q in zip(factors, m)]


def lstar(y):
    return np.where(y > 216 / 24389, 116 * np.cbrt(np.maximum(y, 0)) - 16, y * 24389 / 27)


def gain(frames, factors, target=None):
    """One gain for a whole body: the mean lightness of its frames becomes target, or stays that of the source, unless that would burn out more than one texel in 200"""
    ws = [f[..., 3] >= SOLID for f in frames]; xs = [to_linear(f[..., :3][w] / 255.) for f, w in zip(frames, ws)]; src = np.concatenate(xs); out = np.concatenate([x * np.exp(g[w])[:, None] for x, g, w in zip(xs, factors, ws)])
    want = lstar(src @ LUMA).mean() if target is None else target; lo, hi = -6., 6.
    for _ in range(40):
        e = (lo + hi) / 2; lo, hi = (lo, e) if lstar(np.minimum(out @ LUMA * np.exp(e), 1)).mean() > want else (e, hi)
    return min(np.exp(e), 1 / max(np.percentile(out.max(-1), 99.5), 1e-6)) if target is None else np.exp(e)


def apply(im, g, k):
    """The evened frame, RGBA uint8"""
    rgb = (to_srgb(to_linear(im[..., :3] / 255) * (np.exp(g) * k)[..., None]) * 255 + .5).astype(np.uint8)
    grey = lambda c: (c[..., 0] == c[..., 1]) & (c[..., 1] == c[..., 2]); y, x = np.nonzero(grey(rgb) & ~grey(im) & (im[..., 3] > 0))      # a coloured texel must not become an exact grey either
    if len(y): full = rgb[y, x, 0] == 255; c = np.where(full, im[y, x, :3].argmin(-1), im[y, x, :3].argmax(-1)); rgb[y, x, c] = np.where(full, 254, rgb[y, x, c] + 1)
    w = im[..., 3] > 0; return np.dstack((rgb * w[..., None], im[..., 3]))
