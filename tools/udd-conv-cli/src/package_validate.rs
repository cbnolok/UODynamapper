//! `udd-cli tool validate`: checks that packages open with the readers in this build.
//!
//! For every package it checks:
//! - the container: header, format version, index, dictionary table and package hash;
//! - every entry: it decodes through its own logical key, with its codec and dictionary,
//!   to exactly the declared raw size;
//! - the package's own reader: the `udd-assets` reader for its kind parses its manifests,
//!   which also checks the manifest format versions.
//!
//! A gumps package that shares gumps with `gumps_cc` (`pack-ec-gumps --share-with`) is also checked against the
//! `gumps_cc.uddp` beside it: every shared gump's hash against that package's image, single or on an atlas page.
//! Without one beside it, the report notes that the package depends on it.
//!
//! For a tilemeta package, the report notes which frames of its item animations the `tex_art_cc.uddp` beside it has no
//! art of.
//!
//! A multis package fails when a part's item id is not in the `tilemeta.uddp` beside it; the report notes the farthest
//! part, and whether it lies past `MULTI_PART_MAX_REACH`, the bound of sane definitions.
//!
//! The Enhanced packages Kingdom Reborn draws differently (`tex_art_ec`, `tex_land_ec`, `tex_aux_ec`, `tilemeta`) are
//! also checked for their Kingdom Reborn section (`udd_conv::kr_sections`): read by the package's reader, and an
//! overlay's listed ids present in the package holding it. The earlier standalone Kingdom Reborn packages
//! (`tex_land_kr.uddp`, `tilemeta_kr.uddp`, `tex_art_kr.uddp`, `tex_aux_kr.uddp`) fail with the repack message.
//!
//! The kind comes from the file name (`tex_land_ec.uddp`, `map0.uddp`).
//! A file with an unknown name is offered to every reader, and the first one that accepts it
//! names the kind.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use color_eyre::eyre::{self, WrapErr};
use log::info;
use rayon::prelude::*;
use udd_assets::gumps::gump_image_hash;
use udd_assets::kr_delta::KrDeltaPackage;
use udd_assets::map_metadata::{decode_map_package_metadata, read_statics_package_metadata};
use udd_assets::mobile_anim_cc::{FRAME_HUE_ALL, FRAME_HUE_MASKED, FRAME_HUE_NONE};
use udd_assets::multis::MULTI_PART_MAX_REACH;
use udd_assets::tex_aux_ec::{tex_aux_ec_terrain_texture_key, TexAuxEcPackage};
use udd_assets::tilemeta::TileMetaOverridesRecord;
use udd_assets::tilemeta_overrides::TilemetaOverrides;
use udd_conv::conversion_tables::TILEMETA_OVERRIDES_KDL;
use udd_conv::single_gumps::{is_paperdoll_gump_id, GumpPixelFormat, PAPERDOLL_LOSSY_REFUSAL};
use udd_assets::{
    AtlasCacheOptions, EffectsEcPackage, GumpsPackage, HuesPackage, MobileAnimCcPackage, MobileAnimEcPackage,
    MultisPackage, PaperdollEcPackage, TexArtCcPackage, TexArtEcPackage, TexLandCcPackage, TexLandEcPackage,
    TileMetaPackage, WorldLightsPackage,
};
use udd_container::{
    reconstruct_stored_size, unpack_codec, unpack_offset40, unpack_type, Codec, DataType, FileKey,
    FileRecord, LookupMode, UddpReader, UddpReaderOptions,
};
use uocf::classic::art::STATIC_TILE_ID_BASE;
use uocf::classic::statics::StaticTile;

/// File extension of UDDP packages.
const UDDP_EXTENSION: &str = "uddp";
/// Side of one packed map chunk, in tiles.
const MAP_CHUNK_TILE_DIM: usize = 32;
/// One packed map texel: tile id (u16) plus height and flags (u16).
const MAP_PACKED_TEXEL_BYTES: usize = 4;
/// Decoded size of every map chunk entry.
const MAP_CHUNK_BYTES: usize = MAP_CHUNK_TILE_DIM * MAP_CHUNK_TILE_DIM * MAP_PACKED_TEXEL_BYTES;
/// Entry failures listed per package; the rest are only counted.
const MAX_LISTED_ENTRY_FAILURES: usize = 16;
const BYTES_PER_MIB: f64 = 1024.0 * 1024.0;
/// The package a gumps package that shares gumps draws them from, looked for beside it.
const SHARED_CLASSIC_GUMPS_FILE_NAME: &str = "gumps_cc.uddp";
/// The tilemeta whose item lights a tex_aux_ec beside it must carry the textures of, and whose item tiles a multis
/// package beside it must name.
const TILEMETA_FILE_NAME: &str = "tilemeta.uddp";
/// The Classic art the frames of a tilemeta's item animations are drawn with, looked for beside it.
const CLASSIC_ART_FILE_NAME: &str = "tex_art_cc.uddp";
/// What a package without its Kingdom Reborn section, or of the earlier standalone Kingdom Reborn layout, fails with.
const KR_SECTION_REPACK: &str = "the Enhanced packages hold the Kingdom Reborn data: repack tex_art_ec, tex_land_ec, \
    tilemeta and tex_aux_ec with the current udd-cli (pack-ec-textures, pack-ec-tex-aux)";

/// Package kinds, each read by its own reader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackageKind {
    TexArtCc,
    TexArtEc,
    TexLandCc,
    TexLandEc,
    TexAuxEc,
    TileMeta,
    /// The earlier standalone Kingdom Reborn packages (`tex_land_kr`, `tilemeta_kr`, `tex_art_kr`, `tex_aux_kr`), whose
    /// data the Enhanced packages hold now.
    ObsoleteKr,
    Hues,
    WorldLights,
    Multis,
    MobileAnimCc,
    MobileAnimEc,
    EffectsEc,
    PaperdollEc,
    Gumps,
    /// `kr_delta.uddp`: the Kingdom Reborn client files as a delta over the Enhanced Client.
    KrDelta,
    Map(u32),
    Statics(u32),
}

/// UDDP kinds offered, in order, to a package whose file name names no kind.
const SNIFFED_KINDS: [PackageKind; 15] = [
    PackageKind::TileMeta,
    PackageKind::Hues,
    PackageKind::WorldLights,
    PackageKind::Multis,
    PackageKind::TexArtCc,
    PackageKind::TexArtEc,
    PackageKind::TexLandCc,
    PackageKind::TexLandEc,
    PackageKind::TexAuxEc,
    PackageKind::MobileAnimCc,
    PackageKind::MobileAnimEc,
    PackageKind::EffectsEc,
    PackageKind::PaperdollEc,
    PackageKind::Gumps,
    PackageKind::KrDelta,
];

impl PackageKind {
    /// The kind named by a file name; a suffix after the first dot is ignored
    /// (`tex_land_ec.rebuilt.uddp` is a `tex_land_ec` package).
    pub fn from_file_name(file_name: &str) -> Option<Self> {
        let base = file_name.split('.').next().unwrap_or(file_name);
        let kind = match base {
            "tex_art_cc" => Self::TexArtCc,
            "tex_art_ec" => Self::TexArtEc,
            "tex_land_cc" => Self::TexLandCc,
            "tex_land_ec" => Self::TexLandEc,
            "tex_aux_ec" => Self::TexAuxEc,
            "tilemeta" => Self::TileMeta,
            "tex_land_kr" | "tilemeta_kr" | "tex_art_kr" | "tex_aux_kr" => Self::ObsoleteKr,
            "hues" => Self::Hues,
            "world_lights" => Self::WorldLights,
            "multis" => Self::Multis,
            "mobile_anim_cc" => Self::MobileAnimCc,
            "mobile_anim_ec" => Self::MobileAnimEc,
            "paperdoll_ec" => Self::PaperdollEc,
            "kr_delta" => Self::KrDelta,
            _ if base == "effects_ec" || base.starts_with("effects_ec_") => Self::EffectsEc,
            _ if base == "gumps" || base.starts_with("gumps_") => Self::Gumps,
            _ => {
                if let Some(map_id) = numbered_suffix(base, "map") {
                    Self::Map(map_id)
                } else if let Some(map_id) = numbered_suffix(base, "statics") {
                    Self::Statics(map_id)
                } else {
                    return None;
                }
            }
        };
        Some(kind)
    }

