"""Parts of the geometry renders that shrink.py needs: reading a multilayer EXR, and the overlap of body parts."""
import json
import numpy as np
from scipy import ndimage
OVER = 3              # subpixels to a texel, each way
PART_GAP = 3.0        # texels of depth between the two sides of a part edge
MIN_RUN = 5           # texels of an edge


def read(path):
    import OpenEXR
    g = json.load(open(path[:-4] + '.json')); f = OpenEXR.File(path, separate_channels=True); d = {}
    for p in f.parts:
        for k, v in p.channels.items(): d[k] = np.asarray(v.pixels, np.float32)
    return d, g


def channels(d, name, n='RGB'):
    out = []
    for c in n:
        k = [q for q in d if q.split('.')[-2:] == [name, c]]; out.append(d[k[0]])
    return np.stack(out, -1)


def gaps(z, cov, nx, ny, nz):
    """Overlap between each subpixel and its right / lower neighbour in texels, positive when the neighbour is further; what the further side's own slope explains is taken off."""
    sl = 1 / OVER; out = []
    sx = np.clip(nx / np.maximum(nz, .05), -20, 20) * sl; sy = np.clip(-ny / np.maximum(nz, .05), -20, 20) * sl      # change of depth per subpixel to the right and down
    for ax, s in ((1, sx), (0, sy)):
        a = [slice(None)] * 2; b = [slice(None)] * 2; a[ax] = slice(None, -1); b[ax] = slice(1, None); a, b = tuple(a), tuple(b)
        dz = np.where(cov[a] & cov[b], z[b] - z[a], 0.); far = np.where(dz > 0, s[b], s[a]); g = np.sign(dz) * np.maximum(np.abs(dz) - np.maximum(np.sign(dz) * far, 0), 0); out.append(g)
    return out


def long_enough(m, n=MIN_RUN):
    l, k = ndimage.label(m, np.ones((3, 3), int)); c = np.bincount(l.ravel()); c[0] = 0; return c[l] >= n
