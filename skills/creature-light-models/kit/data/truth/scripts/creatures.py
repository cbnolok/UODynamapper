"""The bodies of the truth set: geometry, rig, paint and poses. Runs inside Blender. One unit = one texel of the finished frame.
Every body faces -Y (towards the viewer of facing 3), its left is +X, the ground is z = 0. All paint is linear."""
import bpy, glob, math, os
import numpy as np
from mathutils import Matrix, Vector, Euler

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DL, BUILD = ROOT + '/dl', ROOT + '/build'
STEPS = 8            # frames of a walk
STANDS = 2


# ---------- noise and small maths
def lattice(seed, n=32):
    return np.random.default_rng(seed).uniform(-1, 1, (n, n, n))


def noise(P, scale, seed):
    """Smooth value noise, about -1..1; scale = size of a blob in units (one number or three)."""
    L = lattice(seed); n = L.shape[0]; q = P / np.asarray(scale, float) + 100.37
    i = np.floor(q).astype(int); f = q - i; f = f * f * (3 - 2 * f); r = 0.
    for a in (0, 1):
        for b in (0, 1):
            for c in (0, 1):
                w = (f[:, 0] if a else 1 - f[:, 0]) * (f[:, 1] if b else 1 - f[:, 1]) * (f[:, 2] if c else 1 - f[:, 2])
                r = r + w * L[(i[:, 0] + a) % n, (i[:, 1] + b) % n, (i[:, 2] + c) % n]
    return r


def fbm(P, scale, seed, octaves=3):
    return sum(noise(P, np.asarray(scale, float) / 2 ** k, seed + k) / 2 ** k for k in range(octaves)) / 1.4


def ss(a, b, x):
    t = np.clip((x - a) / (b - a), 0, 1); return t * t * (3 - 2 * t)


def mix(a, b, w):
    w = np.asarray(w)[..., None]; return np.asarray(a) * (1 - w) + np.asarray(b) * w


# ---------- meshes
def coords(o):
    a = np.empty(len(o.data.vertices) * 3, np.float32); o.data.vertices.foreach_get('co', a); return a.reshape(-1, 3).astype(float)


def set_coords(o, P):
    o.data.vertices.foreach_set('co', P.astype(np.float32).ravel()); o.data.update()


def vnormals(o):
    a = np.empty(len(o.data.vertices) * 3, np.float32); o.data.vertices.foreach_get('normal', a); return a.reshape(-1, 3).astype(float)


def attr(o, name, V):
    """A colour (n, 3) or a value (n,) per vertex."""
    V = np.asarray(V, float); a = o.data.attributes.get(name)
    if a: o.data.attributes.remove(a)
    if V.ndim == 2:
        a = o.data.attributes.new(name, 'FLOAT_COLOR', 'POINT'); a.data.foreach_set('color', np.concatenate((V, np.ones((len(V), 1))), 1).astype(np.float32).ravel())
    else:
        a = o.data.attributes.new(name, 'FLOAT', 'POINT'); a.data.foreach_set('value', V.astype(np.float32))


def active(o):
    bpy.ops.object.select_all(action='DESELECT'); o.select_set(True); bpy.context.view_layer.objects.active = o


def bake(o, M):
    """The object's own matrix and M go into the vertices."""
    A = np.array(M @ o.matrix_world); P = coords(o) @ A[:3, :3].T + A[:3, 3]; o.parent = None; o.matrix_world = Matrix(); set_coords(o, P)


def smooth_shade(o):
    o.data.polygons.foreach_set('use_smooth', np.ones(len(o.data.polygons), bool))
    for n in ('sharp_edge', 'sharp_face'):
        a = o.data.attributes.get(n)
        if a: o.data.attributes.remove(a)
    if o.data.has_custom_normals:
        active(o); bpy.ops.mesh.customdata_custom_splitnormals_clear()
    o.data.update()


def subdivide(o, levels, simple=False):
    m = o.modifiers.new('sub', 'SUBSURF'); m.levels = m.render_levels = levels; m.subdivision_type = 'SIMPLE' if simple else 'CATMULL_CLARK'
    active(o)
    while o.modifiers.find('sub') > 0: bpy.ops.object.modifier_move_up(modifier='sub')
    bpy.ops.object.modifier_apply(modifier='sub')


def displace(o, d):
    set_coords(o, coords(o) + vnormals(o) * np.asarray(d)[:, None])


def grid_mesh(name, P, closed=True):
    """A tube or sheet from an (rows, columns, 3) array."""
    r, c, _ = P.shape; F = []
    for i in range(r - 1):
        for j in range(c if closed else c - 1):
            k = (j + 1) % c; F.append((i * c + j, i * c + k, (i + 1) * c + k, (i + 1) * c + j))
    m = bpy.data.meshes.new(name); m.from_pydata(P.reshape(-1, 3).tolist(), [], F); m.update()
    o = bpy.data.objects.new(name, m); bpy.context.scene.collection.objects.link(o); smooth_shade(o); return o


# ---------- rig
def armature(joints):
    """joints: {bone: (head, tail, parent)}"""
    a = bpy.data.armatures.new('rig'); o = bpy.data.objects.new('rig', a); bpy.context.scene.collection.objects.link(o); active(o); bpy.ops.object.mode_set(mode='EDIT')
    for n, (h, t, p) in joints.items():
        b = a.edit_bones.new(n); b.head, b.tail = h, t; b.use_deform = True
        if p: b.parent = a.edit_bones[p]
    bpy.ops.object.mode_set(mode='OBJECT'); return o


def groups(o):
    """(vertices, groups) weight matrix"""
    W = np.zeros((len(o.data.vertices), len(o.vertex_groups)))
    for v in o.data.vertices:
        for g in v.groups: W[v.index, g.group] = g.weight
    return W


