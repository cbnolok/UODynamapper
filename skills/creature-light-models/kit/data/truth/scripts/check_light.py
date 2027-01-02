import os, sys; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import numpy as np, passes as X
for f in sys.argv[1:]:
    s, g = X.read(f); a = s['a'] > .99; n = s['n'][a]; l = np.array((-.27, .82, .50)); l /= np.linalg.norm(l); c = np.array((-.03, .24, .97)); c /= np.linalg.norm(c); e = np.maximum(n @ l, 0); k = np.maximum(n @ c, 0)
    print(f[-20:], '|n|', np.percentile(np.linalg.norm(n, axis=1), (5, 50, 95)).round(3), 'nz', np.percentile(n[:, 2], (1, 50, 99)).round(2))
    for q in ('sunE', 'sunC', 'sky', 'gloss', 'shine'): print('  ', q, np.percentile(s[q][a], (1, 5, 25, 50, 75, 95, 99)).round(3))
    print('   n.l E', np.percentile(e, (5, 25, 50, 75, 95)).round(3), 'C', np.percentile(k, (5, 25, 50, 75, 95)).round(3), 'corr', np.corrcoef(e, s['sunE'][a])[0, 1].round(3), np.corrcoef(k, s['sunC'][a])[0, 1].round(3))
    for i, u in enumerate('xyz'): print('   corr n', u, 'E', np.corrcoef(n[:, i], s['sunE'][a])[0, 1].round(2), 'C', np.corrcoef(n[:, i], s['sunC'][a])[0, 1].round(2))
