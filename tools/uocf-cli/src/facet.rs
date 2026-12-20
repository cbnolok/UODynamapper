use std::path::{Path, PathBuf};

use clap::{Subcommand, ValueEnum};
use color_eyre::eyre::{self, WrapErr};
use uocf::classic::facet_sources::{
    ClassicDifOptions, ClassicFacetSources, ClassicMapFile, ClassicMapFormat, StaticsFiles,
};
use uocf::classic::map::MapSizeCells;
use uocf::classic::verdata::Verdata;
use uocf::utils::path::find_file_ignoring_case;
use uocf::enhanced::facet_definition::{read_facet_definition, write_facet_definition, FacetDefinition, FacetRect};
use uocf::enhanced::facet_encoder::encode_map_plane;
use uocf::enhanced::facet_package::{detect_facet_dialect, EcFacetPackage};
use uocf::enhanced::facet_radar::{radar_index_agreement, FacetRadarDds, FacetRadarSource, PixelRect, RadarPalette};
use uocf::enhanced::facet_sector::FacetGeometry;
use uocf::kr::facet::facet_encoder as kr_facet_encoder;
use uocf::kr::facet::kr_land_map::KrLandMap;
use uocf::map_edition::MapEdition;
use uocf::uop_container::package::UopPackage;
use uocf::utils::output_file::{refuse_same_file, write_through_temp};

/// Values in a `--add-static` / `--add-rect` list.
const STATIC_FIELDS: usize = 3;
const SET_STATIC_FIELDS: usize = 4;
const RECT_FIELDS: usize = 4;
const RGB_FIELDS: usize = 3;
const HEX_PREFIX: &str = "0x";
const HEX_RADIX: u32 = 16;
/// The map containers `facet from-classic --client-dir` looks for, in order.
const CLASSIC_MAP_FORMATS: [ClassicMapFormat; 2] = [ClassicMapFormat::Mul, ClassicMapFormat::Uop];
const RADARCOL_NAME: &str = "radarcol.mul";

/// `--map-edition`: which edition of the Classic facet files `facet from-classic --client-dir` reads.
#[derive(ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CliMapEdition {
    /// The standard files (mapN, staidxN, staticsN).
    #[default]
    Standard,
    /// The x files (mapNxLegacyMUL.uop or mapNx.mul, staidxNx, staticsNx) the server selects with the 0xA9 flag
    /// 0x8000. Never falls back to the standard files.
    Variant,
}

impl From<CliMapEdition> for MapEdition {
    fn from(edition: CliMapEdition) -> Self {
        match edition {
            CliMapEdition::Standard => MapEdition::Standard,
            CliMapEdition::Variant => MapEdition::Variant,
        }
    }
}

