#!/usr/bin/env python3
"""Turn maps into evened frames, score them on the truth set beside the reference methods, and put real creatures side by side.

    python choose/choose.py yoso lotus supermat iid iid:shading supermat+yoso --tuning      while settings are being chosen: only the tuning bodies and creatures
    python choose/choose.py yoso lotus supermat+yoso                                        when they are fixed: all bodies, with the judging figures
    python choose/choose.py yoso --partial                        only the frames that are there (every line of the table is then scored on the same frames)
    python choose/choose.py yoso supermat --walk ogre dragon      also a moving picture of these creatures

A candidate is a run of models/run.py, by its tag. TAG alone takes the recipe that fits its map (normals or paint); TAG:shading divides by the shading map;
PAINT+NORMALS takes the paint of one run and the Classic light of the normals of another. TAG:normals:0.7 changes the smoothing (sigma in texels).
The mean of two normal runs is made by models/combine.py and is a run with a tag of its own.
mix+CANDIDATE starts from the evened frame of the mix and goes half of the way to what CANDIDATE alone would give, in the smooth part only: mix+yoso, mix+supermat+yoso.
Another share stands behind an @: mix+yoso@0.3.
Writes table.md, table.json, sheet.png and walk-NAME.webp to work/choose, with --tuning to work/choose/tuning, with --partial to work/choose/quick; older ones
there are deleted first. Evened frames: work/evened/CANDIDATE/CLIP/view-N/NNN.png, for truth clips with the maps beside them (NNN.normal.png, NNN.albedo.png).
The exit code is 1 when a frame is missing or damaged, or when a walk that was asked for could not be made."""
import os
for v in ('OMP_NUM_THREADS', 'OPENBLAS_NUM_THREADS'): os.environ.setdefault(v, '1')
import argparse, hashlib, json, re, shutil, subprocess, sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path
KIT = Path(__file__).resolve().parents[1]; sys.path[:0] = [str(KIT), str(KIT / 'choose')]
import numpy as np
from PIL import Image, ImageDraw
from kitlib import DATA, DEV, GROUND, HELD, JUDGING, LUMA, MAPS, REAL, SOLID, TRUTH, TUNING, WORK, load_clip, load_map, map_fault, map_names, model_settings, save_png, signs_of, to_linear, unit, wait_if_paused
import recipes

EVENED, REF, OUT = WORK / 'evened', WORK / 'ref', WORK / 'choose'
REFS = ('source', 'plain', 'normals', 'mix', 'blind-blur', 'true-normals')
MADE_BY = {'plain': DATA / 'plain', 'normals': DATA / 'normals', 'mix': DATA / 'mix', 'blind-blur': TRUTH / 'scripts/blind_blur.py', 'true-normals': TRUTH / 'scripts/ceiling.py'}      # what makes each of them
JOBS = 4                                   # processes at once, without --jobs; the scorer allows no more
COLUMNS = ('slow', 'fine', 'all', 'colour', 'step', 'flick')
BY_BODY = ('slow', 'step', 'colour', 'flick')      # the columns shown for every body too; table.json holds the others
SHOWN = ('ogre', 'horse', 'daemon', 'human', 'dragon', 'orc', 'wolf')      # creatures of the sheet, those that every candidate has; with --tuning those of DEV
STAND, WALK, FACING = '25', '22', 4
CLASSIC_STAND = {'human': 4, 'humanf': 4, 'horse': 2, 'bear': 2, 'wolf': 2, 'cow': 2}      # the others stand in action 17; Classic walks are action 0
NAMES = {'human': {'25': '4', '22': '0'}, 'humanf': {'25': '4', '22': '0'}}                  # for people the Enhanced action 22 is a fall
CELL_W, CELL_H, TITLE, FRAME_MS = 300, 300, 16, 100
FIT_FRAMES, STRETCHES, FLAT = 160, (1, 1.15, 1.35, 1.6, 1.9), 41      # frames for fit(); factors it tries; error of a flat map, degrees
STEP_FLOOR = 0.85                          # below this share of the paint steps a low 'slow' is bought by flattening the paint


def run(*a):
    wait_if_paused(); r = subprocess.run([sys.executable, '-B', *map(str, a)], capture_output=True, text=True)
    if r.returncode: raise SystemExit(f'{a[0]} failed:\n{r.stdout[-1500:]}\n{r.stderr[-1500:]}')
    return r.stdout


