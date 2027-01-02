"""train.py OUT --train FILE --val FILE [--device cpu|cuda] [--steps 3000] [--groups 3] [--minutes 60] ...
Trains net.Net on samples from mixer.Bodies. A Radeon card under ROCm is 'cuda' to PyTorch. Writes OUT/net.pt (averaged weights), OUT/last.pt (to go on with --resume) and OUT/log.tsv.
The printed held-out figures are in L* on bodies that are not trained on, one gain per body matched: all = whole error, slow = its blurred part, fine = the rest; 'source' is the same for doing nothing."""
import argparse, copy, json, math, os, sys, time
ap = argparse.ArgumentParser(); ap.add_argument('out'); ap.add_argument('--train', required=True); ap.add_argument('--val', required=True); ap.add_argument('--device', default='cpu'); ap.add_argument('--steps', type=int, default=3000); ap.add_argument('--groups', type=int, default=3, help='bodies in a batch, four frames each'); ap.add_argument('--minutes', type=float, default=1e9)
ap.add_argument('--lr', type=float, default=2e-3); ap.add_argument('--width', default='24,48,96,128,160'); ap.add_argument('--depth', default='2,2,3,3,2'); ap.add_argument('--threads', type=int, default=6); ap.add_argument('--workers', type=int, default=2); ap.add_argument('--every', type=int, default=250); ap.add_argument('--seed', type=int, default=1); ap.add_argument('--no-amp', action='store_true', help='32 bit floats; the 16 bit ones were at least twice as fast on a processor with avx512_bf16'); ap.add_argument('--resume', action='store_true'); ap.add_argument('--share', type=float, default=.45); ap.add_argument('--limit', type=int, default=0, help='use only the first N training bodies'); ap.add_argument('--split', action='store_true', help='one body after the other instead of one padded batch: a third less work on a processor, slower on a card'); ap.add_argument('--hint', action='store_true', help='give the network the procedural result (classic.py) too: it then learns only what is to be corrected')
a = ap.parse_args(); os.environ.setdefault('OMP_NUM_THREADS', str(a.threads)); sys.dont_write_bytecode = True; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import numpy as np, torch
import mixer as mx, net as N
import where; sys.path.insert(1, where.KIT); from kitlib import wait_if_paused
TRUTH = {'yeti', 'villager', 'bull', 'fox', 'hydra', 'tyrant', 'brute', 'pinto'}


def names(f): q = [l.strip() for l in open(f) if l.strip()]; assert not [n for n in q if n.split('-')[0] in TRUTH], 'a body of the truth set'; return q


class Stream(torch.utils.data.IterableDataset):
    def __init__(self, bodies): self.b = bodies
    def __iter__(self):
        torch.set_num_threads(1); w = torch.utils.data.get_worker_info(); rng = np.random.default_rng([a.seed, w.id if w else 0, int(time.time()) if a.resume else 0])
        while True: g = [self.b.sample(rng) for _ in range(a.groups)]; yield [mx.stack([q]) for q in g] if a.split else [mx.stack(g)]


def tensors(b, dev):
    o = {}
    for k, v in b.items():
        t = torch.as_tensor(v)
        if k in ('pic', 'true', 'want', 'n', 'hint'): t = t.permute(0, 3, 1, 2)
        if k in ('alpha', 'depth', 'part'): t = t[:, None]
        o[k] = t.to(dev, memory_format=torch.channels_last if t.dim() == 4 else torch.preserve_format, non_blocking=True)
    return o


def score(even, b):
    """rms in L* of all, slow, fine and of the colour, one gain per body"""
    al = (b['alpha'] > .98).float(); out = []
    for g in b['group'].unique():
        i = b['group'] == g; w = al[i]; lu = even.new_tensor(N.LUMA).view(1, 3, 1, 1); L = lambda x: 116 * (x.clamp_min(0) + 1e-5) ** (1 / 3); x, t = even[i], b['want'][i]; s = 1.
        for _ in range(8): d = ((L((x * lu).sum(1, True) * s) - L((t * lu).sum(1, True))) * w).sum() / w.sum(); s = s * torch.exp(-d / 25)
        d = (L((x * lu).sum(1, True) * s) - L((t * lu).sum(1, True))) * w; sl = N.blur(d, w, 5) * w; r = lambda q: ((q * q).sum() / w.sum()).sqrt(); c = (L(x * s) - L(t)) * w; c = c - (c * lu).sum(1, True); out.append([r(d), r(sl), r(d - N.blur(d, w, 1) * w), r(c) / 3 ** .5])
    return torch.tensor(out).mean(0)


