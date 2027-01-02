#!/usr/bin/env python3
"""Download the weights, each file pinned to one revision and checked against its SHA-256.

    python models/fetch.py yoso supermat        download these models and what they need (an interrupted download goes on where it stopped)
    python models/fetch.py --list               what there is, how large, under which licence
    python models/fetch.py --check [MODEL ...]  are the files here whole? reads them all; --quick compares only the sizes
    python models/fetch.py --remote [MODEL ...] does the site still serve the pinned files? downloads nothing

The files go to the folder in KIT_WEIGHTS, or to weights/ in the kit. Nothing but the names of public files is sent."""
import argparse, hashlib, json, sys, urllib.error, urllib.parse, urllib.request
from pathlib import Path
sys.path[:0] = [str(Path(__file__).resolve().parents[1])]
from kitlib import KIT, WEIGHTS, wait_if_paused

M = json.loads((KIT / 'models/manifest.json').read_text(encoding='utf-8')); MODELS = M['models']
BLOCK, GB, TRIES = 1 << 22, 1e9, 5
SLACK_GB = 5                                    # disk space to leave free


def closure(names):
    out = []
    for n in names:
        if n not in MODELS: raise SystemExit(f'no model {n}; there are: {", ".join(MODELS)}')
        out += [k for k in closure(MODELS[n].get('needs', [])) + [n] if k not in out]
    return out


def files(name):
    """(url, path of the download, its entry) for each file of a model"""
    m = MODELS[name]; d = WEIGHTS / m.get('folder', name)
    for f in m['files']:
        yield f.get('url') or M['site'].format(repo=m['repo'], rev=m['rev'], path=urllib.parse.quote(f['path'])), d / f.get('to', f['path']), f


def sha(path):
    h = hashlib.sha256()
    with open(path, 'rb') as f:
        while b := f.read(BLOCK): h.update(b)
    return h.hexdigest()


def state(path, f, quick):
    if not path.exists(): return 'missing'
    if path.stat().st_size != f['bytes']: return f'WRONG SIZE {path.stat().st_size}'
    return 'size ok' if quick else 'ok' if sha(path) == f['sha256'] else 'WRONG CONTENT'


def final(path, f):
    """The file the runners read: the download, or what convert() makes of it"""
    return (path.parent / f['becomes']['path'], f['becomes']) if 'becomes' in f else (path, f)


def download(url, path, f):
    part = path.with_name(path.name + '.part'); path.parent.mkdir(parents=True, exist_ok=True)
    for attempt in range(TRIES):
        have = part.stat().st_size if part.exists() else 0
        if have == f['bytes']: break
        if have > f['bytes']: part.unlink(); have = 0
        try:
            with urllib.request.urlopen(urllib.request.Request(url, headers={'Range': f'bytes={have}-'} if have else {}), timeout=60) as r, open(part, 'ab' if r.status == 206 else 'wb') as o:
                while b := r.read(BLOCK):
                    o.write(b); print(f'\r  {path.name} {o.tell() / GB:.2f} of {f["bytes"] / GB:.2f} GB', end='', flush=True)
        except (urllib.error.URLError, OSError) as e:
            print(f'\n  stopped ({e}), trying again')
    print(f'\r  {path.name}: checking', ' ' * 20)
    if not part.exists() or part.stat().st_size != f['bytes'] or sha(part) != f['sha256']:
        raise SystemExit(f'{part}: not the pinned file. Delete it and try again; if it happens twice, the file on the site has changed: do not use it.')
    part.replace(path)


def convert(src, dst, f):
    """A PyTorch file (a pickle) to safetensors in half precision. weights_only=True refuses anything but plain tensors."""
    import torch
    from safetensors.torch import save_file
    s = torch.load(src, map_location='cpu', weights_only=True, mmap=True); save_file({k: v.half().contiguous().clone() for k, v in s.items()}, str(dst)); del s
    if sha(dst) != f['sha256']: raise SystemExit(f'{dst}: the converted file is not the expected one')
    src.unlink()


def remote(url, f):
    """Size and SHA-256 as the site states them"""
    try:
        r = urllib.request.build_opener(NoRedirect).open(urllib.request.Request(url, method='HEAD'), timeout=30)
    except urllib.error.HTTPError as e:
        r = e
        if e.code not in (301, 302, 307, 308): return f'HTTP {e.code}'
    size, tag = r.headers.get('X-Linked-Size') or r.headers.get('Content-Length'), (r.headers.get('X-Linked-ETag') or '').strip('"')
    if size and int(size) != f['bytes']: return f'OTHER SIZE {size}'
    return 'same' if tag == f['sha256'] else 'OTHER CONTENT' if len(tag) == 64 else 'there, same size' if size else 'there'


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *a, **k): return None


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter); ap.add_argument('models', nargs='*')
    for o in ('list', 'check', 'quick', 'remote'): ap.add_argument('--' + o, action='store_true')
    a = ap.parse_args()
    if a.list:
        for n, m in MODELS.items(): print(f'{n:22s} {sum(f["bytes"] for f in m["files"]) / GB:6.2f} GB  {m["gives"]}. {m["licence"]}.' + (f' Needs {", ".join(m["needs"])}.' if 'needs' in m else ''))
        return 0
    if not (a.models or a.check or a.quick or a.remote): ap.print_help(); return 2
    bad = 0
    for n in closure(a.models or MODELS):
        for url, path, f in files(n):
            last, want = final(path, f)
            if a.remote: s = remote(url, f)
            elif a.check or a.quick: wait_if_paused(); s = state(last, want, a.quick)
            else:
                s = state(last, want, True)
                if s != 'size ok':
                    import shutil
                    WEIGHTS.mkdir(parents=True, exist_ok=True); free = shutil.disk_usage(WEIGHTS).free / GB
                    if free < f['bytes'] / GB * (1.5 if last != path else 1) + SLACK_GB: raise SystemExit(f'only {free:.0f} GB free in the weights folder')
                    if not path.exists() or state(path, f, False) != 'ok': download(url, path, f)
                    if last != path: convert(path, last, want)
                    s = 'fetched'
            print(f'{n:22s} {str(last.relative_to(WEIGHTS)):88s} {s}', flush=True); bad += s not in ('ok', 'size ok', 'fetched', 'same', 'there, same size') and not (s == 'missing' and not a.models)
    return int(bad > 0)


if __name__ == '__main__': sys.exit(main())
