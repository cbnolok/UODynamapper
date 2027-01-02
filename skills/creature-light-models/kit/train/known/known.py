"""known.py OUT [--runs NAME=RUN,...] [--device cpu|cuda] [--threads 4] [BODY ...]: the known-answer test for burnt colour, on real creatures. Start it in train/, for example
    $PY -B known/known.py res/known.json --runs hint=runs/hint,mine=runs/BEST

Real frames have no right answer where they are burnt. So the test makes its own: it brightens whole frames 1.8 times and cuts them again at the upper limit. A texel that was not burnt before and is burnt now has a known answer, its colour in the frame as it was. Only such texels are scored.
The score is the colour error dE2000, a measure of how different two colours look: 0 is the same colour, smaller is better. The ways that are compared:
    none      the cut frame as it is
    mix       what the mix of data/mix does to burnt colour, without its evening of the light
    rebuilt   burnt colour rebuilt by scripts/repair.py, without a network. This is the way to beat
    NAME      the "rebuilt" picture of the network in the folder RUN (with net.pt), one for each NAME=RUN
It prints one line for each creature, then the means over the creatures: the error where one, two and three channels are cut, where any is cut (all), and the flicker, which is how much the error changes from one frame to the next. OUT is a JSON file with the error of every creature.

BODY: numbers of creatures; without any, all 42. On all 42 the column "all" has: none 6.78, mix 6.00, rebuilt 3.86, and for the two trial networks plain 5.92, hint 4.10. With fewer creatures, compare with the line "rebuilt" of the same run. All 42 with both trial networks took 12 minutes on a processor; it has not run on a graphics card yet.

The frames are sprites of the game, so they are not in the public repository. They belong into known/frames beside this script, one folder ec-BODY-ACTION for the walk and one for the stand of each creature, with the pictures and animationframe.kdl (the order of the frames and their anchors, the ground point in each picture)."""
import argparse, json, os, re, sys
for v in ('OMP_NUM_THREADS', 'OPENBLAS_NUM_THREADS'): os.environ.setdefault(v, '4')
sys.dont_write_bytecode = True
from pathlib import Path
import numpy as np
from PIL import Image
HERE = Path(__file__).resolve().parent; TRAIN, KIT = HERE.parent, HERE.parents[1]; FRAMES = HERE / 'frames'
sys.path += map(str, (TRAIN / 'scripts', KIT, KIT / 'data/mix', KIT / 'data/measure'))
import classic, mix as mx, repair as rp
from common import LUMA, TO_LINEAR, encode, lab
from kitlib import wait_if_paused

BODIES = (10, 20, 53, 54, 59, 72, 88, 104, 118, 122, 127, 131, 132, 163, 180, 200, 209, 216, 226, 228, 231, 232, 243, 257, 276, 277, 284, 286, 287, 290, 291, 714, 729, 742, 797, 807, 832, 1244, 1405, 1407, 1427, 1548)
WALKS = (0, 22)                         # the actions that are walks; the other folder of a creature is its stand
FACINGS = 5
EXPOSURE = 1.8                          # how much brighter the frames are made
CUT = rp.P['cut']                       # a channel from this code on is burnt
SCORED_FACINGS, SCORED_FRAMES = (0, 1, 3), 4      # scored: the first frames of the walk in these facings
TABLE_STEP = 3                          # every so many frames of a facing fill the creature's colour table for rebuilding
FEW = 150                               # a mean over fewer texels is left out
MIX = dict(mx.P, iters=1.0, free_grey=0)          # the settings of the mix with which 6.00 was measured; they are older than its defaults, which reach 5.94
MISSING = """{} of the {} creatures do not have their two clips, walk and stand, in {}: {}
The frames are sprites of the game, so they are not in the public repository. They are in the private archive of this kit, in kit/train/known/frames. Unpack it over the kit folder. If you were not given the archive, ask the user for it.
They can also be made again from the files of the Enhanced client, with uocf-cli, a program of the repository. Two exports for each creature:
    uocf-cli animframe export --no-palette --body BODY --action ACTION --output known/frames/ec-BODY-ACTION AnimationFrameN.uop
N is 1 to 6: a creature is in one of the six files. ACTION is 22 (walk) and 25 (stand); 0 and 4 for 714, 729, 797 and 807; 0 and 1 for 742 and 1244."""


def clips(body): return sorted(FRAMES.glob(f'ec-{body}-*/animationframe.kdl'), key=lambda f: action(f) not in WALKS)      # the walk first
def action(kdl): return int(kdl.parent.name.split('-')[2])


