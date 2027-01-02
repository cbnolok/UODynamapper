"""compose.py [NAME...] : mixes the light from basis/, writes truth/frames (as the client's frames) and truth/maps (the truth). See README.md for the encoding."""
import json, os, sys; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import numpy as np
from PIL import Image
import passes as X
T = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SLICES = dict(alpha=0, pE=slice(1, 4), pS=slice(4, 7), pC=slice(7, 10), gl=10, albedo=slice(11, 14), n=slice(14, 17), sE=17, sS=18, sC=19)
KEY, AMBIENT = .76, .24            # measured on the client's frames
CLASSIC_KEY, CLASSIC_AMBIENT = .5, .5  # the client's response runs from 0.54-0.6 at the least lit normals to 0.94 facing the viewer
UNIT = 16384                       # 16 bit grey maps: this value is 1.0
# exposure, strength of the gloss, gain and saturation of the paint (both act on the paint itself, so the truth has them too)
LOOK = dict(yeti=(1.8, .4, 1., 1.), brute=(2.05, .35, .95, .72), villager=(2.3, .4, 1.15, .9), bull=(1.5, .4, .95, .75), pinto=(1.5, .4, .95, .75), fox=(1.7, .4, .95, .6), hydra=(1.75, .28, 1., .8), tyrant=(2.3, .35, 1., 1.))
BODY = {n: 9001 + i for i, n in enumerate(LOOK)}
ACTIONS = dict(walk=22, stand=25)


def load(name):
    """{(action, view, k): (maps, pivot)}"""
    z = np.load(f'{T}/basis/{name}.npz'); out = {}
    for f in z.files:
        if f.endswith('.maps'): a, v, k = f[:-5].split('-'); out[a, int(v), int(k)] = (z[f].astype(np.float32), z[f[:-5] + '.pivot'])
    return out


def mix(M, look, key=KEY, amb=AMBIENT):
    """Linear, unclipped: the Enhanced picture, the Classic one, and their lights"""
    e, s, p, t = look; paint = p * (t * np.eye(3) + (1 - t) * X.LUMA[:, None]).astype(np.float32); g = lambda k: M[..., SLICES[k]] @ paint if k in ('pE', 'pS', 'pC', 'albedo') else M[..., SLICES[k]]
    return dict(enhanced=e * (key * g('pE') + amb * g('pS') + s * g('gl')[..., None]), shade=e * (key * g('sE') + amb * g('sS')), gloss=e * s * g('gl'), albedo=g('albedo'),
                classic=CLASSIC_KEY * g('pC') + CLASSIC_AMBIENT * g('pS'), cshade=CLASSIC_KEY * g('sC') + CLASSIC_AMBIENT * g('sS'), normal=g('n'), alpha=np.round(np.clip(g('alpha'), 0, 1) * 255).astype(np.uint8))


def palette(pics):
    """One palette of 256 colours for all pictures of a clip, as the client's files have. pics: list of RGBA uint8, changed in place."""
    P = np.concatenate([q[q[..., 3] > 0][:, :3] for q in pics]); n = int(np.ceil(np.sqrt(len(P)))); im = np.zeros((n * n, 3), np.uint8); im[:len(P)] = P; im[len(P):] = P[-1]
    q = np.asarray(Image.fromarray(im.reshape(n, n, 3)).quantize(256, method=Image.Quantize.MEDIANCUT, kmeans=2, dither=Image.Dither.NONE).convert('RGB')).reshape(-1, 3)[:len(P)]; i = 0
    for p in pics: m = p[..., 3] > 0; c = m.sum(); p[m, :3] = q[i:i + c]; i += c


def rgba(lin, alpha):
    c = np.round(X.encode(lin) * 255).astype(np.uint8); c[alpha == 0] = 0; return np.dstack((c, alpha))


def grey16(x, alpha):
    return Image.fromarray(np.where(alpha > 0, np.clip(np.round(x * UNIT), 0, 65535), 0).astype(np.uint16))


def main(names):
    for name in names:
        D = load(name)
        for act, num in ACTIONS.items():
            clip = f'ec-{name}-{num}'; F, M = f'{T}/frames/{clip}', f'{T}/maps/{clip}'; ks = sorted(k for k in D if k[0] == act); R = {k: mix(D[k][0], LOOK[name]) for k in ks}; P = {k: rgba(R[k]['enhanced'], R[k]['alpha']) for k in ks}; palette(list(P.values())); views = []
            for v in range(3, 8):
                os.makedirs(f'{F}/view-{v}', exist_ok=True); os.makedirs(f'{M}/view-{v}', exist_ok=True); slots = []; vk = [k for k in ks if k[1] == v]
                for i, k in enumerate(vk):
                    r, a = R[k], R[k]['alpha']; f = f'view-{v}/{i:03d}'; Image.fromarray(P[k]).save(f'{F}/{f}.png', optimize=True); m = f'{M}/{f}'
                    Image.fromarray(rgba(r['albedo'], a)).save(m + '.albedo.png'); Image.fromarray(rgba(r['classic'], a)).save(m + '.classic.png'); grey16(r['shade'], a).save(m + '.shade.png'); grey16(r['gloss'], a).save(m + '.gloss.png'); grey16(r['cshade'], a).save(m + '.cshade.png')
                    n = np.where(a[..., None] > 0, r['normal'], (0, 0, 1)); Image.fromarray(np.round((n * .5 + .5) * 255).clip(0, 255).astype(np.uint8)).save(m + '.normal.png')
                    slots.append(dict(slot=i, status='present', playback_index=i, png=f + '.png', size=[a.shape[1], a.shape[0]], anchor_px=[int(q) for q in D[k][1]], source_frame_index=i, source_frame_number=i + 1))
                views.append(dict(direction=v, azimuth_step=v - 3, mirrored=False, stored_direction=v, source_body=BODY[name], record_action=num, resolved_action=num, source_frame_start=0, frame_count=len(slots), source_file_index=None, source_index=None, source_flags=0, fps=9.0, frame_seconds=0.11111111, offset_px=[0, 0], slots=slots))
            json.dump(dict(schema_version=1, family='ec', package='rendered truth set', package_hash64='0' * 16, page_format='png', body=BODY[name], action=num, flying_enabled=False, views=views), open(F + '/manifest.json', 'w'), indent=1); print(clip, len(ks))


if __name__ == '__main__': main(sys.argv[1:] or list(LOOK))
