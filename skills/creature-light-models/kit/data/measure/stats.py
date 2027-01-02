"""Plain light statistics of every creature, stand and walk, Enhanced beside Classic. No tuning."""
import json
from concurrent.futures import ProcessPoolExecutor
from common import *
from measures import *

KEYS = ['L', 'spread', 'slow', 'slow_range', 'slow_ratio', 'slow_cv', 'height', 'height_r2', 'topbot', 'side', 'clip', 'near', 'white', 'dark', 'contrast', 'contrast_spread', 'edge_step', 'line_depth', 'line_share', 'chroma', 'chroma_spread', 'sat']

def job(a):
    clip, slow = a
    return clip, slow, clip_measures(load_clip(clip), slow=slow, with_edges=slow == SLOW)

if __name__ == '__main__':
    jobs = [(g(f, n), s) for f in ('ec', 'cc') for n in ALL for g in (stand, walk) for s in (SLOW, SLOW / 2, SLOW * 2)]
    with ProcessPoolExecutor(4) as ex:
        res = list(ex.map(job, jobs))
    T = {(c, s): m for c, s, m in res}
    M_ = {c: T[c, SLOW][0] for c, s in T}
    json.dump({c: dict(all=T[c, SLOW][0], views=T[c, SLOW][1]) for c in M_}, open('stats.json', 'w'), indent=0)
    print('clip                ' + ' '.join(f'{k[:9]:>9s}' for k in KEYS))
    for f in ('ec', 'cc'):
        for g in (stand, walk):
            for n in ALL:
                m = M_[g(f, n)]; print(f'{g(f, n):20s}' + ' '.join(f'{m.get(k, float('nan')):9.2f}' for k in KEYS))
    print()
    from scipy.stats import wilcoxon
    for g, t in ((stand, 'stand'), (walk, 'walk')):
        for k in KEYS:
            e = np.array([M_[g('ec', n)][k] for n in ALL]); c = np.array([M_[g('cc', n)][k] for n in ALL])
            hi = int((e > c).sum())
            print(f'{t:6s}{k:16s} Enhanced median {np.median(e):7.2f} mean {e.mean():7.2f} [{e.min():.2f}..{e.max():.2f}]   Classic median {np.median(c):7.2f} mean {c.mean():7.2f} [{c.min():.2f}..{c.max():.2f}]   Enhanced higher in {hi}/16  p {wilcoxon(e, c).pvalue:.4f}')
    for s in (SLOW / 2, SLOW, SLOW * 2):
        e = np.array([T[g('ec', n), s][0]['slow'] for n in ALL for g in (stand, walk)]); c = np.array([T[g('cc', n), s][0]['slow'] for n in ALL for g in (stand, walk)])
        print(f'slow variation at sigma {s:.4f} body heights: Enhanced median {np.median(e):.2f} Classic {np.median(c):.2f} L*, higher in {int((e > c).sum())}/32')
