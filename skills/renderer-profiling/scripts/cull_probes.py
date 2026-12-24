#!/usr/bin/env python3
"""Probe asset trees in which one surface is not drawn, to split a render pass by surface (diagnostic only, never
committed). Each is a copy of the worktree's dynamapper/assets whose vertex shaders put that surface's vertices on one
point. The mobiles and the light scene's copy of the statics go with the statics: art/main.wesl draws them all.

  cull_probes.py WORKTREE OUT [PROBE ...]     PROBE: base noland noopaque notransparent noshadow noart (default all)

Time each against base, the unpatched copy: frame_profile.py ab ... --variant base BIN OUT/base --variant noland BIN
OUT/noland. An assertion means that the vertex shader's last lines changed: put the new ones in the *_TAIL constants."""
import shutil
import sys
from pathlib import Path

CULL = 'vec4<f32>(0.0, 0.0, 0.0, 1.0)'
ART_TAIL = """    @if(STATIC_PICK)
    out.position = pick_clip(out.position);
    return out;
}

// One tap of the sprite's page"""
GROUND_TAIL = """    @if(STATIC_PICK)
    out.position = pick_clip(out.position);
    return out;
}"""
LAND_TAIL = """    out.uv_b.x = max(dot(normalize(Nw), scene.light_direction), 0.0);
  }

  return out;
}"""
OPAQUE = 'sprite_params.pass_mode == PASS_MODE_OPAQUE'
TRANSPARENT = 'sprite_params.pass_mode == PASS_MODE_TRANSPARENT'
# ground.wesl draws in two passes only and does not import the other pass modes.
GROUND_TRANSPARENT = 'sprite_params.pass_mode != PASS_MODE_OPAQUE'
SHADOWS = 'sprite_params.pass_mode == PASS_MODE_SHADOW || sprite_params.pass_mode == PASS_MODE_CLIENT_SHADOW'


def cull(condition, tail):
    return f'    if ({condition}) {{ out.position = {CULL}; }}\n{tail}'


PROBES = {
    'base': [],
    'noland': [('land/main.wesl', LAND_TAIL,
                LAND_TAIL.replace('\n\n  return out;', f'\n  out.position = {CULL};\n  return out;'))],
    'noopaque': [('art/main.wesl', ART_TAIL, cull(OPAQUE, ART_TAIL)),
                 ('art/ground.wesl', GROUND_TAIL, cull(OPAQUE, GROUND_TAIL))],
    'notransparent': [('art/main.wesl', ART_TAIL, cull(TRANSPARENT, ART_TAIL)),
                      ('art/ground.wesl', GROUND_TAIL, cull(GROUND_TRANSPARENT, GROUND_TAIL))],
    'noshadow': [('art/main.wesl', ART_TAIL, cull(SHADOWS, ART_TAIL))],
    'noart': [('art/main.wesl', ART_TAIL, cull('true', ART_TAIL)),
              ('art/ground.wesl', GROUND_TAIL, cull('true', GROUND_TAIL))],
}


def patch(tree, rel, old, new):
    path = tree / 'dynamapper/assets/shaders/world' / rel
    text = path.read_text()
    assert text.count(old) == 1, (rel, old[:40])
    path.write_text(text.replace(old, new))


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    source, out = Path(sys.argv[1]), Path(sys.argv[2])
    for name in sys.argv[3:] or PROBES:
        tree = out / name
        if tree.exists():
            shutil.rmtree(tree)
        shutil.copytree(source / 'dynamapper/assets', tree / 'dynamapper/assets')
        for rel, old, new in PROBES[name]:
            patch(tree, rel, old, new)
        print(name, len(PROBES[name]))


if __name__ == '__main__':
    main()