def bind(o, rig, rigid=None):
    """Blender's heat weights; where they fail or leave vertices out, the inverse distance to the bones."""
    if rigid:
        o.vertex_groups.new(name=rigid).add(range(len(o.data.vertices)), 1., 'REPLACE')
        o.parent = rig; o.modifiers.new('arm', 'ARMATURE').object = rig; return
    bpy.ops.object.select_all(action='DESELECT'); o.select_set(True); rig.select_set(True); bpy.context.view_layer.objects.active = rig
    try: bpy.ops.object.parent_set(type='ARMATURE_AUTO')
    except RuntimeError as e: print('heat weights:', e)
    W = groups(o) if o.vertex_groups else np.zeros((len(o.data.vertices), 1)); bad = np.nonzero(W.sum(1) < 0.05)[0]
    print('bind', o.name, len(W), 'vertices, without heat weights', len(bad))
    if len(bad):
        P = coords(o)[bad]; D = []
        for b in rig.data.bones:
            a, c = np.array(b.head_local), np.array(b.tail_local); t = np.clip(((P - a) @ (c - a)) / max((c - a) @ (c - a), 1e-9), 0, 1); D.append(np.linalg.norm(P - a - t[:, None] * (c - a), axis=1))
        D = np.array(D).T; w = 1 / np.maximum(D, 0.2) ** 6; w /= w.sum(1, keepdims=True)
        for j, b in enumerate(rig.data.bones):
            g = o.vertex_groups.get(b.name) or o.vertex_groups.new(name=b.name)
            for i, x in zip(bad, w[:, j]):
                if x > 0.02: g.add([int(i)], float(x), 'REPLACE')
        if not any(m.type == 'ARMATURE' for m in o.modifiers): o.parent = rig; o.modifiers.new('arm', 'ARMATURE').object = rig


def bind_groups(o, rig, W):
    """W: {bone: weight per vertex}"""
    for n, w in W.items():
        g = o.vertex_groups.new(name=n)
        for i in np.nonzero(w > 0.01)[0]: g.add([int(i)], float(w[i]), 'REPLACE')
    o.parent = rig; o.modifiers.new('arm', 'ARMATURE').object = rig


def pose(rig, rot, root=(0, 0, 0), roots=()):
    """rot: {bone: (rx, ry, rz) degrees about the world's axes at the bone's head, carried along by its parents}. root moves the bones without a parent."""
    A = rig.matrix_world.copy(); Ai = A.inverted(); D, M = {}, {}
    def visit(b):
        h = A @ b.head_local; R = Euler([math.radians(q) for q in rot.get(b.name, (0, 0, 0))], 'XYZ').to_matrix().to_4x4()
        T = Matrix.Translation(h) @ R @ Matrix.Translation(-h)
        up = D[b.parent.name] if b.parent else Matrix.Translation(root)
        D[b.name] = up @ T; M[b.name] = Ai @ D[b.name] @ A @ b.matrix_local
        loc = (b.parent.matrix_local.inverted() @ b.matrix_local) if b.parent else b.matrix_local
        rig.pose.bones[b.name].matrix_basis = loc.inverted() @ ((M[b.parent.name].inverted() if b.parent else Matrix()) @ M[b.name])
        for c in b.children: visit(c)
    for b in rig.data.bones:
        if b.parent is None: visit(b)


# ---------- material: the light passes hold the matte light in red and the gloss in green (both of a white body); the paint is an output of its own
def material(name, image=None, tint=(1, 1, 1), gloss=0.4, normal_map=None, bump=1.0):
    m = bpy.data.materials.new(name); m.use_nodes = True; t = m.node_tree; t.nodes.clear(); N, L = t.nodes.new, t.links.new
    dif, glo, add, out = N('ShaderNodeBsdfDiffuse'), N('ShaderNodeBsdfAnisotropic'), N('ShaderNodeAddShader'), N('ShaderNodeOutputMaterial')
    dif.inputs['Color'].default_value = (1, 0, 0, 1); glo.inputs['Color'].default_value = (0, 1, 0, 1); glo.inputs['Roughness'].default_value = gloss
    L(dif.outputs[0], add.inputs[0]); L(glo.outputs[0], add.inputs[1]); L(add.outputs[0], out.inputs['Surface'])
    geo = N('ShaderNodeNewGeometry'); n = geo.outputs['Normal']
    if normal_map:
        i = N('ShaderNodeTexImage'); i.image = bpy.data.images.load(normal_map); i.image.colorspace_settings.name = 'Non-Color'
        q = N('ShaderNodeNormalMap'); q.inputs['Strength'].default_value = bump; L(i.outputs[0], q.inputs['Color']); n = q.outputs[0]; L(n, dif.inputs['Normal']); L(n, glo.inputs['Normal'])
    def aov(name, sock, kind):
        a = N('ShaderNodeOutputAOV'); a.aov_name = name; L(sock, a.inputs[kind])
    at = N('ShaderNodeAttribute'); at.attribute_name = 'paint'; p = at.outputs['Color']
    if image:
        i = N('ShaderNodeTexImage'); i.image = bpy.data.images.load(image) if isinstance(image, str) else image; i.interpolation = 'Linear'
        x = N('ShaderNodeMix'); x.data_type = 'RGBA'; x.blend_type = 'MULTIPLY'; x.inputs[0].default_value = 1; L(i.outputs['Color'], x.inputs[6]); L(p, x.inputs[7]); p = x.outputs[2]
    aov('paint', p, 'Color')
    v = N('ShaderNodeVectorMath'); v.operation = 'MULTIPLY_ADD'; v.inputs[1].default_value = (1, 1, 1); L(n, v.inputs[0]); aov('nrm', v.outputs[0], 'Color')
    s = N('ShaderNodeAttribute'); s.attribute_name = 'shine'; aov('shine', s.outputs['Fac'], 'Value')
    return m


def dress(o, m):
    o.data.materials.clear(); o.data.materials.append(m); o.data.polygons.foreach_set('material_index', np.zeros(len(o.data.polygons), np.int32))


