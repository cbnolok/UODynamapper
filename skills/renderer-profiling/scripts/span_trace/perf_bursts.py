"""What made a long frame long: the app's functions that hold a thread longest at a stretch, how long and when.
Usage: perf_bursts.py PERF_SCRIPT_TXT [THREAD]   (the text of `perf script -F comm,tid,time,ip,sym --no-inline`)

A function that runs in every frame leaves a sample or two at a time, one that holds a frame up a row of them. THREAD is
how the thread's name begins, by default that of the thread with the most samples: the main one, named as the binary."""
import collections
import re
import statistics
import subprocess
import sys

CRATE = 'dynamapper'
TOP = 12
# The longest stretches shown of a function: their times tell one that comes at a pace.
STRETCHES = 4
# Samples of a function further apart than this many sampling periods belong to two stretches.
GAP_PERIODS = 3
# A function under more of the thread's samples than this encloses the frames, as main does, and makes none long.
ENCLOSING_SHARE = 0.5
# A sample's first line: the thread's name, which may hold spaces, with its id, then the time in seconds.
SAMPLE = re.compile(r'(\S.*?\s\d+)\s+(\d+\.\d+):')


def samples_by_thread(path):
    """Per thread, by its name and id, each sample's time and the symbols of its stack."""
    threads = collections.defaultdict(list)
    for block in open(path, errors='replace').read().split('\n\n'):
        first, *stack = block.strip('\n').split('\n')
        if head := SAMPLE.match(first):
            symbols = {parts[1] for parts in (line.split(None, 1) for line in stack) if len(parts) > 1}
            threads[' '.join(head[1].split())].append((float(head[2]), symbols))
    return threads


def app_functions(symbols):
    """The app's function that each symbol runs, for those that run one: a Bevy system's symbol names it last, after
    the types of its parameters."""
    names = subprocess.run(['c++filt'], input='\n'.join(symbols), capture_output=True, text=True, check=True).stdout
    functions = {}
    for symbol, name in zip(symbols, names.split('\n')):
        name = re.sub(r'\[[0-9a-f]+\]|::h[0-9a-f]{16}$', '', name)
        name = re.sub(rf'<({CRATE}[\w:]+)>::', r'\1::', name)
        paths = re.findall(rf'\b{CRATE}(?:::(?:\w+|{{[^}}]*}}))+', name)
        # Types begin with a capital.
        paths = [path for path in paths if not path.rsplit('::', 1)[1][0].isupper()]
        if paths:
            functions[symbol] = paths[-1]
    return functions


def stretches(times, gap):
    """The times as the first and the last of each row of them with no gap between."""
    rows = []
    for at in times:
        if rows and at - rows[-1][1] < gap:
            rows[-1][1] = at
        else:
            rows.append([at, at])
    return rows


def main():
    if sys.argv[1:2] in (['-h'], ['--help']):
        print(__doc__)
        return
    if len(sys.argv) not in (2, 3):
        sys.exit(__doc__)
    threads = samples_by_thread(sys.argv[1])
    wanted = sys.argv[2] if len(sys.argv) == 3 else ''
    thread = max((name for name in threads if name.startswith(wanted)), key=lambda name: len(threads[name]), default=None)
    samples = threads.get(thread, [])
    if len(samples) < 2:
        sys.exit(f'too few samples of {wanted or "any thread"}; threads: {", ".join(threads) or "none"}')
    start, end = samples[0][0], samples[-1][0]
    # perf samples each thread at one rate while it runs, and the busiest rests the least between two samples.
    busiest = max(threads.values(), key=len)
    period = statistics.median(after[0] - before[0] for before, after in zip(busiest, busiest[1:]))
    functions = app_functions(sorted(set().union(*(symbols for _, symbols in samples))))
    times = collections.defaultdict(list)
    for at, symbols in samples:
        for function in {functions[symbol] for symbol in symbols if symbol in functions}:
            times[function].append(at)
    rows = []
    for function, at in times.items():
        if len(at) > ENCLOSING_SHARE * len(samples):
            continue
        longest = sorted(stretches(at, GAP_PERIODS * period), key=lambda row: row[0] - row[1])[:STRETCHES]
        rows.append(([(last - first + period) * 1e3 for first, last in longest], [row[0] - start for row in longest],
                     function))
    print(f'{thread}: {len(samples)} samples in {end - start:.1f} s, one every {period * 1e3:.1f} ms it ran')
    for lengths, begins, function in sorted(rows, reverse=True)[:TOP]:
        ms, at = (' '.join(form.format(value) for value in values)
                  for form, values in (('{:.0f}', lengths), ('{:.1f}', begins)))
        print(f'  {ms:>16} ms at {at:>20} s  {function}')


main()
