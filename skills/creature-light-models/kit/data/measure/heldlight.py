"""The light fitted on the development creatures, frozen, on the held-out ones (stand): only one brightness per paint class is free. No tuning."""
import json
from concurrent.futures import ProcessPoolExecutor
from light import *

def job(a):
    clip, l, D = a
    S = thin(samples(clip)); y = S['col'] @ LUMA; cl = paints(S['col'], 1 if 'human' in clip else 4); K = cl.max() + 1; one = np.zeros(len(y), int)
    s = 1 - D + D * np.maximum(S['n'] @ np.array(l), 0)
    base = ((y - y.mean()) ** 2).sum()
    mirror = 1 - D + D * np.maximum(S['n'] @ (np.array(l) * (-1, 1, 1)), 0)
    return clip, 1 - solve(y, np.ones(len(y)), cl, K)[0] / base, 1 - solve(y, s, one, 1)[0] / base, 1 - solve(y, s, cl, K)[0] / base, 1 - solve(y, mirror, cl, K)[0] / base

if __name__ == '__main__':
    P = {f: d for f, kw, sp, d in json.load(open('pooled.json')) if not kw and sp == 'lin'}
    with ProcessPoolExecutor(4) as ex:
        for f in ('ec', 'cc'):
            R = list(ex.map(job, [(stand(f, n), P[f]['l'], P[f]['D']) for n in HELD]))
            for r in R: print('%-18s R2 paint %.2f, frozen light %.2f, both %.2f, both with the light mirrored left to right %.2f' % r)
            m = np.array([r[1:] for r in R]); print(f, 'mean', m.mean(0).round(2), 'light adds to paint in', int((m[:, 2] > m[:, 0]).sum()), 'of', len(m), '; true side better than mirrored in', int((m[:, 2] > m[:, 3]).sum()))
