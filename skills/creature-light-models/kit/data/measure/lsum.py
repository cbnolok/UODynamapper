import json, numpy as np
o = json.load(open('light.json'))
for tag, f in (('synthetic, true light on the camera', lambda c: c.endswith(':cam')), ('synthetic, true light on the body', lambda c: c.endswith(':body')), ('Enhanced', lambda c: c.startswith('ec')), ('Classic', lambda c: c.startswith('cc'))):
    R = [r[4] for r in o if f(r[0])]
    m = lambda k: np.mean([r[k] for r in R])
    hc = np.array([[h['gain_cam'] for h in r['hold'].values()] for r in R]); hb = np.array([[h['gain_body'] for h in r['hold'].values()] for r in R])
    pv = np.array([[x[3] for x in r['per_view'].values()] for r in R])   # clips, views, 3
    az = np.degrees(np.arctan2(pv[..., 0], pv[..., 2]))
    # slope of the horizontal light direction (camera axes) against facing: left/right component only
    lr = pv[..., 0]
    spread = []
    for p in pv:
        mean = p.mean(0) / np.linalg.norm(p.mean(0)); spread.append(np.degrees(np.arccos(np.clip(p @ mean, -1, 1))).mean())
    print(f"{tag}: clips {len(R)} R2 paint {m('paint'):.2f} light {m('light_only'):.2f} cam {m('cam'):.2f} body {m('body'):.2f} any {m('any_cam'):.2f}; held-out facing gain over paint: camera {hc.mean():.2f} (per facing {hc.mean(0).round(2)}, positive {int((hc>0).sum())}/{hc.size}) body {hb.mean():.2f} ({hb.mean(0).round(2)}); camera better in {int((hc>hb).sum())}/{hc.size}")
    print(f"    per facing light x component (screen right) mean {lr.mean(0).round(2)}; from the left in {int((lr<0).sum())}/{lr.size}; mean angle between the five facings' lights and their mean {np.mean(spread):.0f} deg; D mean {np.mean([r['cam_D'] for r in R]):.2f}")
