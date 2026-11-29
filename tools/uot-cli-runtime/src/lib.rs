//! Private entry points for the release launchers. Each runs once in its launcher process.
//!
//! The shipped glibc, macOS, and Windows targets make the original process
//! arguments available to `std::env::args_os` from this library.

use std::ffi::c_int;
use std::io::{self, Write};
use std::panic;

use color_eyre::eyre;

const SUCCESS: c_int = 0;
const FAILURE: c_int = 1;
const PANIC: c_int = 101;

fn run_command(run: fn() -> eyre::Result<()>) -> c_int {
    let status = panic::catch_unwind(|| match run() {
        Ok(()) => SUCCESS,
        Err(error) => {
            // Match Rust's `Termination` implementation for `Result`.
            eprintln!("Error: {error:?}");
            FAILURE
        }
    })
    .unwrap_or(PANIC);

    // The launcher exits through its own copy of std, so flush this library's
    // buffered output before returning.
    let _ = io::stdout().flush();
    let _ = io::stderr().flush();
    status
}

#[unsafe(no_mangle)]
pub extern "C" fn uot_cli_run_udd_v1() -> c_int {
    run_command(udd_conv_cli::run)
}

#[unsafe(no_mangle)]
pub extern "C" fn uot_cli_run_uocf_v1() -> c_int {
    run_command(uocf_cli::run)
}

#[unsafe(no_mangle)]
pub extern "C" fn uot_cli_run_uoppackage_v1() -> c_int {
    run_command(uoppackage_cli::run)
}

#[unsafe(no_mangle)]
pub extern "C" fn uot_cli_run_webmap_export_v1() -> c_int {
    run_command(webmap_export_cli::run)
}