#[derive(Subcommand, Debug)]
pub enum FacetCmd {
    /// Print one square of a facet package: land, delimiters, statics. Kingdom Reborn packages are detected; their
    /// land is the material, followed by the subtype and the stored Classic land id.
    DumpCell {
        /// facetN.uop or facetNx.uop.
        #[arg(long)]
        uop: PathBuf,
        /// Facet index of the package (the base index for facetNx.uop).
        #[arg(long)]
        facet: u8,
        #[arg(long)]
        x: u32,
        #[arg(long)]
        y: u32,
    },
    /// Edit one square of a facet package and save the package; the neighbours' delimiters follow land edits.
    /// Optionally updates a radar image around the square. In a Kingdom Reborn package (detected), --land is the
    /// Classic land id, stored with the material and subtype of the shipped land map unless --material or
    /// --subtype give them.
    PatchCell {
        #[arg(long)]
        uop: PathBuf,
        #[arg(long)]
        facet: u8,
        #[arg(long)]
        x: u32,
        #[arg(long)]
        y: u32,
        /// New land id.
        #[arg(long)]
        land: Option<String>,
        /// Kingdom Reborn only: new material (TerrainDefinition id).
        #[arg(long)]
        material: Option<String>,
        /// Kingdom Reborn only: new subtype (alias of the material).
        #[arg(long)]
        subtype: Option<u8>,
        /// New land z.
        #[arg(long, allow_hyphen_values = true)]
        z: Option<i8>,
        /// Remove static INDEX (before the other static edits; repeat, highest index first is safest).
        #[arg(long, value_name = "INDEX")]
        remove_static: Vec<usize>,
        /// Change a static: INDEX,GRAPHIC,Z,HUE.
        #[arg(long, value_name = "INDEX,GRAPHIC,Z,HUE", allow_hyphen_values = true)]
        set_static: Vec<String>,
        /// Append a static: GRAPHIC,Z,HUE.
        #[arg(long, value_name = "GRAPHIC,Z,HUE", allow_hyphen_values = true)]
        add_static: Vec<String>,
        /// Output package.
        #[arg(short, long)]
        output: PathBuf,
        /// Radar image (facetNN.dds) to update around the square.
        #[arg(long, requires_all = ["radarcol", "radar_output"])]
        radar: Option<PathBuf>,
        /// Classic radarcol.mul, for --radar.
        #[arg(long)]
        radarcol: Option<PathBuf>,
        /// Output radar image, for --radar.
        #[arg(long)]
        radar_output: Option<PathBuf>,
    },
    /// Regenerate the radar image (facetNN.dds, DXT1 with all mips) of a facet package.
    RebuildRadar {
        #[arg(long)]
        uop: PathBuf,
        #[arg(long)]
        facet: u8,
        /// Classic radarcol.mul.
        #[arg(long)]
        radarcol: PathBuf,
        /// Output facetNN.dds.
        #[arg(short, long)]
        output: PathBuf,
        /// A shipped facetNN.dds to report the palette-index agreement against.
        #[arg(long)]
        compare: Option<PathBuf>,
    },
    /// Build facetN.uop and facetNN.dds from a Classic map, staidx and statics (Enhanced Client, or Kingdom Reborn
    /// with --kr). The files come from --client-dir, or from --map, --staidx and --statics. From a client
    /// directory with no map1 file (UO Gold, Mondain's Legacy), facet 1 is built from map0, staidx0 and statics0
    /// with the facet-1 difs applied, as those clients do. The variant map edition (--map-edition variant, or a
    /// --map named mapNx) writes facetNx.uop and facetNNx.dds.
    FromClassic {
        /// Classic client directory to find the facet's files in (mapN.mul or mapNLegacyMUL.uop, staidxN.mul,
        /// staticsN.mul, the dif files, radarcol.mul and verdata.mul).
        #[arg(long, conflicts_with_all = ["map", "staidx", "statics"], required_unless_present_all = ["map", "staidx", "statics"])]
        client_dir: Option<PathBuf>,
        /// mapN.mul or mapNLegacyMUL.uop.
        #[arg(long, requires_all = ["staidx", "statics"])]
        map: Option<PathBuf>,
        #[arg(long)]
        staidx: Option<PathBuf>,
        #[arg(long)]
        statics: Option<PathBuf>,
        /// radarcol.mul; defaults to the one in --client-dir.
        #[arg(long, required_unless_present = "client_dir")]
        radarcol: Option<PathBuf>,
        #[arg(long)]
        facet: u8,
        /// Apply the facet's mapdifN.mul/mapdiflN.mul (from --client-dir, or next to --map) when present.
        #[arg(long = "include-map-difs", default_value_t = false)]
        include_map_difs: bool,
        /// Apply the facet's stadifN.mul/stadiflN.mul/stadifiN.mul (from --client-dir, or next to --map) when
        /// present.
        #[arg(long = "include-static-difs", default_value_t = false)]
        include_static_difs: bool,
        /// Apply verdata.mul (from --client-dir, or next to --map), the patch file only clients of that era ship.
        /// It patches only the standard map0.mul, staidx0.mul and statics0.mul (and the other files whose ids it
        /// lists), never a UOP map or the x variant files. Ignored by default; when requested but absent, a warning
        /// is printed and the facet is read without it.
        #[arg(long = "use-verdata", default_value_t = false)]
        use_verdata: bool,
        /// Map edition to read from --client-dir: standard, or variant (the x files the server selects with the
        /// 0xA9 flag 0x8000; facets 0, 1, 2 and 5 only, the others read their standard files). The variant never
        /// falls back to the standard files. The dif options apply to whichever edition is selected. With --map,
        /// the file name gives the edition.
        #[arg(long = "map-edition", value_enum, default_value_t = CliMapEdition::Standard, conflicts_with = "map")]
        map_edition: CliMapEdition,
        /// Map size in squares; defaults to the size the map file holds (UO Gold's map0.mul is 6144x4096).
        #[arg(long, requires = "height")]
        width: Option<u32>,
        #[arg(long, requires = "width")]
        height: Option<u32>,
        /// Output directory.
        #[arg(short, long)]
        output_dir: PathBuf,
        /// Build a Kingdom Reborn facet (squares carry material and subtype from the shipped land map).
        #[arg(long)]
        kr: bool,
        /// Kingdom Reborn: the Classic land id whose material and subtype to store for Classic ids the land map
        /// lacks (else they fail the build).
        #[arg(long, requires = "kr")]
        kr_fallback_land: Option<String>,
    },
    /// Convert a facet between Classic (mapN.mul, mapNLegacyMUL.uop, staidxN.mul, staticsN.mul), Enhanced Client
    /// and Kingdom Reborn files (facetN.uop), in any direction, for another client's facet size. The source is
    /// --client-dir or --map (Classic) or --uop (a facet package); --to says what to write.
    ///
    /// The target size comes from --target-client's size table (client.exe, UOSA.exe or UOKR.exe; never a
    /// per-version table) or --size. A smaller size is refused when content lies outside it, unless --crop; a larger
    /// one is filled with --fill-land/--fill-z (default 0x244 at z 0, the land the shipped maps hold where they have
    /// nothing, as Mondain's Legacy's added Felucca strip). To give an old client a bigger map instead, patch its
    /// size table with uo-client-patcher-gui.
    ///
    /// A facet package can hold what the Classic files cannot (KR materials and subtypes that are not the land
    /// map's, graphics or hues above 0xFFFF, missing sectors): the conversion lists them and stops unless
    /// --allow-lossy. Stale delimiters (not the ones the neighbours give) only warn, with their count: the delimiter
    /// rule rebuilds them. Classic difs are baked into the map as the source client applies them (--difs).
    Convert(crate::facet_convert::ConvertArgs),
    /// Edit one cell of one Classic map edition (land, z, statics) and write the map in its container (a UOP keeps
    /// its layout) with staidxN.mul and staticsN.mul. An added static goes after the cell's statics.
    PatchClassic(crate::facet_convert::PatchClassicArgs),
    /// List the statics of a rectangle or around a cell, with their tile names, heights and flags and the land's z,
    /// and with --land the land too. Filters combine. Without an area they search the whole facet; --near sorts by
    /// distance.
    ListArea(crate::facet_query::ListAreaArgs),
    /// Count the statics of an area or of the whole facet by graphic, the most placed first, or with --squares by
    /// square of the map, the fullest first. The filters are those of list-area.
    CountStatics(crate::facet_query::CountStaticsArgs),
    /// Find the cells that hold a static passing the filters of list-area and, with it, another static (--other-...) or
    /// the land (--land-dz) at a given z from it: a roof over a floor, a wall that rises through one, a buried static.
    FindCells(crate::facet_query::FindCellsArgs),
    /// Print the facet definitions of facets.uop.
    DumpDef {
        #[arg(long)]
        uop: PathBuf,
        /// Only this facet.
        #[arg(long)]
        facet: Option<u32>,
    },
    /// Edit one facet definition of facets.uop and save the package as --output, a new path.
    PatchDef {
        #[arg(long)]
        uop: PathBuf,
        #[arg(long)]
        facet: u32,
        /// New facet name cliloc.
        #[arg(long)]
        name_cliloc: Option<u32>,
        /// Region to edit with the --region-* options.
        #[arg(long)]
        region: Option<usize>,
        #[arg(long, requires = "region")]
        region_name_cliloc: Option<u32>,
        /// R,G,B.
        #[arg(long, requires = "region")]
        region_rgb: Option<String>,
        /// Facet whose coordinates the rects use (255: this facet).
        #[arg(long, requires = "region")]
        region_physical_facet: Option<u8>,
        /// Remove rect INDEX of the region (before --add-rect).
        #[arg(long, requires = "region")]
        remove_rect: Vec<usize>,
        /// Append an inclusive rect X1,Y1,X2,Y2 to the region.
        #[arg(long, requires = "region")]
        add_rect: Vec<String>,
        /// Output package.
        #[arg(short, long)]
        output: PathBuf,
    },
}