def load(body):
    """{(action, facing, frame): (RGBA, anchor x y)} of both clips of a creature, the walk first"""
    out = {}
    for f in clips(body):
        t = f.read_text(); n = int(re.search(r'^animation-frame .*frames-per-direction=(\d+)', t, re.M)[1])
        for number, x, y, png in re.findall(r'^frame (\d+) anchor-x=(-?\d+) anchor-y=(-?\d+) .*?image="([^"]+)"', t, re.M):
            facing, i = divmod(int(number) - 1, n)
            if facing < FACINGS: out[action(f), facing, i] = np.asarray(Image.open(f.parent / png).convert('RGBA')), (int(x), int(y))
    return out


def exposed(im): r = im.copy(); r[..., :3] = np.round(encode(np.minimum(TO_LINEAR[im[..., :3]] * EXPOSURE, 1)) * 255).astype(np.uint8); return r


def rebuilt(frames, some):
    """Of the frames in some, the colour rebuilt without a network, linear light"""
    table = [im for (_, _, i), im in frames.items() if i % TABLE_STEP == 0]; body = dict(H=classic.height(table), table=rp.body_table(table, lambda im: TO_LINEAR[im[..., :3]], rp.P)); return {q: rp.repair(frames[q], TO_LINEAR[frames[q][..., :3]], body, rp.P)[0] for q in some}


def mixed(im, body):
    """The colour that the mix gives to burnt texels, at the brightness they had: the part of mx.relight that does this"""
    p = MIX; d = mx.look(im, p, body['H']); lin, b, q, ch = (d[k] for k in ('lin', 'b', 'q', 'ch')); Y = lin @ LUMA
    w = p['recolour'] * mx.at(body['burnt'], ch[..., 0] / mx.STEP_C, ch[..., 1] / mx.STEP_C) * (1 - q) * mx.smoothstep(p['white_lo'], p['white_hi'], mx.off_grey(ch))
    v = d['g'](np.dstack((np.log(b + mx.EPS), np.ones(Y.shape))) * q[..., None]); paint = np.clip(v[..., :3] / np.maximum(v[..., 3:], 1e-6), np.log(mx.EPS), 0); w = w * mx.smoothstep(p['near_lo'], p['near_hi'], v[..., 3])
    out = lin * np.exp(w[..., None] * (paint - np.log(b + mx.EPS))); return out * (Y / np.maximum(out @ LUMA, 1e-6))[..., None]


def de2000(A, B):
    """The colour difference CIEDE2000 of two Lab pictures"""
    L1, a1, b1 = np.moveaxis(A, -1, 0); L2, a2, b2 = np.moveaxis(B, -1, 0); C = (np.hypot(a1, b1) + np.hypot(a2, b2)) / 2; G = .5 * (1 - np.sqrt(C ** 7 / (C ** 7 + 25 ** 7))); a1, a2 = a1 * (1 + G), a2 * (1 + G); C1, C2 = np.hypot(a1, b1), np.hypot(a2, b2)
    h1, h2 = np.degrees(np.arctan2(b1, a1)) % 360, np.degrees(np.arctan2(b2, a2)) % 360; grey = C1 * C2 == 0; dL, dC = L2 - L1, C2 - C1; dH = 2 * np.sqrt(C1 * C2) * np.sin(np.radians(np.where(grey, 0, (h2 - h1 + 180) % 360 - 180) / 2))
    L, C = (L1 + L2) / 2, (C1 + C2) / 2; h = np.where(grey, h1 + h2, np.where(np.abs(h1 - h2) <= 180, (h1 + h2) / 2, (h1 + h2 + np.where(h1 + h2 < 360, 360, -360)) / 2)); cos = lambda k, s: np.cos(np.radians(k * h + s))
    T = 1 - .17 * cos(1, -30) + .24 * cos(2, 0) + .32 * cos(3, 6) - .2 * cos(4, -63); SL = 1 + .015 * (L - 50) ** 2 / np.sqrt(20 + (L - 50) ** 2); SC = 1 + .045 * C; SH = 1 + .015 * C * T
    R = -np.sin(np.radians(60 * np.exp(-((h - 275) / 25) ** 2))) * 2 * np.sqrt(C ** 7 / (C ** 7 + 25 ** 7)); return np.sqrt((dL / SL) ** 2 + (dC / SC) ** 2 + (dH / SH) ** 2 + R * dC / SC * dH / SH)


