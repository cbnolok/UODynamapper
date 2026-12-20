//! Plan and execute whole-file conversions between Classic MUL/IDX and UOP assets.

mod legacy_mul;

use std::fs;
use std::path::{Path, PathBuf};

use color_eyre::eyre::{self, WrapErr};
use log::info;

use crate::classic::map::MapSizeCells;
use crate::classic::map_write::ClassicMapBlocks;
use crate::classic::multi_write::{MULTI_DATA_FILE, MULTI_INDEX_FILES};
use crate::classic::target_client::TargetClient;
use crate::enhanced::multis::MULTI_COLLECTION_UOP_NAME;
use crate::uop_container::package::UopPackage;
use crate::utils::output_file::{refuse_same_file, write_through_temp};
use crate::utils::path::find_file_ignoring_case;

use legacy_mul::{FileType, LegacyMulFileConverter, multis};
use multis::HOUSING_FILE;

pub use multis::MultiLayout;

/// The Classic map indices and editions converted.
const MAP_INDICES: std::ops::RangeInclusive<u32> = 0..=5;
const MAP_EDITION_SUFFIXES: [&str; 2] = ["", "x"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// UOP to MUL and the companion files.
    Extract,
    /// MUL and the companion files to UOP.
    Pack,
}

#[derive(Clone, Copy, Debug)]
enum AssetKind {
    Indexed(FileType),
    Multis,
    Map(u32),
}

struct Asset<'a> {
    label: &'a str,
    uop: &'a str,
    mul: &'a str,
    indexes: &'a [&'a str],
    kind: AssetKind,
}

const INDEXED_ASSETS: [Asset<'static>; 4] = [
    Asset { label: "Art", uop: "artLegacyMUL.uop", mul: "art.mul", indexes: &["artidx.mul"],
        kind: AssetKind::Indexed(FileType::ArtLegacyMul) },
    Asset { label: "Gumps", uop: "gumpartLegacyMUL.uop", mul: "gumpart.mul", indexes: &["gumpidx.mul"],
        kind: AssetKind::Indexed(FileType::GumpartLegacyMul) },
    Asset { label: "Sound", uop: "soundLegacyMUL.uop", mul: "sound.mul", indexes: &["soundidx.mul"],
        kind: AssetKind::Indexed(FileType::SoundLegacyMul) },
    Asset { label: "Multis", uop: MULTI_COLLECTION_UOP_NAME, mul: MULTI_DATA_FILE, indexes: &MULTI_INDEX_FILES,
        kind: AssetKind::Multis },
];

#[derive(Debug)]
pub struct ConversionPlan {
    /// One job per detected asset or map edition, including incomplete MUL pairs.
    pub jobs: Vec<ConversionJob>,
}

impl ConversionPlan {
    /// Detects files and resolves their companion paths without opening packages or creating the output folder.
    pub fn detect(
        source: &Path,
        output: &Path,
        direction: Direction,
        template_dir: Option<&Path>,
        multi_layout: Option<MultiLayout>,
    ) -> eyre::Result<Self> {
        eyre::ensure!(source.is_dir(), "Directory '{}' does not exist", source.display());
        if let Some(dir) = template_dir {
            eyre::ensure!(dir.is_dir(), "UOP template directory '{}' does not exist", dir.display());
        }
        eyre::ensure!(!output.exists() || output.is_dir(), "Output '{}' is not a directory", output.display());

        let mut jobs = Vec::new();
        let mut detect = |asset: &Asset<'_>| {
            jobs.extend(asset.detect(source, output, direction, template_dir, multi_layout));
        };
        for asset in &INDEXED_ASSETS {
            detect(asset);
        }
        for map_index in MAP_INDICES {
            for suffix in MAP_EDITION_SUFFIXES {
                detect(&Asset {
                    label: &format!("Map {map_index}{suffix}"),
                    uop: &format!("map{map_index}{suffix}LegacyMUL.uop"),
                    mul: &format!("map{map_index}{suffix}.mul"),
                    indexes: &[],
                    kind: AssetKind::Map(map_index),
                });
            }
        }
        Ok(Self { jobs })
    }
}

#[derive(Clone, Debug)]
pub struct ConversionJob {
    pub label: String,
    pub inputs: Vec<PathBuf>,
    pub outputs: Vec<PathBuf>,
    pub blocked: Option<String>,
    operation: Operation,
}

#[derive(Clone, Debug)]
struct Operation {
    kind: AssetKind,
    direction: Direction,
    source: PathBuf,
    output: PathBuf,
    uop: PathBuf,
    mul: PathBuf,
    index: Option<PathBuf>,
    housing: Option<PathBuf>,
    template: Option<PathBuf>,
    multi_layout: Option<MultiLayout>,
}