# ---------- gaits
def biped_walk(k, thigh=26, knee=48, arm=22, lean=0):
    p = 2 * math.pi * k / STEPS; r = {}
    for s, q in (('L', p), ('R', p + math.pi)):
        t = -thigh * math.cos(q) - 3; f = 7 + knee * max(0., -math.sin(q + 0.45)); r['thigh' + s] = (t, 0, 0); r['shin' + s] = (f, 0, 0)
        r['foot' + s] = (-(t + f) * 0.75 + 14 * max(0., -math.cos(q)) * max(0., 1 - f / 30), 0, 0)
        r['uparm' + s] = (arm * math.cos(q), 0, 0); r['loarm' + s] = (-16 - 12 * (1 - math.cos(q)) / 2, 0, 0)
    r['pelvis'] = (0, 0, 5 * math.cos(p)); r['spine'] = (lean, 0, -5 * math.cos(p)); r['chest'] = (lean, 0, -5 * math.cos(p)); r['neck'] = (-lean, 0, 3 * math.cos(p)); r['head'] = (-lean * 0.8, 0, 2 * math.cos(p))
    return r


def quad_walk(k, off, front=17, hind=17, knee=34, hock=26):
    """Lateral walk: left hind, left front, right hind, right front. off: each leg's neutral angle against the rest pose."""
    r = {}
    for n, ph, A, B in (('HL', 0, hind, hock), ('FL', .25, front, knee), ('HR', .5, hind, hock), ('FR', .75, front, knee)):
        q = 2 * math.pi * (k / STEPS + ph); t = -A * math.cos(q) + off[n]; f = B * max(0., -math.sin(q + 0.4)); r['up' + n] = (t, 0, 0); r['lo' + n] = (f - off[n] * 0.3, 0, 0); r['ft' + n] = (0.5 * f - 0.4 * (t - off[n]), 0, 0)
    return r


# ---------- the bodies. Each returns dict(meshes, rig, pose(action, k) -> (rot, root), light: exposure and shine)
def scan(name, turn, length):
    bpy.ops.wm.obj_import(filepath=f'{DL}/gso-{name}/x/meshes/model.obj', up_axis='Z', forward_axis='Y'); o = [q for q in bpy.context.selected_objects if q.type == 'MESH'][0]; o.name = 'body'
    P = coords(o) @ np.array(Matrix.Rotation(math.radians(turn), 3, 'Z')).T; lo, hi = P.min(0), P.max(0)
    s = length / (hi - lo).max(); o.matrix_world = Matrix(); set_coords(o, (P - [(lo[0] + hi[0]) / 2, (lo[1] + hi[1]) / 2, lo[2]]) * s)
    active(o); bpy.ops.object.mode_set(mode='EDIT'); bpy.ops.mesh.select_all(action='SELECT'); bpy.ops.mesh.remove_doubles(threshold=1e-4 * length); bpy.ops.object.mode_set(mode='OBJECT'); smooth_shade(o)
    return o, f'{DL}/gso-{name}/x/materials/textures/texture.png'


def legs(d, s):
    """{'FL': (top, knee, ankle, toe)} -> bones hanging on 'body'"""
    J = {}
    for n, q in d.items():
        q = [Vector(x) * s for x in q]; J['up' + n] = (q[0], q[1], 'body'); J['lo' + n] = (q[1], q[2], 'up' + n); J['ft' + n] = (q[2], q[3], 'lo' + n)
    return J


def chain(names, pts, parent, s):
    J = {}
    for i, n in enumerate(names): J[n] = (Vector(pts[i]) * s, Vector(pts[i + 1]) * s, parent); parent = n
    return J


def finish_scan(o, tex, amount, grain, seed, shine, gloss=0.4, levels=1, tint=(1, 1, 1), mottled=0.0, strands=None, speck=0.0):
    subdivide(o, levels); P = coords(o); g = grain if strands is None else np.asarray(strands) * grain
    displace(o, amount * (0.65 * fbm(P, g, seed) + 0.35 * noise(P, grain * 3.1, seed + 9))); c = np.ones((len(P), 3)) * np.asarray(tint)
    c = c * np.exp(mottled * fbm(P, grain * 1.7, seed + 20) + speck * noise(P, 1.9 if strands is None else np.asarray(strands) * 1.8, seed + 30))[:, None]
    attr(o, 'paint', c); attr(o, 'shine', shine(P) if callable(shine) else np.full(len(P), float(shine))); dress(o, material(o.name, tex, gloss=gloss)); smooth_shade(o)


def bull():
    L = 104.; s = L / 100; o, tex = scan('Schleich_Hereford_Bull', 0, L)
    J = {'body': (Vector((0, 38, 42)) * s, Vector((0, -18, 42)) * s, None)}
    J |= chain(['neck', 'head'], [(0, -20, 44), (-1, -33, 50), (-6, -49, 43)], 'body', s) | chain(['tail1', 'tail2'], [(-4, 45, 48), (-6, 48.5, 38), (-8, 44, 24)], 'body', s)
    J |= legs({'FL': ((9, -15, 30), (10.5, -15, 14), (10.8, -18, 5), (11.2, -21, 1)), 'FR': ((-7, -14, 30), (-5.8, -11.6, 14), (-5.8, -9.8, 5), (-6.1, -13, 1)),
               'HL': ((8, 34, 32), (5.7, 40.3, 14), (6.5, 38.6, 5), (6.9, 35, 1)), 'HR': ((-9, 32, 32), (-9.8, 32, 14), (-10.3, 23.7, 5), (-10.4, 20, 1))}, s)
    rig = armature(J); bind(o, rig); finish_scan(o, tex, 0.85, 3.0, 11, 0.08, strands=(.7, 1.6, 1.3), mottled=0.18, speck=.40)
    off = dict(FL=7, FR=-4, HL=-2, HR=13)
    def ps(a, k):
        if a == 'walk':
            r = quad_walk(k, off, 15, 15, 30, 20); c = math.cos(4 * math.pi * k / STEPS + .6); r['neck'] = (3 * c, 0, 4); r['head'] = (3 * c, 0, 10); r['tail1'] = (0, 14 * math.cos(2 * math.pi * k / STEPS), 0); r['tail2'] = (0, 14 * math.cos(2 * math.pi * k / STEPS - 1), 0)
            r['body'] = (0, 1.5 * math.cos(2 * math.pi * k / STEPS), 0); return r
        r = {u + n: ((off[n] if u == 'up' else -off[n] * 0.4), 0, 0) for n in off for u in ('up', 'lo')}; r['neck'] = (16 + 3 * k, 0, 6); r['head'] = (12, 0, 8 - 4 * k); r['tail1'] = (0, -8 + 12 * k, 0); return r
    return dict(meshes=[o], rig=rig, pose=ps)


