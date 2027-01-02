"""Bodies for the training set. Runs inside Blender. Every body is a list of plain meshes whose vertices are moved by frame(k), in texels, standing on z = 0 and facing -Y.
Three sources: rigged CC0 models (Mesh2Motion), standing models and scans (CC0, CC BY 4.0) with a simple swing, and bodies made up here from tapered tubes."""
import bpy, glob, math, os, sys
import numpy as np
from mathutils import Matrix
sys.dont_write_bytecode = True
import where; TRUTH = where.TRUTH + '/scripts'
sys.path.insert(0, TRUTH); import creatures as C
DL = os.path.dirname(os.path.dirname(os.path.abspath(__file__))) + '/dl'
STEPS = 8
M2M, BLEND = DL + '/m2m-app/static/assets/', DL + '/m2m-assets/'
# name: (rig folder, model, animations)
RIGGED = {'m-' + k: v for k, v in dict(
    bird=('bird', 'variations/seagull', 'walk flap idle'), eagle=('bird', 'variations/eagle', 'flap walk'), spider=('spider', 'model', 'walk idle'), snake=('snake', 'model', 'sidewinding idle'), dragon=('dragon', 'model', 'walk fly-flap roar'),
    dino=('kaiju', 'model', 'walk roar'), trex=('kaiju', 'variations/trex', 'walk tail-attack'), horse=('horse', 'model', 'walk trot'), pony=('fox', 'variations/horse', 'trot walk'), panda=('fox', 'variations/panda', 'walk sneak'), dog=('fox', 'variations/dog', 'walk howl'), shark=('shark', 'model', 'swim-horizontal'),
    man=('human', 'model', 'walk sword-attack'), woman=('human', 'variations/mannequin-female', 'walk-female idle-torch'), monster=('human', 'variations/psx-monster', 'zombie-walk zombie-yell'), monster3=('human', 'variations/psx-monster-03', 'walk-large angry'), monster4=('human', 'variations/psx-monster-04', 'zombie-walk-2 attack-ground-pound'), monster5=('human', 'variations/psx-monster-05', 'drunk-walk walk'),
    p05=('human', 'variations/psx-05', 'walk shield-oneshot'), p06=('human', 'variations/psx-06', 'sword-regular-combo walk'), p10=('human', 'variations/psx-10', 'walk-stealth'), p15=('human', 'variations/psx-15', 'jog'), p31=('human', 'variations/psx-31-female', 'run-female'), p32=('human', 'variations/psx-32', 'staff-combo'), p08=('human', 'variations/psx-female-08', 'walk-formal'), p09=('human', 'variations/psx-female-09', 'spell-simple-shoot'), p26=('human', 'variations/psx-26-doctor', 'polearm-idle'), p17=('human', 'variations/psx-17-female-police', 'dagger-stab')).items()}
# name: (file, degrees to turn about z so that it faces -Y)
STILL = {'s-' + k: (BLEND + f'3d-models/model-{k}.blend', t) for k, t in dict(cow=0, deer=0, husky=0).items()} | {'s-wolf': (BLEND + '3d-models/model-real-wolf.blend', 0), 's-shiba': (BLEND + '3d-models/model-dog-shiba.blend', 0), 's-charger': (BLEND + '3d-models/model-horse-white.blend', 0), 's-whale': (BLEND + '3d-models/model-whale.blend', 0),
    's-imp': (BLEND + 'CC0-packs/Quaternius/Quaternius-Imp.blend', 0), 's-puglin': (BLEND + 'CC0-packs/Quaternius/Quaternius-Puglin.blend', 0)}
STILL |= {'g-' + n: (f'{DL}/gso-{d}/x/meshes/model.obj', t) for n, d, t in (('theri', 'Schleich_Therizinosaurus_ln9cruulPqc', 0), ('spino', 'Schleich_Spinosaurus_Action_Figure', 0), ('unicorn', 'Schleich_S_Bayala_Unicorn_70432', 0), ('lion', 'Schleich_Lion_Action_Figure', 0), ('baldeagle', 'Schleich_Bald_Eagle', 0), ('allo', 'Schleich_Allosaurus', 0), ('rhino', 'Schleich_African_Black_Rhino', 0),
    ('elephant', 'Elephant', 0), ('dogtoy', 'Dog', 0), ('dino4', 'Dino_4', 0), ('dino5', 'Dino_5', 0), ('farm1', 'FARM_ANIMAL', 0), ('farm2', 'FARM_ANIMAL_9GyfdcPyESK', 0), ('shark', 'Weisshai_Great_White_Shark', 0), ('pup', 'Toysmith_Windem_Up_Flippin_Animals_Dog', 0))}


def paint_of(m):
    """(image or None, colour) of a model's own material"""
    if not m or not m.use_nodes: return None, tuple(m.diffuse_color[:3]) if m else (.5, .5, .5)
    img = None
    for n in m.node_tree.nodes:
        if n.type == 'BSDF_PRINCIPLED':
            s = n.inputs['Base Color']; todo = [l.from_node for l in s.links]; seen = 0
            while todo and seen < 12:
                q = todo.pop(0); seen += 1
                if q.type == 'TEX_IMAGE' and q.image: img = q.image; break
                todo += [l.from_node for i in q.inputs for l in i.links]
            return img, (1, 1, 1) if img else tuple(s.default_value[:3])
    for n in m.node_tree.nodes:
        if n.type == 'TEX_IMAGE' and n.image: return n.image, (1, 1, 1)
    return None, tuple(m.diffuse_color[:3])


