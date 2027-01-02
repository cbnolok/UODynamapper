#!/usr/bin/env python3
"""Even out the baked light of exported Enhanced creature clips.

    python -B data/mix/apply.py OUTPUT_ROOT CLIP_DIR [CLIP_DIR ...] [--jobs 4] [--strength 0..1] [--tone 0..1] [--rim 0..1] [--outline 0..1] [--free-grey 0|1] [--set name=value ...]

--strength 0 gives the source. --tone darkens the whole body towards Classic: about 0.5 matches its brightness. --rim darkens softly inside the silhouette, --outline the outermost texel; both 0,
because the game draws a line of its own. --free-grey 1 lets burnt texels that are exactly grey take the paint's colour; without the option it is 1 for creatures and 0 for people,
whose grey texels are keys for the dye colours. Worn items need 0 too: give it, because their clips cannot be told from a creature's by name.
Writes OUTPUT_ROOT/<clip>/view-N/NNN.png and a copy of the manifest. A body's table comes from every clip of that body beside CLIP_DIR, so pass any clip of it.
Waits while a file PAUSE is in the kit folder, also between frames."""
import argparse, json, os, shutil, sys
for v in ('OMP_NUM_THREADS', 'OPENBLAS_NUM_THREADS'): os.environ.setdefault(v, '1')
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path
from PIL import Image
sys.path[:0] = [str(Path(__file__).resolve().parent), str(Path(__file__).resolve().parents[2])]
from kitlib import PEOPLE, wait_if_paused
import mix as mx
PEOPLE_BODIES = (400, 401, 605, 606)               # the same by the package's numbers: man, woman, elf man, elf woman
MOST_JOBS = 4


def polite(frames):
    for f in frames: wait_if_paused(); yield f


def is_person(clip):
    f = Path(clip) / 'manifest.json'; return Path(clip).name.split('-')[1] in PEOPLE or json.loads(f.read_text()).get('body') in PEOPLE_BODIES


def job(a):
    clips, out, p, grey = a; p = dict(p, free_grey=float(not is_person(clips[0])) if grey is None else grey)
    body = mx.body_tables(polite(im for d in mx.siblings(clips[0]) for _, im in mx.clip_frames(d)), p); n = 0
    for clip in map(Path, clips):
        o = Path(out) / clip.name; o.mkdir(parents=True, exist_ok=True); shutil.copyfile(clip / 'manifest.json', o / 'manifest.json')
        for png, im in polite(mx.clip_frames(clip)):
            (o / png).parent.mkdir(exist_ok=True); Image.fromarray(mx.relight(im, body, p)).save(o / png); n += 1
    names = ' '.join(Path(c).name for c in clips)
    return f"{names}: {n} frames" + (f", body height {body['H']:g}, {body['cells']} cells, free grey {p['free_grey']:g}" if body else ', no solid texel: left as they are')


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('out'); ap.add_argument('clips', nargs='+'); ap.add_argument('--jobs', type=int, default=MOST_JOBS); ap.add_argument('--set', nargs='*', default=[])
    ap.add_argument('--free-grey', type=float, choices=(0, 1)); [ap.add_argument('--' + k, type=float) for k in ('strength', 'tone', 'rim', 'outline')]
    a = ap.parse_args(); p = dict(mx.P); p.update({k: v for k, v in vars(a).items() if k in p and k != 'free_grey' and v is not None}); grey = a.free_grey
    for s in a.set:
        k, v = s.split('=')
        if k not in p: raise SystemExit(f'--set {k}: there is no such setting. There are: {" ".join(p)}')
        p[k] = float(v); grey = p[k] if k == 'free_grey' else grey
    by = {}
    for c in a.clips: by.setdefault((str(Path(c).parent), Path(c).name.rsplit('-', 1)[0]), []).append(c)
    with ProcessPoolExecutor(max(1, min(a.jobs, MOST_JOBS))) as ex:
        for r in ex.map(job, [(c, a.out, p, grey) for c in by.values()]): print(r, flush=True)


if __name__ == '__main__':
    main()
