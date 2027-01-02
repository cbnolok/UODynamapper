#!/usr/bin/env python3
"""Even out the baked light of exported creature clips with synthetic normals, and relight them the Classic way.

    python -B apply.py CLIP_FOLDER... --out OUTPUT_ROOT [--normals] [--res 2|1|4] [--set name=value ...] [--jobs 4]

CLIP_FOLDER is laid out as frames/<clip> (manifest.json, view-N/NNN.png); the result has the same layout and names, the manifest copied.
--normals also writes the normal maps as view-N/NNN.normal.png (rgb = (n + 1) / 2, camera axes: x right, y up, z to the viewer).
--res is the size the normals are stored at, 1 / res of the frame (2 unless told otherwise): reduced, taken through BC5 and read back
bilinearly, as a packer and a sampler would. 1 keeps them whole and exact.
--shader takes the baked light out with nothing but the normal map (no paint table, no repair of burnt texels).
--set changes any parameter of nm.P, for the comparisons. The study's other shapes (geom=hull, mix, smix) need files that are not in this kit."""
import argparse, json, shutil
from concurrent.futures import ProcessPoolExecutor
from dataclasses import fields
from PIL import Image
from nm import *


KIN_STEP = 4       # every so many frames of a body fill its paint table
SHAPES = ('flat', 'infl', 'split')


def parse(sets):
    kinds = {f.name: f.type for f in fields(P)}; kw = {}
    for s in sets:
        k, v = s.split('=')
        kw[k] = tuple(map(float, v.split(','))) if kinds[k] is tuple else {bool: lambda x: x in ('1', 'true', 'True')}.get(kinds[k], kinds[k])(v)
    return P(**kw)


def state_of(src, c, p):
    """The paint table is one per body: all clips of the same body beside this one take part, so that standing and walking agree."""
    body = src.name.rsplit('-', 1)[0]
    kin = sorted(q for q in src.parent.glob(body + '-*') if (q / 'manifest.json').exists())
    return body_state([load_clip(q.name, q.parent) for q in kin], p, KIN_STEP)


def one(a):
    src, out, p, res, normals, shader = a
    src = Path(src); m = json.loads((src / 'manifest.json').read_text()); c = load_clip(src.name, src.parent)
    dst = Path(out) / src.name; dst.mkdir(parents=True, exist_ok=True); shutil.copy(src / 'manifest.json', dst)
    st = state_of(src, c, p)
    for v in m['views']:
        slots = [s for s in v['slots'] if s['status'] == 'present']
        for s, (_, im, _) in zip(slots, c[v['direction']]):
            d = decompose(im, geometry(im, p), p, st)
            n = d['n'] if res == 1 else coarse(d['n'], d['m'], res, True)
            o = dst / s['png']; o.parent.mkdir(exist_ok=True)
            if shader: d['albedo'] = linear(im[..., :3]) / shade(n, p.l_ec, p.a_ec)[..., None]
            Image.fromarray(relight(im, d, p, n)).save(o)
            if normals:
                Image.fromarray(np.dstack((np.round((n + 1) * 127.5).astype(np.uint8), np.where(d['m'], 255, 0).astype(np.uint8)))).save(o.with_suffix('.normal.png'))
    return src.name


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('clips', nargs='+'); ap.add_argument('--out', required=True); ap.add_argument('--normals', action='store_true')
    ap.add_argument('--res', type=int, default=2, choices=(1, 2, 4)); ap.add_argument('--set', nargs='*', default=[]); ap.add_argument('--jobs', type=int, default=4)
    ap.add_argument('--shader', action='store_true', help='the stored colours stay as they are; the baked light is divided out from the normal map alone, as a shader could')
    a = ap.parse_args(); p = parse(a.set)
    if p.geom not in SHAPES: ap.error(f'geom: {", ".join(SHAPES)}')
    with ProcessPoolExecutor(max(1, min(a.jobs, 4))) as ex:
        for n in ex.map(one, [(c, a.out, p, a.res, a.normals, a.shader) for c in a.clips]): print(n, flush=True)

if __name__ == '__main__':
    main()
