#!/usr/bin/env python3
"""Prototype rows against the baseline's, statics on: hp_compare.py BASE.json PROTO.json ... [--md]

Per scene and style: frame ms, the GPU time of all passes, the opaque and transparent passes' GPU time and fragment
and vertex invocations, and each one's change against the baseline."""
import json
import sys
from pathlib import Path

OPAQUE = 'render/main_opaque_pass_3d/'
TRANSPARENT = 'render/main_transparent_pass_3d/'
GPU = 'elapsed_gpu'
FRAG = 'fragment_shader_invocations'
VERT = 'vertex_shader_invocations'
MILLION = 1e6


def gpu_total(diag):
    return sum(value for key, value in diag.items() if key.startswith('render/') and key.endswith('/' + GPU))


def summary(row):
    d = row['on']['diag']
    return {'frame': row['on']['frame_ms'], 'gpu': gpu_total(d), 'op_ms': d.get(OPAQUE + GPU, 0.0),
            'tr_ms': d.get(TRANSPARENT + GPU, 0.0), 'op_frag': d.get(OPAQUE + FRAG, 0.0) / MILLION,
            'tr_frag': d.get(TRANSPARENT + FRAG, 0.0) / MILLION, 'op_vert': d.get(OPAQUE + VERT, 0.0) / MILLION,
            'tr_vert': d.get(TRANSPARENT + VERT, 0.0) / MILLION}


def main():
    paths = [arg for arg in sys.argv[1:] if not arg.startswith('--')]
    base = {(r['scene'], r['style']): summary(r) for r in json.load(open(paths[0]))}
    keys = ('frame', 'gpu', 'op_ms', 'tr_ms', 'op_frag', 'tr_frag', 'op_vert', 'tr_vert')
    for path in paths[1:]:
        print(f'\n## {Path(path).stem}')
        print('| scene | style | ' + ' | '.join(keys) + ' |')
        print('|' + '---|' * (len(keys) + 2))
        for r in json.load(open(path)):
            b = base.get((r['scene'], r['style']))
            if not b:
                continue
            s = summary(r)
            cells = [f'{s[k]:.2f} ({s[k] - b[k]:+.2f})' for k in keys]
            print(f"| {r['scene']} | {r['style']} | " + ' | '.join(cells) + ' |')


if __name__ == '__main__':
    main()
