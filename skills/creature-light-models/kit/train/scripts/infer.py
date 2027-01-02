"""infer.py RUN OUT CLIP_DIR... [--maps]: evens all frames of each body with a trained network. CLIP_DIR as in data/frames or data/truth/frames (manifest.json, view-N/NNN.png); clips of one body (same name before the last -) share their summary.
Writes OUT/CLIP/view-N/NNN.png, alpha untouched; with --maps also NNN.normal.png and NNN.part.png. One gain per body keeps the result inside 8 bit."""
import argparse, json, os, sys, time
from pathlib import Path
sys.dont_write_bytecode = True; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import numpy as np, torch
from PIL import Image
import net as N


def load(run, device='cpu'):
    q = torch.load(Path(run) / 'net.pt', weights_only=True, map_location=device); m = N.Net(**q['cfg']).to(device, memory_format=torch.channels_last); m.load_state_dict(q['net']); return m.eval()


def body(m, frames, batch=8, want=None, hints=None, amp=True):
    """frames: RGBA uint8 of one body, all of them. First pass: the body's summary; second: [dict(rebuilt, even, normal, depth, part)] of the frames in want, linear light, at each frame's own size"""
    if m.cfg['hint'] and hints is None:
        import classic; hints = [np.concatenate((r, classic.TO[e[..., :3]]), -1).astype(np.float32) for r, e in zip(*classic.hints(frames))]
    dev = next(m.parameters()).device; order = sorted(range(len(frames)), key=lambda i: frames[i].shape[0] * 1000 + frames[i].shape[1]); tot = None; out = [None] * len(frames); want = set(range(len(frames))) if want is None else set(want)
    def put(ix):
        H, W = (16 * -(-max(frames[i].shape[a] for i in ix) // 16) for a in (0, 1)); x = np.zeros((len(ix), H, W, 4), np.float32); at = []; hi = np.zeros((len(ix), H, W, 6), np.float32) if hints is not None else None
        for j, i in enumerate(ix):
            h, w = frames[i].shape[:2]; y, z = (H - h) // 2, (W - w) // 2; x[j, y:y + h, z:z + w] = frames[i] / 255.; at.append((y, z, h, w))
            if hi is not None: hi[j, y:y + h, z:z + w] = hints[i] * (frames[i][..., 3:] > 0)
        t = torch.as_tensor(x).permute(0, 3, 1, 2).to(dev, memory_format=torch.channels_last); al = t[:, 3:]; return t[:, :3] * (al > 0), al, at, None if hi is None else torch.as_tensor(hi).permute(0, 3, 1, 2).to(dev)
    with torch.no_grad(), torch.autocast(dev.type, torch.bfloat16, enabled=amp):
        for k in range(0, len(order), batch):
            p, al, _, hi = put(order[k:k + batch]); _, P = m.features(p, al, hi); P = [q.float().sum(0, keepdim=True) for q in P]; tot = P if tot is None else [a + b for a, b in zip(tot, P)]
        s = m.summary(tot, torch.zeros(1, dtype=torch.long, device=dev), 1); order = [i for i in order if i in want]
        for k in range(0, len(order), batch):
            ix = order[k:k + batch]; p, al, at, hi = put(ix); S, _ = m.features(p, al, hi); o = m.finish(S, s.expand(len(ix), -1), p, al, hi)
            for j, i in enumerate(ix): y, z, h, w = at[j]; out[i] = {q: v[j, :, y:y + h, z:z + w].float().permute(1, 2, 0).cpu().numpy() for q, v in o.items()}
    return out


def encode(x): x = np.clip(x, 0, 1); return np.where(x <= .0031308, x * 12.92, 1.055 * np.maximum(x, 1e-9) ** (1 / 2.4) - .055)


def to8(outs, frames):
    """8 bit frames, one gain for the body: at most 0.3 % of the texels touch the top"""
    top = np.concatenate([o['even'].max(-1)[f[..., 3] > 250] for o, f in zip(outs, frames)]); g = min(1., .95 / max(np.quantile(top, .997), 1e-6)); r = []
    for o, f in zip(outs, frames): q = f.copy(); v = f[..., 3] > 0; q[v, :3] = np.round(encode(o['even'][v] * g) * 255).astype(np.uint8); r.append(q)
    return r


def clips(dirs):
    """{body: [(clip, png, RGBA)]}"""
    B = {}
    for d in map(Path, dirs):
        for v in json.loads((d / 'manifest.json').read_text())['views']:
            for s in v['slots']:
                if s['status'] == 'present': B.setdefault(d.name.rsplit('-', 1)[0], []).append((d.name, s['png'], np.asarray(Image.open(d / s['png']).convert('RGBA'))))
    return B


if __name__ == '__main__':
    ap = argparse.ArgumentParser(); ap.add_argument('run'); ap.add_argument('out'); ap.add_argument('clips', nargs='+'); ap.add_argument('--maps', action='store_true'); ap.add_argument('--device', default='cpu'); ap.add_argument('--threads', type=int, default=6); a = ap.parse_args(); torch.set_num_threads(a.threads); m = load(a.run, a.device); n, t = 0, time.time()
    for b, F in clips(a.clips).items():
        fr = [f for _, _, f in F]; O = body(m, fr)
        for (c, p, _), o, r in zip(F, O, to8(O, fr)):
            q = Path(a.out) / c / p; q.parent.mkdir(parents=True, exist_ok=True); Image.fromarray(r).save(q)
            if a.maps: Image.fromarray(np.round((o['normal'] * .5 + .5) * 255).clip(0, 255).astype(np.uint8)).save(str(q)[:-4] + '.normal.png'); Image.fromarray(np.round(255 / (1 + np.exp(-o['part'][..., 0]))).astype(np.uint8)).save(str(q)[:-4] + '.part.png')
        n += len(fr); print(b, len(fr), 'frames', flush=True)
    print(n, 'frames in', round(time.time() - t, 1), 's')
