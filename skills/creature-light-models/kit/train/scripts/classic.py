"""classic.py OUT CLIP_DIR... [--no-rebuild]: the best way without a network so far, as the line to beat: burnt colour rebuilt (repair.py), then evened (even.py, which is the mix of data/mix with one more input) with detail 0, half the solver steps, free grey.
CLIP_DIR as in data/frames. JOBS in the environment: processes, 3. People's dyed texels are not kept grey here: do not use it for them."""
import os, sys, json
for v in ('OMP_NUM_THREADS', 'OPENBLAS_NUM_THREADS'): os.environ.setdefault(v, '1')
sys.dont_write_bytecode = True; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from pathlib import Path
import numpy as np
from PIL import Image
from concurrent.futures import ProcessPoolExecutor
import repair as rp, even as ev
TO = ev.TO_LINEAR; BEST = dict(detail=0, iters=.5, free_grey=1)


def height(ims): return float(np.median([np.ptp(np.nonzero((im[..., 3] >= 128).any(1))[0]) + 1 for im in ims if (im[..., 3] >= 128).any()]))


def hints(frames, rebuild=True, toney=None):
    """[(rebuilt linear, evened linear)] of one body's frames"""
    toney = frames[::3] if toney is None else toney; B = dict(H=height(toney), table=rp.body_table(toney, lambda im: TO[im[..., :3]], rp.P)); reb = [rp.repair(f, TO[f[..., :3]], B, rp.P)[0] if rebuild else TO[f[..., :3]] for f in frames]; p = dict(ev.P, **BEST); t = ev.body_tables(frames, p, reb); return reb, [ev.relight(f, t, p, r) for f, r in zip(frames, reb)]


def job(x):
    out, c, F, reb = x; os.nice(19 - os.nice(0)); _, E = hints([f for _, _, f in F], reb)
    for (cl, p, _), e in zip(F, E): q = Path(out) / cl / p; q.parent.mkdir(parents=True, exist_ok=True); Image.fromarray(e).save(q)
    return c, len(F)


def clips(dirs):
    B = {}
    for d in map(Path, dirs):
        for v in json.loads((d / 'manifest.json').read_text())['views']:
            for s in v['slots']:
                if s['status'] == 'present': B.setdefault(d.name.rsplit('-', 1)[0], []).append((d.name, s['png'], np.asarray(Image.open(d / s['png']).convert('RGBA'))))
    return B


if __name__ == '__main__':
    reb = '--no-rebuild' not in sys.argv; A = [a for a in sys.argv[1:] if not a.startswith('--')]
    with ProcessPoolExecutor(int(os.environ.get("JOBS", 3))) as ex:
        for r in ex.map(job, [(A[0], c, F, reb) for c, F in clips(A[1:]).items()]): print(*r, flush=True)
