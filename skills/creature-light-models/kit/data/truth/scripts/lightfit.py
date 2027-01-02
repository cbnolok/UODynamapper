"""lightfit.py [enhanced|classic] [NAME...] : runs the fit that measured the client's light (measure/pooled.py) on the rendered pictures, unchanged, to see whether it finds the same light.
Known in the pictures: Enhanced l = (-0.27, 0.82, 0.50), Classic (-0.03, 0.24, 0.97), both normalised, ambient as in compose.py, plus cast shadows, gloss, clipping."""
import json, os, sys; H = os.path.dirname(os.path.abspath(__file__)); T = os.path.dirname(H); R = os.path.dirname(T); sys.path[:0] = [H, R + '/measure']
from pathlib import Path
import numpy as np
from PIL import Image
import common, geocache, light, pooled
kind = sys.argv[1] if len(sys.argv) > 1 else 'enhanced'; names = sys.argv[2:] or 'yeti brute villager bull pinto fox hydra tyrant'.split(); real = common.load_clip


def frames(c, root=None):
    C = real(c, Path(T) / 'frames')
    if kind == 'classic': C = {v: [(k, np.dstack((np.asarray(Image.open(f'{T}/maps/{c}/view-{v}/{k:03d}.classic.png').convert('RGB')), im[..., 3])), p) for k, im, p in q] for v, q in C.items()}
    return C


def tell(who, o):
    l = np.array(o['l']); print(f'{who:8s} l', l.round(2), 'ambient', round(1 - o['D'], 2), '| variance explained: paint', round(o['paint'], 2), 'light', round(o['light'], 2), 'both, light on the camera', round(o['cam'], 2), 'on the body', round(o['body'], 2),
        '| response at n.l 0..1', ' '.join('-' if c is None else f'{c:.2f}' for c in o['curve']), 'behind', o['dark'] and round(o['dark'], 2))


for f, kw, space, o in json.load(open(R + '/measure/pooled.json')):
    if f == ('cc' if kind == 'classic' else 'ec') and space == 'lin' and not kw: tell('client', o)
geocache.CACHE = Path(T) / 'work/geo'; geocache.load_clip = light.load_clip = pooled.load_clip = frames; pooled.DEV = names
tell('ours', pooled.job(('ec', {}, 'lin'))[3])
