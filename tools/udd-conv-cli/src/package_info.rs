use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use log::info;

use color_eyre::eyre::{self, WrapErr};
use udd_assets::mobile_anim_ec::{
    ANIMATION_FLAG_MIRRORED, ANIMATION_FLAG_NO_SEQUENCE, ANIMATION_FLAG_UNDIRECTED,
    BODY_FLAG_FRAMES_FALLBACK, BODY_FLAG_GHOST, BODY_FLAG_NO_PLACEHOLDER, BODY_FLAG_NO_SEQUENCE,
    FRAME_HUE_ALL, FRAME_HUE_MASKED, FRAME_HUE_NONE,
};

/// Manifests of `mobile_anim_ec.uddp`: pages, animations, frames, items, source hints, bodies.
const MOBILE_ANIM_EC_METADATA_ENTRY_COUNT: usize = 6;
use udd_assets::multis::MULTI_PART_MAX_REACH;
use udd_assets::{
    HuesPackage, MobileAnimCcPackage, MobileAnimEcPackage, MultisPackage, PaperdollEcPackage, TexArtCcPackage,
    TexArtEcPackage, TexLandEcPackage, TileMetaPackage,
};
use udd_container::{
    reconstruct_stored_size, unpack_codec, unpack_type, Codec, LookupMode, UDDP_MAGIC, UDPI_MAGIC,
    UddpReader,
};

use crate::package_validate::frame_grey_mode_summary;

fn lookup_mode_name(mode: LookupMode) -> &'static str {
    match mode {
        LookupMode::VirtualPathHash => "VirtualPathHash",
        LookupMode::DenseId => "DenseId",
        LookupMode::SparseId => "SparseId",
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

fn data_type_name(data_type: u8) -> &'static str {
    match data_type {
        0 => "Unknown",
        1 => "Art",
        2 => "Anim",
        3 => "Map",
        4 => "Gump",
        5 => "GumpArt",
        6 => "Sound",
        7 => "Music",
        8 => "Multi",
        9 => "Texture",
        10 => "Light",
        11 => "Metadata",
        12 => "Sector",
        13 => "Tile",
        14 => "Static",
        15 => "Effect",
        paperdoll if paperdoll == udd_container::DataType::Paperdoll as u8 => "Paperdoll",
        _ => "Custom",
    }
}


fn page_pixel_format_name(byte_len: usize, width: u32, height: u32) -> &'static str {
    let rgba_len = width as usize * height as usize * 4;
    if byte_len == rgba_len {
        "Rgba8888"
    } else {
        "Encoded"
    }
}

