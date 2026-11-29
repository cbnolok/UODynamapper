//! Private entry points for the release launchers. Each runs once in its launcher process.
//!
//! The shipped glibc, macOS, and Windows targets make the original process
//! arguments available to `std::env::args_os` from this library.

use std::ffi::c_int;
use uot_tool_launcher::runtime::run_tool;

#[unsafe(no_mangle)]
pub extern "C" fn uot_cli_run_udd_v1() -> c_int {
    run_tool(|| udd_conv_cli::run_with_effects_packer(udd_conv_cli::effects_job::pack_effects_in_runtime))
}

#[unsafe(no_mangle)]
pub extern "C" fn uot_cli_run_uocf_v1() -> c_int {
    run_tool(uocf_cli::run)
}

#[unsafe(no_mangle)]
pub extern "C" fn uot_cli_run_uoppackage_v1() -> c_int {
    run_tool(uoppackage_cli::run)
}

#[unsafe(no_mangle)]
pub extern "C" fn uot_cli_run_webmap_export_v1() -> c_int {
    run_tool(webmap_export_cli::run)
}
