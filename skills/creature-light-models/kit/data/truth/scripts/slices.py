"""slices.py MODEL.obj ROTZ : after turning the model to face -Y and scaling its largest side to 100, the centres (x, y) and sizes of the pieces at each height."""
import sys, numpy as np
from scipy import ndimage
V = np.array([[float(q) for q in l.split()[1:4]] for l in open(sys.argv[1]) if l.startswith('v ')]); F = np.array([[int(q.split('/')[0]) - 1 for q in l.split()[1:4]] for l in open(sys.argv[1]) if l.startswith('f ')])
a = np.radians(float(sys.argv[2])); V = V @ np.array([[np.cos(a), -np.sin(a), 0], [np.sin(a), np.cos(a), 0], [0, 0, 1]]).T
lo, hi = V.min(0), V.max(0); V = (V - [(lo[0] + hi[0]) / 2, (lo[1] + hi[1]) / 2, lo[2]]) * 100 / (hi - lo).max(); print('lo', V.min(0).round(1), 'hi', V.max(0).round(1))
rng = np.random.default_rng(0); T = V[F]; ar = np.linalg.norm(np.cross(T[:, 1] - T[:, 0], T[:, 2] - T[:, 0]), axis=1); i = rng.choice(len(F), 400000, p=ar / ar.sum()); u = rng.random((400000, 2)); s = u.sum(1) > 1; u[s] = 1 - u[s]
P = T[i, 0] + u[:, :1] * (T[i, 1] - T[i, 0]) + u[:, 1:] * (T[i, 2] - T[i, 0])
for z in (2, 5, 8, 11, 14, 17, 20, 23, 26, 30, 35, 40):
    q = P[np.abs(P[:, 2] - z) < 0.7]
    if len(q) < 20: continue
    G = np.zeros((130, 130), bool); G[((q[:, 0] + 65)).astype(int), ((q[:, 1] + 65)).astype(int)] = True; L, n = ndimage.label(ndimage.binary_closing(G, iterations=1) | G, np.ones((3, 3)))
    l = L[((q[:, 0] + 65)).astype(int), ((q[:, 1] + 65)).astype(int)]
    print('z', z, ' | '.join(f'({(q[l == k][:, 0].min() + q[l == k][:, 0].max()) / 2:.1f},{(q[l == k][:, 1].min() + q[l == k][:, 1].max()) / 2:.1f}) {np.ptp(q[l == k][:, 0]):.0f}x{np.ptp(q[l == k][:, 1]):.0f}' for k in range(1, n + 1) if (l == k).sum() > 15))
