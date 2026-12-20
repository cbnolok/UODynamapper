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
mkdir -p "$H/runs"
cd "$H" || exit 1
# measure OUT LABEL ARGUMENTS: one launch, its figures added to runs/OUT.json.
measure() {
    out=$1
    label=$2
    shift 2
    python3 -I -B "$D/../../../skills/renderer-profiling/scripts/hp_measure.py" run "$H/runs/$out.json" \
        --label "$label" --binary "$B" --tree "$T" "$@" || echo "FAILED $label"
}
# The shader statistics of one view.
stats() {
    label=$1
    shift
    measure stats "$label" --no-off --sample 1 --scene city-britain --style enhanced \
        --env RADV_DEBUG=shaderstats,nocache "$@"
}
# A timed launch, with captures; OUT is the label.
probe() {
    label=$1
    shift
    measure "$label" "$label" --capture --no-off --sample 5 --bench "$@"
}
# The same over seven scenes.
probe_scenes() {
    label=$1
    shift
    probe "$label" --scene city-britain yew-forest deceit-dungeon britain-house-zcut land-mountains trammel-overview \
        cave-black "$@"
}
stats stbase
stats stbound --env HP_STATICS_FIRST=1 --env HP_LAND_BOUND=1 --env HP_ART_VTX=1 --env HP_TR_GREATER=1
stats stcheap --env HP_LAND_CHEAP=1
stats stvtx --env HP_STATICS_FIRST=1 --env HP_LAND_VTX=1
measure base2 base2 --capture --sample 5 --bench --style classic enhanced kr painterly
probe noshadow --style classic enhanced painterly --env HP_NO_SHADOW_BATCH=1
probe combo --style classic enhanced kr painterly --env HP_STATICS_FIRST=1 --env HP_LAND_BOUND=1 --env HP_ART_VTX=1 \
    --env HP_TR_GREATER=1
probe_scenes sfbound --style classic enhanced kr --env HP_STATICS_FIRST=1 --env HP_LAND_BOUND=1
probe_scenes artgt --style classic enhanced kr --env HP_ART_VTX=1 --env HP_TR_GREATER=1
probe earlyx --scene city-britain deceit-dungeon britain-house-zcut cave-black --style classic enhanced kr painterly \
    --env HP_LAND_CHEAP=1
probe_scenes cull --style classic kr --env HP_STATIC_CULL=1
probe_scenes front --style kr --env HP_ART_VTX=1 --env HP_TR_GREATER=1 --env HP_OPAQUE_FRONT=1
probe sfvtx --scene city-britain land-mountains yew-forest --style kr enhanced --env HP_STATICS_FIRST=1 \
    --env HP_LAND_VTX=1
for pad in 64 32 16; do
    measure walk "walk$pad" --walk --sample 3 --bench --style kr --env "HP_PAD_TILES=$pad"
done
# A repeat of the baseline in the GPU-bound styles, for the timing noise.
probe_scenes base3 --style enhanced kr painterly
echo TIMINGS DONE
