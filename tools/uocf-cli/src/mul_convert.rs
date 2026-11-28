use std::path::PathBuf;

use clap::{Subcommand, ValueEnum};
use color_eyre::eyre;
use log::{error, info};
use uocf::classic::mul_convert::{ConversionPlan, Direction, MultiLayout};

/// UO Legacy MUL/UOP Converter - convert between legacy .mul/.idx files and .uop packages.
#[derive(Subcommand, Debug)]
pub enum MulConvertCmd {
    /// Extracts known UOP files into MUL format. Maps (mapN[x]LegacyMUL.uop) become mapN[x].mul of the size the
    /// folder's client.exe size table gives (else the size the blocks hold), without the UOP's trailing block.
    Extract {
        #[arg(name = "path")]
        path: PathBuf,
        /// Folder the converted files are written to (default: the input folder).
        #[arg(long)]
        output_dir: Option<PathBuf>,
    },
    /// Packs known MUL files into UOP format. Maps (mapN[x].mul) become mapN[x]LegacyMUL.uop as the client ships
    /// them (4,096 blocks per entry and the trailing block); with --uop-template-dir, each map keeps the layout of
    /// the package of the same name there, so unchanged entries stay byte for byte.
    Pack {
        #[arg(name = "path")]
        path: PathBuf,
        /// Folder the converted files are written to (default: the input folder).
        #[arg(long)]
        output_dir: Option<PathBuf>,
        /// Original UOP folder to preserve map layouts, gump path aliases, and multi metadata.
        #[arg(long)]
        uop_template_dir: Option<PathBuf>,
        /// Override auto-detection when a multi.mul fits both part sizes.
        #[arg(long, value_enum)]
        multi_layout: Option<CliMultiLayout>,
    },
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum CliMultiLayout {
    /// The 12-byte MUL records used before High Seas.
    Legacy,
    /// The 16-byte MUL records with the additional High Seas field.
    HighSeas,
}

impl From<CliMultiLayout> for MultiLayout {
    fn from(layout: CliMultiLayout) -> Self {
        match layout {
            CliMultiLayout::Legacy => Self::Legacy,
            CliMultiLayout::HighSeas => Self::HighSeas,
        }
    }
}

pub fn run(cmd: MulConvertCmd) -> eyre::Result<()> {
    let (path, output_dir, direction, template, layout) = match cmd {
        MulConvertCmd::Extract { path, output_dir } => (path, output_dir, Direction::Extract, None, None),
        MulConvertCmd::Pack { path, output_dir, uop_template_dir, multi_layout } =>
            (path, output_dir, Direction::Pack, uop_template_dir, multi_layout.map(MultiLayout::from)),
    };
    let output = output_dir.as_deref().unwrap_or(&path);
    let plan = ConversionPlan::detect(&path, output, direction, template.as_deref(), layout)?;
    let total = plan.jobs.len();
    eyre::ensure!(total != 0, "No supported source files found");
    let mut failed = 0;
    for job in plan.jobs {
        let input = &job.inputs[0];
        match job.run() {
            Ok(()) => info!("Converted {}", input.display()),
            Err(error) => {
                failed += 1;
                error!("Error converting {}: {error:#}", input.display());
            }
        }
    }
    eyre::ensure!(failed == 0, "{failed} of {total} actions failed");
    info!("All {total} actions completed successfully.");
    Ok(())
}