def version(path):
    """Changes when the scripts of a method change"""
    return hashlib.sha256(b''.join(p.read_bytes() for p in (sorted(path.rglob('*.py')) if path.is_dir() else [path]))).hexdigest()


def references(clips):
    """The methods without a network, made once for the clips asked for, and again when their scripts in data/ have changed.
    They are made in a folder of their own and moved when they are complete, so a stopped run leaves no half clip behind."""
    truth = sorted(d.name for d in (TRUTH / 'frames').iterdir() if body(d.name) in {body(c) for c in clips}); clips = sorted({*clips, *truth})      # whole bodies: their clips share values
    for k, source in MADE_BY.items():
        stamp, new, now = REF / f'{k}.version', REF / f'new-{k}', version(source) + (version(DATA / 'normals') if k == 'blind-blur' else '')
        if not stamp.exists() or stamp.read_text() != now: shutil.rmtree(REF / k, ignore_errors=True)
        (REF / k).mkdir(parents=True, exist_ok=True); stamp.write_text(now)
        need = [c for c in (truth if k in ('blind-blur', 'true-normals') else clips) if not (REF / k / c).is_dir()]
        if not need: continue
        print(f'making {k} for {len(need)} clips ...', flush=True); shutil.rmtree(new, ignore_errors=True); dirs = [TRUTH / 'frames' / c if c in truth else REAL / c for c in need]
        if k == 'true-normals': run(source, new)
        elif k == 'blind-blur': run(source, new / k, REF / 'normals', *dirs)
        elif k == 'normals': run(source / 'apply.py', *dirs, '--out', new / k, '--normals', '--jobs', JOBS)
        else: run(source / 'apply.py', new / k, *dirs, '--jobs', JOBS)
        for c in need: (new / k / c).rename(REF / k / c)
        shutil.rmtree(new)


class Candidate:
    NEEDS = {'normals': 'normal', 'paint': 'albedo', 'shading': 'shading'}      # kind of recipe: the map it needs

    def __init__(self, text):
        self.name = re.sub('[:@]', '-', text); self.share = None
        if text.startswith('mix+'):
            text, at, share = text[4:].partition('@'); self.share = recipes.SHARE
            if at:
                try: self.share = float(share)
                except ValueError: raise SystemExit(f'{self.name}: behind the @ comes the share of the way, for example mix+yoso@0.3')
        head, *rest = text.split(':'); self.sigma = float(rest.pop()) if rest and rest[-1].replace('.', '', 1).isdigit() else None
        if self.name in REFS: raise SystemExit(f'{self.name} is the name of a method without a network: run the network again under another --tag')
        self.paint, plus, self.nrm = head.partition('+'); self.nrm = self.nrm if plus else head; self.tags = sorted({self.paint, self.nrm}); holds = {t: map_names(t) for t in self.tags}
        if plus:
            self.kind = 'both'; wrong = [f'{t} holds {", ".join(holds[t])} and no "{m}"' for t, m in ((self.paint, 'albedo'), (self.nrm, 'normal')) if m not in holds[t]]
            if wrong or rest: raise SystemExit(f'{text}: PAINT+NORMALS needs a run with paint first and a run with normals second. {"; ".join(wrong)}\nThe mean of two normal runs is made by models/combine.py: mean-A-B A B.')
        else:
            self.kind = rest[0] if rest else next((k for k in ('normals', 'paint') if self.NEEDS[k] in holds[head]), None)
            if not self.kind: raise SystemExit(f'{head} holds {", ".join(holds[head])}: there is no recipe for that. (delight only takes the shine away: its picture is a step before another network.)')
            if len(rest) > 1 or self.kind not in self.NEEDS: raise SystemExit(f'{text}: after the tag comes normals, paint or shading, then the smoothing, for example yoso:normals:0.7')
            if self.NEEDS[self.kind] not in holds[head]: raise SystemExit(f'{text}: {head} holds {", ".join(holds[head])} and no "{self.NEEDS[self.kind]}"')

    def frames(self):
        """{(clip, png)} that every run of the candidate has"""
        return set.intersection(*({(p.relative_to(MAPS / t).parts[0], str(Path(*p.relative_to(MAPS / t).parts[1:]).with_suffix('.png'))) for p in (MAPS / t).rglob('*.npz')} for t in self.tags))

    def load(self, tag, clip, f, name):
        """One stored map. A map that says nothing must not become a score."""
        m = load_map(tag, clip, f.png, name); fault = map_fault(name, m, f.im) if m is not None else 'is missing'
        if fault: raise SystemExit(f'{MAPS / tag / clip / f.png[:-4]}.npz: the map "{name}" {fault}. Look at more maps of this run; delete the bad ones and repeat its models/run.py command, or run it in another precision (HANDOFF.md, step 3).')
        return m

    def maps(self, clip, f):
        m = {}
        if self.kind in ('normals', 'both'): m['normal'] = unit(self.load(self.nrm, clip, f, 'normal') * signs_of(self.nrm))
        if self.kind in ('paint', 'both'): a = np.maximum(self.load(self.paint, clip, f, 'albedo'), 0); m['albedo'] = to_linear(a) if model_settings(self.paint).get('space') == 'srgb' else a
        if self.kind == 'shading': m['shading'] = self.load(self.paint, clip, f, 'shading')
        return m