def pinto():
    L = 108.; s = L / 100; o, tex = scan('Breyer_Horse_Of_The_Year_2015', 90, L)
    J = {'body': (Vector((-1, 24, 44)) * s, Vector((-1, -16, 44)) * s, None)}
    J |= chain(['neck1', 'neck2', 'head'], [(0, -18, 46), (2, -30, 56), (5, -39, 62), (8.5, -45, 45)], 'body', s) | chain(['tail1', 'tail2', 'tail3'], [(0, 28, 48), (1.6, 37, 36), (5.5, 43, 22), (9, 47, 15)], 'body', s)
    J |= legs({'FL': ((3.8, -20, 36), (3.3, -15.5, 22), (3.4, -13.1, 8), (4.4, -17, 1)), 'FR': ((-6.5, -24, 36), (-5.8, -30.5, 22), (-4.8, -35.6, 8), (-4.6, -36.5, 1)),
               'HL': ((4.5, 18, 38), (2.2, 20.6, 21), (4.5, 14.6, 8), (4.9, 13, 1)), 'HR': ((-8, 20, 38), (-8.4, 26.8, 21), (-7.9, 30.4, 8), (-7.2, 27, 1))}, s)
    rig = armature(J); bind(o, rig); finish_scan(o, tex, 0.70, 3.0, 23, 0.16, gloss=0.40, strands=(1, 1.4, 1), mottled=0.16, speck=.38)
    off = dict(FL=-9, FR=19, HL=9, HR=-9)
    def ps(a, k):
        w = 2 * math.pi * k / STEPS
        if a == 'walk':
            r = quad_walk(k, off, 19, 18, 42, 28); c = math.cos(2 * w + .6); r['neck1'] = (4 * c - 4, 0, 3); r['head'] = (3 * c, 0, 4); r['tail1'] = (-4, 10 * math.cos(w), 0); r['tail2'] = (0, 10 * math.cos(w - 1), 0); r['tail3'] = (0, 8 * math.cos(w - 2), 0); r['body'] = (0, 1.5 * math.cos(w), 0); return r
        r = {u + n: ((off[n] if u == 'up' else -off[n] * 0.5), 0, 0) for n in off for u in ('up', 'lo')}; r['neck1'] = (6 + 2 * k, 0, 8 - 4 * k); r['neck2'] = (4, 0, 4); r['tail1'] = (0, -6 + 10 * k, 0); return r
    return dict(meshes=[o], rig=rig, pose=ps)


def hydra():
    L = 188.; s = L / 100; o, tex = scan('Animal_Planet_Foam_2Headed_Dragon', 0, L)
    J = {'body': (Vector((0, 16, 18)) * s, Vector((0, -13, 19)) * s, None)}
    J |= chain(['neckL1', 'neckL2', 'headL'], [(2.5, -16, 23), (5, -23, 30), (6.5, -30, 40), (9, -46, 38)], 'body', s) | chain(['neckR1', 'neckR2', 'headR'], [(-2.5, -16, 23), (-5, -25, 29), (-5, -33, 37), (-8.5, -49, 34)], 'body', s)
    J |= chain(['tail1', 'tail2', 'tail3', 'tail4'], [(0, 18, 16), (1, 26, 11.5), (0, 34, 7), (-4, 41, 5.5), (-13.5, 49.5, 8)], 'body', s)
    J |= {'wingL1': (Vector((4.5, 0, 24)) * s, Vector((8.5, -1, 31)) * s, 'body'), 'wingL2': (Vector((8.5, -1, 31)) * s, Vector((11, 1, 39)) * s, 'wingL1'), 'wingR1': (Vector((-4.5, 0, 24)) * s, Vector((-8.5, -1, 31)) * s, 'body'), 'wingR2': (Vector((-8.5, -1, 31)) * s, Vector((-11, 1, 39)) * s, 'wingR1')}
    J |= legs({'FL': ((6.5, -10, 14), (7.4, -11.5, 9), (7.7, -12.5, 4.5), (9.3, -20, 1)), 'FR': ((-6, -10, 14), (-6.3, -11.5, 9), (-6.4, -13.4, 4.5), (-6.5, -21, 1)),
               'HL': ((6.5, 14, 15), (6.8, 13.6, 9), (8.1, 12.7, 4.5), (9.4, 7, 1)), 'HR': ((-6.5, 13, 15), (-6.7, 12.4, 9), (-7.6, 10.3, 4.5), (-9.3, 5, 1))}, s)
    rig = armature(J); bind(o, rig); finish_scan(o, tex, 0.7, 3.4, 37, 0.35, gloss=0.35, tint=(1.35, 1.25, 1.15), mottled=0.12)
    def ps(a, k):
        w = 2 * math.pi * k / STEPS; r = {}
        if a == 'walk':
            r = quad_walk(k, dict(FL=0, FR=0, HL=0, HR=0), 20, 20, 26, 22); f = 10 * math.cos(w); sw = 9
        else:
            f = -6 + 5 * k; sw = 0; w = 0.8 * k
        r['wingL1'] = (0, 24 + f, 0); r['wingR1'] = (0, -24 - f, 0); r['wingL2'] = (0, 22 + f, 0); r['wingR2'] = (0, -22 - f, 0)
        for i in range(4): r[f'tail{i + 1}'] = (0, 0, sw * math.cos(w - 0.9 * i) + (4 if i > 1 else 0))
        r['neckL1'] = (5 * math.sin(w), 0, 5 * math.cos(w) + 5); r['neckL2'] = (4 * math.sin(w), 0, 4 * math.cos(w)); r['headL'] = (6, 0, -6 * math.cos(w)); r['neckR1'] = (-5 * math.sin(w), 0, 5 * math.cos(w) - 5); r['neckR2'] = (-4 * math.sin(w), 0, 4 * math.cos(w)); r['headR'] = (2, 0, -6 * math.cos(w)); return r
    return dict(meshes=[o], rig=rig, pose=ps)


