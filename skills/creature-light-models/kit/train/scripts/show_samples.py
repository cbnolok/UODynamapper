"""show_samples.py OUT.png [N] [SEED]: some training samples as the network sees them: given picture | wanted even picture (burnt texels marked in the third)"""
import sys, glob, os, time
sys.dont_write_bytecode = True; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import numpy as np, mixer as mx
from PIL import Image, ImageDraw
n = int(sys.argv[2]) if len(sys.argv) > 2 else 24; rng = np.random.default_rng(int(sys.argv[3]) if len(sys.argv) > 3 else 0); B = mx.Bodies([os.path.basename(f)[:-4] for f in sorted(glob.glob(mx.HERE + '/data/*.npz'))]); G = np.array((96, 104, 72)); cells = []; t = time.time(); S = [B.sample(rng) for _ in range(n)]; print(round((time.time() - t) / n, 3), 's a sample of 4 frames'); b = mx.stack(S[:3]); print(b['pic'].shape, 'followed texels', int((b['next'] >= 0).sum())); nx = b['next'].ravel(); i = np.flatnonzero(nx >= 0); w = b['want'].reshape(-1, 3); print('wanted light differs along the way by', np.abs(np.cbrt(w[i]) - np.cbrt(w[nx[i]])).mean().round(4), 'and at random by', np.abs(np.cbrt(w[i]) - np.cbrt(w[nx[np.roll(i, 999)]])).mean().round(4))
for s in S:
    f = s['frames'][0]; a = f['alpha'][..., None] / 255; cut = (f['pic'] >= 250).any(-1); m = f['pic'].copy(); m[cut] = (255, 0, 255); k = np.minimum(1, 1 / max(np.quantile(f['want'].max(-1), .999), 1e-3) * .9); o = [f['pic'], mx.encode(f['want'] * k) * 255, m]; c = np.concatenate([q * a + G * (1 - a) for q in o], 1).astype(np.uint8); im = Image.fromarray(c); im = im.resize((im.width * 2, im.height * 2), 0); q = Image.new('RGB', (im.width, im.height + 12), tuple(G)); q.paste(im, (0, 12)); ImageDraw.Draw(q).text((1, 0), f"{s['name']} e{s['e']:.1f} burnt {100 * cut[a[..., 0] > .9].mean():.0f}%", fill=(255, 255, 255)); cells.append(q)
W = 2000; x = y = h = 0; pos = []
for q in cells:
    if x + q.width > W: x = 0; y += h + 4; h = 0
    pos.append((x, y)); x += q.width + 6; h = max(h, q.height)
O = Image.new('RGB', (W, y + h), tuple(G)); [O.paste(q, p) for q, p in zip(cells, pos)]; O.save(sys.argv[1])