def even(job):
    """All clips of one body, so that they share one gain"""
    c, clips, have = job; alone = c.share is None; rows = [(clip, f) for clip in clips for v in load_clip(clip).values() for f in v if (clip, f.png) in have]; gs, extra = [], []
    for clip, f in rows:
        m = c.maps(clip, f); gs.append(recipes.factor(c.kind, f.im, m, c.sigma))
        if alone and (TRUTH / 'frames' / clip).exists():
            for k, tag in (('normal', 'normal'), ('albedo', 'albedo')):
                if k in m: save_png(EVENED / c.name / clip / f.png.replace('.png', f'.{tag}.png'), np.round((m[k] * .5 + .5) * 255 if k == 'normal' else recipes.to_srgb(m[k]) * 255).clip(0, 255).astype(np.uint8))
    if c.kind != 'normals':
        for key in {(clip, Path(f.png).parent) for clip, f in rows}:
            i = [j for j, (clip, f) in enumerate(rows) if (clip, Path(f.png).parent) == key]
            for j, g in zip(i, recipes.steady([gs[j] for j in i], [rows[j][1].im for j in i])): gs[j] = g
    ims = [f.im for _, f in rows]
    if not alone: mixed = [np.asarray(Image.open(REF / 'mix' / clip / f.png).convert('RGBA')) for clip, f in rows]; gs = [recipes.with_mix(im, m, g, c.share) for im, m, g in zip(ims, mixed, gs)]; ims = mixed
    k = recipes.gain(ims, gs)
    for (clip, f), im, g in zip(rows, ims, gs): save_png(EVENED / c.name / clip / f.png, recipes.apply(im, g, k))
    return len(rows)


def body(clip): return clip.rsplit('-', 1)[0]


def fit(tag, frames):
    """The axes of a run's normals, and how much x and y must be stretched because the maps are too flat: the values with the smallest error against the true normals of the tuning bodies. Kept in work/maps/TAG/signs.json"""
    pick = [(c, p) for c, p in sorted(frames) if body(c)[3:] in TUNING][:FIT_FRAMES]
    if not pick: raise SystemExit(f'the axes of {tag} are not known: run it on the tuning bodies of the truth set first (models/run.py ... --clips "ec-brute-*" "ec-pinto-*")')
    N, T = [], []
    for c, p in pick:
        w = np.asarray(Image.open(TRUTH / 'frames' / c / p))[..., 3] >= SOLID; T.append(unit(np.asarray(Image.open(f'{TRUTH / "maps" / c / p[:-4]}.normal.png').convert('RGB')) / 127.5 - 1)[w]); N.append(unit(load_map(tag, c, p, 'normal'))[w])
    N, T = np.concatenate(N), np.concatenate(T); error = lambda f: float(np.median(np.degrees(np.arccos(np.clip((unit(N * f) * T).sum(-1), -1, 1)))))
    e = {s: error(s) for s in ((x, y, z) for x in (1, -1) for y in (1, -1) for z in (1, -1))}; best, second = sorted(e, key=e.get)[:2]; k = min(STRETCHES, key=lambda k: error(np.multiply(best, (k, k, 1)))); full = [float(q) for q in np.multiply(best, (k, k, 1))]
    print(f'{tag}, {len(pick)} tuning frames: axes {best}, median error {e[best]:.1f} degrees (next best {second}: {e[second]:.1f}); with x and y stretched by {k}: {error(full):.1f}')
    if e[best] > FLAT * .9: print(f'  WARNING: hardly better than a flat map (about {FLAT}). Look at the map before you trust it.')
    (MAPS / tag / 'signs.json').write_text(json.dumps(full))


MIRRORED = 'axes look mirrored'             # the scorer says so of a body with very poor normals too: a remark, not a missing frame


