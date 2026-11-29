#!/usr/bin/env python3
"""Pixel identity of prototype captures against the baseline's: hp_identity.py BASE.json PROTO.json ..."""
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / 'skills/renderer-reference-validation/scripts'))
import visual_harness as vh  # noqa: E402

PIXEL_THRESHOLD = 4


def main():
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
