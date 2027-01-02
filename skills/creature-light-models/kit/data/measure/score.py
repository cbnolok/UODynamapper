#!/usr/bin/env python3
"""Score relit creature frames against their source.

    python -B measure/score.py RESULT_ROOT [--clips 'ec-*-25'] [--all | --held] [--jobs 4] [--json out.json]

RESULT_ROOT is laid out as frames/: RESULT_ROOT/<clip>/view-N/NNN.png (or RESULT_ROOT/frames/<clip>/...), RGBA of the source's size.
The manifest is read from the source, so the result needs none. By default only the clips of the DEVELOPMENT creatures are scored;
--all adds the held-out ones, --held takes only those; both are for the last look, when the settings are fixed. Without --clips the stands and walks present in RESULT_ROOT are taken (22 and 25; for people 0 and 4). Other actions are scored only when --clips names one in full.

Three lines per clip: src (the source), out (the result), and cc (the Classic creature of that name, for the kind of light to aim at).
Evenness, L* 0..100, two texels at the silhouette left out:
  slow    standard deviation of L* blurred with sigma = body height / 16: unevenness between body parts. Lower is more even.
  equal   the same at equal brightness: 64 * slow / (L + 16). A darker picture has a smaller slow for no merit; this column is fair to it.
  range   5 to 95 % range of the same.
  height  L* gained from the lowest to the highest texel of the body (regression); side: from left to right over one body height.
  fine    contrast of the fine part (against a 1.5 texel blur); fine/slow says whether the eye sees detail or patches.
Clipping, % of solid texels:  clip any channel >= 250, near >= 240, white L* > 90, dark L* < 10.
Colour:  L mean L*, C mean chroma.
Facings: same = share of L* variance a body point keeps from one facing to another (points from the silhouettes' hull; 1 = all).
         sameD = the rms difference in L* between those two readings; read it when the result is much flatter than the source, as same is relative.
         Few pairs (people) or thin wings (gargoyle, daemon) make both rough: compare out with src of the same clip only, never clip with clip.
         turn = spread of the mean gain over the five facings, %: a result that brightens one facing more than another.
Result against source (only on the out line):
  gain    mean ln gain, %.   flick  gain change of the whole body from frame to frame, %.   local  the same per texel, along the source's motion, %.
  shim    change of L* along the motion, result / source, the mean gain taken out: above 1 the result flickers more than its source.
  keep    share of the fine detail kept (1 = all, less = blurred or flattened, more = sharpened).   new  fine detail the source lacks, share.
  dE dL dC dh   change of the mean colour (Lab; hue in degrees).
FAULT lines name missing or wrongly sized frames and changed alpha; the exit code is 1 when there is one."""
import argparse, fnmatch, json, sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path
import numpy as np
sys.path.insert(0, str(Path(__file__).parent))
from common import *
import measures as ms

REACH = 4            # texels searched for the source's motion from one frame to the next
MATCH = 8.0          # rms L* of a 5x5 patch above which a texel counts as not found
GAIN_BLUR = 1.5
STANDARD = lambda name: ('0', '4') if name in PEOPLE else ('22', '25')      # walk and stand
FINE_BLUR = 1.5


def load_result(root, clip, src):
    faults, out = [], {}
    d = Path(root) / clip
    man = json.loads((FRAMES / clip / 'manifest.json').read_text())
    for v in man['views']:
        rows = []
        for (slot, im, piv), s in zip(src[v['direction']], [s for s in v['slots'] if s['status'] == 'present']):
            p = d / s['png']
            if not p.exists():
                faults.append(f'{s["png"]} missing'); rows.append((slot, im, piv)); continue
            r = np.asarray(Image.open(p).convert('RGBA'))
            if r.shape != im.shape:
                faults.append(f'{s["png"]} is {r.shape[1]}x{r.shape[0]}, source {im.shape[1]}x{im.shape[0]}'); rows.append((slot, im, piv)); continue
            n = int((r[..., 3] != im[..., 3]).sum())
            if n: faults.append(f'{s["png"]} alpha changed on {n} texels, by up to {int(np.abs(r[..., 3].astype(int) - im[..., 3]).max())}')
            rows.append((slot, r, piv))
        out[v['direction']] = rows
    return out, faults


def common_canvas(frames):
    lo = np.min([-p for _, _, p in frames], 0); hi = np.max([(im.shape[1] - p[0], im.shape[0] - p[1]) for _, im, p in frames], 0)
    W, H = np.ceil(hi - lo).astype(int) + 2 * REACH
    off = [np.round(-p - lo).astype(int) + REACH for _, _, p in frames]
    return (H, W), off


def place(shape, off, im):
    out = np.zeros(shape + im.shape[2:], im.dtype); out[off[1]:off[1] + im.shape[0], off[0]:off[0] + im.shape[1]] = im
    return out