pub fn run(cmd: FacetCmd) -> eyre::Result<()> {
    match cmd {
        FacetCmd::DumpCell { uop, facet, x, y } => {
            let mut package = open_facet(&uop, facet)?;
            print_cell(&mut package, x, y)?;
        }
        FacetCmd::PatchCell {
            uop,
            facet,
            x,
            y,
            land,
            material,
            subtype,
            z,
            remove_static,
            set_static,
            add_static,
            output,
            radar,
            radarcol,
            radar_output,
        } => {
            let mut package = open_facet(&uop, facet)?;
            let land = land.as_deref().map(parse_number::<u16>).transpose()?;
            let material = material.as_deref().map(parse_number::<u16>).transpose()?;
            if package.dialect().is_kingdom_reborn() {
                if land.is_some() || material.is_some() || subtype.is_some() || z.is_some() {
                    let current = package.square(x, y)?;
                    let current_kr =
                        current.kr.ok_or_else(|| eyre::eyre!("({x}, {y}) has no Kingdom Reborn bytes"))?;
                    let (mut new_material, mut kr, current_z) = (current.land_graphic, current_kr, current.z);
                    if let Some(classic_land) = land {
                        let (mapped_material, mapped) = KrLandMap::shipped().square_land(classic_land)?;
                        new_material = mapped_material;
                        kr = mapped.expect("the land map gives every Classic id its Kingdom Reborn bytes");
                    }
                    new_material = material.unwrap_or(new_material);
                    kr.subtype = subtype.unwrap_or(kr.subtype);
                    package.set_kr_land(x, y, new_material, kr, z.unwrap_or(current_z))?;
                }
            } else {
                if material.is_some() || subtype.is_some() {
                    eyre::bail!("--material and --subtype need a Kingdom Reborn package");
                }
                if land.is_some() || z.is_some() {
                    let current = package.square(x, y)?;
                    let (current_land, current_z) = (current.land_graphic, current.z);
                    package.set_land(x, y, land.unwrap_or(current_land), z.unwrap_or(current_z))?;
                }
            }
            for index in remove_static {
                package.remove_static(x, y, index)?;
            }
            for item in &set_static {
                let [index, graphic, z, hue] = parse_list::<SET_STATIC_FIELDS>(item)?;
                package.set_static(x, y, index as usize, graphic as u32, to_z(z)?, hue as u32)?;
            }
            for item in &add_static {
                let [graphic, z, hue] = parse_list::<STATIC_FIELDS>(item)?;
                package.add_static(x, y, graphic as u32, to_z(z)?, hue as u32)?;
            }
            let sectors: Vec<u32> = package.dirty_sectors().collect();
            if let (Some(radar), Some(radarcol), Some(radar_output)) = (radar, radarcol, radar_output) {
                let palette = RadarPalette::load_radarcol(&radarcol)?;
                let mut image = FacetRadarDds::load(&radar)?;
                let rewritten = image.update_region(&mut package, &palette, PixelRect::square(x, y))?;
                image.save(&radar_output)?;
                println!(
                    "Wrote {}: pixels {}..{} x {}..{} re-encoded at mip 0, and the pixels over them at every mip.",
                    radar_output.display(),
                    rewritten.x0,
                    rewritten.x1,
                    rewritten.y0,
                    rewritten.y1
                );
            }
            package.save(&output)?;
            print_cell(&mut package, x, y)?;
            println!("Wrote {} (sectors {sectors:?} changed).", output.display());
        }
        FacetCmd::RebuildRadar { uop, facet, radarcol, output, compare } => {
            let package = open_facet(&uop, facet)?;
            let palette = RadarPalette::load_radarcol(&radarcol)?;
            let geometry = package.geometry();
            let rgb = FacetRadarSource::from_facet(&package, &palette)?.rgb8();
            let image = FacetRadarDds::encode_rgb8(geometry.width, geometry.height, &rgb)?;
            image.save(&output)?;
            println!("Wrote {} ({}x{}, {} mips).", output.display(), geometry.width, geometry.height, image.mip_count());
            if let Some(compare) = compare {
                let shipped = FacetRadarDds::load(&compare)?;
                println!(
                    "Palette-index agreement with {}: {:.4} (recipe), {:.4} (our DXT1).",
                    compare.display(),
                    radar_index_agreement(&shipped, &rgb)?,
                    radar_index_agreement(&shipped, &image.decode_level_rgb8(0))?
                );
            }
        }
        FacetCmd::FromClassic {
            client_dir,
            map,
            staidx,
            statics,
            radarcol,
            facet,
            include_map_difs,
            include_static_difs,
            use_verdata,
            map_edition,
            width,
            height,
            output_dir,
            kr,
            kr_fallback_land,
        } => {
            let size = width.zip(height).map(|(width, height)| MapSizeCells { width, height });
            let difs = ClassicDifOptions { map_difs: include_map_difs, static_difs: include_static_difs };
            let (sources, radarcol, verdata_dirs) = match client_dir {
                Some(client_dir) => {
                    let dirs = [client_dir];
                    let sources = ClassicFacetSources::resolve(
                        &dirs,
                        u32::from(facet),
                        &CLASSIC_MAP_FORMATS,
                        difs,
                        map_edition.into(),
                    )?;
                    let radarcol = match radarcol {
                        Some(radarcol) => radarcol,
                        None => find_file_ignoring_case(&dirs[0], RADARCOL_NAME)
                            .ok_or_else(|| eyre::eyre!("{} has no {RADARCOL_NAME}", dirs[0].display()))?,
                    };
                    (sources, radarcol, dirs.to_vec())
                }
                None => {
                    let (map, index, statics) = (
                        map.expect("clap requires --map without --client-dir"),
                        staidx.expect("clap requires --staidx with --map"),
                        statics.expect("clap requires --statics with --map"),
                    );
                    let is_uop = map.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("uop"));
                    let format = if is_uop { ClassicMapFormat::Uop } else { ClassicMapFormat::Mul };
                    let dif_dirs: Vec<PathBuf> = map.parent().map(Path::to_path_buf).into_iter().collect();
                    let map = ClassicMapFile { format, path: map, map_index: u32::from(facet) };
                    let statics = StaticsFiles { index, statics };
                    let sources = ClassicFacetSources::from_files(u32::from(facet), map, Some(statics), &dif_dirs, difs);
                    (sources, radarcol.expect("clap requires --radarcol without --client-dir"), dif_dirs)
                }
            };
            if kr && sources.edition.is_variant() {
                eyre::bail!(
                    "{} is the variant map edition, but Kingdom Reborn has no variant facet packages; build the \
                     variant without --kr, or read the standard edition",
                    sources.map.path.display()
                );
            }
            println!("Reading facet {facet} ({} edition) from {}.", sources.edition, sources.map.path.display());
            let verdata = if use_verdata { Verdata::load_from_dirs(&verdata_dirs)? } else { None };
            let mut plane = sources.load_map_plane(size, verdata.clone())?;
            let size = plane.size_cells();
            let geometry = FacetGeometry::new(size.width, size.height);
            let statics = sources.load_statics_reader(geometry.width, geometry.height, verdata)?;
            std::fs::create_dir_all(&output_dir).wrap_err_with(|| format!("create {}", output_dir.display()))?;
            if kr {
                let mut land_map = KrLandMap::shipped();
                if let Some(fallback) = kr_fallback_land.as_deref().map(parse_number::<u16>).transpose()? {
                    let land = land_map
                        .get(fallback)
                        .ok_or_else(|| eyre::eyre!("--kr-fallback-land {fallback} is not in the land map"))?;
                    land_map = land_map.with_fallback(land);
                }
                kr_facet_encoder::encode_map_plane(&mut plane, &statics, &radarcol, &output_dir, facet, &land_map)?;
            } else {
                encode_map_plane(&mut plane, &statics, &radarcol, &output_dir, facet, sources.edition)?;
            }
            let client = if kr { "Kingdom Reborn" } else { "Enhanced Client" };
            println!(
                "Wrote {client} facet {facet} ({}x{}) to {}.",
                geometry.width,
                geometry.height,
                output_dir.display()
            );
        }
        FacetCmd::Convert(args) => crate::facet_convert::run_convert(args)?,
        FacetCmd::PatchClassic(args) => crate::facet_convert::run_patch_classic(args)?,
        FacetCmd::ListArea(args) => crate::facet_query::run_list_area(args)?,
        FacetCmd::CountStatics(args) => crate::facet_query::run_count_statics(args)?,
        FacetCmd::FindCells(args) => crate::facet_query::run_find_cells(args)?,
        FacetCmd::DumpDef { uop, facet } => {
            let package = load_package(&uop)?;
            let ids: Vec<u32> = match facet {
                Some(facet) => vec![facet],
                None => uocf::enhanced::facet_definition::CLIENT_FACET_DEFINITION_IDS.collect(),
            };
            for id in ids {
                match read_facet_definition(&package, id)? {
                    Some(definition) => print_definition(&definition),
                    None => println!("facet {id}: no entry"),
                }
            }
        }
        FacetCmd::PatchDef {
            uop,
            facet,
            name_cliloc,
            region,
            region_name_cliloc,
            region_rgb,
            region_physical_facet,
            remove_rect,
            add_rect,
            output,
        } => {
            refuse_same_file([uop.as_path()], &output, "source package")?;
            let mut package = load_package(&uop)?;
            let mut definition = read_facet_definition(&package, facet)?
                .ok_or_else(|| eyre::eyre!("{} has no definition of facet {facet}", uop.display()))?;
            if let Some(cliloc) = name_cliloc {
                definition.name_cliloc = cliloc;
            }
            if let Some(region) = region {
                let count = definition.regions.len();
                let target = definition
                    .regions
                    .get_mut(region)
                    .ok_or_else(|| eyre::eyre!("facet {facet} has {count} regions, no region {region}"))?;
                if let Some(cliloc) = region_name_cliloc {
                    target.name_cliloc = cliloc;
                }
                if let Some(rgb) = region_rgb {
                    target.rgb = parse_list::<RGB_FIELDS>(&rgb)?.map(|channel| channel as u8);
                }
                if let Some(physical) = region_physical_facet {
                    target.physical_facet = physical;
                }
                for index in remove_rect {
                    if index >= target.rects.len() {
                        eyre::bail!("region {region} has {} rects, no rect {index}", target.rects.len());
                    }
                    target.rects.remove(index);
                }
                for rect in &add_rect {
                    let [x1, y1, x2, y2] = parse_list::<RECT_FIELDS>(rect)?.map(|value| value as u32);
                    target.rects.push(FacetRect { x1, y1, x2, y2 });
                }
            }
            write_facet_definition(&mut package, &definition)?;
            write_through_temp(&output, |temp| {
                package.finalize_and_save(temp).wrap_err_with(|| format!("save {}", output.display()))
            })?;
            print_definition(&definition);
            println!("Wrote {}.", output.display());
        }
    }
    Ok(())
}