def score(root, partial, tuning, extra=()):
    """The scorer's figures for one method, and its remarks. Missing or damaged frames end the program: a method scored on fewer frames than the others would decide nothing."""
    out = OUT / 'one.json'; out.unlink(missing_ok=True); wait_if_paused()
    r = subprocess.run([sys.executable, '-B', str(TRUTH / 'score_truth.py'), str(root), *map(str, extra), '--jobs', str(JOBS), '--json', str(out)] + ['--partial'] * partial + ['--set', 'tuning'] * tuning, capture_output=True, text=True)
    if not out.exists(): raise SystemExit(f'scoring {root.name} failed:\n{r.stdout[-1500:]}\n{r.stderr[-1500:]}')
    d = json.loads(out.read_text()); out.unlink(); faults = d.get('faults', []); bad = [f for f in faults if MIRRORED not in f]
    if bad: raise SystemExit(f'{root.name}: {len(bad)} faults, the first: {bad[0]}\nNo table was written. If {root.name} is a method without a network, delete work/ref/{root.name}; then repeat the command.')
    return d, [f.split(':', 1)[1].strip() for f in faults]


def subset(root, frames, to):
    shutil.rmtree(to, ignore_errors=True)
    for c, p in frames:
        if not (root / c / p).exists(): raise SystemExit(f'{root / c / p} is missing. If this is in work/ref, delete work/ref/{root.name}; then repeat the command.')
        for q in (p, p.replace('.png', '.normal.png'), p.replace('.png', '.albedo.png')):
            if (root / c / q).exists(): (to / c / q).parent.mkdir(parents=True, exist_ok=True); shutil.copyfile(root / c / q, to / c / q)
    return to


def num(x, n=2): return '-' if x is None or x != x else f'{x:.{n}f}'


def table(cands, frames, partial, tuning, out):
    """Scores of every method on the same frames"""
    rows, bodies, remarks = {}, {}, {}; roots = {k: TRUTH / 'frames' if k == 'source' else REF / k for k in REFS} | {c.name: EVENED / c.name for c in cands}; kinds = {c.name: c.kind for c in cands if c.share is None}
    for k, r in roots.items():
        if partial: r = subset(r, frames, WORK / 'subset' / k)
        extra = (['--normals', r] if kinds.get(k) in ('normals', 'both') or k == 'normals' else []) + (['--albedo', r] if kinds.get(k) in ('paint', 'both') else [])
        d, remarks[k] = score(r, partial, tuning, extra); rows[k], bodies[k] = d['mean'], d['creatures']; print(f'scored {k}', flush=True)
        if partial: shutil.rmtree(r)
    (out / 'table.json').write_text(json.dumps(dict(frames=len(frames), partial=partial, tuning_only=tuning, rows=rows, bodies=bodies, remarks=remarks), indent=1))
    L = [f'# Truth set, {len(frames)} frames' + (' (PARTIAL: a quick look, not a result)' if partial else ' (TUNING BODIES ONLY: for choosing settings, not a result)' if tuning else ''), '', 'L* against the same bodies under the Classic light, 0 is perfect. step: share of the paint steps kept, 1 is right. Read slow together with step, colour and flick:', 'a blur or a squeezed contrast lowers slow and all, but it spoils step and fine. angle: median error of the normals in degrees. paint: rms error of the paint in %.', '']
    seen = {body(c)[3:] for c, _ in frames}; groups = dict(judging=JUDGING, tuning=TUNING, all=TUNING + JUDGING); parts = [p for p in groups if any(r.get(p) for r in rows.values())]
    if len(parts) == 2: parts.remove('all')      # it would repeat the only other part
    for part in parts:
        get = lambda k: (rows[k].get(part) or {}); val = lambda k, c: (get(k).get('out') or {}).get(c)
        L += [f'## {part}: ' + ', '.join(n for n in groups[part] if n in seen), '', '| method | ' + ' | '.join(COLUMNS) + ' | angle | paint | |', '|---' * (len(COLUMNS) + 4) + '|']; order = sorted(rows, key=lambda k: val(k, 'slow') if val(k, 'slow') is not None else 99)
        for k in order:
            base = {c: val('source', c) for c in COLUMNS}; notes = [t for t, bad in (('flattens the paint', (val(k, 'step') or 1) < STEP_FLOOR * min(base['step'] or 1, 1)), ('loses detail', (val(k, 'fine') or 0) > (base['fine'] or 99) * 1.05), ('flickers', (val(k, 'flick') or 0) > (base['flick'] or 99) * 1.05), ('shifts colour', (val(k, 'colour') or 0) > (base['colour'] or 99) * 1.2)) if bad]
            L.append(f'| {k} | ' + ' | '.join(num(val(k, c)) for c in COLUMNS) + f' | {num((get(k).get("normals") or {}).get("median"), 1)} | {num((get(k).get("paint") or {}).get("si"), 1)} | {", ".join(notes)} |')
        L.append('')
    names = [n for n in TUNING + JUDGING if n in seen]
    for c in BY_BODY:
        lines = [f'| {k} | ' + ' | '.join(num(((bodies[k].get(n) or {}).get('out') or {}).get(c)) for n in names) + ' |' for k in order]
        if any(ch.isdigit() for l, k in zip(lines, order) for ch in l[len(k) + 2:]): L += [f'## {c}, body by body', '', '| method | ' + ' | '.join(names) + ' |', '|---' * (len(names) + 1) + '|', *lines, '']      # without walks there is no flick
    if any(remarks.values()): L += ['## Remarks of the scorer', ''] + [f'- {k}: {r}' for k, q in remarks.items() for r in q] + ['']
    (out / 'table.md').write_text('\n'.join(L)); print('\n'.join(L))