impl Asset<'_> {
    fn detect(
        &self,
        source: &Path,
        output: &Path,
        direction: Direction,
        template_dir: Option<&Path>,
        multi_layout: Option<MultiLayout>,
    ) -> Option<ConversionJob> {
        let mut missing = Vec::new();
        let is_multi = matches!(self.kind, AssetKind::Multis);
        let (uop, mul, index, housing, template) = match direction {
            Direction::Extract => {
                let uop = find_file_ignoring_case(source, self.uop)?;
                // Older readers expect the multiidx.mul spelling on extraction.
                let index = self.indexes.last().map(|name| output.join(name));
                let housing = is_multi.then(|| output.join(HOUSING_FILE));
                (uop, output.join(self.mul), index, housing, None)
            }
            Direction::Pack => {
                let mul = find_file_ignoring_case(source, self.mul);
                let index = self.indexes.iter().find_map(|name| find_file_ignoring_case(source, name));
                if mul.is_none() && index.is_none() {
                    return None;
                }
                let mul = mul.unwrap_or_else(|| {
                    missing.push(self.mul);
                    source.join(self.mul)
                });
                let index = self.indexes.first().map(|first| index.unwrap_or_else(|| {
                    missing.push(first);
                    source.join(first)
                }));
                let housing = is_multi.then(|| find_file_ignoring_case(source, HOUSING_FILE)
                    .unwrap_or_else(|| source.join(HOUSING_FILE)));
                let uses_template = !matches!(self.kind, AssetKind::Indexed(FileType::ArtLegacyMul | FileType::SoundLegacyMul));
                let template = if uses_template {
                    template_dir.and_then(|dir| find_file_ignoring_case(dir, self.uop))
                } else {
                    None
                };
                (output.join(self.uop), mul, index, housing, template)
            }
        };
        let operation = Operation {
            kind: self.kind, direction, source: source.to_path_buf(), output: output.to_path_buf(),
            uop, mul, index, housing, template, multi_layout,
        };
        let inputs = operation.inputs().into_iter().map(Path::to_path_buf).collect();
        let outputs = operation.outputs().into_iter().map(Path::to_path_buf).collect();
        let blocked = if missing.is_empty() {
            operation.validate_outputs().err().map(|error| error.to_string())
        } else {
            Some(format!("Missing {}", missing.join(" and ")))
        };
        Some(ConversionJob { label: self.label.to_string(), inputs, outputs, blocked, operation })
    }
}

impl ConversionJob {
    /// Whether the path is written only when the source package includes it.
    pub fn is_optional_output(&self, path: &Path) -> bool {
        self.operation.direction == Direction::Extract && self.operation.housing.as_deref() == Some(path)
    }

    /// Converts this asset and its companions. A failed job does not stop other jobs in the plan.
    pub fn run(&self) -> eyre::Result<()> {
        if let Some(reason) = &self.blocked {
            eyre::bail!("{reason}");
        }
        self.operation.validate_outputs()?;
        fs::create_dir_all(&self.operation.output)
            .wrap_err_with(|| format!("create {}", self.operation.output.display()))?;
        self.operation.run()
    }
}

impl Operation {
    fn inputs(&self) -> Vec<&Path> {
        match self.direction {
            Direction::Extract => vec![&self.uop],
            Direction::Pack => {
                let mut paths = vec![self.mul.as_path()];
                paths.extend(self.index.as_deref());
                paths.extend(self.housing.as_deref().filter(|path| path.is_file()));
                paths.extend(self.template.as_deref());
                paths
            }
        }
    }

    fn outputs(&self) -> Vec<&Path> {
        match self.direction {
            Direction::Extract => {
                let mut paths = vec![self.mul.as_path()];
                paths.extend(self.index.as_deref());
                paths.extend(self.housing.as_deref());
                paths
            }
            Direction::Pack => vec![&self.uop],
        }
    }

    fn validate_outputs(&self) -> eyre::Result<()> {
        let inputs = self.inputs();
        let outputs = self.outputs();
        for (position, output) in outputs.iter().enumerate() {
            eyre::ensure!(!output.is_dir(), "Output '{}' is a directory", output.display());
            refuse_same_file(inputs.iter().copied(), output, "conversion input")?;
            refuse_same_file(outputs[..position].iter().copied().filter(|path| path.exists()), output, "another conversion output")?;
        }
        Ok(())
    }