def motion(A, ma, B, mb):
    """For each texel of A the shift to its best match in B (5x5 patches of L*), and whether one was found."""
    best = np.full(A.shape, np.inf); dy, dx = np.zeros(A.shape, int), np.zeros(A.shape, int)
    fa = ndimage.uniform_filter(ma.astype(float), 5)
    for y, x in sorted(((y, x) for y in range(-REACH, REACH + 1) for x in range(-REACH, REACH + 1)), key=lambda q: q[0] ** 2 + q[1] ** 2):
        b, m = np.roll(B, (-y, -x), (0, 1)), np.roll(mb, (-y, -x), (0, 1)) & ma
        w = ndimage.uniform_filter(m.astype(float), 5)
        c = ndimage.uniform_filter(np.where(m, (A - b) ** 2, 0), 5) / np.maximum(w, 1e-6)
        c = np.where(m & (w > 0.6 * fa), c + 0.05 * (y * y + x * x), np.inf)
        g = c < best - 1e-6
        best[g] = c[g]; dy[g] = y; dx[g] = x
    return dy, dx, best < MATCH ** 2


def against(src, res):
    """Measures of the result relative to its source."""
    flick, local, shim_s, shim_r, turn = [], [], [], [], []
    hs, hr, gains = [], [], []
    cs, cr, cn = np.zeros(3), np.zeros(3), 0
    for v in src:
        shape, off = common_canvas(src[v])
        F = []
        vg = []
        for (_, a, _), (_, b, _), o in zip(src[v], res[v], off):
            solid = a[..., 3] >= SOLID_ALPHA; m = interior(a, ms.EDGE_CUT)
            la, lb_ = linear(a[..., :3]), linear(b[..., :3]); ya, yb = la @ LUMA, lb_ @ LUMA
            cs += la[solid].sum(0); cr += lb_[solid].sum(0); cn += solid.sum()
            g = np.log((nblur(yb, solid, GAIN_BLUR) + ms.EPS) / (nblur(ya, solid, GAIN_BLUR) + ms.EPS))
            if m.any(): vg.append(g[m].mean())
            ta, tb = np.log(ya + ms.EPS), np.log(yb + ms.EPS)
            hs.append((ta - nblur(ta, solid, FINE_BLUR))[m]); hr.append((tb - nblur(tb, solid, FINE_BLUR))[m])
            F.append([place(shape, o, q) for q in (nblur(lstar(ya), solid, 0.7), nblur(yb, solid, 0.7), g, m)])
        turn.append(np.mean(vg)); gains += vg
        for f in F: f[1] = lstar(np.clip(f[1] * np.exp(-turn[-1]), 0, 1))
        for (La, Ra, ga, ma), (Lb, Rb, gb, mb) in zip(F[:-1], F[1:]):
            if (ma & mb).sum() < 40: continue
            dy, dx, ok = motion(La, ma, Lb, mb)
            ys, xs = np.nonzero(ok & ma); y2, x2 = ys + dy[ys, xs], xs + dx[ys, xs]
            if len(ys) < 40: continue
            d = gb[y2, x2] - ga[ys, xs]; flick.append(d.mean()); local.append(((d - d.mean()) ** 2).mean())
            shim_s.append(((Lb[y2, x2] - La[ys, xs]) ** 2).mean()); shim_r.append(((Rb[y2, x2] - Ra[ys, xs]) ** 2).mean())
    hs, hr = np.concatenate(hs), np.concatenate(hr)
    k = (hs @ hr) / max(hs @ hs, 1e-12)
    A, B = lab(cs[None] / cn)[0], lab(cr[None] / cn)[0]
    ha, hb = np.degrees(np.arctan2(A[2], A[1])), np.degrees(np.arctan2(B[2], B[1]))
    rms = lambda q: float(np.sqrt(np.mean(np.square(q)))) if len(q) else 0.0
    return dict(gain=100 * float(np.mean(gains)), turn=100 * float(np.std(turn)), flick=100 * rms(flick), local=100 * float(np.sqrt(np.mean(local))) if local else 0.0,
                shim=float(np.sqrt(np.sum(shim_r) / max(np.sum(shim_s), 1e-9))) if shim_s else 1.0, keep=float(k), new=float(np.sqrt(((hr - k * hs) ** 2).mean() / max((hs ** 2).mean(), 1e-12))),
                dE=float(np.linalg.norm(A - B)), dL=float(B[0] - A[0]), dC=float(np.hypot(B[1], B[2]) - np.hypot(A[1], A[2])), dh=float((hb - ha + 180) % 360 - 180) if np.hypot(A[1], A[2]) > 3 else 0.0)