def tyrant():
    L = 152.; s = L / 100; o, tex = scan('Dino_3', 90, L)
    J = {'body': (Vector((-.5, 6, 30)) * s, Vector((0, -20, 32)) * s, None)}
    J |= chain(['neck', 'head'], [(0, -21, 34), (-2, -32, 37), (-9, -49, 33)], 'body', s) | chain(['tail1', 'tail2', 'tail3', 'tail4'], [(0, 9, 31), (1.5, 19, 32), (2, 29, 32), (1, 39, 36), (-3, 49.5, 42)], 'body', s)
    for n, q in {'L': ((5, -2, 28), (6, -10.5, 18), (4.6, -6.8, 8.5), (5.2, -18, 1)), 'R': ((-5, 0, 28), (-5, 8, 18), (-3, 15.7, 8.5), (-4.6, 9, 1))}.items():
        q = [Vector(x) * s for x in q]; J |= {'thigh' + n: (q[0], q[1], 'body'), 'shin' + n: (q[1], q[2], 'thigh' + n), 'foot' + n: (q[2], q[3], 'shin' + n)}
    rig = armature(J); bind(o, rig); finish_scan(o, tex, 0.65, 3.0, 41, 0.30, gloss=0.42, tint=(2.0, 2.0, 1.9), mottled=0.12)
    def ps(a, k):
        w = 2 * math.pi * k / STEPS; r = {}
        for n, q, off in (('L', w, 6), ('R', w + math.pi, -24)):
            if a == 'walk': t = -24 * math.cos(q); f = 34 * max(0., -math.sin(q + 0.4))
            else: t = 6 if n == 'R' else -4; f = 0
            r['thigh' + n] = (t + off, 0, 0); r['shin' + n] = (f + (6 if n == 'R' else 0), 0, 0); r['foot' + n] = (-(t + f) * 0.7 + (12 if n == 'R' else 0), 0, 0)
        z = 7 * math.cos(w) if a == 'walk' else 3 * k
        for i in range(4): r[f'tail{i + 1}'] = (-2, 0, z * math.cos(0.7 * i) - (3 if a == 'walk' else 6))
        r['neck'] = (-3 + 2 * math.cos(2 * w), 0, z * .6); r['head'] = (4, 0, z * .5 + 6); r['body'] = (-2, 0, -z * .35); return r
    return dict(meshes=[o], rig=rig, pose=ps, feet='foot')


# ---------- people made from Blender's CC0 base meshes
def human(which, height, level):
    """The base mesh with its sculpted detail; feet on the ground, height units high. Also the eyes."""
    f = glob.glob(DL + '/blender-human/x/*/*.blend')[0]; names = [which, which + '.eye.L', which + '.eye.R']
    with bpy.data.libraries.load(f, link=False) as (src, dst): dst.objects = [n for n in names if n in src.objects]
    out = []
    for o in dst.objects:
        for m in o.modifiers:
            if m.type == 'MULTIRES': m.levels = min(level, m.total_levels)
            else: m.show_viewport = False
        bpy.context.scene.collection.objects.link(o)
    bpy.context.view_layer.update(); dg = bpy.context.evaluated_depsgraph_get()
    x0 = dst.objects[0].matrix_world.translation.x
    for o in dst.objects:
        m = bpy.data.meshes.new_from_object(o.evaluated_get(dg)); n = bpy.data.objects.new(o.name + '.b', m); bpy.context.scene.collection.objects.link(n); M = np.array(o.matrix_world); P = coords(n) @ M[:3, :3].T + M[:3, 3]; P[:, 0] -= x0; out.append((n, P))
    for o in list(dst.objects): bpy.data.objects.remove(o)
    lo, hi = out[0][1][:, 2].min(), out[0][1][:, 2].max(); s = 100 / (hi - lo)
    for n, P in out:
        P[:, 2] -= lo; set_coords(n, P * s); n.vertex_groups.clear(); n.modifiers.clear(); smooth_shade(n)
        for v in ('sculpt_vertex_colors',): pass
    print(which, [len(n.data.vertices) for n, _ in out]); return [n for n, _ in out]


HUMAN = {'shoulder': (13, 2, 80), 'elbow': (19, 0, 64), 'wrist': (23, -4, 51), 'hand': (24, -6, 43), 'hip': (6, 0, 50), 'knee': (9, -1, 27), 'ankle': (11, 3, 5), 'toe': (13, -6, 1)}


def human_joints(warp, s):
    w = lambda p: Vector(warp(np.array([p], float))[0]) * s
    J = {'pelvis': (w((0, 1, 52)), w((0, 1, 58)), None), 'spine': (w((0, 1, 58)), w((0, 1, 68)), 'pelvis'), 'chest': (w((0, 1, 68)), w((0, 1, 83)), 'spine'), 'neck': (w((0, 1, 83)), w((0, -1, 88)), 'chest'), 'head': (w((0, -1, 88)), w((0, -1, 99)), 'neck')}
    for n, x in (('L', 1), ('R', -1)):
        q = {k: w((v[0] * x, v[1], v[2])) for k, v in HUMAN.items()}
        J |= {'uparm' + n: (q['shoulder'], q['elbow'], 'chest'), 'loarm' + n: (q['elbow'], q['wrist'], 'uparm' + n), 'hand' + n: (q['wrist'], q['hand'], 'loarm' + n),
              'thigh' + n: (q['hip'], q['knee'], 'pelvis'), 'shin' + n: (q['knee'], q['ankle'], 'thigh' + n), 'foot' + n: (q['ankle'], q['toe'], 'shin' + n)}
    return J


def named_weights(o):
    W = groups(o); return lambda *n: sum((W[:, g.index] for g in o.vertex_groups if any(g.name.startswith(x) for x in n)), np.zeros(len(W)))


