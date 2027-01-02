#!/usr/bin/env python3
"""Pictures of the shade on real creatures, from what depth/run.py --keep stored.

    python depth/look.py real ec-ogre-22:4 ec-dragon-22:4 [--threshold 0.5] [--zoom 2]

Writes work/shade/TAG/look/CLIP-VIEW.webp (all frames, lossless) and sheet.png (the first frame of each, twice as large). From the left: Classic, Enhanced as it is, evened by the mix,
the same with the shade of every frame by itself, with the steady shade, and the steady shade alone on light grey. Look for: shade inside one body part, where nothing lies in front; lines that come and go in the walk."""
import os
for v in ('OMP_NUM_THREADS', 'OPENBLAS_NUM_THREADS'): os.environ.setdefault(v, '1')
import argparse, subprocess, sys
from pathlib import Path
HERE = Path(__file__).resolve().parent; sys.path[:0] = [str(HERE), str(HERE.parent)]
import numpy as np
from PIL import Image, ImageDraw
from kitlib import DATA, GROUND, REAL, WORK, load_clip, to_linear, to_srgb, wait_if_paused
import shade as SH

COLUMNS = ('Classic', 'Enhanced', 'evened', 'shade, frames alone', 'steady shade', 'the shade alone'); GAP, TITLE, FRAME_MS, PALE = 4, 14, 100, .8
STANDS = dict(human=4, humanf=4, horse=2, bear=2, wolf=2, cow=2)          # Classic action of the stand; the others have 17. The Classic walk is 0


def classic(name, act, v):
    c = f"cc-{name}-{0 if act == '22' else STANDS.get(name, 17)}"; return load_clip(c).get(v) if (REAL / c).exists() else None


def strips(tag, clip, v, t):
    """[picture of all columns] for the frames of one facing"""
    _, name, act = clip.split('-'); C = load_clip(clip); F = C[v]; p = WORK / 'shade' / tag / clip / f'view-{v}.npz'
    if not p.exists(): raise SystemExit(f'{p} is missing: python depth/run.py --keep --tag {tag} --clips {clip}')
    Z = np.load(p); D = [Z[f'depth{f.slot}'] for f in F]; M = [(Z[f'next{f.slot}'], Z[f'prev{f.slot}']) for f in F] if len(F) > 1 else None; loop = bool(Z['loop']); alone, steady = (SH.shade(F, D, m, loop, t) for m in (None, M)); E = WORK / 'shade/evened' / clip
    if not E.exists(): subprocess.run([sys.executable, '-B', str(DATA / 'mix/apply.py'), str(E.parent), str(REAL / clip), '--jobs', '1'], check=True, stdout=subprocess.DEVNULL)
    cc = classic(name, act, v); cells = []
    for i, f in enumerate(F):
        rgb = f.im[..., :3] / 255.; ev = to_linear(np.asarray(Image.open(E / f.png).convert('RGBA'))[..., :3] / 255.); a = f.im[..., 3:] / 255.; on = lambda q, a: q * a + np.array(GROUND) / 255 * (1 - a); k = cc and cc[i * len(cc) // len(F)]
        cells.append([(on(k.im[..., :3] / 255., k.im[..., 3:] / 255.), k.pivot) if k else None] + [(on(q, a), f.pivot) for q in (rgb, to_srgb(ev), to_srgb(SH.drawn(ev, alone[i][1])), to_srgb(SH.drawn(ev, steady[i][1])), to_srgb(SH.drawn(np.full(ev.shape, PALE ** 2.2), steady[i][1])))])
    every = [q for r in cells for q in r if q]; l, u = (max(p[j] for _, p in every) for j in (0, 1)); w, h = l + max(q.shape[1] - p[0] for q, p in every) + GAP, u + max(q.shape[0] - p[1] for q, p in every) + GAP; out = []
    for r in cells:
        g = np.ones((h, w * len(r), 3)) * np.array(GROUND) / 255
        for j, q in enumerate(r):
            if q: y, x = u - q[1][1], j * w + l - q[1][0]; g[y:y + q[0].shape[0], x:x + q[0].shape[1]] = q[0]
        out.append(np.round(g * 255).astype(np.uint8))
    return out, w


def titled(g, w, k):
    im = Image.new('RGB', (g.shape[1] * k, g.shape[0] * k + TITLE), (30, 30, 30)); im.paste(Image.fromarray(g).resize((g.shape[1] * k, g.shape[0] * k), Image.NEAREST), (0, TITLE)); d = ImageDraw.Draw(im)
    for j, t in enumerate(COLUMNS): d.text((j * w * k + 2, 1), t, fill=(255, 255, 255))
    return im


if __name__ == '__main__':
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter); ap.add_argument('tag'); ap.add_argument('clips', nargs='+', metavar='CLIP:VIEW'); ap.add_argument('--threshold', type=float, default=SH.THRESHOLD); ap.add_argument('--zoom', type=int, default=2); a = ap.parse_args(); out = WORK / 'shade' / a.tag / 'look'; out.mkdir(parents=True, exist_ok=True); first = []
    for q in a.clips:
        clip, _, v = q.partition(':'); wait_if_paused(); S, w = strips(a.tag, clip, int(v or 4), a.threshold); P = [titled(g, w, a.zoom) for g in S]; to = out / f'{clip}-{v or 4}.webp'; P[0].save(to, save_all=True, append_images=P[1:], duration=FRAME_MS, loop=0, lossless=True, quality=100, method=4); first.append(P[0]); print(to, len(P), 'frames', flush=True)
    s = Image.new('RGB', (max(p.width for p in first), sum(p.height for p in first)), (30, 30, 30)); y = 0
    for p in first: s.paste(p, (0, y)); y += p.height
    s.save(out / 'sheet.png'); print(out / 'sheet.png')
