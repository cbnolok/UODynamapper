"""gridsheet.py DIR OUT TAG...: the three previews of a model with a grid in its own units (labels in thousandths of its largest side)."""
import sys, json
from PIL import Image, ImageDraw
d, out, *tags = sys.argv[1:]; rows = []
for t in tags:
    q = json.load(open(f'{d}/{t}.json')); S = Image.new('RGB', (2100, 720), (60, 66, 50)); dr = ImageDraw.Draw(S)
    for i, (n, ax, ay, sx) in enumerate((('front', 0, 2, 1), ('left', 1, 2, 1), ('top', 0, 1, 1))):
        im = Image.open(f'{d}/{t}-{n}.png').convert('RGBA'); S.paste(im, (i * 700, 20), im); dr.text((i * 700 + 5, 3), f'{t} {n}: across {"xyz"[ax]}, up {"xyz"[ay]}', fill=(255, 255, 0))
        u = q['size'] / 1.1; px = 700 / q['size']
        for k in range(-20, 41):
            v = k * 0.05 * u; X = 350 + sx * (v - q['c'][ax]) * px; Y = 350 - (v - q['c'][ay]) * px; c = (255, 255, 255) if k % 2 == 0 else (120, 130, 110)
            if 0 < X < 700:
                dr.line((i * 700 + X, 20, i * 700 + X, 720), fill=c + (0,) if False else c, width=1) if k % 2 == 0 else None; dr.text((i * 700 + X + 1, 706), str(k * 5), fill=(255, 220, 120))
            if 0 < Y < 700:
                dr.line((i * 700, 20 + Y, i * 700 + 700, 20 + Y), fill=c, width=1) if k % 2 == 0 else None; dr.text((i * 700 + 1, 20 + Y - 11), str(k * 5), fill=(255, 220, 120))
    rows.append(S)
R = Image.new('RGB', (2100, 720 * len(rows)));  [R.paste(r, (0, 720 * i)) for i, r in enumerate(rows)]; R.save(out)
