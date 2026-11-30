//! Headless conversion jobs used by the packaged CLI and GUI.

use std::ffi::{c_int, c_void};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use udd_conv::CompressionFlag;
use udd_conv::{cc_gumps::CcGumpsOptions, classic_patches::ClassicPatchOptions, ec_gumps::EcGumpsOptions};
use udd_conv::effects_ec::{EffectsEcPackOptions, pack_effects_ec};
use udd_conv::{mobile_anim_cc::MobileAnimCcAtlasOptions, mobile_anim_ec::MobileAnimEcAtlasOptions};
use udd_conv::runtime_jobs::{self, Progress, ProgressEvent, Request};
use uot_tool_launcher::common::{
    Bytes, CLASSIC_GUMPS, CLASSIC_MOBILES, ENHANCED_GUMPS, ENHANCED_MOBILES, JOB_CANCELLED, JOB_FAILED, JOB_OK,
    JobMessage, LogMessage, PackEffectsV1, PackJobV1,
};

/// Runs a shared packing job. Returns `JOB_CANCELLED` on cooperative cancellation before package assembly.
///
/// # Safety
/// All request views must remain valid through the synchronous call. The progress and cancellation callbacks
/// must be safe to invoke concurrently. The logging callback must remain callable for the process lifetime.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn uocf_rt_pack_job_v1(request: *const PackJobV1) -> c_int {
    let request = unsafe { &*request };
    install_forwarding_logger(request.log_message, request.log_level);
    let callbacks = PackCallbacks(request);
    let report = |event| callbacks.report(event);
    let cancelled = || callbacks.cancelled();
    let progress = Progress { report: request.progress.is_some().then_some(&report), cancelled: &cancelled };
    let data = unsafe { request.data.read() };
    let result = match request.kind {
        CLASSIC_GUMPS => run_job(data, |job: Request<(ClassicPatchOptions, CcGumpsOptions)>| {
            udd_conv::cc_gumps::convert_gumps_to_uddp_from_sources_with_control(
                &job.sources, &job.output, &job.options.0, &job.options.1,
                |event| progress.payload(event), |event| progress.package(event), progress.cancelled,
            )
        }),
        ENHANCED_GUMPS => run_job(data, |job: Request<EcGumpsOptions>| {
            udd_conv::ec_gumps::convert_ec_gumps_to_uddp_from_sources_with_control(
                &job.sources, &job.output, &job.options,
                |event| progress.payload(event), |event| progress.package(event), progress.cancelled,
            )
        }),
        CLASSIC_MOBILES => run_job(data, |job: Request<MobileAnimCcAtlasOptions>| {
            udd_conv::mobile_anim_cc::convert_anim_mul_to_mobile_anim_cc_uddp_from_sources_with_control(
                &job.sources, &job.output, &job.options,
                |event| progress.payload(event), |event| progress.package(event), progress.cancelled,
            )
        }),
        ENHANCED_MOBILES => run_job(data, |job: Request<MobileAnimEcAtlasOptions>| {
            udd_conv::mobile_anim_ec::convert_animationframe_uop_to_mobile_anim_ec_uddp_from_sources_with_control(
                &job.sources, &job.output, &job.options,
                |event| progress.payload(event), |event| progress.package(event), progress.cancelled,
            )
        }),
        _ => Err(color_eyre::eyre::eyre!("unknown pack job {}", request.kind)),
    };
    let (status, message) = match result {
        Ok(bytes) => (JOB_OK, bytes),
        Err(error) if error.is::<udd_conv::package_progress::ConversionCancelled>() => return JOB_CANCELLED,
        Err(error) => (JOB_FAILED, format!("{error:#}").into_bytes()),
    };
    unsafe { (request.result)(request.context, Bytes::from_slice(&message)) };
    status
}

