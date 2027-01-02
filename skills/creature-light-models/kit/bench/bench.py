#!/usr/bin/env python3
"""Time networks on a fixed sample and work out the hours for all creatures.

    python bench/bench.py yoso supermat [--batches 1 4 8 16] [--dtype bf16] [--what creatures] [--quick]

What is to be done, counted: the creatures without people and worn items are 270,682 distinct frames, 3,984 megapixels of boxes, so 14,720 texels (121x121) in the mean box.
--what all takes the whole package: 1,702,490 frames, 5,281 megapixels, mean box 3,102 texels. The boxes of the kit's creatures are scaled until their mean box has that area.
That gives a spread of sizes; it is an estimate of the real spread, not a count of it.
For each model: the canvas of every sample frame under the model's settings; the smallest, the middle and the largest of these canvases are timed at each batch size;
seconds per frame = a + b * pixels is fitted to them; the mean over all sample canvases times the number of frames gives the hours.
The first call of each shape is timed apart: on a ROCm card it compiles kernels. The time to prepare pictures and to store maps on the CPU is measured too:
when it is larger than the network's time, the card waits for the CPU.
The hours are those of one card. With --cards N they are divided by N: a calculation, right only if the CPU keeps up. Writes work/bench/results.jsonl."""
import argparse, json, os, platform, sys, tempfile, time
from pathlib import Path
KIT = Path(__file__).resolve().parents[1]; sys.path[:0] = [str(KIT), str(KIT / 'models')]
import numpy as np
from PIL import Image
from kitlib import REAL, WORK, Frame, load_clip, wait_if_paused
import prep
from run import SETTINGS, forward, keep, memory, pairs, pictures

WHAT = dict(creatures=(270_682, 3984), all=(1_702_490, 5281))       # distinct frames and megapixels of boxes
QUANTILES = (0, 0.5, 1)                        # the smallest, the middle and the largest canvas of the sample
REPEATS = 5                                    # timed calls of each case; the median counts
WALK = 8                                       # frames a video model gets at once
SAMPLE = ('ec-*-25', 'ec-*-22')


