use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use log::info;

use color_eyre::eyre::{self, WrapErr};
use image::{ColorType, ImageFormat};
use rayon::prelude::*;
use uot_logging::progress::{ProgressBar, ProgressStyle};
use udd_assets::{MultisPackage, TexArtCcPackage, TexArtEcPackage, TexLandEcPackage, TileMetaPackage};
use udd_assets::tex_land_ec::{
    MISSING_SLOT_ID, MISSING_TERRAIN_LAYER_INDEX, MISSING_TEXTURE_ID,
};
use udd_assets::tex_art_cc::PagePixelFormat;
use udd_assets::tilemeta::TileMetaItemAnimations;
use udd_container::{
    reconstruct_stored_size, unpack_codec, Codec, FileKey, LookupMode, UddpReader,
};

pub fn extract_package(file: &Path, output: Option<&Path>) -> eyre::Result<()> {
    let out_dir = output
        .map(Path::to_path_buf)
        .unwrap_or_else(|| default_output_dir(file));
    std::fs::create_dir_all(&out_dir)
        .wrap_err_with(|| format!("create {}", out_dir.display()))?;

    let package = UddpReader::load(file).wrap_err_with(|| format!("load {}", file.display()))?;

    if extract_tex_art_cc(&package, &out_dir)? {
        info!("Extracted tex_art_cc package to '{}'", out_dir.display());
        return Ok(());
    }
    if extract_tex_art_ec(&package, &out_dir)? {
        info!("Extracted tex_art_ec package to '{}'", out_dir.display());
        return Ok(());
    }
    if extract_tex_land_ec(&package, &out_dir)? {
        info!("Extracted tex_land_ec package to '{}'", out_dir.display());
        return Ok(());
    }
    if extract_tilemeta(&package, &out_dir)? {
        info!("Extracted tilemeta package to '{}'", out_dir.display());
        return Ok(());
    }
    if extract_multis(&package, &out_dir)? {
        info!("Extracted multis package to '{}'", out_dir.display());
        return Ok(());
    }

    extract_generic(&package, &out_dir)?;
    info!("Extracted generic package to '{}'", out_dir.display());
    Ok(())
}

fn default_output_dir(file: &Path) -> PathBuf {
    let stem = file.file_stem().and_then(|s| s.to_str()).unwrap_or("package");
    file.with_file_name(format!("{stem}.extract"))
}

fn extract_tex_art_cc(package: &UddpReader, out_dir: &Path) -> eyre::Result<bool> {
    let Ok(package) = TexArtCcPackage::from_uddp_package(package.clone()) else {
        return Ok(false);
    };

    extract_atlas_pages(
        out_dir,
        "tex_art_cc",
        package.atlas_width(),
        package.atlas_height(),
        package.gutter(),
        package.pages().iter().map(|page| AtlasPageRow {
            page_index: page.page_index,
            tile_count: page.tile_count,
            used_width: page.used_width,
            used_height: page.used_height,
            pixel_format: page.pixel_format,
        }),
        |page_index| package.read_page_rgba(page_index),
    )?;

    let mut slots_csv = String::from("art_id,kind,page_index,page_tile_index,x,y,width,height\n");
    for slot in package.slots().iter().filter(|slot| slot.is_present()) {
        let kind = if slot.is_land() { "land" } else { "static" };
        writeln!(
            slots_csv,
            "{},{},{},{},{},{},{},{}",
            slot.art_id,
            kind,
            slot.page_index,
            slot.page_tile_index,
            slot.x,
            slot.y,
            slot.width,
            slot.height
        )
        .unwrap();
    }
    write_text_file(&out_dir.join("metadata/present_slots.csv"), &slots_csv)?;
    Ok(true)
}

