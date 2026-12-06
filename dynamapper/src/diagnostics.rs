//! Runtime diagnostics: the frame rate and its limiter, the timed land and texture systems, Bevy's diagnostic
//! plugins and, with the `gpu-profiling` feature, the GPU pass profiler.

pub mod frame_limiter;
pub mod frame_rate;
pub mod gpu_profiling;

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use bevy::{
    diagnostic::{Diagnostic, DiagnosticsStore},
    prelude::*,
};
use parking_lot::Mutex;

use crate::{
    settings::{SectWorldRenderingDiagnostics, Settings},
    console_logger::{self, LogAbout, LogSev},
    app::app_states::AppState,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorldmapTimedSystem {
    ChunkSync,
    ChunkDraw,
}

impl WorldmapTimedSystem {
    fn label(self) -> &'static str {
        match self {
            Self::ChunkSync => "chunk_sync",
            Self::ChunkDraw => "chunk_draw",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorldmapCrossAppTimedSystem {
    AtlasStage,
    AtlasExtract,
    AtlasUpload,
    TextureArrayExtract,
    TextureArrayUpload,
    RenderExtractCommands,
    RenderQueue,
    RenderPhaseSort,
    RenderPrepare,
    RenderExecute,
    RenderCleanup,
}

impl WorldmapCrossAppTimedSystem {
    fn label(self) -> &'static str {
        match self {
            Self::AtlasStage => "atlas_stage",
            Self::AtlasExtract => "atlas_extract",
            Self::AtlasUpload => "atlas_upload",
            Self::TextureArrayExtract => "texarray_extract",
            Self::TextureArrayUpload => "texarray_upload",
            Self::RenderExtractCommands => "render_extract_cmd",
            Self::RenderQueue => "render_queue",
            Self::RenderPhaseSort => "render_phase_sort",
            Self::RenderPrepare => "render_prepare",
            Self::RenderExecute => "render_execute",
            Self::RenderCleanup => "render_cleanup",
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct RunningSystemTimer {
    pub last_us: u64,
    pub max_us: u64,
    pub avg_us: f64,
    pub samples: u64,
}

impl RunningSystemTimer {
    pub fn record(&mut self, elapsed: Duration) {
        let elapsed_us = elapsed.as_micros().min(u128::from(u64::MAX)) as u64;
        self.last_us = elapsed_us;
        self.max_us = self.max_us.max(elapsed_us);
        self.samples = self.samples.saturating_add(1);

        let sample_count = self.samples as f64;
        self.avg_us += (elapsed_us as f64 - self.avg_us) / sample_count;
    }
}

impl std::fmt::Display for RunningSystemTimer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let last_ms = self.last_us / 1000;
        let last_rem = (self.last_us % 1000) / 10;

        let avg_us_total = (self.avg_us * 100.0) as u64;
        let avg_ms = avg_us_total / 100000;
        let avg_rem = (avg_us_total % 100000) / 1000;

        let max_ms = self.max_us / 1000;
        let max_rem = (self.max_us % 1000) / 10;

        write!(
            f,
            "last {}.{:02} ms | avg {}.{:02} ms | max {}.{:02} ms",
            last_ms, last_rem, avg_ms, avg_rem, max_ms, max_rem
        )
    }
}

#[derive(Resource, Default)]
pub struct WorldmapSystemDiagnostics {
    pub chunk_sync: RunningSystemTimer,
    pub chunk_draw: RunningSystemTimer,
}

impl WorldmapSystemDiagnostics {
    pub fn record(&mut self, kind: WorldmapTimedSystem, elapsed: Duration) {
        match kind {
            WorldmapTimedSystem::ChunkSync => self.chunk_sync.record(elapsed),
            WorldmapTimedSystem::ChunkDraw => self.chunk_draw.record(elapsed),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct WorldmapCrossAppDiagnosticsSnapshot {
    pub atlas_stage: RunningSystemTimer,
    pub atlas_extract: RunningSystemTimer,
    pub atlas_upload: RunningSystemTimer,
    pub texture_array_extract: RunningSystemTimer,
    pub texture_array_upload: RunningSystemTimer,
    pub render_extract_commands: RunningSystemTimer,
    pub render_queue: RunningSystemTimer,
    pub render_phase_sort: RunningSystemTimer,
    pub render_prepare: RunningSystemTimer,
    pub render_execute: RunningSystemTimer,
    pub render_cleanup: RunningSystemTimer,
}

#[derive(Default)]
struct WorldmapCrossAppDiagnosticsState {
    atlas_stage: RunningSystemTimer,
    atlas_extract: RunningSystemTimer,
    atlas_upload: RunningSystemTimer,
    texture_array_extract: RunningSystemTimer,
    texture_array_upload: RunningSystemTimer,
    render_extract_commands: RunningSystemTimer,
    render_queue: RunningSystemTimer,
    render_phase_sort: RunningSystemTimer,
    render_prepare: RunningSystemTimer,
    render_execute: RunningSystemTimer,
    render_cleanup: RunningSystemTimer,
}

#[derive(Resource, Clone, Default)]
pub struct WorldmapCrossAppDiagnostics {
    shared: Arc<Mutex<WorldmapCrossAppDiagnosticsState>>,
}

impl WorldmapCrossAppDiagnostics {
    pub fn record(&self, kind: WorldmapCrossAppTimedSystem, elapsed: Duration) {
        let mut diagnostics = self.shared.lock();
        match kind {
            WorldmapCrossAppTimedSystem::AtlasStage => diagnostics.atlas_stage.record(elapsed),
            WorldmapCrossAppTimedSystem::AtlasExtract => diagnostics.atlas_extract.record(elapsed),
            WorldmapCrossAppTimedSystem::AtlasUpload => diagnostics.atlas_upload.record(elapsed),
            WorldmapCrossAppTimedSystem::TextureArrayExtract => {
                diagnostics.texture_array_extract.record(elapsed);
            }
            WorldmapCrossAppTimedSystem::TextureArrayUpload => {
                diagnostics.texture_array_upload.record(elapsed);
            }
            WorldmapCrossAppTimedSystem::RenderExtractCommands => {
                diagnostics.render_extract_commands.record(elapsed);
            }
            WorldmapCrossAppTimedSystem::RenderQueue => diagnostics.render_queue.record(elapsed),
            WorldmapCrossAppTimedSystem::RenderPhaseSort => {
                diagnostics.render_phase_sort.record(elapsed);
            }
            WorldmapCrossAppTimedSystem::RenderPrepare => {
                diagnostics.render_prepare.record(elapsed);
            }
            WorldmapCrossAppTimedSystem::RenderExecute => {
                diagnostics.render_execute.record(elapsed);
            }
            WorldmapCrossAppTimedSystem::RenderCleanup => {
                diagnostics.render_cleanup.record(elapsed);
            }
        }
    }

    pub fn snapshot(&self) -> WorldmapCrossAppDiagnosticsSnapshot {
        let diagnostics = self.shared.lock();
        WorldmapCrossAppDiagnosticsSnapshot {
            atlas_stage: diagnostics.atlas_stage,
            atlas_extract: diagnostics.atlas_extract,
            atlas_upload: diagnostics.atlas_upload,
            texture_array_extract: diagnostics.texture_array_extract,
            texture_array_upload: diagnostics.texture_array_upload,
            render_extract_commands: diagnostics.render_extract_commands,
            render_queue: diagnostics.render_queue,
            render_phase_sort: diagnostics.render_phase_sort,
            render_prepare: diagnostics.render_prepare,
            render_execute: diagnostics.render_execute,
            render_cleanup: diagnostics.render_cleanup,
        }
    }
}

#[derive(Resource, Default)]
struct RenderScheduleTimerState {
    extract_commands_start: Option<Instant>,
    queue_start: Option<Instant>,
    phase_sort_start: Option<Instant>,
    prepare_start: Option<Instant>,
    render_start: Option<Instant>,
    cleanup_start: Option<Instant>,
}

fn sys_mark_render_extract_commands_start(mut state: ResMut<RenderScheduleTimerState>) {
    state.extract_commands_start = Some(Instant::now());
}

fn sys_mark_render_extract_commands_end(
    mut state: ResMut<RenderScheduleTimerState>,
    diagnostics: Res<WorldmapCrossAppDiagnostics>,
) {
    if let Some(start) = state.extract_commands_start.take() {
        diagnostics.record(
            WorldmapCrossAppTimedSystem::RenderExtractCommands,
            start.elapsed(),
        );
    }
}

fn sys_mark_render_queue_start(mut state: ResMut<RenderScheduleTimerState>) {
    state.queue_start = Some(Instant::now());
}

fn sys_mark_render_queue_end(
    mut state: ResMut<RenderScheduleTimerState>,
    diagnostics: Res<WorldmapCrossAppDiagnostics>,
) {
    if let Some(start) = state.queue_start.take() {
        diagnostics.record(WorldmapCrossAppTimedSystem::RenderQueue, start.elapsed());
    }
}

fn sys_mark_render_phase_sort_start(mut state: ResMut<RenderScheduleTimerState>) {
    state.phase_sort_start = Some(Instant::now());
}

fn sys_mark_render_phase_sort_end(
    mut state: ResMut<RenderScheduleTimerState>,
    diagnostics: Res<WorldmapCrossAppDiagnostics>,
) {
    if let Some(start) = state.phase_sort_start.take() {
        diagnostics.record(
            WorldmapCrossAppTimedSystem::RenderPhaseSort,
            start.elapsed(),
        );
    }
}

fn sys_mark_render_prepare_start(mut state: ResMut<RenderScheduleTimerState>) {
    state.prepare_start = Some(Instant::now());
}

fn sys_mark_render_prepare_end(
    mut state: ResMut<RenderScheduleTimerState>,
    diagnostics: Res<WorldmapCrossAppDiagnostics>,
) {
    if let Some(start) = state.prepare_start.take() {
        diagnostics.record(WorldmapCrossAppTimedSystem::RenderPrepare, start.elapsed());
    }
}

fn sys_mark_render_execute_start(mut state: ResMut<RenderScheduleTimerState>) {
    state.render_start = Some(Instant::now());
}

fn sys_mark_render_execute_end(
    mut state: ResMut<RenderScheduleTimerState>,
    diagnostics: Res<WorldmapCrossAppDiagnostics>,
) {
    if let Some(start) = state.render_start.take() {
        diagnostics.record(WorldmapCrossAppTimedSystem::RenderExecute, start.elapsed());
    }
}

fn sys_mark_render_cleanup_start(mut state: ResMut<RenderScheduleTimerState>) {
    state.cleanup_start = Some(Instant::now());
}

fn sys_mark_render_cleanup_end(
    mut state: ResMut<RenderScheduleTimerState>,
    diagnostics: Res<WorldmapCrossAppDiagnostics>,
) {
    if let Some(start) = state.cleanup_start.take() {
        diagnostics.record(WorldmapCrossAppTimedSystem::RenderCleanup, start.elapsed());
    }
}

pub struct ScopedWorldmapSystemTimer<'a> {
    diagnostics: &'a mut WorldmapSystemDiagnostics,
    kind: WorldmapTimedSystem,
    start: Instant,
}

impl Drop for ScopedWorldmapSystemTimer<'_> {
    fn drop(&mut self) {
        self.diagnostics.record(self.kind, self.start.elapsed());
    }
}

pub fn scoped_worldmap_timer<'a>(
    diagnostics: &'a mut WorldmapSystemDiagnostics,
    kind: WorldmapTimedSystem,
) -> ScopedWorldmapSystemTimer<'a> {
    ScopedWorldmapSystemTimer {
        diagnostics,
        kind,
        start: Instant::now(),
    }
}

pub struct ScopedWorldmapCrossAppTimer<'a> {
    diagnostics: &'a WorldmapCrossAppDiagnostics,
    kind: WorldmapCrossAppTimedSystem,
    start: Instant,
}

impl Drop for ScopedWorldmapCrossAppTimer<'_> {
    fn drop(&mut self) {
        self.diagnostics.record(self.kind, self.start.elapsed());
    }
}

