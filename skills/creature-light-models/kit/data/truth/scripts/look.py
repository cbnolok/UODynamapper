"""look.py OUT.png SCALE EXR... : enhanced, paint, normals, Classic light, shading of each picture, on the ground colour."""
import os, sys; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import numpy as np
from PIL import Image
import passes as X
out, k, F = sys.argv[1], int(sys.argv[2]), sys.argv[3:]; G = np.array((96, 104, 72)) / 255.; rows = []
for f in F:
    s, g = X.read(f); t = X.texels(s, g['over'], .76, .24, 1.7, .5, .35); a = t['alpha'][..., None]; q = [X.encode(t['enhanced']), X.encode(t['albedo']), t['normal'] / 2 + .5, X.encode(t['classic']), X.encode(np.repeat(t['shade'][..., None] * .6, 3, 2))]
    rows.append([np.pad(x * a + G * (1 - a), ((2, 2), (2, 2), (0, 0)), constant_values=0.2) for x in q])
W = max(sum(c.shape[1] for c in r) for r in rows); n = max(1, 1900 // (W * k)); cells = []
for r in rows: c = np.concatenate(r, 1); cells.append(np.pad(c, ((0, 0), (0, W - c.shape[1]), (0, 0)), constant_values=.2))
L = []
for i in range(0, len(cells), n):
    q = cells[i:i + n] + [np.full((1, W, 3), .2)] * (n - len(cells[i:i + n])); h = max(c.shape[0] for c in q); L.append(np.concatenate([np.pad(c, ((0, h - c.shape[0]), (0, 0), (0, 0)), constant_values=.2) for c in q], 1))
m = np.concatenate(L, 0); Image.fromarray((m * 255 + .5).astype(np.uint8)).resize((m.shape[1] * k, m.shape[0] * k), Image.NEAREST).save(out); print(out, m.shape)