def our_material(name, image, colour, gloss):
    """creatures.material plus the place on the resting body and the face's own normal"""
    m = C.material(name, image, gloss=gloss); t = m.node_tree; N, K = t.nodes.new, t.links.new
    if not image:
        a = [n for n in t.nodes if n.type == 'OUTPUT_AOV' and n.aov_name == 'paint'][0]; x = N('ShaderNodeMix'); x.data_type = 'RGBA'; x.blend_type = 'MULTIPLY'; x.inputs[0].default_value = 1; s = a.inputs['Color'].links[0].from_socket; K(s, x.inputs[6]); x.inputs[7].default_value = (*colour, 1); K(x.outputs[2], a.inputs['Color'])
    q = N('ShaderNodeAttribute'); q.attribute_name = 'restp'; x = N('ShaderNodeOutputAOV'); x.aov_name = 'rest'; K(q.outputs['Color'], x.inputs['Color'])
    g = N('ShaderNodeNewGeometry'); x = N('ShaderNodeOutputAOV'); x.aov_name = 'tnrm'; K(g.outputs['True Normal'], x.inputs['Color']); return m


def rough(o, rng, unit, amount=None):
    """Fur, folds and muscles: noise along the normal. unit = model units per texel"""
    P = C.coords(o) / unit; sd = int(rng.integers(1 << 30)); g = rng.uniform(1.6, 5) * np.exp(rng.normal(0, .35, 3)); a = rng.uniform(.25, 1.0) if amount is None else amount
    C.displace(o, unit * a * (.55 * C.fbm(P, g, sd) + .6 * C.fbm(P, g * 3.2, sd + 9))); return P


def still(objs, rng):
    """Copies without rig and parents, own materials; paint factor, shine and resting place as attributes"""
    out = []; gloss = rng.uniform(.25, .5)
    for o in objs:
        n = bpy.data.objects.new(o.name + '.s', o.data.copy()); bpy.context.scene.collection.objects.link(n); ms = [paint_of(m) for m in n.data.materials] or [(None, (.5, .5, .5))]; n.data.materials.clear()
        for i, (im, c) in enumerate(ms): n.data.materials.append(our_material(f'{n.name}{i}', im, c, gloss))
        for a in [a.name for a in n.data.color_attributes]: n.data.color_attributes.remove(n.data.color_attributes[a])
        C.smooth_shade(n); out.append(n)
    return out


def merge(o, eps):
    C.active(o); bpy.ops.object.mode_set(mode='EDIT'); bpy.ops.mesh.select_all(action='SELECT'); bpy.ops.mesh.remove_doubles(threshold=eps); bpy.ops.object.mode_set(mode='OBJECT')


def finer(o, want=14000):
    while len(o.data.vertices) < want / 2.5: C.subdivide(o, 1)


