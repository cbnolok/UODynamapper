#!/bin/sh
# dxc_check.sh <work dir> [unchecked|checked|both]
# Compiles every entry point of Dynamapper's entry shaders with DXC, Microsoft's shader compiler, as DirectX 12 does on
# Windows: the HLSL naga writes for it, given to the Linux build of the release the justfile pins, with the arguments
# wgpu gives dxcompiler.dll. Prints each entry point DXC refuses, the slow ones and the slowest. Exit 0: all compiled
# in time; 1: some refused or timed out; 2: a tool is missing, DXC could not be fetched, or the HLSL could not be written.
set -eu

if [ $# -lt 1 ]; then
    echo "usage: $0 <work dir> [unchecked|checked|both]" >&2
    exit 2
fi
work=$(mkdir -p "$1" && cd "$1" && pwd)
mode=${2:-both}
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
lowprio="$repo/skills/shared-machine-runs/scripts/lowprio.sh"
# Seconds one compile may take before it counts as failed (DXC_LIMIT), and past which one that succeeded is reported
# as slow (DXC_SLOW). Most entry points take a second or two; a slow one stalls its pipeline as long on Windows.
compile_limit=${DXC_LIMIT:-300}
slow_limit=${DXC_SLOW:-20}
# Compiles run at once (DXC_JOBS; each takes one CPU), at idle priority on the CPUs lowprio.sh leaves to builds.
parallel=${DXC_JOBS:-8}
# How many of the slowest compiles the summary lists.
slowest_listed=5
milliseconds_per_second=1000

case "$mode" in
    unchecked) modes="unchecked" ;;
    checked) modes="checked" ;;
    both) modes="unchecked checked" ;;
    *) echo "mode must be unchecked, checked or both" >&2; exit 2 ;;
esac

for tool in curl sha256sum tar timeout cargo; do
    command -v "$tool" > /dev/null || { echo "missing: $tool" >&2; exit 2; }
done

# A value the justfile pins, as in: dxc_release := "v1.10.2611".
pin() {
    value=$(sed -n "s/^$1 := \"\(.*\)\"$/\1/p" "$repo/justfile")
    [ -n "$value" ] || { echo "the justfile pins no $1" >&2; exit 2; }
    printf '%s\n' "$value"
}
release=$(pin dxc_release)
archive=$(pin dxc_linux_archive)
sha256=$(pin dxc_linux_sha256)
url="https://github.com/microsoft/DirectXShaderCompiler/releases/download/$release/$archive"

# The archive is downloaded data: it lies in a folder of its own, and nothing from it runs but bin/dxc, extracted
# afresh each run from an archive whose SHA-256 is the one the justfile pins.
download="$work/download"
if [ ! -f "$download/$archive" ] || ! echo "$sha256  $download/$archive" | sha256sum -c --status; then
    rm -rf "$download"
    mkdir -p "$download"
    curl -fsSL --retry 3 -o "$download/$archive" "$url" || { echo "downloading $url failed" >&2; exit 2; }
fi
echo "$sha256  $download/$archive" | sha256sum -c --status \
    || { echo "$archive does not have the SHA-256 the justfile pins (dxc_linux_sha256)" >&2; exit 2; }
dxc="$work/dxc"
rm -rf "$dxc"
mkdir -p "$dxc"
tar -xzf "$download/$archive" --no-same-owner -C "$dxc"
[ -x "$dxc/bin/dxc" ] || { echo "$archive holds no bin/dxc" >&2; exit 2; }

# The HLSL of each mode first, then every compile in one pool: the longest compiles run beside each other.
for checks in $modes; do
    out="$work/hlsl-$checks"
    rm -rf "$out" "$work/jobs-$checks"
    (cd "$repo" && DXC_HLSL_DIR="$out" DXC_RUNTIME_CHECKS="$checks" \
        sh "$lowprio" cargo test -q -p dynamapper --bin dynamapper write_the_hlsl_dxc_compiles -- --ignored \
        > "$work/write-$checks.log" 2>&1) \
        || { echo "writing the HLSL failed; see $work/write-$checks.log" >&2; exit 2; }
    # One folder per entry point, where dxc_one.sh reads in.hlsl and args.txt and leaves what DXC said.
    for source in "$out"/*.hlsl; do
        job="$work/jobs-$checks/$(basename "$source" .hlsl)"
        mkdir -p "$job"
        mv "$source" "$job/in.hlsl"
        mv "${source%.hlsl}.args" "$job/args.txt"
    done
    rmdir "$out"
done
for checks in $modes; do
    for job in "$work/jobs-$checks"/*/; do
        printf '%s\n' "$job"
    done
done | tr '\n' '\0' | sh "$lowprio" xargs -0 -n 1 -P "$parallel" sh "$here/dxc_one.sh" "$dxc" "$compile_limit" \
    || { echo "dxc_one.sh failed to run a compile (not DXC refusing one)" >&2; exit 2; }

seconds() {
    printf '%d.%d' $(($1 / milliseconds_per_second)) $(($1 % milliseconds_per_second * 10 / milliseconds_per_second))
}
refused=0
slow=0
total=0
timings="$work/timings.txt"
: > "$timings"
for checks in $modes; do
    for job in "$work/jobs-$checks"/*/; do
        job=${job%/}
        name=$(basename "$job")
        read -r status took < "$job/result.txt"
        total=$((total + 1))
        printf '%s %s %s\n' "$took" "$checks" "$name" >> "$timings"
        if [ "$status" -eq 124 ]; then
            refused=$((refused + 1))
            echo "TIMED OUT ($checks, over $compile_limit s) $name"
        elif [ "$status" -ne 0 ] || [ -s "$job/messages.txt" ]; then
            # wgpu takes any text in DXC's errors as a refusal, and asks for no warnings.
            refused=$((refused + 1))
            echo "REFUSED ($checks) $name"
            grep -i "error" "$job/messages.txt" | head -n 12 | sed 's/^/  /' || true
        elif [ "$took" -gt $((slow_limit * milliseconds_per_second)) ]; then
            slow=$((slow + 1))
            echo "SLOW ($checks, $(seconds "$took") s) $name"
        fi
    done
done
echo "The $slowest_listed slowest:"
sort -n -r "$timings" | head -n "$slowest_listed" | while read -r took checks name; do
    echo "  $(seconds "$took") s ($checks) $name"
done
echo "$total entry points given to DXC $release: $refused refused or timed out, $slow slow (over $slow_limit s)" \
    "(each one's folder: $work/jobs-*)"
[ "$refused" -eq 0 ]
