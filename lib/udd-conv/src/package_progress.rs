use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use color_eyre::eyre::{self, WrapErr};
use crate::progress::{ProgressBar, ProgressStyle};
use udd_container::uddp::BuildError;
use udd_container::{
    BuildProgress, BuildProgressFile, BuildProgressPhase, CompressionFlag, CompressionSummary,
    UddpBuilder, UddpStreamingBuilder,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AssetTaskProgressStage {
    Extracting,
    PackingAtlas,
    EncodingBc7,
    ApplyingRdo,
    RegisteringPages,
    /// Evening the light of the creatures' frames, a few bodies at a time between the atlas pages.
    EveningLight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AssetTaskProgress {
    pub stage: AssetTaskProgressStage,
    pub completed: u64,
    pub total: u64,
}

#[derive(Debug)]
pub struct ConversionCancelled;

impl std::fmt::Display for ConversionCancelled {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("conversion cancelled")
    }
}

impl std::error::Error for ConversionCancelled {}

pub fn check_cancelled(is_cancelled: &dyn Fn() -> bool) -> eyre::Result<()> {
    if is_cancelled() {
        return Err(ConversionCancelled.into());
    }
    Ok(())
}

const MIN_PROGRESS_FRACTION: f64 = 0.0005;

fn min_progress_step(total: u64) -> u64 {
    ((total.max(1) as f64) * MIN_PROGRESS_FRACTION).ceil() as u64
}

fn should_emit_asset_progress(
    previous: Option<AssetTaskProgress>,
    next: AssetTaskProgress,
) -> bool {
    let Some(previous) = previous else {
        return true;
    };
    if previous.stage != next.stage || previous.total != next.total {
        return true;
    }
    next.completed >= next.total
        || next.completed.saturating_sub(previous.completed) >= min_progress_step(next.total)
}

fn should_emit_build_progress(previous: Option<BuildProgress>, next: BuildProgress) -> bool {
    let Some(previous) = previous else {
        return true;
    };
    if previous.phase != next.phase || previous.total != next.total {
        return true;
    }
    next.completed >= next.total
        || (next.completed as u64).saturating_sub(previous.completed as u64)
            >= min_progress_step(next.total as u64)
}

pub(crate) struct AssetProgressReporter<F> {
    callback: F,
    previous: Mutex<Option<AssetTaskProgress>>,
}

impl<F> AssetProgressReporter<F>
where
    F: Fn(AssetTaskProgress) + Sync,
{
    pub(crate) fn new(callback: F) -> Self {
        Self {
            callback,
            previous: Mutex::new(None),
        }
    }

    pub(crate) fn report(&self, progress: AssetTaskProgress) {
        let should_emit = {
            let mut previous = self.previous.lock().expect("asset progress reporter poisoned");
            if should_emit_asset_progress(*previous, progress) {
                *previous = Some(progress);
                true
            } else {
                false
            }
        };
        if should_emit {
            (self.callback)(progress);
        }
    }
}

struct BuildProgressReporter<F> {
    callback: F,
    previous: Option<BuildProgress>,
}

impl<F> BuildProgressReporter<F>
where
    F: FnMut(BuildProgress),
{
    fn new(callback: F) -> Self {
        Self {
            callback,
            previous: None,
        }
    }

    fn report(&mut self, progress: BuildProgress) {
        if should_emit_build_progress(self.previous, progress) {
            self.previous = Some(progress);
            (self.callback)(progress);
        }
    }
}

fn spinner_style() -> ProgressStyle {
    ProgressStyle::default_spinner()
        .template("{spinner:.green} [{elapsed_precise}] {msg}")
        .unwrap()
}

fn build_style() -> ProgressStyle {
    ProgressStyle::default_bar()
        .template("{spinner:.green} [{elapsed_precise}] [{bar:40.green/blue}] {pos}/{len} {msg} ({eta})")
        .unwrap()
        .progress_chars("#>-")
}

fn compression_message(summary: CompressionSummary) -> String {
    let zstd = summary.zstd_no_dict + summary.zstd_dict;
    let mut parts = Vec::new();
    if zstd > 0 {
        parts.push(format!("Zstd payload pass: {zstd} files"));
    }
    if summary.lz4_hc > 0 {
        parts.push(format!("LZ4 HC payload pass: {} files", summary.lz4_hc));
    }
    if summary.zstd_or_lz4_hc > 0 {
        parts.push(format!("Zstd or LZ4 HC payload pass: {} files", summary.zstd_or_lz4_hc));
    }
    if summary.bc7_fields_zstd > 0 {
        parts.push(format!("BC7 field split + Zstd payload pass: {} files", summary.bc7_fields_zstd));
    }
    if summary.bc7_fields_lz4_hc > 0 {
        parts.push(format!("BC7 field split + LZ4 HC payload pass: {} files", summary.bc7_fields_lz4_hc));
    }
    if summary.auto > 0 {
        parts.push(format!("auto compression evaluation: {} files", summary.auto));
    }
    if summary.raw > 0 {
        parts.push(format!("raw payload storage: {} files", summary.raw));
    }
    if parts.is_empty() {
        "package payload pass: no files".to_string()
    } else {
        parts.join(", ")
    }
}

fn phase_message(phase: BuildProgressPhase, compression_summary: CompressionSummary) -> String {
    match phase {
        BuildProgressPhase::TrainingDictionaries => "training compression dictionaries".to_string(),
        BuildProgressPhase::CompressingFiles => compression_message(compression_summary),
        BuildProgressPhase::Assembling => "assembling and writing package".to_string(),
    }
}

fn active_file_message(file: BuildProgressFile) -> String {
    let compression = match file.compression {
        CompressionFlag::ZstdNoDict | CompressionFlag::ZstdNoDictLevel(_) => "Zstd",
        CompressionFlag::ZstdStripsLevel { .. } => "Zstd strips",
        CompressionFlag::ZstdStripsWhenWorthLevel { .. } => "Zstd, in strips if they pay",
        CompressionFlag::ZstdDict => "Zstd dictionary",
        CompressionFlag::Lz4Hc => "LZ4 HC",
        CompressionFlag::ZstdOrLz4HcLevel { .. } => "Zstd or LZ4 HC",
        CompressionFlag::Bc7FieldsZstdLevel(_) => "BC7 field split + Zstd",
        CompressionFlag::Bc7FieldsLz4Hc => "BC7 field split + LZ4 HC",
        CompressionFlag::Auto => "auto",
        CompressionFlag::None => "raw",
    };
    let dimensions = if file.width > 0 && file.height > 0 {
        format!(", {}x{}", file.width, file.height)
    } else {
        String::new()
    };
    format!(
        "compressing {compression} file {}/{} ({}{dimensions})",
        file.index + 1,
        file.total,
        format_bytes(file.raw_size),
    )
}

fn format_bytes(bytes: usize) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

    if bytes as f64 >= GIB {
        format!("{:.1} GiB", bytes as f64 / GIB)
    } else if bytes as f64 >= MIB {
        format!("{:.1} MiB", bytes as f64 / MIB)
    } else if bytes as f64 >= KIB {
        format!("{:.1} KiB", bytes as f64 / KIB)
    } else {
        format!("{bytes} B")
    }
}

