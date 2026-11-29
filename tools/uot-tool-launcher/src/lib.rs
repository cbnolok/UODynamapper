//! Loads the private runtime library beside each installed tool.

pub mod common;
pub mod runtime;

use std::env;
use std::ffi::{CStr, c_int};
use std::path::{Path, PathBuf};
use std::process;

use libloading::Library;

const CLI_RUNTIME: &str = "uocf_rt_cli";
const GUI_RUNTIME: &str = "uocf_rt_gui";
const STARTUP_FAILURE: c_int = 1;

pub enum Tool {
    Udd,
    Uocf,
    UopPackage,
    WebmapExport,
    UddConvGui,
    UddpInspectorGui,
    UocfEditorGui,
    UoClientPatcherGui,
    UopDictPopulatorGui,
}

pub fn launch(tool: Tool) -> ! {
    let (tool, runtime, symbol) = match tool {
        Tool::Udd => ("udd-cli", CLI_RUNTIME, c"uot_cli_run_udd_v1"),
        Tool::Uocf => ("uocf-cli", CLI_RUNTIME, c"uot_cli_run_uocf_v1"),
        Tool::UopPackage => ("uoppackage-cli", CLI_RUNTIME, c"uot_cli_run_uoppackage_v1"),
        Tool::WebmapExport => ("webmap-export-cli", CLI_RUNTIME, c"uot_cli_run_webmap_export_v1"),
        Tool::UddConvGui => ("udd-conv-gui", GUI_RUNTIME, c"uot_gui_run_udd_conv_v1"),
        Tool::UddpInspectorGui => ("uddp-inspector-gui", GUI_RUNTIME, c"uot_gui_run_uddp_inspector_v1"),
        Tool::UocfEditorGui => ("uocf-editor-gui", GUI_RUNTIME, c"uot_gui_run_uocf_editor_v1"),
        Tool::UoClientPatcherGui => ("uo-client-patcher-gui", GUI_RUNTIME, c"uot_gui_run_uo_client_patcher_v1"),
        Tool::UopDictPopulatorGui => ("uop-dict-populator-gui", GUI_RUNTIME, c"uot_gui_run_uop_dict_populator_v1"),
    };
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
