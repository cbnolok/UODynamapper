#!/usr/bin/env python3
"""Even out the baked light of exported creature clips, without normals.

    python -B plain/apply.py OUTPUT_ROOT CLIP_DIR [CLIP_DIR ...] [--jobs 4] [--set name=value ...]

Writes OUTPUT_ROOT/<clip>/view-N/NNN.png and a copy of the manifest. A body's values come from every clip of that body beside CLIP_DIR."""
import argparse, inspect, os, shutil, sys
for v in ('OMP_NUM_THREADS', 'OPENBLAS_NUM_THREADS'): os.environ.setdefault(v, '1')
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path
from PIL import Image
sys.path.insert(0, str(Path(__file__).resolve().parent))
import evenlight as el


def job(a):
    clip, out, p = a; clip = Path(clip); body = el.body_values(clip, p)
    o = Path(out) / clip.name; o.mkdir(parents=True, exist_ok=True); shutil.copyfile(clip / 'manifest.json', o / 'manifest.json')
    for _, png, im, piv in el.clip_frames(clip):
        (o / png).parent.mkdir(exist_ok=True); Image.fromarray(el.relight(im, body, p, piv=piv)).save(o / png)
    return clip.name, body['H'], int((body['table'][1] > 0).sum())


if __name__ == '__main__':
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('out'); ap.add_argument('clips', nargs='+'); ap.add_argument('--jobs', type=int, default=4); ap.add_argument('--set', nargs='*', default=[])
    a = ap.parse_args(); p = dict(el.P)
    for s in a.set:
        k, v = s.split('='); assert k in p, k; p[k] = float(v)
    with ProcessPoolExecutor(max(1, min(a.jobs, 4))) as ex:
        for name, h, cells in ex.map(job, [(c, a.out, p) for c in a.clips]): print(f'{name}: body height {h:g}, {cells} table cells', flush=True)
