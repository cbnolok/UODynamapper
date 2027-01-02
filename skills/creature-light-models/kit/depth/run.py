#!/usr/bin/env python3
"""The shade between limbs, for many clips: depth and motion on the card, the rest on the processor.

    python depth/run.py --time                                         how long 96 typical frames take; writes nothing
    python depth/run.py --truth --keep                                 the truth set (400 frames), for score.py
    python depth/run.py --keep --clips "ec-*-22" "ec-*-25"             walk and stand of the real creatures in data/frames, for look.py
    python depth/run.py --root FOLDER --tag all                        every clip of an export in the form of data/frames

Writes work/shade/TAG/CLIP/view-N/NNN.png: one byte a texel, 0 no shade, 255 full shade, same size as the sprite. To use it: paint in linear light * (1 - 0.45 * value / 255), alpha untouched.
--keep also stores what the networks said (view-N.npz), so that score.py and look.py can try other thresholds without a card.
A facing is written when it is complete, so a stopped run goes on with the same command. People are left out unless they are named. work/shade/TAG/log.jsonl holds seconds and sizes.
--shard I/N takes the I-th of N shares, counted from 0, to split the clips between cards; choose the card with ROCR_VISIBLE_DEVICES."""
import os
for v in ('OMP_NUM_THREADS', 'OPENBLAS_NUM_THREADS'): os.environ.setdefault(v, '1')
import argparse, fnmatch, json, multiprocessing, shutil, sys, time
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path
HERE = Path(__file__).resolve().parent; sys.path[:0] = [str(HERE), str(HERE.parent)]
import numpy as np
from PIL import Image
from kitlib import PEOPLE, REAL, TRUTH, WORK, check_tag, load_clip, wait_if_paused
import shade

OUT = WORK / 'shade'
ENLARGE = ((250, 4), (470, 3), (10 ** 9, 2))                       # by the longest side of a creature's frames: times enlarged for the depth network
TYPICAL, TYPICAL_VIEWS = ('ec-wolf-22', 'ec-horse-22', 'ec-ogre-22', 'ec-gargoyle4-22', 'ec-dragon-22'), (4, 5)     # 96 frames, mean box 17,500 texels
PACKAGE, PACKAGE_BOX = 270_682, 14_720                             # distinct frames of the 379 creatures without people and worn items, counted; their mean box in texels
CPU_THREADS = 6                                                    # of the networks, when there is no card


def name(clip): return clip.split('-')[1]


def sizes(root, clip):
    """{facing: sizes of its frames}, from the list of the clip: no picture is opened"""
    return {v['direction']: [s['size'] for s in v['slots'] if s['status'] == 'present'] for v in json.loads((Path(root) / clip / 'manifest.json').read_text())['views']}


