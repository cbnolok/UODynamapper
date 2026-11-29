use std::ffi::OsString;
use crate::effects_job::{EffectsPacker, pack_effects_locally};

/// Runs the CLI using the current process arguments.
pub fn run() -> color_eyre::eyre::Result<()> {
    run_with_effects_packer(pack_effects_locally)
}

pub fn run_with_effects_packer(pack_effects: EffectsPacker) -> color_eyre::eyre::Result<()> {
    let args: Vec<OsString> = std::env::args_os().collect();
    let _ = uot_logging::install_paris_logger();
    match args.get(1).and_then(|s| s.to_str()) {
        Some("tool") => {
            let forwarded: Vec<OsString> = std::iter::once(args[0].clone())
                .chain(args[2..].iter().cloned())
                .collect();
            crate::tool_cli::run_with_args(forwarded)
        }
        Some("pack") => {
            let forwarded: Vec<OsString> = std::iter::once(args[0].clone())
                .chain(args[2..].iter().cloned())
                .collect();
            crate::pack_cli::run_with_args_and_effects_packer(forwarded, pack_effects)
        }
        _ => {
            log::warn!("Usage: udd-cli <tool|pack> [args...]");
            log::warn!("  tool  UDD package inspection and editing");
            log::warn!("  pack  UDD asset packing");
            std::process::exit(2);
        }
    }
}
