import numpy as np
from common import *
from geom import *
from synth import *
for fam in ('ec', 'cc'):
    for body in BODIES:
        T = truth(body, PITCH[fam]); E = estimate({v: (T[v]['mask'], T[v]['piv']) for v in VIEWS}, PITCH[fam], 2.0)
        a = np.concatenate([ang(E[v]['hull'], E[v]['infl'])[E[v]['hit']] for v in VIEWS])
        print(fam, body, f'hull against inflation: median {np.median(a):.1f} p90 {np.percentile(a, 90):.1f}')
