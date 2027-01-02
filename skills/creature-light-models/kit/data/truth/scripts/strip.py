"""strip.py OUT.png SCALE NAME VIEW [exr root]: the walk in a row, Enhanced light above, normals below, ground points aligned."""
import glob, os, sys; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import numpy as np
from PIL import Image
import passes as X
out, k = sys.argv[1], int(sys.argv[2]); G = np.array((96, 104, 72)) / 255.; root = sys.argv[4] if len(sys.argv) > 4 else 'exr'; rows = []
for item in sys.argv[3].split(','):
    n, v = item.split(':'); L = []
    for f in sorted(glob.glob(f'{root}/{n}/*-{v}.exr')):
        s, g = X.read(f); t = X.texels(s, g['over'], .76, .24, 1.6, .4, .35); L.append((g['pivot'], t))
    l = max(p[0] for p, _ in L); r = max(t['alpha'].shape[1] - p[0] for p, t in L); u = max(p[1] for p, _ in L); d = max(t['alpha'].shape[0] - p[1] for p, t in L); A, B = [], []
    for p, t in L:
        a = t['alpha'][..., None]
        for O, x in ((A, X.encode(t['enhanced'])), (B, t['normal'] / 2 + .5)):
            c = np.tile(G, (u + d + 2, l + r + 2, 1)); h, w = a.shape[:2]; y, z = u - p[1], l - p[0]; c[y:y + h, z:z + w] = x * a + G * (1 - a); O.append(c)
    rows += [np.concatenate(A, 1), np.concatenate(B, 1)]
W = max(r.shape[1] for r in rows); m = np.concatenate([np.pad(r, ((1, 1), (0, W - r.shape[1]), (0, 0)), constant_values=.2) for r in rows]); Image.fromarray((np.clip(m, 0, 1) * 255 + .5).astype(np.uint8)).resize((m.shape[1] * k, m.shape[0] * k), Image.NEAREST).save(out); print(m.shape)
