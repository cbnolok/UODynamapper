#!/usr/bin/env python3
"""Probe asset trees (diagnostic only, never committed): each a copy of the worktree's dynamapper/assets with one
shader patched. make_trees.py WORKTREE OUT"""
import shutil
import sys
from pathlib import Path

src, out = Path(sys.argv[1]), Path(sys.argv[2])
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
ART_FRAG = "fn fragment(in: ArtVertexOutput) -> ArtFragmentOutput { return shade_fragment(in, 0u); }"
GROUND_FRAG = "fn fragment(in: GroundVertexOutput) -> GroundFragmentOutput { return shade_fragment(in, 0u); }"
DISCARD = '{ if (in.uv.x > -1e30) { discard; } return'


# The batch mesh's vertex buffer unread: the corner and the quad's index come from the vertex index instead, as
# bevy_pbr's morph targets take theirs (`vertex.index - first_vertex_index`). Same values, so the same image.
VERTEX_HEAD = """(vertex: Vertex) -> {out} {{
    // The batch's first instance rides in its tag, the quad's index within the batch in uv_b.x
    // (`ArtBatchMeshes`, statics_draw.rs).
    let instance_index = get_tag(vertex.instance_index) + u32(vertex.uv_b.x + 0.5);"""
VERTEX_ID_HEAD = """(vertex: Vertex, @builtin(vertex_index) vertex_id: u32) -> {out} {{
    let local_vertex = vertex_id - mesh[vertex.instance_index].first_vertex_index;
    let instance_index = get_tag(vertex.instance_index) + (local_vertex >> 2u);"""
VERTEX_CORNER = 'let corner = vec2<f32>(vertex.position.x, vertex.position.z);'
VERTEX_ID_CORNER = 'let corner = vec2<f32>(f32(local_vertex & 1u), f32((local_vertex >> 1u) & 1u));'
GET_TAG = '    mesh_functions::get_tag,\n'


def vertex_id(out):
    return [(VERTEX_HEAD.format(out=out), VERTEX_ID_HEAD.format(out=out)), (VERTEX_CORNER, VERTEX_ID_CORNER),
            (GET_TAG, GET_TAG + '    mesh_bindings::mesh,\n')]


def cull(condition, tail):
    _, _, rest = tail.partition('    @if(STATIC_PICK)')
    return f'    if ({condition}) {{ out.position = {CULL}; }}\n    @if(STATIC_PICK)' + rest


def patch(tree, rel, old, new):
    path = tree / 'dynamapper/assets/shaders/world' / rel
    text = path.read_text()
    assert text.count(old) == 1, (rel, old[:40])
    path.write_text(text.replace(old, new))


OPAQUE = 'sprite_params.pass_mode == PASS_MODE_OPAQUE'
TRANSPARENT = 'sprite_params.pass_mode == PASS_MODE_TRANSPARENT'
SHADOWS = 'sprite_params.pass_mode == PASS_MODE_SHADOW || sprite_params.pass_mode == PASS_MODE_CLIENT_SHADOW'
PROBES = {
    'base': [],
    'noland': [('land/main.wesl', LAND_TAIL,
                LAND_TAIL.replace('\n\n  return out;', f'\n  out.position = {CULL};\n  return out;'))],
    'noopaque': [('art/main.wesl', ART_TAIL, cull(OPAQUE, ART_TAIL)),
                 ('art/ground.wesl', GROUND_TAIL, cull(OPAQUE, GROUND_TAIL))],
    'notransparent': [('art/main.wesl', ART_TAIL, cull(TRANSPARENT, ART_TAIL)),
                      ('art/ground.wesl', GROUND_TAIL, cull(TRANSPARENT, GROUND_TAIL))],
    'noshadow': [('art/main.wesl', ART_TAIL, cull(SHADOWS, ART_TAIL))],
    'noart': [('art/main.wesl', ART_TAIL, cull('true', ART_TAIL)),
              ('art/ground.wesl', GROUND_TAIL, cull('true', GROUND_TAIL))],
    # Every art vertex output but the position, uv and page constant: the attribute export without its volume.
    'artattrs': [('art/main.wesl', ART_TAIL, ART_TAIL.replace('    @if(STATIC_PICK)', (
        '    out.color = vec4<f32>(1.0); out.logical_view_z = 0.0; out.depth_class = 0u; out.is_wet = 0u;\n'
        '    out.world_pos = vec3<f32>(0.0); out.instance_index = 0u; out.reflection_uv = vec2<f32>(0.0);\n'
        '    out.client_grunge_uv = vec2<f32>(0.0); out.local_light_rgba = vec4<f32>(0.0);\n'
        '    out.shadow_ground_xz = vec2<f32>(0.0);\n    @if(STATIC_PICK)'), 1))],
    # A billboard wholly off screen collapses onto a point inside the view: the clipper then passes its two triangles,
    # so its "clip out" count grows by the off-screen triangles the base drops.
    'offscreen': [('art/main.wesl', ART_TAIL, ART_TAIL.replace('    @if(STATIC_PICK)', (
        '    if (inst.flat_quad == 0u && sprite_params.pass_mode != PASS_MODE_SHADOW) {\n'
        '        var below = vec2<bool>(true); var above = vec2<bool>(true);\n'
        '        for (var c = 0u; c < 4u; c++) {\n'
        '            let cc = vec2<f32>(f32(c & 1u), f32(c >> 1u));\n'
        '            let l = mix(inst.local_min, inst.local_max, vec2<f32>(cc.x, 1.0 - cc.y));\n'
        '            let p = camera_relative_world_to_clip(vec3<f32>(inst.world_x, inst.world_y, inst.world_z),\n'
        '                vec3<f32>(l.x * BILLBOARD_RIGHT_XZ.x, l.y, l.x * BILLBOARD_RIGHT_XZ.y));\n'
        '            let ndc = p.xy / p.w;\n'
        '            below = below & (ndc < vec2<f32>(-1.0));\n'
        '            above = above & (ndc > vec2<f32>(1.0));\n'
        '        }\n'
        '        if (any(below) || any(above)) { out.position = vec4<f32>(0.0, 0.0, 0.5, 1.0); }\n'
        '    }\n    @if(STATIC_PICK)'), 1))],
    'artdiscard': [('art/main.wesl', ART_FRAG, ART_FRAG.replace('{ return', DISCARD)),
                   ('art/ground.wesl', GROUND_FRAG, GROUND_FRAG.replace('{ return', DISCARD))],
    'vertexid': [('art/main.wesl', old, new) for old, new in vertex_id('ArtVertexOutput')]
                + [('art/ground.wesl', old, new) for old, new in vertex_id('GroundVertexOutput')],
}
for name, patches in PROBES.items():
    if len(sys.argv) > 3 and name not in sys.argv[3:]:
        continue
    tree = out / name
    if tree.exists():
        shutil.rmtree(tree)
    shutil.copytree(src / 'dynamapper/assets', tree / 'dynamapper/assets')
    for rel, old, new in patches:
        patch(tree, rel, old, new)
    print(name, len(patches))
