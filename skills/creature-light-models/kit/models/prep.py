"""Sprites to model pictures and back.

What the first run on a CPU taught (it used Lotus, StableNormal turbo and SuperMat on sprites of 60 to 220 texels):
- Enlarge by a whole factor, 3 or 4, with Lanczos. The networks were trained on pictures of 512 to 768 pixels; at the native size they see nothing.
- Spread the body's own colours under the transparent texels first, or the filter mixes black into the outline.
- Use the same canvas and the same factor for every frame of a clip, with the ground point at the same place. Otherwise the map jumps from frame to frame.
- Canvas sides must be multiples of 64: the picture is reduced 8 times by the encoder and 8 times more inside the network.
- Bring the map back by averaging over each texel, weighted with the alpha of the frame."""
import numpy as np
from PIL import Image
from scipy import ndimage
from kitlib import to_linear, to_srgb

GRID = 64                 # canvas sides are multiples of this
CELL = 8                  # pixels of one latent cell
MARGIN = 16               # least ground around the body, pixels
BORDER = 3                # latent cells decoded around the body
BOX_STEP = 8              # the decoded box grows to multiples of so many cells, which keeps the number of different shapes small (each new shape compiles kernels)
PAD = 4                   # texels of border while enlarging, so that the filter sees ground and not the edge of the crop
FILTERS = {'lanczos': Image.LANCZOS, 'bicubic': Image.BICUBIC, 'bilinear': Image.BILINEAR}
DEFAULT = dict(scale=4, how='lanczos', min_side=128, bg=0.5, blur=0.0, flip=False)


def extents(rows):
    """Box around all frames, relative to the ground point: left, top, right, bottom"""
    b = np.array([(-f.pivot[0], -f.pivot[1], f.im.shape[1] - f.pivot[0], f.im.shape[0] - f.pivot[1]) for f in rows])
    return b[:, 0].min(), b[:, 1].min(), b[:, 2].max(), b[:, 3].max()


def side(texels, scale, min_side):
    return int(np.ceil(max(texels * scale + 2 * MARGIN, min_side) / GRID) * GRID)


def canvas_for(rows, scale, min_side):
    """Height, width, and the canvas position x, y of the ground point"""
    l, t, r, b = extents(rows); H, W = side(b - t, scale, min_side), side(r - l, scale, min_side)
    return H, W, int((W - (r - l) * scale) // 2 - l * scale), int((H - (b - t) * scale) // 2 - t * scale)


def latent_box(rows, scale, cv):
    """The part of the canvas that holds the bodies, in latent cells: y0, y1, x0, x1. Only this part is decoded."""
    H, W, ox, oy = cv; l, t, r, b = extents(rows)

    def span(lo, hi, n):
        lo, hi = lo // CELL - BORDER, -(-hi // CELL) + BORDER
        grow = -(-(hi - lo) // BOX_STEP) * BOX_STEP - (hi - lo); lo -= grow // 2; hi += grow - grow // 2
        return int(max(lo, 0)), int(min(hi, n))
    return span(oy + t * scale, oy + b * scale, H // CELL) + span(ox + l * scale, ox + r * scale, W // CELL)


def bleed(rgb, a):
    solid = a >= 0.5
    if not solid.any():
        return rgb
    i = ndimage.distance_transform_edt(~solid, return_distances=False, return_indices=True)
    return np.where(solid[..., None], rgb, rgb[i[0], i[1]])


def enlarge(q, scale, how):
    size = (q.shape[1] * scale, q.shape[0] * scale)
    return np.asarray(Image.fromarray(q.astype(np.float32)).resize(size, FILTERS[how]))


def place(f, scale, cv, how='lanczos', bg=0.5, blur=0.0, **_):
    """One frame on its canvas: HxWx3, sRGB 0..1"""
    x = f.im.astype(np.float32) / 255; c, a = x[..., :3], x[..., 3]
    if blur:
        w = ndimage.gaussian_filter(a, blur); c = np.clip(np.stack([ndimage.gaussian_filter(c[..., k] * a, blur) for k in range(3)], -1) / np.maximum(w, 1e-4)[..., None], 0, 1)
    c = np.pad(bleed(c, a), ((PAD, PAD), (PAD, PAD), (0, 0)), 'edge'); P = PAD * scale
    c = np.clip(np.stack([enlarge(c[..., k], scale, how) for k in range(3)], -1), 0, 1)[P:-P, P:-P]
    a = np.clip(enlarge(np.pad(a, PAD), scale, how), 0, 1)[P:-P, P:-P, None]
    H, W, ox, oy = cv; pic = np.full((H, W, 3), bg, np.float32); y, x = oy - f.pivot[1] * scale, ox - f.pivot[0] * scale
    s = pic[y:y + c.shape[0], x:x + c.shape[1]]; s[...] = c * a + s * (1 - a)
    return pic


def take(out, f, scale, cv):
    """The part of a map (HxWxC) under a frame, at sprite size"""
    H, W, ox, oy = cv; h, w = f.im.shape[:2]; y, x = oy - f.pivot[1] * scale, ox - f.pivot[0] * scale
    P = PAD * scale; a = np.clip(enlarge(np.pad(f.im[..., 3].astype(np.float32) / 255, PAD), scale, 'bicubic'), 0, 1)[P:-P, P:-P, None] + 1e-3
    box = lambda z: z.reshape(h, scale, w, scale, -1).mean((1, 3))
    return box(out[y:y + h * scale, x:x + w * scale] * a) / box(a)
