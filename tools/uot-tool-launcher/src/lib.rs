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
    process::exit(run_reporting(tool, runtime, symbol, false));
}

/// `launch` for a GUI tool, which on Windows has no console of its own: what it prints shows in the terminal that
/// started it, and a runtime that can't start in a box when nothing else would show it (`uot_error_box`).
pub fn launch_gui(tool: &str, runtime: &str, symbol: &CStr) -> ! {
    uot_error_box::attach_parent_console();
    process::exit(run_reporting(tool, runtime, symbol, true));
}

fn run_reporting(tool: &str, runtime: &str, symbol: &CStr, error_box: bool) -> c_int {
    match run(runtime, symbol) {
        Ok(status) => status,
        Err(error) => {
            eprintln!("{tool}: {error}");
            if error_box {
                uot_error_box::show_error(tool, &format!("{tool} cannot start: {error}"));
            }
            STARTUP_FAILURE
        }
    }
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
