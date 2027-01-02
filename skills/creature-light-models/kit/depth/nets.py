"""The two networks of the depth run.
Depth: Depth Anything 3 Mono Large (Apache-2.0), depth of one picture. Motion: RIFE v4.25 (MIT), where each texel goes in the next and in the previous frame.
Both take the frames of one clip in one facing, as kitlib.load_clip gives them, and give maps at sprite size."""
import json, sys
from pathlib import Path
HERE = Path(__file__).resolve().parent; sys.path[:0] = [str(HERE.parent), str(HERE / 'code')]
import numpy as np
import torch, torch.nn as nn, torch.nn.functional as F
from PIL import Image
from safetensors.torch import load_file
from scipy import ndimage
from kitlib import WEIGHTS

# ---------- depth
MEAN, STD = np.array([.485, .456, .406], np.float32), np.array([.229, .224, .225], np.float32)
PATCH, SIDE_MIN, BORDER = 14, 518, 4              # the network's patch; the smallest side of its picture; texels of the nearest paint added around the sprite
SIDE_STEP = 112                                   # sides grow in steps of eight patches: a ROCm card compiles its kernels anew for every size. All creatures together need 76 sizes so, with steps of one patch 2,210
GROUND = 1.                                       # white behind the sprite did best


def enlarge(q, k, how=Image.LANCZOS): return np.asarray(Image.fromarray(q.astype(np.float32), 'F').resize((q.shape[1] * k, q.shape[0] * k), how))