    pub fn name(self) -> String {
        match self {
            Self::TexArtCc => "tex_art_cc".into(),
            Self::TexArtEc => "tex_art_ec".into(),
            Self::TexLandCc => "tex_land_cc".into(),
            Self::TexLandEc => "tex_land_ec".into(),
            Self::TexAuxEc => "tex_aux_ec".into(),
            Self::TileMeta => "tilemeta".into(),
            Self::ObsoleteKr => "standalone Kingdom Reborn".into(),
            Self::Hues => "hues".into(),
            Self::WorldLights => "world_lights".into(),
            Self::Multis => "multis".into(),
            Self::MobileAnimCc => "mobile_anim_cc".into(),
            Self::MobileAnimEc => "mobile_anim_ec".into(),
            Self::EffectsEc => "effects_ec".into(),
            Self::PaperdollEc => "paperdoll_ec".into(),
            Self::Gumps => "gumps".into(),
            Self::KrDelta => "kr_delta".into(),
            Self::Map(map_id) => format!("map{map_id}"),
            Self::Statics(map_id) => format!("statics{map_id}"),
        }
    }
}

fn numbered_suffix(base: &str, prefix: &str) -> Option<u32> {
    let digits = base.strip_prefix(prefix)?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// What `validate` found in one package.
#[derive(Debug, Default)]
pub struct PackageReport {
    pub path: PathBuf,
    pub kind: Option<PackageKind>,
    /// The kind was found by offering the package to every reader.
    pub kind_sniffed: bool,
    pub entry_count: usize,
    pub raw_bytes: u64,
    pub stored_bytes: u64,
    pub codec_counts: BTreeMap<&'static str, usize>,
    pub dictionary_count: usize,
    pub reader_summary: Option<String>,
    /// What the package depends on or was checked against, which isn't a failure.
    pub notes: Vec<String>,
    pub failures: Vec<String>,
}

impl PackageReport {
    pub fn passed(&self) -> bool {
        self.failures.is_empty()
    }

    fn kind_name(&self) -> String {
        match self.kind {
            Some(kind) if self.kind_sniffed => format!("{} (by content)", kind.name()),
            Some(kind) => kind.name(),
            None => "unknown".into(),
        }
    }
}

fn codec_name(codec: Codec) -> &'static str {
    match codec {
        Codec::None => "None",
        Codec::ZstdNoDict => "ZstdNoDict",
        Codec::ZstdTypeDict => "ZstdTypeDict",
        Codec::Lz4Hc => "Lz4Hc",
        Codec::Bc7FieldsZstd => "Bc7FieldsZstd",
        Codec::Bc7FieldsLz4Hc => "Bc7FieldsLz4Hc",
    }
}

/// Validate each package (directories are searched recursively), log a per-package summary
/// and fail when any package fails.
pub fn run_validate(inputs: &[PathBuf]) -> eyre::Result<()> {
    let counts = validate_inputs(inputs, log_report)?;
    info!("{}", counts.summary_line());
    counts.ensure_passed()
}

/// How many packages one `validate` run checked, and how many of them failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValidateCounts {
    pub packages: usize,
    pub failed: usize,
}

impl ValidateCounts {
    /// The line `validate` ends with.
    pub fn summary_line(&self) -> String {
        format!(
            "Validated {} packages: {} passed, {} failed",
            self.packages,
            self.packages - self.failed,
            self.failed
        )
    }

    /// Fails when any package failed.
    pub fn ensure_passed(&self) -> eyre::Result<()> {
        eyre::ensure!(self.failed == 0, "{} of {} packages failed validation", self.failed, self.packages);
        Ok(())
    }
}

/// Validate each package `inputs` names or holds (directories are searched recursively), handing each report to
/// `on_report` as soon as it is made. Fails when no package is found.
pub fn validate_inputs(
    inputs: &[PathBuf],
    mut on_report: impl FnMut(&PackageReport),
) -> eyre::Result<ValidateCounts> {
    let paths = collect_package_paths(inputs)?;
    eyre::ensure!(!paths.is_empty(), "no packages found (looked for *.{UDDP_EXTENSION})");

    let mut failed = 0usize;
    for path in &paths {
        let report = validate_package(path);
        on_report(&report);
        if !report.passed() {
            failed += 1;
        }
    }
    Ok(ValidateCounts { packages: paths.len(), failed })
}

/// What a line of a package report says, for a caller that shows each kind its own way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportLineKind {
    /// The status line of a package that passed.
    Passed,
    /// The status line of a package that failed.
    Failed,
    /// Entry counts, sizes, codecs and the reader's summary.
    Detail,
    /// What the package depends on or was checked against.
    Note,
    /// A failure.
    Error,
}

/// The lines `validate` logs for one package: its status line, then its entry, reader, note and error lines.
pub fn report_lines(report: &PackageReport) -> Vec<(ReportLineKind, String)> {
    let (status_kind, status) =
        if report.passed() { (ReportLineKind::Passed, "OK  ") } else { (ReportLineKind::Failed, "FAIL") };
    let mut lines = vec![(status_kind, format!("{status} {} [{}]", report.path.display(), report.kind_name()))];
    if report.entry_count > 0 {
        let codecs = report
            .codec_counts
            .iter()
            .map(|(name, count)| format!("{name}={count}"))
            .collect::<Vec<_>>()
            .join(", ");
        lines.push((
            ReportLineKind::Detail,
            format!(
                "     entries={}, raw={:.1} MiB, stored={:.1} MiB, codecs: {}, dictionaries={}",
                report.entry_count,
                report.raw_bytes as f64 / BYTES_PER_MIB,
                report.stored_bytes as f64 / BYTES_PER_MIB,
                codecs,
                report.dictionary_count
            ),
        ));
    }
    if let Some(summary) = &report.reader_summary {
        lines.push((ReportLineKind::Detail, format!("     reader: {summary}")));
    }
    lines.extend(report.notes.iter().map(|note| (ReportLineKind::Note, format!("     note: {note}"))));
    lines.extend(report.failures.iter().map(|failure| (ReportLineKind::Error, format!("     error: {failure}"))));
    lines
}

fn log_report(report: &PackageReport) {
    for (_, line) in report_lines(report) {
        info!("{line}");
    }
}

pub fn collect_package_paths(inputs: &[PathBuf]) -> eyre::Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for input in inputs {
        if input.is_dir() {
            collect_directory_packages(input, &mut paths)?;
        } else {
            eyre::ensure!(input.is_file(), "{} does not exist", input.display());
            paths.push(input.clone());
        }
    }
    Ok(paths)
}

fn collect_directory_packages(directory: &Path, paths: &mut Vec<PathBuf>) -> eyre::Result<()> {
    let mut entries = fs::read_dir(directory)
        .wrap_err_with(|| format!("read {}", directory.display()))?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()
        .wrap_err_with(|| format!("read {}", directory.display()))?;
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect_directory_packages(&path, paths)?;
        } else if is_package_file(&path) {
            paths.push(path);
        }
    }
    Ok(())
}

fn is_package_file(path: &Path) -> bool {
    path.extension().and_then(|ext| ext.to_str()) == Some(UDDP_EXTENSION)
}

/// Validate one package; every problem is recorded in the report, never returned.
pub fn validate_package(path: &Path) -> PackageReport {
    let mut report = PackageReport {
        path: path.to_path_buf(),
        kind: path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(PackageKind::from_file_name),
        ..PackageReport::default()
    };

    let package = match UddpReader::load(path) {
        Ok(package) => package,
        Err(error) => {
            report.failures.push(format!("container: {error}"));
            return report;
        }
    };

    check_container(&package, &mut report);

    if report.kind.is_none() {
        report.kind = SNIFFED_KINDS
            .into_iter()
            .find(|kind| run_package_reader(*kind, &package).is_ok());
        report.kind_sniffed = report.kind.is_some();
    }
    match report.kind {
        Some(kind) => match run_package_reader(kind, &package) {
            Ok(summary) => {
                report.reader_summary = Some(summary);
                if kind == PackageKind::Gumps {
                    check_gumps(path, &package, &mut report);
                }
                if kind == PackageKind::TexAuxEc {
                    check_item_light_textures(path, &package, &mut report);
                }
                if kind == PackageKind::Multis {
                    check_multi_parts(path, &package, &mut report);
                }
                if kind == PackageKind::TileMeta {
                    check_tilemeta_overrides(path, &package, &mut report);
                    check_item_animation_art(path, &package, &mut report);
                }
                check_kr_section(kind, &package, &mut report);
            }
            Err(error) => report.failures.push(format!("{} reader: {error:#}", kind.name())),
        },
        None => report
            .failures
            .push("no reader in this build accepts the package, and its file name names no kind".into()),
    }
    report
}

/// A gumps package's paperdoll gumps, and the gumps it shares with `gumps_cc`.
fn check_gumps(path: &Path, package: &UddpReader, report: &mut PackageReport) {
    let gumps = match GumpsPackage::from_uddp_package(package.clone()) {
        Ok(gumps) => gumps,
        Err(error) => return report.failures.push(format!("gumps reader: {error:#}")),
    };
    check_lossless_paperdoll_gumps(&gumps, report);
    check_shared_classic_gumps(path, &gumps, report);
}