pub fn scoped_worldmap_cross_app_timer<'a>(
    diagnostics: &'a WorldmapCrossAppDiagnostics,
    kind: WorldmapCrossAppTimedSystem,
) -> ScopedWorldmapCrossAppTimer<'a> {
    ScopedWorldmapCrossAppTimer {
        diagnostics,
        kind,
        start: Instant::now(),
    }
}

#[derive(Resource, Default)]
pub struct WorldmapRuntimeDiagnostics {
    pub map_id: u32,
    pub visible_chunk_target: usize,
    pub desired_scale: Option<u32>,
    pub committed_scale: Option<u32>,
    pub transition_target_scale: Option<u32>,
    pub live_chunks: u32,
    pub pending_spawns: usize,
    pub pending_despawns: usize,
}

#[derive(Resource)]
struct DiagnosticDumpState {
    timer: Timer,
    interval_sec: f32,
}

impl Default for DiagnosticDumpState {
    fn default() -> Self {
        Self {
            timer: Timer::from_seconds(2.0, TimerMode::Repeating),
            interval_sec: 2.0,
        }
    }
}

pub fn add_diagnostics_plugins(app: &mut App, config: &SectWorldRenderingDiagnostics) {
    let cross_app_diagnostics = WorldmapCrossAppDiagnostics::default();
    app.insert_resource(cross_app_diagnostics.clone());
    if let Some(render_app) = app.get_sub_app_mut(bevy::render::RenderApp) {
        render_app.insert_resource(cross_app_diagnostics.clone());

        if config.log_system_timers {
            // It measures how long the CPU spent preparing data for the GPU.
            render_app.init_resource::<RenderScheduleTimerState>();
            render_app.add_systems(
                bevy::render::Render,
                (
                    sys_mark_render_extract_commands_start
                        .before(bevy::render::RenderSystems::ExtractCommands),
                    sys_mark_render_extract_commands_end
                        .after(bevy::render::RenderSystems::ExtractCommands)
                        .before(bevy::render::RenderSystems::PrepareAssets),
                    sys_mark_render_queue_start.before(bevy::render::RenderSystems::Queue),
                    sys_mark_render_queue_end
                        .after(bevy::render::RenderSystems::Queue)
                        .before(bevy::render::RenderSystems::PhaseSort),
                    sys_mark_render_phase_sort_start.before(bevy::render::RenderSystems::PhaseSort),
                    sys_mark_render_phase_sort_end
                        .after(bevy::render::RenderSystems::PhaseSort)
                        .before(bevy::render::RenderSystems::Prepare),
                    sys_mark_render_prepare_start.before(bevy::render::RenderSystems::Prepare),
                    sys_mark_render_prepare_end
                        .after(bevy::render::RenderSystems::Prepare)
                        .before(bevy::render::RenderSystems::Render),
                    sys_mark_render_execute_start.before(bevy::render::RenderSystems::Render),
                    sys_mark_render_execute_end
                        .after(bevy::render::RenderSystems::Render)
                        .before(bevy::render::RenderSystems::Cleanup),
                    sys_mark_render_cleanup_start.before(bevy::render::RenderSystems::Cleanup),
                    sys_mark_render_cleanup_end
                        .after(bevy::render::RenderSystems::Cleanup)
                        .before(bevy::render::RenderSystems::PostCleanup),
                ),
            );
        }
    }

    {
        let mut registry = crate::util_lib::tracked_plugin::plugin_registry()
            .lock()
            .expect("plugin registry poisoned");
        if config.dump_to_console {
            registry.record("RenderDiagnosticsPlugin", "Core");
        }
        if config.enable_render_diagnostics || config.log_render_breakdown {
            registry.record("BevyRenderDiagnosticsPlugin", "Core");
        }
    }
    if config.enable_render_diagnostics || config.log_render_breakdown {
        // Actual GPU time spent in specific passes (e.g., how many milliseconds the GPU took to draw the terrain).
        // Hardware counts like Vertex/Fragment shader invocations and clipper primitives.
        app.add_plugins((
            // `SystemInformationDiagnosticsPlugin` is intentionally NOT used here:
            // it fails to initialize with dynamic_linking enabled (emits a 'not supported'
            // warning and returns no data). We read CPU/RAM directly via `sysinfo` instead
            // (see `ui/overlays/performance.rs`).

            // GPU pipeline statistics (vertex/fragment invocations, clipper primitives).
            // On Vulkan/DX12 also provides GPU elapsed time per pass.
            bevy::render::diagnostic::RenderDiagnosticsPlugin,
        ));
    }

    app.init_resource::<WorldmapSystemDiagnostics>()
        .init_resource::<WorldmapRuntimeDiagnostics>();

    if config.dump_to_console {
        app.init_resource::<DiagnosticDumpState>().add_systems(
            Update,
            sys_dump_configurable_diagnostics.run_if(in_state(AppState::InGame)),
        );
    }
}

