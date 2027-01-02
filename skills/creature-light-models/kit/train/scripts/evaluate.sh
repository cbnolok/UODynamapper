#!/bin/sh
# evaluate.sh RUN...: the scorer of data/truth, for finished runs (folders with net.pt). Results in res/NAME.txt and .json. PY: a Python with torch, numpy, scipy, Pillow (default: the kit's env); DEV: cpu or cuda; SET: tuning, judging or all
cd "$(dirname "$0")/.." || exit 1
K=$(cd .. && pwd); PY=${PY:-$K/env/bin/python}; DEV=${DEV:-cuda}; SET=${SET:-tuning}; export OMP_WAIT_POLICY=passive; mkdir -p res
case $SET in tuning) B="brute pinto";; judging) B="yeti villager bull fox hydra tyrant";; *) B="brute pinto yeti villager bull fox hydra tyrant";; esac
C=; for b in $B; do C="$C $K/data/truth/frames/ec-$b-22 $K/data/truth/frames/ec-$b-25"; done
for r in "$@"; do n=$(basename "$r")
  $PY -B scripts/infer.py "$r" "res/$n" $C --maps --device "$DEV" --threads 3 || exit 1
  OMP_NUM_THREADS=1 OPENBLAS_NUM_THREADS=1 $PY -B $K/data/truth/score_truth.py "res/$n" --normals "res/$n" --set "$SET" --jobs 3 --json "res/$n.json" > "res/$n.txt"; grep -A1 'mean' "res/$n.txt"
done