def ring(P, z, y0, cols, half=1.6, gap=.9):
    """How far the body reaches from (0, y0) in each direction at height z, smoothed around."""
    q = P[np.abs(P[:, 2] - z) < half]; a = np.arctan2(q[:, 1] - y0, q[:, 0]); r = np.hypot(q[:, 0], q[:, 1] - y0); c = np.linspace(0, 2 * np.pi, cols, endpoint=False); out = np.zeros(cols)
    for i, x in enumerate(c):
        d = np.abs((a - x + np.pi) % (2 * np.pi) - np.pi) < .12; out[i] = r[d].max() if d.any() else np.nan
    out = np.where(np.isnan(out), np.nanmean(out), out); return np.mean([np.roll(out, k) for k in range(-3, 4)], 0) + gap


def skirt(name, rig, top, hem, body, r1, folds, amp, y0, seed, rows=18, cols=120):
    r0 = ring(body, top, y0, cols)[None]
    a = np.linspace(0, 2 * np.pi, cols, endpoint=False)[None]; t = np.linspace(0, 1, rows)[:, None]; rng = np.random.default_rng(seed); ph = rng.uniform(0, 6.28, 3)
    f = np.sin(folds * a + ph[0] + 1.2 * np.sin(2 * a + ph[1])) * 0.7 + 0.3 * np.sin(1.9 * folds * a + ph[2]); f = np.round(f * 0) + f
    k = 1 + amp * t * f; u = t ** .8; x = (r0 * (1 - u) + r1[0] * u) * k * np.cos(a); y = (r0 * (1 - u) + r1[1] * u) * k * np.sin(a) + y0
    z = top + (hem - top) * t * (1 + 0.06 * np.sin(3 * a + ph[1])); o = grid_mesh(name, np.stack((x, y, z + 0 * a), 2)); P = coords(o)
    tt = np.clip((top - P[:, 2]) / (top - hem), 0, 1); w = 0.7 * tt; l = ss(-r1[0] * .55, r1[0] * .55, P[:, 0]); bind_groups(o, rig, {'pelvis': 1 - w, 'thighL': w * l, 'thighR': w * (1 - l)}); return o, P, tt


def eyes(ms, rig, warp, s):
    for e in ms:
        P = warp(coords(e)); c = P.mean(0); d = (P - c) / np.linalg.norm(P - c, axis=1, keepdims=True); f = ss(.86, .9, -d[:, 1]); set_coords(e, (c + (P - c)) * s); bind(e, rig, 'head')
        attr(e, 'paint', mix((.6, .56, .5), (.02, .015, .01), f)); attr(e, 'shine', np.full(len(P), .5)); dress(e, material(e.name, gloss=.25))


def stand_human(k, spread=5):
    return {'uparmL': (3 - 2 * k, -spread, 0), 'uparmR': (-2 + 2 * k, spread, 0), 'loarmL': (-14, 0, 0), 'loarmR': (-20, 0, 0), 'thighL': (-6, -2, 0), 'thighR': (5, 2, 0), 'shinL': (7, 0, 0), 'shinR': (4, 0, 0), 'chest': (1.5 * k, 0, 3), 'head': (0, 0, -8 + 6 * k)}


def brute():
    H = 128.; s = H / 100
    ms = human('GEO-body_male_realistic', H, 2); o = ms[0]
    def warp(P):
        P = P.copy(); x, z = P[:, 0].copy(), P[:, 2].copy(); a = np.abs(x); f = 1 + .27 * np.maximum(ss(46, 62, z), ss(13, 16, a)); f = np.where(z > 83, 1.27 - .12 * ss(83, 88, z), f); P[:, 0] = x * f
        P[:, 1] = P[:, 1] * (1 + .12 * ss(50, 62, z)) - 3.0 * ss(80, 92, z); P[:, 2] = np.where(z < 50, z * .80, 40 + (z - 50) * .97); return P
    P0 = coords(o); N = vnormals(o); z = P0[:, 2]; a = np.abs(P0[:, 0]); arm = ss(13, 16, a) * (z < 82); leg = ss(52, 46, z) * (1 - arm); head = ss(83, 87, z); hands = ss(53, 48, z) * arm
    belly = np.exp(-((z - 60) / 10.) ** 2) * np.clip(-N[:, 1], 0, 1) * (1 - arm); back = np.exp(-((z - 77) / 9.) ** 2) * np.clip(N[:, 1], 0, 1) * (1 - arm); foot = ss(8, 4, z)
    P = P0 + N * (0.9 + 1.5 * arm * (1 - .75 * hands) + 1.5 * leg * (1 - .6 * foot) + 6.5 * belly + 2.6 * back - .5 * head)[:, None]
    P = warp(P); P[:, 2] -= P[:, 2].min(); set_coords(o, P * s); rig = armature(human_joints(warp, s)); bind(o, rig); w = named_weights(o)
    rng = np.random.default_rng(5); Q = coords(o); wart = np.zeros(len(Q))
    for i in rng.choice(len(Q), 170, replace=False): wart = np.maximum(wart, np.exp(-((Q - Q[i]) ** 2).sum(1) / (2 * rng.uniform(.5, 1.1) ** 2)))
    wart *= 1 - w('head', 'hand'); displace(o, .85 * wart + .55 * fbm(Q, 5., 3) + .3 * noise(Q, 1.7, 8))
    skin = np.ones((len(P), 3)) * (.50, .20, .055); skin = mix(skin, (.72, .42, .20), .8 * np.clip(belly * 1.2, 0, 1)); skin = skin * np.exp(.22 * fbm(Q, 7., 31) + .34 * noise(Q, (2.0, 2.0, 2.6), 33))[:, None]; skin = mix(skin, (.30, .09, .03), .6 * wart)
    skin = mix(skin, (.66, .30, .14), .5 * w('hand', 'foot')); U = P0; hair = head * ss(2.2, 1.4, np.abs(U[:, 0])) * ss(91, 94, U[:, 2] + .35 * U[:, 1]); skin = mix(skin, (.02, .015, .012), hair)
    band = ss(.35, .55, np.abs(((U[:, 2] + .45 * np.abs(U[:, 0])) / 7.) % 1 - .5) * 2) * ss(68, 70, U[:, 2]) * ss(83, 81, U[:, 2]) * (1 - arm) * ss(3, 4, np.abs(U[:, 0])); skin = mix(skin, (.70, .66, .58), .9 * band)
    cuff = w('loarm') * ss(62, 61, U[:, 2]) * ss(52, 53, U[:, 2]); skin = mix(skin, (.075, .06, .05), cuff > .5); set_coords(o, coords(o) + vnormals(o) * (1.1 * hair + .8 * (cuff > .5))[:, None])
    jaw = ss(1.8, 1.2, np.abs(U[:, 0])) * ss(-9.0, -9.8, U[:, 1]) * ss(87.2, 87.8, U[:, 2]) * ss(89.4, 88.8, U[:, 2]); skin = mix(skin, (.12, .02, .015), jaw)
    attr(o, 'paint', skin); attr(o, 'shine', .10 + .55 * (cuff > .5) + .08 * w('head')); dress(o, material('skin', gloss=.42)); eyes(ms[1:], rig, warp, s)
    top, hem = 41.5 * s, 22 * s; k, q, t = skirt('skirt', rig, top, hem, coords(o)[w('uparm', 'loarm', 'hand') < .2], (18.5 * s, 14.5 * s), 11, .10, -1.2 * s, 4); subdivide(k, 1); q = coords(k); t = np.clip((top - q[:, 2]) / (top - hem), 0, 1)
    displace(k, .9 * noise(q, (1.6, 1.6, 6), 14)); fur = np.ones((len(q), 3)) * (.045, .032, .024) * np.exp(.5 * noise(q, (1.8, 1.8, 7), 15))[:, None]; trim = ss(.80, .86, t + .04 * noise(q, 3, 2)); belt = ss(.17, .14, t)
    fur = mix(mix(fur, (.55, .47, .36), trim), (.16, .08, .035), belt); attr(k, 'paint', fur); attr(k, 'shine', .5 * belt); dress(k, material('fur', gloss=.35))
    def ps(a, k):
        if a == 'walk': r = biped_walk(k, 23, 42, 20, 9)
        else: r = stand_human(k, 6); r['spine'] = (9, 0, 0); r['chest'] = (9 + 1.5 * k, 0, 3); r['neck'] = (-7, 0, 0)
        r['uparmL'] = (r['uparmL'][0] - 8, -3, 0); r['uparmR'] = (r['uparmR'][0] - 8, 3, 0); return r
    return dict(meshes=[*ms, k], rig=rig, pose=ps, feet='foot')


