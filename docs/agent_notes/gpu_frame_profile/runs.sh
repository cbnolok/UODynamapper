#!/bin/sh
# The launches of gpu_frame_profile.md, in order. Run from the study's scratch folder (gp_measure.py's HP_SCRATCH),
# with the binary in bin/ and the asset trees made by make_trees.py in trees/:
#   python3 -I -B make_trees.py WORKTREE trees
# Timed launches take the shared BENCHMARK_RUNNING marker (--bench); the statistics launches do not.
HERE=$(dirname "$(readlink -f "$0")")
SKILL="$HERE/../../../skills/renderer-profiling/scripts"
GP="python3 -I -B $SKILL/gp_measure.py run"
BIN=bin/dynamapper-prof
SCENES="city-britain zoomout-britain trammel-overview"
mkdir -p runs

# Baseline: every view in all four styles, twice; the perspective city in the EC styles, twice.
for run in 1 2; do
    $GP runs/base.json --label "base$run" --binary $BIN --tree trees/base --bench >> runs/base.log 2>&1
    $GP runs/base.json --label "persp$run" --binary $BIN --tree trees/base --bench --camera perspective \
        --scene city-britain --style enhanced kr painterly >> runs/base.log 2>&1
done

# Attribution probes (diagnostic shader patches and setting toggles), one launch per style. The art probes run in
# Classic and Enhanced only: every style draws the art with the same pipeline.
probe() {
    label=$1
    shift
    $GP runs/probes.json --label "$label" --binary $BIN --bench "$@" >> runs/probes.log 2>&1
}
probe noland --tree trees/noland --scene $SCENES
probe nggc --tree trees/base --scene $SCENES --env RADV_PERFTEST=nggc
probe offscreen --tree trees/offscreen --scene zoomout-britain trammel-overview --style classic enhanced
probe noshadow --tree trees/noshadow --scene $SCENES city-britain-night --style kr painterly
probe artattrs --tree trees/artattrs --scene $SCENES --style classic enhanced
probe vertexid --tree trees/vertexid --scene $SCENES --style classic enhanced
probe noart --tree trees/noart --scene $SCENES
probe staticsoff --tree trees/base --scene $SCENES --toggle enable_statics=false --style classic enhanced
probe artdiscard --tree trees/artdiscard --scene $SCENES --style classic enhanced
probe lightsoff --tree trees/base --scene city-britain-night trammel-overview --toggle enable_static_lights=false \
    --style enhanced

# Pixel identity of the vertexid probe (captures, untimed): hp_identity.py runs/identity-base.json
# runs/identity-vertexid.json. hp_measure.py has no zoomout-britain, so it captures the other two scenes.
HP="python3 -I -B $SKILL/hp_measure.py run"
export HP_SCRATCH="$PWD"
for tree in base vertexid; do
    $HP "runs/identity-$tree.json" --label "identity-$tree" --binary $BIN --tree "trees/$tree" \
        --style classic enhanced kr --scene city-britain trammel-overview --capture --no-off --sample 1 \
        >> runs/identity.log 2>&1
done

# RADV compiler statistics (no timing); the skill's shader_stats_table.py reads them from the launch's app.log.
SCENES="city-britain city-britain-night trammel-overview"
for style in classic enhanced kr painterly; do
    $GP "runs/stats-$style.json" --label "stats-$style" --binary $BIN --tree trees/base --style "$style" \
        --scene $SCENES --night-classic --sample 2 \
        --env RADV_DEBUG=shaderstats,nocache --env MESA_SHADER_CACHE_DISABLE=true >> runs/stats.log 2>&1
done
$GP runs/stats-mobiles.json --label stats-mobiles --binary $BIN --tree trees/base --style enhanced \
    --scene mobiles-planter --sample 2 \
    --env RADV_DEBUG=shaderstats,nocache --env MESA_SHADER_CACHE_DISABLE=true >> runs/stats.log 2>&1
