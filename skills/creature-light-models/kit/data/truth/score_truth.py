#!/usr/bin/env python3
"""Scores evened frames, normals and paint of the rendered test set against its known truth.

    python -B truth/score_truth.py [RESULT_ROOT] [--normals DIR] [--albedo DIR] [--set tuning|judging|all] [--clips 'ec-*-22'] [--partial] [--jobs 4] [--json out.json]

RESULT_ROOT holds <clip>/view-N/NNN.png (or frames/<clip>/...), RGBA of the size of truth/frames/<clip>/view-N/NNN.png.
--normals DIR holds <clip>/view-N/NNN.normal.png or NNN.png, RGB = n * 0.5 + 0.5, x to the right, y up, z to the viewer. --signs 1,-1,1 flips axes.
--albedo DIR holds <clip>/view-N/NNN.albedo.png or NNN.png, 8 bit sRGB (--albedo-linear when the file holds linear values).

Evened frames, against the same body and paint under the measured Classic light, not clipped. One brightness gain per creature is matched first, over
all its frames, so that the mean error is 0. Two texels at the silhouette are left out. All in L* 0..100, 0 is perfect:
  slow   rms of the error blurred with sigma = body height / 16: light left between body parts. THE figure to choose by, together with fine.
  fine   rms of the error's fine part (against its 1.5 texel blur): detail lost, invented or burnt out. A blur of the picture scores badly here.
  all    rms of the whole error.
  colour mean distance in Lab a, b.
  step   share of the step from pale to dark paint that is kept, 1 = as in the truth, below 1 flattened, above 1 exaggerated ('-' for a creature without such paint).
  flick  rms change of the error from one frame of the walk to the next, following the body (matched on the truth): the source has some of its own.
  gain   the matched gain, only for information.
The line src scores the source frames themselves: a result worth having is well below it in slow without being above it in the others.
Normals, degrees between the vectors: median and 90th percentile; slow the median after both are smoothed (sigma = body height / 32). The line flat is a map that faces the viewer everywhere.
Paint: si one scale for all frames of a creature, rms error over rms paint, linear light, in %; siF one scale per frame; aL rms error in L* after matching the brightness. The line src takes the source frames as paint.
--partial scores only the frames that every given folder has (for a quick look at a slow model), the reference lines on the same frames.
The exit code is 1 when a frame is missing or has the wrong size, or alpha was changed."""
import argparse, fnmatch, json, sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path
T = Path(__file__).resolve().parent
sys.path[:0] = [str(T.parent / 'measure')]
import numpy as np
from PIL import Image
from scipy import ndimage
import common as cm
import measures as ms
from score import common_canvas, motion, place

TUNING = ('brute', 'pinto')
JUDGING = ('yeti', 'villager', 'bull', 'fox', 'hydra', 'tyrant')
CUT = 2                    # texels left out at the silhouette
SLOW, NSLOW = 1 / 16, 1 / 32
FINE = 1.5
STEP = 25.0                # L* between the pale and the dark paint of a creature for a paint step to be measured
SIGMA_STEP = 2.5           # texels around a point in which both paints are averaged
EYE = 41                   # least number of texels
WALK = 8                   # frames of a walk, the last is followed by the first


def png(p, mode): return np.asarray(Image.open(p).convert(mode))


def find(root, clip, rel, tag):
    for r in (root, root / 'frames'):
        for q in ((rel[:-4] + f'.{tag}.png', rel) if tag else (rel,)):
            if (r / clip / q).exists(): return r / clip / q
    return None


def clips_of(name, pattern): return [c for c in (f'ec-{name}-22', f'ec-{name}-25') if fnmatch.fnmatch(c, pattern)]


