#!/usr/bin/env python3
"""Markdown tables for gpu_frame_profile.md from RUNS/base.json and RUNS/probes.json (gp_measure.py's results).
  tables.py [frame] [pass] [geometry] [probes] [deltas] [detail]; RUNS is GP_RUNS, by default the study's scratch
  folder's runs/."""
import json
import os
import statistics
import sys
from pathlib import Path

RUNS = Path(os.environ.get('GP_RUNS', '/home/claudio/rust-target/uodynamapper-scratch/gpu-profile/runs'))
STYLES = ('classic', 'enhanced', 'kr', 'painterly')
STYLE_NAMES = {'classic': 'Classic', 'enhanced': 'Enhanced', 'kr': 'KR-like', 'painterly': 'UOD-Painterly'}
VIEWS = (('city-britain', 'orthographic'), ('land-mountains', 'orthographic'), ('dagger-isle-snow', 'orthographic'),
         ('city-britain-night', 'orthographic'), ('city-britain', 'perspective'),
         ('zoomout-britain', 'orthographic'), ('trammel-overview', 'orthographic'))
VIEW_NAMES = {('city-britain', 'perspective'): 'city-britain, perspective'}
PASS_COLUMNS = (('opaque', ('main_opaque_pass_3d',)), ('transparent', ('main_transparent_pass_3d',)),
                ('light scene', ('light_scene',)), ('light sprites', ('deferred_light_sprites',)),
                ('night composite', ('client_night_composite',)), ('upscaling', ('upscaling',)),
                ('fog', ('fullscreen_material_pass<FogPostProcessUniform>', 'fog_density', 'fog_composite')))
PIXELS = 1900 * 1000


def load(name):
    path = RUNS / name
    return json.loads(path.read_text()) if path.exists() else []


def gpu(passes, names=None):
    return sum(sum(e['gpu']) for n, e in passes.items() if names is None or n in names)


def cells(rows, key='on', labels=None):
    out = {}
    for row in rows:
        if labels and row['label'] not in labels:
            continue
        sample = row.get(key)
        if sample and sample.get('frame_ms'):
            out.setdefault((row['scene'], row['camera'], row['style']), []).append(sample)
    return out


def med(values):
    return statistics.median(values) if values else None


def view_name(view):
    return VIEW_NAMES.get(view, view[0])


def frame_table(base):
    print('| View | ' + ' | '.join(STYLE_NAMES[s] for s in STYLES) + ' |')
    print('|---|' + '---:|' * len(STYLES))
    for view in VIEWS:
        line = []
        for style in STYLES:
            samples = base.get(view + (style,))
            if not samples:
                line.append('-')
                continue
            frames = [s['frame_ms'] for s in samples]
            spread = max(frames) - min(frames)
            line.append(f'{med(frames):.1f} ({spread:.1f}) / {med([gpu(s["passes"]) for s in samples]):.1f} / '
                        f'{med([s["gpu_busy"] or 0 for s in samples]):.0f} %')
        print(f'| {view_name(view)} | ' + ' | '.join(line) + ' |')


def pass_table(base):
    print('| View | Style | ' + ' | '.join(name for name, _ in PASS_COLUMNS) + ' | other | frags/px opaque + transparent |')
    print('|---|---|' + '---:|' * (len(PASS_COLUMNS) + 2))
    named = {n for _, names in PASS_COLUMNS for n in names}
    for view in VIEWS:
        for style in STYLES:
            samples = base.get(view + (style,))
            if not samples:
                continue
            cols = [med([gpu(s['passes'], names) for s in samples]) for _, names in PASS_COLUMNS]
            other = med([gpu(s['passes']) - gpu(s['passes'], named) for s in samples])
            frag = [med([sum(s['passes'].get(p, {}).get('frag', [0])) for s in samples]) / PIXELS
                    for p in ('main_opaque_pass_3d', 'main_transparent_pass_3d')]
            text = ' | '.join(f'{c:.2f}' if c else '-' for c in cols)
            print(f'| {view_name(view)} | {STYLE_NAMES[style]} | {text} | {other:.2f} | {frag[0]:.1f} + {frag[1]:.1f} |')


def geometry_table(base):
    print('| View | Style | pass | ms | vertices | clipper in | clipper out | fragments |')
    print('|---|---|---|---:|---:|---:|---:|---:|')
    for view in (('zoomout-britain', 'orthographic'), ('trammel-overview', 'orthographic')):
        for style in STYLES:
            samples = base.get(view + (style,))
            if not samples:
                continue
            for p in ('main_opaque_pass_3d', 'main_transparent_pass_3d'):
                vals = [med([sum(s['passes'].get(p, {}).get(k, [0])) for s in samples])
                        for k in ('gpu', 'vert', 'clip in', 'clip out', 'frag')]
                print(f'| {view_name(view)} | {STYLE_NAMES[style]} | {p.split("_")[1]} | {vals[0]:.2f} | '
                      f'{vals[1] / 1e6:.2f} M | {vals[2] / 1e6:.2f} M | {vals[3] / 1e6:.2f} M | {vals[4] / 1e6:.2f} M |')


