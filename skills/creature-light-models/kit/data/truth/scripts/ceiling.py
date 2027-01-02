"""ceiling.py OUT : what a perfect normal map would give: each source frame divided by the plain Enhanced light of its TRUE normals and lit the Classic way with them.
What is left is what no normal map can remove: burnt texels, cast shadows, the dark of folds, gloss. Second folder: the true paint under the Classic light of the true normals."""
import json, os, sys; T = os.path.dirname(os.path.dirname(os.path.abspath(__file__))); sys.path[:0] = [T + '/../measure']
import numpy as np
from PIL import Image
import common as cm
u = lambda l: np.array(l) / np.linalg.norm(l); E, C = u((-.27, .82, .50)), u((-.03, .24, .97)); out = sys.argv[1]
for clip in sorted(os.listdir(T + '/frames')):
    for v in json.load(open(f'{T}/frames/{clip}/manifest.json'))['views']:
        for s in v['slots']:
            im = np.asarray(Image.open(f"{T}/frames/{clip}/{s['png']}")); m = f"{T}/maps/{clip}/{s['png'][:-4]}"; n = np.asarray(Image.open(m + '.normal.png').convert('RGB')) / 127.5 - 1; n /= np.linalg.norm(n, axis=-1, keepdims=True); p = cm.linear(np.asarray(Image.open(m + '.albedo.png').convert('RGB')))
            e, c = .24 + .76 * np.maximum(n @ E, 0), .5 + .5 * np.maximum(n @ C, 0)
            for k, x in (('true-normals', cm.linear(im[..., :3]) / e[..., None] * c[..., None] * .5), ('true-paint', p * c[..., None])):
                f = f"{out}/{k}/{clip}/{s['png']}"; os.makedirs(os.path.dirname(f), exist_ok=True); Image.fromarray(np.dstack((np.round(255 * cm.encode(x)).astype(np.uint8) * (im[..., 3:] > 0), im[..., 3]))).save(f, compress_level=1)