if __name__ == '__main__':
    os.nice(max(0, 19 - os.nice(0))) if a.device == 'cpu' else None; torch.manual_seed(a.seed); torch.set_num_threads(a.threads); os.makedirs(a.out, exist_ok=True); T, V = names(a.train), names(a.val); T = T[:a.limit] if a.limit else T; assert not set(T) & set(V); net = N.Net(tuple(map(int, a.width.split(','))), tuple(map(int, a.depth.split(','))), hint=a.hint).to(a.device, memory_format=torch.channels_last); ema = copy.deepcopy(net); opt = torch.optim.AdamW(net.parameters(), lr=a.lr, weight_decay=1e-2, betas=(.9, .98)); step, spent = 0, 0.
    if a.resume: q = torch.load(a.out + '/last.pt', weights_only=True, map_location=a.device); net.load_state_dict(q['net']); ema.load_state_dict(q['ema']); opt.load_state_dict(q['opt']); step, spent = q['step'], q['spent']
    bodies = mx.Bodies(T, a.share, hint=a.hint); vb = mx.Bodies(V, .3, hint=a.hint); rng = np.random.default_rng(99); val = [tensors(mx.stack([vb.sample(rng, n) for n in V[i:i + 3]]), a.device) for _ in range(2) for i in range(0, len(V), 3)]; src = torch.stack([score(N.linear(b['pic']), b) for b in val]).mean(0)
    print(len(T), 'bodies to learn from,', len(V), 'held out;', sum(p.numel() for p in net.parameters()) // 1000, 'thousand weights; source all slow fine colour', [round(float(x), 2) for x in src], *(['the procedural way', [round(float(x), 2) for x in torch.stack([score(b['hint'][:, 3:], b) for b in val]).mean(0)]] if a.hint else []), flush=True); log = open(a.out + '/log.tsv', 'a'); print('step\tminutes\t' + '\t'.join(['total', *N.WEIGHTS]) + '\tval_all\tval_slow\tval_fine\tval_colour\tval_loss', file=log, flush=True)
    dl = iter(torch.utils.data.DataLoader(Stream(bodies), batch_size=None, num_workers=a.workers, prefetch_factor=4 if a.workers else None)); acc, t0, n = {}, time.time(), 0; t_net = 0.
    def run(m, b):
        with torch.autocast(a.device, torch.bfloat16, enabled=not a.no_amp): o = m(b['pic'], b['alpha'], b['group'], b.get('hint'))
        return {k: v.float() for k, v in o.items()}
    def check():
        ema.eval(); S, Q = [], []
        with torch.no_grad():
            for b in val: o = run(ema, b); S.append(score(o['even'], b)); Q.append(float(N.losses(o, b, N.WEIGHTS)['total']))
        return torch.stack(S).mean(0), float(np.mean(Q))
    def save(): torch.save(dict(cfg=net.cfg, net=ema.state_dict(), step=step), a.out + '/net.pt'); torch.save(dict(net=net.state_dict(), ema=ema.state_dict(), opt=opt.state_dict(), step=step, spent=spent + (time.time() - t0) / 60), a.out + '/last.pt')
    while step < a.steps and spent + (time.time() - t0) / 60 < a.minutes:
        p0 = time.time(); wait_if_paused(); t0 += time.time() - p0       # a pause does not count
        B = [tensors(q, a.device) for q in next(dl)]; f = max(step / a.steps, (spent + (time.time() - t0) / 60) / a.minutes); opt.param_groups[0]['lr'] = a.lr * min(1, (step + 1) / 100) * (.02 + .98 * .5 * (1 + math.cos(math.pi * min(f, 1)))); t1 = time.time()
        opt.zero_grad(set_to_none=True)
        for b in B:
            q = N.losses(run(net, b), b, N.WEIGHTS); (q['total'] / len(B)).backward()
            for k, v in q.items(): acc[k] = acc.get(k, 0) + float(v.detach()) / len(B)
        torch.nn.utils.clip_grad_norm_(net.parameters(), 5.); opt.step(); step += 1; d = min(.998, step / (step + 20))
        with torch.no_grad():
            for p, r in zip(ema.parameters(), net.parameters()): p.lerp_(r, 1 - d)
        t_net += time.time() - t1; n += 1
        if step % a.every == 0 or step == a.steps:
            s, l = check(); print(f'{step}\t{spent + (time.time() - t0) / 60:.1f}\t' + '\t'.join(f'{acc[k] / n:.3f}' for k in ['total', *N.WEIGHTS]) + '\t' + '\t'.join(f'{float(x):.2f}' for x in s) + f'\t{l:.3f}', file=log, flush=True); print('step', step, 'min', round(spent + (time.time() - t0) / 60, 1), 'loss', round(acc['total'] / n, 2), 'held out all slow fine colour', [round(float(x), 2) for x in s], 'loss', round(l, 2), 'net', round(t_net / n, 2), 's a step', flush=True); acc, n, t_net = {}, 0, 0.; save()
    save(); print('END', step, flush=True); os._exit(0)
