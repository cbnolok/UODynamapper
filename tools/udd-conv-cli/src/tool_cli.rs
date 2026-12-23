use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use log::info;

use clap::{Parser, Subcommand, ValueEnum};
use color_eyre::eyre::{self, WrapErr};
use csv::{ReaderBuilder, StringRecord, Trim, WriterBuilder};
use udd_assets::paperdoll_overrides::{export_dress_decisions, PAPERDOLL_OVERRIDES_FILE_NAME};
use udd_assets::{PaperdollEcPackage, TexArtCcPackage, TexArtEcPackage, TexLandEcPackage, TileMetaPackage};
use udd_assets::tex_art_cc::{AtlasPackingMode, PagePixelFormat, TexArtCcSlotRecord};
use udd_assets::tex_art_ec::TexArtEcSlotRecord;
use udd_assets::tex_land_ec::{TexLandEcSlotRecord, TexLandEcTerrainProvenanceRecord};
use uocf::enhanced::terrain_definition::{TerrainLayerClass, TerrainLayerRole};
use udd_conv::conversion_tables::TILEMETA_OVERRIDES_KDL;
use udd_conv::tex_art_cc::encode_slot_manifest as encode_cc_slot_manifest;
use udd_conv::tilemeta_overrides::apply_tilemeta_overrides;
use udd_assets::tex_art_cc::SLOT_MANIFEST_ENTRY_PATH as CC_SLOT_MANIFEST_ENTRY_PATH;
use udd_conv::tex_art_ec::encode_slot_manifest as encode_tex_art_ec_slot_manifest;
use udd_assets::tex_art_ec::SLOT_MANIFEST_ENTRY_PATH as TEX_ART_EC_SLOT_MANIFEST_ENTRY_PATH;
use udd_conv::tex_land_ec::{
    encode_slot_manifest as encode_tex_land_ec_slot_manifest, encode_terrain_provenance_manifest,
};
use udd_assets::tex_land_ec::{
    MISSING_SLOT_ID, MISSING_TERRAIN_LAYER_INDEX, MISSING_TEXTURE_ID,
    UDDP_SLOT_MANIFEST_ENTRY_VPATH as TEX_LAND_EC_SLOT_MANIFEST_ENTRY_PATH,
    UDDP_TERRAIN_PROVENANCE_ENTRY_VPATH,
};
use udd_container::FileKey;
use udd_container::{xxh64_virtual_path, LookupMode, UddpReader};

use crate::extract;
use crate::package_edit;
use crate::package_info;
use crate::package_validate::{self, PackageKind};
use crate::prescale_cli;
use crate::strides_cli;