/// Plugin that logs the active GPU preprocessing mode during app build.
/// Runs in `finish()` — after `RenderPlugin` has initialised `GpuPreprocessingSupport`
/// in the render sub-app — so the resource is guaranteed to exist and the check
/// happens exactly once with zero runtime cost.
pub struct LogGpuPreprocessingModePlugin;

impl Plugin for LogGpuPreprocessingModePlugin {
    fn build(&self, _app: &mut App) {}

    fn finish(&self, app: &mut App) {
        use bevy::render::batching::gpu_preprocessing::{
            GpuPreprocessingMode, GpuPreprocessingSupport,
        };

        let Some(render_app) = app.get_sub_app(bevy::render::RenderApp) else {
            console_logger::one(
                LogSev::Warn,
                LogAbout::Performance,
                "[GPU Batching] RenderApp not available — cannot query GpuPreprocessingMode",
            );
            return;
        };

        let Some(support) = render_app.world().get_resource::<GpuPreprocessingSupport>() else {
            console_logger::one(
                LogSev::Warn,
                LogAbout::Performance,
                "[GPU Batching] GpuPreprocessingSupport not yet initialised at finish()",
            );
            return;
        };

        let mode_str = match support.max_supported_mode {
            GpuPreprocessingMode::None => "None (CPU-only, WebGL2 / no compute)",
            GpuPreprocessingMode::PreprocessingOnly => {
                "PreprocessingOnly (GPU uniforms, CPU draw calls)"
            }
            GpuPreprocessingMode::Culling => {
                "Culling (full GPU frustum culling + multi_draw_indirect)"
            }
        };
        console_logger::one(
            LogSev::Warn,
            LogAbout::Performance,
            &format!("[GPU Batching] GpuPreprocessingMode = {mode_str}"),
        );
    }
}

