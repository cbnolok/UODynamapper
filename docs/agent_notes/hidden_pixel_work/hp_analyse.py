#!/usr/bin/env python3
"""Hidden-pixel analysis: marker diffs and diagnostics tables from hp_measure.py output.

  hp_analyse.py markers A.json B.json [--threshold T]    pixels where the marked surface contributes, per row
  hp_analyse.py diag OUT.json [--key SUBSTRING]           the diagnostics keys and values per row
"""
import argparse
import json
import sys

import numpy as np
from PIL import Image

DEFAULT_THRESHOLD = 8


def rgb(path):
    with Image.open(path) as image:
        return np.asarray(image.convert('RGB')).astype(np.int16)


def contributing(path_a, path_b, threshold):
    """Land A (1,0,1) -> B (0,1,0) lowers red, art A (0,0,1) -> B (1,1,0) raises it: the sign of the red change
    tells which surface dominates a pixel."""
    a, b = rgb(path_a), rgb(path_b)
    d = b - a
    red = d[..., 0]
    changed = np.abs(d).max(axis=2) > threshold
    return {'land': int((red < -threshold).sum()), 'art': int((red > threshold).sum()),
            'changed': int(changed.sum()), 'pixels': int(red.size)}


def markers(args):
    rows_a = {(r['scene'], r['style']): r for r in json.loads(open(args.a).read())}
    rows_b = {(r['scene'], r['style']): r for r in json.loads(open(args.b).read())}
    out = []
    for key, ra in rows_a.items():
        rb = rows_b.get(key)
        if not rb:
            continue
        entry = {'scene': key[0], 'style': key[1]}
        for which in ('png_on', 'png_off'):
            if which in ra and which in rb:
                entry[which.replace('png_', 'visible_')] = contributing(ra[which], rb[which], args.threshold)
        out.append(entry)
        print(json.dumps(entry))
    if args.out:
        open(args.out, 'w').write(json.dumps(out, indent=1))


def diag(args):
    for row in json.loads(open(args.out_json).read()):
        for which in ('on', 'off'):
            if which not in row:
                continue
            values = row[which]['diag']
            shown = {k: v for k, v in values.items() if not args.key or args.key in k}
            print(row['scene'], row['style'], which, row[which]['frame_ms'], json.dumps(shown))


def main():
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest='command', required=True)
    p = sub.add_parser('markers')
    p.add_argument('a')
    p.add_argument('b')
    p.add_argument('--threshold', type=int, default=DEFAULT_THRESHOLD)
    p.add_argument('--out')
    p = sub.add_parser('diag')
    p.add_argument('out_json')
    p.add_argument('--key')
    args = parser.parse_args()
    {'markers': markers, 'diag': diag}[args.command](args)


if __name__ == '__main__':
    sys.exit(main())
