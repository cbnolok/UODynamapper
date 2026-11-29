"""The walks of hp_measure.py --walk, per label: what the streaming did over the walk, and the frames.

    python3 -I -B hp_walk.py RUNS.json
"""
import json
import statistics
import sys

GPU_PREFIX = 'render/'
GPU_SUFFIX = '/elapsed_gpu'


def percentile(values, share):
    ordered = sorted(values)
    return ordered[min(len(ordered) - 1, int(share * len(ordered)))] if ordered else None


def gpu_ms(diag):
    return sum(v for k, v in diag.items() if k.startswith(GPU_PREFIX) and k.endswith(GPU_SUFFIX))


def main():
    rows = json.load(open(sys.argv[1]))
    print('| Walk | Live chunks | Collect s | Collect calls | Collect max ms | Uploads | Upload MB | Still frame ms '
          '| Walk frame ms (median, p95, max) | Frames over 33 ms | Pending max (art, land) | Walk GPU ms |')
    print('|---|---|---|---|---|---|---|---|---|---|---|---|')
    for r in rows:
        w = r['walk']
        first, last = w['first'], w['last']
        delta = {k: last.get(k, 0) - first.get(k, 0) for k in ('hp/collect_us', 'hp/collect_calls', 'hp/upload_bytes',
                                                                'hp/uploads')}
        frames = w['frames']
        art = [p[0] for p in w['pending'] if p[0] is not None]
        land = [p[1] for p in w['pending'] if p[1] is not None]
        still = r['on']
        print(f"| {r['label']} | {int(w['diag'].get('hp/live_chunks', 0))} | {delta['hp/collect_us'] / 1e6:.2f} "
              f"| {int(delta['hp/collect_calls'])} | {w['diag'].get('hp/collect_max_us', 0) / 1e3:.2f} "
              f"| {int(delta['hp/uploads'])} | {delta['hp/upload_bytes'] / 1e6:.0f} "
              f"| {still.get('frame_ms', 0):.2f} "
              f"| {statistics.median(frames):.2f}, {percentile(frames, 0.95):.2f}, {max(frames):.2f} "
              f"| {w['long_frames'].get('over_33ms')} | {max(art, default=None)}, {max(land, default=None)} "
              f"| {gpu_ms(w['diag']):.2f} |")


main()