/// The paperdoll gumps stored as single gumps, each of which must be lossless ([`PAPERDOLL_LOSSY_REFUSAL`]). Those on
/// the atlas pages are: the reader takes RGBA8888 pages only.
fn check_lossless_paperdoll_gumps(gumps: &GumpsPackage, report: &mut PackageReport) {
    let lossy = gumps
        .available_gump_ids()
        .into_iter()
        .filter(|&gump_id| is_paperdoll_gump_id(gump_id))
        .filter_map(|gump_id| match gumps.single_gump_pixel_format(gump_id) {
            Ok(None | Some(GumpPixelFormat::Rgba8888)) => None,
            Ok(Some(format)) => Some(format!("paperdoll gump {gump_id} is stored as {}", format.label())),
            Err(error) => Some(format!("paperdoll gump {gump_id}: {error:#}")),
        })
        .collect::<Vec<_>>();
    if lossy.is_empty() {
        return;
    }
    let lossy_count = lossy.len();
    report.failures.extend(lossy.into_iter().take(MAX_LISTED_ENTRY_FAILURES));
    report.failures.push(format!("{lossy_count} paperdoll gumps are not lossless: {PAPERDOLL_LOSSY_REFUSAL}"));
}

/// A gumps package that shares gumps with `gumps_cc`: each shared gump's listed hash against the image of the
/// `gumps_cc.uddp` beside it, or a note that the package depends on one when none is there.
fn check_shared_classic_gumps(path: &Path, gumps: &GumpsPackage, report: &mut PackageReport) {
    let shared_count = gumps.shared_classic_gump_count();
    if shared_count == 0 {
        return;
    }
    let classic_path = path.with_file_name(SHARED_CLASSIC_GUMPS_FILE_NAME);
    if path.file_name() == classic_path.file_name() {
        return report.failures.push(format!(
            "{SHARED_CLASSIC_GUMPS_FILE_NAME} shares {shared_count} gumps with {SHARED_CLASSIC_GUMPS_FILE_NAME}: only a \
             gumps_ec may share, and a gumps_cc must be standalone"
        ));
    }
    if !classic_path.is_file() {
        return report.notes.push(format!(
            "shares {shared_count} gumps with {SHARED_CLASSIC_GUMPS_FILE_NAME}, and none is beside it: it depends on \
             one (or the Classic client files) to draw them"
        ));
    }
    let classic = match GumpsPackage::load(&classic_path) {
        Ok(classic) => classic,
        Err(error) => {
            return report.failures.push(format!("shared gumps: {}: {error:#}", classic_path.display()));
        }
    };
    let shared = gumps.shared_classic_gumps().collect::<Vec<_>>();
    let differing = shared
        .par_iter()
        .filter_map(|shared| {
            let problem = if !classic.has_gump(shared.gump_id) {
                "has no gump with its id".to_string()
            } else {
                match classic.read_gump_image(shared.gump_id) {
                    Ok(image) if gump_image_hash(&image) == shared.image_hash => return None,
                    Ok(_) => "draws it differently".to_string(),
                    Err(error) => format!("does not decode it: {error:#}"),
                }
            };
            Some(format!("shared gump {}: {SHARED_CLASSIC_GUMPS_FILE_NAME} {problem}", shared.gump_id))
        })
        .collect::<Vec<_>>();
    if differing.is_empty() {
        return report.notes.push(format!("{shared_count} shared gumps match {}", classic_path.display()));
    }
    let differing_count = differing.len();
    report.failures.extend(differing.into_iter().take(MAX_LISTED_ENTRY_FAILURES));
    report.failures.push(format!(
        "{differing_count} of {shared_count} shared gumps differ: {} is not the {SHARED_CLASSIC_GUMPS_FILE_NAME} this \
         package was packed against",
        classic_path.display()
    ));
}

/// A multis package's parts: a note of the farthest from its multi's anchor against `MULTI_PART_MAX_REACH`, a bound
/// of sane definitions that no reader relies on (the app places each part on its own cell), and every item id against
/// the item tiles of the tilemeta beside it, or a note that none is there.
fn check_multi_parts(path: &Path, package: &UddpReader, report: &mut PackageReport) {
    let multis = match MultisPackage::from_uddp_package(package) {
        Ok(multis) => multis,
        Err(error) => return report.failures.push(format!("multis reader: {error:#}")),
    };
    let summary = multis.summary();
    match summary.farthest_reach {
        Some((multi_id, reach)) if reach > MULTI_PART_MAX_REACH => report.notes.push(format!(
            "multi {multi_id} has a part {reach} cells from its anchor, beyond MULTI_PART_MAX_REACH \
             ({MULTI_PART_MAX_REACH}), the bound of sane definitions: check the client file it was packed from"
        )),
        Some((multi_id, reach)) => report.notes.push(format!(
            "the farthest part lies {reach} cells from its anchor (multi {multi_id}), within MULTI_PART_MAX_REACH \
             ({MULTI_PART_MAX_REACH})"
        )),
        None => {}
    }

    let tilemeta_path = path.with_file_name(TILEMETA_FILE_NAME);
    if !tilemeta_path.is_file() {
        return report.notes.push(format!("no {TILEMETA_FILE_NAME} beside it: the part item ids were not checked"));
    }
    let tilemeta = match TileMetaPackage::load(&tilemeta_path) {
        Ok(tilemeta) => tilemeta,
        Err(error) => return report.failures.push(format!("part item ids: {}: {error:#}", tilemeta_path.display())),
    };
    let mut unknown = BTreeMap::<u16, BTreeSet<u32>>::new();
    for definition in multis.definitions() {
        for part in definition.parts.iter().filter(|part| tilemeta.item_tile(u32::from(part.item_id)).is_none()) {
            unknown.entry(part.item_id).or_default().insert(definition.multi_id);
        }
    }
    if unknown.is_empty() {
        return report.notes.push(format!(
            "the item ids of all {} parts are item tiles of {}",
            summary.parts,
            tilemeta_path.display()
        ));
    }
    let unknown_count = unknown.len();
    report.failures.extend(unknown.into_iter().take(MAX_LISTED_ENTRY_FAILURES).map(|(item_id, multi_ids)| {
        format!("item {item_id:#06x} of multis {multi_ids:?} is not an item tile of {}", tilemeta_path.display())
    }));
    report.failures.push(format!(
        "{unknown_count} part item ids are not in {}: pack the multis and the tilemeta from the same client",
        tilemeta_path.display()
    ));
}

/// A tex_aux_ec package against the tilemeta beside it: every light texture its item lights name must be packed, and
/// those of the Kingdom Reborn tile data in its Kingdom Reborn material textures.
fn check_item_light_textures(path: &Path, package: &UddpReader, report: &mut PackageReport) {
    let aux = match TexAuxEcPackage::from_uddp_package(package.clone()) {
        Ok(aux) => aux,
        Err(error) => return report.failures.push(format!("tex_aux_ec reader: {error:#}")),
    };
    let tilemeta_path = path.with_file_name(TILEMETA_FILE_NAME);
    if !tilemeta_path.is_file() {
        return report.notes.push(format!(
            "no {TILEMETA_FILE_NAME} beside it: its light textures were not checked against the item lights"
        ));
    }
    let tilemeta = match TileMetaPackage::load(&tilemeta_path) {
        Ok(tilemeta) => tilemeta,
        Err(error) => return report.failures.push(format!("light textures: {}: {error:#}", tilemeta_path.display())),
    };
    check_item_light_textures_of(&tilemeta_path.display().to_string(), &tilemeta, &aux, &aux, report);
    // A section that does not read is reported by `check_kr_section`.
    if let (Ok(Some(kr_aux)), Ok(Some(kr_tilemeta))) = (aux.kr_overlay(), tilemeta.kr_tilemeta()) {
        let label = format!("the Kingdom Reborn section of {}", tilemeta_path.display());
        check_item_light_textures_of(&label, &kr_tilemeta, &kr_aux, &aux, report);
    }
}

/// [`check_item_light_textures`] for `aux`, read through an overlay over `base` (`aux` itself for a full package),
/// against the item lights of `tilemeta`, named `label`.
fn check_item_light_textures_of(label: &str, tilemeta: &TileMetaPackage, aux: &TexAuxEcPackage,
    base: &TexAuxEcPackage, report: &mut PackageReport) {
    let entries = tilemeta.item_lights().iter().map(|light| light.light_texture_entry).collect::<BTreeSet<_>>();
    let missing = entries
        .iter()
        .filter(|entry| aux.overlay_slot(base, tex_aux_ec_terrain_texture_key(**entry)).is_none())
        .collect::<Vec<_>>();
    if missing.is_empty() {
        return report.notes.push(format!(
            "the {} light textures of {label}'s {} item lights are packed",
            entries.len(),
            tilemeta.item_lights().len()
        ));
    }
    report.failures.push(format!("light textures {missing:?} of {label} are not packed: repack tex_aux_ec against it"));
}