def rigged(name, rng, size):
    """The animation files move a control rig of the base model; each bone's turn against its rest is carried over to the variation's own skeleton (same bone names), then plain linear blend skinning."""
    rig, model, acts = RIGGED[name]; act = acts.split()[rng.integers(len(acts.split()))]; bpy.ops.import_scene.gltf(filepath=f'{M2M}{rig}/{model}.glb'); A = [o for o in bpy.data.objects if o.type == 'ARMATURE'][0]
    objs = [o for o in bpy.data.objects if o.type == 'MESH' and any(m.type == 'ARMATURE' for m in o.modifiers) and len(o.data.vertices) > 60]; f = glob.glob(f'{BLEND}rigs/{rig}/**/animation-{rig}-{act}.blend', recursive=True)[0]
    with bpy.data.libraries.load(f, link=False) as (src, dst): dst.objects = src.objects; dst.actions = src.actions
    for l in list(bpy.data.libraries):
        p = f'{BLEND}rigs/' + os.path.basename(l.filepath.replace('\\', '/'))      # the files name a folder of their author's machine
        if os.path.exists(p): l.filepath = p; l.reload()
    for o in dst.objects:
        if o: bpy.context.scene.collection.objects.link(o)
    bones = [b.name for b in A.data.bones]; S = max((o for o in dst.objects if o and o.type == 'ARMATURE'), key=lambda o: len({b.name for b in o.data.bones} & set(bones))); common = {b.name for b in S.data.bones} & set(bones); assert len(common) > .8 * len(bones), f'{len(common)} of {len(bones)} bones'
    ac = dst.actions[0]
    if not S.animation_data or not S.animation_data.action: S.animation_data_create(); S.animation_data.action = ac; S.animation_data.action_slot = [s for s in ac.slots if s.target_id_type == 'OBJECT'][0]
    ac = S.animation_data.action; AM = np.array(A.matrix_world); rest_b = {b.name: np.array(b.matrix_local) for b in A.data.bones}; par = {b.name: b.parent.name if b.parent else None for b in A.data.bones}; src_b = {b.name: np.array(b.matrix_local) for b in S.data.bones}; tall = np.ptp([m[2, 3] for m in rest_b.values()]) / max(np.ptp([src_b[n][2, 3] for n in common]), 1e-6) if rig != 'snake' else 1.
    f0, f1 = ac.frame_range; loops = act in LOOPS
    def moves(k):
        t = f0 + (f1 - f0) * (k % STEPS) / STEPS if loops else f0 + (f1 - f0) * (.25 + .08 * k); bpy.context.scene.frame_set(int(round(t))); bpy.context.view_layer.update(); E = S.evaluated_get(bpy.context.evaluated_depsgraph_get()); D = {}
        for n in bones:
            m = rest_b[n]; h = m[:3, 3]; up = D[par[n]] if par[n] else (np.eye(3), np.zeros(3)); p = up[0] @ h + up[1]
            if n in common:
                q = np.array(E.pose.bones[n].matrix); r = src_b[n]; R = q[:3, :3] @ np.linalg.inv(r[:3, :3]); R /= np.cbrt(np.linalg.det(R))
                if par[n] is None or par[par[n]] is None: p = h + (q[:3, 3] - r[:3, 3]) * tall
            else: R = up[0]
            D[n] = (R, p - R @ h)
        return D
    def skin(P, W, D): return sum(W[:, i:i + 1] * (P @ D[n][0].T + D[n][1]) for i, n in enumerate(bones))
    def weights(o):
        G = C.groups(o); W = np.zeros((len(G), len(bones)))
        for g in o.vertex_groups:
            if g.name in rest_b: W[:, bones.index(g.name)] = G[:, g.index]
        return W / np.maximum(W.sum(1, keepdims=True), 1e-6)
    local = lambda o: np.linalg.inv(AM) @ np.array(o.matrix_world); D = moves(0); ext = []
    for o in objs: L = local(o); C.set_coords(o, C.coords(o) @ L[:3, :3].T + L[:3, 3]); o.parent = None; o.matrix_world = Matrix(); o.modifiers.clear(); ext.append(skin(C.coords(o), weights(o), D) @ AM[:3, :3].T)
    unit = np.ptp(np.concatenate(ext), 0).max() / size / np.linalg.norm(AM[:3, 0]); rest = []
    for o in objs: merge(o, 1e-5); finer(o); rest.append(rough(o, rng, unit))
    Ws = [weights(o) for o in objs]; Ps = [C.coords(o) for o in objs]; new = still(objs, rng); M = AM[:3, :3] / np.linalg.norm(AM[:3, 0]) / unit
    def frame(k): D = moves(k); return [skin(P, W, D) @ M.T for P, W in zip(Ps, Ws)]
    return new, rest, frame, act


LOOPS = set('flap walk idle sidewinding fly-flap trot sneak swim-horizontal walk-female idle-torch zombie-walk walk-large zombie-walk-2 drunk-walk walk-stealth jog run-female walk-formal polearm-idle angry'.split())


def swing(P, k, rng_a):
    """A walk for a body without bones: the lower half swings by quarter, the upper half sways"""
    A, B, t0 = rng_a; w = 2 * math.pi * k / STEPS + t0; z = P[:, 2]; h = max(z.max(), 1); lo, hi = P.min(0), P.max(0); yc = (lo[1] + hi[1]) / 2; L = (hi - lo)[1]; W = (hi - lo)[0]; Q = P.copy(); leg = np.clip(1 - z / (.5 * h), 0, 1)
    sx, sy = np.tanh(P[:, 0] / (.07 * W)), np.tanh((P[:, 1] - yc) / (.12 * L)) if L > .6 * W else 1.; s = sx * sy
    Q[:, 1] += A * h * leg * s * math.sin(w); Q[:, 2] += A * .5 * h * leg * np.maximum(0, s * math.cos(w)); a = B * math.sin(w) * (P[:, 1] - yc) / max(L, 1) * 2; c, d = np.cos(a), np.sin(a); x, y = Q[:, 0].copy(), Q[:, 1].copy(); Q[:, 0] = c * x - d * (y - yc); Q[:, 1] = d * x + c * (y - yc) + yc
    Q[:, 0] += .03 * h * math.sin(w) * np.clip(z / h, 0, 1) ** 2; return Q


