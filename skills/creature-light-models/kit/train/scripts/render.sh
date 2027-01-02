#!/bin/sh
# render.sh LIST [JOBS] [options of gen.py]: renders the bodies named in LIST (NAME:SEED a line) with JOBS Blender processes of two threads each, and shrinks them into data/ meanwhile. A second start goes on where the first stopped.
# The small set here: LIST = scripts/small.list, JOBS 2, --frames 3 --views 4 --samples 12. PY: a Python with numpy, scipy, Pillow, OpenEXR
cd "$(dirname "$0")/.." || exit 1
export OMP_NUM_THREADS=1 OPENBLAS_NUM_THREADS=1
list=$1; jobs=${2:-2}; shift; [ $# -gt 0 ] && shift; [ $# -gt 0 ] || set -- --frames 3 --views 4 --samples 12
PY=${PY:-$(cd .. && pwd)/env/bin/python}; mkdir -p exr data logs; rm -f exr/STOP
nice -n 19 "$PY" -B scripts/shrink.py exr data --watch 999999 > logs/shrink.log 2>&1 &
i=0; pids=
while [ $i -lt "$jobs" ]; do
  names=$(while read -r n; do [ -e "data/$(echo "$n" | tr : -).npz" ] || echo "$n"; done < "$list" | awk -v i=$i -v j="$jobs" 'NR%j==i' | paste -sd,)
  [ -n "$names" ] && { nice -n 19 blender -b --factory-startup --disable-autoexec -t 2 --python scripts/gen.py -- exr "$names" "$@" > "logs/gen$i.log" 2>&1 & pids="$pids $!"; }
  i=$((i + 1))
done
wait $pids; sleep 8; touch exr/STOP; wait; grep -h FAILED logs/gen*.log; echo finished: $(ls data/*.npz | wc -l) bodies in data
