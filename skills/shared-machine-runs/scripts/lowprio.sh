#!/bin/sh
# lowprio.sh COMMAND...: runs a build, a test or a GUI preview at idle priority on the second CPU cluster, clear of
# what another agent may be timing. It waits for free memory first: a few release builds at once fill the machine's
# 27 GB, and the kernel then kills one of them.
MIN_AVAILABLE_KIB=8388608
WAIT_SECONDS=20
BUILD_CPUS=4-9,14-19
BUILD_JOBS=6

while :; do
    available_kib=$(awk '/^MemAvailable:/ { print $2 }' /proc/meminfo)
    [ "$available_kib" -ge "$MIN_AVAILABLE_KIB" ] && break
    echo "lowprio: $available_kib KiB free, waiting for $MIN_AVAILABLE_KIB" >&2
    sleep "$WAIT_SECONDS"
done

CARGO_BUILD_JOBS=$BUILD_JOBS
export CARGO_BUILD_JOBS
exec taskset -c "$BUILD_CPUS" nice -n 19 ionice -c 3 "$@"