/// The prefix of every render diagnostics path: `render/<span>/<statistic>`.
const RENDER_DIAGNOSTIC_PREFIX: &str = "render/";
/// The render diagnostics' statistics of a pass span, in the order the pass line prints them, with their labels.
const RENDER_PASS_STATISTICS: [(&str, &str); 6] = [
    ("elapsed_gpu", ""),
    ("vertex_shader_invocations", "vert"),
    ("clipper_invocations", "clip in"),
    ("clipper_primitives_out", "clip out"),
    ("fragment_shader_invocations", "frag"),
    ("compute_shader_invocations", "compute"),
];
/// `RENDER_PASS_STATISTICS`' index of the GPU time.
const ELAPSED_GPU: usize = 0;
/// `RENDER_PASS_STATISTICS`' index of the fragment shader invocations.
const FRAGMENT_INVOCATIONS: usize = 4;

/// One render diagnostics span over the dump interval: each of `RENDER_PASS_STATISTICS`, one mean per frame for each
/// view that ran the span (`per_view_means`), empty where the span has no such statistic.
struct RenderPassStats {
    span: String,
    statistics: [Vec<f64>; RENDER_PASS_STATISTICS.len()],
}

/// Every pass the render diagnostics timed over the last `interval`, the costliest first.
fn render_passes(diagnostics: &DiagnosticsStore, interval: Duration) -> Vec<RenderPassStats> {
    let since = Instant::now().checked_sub(interval).unwrap_or_else(Instant::now);
    let mut passes: Vec<RenderPassStats> = Vec::new();
    for diag in diagnostics.iter() {
        let Some(rest) = diag.path().as_str().strip_prefix(RENDER_DIAGNOSTIC_PREFIX) else {
            continue;
        };
        let Some((span, statistic)) = rest.rsplit_once('/') else {
            continue;
        };
        let Some(index) = RENDER_PASS_STATISTICS.iter().position(|(name, _)| *name == statistic) else {
            continue;
        };
        let values = per_view_means(diag, since);
        if values.is_empty() {
            continue;
        }
        let at = match passes.iter().position(|pass| pass.span == span) {
            Some(at) => at,
            None => {
                passes.push(RenderPassStats { span: span.to_string(), statistics: Default::default() });
                passes.len() - 1
            }
        };
        passes[at].statistics[index] = values;
    }
    passes.retain(|pass| !pass.statistics[ELAPSED_GPU].is_empty());
    passes.sort_by(|a, b| {
        let gpu = |pass: &RenderPassStats| pass.statistics[ELAPSED_GPU].iter().sum::<f64>();
        gpu(b).total_cmp(&gpu(a))
    });
    passes
}

