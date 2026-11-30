//! Private, versioned ABI for jobs shared by the desktop runtimes.

use std::ffi::{OsStr, c_int, c_void};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const COMMON_RUNTIME: &str = "uocf_rt_common";
pub const PACK_EFFECTS_SYMBOL: &std::ffi::CStr = c"uocf_rt_pack_ec_effects_v1";
pub const JOB_OK: c_int = 0;
pub const JOB_FAILED: c_int = 1;
pub const JOB_CANCELLED: c_int = 2;
pub const CLASSIC_GUMPS: u8 = 1;
pub const ENHANCED_GUMPS: u8 = 2;
pub const CLASSIC_MOBILES: u8 = 3;
pub const ENHANCED_MOBILES: u8 = 4;
const PACK_JOB_SYMBOL: &std::ffi::CStr = c"uocf_rt_pack_job_v1";

/// Borrowed until the enclosing call returns. Native paths use `OsStr`'s same-target, same-toolchain encoding.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Bytes {
    data: *const u8,
    len: usize,
}

impl Bytes {
    pub fn from_slice(bytes: &[u8]) -> Self {
        Self { data: bytes.as_ptr(), len: bytes.len() }
    }

    fn from_path(path: &Path) -> Self {
        Self::from_slice(path.as_os_str().as_encoded_bytes())
    }

    fn absent() -> Self {
        Self { data: std::ptr::null(), len: 0 }
    }

    pub fn is_absent(self) -> bool {
        self.data.is_null()
    }

    /// # Safety
    /// The bytes must remain readable and unchanged for the duration of the returned borrow.
    pub unsafe fn read(&self) -> &[u8] {
        if self.len == 0 {
            return &[];
        }
        unsafe { std::slice::from_raw_parts(self.data, self.len) }
    }

    /// # Safety
    /// The view must satisfy `read` and come from `OsStr::as_encoded_bytes` on this target and toolchain.
    pub unsafe fn read_path(&self) -> &Path {
        Path::new(unsafe { OsStr::from_encoded_bytes_unchecked(self.read()) })
    }
}

pub type LogMessage = unsafe extern "C" fn(level: u8, target: Bytes, message: Bytes);
pub type JobMessage = unsafe extern "C" fn(context: *mut c_void, message: Bytes);
pub type JobCancel = unsafe extern "C" fn(context: *mut c_void) -> u8;

#[repr(C)]
pub struct PackJobV1 {
    pub kind: u8,
    pub log_level: u8,
    pub data: Bytes,
    pub context: *mut c_void,
    pub log_message: LogMessage,
    pub result: JobMessage,
    pub progress: Option<JobMessage>,
    pub cancelled: JobCancel,
}

type PackJobEntry = unsafe extern "C" fn(*const PackJobV1) -> c_int;

pub enum JobError {
    Cancelled,
    Failed(String),
}

type ProgressHandler<'a> = &'a (dyn Fn(&[u8]) + Sync);

struct PackJobContext<'a> {
    result: Mutex<Option<Vec<u8>>>,
    progress: Option<ProgressHandler<'a>>,
    cancelled: &'a (dyn Fn() -> bool + Sync),
}

pub fn pack_job(
    kind: u8, data: &[u8], progress: Option<ProgressHandler<'_>>, cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<Vec<u8>, JobError> {
    static ENTRY: OnceLock<Result<PackJobEntry, String>> = OnceLock::new();
    let entry = ENTRY.get_or_init(|| load_entry(PACK_JOB_SYMBOL)).as_ref()
        .map_err(|error| JobError::Failed(error.clone()))?;
    let mut context = PackJobContext { result: Mutex::new(None), progress, cancelled };
    let request = PackJobV1 {
        kind,
        log_level: log::max_level() as u8,
        data: Bytes::from_slice(data),
        context: (&raw mut context).cast(),
        log_message: forward_log,
        result: receive_job_result,
        progress: progress.map(|_| receive_progress as JobMessage),
        cancelled: receive_cancel,
    };
    // The common library may call progress/cancel on workers and joins them before returning.
    let status = unsafe { entry(&request) };
    if status == JOB_CANCELLED {
        return Err(JobError::Cancelled);
    }
    let result = context.result.into_inner().ok().flatten().ok_or_else(|| {
        JobError::Failed(format!("{COMMON_RUNTIME} returned no job result (status {status})"))
    })?;
    if status == JOB_OK { Ok(result) } else { Err(JobError::Failed(String::from_utf8_lossy(&result).into_owned())) }
}

