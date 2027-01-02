"""Limb edges and agreement across facings, all creatures, Enhanced beside Classic."""
import json
from concurrent.futures import ProcessPoolExecutor
from common import *
from measures import *
from scipy.stats import wilcoxon

def job(clip):
    c = load_clip(clip); z = pair_file(clip); H = body_height(c)
    r = limb_measures(c, z); r.update(agreement(c, z, max(1.5, H / 32)))
    # control: the second facing's texels shuffled within their facing: what no common body point would give
    return clip, r

if __name__ == '__main__':
    clips = [g(f, n) for f in ('ec', 'cc') for n in ALL for g in (stand, walk)]
    with ProcessPoolExecutor(4) as ex: R = dict(ex.map(job, clips))
    json.dump(R, open('stats2.json', 'w'))
    ks = ['limb_seam', 'limb_seam_all', 'limb_line', 'limb_line_all', 'same_point', 'same_point_rms', 'pairs']
    for c in clips: print(f'{c:18s}', ' '.join(f'{k} {R[c].get(k, np.nan):.2f}' for k in ks))
    for t, g in (('stand', stand), ('walk', walk)):
        for name, f in (('seam excess', lambda r: r['limb_seam'] - r['limb_seam_all']), ('line excess', lambda r: r['limb_line'] - r['limb_line_all']), ('line', lambda r: r['limb_line']), ('same_point', lambda r: r['same_point']), ('same_point_rms', lambda r: r['same_point_rms'])):
            e = np.array([f(R[g('ec', n)]) for n in ALL]); c = np.array([f(R[g('cc', n)]) for n in ALL]); ok = np.isfinite(e + c)
            print(f'{t} {name}: Enhanced median {np.nanmedian(e):.2f} Classic {np.nanmedian(c):.2f}, Enhanced higher in {int((e[ok] > c[ok]).sum())}/{ok.sum()} p {wilcoxon(e[ok], c[ok]).pvalue:.4f}')
