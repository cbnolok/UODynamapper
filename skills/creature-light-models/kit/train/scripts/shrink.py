"""shrink.py EXR_DIR OUT_DIR [--keep] [--watch N]: turns the renders of each finished body into OUT_DIR/NAME.npz, maps at one value a texel, and deletes the EXRs.
Per frame K-V (step, facing), float16, bounding box only: maps = alpha, albedo 3, sunE, sky, sunC, gloss, normal 3 (x right, y up, z viewer), depth (texels away from the viewer), rest 3 (place on the resting body), part (1 on the further side of an overlap of 3 texels or more); pivot; next = for each texel the flat index of the same place in the following frame, -1 where hidden."""
import argparse, glob, json, os, shutil, sys, time
import numpy as np
sys.dont_write_bytecode = True
import where; sys.path[:0] = [os.path.dirname(os.path.abspath(__file__)), where.TRUTH + '/scripts']
import passes as X, truthmaps as TM
from scipy.spatial import cKDTree
NAMES = dict(alpha=0, albedo=slice(1, 4), sE=4, sS=5, sC=6, gl=7, n=slice(8, 11), depth=11, rest=slice(12, 15), part=15)
NEAR = 1.2     # texels on the resting body within which two texels show the same place


def frame(path):
    s, g = X.read(path); o = g['over']; d, _ = TM.read(path); a = s['a'][..., None]; W = lambda x: X.down((x if x.ndim == 3 else x[..., None]) * a, o); al = X.down(a, o); q = np.maximum(al, 1e-6); n = W(s['n']); n = n / np.maximum(np.linalg.norm(n, axis=-1, keepdims=True), 1e-6)
    zk = [k for k in d if k.split('.')[-2] == 'Depth'][0]; z = d[zk]; cov = (z < 1e5) & (s['a'] > .5); ca = np.maximum(s['a'], 1e-3)[..., None]; B = np.array((g['right'], g['up'], g['back'])).T; tn = TM.channels(d, 'tnrm') / ca @ B; rest = TM.channels(d, 'rest') / ca; z = np.where(cov, z - 1500, 0)
    gx, gy = TM.gaps(z, cov, tn[..., 0], tn[..., 1], np.abs(tn[..., 2])); G = np.zeros(z.shape)
    for gp, A, C in ((gx, np.s_[:, :-1], np.s_[:, 1:]), (gy, np.s_[:-1, :], np.s_[1:, :])):
        v = np.abs(gp)
        for side, m in ((C, gp > 0), (A, gp < 0)): t = G[side]; u = m & (v > t); t[u] = v[u]; G[side] = t
    h, w = z.shape[0] // o, z.shape[1] // o; blk = lambda x: x.reshape(h, o, w, o, *x.shape[2:]).swapaxes(1, 2).reshape(h, w, o * o, *x.shape[2:]); part = TM.long_enough(np.sort(blk(G), -1)[..., -2] >= TM.PART_GAP); c = o * o // 2; ok = blk(cov)[:, :, c]
    with np.errstate(all='ignore'):
        import warnings; warnings.simplefilter('ignore'); dep = np.nan_to_num(np.nanmedian(np.where(blk(cov), blk(z), np.nan), -1))
    M = np.concatenate([al, W(s['paint']) / q, W(s['sunE']) / q, W(s['sky']) / q, W(s['sunC']) / q, W(s['shine'] * s['gloss']) / q, n, dep[..., None], np.where(ok[..., None], blk(rest)[:, :, c], 999.), part[..., None]], -1)
    m = np.round(al[..., 0] * 255) > 0; ys, xs = np.nonzero(m); y0, y1, x0, x1 = ys.min(), ys.max() + 1, xs.min(), xs.max() + 1; return (M * m[..., None])[y0:y1, x0:x1].astype(np.float32), (g['pivot'][0] - x0, g['pivot'][1] - y0), (g['k'], g['view'])


def body(d, out):
    F = {}
    for p in sorted(glob.glob(d + '/*.exr')): M, pv, key = frame(p); F[key] = (M, pv)
    D = {}
    for (k, v), (M, pv) in F.items():
        D[f'{k}-{v}.maps'] = M.astype(np.float16); D[f'{k}-{v}.pivot'] = np.array(pv)
        if (k + 1, v) in F:
            N = F[k + 1, v][0]; a, b = (M[..., 0] > .98) & (M[..., 12] < 900), (N[..., 0] > .98) & (N[..., 12] < 900); nx = np.full(M.shape[:2], -1, np.int32); dist, i = cKDTree(N[b][:, 12:15]).query(M[a][:, 12:15], distance_upper_bound=NEAR); q = np.append(np.flatnonzero(b), -1); nx[a] = q[i]; D[f'{k}-{v}.next'] = nx
    D['info'] = np.array(open(d + '/done.json').read()); np.savez_compressed(out, **D); nx = np.concatenate([D[k].ravel()[D[k].ravel() >= -1] for k in D if k.endswith('.next')] or [np.zeros(1)]); al = [M[..., 0] > .98 for M, _ in F.values()]
    print(os.path.basename(out), len(F), 'frames', int(np.mean([a.sum() for a in al])), 'texels, followed', round(float((nx >= 0).sum() / max(1, np.mean([a.sum() for a in al]) * sum(k.endswith('.next') for k in D))), 2), os.path.getsize(out) >> 10, 'KiB', flush=True)


if __name__ == '__main__':
    p = argparse.ArgumentParser(); p.add_argument('exr'); p.add_argument('out'); p.add_argument('--keep', action='store_true'); p.add_argument('--watch', type=int, default=0, help='go on until this many bodies are done'); p.add_argument('--share', default='0/1'); a = p.parse_args(); os.makedirs(a.out, exist_ok=True); t = time.time(); i, n = map(int, a.share.split('/'))
    while True:
        new = 0
        for d in sorted(glob.glob(a.exr + '/*')):
            o = f'{a.out}/{os.path.basename(d)}.npz'
            if not os.path.exists(d + '/done.json') or os.path.exists(o) or sum(map(ord, d)) % n != i: continue
            try: body(d, o); new += 1
            except Exception as e: print('FAILED', d, repr(e), flush=True); os.rename(d + '/done.json', d + '/bad.json'); continue
            if not a.keep: [os.remove(q) for q in glob.glob(d + '/*.exr')]
        if len(glob.glob(a.out + '/*.npz')) >= a.watch or os.path.exists(a.exr + '/STOP'): break
        if not new: time.sleep(5)