def one(c, clip, H):
    a, _ = ms.clip_measures(c, H, with_edges=False)
    a.update(ms.agreement(c, ms.pair_file(clip), max(1.5, H / 32)))
    a['fine_slow'] = a['contrast'] / a['slow']; a['equal'] = 64 * a['slow'] / (a['L'] + 16)
    return a


def job(a):
    clip, root = a
    src = load_clip(clip); res, faults = load_result(root, clip, src)
    H = ms.body_height(src)
    s, r = one(src, clip, H), one(res, clip, H)
    r.update(against(src, res))
    fam, name, act = clip.split('-')
    twin = None
    if fam == 'ec':
        t = walk('cc', name) if act == STANDARD(name)[0] else stand('cc', name)
        c = load_clip(t); twin = one(c, t, ms.body_height(c)); twin['clip_name'] = t
    return clip, dict(src=s, out=r, cc=twin, faults=faults)


COLS = [('slow', 'slow', 5, 2), ('equal', 'equal', 5, 2), ('slow_range', 'range', 5, 1), ('height', 'height', 6, 1), ('side', 'side', 6, 1), ('contrast', 'fine', 5, 1), ('fine_slow', 'f/s', 5, 2), ('clip', 'clip', 5, 1), ('near', 'near', 5, 1),
        ('white', 'white', 5, 1), ('dark', 'dark', 5, 1), ('L', 'L', 5, 1), ('chroma', 'C', 5, 1), ('same_point', 'same', 5, 2), ('same_point_rms', 'sameD', 5, 1)]
DIFF = [('turn', 'turn', 5, 1), ('gain', 'gain', 6, 1), ('flick', 'flick', 5, 1), ('local', 'local', 5, 1), ('shim', 'shim', 5, 2), ('keep', 'keep', 5, 2), ('new', 'new', 5, 2), ('dE', 'dE', 5, 1), ('dL', 'dL', 5, 1), ('dC', 'dC', 5, 1), ('dh', 'dh', 5, 1)]


def line(tag, m, diff):
    t = f'{tag:22s}' + ' '.join(f'{m.get(k, np.nan):{w}.{p}f}' for k, _, w, p in COLS)
    return t + (' | ' + ' '.join(f'{m[k]:{w}.{p}f}' for k, _, w, p in DIFF) if diff else '')


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('root', type=Path); ap.add_argument('--clips', default='*', help='shell pattern of clip folders')
    ap.add_argument('--all', action='store_true', help='held-out creatures too'); ap.add_argument('--held', action='store_true', help='only the held-out creatures'); ap.add_argument('--jobs', type=int, default=4); ap.add_argument('--json', type=Path)
    a = ap.parse_args()
    root = a.root / 'frames' if (a.root / 'frames').is_dir() else a.root
    clips = sorted(p.name for p in root.iterdir() if p.is_dir() and fnmatch.fnmatch(p.name, a.clips) and (FRAMES / p.name).is_dir() and (a.all or p.name.split('-')[1] in (HELD if a.held else DEV)))
    if a.clips not in clips: clips = [c for c in clips if c.split('-')[2] in STANDARD(c.split('-')[1])]
    if not clips:
        sys.exit(f'{root} holds no stand or walk of the {"last-look" if a.held else "real" if a.all else "tuning"} creatures that fits {a.clips}' + ('. The last-look creatures need --held or --all.' if not (a.held or a.all) else '. choose.py without --tuning makes them, from a run that has maps of them.'))
    head = f'{"clip":22s}' + ' '.join(f'{n:>{w}s}' for _, n, w, _ in COLS) + ' | ' + ' '.join(f'{n:>{w}s}' for _, n, w, _ in DIFF)
    print(head)
    with ProcessPoolExecutor(max(1, min(a.jobs, 4))) as ex:
        R = {}
        for clip, r in ex.map(job, [(c, root) for c in clips]):
            R[clip] = r
            print(line(f'{clip:18s}src', r['src'], False)); print(line(f'{"":18s}out', r['out'], True))
            if r['cc']: print(line(f'{"":18s}cc', r['cc'], False))
            for f in r['faults'][:5]: print('  FAULT', clip, f)
            if len(r['faults']) > 5: print(f'  FAULT {clip} and {len(r["faults"]) - 5} more')
    mean = lambda t: {k: float(np.nanmean([r[t][k] for r in R.values() if r[t] and k in r[t]])) for k, *_ in COLS + (DIFF if t == 'out' else [])}
    print(f'mean over {len(R)} clips')
    print(line('  src', mean('src'), False)); print(line('  out', mean('out'), True))
    if any(r['cc'] for r in R.values()): print(line('  cc', mean('cc'), False))
    nf = sum(len(r['faults']) for r in R.values()); print('faults:', nf)
    if a.json: a.json.write_text(json.dumps(R, indent=1, default=float))
    return 1 if nf else 0

if __name__ == '__main__':
    raise SystemExit(main())