    fn run(&self) -> eyre::Result<()> {
        let Self { uop, mul, .. } = self;
        let index = self.index.as_deref();
        match (self.direction, self.kind) {
            (Direction::Extract, AssetKind::Indexed(file_type)) => {
                let index = index.expect("indexed asset has an index path");
                write_through_temp(mul, |mul_temp| {
                    write_through_temp(index, |idx_temp| {
                        Ok(LegacyMulFileConverter::from_uop(uop, mul_temp, Some(idx_temp), file_type)?)
                    })
                })
            }
            (Direction::Extract, AssetKind::Multis) => {
                let index = index.expect("multis have an index path");
                let housing = self.housing.as_deref().expect("multis have a housing path");
                multis::extract(uop, mul, index, housing)
            }
            (Direction::Extract, AssetKind::Map(map_index)) => {
                extract_map(uop, mul, map_index, client_map_size(&self.source, map_index))
            }
            (Direction::Pack, AssetKind::Indexed(file_type)) => {
                let template = load_template(self.template.as_deref(), uop)?;
                write_through_temp(uop, |temp| {
                    Ok(LegacyMulFileConverter::to_uop(mul, index, temp, file_type, template.as_ref())?)
                })
            }
            (Direction::Pack, AssetKind::Multis) => {
                let index = index.expect("multis have an index path");
                let housing = self.housing.as_deref().expect("multis have a housing path");
                let template = load_template(self.template.as_deref(), uop)?;
                multis::pack(mul, index, uop, housing, self.multi_layout, template)
            }
            (Direction::Pack, AssetKind::Map(map_index)) => {
                pack_map(mul, uop, map_index, client_map_size(&self.source, map_index), self.template.as_deref())
            }
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A map of three UOP entries: two whole ones and a partial last one (the trailing block appended to it).
    const SIZE: MapSizeCells = MapSizeCells { width: 8 * 144, height: 8 * 64 };
    const MAP_INDEX: u32 = 2;
    const EDITED: (u32, u32, u16, i16) = (1000, 300, 0x77, -9);

    #[test]
    fn one_job_and_the_ready_set_use_the_same_plan() -> eyre::Result<()> {
        let root = std::env::temp_dir().join(format!("uocf_mul_convert_plan_{}", std::process::id()));
        let source = root.join("source");
        let output = root.join("output");
        fs::create_dir_all(&source)?;
        let result = (|| {
            let payload = b"sample";
            let index: Vec<u8> = [0, i32::try_from(payload.len())?, 0]
                .into_iter().flat_map(i32::to_le_bytes).collect();
            fs::write(source.join("art.mul"), payload)?;
            fs::write(source.join("ArtIdx.mul"), &index)?;
            fs::write(source.join("gumpart.mul"), payload)?;
            fs::write(source.join("sound.mul"), payload)?;
            fs::write(source.join("soundidx.mul"), &index)?;
            let plan = ConversionPlan::detect(&source, &output, Direction::Pack, None, None)?;
            assert_eq!(plan.jobs.iter().map(|job| job.label.as_str()).collect::<Vec<_>>(), ["Art", "Gumps", "Sound"]);
            let art = &plan.jobs[0];
            // A file system that ignores case (macOS's, Windows') opens a file by any spelling, so the name can come back as
            // asked rather than as stored.
            assert_eq!(art.inputs[1].parent(), Some(source.as_path()));
            assert!(art.inputs[1].file_name().unwrap().eq_ignore_ascii_case("ArtIdx.mul"), "{}", art.inputs[1].display());
            let blocked = &plan.jobs[1];
            assert_eq!(blocked.blocked.as_deref(), Some("Missing gumpidx.mul"));
            assert!(blocked.run().is_err());
            assert!(!output.exists());

            art.run()?;
            let solo_output = fs::read(&art.outputs[0])?;
            assert!(solo_output.starts_with(b"MYP\0"));
            assert!(!output.join("soundLegacyMUL.uop").exists());
            for job in plan.jobs.iter().filter(|job| job.blocked.is_none()) {
                job.run()?;
            }
            assert_eq!(fs::read(&art.outputs[0])?, solo_output);
            assert!(output.join("soundLegacyMUL.uop").is_file());
            assert!(!output.join("gumpartLegacyMUL.uop").exists());
            Ok(())
        })();
        fs::remove_dir_all(root)?;
        result
    }

    #[test]
    fn maps_pack_and_extract_back_and_keep_a_template_layout() {
        let dir = std::env::temp_dir().join(format!("uocf_mul_convert_maps_{}", std::process::id()));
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