/// One of `RENDER_PASS_STATISTICS` of `span`, per frame, summed over the views that ran it: `None` when the span did
/// not run or has no such statistic.
fn pass_total(passes: &[RenderPassStats], span: &str, statistic: usize) -> Option<f64> {
    let values = &passes.iter().find(|pass| pass.span == span)?.statistics[statistic];
    (!values.is_empty()).then(|| values.iter().sum())
}

/// The mean of each view's value over the frames `diag` measured since `since`. The views that run a pass share its
/// span name (the world camera, the light buffer camera, the UI camera), so the store holds one measurement per view
/// under one path, all stamped with the time their frame's diagnostics arrived, in the order the views ran.
fn per_view_means(diag: &Diagnostic, since: Instant) -> Vec<f64> {
    let mut sums: Vec<(f64, u32)> = Vec::new();
    let mut frame = None;
    let mut view = 0;
    for measurement in diag.measurements().filter(|measurement| measurement.time >= since) {
        if frame != Some(measurement.time) {
            frame = Some(measurement.time);
            view = 0;
        }
        if sums.len() <= view {
            sums.push((0.0, 0));
        }
        sums[view].0 += measurement.value;
        sums[view].1 += 1;
        view += 1;
    }
    sums.into_iter().map(|(sum, frames)| sum / f64::from(frames)).collect()
}

