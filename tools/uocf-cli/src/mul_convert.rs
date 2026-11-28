use std::path::{Path, PathBuf};

use clap::Subcommand;
use color_eyre::eyre::{self, WrapErr};
use log::{info, error};
use uocf::classic::map::MapSizeCells;
use uocf::classic::map_write::ClassicMapBlocks;
use uocf::classic::multi_write::{MULTI_DATA_FILE, MULTI_INDEX_FILES};
use uocf::classic::target_client::TargetClient;
use uocf::enhanced::multis::MULTI_COLLECTION_UOP_NAME;
use uocf::uop_container::package::UopPackage;
use uocf::utils::output_file::{refuse_same_file, write_through_temp};
use uocf::utils::path::find_file_ignoring_case;
use crate::legacy_mul::{FileType, LegacyMulFileConverter, multis};
use multis::{HOUSING_FILE, MultiLayout};

/// The Classic map indices and editions converted.
const MAP_INDICES: std::ops::RangeInclusive<u32> = 0..=5;
const MAP_EDITION_SUFFIXES: [&str; 2] = ["", "x"];
const INDEXED_ASSETS: [(&str, &str, &str, FileType); 3] = [
    ("artLegacyMUL.uop", "art.mul", "artidx.mul", FileType::ArtLegacyMul),
    ("gumpartLegacyMUL.uop", "gumpart.mul", "gumpidx.mul", FileType::GumpartLegacyMul),
    ("soundLegacyMUL.uop", "sound.mul", "soundidx.mul", FileType::SoundLegacyMul),
];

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
        multi_layout: Option<MultiLayout>,
    },
}

/// The size of map `map_index` in the size table of the client in `dir`, when there is one.
fn client_map_size(dir: &Path, map_index: u32) -> Option<MapSizeCells> {
    TargetClient::open(dir).ok().and_then(|client| client.facet_size(map_index).ok())
}

fn extract_map(uop: &Path, mul: &Path, map_index: u32, size: Option<MapSizeCells>) -> eyre::Result<()> {
    let map = ClassicMapBlocks::read_uop(uop, map_index, size)?;
    map.write_mul(mul)?;
    let size = map.size_cells();
    info!("{} -> {} ({}x{})", uop.display(), mul.display(), size.width, size.height);
    Ok(())
}

fn pack_map(mul: &Path, uop: &Path, map_index: u32, size: Option<MapSizeCells>, template: Option<&Path>) -> eyre::Result<()> {
    let map = ClassicMapBlocks::read_mul(mul, map_index, size)?;
    let template = load_template(template, uop)?;
    let kept = template.is_some();
    let report = map.write_uop(uop, map_index, template)?;
    let size = map.size_cells();
    info!(
        "{} -> {} ({}x{}; {} entries written, {} unchanged, {} removed{})",
        mul.display(),
        uop.display(),
        size.width,
        size.height,
        report.written,
        report.unchanged,
        report.removed,
        if kept { ", template layout kept" } else { "" }
    );
    Ok(())
}

fn load_template(template: Option<&Path>, output: &Path) -> eyre::Result<Option<UopPackage>> {
    template.filter(|path| path.is_file()).map(|path| {
        refuse_same_file([path], output, "UOP template")?;
        UopPackage::load(path).wrap_err_with(|| format!("load {}", path.display()))
    }).transpose()
}

fn template_path(dir: Option<&Path>, name: &str) -> Option<PathBuf> {
    dir.and_then(|dir| find_file_ignoring_case(dir, name))
}

fn output_folder<'a>(input: &'a Path, output: Option<&'a Path>) -> eyre::Result<&'a Path> {
    eyre::ensure!(input.is_dir(), "Directory '{}' does not exist", input.display());
    let output = output.unwrap_or(input);
    std::fs::create_dir_all(output).wrap_err_with(|| format!("create {}", output.display()))?;
    Ok(output)
}

