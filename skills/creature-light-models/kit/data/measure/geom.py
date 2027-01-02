"""Rough normals from the silhouettes alone: a smoothed visual hull (five views) and a per-view inflation.

World axes: X right, Y away, Z up with the creature seen from direction 3. The camera is a true orthographic one
(unit pixels, no vertical stretch): a renderer writes square pixels, so the pitch b is the only unknown.
Camera axes of a normal: x right, y up on the screen, z towards the viewer."""
import numpy as np
from scipy import ndimage
from scipy.sparse import csr_matrix
from scipy.sparse.linalg import spsolve

STEP = 1.0


def axes_of(view, pitch, sign=1):
    a, b = np.radians((sign * 45 * (view - 3), pitch))
    right = np.array([np.cos(a), np.sin(a), 0.])
    away = np.array([-np.sin(a), np.cos(a), 0.])
    up = np.array([0, 0, 1.])
    return right, away * np.sin(b) + up * np.cos(b), away * np.cos(b) - up * np.sin(b)   # right, screen up, forward


def signed(mask, pad):
    m = np.pad(mask, pad)
    d = ndimage.distance_transform_edt(~m) - ndimage.distance_transform_edt(m)
    return (d - 0.5 * np.sign(d)).astype(np.float32)


def hull(sils, pitch, sign=1, step=STEP, margin=0.65, bounds=None):
    """sils: {view: (mask, pivot)}. Returns field (px, <0 inside), origin, step."""
    if bounds is None:
        R = max(max(p[0], m.shape[1] - p[0]) for m, p in sils.values()) + 3
        top = max(p[1] for m, p in sils.values()); bot = max(m.shape[0] - p[1] for m, p in sils.values())
        zhi = min(top / np.cos(np.radians(pitch)) + 3 + 0.5 * R * np.tan(np.radians(pitch)), 2 * top + 5)
        lo, hi = np.array([-R, -R, -bot - 0.7 * R * np.sin(np.radians(pitch)) - 3]), np.array([R, R, zhi])
    else:
        lo, hi = bounds
    n = np.ceil((hi - lo) / step).astype(int) + 1
    ax = [lo[i] + step * np.arange(n[i]) for i in range(3)]
    X, Y = np.meshgrid(ax[0], ax[1], indexing='ij')
    field = np.full(tuple(n), -1e3, np.float32)
    PAD = 6
    for v, (mask, piv) in sils.items():
        r, u, f = axes_of(v, pitch, sign)
        d = signed(mask, PAD)
        cu = (r[0] * X + r[1] * Y)[:, :, None] + piv[0] - 0.5 + PAD
        cv = -(u[0] * X + u[1] * Y)[:, :, None] - u[2] * ax[2][None, None] + piv[1] - 0.5 + PAD
        cu = np.broadcast_to(cu, cv.shape)
        s = ndimage.map_coordinates(d, [cv, cu], order=1, mode='constant', cval=20.)
        np.maximum(field, s.astype(np.float32) - margin, out=field)
    return field, lo, step


def raycast(vol, origin, step, view, pitch, shape, piv, sign=1, grad=None, level=0.0):
    """First crossing of vol < level along each pixel's ray. Returns hit mask, world points, world normals (from grad)."""
    r, u, f = axes_of(view, pitch, sign)
    H, W = shape
    x = np.arange(W) + 0.5 - piv[0]
    h = -(np.arange(H) + 0.5 - piv[1])
    base = x[None, :, None] * r + h[:, None, None] * u
    ext = np.array(vol.shape) * step
    corners = origin + ext * np.array([[i, j, k] for i in (0, 1) for j in (0, 1) for k in (0, 1)])
    t0, t1 = (corners @ f).min(), (corners @ f).max()
    ts = np.arange(t0, t1, step)
    hit = np.zeros((H, W), bool); T = np.zeros((H, W)); prev = np.full((H, W), 1e3)
    for t in ts:
        p = (base + t * f - origin) / step
        s = ndimage.map_coordinates(vol, np.moveaxis(p, -1, 0), order=1, mode='constant', cval=1e3)
        new = (~hit) & (s < level)
        fr = np.clip((prev - level) / np.maximum(prev - s, 1e-6), 0, 1)
        T[new] = (t - step + fr * step)[new] if np.ndim(fr) else 0
        hit |= new; prev = s
    P = base + T[..., None] * f
    if grad is None:
        return hit, P, None
    q = np.moveaxis((P - origin) / step, -1, 0)
    nrm = np.stack([ndimage.map_coordinates(g, q, order=1, mode='nearest') for g in grad], -1)
    nrm /= np.maximum(np.linalg.norm(nrm, axis=-1, keepdims=True), 1e-9)
    return hit, P, nrm


def to_camera(nw, view, pitch, sign=1):
    r, u, f = axes_of(view, pitch, sign)
    return np.stack((nw @ r, nw @ u, -(nw @ f)), -1)


def to_world(nc, view, pitch, sign=1):
    r, u, f = axes_of(view, pitch, sign)
    return nc[..., :1] * r + nc[..., 1:2] * u - nc[..., 2:3] * f


def smooth_volume(field, sigma, step=STEP, clip=3.0):
    """Occupancy-like volume (clipped distance), blurred: rounds the ridges of the hull."""
    s = ndimage.gaussian_filter(np.clip(field, -clip, clip), sigma / step)
    return s, np.gradient(s)


def inflate(mask, soften=1.0):
    """Normals of the surface h = sqrt(membrane), membrane solving laplace = -4 with 0 on the silhouette.
    A disc gives exactly a hemisphere."""
    m = np.pad(mask, 1)
    idx = -np.ones(m.shape, int); ys, xs = np.nonzero(m); n = len(ys); idx[ys, xs] = np.arange(n)
    rows, cols, vals = [np.arange(n)], [np.arange(n)], [np.full(n, 4.)]
    for dy, dx in ((0, 1), (0, -1), (1, 0), (-1, 0)):
        j = idx[ys + dy, xs + dx]; k = j >= 0
        rows.append(np.nonzero(k)[0]); cols.append(j[k]); vals.append(np.full(k.sum(), -1.))
    A = csr_matrix((np.concatenate(vals), (np.concatenate(rows), np.concatenate(cols))), shape=(n, n))
    w = spsolve(A, np.full(n, 4.))
    F = np.zeros(m.shape); F[ys, xs] = w
    gy, gx = np.gradient(F)
    h = np.sqrt(np.maximum(F, 0))
    nrm = np.stack((-gx, gy, 2 * h), -1)      # grad sqrt(F) = grad F / (2 sqrt F)
    if soften:
        nrm = np.stack([ndimage.gaussian_filter(nrm[..., k] * m, soften) for k in range(3)], -1)
    nrm /= np.maximum(np.linalg.norm(nrm, axis=-1, keepdims=True), 1e-9)
    return nrm[1:-1, 1:-1], h[1:-1, 1:-1]
