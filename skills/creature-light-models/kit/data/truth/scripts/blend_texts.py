import bpy, glob, os
f = glob.glob(os.path.dirname(os.path.dirname(os.path.abspath(__file__))) + '/dl/blender-human/x/*/*.blend')[0]
bpy.ops.wm.open_mainfile(filepath=f, use_scripts=False, load_ui=False)
for t in bpy.data.texts: print('TEXT', t.name, repr(t.as_string()[:900]))