/// Opens facet package `path` in the square layout its sectors have (Enhanced Client or Kingdom Reborn).
pub(crate) fn open_facet(path: &Path, facet: u8) -> eyre::Result<EcFacetPackage> {
    let package = load_package(path)?;
    let dialect = detect_facet_dialect(&package, facet).wrap_err_with(|| format!("read {}", path.display()))?;
    EcFacetPackage::from_package_dialect(package, facet, None, dialect)
}

pub(crate) fn load_package(path: &Path) -> eyre::Result<UopPackage> {
    UopPackage::load(path).wrap_err_with(|| format!("load {}", path.display()))
}

fn print_cell(package: &mut EcFacetPackage, x: u32, y: u32) -> eyre::Result<()> {
    let sector = package.geometry().sector_of(x, y);
    let tile = package.square(x, y)?;
    match tile.kr {
        Some(kr) => println!(
            "({x}, {y}) sector {sector}: material 0x{:04x} subtype {} classic land 0x{:04x} z {}",
            tile.land_graphic, kr.subtype, kr.classic_land, tile.z
        ),
        None => println!("({x}, {y}) sector {sector}: land 0x{:04x} z {}", tile.land_graphic, tile.z),
    }
    for delimiter in &tile.delimiters {
        println!("  delimiter dir {} z {} land 0x{:04x}", delimiter.direction, delimiter.z, delimiter.graphic_id);
    }
    for (index, item) in tile.statics.iter().enumerate() {
        println!("  static {index}: graphic 0x{:04x} z {} hue {}", item.graphic_id, item.z, item.hue);
    }
    Ok(())
}