def standing(name, rng, size):
    f, turn = STILL[name]
    if f.endswith('.obj'): bpy.ops.wm.obj_import(filepath=f, up_axis='Z', forward_axis='Y'); tex = bpy.data.images.load(os.path.dirname(os.path.dirname(f)) + '/materials/textures/texture.png')
    else:
        tex = None
        with bpy.data.libraries.load(f, link=False) as (src, dst): dst.objects = src.objects
        for o in dst.objects:
            if o: bpy.context.scene.collection.objects.link(o)
        bpy.context.view_layer.update()
    objs = [o for o in bpy.data.objects if o.type == 'MESH' and len(o.data.vertices) > 60 and o.name != 'Icosphere']; R = np.array(Matrix.Rotation(math.radians(turn), 3, 'Z'))
    for o in objs:                # many models are one half with a mirror: make it whole, drop the rest (armature, subdivision)
        for m in list(o.modifiers):
            if m.type != 'MIRROR': o.modifiers.remove(m)
        if o.modifiers: print('mirrored', name, o.name, flush=True); q = bpy.data.meshes.new_from_object(o.evaluated_get(bpy.context.evaluated_depsgraph_get())); o.modifiers.clear(); o.data = q
    for o in objs: M = np.array(o.matrix_world); o.parent = None; o.matrix_world = Matrix(); C.set_coords(o, (C.coords(o) @ M[:3, :3].T + M[:3, 3]) @ R.T)
    al = np.concatenate([C.coords(o) for o in objs]); lo, hi = al.min(0), al.max(0); s = size / (hi - lo).max(); rest = []
    for o in objs:
        C.set_coords(o, (C.coords(o) - [(lo[0] + hi[0]) / 2, (lo[1] + hi[1]) / 2, lo[2]]) * s); merge(o, 1e-4 * size); finer(o); rest.append(rough(o, rng, 1., rng.uniform(.2, .8)))
    new = still(objs, rng)
    if tex:
        for o in new: o.data.materials.clear(); o.data.materials.append(our_material(o.name, tex, (1, 1, 1), rng.uniform(.25, .5)))
    base = [C.coords(o) for o in new]; q = (rng.uniform(.06, .16), rng.uniform(.02, .12), rng.uniform(0, 6.28)); j = np.concatenate(base); cut = np.cumsum([0] + [len(b) for b in base])
    def frame(k): Q = swing(j, k, q); return [Q[a:b] for a, b in zip(cut[:-1], cut[1:])]
    return new, rest, frame, 'swing'


# ---------- bodies made up here
def tube(p0, p1, r0, r1, flat=1., n=14):
    """A closed tapered tube with round ends; flat < 1 squeezes it along y"""
    p0, p1 = np.asarray(p0, float), np.asarray(p1, float); d = p1 - p0; L = np.linalg.norm(d); d /= max(L, 1e-6); u = np.cross(d, (0, 1, 0) if abs(d[1]) < .9 else (1, 0, 0)); u /= np.linalg.norm(u); v = np.cross(d, u); a = np.linspace(0, 2 * np.pi, n, endpoint=False); R = []
    for t in np.radians((-88, -60, -30, 0)): R.append((p0 + d * r0 * math.sin(t), r0 * math.cos(t)))
    for t in np.radians((0, 30, 60, 88)): R.append((p1 + d * r1 * math.sin(t), r1 * math.cos(t)))
    G = np.array([[c + r * (math.cos(x) * u + math.sin(x) * v) for x in a] for c, r in R])
    if flat != 1: m = (p0 + p1) / 2; G[..., 1] = (G[..., 1] - m[1]) * flat + m[1]
    F = [(i * n + j, i * n + (j + 1) % n, (i + 1) * n + (j + 1) % n, (i + 1) * n + j) for i in range(len(R) - 1) for j in range(n)] + [tuple(range(n))[::-1], tuple((len(R) - 1) * n + j for j in range(n))]; return G.reshape(-1, 3), F


def forward(J, rot, P, W):
    """Linear blend of the bones' moves; rot as in creatures.pose"""
    D = {}; out = np.zeros_like(P)
    for i, (n, (h, t, p)) in enumerate(J.items()):
        e = [math.radians(q) for q in rot.get(n, (0, 0, 0))]; R = np.array((Matrix.Rotation(e[2], 3, 'Z') @ Matrix.Rotation(e[1], 3, 'Y') @ Matrix.Rotation(e[0], 3, 'X'))); h = np.asarray(h, float); up = D[p] if p else (np.eye(3), np.zeros(3)); D[n] = (up[0] @ R, up[0] @ (h - R @ h) + up[1]); out += W[:, i:i + 1] * (P @ D[n][0].T + D[n][1])
    return out


def colour(rng, dark=.03, light=.6):
    """A paint: mostly earth, skin, fur and grey, sometimes strong"""
    import colorsys
    v = math.exp(rng.uniform(math.log(dark), math.log(light))); h = rng.choice([rng.normal(.07, .03), rng.uniform(0, 1)], p=[.6, .4]); return np.array(colorsys.hsv_to_rgb(h % 1, rng.beta(1.6, 1.8), 1)) * v


