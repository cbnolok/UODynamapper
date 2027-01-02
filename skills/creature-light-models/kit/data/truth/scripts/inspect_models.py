"""blender -b --factory-startup --disable-autoexec --python inspect_models.py -- : what each downloaded file holds."""
import bpy, sys, os
D = os.path.dirname(os.path.dirname(os.path.abspath(__file__))) + '/dl'
def clear():
    bpy.ops.wm.read_factory_settings(use_empty=True)
def report(tag):
    print('=====', tag)
    for o in bpy.data.objects:
        if o.type == 'MESH':
            c = [o.matrix_world @ v.co for v in o.data.vertices]
            lo = [min(q[i] for q in c) for i in range(3)]; hi = [max(q[i] for q in c) for i in range(3)]
            print('MESH', o.name, len(c), 'verts', len(o.data.polygons), 'faces lo', [round(x, 3) for x in lo], 'hi', [round(x, 3) for x in hi], 'mats', [m.name for m in o.data.materials if m], 'uv', [u.name for u in o.data.uv_layers], 'mods', [m.type for m in o.modifiers], 'lic', getattr(o.asset_data, 'license', None) if o.asset_data else None, 'by', getattr(o.asset_data, 'author', None) if o.asset_data else None)
        else: print(o.type, o.name, len(o.data.bones) if o.type == 'ARMATURE' else '', getattr(o.asset_data, 'license', None) if o.asset_data else None)
    for c in bpy.data.collections:
        if c.asset_data: print('COLLECTION', c.name, c.asset_data.license, c.asset_data.author, [o.name for o in c.all_objects][:8])
    for a in bpy.data.actions: print('ACTION', a.name, tuple(a.frame_range))
    for i in bpy.data.images: print('IMAGE', i.name, tuple(i.size))
for g in sorted(os.listdir(D)):
    if g.startswith('gso-'):
        clear(); bpy.ops.wm.obj_import(filepath=f'{D}/{g}/x/meshes/model.obj', up_axis='Z', forward_axis='Y'); report(g)
for f in ('khronos-fox/Fox.glb', 'khronos-cesiumman/CesiumMan.glb', 'babylon-yeti/Yeti.gltf'):
    clear(); bpy.ops.import_scene.gltf(filepath=f'{D}/{f}'); report(f)
import glob
bpy.ops.wm.open_mainfile(filepath=glob.glob(D + '/blender-human/x/*/*.blend')[0], use_scripts=False, load_ui=False); report('human'); print('TEXTS', [t.name for t in bpy.data.texts])
