//! Loads the private runtime library beside each installed tool.

pub mod common;
pub mod runtime;

use std::env;
use std::ffi::{CStr, c_int};
use std::path::{Path, PathBuf};
use std::process;

use libloading::Library;

const STARTUP_FAILURE: c_int = 1;

pub fn launch(tool: &str, runtime: &str, symbol: &CStr) -> ! {
    let status = match run(runtime, symbol) {
        Ok(status) => status,
        Err(error) => {
            eprintln!("{tool}: {error}");
            STARTUP_FAILURE
        }
    };
    process::exit(status);
}

/// Loads a runtime by file stem from the executable's directory.
pub fn load_bundled_runtime(runtime: &str) -> Result<(PathBuf, Library), String> {
    let executable = env::current_exe().map_err(|err| format!("could not locate the executable ({err})"))?;
    let runtime_name = format!("{}{runtime}{}", env::consts::DLL_PREFIX, env::consts::DLL_SUFFIX);
    let path = executable.with_file_name(runtime_name);
    let library = load_runtime(&path).map_err(|err| format!("could not load '{}' ({err})", path.display()))?;
    Ok((path, library))
}

fn run(runtime: &str, symbol: &CStr) -> Result<c_int, String> {
    let (path, library) = load_bundled_runtime(runtime)?;

    // The release stages the launchers and library together. The versioned symbol
    // identifies the matching no-argument C ABI entry point.
    let entry = unsafe { library.get::<unsafe extern "C" fn() -> c_int>(symbol.to_bytes_with_nul()) }
        .map_err(|err| format!("could not find {symbol:?} in '{}' ({err})", path.display()))?;
    // The call stays on the launcher thread, which owns the native GUI event loop.
    let status = unsafe { entry() };

    // Rust thread locals and workers may still refer to the library at process exit.
    std::mem::forget(library);
    Ok(status)
}

#[cfg(unix)]
fn load_runtime(path: &Path) -> Result<Library, libloading::Error> {
    // The absolute path refers to the runtime bundled next to the executable.
    unsafe { Library::new(path) }
}

#[cfg(windows)]
fn load_runtime(path: &Path) -> Result<Library, libloading::Error> {
    use libloading::os::windows::{LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32};

    // Load our bundled runtime by absolute path and resolve its dependencies
    // in the bundle directory and System32.
    unsafe {
        libloading::os::windows::Library::load_with_flags(
            path,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
        .map(Library::from)
    }
}
