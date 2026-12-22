//! Build-time and runtime support for `tilemeta.uddp`.
//!
//! Unlike the atlas packages, this module is mostly metadata plumbing. Its job is to
//! normalize classic `tiledata.mul` and Enhanced Client `tileart.uop` information into
//! two dense runtime tables with stable binary layouts.
//!
//! The high-level contract is:
//! - `TileMetaLandTile` is the dense runtime record for land tile ids.
//! - `TileMetaItemTile` is the dense runtime record for item/static tile ids.
//! - the package stores those tables verbatim so runtime code can bulk-load them
//!   without interpreting the original source formats again.
//!
//! Package layout:
//! - `metadata/land.bin`: dense table for `TileMetaLandTile` entries.
//! - `metadata/items.bin`: dense table for `TileMetaItemTile` entries.
//! - `metadata/item_materials.json`: original per-item shader block parameters.
//! - `metadata/item_texture_refs.bin`: magic `TMTR`, `u32` `TILEMETA_FORMAT_VERSION`, then the texture refs.
//! - `metadata/item_definitions.bin`: the `tileart.uop` records the Enhanced paperdoll reads
//!   (`TileMetaItemDefinitions`), above 10,000,000 included.
//! - `metadata/item_lights.bin`: magic `TMIL`, `u32` `TILEMETA_FORMAT_VERSION`, `u32` count, then one
//!   `TileMetaItemLight` per item whose tileart block 3 names a light texture.
//! - `metadata/item_animations.bin`: magic `TMIA`, the frame lists of animated items of `animdata.mul` and
//!   `AnimationDefinition.uop` (`TileMetaItemAnimations`).
//!
//! Texture ref roles come from the block shader and the item position
//! (`EcMaterialStableRole::for_texture_position`); no rule reads the file name.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use color_eyre::eyre::{self, WrapErr};
use crate::progress::{ProgressBar, ProgressStyle};
use log::info;

use crate::classic_patches::{load_verdata_if_enabled, ClassicPatchOptions};
use crate::package_progress::build_and_write_package_with_progress;
use crate::source_paths::find_first_existing_file;
use crate::tex_art_ec::{
    compute_tex_art_ec_crop_adjustments_from_loaded_sources, load_tex_art_ec_sources, TexArtEcLoadedSources,
};
use udd_assets::tex_art_ec::TexArtEcCropAdjustment;
use udd_assets::mobile_anim_cc::MOB_TYPE_FLAG_USES_UOP_FRAMES;
use udd_assets::tilemeta::classic_paperdoll::TileMetaEquipConvRow;
use udd_assets::tilemeta::item_definitions::{PropertyList, STORED_PROPERTIES};
use udd_assets::tilemeta::{TileMetaClassicPaperdoll, TILEMETA_CLASSIC_PAPERDOLL_ENTRY_PATH};
use udd_assets::tilemeta::item_animations::classic_item_frames;
use udd_assets::tilemeta::{TileMetaItemAnimations, TILEMETA_ITEM_ANIMATION_ENTRY_PATH};
use uocf::classic::animdata::{AnimData, AnimDataEntry};
use uocf::classic::tables::def_files::{EquipConvDefFile, TargetsDefFile};
use udd_assets::tilemeta::{
    encode_item_lights, encode_item_texture_refs, EcMaterialLogicalFamily, TileMetaItemLight, TILEMETA_ITEM_LIGHT_ENTRY_PATH, EcMaterialPhysicalPackage,
    TileMetaTileArtRecords, TILEMETA_TILEART_RECORD_ENTRY_PATH,
    EcMaterialStableRole, TileMetaItemDefinitions, TileMetaItemTextureRef, TileMetaItemTextureRefSpan, TileMetaItemTile,
    TileMetaItemVisualKind, TileMetaLandTile, TILEMETA_ITEM_DEFINITION_ENTRY_PATH, TILEMETA_ITEM_ENTRY_PATH,
    TILEMETA_ITEM_EC_ART_FLAG_ANIMATED, TILEMETA_ITEM_EC_ART_FLAG_USE_NEW_ART, TILEMETA_ITEM_TEXTURE_FLAG_AUXILIARY,
    TILEMETA_ITEM_TEXTURE_FLAG_PRIMARY_SELECTED, TILEMETA_ITEM_TEXTURE_REF_ENTRY_PATH, TILEMETA_ITEM_TEXTURE_REF_INDEX_ENTRY_PATH,
    TILEMETA_LAND_ENTRY_PATH, TILEMETA_ITEM_MATERIAL_ENTRY_PATH,
};
use udd_container::{
    xxh64_virtual_path, AddFileRequest, CompressionFlag, DataType, LookupMode, UddpBuilder,
    UddpReader,
};
use uocf::classic::tiledata::{
    TileData, TILE_FLAG_ALPHA_BLEND, TILE_FLAG_MULTI_MOVABLE, TILE_FLAG_NO_DRAW, TILE_FLAG_NO_HOUSE,
    TILE_FLAG_NO_SHADOW, TILE_FLAG_PIXEL_BLEED, TILE_FLAG_PLAY_ANIM_ONCE, TILE_FLAG_ROTATED,
};
use uocf::classic::verdata::Verdata;
use uocf::enhanced::animation_definition::{
    AnimationDefinitionCollection, ANIMATION_DEFINITION_UOP_NAME, MOBILE_ANIMATION_DEFINITION_BASE,
};
use uocf::enhanced::mobile_body::MOBILE_DEFINITION_BASE;
use uocf::enhanced::paperdoll::NamedTileArt;
use uocf::enhanced::tileart::{
    primary_texture_position, ArtData, PropertyKey, TaeAppearanceFilter, TaeFlag, TextureItem, TileArtEntry,
    LIGHT_TEXTURE_BLOCK_INDEX,
};
use uocf::ec_material_axes::EcLogicalFamily;
use uocf::uop_container::package::UopPackage;

pub struct TileMetaBuildOptions {
    /// When `true`, use radar colors from `tileart.uop` (EC data).
    /// When `false`, use radar colors from `radarcol.mul` (Classic data).
    pub use_ec_radarcol: bool,
    pub classic_patches: ClassicPatchOptions,
    pub package_compression: CompressionFlag,
    /// Whether the Enhanced files have an `AnimationDefinition.uop` to read the item animations from. The Kingdom
    /// Reborn files rebuilt from `kr_delta.uddp` do not: their Enhanced table is left empty without a warning.
    pub enhanced_item_animations: bool,
}

impl Default for TileMetaBuildOptions {
    fn default() -> Self {
        Self {
            use_ec_radarcol: false,
            classic_patches: ClassicPatchOptions::default(),
            package_compression: CompressionFlag::ZstdNoDict,
            enhanced_item_animations: true,
        }
    }
}

struct BuiltTileMetaTables {
    land_tiles: Vec<TileMetaLandTile>,
    item_tiles: Vec<TileMetaItemTile>,
    item_texture_ref_spans: Vec<TileMetaItemTextureRefSpan>,
    item_texture_refs: Vec<TileMetaItemTextureRef>,
    item_materials: std::collections::BTreeMap<u32, Vec<uocf::enhanced::tileart::ArtMaterial>>,
    item_definitions: TileMetaItemDefinitions,
    item_lights: Vec<TileMetaItemLight>,
    /// Every `tileart.uop` record, byte for byte.
    tileart_records: TileMetaTileArtRecords,
    classic_paperdoll: TileMetaClassicPaperdoll,
    item_animations: TileMetaItemAnimations,
    package_compression: CompressionFlag,
}

/// The Classic client's files its paperdoll gump reads besides tileart (`uocf::classic::ui::paperdoll_gump`).
const MOBTYPES_FILE_NAME: &str = "mobtypes.txt";
const EQUIPCONV_FILE_NAME: &str = "Equipconv.def";
const GUMP_DEF_FILE_NAME: &str = "gump.def";