/// The frames of a tilemeta package's item animations against the Classic art beside it. A frame without art is a note,
/// not a failure: the client files have some. The Kingdom Reborn section animates the same Classic items.
fn check_item_animation_art(path: &Path, package: &UddpReader, report: &mut PackageReport) {
    let art_path = path.with_file_name(CLASSIC_ART_FILE_NAME);
    if !art_path.is_file() {
        return report.notes.push(format!(
            "no {CLASSIC_ART_FILE_NAME} beside it: the frames of the item animations were not looked up in its art"
        ));
    }
    let read = || eyre::Ok((TileMetaPackage::from_uddp_package(package.clone())?, TexArtCcPackage::load(&art_path)?));
    let (tilemeta, art) = match read() {
        Ok(packages) => packages,
        Err(error) => return report.notes.push(format!("item animation frames not looked up in the art: {error:#}")),
    };
    let frames = tilemeta.item_animations().frame_ids().iter().copied().collect::<BTreeSet<_>>();
    let missing =
        frames.iter().filter(|&&frame| art.present_slot(STATIC_TILE_ID_BASE + frame).is_none()).collect::<Vec<_>>();
    report.notes.push(format!(
        "item animations: {} of their {} frame items have no art in {}: {missing:?}",
        missing.len(),
        frames.len(),
        art_path.display()
    ));
}

/// The Kingdom Reborn section of an Enhanced package (`udd_conv::kr_sections`), read by the package's reader; an
/// overlay's listed ids must be in the package holding it. A `tilemeta` packed without the Enhanced Client holds none.
fn check_kr_section(kind: PackageKind, package: &UddpReader, report: &mut PackageReport) {
    let section = match kind {
        PackageKind::TexArtEc => kr_art_section(package),
        PackageKind::TexLandEc => kr_land_section(package),
        PackageKind::TexAuxEc => kr_aux_section(package),
        PackageKind::TileMeta => kr_tilemeta_section(package),
        _ => return,
    };
    match section {
        Ok(Some(summary)) => report.notes.push(format!("Kingdom Reborn section: {summary}")),
        Ok(None) if kind == PackageKind::TileMeta => report
            .notes
            .push(format!("no Kingdom Reborn section: packed without the Enhanced Client, or {KR_SECTION_REPACK}")),
        Ok(None) => report.failures.push(format!("no Kingdom Reborn section: {KR_SECTION_REPACK}")),
        Err(error) => report.failures.push(format!("Kingdom Reborn section: {error:#}")),
    }
}

fn kr_art_section(package: &UddpReader) -> eyre::Result<Option<String>> {
    let base = TexArtEcPackage::from_uddp_package(package.clone())?;
    let Some(kr) = base.kr_overlay(AtlasCacheOptions::disabled())? else { return Ok(None) };
    let missing = kr.equivalents().iter().map(|record| record.id)
        .filter(|&id| base.present_slot(id).is_none())
        .collect::<Vec<_>>();
    ensure_left_ids_present(kr.equivalents().len(), &missing)?;
    Ok(Some(format!("slots={}, pages={}, art ids left to this package={}", kr.slots().len(), kr.pages().len(),
        kr.equivalents().len())))
}

fn kr_aux_section(package: &UddpReader) -> eyre::Result<Option<String>> {
    let base = TexAuxEcPackage::from_uddp_package(package.clone())?;
    let Some(kr) = base.kr_overlay()? else { return Ok(None) };
    let missing = kr.equivalents().iter().map(|record| record.id)
        .filter(|&id| base.slot_for_texture_id(id).is_none())
        .collect::<Vec<_>>();
    ensure_left_ids_present(kr.equivalents().len(), &missing)?;
    Ok(Some(format!("slots={}, keys left to this package={}", kr.slots().len(), kr.equivalents().len())))
}

fn kr_land_section(package: &UddpReader) -> eyre::Result<Option<String>> {
    let base = TexLandEcPackage::from_uddp_package(package.clone())?;
    let Some(kr) = base.kr_land(UddpReaderOptions::disabled(), AtlasCacheOptions::disabled())? else {
        return Ok(None);
    };
    // A texture left to this package must be here, and the section's slot of it must be this package's.
    let (kr_slot_ids, base_slot_ids) = (kr.texture_slot_ids(), base.texture_slot_ids());
    let base_rect = |texture_id: &u32| base_slot_ids.get(texture_id).and_then(|&slot_id| base.present_slot(slot_id))
        .map(|slot| (Some(slot.page_index), slot.x, slot.y, slot.width, slot.height));
    let missing = kr.equivalents().iter().map(|record| record.id)
        .filter(|id| base_rect(id).is_none())
        .collect::<Vec<_>>();
    ensure_left_ids_present(kr.equivalents().len(), &missing)?;
    let elsewhere = kr.equivalents().iter().map(|record| record.id)
        .filter(|id| {
            let kr_rect = kr_slot_ids.get(id).and_then(|&slot_id| kr.present_slot(slot_id))
                .map(|slot| (kr.base_page_index(slot.page_index), slot.x, slot.y, slot.width, slot.height));
            kr_rect != base_rect(id)
        })
        .collect::<Vec<_>>();
    eyre::ensure!(elsewhere.is_empty(), "{} of the {} textures it leaves to the package holding it are not drawn from \
        their slot there ({elsewhere:?}): {KR_SECTION_REPACK}", elsewhere.len(), kr.equivalents().len());
    Ok(Some(format!("{}, own pages={}, textures left to this package={}", land_summary(&kr)?, kr.own_page_count(),
        kr.equivalents().len())))
}

/// The tilemeta overrides a `tilemeta` package was built with, against `TilemetaOverrides.kdl` of this build
/// (`udd_conv::conversion_tables::TILEMETA_OVERRIDES_KDL`): a package with a Kingdom Reborn section must record the
/// digest of that file. Without the file, or without the section the overrides read, a note.
fn check_tilemeta_overrides(path: &Path, package: &UddpReader, report: &mut PackageReport) {
    let reapply = format!("run `udd-cli tool apply-tilemeta-overrides {0} --output {0}`", path.display());
    let checked = (|| -> eyre::Result<(Option<TileMetaOverridesRecord>, bool)> {
        let tilemeta = TileMetaPackage::from_uddp_package(package.clone())?;
        Ok((tilemeta.overrides_record()?, tilemeta.kr_tilemeta()?.is_some()))
    })();
    let (record, has_kr_section) = match checked {
        Ok(checked) => checked,
        Err(error) => return report.failures.push(format!("tilemeta overrides: {error:#}")),
    };
    let overrides_path = match uocf::utils::bundled_files::resolve(None, TILEMETA_OVERRIDES_KDL) {
        Ok(overrides_path) => overrides_path,
        Err(error) => return report.notes.push(format!("tilemeta overrides not checked: {error:#}")),
    };
    let expected = fs::read_to_string(&overrides_path)
        .wrap_err_with(|| format!("read {}", overrides_path.display()))
        .and_then(|text| TilemetaOverrides::parse(&overrides_path.display().to_string(), &text));
    let expected = match expected {
        Ok(expected) => expected,
        Err(error) => return report.failures.push(format!("tilemeta overrides: {error:#}")),
    };
    let label = overrides_path.display();
    match (record, has_kr_section) {
        (Some(record), _) if record.digest == expected.digest() => report.notes.push(format!(
            "tilemeta overrides: {label} (digest {:016x}): flags of {} items, lights of {} items",
            record.digest, record.original_flags.len(), record.original_lights.len())),
        (Some(record), _) => report.failures.push(format!(
            "tilemeta overrides: built with digest {:016x}, {label} is {:016x}: {reapply}",
            record.digest, expected.digest())),
        (None, true) => report.failures.push(format!("tilemeta overrides of {label} not applied: {reapply}")),
        (None, false) => report.notes.push(
            "no tilemeta overrides: they read the Kingdom Reborn section, which this package lacks".into()),
    }
}

fn kr_tilemeta_section(package: &UddpReader) -> eyre::Result<Option<String>> {
    let base = TileMetaPackage::from_uddp_package(package.clone())?;
    Ok(base.kr_tilemeta()?.map(|kr| tilemeta_summary(&kr)))
}

/// Fails when ids an overlay leaves to the package holding it (`listed` of them) are not there (`missing`).
fn ensure_left_ids_present(listed: usize, missing: &[u32]) -> eyre::Result<()> {
    eyre::ensure!(missing.is_empty(), "{} of the {listed} ids it leaves to the package holding it are not there \
        ({missing:?}): {KR_SECTION_REPACK}", missing.len());
    Ok(())
}