/// Inspect and edit UODynamapper package files.
#[derive(Parser)]
#[command(author, version, about, long_about = None, bin_name = "udd-cli tool")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Show structural information about a .uddp or .uddpi package.
    Info { file: PathBuf },
    /// Extract package contents into a folder for inspection.
    Extract {
        file: PathBuf,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Compute the xxh64 virtual-path hash used by path-addressed UDDP packages.
    HashPath { value: String },
    /// Replace one logical path-addressed file and write a rebuilt package.
    Replace {
        file: PathBuf,
        #[arg(long, required = true)]
        path: String,
        #[arg(long, required = true)]
        new_file: PathBuf,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Rebuild a package image while preserving its logical files.
    Rebuild {
        file: PathBuf,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Export editable CSV metadata: the atlas slots of a tex_art_cc, tex_art_ec or tex_land_ec package, or the
    /// terrain provenance of a tex_land_ec. No other package has a CSV export.
    ExportCsv {
        file: PathBuf,
        #[arg(long, value_enum, default_value_t = CsvKind::Auto)]
        kind: CsvKind,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Write what a paperdoll_ec.uddp decides beneath each dress-layer item as PaperdollOverrides.kdl covers,
    /// with the items' names as comments. Used as Dynamapper's PaperdollOverrides.kdl, the file decides each
    /// garment of the decisions' slots as the package does.
    ExportKdl {
        file: PathBuf,
        /// The tilemeta.uddp that names the items; by default the one beside the package. Without it the
        /// covers name items by id alone.
        #[arg(long)]
        tilemeta: Option<PathBuf>,
        /// By default `<package stem>.PaperdollOverrides.kdl` beside the package.
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Apply TilemetaOverrides.kdl to a packed tilemeta.uddp: its Enhanced item flags and lights, with the Kingdom
    /// Reborn lights of the package's own Kingdom Reborn section (no client folder needed). A package the overrides
    /// were applied to before gets the clients' values back first, so only this file's overrides remain.
    ApplyTilemetaOverrides {
        file: PathBuf,
        /// The overrides file; by default the bundled TilemetaOverrides.kdl (cc_ec_convtables).
        #[arg(long)]
        overrides: Option<PathBuf>,
        /// By default `<package stem>.overridden.uddp` beside the package; may be the package itself.
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Import CSV metadata edited after `export-csv` into a rebuilt package.
    ImportCsv {
        file: PathBuf,
        #[arg(long, value_enum, default_value_t = CsvKind::Auto)]
        kind: CsvKind,
        #[arg(long, required = true)]
        csv: PathBuf,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Check that packages open with the readers in this build: container, package hash,
    /// every entry decoded with its codec and dictionary, and the package's own reader.
    /// Directories are searched recursively. Exits non-zero when any package fails.
    Validate {
        #[arg(required = true)]
        paths: Vec<PathBuf>,
    },
    /// The mobiles' measured strides of a mobile_anim_cc.uddp or mobile_anim_ec.uddp.
    Strides {
        #[command(subcommand)]
        command: strides_cli::StridesCommand,
    },
    /// Packs 2x frames made ahead of time into a mobile_anim_cc.uddp or mobile_anim_ec.uddp, beside its frames,
    /// replacing those it had. Not recommended: the renderer makes the same 2x frames at run time, and the package
    /// grows by about 1.3 times the size of the frames chosen; meant for the smallest Classic bodies alone.
    PrescaleMobileAnims(prescale_cli::PrescaleToolArgs),
    /// Compare two packages or two metadata CSV files.
    Diff {
        left: PathBuf,
        right: PathBuf,
        #[arg(long, value_enum, default_value_t = DiffKind::Auto)]
        kind: DiffKind,
    },
}

/// The name the packers give tilemeta.uddp, looked for beside a package.
const TILEMETA_PACKAGE_NAME: &str = "tilemeta.uddp";
/// The suffix of the default output of `apply-tilemeta-overrides`.
const OVERRIDDEN_SUFFIX: &str = "overridden";
/// The packages with atlas slots `export-csv` writes and `import-csv` reads.
const SLOT_CSV_PACKAGES: &str = "tex_art_cc, tex_art_ec and tex_land_ec";

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Default)]
enum CsvKind {
    #[default]
    Auto,
    Slots,
    TerrainProvenance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Default)]
pub enum DiffKind {
    #[default]
    Auto,
    Slots,
    TerrainProvenance,
    Package,
}

pub fn hash_path_report(value: &str) -> String {
    format!(
        "Path hash for \"{value}\": 0x{:016x}",
        xxh64_virtual_path(value)
    )
}

pub fn export_csv_auto_report(file: &Path, output: Option<&Path>) -> eyre::Result<String> {
    let output_path = default_csv_export_output(file, output);
    export_csv_auto(file, output)?;
    Ok(format!(
        "Exported CSV metadata from '{}' to '{}'.",
        file.display(),
        output_path.display()
    ))
}

/// Writes the dress-layer decisions of the paperdoll_ec.uddp `file` as `PaperdollOverrides.kdl` covers
/// (`udd_assets::paperdoll_overrides::export_dress_decisions`) to `output`, by default
/// `<stem>.PaperdollOverrides.kdl` beside it, naming the items from `tilemeta`, by default the tilemeta.uddp beside
/// it: a default one that is missing or unreadable leaves the items unnamed, with a warning.
pub fn export_kdl_report(file: &Path, tilemeta: Option<&Path>, output: Option<&Path>) -> eyre::Result<String> {
    let package = PaperdollEcPackage::load(file).wrap_err_with(|| format!("read {}", file.display()))?;
    let tilemeta_path = tilemeta.map_or_else(|| file.with_file_name(TILEMETA_PACKAGE_NAME), Path::to_path_buf);
    let names = match TileMetaPackage::load(&tilemeta_path) {
        Ok(names) => Some(names),
        Err(error) if tilemeta.is_none() => {
            log::warn!("No item names for the covers: {error:#}");
            None
        }
        Err(error) => return Err(error.wrap_err(format!("read {}", tilemeta_path.display()))),
    };
    let name = |item_id: u32| {
        let tile = names.as_ref()?.item_tile(item_id)?;
        Some(tile.name_ascii().trim().to_string()).filter(|name| !name.is_empty())
    };
    let source = file.file_name().map_or_else(|| file.display().to_string(), |name| name.to_string_lossy().into_owned());
    let decisions = package.dress_decisions();
    let text = export_dress_decisions(decisions, &source, name);
    let output_path = output.map_or_else(|| default_kdl_export_output(file), Path::to_path_buf);
    fs::write(&output_path, text).wrap_err_with(|| format!("write {}", output_path.display()))?;
    let named = match &names {
        Some(_) => format!(", items named from '{}'", tilemeta_path.display()),
        None => String::new(),
    };
    Ok(format!(
        "Exported the {} dress-layer decisions of '{}' to '{}'{named}.",
        decisions.decisions.len(),
        file.display(),
        output_path.display()
    ))
}

fn default_kdl_export_output(file: &Path) -> PathBuf {
    let stem = file.file_stem().and_then(|value| value.to_str()).unwrap_or("paperdoll_ec");
    file.with_file_name(format!("{stem}.{PAPERDOLL_OVERRIDES_FILE_NAME}"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum SlotKind {
    Land,
    Static,
}

impl SlotKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Land => "land",
            Self::Static => "static",
        }
    }

    fn parse(value: &str, line_number: usize) -> eyre::Result<Self> {
        match value {
            "land" => Ok(Self::Land),
            "static" => Ok(Self::Static),
            _ => eyre::bail!("CSV line {line_number} has invalid kind '{value}'"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct AtlasSlotCsvRow {
    art_id: u32,
    kind: SlotKind,
    page_index: u32,
    page_tile_index: u16,
    x: u16,
    y: u16,
    width: u16,
    height: u16,
}

#[derive(Debug, Clone, Copy)]
struct AtlasPageBounds {
    tile_count: u32,
    used_width: u32,
    used_height: u32,
}

pub fn run() -> eyre::Result<()> {
    color_eyre::install()?;
    let _ = uot_logging::install_tracing_indicatif_logger();
    run_with_args(std::env::args_os())
}

pub fn run_with_args<I, T>(args: I) -> eyre::Result<()>
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    match Cli::parse_from(args).command {
        Commands::Info { file } => package_info::print_package_info(&file)?,
        Commands::Extract { file, output } => extract::extract_package(&file, output.as_deref())?,
        Commands::HashPath { value } => {
            info!("{}", hash_path_report(&value));
        }
        Commands::Replace {
            file,
            path,
            new_file,
            output,
        } => {
            let output = output.unwrap_or_else(|| derived_output_path(&file, "replaced"));
            let payload =
                fs::read(&new_file).wrap_err_with(|| format!("read {}", new_file.display()))?;
            package_edit::replace_virtual_path_file(&file, &output, &path, &payload)?;
            info!(
                "Replaced '{}' in '{}' and wrote '{}'.",
                path,
                file.display(),
                output.display()
            );
        }
        Commands::Rebuild { file, output } => {
            let output = output.unwrap_or_else(|| derived_output_path(&file, "rebuilt"));
            package_edit::rebuild_package(&file, &output)?;
            info!("Rebuilt '{}' into '{}'.", file.display(), output.display());
        }
        Commands::ExportCsv { file, kind, output } => match kind {
            CsvKind::Auto => export_csv_auto(&file, output.as_deref())?,
            CsvKind::Slots => export_slots_csv_auto(&file, output.as_deref())?,
            CsvKind::TerrainProvenance => export_terrain_provenance_csv(&file, output.as_deref())?,
        },
        Commands::ExportKdl { file, tilemeta, output } => {
            info!("{}", export_kdl_report(&file, tilemeta.as_deref(), output.as_deref())?);
        }
        Commands::ApplyTilemetaOverrides { file, overrides, output } => {
            let overrides = uocf::utils::bundled_files::resolve(overrides.as_deref(), TILEMETA_OVERRIDES_KDL)?;
            let output = output.unwrap_or_else(|| derived_output_path(&file, OVERRIDDEN_SUFFIX));
            if apply_tilemeta_overrides(&file, &output, &overrides)?.is_none() {
                eyre::bail!("{} holds no Kingdom Reborn tile data: nothing written", file.display());
            }
        }
        Commands::ImportCsv {
            file,
            kind,
            csv,
            output,
        } => match kind {
            CsvKind::Auto => import_csv_auto(&file, &csv, output.as_deref())?,
            CsvKind::Slots => import_slots_csv_auto(&file, &csv, output.as_deref())?,
            CsvKind::TerrainProvenance => {
                import_terrain_provenance_csv(&file, &csv, output.as_deref())?
            }
        },
        Commands::Diff { left, right, kind } => diff_paths(&left, &right, kind)?,
        Commands::Validate { paths } => package_validate::run_validate(&paths)?,
        Commands::Strides { command } => strides_cli::run(command)?,
        Commands::PrescaleMobileAnims(args) => prescale_cli::run_tool(args)?,
    }

    Ok(())
}

fn export_csv_auto(file: &Path, output: Option<&Path>) -> eyre::Result<()> {
    if TexLandEcPackage::load(file).is_ok() {
        return export_terrain_provenance_csv(file, output);
    }
    export_slots_csv_auto(file, output)
}

fn import_csv_auto(file: &Path, csv: &Path, output: Option<&Path>) -> eyre::Result<()> {
    match detect_csv_kind(csv)? {
        CsvKind::TerrainProvenance => import_terrain_provenance_csv(file, csv, output),
        CsvKind::Slots | CsvKind::Auto => import_slots_csv_auto(file, csv, output),
    }
}

fn default_csv_export_output(file: &Path, output: Option<&Path>) -> PathBuf {
    if let Some(output) = output {
        return output.to_path_buf();
    }
    if TexLandEcPackage::load(file).is_ok() {
        return file.with_file_name(format!(
            "{}.terrain_provenance.csv",
            file.file_stem()
                .and_then(|value| value.to_str())
                .unwrap_or("tex_land_ec")
        ));
    }
    default_slots_output(file)
}

fn export_terrain_provenance_csv(file: &Path, output: Option<&Path>) -> eyre::Result<()> {
    let package = load_tex_land_ec_package(file)?;
    let output = output.map(Path::to_path_buf).unwrap_or_else(|| {
        file.with_file_name(format!(
            "{}.terrain_provenance.csv",
            file.file_stem()
                .and_then(|v| v.to_str())
                .unwrap_or("tex_land_ec")
        ))
    });
    write_tex_land_ec_terrain_provenance_csv(&output, package.terrain_provenance())?;
    info!(
        "Wrote tex_land_ec terrain provenance CSV with {} rows to '{}'.",
        package.terrain_provenance().len(),
        output.display()
    );
    Ok(())
}

fn import_terrain_provenance_csv(
    file: &Path,
    csv: &Path,
    output: Option<&Path>,
) -> eyre::Result<()> {
    let package = load_tex_land_ec_package(file)?;
    let records = read_tex_land_ec_terrain_provenance_csv(csv)?;
    validate_tex_land_ec_terrain_provenance(package.slots(), package.terrain_provenance(), &records)?;
    let manifest = encode_terrain_provenance_manifest(&records)?;
    let output = output
        .map(Path::to_path_buf)
        .unwrap_or_else(|| derived_output_path(file, "csv-imported"));
    package_edit::replace_virtual_path_file(
        file,
        &output,
        UDDP_TERRAIN_PROVENANCE_ENTRY_VPATH,
        &manifest,
    )?;
    info!(
        "Imported {} tex_land_ec terrain provenance rows from '{}' into '{}'.",
        records.len(),
        csv.display(),
        output.display()
    );
    Ok(())
}

fn export_slots_csv_auto(file: &Path, output: Option<&Path>) -> eyre::Result<()> {
    if let Ok(package) = TexArtCcPackage::load(file) {
        let output = output
            .map(Path::to_path_buf)
            .unwrap_or_else(|| default_slots_output(file));
        write_atlas_slot_csv(&output, &cc_slot_rows(&package))?;
        info!("Wrote tex_art_cc slot CSV to '{}'.", output.display());
        return Ok(());
    }
    if let Ok(package) = TexArtEcPackage::load(file) {
        let output = output
            .map(Path::to_path_buf)
            .unwrap_or_else(|| default_slots_output(file));
        write_atlas_slot_csv(&output, &tex_art_ec_slot_rows(&package))?;
        info!("Wrote tex_art_ec slot CSV to '{}'.", output.display());
        return Ok(());
    }
    if let Ok(package) = TexLandEcPackage::load(file) {
        let output = output
            .map(Path::to_path_buf)
            .unwrap_or_else(|| default_slots_output(file));
        write_atlas_slot_csv(&output, &tex_land_ec_slot_rows(&package))?;
        info!("Wrote tex_land_ec slot CSV to '{}'.", output.display());
        return Ok(());
    }

    Err(no_slot_csv_error(file, "export"))
}

/// Why `file` has no slot CSV to `action`: the reason it doesn't open, or what it is and which packages have one.
fn no_slot_csv_error(file: &Path, action: &str) -> eyre::Report {
    let kind = file.file_name().and_then(|name| name.to_str()).and_then(PackageKind::from_file_name);
    let reason = match kind {
        Some(PackageKind::TexArtCc) => TexArtCcPackage::load(file).err(),
        Some(PackageKind::TexArtEc) => TexArtEcPackage::load(file).err(),
        Some(PackageKind::TexLandEc) => TexLandEcPackage::load(file).err(),
        _ => UddpReader::load(file).err().map(eyre::Report::from),
    };
    let is_a = kind.map_or(String::new(), |kind| format!(" is a {} package", kind.name()));
    let file = file.display();
    match reason {
        Some(reason) => reason.wrap_err(format!("{file} does not open, for a CSV {action}")),
        None => eyre::eyre!("{file}{is_a}: only {SLOT_CSV_PACKAGES} packages have a CSV {action}"),
    }
}

/// The page format whose packages are packed in `mode`, the reverse of `udd_conv::texture_atlas_packing_mode`.
fn packed_page_format(mode: AtlasPackingMode) -> PagePixelFormat {
    match mode {
        AtlasPackingMode::MaximumPacking => PagePixelFormat::Rgba8888,
        AtlasPackingMode::Bc7Oriented => PagePixelFormat::Bc7,
    }
}

fn import_slots_csv_auto(file: &Path, csv: &Path, output: Option<&Path>) -> eyre::Result<()> {
    if let Ok(package) = TexArtCcPackage::load(file) {
        let rows = read_atlas_slot_csv(csv)?;
        validate_atlas_slot_rows(
            "tex_art_cc",
            &cc_slot_rows(&package),
            &cc_page_bounds(&package),
            &rows,
        )?;
        let mut slots = package.slots().to_vec();
        for row in &rows {
            let existing = slots[row.art_id as usize];
            slots[row.art_id as usize] = TexArtCcSlotRecord {
                art_id: row.art_id,
                page_index: row.page_index,
                page_tile_index: row.page_tile_index,
                flags: existing.flags,
                x: row.x,
                y: row.y,
                width: row.width,
                height: row.height,
                upscale_factor: existing.upscale_factor,
                upscale_algorithm: existing.upscale_algorithm,
                draw_offset_x: existing.draw_offset_x,
                draw_offset_y: existing.draw_offset_y,
            };
        }
        let manifest = encode_cc_slot_manifest(
            &slots,
            package.atlas_width(),
            package.atlas_height(),
            package.gutter(),
            packed_page_format(package.packing_mode()),
        )?;
        let output = output
            .map(Path::to_path_buf)
            .unwrap_or_else(|| derived_output_path(file, "csv-imported"));
        package_edit::replace_virtual_path_file(
            file,
            &output,
            CC_SLOT_MANIFEST_ENTRY_PATH,
            &manifest,
        )?;
        info!(
            "Imported {} tex_art_cc slot rows into '{}'.",
            rows.len(),
            output.display()
        );
        return Ok(());
    }
    if let Ok(package) = TexArtEcPackage::load(file) {
        let rows = read_atlas_slot_csv(csv)?;
        validate_atlas_slot_rows(
            "tex_art_ec",
            &tex_art_ec_slot_rows(&package),
            &tex_art_ec_page_bounds(&package),
            &rows,
        )?;
        let mut slots = package.slots().to_vec();
        for row in &rows {
            let existing = slots[row.art_id as usize];
            slots[row.art_id as usize] = TexArtEcSlotRecord {
                art_id: row.art_id,
                page_index: row.page_index,
                page_tile_index: row.page_tile_index,
                flags: existing.flags,
                x: row.x,
                y: row.y,
                width: row.width,
                height: row.height,
                upscale_factor: existing.upscale_factor,
                upscale_algorithm: existing.upscale_algorithm,
                draw_offset_x: existing.draw_offset_x,
                draw_offset_y: existing.draw_offset_y,
            };
        }
        let manifest = encode_tex_art_ec_slot_manifest(
            &slots,
            package.atlas_width(),
            package.atlas_height(),
            package.gutter(),
            packed_page_format(package.packing_mode()),
        )?;
        let output = output
            .map(Path::to_path_buf)
            .unwrap_or_else(|| derived_output_path(file, "csv-imported"));
        package_edit::replace_virtual_path_file(
            file,
            &output,
            TEX_ART_EC_SLOT_MANIFEST_ENTRY_PATH,
            &manifest,
        )?;
        info!(
            "Imported {} tex_art_ec slot rows into '{}'.",
            rows.len(),
            output.display()
        );
        return Ok(());
    }
    if let Ok(package) = TexLandEcPackage::load(file) {
        let rows = read_atlas_slot_csv(csv)?;
        validate_atlas_slot_rows(
            "tex_land_ec",
            &tex_land_ec_slot_rows(&package),
            &tex_land_ec_page_bounds(&package),
            &rows,
        )?;
        let mut slots = package.slots().to_vec();
        for row in &rows {
            let existing = slots[row.art_id as usize];
            slots[row.art_id as usize] = TexLandEcSlotRecord {
                art_id: row.art_id,
                page_index: row.page_index,
                page_tile_index: row.page_tile_index,
                flags: existing.flags,
                x: row.x,
                y: row.y,
                width: row.width,
                height: row.height,
            };
        }
        let manifest = encode_tex_land_ec_slot_manifest(
            &slots,
            package.atlas_width(),
            package.atlas_height(),
            package.gutter(),
            packed_page_format(package.packing_mode()),
        )?;
        let output = output
            .map(Path::to_path_buf)
            .unwrap_or_else(|| derived_output_path(file, "csv-imported"));
        package_edit::replace_virtual_path_file(
            file,
            &output,
            TEX_LAND_EC_SLOT_MANIFEST_ENTRY_PATH,
            &manifest,
        )?;
        info!(
            "Imported {} tex_land_ec slot rows into '{}'.",
            rows.len(),
            output.display()
        );
        return Ok(());
    }

    Err(no_slot_csv_error(file, "import"))
}

pub fn diff_paths(left: &Path, right: &Path, kind: DiffKind) -> eyre::Result<()> {
    info!("{}", diff_paths_report(left, right, kind)?);
    Ok(())
}

pub fn diff_paths_report(left: &Path, right: &Path, kind: DiffKind) -> eyre::Result<String> {
    let mut report = String::new();
    let left_is_csv = left.extension().and_then(|value| value.to_str()) == Some("csv");
    let right_is_csv = right.extension().and_then(|value| value.to_str()) == Some("csv");

    if left_is_csv && right_is_csv {
        match kind {
            DiffKind::Auto => match detect_csv_kind(left)? {
                CsvKind::TerrainProvenance => diff_terrain_provenance_csv(&mut report, left, right)?,
                CsvKind::Slots | CsvKind::Auto => diff_slot_csv(&mut report, left, right)?,
            },
            DiffKind::TerrainProvenance => diff_terrain_provenance_csv(&mut report, left, right)?,
            DiffKind::Slots => diff_slot_csv(&mut report, left, right)?,
            DiffKind::Package => eyre::bail!("package diff cannot be used with CSV inputs"),
        }
        return Ok(report);
    }

    match kind {
        DiffKind::TerrainProvenance => diff_terrain_provenance_packages(&mut report, left, right)?,
        DiffKind::Slots => diff_slot_packages(&mut report, left, right)?,
        DiffKind::Package => diff_package_payloads(&mut report, left, right)?,
        DiffKind::Auto => {
            if TexLandEcPackage::load(left).is_ok() && TexLandEcPackage::load(right).is_ok() {
                diff_terrain_provenance_packages(&mut report, left, right)?
            } else if is_atlas_package(left) && is_atlas_package(right) {
                diff_slot_packages(&mut report, left, right)?
            } else {
                diff_package_payloads(&mut report, left, right)?
            }
        }
    }
    Ok(report)
}

fn diff_terrain_provenance_csv(output: &mut String, left: &Path, right: &Path) -> eyre::Result<()> {
    let left_rows = read_tex_land_ec_terrain_provenance_csv(left)?
        .into_iter()
        .map(terrain_record_key)
        .collect::<BTreeSet<_>>();
    let right_rows = read_tex_land_ec_terrain_provenance_csv(right)?
        .into_iter()
        .map(terrain_record_key)
        .collect::<BTreeSet<_>>();
    write_set_diff(output, "terrain provenance rows", &left_rows, &right_rows)?;
    Ok(())
}

fn diff_slot_csv(output: &mut String, left: &Path, right: &Path) -> eyre::Result<()> {
    let left_rows = read_atlas_slot_csv(left)?
        .into_iter()
        .map(slot_row_key)
        .collect::<BTreeSet<_>>();
    let right_rows = read_atlas_slot_csv(right)?
        .into_iter()
        .map(slot_row_key)
        .collect::<BTreeSet<_>>();
    write_set_diff(output, "atlas slot rows", &left_rows, &right_rows)?;
    Ok(())
}

fn diff_terrain_provenance_packages(output: &mut String, left: &Path, right: &Path) -> eyre::Result<()> {
    let left_package = load_tex_land_ec_package(left)?;
    let right_package = load_tex_land_ec_package(right)?;
    let left_rows = left_package
        .terrain_provenance()
        .iter()
        .copied()
        .map(terrain_record_key)
        .collect::<BTreeSet<_>>();
    let right_rows = right_package
        .terrain_provenance()
        .iter()
        .copied()
        .map(terrain_record_key)
        .collect::<BTreeSet<_>>();
    writeln!(
        output,
        "Left: rows={}, populated_slots={} | Right: rows={}, populated_slots={}",
        left_package.terrain_provenance().len(),
        left_package
            .slots()
            .iter()
            .filter(|slot| slot.is_present())
            .count(),
        right_package.terrain_provenance().len(),
        right_package
            .slots()
            .iter()
            .filter(|slot| slot.is_present())
            .count(),
    )?;
    write_set_diff(output, "terrain provenance rows", &left_rows, &right_rows)?;
    Ok(())
}

fn diff_slot_packages(output: &mut String, left: &Path, right: &Path) -> eyre::Result<()> {
    if let (Ok(left_package), Ok(right_package)) =
        (TexArtCcPackage::load(left), TexArtCcPackage::load(right))
    {
        let left_rows = cc_slot_rows(&left_package)
            .into_iter()
            .map(slot_row_key)
            .collect::<BTreeSet<_>>();
        let right_rows = cc_slot_rows(&right_package)
            .into_iter()
            .map(slot_row_key)
            .collect::<BTreeSet<_>>();
        write_set_diff(output, "tex_art_cc slot rows", &left_rows, &right_rows)?;
        return Ok(());
    }
    if let (Ok(left_package), Ok(right_package)) =
        (TexArtEcPackage::load(left), TexArtEcPackage::load(right))
    {
        let left_rows = tex_art_ec_slot_rows(&left_package)
            .into_iter()
            .map(slot_row_key)
            .collect::<BTreeSet<_>>();
        let right_rows = tex_art_ec_slot_rows(&right_package)
            .into_iter()
            .map(slot_row_key)
            .collect::<BTreeSet<_>>();
        write_set_diff(output, "tex_art_ec slot rows", &left_rows, &right_rows)?;
        return Ok(());
    }
    if let (Ok(left_package), Ok(right_package)) =
        (TexLandEcPackage::load(left), TexLandEcPackage::load(right))
    {
        let left_rows = tex_land_ec_slot_rows(&left_package)
            .into_iter()
            .map(slot_row_key)
            .collect::<BTreeSet<_>>();
        let right_rows = tex_land_ec_slot_rows(&right_package)
            .into_iter()
            .map(slot_row_key)
            .collect::<BTreeSet<_>>();
        write_set_diff(output, "tex_land_ec slot rows", &left_rows, &right_rows)?;
        return Ok(());
    }

    eyre::bail!("slot diff requires matching atlas package types on both sides")
}

fn diff_package_payloads(output: &mut String, left: &Path, right: &Path) -> eyre::Result<()> {
    let left_reader = UddpReader::load(left).wrap_err_with(|| format!("load {}", left.display()))?;
    let right_reader = UddpReader::load(right).wrap_err_with(|| format!("load {}", right.display()))?;
    writeln!(
        output,
        "Left: lookup_mode={:?}, files={} | Right: lookup_mode={:?}, files={}",
        left_reader.lookup_mode(),
        left_reader.records().len(),
        right_reader.lookup_mode(),
        right_reader.records().len(),
    )?;
    let left_files = package_file_fingerprints(&left_reader)?;
    let right_files = package_file_fingerprints(&right_reader)?;
    write_map_diff(output, "package payloads", &left_files, &right_files)?;
    Ok(())
}

fn detect_csv_kind(path: &Path) -> eyre::Result<CsvKind> {
    let mut reader = ReaderBuilder::new()
        .trim(Trim::All)
        .from_path(path)
        .wrap_err_with(|| format!("read {}", path.display()))?;
    let headers = reader.headers()?.clone();
    if headers.iter().any(|header| header == "material_id") {
        return Ok(CsvKind::TerrainProvenance);
    }
    if headers.iter().any(|header| header == "art_id") {
        return Ok(CsvKind::Slots);
    }
    Ok(CsvKind::Auto)
}

fn is_atlas_package(path: &Path) -> bool {
    TexArtCcPackage::load(path).is_ok()
        || TexArtEcPackage::load(path).is_ok()
        || TexLandEcPackage::load(path).is_ok()
}

fn load_tex_land_ec_package(file: &Path) -> eyre::Result<TexLandEcPackage> {
    TexLandEcPackage::load(file)
        .wrap_err_with(|| format!("{} is not a supported tex_land_ec package", file.display()))
}

fn default_slots_output(file: &Path) -> PathBuf {
    let stem = file
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("package");
    file.with_file_name(format!("{stem}.slots.csv"))
}

fn derived_output_path(file: &Path, suffix: &str) -> PathBuf {
    let stem = file
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("package");
    match file.extension().and_then(|value| value.to_str()) {
        Some(ext) => file.with_file_name(format!("{stem}.{suffix}.{ext}")),
        None => file.with_file_name(format!("{stem}.{suffix}")),
    }
}

fn cc_slot_rows(package: &TexArtCcPackage) -> Vec<AtlasSlotCsvRow> {
    package
        .slots()
        .iter()
        .copied()
        .filter(|slot| slot.is_present())
        .map(|slot| AtlasSlotCsvRow {
            art_id: slot.art_id,
            kind: if slot.is_land() {
                SlotKind::Land
            } else {
                SlotKind::Static
            },
            page_index: slot.page_index,
            page_tile_index: slot.page_tile_index,
            x: slot.x,
            y: slot.y,
            width: slot.width,
            height: slot.height,
        })
        .collect()
}

fn tex_art_ec_slot_rows(package: &TexArtEcPackage) -> Vec<AtlasSlotCsvRow> {
    package
        .slots()
        .iter()
        .copied()
        .filter(|slot| slot.is_present())
        .map(|slot| AtlasSlotCsvRow {
            art_id: slot.art_id,
            kind: if slot.is_land() {
                SlotKind::Land
            } else {
                SlotKind::Static
            },
            page_index: slot.page_index,
            page_tile_index: slot.page_tile_index,
            x: slot.x,
            y: slot.y,
            width: slot.width,
            height: slot.height,
        })
        .collect()
}

fn tex_land_ec_slot_rows(package: &TexLandEcPackage) -> Vec<AtlasSlotCsvRow> {
    package
        .slots()
        .iter()
        .copied()
        .filter(|slot| slot.is_present())
        .map(|slot| AtlasSlotCsvRow {
            art_id: slot.art_id,
            kind: SlotKind::Land,
            page_index: slot.page_index,
            page_tile_index: slot.page_tile_index,
            x: slot.x,
            y: slot.y,
            width: slot.width,
            height: slot.height,
        })
        .collect()
}

fn cc_page_bounds(package: &TexArtCcPackage) -> HashMap<u32, AtlasPageBounds> {
    package
        .pages()
        .iter()
        .map(|page| {
            (
                page.page_index,
                AtlasPageBounds {
                    tile_count: page.tile_count,
                    used_width: page.used_width,
                    used_height: page.used_height,
                },
            )
        })
        .collect()
}

fn tex_art_ec_page_bounds(package: &TexArtEcPackage) -> HashMap<u32, AtlasPageBounds> {
    package
        .pages()
        .iter()
        .map(|page| {
            (
                page.page_index,
                AtlasPageBounds {
                    tile_count: page.tile_count,
                    used_width: page.used_width,
                    used_height: page.used_height,
                },
            )
        })
        .collect()
}

fn tex_land_ec_page_bounds(package: &TexLandEcPackage) -> HashMap<u32, AtlasPageBounds> {
    package
        .pages()
        .iter()
        .map(|page| {
            (
                page.page_index,
                AtlasPageBounds {
                    tile_count: page.tile_count,
                    used_width: page.used_width,
                    used_height: page.used_height,
                },
            )
        })
        .collect()
}

fn write_atlas_slot_csv(path: &Path, rows: &[AtlasSlotCsvRow]) -> eyre::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).wrap_err_with(|| format!("create {}", parent.display()))?;
    }
    let mut writer = WriterBuilder::new()
        .has_headers(true)
        .from_path(path)
        .wrap_err_with(|| format!("write {}", path.display()))?;
    writer.write_record([
        "art_id",
        "kind",
        "page_index",
        "page_tile_index",
        "x",
        "y",
        "width",
        "height",
    ])?;
    for row in rows {
        writer.write_record([
            row.art_id.to_string(),
            row.kind.as_str().to_string(),
            row.page_index.to_string(),
            row.page_tile_index.to_string(),
            row.x.to_string(),
            row.y.to_string(),
            row.width.to_string(),
            row.height.to_string(),
        ])?;
    }
    writer.flush()?;
    Ok(())
}

fn read_atlas_slot_csv(path: &Path) -> eyre::Result<Vec<AtlasSlotCsvRow>> {
    let mut reader = ReaderBuilder::new()
        .trim(Trim::All)
        .from_path(path)
        .wrap_err_with(|| format!("read {}", path.display()))?;
    let headers = reader.headers()?.clone();
    let art_id = csv_header_index(&headers, "art_id")?;
    let kind = csv_header_index(&headers, "kind")?;
    let page_index = csv_header_index(&headers, "page_index")?;
    let page_tile_index = csv_header_index(&headers, "page_tile_index")?;
    let x = csv_header_index(&headers, "x")?;
    let y = csv_header_index(&headers, "y")?;
    let width = csv_header_index(&headers, "width")?;
    let height = csv_header_index(&headers, "height")?;

    let mut rows = Vec::new();
    for (row_index, row) in reader.records().enumerate() {
        let row = row?;
        let line_number = row_index + 2;
        rows.push(AtlasSlotCsvRow {
            art_id: parse_u32_field(&row, art_id, "art_id", line_number)?,
            kind: SlotKind::parse(
                row.get(kind)
                    .ok_or_else(|| eyre::eyre!("CSV line {line_number} missing field 'kind'"))?,
                line_number,
            )?,
            page_index: parse_u32_field(&row, page_index, "page_index", line_number)?,
            page_tile_index: parse_u16_field(
                &row,
                page_tile_index,
                "page_tile_index",
                line_number,
            )?,
            x: parse_u16_field(&row, x, "x", line_number)?,
            y: parse_u16_field(&row, y, "y", line_number)?,
            width: parse_u16_field(&row, width, "width", line_number)?,
            height: parse_u16_field(&row, height, "height", line_number)?,
        });
    }
    rows.sort();
    Ok(rows)
}

fn validate_atlas_slot_rows(
    package_name: &str,
    current_rows: &[AtlasSlotCsvRow],
    pages: &HashMap<u32, AtlasPageBounds>,
    imported_rows: &[AtlasSlotCsvRow],
) -> eyre::Result<()> {
    if imported_rows.len() != current_rows.len() {
        eyre::bail!(
            "{package_name} slot CSV row count changed from {} to {}. Adding or removing present slots is not allowed.",
            current_rows.len(),
            imported_rows.len()
        );
    }

    let current_by_id = current_rows
        .iter()
        .copied()
        .map(|row| (row.art_id, row))
        .collect::<HashMap<_, _>>();
    let imported_ids = imported_rows
        .iter()
        .map(|row| row.art_id)
        .collect::<HashSet<_>>();
    let current_ids = current_rows
        .iter()
        .map(|row| row.art_id)
        .collect::<HashSet<_>>();
    if imported_ids != current_ids {
        eyre::bail!("{package_name} slot CSV must keep the exact set of present art_id rows");
    }

    let mut seen = HashSet::new();
    for row in imported_rows {
        let current = current_by_id.get(&row.art_id).ok_or_else(|| {
            eyre::eyre!(
                "{package_name} slot CSV art_id {} is not present in the package",
                row.art_id
            )
        })?;
        if !seen.insert(row.art_id) {
            eyre::bail!(
                "{package_name} slot CSV contains duplicate art_id {}",
                row.art_id
            );
        }
        if row.kind != current.kind {
            eyre::bail!(
                "{package_name} slot CSV cannot change art_id {} kind from {} to {}",
                row.art_id,
                current.kind.as_str(),
                row.kind.as_str()
            );
        }
        if row.width == 0 || row.height == 0 {
            eyre::bail!(
                "{package_name} slot CSV art_id {} must keep non-zero width and height",
                row.art_id
            );
        }
        let page = pages.get(&row.page_index).ok_or_else(|| {
            eyre::eyre!(
                "{package_name} slot CSV art_id {} targets missing page {}",
                row.art_id,
                row.page_index
            )
        })?;
        if u32::from(row.page_tile_index) >= page.tile_count {
            eyre::bail!(
                "{package_name} slot CSV art_id {} uses page_tile_index {} outside page {} tile_count {}",
                row.art_id,
                row.page_tile_index,
                row.page_index,
                page.tile_count
            );
        }
        if u32::from(row.x) + u32::from(row.width) > page.used_width
            || u32::from(row.y) + u32::from(row.height) > page.used_height
        {
            eyre::bail!(
                "{package_name} slot CSV art_id {} rectangle ({},{} {}x{}) exceeds page {} used bounds {}x{}",
                row.art_id,
                row.x,
                row.y,
                row.width,
                row.height,
                row.page_index,
                page.used_width,
                page.used_height
            );
        }
    }

    Ok(())
}

/// The columns of a terrain provenance CSV, which a diff compares too.
const TERRAIN_PROVENANCE_COLUMNS: [&str; 13] = [
    "material_id",
    "material_name_id",
    "alias_count_index",
    "alias_slot_id",
    "alias_tile_flags",
    "selected_texture_id",
    "canonical_slot_id",
    "selected_layer_index",
    "selected_texture_repetition",
    "primary_texture_id",
    "primary_layer_index",
    "layer_class",
    "selected_layer_role",
];

/// The values of `record` in `TERRAIN_PROVENANCE_COLUMNS`.
fn terrain_provenance_values(
    record: &TexLandEcTerrainProvenanceRecord,
) -> [String; TERRAIN_PROVENANCE_COLUMNS.len()] {
    [
        record.material_id.to_string(),
        record.material_name_id.to_string(),
        record.alias_count_index.to_string(),
        record.alias_slot_id.to_string(),
        record.alias_tile_flags.to_string(),
        optional_u32_string(record.selected_texture_id, MISSING_TEXTURE_ID),
        optional_u32_string(record.canonical_slot_id, MISSING_SLOT_ID),
        optional_u32_string(record.selected_layer_index, MISSING_TERRAIN_LAYER_INDEX),
        record.selected_texture_repetition.to_string(),
        optional_u32_string(record.primary_texture_id, MISSING_TEXTURE_ID),
        optional_u32_string(record.primary_layer_index, MISSING_TERRAIN_LAYER_INDEX),
        record.layer_class.as_str().to_string(),
        record.selected_layer_role.map_or_else(String::new, |role| role.as_str().to_string()),
    ]
}

fn write_tex_land_ec_terrain_provenance_csv(
    path: &Path,
    records: &[TexLandEcTerrainProvenanceRecord],
) -> eyre::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).wrap_err_with(|| format!("create {}", parent.display()))?;
    }

    let mut writer = WriterBuilder::new()
        .has_headers(true)
        .from_path(path)
        .wrap_err_with(|| format!("write {}", path.display()))?;
    writer.write_record(TERRAIN_PROVENANCE_COLUMNS)?;
    for record in records {
        writer.write_record(terrain_provenance_values(record))?;
    }
    writer.flush()?;
    Ok(())
}