/// The Classic paperdoll's tables from the first of `cc_source_dirs` holding each file, looked up ignoring case: the
/// `mobtypes.txt` bodies with UOP frames, `Equipconv.def` and `gump.def`. A missing file gives an empty table, with a
/// warning: the Classic paperdoll then numbers every gump by the tiledata anim + 50,000.
fn build_classic_paperdoll(cc_source_dirs: &[PathBuf]) -> eyre::Result<TileMetaClassicPaperdoll> {
    let find = |name: &str| {
        let path = find_first_existing_file(cc_source_dirs, &[name]);
        if path.is_none() {
            log::warn!("tilemeta: no {name} in the Classic folder; the Classic paperdoll goes without it");
        }
        path
    };
    let uop_frame_bodies = match find(MOBTYPES_FILE_NAME) {
        Some(path) => {
            let text = std::fs::read_to_string(&path).wrap_err_with(|| format!("read {}", path.display()))?;
            crate::mobile_anim_cc::parse_mobtypes_txt(&text)
                .wrap_err_with(|| format!("{}", path.display()))?
                .into_iter()
                .filter(|record| record.flags & MOB_TYPE_FLAG_USES_UOP_FRAMES != 0)
                .map(|record| u32::from(record.body_id))
                .collect()
        }
        None => Vec::new(),
    };
    let equip_conv = match find(EQUIPCONV_FILE_NAME) {
        Some(path) => EquipConvDefFile::load(&path)?
            .records()
            .map(|record| TileMetaEquipConvRow {
                body: u32::from(record.body),
                equipment: u32::from(record.equipment),
                converted: record.converted,
                gump: record.gump,
                hue: record.hue,
            })
            .collect(),
        None => Vec::new(),
    };
    let gump_def = match find(GUMP_DEF_FILE_NAME) {
        Some(path) => TargetsDefFile::load(&path)?
            .records()
            .map(|record| {
                let hue = u16::try_from(record.value)
                    .wrap_err_with(|| format!("{}: gump {} has hue {}", path.display(), record.id, record.value))?;
                Ok((u32::from(record.id), record.client_targets().into_iter().map(u32::from).collect(), hue))
            })
            .collect::<eyre::Result<Vec<_>>>()?,
        None => Vec::new(),
    };
    let tables = TileMetaClassicPaperdoll::from_client_rows(uop_frame_bodies, equip_conv, gump_def)?;
    info!(
        "tilemeta: Classic paperdoll tables: {} bodies with UOP frames, {} Equipconv.def rows, {} gump.def rows",
        tables.uop_frame_bodies().len(),
        tables.equip_conv_rows().len(),
        tables.gump_def_rows().len(),
    );
    Ok(tables)
}

/// The Classic client's file of item animations.
const ANIMDATA_FILE_NAME: &str = "animdata.mul";

/// The frame lists of animated items: the active records of the first `animdata.mul` in `cc_source_dirs`, patched by
/// `verdata`, and the item entries of the `AnimationDefinition.uop` in `ec_source_dir`, `None` for sources that have
/// none ([`TileMetaBuildOptions::enhanced_item_animations`]). A missing file gives an empty table, with a warning: the
/// items of that client then stand still. An `animdata.mul` record the package cannot hold is left out, with one too.
fn build_item_animations(
    cc_source_dirs: &[PathBuf],
    verdata: Option<Arc<Verdata>>,
    ec_source_dir: Option<&Path>,
) -> eyre::Result<TileMetaItemAnimations> {
    let animdata = match find_first_existing_file(cc_source_dirs, &[ANIMDATA_FILE_NAME]) {
        Some(path) => Some(
            match verdata {
                Some(verdata) => AnimData::load_with_verdata(&path, verdata),
                None => AnimData::load(&path),
            }
            .wrap_err_with(|| format!("{}", path.display()))?,
        ),
        None => {
            log::warn!("tilemeta: no {ANIMDATA_FILE_NAME} in the Classic folder; no item animates in the Classic view");
            None
        }
    };
    let (classic, unfit): (Vec<&AnimDataEntry>, Vec<_>) =
        animdata.iter().flat_map(AnimData::active_entries).partition(|entry| classic_item_frames(entry).is_some());
    for entry in unfit {
        log::warn!("tilemeta: {ANIMDATA_FILE_NAME} record {:#06X} left out: its {} frames are not a list of item ids",
            entry.id, entry.frame_count);
    }

    let mut definitions = AnimationDefinitionCollection::default();
    if let Some(ec_source_dir) = ec_source_dir {
        match find_first_existing_file(&[ec_source_dir.to_path_buf()], &[ANIMATION_DEFINITION_UOP_NAME]) {
            Some(path) => definitions = AnimationDefinitionCollection::load(&path)?,
            None => log::warn!(
                "tilemeta: no {ANIMATION_DEFINITION_UOP_NAME} in the Enhanced folder; no item animates in the Enhanced view"),
        }
    }
    let mobiles = definitions.entries.split_off(&MOBILE_ANIMATION_DEFINITION_BASE);
    if !mobiles.is_empty() {
        info!("tilemeta: {ANIMATION_DEFINITION_UOP_NAME} entries {:?} left out: they are no items", mobiles.keys());
    }
    if !definitions.unnamed_hashes.is_empty() {
        log::warn!("tilemeta: {} {ANIMATION_DEFINITION_UOP_NAME} entries left out: no item id gives their name",
            definitions.unnamed_hashes.len());
    }

    let enhanced = definitions.entries.iter().map(|(&tile_id, definition)| (tile_id, definition));
    let tables = TileMetaItemAnimations::from_client_records(classic, enhanced)?;
    info!(
        "tilemeta: item animations: {} of {ANIMDATA_FILE_NAME}, {} of {ANIMATION_DEFINITION_UOP_NAME}, {} frame ids",
        tables.classic_animations().len(),
        tables.enhanced_animations().len(),
        tables.frame_ids().len(),
    );
    Ok(tables)
}

/// Map of the light texture in tileart block `LIGHT_TEXTURE_BLOCK_INDEX`: the client's lighting component reads the
/// block's first texture (`LightingTextureFileLocation`).
const LIGHT_TEXTURE_ITEM_INDEX: u8 = 0;

/// The light sprite of an item: its block-3 map-0 texture (`Data\Textures\000000NN_<name>.tga`, `TerrainTexture.uop`
/// entry NN) with the record's light scale and offsets. The clients create the light from that name alone.
fn item_light(tile_id: u32, ec_data: &ArtData) -> Option<TileMetaItemLight> {
    let texture = ec_data.texture_items.iter().flatten()
        .find(|item| item.block_index == LIGHT_TEXTURE_BLOCK_INDEX && item.item_index == LIGHT_TEXTURE_ITEM_INDEX)?;
    if texture.ec_logical_family != EcLogicalFamily::Textures {
        log::warn!("tilemeta: item {tile_id} light texture {:?} is not in Data\\Textures; no light", texture.path);
        return None;
    }
    Some(TileMetaItemLight {
        tile_id,
        light_texture_entry: texture.id,
        scale: ec_data.light_scale,
        offset_x: ec_data.light_offset_x,
        offset_y: ec_data.light_offset_y,
    })
}

/// The tiledata layer of an item: its quality, when not 0, as the Enhanced paperdoll falls back to it.
fn tiledata_layer(tiledata: &TileData, tile_id: u32) -> Option<u8> {
    let item = tiledata.item_tiles().get(usize::try_from(tile_id).ok()?)?;
    (item.quality != 0).then_some(item.quality)
}

/// Whether a paperdoll can read the `tileart.uop` record of entry `entry_id`: every record from 10,000,000 (bodies,
/// the targets of Appearance and Paperdoll values, and the default record 99999999 an item without a record takes),
/// and an item record with a stored property, an appearance filter (the Classic paperdoll reads the animation
/// filters too), or a tiledata layer (its layer when the record has no Layer).
fn paperdoll_reads(entry_id: u32, entry: &TileArtEntry, tiledata_layer: Option<u8>) -> bool {
    entry_id >= MOBILE_DEFINITION_BASE
        || tiledata_layer.is_some()
        || STORED_PROPERTIES.iter().any(|&(list, key)| match list {
            PropertyList::First => entry.property1(key).is_some(),
            PropertyList::Second => entry.property2(key).is_some(),
        })
        || !entry.appearance_vector.is_empty()
}

/// How the tileart Layer (props1 key 6) of the items compares with their tiledata layer (quality).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct LayerAgreement {
    /// Both are set and equal.
    pub agree: usize,
    /// Both are set and differ: the Enhanced paperdoll takes the tileart Layer.
    pub disagree: usize,
    /// Of `disagree`, the items tiledata flags wearable.
    pub disagree_wearable: usize,
    /// Only the tileart Layer is set.
    pub tileart_only: usize,
    /// Only the tiledata layer is set: the paperdoll falls back to it.
    pub tiledata_only: usize,
    /// Of `tiledata_only`, the items tiledata flags wearable.
    pub tiledata_only_wearable: usize,
    /// The first disagreements: (item, tileart Layer, tiledata layer).
    pub examples: Vec<(u32, u32, u8)>,
}

/// Disagreements listed in the log.
const LAYER_DISAGREEMENT_EXAMPLES: usize = 20;

impl LayerAgreement {
    fn count(&mut self, entry_id: u32, entry: &TileArtEntry, tiledata: &TileData) {
        if entry_id >= MOBILE_DEFINITION_BASE {
            return;
        }
        let wearable = usize::try_from(entry_id)
            .ok()
            .and_then(|index| tiledata.item_tiles().get(index))
            .is_some_and(|item| item.flags.wearable());
        match (entry.property1(PropertyKey::Layer), tiledata_layer(tiledata, entry_id)) {
            (Some(tileart), Some(tiledata)) if tileart == u32::from(tiledata) => self.agree += 1,
            (Some(tileart), Some(tiledata)) => {
                self.disagree += 1;
                self.disagree_wearable += usize::from(wearable);
                if self.examples.len() < LAYER_DISAGREEMENT_EXAMPLES {
                    self.examples.push((entry_id, tileart, tiledata));
                }
            }
            (Some(_), None) => self.tileart_only += 1,
            (None, Some(_)) => {
                self.tiledata_only += 1;
                self.tiledata_only_wearable += usize::from(wearable);
            }
            (None, None) => {}
        }
    }
}