def load(name, pattern, roots):
    """One row per frame: the source, the truth and the given results; and the faults"""
    rows, faults = [], []
    for clip in clips_of(name, pattern):
        for view in json.loads((T / 'frames' / clip / 'manifest.json').read_text())['views']:
            for s in view['slots']:
                f, mp = T / 'frames' / clip / s['png'], T / 'maps' / clip / s['png'][:-4]; im = png(f, 'RGBA')
                r = dict(clip=clip, view=view['direction'], slot=s['slot'], im=im, piv=np.subtract(s['anchor_px'], view['offset_px']).astype(float), m=cm.interior(im, CUT), solid=im[..., 3] >= cm.SOLID_ALPHA,
                         want=cm.linear(png(f'{mp}.classic.png', 'RGB')), paint=cm.linear(png(f'{mp}.albedo.png', 'RGB')), n=png(f'{mp}.normal.png', 'RGB'))
                for k, (root, tag) in roots.items():
                    p = find(root, clip, s['png'], tag)
                    if p is None: faults.append(f'{k}: {clip}/{s["png"]} missing'); continue
                    q = png(p, 'RGBA' if k == 'out' else 'RGB')
                    if q.shape[:2] != im.shape[:2]: faults.append(f'{k}: {clip}/{s["png"]} is {q.shape[1]}x{q.shape[0]}, the source {im.shape[1]}x{im.shape[0]}'); continue
                    if k == 'out' and (q[..., 3] != im[..., 3]).any(): faults.append(f'out: {clip}/{s["png"]} alpha changed on {int((q[..., 3] != im[..., 3]).sum())} texels')
                    r[k] = q
                rows.append(r)
    return rows, faults


def match_gain(pairs):
    """Gain in linear light that makes the mean L* error 0. pairs: [(luminance, wanted L*)]"""
    y = np.concatenate([a for a, _ in pairs]); w = np.concatenate([b for _, b in pairs]).mean(); lo, hi = -6., 6.
    for _ in range(40):
        e = (lo + hi) / 2
        if cm.lstar(y * np.exp(e)).mean() > w: hi = e
        else: lo = e
    return float(np.exp(e))


rms = lambda q: float(np.sqrt(np.mean(np.square(q)))) if len(q) else float('nan')


def classes(rows):
    """Pale and dark paint of a creature, split where the variance between them is largest (Otsu); None when they are less than STEP apart."""
    L = [cm.lstar(r['paint'] @ cm.LUMA) for r in rows]; a = np.concatenate([x[r['m']] for x, r in zip(L, rows)]); h, e = np.histogram(a, 100, (0, 100)); c = (e[1:] + e[:-1]) / 2; w = np.cumsum(h); s = np.cumsum(h * c)
    with np.errstate(all='ignore'): b = np.nan_to_num((s[-1] * w / w[-1] - s) ** 2 / (w * (w[-1] - w)))
    t = c[b.argmax()]
    if not (a > t).any() or a[a > t].mean() - a[a <= t].mean() < STEP: return None
    return [(x > t + 4, x < t - 4) for x in L]


def frame_scores(rows, get, cls, H):
    """get(row) -> linear picture"""
    P = [get(r) for r in rows]; Y = [p @ cm.LUMA for p in P]; W = [cm.lstar(r['want'] @ cm.LUMA) for r in rows]; g = match_gain([(y[r['m']], w[r['m']]) for y, w, r in zip(Y, W, rows)])
    slow, fine, full, col, sa, sb, D = [], [], [], [], [], [], []
    for i, r in enumerate(rows):
        m = r['m']; L = cm.lstar(Y[i] * g); d = np.where(m, L - W[i], 0); slow.append(cm.nblur(d, m, SLOW * H)[m]); fine.append((d - cm.nblur(d, m, FINE))[m]); full.append(d[m]); D.append(cm.nblur(d, m, .7))
        col.append(np.hypot(*(cm.lab(P[i] * g)[m] - cm.lab(r['want'])[m])[:, 1:].T))
        if cls:
            pale, dark = (q & m for q in cls[i]); wp, wd = (ndimage.gaussian_filter(q.astype(float), SIGMA_STEP) for q in (pale, dark)); at = m & (wp > .15) & (wd > .15)
            if at.any():
                mean = lambda x, q, w: ndimage.gaussian_filter(np.where(q, x, 0), SIGMA_STEP)[at] / w[at]
                sa.append(mean(W[i], pale, wp) - mean(W[i], dark, wd)); sb.append(mean(L, pale, wp) - mean(L, dark, wd))
    fl = []
    for (clip, v) in sorted({(r['clip'], r['view']) for r in rows if r['clip'].endswith('-22')}):
        i = [k for k, r in enumerate(rows) if (r['clip'], r['view']) == (clip, v)]; shape, off = common_canvas([(0, rows[k]['im'], rows[k]['piv']) for k in i]); F = [[place(shape, o, q) for q in (np.where(rows[k]['solid'], W[k], 0), rows[k]['m'], D[k])] for k, o in zip(i, off)]
        for j, (A, ma, da) in enumerate(F):
            B, mb, db = F[(j + 1) % len(F)]
            if (rows[i[(j + 1) % len(i)]]['slot'] - rows[i[j]]['slot']) % WALK != 1: continue
            dy, dx, ok = motion(A, ma, B, mb); y, x = np.nonzero(ok & ma)
            y2, x2 = y + dy[y, x], x + dx[y, x]; fl.append(db[y2, x2] - da[y, x])
    c = np.concatenate; sa, sb = (c(q) if q else np.zeros(0) for q in (sa, sb))
    return dict(slow=rms(c(slow)), fine=rms(c(fine)), all=rms(c(full)), colour=float(c(col).mean()), step=float(sa @ sb / (sa @ sa)) if len(sa) > EYE else float('nan'), flick=rms(c(fl)) if fl else float('nan'), gain=g)