pub fn run(cmd: MulConvertCmd) -> eyre::Result<()> {
    let mut total = 0;
    let mut failed = 0;
    let mut report = |input: &Path, result: eyre::Result<()>| {
        total += 1;
        match result {
            Ok(()) => info!("Converted {}", input.display()),
            Err(error) => {
                failed += 1;
                error!("Error converting {}: {error:#}", input.display());
            }
        }
    };

    match cmd {
        MulConvertCmd::Extract { path, output_dir } => {
            let output = output_folder(&path, output_dir.as_deref())?;
            for (uop_name, mul_name, idx_name, file_type) in INDEXED_ASSETS {
                let Some(uop) = find_file_ignoring_case(&path, uop_name) else { continue };
                let mul = output.join(mul_name);
                let index = output.join(idx_name);
                report(&uop, write_through_temp(&mul, |mul_temp| {
                    write_through_temp(&index, |idx_temp| {
                        Ok(LegacyMulFileConverter::from_uop(&uop, mul_temp, Some(idx_temp), file_type)?)
                    })
                }));
            }
            if let Some(uop) = find_file_ignoring_case(&path, MULTI_COLLECTION_UOP_NAME) {
                report(&uop, multis::extract(
                    &uop,
                    &output.join(MULTI_DATA_FILE),
                    &output.join(MULTI_INDEX_FILES[1]),
                    &output.join(HOUSING_FILE),
                ));
            }
            for map_index in MAP_INDICES {
                for x in MAP_EDITION_SUFFIXES {
                    let name = format!("map{map_index}{x}LegacyMUL.uop");
                    let Some(uop) = find_file_ignoring_case(&path, &name) else { continue };
                    let mul = output.join(format!("map{map_index}{x}.mul"));
                    report(&uop, extract_map(&uop, &mul, map_index, client_map_size(&path, map_index)));
                }
            }
        }
        MulConvertCmd::Pack { path, output_dir, uop_template_dir, multi_layout } => {
            let template_dir = uop_template_dir.as_deref();
            if let Some(dir) = template_dir {
                eyre::ensure!(dir.is_dir(), "UOP template directory '{}' does not exist", dir.display());
            }
            let output = output_folder(&path, output_dir.as_deref())?;
            for (uop_name, mul_name, idx_name, file_type) in INDEXED_ASSETS {
                let Some((mul, index)) = find_mul_pair(&path, mul_name, &[idx_name]) else { continue };
                let uop = output.join(uop_name);
                let result = (|| {
                    let template = if file_type == FileType::GumpartLegacyMul {
                        load_template(template_path(template_dir, uop_name).as_deref(), &uop)?
                    } else {
                        None
                    };
                    write_through_temp(&uop, |temp| {
                        Ok(LegacyMulFileConverter::to_uop(&mul, Some(&index), temp, file_type, template.as_ref())?)
                    })
                })();
                report(&mul, result);
            }
            if let Some((mul, index)) = find_mul_pair(&path, MULTI_DATA_FILE, &MULTI_INDEX_FILES) {
                let uop = output.join(MULTI_COLLECTION_UOP_NAME);
                let result = (|| {
                    let template = load_template(template_path(template_dir, MULTI_COLLECTION_UOP_NAME).as_deref(), &uop)?;
                    let housing = find_file_ignoring_case(&path, HOUSING_FILE).unwrap_or_else(|| path.join(HOUSING_FILE));
                    multis::pack(&mul, &index, &uop, &housing, multi_layout, template)
                })();
                report(&mul, result);
            }
            for map_index in MAP_INDICES {
                for x in MAP_EDITION_SUFFIXES {
                    let Some(mul) = find_file_ignoring_case(&path, &format!("map{map_index}{x}.mul")) else { continue };
                    let name = format!("map{map_index}{x}LegacyMUL.uop");
                    let template = template_path(template_dir, &name);
                    let size = client_map_size(&path, map_index);
                    report(&mul, pack_map(&mul, &output.join(&name), map_index, size, template.as_deref()));
                }
            }
        }
    }

    eyre::ensure!(total != 0, "No supported source files found");
    eyre::ensure!(failed == 0, "{failed} of {total} actions failed");
    info!("All {total} actions completed successfully.");
    Ok(())
}

fn find_mul_pair(dir: &Path, mul: &str, index_names: &[&str]) -> Option<(PathBuf, PathBuf)> {
    let mul_path = find_file_ignoring_case(dir, mul);
    let index_path = index_names.iter().find_map(|name| find_file_ignoring_case(dir, name));
    if mul_path.is_none() && index_path.is_none() {
        return None;
    }
    Some((
        mul_path.unwrap_or_else(|| dir.join(mul)),
        index_path.unwrap_or_else(|| dir.join(index_names[0])),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A map of three UOP entries: two whole ones and a partial last one (the trailing block appended to it).
    const SIZE: MapSizeCells = MapSizeCells { width: 8 * 144, height: 8 * 64 };
    const MAP_INDEX: u32 = 2;
    const EDITED: (u32, u32, u16, i8) = (1000, 300, 0x77, -9);

    #[test]
    fn maps_pack_and_extract_back_and_keep_a_template_layout() {
        let dir = std::env::temp_dir().join(format!("uocf_cli_mul_convert_maps_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut map = ClassicMapBlocks::new(SIZE).unwrap();
        let (x, y, land, z) = EDITED;
        map.set_cell(x, y, land, z).unwrap();
        let (mul, uop, again, repacked) =
            (dir.join("map2.mul"), dir.join("map2LegacyMUL.uop"), dir.join("again.mul"), dir.join("repacked.uop"));
        map.write_mul(&mul).unwrap();
        pack_map(&mul, &uop, MAP_INDEX, Some(SIZE), None).unwrap();
        extract_map(&uop, &again, MAP_INDEX, Some(SIZE)).unwrap();
        assert_eq!(std::fs::read(&again).unwrap(), std::fs::read(&mul).unwrap());
        pack_map(&again, &repacked, MAP_INDEX, Some(SIZE), Some(&uop)).unwrap();
        assert_eq!(std::fs::read(&repacked).unwrap(), std::fs::read(&uop).unwrap());
        assert!(pack_map(&again, &uop, MAP_INDEX, Some(SIZE), Some(&uop)).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
