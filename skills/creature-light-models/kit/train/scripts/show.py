"""show.py OUT.png|OUT.webp NAME=ROOT,... CLIP[:VIEW[:FRAME[:BURN]]] ... [--zoom 2] [--marks]: rows of one frame (png) or of the whole walk (lossless webp, all frames of the clip, 100 ms), a column for every root, on the ground colour; nearest neighbour.
CLIP as in data/frames or data/truth/frames. ROOT 'source' is the frame as it is, 'truth' the known answer (data/truth/maps, .classic.png); a missing picture leaves its cell empty."""
import sys, json
from pathlib import Path
import numpy as np
from PIL import Image, ImageDraw, ImageFont
G = (96, 104, 72); import where; R = Path(where.KIT) / 'data'; FD = '/usr/share/fonts/TTF/'; FN = next((p for p in (FD + 'DejaVuSans.ttf', '/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf', '/usr/share/fonts/dejavu/DejaVuSans.ttf') if Path(p).exists()), None); F = ImageFont.truetype(FN, 14) if FN else ImageFont.load_default()
zoom = int(sys.argv[sys.argv.index('--zoom') + 1]) if '--zoom' in sys.argv else 2; A = [a for i, a in enumerate(sys.argv[1:]) if not a.startswith('--') and sys.argv[i] != '--zoom']; out, cols, rows = A[0], [c.split('=') for c in A[1].split(',')], [r.split(':') for r in A[2:]]; LAB = 22


def box(clip, view):
    d = next(p for p in (R / 'truth/frames' / clip, R / 'frames' / clip) if p.exists()); v = next(v for v in json.loads((d / 'manifest.json').read_text())['views'] if v.get('view', v.get('direction')) == view); S = [s for s in v['slots'] if s['status'] == 'present']; q = []
    for s in S: im = Image.open(d / s['png']); x, y = s['anchor_px']; q.append((x, y, im.width - x, im.height - y))
    q = np.array(q); return d, S, (q[:, 0].max(), q[:, 1].max(), q[:, 0].max() + q[:, 2].max(), q[:, 1].max() + q[:, 3].max())


def cell(root, clip, s, b):
    d = R / 'truth/maps' / clip / s['png'].replace('.png', '.classic.png') if root == 'truth' else Path(root) / clip / s['png']; c = Image.new('RGBA', (int(b[2]), int(b[3])), G + (255,))
    if d.exists(): im = Image.open(d).convert('RGBA'); c.alpha_composite(im, (int(b[0] - s['anchor_px'][0]), int(b[1] - s['anchor_px'][1])))
    return c.convert('RGB').resize((c.width * zoom, c.height * zoom), 0)


L = [box(r[0], int(r[1]) if len(r) > 1 and r[1] else 3) + (r,) for r in rows]; cw = max(int(l[2][2]) for l in L) * zoom + 8; cw = max(cw, 190)
def page(k):
    O = Image.new('RGB', (cw * len(cols), LAB + sum(int(l[2][3]) * zoom + 8 for l in L)), G); D = ImageDraw.Draw(O); [D.text((i * cw + 4, 3), c[0], fill=(255, 255, 255), font=F) for i, c in enumerate(cols)]; y = LAB
    for d, S, b, r in L:
        s = S[int(r[2]) if k is None and len(r) > 2 and r[2] else (0 if k is None else k % len(S))]
        for i, (_, root) in enumerate(cols): c = cell(str(d.parent) if root == 'source' else root, r[0], s, b); O.paste(c, (i * cw + (cw - c.width) // 2, y))
        y += int(b[3]) * zoom + 8
    return O


if out.endswith('.webp'): n = max(len(l[1]) for l in L); P = [page(k) for k in range(n)]; P[0].save(out, save_all=True, append_images=P[1:], duration=100, loop=0, lossless=True, method=4); print(out, P[0].size, n, 'frames')
else: O = page(None); O.save(out); print(out, O.size)