/// The records of `tileart_path` the Enhanced paperdoll reads, and how their Layer compares with tiledata's.
pub fn build_item_definitions(
    tileart_path: &Path,
    tiledata: &TileData,
) -> eyre::Result<(TileMetaItemDefinitions, LayerAgreement)> {
    let package =
        UopPackage::load(tileart_path).wrap_err_with(|| format!("cannot open {}", tileart_path.display()))?;
    // The client finds a record by its entry name; a few records store another tile id than their name's.
    let named = NamedTileArt::read(&package);
    if named.unreadable > 0 {
        log::warn!(
            "tilemeta: {} tileart.uop records could not be read; the paperdoll will not find them",
            named.unreadable
        );
    }
    if named.unnamed > 0 {
        info!("tilemeta: {} tileart.uop records are named outside the ids the paperdoll looks up", named.unnamed);
    }
    if !named.renamed.is_empty() {
        info!(
            "tilemeta: {} tileart.uop entries store another tile id (entry, stored): {:?}",
            named.renamed.len(),
            named.renamed
        );
    }
    let mut agreement = LayerAgreement::default();
    for (entry_id, entry) in &named.records {
        agreement.count(*entry_id, entry, tiledata);
    }
    let definitions = TileMetaItemDefinitions::from_tileart(
        named
            .records
            .iter()
            .filter(|(entry_id, entry)| paperdoll_reads(*entry_id, entry, tiledata_layer(tiledata, *entry_id)))
            .map(|(entry_id, entry)| (*entry_id, entry)),
    )?;
    Ok((definitions, agreement))
}

pub fn classify_item_visual_kind(
    tile_id: u32,
    ec_data: Option<&ArtData>,
) -> TileMetaItemVisualKind {
    if let Some(ec_data) = ec_data {
        if ec_data.tile_type != uocf::enhanced::tileart::TileType::Static {
            return TileMetaItemVisualKind::SurfaceLike;
        }
    }

    let _ = tile_id;
    TileMetaItemVisualKind::RegularArt
}

fn read_path_entry(package: &UddpReader, path: &str) -> eyre::Result<Vec<u8>> {
    package
        .read_file_by_path_hash(xxh64_virtual_path(path))
        .wrap_err_with(|| format!("unpack {path}"))
}

