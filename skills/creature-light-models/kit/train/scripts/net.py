"""The network: a small U-net over the frames of one body, with what all given frames have in common (their paint, how overexposed they are) passed to every one of them.
In:  sRGB 0..1, alpha, which channels are burnt out. Plain PyTorch, no operator that one maker's cards alone have.
Out: rebuilt  linear light, above 1 where the picture was cut (an unburnt channel is never touched)
     even     linear light under the even, Classic-like light
     normal, depth (texels / 32, mean 0 in the body), part (logit of a part edge)"""
import torch, torch.nn as nn, torch.nn.functional as F
CUT = 249.5 / 255


def linear(x): return torch.where(x <= .04045, x / 12.92, ((x.clamp_min(0) + .055) / 1.055) ** 2.4)


class Norm(nn.Module):
    """Over the channels of one texel, so that the empty space around a body has no say"""
    def __init__(self, c): super().__init__(); self.b = nn.Parameter(torch.zeros(1, c, 1, 1))
    def forward(self, x): return x * torch.rsqrt((x * x).mean(1, keepdim=True) + 1e-4) + self.b


class Block(nn.Module):
    def __init__(self, c, body=0):
        super().__init__(); self.n = Norm(c); self.a = nn.Conv2d(c, c, 3, padding=1); self.b = nn.Conv2d(c, c, 3, padding=1); nn.init.zeros_(self.b.weight); nn.init.zeros_(self.b.bias); self.m = nn.Linear(body, 2 * c) if body else None
        if body: nn.init.zeros_(self.m.weight); nn.init.zeros_(self.m.bias)
    def forward(self, x, body=None):
        h = self.n(x)
        if self.m is not None: s, t = self.m(body)[..., None, None].chunk(2, 1); h = h * (1 + s) + t
        return x + self.b(F.silu(self.a(F.silu(h))))


class Net(nn.Module):
    def __init__(self, width=(24, 48, 96, 128, 160), depth=(2, 2, 3, 3, 2), body=96, hint=False):
        super().__init__(); self.cfg = dict(width=width, depth=depth, body=body, hint=hint); W = width; self.first = nn.Conv2d(12 + 6 * hint, W[0], 3, padding=1)
        self.enc = nn.ModuleList(nn.ModuleList(Block(c) for _ in range(d)) for c, d in zip(W, depth)); self.down = nn.ModuleList(nn.Conv2d(a, b, 2, 2) for a, b in zip(W, W[1:])); self.up = nn.ModuleList(nn.Conv2d(b, a, 1) for a, b in zip(W, W[1:])); self.dec = nn.ModuleList(nn.ModuleList(Block(c, body) for _ in range(d)) for c, d in zip(W[:-1], depth))
        self.pool = nn.Sequential(nn.Linear(W[1] + W[2] + W[4], body), nn.SiLU(), nn.Linear(body, body), nn.SiLU()); self.out = nn.Sequential(Norm(W[0]), nn.SiLU(), nn.Conv2d(W[0], 13, 3, padding=1)); nn.init.zeros_(self.out[2].weight); nn.init.zeros_(self.out[2].bias)

    def features(self, pic, alpha, hint=None):
        """pic (B,3,H,W) sRGB, alpha (B,1,H,W) -> the encoder's layers and the sums that make the body's summary"""
        cut = (pic > CUT).float() * (alpha > 0); lin = linear(pic); B, _, H, W = pic.shape; y = torch.arange(H, device=pic.device, dtype=pic.dtype).view(1, 1, H, 1); x = torch.arange(W, device=pic.device, dtype=pic.dtype).view(1, 1, 1, W); m = alpha.sum((2, 3), keepdim=True).clamp_min(1); cy, cx = (alpha * y).sum((2, 3), keepdim=True) / m, (alpha * x).sum((2, 3), keepdim=True) / m
        i = [pic * alpha, (torch.log(lin + .02) / 2 + 1) * alpha, cut, alpha, (y - cy) / 64 * alpha, (x - cx) / 64 * alpha]
        if hint is not None: i += [(torch.log(hint.clamp_min(0) + .02) / 2 + 1) * alpha.repeat(1, 6, 1, 1)]
        h = self.first(torch.cat(i, 1)); S = []
        for k, b in enumerate(self.enc):
            for q in b: h = q(h)
            S.append(h)
            if k < len(self.down): h = self.down[k](h)
        P = []
        for k in (1, 2, 4): a = F.avg_pool2d(alpha, 2 ** k); P.append((S[k] * a).sum((2, 3))); P.append(a.sum((2, 3)))
        return S, P

    def summary(self, P, group, n):
        """One vector per body from the sums of its frames (group: which body each frame belongs to)"""
        q = []
        for s, a in zip(P[::2], P[1::2]): z = s.new_zeros(n, s.shape[1]).index_add_(0, group, s); w = a.new_zeros(n, 1).index_add_(0, group, a); q.append(z / w.clamp_min(1))
        return self.pool(torch.cat(q, 1))

    def finish(self, S, body, pic, alpha, hint=None):
        h = S[-1]
        for k in range(len(self.up) - 1, -1, -1):
            h = self.up[k](F.interpolate(h, scale_factor=2, mode='nearest')) + S[k]
            for q in self.dec[k]: h = q(h, body)
        o = self.out(h); cut = (pic > CUT).to(pic.dtype); lin = linear(pic); start = lin if hint is None else hint[:, :3]; rebuilt = torch.where(cut > 0, torch.maximum(start, lin) * torch.exp(F.softplus(o[:, :3] * 2 - 3)), lin)
        gloss = torch.sigmoid(o[:, 3:4] - 4) * rebuilt.min(1, keepdim=True).values; base = (rebuilt - gloss).clamp_min(0) if hint is None else hint[:, 3:]; even = base * torch.exp(o[:, 4:5] + .25 * torch.tanh(o[:, 5:8]))
        return dict(rebuilt=rebuilt, even=even, normal=F.normalize(o[:, 8:11] + o.new_tensor((0, .3, .8)).view(1, 3, 1, 1), dim=1), depth=o[:, 11:12], part=o[:, 12:13] - 3)

    def forward(self, pic, alpha, group, hint=None):
        S, P = self.features(pic, alpha, hint); return self.finish(S, self.summary(P, group, int(group.max()) + 1)[group], pic, alpha, hint)