fn extract_tex_art_ec(package: &UddpReader, out_dir: &Path) -> eyre::Result<bool> {
    let Ok(package) = TexArtEcPackage::from_uddp_package(package.clone()) else {
        return Ok(false);
    };

    extract_atlas_pages(
        out_dir,
        "tex_art_ec",
        package.atlas_width(),
        package.atlas_height(),
        package.gutter(),
        package.pages().iter().map(|page| AtlasPageRow {
            page_index: page.page_index,
            tile_count: page.tile_count,
            used_width: page.used_width,
            used_height: page.used_height,
            pixel_format: page.pixel_format,
        }),
        |page_index| package.read_page_rgba(page_index),
    )?;

    let mut slots_csv = String::from("art_id,kind,page_index,page_tile_index,x,y,width,height\n");
    for slot in package.slots().iter().filter(|slot| slot.is_present()) {
        let kind = if slot.is_land() { "land" } else { "static" };
        writeln!(
            slots_csv,
            "{},{},{},{},{},{},{},{}",
            slot.art_id,
            kind,
            slot.page_index,
            slot.page_tile_index,
            slot.x,
            slot.y,
            slot.width,
            slot.height
        )
        .unwrap();
    }
    write_text_file(&out_dir.join("metadata/present_slots.csv"), &slots_csv)?;
    Ok(true)
}

