"""look.py OUT.png NPZ... [--k 0]: contact sheet of bodies: Enhanced picture at exposure 1.8, Classic light, normals, depth. 2x nearest neighbour on ground colour."""
import sys, os, json
import numpy as np
from PIL import Image, ImageDraw
sys.dont_write_bytecode = True; import where; sys.path.insert(0, where.TRUTH + '/scripts'); import passes as X
out, files = sys.argv[1], [f for f in sys.argv[2:] if f.endswith('.npz')]; full = '--all' in sys.argv; G = np.array((96, 104, 72)); cells = []
for f in files:
    z = np.load(f); ks = [k for k in z.files if k.endswith('.maps')]
    for k in ks if full else ks[:1]:
        M = z[k].astype(np.float32); a = M[..., :1]; al = M[..., 1:4]; E = 1.8 * (al * (.76 * M[..., 4:5] + .24 * M[..., 5:6]) + .4 * M[..., 7:8]); K = al * (.5 * M[..., 6:7] + .5 * M[..., 5:6]); d = M[..., 11]; s = M[..., 0] > .9; lo, hi = np.percentile(d[s], (1, 99)) if s.any() else (0, 1); D = np.repeat(1 - np.clip((d - lo) / max(hi - lo, 1), 0, 1)[..., None], 3, -1) * .9 + .1; D[M[..., 15] > .5] = (1, .1, .1)
        row = [X.encode(E) * 255, X.encode(K) * 255, (M[..., 8:11] * .5 + .5) * 255, D * 255]; c = np.concatenate([np.pad(q * a + G * (1 - a), ((0, 0), (0, 6), (0, 0)), constant_values=0) + np.pad(np.zeros(q.shape[:2] + (1,)), ((0, 0), (0, 6), (0, 0)), constant_values=1) * G for q in (row if not full else row[:2])], 1); im = Image.fromarray(np.clip(c, 0, 255).astype(np.uint8)); im = im.resize((im.width * 2, im.height * 2), 0); b = Image.new('RGB', (im.width, im.height + 14), tuple(G)); b.paste(im, (0, 14)); ImageDraw.Draw(b).text((2, 1), os.path.basename(f)[:-4] + ' ' + k[:-5] + f' {M.shape[1]}x{M.shape[0]}', fill=(255, 255, 255)); cells.append(b)
W = 2000; x = y = h = 0; pos = []
for b in cells:
    if x + b.width > W: x = 0; y += h + 4; h = 0
    pos.append((x, y)); x += b.width + 6; h = max(h, b.height)
S = Image.new('RGB', (W, y + h), tuple(G)); [S.paste(b, p) for b, p in zip(cells, pos)]; S.save(out)