def blur(x, w, r):
    """Mean over a box of 2r+1, twice, inside the silhouette"""
    b = lambda q: F.avg_pool2d(F.avg_pool2d(q, 2 * r + 1, 1, r, count_include_pad=True), 2 * r + 1, 1, r, count_include_pad=True); return b(x * w) / b(w).clamp_min(1e-3)


LUMA = (.2126, .7152, .0722)
def root(x): return 116 * (x.clamp_min(0) + 1e-4) ** (1 / 3)          # a lightness per channel, in units of L*


def losses(o, b, weights):
    """b: the batch of mixer.stack as tensors, channels first. Returns {name: value}. One brightness gain per body is matched first: dark paint under much light and pale paint under little look the same, so the level cannot be learnt"""
    a = (b['alpha'] > .98).to(o['even'].dtype); n = a.sum().clamp_min(1); e = b['e'].view(-1, 1, 1, 1); mean = lambda x, w=a: (x * w).sum() / (w.sum().clamp_min(1) * x.shape[1]); lu = a.new_tensor(LUMA).view(1, 3, 1, 1); k = b['group']; G = int(k.max()) + 1; lg = lambda x: torch.log((x * lu).sum(1, keepdim=True).clamp_min(0) + .003); t = ((lg(b['want']) - lg(o['even'] / e)) * a).sum((1, 2, 3)); s = (t.new_zeros(G).index_add_(0, k, t) / t.new_zeros(G).index_add_(0, k, a.sum((1, 2, 3))).clamp_min(1)).clamp(-2, 2); ev, want = root(o['even'] / e * torch.exp(s)[k].view(-1, 1, 1, 1)), root(b['want']); d = ev - want; dl = (d * lu).sum(1, keepdim=True)
    cut = (b['pic'] > CUT).to(a.dtype) * a; rb = root(o['rebuilt'] / e) - root(b['true']); q = dict(level=s.abs().mean(), paint=mean(d.abs()), even=mean(blur(F.avg_pool2d(dl * a, 2) / F.avg_pool2d(a, 2).clamp_min(.25), F.avg_pool2d(a, 2), 2).abs(), F.avg_pool2d(a, 2)), colour=mean((d - dl).abs()), rebuilt=(rb.abs() * cut).sum() / cut.sum().clamp_min(50))
    fx, fy = a[..., 1:] * a[..., :-1], a[..., 1:, :] * a[..., :-1, :]; q['fine'] = mean((dl[..., 1:] - dl[..., :-1]).abs(), fx) + mean((dl[..., 1:, :] - dl[..., :-1, :]).abs(), fy)
    nx = b['next'].flatten(); i = (nx >= 0).nonzero()[:, 0]; fl = dl.flatten(); q['steady'] = (fl[i] - fl[nx[i]]).abs().mean() if len(i) else fl.sum() * 0
    q['normal'] = ((1 - (o['normal'] * b['n']).sum(1, keepdim=True)) * a).sum() / n; z = (b['depth'] - (b['depth'] * a).sum((2, 3), keepdim=True) / a.sum((2, 3), keepdim=True).clamp_min(1)) / 32; p = o['depth'] - (o['depth'] * a).sum((2, 3), keepdim=True) / a.sum((2, 3), keepdim=True).clamp_min(1); q['depth'] = ((p + z).abs() * a).sum() / n           # towards the viewer is positive
    q['part'] = (F.binary_cross_entropy_with_logits(o['part'], b['part'], reduction='none', pos_weight=o['part'].new_tensor(4.)) * a).sum() / n; q['total'] = sum(weights[k] * q[k] for k in weights); return q


WEIGHTS = dict(level=.5, paint=1., even=1., colour=.5, rebuilt=.3, fine=.5, steady=.5, normal=4., depth=2., part=2.)