/// Container checks: package hash, dictionary table, and every entry decoded through its key.
fn check_container(package: &UddpReader, report: &mut PackageReport) {
    let stored_hash = package.stored_package_hash64();
    let computed_hash = package.computed_package_hash64();
    if stored_hash != computed_hash {
        report.failures.push(format!(
            "package hash: stored 0x{stored_hash:016x}, computed 0x{computed_hash:016x}"
        ));
    }

    let dictionaries = package.dictionary_records();
    report.dictionary_count = dictionaries.len();
    for (data_type, codec, size) in &dictionaries {
        // The dictionary table names the codec a dictionary serves; only ZstdTypeDict uses one.
        if *codec != Codec::ZstdTypeDict {
            report.failures.push(format!(
                "dictionary for type {data_type} is tagged {}; only ZstdTypeDict entries use dictionaries",
                codec_name(*codec)
            ));
        }
        match package.dictionary_for_type(*data_type) {
            Some(bytes) if bytes.len() == *size as usize => {}
            _ => report
                .failures
                .push(format!("dictionary for type {data_type} ({size} bytes) lies outside the package")),
        }
    }

    let records = package.records();
    report.entry_count = records.len();
    for record in &records {
        *report
            .codec_counts
            .entry(codec_name(unpack_codec(record.locator.meta32)))
            .or_default() += 1;
    }

    let blob_offset = package.header().blob_offset;
    let lookup_mode = package.lookup_mode();
    let outcomes = records
        .par_iter()
        .map(|record| check_entry(package, lookup_mode, blob_offset, record))
        .collect::<Vec<_>>();

    let mut entry_failures = 0usize;
    for outcome in outcomes {
        match outcome {
            Ok((raw, stored)) => {
                report.raw_bytes += raw;
                report.stored_bytes += stored;
            }
            Err(failure) => {
                entry_failures += 1;
                if entry_failures <= MAX_LISTED_ENTRY_FAILURES {
                    report.failures.push(failure);
                }
            }
        }
    }
    if entry_failures > MAX_LISTED_ENTRY_FAILURES {
        report.failures.push(format!(
            "{} more entries failed to decode",
            entry_failures - MAX_LISTED_ENTRY_FAILURES
        ));
    }
}

fn entry_label(key: FileKey) -> String {
    match key {
        FileKey::PathHash(hash) => format!("entry 0x{hash:016x}"),
        FileKey::Id(id) => format!("entry {id}"),
    }
}

/// Decode one entry through its own key; returns its raw and stored sizes.
fn check_entry(
    package: &UddpReader,
    lookup_mode: LookupMode,
    blob_offset: u64,
    record: &FileRecord,
) -> Result<(u64, u64), String> {
    let locator = &record.locator;
    let label = entry_label(record.key);
    let codec = unpack_codec(locator.meta32);
    let stored = reconstruct_stored_size(locator.raw_size, locator.meta32, locator.pos64);
    let offset = unpack_offset40(locator.pos64);
    if offset < blob_offset {
        return Err(format!("{label}: payload offset {offset} lies before the blob region at {blob_offset}"));
    }
    if codec == Codec::ZstdTypeDict && package.dictionary_for_type(unpack_type(locator.meta32)).is_none() {
        return Err(format!(
            "{label}: {} needs the type {} dictionary, which the package lacks",
            codec_name(codec),
            unpack_type(locator.meta32)
        ));
    }

    let decoded: Result<Cow<'_, [u8]>, _> = match (record.key, lookup_mode) {
        (FileKey::PathHash(hash), _) => package.read_file_by_path_hash_cow(hash),
        (FileKey::Id(id), LookupMode::SparseId) => package.read_file_by_sparse_id_cow(id),
        (FileKey::Id(id), _) => package.read_file_by_dense_id_cow(id),
    };
    let decoded = decoded.map_err(|error| format!("{label} ({}): {error}", codec_name(codec)))?;
    if decoded.len() != locator.raw_size as usize {
        return Err(format!(
            "{label} ({}): decoded {} bytes, the index declares {}",
            codec_name(codec),
            decoded.len(),
            locator.raw_size
        ));
    }
    Ok((u64::from(locator.raw_size), u64::from(stored)))
}

fn land_summary(reader: &TexLandEcPackage) -> eyre::Result<String> {
    let grunge = reader.grunge_rgba()?
        .map_or_else(|| "none".to_owned(), |image| format!("{}x{}", image.width, image.height));
    Ok(format!(
        "slots={}, pages={}, terrain_provenance={}, grunge={grunge}",
        reader.slots().len(),
        reader.pages().len(),
        reader.terrain_provenance().len()
    ))
}

fn tilemeta_summary(reader: &TileMetaPackage) -> String {
    format!(
        "land_tiles={}, item_tiles={}, item_definitions={}, item_lights={}, tileart_records={}, \
         classic_animations={}, enhanced_animations={}, animation_frames={}",
        reader.land_tiles().len(),
        reader.item_tiles().len(),
        reader.item_definitions().entry_ids().count(),
        reader.item_lights().len(),
        reader.tileart_records().len(),
        reader.item_animations().classic_animations().len(),
        reader.item_animations().enhanced_animations().len(),
        reader.item_animations().frame_ids().len()
    )
}

/// Parse the package with the reader for its kind; returns a one-line summary.
fn run_package_reader(kind: PackageKind, package: &UddpReader) -> eyre::Result<String> {
    let summary = match kind {
        PackageKind::TexArtCc => {
            let reader = TexArtCcPackage::from_uddp_package(package.clone())?;
            for page in reader.pages() {
                reader.read_page_grey_masks(page.page_index)?;
            }
            let masked = reader.slots().iter().filter(|slot| slot.grey_mask_words() > 0).count();
            format!("slots={}, pages={}, grey masks={masked}", reader.slots().len(), reader.pages().len())
        }
        PackageKind::TexArtEc => {
            let reader = TexArtEcPackage::from_uddp_package(package.clone())?;
            format!("slots={}, pages={}", reader.slots().len(), reader.pages().len())
        }
        PackageKind::TexLandCc => {
            let reader = TexLandCcPackage::from_uddp_package(package.clone())?;
            format!("slots={}, pages={}", reader.slots().len(), reader.pages().len())
        }
        PackageKind::TexLandEc => land_summary(&TexLandEcPackage::from_uddp_package(package.clone())?)?,
        PackageKind::TexAuxEc => {
            let reader = TexAuxEcPackage::from_uddp_package(package.clone())?;
            format!("slots={}", reader.slots().len())
        }
        PackageKind::TileMeta => tilemeta_summary(&TileMetaPackage::from_uddp_package(package.clone())?),
        PackageKind::ObsoleteKr => eyre::bail!("an earlier layout: {KR_SECTION_REPACK}, then remove it"),
        PackageKind::KrDelta => {
            let contents = KrDeltaPackage::from_uddp_package(package)?.into_contents();
            let entries: usize = contents.files.iter().map(|file| file.file.entries.len()).sum();
            format!(
                "files={}, entries={entries}, kingdom_reborn={}, enhanced={}",
                contents.files.len(),
                contents.kr_client,
                contents.ec_client
            )
        }
        PackageKind::Hues => {
            let reader = HuesPackage::from_uddp_package(package.clone())?;
            format!("slots={}", reader.slots().len())
        }
        PackageKind::WorldLights => {
            let reader = WorldLightsPackage::from_uddp_package(package.clone())?;
            let mut darkening = 0;
            for slot in reader.slots().iter().filter(|slot| slot.is_present()) {
                let intensities = reader.read_light_intensities(slot.light_id)?;
                darkening += usize::from(intensities.iter().any(|&value| value < 0));
            }
            format!("slots={}, lights with darkening pixels={darkening}", reader.slots().len())
        }
        PackageKind::Multis => {
            let reader = MultisPackage::from_uddp_package(package)?;
            let summary = reader.summary();
            let mut text = format!(
                "source={}, multis={}, parts={}, not drawn={}",
                reader.source().label(),
                summary.multis,
                summary.parts,
                summary.not_drawn_parts
            );
            if let Some((multi_id, part_count)) = summary.largest_multi {
                text.push_str(&format!(", largest=multi {multi_id} ({part_count} parts)"));
            }
            text
        }
        PackageKind::MobileAnimCc => {
            let reader = MobileAnimCcPackage::from_uddp_package(package.clone())?;
            format!(
                "pages={}, animations={}, frames={}, frame grey modes: {}",
                reader.pages().len(),
                reader.animations().len(),
                reader.frames().len(),
                frame_grey_mode_summary(&reader)?
            )
        }
        PackageKind::MobileAnimEc => {
            let reader = MobileAnimEcPackage::from_uddp_package(package.clone())?;
            format!(
                "pages={}, animations={}, frames={}",
                reader.pages().len(),
                reader.animations().len(),
                reader.frames().len()
            )
        }
        PackageKind::EffectsEc => {
            let reader = EffectsEcPackage::from_reader(package.clone())?;
            format!("textures={}", reader.textures().len())
        }
        PackageKind::PaperdollEc => check_paperdoll_ec_package(package)?,
        PackageKind::Gumps => {
            GumpsPackage::from_uddp_package(package.clone())?;
            "gumps ok".into()
        }
        PackageKind::Map(map_id) => check_map_package(package, map_id)?,
        PackageKind::Statics(map_id) => check_statics_package(package, map_id)?,
    };
    Ok(summary)
}