def probe_table(base, probes, label, key='on'):
    """Saving of each probe: the baseline median minus the probe (frame / GPU sum, ms). A toggle (KEY=VALUE) compares
    with the same launch's samples before the toggle."""
    probe = cells(probes, key, {label})
    print(f'\n{label} ({key}): frame saved / GPU saved ms')
    print('| View | ' + ' | '.join(STYLE_NAMES[s] for s in STYLES) + ' |')
    print('|---|' + '---:|' * len(STYLES))
    for view in VIEWS:
        line = []
        found = False
        for style in STYLES:
            b = base.get(view + (style,))
            p = probe.get(view + (style,))
            if key != 'on':
                b = cells(probes, 'on', {label}).get(view + (style,))
            if not b or not p:
                line.append('-')
                continue
            found = True
            df = med([s['frame_ms'] for s in b]) - med([s['frame_ms'] for s in p])
            dg = med([gpu(s['passes']) for s in b]) - med([gpu(s['passes']) for s in p])
            line.append(f'{df:.1f} / {dg:.1f}')
        if found:
            print(f'| {view_name(view)} | ' + ' | '.join(line) + ' |')


def probe_deltas(base, probes):
    """Per probe and view, each style's GPU ms saved in the opaque and the transparent pass (baseline median minus
    the probe), and the frame ms saved."""
    print('\n| Probe | View | ' + ' | '.join(STYLE_NAMES[s] for s in STYLES) + ' |')
    print('|---|---|' + '---:|' * len(STYLES))
    for label in sorted({r['label'] for r in probes}):
        for key in ['on'] + sorted({k for r in probes if r['label'] == label for k in r if '=' in k}):
            probe = cells(probes, key, {label})
            for view in VIEWS:
                line = []
                for style in STYLES:
                    b = base.get(view + (style,)) if key == 'on' else cells(probes, 'on', {label}).get(view + (style,))
                    p = probe.get(view + (style,))
                    if not b or not p:
                        line.append('-')
                        continue
                    saved = [med([gpu(s['passes'], (n,)) for s in b]) - med([gpu(s['passes'], (n,)) for s in p])
                             for n in ('main_opaque_pass_3d', 'main_transparent_pass_3d')]
                    frame = med([s['frame_ms'] for s in b]) - med([s['frame_ms'] for s in p])
                    line.append(f'{saved[0]:.1f} + {saved[1]:.1f} ({frame:.1f})')
                if any(cell != '-' for cell in line):
                    name = label if key == 'on' else f'{label} {key}'
                    print(f'| {name} | {view_name(view)} | ' + ' | '.join(line) + ' |')


def probe_detail(base, probes):
    """Each probe launch's main passes beside the baseline's: GPU ms and counts (M) of vertices, clipper in and out
    and fragments."""
    keys = ('gpu', 'vert', 'clip in', 'clip out', 'frag')

    def row(samples, p):
        vals = [med([sum(s['passes'].get(p, {}).get(k, [0])) for s in samples]) for k in keys]
        return f'{vals[0]:.2f} ms {vals[1] / 1e6:.2f}/{vals[2] / 1e6:.2f}/{vals[3] / 1e6:.2f}/{vals[4] / 1e6:.2f}'

    print('\n| Probe | View | Style | opaque base -> probe | transparent base -> probe |')
    print('|---|---|---|---|---|')
    for label in sorted({r['label'] for r in probes}):
        for key in ['on'] + sorted({k for r in probes if r['label'] == label for k in r if '=' in k}):
            probe = cells(probes, key, {label})
            for view in VIEWS:
                for style in STYLES:
                    b = base.get(view + (style,)) if key == 'on' else cells(probes, 'on', {label}).get(view + (style,))
                    p = probe.get(view + (style,))
                    if not b or not p:
                        continue
                    cols = [f'{row(b, n)} -> {row(p, n)}' for n in ('main_opaque_pass_3d', 'main_transparent_pass_3d')]
                    name = label if key == 'on' else f'{label} {key}'
                    print(f'| {name} | {view_name(view)} | {STYLE_NAMES[style]} | {cols[0]} | {cols[1]} |')


def main():
    base = cells(load('base.json'))
    probes = load('probes.json')
    what = sys.argv[1:] or ['frame', 'pass', 'geometry', 'probes']
    if 'frame' in what:
        frame_table(base)
    if 'pass' in what:
        print()
        pass_table(base)
    if 'geometry' in what:
        print()
        geometry_table(base)
    if 'probes' in what:
        labels = sorted({row['label'] for row in probes})
        for label in labels:
            keys = sorted({k for row in probes if row['label'] == label for k in row if '=' in k})
            for key in keys or ['on']:
                probe_table(base, probes, label, key)
    if 'deltas' in what:
        probe_deltas(base, probes)
    if 'detail' in what:
        probe_detail(base, probes)


if __name__ == '__main__':
    main()
