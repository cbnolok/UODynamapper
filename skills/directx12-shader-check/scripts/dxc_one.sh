#!/bin/sh
# dxc_one.sh <dxc folder> <seconds> <job folder>
# One compile of dxc_check.sh, which gives it the job folder last (xargs appends it): in.hlsl, at the entry point and
# profile args.txt names, with the arguments wgpu's DirectX 12 backend gives dxcompiler.dll (wgpu-hal 30,
# dx12/shader_compilation.rs). messages.txt gets what DXC says, result.txt "<exit status> <milliseconds>" (124: over
# the time limit).
set -eu
dxc=$1
limit=$2
cd "$3"
# naga writes HLSL 2018, which wgpu names (-HV); wgpu also passes -no-warnings and -Ges (strict mode). It adds
# -enable-16bit-types only on a device with 16-bit shader types, which needs shader model 6.2, and debug flags only
# with its debug instance flag.
hlsl_version=2018
nanoseconds_per_millisecond=1000000
# args.txt ends without a line break, where read returns non-zero after it filled the names.
{ read -r entry profile || [ -n "$profile" ]; } < args.txt
start=$(date +%s%N)
status=0
LD_LIBRARY_PATH="$dxc/lib" timeout "$limit" "$dxc/bin/dxc" -E "$entry" -T "$profile" -HV "$hlsl_version" \
    -no-warnings -Ges -Fo out.dxil in.hlsl > messages.txt 2>&1 || status=$?
echo "$status $((($(date +%s%N) - start) / nanoseconds_per_millisecond))" > result.txt
