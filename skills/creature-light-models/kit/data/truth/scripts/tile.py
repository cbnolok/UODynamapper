"""tile.py OUT.png COLS CELL FILE...: pictures side by side, for looking only."""
import sys
from PIL import Image, ImageDraw
out, cols, cell, *f = sys.argv[1:]; cols, cell = int(cols), int(cell)
S = Image.new('RGB', (cols * cell, (cell + 14) * ((len(f) + cols - 1) // cols)), (96, 104, 72)); d = ImageDraw.Draw(S)
for i, p in enumerate(f):
    x, y = i % cols * cell, i // cols * (cell + 14); d.text((x + 2, y + 1), p.rsplit('/', 1)[1][:40], fill=(255, 255, 255))
    try: im = Image.open(p).convert('RGBA')
    except Exception as e: d.text((x + 2, y + 20), str(e)[:40], fill=(255, 80, 80)); continue
    im.thumbnail((cell, cell)); S.paste(im, (x, y + 14), im)
S.save(out)