fn extract_tex_land_ec(package: &UddpReader, out_dir: &Path) -> eyre::Result<bool> {
    let Ok(package) = TexLandEcPackage::from_uddp_package(package.clone()) else {
        return Ok(false);
    };

    extract_atlas_pages(
        out_dir,
        "tex_land_ec",
        package.atlas_width(),
        package.atlas_height(),
        package.gutter(),
        package.pages().iter().map(|page| AtlasPageRow {
            page_index: page.page_index,
            tile_count: page.tile_count,
            used_width: page.used_width,
            used_height: page.used_height,
            pixel_format: page.pixel_format,
        }),
        |page_index| package.read_page_rgba(page_index),
    )?;

    let metadata_dir = out_dir.join("metadata");
    let terrain_overrides_metadata = package.read_terrain_overrides_metadata()?;
    let terrain_override_entries = package.terrain_override_actions().len();
    let resolved_override_textures = package
        .terrain_override_actions()
        .keys()
        .flat_map(|material_id| package.resolve_override_texture_slots(*material_id))
        .collect::<Vec<_>>();
    let effective_slot_changes = package.effective_override_slot_changes();
    let ignore_count = package
        .terrain_override_details()
        .values()
        .filter(|details| details.ignore_code.is_some())
        .count();
    let summary = format!(
        "package=tex_land_ec\natlas_width={}\natlas_height={}\ngutter={}\npresent_slots={}\nterrain_provenance_rows={}\nterrain_overrides_bytes={}\nterrain_override_entries={}\nterrain_override_ignores={}\nterrain_override_texture_refs={}\nterrain_override_texture_refs_resolved={}\neffective_slot_override_materials={}\n",
        package.atlas_width(),
        package.atlas_height(),
        package.gutter(),
        package.slots().iter().filter(|slot| slot.is_present()).count(),
        package.terrain_provenance().len(),
        terrain_overrides_metadata.len(),
        terrain_override_entries,
        ignore_count,
        resolved_override_textures.len(),
        resolved_override_textures
            .iter()
            .filter(|texture| texture.runtime_slot_id.is_some())
            .count(),
        effective_slot_changes.len(),
    );
    write_text_file(&metadata_dir.join("summary.txt"), &summary)?;
    std::fs::write(metadata_dir.join("terrain_overrides.json"), terrain_overrides_metadata)?;
    if !package.terrain_override_details().is_empty() {
        let mut details = package
            .terrain_override_details()
            .values()
            .collect::<Vec<_>>();
        details.sort_by_key(|details| details.material_id);
        let mut csv = String::from("material_id,ignore_code\n");
        for details in details {
            writeln!(
                csv,
                "{},{}",
                details.material_id,
                details.ignore_code.as_deref().unwrap_or("")
            )
            .unwrap();
        }
        write_text_file(&metadata_dir.join("terrain_override_details.csv"), &csv)?;
    }
    if !resolved_override_textures.is_empty() {
        let mut csv = String::from("material_id,role,texture_id,runtime_slot_id,packed\n");
        for texture in &resolved_override_textures {
            writeln!(
                csv,
                "{},{},{},{},{}",
                texture.material_id,
                texture.role,
                texture.texture_id,
                optional_u32_csv(texture.runtime_slot_id.unwrap_or(MISSING_SLOT_ID), MISSING_SLOT_ID),
                texture.runtime_slot_id.is_some()
            )
            .unwrap();
        }
        write_text_file(&metadata_dir.join("terrain_override_textures.csv"), &csv)?;
    }
    if !effective_slot_changes.is_empty() {
        let mut csv = String::from("material_id,query_tile_id,runtime_slot_id,effective_runtime_slot_id\n");
        for change in &effective_slot_changes {
            writeln!(
                csv,
                "{},{},{},{}",
                change.material_id,
                change.query_tile_id,
                optional_u32_csv(change.runtime_slot_id.unwrap_or(MISSING_SLOT_ID), MISSING_SLOT_ID),
                optional_u32_csv(
                    change.effective_runtime_slot_id.unwrap_or(MISSING_SLOT_ID),
                    MISSING_SLOT_ID
                )
            )
            .unwrap();
        }
        write_text_file(&metadata_dir.join("terrain_effective_slot_changes.csv"), &csv)?;
    }

    let mut slots_csv = String::from("art_id,kind,page_index,page_tile_index,x,y,width,height\n");
    for slot in package.slots().iter().filter(|slot| slot.is_present()) {
        let kind = if slot.is_land() { "land" } else { "static" };
        writeln!(
            slots_csv,
            "{},{},{},{},{},{},{},{}",
            slot.art_id,
            kind,
            slot.page_index,
            slot.page_tile_index,
            slot.x,
            slot.y,
            slot.width,
            slot.height
        )
        .unwrap();
    }
    write_text_file(&out_dir.join("metadata/present_slots.csv"), &slots_csv)?;

    let mut provenance_csv = String::from(
        "material_id,material_name_id,alias_count_index,alias_slot_id,alias_tile_flags,selected_texture_id,canonical_slot_id,selected_layer_index,selected_texture_repetition,primary_texture_id,primary_layer_index,layer_class,selected_layer_role\n",
    );
    for record in package.terrain_provenance() {
        writeln!(
            provenance_csv,
            "{},{},{},{},{},{},{},{},{},{},{},{},{}",
            record.material_id,
            record.material_name_id,
            record.alias_count_index,
            record.alias_slot_id,
            record.alias_tile_flags,
            optional_u32_csv(record.selected_texture_id, MISSING_TEXTURE_ID),
            optional_u32_csv(record.canonical_slot_id, MISSING_SLOT_ID),
            optional_u32_csv(record.selected_layer_index, MISSING_TERRAIN_LAYER_INDEX),
            record.selected_texture_repetition,
            optional_u32_csv(record.primary_texture_id, MISSING_TEXTURE_ID),
            optional_u32_csv(record.primary_layer_index, MISSING_TERRAIN_LAYER_INDEX),
            record.layer_class.as_str(),
            record.selected_layer_role.map_or("", |role| role.as_str())
        )
        .unwrap();
    }
    write_text_file(&out_dir.join("metadata/terrain_provenance.csv"), &provenance_csv)?;
    Ok(true)
}

