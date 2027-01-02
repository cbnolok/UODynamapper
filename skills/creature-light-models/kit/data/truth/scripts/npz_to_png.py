"""npz_to_png.py TAG_FOLDER OUT KEY [SIGNS] : the npz files of run.py as the PNG folders score_truth.py takes. KEY normal (signs such as=-1,1,1 bring it to x right, y up, z viewer) or albedo (stored as it comes: SuperMat sRGB; Marigold linear, score with --albedo-linear)."""
import os, re, sys
import numpy as np
from PIL import Image
src, out, key = sys.argv[1:4]; sg = np.array([float(x) for x in (sys.argv[4].lstrip('=') if len(sys.argv) > 4 else '1,1,1').split(',')]); n = 0
for f in sorted(os.listdir(src)):
    m = re.fullmatch(r'(.+)-(\d)-(\d+)\.npz', f)
    if not m: continue
    a = np.load(f'{src}/{f}')[key].astype(np.float32); p = f'{out}/{m[1]}/view-{m[2]}/{int(m[3]):03d}.{key}.png'; os.makedirs(os.path.dirname(p), exist_ok=True)
    if key == 'normal': a = a * sg; a = a / np.maximum(np.linalg.norm(a, axis=-1, keepdims=True), 1e-6) * .5 + .5
    Image.fromarray(np.round(np.clip(a, 0, 1) * 255).astype(np.uint8)).save(p); n += 1
print(n, 'maps')