def clip_of(name, act): return f'ec-{name}-{NAMES.get(name, {}).get(act, act)}'


def panel(im, scale, k=1.0):
    """A sprite standing on the bottom of its cell, whole factor, nearest neighbour"""
    c = Image.new('RGB', (CELL_W, CELL_H), GROUND)
    if im is not None:
        q = Image.fromarray(np.dstack(((recipes.to_srgb(to_linear(im[..., :3] / 255) * k) * 255 + .5).astype(np.uint8), im[..., 3]))).resize((im.shape[1] * scale, im.shape[0] * scale), Image.NEAREST); c.paste(q, ((CELL_W - q.width) // 2, CELL_H - q.height - 4), q)
    return c


def row(name, act, cands, frame, even_light=True):
    """One creature: Enhanced as it is, Classic, plain, mix, the candidates. All but the first are brought to the lightness of the mix, so that a brighter panel does not look better for it."""
    clip = clip_of(name, act); view = load_clip(clip)[FACING]; f = view[frame % len(view)]; cc = f'cc-{name}-{0 if act == WALK else CLASSIC_STAND.get(name, 17)}'; old = load_clip(cc)[FACING] if (REAL / cc).exists() else None
    pics = {'Enhanced': f.im, 'Classic': old[frame % len(old)].im if old else None}
    for k, r in [('plain', REF / 'plain'), ('mix', REF / 'mix')] + [(c.name, EVENED / c.name) for c in cands]: p = r / clip / f.png; pics[k] = np.asarray(Image.open(p).convert('RGBA')) if p.exists() else None
    y = lambda im: to_linear(im[im[..., 3] >= SOLID][:, :3] / 255) @ LUMA; want = recipes.lstar(y(pics['mix'])).mean(); scale = max(1, min(CELL_W // max(q.shape[1] for q in pics.values() if q is not None), (CELL_H - 4) // max(q.shape[0] for q in pics.values() if q is not None))); cells = []
    for k, im in pics.items():
        g = 1.0
        if im is not None and k != 'Enhanced':
            lo, hi, v = -3., 3., y(im)
            for _ in range(30): e = (lo + hi) / 2; lo, hi = (lo, e) if recipes.lstar(np.minimum(v * np.exp(e), 1)).mean() > want else (e, hi)
            g = np.exp(e)
        cells.append((f'{name} {k}', panel(im, scale, g)))
    return cells


def picture(names, act, cands, frame=0):
    rows = [row(n, act, cands, frame) for n in names]; S = Image.new('RGB', (CELL_W * len(rows[0]), (CELL_H + TITLE) * len(rows)), (30, 30, 30)); d = ImageDraw.Draw(S)
    for j, cells in enumerate(rows):
        for i, (t, c) in enumerate(cells): S.paste(c, (i * CELL_W, j * (CELL_H + TITLE) + TITLE)); d.text((i * CELL_W + 4, j * (CELL_H + TITLE) + 2), t, fill=(255, 255, 255))
    return S


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter); ap.add_argument('candidates', nargs='+'); ap.add_argument('--tuning', action='store_true', help='only the tuning bodies and the real creatures for choosing settings'); ap.add_argument('--partial', action='store_true', help='score the frames that every candidate has')
    ap.add_argument('--jobs', type=int, choices=range(1, JOBS + 1), default=JOBS, help='processes at once'); ap.add_argument('--walk', nargs='*', default=[], metavar='CREATURE'); ap.add_argument('--fit', action='store_true', help='find the axes and the stretch of every normal map again, on the tuning bodies'); ap.add_argument('--no-table', action='store_true', help='only the pictures')
    a = ap.parse_args(); globals()['JOBS'] = a.jobs; allowed = DEV + (() if a.tuning else HELD)
    if wrong := [n for n in a.walk if n not in allowed]: raise SystemExit(f'--walk {" ".join(wrong)}: not a creature of the kit' + (', or one that is kept for the last look (without --tuning)' if a.tuning else '') + f'. There are: {" ".join(allowed)}')
    cands = [Candidate(c) for c in a.candidates]; have = {c.name: c.frames() for c in cands}; truth = {(c, f.png) for d in (TRUTH / 'frames').iterdir() for c in [d.name] for v in load_clip(c).values() for f in v}
    if a.tuning: truth = {(c, p) for c, p in truth if body(c)[3:] in TUNING}; have = {k: {(c, p) for c, p in h if body(c)[3:] in TUNING + DEV} for k, h in have.items()}
    out = OUT / ('quick' if a.partial else 'tuning' if a.tuning else ''); out.mkdir(parents=True, exist_ok=True)
    for old in [out / 'sheet.png', *out.glob('walk-*.webp')] + ([] if a.no_table else [out / 'table.md', out / 'table.json']): old.unlink(missing_ok=True)      # nothing old may be taken for a new result
    fits = {}
    for c in cands:
        if c.kind in ('normals', 'both') and (a.fit or signs_of(c.nrm) is None): fits[c.nrm] = fits.get(c.nrm, set()) | have[c.name]
    for tag, seen in fits.items(): fit(tag, seen)
    frames = truth & set.intersection(*have.values())
    for c in cands:
        if n := len(truth - have[c.name]):
            print(f'{c.name}: {n} of {len(truth)} truth frames missing')
            if not (a.partial or a.no_table): raise SystemExit('Finish it with models/run.py, or take ' + ('' if a.tuning else '--tuning (the tuning bodies are enough) or ') + '--partial (a quick look).')
    if not frames and not a.no_table: raise SystemExit('the candidates have no frame of the truth set in common')
    lacks = lambda n, act: [k for k, h in have.items() if not any(q == clip_of(n, act) and p.startswith(f'view-{FACING}/') for q, p in h)]
    show = [n for n in (DEV if a.tuning else SHOWN) if not lacks(n, STAND)]; walk = [n for n in a.walk if not lacks(n, WALK)]
    references(sorted({c for c, _ in (frames if not a.no_table else ())} | {clip_of(n, STAND) for n in show} | {clip_of(n, WALK) for n in walk} | {clip for c in cands if c.share is not None for clip, _ in have[c.name]}))
    with ProcessPoolExecutor(JOBS) as ex:
        for c in cands:
            wait_if_paused(); shutil.rmtree(EVENED / c.name, ignore_errors=True); by = {}
            for clip in sorted({q for q, _ in have[c.name]}): by.setdefault(body(clip), []).append(clip)
            print(f'{c.name}: {sum(ex.map(even, [(c, q, have[c.name]) for q in by.values()]))} frames evened ({c.kind if c.share is None else f'the mix, {c.share:g} of the way to {c.kind}'})', flush=True)
    if not a.no_table: table(cands, frames, a.partial, a.tuning, out); print(out / 'table.md')
    if show: picture(show, STAND, cands).save(out / 'sheet.png'); print(f'{out / "sheet.png"}: {", ".join(show)}')
    else: print('no sheet: no real creature stands in every candidate (models/run.py MODEL --real --clips stand)')
    for n in walk:
        p = [picture([n], WALK, cands, i) for i in range(len(load_clip(clip_of(n, WALK))[FACING]))]; p[0].save(out / f'walk-{n}.webp', save_all=True, append_images=p[1:], duration=FRAME_MS, loop=0, lossless=True); print(out / f'walk-{n}.webp')
    if none := [n for n in a.walk if n not in walk]: raise SystemExit('no moving picture of ' + '; '.join(f'{n}: {clip_of(n, WALK)} is missing in {", ".join(lacks(n, WALK))}' for n in none) + '\nMake these maps with models/run.py MODEL --real --clips walk, for every run that a candidate uses.')


if __name__ == '__main__': main()