fn print_definition(definition: &FacetDefinition) {
    println!(
        "facet {}: name cliloc {}, {}x{}, unknown {:02x?}, {} regions",
        definition.facet_id,
        definition.name_cliloc,
        definition.width,
        definition.height,
        definition.unknown,
        definition.regions.len()
    );
    for (position, region) in definition.regions.iter().enumerate() {
        let rects: Vec<String> =
            region.rects.iter().map(|rect| format!("{},{}..{},{}", rect.x1, rect.y1, rect.x2, rect.y2)).collect();
        println!(
            "  region {position} (index {}): cliloc {}, rgb {:?}, physical facet {}, rects [{}]",
            region.index,
            region.name_cliloc,
            region.rgb,
            region.physical_facet,
            rects.join(" ")
        );
    }
    for issue in definition.validate() {
        println!("  issue: {issue:?}");
    }
}

/// Parses a decimal or `0x` hexadecimal number.
pub(crate) fn parse_number<T: TryFrom<i64>>(text: &str) -> eyre::Result<T> {
    let text = text.trim();
    let value = match text.strip_prefix(HEX_PREFIX) {
        Some(hex) => i64::from_str_radix(hex, HEX_RADIX),
        None => text.parse::<i64>(),
    }
    .wrap_err_with(|| format!("bad number {text:?}"))?;
    T::try_from(value).map_err(|_| eyre::eyre!("{text} is out of range"))
}

/// Parses `N` comma-separated numbers.
pub(crate) fn parse_list<const N: usize>(text: &str) -> eyre::Result<[i64; N]> {
    let values = text.split(',').map(parse_number::<i64>).collect::<eyre::Result<Vec<_>>>()?;
    values.try_into().map_err(|values: Vec<i64>| eyre::eyre!("{text:?}: expected {N} values, got {}", values.len()))
}

pub(crate) fn to_z(value: i64) -> eyre::Result<i8> {
    i8::try_from(value).map_err(|_| eyre::eyre!("z {value} is outside -128..127"))
}
