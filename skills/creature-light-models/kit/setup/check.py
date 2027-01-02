#!/usr/bin/env python3
"""Is this machine ready? Prints the card, driver, ROCm and PyTorch, then runs a small convolution and a small attention block in fp32, fp16 and bf16
on the card and compares them with the same work on the CPU in fp32. The card is number 0, the one that run.py and bench.py use; another one is chosen with
ROCR_VISIBLE_DEVICES on Linux, HIP_VISIBLE_DEVICES on Windows. The last line is READY or NOT READY and why; the exit code is 1 when something is wrong.

    python setup/check.py [--json work/check.json] [--cpu]          --cpu: run the comparison on the CPU, to test this script. It says nothing about a card.
The file is written in every case, also when the machine is not ready."""
import argparse, glob, json, os, platform, shutil, subprocess, sys, time
from pathlib import Path

NEED_GB = 6                                                         # free memory of the card for the smaller networks in half precision
LIMIT = {'fp32': 1e-3, 'fp16': 2e-2, 'bf16': 6e-2}                  # largest allowed mean error over the mean size of the result
SIZE, TOKENS, WIDTH, HEADS = 64, 4096, 320, 5                       # as in the first layer of Stable Diffusion 2 on a 512x512 picture
SLOW = 5                                                            # an attention path this much slower than the plain one is reported


def sh(*c):
    try: return subprocess.run(c, capture_output=True, text=True, timeout=30).stdout.strip()
    except (OSError, subprocess.SubprocessError): return ''


def read(p):
    try: return Path(p).read_text().strip()
    except OSError: return None


def system():
    d = dict(system=platform.platform(), python=platform.python_version(), processors=os.cpu_count())
    if sys.platform == 'linux':
        d['distribution'] = next((l.split('=', 1)[1].strip('"') for l in (read('/etc/os-release') or '').splitlines() if l.startswith('PRETTY_NAME=')), None)
        d['amdgpu_driver'] = read('/sys/module/amdgpu/version') or 'the one of the kernel ' + platform.release() if Path('/sys/module/amdgpu').exists() else 'NOT LOADED'
        d['wsl'] = 'microsoft' in platform.release().lower(); k = next(iter(glob.glob('/dev/kfd') + glob.glob('/dev/dxg')), None); d['compute_device'] = f'{k}, ' + ('usable' if os.access(k, os.R_OK | os.W_OK) else 'NO PERMISSION: add yourself to the groups render and video, then log in again') if k else 'MISSING'
        d['rocm_installed'] = read('/opt/rocm/.info/version') or 'no system-wide ROCm (not needed: the Python packages bring their own)'
        d['cards'] = [l.strip() for l in sh('lspci').splitlines() if any(k in l for k in ('VGA', 'Display', '3D'))]
        d['memory_gb'] = round(os.sysconf('SC_PAGE_SIZE') * os.sysconf('SC_PHYS_PAGES') / 1e9, 1)
    elif sys.platform == 'win32':
        d['cards'] = sh('powershell', '-NoProfile', '-Command', 'Get-CimInstance Win32_VideoController | ForEach-Object { $_.Name + ", driver " + $_.DriverVersion }').splitlines()
    d['disk_free_gb'] = round(shutil.disk_usage(Path(__file__).parent).free / 1e9, 1); return d


