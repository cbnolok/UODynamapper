//! Discovers the private CLI library in the installed tool directory.

use std::env;
use std::ffi::{CStr, c_int};
use std::path::Path;
use std::process;

use libloading::Library;

const RUNTIME_LIBRARY: &str = "uot_cli_runtime";
const STARTUP_FAILURE: c_int = 1;

pub enum Command {
    Udd,
    Uocf,
    UopPackage,
    WebmapExport,
}

pub fn launch(command: Command) -> ! {
    let (tool, symbol) = match command {
        Command::Udd => ("udd-cli", c"uot_cli_run_udd_v1"),
        Command::Uocf => ("uocf-cli", c"uot_cli_run_uocf_v1"),
        Command::UopPackage => ("uoppackage-cli", c"uot_cli_run_uoppackage_v1"),
        Command::WebmapExport => ("webmap-export-cli", c"uot_cli_run_webmap_export_v1"),
    };
    let status = match run(symbol) {
        Ok(status) => status,
        Err(error) => {
            eprintln!("{tool}: {error}");
            STARTUP_FAILURE
        }
    };
    process::exit(status);
}

fn run(symbol: &CStr) -> Result<c_int, String> {
    let executable = env::current_exe().map_err(|err| format!("could not locate the executable ({err})"))?;
    let runtime_name = format!("{}{RUNTIME_LIBRARY}{}", env::consts::DLL_PREFIX, env::consts::DLL_SUFFIX);
    let path = executable.with_file_name(runtime_name);
    let library = load_runtime(&path).map_err(|err| format!("could not load '{}' ({err})", path.display()))?;

    // The release stages the launchers and library together. The versioned symbol
    // identifies the matching no-argument C ABI entry point.
    let entry = unsafe { library.get::<unsafe extern "C" fn() -> c_int>(symbol.to_bytes_with_nul()) }
        .map_err(|err| format!("could not find {symbol:?} in '{}' ({err})", path.display()))?;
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
