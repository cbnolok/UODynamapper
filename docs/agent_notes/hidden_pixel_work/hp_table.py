#!/usr/bin/env python3
"""The wasted-work table from base.json and the marker diff (hp_analyse.py markers --out markers.json)."""
import json
import sys

OPAQUE = 'render/main_opaque_pass_3d/'
TRANSPARENT = 'render/main_transparent_pass_3d/'
FRAG = 'fragment_shader_invocations'
VERT = 'vertex_shader_invocations'
GPU = 'elapsed_gpu'


def main(base_path, markers_path):
    base = {(r['scene'], r['style']): r for r in json.load(open(base_path))}
    markers = {(m['scene'], m['style']): m for m in json.load(open(markers_path))}
    print('| Scene | Style | Frame ms | Land ms | Masked art ms | Transparent ms | Land frags M | Land visible M '
          '| Hidden land % | of which under statics % | Land ms wasted | Art frags M (opaque+transparent) '
          '| Art visible M | Art frags per visible px |')
    print('|' + '---|' * 14)
    out = []
    for key, r in base.items():
        on, off = r['on']['diag'], r.get('off', {}).get('diag', {})
        m = markers.get(key, {})
        land_inv = off.get(OPAQUE + FRAG)
        land_ms = off.get(OPAQUE + GPU)
        art_op_inv = on.get(OPAQUE + FRAG, 0) - (land_inv or 0)
        art_op_ms = on.get(OPAQUE + GPU, 0) - (land_ms or 0)
        tr_inv = on.get(TRANSPARENT + FRAG, 0)
        tr_ms = on.get(TRANSPARENT + GPU, 0)
        vis_on = (m.get('visible_on') or {}).get('land')
        vis_off = (m.get('visible_off') or {}).get('changed')
        vis_art = (m.get('visible_on') or {}).get('art')
        hidden = 1 - vis_on / land_inv if land_inv and vis_on is not None else None
        under = (vis_off - vis_on) / land_inv if land_inv and vis_on is not None and vis_off is not None else None
        wasted = land_ms * hidden if hidden is not None and land_ms else None
        art_ratio = (art_op_inv + tr_inv) / vis_art if vis_art else None
        row = dict(scene=key[0], style=key[1], frame=r['on']['frame_ms'], land_ms=land_ms, art_op_ms=art_op_ms,
                   tr_ms=tr_ms, land_inv=land_inv, vis_on=vis_on, vis_off=vis_off, hidden=hidden, under=under,
                   wasted=wasted, art_inv=art_op_inv + tr_inv, art_op_inv=art_op_inv, tr_inv=tr_inv,
                   vis_art=vis_art, art_ratio=art_ratio)
        out.append(row)

        def f(v, fmt='{:.2f}'):
            return '-' if v is None else fmt.format(v)
        print(f"| {key[0]} | {key[1]} | {f(row['frame'])} | {f(land_ms)} | {f(art_op_ms)} | {f(tr_ms)} "
              f"| {f(land_inv and land_inv / 1e6)} | {f(vis_on and vis_on / 1e6)} | {f(hidden and hidden * 100, '{:.0f}')} "
              f"| {f(under and under * 100, '{:.0f}')} | {f(wasted)} | {f(row['art_inv'] / 1e6)} "
              f"| {f(vis_art and vis_art / 1e6)} | {f(art_ratio, '{:.1f}')} |")
    json.dump(out, open(base_path.replace('.json', '.table.json'), 'w'), indent=1)


if __name__ == '__main__':
    main(sys.argv[1], sys.argv[2])