/// `metadata/summary.txt` and every part of every multi in `metadata/multi_parts.csv`, its string ids separated by
/// spaces.
fn extract_multis(package: &UddpReader, out_dir: &Path) -> eyre::Result<bool> {
    let Ok(package) = MultisPackage::from_uddp_package(package) else {
        return Ok(false);
    };
    let metadata_dir = out_dir.join("metadata");
    std::fs::create_dir_all(&metadata_dir).wrap_err_with(|| format!("create {}", metadata_dir.display()))?;

    let summary = package.summary();
    let mut text = format!(
        "package=multis\nsource={}\nmultis={}\nparts={}\nnot_drawn_parts={}\nflag2_parts={}\nstring_ids={}\n",
        package.source().label(),
        summary.multis,
        summary.parts,
        summary.not_drawn_parts,
        summary.flag2_parts,
        summary.string_ids
    );
    if let Some((multi_id, part_count)) = summary.largest_multi {
        writeln!(text, "largest_multi={multi_id} ({part_count} parts)")?;
    }
    if let Some((multi_id, reach)) = summary.farthest_reach {
        writeln!(text, "farthest_reach={reach} (multi {multi_id})")?;
    }
    write_text_file(&metadata_dir.join("summary.txt"), &text)?;

    let mut parts_csv = String::from("multi_id,part_index,item_id,x,y,z,flags,flag2,drawn,string_ids\n");
    for definition in package.definitions() {
        for (part_index, part) in definition.parts.iter().enumerate() {
            let string_ids = part.string_ids.iter().map(u32::to_string).collect::<Vec<_>>().join(" ");
            writeln!(
                parts_csv,
                "{},{part_index},{},{},{},{},{},{},{},{string_ids}",
                definition.multi_id,
                part.item_id,
                part.x,
                part.y,
                part.z,
                part.flags,
                part.flag2,
                part.is_drawn()
            )?;
        }
    }
    write_text_file(&metadata_dir.join("multi_parts.csv"), &parts_csv)?;
    Ok(true)
}

fn extract_tilemeta(package: &UddpReader, out_dir: &Path) -> eyre::Result<bool> {
    let Ok(package) = TileMetaPackage::from_uddp_package(package.clone()) else {
        return Ok(false);
    };
    let metadata_dir = out_dir.join("metadata");
    std::fs::create_dir_all(&metadata_dir)
        .wrap_err_with(|| format!("create {}", metadata_dir.display()))?;

    let summary = format!(
        "package=tilemeta\nland_tiles={}\nitem_tiles={}\nclassic_animations={}\nenhanced_animations={}\n",
        package.land_tiles().len(),
        package.item_tiles().len(),
        package.item_animations().classic_animations().len(),
        package.item_animations().enhanced_animations().len(),
    );
    write_text_file(&metadata_dir.join("summary.txt"), &summary)?;

    let mut land_csv = String::from("tile_id,texture_id,tile_type,flags,radar_r,radar_g,radar_b,radar_a,name\n");
    let pb = progress_bar(
        (package.land_tiles().len() + package.item_tiles().len()) as u64,
        "extracting tilemeta",
    );
    for tile in package.land_tiles() {
        pb.inc(1);
        writeln!(
            land_csv,
            "{},{},{},{},{},{},{},{},{}",
            tile.tile_id,
            tile.texture_id,
            tile.tile_type,
            tile.flags,
            tile.radar_color[0],
            tile.radar_color[1],
            tile.radar_color[2],
            tile.radar_color[3],
            csv_escape(tile.name_ascii())
        )
        .unwrap();
    }
    write_text_file(&out_dir.join("land_tiles.csv"), &land_csv)?;

    let mut item_csv = String::from("tile_id,weight,quality,quantity,hue_extra,flags,anim_id,stacking_offset,value,height,radar_r,radar_g,radar_b,radar_a,name,ec_texture_id,ec_start_x,ec_start_y,cc_texture_id,cc_start_x,cc_start_y\n");
    for tile in package.item_tiles() {
        pb.inc(1);
        writeln!(
            item_csv,
            "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
            tile.tile_id,
            tile.weight,
            tile.quality,
            tile.quantity,
            tile.hue_extra,
            tile.flags,
            tile.anim_id,
            tile.stacking_offset,
            tile.value,
            tile.height,
            tile.radar_color[0],
            tile.radar_color[1],
            tile.radar_color[2],
            tile.radar_color[3],
            csv_escape(tile.name_ascii()),
            tile.ec_texture_id,
            tile.ec_start_x,
            tile.ec_start_y,
            tile.cc_texture_id,
            tile.cc_start_x,
            tile.cc_start_y
        )
        .unwrap();
    }
    pb.finish_with_message("Tilemeta extracted");
    write_text_file(&out_dir.join("item_tiles.csv"), &item_csv)?;

    let (classic_csv, enhanced_csv) = item_animation_csvs(package.item_animations());
    write_text_file(&out_dir.join("classic_item_animations.csv"), &classic_csv)?;
    write_text_file(&out_dir.join("enhanced_item_animations.csv"), &enhanced_csv)?;
    Ok(true)
}

