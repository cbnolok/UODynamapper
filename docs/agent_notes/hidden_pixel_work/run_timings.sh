#!/bin/sh
# The timed launches of docs/agent_notes/hidden_pixel_work.md, run on dev 11a11c9f (the land shader at 6 waves).
# BIN is a build of that commit with the prototype's HP_* switches and TREE its assets (the note shows the shader
# parts; the prototype itself is not committed). Each timed launch holds BENCHMARK_RUNNING for itself only
# (hp_measure.py --bench); the shader statistics launches time nothing and take no lock.
#   run_timings.sh BIN TREE
D=$(dirname "$(readlink -f "$0")")
H=${HP_SCRATCH:-/home/claudio/rust-target/uodynamapper-scratch/hidden-pixels}
B=$1
T=$2
mkdir -p $H/runs
cd $H
M="python3 -I -B $D/../../../skills/renderer-profiling/scripts/hp_measure.py run"
ALL="classic enhanced kr painterly"
S3="classic enhanced kr"
M1="--scene city-britain yew-forest deceit-dungeon britain-house-zcut land-mountains trammel-overview cave-black"
STATS="--env RADV_DEBUG=shaderstats,nocache"
ST="--binary $B --tree $T --no-off --sample 1 --scene city-britain --style enhanced $STATS"
$M $H/runs/stats.json --label stbase $ST || echo FAILED stbase
$M $H/runs/stats.json --label stbound $ST --env HP_STATICS_FIRST=1 --env HP_LAND_BOUND=1 --env HP_ART_VTX=1 --env HP_TR_GREATER=1 || echo FAILED stbound
$M $H/runs/stats.json --label stcheap $ST --env HP_LAND_CHEAP=1 || echo FAILED stcheap
$M $H/runs/stats.json --label stvtx $ST --env HP_STATICS_FIRST=1 --env HP_LAND_VTX=1 || echo FAILED stvtx
P="--binary $B --tree $T --capture --no-off --sample 5 --bench"
$M $H/runs/base2.json --label base2 --binary $B --tree $T --capture --sample 5 --bench --style $ALL || echo FAILED base2
$M $H/runs/noshadow.json --label noshadow $P --style classic enhanced painterly --env HP_NO_SHADOW_BATCH=1 || echo FAILED noshadow
$M $H/runs/combo.json --label combo $P --style $ALL --env HP_STATICS_FIRST=1 --env HP_LAND_BOUND=1 --env HP_ART_VTX=1 --env HP_TR_GREATER=1 || echo FAILED combo
$M $H/runs/sfbound.json --label sfbound $P $M1 --style $S3 --env HP_STATICS_FIRST=1 --env HP_LAND_BOUND=1 || echo FAILED sfbound
$M $H/runs/artgt.json --label artgt $P $M1 --style $S3 --env HP_ART_VTX=1 --env HP_TR_GREATER=1 || echo FAILED artgt
$M $H/runs/earlyx.json --label earlyx $P --scene city-britain deceit-dungeon britain-house-zcut cave-black --style $ALL --env HP_LAND_CHEAP=1 || echo FAILED earlyx
$M $H/runs/cull.json --label cull $P $M1 --style classic kr --env HP_STATIC_CULL=1 || echo FAILED cull
$M $H/runs/front.json --label front $P $M1 --style kr --env HP_ART_VTX=1 --env HP_TR_GREATER=1 --env HP_OPAQUE_FRONT=1 || echo FAILED front
$M $H/runs/sfvtx.json --label sfvtx $P --scene city-britain land-mountains yew-forest --style kr enhanced --env HP_STATICS_FIRST=1 --env HP_LAND_VTX=1 || echo FAILED sfvtx
for pad in 64 32 16; do
  $M $H/runs/walk.json --label walk$pad --binary $B --tree $T --walk --sample 3 --bench --style kr --env HP_PAD_TILES=$pad || echo FAILED walk$pad
done
# A repeat of the baseline in the GPU-bound styles, for the timing noise.
$M $H/runs/base3.json --label base3 $P $M1 --style enhanced kr painterly || echo FAILED base3
echo TIMINGS DONE