pub fn atlas_payload_progress_message(
    subject: &str,
    use_bc7: bool,
    compression: CompressionFlag,
    bc7_rdo_lambda: f32,
) -> String {
    if use_bc7 {
        if bc7_rdo_lambda > 0.0 && bc7_rdo_lambda.is_finite() {
            format!("BC7-compressing {subject}; RDO pass follows")
        } else {
            format!("BC7-compressing {subject}")
        }
    } else {
        match compression {
            CompressionFlag::None => format!("registering uncompressed {subject}"),
            CompressionFlag::ZstdNoDict
            | CompressionFlag::ZstdNoDictLevel(_)
            | CompressionFlag::ZstdStripsLevel { .. }
            | CompressionFlag::ZstdStripsWhenWorthLevel { .. }
            | CompressionFlag::ZstdDict
            | CompressionFlag::Lz4Hc
            | CompressionFlag::ZstdOrLz4HcLevel { .. }
            | CompressionFlag::Bc7FieldsZstdLevel(_)
            | CompressionFlag::Bc7FieldsLz4Hc
            | CompressionFlag::Auto => format!("registering {subject} for package compression"),
        }
    }
}

pub fn atlas_payload_finish_message(
    subject: &str,
    use_bc7: bool,
    compression: CompressionFlag,
    bc7_rdo_lambda: f32,
) -> String {
    if use_bc7 {
        if bc7_rdo_lambda > 0.0 && bc7_rdo_lambda.is_finite() {
            format!("{subject} BC7-compressed with RDO")
        } else {
            format!("{subject} BC7-compressed")
        }
    } else {
        match compression {
            CompressionFlag::None => format!("{subject} registered uncompressed"),
            CompressionFlag::ZstdNoDict
            | CompressionFlag::ZstdNoDictLevel(_)
            | CompressionFlag::ZstdStripsLevel { .. }
            | CompressionFlag::ZstdStripsWhenWorthLevel { .. }
            | CompressionFlag::ZstdDict
            | CompressionFlag::Lz4Hc
            | CompressionFlag::ZstdOrLz4HcLevel { .. }
            | CompressionFlag::Bc7FieldsZstdLevel(_)
            | CompressionFlag::Bc7FieldsLz4Hc
            | CompressionFlag::Auto => format!("{subject} registered for package compression"),
        }
    }
}

