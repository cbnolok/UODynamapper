"""bad_inputs.py OUT : results of known quality for the scorer: source, blur, blur of the light only, tilt, squeeze, truth, truth at half brightness, truth with 10 % random brightness per frame; normals: truth, facing the viewer, mirrored, a dome over the silhouette; paint: truth, source, one grey."""
import json, os, sys; T = os.path.dirname(os.path.dirname(os.path.abspath(__file__))); sys.path[:0] = [T + '/../measure']
import numpy as np
from PIL import Image
from scipy import ndimage
import common as cm
out = sys.argv[1]; rng = np.random.default_rng(0)


def put(kind, clip, png, rgb, a=None):
    p = f'{out}/{kind}/{clip}/{png}'; os.makedirs(os.path.dirname(p), exist_ok=True); rgb = np.round(np.clip(rgb, 0, 255)).astype(np.uint8); Image.fromarray(rgb if a is None else np.dstack((rgb, a))).save(p, compress_level=1)


for clip in sorted(os.listdir(T + '/frames')):
    for v in json.load(open(f'{T}/frames/{clip}/manifest.json'))['views']:
        S = [(s['png'], np.asarray(Image.open(f"{T}/frames/{clip}/{s['png']}"))) for s in v['slots']]; H = np.median([im.shape[0] for _, im in S])
        for png, im in S:
            a = im[..., 3]; w = (a >= 250).astype(float); lin = cm.linear(im[..., :3]); m = f"{T}/maps/{clip}/{png[:-4]}"; put('source', clip, png, im[..., :3], a); on = a[..., None] > 0
            bl = lambda x, s: np.stack([cm.nblur(x[..., i], w, s) for i in range(3)], -1); put('blur', clip, png, 255 * cm.encode(bl(lin, 2.)) * on, a)
            y = np.log(lin @ cm.LUMA + .01); mean = (y * w).sum() / w.sum(); put('blurlight', clip, png, 255 * cm.encode(lin * np.exp(-.7 * (cm.nblur(y, w, H / 16) - mean))[..., None]) * on, a)
            h = np.arange(im.shape[0])[:, None] / im.shape[0] - .5; put('tilt', clip, png, 255 * cm.encode(lin * np.exp(1.2 * h)[..., None]) * on, a); put('squeeze', clip, png, 255 * cm.encode(lin * np.exp(-.6 * (y - mean))[..., None]) * on, a)
            c = np.asarray(Image.open(m + '.classic.png').convert('RGB')); put('truth', clip, png, c, a); put('dimtruth', clip, png, 255 * cm.encode(cm.linear(c) * .5) * on, a); put('flicker', clip, png, 255 * cm.encode(cm.linear(c) * .7 * np.exp(rng.normal(0, .1))) * on, a)
            n = np.asarray(Image.open(m + '.normal.png').convert('RGB')); put('n-truth', clip, png, n); put('n-flat', clip, png, np.zeros(n.shape) + (127.5, 127.5, 255)); q = n.copy(); q[..., 1] = 255 - q[..., 1]; put('n-mirrored', clip, png, q)
            d = ndimage.distance_transform_edt(np.pad(w, 1))[1:-1, 1:-1]; r = max(d.max(), 1); z = ndimage.gaussian_filter(np.sqrt(np.maximum(r * r - (r - d) ** 2, 0)), 2); gy, gx = np.gradient(z); q = np.stack((-gx, gy, np.ones_like(z)), -1); q /= np.linalg.norm(q, axis=-1, keepdims=True); put('n-dome', clip, png, (q * .5 + .5) * 255)
            p = np.asarray(Image.open(m + '.albedo.png').convert('RGB')); put('p-truth', clip, png, p); put('p-source', clip, png, im[..., :3]); put('p-grey', clip, png, np.full(p.shape, 128))
print('written', os.listdir(out))