/// The `animdata.mul` and the `AnimationDefinition.uop` records as CSV, each frame list as item ids between spaces. The
/// Classic interval is in the file's unit.
fn item_animation_csvs(animations: &TileMetaItemAnimations) -> (String, String) {
    let list = |frames: &[u32]| frames.iter().map(u32::to_string).collect::<Vec<_>>().join(" ");
    let mut classic_csv = String::from("tile_id,frame_interval,phase,start_index,frames\n");
    for record in animations.classic_animations() {
        writeln!(classic_csv, "{},{},{},{},{}", record.tile_id, record.frame_interval, record.phase,
            record.start_index, list(animations.classic_frames(record))).unwrap();
    }
    let mut enhanced_csv = String::from("tile_id,frame_interval_seconds,frames\n");
    for record in animations.enhanced_animations() {
        writeln!(enhanced_csv, "{},{},{}", record.tile_id, record.frame_interval,
            list(animations.enhanced_frames(record))).unwrap();
    }
    (classic_csv, enhanced_csv)
}

fn extract_generic(package: &UddpReader, out_dir: &Path) -> eyre::Result<()> {
    let payload_dir = out_dir.join("payloads");
    std::fs::create_dir_all(&payload_dir)
        .wrap_err_with(|| format!("create {}", payload_dir.display()))?;

    let records = package.records();
    let pb = progress_bar(records.len() as u64, "extracting payloads");
    let extracted_records = records
        .par_iter()
        .map(|record| -> eyre::Result<String> {
            let (key_name, data) = match record.key {
                FileKey::PathHash(path_hash) => (
                    format!("path_hash_{path_hash:016x}"),
                    package.read_file_by_path_hash(path_hash)?,
                ),
                FileKey::Id(id) => match package.lookup_mode() {
                    LookupMode::DenseId => (format!("id_{id:08}"), package.read_file_by_dense_id(id)?),
                    LookupMode::SparseId => (format!("id_{id:08}"), package.read_file_by_sparse_id(id)?),
                    LookupMode::VirtualPathHash => {
                        unreachable!("path hash packages should not expose id keys")
                    }
                },
            };

            std::fs::write(payload_dir.join(format!("{key_name}.bin")), data)
                .wrap_err_with(|| format!("write extracted payload {key_name}"))?;

            Ok(format!(
                "{},{},{},{},{}\n",
                key_name,
                record.locator.meta32 & 0x3F,
                codec_name(unpack_codec(record.locator.meta32)),
                record.locator.raw_size,
                reconstruct_stored_size(record.locator.raw_size, record.locator.meta32, record.locator.pos64)
            ))
        })
        .collect::<Vec<_>>();

    let mut records_csv = String::from("key,data_type,codec,raw_size,stored_size\n");
    for extracted_record in extracted_records {
        pb.inc(1);
        records_csv.push_str(&extracted_record?);
    }
    pb.finish_with_message("Payloads extracted");
    write_text_file(&out_dir.join("records.csv"), &records_csv)?;
    Ok(())
}

struct AtlasPageRow {
    page_index: u32,
    tile_count: u32,
    used_width: u32,
    used_height: u32,
    pixel_format: PagePixelFormat,
}

