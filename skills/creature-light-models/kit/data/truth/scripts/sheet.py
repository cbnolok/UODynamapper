"""sheet.py OUT.png SCALE NAME [map] : every frame of a body, a row for each facing, the walk then the stand, on the ground colour; map = albedo, normal, classic for that map instead."""
import json, os, sys, numpy as np
from PIL import Image
T = os.path.dirname(os.path.dirname(os.path.abspath(__file__))); out, k, n = sys.argv[1], int(sys.argv[2]), sys.argv[3]; mp = sys.argv[4] if len(sys.argv) > 4 else None; G = np.array((96, 104, 72.)); rows = []
for v in range(3, 8):
    r = []
    for act in (22, 25):
        c = f'ec-{n}-{act}'; m = json.load(open(f'{T}/frames/{c}/manifest.json')); V = [x for x in m['views'] if x['direction'] == v][0]
        for s in V['slots']:
            im = np.asarray(Image.open(f"{T}/frames/{c}/{s['png']}")).astype(float); a = im[..., 3:] / 255; rgb = im[..., :3]
            if mp: rgb = np.asarray(Image.open(f"{T}/maps/{c}/{s['png'][:-4]}.{mp}.png").convert('RGB')).astype(float)
            r.append((s['anchor_px'], rgb * a + G * (1 - a)))
    l = max(p[0] for p, _ in r); R = max(x.shape[1] - p[0] for p, x in r); u = max(p[1] for p, _ in r); d = max(x.shape[0] - p[1] for p, x in r); L = []
    for p, x in r:
        q = np.tile(G, (u + d + 1, l + R + 1, 1)); q[u - p[1]:u - p[1] + x.shape[0], l - p[0]:l - p[0] + x.shape[1]] = x; L.append(q)
    rows.append(np.concatenate(L, 1))
W = max(r.shape[1] for r in rows); m = np.concatenate([np.pad(r, ((0, 1), (0, W - r.shape[1]), (0, 0)), constant_values=50) for r in rows]).round().astype(np.uint8); Image.fromarray(m).resize((m.shape[1] * k, m.shape[0] * k), Image.NEAREST).save(out); print(n, m.shape)