def picture(im, k):
    """(the network's picture, the sprite's alpha in it, where the sprite starts): k times enlarged, paint carried over the silhouette, white ground"""
    x = im.astype(np.float32) / 255; a = x[..., 3]; c = x[..., :3]
    if (a >= .5).any(): i = ndimage.distance_transform_edt(a < .5, return_distances=False, return_indices=True); c = c[i[0], i[1]]
    c = np.pad(c, ((BORDER,) * 2, (BORDER,) * 2, (0, 0)), 'edge'); a = np.pad(a, BORDER); A = np.clip(enlarge(a, k, Image.BICUBIC), 0, 1); q = np.clip(np.stack([enlarge(c[..., j], k) for j in range(3)], -1), 0, 1) * A[..., None] + GROUND * (1 - A[..., None]); h, w = A.shape
    H, W = (SIDE_MIN + SIDE_STEP * max(0, -(-(z + 2 * PATCH - SIDE_MIN) // SIDE_STEP)) for z in (h, w)); p = np.full((H, W, 3), GROUND, np.float32); y, x = (H - h) // 2, (W - w) // 2; p[y:y + h, x:x + w] = q
    return ((p - MEAN) / STD).transpose(2, 0, 1).astype(np.float32), A, (y, x)


def at_sprite_size(d, A, at, k):
    """Mean of the k x k values of each texel, weighted with the alpha"""
    (y, x), (h, w) = at, A.shape; g = A + 1e-3; box = lambda z: z.reshape(h // k, k, w // k, k).mean((1, 3)); return (box(d[y:y + h, x:x + w] * g) / box(g))[BORDER:-BORDER, BORDER:-BORDER].astype(np.float32)


class Depth:
    def __init__(s, device='cpu', dtype='fp32'):
        from depth_anything_3.model.dinov2.dinov2 import DinoV2; from depth_anything_3.model.dpt import DPT
        d = WEIGHTS / 'da3mono'
        if not (d / 'model.safetensors').exists(): raise SystemExit(f'no weights in {d}: python models/fetch.py da3mono')
        c = json.loads((d / 'config.json').read_text())['config']; arg = lambda q: {k: v for k, v in q.items() if k != '__object__'}; net = nn.Module(); net.backbone = DinoV2(**arg(c['net'])); net.head = DPT(**arg(c['head']))
        r = net.load_state_dict({k.removeprefix('model.'): v for k, v in load_file(str(d / 'model.safetensors')).items()}, strict=False, assign=True)
        if r.missing_keys: raise SystemExit(f'the weights do not fit: {r.missing_keys[:4]}')
        s.net, s.device, s.half = net.eval().float().to(device), device, dict(fp32=None, bf16=torch.bfloat16, fp16=torch.float16)[dtype]

    @torch.inference_mode()
    def forward(s, x):
        x = torch.from_numpy(np.stack(x)).to(s.device)[:, None]                                    # every picture is a scene of its own
        with torch.autocast(torch.device(s.device).type, s.half, enabled=s.half is not None): f, _ = s.net.backbone(x)
        f = [tuple(t.float() for t in q) for q in f]; return -s.net.head(f, *x.shape[-2:], patch_start_idx=0)['depth'].reshape(len(x), *x.shape[-2:]).float().cpu().numpy()      # turned round: larger is nearer

    def __call__(s, ims, k, batch=1):
        P = [picture(im, k) for im in ims]; out = [None] * len(P); groups = {}
        for i, p in enumerate(P): groups.setdefault(p[0].shape, []).append(i)
        for g in groups.values():
            for j in range(0, len(g), batch):
                for i, d in zip(g[j:j + batch], s.forward([P[i][0] for i in g[j:j + batch]])): out[i] = at_sprite_size(d, P[i][1], P[i][2], k)
        return out


# ---------- motion. The network is written here after IFNet_HDv3 v4.25 of Practical-RIFE; the shapes of all weights must fit
SIDE, GREY, EDGE = 192, .5, 6                     # its sides are multiples of 64, and here of 192 to have fewer sizes; ground colour; empty texels around the loop
TIME, PULLS, SCALES = .5, 8, (16, 8, 4, 2, 1)     # it was never trained at time 0, so the motion is read half-way and brought back by fixed-point steps
ENLARGE = 3


def conv(a, b): return nn.Sequential(nn.Conv2d(a, b, 3, 2, 1), nn.LeakyReLU(.2))
class Head(nn.Module):
    def __init__(s): super().__init__(); s.cnn0, s.cnn1, s.cnn2, s.cnn3 = nn.Conv2d(3, 16, 3, 2, 1), nn.Conv2d(16, 16, 3, 1, 1), nn.Conv2d(16, 16, 3, 1, 1), nn.ConvTranspose2d(16, 4, 4, 2, 1)
    def forward(s, x): r = lambda q: F.leaky_relu(q, .2); return s.cnn3(r(s.cnn2(r(s.cnn1(r(s.cnn0(x)))))))
class Res(nn.Module):
    def __init__(s, c): super().__init__(); s.conv = nn.Conv2d(c, c, 3, 1, 1); s.beta = nn.Parameter(torch.ones(1, c, 1, 1))
    def forward(s, x): return F.leaky_relu(s.conv(x) * s.beta + x, .2)
class Block(nn.Module):
    def __init__(s, i, c): super().__init__(); s.conv0 = nn.Sequential(conv(i, c // 2), conv(c // 2, c)); s.convblock = nn.Sequential(*[Res(c) for _ in range(8)]); s.lastconv = nn.Sequential(nn.ConvTranspose2d(c, 52, 4, 2, 1), nn.PixelShuffle(2))
    def forward(s, x, flow, k):
        r = lambda q, f: F.interpolate(q, scale_factor=f, mode='bilinear', align_corners=False) if f != 1 else q
        x = r(x, 1 / k); x = x if flow is None else torch.cat((x, r(flow, 1 / k) / k), 1); t = r(s.lastconv(s.convblock(s.conv0(x))), k); return t[:, :4] * k, t[:, 4:5], t[:, 5:]


def warp(x, f):
    h, w = f.shape[-2:]; line = lambda n: torch.linspace(-1, 1, n, device=f.device); g = torch.stack(torch.meshgrid(line(h), line(w), indexing='ij')[::-1], -1)[None]
    return F.grid_sample(x, g + f.permute(0, 2, 3, 1) / f.new_tensor([(w - 1) / 2, (h - 1) / 2]), mode='bilinear', padding_mode='border', align_corners=True)


class Rife(nn.Module):
    def __init__(s):
        super().__init__(); s.encode = Head()
        for i, c in enumerate((192, 128, 96, 64, 32)): setattr(s, f'block{i}', Block(28 if i else 15, c))
    def forward(s, a, b, t):
        fa, fb = s.encode(a), s.encode(b); tt = torch.full_like(a[:, :1], t); flow = None
        for i, k in enumerate(SCALES):
            if flow is None: flow, mask, feat = s.block0(torch.cat((a, b, fa, fb, tt), 1), None, k)
            else: d, mask, feat = getattr(s, f'block{i}')(torch.cat((warp(a, flow[:, :2]), warp(b, flow[:, 2:]), warp(fa, flow[:, :2]), warp(fb, flow[:, 2:]), tt, mask, feat), 1), flow, k); flow = flow + d
        return flow


class Motion:
    def __init__(s, device='cpu'):
        s.net = Rife(); s.net.load_state_dict({k: v.float() for k, v in load_file(str(HERE / 'rife_v4_25_f16.safetensors')).items()}, strict=True); s.net.eval().to(device); s.device = device

    @torch.inference_mode()
    def __call__(s, frames, batch=1):
        """[(to the next, to the previous)], each H W 2: x right, y down, in texels relative to the pivot. The last frame is followed by the first; shade.py leaves that step out for clips that do not repeat"""
        k, n = ENLARGE, len(frames); l, u = (max(f.pivot[i] for f in frames) + EDGE for i in (0, 1)); W = l + max(f.im.shape[1] - f.pivot[0] for f in frames) + EDGE; H = u + max(f.im.shape[0] - f.pivot[1] for f in frames) + EDGE; T, at = [], []
        for f in frames:
            c = np.full((H, W, 3), GREY, np.float32); y, x = u - f.pivot[1], l - f.pivot[0]; q = f.im.astype(np.float32) / 255; c[y:y + q.shape[0], x:x + q.shape[1]] = q[..., :3] * q[..., 3:] + GREY * (1 - q[..., 3:]); at.append((y, x))
            t = F.interpolate(torch.from_numpy(c.transpose(2, 0, 1)[None].copy()).to(s.device), scale_factor=k, mode='bicubic', align_corners=False).clamp(0, 1); T.append(F.pad(t, (0, -t.shape[-1] % SIDE, 0, -t.shape[-2] % SIDE)))
        jobs = [(i, (i + d) % n) for i in range(n) for d in (1, -1)]; M = []
        for j in range(0, len(jobs), batch):
            g = jobs[j:j + batch]; f = s.net(torch.cat([T[i] for i, _ in g]), torch.cat([T[i] for _, i in g]), TIME); p = torch.zeros_like(f[:, :2])
            for _ in range(PULLS): p = -warp(f[:, :2], p)
            f = warp(f[:, 2:] - f[:, :2], p); M += [*(F.avg_pool2d(f[:, :, :H * k, :W * k], k) / k).permute(0, 2, 3, 1).cpu().numpy()]
        cut = lambda m, i: m[at[i][0]:at[i][0] + frames[i].im.shape[0], at[i][1]:at[i][1] + frames[i].im.shape[1]].astype(np.float16)
        return [(cut(M[2 * i], i), cut(M[2 * i + 1], i)) for i in range(n)]