def finish(R, bad, a):
    """The last line, the file and the exit code"""
    R['tested_on'] = 'nothing' if 'tests' not in R else 'processor only, no card' if a.cpu else 'card 0'; R['problems'] = bad; R['result'] = 'NOT READY: ' + '; '.join(bad) if bad else 'READY (processor only: no card was tested)' if a.cpu else 'READY'; print('\n' + R['result'])
    if a.json: a.json.parent.mkdir(parents=True, exist_ok=True); a.json.write_text(json.dumps(R, indent=1))
    return int(bool(bad))


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter); ap.add_argument('--json', type=Path); ap.add_argument('--cpu', action='store_true'); a = ap.parse_args(); bad = []; R = dict(machine=system())
    for k, v in R['machine'].items(): print(f'{k:18s} {v}')
    try: import torch
    except (ImportError, OSError) as e: return finish(R, [f'PyTorch cannot be loaded ({e}). Is this the Python of the environment (env/bin/python)?'], a)
    F = torch.nn.functional; t = R['torch'] = dict(torch=torch.__version__, hip=torch.version.hip, built_for=torch.cuda.get_arch_list() if torch.version.hip and not a.cpu else [])
    if not a.cpu:
        if not torch.version.hip: bad.append('this PyTorch is not a ROCm build')
        elif not torch.cuda.is_available(): bad.append('PyTorch sees no card')
        else:
            t['cards'] = []
            for i in range(torch.cuda.device_count()):
                p = torch.cuda.get_device_properties(i); free, total = torch.cuda.mem_get_info(i); t['cards'].append(dict(number=i, name=p.name, chip=getattr(p, 'gcnArchName', None) or getattr(p, 'name', ''), memory_gb=round(total / 1e9, 1), free_gb=round(free / 1e9, 1), bf16=torch.cuda.is_bf16_supported()))
            first, best = t['cards'][0], max(t['cards'], key=lambda c: c['free_gb'])
            if first['free_gb'] < NEED_GB: bad.append(f'card 0 ({first["name"]}) has only {first["free_gb"]} GB free, {NEED_GB} are needed' + (f'. Card {best["number"]} ({best["name"]}) has {best["free_gb"]} GB: put ROCR_VISIBLE_DEVICES={best["number"]} (Windows: HIP_VISIBLE_DEVICES) before this command and all later ones' if best['free_gb'] >= NEED_GB else ''))
    for k, v in t.items(): print(f'{k:18s} {v}')
    for c in t.get('cards', [])[1:]: print(f'NOTE: card {c["number"]} ({c["name"]}, {c["free_gb"]} GB free) is there too and is not used.')
    if bad: return finish(R, bad, a)
    dev, cut = ('cpu', 8) if a.cpu else ('cuda', 1);      # a CPU is very slow in fp16: smaller pictures there
    sync = (lambda: None) if a.cpu else torch.cuda.synchronize; g = torch.Generator().manual_seed(0); r = lambda *s: torch.randn(s, generator=g)
    x, k = r(2, WIDTH, SIZE // cut, SIZE // cut), r(WIDTH, WIDTH, 3, 3) / (WIDTH * 9) ** .5; q, w = r(2, TOKENS // cut ** 2, WIDTH), [r(WIDTH, WIDTH) / WIDTH ** .5 for _ in range(3)]
    conv = lambda x, k: F.conv2d(x, k, padding=1); split = lambda y: y.view(y.shape[0], -1, HEADS, WIDTH // HEADS).transpose(1, 2)
    att = lambda q, *w: F.scaled_dot_product_attention(*(split(q @ m) for m in w)).transpose(1, 2).flatten(2)
    from torch.nn.attention import SDPBackend as B, sdpa_kernel
    ways = {'convolution': (conv, (x, k), None), 'attention, automatic': (att, (q, *w), None), 'attention, plain': (att, (q, *w), B.MATH), 'attention, efficient': (att, (q, *w), B.EFFICIENT_ATTENTION), 'attention, flash': (att, (q, *w), B.FLASH_ATTENTION)}; ref = {f: f(*v) for f, v, _ in list(ways.values())[:2]}; R['tests'] = []; speed = {}
    print('\ntest                     type   error     first call  later calls', flush=True)
    for name, (f, v, backend) in ways.items():
        for ty, dt in (('fp32', torch.float32), ('fp16', torch.float16), ('bf16', torch.bfloat16)):
            v2 = [z.to(dev, dt) for z in v]; T = []
            try:
                with torch.inference_mode(), sdpa_kernel([backend] if backend else [B.MATH, B.EFFICIENT_ATTENTION, B.FLASH_ATTENTION]):
                    for _ in range(6): sync(); s = time.time(); y = f(*v2); sync(); T.append(time.time() - s)
                e = ((y.float().cpu() - ref[f]).abs().mean() / ref[f].abs().mean()).item(); ok = e < LIMIT[ty]; T2 = sorted(T[1:])[2]; speed[name, ty] = T2
                print(f'{name:24s} {ty}   {e:.1e}   {T[0] * 1000:8.1f} ms  {T2 * 1000:7.2f} ms' + ('' if ok else '   WRONG RESULT'), flush=True); R['tests'].append(dict(test=name, type=ty, error=e, first_ms=T[0] * 1000, ms=T2 * 1000, ok=ok))
                if not ok: bad.append(f'{name} in {ty} gives a wrong result')
            except RuntimeError as e:
                print(f'{name:24s} {ty}   not available: {str(e).splitlines()[0][:90]}'); R['tests'].append(dict(test=name, type=ty, ok=None, message=str(e)[:300]))
                if backend in (None, B.MATH): bad.append(f'{name} in {ty} fails')
    for ty in LIMIT:
        s, p = speed.get(('attention, automatic', ty)), speed.get(('attention, plain', ty))
        if s and p and s > SLOW * p: print(f'NOTE: automatic attention in {ty} is {s / p:.0f} times slower than the plain one. See "attention" in setup/ROCM.md.')
    return finish(R, bad, a)


if __name__ == '__main__': sys.exit(main())