def plan(rng):
    """(joints, tubes [(bone, p0, p1, r0, r1, flat, zone)], gait) in units of a body 100 high"""
    kind = rng.choice(['biped', 'quad', 'dragon', 'dino', 'spider', 'serpent'], p=[.48, .2, .12, .08, .06, .06]); J, B = {}, []; U = rng.uniform; fat = math.exp(rng.normal(0, .22)); thin = math.exp(rng.normal(0, .2))
    def bone(n, a, b, p, r0=0, r1=0, flat=1., zone=None):
        J[n] = (a, b, p)
        if r0: B.append((n, a, b, r0, r1, flat, zone or n.rstrip('LR0123456789')))
    def extra(n, a, b, r0, r1, zone, flat=1.): B.append((n, a, b, r0, r1, flat, zone))
    def wings(b, x, y, z, s):
        for n, q in (('L', 1), ('R', -1)):
            e = (x + 22 * s, y + 6, z + 20 * s); t = (x + 48 * s, y + 14, z + U(-5, 18)); bone('wing' + n, (q * x, y, z), (q * e[0], e[1], e[2]), b, 2.2, 1.6, 1, 'wing'); bone('tip' + n, (q * e[0], e[1], e[2]), (q * t[0], t[1], t[2]), 'wing' + n, 1.6, .8, 1, 'wing')
            for f in np.linspace(.1, 1, 9): m = np.array(e) * (1 - f) + np.array(t) * f; m2 = np.array((x, y, z)) * (1 - f) + np.array(e) * f; l = 18 * s + 6 * math.sin(f * 9); extra('tip' + n, (q * m[0], m[1], m[2]), (q * (m[0] - 4), m[1] + 8, m[2] - l - 8 * s), 2.6, 1.2, 'web', .8); extra('wing' + n, (q * m2[0], m2[1], m2[2]), (q * m2[0], m2[1] + 7, m2[2] - l), 2.6, 1.4, 'web', .8)
    def head(b, c, r, snout):
        c = np.array(c); extra(b, c, c + (0, -r * .3, 0), r, r * .95, 'head'); extra(b, c + (0, -r * .5, -r * .3), c + (0, -r * (1 + snout), -r * .45), r * .62, r * .4, 'head')
        for q in (1, -1): extra(b, c + (q * r * .42, -r * 1.02, r * .2), c + (q * r * .42, -r * 1.08, r * .2), r * .17, r * .17, 'eye')
        k = rng.choice(['horn', 'ear', 'hair', 'helm', 'none'])
        if k == 'horn':
            for q in (1, -1): extra(b, c + (q * r * .6, 0, r * .6), c + (q * r * U(.8, 1.6), U(-.5, .9) * r, r * U(1.3, 2.4)), r * .25, r * .06, 'horn')
        if k == 'ear':
            for q in (1, -1): extra(b, c + (q * r * .6, 0, r * .6), c + (q * r * U(.9, 1.5), .2 * r, r * U(.9, 1.7)), r * .35, r * .1, 'head', .5)
        if k == 'hair': extra(b, c + (0, r * .35, r * .25), c + (0, r * .7, -r * U(0, 1.8)), r * 1.0, r * .7, 'hair')
        if k == 'helm': extra(b, c + (0, r * .05, r * .3), c + (0, r * .1, r * .7), r * 1.12, r * .7, 'metal')
    if kind == 'biped':
        hz, sz, sw, hw = U(38, 54), U(72, 84), U(9, 17) * fat ** .5, U(4.5, 7); lean = U(0, 9) if rng.random() < .5 else 0; r = U(3.0, 5.0) * thin; tor = U(7.5, 11) * fat
        bone('pelvis', (0, 1, hz), (0, 1, hz + 7), None, tor * .9, tor * .9, .8, 'torso'); bone('spine', (0, 1, hz + 7), (0, 1 - lean * .5, (hz + sz) / 2 + 4), 'pelvis', tor * U(.8, 1.25), tor * .95, .85, 'torso'); bone('chest', (0, 1 - lean * .5, (hz + sz) / 2 + 4), (0, 1 - lean, sz), 'spine', tor, tor * .8, .8, 'chest')
        bone('neck', (0, 1 - lean, sz), (0, -1 - lean * 1.5, sz + 6), 'chest', 3.6 * thin, 3.4 * thin); bone('head', (0, -1 - lean * 1.5, sz + 6), (0, -1 - lean * 1.5, sz + 16), 'neck'); head('head', (0, -1.5 - lean * 1.6, sz + 11), U(5, 8), max(0, rng.normal(0, .8)))
        al = U(.9, 1.35)
        for n, q in (('L', 1), ('R', -1)):
            s0, e, w, h = (q * sw, 1 - lean, sz - 3), (q * (sw + 5), 2 - lean, sz - 3 - 17 * al), (q * (sw + 7.5), -2 - lean, sz - 3 - 31 * al), (q * (sw + 8), -4 - lean, sz - 3 - 38 * al); bone('uparm' + n, s0, e, 'chest', r * 1.15, r, 1, 'arm'); bone('loarm' + n, e, w, 'uparm' + n, r, r * .75, 1, 'forearm'); bone('hand' + n, w, h, 'loarm' + n, r * .8, r * .7, .8, 'hand')
            hp, k, an, to = (q * hw, 0, hz + 1), (q * (hw + 1.5), -1.5, hz * .53), (q * (hw + 2), 2.5, 5), (q * (hw + 3), -6.5, 2); bone('thigh' + n, hp, k, 'pelvis', r * 1.6 * fat ** .5, r * 1.15, 1, 'leg'); bone('shin' + n, k, an, 'thigh' + n, r * 1.15, r * .75, 1, 'shin'); bone('foot' + n, an, to, 'shin' + n, r * .8, r * .75, .9, 'foot')
            if rng.random() < .35: extra('uparm' + n, (q * (sw + 1), 1 - lean, sz - 1), (q * (sw + 4), 1 - lean, sz - 6), r * 1.9, r * 1.7, 'metal')
        if rng.random() < .4:
            b = U(2, 30); w1 = U(9, 17)
            for a in np.linspace(0, 2 * np.pi, 16, endpoint=False): extra('pelvis' if math.sin(a) * 1 > .3 else ('thighL' if math.cos(a) > 0 else 'thighR'), (tor * .8 * math.cos(a), 1 + tor * .6 * math.sin(a), hz + 4), (w1 * math.cos(a), 1 + w1 * .8 * math.sin(a), b), 2.6, 3.2, 'cloth')
        if rng.random() < .25:
            for x in np.linspace(-sw, sw, 9): extra('spine', (x * .9, 7 - lean, sz - 2), (x * 1.3, 13 + 2 * math.cos(x), U(8, 14)), 2.2, 2.6, 'cloak')
        if rng.random() < .3: extra('handR', (-sw - 8, -4 - lean, sz - 3 - 38 * al), (-sw - 9, -30, sz - 42 * al + U(0, 25)), 1.0, .8, 'metal')
        if rng.random() < .2: extra('loarmL', (sw + 9, -5 - lean, sz - 26 * al), (sw + 10.5, -5 - lean, sz - 26 * al), 10, 9.5, 'metal')
        if rng.random() < .2: wings('chest', 4, 6, sz - 4, U(.6, 1.1))
        if rng.random() < .2: bone('tail1', (0, 6, hz + 2), (0, 20, hz - 14), 'pelvis', 3, 2, 1, 'torso'); bone('tail2', (0, 20, hz - 14), (0, 36, hz - 24), 'tail1', 2, .8, 1, 'torso')
        arm, th, kn, le = U(10, 28), U(14, 30), U(25, 50), U(0, 8)
        def gait(k): g = C.biped_walk(k, th, kn, arm, le); w = 2 * math.pi * k / STEPS; g['wingL'] = (0, 12 * math.sin(w), 0); g['wingR'] = (0, -12 * math.sin(w), 0); g['tail1'] = g['tail2'] = (0, 0, 9 * math.cos(w)); return g
    elif kind in ('quad', 'dragon'):
        L, hz, r = U(38, 60), U(28, 50) if kind == 'quad' else U(20, 34), U(2.2, 4.2) * thin; tor = U(8, 13) * fat * (1 if kind == 'quad' else .9); y0, y1 = L / 2, -L / 2
        bone('body', (0, y0, hz + 6), (0, y1, hz + 7), None, tor * U(.8, 1), tor * U(.9, 1.15), 1, 'torso'); nk = U(8, 20) if kind == 'quad' else U(16, 34); up = U(.1, 1.1); a, b = (0, y1 - 3, hz + 10), (0, y1 - 3 - nk * math.cos(up), hz + 10 + nk * math.sin(up)); m = tuple((np.array(a) + b) / 2 + (0, 0, nk * .12))
        bone('neck1', a, m, 'body', tor * .62, tor * .48, 1, 'neck'); bone('neck2', m, b, 'neck1', tor * .48, tor * .4, 1, 'neck'); bone('head', b, (0, b[1] - 8, b[2] - 2), 'neck2'); head('head', (0, b[1] - 3, b[2] + 1), tor * U(.45, .65), U(.5, 2.2))
        tl = U(10, 26) if kind == 'quad' else U(30, 60); p = (0, y0 + tor * .6, hz + 8); pr = 'body'; tr = U(1.2, 3) if kind == 'quad' else tor * .5
        for i in range(3): q = (0, p[1] + tl / 3, p[2] - tl * U(.05, .3)); q = (0, q[1], max(q[2], 2)); bone(f'tail{i + 1}', p, q, pr, tr * (1 - i * .3), tr * (.7 - i * .3) + .4, 1, 'tail'); p, pr = q, f'tail{i + 1}'
        for n, x, y in (('FL', 1, y1 + 4), ('FR', -1, y1 + 4), ('HL', 1, y0 - 3), ('HR', -1, y0 - 3)):
            h = n[0] == 'H'; X = x * tor * .62; t, kx, an, to = (X, y, hz + 2), (X * 1.05, y + (-4 if h else 1), hz * .55), (X * 1.05, y + (4 if h else 0), hz * .16), (X * 1.1, y - 4, 1.6); bone('up' + n, t, kx, 'body', r * (1.9 if h else 1.6), r * 1.1, 1, 'leg'); bone('lo' + n, kx, an, 'up' + n, r * 1.05, r * .75, 1, 'shin'); bone('ft' + n, an, to, 'lo' + n, r * .8, r * .8, 1, 'foot')
        if kind == 'dragon' or rng.random() < .08: wings('body', tor * .6, y1 + 8, hz + 12, U(.7, 1.3))
        if rng.random() < .35:
            for f in np.linspace(0, 1, 9): y = y0 * (1 - f) + y1 * f; extra('body', (0, y, hz + 6 + tor * .8), (0, y + 3, hz + 6 + tor * 1.0 + U(3, 7)), 1.8, .5, 'horn')
        if rng.random() < .3: extra('neck1', (0, a[1] + 2, a[2] + 4), (0, b[1] + 4, b[2]), tor * .8, tor * .6, 'hair')
        fr, hi = U(10, 20), U(10, 20)
        def gait(k):
            g = C.quad_walk(k, dict(FL=0, FR=0, HL=0, HR=0), fr, hi, 30, 24); w = 2 * math.pi * k / STEPS; f = 14 * math.sin(w)
            for i in range(3): g[f'tail{i + 1}'] = (0, 0, 9 * math.cos(w - .8 * i))
            g['neck1'] = (3 * math.cos(2 * w), 0, 4 * math.cos(w)); g['wingL'] = (0, f, 0); g['wingR'] = (0, -f, 0); g['tipL'] = (0, f, 0); g['tipR'] = (0, -f, 0); return g
    elif kind == 'dino':
        hz, r, tor = U(30, 42), U(3.5, 5) * thin, U(8, 12) * fat; bone('body', (0, 6, hz + 3), (0, -16, hz + 9), None, tor, tor * .85, 1, 'torso'); bone('neck', (0, -18, hz + 11), (0, -28, hz + 22), 'body', tor * .6, tor * .45); bone('head', (0, -28, hz + 22), (0, -38, hz + 22), 'neck'); head('head', (0, -31, hz + 23), U(5, 8), U(1, 2.2)); p, pr = (0, 10, hz + 3), 'body'
        for i in range(4): q = (0, p[1] + 14, p[2] + U(-5, 2)); bone(f'tail{i + 1}', p, q, pr, tor * (.7 - .16 * i), tor * (.54 - .15 * i) + .4, 1, 'tail'); p, pr = q, f'tail{i + 1}'
        for n, q in (('L', 1), ('R', -1)):
            X = q * tor * .6; bone('thigh' + n, (X, 2, hz + 1), (X * 1.2, -6, hz * .56), 'body', r * 1.8, r * 1.1, 1, 'leg'); bone('shin' + n, (X * 1.2, -6, hz * .56), (X * 1.2, 3, 5), 'thigh' + n, r * 1.1, r * .7, 1, 'shin'); bone('foot' + n, (X * 1.2, 3, 5), (X * 1.3, -7, 1.6), 'shin' + n, r * .8, r * .7, 1, 'foot'); bone('uparm' + n, (q * tor * .8, -15, hz + 5), (q * tor, -22, hz - 3), 'body', 2, 1.4, 1, 'arm')
        def gait(k):
            g = C.biped_walk(k, 20, 34, 0, 0); g = {n: v for n, v in g.items() if n[:5] in ('thigh', 'shinL', 'shinR', 'footL', 'footR')}; w = 2 * math.pi * k / STEPS
            for i in range(4): g[f'tail{i + 1}'] = (0, 0, 7 * math.cos(w - .6 * i))
            g['neck'] = (3 * math.cos(2 * w), 0, 4 * math.cos(w)); return g
    elif kind == 'spider':
        z, tor, r = U(14, 26), U(8, 15) * fat, U(1.2, 2.4) * thin; bone('body', (0, 4, z), (0, -8, z), None, tor * .7, tor * .6, .9, 'torso'); bone('abd', (0, 8, z + 2), (0, 24, z + 6), 'body', tor, tor * .9, 1, 'tail'); bone('head', (0, -10, z), (0, -16, z), 'body'); head('head', (0, -14, z), tor * .45, .6)
        for i in range(4):
            for n, q in (('L', 1), ('R', -1)):
                a = math.radians(50 - 34 * i); d = np.array((q * math.cos(a), -math.sin(a), 0)); h = np.array((0, -4 + 3 * i, z)) + d * tor * .5; e = h + d * 17 + (0, 0, U(8, 18)); t = e + d * U(14, 24); t[2] = 1; bone(f'up{i}{n}', tuple(h), tuple(e), 'body', r * 1.2, r, 1, 'leg'); bone(f'lo{i}{n}', tuple(e), tuple(t), f'up{i}{n}', r, r * .5, 1, 'shin')
        def gait(k): w = 2 * math.pi * k / STEPS; return {f'up{i}{n}': (7 * max(0, math.sin(w + math.pi * ((i + j) % 2))), 0, 13 * math.cos(w + math.pi * ((i + j) % 2))) for i in range(4) for j, n in enumerate('LR')}
    else:
        r = U(4, 8) * fat; n = 9; am = U(8, 20); pts = [(am * math.sin(i * 1.1), 46 - 11 * i, r + (0 if i < 6 else (i - 5) * U(3, 11))) for i in range(n)]; pr = None
        for i in range(n - 1): bone(f'seg{i}', pts[i], pts[i + 1], pr, r * min(1, .25 + .15 * i), r * min(1, .4 + .15 * i), 1, 'torso'); pr = f'seg{i}'
        bone('head', pts[-1], (pts[-1][0], pts[-1][1] - 8, pts[-1][2]), pr); head('head', pts[-1], r * 1.15, U(.5, 1.5))
        def gait(k): w = 2 * math.pi * k / STEPS; return {f'seg{i}': (0, 0, 11 * math.cos(w - .9 * i)) for i in range(n - 1)}
    return kind, J, B, gait


