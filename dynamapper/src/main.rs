// No console window on Windows: what the app prints shows in the terminal that started it, and an error that stops it
// in a box when nothing else would show it (`uot_error_box`).
#![windows_subsystem = "windows"]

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

// mimalloc in every build (`app::allocator` gives its free pages back). It serves libstd's allocations too because
// Bevy and libstd are linked statically (`app::allocator`'s test checks it); dynamapper/Cargo.toml says why Bevy isn't
// linked as a shared library.
#[global_allocator]
static GLOBAL_ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;
//static GLOBAL_ALLOCATOR: jemallocator::Jemalloc = jemallocator::Jemalloc;

fn main() -> ExitCode {
    uot_error_box::attach_parent_console();
    color_eyre::install() // colored panic and backtrace
        .expect("Can't install color_eyre?");
    uot_error_box::install_panic_hook(app::APP_TITLE);
    let options = match app::start_options::parse_start_options(std::env::args_os().skip(1)) {
        Ok(options) => options,
        Err(error) => {
            let usage = app::start_options::START_USAGE;
            settings::report_startup_config_error(&color_eyre::eyre::eyre!("{error}\n{usage}"));
            return ExitCode::from(settings::STARTUP_CONFIG_ERROR_EXIT_CODE);
        }
    };
    if options.help {
        println!("{}", app::start_options::START_USAGE);
        return ExitCode::SUCCESS;
    }

    // Before any package decodes: udd's parallel decodes share the background pool's threads.
    app::background::install_udd_executor();
    console_logger::system("Starting Bevy app.");
    app::run_bevy_app(options)
}
