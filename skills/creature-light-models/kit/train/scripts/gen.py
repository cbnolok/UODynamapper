"""blender -b --factory-startup --disable-autoexec -t 2 --python gen.py -- OUT NAME[:SEED],... [--frames 3] [--views 4] [--samples 16] [--still]
Renders each body at some neighbouring frames of its walk and some facings. NAME is one of bodies.RIGGED or bodies.STILL, or made (then the seed makes the body).
Per frame one multilayer EXR, 3 x 3 subpixels to a texel, and a JSON, as data/truth/scripts/render.py writes them, plus depth, the place on the resting body and the face's own normal. CPU only."""
import argparse, bpy, json, math, os, re, sys, time, zlib
import numpy as np
from mathutils import Matrix, Vector
sys.dont_write_bytecode = True; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import bodies as B, creatures as C
p = argparse.ArgumentParser(); p.add_argument('out'); p.add_argument('names'); p.add_argument('--frames', type=int, default=3); p.add_argument('--views', type=int, default=4); p.add_argument('--samples', type=int, default=16); p.add_argument('--threads', type=int, default=2); p.add_argument('--still', action='store_true'); p.add_argument('--size', type=float); p.add_argument('--device', default='CPU', choices=('CPU', 'HIP', 'OPTIX'))
a = p.parse_args(sys.argv[sys.argv.index('--') + 1:])
from where import MARKER
OVER = 3; PITCH = 45.; ENHANCED, CLASSIC = (-.27, .82, .50), (-.03, .24, .97); SOFT = 14.; BACK = 1500
SIZES = (75, 165)          # texels, the longest side of the resting body
TILT, SOFTNESS = 5., (9, 20)   # how far the Enhanced light is turned at random, degrees (one sigma), and the size of its sun


def wait():
    t = time.time()
    while os.path.exists(MARKER) and time.time() - t < 3000:
        m = re.search(r'pid\s*[=:]?\s*(\d+)', open(MARKER).read())
        if m and not os.path.exists('/proc/' + m.group(1)): break
        time.sleep(3)


def turned(z_axis, up):
    z = Vector(z_axis).normalized(); x = Vector(up).cross(z).normalized(); return Matrix((x, z.cross(x), z)).transposed().to_4x4()


def scene():
    S = bpy.context.scene; S.render.engine = 'CYCLES'; c = S.cycles; c.device = 'CPU'
    if a.device != 'CPU': q = bpy.context.preferences.addons['cycles'].preferences; q.compute_device_type = a.device; q.get_devices(); [setattr(d, 'use', d.type == a.device) for d in q.devices]; c.device = 'GPU'
    c.samples = a.samples; c.use_adaptive_sampling = False; c.use_denoising = False; c.max_bounces = c.diffuse_bounces = c.glossy_bounces = c.transmission_bounces = 0; c.transparent_max_bounces = 2; c.pixel_filter_type = 'BOX'; c.filter_width = 1.; S.render.film_transparent = True; S.render.threads_mode = 'FIXED'; S.render.threads = a.threads; S.render.resolution_percentage = 100; S.render.use_persistent_data = True
    im = S.render.image_settings; im.media_type = 'MULTI_LAYER_IMAGE'; im.file_format = 'OPEN_EXR_MULTILAYER'; im.color_depth = '32'; im.exr_codec = 'ZIP'; V = S.view_layers[0]; V.use_pass_z = True
    for n, k in (('paint', 'COLOR'), ('nrm', 'COLOR'), ('shine', 'VALUE'), ('rest', 'COLOR'), ('tnrm', 'COLOR')): q = V.aovs.add(); q.name = n; q.type = k
    for n in ('sunE', 'sunC', 'sky'): V.lightgroups.add(name=n)
    W = bpy.data.worlds.new('w'); S.world = W; W.use_nodes = True; bg = [n for n in W.node_tree.nodes if n.type == 'BACKGROUND'][0]; bg.inputs[0].default_value = (1, 1, 1, 1); bg.inputs[1].default_value = 1.; W.lightgroup = 'sky'; suns = []
    for n in ('sunE', 'sunC'): l = bpy.data.lights.new(n, 'SUN'); l.energy = math.pi; l.angle = math.radians(SOFT); o = bpy.data.objects.new(n, l); S.collection.objects.link(o); o.lightgroup = n; suns.append(o)
    cam = bpy.data.cameras.new('cam'); cam.type = 'ORTHO'; cam.clip_end = 5000; co = bpy.data.objects.new('cam', cam); S.collection.objects.link(co); S.camera = co; return S, suns, cam, co