pub fn build_and_write_package(builder: UddpBuilder, out_file: &Path) -> eyre::Result<()> {
    build_and_write_package_with_progress(builder, out_file, |_| {})
}

/// Build the package and write it to `out_file`, one payload at a time.
pub fn build_and_write_package_with_progress<F>(
    builder: UddpBuilder,
    out_file: &Path,
    progress_callback: F,
) -> eyre::Result<()>
where
    F: FnMut(BuildProgress),
{
    let compression_summary = builder.compression_summary();
    write_package_with_progress(out_file, compression_summary, progress_callback, |progress| {
        builder.into_file_with_progress(out_file, progress)
    })
}

/// Build a package with a cancellation checkpoint before assembly opens the destination.
pub fn build_and_write_package_with_control<F>(
    builder: UddpBuilder,
    out_file: &Path,
    progress_callback: F,
    is_cancelled: &(dyn Fn() -> bool + Sync),
) -> eyre::Result<()>
where
    F: FnMut(BuildProgress),
{
    let compression_summary = builder.compression_summary();
    write_package_with_progress(out_file, compression_summary, progress_callback, |progress| {
        builder.into_file_with_control(out_file, progress, is_cancelled)
    })
}

/// Write a package whose payloads were compressed and spilled to disk as they were added.
pub fn finish_streaming_package_with_progress<F>(
    builder: UddpStreamingBuilder,
    progress_callback: F,
) -> eyre::Result<()>
where
    F: FnMut(BuildProgress),
{
    let out_file = builder.output_path().to_path_buf();
    let compression_summary = builder.compression_summary();
    write_package_with_progress(&out_file, compression_summary, progress_callback, |progress| {
        builder.finish_with_progress(progress)
    })
}

/// Publish a streamed package if the job has not been cancelled before assembly.
pub fn finish_streaming_package_with_control<F>(
    builder: UddpStreamingBuilder,
    progress_callback: F,
    is_cancelled: &(dyn Fn() -> bool + Sync),
) -> eyre::Result<()>
where
    F: FnMut(BuildProgress),
{
    let out_file = builder.output_path().to_path_buf();
    let compression_summary = builder.compression_summary();
    write_package_with_progress(&out_file, compression_summary, progress_callback, |progress| {
        builder.finish_with_control(progress, is_cancelled)
    })
}

