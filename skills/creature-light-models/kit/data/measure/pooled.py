"""One light per family over the five development creatures (stand and walk): direction, ambient share, response curve, and which space it is linear in."""
import sys, json
from concurrent.futures import ProcessPoolExecutor
import numpy as np
import light
from light import *


def gather(fam, which='mix', margin=2.5, blur=1.0, slow=None, noclip=False, per=5000):
    light.MARGIN, light.BLUR = margin, blur
    ys, ns, vs, cls, clip_id, Yraw = [], [], [], [], [], []
    K = 0
    for i, clip in enumerate(g(fam, n) for n in DEV for g in (stand, walk)):
        if slow:
            c = load_clip(clip); H = np.median([c[v][0][1].shape[0] for v in VIEWS]); light.BLUR = slow * H
        S = samples(clip, which)
        if noclip: S = {k: q[~S['clip']] for k, q in S.items()}
        cl = paints(S['col'], 1 if 'human' in clip else 4)
        n = len(cl); j = np.random.default_rng(i).choice(n, min(n, per), replace=False)
        ys.append((S['col'] @ LUMA)[j]); ns.append(S['n'][j]); vs.append(S['v'][j]); cls.append(cl[j] + K); K += cl.max() + 1
        clip_id.append(np.full(len(j), i))
    return map(np.concatenate, (ys, ns, vs, cls, clip_id)), K


def within(b, cid):
    mu = np.bincount(cid, b) / np.bincount(cid)
    return ((b - mu[cid]) ** 2).sum()


def job(a):
    fam, kw, space = a
    (y, n, v, cl, cid), K = gather(fam, **kw)
    f = {'lin': lambda y: y, 'enc': encode, 'L': lambda y: lstar(y) / 100}[space]
    b = f(y); mu0 = np.bincount(cid, b) / np.bincount(cid); b = b / mu0[cid]
    base = within(b, cid)
    e1, l1, d1, _ = fit(b, n, cid, cid.max() + 1)
    mu = np.bincount(cl, b, K) / np.maximum(np.bincount(cl, minlength=K), 1)
    ep = ((b - mu[cl]) ** 2).sum()
    e, l, d, r = fit(b, n, cl, K)
    nw = world(n, v, PITCH[fam]); eb, lb, db, _ = fit(b, nw, cl, K)
    H = sh2(n) * mu[cl][:, None]; q, *_ = np.linalg.lstsq(H, b, rcond=None); ea = ((b - H @ q) ** 2).sum()
    s = np.maximum(n @ l, 0); rel = b / r[cl]
    edges = np.linspace(0, 1, 9); curve = [float(np.average(rel[(s >= lo) & (s <= hi)])) if ((s >= lo) & (s <= hi)).sum() > 50 else None for lo, hi in zip(edges[:-1], edges[1:])]
    back = (n @ l) < 0
    # error in L* of the predicted brightness, to compare the spaces with one ruler
    pred = r[cl] * (1 - d + d * s) * mu0[cid]
    ylin = {'lin': pred, 'enc': linearise(pred), 'L': None}[space]
    rmsL = float(np.sqrt(np.mean((lstar(np.clip(ylin, 0, 1)) - lstar(y)) ** 2))) if ylin is not None else None
    rms0 = float(np.sqrt(np.mean((lstar(y) - (np.bincount(cl, lstar(y), K) / np.maximum(np.bincount(cl, minlength=K), 1))[cl]) ** 2)))
    return fam, kw, space, dict(paint=1 - ep / base, light=1 - e1 / base, cam=1 - e / base, body=1 - eb / base, any=1 - ea / base, l=l.tolist(), D=d, lbody=lb.tolist(),
                                curve=curve, dark=float(np.average(rel[back])) if back.sum() > 50 else None, rmsL=rmsL, rmsL_paint=rms0)


def linearise(e):
    e = np.clip(e, 0, 1)
    return np.where(e <= 0.04045, e / 12.92, ((e + 0.055) / 1.055) ** 2.4)

if __name__ == '__main__':
    jobs = [(f, kw, s) for f in ('ec', 'cc') for kw, s in (({}, 'lin'), ({}, 'enc'), ({'noclip': True}, 'lin'), ({'which': 'hull'}, 'lin'), ({'which': 'infl'}, 'lin'),
            ({'margin': 4.5}, 'lin'), ({'slow': 0.04}, 'lin'), ({'slow': 0.08}, 'lin'))]
    with ProcessPoolExecutor(4) as ex:
        out = list(ex.map(job, jobs))
    for fam, kw, space, o in out:
        l = np.array(o['l']); a, e = azel(l); r, u, f = axes_of(3, PITCH[fam]); w = to_world(l[None], 3, PITCH[fam])[0]
        print(f"{fam} {space} {kw}: R2 light {o['light']:.2f} paint {o['paint']:.2f} both cam {o['cam']:.2f} body {o['body']:.2f} any-normal-light {o['any']:.2f} | cam az {a:+.0f} el {e:+.0f} D {o['D']:.2f}"
              f" | l=({l[0]:+.2f},{l[1]:+.2f},{l[2]:+.2f}) above horizon {np.degrees(np.arcsin(w[2])):.0f}, horizontally {np.degrees(np.arctan2(w[0], -w[1])):+.0f} from the viewer | L* rms paint only {o['rmsL_paint']:.1f} with light {o['rmsL'] or 0:.1f}")
        print('     response at n.l 0..1:', ' '.join('-' if c is None else f'{c:.2f}' for c in o['curve']), 'behind', None if o['dark'] is None else round(o['dark'], 2))
    json.dump([[a, b, c, d] for a, b, c, d in out], open('pooled.json', 'w'))