fn run_job<T: serde::de::DeserializeOwned, S: serde::Serialize>(
    data: &[u8], run: impl FnOnce(Request<T>) -> color_eyre::eyre::Result<S>,
) -> color_eyre::eyre::Result<Vec<u8>> {
    use udd_conv::atlas::{bc7_rdo_device::set_bc7_rdo_device, bc_encode_device::set_bc_encode_device};

    // Device selection is process-wide in the packers and stays fixed across each job's workers.
    static PACK_JOB: Mutex<()> = Mutex::new(());
    let job: Request<T> = runtime_jobs::decode(data)?;
    let _guard = PACK_JOB.lock().map_err(|_| color_eyre::eyre::eyre!("shared pack job lock poisoned"))?;
    set_bc_encode_device(job.encode_device);
    set_bc7_rdo_device(job.rdo_device);
    runtime_jobs::encode(&run(job)?)
}

struct PackCallbacks<'a>(&'a PackJobV1);

// The caller guarantees that the borrowed context stays valid and the worker callbacks are thread-safe.
unsafe impl Sync for PackCallbacks<'_> {}

impl PackCallbacks<'_> {
    fn report(&self, event: ProgressEvent) {
        if let Some(send) = self.0.progress {
            if let Ok(bytes) = runtime_jobs::encode(&event) {
                unsafe { send(self.0.context, Bytes::from_slice(&bytes)) };
            }
        }
    }

    fn cancelled(&self) -> bool {
        unsafe { (self.0.cancelled)(self.0.context) != 0 }
    }
}

/// Runs a complete Enhanced effects pack and returns a borrowed summary or error through `message` before returning.
///
/// # Safety
/// `request` and all its views must remain valid for this synchronous call, and the log callback must remain callable
/// for the process lifetime. `message` must accept `context` and copy any text it retains.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn uocf_rt_pack_ec_effects_v1(
    request: *const PackEffectsV1,
    context: *mut c_void,
    message: JobMessage,
) -> c_int {
    let request = unsafe { &*request };
    install_forwarding_logger(request.log_message, request.log_level);
    let source_paths: Vec<PathBuf> = unsafe { std::slice::from_raw_parts(request.sources, request.source_count) }
        .iter().map(|path| unsafe { path.read_path().to_path_buf() }).collect();
    let output = unsafe { request.output.read_path() };
    let options = EffectsEcPackOptions {
        bc7: request.bc7 != 0,
        compression: if request.has_zstd_level != 0 {
            CompressionFlag::ZstdNoDictLevel(request.zstd_level)
        } else {
            CompressionFlag::ZstdNoDict
        },
        strict: request.strict != 0,
        report: (!request.report.is_absent()).then(|| unsafe { request.report.read_path().to_path_buf() }),
    };
    let (status, text) = match pack_effects_ec(&source_paths, output, &options) {
        Ok(summary) => (JOB_OK, summary.to_string()),
        Err(error) => (JOB_FAILED, format!("{error:#}")),
    };
    unsafe { message(context, Bytes::from_slice(text.as_bytes())) };
    status
}

struct ForwardingLogger(LogMessage);

impl log::Log for ForwardingLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= log::max_level()
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            let message = record.args().to_string();
            unsafe {
                (self.0)(record.level() as u8, Bytes::from_slice(record.target().as_bytes()), Bytes::from_slice(message.as_bytes()));
            }
        }
    }

    fn flush(&self) {}
}

fn install_forwarding_logger(callback: LogMessage, level: u8) {
    static LOGGER: OnceLock<ForwardingLogger> = OnceLock::new();
    let logger = LOGGER.get_or_init(|| ForwardingLogger(callback));
    let _ = log::set_logger(logger);
    log::set_max_level(match level {
        1 => log::LevelFilter::Error,
        2 => log::LevelFilter::Warn,
        3 => log::LevelFilter::Info,
        4 => log::LevelFilter::Debug,
        5 => log::LevelFilter::Trace,
        _ => log::LevelFilter::Off,
    });
}
