#!/usr/bin/env python3
"""The largest pixel shaders' RADV statistics of each launch under work/hp-<label>: hp_stats.py LABEL ..."""
import os
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / 'skills/renderer-profiling/scripts'))
import shader_stats  # noqa: E402

ROOT = Path(os.environ.get('HP_SCRATCH', '/home/claudio/rust-target/uodynamapper-scratch/hidden-pixels')) / 'work'
SHOWN = 3
KEYS = ('stage', 'instructions', 'vgprs', 'sgprs', 'spilled_vgprs', 'spilled_sgprs', 'subgroups_per_simd',
        'scratch_size', 'code_size')


def main():
    for label in sys.argv[1:]:
        for log in sorted(ROOT.glob(f'hp-{label}/*/codex-kde-preview-*/app.log')):
            try:
                entries = shader_stats.extract(log.read_text(errors='replace'))
            except ValueError as error:
                print(label, log, error)
                continue
            entries.sort(key=lambda entry: -entry.get('instructions', 0))
            for entry in entries[:SHOWN]:
                print(label, {key: entry.get(key) for key in KEYS})


if __name__ == '__main__':
    main()
