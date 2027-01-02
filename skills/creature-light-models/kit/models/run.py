#!/usr/bin/env python3
"""Run one network over clips and keep its maps at sprite size.

    python models/run.py yoso                                     the truth set: 400 frames of 8 rendered bodies, the default
    python models/run.py yoso --real --clips stand walk           the stand and the walk of the 16 real creatures ("ec-*" would take two more actions of each)
    python models/run.py yoso --clips ec-ogre-25 --slots 0 --views 4 5
    python models/run.py yoso --tag yoso-x3 --prep scale=3        another preparation needs another tag
    python models/run.py lotus --tag lotus-mirror --prep flip=true

Maps go to work/maps/TAG/CLIP/view-N/NNN.npz (float16, HxWx3, raw axes of the network). Frames that are there already are skipped, so a stopped run is
started again with the same command; damaged maps are found and made again. work/maps/TAG/log.jsonl holds one line per batch: seconds, size, memory.
--shard I/N takes the I-th of N shares, counted from 0, to split the clips between cards; choose the card with ROCR_VISIBLE_DEVICES on Linux, HIP_VISIBLE_DEVICES on Windows."""
import argparse, fnmatch, json, os, sys, time
from collections import deque
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
KIT = Path(__file__).resolve().parents[1]; sys.path[:0] = [str(KIT), str(KIT / 'models')]
import numpy as np
from kitlib import MAPS, REAL, TRUTH, check_tag, load_clip, map_fault, movement, read_maps, wait_if_paused
import prep

AHEAD = 2                      # batches prepared in advance
SETTINGS = json.loads((KIT / 'models/settings.json').read_text())
PRECISION_HELP = 'The card may compute this wrongly in half precision. Try --vae-dtype fp32, then --dtype fp32, each under a new --tag, and give the option that works in every later command.'


def pairs(items):
    return {k: json.loads(v) if v[:1] in '-0123456789"[tfn' and v not in ('nf4',) else v for k, v in (i.split('=', 1) for i in items)}


def jobs(clips, P, views=None, slots=None):
    """[(clip, facing, frame, canvas, decoded box)]; canvas and box come from the whole clip, also when only some of its frames are wanted"""
    out = []
    for clip in clips:
        c = load_clip(clip); rows = [f for v in c.values() for f in v]; cv = prep.canvas_for(rows, P['scale'], P['min_side']); box = prep.latent_box(rows, P['scale'], cv)
        if P['flip']: n = cv[1] // prep.CELL; box = (box[0], box[1], n - box[3], n - box[2])
        out += [(clip, v, f, cv, box) for v, fs in c.items() if not views or v in views for f in fs if not slots or f.slot in slots]
    return out


def batches(todo, size, video):
    """Frames of the same canvas and box go together, also from different clips. A video model gets one walk at a time."""
    groups = {}
    for j in todo: groups.setdefault((j[0], j[1]) if video else (j[3][:2], j[4]), []).append(j)
    return [g[i:i + (len(g) if video else size)] for g in groups.values() for i in range(0, len(g), len(g) if video else size)]


def pictures(batch, P):
    t = time.time(); x = [prep.place(f, P['scale'], cv, **{k: P[k] for k in ('how', 'bg', 'blur')}) for _, _, f, cv, _ in batch]
    return [p[:, ::-1].copy() for p in x] if P['flip'] else x, time.time() - t


def out_file(root, j):
    return root / j[0] / Path(j[2].png).with_suffix('.npz')


def sound(path, f):
    """Is the stored file there and whole?"""
    if not path.exists(): return False
    try:
        if all(m.shape[:2] == f.im.shape[:2] for m in read_maps(path).values()): return True
    except SystemExit: pass
    print(f'{path} is damaged: it is made again', flush=True); path.unlink(); return False


def pick(names, patterns, shard):
    """The clips asked for. A pattern without a clip, or a share that does not exist, is a mistake and not an empty wish."""
    fits = lambda c, q: movement(c) == q if q in ('stand', 'walk') else fnmatch.fnmatch(c, q)
    if none := [q for q in patterns if not any(fits(c, q) for c in names)]: raise SystemExit(f'no clip fits {" ".join(none)}. There are: {" ".join(c for c in names if c.startswith("ec-"))}')
    try: i, n = map(int, shard.split('/'))
    except ValueError: raise SystemExit('--shard wants two numbers, I/N, for example 0/2')
    if not 0 <= i < n: raise SystemExit(f'--shard {shard}: the shares of {n} are ' + ', '.join(f'{k}/{n}' for k in range(max(n, 0))) if n > 0 else f'--shard {shard}: the second number must be at least 1')
    return [c for c in names if any(fits(c, q) for q in patterns)][i::n]


def keep(root, batch, maps, P):
    for i, (clip, v, f, cv, _) in enumerate(batch):
        d = {}
        for k, m in maps.items():
            y = m[i]
            if P['flip']: y = y[:, ::-1] * ((-1, 1, 1) if k == 'normal' else 1)
            d[k] = prep.take(y, f, P['scale'], cv).astype(np.float16)
        for k, m in d.items():
            if fault := map_fault(k, m, f.im): raise SystemExit(f'{clip} {f.png}: the map "{k}" {fault}. {PRECISION_HELP}')
        o = out_file(root, (clip, v, f)); o.parent.mkdir(parents=True, exist_ok=True); t = o.with_suffix('.tmp')
        with open(t, 'wb') as h: np.savez_compressed(h, **d)
        t.replace(o)