def sample(frames, megapixels):
    """One frame per facing of each real clip, scaled so that the mean box has the right area"""
    fs = [v[0] for q in SAMPLE for d in sorted(REAL.glob(q)) for v in load_clip(d.name).values()]; k = (megapixels * 1e6 / frames / np.mean([f.im.shape[0] * f.im.shape[1] for f in fs])) ** .5
    size = lambda f: tuple(max(8, round(n * k)) for n in f.im.shape[1::-1])
    return [Frame(f.slot, np.asarray(Image.fromarray(f.im).resize(size(f), Image.LANCZOS)), (size(f)[0] // 2, size(f)[1]), f.png) for f in fs]


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter); ap.add_argument('models', nargs='+', choices=[k for k in SETTINGS if k != '_']); ap.add_argument('--batches', type=int, nargs='+', default=[1, 4, 8, 16])
    ap.add_argument('--device', default='auto'); ap.add_argument('--dtype', default='bf16', choices=('fp32', 'fp16', 'bf16')); ap.add_argument('--vae-dtype', choices=('fp32', 'fp16', 'bf16')); ap.add_argument('--prep', nargs='*', default=[]); ap.add_argument('--arg', nargs='*', default=[]); ap.add_argument('--load', nargs='*', default=[]); ap.add_argument('--what', default='creatures', choices=list(WHAT)); ap.add_argument('--cards', type=int, default=1, help='cards that share the work')
    ap.add_argument('--quick', action='store_true', help='one timed call and the middle canvas only: a test of the script, not a measurement'); a = ap.parse_args()
    frames, megapixels = WHAT[a.what]; fs = sample(frames, megapixels); out = WORK / 'bench/results.jsonl'; out.parent.mkdir(parents=True, exist_ok=True)
    import gc, torch
    import nets
    dev = nets.pick_device(a.device); print(f'{len(fs)} sample frames, mean box {np.mean([f.im.shape[0] * f.im.shape[1] for f in fs]):.0f} texels; {torch.cuda.get_device_name() if dev != "cpu" else "CPU"}, torch {torch.__version__}, {a.dtype}')
    for model in a.models:
        S = SETTINGS[model]; P = {**prep.DEFAULT, **S['prep'], **pairs(a.prep)}; args = {**S.get('args', {}), **pairs(a.arg)}; js = []
        for f in fs: cv = prep.canvas_for([f], P['scale'], P['min_side']); js.append(('bench', 0, f, cv, prep.latent_box([f], P['scale'], cv)))
        js.sort(key=lambda j: (j[3][0] * j[3][1], (j[4][1] - j[4][0]) * (j[4][3] - j[4][2]))); px = np.array([j[3][0] * j[3][1] for j in js]); shapes = len({(j[3][:2], j[4]) for j in js}); picks = [js[int(q * (len(js) - 1))] for q in ((.5,) if a.quick else QUANTILES)]
        picks = list({(j[3][:2], j[4]): j for j in picks}.values()); wait_if_paused(); t = time.time(); net = nets.load(model, device=dev, dtype=a.dtype, vae_dtype=a.vae_dtype, **pairs(a.load)); print(f'\n{model}: loaded in {time.time() - t:.0f} s; canvases of the sample {sorted({f"{j[3][1]}x{j[3][0]}" for j in js}, key=lambda s: np.prod([int(q) for q in s.split("x")]))}, {shapes} shapes', flush=True)
        best = None
        with tempfile.TemporaryDirectory(dir=out.parent) as tmp:
            for n in ([WALK] if net.video else a.batches):
                rows = []; full = False
                for j in picks:
                    wait_if_paused(); batch = [j] * n; x, tp = pictures(batch, P); T = []
                    if dev != 'cpu': torch.cuda.reset_peak_memory_stats()
                    try:
                        net.box = j[4]
                        for i in range(1 + (1 if a.quick else REPEATS)): t = time.time(); m = net(x, **args); T.append(time.time() - t)
                    except torch.OutOfMemoryError:
                        full = True; torch.cuda.empty_cache(); break
                    t = time.time(); keep(Path(tmp), batch[:1], m, P); ts = time.time() - t; rows.append((j[3][0] * j[3][1], float(np.median(T[1:])) / n, T[0], tp / n, ts)); print(f'  batch {n:2d}, {j[3][1]}x{j[3][0]}: {rows[-1][1]:.4f} s per frame, first call {T[0]:.1f} s, peak {memory(dev):.1f} GB', flush=True)
                if full: print(f'  batch {n}: out of memory'); break
                r = np.array(rows); b, c = np.polyfit(r[:, 0], r[:, 1], 1) if len(set(r[:, 0])) > 1 else (0., r[:, 1].mean()); per = float(np.maximum(c + b * px, r[:, 1].min() * .5).mean()) if b else float(r[:, 1].mean()); cpu = float((r[:, 3] + r[:, 4]).mean()); h = frames * per / 3600 / a.cards
                rec = dict(model=model, what=a.what, frames=frames, batch=n, dtype=a.dtype, vae_dtype=a.vae_dtype, prep=P, args=args, device=str(torch.cuda.get_device_name() if dev != 'cpu' else platform.processor() or 'CPU'), torch=torch.__version__, quick=a.quick, seconds_per_frame=per, cpu_seconds_per_frame=cpu, peak_gb=memory(dev), first_call_s=float(r[:, 2].max()), shapes=shapes, cards=a.cards, hours=h, cases=r.tolist())
                with open(out, 'a') as f: f.write(json.dumps(rec) + '\n')
                print(f'  batch {n:2d}: {per:.4f} s per frame, {frames:,} frames in {h:.1f} h on {a.cards} card(s); CPU work {cpu * 1000:.0f} ms per frame, so {np.ceil(cpu / per):.0f} CPU processes per card keep up', flush=True); best = rec if best is None or per < best['seconds_per_frame'] else best
        if best: print(f'{model}: best batch {best["batch"]}, {best["hours"]:.1f} h on {a.cards} card(s)' + ('  (--quick: not a measurement)' if a.quick else ''))
        del net; gc.collect()
        if dev != 'cpu': torch.cuda.empty_cache()


if __name__ == '__main__': main()