def made(name, rng, size):
    kind, J, B, gait = plan(rng); V, F, k = [], [], 0
    for _, a, b, r0, r1, fl, _ in B: p, f = tube(a, b, r0, r1, fl); V.append(p); F += [tuple(i + k for i in q) for q in f]; k += len(p)
    V = np.concatenate(V); s = size / np.ptp(V, 0).max(); m = bpy.data.meshes.new('made'); m.from_pydata((V * s).tolist(), [], F); m.update(); o = bpy.data.objects.new('made', m); bpy.context.scene.collection.objects.link(o); C.active(o)
    q = o.modifiers.new('r', 'REMESH'); q.mode = 'VOXEL'; q.voxel_size = .95; bpy.ops.object.modifier_apply(modifier='r'); q = o.modifiers.new('s', 'SMOOTH'); q.factor = .5; q.iterations = int(rng.integers(2, 7)); bpy.ops.object.modifier_apply(modifier='s'); C.smooth_shade(o)
    P = C.coords(o) / s; bones = list(J); D = []
    for bn, a, b, r0, r1, _, z in B: a, b = np.asarray(a, float), np.asarray(b, float); t = np.clip((P - a) @ (b - a) / max((b - a) @ (b - a), 1e-9), 0, 1); D.append(np.linalg.norm(P - a - t[:, None] * (b - a), axis=1) - (r0 + (r1 - r0) * t))
    D = np.array(D).T; near = D.min(1, keepdims=True); E = np.exp(-(D - near) / 1.1); W = np.zeros((len(P), len(bones)))
    for i, b in enumerate(B): W[:, bones.index(b[0])] += E[:, i]
    W /= W.sum(1, keepdims=True); zones = sorted({b[6] for b in B}); zi = np.array([zones.index(b[6]) for b in B]); S = np.exp(-(D - near) / .25); Z = np.stack([S[:, zi == i].sum(1) for i in range(len(zones))], 1); Z /= Z.sum(1, keepdims=True)
    # paint: bare skin or fur with a pattern, clothes by zone
    N = C.vnormals(o); sd = int(rng.integers(1 << 30)); Q = P * s; skin, second = colour(rng), colour(rng); dressed = kind == 'biped' and rng.random() < .7; w = np.zeros(len(P)); pat = rng.choice(['belly', 'spots', 'bands', 'patches', 'plain'])
    if pat == 'belly': w = C.ss(.2, -.5, N[:, 2])
    if pat == 'spots': w = C.ss(.25, .45, C.noise(Q, rng.uniform(3, 9), sd))
    if pat == 'bands': w = C.ss(-.15, .15, np.sin((Q[:, 1] if kind != 'biped' else Q[:, 2]) / rng.uniform(1.5, 4) + 2 * C.noise(Q, 12, sd)))
    if pat == 'patches': w = C.ss(-.05, .1, C.fbm(Q, rng.uniform(12, 30), sd))
    bare = C.mix(np.ones((len(P), 3)) * skin, second, w); paint = np.zeros((len(P), 3)); shine = np.zeros(len(P)); own = dict(horn=(colour(rng, .1), .2), eye=(colour(rng, .01, .8), .5), hair=(colour(rng, .01, .4), .15), metal=(np.ones(3) * rng.uniform(.15, .5), .9), cloth=(colour(rng), .05), cloak=(colour(rng), .05), web=(colour(rng, .05), .15)); sh = rng.uniform(.02, .4)
    for i, z in enumerate(zones):
        c, g = own.get(z, (None, sh))
        if c is None and dressed and z in ('torso', 'chest', 'arm', 'leg', 'shin', 'foot', 'forearm') and rng.random() < .75: c, g = colour(rng), rng.choice((.03, .1, .6))
        paint += Z[:, i:i + 1] * (bare if c is None else c); shine += Z[:, i] * g
    raised = sum((Z[:, zones.index(z)] for z in ('metal', 'cloth', 'hair') if z in zones), np.zeros(len(P))); C.displace(o, rng.uniform(.3, 1.) * (raised > .5))
    rest = rough(o, rng, 1.); paint *= np.exp(rng.uniform(.05, .3) * C.fbm(rest, rng.uniform(2, 6), sd + 50) + rng.uniform(0, .35) * C.noise(rest, 1.8, sd + 60))[:, None]; C.attr(o, 'paint', np.clip(paint, .005, .85)); C.attr(o, 'shine', shine); base = C.coords(o) / s; o.data.materials.append(our_material('made', None, (1, 1, 1), rng.uniform(.25, .5)))
    def frame(k):
        q = forward(J, gait(k), base, W) * s; q[:, 2] -= q[:, 2].min(); return [q]
    return [o], [rest], frame, kind


def build(name, rng, size):
    """(objects, frame(k) -> [vertices], action)"""
    f = rigged if name in RIGGED else standing if name in STILL else made; obj, rest, frame, act = f(name, rng, size)
    for o, r in zip(obj, rest):
        C.attr(o, 'restp', r)
        if f is not made: n = len(r); C.attr(o, 'paint', np.ones((n, 3))); C.attr(o, 'shine', np.full(n, rng.uniform(.03, .5)))
    for o in bpy.context.scene.objects:
        if o not in obj: o.hide_render = True
    return obj, frame, act