fn read_tex_land_ec_terrain_provenance_csv(
    path: &Path,
) -> eyre::Result<Vec<TexLandEcTerrainProvenanceRecord>> {
    let mut reader = ReaderBuilder::new()
        .trim(Trim::All)
        .from_path(path)
        .wrap_err_with(|| format!("read {}", path.display()))?;
    let headers = reader.headers()?.clone();

    let material_id = csv_header_index(&headers, "material_id")?;
    let material_name_id = csv_header_index(&headers, "material_name_id")?;
    let alias_count_index = csv_header_index(&headers, "alias_count_index")?;
    let alias_slot_id = csv_header_index(&headers, "alias_slot_id")?;
    let alias_tile_flags = csv_header_index(&headers, "alias_tile_flags")?;
    let selected_texture_id = csv_header_index(&headers, "selected_texture_id")?;
    let canonical_slot_id = csv_header_index(&headers, "canonical_slot_id")?;
    let selected_layer_index = csv_header_index(&headers, "selected_layer_index")?;
    let selected_texture_repetition = csv_header_index(&headers, "selected_texture_repetition")?;
    let primary_texture_id = csv_header_index(&headers, "primary_texture_id")?;
    let primary_layer_index = csv_header_index(&headers, "primary_layer_index")?;
    let layer_class = csv_header_index(&headers, "layer_class")?;
    let selected_layer_role = csv_header_index(&headers, "selected_layer_role")?;

    let mut records = Vec::new();
    for (row_index, row) in reader.records().enumerate() {
        let row = row?;
        let line_number = row_index + 2;
        records.push(TexLandEcTerrainProvenanceRecord {
            material_id: parse_u32_field(&row, material_id, "material_id", line_number)?,
            material_name_id: parse_i32_field(
                &row,
                material_name_id,
                "material_name_id",
                line_number,
            )?,
            alias_count_index: parse_u32_field(
                &row,
                alias_count_index,
                "alias_count_index",
                line_number,
            )?,
            alias_slot_id: parse_u32_field(&row, alias_slot_id, "alias_slot_id", line_number)?,
            alias_tile_flags: parse_u64_field(
                &row,
                alias_tile_flags,
                "alias_tile_flags",
                line_number,
            )?,
            selected_texture_id: parse_optional_u32_field(
                &row,
                selected_texture_id,
                "selected_texture_id",
                line_number,
                MISSING_TEXTURE_ID,
            )?,
            canonical_slot_id: parse_optional_u32_field(
                &row,
                canonical_slot_id,
                "canonical_slot_id",
                line_number,
                MISSING_SLOT_ID,
            )?,
            selected_layer_index: parse_optional_u32_field(
                &row,
                selected_layer_index,
                "selected_layer_index",
                line_number,
                MISSING_TERRAIN_LAYER_INDEX,
            )?,
            selected_texture_repetition: parse_f32_field(
                &row,
                selected_texture_repetition,
                "selected_texture_repetition",
                line_number,
            )?,
            primary_texture_id: parse_optional_u32_field(
                &row,
                primary_texture_id,
                "primary_texture_id",
                line_number,
                MISSING_TEXTURE_ID,
            )?,
            primary_layer_index: parse_optional_u32_field(
                &row,
                primary_layer_index,
                "primary_layer_index",
                line_number,
                MISSING_TERRAIN_LAYER_INDEX,
            )?,
            layer_class: {
                let name = row.get(layer_class).unwrap_or_default();
                TerrainLayerClass::from_name(name).ok_or_else(|| {
                    eyre::eyre!("line {line_number}: unknown layer_class {name:?}")
                })?
            },
            selected_layer_role: match row.get(selected_layer_role).unwrap_or_default() {
                "" => None,
                name => Some(TerrainLayerRole::from_name(name).ok_or_else(|| {
                    eyre::eyre!("line {line_number}: unknown selected_layer_role {name:?}")
                })?),
            },
        });
    }
    records.sort_by_key(|record| {
        (
            record.alias_slot_id,
            record.material_id,
            record.alias_count_index,
        )
    });
    Ok(records)
}