fn art_upscale_summary<'a>(
    slots: impl Iterator<Item = (&'a str, u16)>,
) -> String {
    let mut buckets = BTreeMap::<(&'a str, u16), u32>::new();
    for (algorithm, factor) in slots {
        *buckets.entry((algorithm, factor.max(1))).or_default() += 1;
    }
    if buckets.is_empty() {
        return "none".to_string();
    }
    buckets
        .into_iter()
        .map(|((algorithm, factor), count)| format!("{algorithm} {factor}x={count}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn mobile_anim_page_bucket_summary(
    pages: impl Iterator<Item = (u32, u32, u32)>,
) -> String {
    let mut buckets = BTreeMap::<(u32, u32), (u32, u32)>::new();
    for (width, height, frame_count) in pages {
        let entry = buckets.entry((width, height)).or_default();
        entry.0 += 1;
        entry.1 += frame_count;
    }
    if buckets.is_empty() {
        return "none".to_string();
    }
    buckets
        .into_iter()
        .map(|((width, height), (page_count, frame_count))| {
            format!("{width}x{height}: {page_count} pages / {frame_count} frames")
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn print_known_package_summary(package: &UddpReader) -> eyre::Result<bool> {
    if let Ok(package) = TexArtCcPackage::from_uddp_package(package.clone()) {
        let populated_slots = package.slots().iter().filter(|slot| slot.is_present()).count();
        let first_page_format = package
            .pages()
            .first()
            .and_then(|page| package.read_page_bytes(page.page_index).ok().map(|data| (page, data.len())));

        let masked_pages = package.pages().iter()
            .filter(|page| package.read_page_grey_masks(page.page_index).is_ok_and(|masks| !masks.is_empty()))
            .count();

        info!("Recognized package: tex_art_cc");
        info!("Known logical files: metadata=2, textures={}, grey_masks={masked_pages}", package.pages().len());
        info!(
            "Atlas: {}x{}, gutter={}, pages={}, slots={}, populated={}",
            package.atlas_width(),
            package.atlas_height(),
            package.gutter(),
            package.pages().len(),
            package.slots().len(),
            populated_slots
        );
        info!(
            "Upscale: {}",
            art_upscale_summary(package.slots().iter().filter(|slot| slot.is_present()).map(|slot| {
                (slot.upscale_algorithm_name(), slot.upscale_factor)
            }))
        );
        if let Some((page, byte_len)) = first_page_format {
            info!(
                "Page payload format: {} (first stored page bytes={})",
                page_pixel_format_name(byte_len, page.used_width, page.used_height),
                byte_len
            );
        }
        return Ok(true);
    }

    if let Ok(package) = TexArtEcPackage::from_uddp_package(package.clone()) {
        let populated_slots = package.slots().iter().filter(|slot| slot.is_present()).count();
        info!("Recognized package: tex_art_ec");
        info!("Known logical files: metadata=2, textures={}", package.pages().len());
        info!(
            "Atlas: {}x{}, gutter={}, pages={}, slots={}, populated={}",
            package.atlas_width(),
            package.atlas_height(),
            package.gutter(),
            package.pages().len(),
            package.slots().len(),
            populated_slots
        );
        info!(
            "Upscale: {}",
            art_upscale_summary(package.slots().iter().filter(|slot| slot.is_present()).map(|slot| {
                (slot.upscale_algorithm_name(), slot.upscale_factor)
            }))
        );
        return Ok(true);
    }

    if let Ok(package) = MobileAnimCcPackage::from_uddp_package(package.clone()) {
        info!("Recognized package: mobile_anim_cc");
        info!("Known logical files: metadata=4, textures={}", package.pages().len());
        info!(
            "Atlas: max={}x{}, gutter={}, pages={}, buckets={}",
            package.atlas_width(),
            package.atlas_height(),
            package.gutter(),
            package.pages().len(),
            mobile_anim_page_bucket_summary(package.pages().iter().map(|page| {
                (page.atlas_width, page.atlas_height, page.frame_count)
            }))
        );
        info!(
            "Animations: {}, frames={}, server_bodies={}, move_action_sets={}",
            package.animations().len(),
            package.frames().len(),
            package.bodies().len(),
            package.move_action_sets().len()
        );
        // Damaged masks don't keep the rest of the package from being shown; `tool validate` refuses them.
        let grey_modes = frame_grey_mode_summary(&package).unwrap_or_else(|error| format!("{error:#}"));
        info!("Frame grey modes: {grey_modes}");
        return Ok(true);
    }

    if let Ok(package) = MobileAnimEcPackage::from_uddp_package(package.clone()) {
        info!("Recognized package: mobile_anim_ec");
        let hue_mask_pages = package.pages().iter().filter(|page| page.has_hue_mask()).count();
        info!(
            "Known logical files: metadata={MOBILE_ANIM_EC_METADATA_ENTRY_COUNT}, textures={}, hue_masks={hue_mask_pages}",
            package.pages().len()
        );
        info!(
            "Atlas: max={}x{}, gutter={}, pages={}, buckets={}",
            package.atlas_width(),
            package.atlas_height(),
            package.gutter(),
            package.pages().len(),
            mobile_anim_page_bucket_summary(package.pages().iter().map(|page| {
                (page.atlas_width, page.atlas_height, page.frame_count)
            }))
        );
        info!(
            "Animations: {}, frames={}, items={}, source_hints={}",
            package.animations().len(),
            package.frames().len(),
            package.items().len(),
            package.source_hints().len()
        );
        let animations = package.animations();
        let flagged = |flag: u16| animations.iter().filter(|animation| animation.flags & flag != 0).count();
        info!(
            "Animation records: bodies={}, aliases={}, mirrored={}, no_sequence={}, undirected={}",
            animations
                .iter()
                .map(|animation| animation.body_id)
                .collect::<BTreeSet<_>>()
                .len(),
            animations.iter().filter(|animation| animation.is_alias()).count(),
            flagged(ANIMATION_FLAG_MIRRORED),
            flagged(ANIMATION_FLAG_NO_SEQUENCE),
            flagged(ANIMATION_FLAG_UNDIRECTED),
        );
        let bodies = package.bodies();
        let body_flagged = |flag: u16| bodies.iter().filter(|body| body.flags & flag != 0).count();
        info!(
            "Body mapping: bodies={}, own_frames={}, frames_fallback={}, ghosts={}, no_placeholder={}, no_sequence={}",
            bodies.len(),
            bodies.iter().filter(|body| body.frames_body_id == body.body_id).count(),
            body_flagged(BODY_FLAG_FRAMES_FALLBACK),
            body_flagged(BODY_FLAG_GHOST),
            body_flagged(BODY_FLAG_NO_PLACEHOLDER),
            body_flagged(BODY_FLAG_NO_SEQUENCE),
        );
        let frames = package.frames();
        info!(
            "Frame hue modes: none={}, all={}, masked={}",
            frames.iter().filter(|frame| frame.hue_mode == FRAME_HUE_NONE).count(),
            frames.iter().filter(|frame| frame.hue_mode == FRAME_HUE_ALL).count(),
            frames.iter().filter(|frame| frame.hue_mode == FRAME_HUE_MASKED).count(),
        );
        return Ok(true);
    }

    if let Ok(package) = TexLandEcPackage::from_uddp_package(package.clone()) {
        let populated_slots = package.slots().iter().filter(|slot| slot.is_present()).count();
        let override_entries = package.terrain_override_actions().len();
        let override_texture_refs = package
            .terrain_override_actions()
            .keys()
            .map(|material_id| package.resolve_override_texture_slots(*material_id).len())
            .sum::<usize>();
        let resolved_override_texture_refs = package
            .terrain_override_actions()
            .keys()
            .flat_map(|material_id| package.resolve_override_texture_slots(*material_id))
            .filter(|texture| texture.runtime_slot_id.is_some())
            .count();
        let effective_slot_changes = package.effective_override_slot_changes();
        let ignore_count = package
            .terrain_override_details()
            .values()
            .filter(|details| details.ignore_code.is_some())
            .count();
        info!("Recognized package: tex_land_ec");
        info!("Known logical files: metadata>=3, textures={}", package.pages().len());
        info!(
            "Atlas: {}x{}, gutter={}, pages={}, slots={}, populated={}",
            package.atlas_width(),
            package.atlas_height(),
            package.gutter(),
            package.pages().len(),
            package.slots().len(),
            populated_slots
        );
        info!("Terrain provenance rows: {}", package.terrain_provenance().len());
        info!(
            "Terrain override metadata: entries={}, ignores={}, texture_refs={} (resolved={}), effective_slot_changes={}",
            override_entries,
            ignore_count,
            override_texture_refs,
            resolved_override_texture_refs,
            effective_slot_changes.len()
        );
        let mut override_details = package
            .terrain_override_details()
            .values()
            .collect::<Vec<_>>();
        override_details.sort_by_key(|details| details.material_id);
        for details in override_details.into_iter().take(8) {
            if let Some(ignore_code) = details.ignore_code.as_deref() {
                info!("  material {} override details: ignore={}", details.material_id, ignore_code);
            }
        }
        for change in effective_slot_changes.iter().take(8) {
            info!(
                "  material {} query {}: runtime_slot={:?} effective_slot={:?}",
                change.material_id,
                change.query_tile_id,
                change.runtime_slot_id,
                change.effective_runtime_slot_id
            );
        }
        return Ok(true);
    }

    if let Ok(package) = TileMetaPackage::from_uddp_package(package.clone()) {
        info!("Recognized package: tilemeta");
        info!("Known logical files: metadata=2");
        info!(
            "Tilemeta: land_tiles={}, item_tiles={}, item_definitions={}, classic_animations={}, enhanced_animations={}",
            package.land_tiles().len(),
            package.item_tiles().len(),
            package.item_definitions().entry_ids().count(),
            package.item_animations().classic_animations().len(),
            package.item_animations().enhanced_animations().len()
        );
        return Ok(true);
    }

    if let Ok(package) = MultisPackage::from_uddp_package(package) {
        let summary = package.summary();
        info!("Recognized package: multis");
        info!("Known logical files: metadata=1");
        info!(
            "Multis: source={}, multis={}, parts={}, not_drawn={}, flag2={}, string_ids={}",
            package.source().label(),
            summary.multis,
            summary.parts,
            summary.not_drawn_parts,
            summary.flag2_parts,
            summary.string_ids
        );
        if let Some((multi_id, part_count)) = summary.largest_multi {
            info!("Largest multi: {multi_id} ({part_count} parts)");
        }
        if let Some((multi_id, reach)) = summary.farthest_reach {
            info!(
                "Farthest part: {reach} cells from the anchor of multi {multi_id} (MULTI_PART_MAX_REACH \
                 {MULTI_PART_MAX_REACH})"
            );
        }
        return Ok(true);
    }

    if let Ok(package) = HuesPackage::from_uddp_package(package.clone()) {
        let populated = package
            .slots()
            .iter()
            .filter_map(|slot| slot.as_ref())
            .filter(|slot| slot.is_present())
            .count();
        info!("Recognized package: hues");
        info!("Known logical files: metadata=1, textures=1");
        info!(
            "Hues: slots={}, populated={}, texture={}x{}",
            package.slots().len(),
            populated,
            udd_assets::hues::HUES_TEXTURE_WIDTH,
            udd_assets::hues::HUES_TEXTURE_HEIGHT
        );
        return Ok(true);
    }

    if let Ok(package) = PaperdollEcPackage::from_uddp_package(package.clone()) {
        let masked = package.frames().iter().filter(|frame| frame.hue_mode == FRAME_HUE_MASKED).count();
        info!("Recognized package: paperdoll_ec");
        info!("Known logical files: metadata=2, frames={}, hue_masks={masked}", package.frames().len());
        for (set, header) in package.sets().iter().enumerate() {
            let frames = package.frames().iter().filter(|frame| usize::from(frame.set) == set);
            info!(
                "Set {set}: frames={}, header box=({}, {})..({}, {})",
                frames.count(),
                header.bounds.x0,
                header.bounds.y0,
                header.bounds.x1,
                header.bounds.y1
            );
        }
        let dress = package.dress_decisions();
        let dress_items = dress.decisions.iter().map(|decision| decision.item_id).collect::<std::collections::BTreeSet<_>>();
        info!(
            "Dress-layer decisions: {} over {} items, {} keeping a garment ({} garments kept in all)",
            dress.decisions.len(),
            dress_items.len(),
            dress.decisions.iter().filter(|decision| !decision.kept.is_empty()).count(),
            dress.decisions.iter().map(|decision| decision.kept.len()).sum::<usize>()
        );
        return Ok(true);
    }

    Ok(false)
}

pub fn print_package_info(path: &Path) -> eyre::Result<()> {
    let package = UddpReader::load(path).wrap_err_with(|| format!("load {}", path.display()))?;
    let header = package.header();
    let kind = match header.magic {
        UDDP_MAGIC => "UDDP",
        UDPI_MAGIC => "UDDPI",
        _ => "Unknown",
    };

    let mut codec_counts: BTreeMap<&'static str, u32> = BTreeMap::new();
    let mut type_counts: BTreeMap<u8, (u32, u64, u64)> = BTreeMap::new();
    let mut raw_total = 0u64;
    let mut stored_total = 0u64;

    for record in package.records() {
        let codec = unpack_codec(record.locator.meta32);
        let data_type = unpack_type(record.locator.meta32);
        let stored_size = reconstruct_stored_size(
            record.locator.raw_size,
            record.locator.meta32,
            record.locator.pos64,
        ) as u64;
        let raw_size = record.locator.raw_size as u64;

        *codec_counts.entry(codec_name(codec)).or_default() += 1;
        let entry = type_counts.entry(data_type).or_insert((0, 0, 0));
        entry.0 += 1;
        entry.1 += raw_size;
        entry.2 += stored_size;
        raw_total += raw_size;
        stored_total += stored_size;
    }

    info!("File: {}", path.display());
    info!("Kind: {}", kind);
    info!("Lookup mode: {}", lookup_mode_name(package.lookup_mode()));
    info!("Package bytes: {}", package.package_size_bytes());
    info!("Header file count: {}", header.file_count);
    info!("Stored package hash64: {:#018x}", package.stored_package_hash64());
    info!("Computed package hash64: {:#018x}", package.computed_package_hash64());
    match package.lookup_mode() {
        LookupMode::VirtualPathHash => info!("Logical key counts: path_hashes={}", header.file_count),
        LookupMode::DenseId | LookupMode::SparseId => info!("Logical key counts: ids={}", header.file_count),
    }

    let dictionaries = package.dictionary_records();
    info!("Dictionaries: {}", dictionaries.len());
    for (data_type, codec, size) in dictionaries {
        info!(
            "  {} ({}) : codec={}, bytes={}",
            data_type_name(data_type),
            data_type,
            codec_name(codec),
            size
        );
    }

    print_known_package_summary(&package)?;

    info!(
        "Payload totals: raw={} stored={} saved={}",
        raw_total,
        stored_total,
        raw_total.saturating_sub(stored_total)
    );

    info!("Compression:");
    for (codec, count) in codec_counts {
        info!("  {}: {} files", codec, count);
    }

    info!("Data types:");
    for (data_type, (count, raw_size, stored_size)) in type_counts {
        info!(
            "  {} ({}) : {} files, raw={}, stored={}",
            data_type_name(data_type),
            data_type,
            count,
            raw_size,
            stored_size
        );
    }

    Ok(())
}
pub fn get_package_info_string(path: &Path) -> eyre::Result<String> {
    use std::fmt::Write;
    let mut out = String::new();
    
    let package = UddpReader::load(path).wrap_err_with(|| format!("load {}", path.display()))?;
    let header = package.header();
    let kind = match header.magic {
        UDDP_MAGIC => "UDDP",
        UDPI_MAGIC => "UDDPI",
        _ => "Unknown",
    };

    let mut codec_counts: BTreeMap<&'static str, u32> = BTreeMap::new();
    let mut type_counts: BTreeMap<u8, (u32, u64, u64)> = BTreeMap::new();
    let mut raw_total = 0u64;
    let mut stored_total = 0u64;

    for record in package.records() {
        let codec = unpack_codec(record.locator.meta32);
        let data_type = unpack_type(record.locator.meta32);
        let stored_size = reconstruct_stored_size(
            record.locator.raw_size,
            record.locator.meta32,
            record.locator.pos64,
        ) as u64;
        let raw_size = record.locator.raw_size as u64;

        *codec_counts.entry(codec_name(codec)).or_default() += 1;
        let entry = type_counts.entry(data_type).or_insert((0, 0, 0));
        entry.0 += 1;
        entry.1 += raw_size;
        entry.2 += stored_size;
        raw_total += raw_size;
        stored_total += stored_size;
    }

    writeln!(out, "File: {}", path.display())?;
    writeln!(out, "Kind: {}", kind)?;
    writeln!(out, "Lookup mode: {}", lookup_mode_name(package.lookup_mode()))?;
    writeln!(out, "Package bytes: {}", package.package_size_bytes())?;
    writeln!(out, "Header file count: {}", header.file_count)?;
    writeln!(out, "Stored package hash64: {:#018x}", package.stored_package_hash64())?;
    writeln!(out, "Computed package hash64: {:#018x}", package.computed_package_hash64())?;
    match package.lookup_mode() {
        LookupMode::VirtualPathHash => writeln!(out, "Logical key counts: path_hashes={}", header.file_count)?,
        LookupMode::DenseId | LookupMode::SparseId => writeln!(out, "Logical key counts: ids={}", header.file_count)?,
    }

    let dictionaries = package.dictionary_records();
    writeln!(out, "Dictionaries: {}", dictionaries.len())?;
    for (data_type, codec, size) in dictionaries {
        writeln!(
            out,
            "  {} ({}) : codec={}, bytes={}",
            data_type_name(data_type),
            data_type,
            codec_name(codec),
            size
        )?;
    }

    // Note: print_known_package_summary still prints to stdout, 
    // but for the GUI we mostly care about the generic info or 
    // we should refactor that too.
    
    writeln!(out, "\nPayload totals: raw={} stored={} saved={}",
        raw_total,
        stored_total,
        raw_total.saturating_sub(stored_total)
    )?;

    writeln!(out, "Compression:")?;
    for (codec, count) in codec_counts {
        writeln!(out, "  {}: {} files", codec, count)?;
    }

    writeln!(out, "Data types:")?;
    for (data_type, (count, raw_size, stored_size)) in type_counts {
        writeln!(
            out,
            "  {} ({}) : {} files, raw={}, stored={}",
            data_type_name(data_type),
            data_type,
            count,
            raw_size,
            stored_size
        )?;
    }

    Ok(out)
}

/// Summarize the codecs actually selected for package entries without decoding their payloads.
pub fn packed_compression_summary(path: &Path) -> eyre::Result<String> {
    fn codecs(package: &UddpReader) -> String {
        let mut counts = BTreeMap::new();
        for record in package.records() {
            let meta = record.locator.meta32;
            let name = match unpack_codec(meta) {
                Codec::None => "uncompressed",
                Codec::ZstdNoDict if udd_container::unpack_independent_frames(meta) => "Zstd (independent frames)",
                Codec::ZstdNoDict => "Zstd",
                Codec::ZstdTypeDict => "Zstd (dictionary)",
                Codec::Lz4Hc => "LZ4 HC",
                Codec::Bc7FieldsZstd => "BC7 field split + Zstd",
                Codec::Bc7FieldsLz4Hc => "BC7 field split + LZ4 HC",
            };
            *counts.entry(name).or_insert(0usize) += 1;
        }
        if counts.is_empty() {
            return "no entries".to_owned();
        }
        counts.into_iter().map(|(codec, count)| format!("{codec} {count}")).collect::<Vec<_>>().join(", ")
    }

    let package = UddpReader::load(path).wrap_err_with(|| format!("load {}", path.display()))?;
    let storage = codecs(&package);
    let kr = udd_assets::common::open_kr_section(&package, udd_container::UddpReaderOptions::disabled())?;
    Ok(match kr {
        Some(kr) => format!("{storage}. Embedded Kingdom Reborn entries: {}", codecs(&kr)),
        None => storage,
    })
}