def unit(n): return n / np.maximum(np.linalg.norm(n, axis=-1, keepdims=True), 1e-6)


def normal_scores(rows, get, H):
    a, b = [], []
    for r in rows:
        m = r['m']; t = unit(r['n'] / 127.5 - 1); n = unit(get(r)); ang = lambda p, q: np.degrees(np.arccos(np.clip((p * q).sum(-1), -1, 1)))[m]; bl = lambda q: unit(np.stack([cm.nblur(q[..., i], r['solid'], NSLOW * H) for i in range(3)], -1)); a.append(ang(t, n)); b.append(ang(bl(t), bl(n)))
    a, b = np.concatenate(a), np.concatenate(b); return dict(median=float(np.median(a)), p90=float(np.percentile(a, 90)), slow=float(np.median(b)))


def paint_scores(rows, get):
    A, B = [get(r)[r['m']] for r in rows], [r['paint'][r['m']] for r in rows]; a, b = np.concatenate(A), np.concatenate(B); s = (a * b).sum() / max((a * a).sum(), 1e-12); per = [((p * q).sum() / max((p * p).sum(), 1e-12) * p - q) for p, q in zip(A, B)]
    n = np.sqrt((b * b).mean()); y, w = a @ cm.LUMA, cm.lstar(b @ cm.LUMA); return dict(si=100 * rms((s * a - b).ravel()) / n, siF=100 * rms(np.concatenate(per).ravel()) / n, aL=rms(cm.lstar(y * match_gain([(y, w)])) - w))


def job(a):
    name, pattern, roots, signs, lin, partial = a; rows, faults = load(name, pattern, roots)
    if partial: rows = [r for r in rows if all(k in r for k in roots)]; faults = [f for f in faults if not f.endswith(' missing')]
    if not rows: return name, {}, faults
    H = float(np.median([np.ptp(np.nonzero((r['im'][..., 3] >= 128).any(1))[0]) + 1 for r in rows])); out = {}; src = lambda r: cm.linear(r['im'][..., :3])
    if 'out' in roots:
        cls = classes(rows); have = [i for i, r in enumerate(rows) if 'out' in r]; out['src'] = frame_scores(rows, src, cls, H)
        if have: out['out'] = frame_scores([rows[i] for i in have], lambda r: cm.linear(r['out'][..., :3]), cls and [cls[i] for i in have], H)
    if 'normals' in roots:
        have = [r for r in rows if 'normals' in r]; out['flat'] = normal_scores(rows, lambda r: np.zeros(r['n'].shape) + (0, 0, 1.), H)
        if have:
            out['normals'] = normal_scores(have, lambda r: (r['normals'] / 127.5 - 1) * signs, H); tries = {t: normal_scores(have[::5], lambda r: (r['normals'] / 127.5 - 1) * signs * t, H)['median'] for t in ((1, 1, 1), (-1, 1, 1), (1, -1, 1), (-1, -1, 1), (1, 1, -1), (1, -1, -1))}
            t = min(tries, key=tries.get)
            if tries[t] < .8 * tries[1, 1, 1]: faults.append(f'normals: {name}: axes look mirrored, median {tries[t]:.0f} instead of {tries[1, 1, 1]:.0f} degrees with --signs ' + ','.join(str(int(x)) for x in np.multiply(signs, t)))
    if 'albedo' in roots:
        have = [r for r in rows if 'albedo' in r]; out['paint src'] = paint_scores(rows, src)
        if have: out['paint'] = paint_scores(have, (lambda r: r['albedo'] / 255.) if lin else (lambda r: cm.linear(r['albedo'])))
    return name, out, faults


