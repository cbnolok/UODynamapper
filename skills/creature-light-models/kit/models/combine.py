#!/usr/bin/env python3
"""Average the normals of several runs, for example of two networks, or of a network and its mirrored run.

    python models/combine.py mean-yoso-lotus yoso lotus [--weights 2 1]

The result is a tag like any other: python choose/choose.py mean-yoso-lotus. Errors that the runs do not share cancel out; errors that they share stay.
Only frames that every run has are averaged. A second call with the same name makes the result anew."""
import argparse, json, shutil, sys
from pathlib import Path
sys.path[:0] = [str(Path(__file__).resolve().parents[1])]
import numpy as np
from kitlib import MAPS, check_tag, load_map, map_names, run_config, signs_of, unit

ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter); ap.add_argument('out'); ap.add_argument('tags', nargs='+'); ap.add_argument('--weights', type=float, nargs='*')
a = ap.parse_args(); w = a.weights or [1.0] * len(a.tags); root = MAPS / check_tag(a.out)
if len(w) != len(a.tags): ap.error('one weight for each run')
if a.out in a.tags: ap.error('the mean needs a name of its own')
for t in a.tags:
    if 'normal' not in (names := map_names(t)): raise SystemExit(f'{t} holds {", ".join(names)} and no normals: only normals can be averaged here')
    if signs_of(t) is None: raise SystemExit(f'the axes of {t} are not known yet: run choose/choose.py {t} --tuning first, it finds them')
if root.exists():
    if run_config(a.out)['model'] != 'mean': raise SystemExit(f'{a.out} is the run of a network. Take another name for the mean')
    shutil.rmtree(root)
frames = {t: {p.relative_to(MAPS / t) for p in (MAPS / t).rglob('*.npz')} for t in a.tags}; common = set.intersection(*frames.values()); every = set.union(*frames.values())
for t, f in frames.items():
    if len(f) < len(every): print(f'{t} lacks {len(every) - len(f)} of {len(every)} frames, for example {min(every - f)}')
if not common: raise SystemExit('these runs have no frame in common: nothing was made')
root.mkdir(parents=True); (root / 'config.json').write_text(json.dumps(dict(model='mean', of=a.tags, weights=w, signs=[1, 1, 1])))
for rel in sorted(common):
    clip = rel.parts[0]; n = unit(sum(k * unit(load_map(t, clip, rel.relative_to(clip), 'normal') * signs_of(t)) for k, t in zip(w, a.tags)))
    (root / rel).parent.mkdir(parents=True, exist_ok=True); np.savez_compressed(root / rel, normal=n.astype(np.float16))
print(f'{a.out}: {len(common)} frames' + (f', {len(every) - len(common)} left out' if len(every) > len(common) else ''))
