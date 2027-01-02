import bpy, sys, numpy as np
f = sys.argv[sys.argv.index('--') + 1]
bpy.ops.wm.read_factory_settings(use_empty=True); bpy.ops.import_scene.gltf(filepath=f)
bpy.context.view_layer.update()
for o in bpy.data.objects:
    if o.type == 'MESH':
        a = np.array([o.matrix_world @ v.co for v in o.data.vertices]); mats = [m.name for m in o.data.materials]
        print('MESH', o.name, len(a), 'faces', len(o.data.polygons), 'lo', a.min(0).round(2), 'hi', a.max(0).round(2), mats, 'groups', len(o.vertex_groups), 'parent', o.parent and o.parent.name)
for m in bpy.data.materials:
    if m.use_nodes: print('MAT', m.name, [(n.name, n.image.name, tuple(n.image.size), n.image.filepath) for n in m.node_tree.nodes if n.type == 'TEX_IMAGE'])
for o in bpy.data.objects:
    if o.type == 'ARMATURE':
        print('ARM', o.name, 'scale', tuple(round(x, 3) for x in o.matrix_world.to_scale()))
        for b in o.data.bones: print('  B', b.name, '<-', b.parent.name if b.parent else None, tuple(round(x, 2) for x in o.matrix_world @ b.head_local))
for a in bpy.data.actions: print('ACT', a.name, tuple(a.frame_range))