struct ExtractedAtlasPage {
    csv_row: String,
}

fn extract_atlas_pages<I, F>(
    out_dir: &Path,
    package_name: &str,
    atlas_width: u32,
    atlas_height: u32,
    gutter: u16,
    pages: I,
    read_page_rgba: F,
) -> eyre::Result<()>
where
    I: IntoIterator<Item = AtlasPageRow>,
    F: Fn(u32) -> eyre::Result<Vec<u8>> + Sync,
{
    let pages_dir = out_dir.join("pages");
    let metadata_dir = out_dir.join("metadata");
    std::fs::create_dir_all(&pages_dir)
        .wrap_err_with(|| format!("create {}", pages_dir.display()))?;
    std::fs::create_dir_all(&metadata_dir)
        .wrap_err_with(|| format!("create {}", metadata_dir.display()))?;

    let summary = format!(
        "package={package_name}\natlas_width={atlas_width}\natlas_height={atlas_height}\ngutter={gutter}\n"
    );
    write_text_file(&metadata_dir.join("summary.txt"), &summary)?;

    let pages = pages.into_iter().collect::<Vec<_>>();
    let pb = progress_bar(pages.len() as u64, &format!("extracting {package_name} pages"));
    let extracted_pages = pages
        .par_iter()
        .map(|page| -> eyre::Result<ExtractedAtlasPage> {
            let rgba = read_page_rgba(page.page_index)?;
            let png_name = format!("page_{:05}.png", page.page_index);
            write_rgba_png(&pages_dir.join(&png_name), page.used_width, page.used_height, &rgba)?;
            Ok(ExtractedAtlasPage {
                csv_row: format!(
                    "{},{},{},{},{},{}\n",
                    page.page_index,
                    page.tile_count,
                    page.used_width,
                    page.used_height,
                    page.pixel_format.extension(),
                    png_name
                ),
            })
        })
        .collect::<Vec<_>>();

    let mut pages_csv = String::from("page_index,tile_count,used_width,used_height,pixel_format,png\n");
    for extracted_page in extracted_pages {
        pb.inc(1);
        pages_csv.push_str(&extracted_page?.csv_row);
    }
    pb.finish_with_message(format!("{package_name} pages extracted"));
    write_text_file(&metadata_dir.join("pages.csv"), &pages_csv)?;
    Ok(())
}

fn progress_bar(len: u64, message: &str) -> ProgressBar {
    let pb = ProgressBar::new(len);
    pb.set_style(
        ProgressStyle::default_bar()
            .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} {msg} ({eta})")
            .unwrap()
            .progress_chars("#>-"),
    );
    pb.set_message(message.to_string());
    pb
}

fn write_rgba_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> eyre::Result<()> {
    image::save_buffer_with_format(path, rgba, width, height, ColorType::Rgba8, ImageFormat::Png)
        .wrap_err_with(|| format!("write {}", path.display()))
}

fn write_text_file(path: &Path, text: &str) -> eyre::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .wrap_err_with(|| format!("create {}", parent.display()))?;
    }
    std::fs::write(path, text).wrap_err_with(|| format!("write {}", path.display()))
}

fn csv_escape(value: &str) -> String {
    let escaped = value.replace('"', "\"\"");
    format!("\"{escaped}\"")
}

