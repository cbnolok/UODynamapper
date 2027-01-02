"""beside.py OUT.png SCALE ROWS : rows separated by ';', each a list of root/clip:view:slot separated by ',' ; root r = the client's frames, t = the truth frames, or t.albedo, t.classic, t.normal for a map."""
import sys, json, numpy as np
from PIL import Image
import os; R = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))); G = np.array((96, 104, 72.)); out, k = sys.argv[1], int(sys.argv[2]); rows = []
for r in sys.argv[3].split(';'):
    c = []
    for q in r.split(','):
        root, x = q.split('/', 1); n, v, s = x.split(':'); f = f'{R}/frames' if root == 'r' else f'{R}/truth/frames' if root == 't' else f'{R}/truth/maps' if root.startswith('t.') else root; e = '.' + root[2:] if root.startswith('t.') else ''
        im = np.asarray(Image.open(f'{f}/{n}/view-{v}/{int(s):03d}{e}.png').convert('RGBA')).astype(float); a = im[..., 3:] / 255; c.append(np.pad(im[..., :3] * a + G * (1 - a), ((2, 2), (3, 3), (0, 0)), constant_values=50))
    h = max(x.shape[0] for x in c); rows.append(np.concatenate([np.pad(x, ((h - x.shape[0], 0), (0, 0), (0, 0)), constant_values=50) for x in c], 1))
W = max(r.shape[1] for r in rows); m = np.concatenate([np.pad(r, ((0, 0), (0, W - r.shape[1]), (0, 0)), constant_values=50) for r in rows]).round().astype(np.uint8); Image.fromarray(m).resize((m.shape[1] * k, m.shape[0] * k), Image.NEAREST).save(out); print(m.shape)
