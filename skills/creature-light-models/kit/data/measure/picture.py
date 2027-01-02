"""Sheet: source, normals (hull+inflation), the fitted light alone, and the frame with that light divided out."""
import json
from common import *
from geocache import geometry
from synth import PITCH
P = {f: d for f, kw, sp, d in json.load(open('pooled.json')) if not kw and sp == 'lin'}
S = 3
def cell(rgb, a, w, h):
    c = np.tile(np.array(GROUND, float), (h, w, 1)); H, W = a.shape; y, x = h - H - 2, (w - W) // 2
    al = a[..., None] / 255.0; c[y:y + H, x:x + W] = rgb * al + c[y:y + H, x:x + W] * (1 - al)
    return np.repeat(np.repeat(c.round().astype(np.uint8), S, 0), S, 1)
rows = []
for clip, v in (('ec-ogre-25', 4), ('cc-ogre-17', 4), ('ec-horse-22', 4), ('cc-horse-0', 4), ('ec-human-25', 3), ('ec-daemon-25', 3)):
    c, ks, z = geometry(clip); im = c[v][ks[0]][1]; n = z[f'{v}_{ks[0]}_mix'].astype(float); p = P[clip[:2]]
    s = 1 - p['D'] + p['D'] * np.maximum(n @ np.array(p['l']), 0); a = im[..., 3]
    lin = linear(im[..., :3]); m = a >= SOLID_ALPHA
    d = lin / s[..., None]; d *= (lin[m] @ LUMA).mean() / (d[m] @ LUMA).mean()
    w, h = 124, 134
    if a.shape[1] > w: im, n, s, a, d = (q[:, 56:56 + w] for q in (im, n, s, a, d))
    if a.shape[0] > h: im, n, s, a, d = (q[-h + 2:] for q in (im, n, s, a, d))
    rows.append(np.concatenate([cell(q, a, w, h) for q in (im[..., :3].astype(float), (n + 1) * 127.5, encode(np.repeat(s[..., None], 3, -1)) * 255, encode(d) * 255)], 1))
W = np.concatenate([np.concatenate(rows[:3], 0), np.concatenate(rows[3:], 0)], 1)
Image.fromarray(W).save('normals-and-light.png'); print(W.shape)
