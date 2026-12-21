#!/usr/bin/env bash
# fxc_check.sh <work dir> [unchecked|checked|both]
# Compiles every entry point of Dynamapper's entry shaders with FXC under Wine, as DirectX 12 does on Windows, and
# prints each one FXC refuses. Exit 0: all compiled; 1: some refused; 2: the tools are missing.
set -euo pipefail

if [ $# -lt 1 ]; then
    echo "usage: $0 <work dir> [unchecked|checked|both]" >&2
    exit 2
fi
work=$(mkdir -p "$1" && cd "$1" && pwd)
mode=${2:-both}
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
prefix=${WINEPREFIX:-$HOME/.wine}
kernel32=${WINE_KERNEL32_LIB:-/usr/lib/wine/x86_64-windows/libkernel32.a}
# Seconds one FXC compile may take before it counts as failed (FXC_LIMIT), and past which one that succeeds is
# reported as slow (FXC_SLOW). Most entry points take a few seconds; a slow one stalls its pipeline as long on Windows.
compile_limit=${FXC_LIMIT:-900}
slow_limit=${FXC_SLOW:-60}
# Compiles run at once (FXC_JOBS; each takes one CPU) and their niceness, so the machine stays usable.
parallel=${FXC_JOBS:-8}
niceness=10

case "$mode" in
    unchecked) modes="unchecked" ;;
    checked) modes="checked" ;;
    both) modes="unchecked checked" ;;
    *) echo "mode must be unchecked, checked or both" >&2; exit 2 ;;
esac

for tool in wine clang lld-link; do
    command -v "$tool" > /dev/null || { echo "missing: $tool" >&2; exit 2; }
done
[ -f "$kernel32" ] || { echo "missing: $kernel32 (Wine's import library; set WINE_KERNEL32_LIB)" >&2; exit 2; }

# FXC itself: a native d3dcompiler_47.dll. Wine's own d3dcompiler_47.dll is vkd3d-shader, not FXC, so the copy gets
# a name Wine does not replace.
dll=${FXC_DLL:-$(find "$prefix/drive_c/Program Files/dotnet/shared/Microsoft.WindowsDesktop.App" \
    -name D3DCompiler_47_cor3.dll 2> /dev/null | sort -V | tail -n 1)}
if [ -z "$dll" ] || [ ! -f "$dll" ]; then
    echo "missing: FXC. Install the .NET Desktop Runtime (x64) in the Wine prefix $prefix, or set FXC_DLL to a" >&2
    echo "native d3dcompiler_47.dll." >&2
    exit 2
fi

run="$work/run"
mkdir -p "$run"
cp "$dll" "$run/fxcnative.dll"
if [ ! -f "$run/fxcrun.exe" ] || [ "$here/fxcrun.c" -nt "$run/fxcrun.exe" ]; then
    clang --target=x86_64-pc-windows-msvc -O1 -fno-stack-protector -mno-stack-arg-probe \
        -c "$here/fxcrun.c" -o "$run/fxcrun.o"
    lld-link /entry:mainCRTStartup /subsystem:console /nodefaultlib "$run/fxcrun.o" "$kernel32" /out:"$run/fxcrun.exe" \
        > /dev/null
fi

refused=0
slow=0
total=0
# The HLSL of each mode first, then every compile in one pool: the longest compiles run beside each other.
for checks in $modes; do
    out="$work/hlsl-$checks"
    rm -rf "$out" "$work/jobs-$checks"
    (cd "$repo" && FXC_HLSL_DIR="$out" FXC_RUNTIME_CHECKS="$checks" \
        sh skills/shared-machine-runs/scripts/lowprio.sh cargo test -q -p dynamapper --bin dynamapper \
        write_the_hlsl_fxc_compiles -- --ignored > "$work/write-$checks.log" 2>&1) \
        || { echo "writing the HLSL failed; see $work/write-$checks.log" >&2; exit 2; }
done
for checks in $modes; do
    # One folder per entry point, as fxcrun.exe reads in.hlsl and args.txt from where it runs.
    for source in "$work/hlsl-$checks"/*.hlsl; do
        job="$work/jobs-$checks/$(basename "$source" .hlsl)"
        mkdir -p "$job"
        ln -f "$run/fxcrun.exe" "$run/fxcnative.dll" "$job/"
        cp "$source" "$job/in.hlsl"
        cp "${source%.hlsl}.args" "$job/args.txt"
        while [ "$(jobs -rp | wc -l)" -ge "$parallel" ]; do
            wait -n || true
        done
        (
            start=$SECONDS
            status=0
            cd "$job" && WINEDEBUG=-all timeout "$compile_limit" nice -n "$niceness" wine fxcrun.exe > messages.txt 2>&1 \
                || status=$?
            echo "$status $((SECONDS - start))" > result.txt
        ) &
    done
done
wait
for checks in $modes; do
    for job in "$work/jobs-$checks"/*/; do
        name=$(basename "$job")
        read -r status took < "$job/result.txt"
        total=$((total + 1))
        if [ "$status" -eq 0 ]; then
            if [ "$took" -gt "$slow_limit" ]; then
                slow=$((slow + 1))
                echo "SLOW ($checks, $took s) $name"
            fi
        elif [ "$status" -eq 124 ]; then
            refused=$((refused + 1))
            echo "TIMED OUT ($checks, over ${compile_limit} s) $name"
        else
            refused=$((refused + 1))
            echo "REFUSED ($checks) $name"
            grep -i "error" "$job/messages.txt" | sed 's/^.*shader(/  (/' | head -n 12 || true
        fi
    done
done
echo "$total entry points given to FXC: $refused refused or timed out, $slow slow (each one's folder: $work/jobs-*)"
[ "$refused" -eq 0 ]
