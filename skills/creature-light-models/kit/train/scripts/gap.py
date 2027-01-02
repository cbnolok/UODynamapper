"""gap.py RUN LIST...: the held-out figures of train.py for the bodies of each list, each with new paint twice; a list of the bodies trained on beside one of held-out bodies shows how much is learnt by heart.
LIST: a file of names, or FILE:FROM:TO for a part of it."""
import os, sys
sys.dont_write_bytecode = True; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__))); ARGS = sys.argv[1:]; sys.argv = ['train.py', 'x', '--train', 'x', '--val', 'x']
import numpy as np, torch
import train as Tr, mixer as mx, net as N, infer
torch.set_num_threads(3); m = infer.load(ARGS[0])
for l in ARGS[1:]:
    f, _, r = l.partition(':'); n = open(f).read().split(); n = n[slice(*map(int, r.split(':')))] if r else n; B = mx.Bodies(n, .3, hint=m.cfg['hint']); rng = np.random.default_rng(5); S = []
    for k in n * 2:
        b = Tr.tensors(mx.stack([B.sample(rng, k)]), 'cpu')
        with torch.no_grad(), torch.autocast('cpu', torch.bfloat16): o = m(b['pic'], b['alpha'], b['group'], b.get('hint'))
        S.append(torch.stack([Tr.score(N.linear(b['pic']), b), Tr.score(o['even'].float(), b)]))
    q = torch.stack(S).mean(0); print(l, len(n), 'bodies: source all slow fine colour', [round(float(x), 2) for x in q[0]], 'network', [round(float(x), 2) for x in q[1]], 'ratio of all', round(float(q[1, 0] / q[0, 0]), 2), flush=True)