/// A span's name for the log: a generic's type path cut to its last segment, so Bevy's fullscreen passes
/// (`fullscreen_material_pass<path::FogPostProcessUniform>`) read as `fullscreen_material_pass<FogPostProcessUniform>`.
fn short_span_name(span: &str) -> String {
    match (span.find('<'), span.rfind("::")) {
        (Some(open), Some(last)) if last > open => format!("{}{}", &span[..=open], &span[last + 2..]),
        _ => span.to_string(),
    }
}

/// Every pass of `render_passes`: its GPU time and pipeline statistics, each the mean per frame of every view that
/// ran the pass, joined by `+` in the views' order. For example
/// `main_transparent_pass_3d 0.21+1.90 ms (vert 0.01M+0.30M, clip in ..., frag 0.20M+3.10M)`.
fn render_passes_line(passes: &[RenderPassStats]) -> String {
    let mut line = String::from("Render passes");
    for RenderPassStats { span, statistics } in passes {
        let gpu = statistics[ELAPSED_GPU].iter().map(|value| format!("{value:.2}")).collect::<Vec<_>>().join("+");
        let counts: Vec<String> = RENDER_PASS_STATISTICS
            .iter()
            .zip(statistics)
            .skip(ELAPSED_GPU + 1)
            .filter(|(_, values)| !values.is_empty())
            .map(|((_, label), values)| {
                let views: Vec<String> = values.iter().map(|value| format_count(Some(*value))).collect();
                format!("{label} {}", views.join("+"))
            })
            .collect();
        line.push_str(&format!(" | {} {gpu} ms", short_span_name(span)));
        if !counts.is_empty() {
            line.push_str(&format!(" ({})", counts.join(", ")));
        }
    }
    line
}