def change(now, before):
    """How far the Lab error moves between two frames at the same place, measured from the anchors: (distance, larger number of cut channels, scored in both) where the pictures overlap"""
    (e, n, ok, (x, y)), (e0, n0, ok0, (x0, y0)) = now, before; dx, dy = x0 - x, y0 - y; h, w = n.shape; h0, w0 = n0.shape
    a = np.s_[max(0, -dy):min(h, h0 - dy), max(0, -dx):min(w, w0 - dx)]; b = np.s_[a[0].start + dy:a[0].stop + dy, a[1].start + dx:a[1].stop + dx]; return np.linalg.norm(e[a] - e0[b], axis=-1), np.maximum(n[a], n0[b]), ok[a] & ok0[b]


def score(real, cut, answer):
    """answer: {frame: linear colour} of one way. Two arrays, error and flicker, each with a row for one, two and three cut channels: texels, sum"""
    error, flicker = np.zeros((3, 2)), np.zeros((3, 2)); last = {}
    def add(to, d, n, ok):
        for c in (1, 2, 3): s = ok & (n == c); to[c - 1] += s.sum(), d[s].sum()
    for (act, facing, i), x in answer.items():
        (im, anchor), c = real[act, facing, i], cut[act, facing, i]; ok = (im[..., :3].max(-1) < CUT) & (im[..., 3] == 255); n = (c[..., :3] >= CUT).sum(-1)
        A, B = lab(x / EXPOSURE), lab(TO_LINEAR[im[..., :3]]); add(error, de2000(A, B), n, ok); last[facing, i] = A - B, n, ok, anchor
        if (facing, i - 1) in last: add(flicker, *change(last[facing, i], last[facing, i - 1]))
    return error, flicker


def test(body, nets):
    """{way: (error, flicker)} of one creature"""
    real = load(body); cut = {q: exposed(im) for q, (im, _) in real.items()}; every = list(cut); walk = every[0][0]; some = [q for q in every if q[0] == walk and q[1] in SCORED_FACINGS and q[2] < SCORED_FRAMES]
    table = mx.body_tables(list(cut.values()), MIX); out = dict(none={q: TO_LINEAR[cut[q][..., :3]] for q in some}, mix={q: mixed(cut[q], table) for q in some}, rebuilt=rebuilt(cut, some))
    for name, net in nets.items(): r = infer.body(net, list(cut.values()), want=[every.index(q) for q in some]); out[name] = {q: r[every.index(q)]['rebuilt'] for q in some}
    return {way: score(real, cut, x) for way, x in out.items()}


def mean(t): return t[:, 1].sum() / max(t[:, 0].sum(), 1)
def by_number(t): return [s / n if n >= FEW else np.nan for n, s in t]


if __name__ == '__main__':
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter); ap.add_argument('out'); ap.add_argument('bodies', nargs='*', type=int, metavar='BODY'); ap.add_argument('--runs', default='', metavar='NAME=RUN,...'); ap.add_argument('--device', default='cpu'); ap.add_argument('--threads', type=int, default=4); a = ap.parse_args()
    bodies = a.bodies or BODIES; gone = [b for b in bodies if len(clips(b)) != 2]; nets, R = {}, {}
    if gone: raise SystemExit(MISSING.format(len(gone), len(bodies), FRAMES, ' '.join(map(str, gone))))
    if a.runs: import torch, infer; torch.set_num_threads(a.threads); nets = {name: infer.load(run, a.device) for name, run in (r.split('=') for r in a.runs.split(','))}
    for b in bodies:
        wait_if_paused(); R[b] = test(b, nets); print(b, {way: round(float(mean(e)), 2) for way, (e, _) in R[b].items()}, int(R[b]['none'][0][:, 0].sum()), 'texels', flush=True)
    Path(a.out).parent.mkdir(parents=True, exist_ok=True); Path(a.out).write_text(json.dumps({b: {way: dict(all=mean(e), texels=e[:, 0].tolist(), error_sums=e[:, 1].tolist(), flicker_texels=f[:, 0].tolist(), flicker_sums=f[:, 1].tolist()) for way, (e, f) in r.items()} for b, r in R.items()}, indent=1))
    R = {b: r for b, r in R.items() if r['none'][0][:, 0].sum() >= FEW}; print(f"{'mean of creatures':>18s} |   one   two three   all | flicker one two three   ({len(R)} creatures)")
    for way in ('none', 'mix', 'rebuilt', *nets):
        m = np.nanmean([by_number(e) + [mean(e)] + by_number(f) for e, f in (r[way] for r in R.values())], 0); print(f'{way:>18s} | ' + ' '.join(f'{x:5.2f}' for x in m[:4]) + ' | ' + ' '.join(f'{x:5.2f}' for x in m[4:]))
