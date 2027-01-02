"""bench.py [device]: seconds a training step and multiply-adds for several sizes of the network: 8 frames of 112 x 112 on a processor, 32 of 176 x 176 on a card (the batch of --groups 8). The loader is not part of it."""
import os, sys, time
sys.dont_write_bytecode = True; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import torch, net as N
dev = sys.argv[1] if len(sys.argv) > 1 else 'cpu'; torch.set_num_threads(6); B, H = (8, 112) if dev == 'cpu' else (32, 176)
def macs(net, x, al, g):
    t = [0]; hs = [m.register_forward_hook(lambda m, i, o: t.__setitem__(0, t[0] + o.numel() // o.shape[0] * m.weight[0].numel())) for m in net.modules() if isinstance(m, torch.nn.Conv2d)]
    with torch.no_grad(): net(x, al, g)
    [h.remove() for h in hs]; return t[0]
x = torch.rand(B, 3, H, H, device=dev); al = torch.ones(B, 1, H, H, device=dev); g = torch.arange(B // 4, device=dev).repeat_interleave(4); b = dict(group=g, pic=x, alpha=al, e=torch.ones(B, device=dev), true=x, want=x, n=torch.nn.functional.normalize(x, dim=1), depth=al, part=al * 0, next=torch.full((B, H, H), -1, device=dev))
for w, d, amp, cl in (((16, 32, 48, 64, 96), (1, 1, 2, 2, 2), False, False), ((16, 32, 48, 64, 96), (1, 1, 2, 2, 2), True, False), ((16, 32, 48, 64, 96), (1, 1, 2, 2, 2), True, True), ((24, 48, 96, 128, 160), (2, 2, 3, 3, 2), True, True), ((48, 96, 160, 224, 288), (2, 2, 3, 4, 3), True, True))[:5 if dev != 'cpu' else 4]:
    net = N.Net(w, d).to(dev); net = net.to(memory_format=torch.channels_last) if cl else net; opt = torch.optim.AdamW(net.parameters()); ts = []
    for i in range(6 if dev == 'cpu' else 60):
        t = time.time()
        with torch.autocast(dev, torch.bfloat16, enabled=amp): o = net(x, al, g)
        l = N.losses({k: v.float() for k, v in o.items()}, b, N.WEIGHTS)['total']; opt.zero_grad(); l.backward(); opt.step(); float(l.detach()); ts.append(time.time() - t)
    print(w, d, 'bf16', amp, 'channels last', cl, sum(p.numel() for p in net.parameters()) // 1000, 'k weights', round(macs(net, x[:1], al[:1], g[:1]) / 1e9, 2), 'G multiply-adds a frame,', round(sorted(ts)[len(ts) // 2], 3), 's a step of', B, 'frames;', round(sorted(ts)[len(ts) // 2] * 60000 / 3600, 1), 'hours for 60,000', flush=True)
