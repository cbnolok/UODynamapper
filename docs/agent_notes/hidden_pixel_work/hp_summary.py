#!/usr/bin/env python3
"""Each option's frame time change against the baseline's, one table per option (scenes by style):
hp_summary.py BASE.json OPTION.json ... [--gpu]

A cell is the option's frame ms and its change in ms and percent; --gpu shows the GPU time of all passes instead."""
import json
import sys
from pathlib import Path

GPU = 'elapsed_gpu'
STYLES = ('classic', 'enhanced', 'kr', 'painterly')
PERCENT = 100.0


def gpu_total(diag):
    return sum(value for key, value in diag.items() if key.startswith('render/') and key.endswith('/' + GPU))


def value(row, gpu):
    return gpu_total(row['on']['diag']) if gpu else row['on']['frame_ms']


def main():
    gpu = '--gpu' in sys.argv
    paths = [arg for arg in sys.argv[1:] if not arg.startswith('--')]
    base = {(r['scene'], r['style']): r for r in json.load(open(paths[0]))}
    scenes = list(dict.fromkeys(r['scene'] for r in base.values()))
    for path in paths[1:]:
        rows = {(r['scene'], r['style']): r for r in json.load(open(path))}
        styles = [s for s in STYLES if any(k[1] == s for k in rows)]
        print(f"\n### {Path(path).stem} ({'GPU' if gpu else 'frame'} ms)")
        print('| Scene | ' + ' | '.join(styles) + ' |')
        print('|---|' + '---|' * len(styles))
        for scene in scenes:
            cells = []
            for style in styles:
                b, r = base.get((scene, style)), rows.get((scene, style))
                if not b or not r:
                    cells.append('-')
                    continue
                before, after = value(b, gpu), value(r, gpu)
                cells.append(f'{before:.2f} → {after:.2f} ({after - before:+.2f}, '
                             f'{(after - before) / before * PERCENT:+.0f} %)')
            if any(cell != '-' for cell in cells):
                print(f'| {scene} | ' + ' | '.join(cells) + ' |')


if __name__ == '__main__':
    main()