def finish(out, frames, depth, motion, loop, t, keep):
    """The part without a network, in a process of its own: seconds of processor time. The folder gets its name when it is complete"""
    t0 = time.process_time(); r = shade.shade(frames, depth, motion, loop, t)
    if out is not None:
        new = out.with_name('.' + out.name); shutil.rmtree(new, ignore_errors=True); new.mkdir(parents=True)
        for f, (_, z) in zip(frames, r): Image.fromarray(np.round(z * 255).astype(np.uint8)).save(new / Path(f.png).name)
        if keep: np.savez_compressed(out.with_suffix('.npz'), loop=loop, **{f'{k}{f.slot}': x for f, d, m in zip(frames, depth, motion or [None] * len(frames)) for k, x in (('depth', d.astype(np.float16)), *((('next', m[0]), ('prev', m[1])) if m else ()))})
        new.rename(out)
    return time.process_time() - t0


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter); ap.add_argument('--clips', nargs='+', default=['ec-*'], help='names or patterns in quotation marks'); ap.add_argument('--root', type=Path); ap.add_argument('--truth', action='store_true'); ap.add_argument('--tag'); ap.add_argument('--views', type=int, nargs='*')
    ap.add_argument('--device', default='auto'); ap.add_argument('--dtype', default='bf16', choices=('fp32', 'bf16', 'fp16'), help='of the large part of the depth network; the rest is always fp32'); ap.add_argument('--batch', type=int, default=4); ap.add_argument('--workers', type=int, default=max(1, (os.cpu_count() or 2) - 2), help='processes for the part without a network')
    ap.add_argument('--threshold', type=float, default=shade.THRESHOLD); ap.add_argument('--scale', type=int, help='times enlarged, for every creature'); ap.add_argument('--keep', action='store_true'); ap.add_argument('--shard', default='0/1'); ap.add_argument('--limit', type=int, help='stop after so many frames'); ap.add_argument('--time', action='store_true'); a = ap.parse_args()
    root = a.root or (TRUTH / 'frames' if a.truth else REAL); tag = check_tag(a.tag or ('truth' if a.truth else 'real')); names = sorted(p.parent.name for p in root.glob('ec-*/manifest.json'))
    if a.time: a.clips, a.views = list(TYPICAL), a.views or list(TYPICAL_VIEWS)
    if none := [q for q in a.clips if not any(fnmatch.fnmatch(c, q) for c in names)]: raise SystemExit(f'no clip in {root} fits {" ".join(none)}')
    i, n = map(int, a.shard.split('/')); clips = [c for c in names if any(fnmatch.fnmatch(c, q) and (name(c) not in PEOPLE or name(c) in q) for q in a.clips)][i::n]
    size = {c: sizes(root, c) for c in names}; side = {}
    for c in names: side[name(c)] = max(side.get(name(c), 0), *(max(s) for v in size[c].values() for s in v), 0)
    times = lambda c: a.scale or next(k for s, k in ENLARGE if side[name(c)] <= s)
    here = OUT / tag; conf = dict(root=root.name, threshold=a.threshold, scale=a.scale, dtype=a.dtype); cf = here / 'config.json'
    if not a.time:
        here.mkdir(parents=True, exist_ok=True)
        if cf.exists() and json.loads(cf.read_text()) != conf: raise SystemExit(f'{here} was made with other settings: {cf.read_text()}\nUse another --tag.')
        cf.write_text(json.dumps(conf))
    wait_if_paused(); import torch, nets
    dev = 'cuda' if a.device == 'auto' and torch.cuda.is_available() else 'cpu' if a.device == 'auto' else a.device; torch.set_num_threads(CPU_THREADS); card = dev.startswith('cuda')
    def halving(f, size):
        """f(batch); when the card runs out of memory, with half the batch"""
        while True:
            try: return f(size)
            except torch.OutOfMemoryError:
                if size == 1: raise
            torch.cuda.empty_cache(); size //= 2; print(f'  out of memory, now {size} at once', flush=True)
    t = time.time(); D, M = nets.Depth(dev, a.dtype), nets.Motion(dev); print(f'{torch.cuda.get_device_name() if card else "processor"}, torch {torch.__version__}; networks loaded in {time.time() - t:.0f} s; {len(clips)} clips', flush=True)
    sec = dict(depth=0., motion=0., rest=0.); count = texels = 0; wall = time.time()
    with ProcessPoolExecutor(a.workers, mp_context=multiprocessing.get_context('spawn')) as pool:
        waiting = []
        def take(most):
            while len(waiting) > most: f, r = waiting.pop(0); r['rest_s'] = round(f.result() / r['frames'], 4); sec['rest'] += r['rest_s'] * r['frames']; a.time or open(here / 'log.jsonl', 'a').write(json.dumps(r) + '\n')
        for turn in ('warm', 'timed') if a.time else ('',):              # a card compiles its kernels at the first picture of each size, so the first round of --time does not count
            if turn == 'timed': sec.update(depth=0., motion=0., rest=0.); count = texels = 0; wall = time.time()
            for c in clips:
                if a.limit and count >= a.limit: break
                out = lambda v: here / c / f'view-{v}'; todo = [v for v, s in size[c].items() if s and (not a.views or v in a.views) and (a.time or not out(v).is_dir() or (a.keep and not out(v).with_suffix('.npz').exists()))]
                if not todo: continue
                C = load_clip(c, root); loop = shade.repeats([f for f in C.values() if f])
                for v in todo:
                    if a.limit and count >= a.limit: break
                    wait_if_paused(); F = C[v]; k = times(c); t = time.time(); d = halving(lambda b: D([f.im for f in F], k, b), a.batch); t1 = time.time(); m = halving(lambda b: M(F, b), 2 * a.batch) if len(F) > 1 else None; t2 = time.time()
                    bad = [f.png for f, q in zip(F, d) if not np.isfinite(q).all() or np.ptp(q) == 0]
                    if bad: raise SystemExit(f'{c} {bad[0]}: the depth holds no numbers, or one value everywhere. The card may compute this wrongly in half precision: try --dtype fp32 with another --tag.')
                    if not a.time: out(v).parent.mkdir(parents=True, exist_ok=True); shutil.rmtree(out(v), ignore_errors=True)
                    sec['depth'] += t1 - t; sec['motion'] += t2 - t1; count += len(F); texels += sum(f.im.shape[0] * f.im.shape[1] for f in F); waiting.append((pool.submit(finish, None if a.time else out(v), F, d, m, loop, a.threshold, a.keep), dict(clip=c, view=v, frames=len(F), repeats=loop, enlarged=k, depth_s=round((t1 - t) / len(F), 4), motion_s=round((t2 - t1) / len(F), 4), peak_gb=round(torch.cuda.max_memory_reserved() / 1e9, 2) if card else None))); take(3 * a.workers)
                print(f'{turn} {c}: {"repeats" if loop else "does not repeat"}, {k} times enlarged; {count} frames so far, depth {sec["depth"] / count:.3f} s and motion {sec["motion"] / count:.3f} s a frame'.strip(), flush=True)
            take(0)
    if not count: print('nothing left to do'); return
    net, rest = (sec['depth'] + sec['motion']) / count, sec['rest'] / count
    print(f'{count} frames in {time.time() - wall:.0f} s, mean box {texels / count:.0f} texels: {net:.3f} s a frame in the networks, {rest:.3f} s of one processor core for the rest' + (f'; peak {torch.cuda.max_memory_reserved() / 1e9:.1f} GB' if card else ''))
    if a.time: print(f'All creatures without people and worn items are {PACKAGE:,} frames, mean box {PACKAGE_BOX:,} texels. At this speed: {PACKAGE * net / 3600:.1f} hours of networks, {PACKAGE * rest / 3600:.0f} core hours for the rest, so {int(np.ceil(rest / net))} core(s) keep up with the card. Large creatures take longer than small ones, so this is good to perhaps a third. Not in it: on a ROCm card the first picture of each size takes longer, and the whole run has about 150 sizes, each with up to four batch sizes.' + (' With --limit, --clips or --scale it says nothing about the whole.' if a.limit or a.scale else ''))


if __name__ == '__main__': main()
