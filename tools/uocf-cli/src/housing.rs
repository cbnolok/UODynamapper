use std::path::{Path, PathBuf};

use clap::Subcommand;
use color_eyre::eyre::{self, WrapErr};
use uocf::enhanced::housing::HousingPieces;
use uocf::enhanced::housing::classic_tables::{export_classic_tables, pack_classic_tables};
use uocf::uop_container::package::UopPackage;
use uocf::utils::output_file::{refuse_same_file, write_through_temp};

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
    /// Export the entire housing catalog to one lossless KDL file.
    ExportKdl {
        /// Input MultiCollection.uop or loose housing.bin.
        input: PathBuf,
        /// Output housing.kdl.
        output: PathBuf,
    },
    /// Rebuild housing.bin from a complete housing KDL file.
    PackKdl {
        /// Input housing.kdl.
        input: PathBuf,
        /// Output loose housing.bin, or a MultiCollection.uop copy when --base is given.
        output: PathBuf,
        /// Replace housing.bin in a copy of this MultiCollection.uop.
        #[arg(long)]
        base: Option<PathBuf>,
    },
}

pub fn run(cmd: HousingCmd) -> eyre::Result<()> {
    match cmd {
        HousingCmd::Export { input, output_dir } => {
            let housing = load_binary(&input)?;
            export_classic_tables(&housing, &output_dir)?;
            log::info!("Wrote housing tables and housing-extra.kdl to {}", output_dir.display());
        }
        HousingCmd::Pack { input_dir, output, base } => {
            let count = pack_classic_tables(&input_dir, &output, base.as_deref())?;
            log::info!("Wrote {} with {count} housing pieces", output.display());
        }
        HousingCmd::ExportKdl { input, output } => {
            refuse_same_file([input.as_path()], &output, "housing input")?;
            let housing = load_binary(&input)?;
            write_through_temp(&output, |temp| housing.write_kdl(temp))?;
            log::info!("Wrote {} with {} housing pieces", output.display(), housing.pieces().count());
        }
        HousingCmd::PackKdl { input, output, base } => {
            let base = base.as_deref();
            refuse_same_file([input.as_path()].into_iter().chain(base), &output, "housing input")?;
            let housing = HousingPieces::load_kdl(&input)?;
            write_through_temp(&output, |temp| match base {
                Some(base) => housing.write_multi_collection(base, temp),
                None => housing.write_housing_bin(temp),
            })?;
            log::info!("Wrote {} with {} housing pieces", output.display(), housing.pieces().count());
        }
    }
    Ok(())
}

fn load_binary(input: &Path) -> eyre::Result<HousingPieces> {
    if input.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("uop")) {
        let package = UopPackage::load(input).wrap_err_with(|| format!("read {}", input.display()))?;
        HousingPieces::from_package(&package)?
            .ok_or_else(|| eyre::eyre!("{} has no housing.bin", input.display()))
    } else {
        HousingPieces::load_housing_bin(input)
    }
}
