"""stats_final.py : the measures of stats.py on the written files, all frames: walk and stand against the client's, and the Classic-lit truth against the client's Classic frames."""
import json, os, sys; H = os.path.dirname(os.path.abspath(__file__)); T = os.path.dirname(H); R = os.path.dirname(T); sys.path[:0] = [H, R + '/measure']
import numpy as np
from PIL import Image
import common
from stats import KEYS, line, measure
N = 'brute pinto yeti villager bull fox hydra tyrant'.split(); med = lambda S, p=50: {k: float(np.nanpercentile([s[k] for s in S], p)) for k, *_ in KEYS}


def classic(clip):
    C = common.load_clip(clip, T + '/frames'); m = json.load(open(f'{T}/frames/{clip}/manifest.json'))
    return {v['direction']: [(k, np.dstack((np.asarray(Image.open(f"{T}/maps/{clip}/{s['png'][:-4]}.classic.png").convert('RGB')), im[..., 3])), p) for (k, im, p), s in zip(C[v['direction']], v['slots'])] for v in m['views']}


print(' ' * 18 + ' '.join(f'{n:>7s}' for _, n, _ in KEYS))
for act, word in ((22, 'walk'), (25, 'stand')):
    S = [measure(common.load_clip(f'ec-{n}-{act}')) for n in common.ALL]; Q = [measure(common.load_clip(f'ec-{n}-{act}', T + '/frames')) for n in N]
    for t, p in (('median', 50), ('10 %', 10), ('90 %', 90)): print(line(f'client {word} {t}', med(S, p)))
    for n, q in zip(N, Q): print(line(f'  {n}', q))
    print(line(f'ours {word} median', med(Q)))
print(line('client Classic', med([measure(common.load_clip(common.walk('cc', n))) for n in common.ALL]))); print(line('ours Classic', med([measure(classic(f'ec-{n}-22')) for n in N])))