/// `TILEMETA_ITEM_EC_ART_FLAG_*` bits of a tileart record. `UseNewArt` is read from `flags2`, the
/// set the client tests; the same bit in `flags1` (merged into `TileMetaItemTile::flags`) is not it.
fn ec_art_flags(art: &ArtData) -> u16 {
    let new_art = art.flags2.contains(TaeFlag::UseNewArt);
    let animated = art.flags.contains(TaeFlag::Animation) || art.flags2.contains(TaeFlag::Animation) && !new_art;
    (if new_art { TILEMETA_ITEM_EC_ART_FLAG_USE_NEW_ART } else { 0 })
        | if animated { TILEMETA_ITEM_EC_ART_FLAG_ANIMATED } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uocf::enhanced::tileart::{TextureItem, TextureType};

    #[test]
    fn use_new_art_comes_from_flags2_only() {
        let kr = ArtData { flags2: TaeFlag::UseNewArt, ..ArtData::default() };
        let flags1_only = ArtData { flags: TaeFlag::UseNewArt, ..ArtData::default() };
        assert_eq!(ec_art_flags(&kr), TILEMETA_ITEM_EC_ART_FLAG_USE_NEW_ART);
        assert_eq!(ec_art_flags(&flags1_only), 0);
        let item = TileMetaItemTile { ec_art_flags: ec_art_flags(&kr), ..bytemuck::Zeroable::zeroed() };
        assert!(item.uses_new_art());
        assert!(!<TileMetaItemTile as bytemuck::Zeroable>::zeroed().uses_new_art());
    }

    /// The Enhanced Client animates an item flagged in `flags1`, or in `flags2` unless it draws the new art.
    #[test]
    fn the_animated_flag_follows_the_enhanced_client() {
        let art = |flags, flags2| ArtData { flags, flags2, ..ArtData::default() };
        let animated = |art: &ArtData| ec_art_flags(art) & TILEMETA_ITEM_EC_ART_FLAG_ANIMATED != 0;
        let (none, animation, new_art) = (TaeFlag::empty(), TaeFlag::Animation, TaeFlag::UseNewArt);
        assert!(animated(&art(animation, none)) && animated(&art(none, animation)));
        assert!(animated(&art(animation, animation | new_art)));
        assert!(!animated(&art(none, none)) && !animated(&art(none, animation | new_art)));
    }

    /// An item light comes from the block-3 map-0 texture of the Textures family, with the record's light fields.
    #[test]
    fn item_lights_come_from_the_block_three_texture() {
        use uocf::ec_material_axes::EcLogicalFamily;
        const LANTERN: u32 = 2594;
        let light_texture = |item_index, ec_logical_family| TextureItem {
            block_index: LIGHT_TEXTURE_BLOCK_INDEX, item_index, id: 1, ec_logical_family, ..TextureItem::default()
        };
        let art = |items: Vec<TextureItem>| ArtData {
            texture_items: vec![items], light_scale: 2.0, light_offset_x: 0.0, light_offset_y: -4.5, ..ArtData::default()
        };
        let lantern = art(vec![light_texture(LIGHT_TEXTURE_ITEM_INDEX, EcLogicalFamily::Textures)]);
        assert_eq!(item_light(LANTERN, &lantern), Some(TileMetaItemLight {
            tile_id: LANTERN, light_texture_entry: 1, scale: 2.0, offset_x: 0.0, offset_y: -4.5,
        }));
        let world_art = TextureItem { block_index: EC_PRIMARY_TEXTURE_BLOCK_INDEX, ..light_texture(0, EcLogicalFamily::WorldArt) };
        assert_eq!(item_light(LANTERN, &art(vec![world_art])), None, "no block-3 texture, no light");
        assert_eq!(item_light(LANTERN, &art(vec![light_texture(1, EcLogicalFamily::Textures)])), None, "not map 0");
        assert_eq!(item_light(LANTERN, &art(vec![light_texture(0, EcLogicalFamily::WorldArt)])), None, "not a Textures path");
    }

    #[test]
    fn classic_upper_flags_survive_the_tilemeta_mapping() {
        let impassable = TaeFlag::Impassable.bits();
        let upper = TILE_FLAG_NO_HOUSE | TILE_FLAG_PIXEL_BLEED | TILE_FLAG_MULTI_MOVABLE;
        let mapped = map_cc_flags_to_tilemeta(impassable | upper);
        assert_eq!(mapped, (TaeFlag::Impassable | TaeFlag::NoHouse | TaeFlag::PixelBleed | TaeFlag::MultiMovable).bits());
        assert_eq!(map_cc_flags_to_tilemeta(TaeFlag::Unused2.bits()), 0);
    }

    /// The Classic paperdoll's tables come from the Classic folder's files as the client reads them, and a folder
    /// without them gives empty tables.
    #[test]
    fn classic_paperdoll_tables_come_from_the_classic_folder() {
        use uocf::classic::ui::paperdoll_gump::{ClassicPaperdollTables, EquipConvGump, GumpDefTarget};
        let dir = std::env::temp_dir().join(format!("tilemeta_classic_paperdoll_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("test folder");
        std::fs::write(dir.join("MobTypes.txt"), "400\tHUMAN\t20000\n666\tEQUIPMENT\t0\n666\tHUMAN\t10000\t0 # Gargoyle\n")
            .expect("mobtypes");
        std::fs::write(dir.join("equipconv.def"), "401 1249 1250 61250 0\r\n401 1249 1251 0 0\r\n").expect("equipconv");
        std::fs::write(dir.join("Gump.def"), "50759\t{50468}\t0\r\n50759\t{50469}\t1153\r\n").expect("gump.def");
        let tables = build_classic_paperdoll(&[dir.clone()]).expect("tables");
        assert_eq!(tables.uop_frame_bodies(), [666]);
        assert_eq!(tables.equip_conv(401, 1249), Some(EquipConvGump { converted: 1251, gump: 0 }));
        assert_eq!(tables.gump_def(50759), Some(GumpDefTarget { target: 50468, hue: 0 }));
        std::fs::remove_dir_all(&dir).expect("remove test folder");
        assert_eq!(build_classic_paperdoll(&[dir]).expect("no files"), TileMetaClassicPaperdoll::default());
    }

    /// The item animations come from `animdata.mul` of the Classic folder and `AnimationDefinition.uop` of the Enhanced
    /// one, the latter by entry name. A record that is no frame list and the entry of a mobile are left out, and
    /// folders without the files, or sources said to have none, give empty tables.
    #[test]
    fn item_animations_come_from_the_client_folders() {
        use uocf::classic::animdata::{ANIMDATA_CHUNK_SIZE, ANIMDATA_FRAME_COUNT};
        use uocf::enhanced::animation_definition::{AnimationDefinition, DefinitionFrame, FrameSet};
        use uocf::uop_container::file::CompressionFlag as UopCompression;
        const TORCH: u32 = 2;
        const GARBAGE: u32 = 5;
        const STORED_ID: u32 = 1;
        const INTERVAL: u8 = 3;
        const SECONDS: f32 = 0.1875;
        let dir = std::env::temp_dir().join(format!("tilemeta_item_animations_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("test folder");
        let mut animdata = AnimData::from_bytes(&[0; ANIMDATA_CHUNK_SIZE]).expect("one chunk");
        let torch = &mut animdata.entries[TORCH as usize];
        torch.frames[1] = -1;
        (torch.frame_count, torch.frame_interval) = (2, INTERVAL);
        animdata.entries[GARBAGE as usize].frame_count = ANIMDATA_FRAME_COUNT as u8 + 1;
        animdata.save(dir.join("Animdata.mul")).expect("animdata.mul");
        let frames = [TORCH, TORCH - 1].map(|tile_id| DefinitionFrame { tile_id, effects: Vec::new() }).to_vec();
        let set = FrameSet { next: None, frame_interval: SECONDS, frames };
        let definition = AnimationDefinition { stored_id: STORED_ID, start_set: 0, second_set: 0, value: 0.0,
            sets: [(0, set)].into() };
        let mut definitions = AnimationDefinitionCollection::default();
        definitions.set(TORCH, definition.clone());
        definitions.set(MOBILE_ANIMATION_DEFINITION_BASE, definition);
        let mut package = UopPackage::new_default();
        for (&id, definition) in &definitions.entries {
            package.add_file_from_memory(&definition.to_bytes().expect("entry"), &AnimationDefinition::entry_path(id),
                UopCompression::Zlib).expect("add entry");
        }
        package.finalize_and_save(&dir.join(ANIMATION_DEFINITION_UOP_NAME)).expect("AnimationDefinition.uop");

        let folders = [dir.clone()];
        let tables = build_item_animations(&folders, None, Some(&dir)).expect("tables");
        assert_eq!((tables.classic_animations().len(), tables.enhanced_animations().len()), (1, 1));
        let classic = tables.classic_animation(TORCH).expect("Classic record");
        let enhanced = tables.enhanced_animation(TORCH).expect("Enhanced record");
        assert_eq!((classic.frame_interval, enhanced.frame_interval), (INTERVAL, SECONDS));
        assert_eq!(tables.classic_frames(classic), [TORCH, TORCH - 1]);
        assert_eq!(tables.enhanced_frames(enhanced), [TORCH, TORCH - 1]);
        let classic_only = build_item_animations(&folders, None, None).expect("no Enhanced file to look for");
        assert_eq!(classic_only.classic_animations(), tables.classic_animations());
        assert!(classic_only.enhanced_animations().is_empty());
        std::fs::remove_dir_all(&dir).expect("remove test folder");
        assert_eq!(build_item_animations(&folders, None, Some(&dir)).expect("no files"), TileMetaItemAnimations::default());
    }

    #[test]
    fn source_item_materials_survive_converter_package_roundtrip() {
        let path = std::env::temp_dir().join(format!("tilemeta_materials_{}.uddp", std::process::id()));
        let material = uocf::enhanced::tileart::ArtMaterial {
            block_index: 0, shader_name: Some("UOWaterShader".to_owned()),
            technique: vec![0, 2, 0, 0], tweaks: vec![-0.01, 0.0, 0.25, -0.5], field_04: 7,
        };
        write_tilemeta_uddp(&path, BuiltTileMetaTables {
            land_tiles: Vec::new(), item_tiles: Vec::new(),
            item_texture_ref_spans: Vec::new(), item_texture_refs: Vec::new(),
            item_materials: [(6038, vec![material.clone()])].into_iter().collect(),
            item_definitions: TileMetaItemDefinitions::default(), item_lights: Vec::new(),
            tileart_records: TileMetaTileArtRecords::default(),
            classic_paperdoll: TileMetaClassicPaperdoll::default(),
            item_animations: TileMetaItemAnimations::default(),
            package_compression: CompressionFlag::ZstdNoDict,
        }).expect("write source material metadata");
        let package = udd_assets::tilemeta::TileMetaPackage::load(&path).expect("read source material metadata");
        assert_eq!(package.item_material(6038, 0), Some(&material));
        assert!(package.item_material(6038, 1).is_none());
        assert!(package.item_material(6057, 0).is_none());
        drop(package);
        std::fs::remove_file(path).expect("remove test package");
    }

    /// The definitions the converter writes are the ones the package reads, and only the records the paperdoll can
    /// reach are kept.
    #[test]
    fn item_definitions_survive_converter_package_roundtrip() {
        use uocf::enhanced::paperdoll::{PaperdollDefinition, PaperdollDefinitions};
        use uocf::enhanced::tileart::TaeProp;
        const ROBE: u32 = 7939;
        const ROBE_LAYER: u32 = 22;
        const UNWORN: u32 = 2;
        const BODY_DEFINITION: u32 = MOBILE_DEFINITION_BASE + 1;
        let robe = TileArtEntry {
            tile_id: ROBE,
            prop_vector1: vec![TaeProp { id: PropertyKey::Layer as u8, val: ROBE_LAYER }],
            ..TileArtEntry::default()
        };
        let unworn = TileArtEntry { tile_id: UNWORN, ..TileArtEntry::default() };
        let body = TileArtEntry { tile_id: BODY_DEFINITION, ..TileArtEntry::default() };
        assert!(paperdoll_reads(ROBE, &robe, None) && paperdoll_reads(BODY_DEFINITION, &body, None));
        assert!(!paperdoll_reads(UNWORN, &unworn, None) && paperdoll_reads(UNWORN, &unworn, Some(1)));

        let path = std::env::temp_dir().join(format!("tilemeta_definitions_{}.uddp", std::process::id()));
        write_tilemeta_uddp(&path, BuiltTileMetaTables {
            land_tiles: Vec::new(), item_tiles: Vec::new(),
            item_texture_ref_spans: Vec::new(), item_texture_refs: Vec::new(),
            item_materials: std::collections::BTreeMap::new(),
            item_definitions: TileMetaItemDefinitions::from_tileart([(ROBE, &robe), (BODY_DEFINITION, &body)])
                .expect("definitions"),
            item_lights: Vec::new(),
            tileart_records: TileMetaTileArtRecords::default(),
            classic_paperdoll: TileMetaClassicPaperdoll::default(),
            item_animations: TileMetaItemAnimations::default(),
            package_compression: CompressionFlag::ZstdNoDict,
        }).expect("write item definitions");
        let package = udd_assets::tilemeta::TileMetaPackage::load(&path).expect("read item definitions");
        let definitions = package.item_definitions();
        assert_eq!(definitions.entry_ids().collect::<Vec<_>>(), [ROBE, BODY_DEFINITION]);
        assert_eq!(definitions.get(ROBE).and_then(|robe| robe.property(PropertyKey::Layer)), Some(ROBE_LAYER));
        assert!(definitions.get(UNWORN).is_none());
        drop(package);
        std::fs::remove_file(path).expect("remove test package");
    }

    #[test]
    fn tileart_textures_refs_are_preserved_as_terraintexture_support() {
        assert_eq!(
            physical_package_for_tileart_texture_type(TextureType::Textures),
            EcMaterialPhysicalPackage::TerrainTexture
        );
    }

    fn water_record(items: &[(u8, u8, u32)]) -> ArtData {
        let mut art = ArtData::default();
        art.materials = vec![uocf::enhanced::tileart::ArtMaterial {
            block_index: 0, shader_name: Some(uocf::enhanced::tileart::WATER_SHADER_NAME.to_owned()), ..Default::default()
        }];
        let item = |&(block_index, item_index, id): &(u8, u8, u32)| TextureItem {
            block_index, item_index, id, texture_type: TextureType::WorldArt, ..TextureItem::default()
        };
        art.texture_items = vec![items.iter().map(item).collect()];
        art
    }

    #[test]
    fn roles_follow_the_block_shader_and_the_position_not_the_name() {
        let mut art = water_record(&[(0, 0, 2000520), (0, 1, 2000051), (0, 2, 2000530), (0, 3, 2000531)]);
        art.texture_items[0][0].path = "Data\\WorldArt\\02000520_surface.tga".to_owned();
        let roles: Vec<_> = art.texture_items[0].iter().map(|item| texture_item_role(&art, item)).collect();
        use EcMaterialStableRole as R;
        assert_eq!(roles, [R::WaterBump, R::Base, R::WaterReflection, R::WaterFourthStage]);
        assert_eq!(block_shader_name(&art, 1), None);
        art.materials[0].shader_name = Some("UOUnknownShader".to_owned());
        assert_eq!(texture_item_role(&art, &art.texture_items[0][1]), R::Unknown);
    }

    #[test]
    fn only_the_selected_block_zero_item_is_primary() {
        // Owner 1364 (stone roof): its base also feeds another map, and block 1 names
        // LegacyTexture image 1364, the legacy art set's counterpart.
        const BASE_ID: u32 = 1364;
        const OTHER_ID: u32 = 1372;
        let item = |block_index, item_index, id, texture_type| TextureItem {
            block_index, item_index, id, texture_type, ..TextureItem::default()
        };
        let mut art = ArtData::default();
        art.texture_items = vec![
            vec![item(0, 0, BASE_ID, TextureType::WorldArt),
                item(0, 1, OTHER_ID, TextureType::WorldArt),
                item(0, 2, BASE_ID, TextureType::WorldArt)],
            vec![item(1, 0, BASE_ID, TextureType::TileArtLegacy)],
        ];
        let primary = primary_ec_texture_item(&art, BASE_ID);
        assert_eq!(primary, Some((0, 0)), "no shader: position 0");
        let flagged: Vec<(u8, u8)> = art.texture_items.iter().flatten()
            .filter(|item| is_primary_selected_texture_item(item, primary, BASE_ID))
            .map(|item| (item.block_index, item.item_index)).collect();
        assert_eq!(flagged, [(0, 0), (1, 0)], "block 0 keeps only its primary item; the legacy counterpart stays primary");
        assert_eq!(primary_ec_texture_item(&art, OTHER_ID), None, "an id away from the primary position is not primary");
        assert_eq!(primary_ec_texture_item(&art, 0), None);

        let water = water_record(&[(0, 0, OTHER_ID), (0, 1, BASE_ID)]);
        assert_eq!(primary_ec_texture_item(&water, BASE_ID), Some((0, 1)), "water reads position 1");
    }
}

pub fn find_string_dictionary_path(source_dirs: &[PathBuf]) -> Option<PathBuf> {
    find_first_existing_file(source_dirs, &["string_dictionary.uop"])
}

pub fn build_tilemeta_uddp(client_dir: &Path, out_file: &Path) -> eyre::Result<()> {
    build_tilemeta_uddp_from_sources(
        &[client_dir.to_path_buf()],
        out_file,
        &TileMetaBuildOptions::default(),
    )
}

pub fn build_tilemeta_uddp_from_sources(
    source_dirs: &[PathBuf],
    out_file: &Path,
    options: &TileMetaBuildOptions,
) -> eyre::Result<()> {
    build_tilemeta_uddp_from_sources_with_progress(source_dirs, out_file, options, |_| {})
}

pub fn build_tilemeta_uddp_from_sources_with_progress(
    source_dirs: &[PathBuf],
    out_file: &Path,
    options: &TileMetaBuildOptions,
    package_progress: impl FnMut(udd_container::BuildProgress),
) -> eyre::Result<()> {
    let built = build_tilemeta_tables_from_sources(source_dirs, options, "unifying tiledata")?;

    write_tilemeta_uddp_with_progress(out_file, built, package_progress)
}

pub fn build_tilemeta_uddp_from_split_sources(
    cc_source_dir: &Path,
    ec_source_dir: &Path,
    out_file: &Path,
    options: &TileMetaBuildOptions,
) -> eyre::Result<()> {
    build_tilemeta_uddp_from_split_sources_with_progress(
        cc_source_dir,
        ec_source_dir,
        out_file,
        options,
        |_| {},
    )
}

pub fn build_tilemeta_uddp_from_split_sources_with_progress(
    cc_source_dir: &Path,
    ec_source_dir: &Path,
    out_file: &Path,
    options: &TileMetaBuildOptions,
    package_progress: impl FnMut(udd_container::BuildProgress),
) -> eyre::Result<()> {
    let built = build_tilemeta_tables_from_split_sources(
        cc_source_dir,
        ec_source_dir,
        options,
        "unifying tiledata",
    )?;

    write_tilemeta_uddp_with_progress(out_file, built, package_progress)
}

/// Builds `tilemeta.uddp` from EC sources the EC art atlas was just packed from, with the trims it recorded
/// ([`crate::tex_art_ec::TexArtEcBuildSummary::ec_crop_adjustments`]), so nothing is decoded twice.
pub fn build_tilemeta_uddp_from_split_sources_with_loaded_ec_sources(
    cc_source_dir: &Path,
    ec_sources: &TexArtEcLoadedSources,
    ec_crop_adjustments: &[Option<TexArtEcCropAdjustment>],
    out_file: &Path,
    options: &TileMetaBuildOptions,
) -> eyre::Result<()> {
    build_tilemeta_uddp_from_split_sources_with_loaded_ec_sources_with_progress(
        cc_source_dir,
        ec_sources,
        ec_crop_adjustments,
        out_file,
        options,
        |_| {},
    )
}

/// [`build_tilemeta_uddp_from_split_sources_with_loaded_ec_sources`], reporting the package write to
/// `package_progress`.
pub fn build_tilemeta_uddp_from_split_sources_with_loaded_ec_sources_with_progress(
    cc_source_dir: &Path,
    ec_sources: &TexArtEcLoadedSources,
    ec_crop_adjustments: &[Option<TexArtEcCropAdjustment>],
    out_file: &Path,
    options: &TileMetaBuildOptions,
    package_progress: impl FnMut(udd_container::BuildProgress),
) -> eyre::Result<()> {
    let built = build_tilemeta_tables_with_ec_sources(
        &[cc_source_dir.to_path_buf()],
        ec_sources,
        ec_crop_adjustments,
        options,
        "unifying tiledata",
    )?;

    write_tilemeta_uddp_with_progress(out_file, built, package_progress)
}

/// The item texture refs and item lights of the `tilemeta.uddp` these sources build, without writing it: what the
/// `tex_aux_ec.uddp` packed from it selects its textures by (`crate::tex_aux_ec::tex_aux_ec_texture_keys`).
pub(crate) fn build_item_texture_refs_and_lights(
    cc_source_dir: &Path,
    ec_sources: &TexArtEcLoadedSources,
    ec_crop_adjustments: &[Option<TexArtEcCropAdjustment>],
) -> eyre::Result<(Vec<TileMetaItemTextureRef>, Vec<TileMetaItemLight>)> {
    let built = build_tilemeta_tables_with_ec_sources(
        &[cc_source_dir.to_path_buf()],
        ec_sources,
        ec_crop_adjustments,
        &TileMetaBuildOptions::default(),
        "unifying tiledata",
    )?;
    Ok((built.item_texture_refs, built.item_lights))
}

fn write_tilemeta_uddp(out_file: &Path, built: BuiltTileMetaTables) -> eyre::Result<()> {
    write_tilemeta_uddp_with_progress(out_file, built, |_| {})
}

fn write_tilemeta_uddp_with_progress(
    out_file: &Path,
    built: BuiltTileMetaTables,
    mut package_progress: impl FnMut(udd_container::BuildProgress),
) -> eyre::Result<()> {
    let land_bytes = bytemuck::cast_slice(&built.land_tiles);
    let item_bytes = bytemuck::cast_slice(&built.item_tiles);
    let item_texture_ref_span_bytes = bytemuck::cast_slice(&built.item_texture_ref_spans);
    let item_texture_ref_bytes = encode_item_texture_refs(&built.item_texture_refs);
    let item_material_bytes = serde_json::to_vec(&built.item_materials)?;
    let item_definition_bytes = built.item_definitions.to_bytes()?;
    let item_light_bytes = encode_item_lights(&built.item_lights);
    let tileart_record_bytes = built.tileart_records.to_bytes();
    let classic_paperdoll_bytes = built.classic_paperdoll.to_bytes();
    let item_animation_bytes = built.item_animations.to_bytes();

    let mut package = UddpBuilder::new(LookupMode::VirtualPathHash);
    package.add_file(AddFileRequest {
        data_type: DataType::Metadata as u8,
        compression: built.package_compression,
        width: 0,
        height: 0,
        virtual_path: Some(TILEMETA_ITEM_MATERIAL_ENTRY_PATH),
        path_hash64: None,
        id: None,
        data: &item_material_bytes,
    })?;
    package.add_file(AddFileRequest {
        data_type: DataType::Metadata as u8,
        compression: built.package_compression,
        width: 0,
        height: 0,
        virtual_path: Some(TILEMETA_LAND_ENTRY_PATH),
        path_hash64: None,
        id: None,
        data: land_bytes,
    })?;
    package.add_file(AddFileRequest {
        data_type: DataType::Metadata as u8,
        compression: built.package_compression,
        width: 0,
        height: 0,
        virtual_path: Some(TILEMETA_ITEM_ENTRY_PATH),
        path_hash64: None,
        id: None,
        data: item_bytes,
    })?;
    package.add_file(AddFileRequest {
        data_type: DataType::Metadata as u8,
        compression: built.package_compression,
        width: 0,
        height: 0,
        virtual_path: Some(TILEMETA_ITEM_TEXTURE_REF_INDEX_ENTRY_PATH),
        path_hash64: None,
        id: None,
        data: item_texture_ref_span_bytes,
    })?;
    package.add_file(AddFileRequest {
        data_type: DataType::Metadata as u8,
        compression: built.package_compression,
        width: 0,
        height: 0,
        virtual_path: Some(TILEMETA_ITEM_TEXTURE_REF_ENTRY_PATH),
        path_hash64: None,
        id: None,
        data: &item_texture_ref_bytes,
    })?;
    package.add_file(AddFileRequest {
        data_type: DataType::Metadata as u8,
        compression: built.package_compression,
        width: 0,
        height: 0,
        virtual_path: Some(TILEMETA_ITEM_DEFINITION_ENTRY_PATH),
        path_hash64: None,
        id: None,
        data: &item_definition_bytes,
    })?;
    package.add_file(AddFileRequest {
        data_type: DataType::Metadata as u8,
        compression: built.package_compression,
        width: 0,
        height: 0,
        virtual_path: Some(TILEMETA_ITEM_LIGHT_ENTRY_PATH),
        path_hash64: None,
        id: None,
        data: &item_light_bytes,
    })?;
    package.add_file(AddFileRequest {
        data_type: DataType::Metadata as u8,
        compression: built.package_compression,
        width: 0,
        height: 0,
        virtual_path: Some(TILEMETA_TILEART_RECORD_ENTRY_PATH),
        path_hash64: None,
        id: None,
        data: &tileart_record_bytes,
    })?;
    package.add_file(AddFileRequest {
        data_type: DataType::Metadata as u8,
        compression: built.package_compression,
        width: 0,
        height: 0,
        virtual_path: Some(TILEMETA_CLASSIC_PAPERDOLL_ENTRY_PATH),
        path_hash64: None,
        id: None,
        data: &classic_paperdoll_bytes,
    })?;
    package.add_file(AddFileRequest {
        data_type: DataType::Metadata as u8,
        compression: built.package_compression,
        width: 0,
        height: 0,
        virtual_path: Some(TILEMETA_ITEM_ANIMATION_ENTRY_PATH),
        path_hash64: None,
        id: None,
        data: &item_animation_bytes,
    })?;
    build_and_write_package_with_progress(package, out_file, &mut package_progress)?;

    Ok(())
}

fn build_tilemeta_tables_from_sources(
    source_dirs: &[PathBuf],
    options: &TileMetaBuildOptions,
    progress_label: &str,
) -> eyre::Result<BuiltTileMetaTables> {
    let ec_sources = load_tex_art_ec_sources(source_dirs)?;
    let ec_crop_adjustments = compute_tex_art_ec_crop_adjustments_from_loaded_sources(&ec_sources)?;
    build_tilemeta_tables_with_ec_sources(source_dirs, &ec_sources, &ec_crop_adjustments, options, progress_label)
}

fn build_tilemeta_tables_from_split_sources(
    cc_source_dir: &Path,
    ec_source_dir: &Path,
    options: &TileMetaBuildOptions,
    progress_label: &str,
) -> eyre::Result<BuiltTileMetaTables> {
    let ec_sources = load_tex_art_ec_sources(&[ec_source_dir.to_path_buf()])?;
    let ec_crop_adjustments = compute_tex_art_ec_crop_adjustments_from_loaded_sources(&ec_sources)?;
    build_tilemeta_tables_with_ec_sources(
        &[cc_source_dir.to_path_buf()],
        &ec_sources,
        &ec_crop_adjustments,
        options,
        progress_label,
    )
}

/// Builds the tables from `tiledata.mul` (and `radarcol.mul`) in `cc_source_dirs` and the loaded EC sources. The
/// EC sampling starts are shifted by `ec_crop_adjustments`, the trims the EC art atlas applied to the same sources
/// ([`adjusted_ec_sampling_start`]).
fn build_tilemeta_tables_with_ec_sources(
    cc_source_dirs: &[PathBuf],
    ec_sources: &TexArtEcLoadedSources,
    ec_crop_adjustments: &[Option<TexArtEcCropAdjustment>],
    options: &TileMetaBuildOptions,
    progress_label: &str,
) -> eyre::Result<BuiltTileMetaTables> {
    let tiledata_path = find_first_existing_file(cc_source_dirs, &["tiledata.mul"])
        .ok_or_else(|| eyre::eyre!("missing tiledata.mul"))?;
    let radarcol_path = find_first_existing_file(cc_source_dirs, &["radarcol.mul"]);
    log::debug!(target: crate::VERBOSE_PACKAGING_TARGET, "Using tiledata.mul: {}", tiledata_path.display());
    log::debug!(target: crate::VERBOSE_PACKAGING_TARGET, "Using tileart.uop: {}", ec_sources.tileart_path.display());
    log::debug!(target: crate::VERBOSE_PACKAGING_TARGET,
        "Using string dictionary: {}", ec_sources.stringdict_path.display());
    if let Some(ref p) = radarcol_path {
        log::debug!(target: crate::VERBOSE_PACKAGING_TARGET, "Using radarcol.mul: {}", p.display());
    }

    info!("Converting Tile Metadata tables from MUL/UOP sources");

    let verdata = load_verdata_if_enabled(cc_source_dirs, &options.classic_patches)?;
    let cc_tiledata = TileData::load_with_verdata(tiledata_path.clone(), verdata.clone())?;
    let tex_art_ec = &ec_sources.art_definition;

    let cc_radarcol = if !options.use_ec_radarcol || radarcol_path.is_some() {
        if let Some(p) = radarcol_path {
            uocf::classic::radarcol::load_radarcol(&p).ok()
        } else {
            None
        }
    } else {
        None
    };

    let get_radar_color = |id: u32,
                           is_item: bool,
                           ec_radar: Option<&uocf::enhanced::tileart::TaeRadarcol>|
     -> [u8; 4] {
        if options.use_ec_radarcol {
            if let Some(ec) = ec_radar {
                return [ec.r, ec.g, ec.b, ec.a];
            }
        }

        // Fallback to radarcol.mul
        if let Some(ref colors) = cc_radarcol {
            let index = if is_item { id + 0x4000 } else { id } as usize;
            if index < colors.len() {
                let (r, g, b, a) = colors[index].as_rgba8888().components();
                return [r, g, b, a];
            }
        }

        [0, 0, 0, 0]
    };

    let mut tilemeta_land = Vec::with_capacity(cc_tiledata.land_tiles().len());
    let pb = tilemeta_progress_bar(
        (cc_tiledata.land_tiles().len() + cc_tiledata.item_tiles().len()) as u64,
        progress_label,
    );

    for tile in cc_tiledata.land_tiles() {
        pb.inc(1);
        // Land tiles in EC are not mapped via tileart.uop directly in the same way,
        // so for now we map their baseline properties.
        tilemeta_land.push(TileMetaLandTile {
            tile_id: tile.tile_id as u32,
            texture_id: tile.texture_id,
            tile_type: 0,
            _pad1: 0,
            flags: map_cc_flags_to_tilemeta(tile.flags.internal_flags),
            radar_color: get_radar_color(
                tile.tile_id as u32,
                false,
                tex_art_ec
                    .definitions
                    .get(&(tile.tile_id as u16))
                    .map(|d| &d.radar_color),
            ),
            name: tile.name,
        });
    }

    let mut tilemeta_items = Vec::with_capacity(cc_tiledata.item_tiles().len());
    let mut item_texture_ref_spans = Vec::with_capacity(cc_tiledata.item_tiles().len());
    let mut item_texture_refs = Vec::new();
    let mut unknown_shader_refs = std::collections::BTreeMap::<String, usize>::new();
    let mut item_materials = std::collections::BTreeMap::new();
    let mut item_lights = Vec::new();
    for tile in cc_tiledata.item_tiles() {
        pb.inc(1);
        let mut tile_meta_item = TileMetaItemTile {
            tile_id: tile.tile_id as u32,
            weight: tile.weight,
            quality: tile.quality,
            quantity: tile.quantity,
            hue_extra: tile.hue_extra,
            flags: map_cc_flags_to_tilemeta(tile.flags.internal_flags),
            anim_id: tile.anim_id,
            stacking_offset: tile.stacking_offset,
            value: tile.value,
            height: tile.height_raw(),
            _pad1: 0,
            ec_art_flags: 0,
            radar_color: [0, 0, 0, 0],
            name: tile.name,
            ec_texture_id: 0,
            ec_start_x: 0,
            ec_start_y: 0,
            cc_texture_id: tile.tile_id as u32,
            cc_start_x: 0,
            cc_start_y: 0,
        };

        let ref_start = u32::try_from(item_texture_refs.len())
            .map_err(|_| eyre::eyre!("tilemeta texture-ref table exceeds u32 address space"))?;

        if let Some(ec_data) = tex_art_ec.definitions.get(&(tile.tile_id as u16)) {
            if !ec_data.materials.is_empty() {
                item_materials.insert(tile.tile_id as u32, ec_data.materials.clone());
            }
            item_lights.extend(item_light(tile.tile_id as u32, ec_data));
            tile_meta_item.flags |= ec_data.flags.bits();
            tile_meta_item.ec_art_flags = ec_art_flags(ec_data);
            tile_meta_item.set_visual_kind(classify_item_visual_kind(
                tile.tile_id as u32,
                Some(ec_data),
            ));

            // Unify radar color
            tile_meta_item.radar_color =
                get_radar_color(tile.tile_id as u32, true, Some(&ec_data.radar_color));

            // Unify EC Texture
            if let Some(ec_tex) = &ec_data.ec_texture {
                tile_meta_item.ec_texture_id = ec_tex.texture_id;
                let crop_adjustment = ec_crop_adjustments.get(tile.tile_id as usize).copied().flatten();
                (tile_meta_item.ec_start_x, tile_meta_item.ec_start_y) = adjusted_ec_sampling_start(
                    tile.tile_id as u32,
                    ec_tex.start_x,
                    ec_tex.start_y,
                    crop_adjustment,
                )?;
            }

            // Unify CC Texture override
            if let Some(cc_tex) = &ec_data.cc_texture {
                tile_meta_item.cc_texture_id = cc_tex.texture_id;
                tile_meta_item.cc_start_x = cc_tex.start_x as i16;
                tile_meta_item.cc_start_y = cc_tex.start_y as i16;
            }

            let primary_item = primary_ec_texture_item(ec_data, tile_meta_item.ec_texture_id);
            item_texture_refs.extend(ec_data.texture_items.iter().flatten().map(|item| {
                let shader_name = block_shader_name(ec_data, item.block_index);
                let stable_role = EcMaterialStableRole::for_texture_position(item.block_index, shader_name, item.item_index);
                if stable_role == EcMaterialStableRole::Unknown {
                    *unknown_shader_refs.entry(shader_name.unwrap_or_default().to_owned()).or_default() += 1;
                }
                let mut flags = 0u8;
                if item.item_index != primary_texture_position(shader_name) {
                    flags |= TILEMETA_ITEM_TEXTURE_FLAG_AUXILIARY;
                }
                if is_primary_selected_texture_item(item, primary_item, tile_meta_item.ec_texture_id) {
                    flags |= TILEMETA_ITEM_TEXTURE_FLAG_PRIMARY_SELECTED;
                }

                TileMetaItemTextureRef {
                    texture_id: item.id,
                    // Use ec_logical_family (path-inferred) to populate the logical_family
                    // field; it resolves Effects/ShaderResources that the old TextureType
                    // enum left as Undefined.
                    texture_type: ec_logical_family_as_material_u8(item.ec_logical_family),
                    block_index: item.block_index,
                    item_index: item.item_index,
                    flags,
                    texture_stretch: item.texture_stretch,
                    source_kind: item.source_kind,
                    physical_package: physical_package_for_tileart_texture_type(item.texture_type)
                        as u8,
                    stable_role: stable_role as u8,
                    _reserved: 0,
                    sampler_index: item.sampler_index,
                    uv_set: item.uv_set,
                    // TODO Phase 5: populate raw_path and normalized_path sidecar fields
                    // when TileMetaItemTextureRef is extended for variable-length data.
                }
            }));
        } else {
            tile_meta_item.set_visual_kind(classify_item_visual_kind(tile.tile_id as u32, None));
        }

        let ref_len =
            u16::try_from(item_texture_refs.len() - ref_start as usize).map_err(|_| {
                eyre::eyre!(
                    "tile {} references too many EC textures for u16 span",
                    tile.tile_id
                )
            })?;
        item_texture_ref_spans.push(TileMetaItemTextureRefSpan {
            start: ref_start,
            len: ref_len,
            _pad: 0,
        });
        tilemeta_items.push(tile_meta_item);
    }
    pb.finish_with_message("Tile Metadata unified");
    for (shader_name, refs) in &unknown_shader_refs {
        log::warn!("tilemeta: {refs} texture refs in blocks with unknown shader {shader_name:?} get the Unknown role");
    }
    let (item_definitions, layers) = build_item_definitions(&ec_sources.tileart_path, &cc_tiledata)?;
    info!(
        "tilemeta: {} tileart records for the Enhanced paperdoll; item layers: {} agree, {} disagree ({} wearable \
         in tiledata; the paperdoll takes tileart's), {} only in tileart, {} only in tiledata ({} wearable)",
        item_definitions.len(),
        layers.agree,
        layers.disagree,
        layers.disagree_wearable,
        layers.tileart_only,
        layers.tiledata_only,
        layers.tiledata_only_wearable,
    );
    if !layers.examples.is_empty() {
        log::debug!(target: crate::VERBOSE_PACKAGING_TARGET,
            "tilemeta: first layer disagreements (item, tileart Layer, tiledata layer): {:?}", layers.examples);
    }
    let light_textures: std::collections::BTreeSet<u32> = item_lights.iter().map(|light| light.light_texture_entry).collect();
    info!("tilemeta: {} item lights, light textures {light_textures:?}", item_lights.len());
    let tileart_records = read_tileart_records(&ec_sources.tileart_path)?;
    info!("tilemeta: {} tileart.uop records kept byte for byte ({} bytes)", tileart_records.len(),
        tileart_records.iter().map(|(_, bytes)| bytes.len()).sum::<usize>());
    let classic_paperdoll = build_classic_paperdoll(cc_source_dirs)?;
    let ec_source_dir = ec_sources.tileart_path.parent().filter(|_| options.enhanced_item_animations);
    let item_animations = build_item_animations(cc_source_dirs, verdata, ec_source_dir)?;

    Ok(BuiltTileMetaTables {
        land_tiles: tilemeta_land,
        item_tiles: tilemeta_items,
        item_texture_ref_spans,
        item_texture_refs,
        item_materials,
        item_definitions,
        item_lights,
        tileart_records,
        classic_paperdoll,
        item_animations,
        package_compression: options.package_compression,
    })
}

/// Every record of `tileart_path` as the client stores it, parsed or not, so the package loses none of it.
fn read_tileart_records(tileart_path: &Path) -> eyre::Result<TileMetaTileArtRecords> {
    let package =
        UopPackage::load(tileart_path).wrap_err_with(|| format!("cannot open {}", tileart_path.display()))?;
    let records = uocf::enhanced::paperdoll::raw_tileart_records(&package)?;
    let unnamed = records.iter().filter(|record| record.entry_id.is_none()).count();
    if unnamed > 0 {
        info!("tilemeta: {unnamed} tileart.uop records are named outside the ids the client looks up; kept unnamed");
    }
    TileMetaTileArtRecords::new(records.iter().map(|record| (record.name_hash, record.entry_id, record.bytes.as_ref())))
}

/// Maps `EcLogicalFamily` (from `uocf::ec_material_axes`) to the numeric discriminant
/// used by `EcMaterialLogicalFamily` (from `udd_assets::tilemeta`). Both enums share the
/// same variant ordering; this function makes the conversion explicit and safe.
fn ec_logical_family_as_material_u8(family: uocf::ec_material_axes::EcLogicalFamily) -> u8 {
    use uocf::ec_material_axes::EcLogicalFamily;
    match family {
        EcLogicalFamily::Unknown => EcMaterialLogicalFamily::Unknown as u8,
        EcLogicalFamily::WorldArt => EcMaterialLogicalFamily::WorldArt as u8,
        EcLogicalFamily::TileArtLegacy => EcMaterialLogicalFamily::TileArtLegacy as u8,
        EcLogicalFamily::TileArtEnhanced => EcMaterialLogicalFamily::TileArtEnhanced as u8,
        EcLogicalFamily::Textures => EcMaterialLogicalFamily::Textures as u8,
        EcLogicalFamily::Effects => EcMaterialLogicalFamily::Effects as u8,
        EcLogicalFamily::SystemTextures => EcMaterialLogicalFamily::SystemTextures as u8,
        EcLogicalFamily::ShaderResources => EcMaterialLogicalFamily::ShaderResources as u8,
    }
}

/// Texture block the EC primary image is selected from (`ArtData::ec_texture`, the first tileart block).
const EC_PRIMARY_TEXTURE_BLOCK_INDEX: u8 = 0;

/// Shader name of block `block_index` of a record, if the block is present and named.
pub fn block_shader_name(art: &ArtData, block_index: u8) -> Option<&str> {
    art.materials.iter().find(|material| material.block_index == block_index)?.shader_name.as_deref()
}

/// Role of a tileart texture item, from its block shader and position.
pub fn texture_item_role(art: &ArtData, item: &TextureItem) -> EcMaterialStableRole {
    EcMaterialStableRole::for_texture_position(item.block_index, block_shader_name(art, item.block_index), item.item_index)
}

/// Whether a texture ref gets `PRIMARY_SELECTED`.
///
/// In the EC block only the item `ec_texture_id` was taken from is primary: the item at the block's
/// primary position. Another item of that block naming the same number reuses the image on another
/// shader map (a terrain mask, say), and `tex_aux_ec` must keep it. In the other blocks (the
/// `TileArtLegacy`/`TileArtEnhanced` art sets) an item with the same number is that set's
/// counterpart of the primary image and stays primary, as the main-texture selectors expect.
fn is_primary_selected_texture_item(item: &TextureItem, primary_item: Option<(u8, u8)>, ec_texture_id: u32) -> bool {
    if item.block_index == EC_PRIMARY_TEXTURE_BLOCK_INDEX {
        primary_item == Some((item.block_index, item.item_index))
    } else {
        ec_texture_id != 0 && item.id == ec_texture_id
    }
}

/// Returns `(block_index, item_index)` of the item `ec_texture_id` was taken from: the item at the
/// primary position of block 0 (`uocf::enhanced::tileart::primary_texture_position`), when it names
/// that id.
pub(crate) fn primary_ec_texture_item(ec_data: &ArtData, ec_texture_id: u32) -> Option<(u8, u8)> {
    if ec_texture_id == 0 {
        return None;
    }
    let position = primary_texture_position(block_shader_name(ec_data, EC_PRIMARY_TEXTURE_BLOCK_INDEX));
    ec_data.texture_items.iter().flatten()
        .find(|item| item.block_index == EC_PRIMARY_TEXTURE_BLOCK_INDEX && item.item_index == position && item.id == ec_texture_id)
        .map(|item| (item.block_index, item.item_index))
}

fn physical_package_for_tileart_texture_type(
    texture_type: uocf::enhanced::tileart::TextureType,
) -> EcMaterialPhysicalPackage {
    match texture_type {
        uocf::enhanced::tileart::TextureType::WorldArt => EcMaterialPhysicalPackage::Texture,
        uocf::enhanced::tileart::TextureType::TileArtLegacy => {
            EcMaterialPhysicalPackage::LegacyTexture
        }
        uocf::enhanced::tileart::TextureType::Textures => EcMaterialPhysicalPackage::TerrainTexture,
        uocf::enhanced::tileart::TextureType::TileArtEnhanced
        | uocf::enhanced::tileart::TextureType::Undefined => EcMaterialPhysicalPackage::Unknown,
    }
}

fn tilemeta_progress_bar(total: u64, progress_label: &str) -> ProgressBar {
    let pb = ProgressBar::new(total);
    pb.set_style(
        ProgressStyle::default_bar()
            .template(&format!(
                "{{spinner:.green}} [{{elapsed_precise}}] [{{bar:40.cyan/blue}}] {{pos}}/{{len}} {progress_label} ({{eta}})"
            ))
            .unwrap()
            .progress_chars("#>-"),
    );
    pb
}

/// The EC sampling start `tilemeta.uddp` stores for a tile: where its packed, alpha-trimmed image starts in the
/// source texture, i.e. the tileart start shifted by the top/left trim ([`TexArtEcCropAdjustment::source_left`] and
/// `source_top`, the window start clamped to the texture plus the trim). Consumers that crop the source texture at
/// this start with the packed slot's extent (the EC sprite hue masks) get the pixels the slot holds. A tile the
/// atlas did not pack from its EC texture keeps its tileart start.
pub fn adjusted_ec_sampling_start(
    tile_id: u32,
    start_x: i32,
    start_y: i32,
    adjustment: Option<TexArtEcCropAdjustment>,
) -> eyre::Result<(i16, i16)> {
    if let Some(adjustment) = adjustment {
        return Ok((adjustment.source_left, adjustment.source_top));
    }
    Ok((
        i16::try_from(start_x)
            .map_err(|_| eyre::eyre!("tile {tile_id} EC start_x {start_x} does not fit in i16"))?,
        i16::try_from(start_y)
            .map_err(|_| eyre::eyre!("tile {tile_id} EC start_y {start_y} does not fit in i16"))?,
    ))
}

/// Explicitly translates Classic Client flags into the Enhanced Client 64-bit flag space.
/// While historically many of the lower 32-bits share the same integer values across clients,
/// explicit mapping ensures no assumptions are made and allows divergent flags to be mapped
/// correctly into a single dictionary. Files from High Seas on store 64 bits, whose known upper bits
/// are carried over too ([`CC_UPPER_FLAGS_TO_TILEMETA`]).
fn map_cc_flags_to_tilemeta(cc: u64) -> u64 {
    let mut ec = 0u64;

    if (cc & 0x00000001) != 0 {
        ec |= 0x1;
    } // Background
    if (cc & 0x00000002) != 0 {
        ec |= 0x2;
    } // Weapon
    if (cc & 0x00000004) != 0 {
        ec |= 0x4;
    } // Transparent
    if (cc & 0x00000008) != 0 {
        ec |= 0x8;
    } // Translucent
    if (cc & 0x00000010) != 0 {
        ec |= 0x10;
    } // Wall
    if (cc & 0x00000020) != 0 {
        ec |= 0x20;
    } // Damaging
    if (cc & 0x00000040) != 0 {
        ec |= 0x40;
    } // Impassable
    if (cc & 0x00000080) != 0 {
        ec |= 0x80;
    } // Wet
    if (cc & 0x00000100) != 0 {
        ec |= 0x100;
    } // CC: Unknown -> EC: Ignored
    if (cc & 0x00000200) != 0 {
        ec |= 0x200;
    } // Surface
    if (cc & 0x00000400) != 0 {
        ec |= 0x400;
    } // Bridge
    if (cc & 0x00000800) != 0 {
        ec |= 0x800;
    } // Generic / Stackable
    if (cc & 0x00001000) != 0 {
        ec |= 0x1000;
    } // Window
    if (cc & 0x00002000) != 0 {
        ec |= 0x2000;
    } // NoShoot
    if (cc & 0x00004000) != 0 {
        ec |= 0x4000;
    } // ArticleA
    if (cc & 0x00008000) != 0 {
        ec |= 0x8000;
    } // ArticleAn
    if (cc & 0x00010000) != 0 {
        ec |= 0x10000;
    } // Internal / Mongen
    if (cc & 0x00020000) != 0 {
        ec |= 0x20000;
    } // Foliage
    if (cc & 0x00040000) != 0 {
        ec |= 0x40000;
    } // PartialHue
    if (cc & 0x00080000) != 0 {
        ec |= 0x80000;
    } // CC: Unknown1 -> EC: UseNewArt
    if (cc & 0x00100000) != 0 {
        ec |= 0x100000;
    } // Map
    if (cc & 0x00200000) != 0 {
        ec |= 0x200000;
    } // Container
    if (cc & 0x00400000) != 0 {
        ec |= 0x400000;
    } // Wearable
    if (cc & 0x00800000) != 0 {
        ec |= 0x800000;
    } // LightSource
    if (cc & 0x01000000) != 0 {
        ec |= 0x1000000;
    } // Animated
    if (cc & 0x02000000) != 0 {
        ec |= 0x2000000;
    } // NoDiagonal / HoverOver
    if (cc & 0x04000000) != 0 {
        ec |= 0x4000000;
    } // CC: Unknown2 -> EC: ArtUsed
    if (cc & 0x08000000) != 0 {
        ec |= 0x8000000;
    } // Armor
    if (cc & 0x10000000) != 0 {
        ec |= 0x10000000;
    } // Roof
    if (cc & 0x20000000) != 0 {
        ec |= 0x20000000;
    } // Door
    if (cc & 0x40000000) != 0 {
        ec |= 0x40000000;
    } // StairBack
    if (cc & 0x80000000) != 0 {
        ec |= 0x80000000;
    } // StairRight

    for (cc_flag, ec_flag) in CC_UPPER_FLAGS_TO_TILEMETA {
        if (cc & cc_flag) != 0 {
            ec |= ec_flag.bits();
        }
    }

    ec
}

/// The upper 32 bits of the 64-bit Classic flags that tilemeta keeps, with their Enhanced Client flag. They have
/// the EC tileart layout bit for bit; bit 38 (`TaeFlag::Unused2`) has no known meaning and is dropped.
const CC_UPPER_FLAGS_TO_TILEMETA: [(u64, TaeFlag); 8] = [
    (TILE_FLAG_NO_HOUSE, TaeFlag::NoHouse),
    (TILE_FLAG_NO_DRAW, TaeFlag::NoDraw),
    (TILE_FLAG_ROTATED, TaeFlag::Rotated),
    (TILE_FLAG_ALPHA_BLEND, TaeFlag::AlphaBlend),
    (TILE_FLAG_NO_SHADOW, TaeFlag::NoShadow),
    (TILE_FLAG_PIXEL_BLEED, TaeFlag::PixelBleed),
    (TILE_FLAG_PLAY_ANIM_ONCE, TaeFlag::PlayAnimOnce),
    (TILE_FLAG_MULTI_MOVABLE, TaeFlag::MultiMovable),
];