/// Checks imported provenance rows against the package's own: a row per layer of each alias. The rows of an alias stay
/// as many as they were, each layer once, and a texture and its canonical slot, which holds a tile, name each other.
fn validate_tex_land_ec_terrain_provenance(
    slots: &[TexLandEcSlotRecord],
    current_records: &[TexLandEcTerrainProvenanceRecord],
    records: &[TexLandEcTerrainProvenanceRecord],
) -> eyre::Result<()> {
    if records.len() != current_records.len() {
        eyre::bail!(
            "tex_land_ec terrain provenance row count changed from {} to {}. \
            Adding or removing provenance rows is not allowed.",
            current_records.len(),
            records.len()
        );
    }

    let alias_of = |record: &TexLandEcTerrainProvenanceRecord| {
        (record.material_id, record.alias_slot_id, record.alias_count_index)
    };
    let sorted_aliases = |records: &[TexLandEcTerrainProvenanceRecord]| {
        let mut aliases = records.iter().map(alias_of).collect::<Vec<_>>();
        aliases.sort_unstable();
        aliases
    };
    if sorted_aliases(current_records) != sorted_aliases(records) {
        eyre::bail!("tex_land_ec terrain provenance CSV must keep the rows of every material/alias");
    }

    let slot_count = slots.len() as u32;
    let mut layers = HashSet::new();
    let mut slot_by_texture = HashMap::new();
    let mut texture_by_slot = HashMap::new();
    for record in records {
        let TexLandEcTerrainProvenanceRecord { alias_slot_id, canonical_slot_id, selected_texture_id, .. } = *record;
        if alias_slot_id >= slot_count {
            eyre::bail!("alias_slot_id {alias_slot_id} is outside tex_land_ec slot table size {slot_count}");
        }
        let layer = record.selected_layer_index;
        if layer != MISSING_TERRAIN_LAYER_INDEX && !layers.insert((alias_of(record), layer)) {
            eyre::bail!(
                "duplicate tex_land_ec provenance row for material_id={}, alias_slot_id={alias_slot_id}, \
                alias_count_index={}, selected_layer_index={layer}",
                record.material_id,
                record.alias_count_index
            );
        }

        if selected_texture_id == MISSING_TEXTURE_ID {
            if canonical_slot_id != MISSING_SLOT_ID {
                eyre::bail!("alias_slot_id {alias_slot_id} sets canonical_slot_id without selected_texture_id");
            }
            continue;
        }
        if canonical_slot_id == MISSING_SLOT_ID {
            eyre::bail!("alias_slot_id {alias_slot_id} must set canonical_slot_id when selected_texture_id is present");
        }
        if !slots.get(canonical_slot_id as usize).is_some_and(|slot| slot.is_present()) {
            eyre::bail!("canonical_slot_id {canonical_slot_id} of alias_slot_id {alias_slot_id} holds no tile");
        }
        if *slot_by_texture.entry(selected_texture_id).or_insert(canonical_slot_id) != canonical_slot_id
            || *texture_by_slot.entry(canonical_slot_id).or_insert(selected_texture_id) != selected_texture_id
        {
            eyre::bail!(
                "alias_slot_id {alias_slot_id} pairs selected_texture_id {selected_texture_id} with canonical_slot_id \
                {canonical_slot_id}, and another row pairs one of them differently"
            );
        }
    }

    Ok(())
}

