#!/usr/bin/env python3
"""The registers the render shaders need, seconds after an edit: composes and compiles each with tools/uot-shader-probe,
without the app, and reads RADV's statistics and the register demand ACO, its compiler, prints at every instruction.

  shader_registers.py report [--against REV_OR_ASSETS] [--shader land,art,...] [--style kr,...] [--def NAME=VALUE ...]
  shader_registers.py stages LOG [LOG ...]
  shader_registers.py peak LOG [--line N]
  shader_registers.py uses LOG VALUE [--from LINE]

`report` prints a row per shader and style (about 2 s each, side by side). `demand` is the most 32-bit values the pixel
shader keeps at once. It decides how many `waves` a SIMD holds, and the shader gets `vgpr` registers, the most that many
waves leave each: 56, 64, 72, 80, 96, 128, 168 or 256. `room` is how much the demand may still grow before the next
step, `cut` how much it must fall for more waves. The demand is the one before ACO schedules the instructions, which may
save a register or two, and assigns the registers, which may take a step more: a `cut` of 0 fits the lower step already.
Where `vgpr spill` is not 0 it is what the spill left, and the shader wants more.
--against adds the rows of another version: a Git revision, or an assets folder. --def sets a shader def, over the
style's: `--def LAND_KEY_NORMAL_MAPS=1` compiles the land with its bump. --keep keeps each compile's log.

`stages` prints the driver's statistics of every graphics stage in kept logs: also the vertex shader's, which `report`
leaves out. Of the logs of two versions it puts the rows of one stage together. `inv.thr` is the cycles a wave keeps the
GPU busy, `latency` those it takes with its waits, both as the driver estimates them; `outputs` are the slots of the
values the stage hands on.

`peak` lists where in a kept log the demand lies within a few registers of its most, and every value live there (or at
--line N): its definition, its size, how often it is used and where next. A value used long after the peak, or only at
the next turn of a loop, is the one to make later, pack or derive again. `uses` prints the instructions naming one value
(%123 is 123), to trace it back to the WESL."""
import argparse
import json
import os
import re
import subprocess
import sys
import tomllib
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
sys.path[:0] = [str(HERE), str(REPO / 'skills/shared-machine-runs/scripts')]
import shared_machine as sm  # noqa: E402
from shader_stats_table import blocks  # noqa: E402

ASSETS = Path('dynamapper/assets')
SHADERS = ASSETS / 'shaders'
PRESETS = ASSETS / 'settings/shaders'
OUT = Path(os.environ.get('HP_SCRATCH', sm.SCRATCH / 'renderer-profiling/work'))
OUT /= 'registers'

STYLES = ('classic', 'enhanced', 'kr', 'painterly')
TIMES_OF_DAY = ('morning', 'afternoon', 'night', 'cave')
# Each shader's module and the shader defs of its pipeline, besides the land's, which its style chooses. Nothing checks
# them against the app: a def its material adds (ArtSpriteMaterialExtension::specialize) has to be added here.
MODULES = {
    'land': ('shaders/world/land/main.wesl', ()),
    'art': ('shaders/world/art/main.wesl', ()),
    'mobiles': ('shaders/world/art/main.wesl', ('MOBILE_FRAMES',)),
    'ground': ('shaders/world/art/ground.wesl', ()),
}
LAND_BINDINGS = Path('shaders/world/land/land_bindings.wesl')

# RDNA 3.5 with the 64-wide waves RADV gives pixel shaders: the registers of each half of a SIMD, which holds `waves` / 2
# of them, and the step they are given in.
HALF_SIMD_VGPRS = 512
SIMD_HALVES = 2
VGPR_STEP = 8
DRIVER = {'RADV_DEBUG': 'shaders,shaderstats,nocache', 'ACO_DEBUG': 'liveinfo', 'MESA_SHADER_CACHE_DISABLE': '1'}
COLUMNS = (('demand', None), ('vgpr', 'VGPRs'), ('waves', 'Subgroups per SIMD'), ('room', None), ('cut', None),
           ('instr', 'Instructions'), ('inv.thr', 'Inverse Throughput'), ('sgpr spill', 'Spilled SGPRs'),
           ('vgpr spill', 'Spilled VGPRs'), ('scratch', 'Scratch size'))
# `stages` shows the driver's figures of `report` and these.
STAGE_COLUMNS = (*(column for column in COLUMNS if column[1]), ('latency', 'Latency'), ('valu', 'VALU'),
                 ('salu', 'SALU'), ('outputs', 'Combined outputs'), ('code bytes', 'Code size'))
