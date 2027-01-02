"""blind_blur.py OUT MATCH CLIP_DIR... : the control that fools a score of evenness. ln brightness is blurred with the scorer's own width (body height / 16) and 70 % of it
is divided out, whatever it is, light or paint. MATCH is the result (OUT-like folder, for example the frames of ../normals) whose mean L* it is brought to, body by body.
All clips of a body given in one call share their constants. Writes OUT/CLIP/view-N/NNN.png and the manifest."""
import json, os, shutil, sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path
for v in ('OMP_NUM_THREADS', 'OPENBLAS_NUM_THREADS'): os.environ.setdefault(v, '1')
sys.path[:0] = [str(Path(__file__).resolve().parents[2] / 'measure')]
import numpy as np
from PIL import Image
import common as cm
import measures as ms
SHARE, JOBS, STEPS, MIN_TEXELS = 0.7, 4, 14, 60      # share divided out; processes; halvings of the search for the exposure; smaller frames do not count for the mean


def job(a):
    out, match, dirs = a; clips = [(d, cm.load_clip(d.name, d.parent), cm.load_clip(d.name, match)) for d in dirs]; H = np.median([ms.body_height(c) for _, c, _ in clips])
    F = [(d, v, i, im, r[v][i][1]) for d, c, r in clips for v in c for i, (_, im, _) in enumerate(c[v])]; M = [cm.interior(im, ms.EDGE_CUT) for *_, im, _ in F]; L = [cm.linear(im[..., :3]) for *_, im, _ in F]
    mean_of = lambda pics: np.mean([cm.lstar(p[m] @ cm.LUMA).mean() for p, m in zip(pics, M) if m.sum() >= MIN_TEXELS]); want = mean_of([cm.linear(r[..., :3]) for *_, r in F]); y = [np.log(l @ cm.LUMA + ms.EPS) for l in L]; flat = np.concatenate([q[m] for q, m in zip(y, M)]).mean()
    G = [np.exp(-SHARE * (cm.nblur(q, im[..., 3] / 255, ms.SLOW * H) - flat))[..., None] for q, (*_, im, _) in zip(y, F)]; lo, hi = -3., 3.
    for _ in range(STEPS):
        e = (lo + hi) / 2; lo, hi = (lo, e) if mean_of([np.clip(l * g * np.exp(e), 0, 1) for l, g in zip(L, G)]) > want else (e, hi)
    names = {d.name: {v['direction']: [s['png'] for s in v['slots'] if s['status'] == 'present'] for v in json.loads((d / 'manifest.json').read_text())['views']} for d in dirs}
    for (d, v, i, im, _), l, g in zip(F, L, G):
        q = im.copy(); w = im[..., 3] > 0; q[..., :3][w] = np.round(cm.encode((l * g)[w] * np.exp(e)) * 255); p = out / d.name / names[d.name][v][i]; p.parent.mkdir(parents=True, exist_ok=True); Image.fromarray(q).save(p)
    for d in dirs: shutil.copyfile(d / 'manifest.json', out / d.name / 'manifest.json')
    return dirs[0].name.rsplit('-', 1)[0]


if __name__ == '__main__':
    if len(sys.argv) < 4: raise SystemExit(__doc__)
    out, match, *dirs = map(Path, sys.argv[1:]); by = {}
    for d in dirs: by.setdefault((d.parent, d.name.rsplit('-', 1)[0]), []).append(d)
    with ProcessPoolExecutor(JOBS) as ex:
        for n in ex.map(job, [(out, match, v) for v in by.values()]): print(n, flush=True)
