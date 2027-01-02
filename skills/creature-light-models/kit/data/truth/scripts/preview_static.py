"""blender ... --python preview_static.py -- OUTDIR : flat pictures of every candidate from the front (x), the side (y) and the top, in the file's own axes, with a grid.
Emission only, Cycles on the CPU. Used to read joint positions off the grid."""
import bpy, sys, os, glob, json, math
import numpy as np
from mathutils import Vector, Matrix
D = os.path.dirname(os.path.dirname(os.path.abspath(__file__))) + '/dl'; OUT = sys.argv[sys.argv.index('--') + 1]; only = sys.argv[sys.argv.index('--') + 2:]
os.makedirs(OUT, exist_ok=True)
def clear(): bpy.ops.wm.read_factory_settings(use_empty=True)
def setup():
    s = bpy.context.scene; s.render.engine = 'CYCLES'; s.cycles.device = 'CPU'; s.cycles.samples = 8; s.cycles.use_denoising = False; s.render.threads_mode = 'FIXED'; s.render.threads = 4
    s.render.film_transparent = True; s.view_settings.view_transform = 'Standard'; s.render.image_settings.file_format = 'PNG'; s.render.image_settings.color_mode = 'RGBA'
    w = bpy.data.worlds.new('w'); s.world = w; w.use_nodes = True; w.node_tree.nodes['Background'].inputs[0].default_value = (1, 1, 1, 1); w.node_tree.nodes['Background'].inputs[1].default_value = 0.6
    l = bpy.data.objects.new('sun', bpy.data.lights.new('sun', 'SUN')); l.data.energy = 1.5; l.rotation_euler = (0.6, 0.4, 0); s.collection.objects.link(l)
    return s
def shoot(tag, objs):
    s = setup(); dg = bpy.context.evaluated_depsgraph_get(); P = []
    for o in objs:
        e = o.evaluated_get(dg); m = e.to_mesh(); a = np.empty(len(m.vertices) * 3); m.vertices.foreach_get('co', a); a = a.reshape(-1, 3); M = np.array(o.matrix_world); P.append(a @ M[:3, :3].T + M[:3, 3])
    P = np.concatenate(P); lo, hi = P.min(0), P.max(0); c = (lo + hi) / 2; size = (hi - lo).max() * 1.1
    cam = bpy.data.objects.new('cam', bpy.data.cameras.new('cam')); cam.data.type = 'ORTHO'; cam.data.ortho_scale = size; cam.data.clip_end = 1000 * size; s.collection.objects.link(cam); s.camera = cam
    s.render.resolution_x = s.render.resolution_y = 700
    for name, d, up in (('front', (0, -1, 0), 'Z'), ('left', (1, 0, 0), 'Z'), ('top', (0, 0, 1), 'Y')):   # the camera stands at +d
        d = Vector(d); cam.location = Vector(c) + d * size * 3; cam.rotation_euler = (-d).to_track_quat('-Z', 'Y').to_euler() if name != 'top' else (0, 0, 0)
        s.render.filepath = f'{OUT}/{tag}-{name}.png'; bpy.ops.render.render(write_still=True)
    json.dump(dict(lo=lo.tolist(), hi=hi.tolist(), c=c.tolist(), size=float(size)), open(f'{OUT}/{tag}.json', 'w'))
def fix_tex(folder):
    for m in bpy.data.materials:
        if not m.use_nodes: continue
        for n in m.node_tree.nodes:
            if n.type == 'TEX_IMAGE': n.image = bpy.data.images.load(folder + '/x/materials/textures/texture.png')
if __name__ == '__main__':
    for g in sorted(os.listdir(D)):
        if g.startswith('gso-') and (not only or any(k in g for k in only)):
            clear(); bpy.ops.wm.obj_import(filepath=f'{D}/{g}/x/meshes/model.obj', up_axis='Z', forward_axis='Y'); fix_tex(f'{D}/{g}'); shoot(g[4:], [o for o in bpy.data.objects if o.type == 'MESH'])
    for f in ('khronos-fox/Fox.glb', 'khronos-cesiumman/CesiumMan.glb'):
        if only and not any(k in f for k in only): continue
        clear(); bpy.ops.import_scene.gltf(filepath=f'{D}/{f}')
        for o in list(bpy.data.objects):
            if o.name.startswith('Icosphere'): bpy.data.objects.remove(o)
        shoot(f.split('/')[1][:-4], [o for o in bpy.data.objects if o.type == 'MESH'])
    if not only or 'human' in only:
        for n in ('GEO-body_male_realistic', 'GEO-body_female_realistic'):
            clear()
            with bpy.data.libraries.load(glob.glob(D + '/blender-human/x/*/*.blend')[0]) as (a, b): b.objects = [n]
            o = bpy.data.objects[n]; bpy.context.scene.collection.objects.link(o); o.location.x = 0
            for m in o.modifiers: print(n, m.type, getattr(m, 'total_levels', None), getattr(m, 'levels', None), getattr(m, 'render_levels', None))
            bpy.context.view_layer.update(); shoot(n[4:], [o])
