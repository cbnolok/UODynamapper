"""export_creatures.py PACKAGE OUT [--list] [--bodies N...] [--jobs 3]: every clip of every creature of an Enhanced animation package, people and worn items left out, in the form of the kit's data/frames, for depth/run.py --root.
The frames must hold the client's own light: take a package packed with `udd-cli pack pack-ec-mobile-anims --no-creature-light`, never an evened one. Reads the package only. OUT/ec-bBODY-ACTION/{manifest.json, view-3..7/NNN.png}. A clip that is there is left alone, so a second start goes on. Actions that play the same frames as another one are exported once.
Needs Python 3.14 (Zstandard) and two programs of the repository, udd-cli (the hash of a name) and udd-devtools-cli (the export): in the PATH, or named by --udd-cli and --devtools."""
import argparse, json, os, re, shutil, struct, subprocess, sys, time
from collections import defaultdict
from compression import zstd
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
PEOPLE = {400, 666, 1250}                # the sequences that people and everything they wear play
NONE = 0xffffffff
FRAME, ANIMATION, BODY = 34, 43, 44      # bytes of a record


def tables():
    f = open(a.package, 'rb'); h = f.read(48); n, = struct.unpack_from('<I', h, 12); at, = struct.unpack_from('<Q', h, 24); f.seek(at); ix = {k: (raw, meta, pos) for k, raw, meta, pos in struct.iter_unpack('<QIIQ', f.read(n * 24))}
    def get(name):
        k = int(re.search(r'0x([0-9a-fA-F]{1,16})', subprocess.run([a.udd_cli, 'tool', 'hash-path', name], capture_output=True, text=True, check=True).stdout)[1], 16); raw, meta, pos = ix[k]; codec = (meta >> 6 & 3) | ((meta >> 17 & 1) << 2); f.seek(pos & ((1 << 40) - 1)); b = f.read(raw - ((pos >> 40) | ((meta >> 8 & 255) << 24))); return b if codec == 0 else zstd.decompress(b)
    rows = lambda b, fmt, size: [struct.unpack_from(fmt, b, 12 + i * size) for i in range(struct.unpack_from('<I', b, 8)[0])]
    return rows(get('metadata/frames.bin'), '<IHHHHIHHHHH', FRAME), rows(get('metadata/animations.bin'), '<IHBIHHI', ANIMATION), rows(get('metadata/bodies.bin'), '<III', BODY)


def creatures():
    """{body: {action: frames}} of the bodies that own frames and that no person's sequence plays, and the count of distinct pictures and their box texels"""
    F, A, B = tables(); played = defaultdict(set); own = defaultdict(lambda: defaultdict(list)); owner = {}
    for b, seq, frames in B: played[frames].add(seq)
    for body, act, d, start, count, _, src in A:
        for i in range(start, start + count): owner.setdefault(i, src)
        if body == src and count: own[body][act].append((d, start, count))
    good = {b for b in set(owner.values()) if played.get(b) and not played[b] & PEOPLE}; seen = {}
    for i, f in enumerate(F):
        if f[5] != NONE and owner.get(i) in good: seen.setdefault((f[5], f[7], f[8]), f[9] * f[10])
    out = {}
    for b in sorted(good):
        have = set(); out[b] = {}
        for act, r in sorted(own[b].items()):
            k = tuple(sorted(s for _, s, _ in r))
            if k not in have: have.add(k); out[b][act] = sum(c for _, _, c in r)
    return out, len(seen), sum(seen.values())


def export(job):
    out, body, act = job; d = out / f'ec-b{body}-{act}'; t = out / f'.{d.name}.part'
    if (d / 'manifest.json').exists(): return None
    shutil.rmtree(t, ignore_errors=True); r = subprocess.run(['nice', '-n', '19', a.devtools, 'mobile-frames', 'ec', str(a.package), '--body', str(body), '--action', str(act), '--output', str(t)], capture_output=True, text=True)
    if r.returncode: shutil.rmtree(t, ignore_errors=True); return f'{d.name}: {(r.stderr or r.stdout).strip().splitlines()[-1][:160]}'
    m = json.loads((t / 'manifest.json').read_text()); m['package'] = 'creatures-ec'; (t / 'manifest.json').write_text(json.dumps(m)); t.rename(d); return None


if __name__ == '__main__':
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter); ap.add_argument('package', type=Path); ap.add_argument('out', type=Path); ap.add_argument('--udd-cli', default='udd-cli'); ap.add_argument('--devtools', default='udd-devtools-cli'); ap.add_argument('--list', action='store_true'); ap.add_argument('--bodies', type=int, nargs='*'); ap.add_argument('--jobs', type=int, default=3, choices=(1, 2, 3)); a = ap.parse_args()
    C, n, px = creatures(); print(f'{len(C)} creatures, {sum(map(len, C.values()))} clips, {sum(sum(q.values()) for q in C.values())} places in them, {n} distinct frames, {px / 1e6:.0f} megapixels of boxes, mean box {px / n:.0f} texels', flush=True)
    jobs = [(a.out, b, act) for b, q in C.items() if not a.bodies or b in a.bodies for act in q]
    if a.list: print('\n'.join(f'{b}: ' + ' '.join(f'{k}({v})' for k, v in q.items()) for b, q in C.items() if not a.bodies or b in a.bodies)); sys.exit()
    a.out.mkdir(parents=True, exist_ok=True); t = time.time()
    with ThreadPoolExecutor(a.jobs) as ex: bad = [r for r in ex.map(export, jobs) if r]
    print(f'{len(jobs) - len(bad)} of {len(jobs)} clips are there after {time.time() - t:.0f} s', *bad, sep='\n')