def villager():
    H = 84.; s = H / 100; ms = human('GEO-body_female_realistic', H, 2); o = ms[0]; same = lambda P: P
    U = coords(o); N = vnormals(o); set_coords(o, U * s); rig = armature(human_joints(same, s)); bind(o, rig); w = named_weights(o); z = U[:, 2]; head = w('head', 'neck'); arm = np.clip(w('uparm', 'loarm', 'hand'), 0, 1)
    ang = np.arctan2(U[:, 0], -U[:, 1])
    def plaid(P, a):
        u = (a / (2 * np.pi) * 14) % 1; v = (P[:, 2] / 5.2) % 1; c = np.ones((len(P), 3)) * (.60, .50, .33); c = mix(c, (.045, .085, .24), .62 * (u < .45)); c = mix(c, (.045, .085, .24), .62 * (v < .45)); return mix(c, (.45, .05, .03), .8 * (np.abs(v - .72) < .09))
    skin = np.ones((len(U), 3)) * (.60, .36, .24); cloth = plaid(U, np.where(arm > .5, U[:, 1] * .22, ang)); tunic = (z > 48) * (z < 82.5 - .5 * np.maximum(0, -U[:, 1] - 2)) * (w('head') < .4) * (w('loarm', 'hand') < .5)
    pants = (w('thigh', 'shin', 'foot', 'pelvis') > .5) * (z <= 48) * (arm < .5); boots = (z < 21) * (arm < .5); c = mix(skin, cloth, tunic); c = mix(c, (.075, .05, .032), pants); c = mix(c, (.028, .02, .016), boots); cuff = boots * (z > 18.5); c = mix(c, (.36, .22, .11), cuff)
    hair = (w('head') > .3) * np.clip(ss(90.0, 92.5, z + .9 * (U[:, 1] + 3.5)) + ss(1.5, 2.5, U[:, 1]) * (z > 80), 0, 1); strand = noise(U, (.8, .8, 3.5), 5); c = mix(c, np.array((.30, .10, .03)) * np.exp(.45 * strand)[:, None], hair)
    lips = ss(1.3, .9, np.abs(U[:, 0])) * ss(-10.0, -10.6, U[:, 1] - .0) * ss(87.0, 87.3, z) * ss(88.6, 88.2, z); c = mix(c, (.42, .10, .08), .8 * lips); c = c * np.exp(.10 * fbm(U, 4., 6))[:, None]
    d = .9 * tunic + .35 * pants + .9 * boots + .5 * cuff + (2.0 + .5 * strand) * hair + tunic * .45 * noise(U, (3.0, 3.0, 5.0), 9) + pants * .5 * noise(U, (3, 3, 4), 10); set_coords(o, (U + N * d[:, None]) * s)
    attr(o, 'paint', c); attr(o, 'shine', .05 + .4 * boots + .15 * hair); dress(o, material('clothes', gloss=.38)); eyes(ms[1:], rig, same, s)
    top, hem = 59 * s, 36 * s; k, q, t = skirt('tunic', rig, top, hem, coords(o)[arm < .2], (16.0 * s, 13.5 * s), 9, .09, .8 * s, 6); subdivide(k, 1); q = coords(k) / s; t = np.clip((59 - q[:, 2]) / 23, 0, 1)
    f = plaid(q, np.arctan2(q[:, 0], -q[:, 1])); belt = ss(.16, .13, t); f = mix(mix(f, (.05, .03, .02), belt), (.45, .05, .03), ss(.93, .95, t)); buckle = belt * ss(1.9, 1.5, np.abs(q[:, 0])) * (q[:, 1] < 0); f = mix(f, (.62, .44, .12), buckle); f = f * np.exp(.10 * fbm(q, 4., 6))[:, None]
    attr(k, 'paint', f); attr(k, 'shine', .25 * belt + .6 * buckle + .04); dress(k, material('cloth', gloss=.35))
    def ps(a, k):
        if a == 'walk': r = biped_walk(k, 25, 46, 24, 1)
        else: r = stand_human(k)
        r['uparmL'] = (r['uparmL'][0] + 5, 7, 0); r['uparmR'] = (r['uparmR'][0] + 5, -7, 0); r['loarmL'] = (r['loarmL'][0] + 6, 0, 0); r['loarmR'] = (r['loarmR'][0] + 6, 0, 0); return r
    return dict(meshes=[*ms, k], rig=rig, pose=ps, feet='foot')


