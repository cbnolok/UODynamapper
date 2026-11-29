//! Headless conversion jobs used by the packaged CLI and GUI.

use std::ffi::{c_int, c_void};
use std::path::PathBuf;
use std::sync::OnceLock;

use udd_conv::CompressionFlag;
use udd_conv::effects_ec::{EffectsEcPackOptions, pack_effects_ec};
use uot_tool_launcher::common::{Bytes, JOB_FAILED, JOB_OK, JobMessage, LogMessage, PackEffectsV1};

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
