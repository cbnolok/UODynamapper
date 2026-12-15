#!/usr/bin/env python3
"""RADV shader statistics of the launches of a gp_measure.py or frame_profile.py result, grouped by pipeline, with the
scene that first compiled them, as a Markdown table per launch. The launches must have run with
RADV_DEBUG=shaderstats,nocache and MESA_SHADER_CACHE_DISABLE=1, or the cached pipelines report nothing.
  shader_stats_table.py RESULT.json [--min-instructions N] [--all]"""
import argparse
import json
import re
from pathlib import Path

STAGES = ('Vertex Shader', 'Fragment Shader', 'Pixel Shader', 'Compute Shader')


def blocks(log):
    for match in re.finditer(rb'\*\*\* SHADER STATS \*\*\*(.*?)\*{10,}', log, re.S):
        head = log[max(0, match.start() - 400):match.start()].decode(errors='replace')
        lines = [line for line in re.sub(r'\x1b\[[0-9;]*m', '', head).splitlines() if line.strip()]
        stage = lines[-1].strip().removesuffix(':') if lines else 'unknown'
        fields = {}
        for line in match[1].decode(errors='replace').splitlines():
            field = re.fullmatch(r'([^:]+):\s*(\d+)', line.strip())
            if field:
                fields[field[1].strip()] = int(field[2])
        yield match.start(), stage, fields


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('result', type=Path)
    parser.add_argument('--min-instructions', type=int, default=2000)
    parser.add_argument('--all', action='store_true')
    args = parser.parse_args()
    launches = {}
    for row in json.loads(args.result.read_text()):
        launches.setdefault(row['log'], []).append(row)
    for log_path, rows in launches.items():
        print(f"\n{rows[0]['label']} {rows[0]['style']}: {log_path}\n")
        table(Path(log_path).read_bytes(), rows, args)


def table(log, rows, args):
    starts = [(row['log_begin'], row['scene']) for row in rows]

    def scene_at(offset):
        name = 'startup'
        for begin, scene in starts:
            if offset >= begin:
                name = scene
        return name

    pipelines = {}
    for offset, stage, fields in blocks(log):
        key = fields.get('Driver pipeline hash')
        pipelines.setdefault(key, []).append((offset, stage, fields))
    print('| first scene | pipeline | stage | instr | VGPRs | SGPRs | waves | spill v/s | scratch | code | in/out |')
    print('|---|---|---|---:|---:|---:|---:|---|---:|---:|---|')
    seen = set()
    for key, shaders in sorted(pipelines.items(), key=lambda item: item[1][0][0]):
        big = any(f.get('Instructions', 0) > args.min_instructions or f.get('Subgroups per SIMD', 99) < 10
                  for _, stage, f in shaders if 'Compute' not in stage)
        if not big and not args.all:
            continue
        for offset, stage, f in shaders:
            sig = (stage, f.get('Hash'), f.get('Instructions'))
            dup = sig in seen
            seen.add(sig)
            print(f"| {scene_at(offset)} | {str(key)[-6:]} | {stage}{' (again)' if dup else ''} | "
                  f"{f.get('Instructions')} | {f.get('VGPRs')} | {f.get('SGPRs')} | {f.get('Subgroups per SIMD')} | "
                  f"{f.get('Spilled VGPRs')}/{f.get('Spilled SGPRs')} | {f.get('Scratch size')} | {f.get('Code size')} | "
                  f"{f.get('Combined inputs')}/{f.get('Combined outputs')} |")


if __name__ == '__main__':
    main()
