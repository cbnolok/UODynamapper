"""basis.py NAME... : shrinks the EXRs of a body to texels and stores the parts the light is mixed from in basis/NAME.npz, so that the light can be changed without rendering again.
Parts, each the coverage-weighted mean over a texel, linear: alpha; pE, pS, pC = paint times the Enhanced sun, the ambient, the Classic sun; gl = shine times gloss; albedo; n (camera axes); sE, sS, sC = the lights alone."""
import glob, os, sys; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import numpy as np
import passes as X
T = os.path.dirname(os.path.dirname(os.path.abspath(__file__))); os.makedirs(T + '/basis', exist_ok=True)
for name in sys.argv[1:]:
    D = {}
    for f in sorted(glob.glob(f'{T}/exr/{name}/*.exr')):
        s, g = X.read(f); a = s['a'][..., None]; W = lambda x: X.down((x if x.ndim == 3 else x[..., None]) * a, g['over']); al = X.down(a, g['over']); q = np.maximum(al, 1e-6)
        n = W(s['n']); n = n / np.maximum(np.linalg.norm(n, axis=-1, keepdims=True), 1e-6); p = s['paint']; e = {k: s[k][..., None] for k in ('sunE', 'sky', 'sunC', 'gloss', 'shine')}
        B = dict(alpha=al, pE=W(p * e['sunE']) / q, pS=W(p * e['sky']) / q, pC=W(p * e['sunC']) / q, gl=W(e['shine'] * e['gloss']) / q, albedo=W(p) / q, n=n, sE=W(e['sunE']) / q, sS=W(e['sky']) / q, sC=W(e['sunC']) / q)
        m = np.round(al[..., 0] * 255) > 0; ys, xs = np.nonzero(m); y0, y1, x0, x1 = ys.min(), ys.max() + 1, xs.min(), xs.max() + 1; key = f"{g['action']}-{g['view']}-{g['k']}"
        D[key + '.maps'] = (np.concatenate([B[k] for k in ('alpha', 'pE', 'pS', 'pC', 'gl', 'albedo', 'n', 'sE', 'sS', 'sC')], -1)[y0:y1, x0:x1] * m[y0:y1, x0:x1, None]).astype(np.float16); D[key + '.pivot'] = np.array((g['pivot'][0] - x0, g['pivot'][1] - y0))
    np.savez_compressed(f'{T}/basis/{name}.npz', **D); print(name, len(D) // 2, os.path.getsize(f'{T}/basis/{name}.npz') >> 10, 'KiB')
