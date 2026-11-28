use std::ffi::OsStr;
use std::path::PathBuf;

use clap::Subcommand;
use color_eyre::eyre::{self, WrapErr};
use uocf::enhanced::housing::HousingPieces;
use uocf::enhanced::housing::classic_tables::{export_classic_tables, pack_classic_tables};
use uocf::uop_container::package::UopPackage;

#[derive(Subcommand, Debug)]
pub enum HousingCmd {
    /// Write the seven Classic .txt tables and a housing-extra.kdl companion.
    Export {
        /// Input MultiCollection.uop or loose housing.bin.
        input: PathBuf,
        /// Directory for the generated tables and companion.
        output_dir: PathBuf,
    },
    /// Rebuild housing.bin from Classic .txt tables and their housing-extra.kdl companion.
    Pack {
        /// Directory with the seven Classic tables and optional housing-extra.kdl.
        input_dir: PathBuf,
        /// Output loose housing.bin, or a MultiCollection.uop copy when --base is given.
        output: PathBuf,
        /// Replace housing.bin in a copy of this MultiCollection.uop. The base stays intact.
        #[arg(long)]
        base: Option<PathBuf>,
    },
}

pub fn run(cmd: HousingCmd) -> eyre::Result<()> {
    match cmd {
        HousingCmd::Export { input, output_dir } => {
            let housing = if input.extension().is_some_and(|extension| extension.eq_ignore_ascii_case(OsStr::new("uop"))) {
                let package = UopPackage::load(&input).wrap_err_with(|| format!("read {}", input.display()))?;
                HousingPieces::from_package(&package)?
                    .ok_or_else(|| eyre::eyre!("{} has no housing.bin", input.display()))?
            } else {
                HousingPieces::load_housing_bin(&input)?
            };
            export_classic_tables(&housing, &output_dir)?;
            log::info!("Wrote housing tables and housing-extra.kdl to {}", output_dir.display());
        }
        HousingCmd::Pack { input_dir, output, base } => {
            let count = pack_classic_tables(&input_dir, &output, base.as_deref())?;
            log::info!("Wrote {} with {count} housing pieces", output.display());
        }
    }
    Ok(())
}