unsafe extern "C" fn receive_job_result(context: *mut c_void, message: Bytes) {
    let context = unsafe { &*context.cast::<PackJobContext<'_>>() };
    if let Ok(mut result) = context.result.lock() {
        *result = Some(unsafe { message.read() }.to_vec());
    }
}

unsafe extern "C" fn receive_progress(context: *mut c_void, message: Bytes) {
    let context = unsafe { &*context.cast::<PackJobContext<'_>>() };
    if let Some(progress) = context.progress {
        progress(unsafe { message.read() });
    }
}

unsafe extern "C" fn receive_cancel(context: *mut c_void) -> u8 {
    let context = unsafe { &*context.cast::<PackJobContext<'_>>() };
    u8::from((context.cancelled)())
}

#[repr(C)]
pub struct PackEffectsV1 {
    pub sources: *const Bytes,
    pub source_count: usize,
    pub output: Bytes,
    pub report: Bytes,
    pub bc7: u8,
    pub strict: u8,
    pub has_zstd_level: u8,
    pub log_level: u8,
    pub zstd_level: i32,
    pub log_message: LogMessage,
}

type PackEffectsEntry = unsafe extern "C" fn(*const PackEffectsV1, *mut c_void, JobMessage) -> c_int;

pub fn pack_ec_effects(
    sources: &[PathBuf],
    output: &Path,
    report: Option<&Path>,
    bc7: bool,
    strict: bool,
    zstd_level: Option<i32>,
) -> Result<String, String> {
    static ENTRY: OnceLock<Result<PackEffectsEntry, String>> = OnceLock::new();
    let entry = ENTRY.get_or_init(|| load_entry(PACK_EFFECTS_SYMBOL)).as_ref().map_err(String::clone)?;
    let source_paths: Vec<_> = sources.iter().map(|path| Bytes::from_path(path)).collect();
    let request = PackEffectsV1 {
        sources: source_paths.as_ptr(),
        source_count: source_paths.len(),
        output: Bytes::from_path(output),
        report: report.map_or_else(Bytes::absent, Bytes::from_path),
        bc7: u8::from(bc7),
        strict: u8::from(strict),
        has_zstd_level: u8::from(zstd_level.is_some()),
        log_level: log::max_level() as u8,
        zstd_level: zstd_level.unwrap_or_default(),
        log_message: forward_log,
    };
    let mut message: Option<String> = None;
    // The common library uses the paths and copies its result through `receive_message` synchronously.
    let status = unsafe { entry(&request, (&raw mut message).cast(), receive_message) };
    let message = message.ok_or_else(|| format!("{COMMON_RUNTIME} returned no job message (status {status})"))?;
    if status == JOB_OK { Ok(message) } else { Err(message) }
}

fn load_entry<F: Copy>(symbol: &std::ffi::CStr) -> Result<F, String> {
    let (path, library) = super::load_bundled_runtime(COMMON_RUNTIME)?;
    let entry = unsafe { library.get::<F>(symbol.to_bytes_with_nul()) }
        .map_err(|err| format!("could not find {symbol:?} in '{}' ({err})", path.display()))?;
    let entry = *entry;
    // Worker threads and wgpu may retain thread-local data from this library.
    std::mem::forget(library);
    Ok(entry)
}

unsafe extern "C" fn receive_message(context: *mut c_void, message: Bytes) {
    let output = unsafe { &mut *context.cast::<Option<String>>() };
    *output = Some(String::from_utf8_lossy(unsafe { message.read() }).into_owned());
}

unsafe extern "C" fn forward_log(level: u8, target: Bytes, message: Bytes) {
    let level = match level {
        1 => log::Level::Error,
        2 => log::Level::Warn,
        3 => log::Level::Info,
        4 => log::Level::Debug,
        5 => log::Level::Trace,
        _ => return,
    };
    let target = String::from_utf8_lossy(unsafe { target.read() });
    let message = String::from_utf8_lossy(unsafe { message.read() });
    log::log!(target: &target, level, "{message}");
}