fn format_ms(value: Option<f64>) -> String {
    value
        .map(|value| format!("{value:.2} ms"))
        .unwrap_or_else(|| "--".to_string())
}

fn format_count(value: Option<f64>) -> String {
    let Some(value) = value else {
        return "--".to_string();
    };

    if value >= 1_000_000.0 {
        format!("{:.2}M", value / 1_000_000.0)
    } else if value >= 1_000.0 {
        format!("{:.2}K", value / 1_000.0)
    } else {
        format!("{value:.0}")
    }
}

fn format_opt_u32(value: Option<u32>) -> String {
    value
        .map(|value| value.to_string())
        .unwrap_or_else(|| "-".to_string())
}

fn sys_dump_configurable_diagnostics(
    time: Res<Time<Real>>,
    settings: Res<Settings>,
    diagnostics: Res<DiagnosticsStore>,
    frame_rate: Res<frame_rate::MeasuredFrameRate>,
    runtime: Res<WorldmapRuntimeDiagnostics>,
    system_timers: Res<WorldmapSystemDiagnostics>,
    cross_app_timers: Res<WorldmapCrossAppDiagnostics>,
    land_upload_telemetry: Res<crate::render::assets::tile_atlas::LandUploadTelemetry>,
    mut dump_state: ResMut<DiagnosticDumpState>,
) {
    let config = &settings.world_rendering.diagnostics;
    let interval_sec = config.dump_interval_sec.max(0.1);
    if (dump_state.interval_sec - interval_sec).abs() > f32::EPSILON {
        dump_state.interval_sec = interval_sec;
        dump_state.timer = Timer::from_seconds(interval_sec, TimerMode::Repeating);
    }

    if !config.dump_to_console {
        dump_state.timer.reset();
        return;
    }

    dump_state.timer.tick(time.delta());
    if !dump_state.timer.just_finished() {
        return;
    }

    let fps = frame_rate.frames_per_second()
        .map(|fps| format!("{fps:.0}"))
        .unwrap_or_else(|| "--".to_string());
    let frame_time = frame_rate.frame_ms();

    let upload_snapshot = land_upload_telemetry.snapshot();
    let cross_app_snapshot = cross_app_timers.snapshot();

    let mut output = String::with_capacity(1024);
    use std::fmt::Write;

    let _ = writeln!(
        &mut output,
        "Worldmap diag | fps {fps} | frame {}",
        format_ms(frame_time),
    );

    if config.log_render_breakdown {
        // Each figure is the pass's mean per frame, summed over the views that ran it: the views share span names, and
        // the store's smoothed value of a shared path would average the light buffer camera's passes, run at night,
        // with the world camera's.
        let passes = render_passes(&diagnostics, Duration::from_secs_f32(interval_sec));
        let main_opaque_gpu = pass_total(&passes, "main_opaque_pass_3d", ELAPSED_GPU);
        let upscaling_gpu = pass_total(&passes, "upscaling", ELAPSED_GPU);
        let total_gpu = (!passes.is_empty())
            .then(|| passes.iter().map(|pass| pass.statistics[ELAPSED_GPU].iter().sum::<f64>()).sum());
        let main_frag = pass_total(&passes, "main_opaque_pass_3d", FRAGMENT_INVOCATIONS);
        let upscaling_frag = pass_total(&passes, "upscaling", FRAGMENT_INVOCATIONS);
        // The "uod" light cover's passes (lighting/light_scene.rs).
        let light_scene_gpu = pass_total(&passes, "light_scene", ELAPSED_GPU);
        let light_sprites_gpu = pass_total(&passes, "deferred_light_sprites", ELAPSED_GPU);

        let _ = writeln!(
            &mut output,
            "Render | total gpu {} | main3d {} | upscale {} | frag main3d {} | frag upscale {} | light scene {} \
             | light sprites {}",
            format_ms(total_gpu),
            format_ms(main_opaque_gpu),
            format_ms(upscaling_gpu),
            format_count(main_frag),
            format_count(upscaling_frag),
            format_ms(light_scene_gpu),
            format_ms(light_sprites_gpu),
        );
        let _ = writeln!(&mut output, "{}", render_passes_line(&passes));
    }

    if config.log_world_state {
        let upload_backlog = if upload_snapshot.pending_ops > 0 || upload_snapshot.pending_bytes > 0
        {
            format!(
                " | upload backlog {} ops / {} bytes",
                upload_snapshot.pending_ops, upload_snapshot.pending_bytes,
            )
        } else {
            String::new()
        };
        let _ = writeln!(
            &mut output,
            "World | map {} | live {} | target {} | desired {} | committed {} | transition {} | pending spawns {} | pending despawns {}{}",
            runtime.map_id,
            runtime.live_chunks,
            runtime.visible_chunk_target,
            format_opt_u32(runtime.desired_scale),
            format_opt_u32(runtime.committed_scale),
            format_opt_u32(runtime.transition_target_scale),
            runtime.pending_spawns,
            runtime.pending_despawns,
            upload_backlog,
        );
    }

    if config.log_system_timers {
        let tracked_main_last_ms =
            (system_timers.chunk_sync.last_us + system_timers.chunk_draw.last_us) as f64 / 1000.0;
        let frame_gap_ms = frame_time.map(|value| (value - tracked_main_last_ms).max(0.0));

        let _ = writeln!(
            &mut output,
            "CPU | {}: {} | {}: {}",
            WorldmapTimedSystem::ChunkSync.label(),
            system_timers.chunk_sync,
            WorldmapTimedSystem::ChunkDraw.label(),
            system_timers.chunk_draw,
        );
        let _ = writeln!(
            &mut output,
            "Aux | {}: {} | {}: {} | {}: {} | {}: {} | {}: {}",
            WorldmapCrossAppTimedSystem::AtlasStage.label(),
            cross_app_snapshot.atlas_stage,
            WorldmapCrossAppTimedSystem::AtlasExtract.label(),
            cross_app_snapshot.atlas_extract,
            WorldmapCrossAppTimedSystem::AtlasUpload.label(),
            cross_app_snapshot.atlas_upload,
            WorldmapCrossAppTimedSystem::TextureArrayExtract.label(),
            cross_app_snapshot.texture_array_extract,
            WorldmapCrossAppTimedSystem::TextureArrayUpload.label(),
            cross_app_snapshot.texture_array_upload,
        );
        let _ = writeln!(
            &mut output,
            "RenderCPU | {}: {} | {}: {} | {}: {} | {}: {} | {}: {} | {}: {}",
            WorldmapCrossAppTimedSystem::RenderExtractCommands.label(),
            cross_app_snapshot.render_extract_commands,
            WorldmapCrossAppTimedSystem::RenderQueue.label(),
            cross_app_snapshot.render_queue,
            WorldmapCrossAppTimedSystem::RenderPhaseSort.label(),
            cross_app_snapshot.render_phase_sort,
            WorldmapCrossAppTimedSystem::RenderPrepare.label(),
            cross_app_snapshot.render_prepare,
            WorldmapCrossAppTimedSystem::RenderExecute.label(),
            cross_app_snapshot.render_execute,
            WorldmapCrossAppTimedSystem::RenderCleanup.label(),
            cross_app_snapshot.render_cleanup,
        );
        let _ = writeln!(
            &mut output,
            "Frame gap | main-world tracked {:.2} ms | residual {}",
            tracked_main_last_ms,
            format_ms(frame_gap_ms),
        );
    }

    console_logger::one(
        LogSev::Diagnostics,
        LogAbout::Performance,
        output.trim_end(),
    );
}