fn optional_u32_csv(value: u32, missing: u32) -> String {
    if value == missing {
        String::new()
    } else {
        value.to_string()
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

#[cfg(test)]
mod tests {
    use super::*;
    use udd_assets::tex_art_cc::{page_entry_path, PAGE_MANIFEST_ENTRY_PATH, SLOT_MANIFEST_ENTRY_PATH};
    use udd_container::{AddFileRequest, CompressionFlag, DataType, LookupMode, UddpBuilder};
    use udd_conv::bc7::{
        encode_to_bc7, expected_bc7_byte_len, Bc7EncoderBackend, ImageExtent, RawImageFormat,
        DEFAULT_BC7_RDO_LAMBDA, DEFAULT_BC7_RDO_LOOKBACK_BLOCKS,
    };
    use udd_conv::classic_sources::SourceFormatPreference;
    use udd_conv::tex_art_cc::{
        pack_tiles_into_pages, serialize_page_manifest, serialize_slot_manifest, ArtTileKind,
        DecodedArtTile, TexArtCcAtlasOptions,
    };
    use udd_conv::upscale::UpscaleFilter;

    const ATLAS_SIDE: u32 = 64;
    const TILE_SIDE: u16 = 8;
    const RGBA_BYTES: usize = 4;

    /// The packer stores BC7 pages at the full atlas size, while the page records give the smaller used size.
    #[test]
    fn extracts_a_bc7_art_page_stored_at_the_full_atlas_size() {
        let options = TexArtCcAtlasOptions {
            atlas_width: ATLAS_SIDE,
            atlas_height: ATLAS_SIDE,
            gutter: 1,
            compression: CompressionFlag::None,
            upscale: UpscaleFilter::default(),
            upscale_passes: Vec::new(),
            upscale_profile: None,
            pixel_format: PagePixelFormat::Bc7,
            bc7_rdo_lambda: DEFAULT_BC7_RDO_LAMBDA,
            bc7_rdo_lookback_blocks: DEFAULT_BC7_RDO_LOOKBACK_BLOCKS,
            source_preference: SourceFormatPreference::Uop,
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
            grey_mask: Vec::new(),
        };
        let (pages, slots) = pack_tiles_into_pages(vec![tile], 1, &options, &|_| {}).unwrap();
        let extent = ImageExtent::new(ATLAS_SIDE, ATLAS_SIDE).unwrap();
        let bc7 = encode_to_bc7(
            &pages[0].pixels,
            extent,
            RawImageFormat::Rgba8888,
            Bc7EncoderBackend::Analytical,
        )
        .unwrap();
        assert_eq!(bc7.blocks().len(), expected_bc7_byte_len(extent));
        let record = &pages[0].record;
        assert!(record.used_width < ATLAS_SIDE && record.used_height < ATLAS_SIDE);

        let page_manifest = serialize_page_manifest(&pages, &options).unwrap();
        let slot_manifest = serialize_slot_manifest(&slots, &options).unwrap();
        let page_path = page_entry_path(0, PagePixelFormat::Bc7);
        let entries: [(DataType, &str, &[u8]); 3] = [
            (DataType::Metadata, PAGE_MANIFEST_ENTRY_PATH, &page_manifest),
            (DataType::Metadata, SLOT_MANIFEST_ENTRY_PATH, &slot_manifest),
            (DataType::Texture, &page_path, bc7.blocks()),
        ];
        let mut builder = UddpBuilder::new(LookupMode::VirtualPathHash);
        for (data_type, virtual_path, data) in entries {
            builder
                .add_file(AddFileRequest {
                    data_type: data_type as u8,
                    compression: CompressionFlag::None,
                    width: 0,
                    height: 0,
                    virtual_path: Some(virtual_path),
                    path_hash64: None,
                    id: None,
                    data,
                })
                .unwrap();
        }
        let package = UddpReader::open(builder.build().unwrap()).unwrap();

        let dir = std::env::temp_dir().join(format!("udd_extract_bc7_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(extract_tex_art_cc(&package, &dir).unwrap());
        let image = image::open(dir.join("pages/page_00000.png")).unwrap().into_rgba8();
        std::fs::remove_dir_all(&dir).unwrap();

        assert_eq!(image.dimensions(), (record.used_width, record.used_height));
        assert_eq!(image.get_pixel(u32::from(TILE_SIDE) / 2 + 1, u32::from(TILE_SIDE) / 2 + 1).0, [u8::MAX; RGBA_BYTES]);
    }
}