/// Reads every page's grey masks of a `mobile_anim_cc` package and counts its frames by mode. A package packed before
/// the masks has none; one with the masks of some pages only is broken.
pub(crate) fn frame_grey_mode_summary(reader: &MobileAnimCcPackage) -> eyre::Result<String> {
    let mut modes = BTreeMap::<u8, usize>::new();
    let mut pages_without = 0;
    for page in reader.pages() {
        match reader.read_page_grey_masks(page.page_index)? {
            Some(masks) => masks.iter().for_each(|mask| *modes.entry(mask.mode).or_default() += 1),
            None => pages_without += 1,
        }
    }
    if pages_without == reader.pages().len() {
        return Ok("not stored".into());
    }
    eyre::ensure!(pages_without == 0, "{pages_without} of {} pages have no grey masks", reader.pages().len());
    let [none, all, masked] = [FRAME_HUE_NONE, FRAME_HUE_ALL, FRAME_HUE_MASKED]
        .map(|mode| modes.get(&mode).copied().unwrap_or_default());
    Ok(format!("none={none}, all={all}, masked={masked}"))
}

/// Reads every frame and hue mask of a `paperdoll_ec` package, which checks their sizes against the manifest.
fn check_paperdoll_ec_package(package: &UddpReader) -> eyre::Result<String> {
    let reader = PaperdollEcPackage::from_uddp_package(package.clone())?;
    let mut set_frames = vec![0usize; reader.sets().len()];
    let mut masked = 0;
    for frame in reader.frames() {
        let rgba = reader.read_frame_rgba(frame)?;
        reader.read_frame_hue_mask(frame, &rgba)?;
        set_frames[usize::from(frame.set)] += 1;
        masked += usize::from(frame.hue_mode == udd_assets::paperdoll_ec::FRAME_HUE_MASKED);
    }
    Ok(format!(
        "frames per set={set_frames:?}, hue_masks={masked}, dress_decisions={}",
        reader.dress_decisions().decisions.len()
    ))
}

/// The checks `dynamapper` makes when it opens a map package, plus the chunk sizes.
fn check_map_package(package: &UddpReader, map_id: u32) -> eyre::Result<String> {
    let records = package.records();
    let record = records.last().ok_or_else(|| eyre::eyre!("map package has no records"))?;
    eyre::ensure!(
        unpack_type(record.locator.meta32) == DataType::Metadata as u8,
        "map package is missing its final metadata record"
    );
    let FileKey::Id(id) = record.key else {
        eyre::bail!("map package metadata record is not id addressed");
    };
    let expected_id = records.len() as u32 - 1;
    eyre::ensure!(id == expected_id, "map metadata record id {id}, expected the final id {expected_id}");
    let bytes = package
        .read_file_by_dense_id(id)
        .map_err(|error| eyre::eyre!("read map metadata: {error}"))?;
    let metadata = decode_map_package_metadata(&bytes).map_err(|error| eyre::eyre!("map metadata: {error}"))?;
    eyre::ensure!(metadata.map_id == map_id, "map metadata is for map {}, the file name says map {map_id}", metadata.map_id);
    eyre::ensure!(
        metadata.chunk_count as usize + 1 == records.len(),
        "map metadata declares {} chunks, the package has {} records",
        metadata.chunk_count,
        records.len()
    );
    let wrong_size = records[..records.len() - 1]
        .iter()
        .filter(|record| record.locator.raw_size as usize != MAP_CHUNK_BYTES)
        .count();
    eyre::ensure!(wrong_size == 0, "{wrong_size} map chunks are not {MAP_CHUNK_BYTES} bytes");
    Ok(format!(
        "map {} {}x{} tiles, chunks={}",
        metadata.map_id, metadata.width_tiles, metadata.height_tiles, metadata.chunk_count
    ))
}