# How far under the peak `peak` lists the demand, in registers, and how many places it prints.
PEAK_MARGINS = (0, 2, 4, 6, 8)
PEAK_PLACES = 8

PIXEL_STAGE = 'Pixel Shader'
DEMAND = re.compile(r'\t\(\s*(\d+) vgpr,\s*(\d+) sgpr\)')
DEFINITION = re.compile(r'([vs])(\d+)b?: ((?:\([A-Za-z0-9]+\))*)%(\d+)')
KILLED = re.compile(r'\(kill\)(?:\([A-Za-z0-9]+\))*[-|]*%(\d+)')
VALUE = re.compile(r'%(\d+)\b')


# -- report ---------------------------------------------------------------------------------------------------------

def land_defs(assets, style):
    """LandMaterialKey::from_effects (render/terrain/mesh_material.rs) of the style's shipped presets, with the default
    graphics settings."""
    group = tomllib.loads((assets / 'settings/shaders/land.toml').read_text())[style]

    def key(effects):
        return {
            'LAND_KEY_SHADING_MODE': effects['shading_mode'],
            'LAND_KEY_TEXTURE_FILTER': effects['texture_filter'],
            'LAND_KEY_TERRAIN_TRANSITION_FLAGS': 0,
            'LAND_KEY_LINEAR_FILTERING': int(effects['enable_linear_filtering'] == 1),
            'LAND_KEY_BLUR': int(effects['enable_blur'] == 1),
            'LAND_KEY_NORMAL_MAPS': int(effects['enable_normal_maps'] == 1),
            'LAND_KEY_TEXTURE_VARIATION': int(group.get('land_texture_variation', False)),
            'LAND_KEY_GRUNGE': int(effects['enable_grunge'] == 1),
            'LAND_KEY_SHARPENING': int(effects['sharpening_amount'] > 0),
            'LAND_KEY_CHEAP_PATH': 0,
        }

    keys = [key(group[time]['effects']) for time in TIMES_OF_DAY]
    if any(other != keys[0] for other in keys):
        print(f'{style}: its times of day draw with different land pipelines; this is the morning one', file=sys.stderr)
    read = set(re.findall(r'\bLAND_KEY_\w+', (assets / LAND_BINDINGS).read_text()))
    if read != set(keys[0]):
        sys.exit(f'{LAND_BINDINGS} and land_defs() name different pipeline keys: {sorted(read ^ set(keys[0]))}')
    return [f'{name}={value}' for name, value in keys[0].items()]


def build_probe():
    built = subprocess.run(['cargo', 'build', '-q', '-p', 'uot-shader-probe', '--message-format=json'], cwd=REPO,
                           capture_output=True, text=True)
    executables = [message['executable'] for message in map(json.loads, built.stdout.splitlines())
                   if message.get('executable')]
    if built.returncode or not executables:
        sys.exit(f'{built.stderr}\nuot-shader-probe does not build: cargo build -p uot-shader-probe')
    return executables[-1]


def assets_of(version, out):
    """The assets folder of `version`: itself, or the shaders and presets of a Git revision."""
    if (Path(version) / 'shaders').is_dir():
        return Path(version).resolve()
    commit = subprocess.run(['git', 'rev-parse', '--verify', '--short', f'{version}^{{commit}}'], cwd=REPO,
                            capture_output=True, text=True)
    if commit.returncode:
        sys.exit(f'--against {version}: neither an assets folder nor a Git revision')
    tree = out / f'tree-{commit.stdout.strip()}'
    if not tree.is_dir():
        tree.mkdir(parents=True)
        archive = subprocess.run(['git', 'archive', version, str(SHADERS), str(PRESETS)], cwd=REPO, check=True,
                                 stdout=subprocess.PIPE)
        subprocess.run(['tar', '-x', '-C', tree], input=archive.stdout, check=True)
    return tree / ASSETS


def measure(probe, assets, module, defs, log, keep):
    wgsl = log.with_suffix('.wgsl')
    compose = [probe, 'compose', '--assets', assets, '--module', module, '--output', wgsl]
    composed = subprocess.run(compose + [part for d in defs for part in ('--def', d)], capture_output=True, text=True)
    if composed.returncode:
        return None, composed.stderr.strip()
    with log.open('wb') as out:
        compiled = subprocess.run([probe, 'compile', wgsl], stdout=out, stderr=out, env=os.environ | DRIVER)
    if compiled.returncode:
        return None, log.read_text(errors='replace')[-2000:].strip()
    row = statistics(log)
    if not keep:
        log.unlink()
        wgsl.unlink()
    return row, None


