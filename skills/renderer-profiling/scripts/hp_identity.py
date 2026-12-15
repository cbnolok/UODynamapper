#!/usr/bin/env python3
"""Pixel identity of a probe's or a change's captures against the baseline's, from `hp_measure.py run --capture`
results: per scene and style, the share of pixels that moved by more than PIXEL_THRESHOLD levels.
  hp_identity.py BASE.json OTHER.json ..."""
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / 'skills/renderer-reference-validation/scripts'))
import visual_harness as vh  # noqa: E402

PIXEL_THRESHOLD = 4


def main():
    if sys.argv[1:2] in (['-h'], ['--help']):
        print(__doc__)
        sys.exit(0)
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    base = {(r['scene'], r['style']): r for r in json.load(open(sys.argv[1])) if 'png_on' in r}
    for proto_path in sys.argv[2:]:
        print('##', Path(proto_path).stem)
        for r in json.load(open(proto_path)):
            b = base.get((r['scene'], r['style']))
            if not b or 'png_on' not in r:
                continue
            a, p = vh.png_rgb(Path(b['png_on'])), vh.png_rgb(Path(r['png_on']))
            if a.shape != p.shape:
                print(r['scene'], r['style'], 'size differs')
                continue
            s = vh.diff_stats(a, p, PIXEL_THRESHOLD)
            print(f"{r['scene']:20s} {r['style']:10s} changed {s['changed_pct']:.3f}% ({s['changed_pixels']}) "
                  f"any {s['any_pct']:.3f}% max {s['max_delta']}")


if __name__ == '__main__':
    main()