GROUPS = [(('src', 'out'), [('slow', 6, 2), ('fine', 6, 2), ('all', 6, 2), ('colour', 7, 2), ('step', 6, 2), ('flick', 6, 2), ('gain', 6, 2)]), (('flat', 'normals'), [('median', 7, 1), ('p90', 6, 1), ('slow', 6, 1)]), (('paint src', 'paint'), [('si', 6, 1), ('siF', 6, 1), ('aL', 6, 1)])]


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter); ap.add_argument('root', type=Path, nargs='?'); ap.add_argument('--normals', type=Path); ap.add_argument('--albedo', type=Path)
    ap.add_argument('--set', default='all', choices=('tuning', 'judging', 'all')); ap.add_argument('--clips', default='*'); ap.add_argument('--jobs', type=int, default=4); ap.add_argument('--json', type=Path); ap.add_argument('--signs', default='1,1,1'); ap.add_argument('--albedo-linear', action='store_true'); ap.add_argument('--partial', action='store_true'); a = ap.parse_args()
    roots = {k: (p.resolve(), t) for k, p, t in (('out', a.root, None), ('normals', a.normals, 'normal'), ('albedo', a.albedo, 'albedo')) if p}
    if not roots: ap.error('give a result root, --normals or --albedo')
    names = [n for n in TUNING + JUDGING if (a.set == 'all' or n in dict(tuning=TUNING, judging=JUDGING)[a.set]) and clips_of(n, a.clips)]
    with ProcessPoolExecutor(max(1, min(a.jobs, 4))) as ex: R = {n: (o, f) for n, o, f in ex.map(job, [(n, a.clips, roots, np.array([float(x) for x in a.signs.split(',')]), a.albedo_linear, a.partial) for n in names])}
    num = lambda x, w, p: f'{"-":>{w}s}' if x is None or np.isnan(x) else f'{x:{w}.{p}f}'; total = {}
    for tags, cols in GROUPS:
        if not any(t in o for o, _ in R.values() for t in tags): continue
        print(f'{"":24s}' + ' '.join(f'{c:>{w}s}' for c, w, _ in cols))
        for n in names:
            for i, t in enumerate(tags):
                if t in R[n][0]: print(f'{n if i == 0 else "":14s}{t:10s}' + ' '.join(num(R[n][0][t][c], w, p) for c, w, p in cols))
        for g, s in (('tuning', TUNING), ('judging', JUDGING), ('all', names)):
            s = [n for n in s if n in names]
            for i, t in enumerate(tags):
                q = [R[n][0][t] for n in s if t in R[n][0]]
                if q:
                    mean = {c: float(np.nanmean([x[c] for x in q])) if not all(np.isnan(x[c]) for x in q) else float('nan') for c, *_ in cols}; total.setdefault(g, {})[t] = mean
                    print(f'{"mean " + g if i == 0 else "":14s}{t:10s}' + ' '.join(num(mean[c], w, p) for c, w, p in cols))
    F = [f for _, q in R.values() for f in q]
    for f in F[:12]: print('FAULT', f)
    print(f'faults: {len(F)}')
    if a.json: a.json.write_text(json.dumps(dict(creatures={n: o for n, (o, _) in R.items()}, mean=total, faults=F), indent=1))
    return 1 if F else 0


if __name__ == '__main__': raise SystemExit(main())