def stage_statistics(log):
    """(stage, its statistics by the driver's names) of each graphics stage in a log. The compute shaders in it are the
    driver's own."""
    found = [(stage, fields) for _, stage, fields in blocks(log.read_bytes()) if not stage.startswith('Compute')]
    if PIXEL_STAGE not in dict(found):
        sys.exit(f'{log}: no pixel shader statistics; is the GPU driven by RADV?')
    return found


def driver_figures(log, fields, columns):
    """A table's figures that the driver reports, by column."""
    missing = [name for _, name in columns if name and name not in fields]
    if missing:
        sys.exit(f'{log}: the driver no longer reports {missing}')
    return {column: fields[name] for column, name in columns if name}


def statistics(log):
    row = driver_figures(log, dict(stage_statistics(log))[PIXEL_STAGE], COLUMNS)
    lines, start, end = pixel_shader(log.read_text(errors='replace'))
    row['demand'] = max(demand for _, demand in demands(lines, start, end))
    row['room'] = max(row['vgpr'] - row['demand'], 0)
    step = next((vgprs for vgprs in range(row['vgpr'], 0, -VGPR_STEP)
                 if SIMD_HALVES * (HALF_SIMD_VGPRS // vgprs) > row['waves']), None)
    row['cut'] = max(row['demand'] - step, 0) if step else None
    return row


def cells(values):
    return ''.join(f' {"-" if value is None else value:>10}' for value in values)


def report(args):
    args.out.mkdir(parents=True, exist_ok=True)
    unknown = set(args.shader) - set(MODULES) | set(args.style) - set(STYLES)
    if unknown:
        sys.exit(f'unknown: {sorted(unknown)}; shaders {list(MODULES)}, styles {list(STYLES)}')
    versions = [('this', args.assets.resolve())]
    if args.against:
        versions.insert(0, (Path(args.against).name, assets_of(args.against, args.out)))
    jobs = []
    for shader in args.shader:
        module, shader_defs = MODULES[shader]
        for style in args.style if shader == 'land' else ('-',):
            for version, assets in versions:
                defs = [*(land_defs(assets, style) if shader == 'land' else shader_defs), *args.defs]
                name = '-'.join(part for part in (shader, style.strip('-'), version) if part)
                jobs.append((shader, style, version, assets, module, defs, args.out / f'{name}.log'))
    probe = build_probe()
    with ThreadPoolExecutor(args.jobs) as pool:
        results = list(pool.map(lambda job: measure(probe, *job[3:], args.keep), jobs))
    print(f'{"shader":8} {"style":9} {"version":12}' + cells(column for column, _ in COLUMNS))
    failed = False
    for (shader, style, version, *_), (row, error) in zip(jobs, results):
        figures = error or cells(row[column] for column, _ in COLUMNS)
        print(f'{shader:8} {style:9} {version[:12]:12}{figures}')
        failed |= row is None
    if args.keep:
        print(f'logs: {args.out}/SHADER[-STYLE]-VERSION.log')
    sys.exit(failed)


# -- the kept logs --------------------------------------------------------------------------------------------------

def stages(args):
    found = {}
    for log in args.logs:
        for stage, fields in stage_statistics(log):
            found.setdefault(stage, []).append((log, fields))
    width = max(len(log.stem) for log in args.logs)
    print(f'{"stage":22} {"log":{width}}' + cells(column for column, _ in STAGE_COLUMNS))
    for stage, versions in found.items():
        for log, fields in versions:
            print(f'{stage:22} {log.stem:{width}}' + cells(driver_figures(log, fields, STAGE_COLUMNS).values()))


def pixel_shader(text):
    """A log's lines, from 1 as an editor counts them, and where the pixel shader's listing with the demand starts and
    ends: ACO's before it assigns registers."""
    lines = ['', *text.split('\n')]
    start = next((i for i, line in enumerate(lines) if line.startswith('ACO shader stage') and '(FS)' in line
                  and lines[i - 1].startswith('After Spilling')), None)
    if start is None:
        sys.exit('no pixel shader listing in this log: is it a --keep log of this script?')
    return lines, start, next(i for i in range(start, len(lines)) if lines[i].startswith('After RA'))


def demands(lines, start, end):
    for i in range(start, end):
        if match := DEMAND.match(lines[i]):
            yield i, int(match[1])


def places(points, threshold):
    """The runs of instructions whose demand is at least `threshold`: first line, last line, the most."""
    found, run = [], None
    for line, demand in points:
        if demand < threshold:
            run = None
        elif run is None:
            run = [line, line, demand]
            found.append(run)
        else:
            run[1:] = [line, max(run[2], demand)]
    return found


def live_values(lines, start, end, at):
    """The VGPR values live after line `at`: (value, registers, definition line, definition, line and text of its uses)."""
    block = max(i for i in range(start, at + 1) if re.match(r'^BB\d+$', lines[i]))
    live = set()
    for line in lines[block:at + 1]:
        if line.strip().startswith('live in:'):
            live = set(VALUE.findall(line))
        elif line.startswith('\t('):
            defined, _, read = line.rpartition(' = ')
            live.difference_update(KILLED.findall(read))
            live.update(d[4] for d in DEFINITION.finditer(defined) if '(kill)' not in d[3])
    definitions, uses = {}, {value: [] for value in live}
    for i in range(start, end):
        if not lines[i].startswith('\t('):
            continue
        defined, _, read = lines[i].rpartition(' = ')
        for d in DEFINITION.finditer(defined):
            definitions[d[4]] = (d[1], int(d[2]), i, read)
        for value in set(VALUE.findall(read)) & live:
            uses[value].append((i, read))
    found = [(value, *definitions[value][1:], uses[value]) for value in live
             if definitions.get(value, 's')[0] == 'v']
    return sorted(found, key=lambda value: value[2])


def short(instruction, width):
    text = re.sub(r'\((?:kill|lateKill|latekill)\)|quad_perm:\S+( fi)?', '', instruction)
    return ' '.join(text.split())[:width]


def peak(args):
    lines, start, end = pixel_shader(args.log.read_text(errors='replace'))
    points = list(demands(lines, start, end))
    most = max(demand for _, demand in points)
    for margin in PEAK_MARGINS:
        runs = places(points, most - margin)
        shown = ' '.join(f'{first}-{last}:{demand}' for first, last, demand in runs[:PEAK_PLACES])
        print(f'demand >= {most - margin}: {len(runs)} places, lines {shown}' + (' ...' if runs[PEAK_PLACES:] else ''))
    at = args.line or next(line for line, demand in points if demand == most)
    values = live_values(lines, start, end, at)
    print(f'\nlive after line {at}, {sum(value[1] for value in values)} registers:')
    print(f'{"value":>8} {"regs":>4} {"made at":>8} {"uses":>4} {"next":>6}  {"definition":60} next use')
    for value, registers, line, definition, uses in values:
        later = next((use for use in uses if use[0] > at), None)
        distance = f'+{later[0] - at}' if later else 'loop'
        following = later[1] if later else uses[0][1] if uses else ''
        print(f'{"%" + value:>8} {registers:>4} {line:>8} {len(uses):>4} {distance:>6}  {short(definition, 60):60} '
              f'{short(following, 60)}')


def print_uses(args):
    lines, start, end = pixel_shader(args.log.read_text(errors='replace'))
    named = re.compile(rf'%{args.value.lstrip("%")}\b')
    for i in range(max(start, args.start), end):
        if lines[i].startswith('\t(') and named.search(lines[i]):
            print(f'{i}: {lines[i].strip()[:170]}')


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest='command', required=True)
    p = commands.add_parser('report', help='registers, waves and instructions of each shader and style')
    p.add_argument('--assets', type=Path, default=REPO / ASSETS)
    p.add_argument('--against', metavar='REV_OR_ASSETS')
    names = lambda text: text.split(',')
    p.add_argument('--shader', type=names, default=['land'], help=f'of {",".join(MODULES)} (default land)')
    p.add_argument('--style', type=names, default=list(STYLES), help="the land's styles (default all four)")
    p.add_argument('--def', dest='defs', action='append', default=[], metavar='NAME=VALUE')
    p.add_argument('--keep', action='store_true', help='keep the logs (10-15 MB each) for the other commands')
    p.add_argument('--out', type=Path, default=OUT, help=f'where the logs go (default {OUT})')
    p.add_argument('--jobs', type=int, default=4)
    p.set_defaults(run=report)
    p = commands.add_parser('stages', help="the driver's statistics of every graphics stage in kept logs")
    p.add_argument('logs', type=Path, nargs='+', metavar='LOG')
    p.set_defaults(run=stages)
    p = commands.add_parser('peak', help="where a kept log's demand peaks, and the values live there")
    p.add_argument('log', type=Path)
    p.add_argument('--line', type=int)
    p.set_defaults(run=peak)
    p = commands.add_parser('uses', help='the instructions that name a value')
    p.add_argument('log', type=Path)
    p.add_argument('value')
    p.add_argument('--from', dest='start', type=int, default=0, metavar='LINE')
    p.set_defaults(run=print_uses)
    args = parser.parse_args()
    args.run(args)


if __name__ == '__main__':
    main()
