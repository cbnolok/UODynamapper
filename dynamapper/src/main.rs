use std::process::ExitCode;

pub mod settings;
pub mod console_logger;
pub mod content;
pub mod app;
pub mod diagnostics;
pub mod export;
pub mod input;
pub mod render;
pub mod ui;
pub mod world;
pub mod ingame_sysmessage_logger;
mod prelude;

#[macro_use]
pub mod util_lib;

// mimalloc in every build (`app::allocator` gives its free pages back). With Bevy linked as a shared library (the
// `dynamic_linking` feature) the code in libstd and libbevy_dylib doesn't allocate through this: the loader binds their
// `__rust_alloc` to libstd's own, which calls malloc, and memory crosses between them and the binary. So that feature
// turns on mimalloc's `override`, which serves malloc from the binary too (`app::allocator`'s test checks it; without
// the override the test binary crashes at once).
#[global_allocator]
static GLOBAL_ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;
//static GLOBAL_ALLOCATOR: jemallocator::Jemalloc = jemallocator::Jemalloc;

fn main() -> ExitCode {
    color_eyre::install() // colored panic and backtrace
        .expect("Can't install color_eyre?");

    // Before any package decodes: udd's parallel decodes share the background pool's threads.
    app::background::install_udd_executor();
    console_logger::system("Starting Bevy app.");
    app::run_bevy_app()
}