/// Statics chunks are arrays of `StaticTile`, followed by the final metadata record.
fn check_statics_package(package: &UddpReader, map_id: u32) -> eyre::Result<String> {
    let metadata = read_statics_package_metadata(package).map_err(|error| eyre::eyre!("{error}"))?;
    eyre::ensure!(metadata.map_id == map_id, "statics metadata is for map {}, the file name says map {map_id}", metadata.map_id);
    let records = package.records();
    let records = &records[..metadata.chunk_count as usize];
    let tile_size = std::mem::size_of::<StaticTile>();
    let ragged = records
        .iter()
        .filter(|record| record.locator.raw_size as usize % tile_size != 0)
        .count();
    eyre::ensure!(ragged == 0, "{ragged} statics chunks are not a whole number of {tile_size}-byte statics");
    let statics: usize = records.iter().map(|record| record.locator.raw_size as usize / tile_size).sum();
    Ok(format!("chunks={}, statics={statics}", records.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use udd_assets::map_metadata::{encode_statics_package_metadata, StaticsPackageMetadata, STATICS_METADATA_SIZE};
    use udd_container::{AddFileRequest, CompressionFlag, UddpBuilder};

    #[test]
    fn kinds_come_from_file_names() {
        assert_eq!(PackageKind::from_file_name("tex_land_ec.uddp"), Some(PackageKind::TexLandEc));
        assert_eq!(PackageKind::from_file_name("tex_land_ec.rebuilt.uddp"), Some(PackageKind::TexLandEc));
        for name in ["tex_land_kr.uddp", "tilemeta_kr.uddp", "tex_art_kr.uddp", "tex_aux_kr.uddp"] {
            assert_eq!(PackageKind::from_file_name(name), Some(PackageKind::ObsoleteKr));
        }
        assert_eq!(PackageKind::from_file_name("kr_delta.uddp"), Some(PackageKind::KrDelta));
        assert_eq!(PackageKind::from_file_name("effects_ec_bc7.uddp"), Some(PackageKind::EffectsEc));
        assert_eq!(PackageKind::from_file_name("gumps_cc.uddp"), Some(PackageKind::Gumps));
        assert_eq!(PackageKind::from_file_name("paperdoll_ec.uddp"), Some(PackageKind::PaperdollEc));
        assert_eq!(PackageKind::from_file_name("multis.uddp"), Some(PackageKind::Multis));
        assert_eq!(PackageKind::from_file_name("map5.uddp"), Some(PackageKind::Map(5)));
        assert_eq!(PackageKind::from_file_name("statics0.uddp"), Some(PackageKind::Statics(0)));
        assert_eq!(PackageKind::from_file_name("mapx.uddp"), None);
        assert_eq!(PackageKind::from_file_name("facet00.dds"), None);
    }

    fn write_multis_package(path: &Path, reach: i16) {
        use udd_assets::multis::{MultiDefinition, MultiDefinitionPart, MultisSource, MULTIS_MANIFEST_ENTRY_PATH};
        let part = MultiDefinitionPart { item_id: 1, x: reach, y: 0, z: 0, flags: 1, flag2: 0, string_ids: Vec::new() };
        let definitions = vec![MultiDefinition { multi_id: 3, parts: vec![part] }];
        let manifest = MultisPackage::new(MultisSource::ClassicUop, definitions).unwrap().to_manifest_bytes();
        let mut builder = UddpBuilder::new(LookupMode::VirtualPathHash);
        builder
            .add_file(AddFileRequest {
                data_type: DataType::Multi as u8,
                compression: CompressionFlag::None,
                width: 0,
                height: 0,
                virtual_path: Some(MULTIS_MANIFEST_ENTRY_PATH),
                path_hash64: None,
                id: None,
                data: &manifest,
            })
            .expect("add multis manifest");
        fs::write(path, builder.build().expect("build package")).expect("write package");
    }

    #[test]
    fn multis_report_the_farthest_part_against_the_reach() {
        let dir = scratch_dir("multis");
        let path = dir.join("multis.uddp");
        write_multis_package(&path, -(MULTI_PART_MAX_REACH as i16));
        let report = validate_package(&path);
        assert!(report.passed(), "{:?}", report.failures);
        assert!(report.reader_summary.as_deref().is_some_and(|summary| summary.contains("multis=1, parts=1")));
        assert!(report.notes.iter().any(|note| note.contains("within MULTI_PART_MAX_REACH")), "{:?}", report.notes);
        assert!(report.notes.iter().any(|note| note.contains("no tilemeta.uddp beside it")), "{:?}", report.notes);

        write_multis_package(&path, MULTI_PART_MAX_REACH as i16 + 1);
        let report = validate_package(&path);
        assert!(report.passed(), "{:?}", report.failures);
        assert!(report.notes.iter().any(|note| note.contains("beyond MULTI_PART_MAX_REACH")), "{:?}", report.notes);
        fs::remove_dir_all(&dir).ok();
    }

    fn scratch_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("udd_validate_{name}_{}", std::process::id()));
        fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    /// Writes the chunks and the final metadata record; the map id comes from a `staticsN` file name, else 0.
    fn write_statics_package(path: &Path, chunk_bytes: &[&[u8]]) {
        let map_id = match path.file_name().and_then(|name| name.to_str()).and_then(PackageKind::from_file_name) {
            Some(PackageKind::Statics(map_id)) => map_id,
            _ => 0,
        };
        let mut builder = UddpBuilder::new(LookupMode::DenseId);
        for (id, data) in chunk_bytes.iter().enumerate() {
            builder
                .add_file(AddFileRequest {
                    data_type: DataType::Static as u8,
                    compression: CompressionFlag::Auto,
                    width: 0,
                    height: 0,
                    virtual_path: None,
                    path_hash64: None,
                    id: Some(id as u32),
                    data,
                })
                .expect("add chunk");
        }
        let chunk_count = chunk_bytes.len() as u32;
        let metadata = encode_statics_package_metadata(StaticsPackageMetadata { map_id, chunk_count });
        builder
            .add_file(AddFileRequest {
                data_type: DataType::Metadata as u8,
                compression: CompressionFlag::None,
                width: 0,
                height: 0,
                virtual_path: None,
                path_hash64: None,
                id: Some(chunk_count),
                data: &metadata,
            })
            .expect("add metadata");
        fs::write(path, builder.build().expect("build package")).expect("write package");
    }

    #[test]
    fn a_sound_package_passes_and_every_entry_is_counted() {
        let dir = scratch_dir("sound");
        let path = dir.join("statics0.uddp");
        let tile = [0u8; std::mem::size_of::<StaticTile>()];
        let two_tiles = [tile, tile].concat();
        write_statics_package(&path, &[&tile, &two_tiles, &[]]);

        let report = validate_package(&path);

        assert!(report.passed(), "{:?}", report.failures);
        assert_eq!(report.kind, Some(PackageKind::Statics(0)));
        assert_eq!(report.entry_count, 4);
        assert_eq!(report.raw_bytes, (3 * tile.len() + STATICS_METADATA_SIZE) as u64);
        assert_eq!(report.reader_summary.as_deref(), Some("chunks=3, statics=3"));
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_flipped_payload_byte_fails_the_package_hash() {
        let dir = scratch_dir("hash");
        let path = dir.join("statics0.uddp");
        let tile = [0u8; std::mem::size_of::<StaticTile>()];
        write_statics_package(&path, &[&tile]);
        let mut bytes = fs::read(&path).expect("read package");
        let last = bytes.len() - 1;
        bytes[last] ^= 0xFF;
        fs::write(&path, bytes).expect("write package");

        let report = validate_package(&path);

        assert!(!report.passed());
        assert!(report.failures.iter().any(|failure| failure.starts_with("package hash")), "{:?}", report.failures);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_wrong_reader_for_the_file_name_fails() {
        let dir = scratch_dir("wrong_reader");
        let path = dir.join("tex_land_ec.uddp");
        let tile = [0u8; std::mem::size_of::<StaticTile>()];
        write_statics_package(&path, &[&tile]);

        let report = validate_package(&path);

        assert!(!report.passed());
        assert!(report.failures.iter().any(|failure| failure.starts_with("tex_land_ec reader")), "{:?}", report.failures);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_ragged_statics_chunk_fails() {
        let dir = scratch_dir("ragged");
        let path = dir.join("statics1.uddp");
        write_statics_package(&path, &[&[0u8; 3]]);

        let report = validate_package(&path);

        assert!(!report.passed());
        assert!(report.failures.iter().any(|failure| failure.contains("not a whole number")), "{:?}", report.failures);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn statics_without_their_metadata_record_fail_with_the_repack_message() {
        let dir = scratch_dir("statics_unversioned");
        let path = dir.join("statics0.uddp");
        let mut builder = UddpBuilder::new(LookupMode::DenseId);
        let tile = [0u8; std::mem::size_of::<StaticTile>()];
        builder
            .add_file(AddFileRequest {
                data_type: DataType::Static as u8,
                compression: CompressionFlag::None,
                width: 0,
                height: 0,
                virtual_path: None,
                path_hash64: None,
                id: Some(0),
                data: &tile,
            })
            .expect("add chunk");
        fs::write(&path, builder.build().expect("build package")).expect("write package");

        let report = validate_package(&path);

        assert!(!report.passed());
        assert!(report.failures.iter().any(|failure| failure.contains("repack with the current udd-cli")), "{:?}", report.failures);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_truncated_package_fails_in_the_container() {
        let dir = scratch_dir("truncated");
        let path = dir.join("statics0.uddp");
        let tile = [0u8; std::mem::size_of::<StaticTile>()];
        write_statics_package(&path, &[&tile]);
        let bytes = fs::read(&path).expect("read package");
        fs::write(&path, &bytes[..bytes.len() / 2]).expect("write package");

        let report = validate_package(&path);

        assert!(!report.passed(), "a half package must fail");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn directories_are_searched_for_packages_only() {
        let dir = scratch_dir("collect");
        let nested = dir.join("nested");
        fs::create_dir_all(&nested).expect("create nested dir");
        fs::write(dir.join("facet00.dds"), b"").expect("write dds");
        fs::write(nested.join("hues.uddp"), b"").expect("write hues");

        let paths = collect_package_paths(&[dir.clone()]).expect("collect");

        assert_eq!(paths, vec![nested.join("hues.uddp")]);
        fs::remove_dir_all(&dir).ok();
    }

    /// The report lines carry the status, entry, reader, note and error lines `validate` logs, in that order.
    #[test]
    fn report_lines_mark_each_line_with_its_kind() {
        let dir = scratch_dir("report_lines");
        let path = dir.join("statics0.uddp");
        let tile = [0u8; std::mem::size_of::<StaticTile>()];
        write_statics_package(&path, &[&tile]);
        let mut report = validate_package(&path);
        report.notes.push("a note".into());
        report.failures.push("a failure".into());

        let kinds: Vec<ReportLineKind> = report_lines(&report).into_iter().map(|(kind, _)| kind).collect();

        assert_eq!(
            kinds,
            [
                ReportLineKind::Failed,
                ReportLineKind::Detail,
                ReportLineKind::Detail,
                ReportLineKind::Note,
                ReportLineKind::Error,
            ]
        );
        let lines = report_lines(&report);
        assert_eq!(lines[0].1, format!("FAIL {} [statics0]", path.display()));
        assert_eq!(lines[3].1, "     note: a note");
        assert_eq!(lines[4].1, "     error: a failure");
        fs::remove_dir_all(&dir).ok();
    }

    /// `validate_inputs` hands over a report per package and counts the failures; an input without packages fails.
    #[test]
    fn validate_inputs_counts_passed_and_failed_packages() {
        let dir = scratch_dir("inputs");
        let tile = [0u8; std::mem::size_of::<StaticTile>()];
        write_statics_package(&dir.join("statics0.uddp"), &[&tile]);
        write_statics_package(&dir.join("statics1.uddp"), &[&[0u8; 3]]);
        let mut statuses = Vec::new();

        let counts = validate_inputs(&[dir.clone()], |report| statuses.push(report.passed())).expect("validate");

        assert_eq!(counts, ValidateCounts { packages: 2, failed: 1 });
        assert_eq!(statuses, [true, false]);
        assert_eq!(counts.summary_line(), "Validated 2 packages: 1 passed, 1 failed");
        assert!(counts.ensure_passed().is_err());
        let empty = dir.join("empty");
        fs::create_dir_all(&empty).expect("create empty dir");
        assert!(validate_inputs(&[empty], |_| {}).is_err());
        fs::remove_dir_all(&dir).ok();
    }

    /// Writes a lossless gumps package of `gumps` (id, one RGBA texel), sharing with `share_with` when given.
    fn write_gumps_package(path: &Path, gumps: &[(u32, [u8; 4])], share_with: Option<&Path>) {
        use udd_conv::single_gumps::{default_single_gump_compression, GumpPixelFormat, SingleGumpWriter};
        const SIDE: u32 = 1;
        let format = GumpPixelFormat::Rgba8888;
        let mut writer = SingleGumpWriter::new(format, default_single_gump_compression(format));
        if let Some(share_with) = share_with {
            let classic = GumpsPackage::load(share_with).expect("load the gumps_cc to share with");
            writer = writer.with_shared_classic_gumps(std::sync::Arc::new(classic));
        }
        let mut builder = UddpBuilder::new(LookupMode::SparseId);
        for (gump_id, rgba) in gumps {
            writer.push(&mut builder, *gump_id, SIDE, SIDE, rgba.to_vec()).expect("push gump");
        }
        writer.finish(&mut builder).expect("finish single gumps");
        udd_conv::gump_atlas::add_gump_atlas_files(&mut builder, Vec::new(), &Default::default())
            .expect("add the atlas manifests");
        fs::write(path, builder.build().expect("build package")).expect("write package");
    }

    /// A gumps package fails when it holds a paperdoll gump in a lossy format, which no packer writes, and passes with
    /// any other gump in one.
    #[test]
    fn a_lossy_paperdoll_gump_fails() {
        use udd_assets::gumps::encode_single_gump_payload;
        use udd_container::{AddFileRequest, CompressionFlag};
        const BODY_GUMP: u32 = 12;
        const EQUIPMENT_GUMP: u32 = 50_001;
        const PLAIN_GUMP: u32 = 1000;
        const SIDE: u32 = 4;
        const GREY: [u8; 4] = [128, 128, 128, 255];
        let dir = scratch_dir("lossy_paperdoll_gump");
        let path = dir.join("gumps_ec.uddp");
        let write_package = |gumps: &[(u32, GumpPixelFormat)]| {
            let rgba = GREY.repeat((SIDE * SIDE) as usize);
            let mut builder = UddpBuilder::new(LookupMode::SparseId);
            for &(gump_id, format) in gumps {
                let payload = encode_single_gump_payload(SIDE, SIDE, &rgba, format).expect("encode the gump");
                builder
                    .add_file(AddFileRequest {
                        data_type: DataType::Gump as u8,
                        compression: CompressionFlag::None,
                        width: SIDE,
                        height: SIDE,
                        virtual_path: None,
                        path_hash64: None,
                        id: Some(gump_id),
                        data: &payload,
                    })
                    .expect("add the gump");
            }
            udd_conv::gump_atlas::add_gump_atlas_files(&mut builder, Vec::new(), &Default::default())
                .expect("add the atlas manifests");
            fs::write(&path, builder.build().expect("build package")).expect("write package");
        };

        write_package(&[(BODY_GUMP, GumpPixelFormat::Rgba8888), (PLAIN_GUMP, GumpPixelFormat::Bc7)]);
        let report = validate_package(&path);
        assert!(report.passed(), "{:?}", report.failures);

        write_package(&[
            (BODY_GUMP, GumpPixelFormat::Bc7),
            (PLAIN_GUMP, GumpPixelFormat::Bc7),
            (EQUIPMENT_GUMP, GumpPixelFormat::Bc1),
        ]);
        let report = validate_package(&path);
        assert_eq!(
            report.failures,
            [
                format!("paperdoll gump {BODY_GUMP} is stored as BC7"),
                format!("paperdoll gump {EQUIPMENT_GUMP} is stored as BC1"),
                format!("2 paperdoll gumps are not lossless: {PAPERDOLL_LOSSY_REFUSAL}"),
            ]
        );
        fs::remove_dir_all(&dir).ok();
    }

    /// A gumps_ec that shares gumps passes against the gumps_cc.uddp it was packed against, passes with a note when
    /// none is beside it, and fails, naming each differing gump, against another one.
    #[test]
    fn shared_gumps_are_checked_against_the_gumps_cc_beside_them() {
        const TWIN: u32 = 1000;
        const OTHER_TWIN: u32 = 1001;
        const ENHANCED_ONLY: u32 = 1002;
        const ORANGE: [u8; 4] = [248, 128, 8, 255];
        const GREEN: [u8; 4] = [8, 248, 128, 255];
        let dir = scratch_dir("shared_gumps");
        let classic_path = dir.join(SHARED_CLASSIC_GUMPS_FILE_NAME);
        let enhanced_path = dir.join("gumps_ec.uddp");
        write_gumps_package(&classic_path, &[(TWIN, ORANGE), (OTHER_TWIN, ORANGE)], None);
        write_gumps_package(
            &enhanced_path,
            &[(TWIN, ORANGE), (OTHER_TWIN, ORANGE), (ENHANCED_ONLY, GREEN)],
            Some(&classic_path),
        );

        let report = validate_package(&enhanced_path);
        assert!(report.passed(), "{:?}", report.failures);
        assert!(report.notes.iter().any(|note| note.starts_with("2 shared gumps match")), "{:?}", report.notes);
        let standalone = validate_package(&classic_path);
        assert!(standalone.passed() && standalone.notes.is_empty(), "{standalone:?}");

        fs::remove_file(&classic_path).expect("remove gumps_cc");
        let report = validate_package(&enhanced_path);
        assert!(report.passed(), "{:?}", report.failures);
        assert!(report.notes.iter().any(|note| note.contains("it depends on one")), "{:?}", report.notes);

        write_gumps_package(&classic_path, &[(TWIN, GREEN), (OTHER_TWIN, ORANGE)], None);
        let report = validate_package(&enhanced_path);
        assert_eq!(
            report.failures,
            [
                format!("shared gump {TWIN}: gumps_cc.uddp draws it differently"),
                format!(
                    "1 of 2 shared gumps differ: {} is not the gumps_cc.uddp this package was packed against",
                    classic_path.display()
                ),
            ]
        );
        fs::remove_dir_all(&dir).ok();
    }

    /// A gumps_ec that shares a paperdoll gump passes against the gumps_cc.uddp that holds it on an atlas page, and
    /// fails when the listed hash isn't that image's.
    #[test]
    fn shared_atlas_gumps_are_checked_against_the_gumps_cc_atlas() {
        use udd_assets::gumps::SharedClassicGump;
        use udd_conv::gump_atlas::{add_gump_atlas_files, DecodedGump};
        use udd_conv::single_gumps::{default_single_gump_compression, GumpPixelFormat, SingleGumpWriter};
        const PAPERDOLL_GUMP: u32 = 50_001;
        const SIDE: u16 = 2;
        const ORANGE: [u8; 4] = [248, 128, 8, 255];
        let dir = scratch_dir("shared_atlas_gumps");
        let classic_path = dir.join(SHARED_CLASSIC_GUMPS_FILE_NAME);
        let enhanced_path = dir.join("gumps_ec.uddp");
        let mut builder = UddpBuilder::new(LookupMode::SparseId);
        let rgba = ORANGE.repeat(usize::from(SIDE) * usize::from(SIDE));
        let gump = DecodedGump { gump_id: PAPERDOLL_GUMP, width: SIDE, height: SIDE, upscale_factor: 1, rgba };
        add_gump_atlas_files(&mut builder, vec![gump], &Default::default()).expect("add the atlas gump");
        fs::write(&classic_path, builder.build().expect("build package")).expect("write package");
        let classic = GumpsPackage::load(&classic_path).expect("load gumps_cc");
        let image_hash = gump_image_hash(&classic.read_gump_image(PAPERDOLL_GUMP).expect("read the atlas gump"));
        let classic = std::sync::Arc::new(classic);
        let write_enhanced = |image_hash| {
            let format = GumpPixelFormat::Rgba8888;
            let mut writer = SingleGumpWriter::new(format, default_single_gump_compression(format))
                .with_shared_classic_gumps(classic.clone());
            writer.list_shared_classic_gump(SharedClassicGump { gump_id: PAPERDOLL_GUMP, image_hash });
            let mut builder = UddpBuilder::new(LookupMode::SparseId);
            writer.finish(&mut builder).expect("finish single gumps");
            add_gump_atlas_files(&mut builder, Vec::new(), &Default::default()).expect("add the atlas manifests");
            fs::write(&enhanced_path, builder.build().expect("build package")).expect("write package");
        };

        write_enhanced(image_hash);
        let report = validate_package(&enhanced_path);
        assert!(report.passed(), "{:?}", report.failures);
        assert!(report.notes.iter().any(|note| note.starts_with("1 shared gumps match")), "{:?}", report.notes);

        write_enhanced(!image_hash);
        let report = validate_package(&enhanced_path);
        assert_eq!(report.failures[0], format!("shared gump {PAPERDOLL_GUMP}: gumps_cc.uddp draws it differently"));
        fs::remove_dir_all(&dir).ok();
    }
}