def memory(device):
    """Peak memory of the network in GB: of the card, or of this process on the CPU"""
    if device == 'cpu':
        import psutil
        m = psutil.Process().memory_info(); return getattr(m, 'peak_wset', 0) / 1e9 or __import__('resource').getrusage(0).ru_maxrss * 1024 / 1e9
    import torch
    return torch.cuda.max_memory_reserved() / 1e9


def forward(net, batch, x, args):
    """One batch; when the card runs out of memory, in two halves. The maps come back to the main memory inside net(), so the time is the whole time."""
    import torch
    net.box = batch[0][4]
    try:
        return net(x, **args)
    except torch.OutOfMemoryError:
        if len(x) == 1 or net.video: raise
    torch.cuda.empty_cache(); print(f'  out of memory with {len(x)} pictures, halving', flush=True); h = len(x) // 2
    a, b = forward(net, batch[:h], x[:h], args), forward(net, batch[h:], x[h:], args)
    return {k: np.concatenate((a[k], b[k])) for k in a}


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter); ap.add_argument('model', choices=[k for k in SETTINGS if k != '_'])
    ap.add_argument('--tag'); ap.add_argument('--clips', nargs='+', default=['ec-*'], help='names or patterns in quotation marks, or the words stand and walk'); ap.add_argument('--real', action='store_true', help='look for the clips in the real creatures instead of the truth set')
    ap.add_argument('--views', type=int, nargs='*'); ap.add_argument('--slots', type=int, nargs='*'); ap.add_argument('--limit', type=int, help='stop after so many frames'); ap.add_argument('--batch', type=int, default=4)
    ap.add_argument('--device', default='auto'); ap.add_argument('--dtype', default='bf16', choices=('fp32', 'fp16', 'bf16')); ap.add_argument('--vae-dtype', choices=('fp32', 'fp16', 'bf16'), help='precision of the picture encoder and decoder alone')
    ap.add_argument('--prep', nargs='*', default=[], metavar='NAME=VALUE', help='scale, how, min_side, bg, blur, flip'); ap.add_argument('--arg', nargs='*', default=[], metavar='NAME=VALUE', help='passed to the network, for example steps=1'); ap.add_argument('--load', nargs='*', default=[], metavar='NAME=VALUE', help='passed when the network is loaded, for example attention=plain or quant=offload'); ap.add_argument('--shard', default='0/1')
    a = ap.parse_args(); S = SETTINGS[a.model]; P = {**prep.DEFAULT, **S['prep'], **pairs(a.prep)}; args = {**S.get('args', {}), **pairs(a.arg)}
    if set(P) - set(prep.DEFAULT): ap.error(f'unknown preparation {set(P) - set(prep.DEFAULT)}')
    clips = pick(sorted(p.parent.name for p in (REAL if a.real else TRUTH / 'frames').glob('*/manifest.json')), a.clips, a.shard); wanted = jobs(clips, P, a.views, a.slots)
    if not wanted: raise SystemExit('no frames: --views or --slots fits nothing, or this share of the clips is empty')
    root = MAPS / check_tag(a.tag or a.model); conf = dict(model=a.model, prep=P, args=args, load=pairs(a.load), dtype=a.dtype, vae_dtype=a.vae_dtype); cf = root / 'config.json'; root.mkdir(parents=True, exist_ok=True)
    if cf.exists() and json.loads(cf.read_text()) != conf: raise SystemExit(f'{root.name} was made with other settings: {cf.read_text()}\nUse another --tag.')
    cf.write_text(json.dumps(conf))
    todo = [j for j in wanted if not sound(out_file(root, j), j[2])]
    if not todo: print(f'nothing left to do: all {len(wanted)} maps are there and whole'); return
    todo = todo[:a.limit]
    wait_if_paused()
    import nets, torch
    dev = nets.pick_device(a.device); t = time.time(); net = nets.load(a.model, device=dev, dtype=a.dtype, vae_dtype=a.vae_dtype, **conf['load']); loaded = time.time() - t; plan = batches(todo, a.batch, net.video)
    print(f'{a.model} on {torch.cuda.get_device_name() if dev != "cpu" else "the CPU"}, loaded in {loaded:.0f} s; {len(todo)} frames of {len(clips)} clips in {len(plan)} batches', flush=True); done, t0 = 0, time.time()
    with ThreadPoolExecutor(AHEAD) as pool, open(root / 'log.jsonl', 'a') as log:
        q, rest = deque(), iter(plan)
        while True:
            while len(q) < AHEAD and (b := next(rest, None)): q.append((b, pool.submit(pictures, b, P)))
            if not q: break
            b, fut = q.popleft(); x, tp = fut.result(); wait_if_paused(); t = time.time(); maps = forward(net, b, x, args); tn = time.time() - t; t = time.time(); keep(root, b, maps, P); ts = time.time() - t; done += len(b); H, W = b[0][3][:2]
            r = dict(clip=b[0][0], frames=len(b), height=H, width=W, net_s=round(tn / len(b), 4), prepare_s=round(tp / len(b), 4), store_s=round(ts / len(b), 4), peak_gb=round(memory(dev), 2)); log.write(json.dumps(r) + '\n'); log.flush()
            print(f'{done}/{len(todo)} {b[0][0]} {W}x{H} x{len(b)}: {r["net_s"]} s per frame in the network, {r["prepare_s"]} preparing, {r["store_s"]} storing, peak {r["peak_gb"]} GB', flush=True)
    print(f'{done} frames in {time.time() - t0:.0f} s')


if __name__ == '__main__': main()
