"""blender -b --factory-startup --disable-autoexec -t 4 --python render.py -- NAME OUTDIR [walk0,walk1,...,stand1] [views 34567] [over 3] [samples 24]
One multilayer EXR per frame and facing (over x over subpixels per texel) and a JSON with the picture's geometry. Cycles on the CPU, direct light only."""
import bpy, json, math, os, sys, time
import numpy as np
from mathutils import Matrix, Vector
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import creatures as C

A = sys.argv[sys.argv.index('--') + 1:]; name, out = A[0], A[1]; todo = A[2].split(',') if len(A) > 2 else [f'walk{k}' for k in range(C.STEPS)] + [f'stand{k}' for k in range(C.STANDS)]
views = [int(c) for c in (A[3] if len(A) > 3 else '34567')]; over = int(A[4]) if len(A) > 4 else 3; samples = int(A[5]) if len(A) > 5 else 24
PITCH = 45.; ENHANCED, CLASSIC = (-.27, .82, .50), (-.03, .24, .97); SOFT = 14.   # light directions: x right, y up, z to the viewer; angular size of the suns in degrees

bpy.ops.wm.read_factory_settings(use_empty=True); t0 = time.time(); b = C.BODIES[name](); os.makedirs(out, exist_ok=True); S = bpy.context.scene; print(name, 'built in', round(time.time() - t0, 1), 's')
for o in S.objects:
    if o.type == 'MESH' and o not in b['meshes']: o.hide_render = True
S.render.engine = 'CYCLES'; c = S.cycles; c.device = 'CPU'; c.samples = samples; c.use_adaptive_sampling = False; c.use_denoising = False; c.max_bounces = 0; c.diffuse_bounces = c.glossy_bounces = c.transmission_bounces = 0; c.transparent_max_bounces = 8
c.pixel_filter_type = 'BOX'; c.filter_width = 1.; S.render.film_transparent = True; S.render.threads_mode = 'FIXED'; S.render.threads = 4; S.render.resolution_percentage = 100
im = S.render.image_settings
if hasattr(im, 'media_type'): im.media_type = 'MULTI_LAYER_IMAGE'
im.file_format = 'OPEN_EXR_MULTILAYER'; im.color_depth = '16'; im.exr_codec = 'ZIP'
V = S.view_layers[0]; V.use_pass_z = False
for n, k in (('paint', 'COLOR'), ('nrm', 'COLOR'), ('shine', 'VALUE')): a = V.aovs.add(); a.name = n; a.type = k
for n in ('sunE', 'sunC', 'sky'): V.lightgroups.add(name=n)
W = bpy.data.worlds.new('w'); S.world = W; W.use_nodes = True; bg = [n for n in W.node_tree.nodes if n.type == 'BACKGROUND'][0]; bg.inputs[0].default_value = (1, 1, 1, 1); bg.inputs[1].default_value = 1.; W.lightgroup = 'sky'
suns = []
for n in ('sunE', 'sunC'):
    l = bpy.data.lights.new(n, 'SUN'); l.energy = math.pi; l.angle = math.radians(SOFT); o = bpy.data.objects.new(n, l); S.collection.objects.link(o); o.lightgroup = n; suns.append(o)
cam = bpy.data.cameras.new('cam'); cam.type = 'ORTHO'; cam.clip_end = 5000; co = bpy.data.objects.new('cam', cam); S.collection.objects.link(co); S.camera = co


def turned(z_axis, up):
    """Rotation whose local +z is z_axis and local +y is near up."""
    z = Vector(z_axis).normalized(); x = Vector(up).cross(z).normalized(); return Matrix((x, z.cross(x), z)).transposed().to_4x4()


def lowest():
    bpy.context.view_layer.update(); r = b['rig']; f = b.get('feet', 'ft').split(); return min((r.matrix_world @ p).z for q in r.pose.bones if any(q.name.startswith(n) for n in f) for p in (q.head, q.tail))


rest = None
for job in todo:
    act, k = job[:-1], int(job[-1]); rot = b['pose'](act, k)
    if rot is not None:
        if rest is None: C.pose(b['rig'], {}); rest = lowest()
        C.pose(b['rig'], rot); C.pose(b['rig'], rot, (0, 0, rest - lowest()))
    bpy.context.view_layer.update(); dg = bpy.context.evaluated_depsgraph_get(); P = []
    for o in b['meshes']:
        e = o.evaluated_get(dg); m = e.to_mesh(); q = np.empty(len(m.vertices) * 3, np.float32); m.vertices.foreach_get('co', q); M = np.array(e.matrix_world); P.append(q.reshape(-1, 3) @ M[:3, :3].T + M[:3, 3]); e.to_mesh_clear()
    P = np.concatenate(P)
    for v in views:
        a, p = math.radians(45 * (v - 3)), math.radians(PITCH); right = np.array((math.cos(a), math.sin(a), 0)); away = np.array((-math.sin(a), math.cos(a), 0)); up = away * math.sin(p) + np.array((0, 0, 1)) * math.cos(p); fwd = away * math.cos(p) - np.array((0, 0, 1)) * math.sin(p)
        x, y = P @ right, P @ up; x0, x1, y0, y1 = math.floor(x.min()) - 2, math.ceil(x.max()) + 2, math.floor(y.min()) - 2, math.ceil(y.max()) + 2; w, h = x1 - x0, y1 - y0
        S.render.resolution_x, S.render.resolution_y = w * over, h * over; cam.ortho_scale = max(w, h); R = turned(-fwd, up); co.matrix_world = Matrix.Translation(Vector(right * (x0 + x1) / 2 + up * (y0 + y1) / 2 - fwd * 1500)) @ R
        for o, l in zip(suns, (ENHANCED, CLASSIC)): o.matrix_world = turned(right * l[0] + up * l[1] - fwd * l[2], right)
        f = f'{out}/{job}-{v}'; S.render.filepath = f + '.exr'; S.render.use_file_extension = False; t = time.time(); bpy.ops.render.render(write_still=True)
        json.dump(dict(name=name, action=act, k=k, view=v, over=over, size=[w, h], pivot=[-x0, y1], right=right.tolist(), up=up.tolist(), back=(-fwd).tolist()), open(f + '.json', 'w')); print('RENDERED', name, job, v, (w, h), round(time.time() - t, 1), 's', flush=True)