for item in a.names.split(','):
    name, _, seed = item.partition(':'); seed = int(seed or 0); tag = f'{name}-{seed}'; out = f'{a.out}/{tag}'
    if os.path.exists(out + '/done.json'): continue
    wait(); rng = np.random.default_rng(zlib.crc32(tag.encode())); bpy.ops.wm.read_factory_settings(use_empty=True); t0 = time.time(); size = a.size or math.exp(rng.uniform(*np.log(SIZES)))
    try: obj, frame, act = B.build(name, rng, size)
    except Exception as e: print('FAILED', tag, repr(e), flush=True); continue
    os.makedirs(out, exist_ok=True); S, suns, cam, co = scene(); tb = time.time() - t0; d = rng.normal(0, math.radians(TILT), 3); enh = np.array(Matrix.Rotation(d[0], 3, 'X') @ Matrix.Rotation(d[1], 3, 'Y') @ Matrix.Rotation(d[2], 3, 'Z') @ Vector(ENHANCED).normalized()); suns[0].data.angle = math.radians(rng.uniform(*SOFTNESS))
    k0 = int(rng.integers(8)); views = [4] if a.still else sorted(rng.choice(np.arange(8), a.views, replace=False).tolist()); tr = []; n = sum(len(o.data.vertices) for o in obj)
    for k in range(1 if a.still else a.frames):
        P = frame(k0 + k)
        for o, q in zip(obj, P): C.set_coords(o, q)
        P = np.concatenate(P); bpy.context.view_layer.update()
        for v in views:
            an, pi = math.radians(45 * (v - 3)), math.radians(PITCH); right = np.array((math.cos(an), math.sin(an), 0)); away = np.array((-math.sin(an), math.cos(an), 0)); up = away * math.sin(pi) + np.array((0, 0, 1)) * math.cos(pi); fwd = away * math.cos(pi) - np.array((0, 0, 1)) * math.sin(pi); x, y = P @ right, P @ up; x0, x1, y0, y1 = math.floor(x.min()) - 2, math.ceil(x.max()) + 2, math.floor(y.min()) - 2, math.ceil(y.max()) + 2; w, h = x1 - x0, y1 - y0
            S.render.resolution_x, S.render.resolution_y = w * OVER, h * OVER; cam.ortho_scale = max(w, h); co.matrix_world = Matrix.Translation(Vector(right * (x0 + x1) / 2 + up * (y0 + y1) / 2 - fwd * BACK)) @ turned(-fwd, up)
            for o, l in zip(suns, (enh, CLASSIC)): o.matrix_world = turned(right * l[0] + up * l[1] - fwd * l[2], right)
            f = f'{out}/{k}-{v}'; S.render.filepath = f + '.exr'; S.render.use_file_extension = False; t = time.time(); bpy.ops.render.render(write_still=True); tr.append(time.time() - t); json.dump(dict(name=tag, k=k, view=v, over=OVER, size=[w, h], pivot=[-x0, y1], right=right.tolist(), up=up.tolist(), back=(-fwd).tolist()), open(f + '.json', 'w'))
    json.dump(dict(name=tag, action=act, size=size, vertices=n, light=enh.tolist(), frames=len(tr), build=tb, render=float(np.mean(tr)), total=time.time() - t0), open(out + '/done.json', 'w')); print('DONE', tag, act, 'size', round(size), 'vertices', n, 'built in', round(tb, 1), 's,', len(tr), 'frames', round(float(np.mean(tr)), 2), 's each', flush=True)