fn package_file_fingerprints(package: &UddpReader) -> eyre::Result<BTreeMap<String, u64>> {
    let mut result = BTreeMap::new();
    for record in package.records() {
        let key = file_key_name(record.key, package.lookup_mode());
        let bytes = match record.key {
            FileKey::PathHash(hash) => package.read_file_by_path_hash(hash)?,
            FileKey::Id(id) => match package.lookup_mode() {
                LookupMode::DenseId => package.read_file_by_dense_id(id)?,
                LookupMode::SparseId => package.read_file_by_sparse_id(id)?,
                LookupMode::VirtualPathHash => {
                    unreachable!("path hash packages must use path-hash keys")
                }
            },
        };
        result.insert(key, fingerprint_bytes(&bytes));
    }
    Ok(result)
}

fn file_key_name(key: FileKey, lookup_mode: LookupMode) -> String {
    match key {
        FileKey::PathHash(hash) => format!("path_hash:{hash:016x}"),
        FileKey::Id(id) => match lookup_mode {
            LookupMode::DenseId => format!("dense_id:{id}"),
            LookupMode::SparseId => format!("sparse_id:{id}"),
            LookupMode::VirtualPathHash => {
                unreachable!("path hash packages must use path-hash keys")
            }
        },
    }
}

fn fingerprint_bytes(bytes: &[u8]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

fn terrain_record_key(record: TexLandEcTerrainProvenanceRecord) -> String {
    let values = terrain_provenance_values(&record);
    let fields = TERRAIN_PROVENANCE_COLUMNS.iter().zip(values).map(|(column, value)| format!("{column}={value}"));
    fields.collect::<Vec<_>>().join("|")
}

fn slot_row_key(row: AtlasSlotCsvRow) -> String {
    format!(
        "art_id={}|kind={}|page_index={}|page_tile_index={}|x={}|y={}|width={}|height={}",
        row.art_id,
        row.kind.as_str(),
        row.page_index,
        row.page_tile_index,
        row.x,
        row.y,
        row.width,
        row.height,
    )
}

fn write_set_diff<T>(
    output: &mut String,
    label: &str,
    left: &BTreeSet<T>,
    right: &BTreeSet<T>,
) -> eyre::Result<()>
where
    T: Ord + std::fmt::Display,
{
    let only_left = left.difference(right).collect::<Vec<_>>();
    let only_right = right.difference(left).collect::<Vec<_>>();
    writeln!(
        output,
        "{}: left_only={}, right_only={}",
        label,
        only_left.len(),
        only_right.len()
    )?;
    for value in only_left.iter().take(20) {
        writeln!(output, "  - {}", value)?;
    }
    for value in only_right.iter().take(20) {
        writeln!(output, "  + {}", value)?;
    }
    Ok(())
}

fn write_map_diff(
    output: &mut String,
    label: &str,
    left: &BTreeMap<String, u64>,
    right: &BTreeMap<String, u64>,
) -> eyre::Result<()> {
    let left_keys = left.keys().cloned().collect::<BTreeSet<_>>();
    let right_keys = right.keys().cloned().collect::<BTreeSet<_>>();
    let mut changed = Vec::new();
    for key in left_keys.intersection(&right_keys) {
        if left.get(key) != right.get(key) {
            changed.push(key.clone());
        }
    }

    writeln!(
        output,
        "{}: added={}, removed={}, changed={}",
        label,
        right_keys.difference(&left_keys).count(),
        left_keys.difference(&right_keys).count(),
        changed.len()
    )?;
    for key in changed.iter().take(20) {
        writeln!(output, "  * {}", key)?;
    }
    for key in left_keys.difference(&right_keys).take(20) {
        writeln!(output, "  - {}", key)?;
    }
    for key in right_keys.difference(&left_keys).take(20) {
        writeln!(output, "  + {}", key)?;
    }
    Ok(())
}

fn csv_header_index(headers: &StringRecord, name: &str) -> eyre::Result<usize> {
    headers
        .iter()
        .position(|header| header == name)
        .ok_or_else(|| eyre::eyre!("missing CSV header '{name}'"))
}

fn parse_u32_field(
    row: &StringRecord,
    index: usize,
    field_name: &str,
    line_number: usize,
) -> eyre::Result<u32> {
    row.get(index)
        .ok_or_else(|| eyre::eyre!("CSV line {line_number} missing field '{field_name}'"))?
        .parse::<u32>()
        .map_err(|error| eyre::eyre!("CSV line {line_number} has invalid {field_name}: {error}"))
}

fn parse_u16_field(
    row: &StringRecord,
    index: usize,
    field_name: &str,
    line_number: usize,
) -> eyre::Result<u16> {
    row.get(index)
        .ok_or_else(|| eyre::eyre!("CSV line {line_number} missing field '{field_name}'"))?
        .parse::<u16>()
        .map_err(|error| eyre::eyre!("CSV line {line_number} has invalid {field_name}: {error}"))
}

fn parse_f32_field(
    row: &StringRecord,
    index: usize,
    field_name: &str,
    line_number: usize,
) -> eyre::Result<f32> {
    row.get(index)
        .ok_or_else(|| eyre::eyre!("CSV line {line_number} missing field '{field_name}'"))?
        .parse::<f32>()
        .map_err(|error| eyre::eyre!("CSV line {line_number} has invalid {field_name}: {error}"))
}

fn parse_i32_field(
    row: &StringRecord,
    index: usize,
    field_name: &str,
    line_number: usize,
) -> eyre::Result<i32> {
    row.get(index)
        .ok_or_else(|| eyre::eyre!("CSV line {line_number} missing field '{field_name}'"))?
        .parse::<i32>()
        .map_err(|error| eyre::eyre!("CSV line {line_number} has invalid {field_name}: {error}"))
}

fn parse_u64_field(
    row: &StringRecord,
    index: usize,
    field_name: &str,
    line_number: usize,
) -> eyre::Result<u64> {
    row.get(index)
        .ok_or_else(|| eyre::eyre!("CSV line {line_number} missing field '{field_name}'"))?
        .parse::<u64>()
        .map_err(|error| eyre::eyre!("CSV line {line_number} has invalid {field_name}: {error}"))
}

fn parse_optional_u32_field(
    row: &StringRecord,
    index: usize,
    field_name: &str,
    line_number: usize,
    missing: u32,
) -> eyre::Result<u32> {
    let value = row
        .get(index)
        .ok_or_else(|| eyre::eyre!("CSV line {line_number} missing field '{field_name}'"))?;
    if value.is_empty() {
        Ok(missing)
    } else {
        value.parse::<u32>().map_err(|error| {
            eyre::eyre!("CSV line {line_number} has invalid {field_name}: {error}")
        })
    }
}

fn optional_u32_string(value: u32, missing: u32) -> String {
    if value == missing {
        String::new()
    } else {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use udd_assets::tex_art_ec::{PAGE_MANIFEST_ENTRY_PATH, SPRITE_GEOMETRY_ENTRY_PATH};
    use udd_assets::tex_land_ec::SLOT_FLAG_PRESENT;
    use udd_container::{AddFileRequest, CompressionFlag, DataType, UddpBuilder};
    use udd_conv::bc7::{DEFAULT_BC7_RDO_LAMBDA, DEFAULT_BC7_RDO_LOOKBACK_BLOCKS};
    use udd_conv::tex_art_ec::{
        pack_tiles_into_pages, serialize_page_manifest, serialize_slot_manifest, ArtTileKind, DecodedArtTile,
        TexArtEcAtlasOptions,
    };
    use udd_conv::upscale::UpscaleFilter;

    fn temp_csv_path(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system time is after unix epoch")
            .as_nanos();
        std::env::temp_dir().join(format!("uddtool_diff_{}_{}.csv", name, nanos))
    }

    #[test]
    fn hash_path_report_formats_virtual_path_hash() {
        let report = hash_path_report("build/tex_art_cc/slots.bin");

        assert!(report.contains("build/tex_art_cc/slots.bin"));
        assert!(report.contains("0x"));
    }

    /// Of a package without a CSV, the refusal says what it is and which packages have one; of one that has a CSV but
    /// doesn't open, it gives the reader's reason.
    #[test]
    fn a_package_without_a_csv_is_refused_by_name() {
        let dir = temp_csv_path("no_csv").with_extension("");
        std::fs::create_dir(&dir).expect("create the test's folder");
        let empty = UddpBuilder::new(LookupMode::VirtualPathHash).build().expect("an empty package");
        let write = |name: &str| {
            let path = dir.join(name);
            std::fs::write(&path, &empty).expect("write the package");
            path
        };
        let tilemeta = write("tilemeta.uddp");
        let art = write("tex_art_ec.uddp");
        let export = export_csv_auto(&tilemeta, None).expect_err("no CSV").to_string();
        let import = import_slots_csv_auto(&tilemeta, Path::new("unread.csv"), None).expect_err("no CSV").to_string();
        let damaged = format!("{:#}", export_csv_auto(&art, None).expect_err("no slots"));
        let reader = format!("{:#}", TexArtEcPackage::load(&art).err().expect("no slots"));
        std::fs::remove_dir_all(&dir).ok();

        assert!(export.ends_with("is a tilemeta package: only tex_art_cc, tex_art_ec and tex_land_ec packages have a \
            CSV export"), "{export}");
        assert!(import.ends_with("packages have a CSV import"), "{import}");
        assert!(damaged.ends_with(&reader), "{damaged}");
    }

    /// A package's own slot CSV goes back into it, and the written package opens, in either page format.
    #[test]
    fn an_exported_slot_csv_imports_into_a_package_that_opens() {
        const ATLAS_SIDE: u32 = 64;
        const TILE_SIDE: u16 = 8;
        const RGBA_BYTES: usize = 4;
        const SPRITE_GEOMETRY: &str = r#"{"0":{"texture_id":1,"descriptor":{"source_tile_id":0,"world_art_scale":1.0,
            "legacy_art_scale":1.0,"world_window":[0,0,8,8,0,0],"legacy_window":[0,0,8,8,0,0]}}}"#;
        let dir = temp_csv_path("slot_round_trip").with_extension("");
        std::fs::create_dir(&dir).expect("create the test's folder");
        let (csv, imported) = (dir.join("slots.csv"), dir.join("imported.uddp"));
        for pixel_format in [PagePixelFormat::Rgba8888, PagePixelFormat::Bc7] {
            let options = TexArtEcAtlasOptions {
                atlas_width: ATLAS_SIDE,
                atlas_height: ATLAS_SIDE,
                gutter: 1,
                compression: CompressionFlag::None,
                upscale: UpscaleFilter::default(),
                upscale_passes: Vec::new(),
                upscale_profile: None,
                pixel_format,
                bc7_rdo_lambda: DEFAULT_BC7_RDO_LAMBDA,
                bc7_rdo_lookback_blocks: DEFAULT_BC7_RDO_LOOKBACK_BLOCKS,
            };
            let tile = DecodedArtTile {
                art_id: 0,
                kind: ArtTileKind::Static,
                width: TILE_SIDE,
                height: TILE_SIDE,
                upscale_factor: 1,
                upscale_algorithm: 0,
                draw_offset_x: 0,
                draw_offset_y: 0,
                rgba: vec![u8::MAX; usize::from(TILE_SIDE) * usize::from(TILE_SIDE) * RGBA_BYTES],
            };
            let (pages, slots) = pack_tiles_into_pages(vec![tile], 1, &options, &|_| {}).expect("pack the tile");
            let page_manifest = serialize_page_manifest(&pages, &options).expect("page manifest");
            let slot_manifest = serialize_slot_manifest(&slots, &options).expect("slot manifest");
            let entries = [
                (PAGE_MANIFEST_ENTRY_PATH, page_manifest),
                (TEX_ART_EC_SLOT_MANIFEST_ENTRY_PATH, slot_manifest),
                (SPRITE_GEOMETRY_ENTRY_PATH, SPRITE_GEOMETRY.as_bytes().to_vec()),
            ];
            let mut builder = UddpBuilder::new(LookupMode::VirtualPathHash);
            for (virtual_path, data) in &entries {
                builder
                    .add_file(AddFileRequest {
                        data_type: DataType::Metadata as u8,
                        compression: CompressionFlag::None,
                        width: 0,
                        height: 0,
                        virtual_path: Some(virtual_path),
                        path_hash64: None,
                        id: None,
                        data,
                    })
                    .expect("add a manifest");
            }
            let package = dir.join("tex_art_ec.uddp");
            std::fs::write(&package, builder.build().expect("build the package")).expect("write the package");

            export_csv_auto(&package, Some(&csv)).expect("export");
            import_slots_csv_auto(&package, &csv, Some(&imported)).expect("import");
            let reopened = TexArtEcPackage::load(&imported).expect("the written package opens");
            assert_eq!(reopened.slots(), slots, "{pixel_format:?}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The provenance has a row per layer of an alias, whose textures lie in slots of their own.
    #[test]
    fn terrain_provenance_takes_its_own_rows_back_and_refuses_broken_ones() {
        const FIRST_LAYER_SLOT: u32 = 2;
        const SLOT_COUNT: u32 = 5;
        const EMPTY_SLOT: u32 = 1;
        let slots = (0..SLOT_COUNT)
            .map(|art_id| TexLandEcSlotRecord {
                art_id,
                page_index: 0,
                page_tile_index: 0,
                flags: if art_id == EMPTY_SLOT { 0 } else { SLOT_FLAG_PRESENT },
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            })
            .collect::<Vec<_>>();
        let row = |material_id: u32, layer: u32| TexLandEcTerrainProvenanceRecord {
            material_id,
            selected_texture_id: 2_000_000 + layer,
            canonical_slot_id: FIRST_LAYER_SLOT + layer,
            selected_layer_index: layer,
            ..Default::default()
        };
        let current = vec![row(3, 0), row(3, 1), row(3, 2), row(4, 1)];

        let csv = temp_csv_path("provenance_round_trip");
        write_tex_land_ec_terrain_provenance_csv(&csv, &current).expect("write the CSV");
        let imported = read_tex_land_ec_terrain_provenance_csv(&csv).expect("read the CSV");
        std::fs::remove_file(&csv).ok();
        assert_eq!(imported, current);
        validate_tex_land_ec_terrain_provenance(&slots, &current, &imported).expect("a package takes its own rows");

        let refusal = |change: &dyn Fn(&mut Vec<TexLandEcTerrainProvenanceRecord>)| {
            let mut records = current.clone();
            change(&mut records);
            validate_tex_land_ec_terrain_provenance(&slots, &current, &records).expect_err("broken rows").to_string()
        };
        for (error, expected) in [
            (refusal(&|rows| rows.truncate(3)), "row count changed from 4 to 3"),
            (refusal(&|rows| rows[3].material_id = 3), "must keep the rows of every material/alias"),
            (refusal(&|rows| rows[1] = rows[0]), "duplicate tex_land_ec provenance row"),
            (refusal(&|rows| rows[0].canonical_slot_id = EMPTY_SLOT), "holds no tile"),
            (refusal(&|rows| rows[0].canonical_slot_id = MISSING_SLOT_ID), "must set canonical_slot_id"),
            (refusal(&|rows| rows[3].canonical_slot_id = FIRST_LAYER_SLOT), "pairs one of them differently"),
        ] {
            assert!(error.contains(expected), "{error}");
        }
    }

    #[test]
    fn a_terrain_provenance_diff_compares_every_column() {
        let row = TexLandEcTerrainProvenanceRecord { selected_texture_repetition: 1.0, ..Default::default() };
        let edited = TexLandEcTerrainProvenanceRecord { selected_texture_repetition: 2.0, ..row };
        let (left, right) = (temp_csv_path("left_provenance"), temp_csv_path("right_provenance"));
        write_tex_land_ec_terrain_provenance_csv(&left, &[row]).expect("write left csv");
        write_tex_land_ec_terrain_provenance_csv(&right, &[edited]).expect("write right csv");
        let report = diff_paths_report(&left, &right, DiffKind::Auto).expect("diff provenance");
        std::fs::remove_file(&left).ok();
        std::fs::remove_file(&right).ok();

        assert!(report.contains("terrain provenance rows: left_only=1, right_only=1"), "{report}");
        assert!(report.contains("|selected_texture_repetition=2|"), "{report}");
    }

    #[test]
    fn diff_paths_report_returns_slot_csv_output() {
        let left = temp_csv_path("left_slots");
        let right = temp_csv_path("right_slots");
        std::fs::write(
            &left,
            "art_id,kind,page_index,page_tile_index,x,y,width,height\n1,land,0,0,0,0,44,44\n",
        )
        .expect("write left csv");
        std::fs::write(
            &right,
            "art_id,kind,page_index,page_tile_index,x,y,width,height\n2,land,0,0,0,0,44,44\n",
        )
        .expect("write right csv");

        let report = diff_paths_report(&left, &right, DiffKind::Slots).expect("diff slots");
        let _ = std::fs::remove_file(&left);
        let _ = std::fs::remove_file(&right);

        assert!(report.contains("atlas slot rows: left_only=1, right_only=1"));
        assert!(report.contains("  - art_id=1|kind=land|page_index=0|page_tile_index=0|x=0|y=0|width=44|height=44"));
        assert!(report.contains("  + art_id=2|kind=land|page_index=0|page_tile_index=0|x=0|y=0|width=44|height=44"));
    }
}
