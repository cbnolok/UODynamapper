//! Supplies the Enhanced effects packer to the standalone and packaged frontends.

use std::path::{Path, PathBuf};

use color_eyre::eyre;
use udd_conv::CompressionFlag;
use udd_conv::effects_ec::{EffectsEcPackOptions, pack_effects_ec};

pub type EffectsPacker = fn(&[PathBuf], &Path, &EffectsEcPackOptions) -> eyre::Result<String>;

pub fn pack_effects_locally(
    sources: &[PathBuf], output: &Path, options: &EffectsEcPackOptions,
) -> eyre::Result<String> {
    pack_effects_ec(sources, output, options).map(|summary| summary.to_string())
}

pub fn pack_effects_in_runtime(
    sources: &[PathBuf], output: &Path, options: &EffectsEcPackOptions,
) -> eyre::Result<String> {
    let zstd_level = match options.compression {
        CompressionFlag::ZstdNoDict => None,
        CompressionFlag::ZstdNoDictLevel(level) => Some(level),
        _ => eyre::bail!("the Enhanced effects runtime requires plain Zstd compression"),
    };
    uot_tool_launcher::common::pack_ec_effects(
        sources, output, options.report.as_deref(), options.bc7, options.strict, zstd_level,
    ).map_err(|error| eyre::eyre!(error))
}