# ---------- models with a skeleton of their own
def yeti():
    bpy.ops.import_scene.gltf(filepath=BUILD + '/yeti/Yeti.gltf'); bpy.data.objects.remove(bpy.data.objects['Icosphere']); rig = [o for o in bpy.data.objects if o.type == 'ARMATURE'][0]; rig.animation_data_clear(); s = 2.65
    for o in list(bpy.data.objects):
        if o.parent is None: o.matrix_world = Matrix.Scale(s, 4) @ Matrix.Translation((0, 0, .75)) @ o.matrix_world
    ms = [o for o in bpy.data.objects if o.type == 'MESH']; tx = BUILD + '/yeti/Yeti_NewUVs_YetiMat_BaseColor.png'; nm = BUILD + '/yeti/Yeti_NewUVs_YetiMat_Normal.png'
    for o in ms:
        n = o.name; smooth_shade(o); bpy.context.view_layer.update(); hard = 'Eyes' in n or 'Teeth' in n or 'Antlers' in n
        if not hard:
            subdivide(o, 1); M = np.array(o.matrix_world); q = coords(o) @ M[:3, :3].T + M[:3, 3]; displace(o, (.9 * noise(q, (2.6, 2.6, 6.5), 51) + .4 * noise(q, (1.5, 1.5, 3.5), 52)) / s)
        v = len(o.data.vertices); q = coords(o); G = np.array(o.matrix_world); q = q @ G[:3, :3].T + G[:3, 3]; attr(o, 'paint', np.ones((v, 3)) * (1. if hard else .9) * np.exp(.34 * noise(q, (1.7, 1.7, 4.2), 53) + .16 * noise(q, 7., 54))[:, None]); attr(o, 'shine', np.full(v, .45 if 'Eyes' in n else .3 if hard else .05)); dress(o, material(n, tx, gloss=.3 if hard else .45, normal_map=nm, bump=1.2))
    names = {'thigh': 'Leg', 'shin': 'Knee', 'foot': 'Ankle', 'uparm': 'Arm', 'loarm': 'Elbow'}
    def ps(a, k):
        w = 2 * math.pi * k / STEPS; b = biped_walk(k, 24, 40, 17, 2) if a == 'walk' else {}; r = {}
        for q, v in b.items():
            if q[:-1] in names: r['Yeti_' + ('Left' if q[-1] == 'L' else 'Right') + names[q[:-1]]] = (v[0] + (18 if q[:-1] == 'loarm' else 0), 0, 0)
        if a == 'walk':
            c, d = math.cos(w), math.sin(w); r |= {'Yeti_Hips': (0, 3.5 * d, 4 * c), 'Yeti_Spine2': (2, -3 * d, -4 * c), 'Yeti_Spine5': (2, -2 * d, -5 * c), 'Yeti_Head': (-3, 0, 4 * c), 'Yeti_TailBase': (0, 0, 14 * c)}
        else: r |= {'Yeti_Spine4': (1.5 * k, 0, 0), 'Yeti_Head': (-2 * k, 0, 5 - 8 * k), 'Yeti_LeftArm': (2 * k, 0, 0), 'Yeti_TailBase': (0, 0, 8 * k)}
        return r
    return dict(meshes=ms, rig=rig, pose=ps, feet='Yeti_LeftAnkle Yeti_LeftFoot Yeti_RightAnkle Yeti_RightFoot')


def fox():
    bpy.ops.import_scene.gltf(filepath=DL + '/khronos-fox/Fox.glb'); bpy.data.objects.remove(bpy.data.objects['Icosphere']); rig = [o for o in bpy.data.objects if o.type == 'ARMATURE'][0]; o = [q for q in bpy.data.objects if q.type == 'MESH'][0]; s = 124 / 154.7
    img = [n.image for n in o.data.materials[0].node_tree.nodes if n.type == 'TEX_IMAGE'][0]; tr = rig.animation_data
    for t in list(tr.nla_tracks): tr.nla_tracks.remove(t)
    top = rig
    while top.parent: top = top.parent
    top.matrix_world = Matrix.Scale(s, 4) @ Matrix.Translation((0, -10.7, .1)) @ top.matrix_world
    active(o); bpy.ops.object.mode_set(mode='EDIT'); bpy.ops.mesh.select_all(action='SELECT'); bpy.ops.mesh.remove_doubles(threshold=1e-3); bpy.ops.mesh.normals_make_consistent(inside=False); bpy.ops.object.mode_set(mode='OBJECT'); smooth_shade(o)
    subdivide(o, 3); q = coords(o); displace(o, (1.0 * noise(q, (3.0, 6.0, 3.0), 61) + .55 * noise(q, (1.7, 3.6, 1.7), 62)) / s); attr(o, 'paint', np.exp(.42 * noise(q, (2.2, 4.6, 2.2), 63) + .2 * noise(q, 14., 64))[:, None] * np.ones((1, 3)) * (.92, .92, .92)); attr(o, 'shine', np.full(len(q), .06)); dress(o, material('fox', img, gloss=.4)); smooth_shade(o)
    def ps(a, k):
        act = bpy.data.actions['Walk' if a == 'walk' else 'Survey']; tr.action = act
        if act.slots: tr.action_slot = act.slots[0]
        f = 17. * k / STEPS if a == 'walk' else 9. * k; bpy.context.scene.frame_set(int(f), subframe=f - int(f)); return None
    return dict(meshes=[o], rig=rig, pose=ps)


BODIES = dict(yeti=yeti, brute=brute, villager=villager, bull=bull, pinto=pinto, fox=fox, hydra=hydra, tyrant=tyrant)