fn write_package_with_progress<F, W>(
    out_file: &Path,
    compression_summary: CompressionSummary,
    progress_callback: F,
    write: W,
) -> eyre::Result<()>
where
    F: FnMut(BuildProgress),
    W: FnOnce(&mut dyn FnMut(BuildProgress)) -> Result<(), BuildError>,
{
    let bar = ProgressBar::new(1);
    bar.set_style(build_style());
    let mut progress_callback = BuildProgressReporter::new(progress_callback);

    let mut active_phase = None;
    let mut active_phase_started = Instant::now();
    let mut dictionary_time = Duration::ZERO;
    let mut compression_time = Duration::ZERO;
    let mut assembly_time = Duration::ZERO;
    write(&mut |progress: BuildProgress| {
        progress_callback.report(progress);
        let total = progress.total.max(1) as u64;
        if active_phase != Some(progress.phase) || bar.length() != Some(total) {
            if let Some(phase) = active_phase {
                let elapsed = active_phase_started.elapsed();
                match phase {
                    BuildProgressPhase::TrainingDictionaries => dictionary_time += elapsed,
                    BuildProgressPhase::CompressingFiles => compression_time += elapsed,
                    BuildProgressPhase::Assembling => assembly_time += elapsed,
                }
            }
            active_phase = Some(progress.phase);
            active_phase_started = Instant::now();
            match progress.phase {
                BuildProgressPhase::TrainingDictionaries => {
                    bar.set_style(spinner_style());
                    bar.enable_steady_tick(Duration::from_millis(100));
                    bar.set_length(1);
                    bar.set_position(0);
                }
                BuildProgressPhase::CompressingFiles | BuildProgressPhase::Assembling => {
                    bar.disable_steady_tick();
                    bar.set_style(build_style());
                    bar.set_length(total);
                    bar.set_position(0);
                }
            }
        }
        if progress.phase == BuildProgressPhase::CompressingFiles
            && progress.active_file.is_some()
        {
            bar.enable_steady_tick(Duration::from_millis(100));
        } else if progress.phase != BuildProgressPhase::TrainingDictionaries {
            bar.disable_steady_tick();
        }
        let message = progress
            .active_file
            .map(active_file_message)
            .unwrap_or_else(|| phase_message(progress.phase, compression_summary));
        bar.set_message(message);

        match progress.phase {
            BuildProgressPhase::TrainingDictionaries => {
                if progress.completed >= progress.total {
                    bar.set_position(1);
                }
            }
            BuildProgressPhase::CompressingFiles | BuildProgressPhase::Assembling => {
                bar.set_position(progress.completed.min(progress.total) as u64);
            }
        }
    })
    .map_err(|error| match error {
        BuildError::Cancelled => eyre::Report::new(ConversionCancelled),
        error => eyre::Report::new(error),
    })
    .wrap_err_with(|| format!("save {}", out_file.display()))?;
    if let Some(phase) = active_phase {
        let elapsed = active_phase_started.elapsed();
        match phase {
            BuildProgressPhase::TrainingDictionaries => dictionary_time += elapsed,
            BuildProgressPhase::CompressingFiles => compression_time += elapsed,
            BuildProgressPhase::Assembling => assembly_time += elapsed,
        }
    }

    bar.finish_with_message(format!("saved {}", out_file.display()));
    log::debug!(target: crate::VERBOSE_PACKAGING_TARGET,
        "UDDP package timing for {}: dictionaries {:.3}s, compression {:.3}s, assembly and write {:.3}s",
        out_file.display(),
        dictionary_time.as_secs_f64(),
        compression_time.as_secs_f64(),
        assembly_time.as_secs_f64()
    );

    Ok(())
}
