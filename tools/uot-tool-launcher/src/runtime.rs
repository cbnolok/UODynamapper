//! Exit handling for tools that run inside a shared library.

use std::ffi::c_int;
use std::fmt::Debug;
use std::io::{self, Write};
use std::panic;

const SUCCESS: c_int = 0;
const FAILURE: c_int = 1;
const PANIC: c_int = 101;

/// Runs the tool and converts its result to the standalone program's exit status.
pub fn run_tool<E: Debug>(run: fn() -> Result<(), E>) -> c_int {
    let status = panic::catch_unwind(|| match run() {
        Ok(()) => SUCCESS,
        Err(error) => {
            // Match Rust's `Termination` implementation for `Result`.
            let _ = writeln!(io::stderr(), "Error: {error:?}");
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
