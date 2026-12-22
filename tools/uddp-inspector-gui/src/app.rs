use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use serde::{Deserialize, Serialize};
use udd_assets::{AtlasCacheOptions, GumpsPackage, MobileAnimCcPackage, MobileAnimEcPackage};
use udd_assets::animation::mobile_strides::MobileAnimClips;
use udd_assets::tilemeta::{
    TileMetaItemTile, TileMetaLandTile, TILEMETA_ITEM_ENTRY_PATH, TILEMETA_LAND_ENTRY_PATH,
};
use udd_container::{
    reconstruct_stored_size,
    unpack_codec,
    unpack_offset40,
    unpack_type,
    xxh64_virtual_path, // Codec,
    FileKey,
    UddpReader,
    UddpReaderOptions,
};

use crate::logic::decoding::*;
use crate::logic::discovery::*;
use crate::logic::rendering::*;
use crate::models::*;
use crate::utils::*;

pub const MAX_INLINE_PREVIEW_WIDTH: usize = 800;
pub const MAX_INLINE_PREVIEW_HEIGHT: usize = 600;
pub const DATA_TYPE_MAP: u8 = 3;
pub const DATA_TYPE_STATIC: u8 = 14;
const MISSING_TEXTURE_ID: u32 = u32::MAX;
pub const SETTINGS_KEY: &str = "uddp_inspector_settings";

/// The settings the app keeps in its storage. Lenient app state: a key a file from another version lacks takes its
/// default, so an older file still loads.
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct AppSettings {
    pub last_package_dir: Option<PathBuf>,
    /// The folder searched for the companion packages a package lacks beside it: a tilemeta's image packages
    /// (`tex_art_ec`, `tex_aux_ec`, `tex_land_ec`) and an effects package's `hues.uddp`.
    pub companion_package_dir: Option<PathBuf>,
    /// The background of the Content Preview image (a gump, art, a texture or an atlas) and of the image window.
    pub preview_background: uot_gui::ImageBackground,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MobileAnimTreeOrder {
    BodyType,
    BodyId,
}

fn terrain_definition_path(material_id: u32) -> String {
    format!("build/terraindefinition/{material_id:08}.bin")
}

pub struct InspectorApp {
    pub settings: AppSettings,
    pub package: Option<UddpReader>,
    pub entries: Vec<EntryInfo>,
    pub atlas_pages: HashMap<u32, AtlasPageInfo>,
    pub selected_idx: Option<usize>,
    pub filter: String,
    pub hide_empty_entries: bool,
    pub package_path: Option<PathBuf>,
    pub mobile_anim_cc_package: Option<Arc<MobileAnimCcPackage>>,
    pub mobile_anim_ec_package: Option<Arc<MobileAnimEcPackage>>,
    /// The viewer of an `effects_ec.uddp` package.
    pub effects_viewer: Option<crate::ui::effects::EffectsViewer>,
    /// The measured strides of the mobile animation package.
    pub strides_panel: Option<crate::ui::strides::StridesPanel>,
    /// The RIFE in-betweens of the selected clip.
    pub in_betweens: crate::ui::in_betweens::InBetweenPreview,
    pub gumps_package: Option<Arc<GumpsPackage>>,
    /// The image packages of an open tilemeta, which its texture refs' images are read from.
    pub tilemeta_image_holders: Option<crate::logic::tilemeta_refs::ImageHolders>,
    /// The texture ref whose image the preview shows: item id and ref index.
    pub selected_texture_ref: Option<(u32, usize)>,
    pub selected_mobile_anim_index: usize,
    pub selected_mobile_anim_frame_index: usize,
    pub mobile_anim_is_playing: bool,
    pub mobile_anim_last_frame_time: f64,
    pub mobile_anim_playback_speed: f32,
    pub mobile_anim_loop: bool,
    pub mobile_anim_frame_reset_pending: bool,
    pub mobile_anim_tree_order: MobileAnimTreeOrder,
    pub mobile_anim_tree_collapse_revision: u64,

    // Virtual View state
    pub view_mode: ViewMode,
    pub virtual_entries: Vec<VirtualEntry>,
    pub virtual_material_entries: Vec<VirtualEntry>,
    pub virtual_entry_mode: VirtualEntryMode,
    pub selected_virtual_idx: Option<usize>,

    // Preview state
    pub preview_text: Option<String>,
    pub preview_texture: Option<egui::TextureHandle>,
    pub preview_texture_size: Option<[usize; 2]>,
    /// The decoded RGBA of `preview_texture` (its id), which the export writes: the image shown, a BC-coded
    /// texture's lossy pixels included.
    pub preview_rgba: Option<(egui::TextureId, Arc<[u8]>)>,
    /// The file format of the image export.
    pub export_format: uocf::image_export::ImageFileFormat,
    pub atlas_texture: Option<egui::TextureHandle>,
    pub atlas_texture_size: Option<[usize; 2]>,
    pub atlas_text: Option<String>,
    pub decoded_atlas_page_index: Option<u32>,
    pub decoded_atlas_page: Option<DecodedAtlasPage>,
    /// The stored bytes of the selected manifest page: a tile preview decodes only its rect from them, and the
    /// whole page is decoded when the Full Atlas view is shown.
    pub atlas_page_bytes: Option<(u32, Vec<u8>)>,
    pub preview_mode: PreviewModeKind,
    pub image_window_open: bool,
    pub image_window_mode: PreviewModeKind,
    pub texture_zoom: f32,
    pub focus_filter: bool,
    pub scroll_to_selected: bool,
    /// What the selected entry's last Extract did, shown under its header: the file written, or why none was.
    pub extract_outcome: Option<Result<PathBuf, String>>,
}

impl InspectorApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let settings: AppSettings = cc
            .storage
            .and_then(|s| eframe::get_value(s, SETTINGS_KEY))
            .unwrap_or_default();

        Self {
            settings,
            package: None,
            entries: Vec::new(),
            atlas_pages: HashMap::new(),
            selected_idx: None,
            filter: String::new(),
            hide_empty_entries: true,
            package_path: None,
            mobile_anim_cc_package: None,
            mobile_anim_ec_package: None,
            effects_viewer: None,
            strides_panel: None,
            in_betweens: Default::default(),
            gumps_package: None,
            tilemeta_image_holders: None,
            selected_texture_ref: None,
            selected_mobile_anim_index: 0,
            selected_mobile_anim_frame_index: 0,
            mobile_anim_is_playing: false,
            mobile_anim_last_frame_time: 0.0,
            mobile_anim_playback_speed: 1.0,
            mobile_anim_loop: true,
            mobile_anim_frame_reset_pending: true,
            mobile_anim_tree_order: MobileAnimTreeOrder::BodyType,
            mobile_anim_tree_collapse_revision: 0,
            view_mode: ViewMode::Package,
            virtual_entries: Vec::new(),
            virtual_material_entries: Vec::new(),
            virtual_entry_mode: VirtualEntryMode::Entry,
            selected_virtual_idx: None,
            preview_text: None,
            preview_texture: None,
            preview_texture_size: None,
            preview_rgba: None,
            export_format: Default::default(),
            atlas_texture: None,
            atlas_texture_size: None,
            atlas_text: None,
            decoded_atlas_page_index: None,
            decoded_atlas_page: None,
            atlas_page_bytes: None,
            preview_mode: PreviewModeKind::Entry,
            image_window_open: false,
            image_window_mode: PreviewModeKind::Entry,
            texture_zoom: 1.0,
            focus_filter: false,
            scroll_to_selected: false,
            extract_outcome: None,
        }
    }

    pub fn clear_preview_state(&mut self) {
        self.preview_text = None;
        self.preview_texture = None;
        self.preview_texture_size = None;
        self.preview_rgba = None;
        self.extract_outcome = None;
        self.atlas_texture = None;
        self.atlas_texture_size = None;
        self.atlas_text = None;
        self.decoded_atlas_page_index = None;
        self.decoded_atlas_page = None;
        self.atlas_page_bytes = None;
        self.preview_mode = PreviewModeKind::Entry;
        self.image_window_mode = PreviewModeKind::Entry;
        self.texture_zoom = 1.0;
    }

    pub fn set_preview_image(
        &mut self,
        ctx: &egui::Context,
        texture_name: &str,
        size: [usize; 2],
        pixels: &[u8],
        label: String,
    ) {
        let expected_len = size[0].saturating_mul(size[1]).saturating_mul(4);
        if size[0] == 0 || size[1] == 0 || pixels.len() != expected_len {
            self.preview_texture = None;
            self.preview_texture_size = None;
            self.preview_text = Some(format!(
                "{label}\nUnable to preview image: invalid RGBA buffer for {}x{} ({} bytes).",
                size[0],
                size[1],
                pixels.len()
            ));
            return;
        }

        let color_image = egui::ColorImage::from_rgba_unmultiplied(size, pixels);
        let texture = ctx.load_texture(texture_name, color_image, uot_gui::PIXEL_ART_TEXTURE_OPTIONS);
        self.preview_rgba = Some((texture.id(), Arc::from(pixels)));
        self.preview_texture = Some(texture);
        self.preview_texture_size = Some(size);
        self.preview_text = Some(label);
    }

    /// The decoded RGBA of the image shown (the entry or the full atlas page): width, height, pixels.
    pub fn active_preview_rgba(&self) -> Option<(u32, u32, &[u8])> {
        match self.preview_mode {
            PreviewModeKind::Entry => {
                let (texture, size) = self.preview_texture.as_ref().zip(self.preview_texture_size)?;
                let (_, rgba) = self.preview_rgba.as_ref().filter(|(id, _)| *id == texture.id())?;
                Some((u32::try_from(size[0]).ok()?, u32::try_from(size[1]).ok()?, rgba))
            }
            PreviewModeKind::Atlas => {
                self.atlas_texture.as_ref()?;
                let page = self.decoded_atlas_page.as_ref()?;
                Some((page.width, page.height, &page.rgba))
            }
        }
    }

    /*
    pub fn set_atlas_image(
        &mut self,
        ctx: &egui::Context,
        texture_name: &str,
        size: [usize; 2],
        pixels: &[u8],
        label: String,
    ) {
        let color_image = egui::ColorImage::from_rgba_unmultiplied(size, pixels);
        self.atlas_texture = Some(ctx.load_texture(texture_name, color_image, Default::default()));
        self.atlas_texture_size = Some(size);
        self.atlas_text = Some(label);
    }
    */

    pub fn active_preview_image(&self) -> Option<(&egui::TextureHandle, [usize; 2], &str)> {
        match self.preview_mode {
            PreviewModeKind::Entry => self
                .preview_texture
                .as_ref()
                .zip(self.preview_texture_size)
                .map(|(texture, size)| {
                    (
                        texture,
                        size,
                        self.preview_text.as_deref().unwrap_or("Image Preview"),
                    )
                }),
            PreviewModeKind::Atlas => self
                .atlas_texture
                .as_ref()
                .zip(self.atlas_texture_size)
                .map(|(texture, size)| {
                    (
                        texture,
                        size,
                        self.atlas_text.as_deref().unwrap_or("Full Atlas"),
                    )
                }),
        }
    }

    /// Forget the selected atlas page, its decoded pixels and its Full Atlas texture.
    fn reset_atlas_page(&mut self) {
        self.decoded_atlas_page_index = None;
        self.decoded_atlas_page = None;
        self.atlas_page_bytes = None;
        self.atlas_texture = None;
        self.atlas_texture_size = None;
        self.atlas_text = None;
    }

    fn atlas_page_format_name(&self, page_index: u32) -> &'static str {
        self.atlas_pages
            .get(&page_index)
            .map(|info| atlas_pixel_format_to_str(info.pixel_format))
            .unwrap_or("unknown")
    }

    /// The Full Atlas texture of the decoded page; the text says when the page could not be shown.
    fn load_full_atlas_texture(&mut self, ctx: &egui::Context, page_index: u32) {
        let Some(page) = self.decoded_atlas_page.as_ref() else {
            self.atlas_text = Some(format!("Full Atlas Page {page_index}: could not decode the page"));
            return;
        };
        let atlas_size = [page.width as usize, page.height as usize];
        let expected_len = atlas_size[0].saturating_mul(atlas_size[1]).saturating_mul(4);
        if atlas_size[0] == 0 || atlas_size[1] == 0 || page.rgba.len() != expected_len {
            self.atlas_text = Some(format!("Full Atlas Page {page_index}: invalid RGBA buffer"));
            return;
        }
        let atlas_image = egui::ColorImage::from_rgba_unmultiplied(atlas_size, &page.rgba);
        self.atlas_texture = Some(ctx.load_texture("full_atlas", atlas_image, uot_gui::PIXEL_ART_TEXTURE_OPTIONS));
        self.atlas_texture_size = Some(atlas_size);
        self.atlas_text = Some(format!(
            "Full Atlas Page {} (format: {})",
            page_index,
            self.atlas_page_format_name(page_index)
        ));
    }

    /// Decodes the whole selected manifest page once the Full Atlas view is shown (beside the details or in
    /// the image window); a tile preview alone decodes only its rect.
    pub fn ensure_full_atlas_texture(&mut self, ctx: &egui::Context) {
        let wants_atlas = self.preview_mode == PreviewModeKind::Atlas
            || (self.image_window_open && self.image_window_mode == PreviewModeKind::Atlas);
        // The text is set once the page was tried, shown or not.
        if !wants_atlas || self.view_mode != ViewMode::Virtual || self.atlas_text.is_some() {
            return;
        }
        let Some((page_index, bytes)) = self.atlas_page_bytes.as_ref() else { return };
        let page_index = *page_index;
        if self.decoded_atlas_page_index != Some(page_index) {
            let Some(page_info) = self.atlas_pages.get(&page_index).copied() else { return };
            self.decoded_atlas_page = decode_atlas_page(page_info, bytes.clone());
            self.decoded_atlas_page_index = self.decoded_atlas_page.is_some().then_some(page_index);
        }
        self.load_full_atlas_texture(ctx, page_index);
    }

    fn clear_entry_preview_state(&mut self) {
        self.preview_text = None;
        self.preview_texture = None;
        self.preview_texture_size = None;
        self.preview_rgba = None;
        self.preview_mode = PreviewModeKind::Entry;
        self.image_window_mode = PreviewModeKind::Entry;
        self.texture_zoom = 1.0;
    }

    fn virtual_atlas_page_index(&self, idx: usize) -> Option<u32> {
        let entry = self.active_virtual_entries().get(idx)?;
        if let VirtualEntryData::AtlasRect { page_index, .. } = entry.data {
            Some(page_index)
        } else {
            None
        }
    }

    pub fn image_for_window(&self) -> Option<(&egui::TextureHandle, [usize; 2], &str)> {
        match self.image_window_mode {
            PreviewModeKind::Entry => self
                .preview_texture
                .as_ref()
                .zip(self.preview_texture_size)
                .map(|(texture, size)| {
                    (
                        texture,
                        size,
                        self.preview_text.as_deref().unwrap_or("Image Preview"),
                    )
                }),
            PreviewModeKind::Atlas => self
                .atlas_texture
                .as_ref()
                .zip(self.atlas_texture_size)
                .map(|(texture, size)| {
                    (
                        texture,
                        size,
                        self.atlas_text.as_deref().unwrap_or("Full Atlas"),
                    )
                }),
        }
    }

    pub fn filtered_package_indices(&self) -> Vec<usize> {
        let filter_lower = self.filter.to_lowercase();
        let filter_clean = self.filter.trim().trim_start_matches("0x");
        let filter_hex = u64::from_str_radix(filter_clean, 16).ok();
        let filter_dec = self.filter.parse::<u32>().ok();

        self.entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                if self.hide_empty_entries && Self::package_entry_is_empty(entry) {
                    return false;
                }

                if self.filter.is_empty() {
                    return true;
                }

                // Match ID exactly
                if let (Some(dec), FileKey::Id(id)) = (filter_dec, entry.key) {
                    if dec == id {
                        return true;
                    }
                }

                // Match Hash exactly
                if let (Some(hex), FileKey::PathHash(h)) = (filter_hex, entry.key) {
                    if hex == h {
                        return true;
                    }
                }

                let key_str = match entry.key {
                    FileKey::Id(id) => id.to_string(),
                    FileKey::PathHash(h) => format!("0x{:016X}", h),
                };
                let type_str = data_type_to_str(entry.data_type).to_lowercase();
                key_str.contains(&self.filter) || type_str.contains(&filter_lower)
            })
            .map(|(i, _)| i)
            .collect()
    }

    pub fn filtered_virtual_indices(&self) -> Vec<usize> {
        let filter_lower = self.filter.to_lowercase();
        let filter_dec = self.filter.parse::<u32>().ok();

        self.active_virtual_entries()
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                if self.hide_empty_entries && self.virtual_entry_is_empty(entry) {
                    return false;
                }

                if self.filter.is_empty() {
                    return true;
                }

                // Match ID exactly
                if let Some(dec) = filter_dec {
                    if dec == entry.id {
                        return true;
                    }
                }

                entry.id.to_string().contains(&self.filter)
                    || entry.kind.to_lowercase().contains(&filter_lower)
                    || entry.summary.to_lowercase().contains(&filter_lower)
            })
            .map(|(i, _)| i)
            .collect()
    }

    fn package_entry_is_empty(entry: &EntryInfo) -> bool {
        entry.raw_size == 0
    }

    fn virtual_entry_is_empty(&self, entry: &VirtualEntry) -> bool {
        match &entry.data {
            VirtualEntryData::AtlasRect {
                page_index,
                width,
                height,
                ..
            } => *page_index == u32::MAX || *width == 0 || *height == 0,
            VirtualEntryData::MapBlock { source_entry_idx }
            | VirtualEntryData::StaticBlock { source_entry_idx } => self
                .entries
                .get(*source_entry_idx)
                .map(Self::package_entry_is_empty)
                .unwrap_or(true),
            _ => false,
        }
    }

    pub fn active_virtual_entries(&self) -> &[VirtualEntry] {
        if self.virtual_entry_mode == VirtualEntryMode::Material
            && !self.virtual_material_entries.is_empty()
        {
            &self.virtual_material_entries
        } else {
            &self.virtual_entries
        }
    }

    pub fn handle_keyboard_navigation(&mut self, ctx: &egui::Context) {
        if self.package.is_none() || ctx.egui_wants_keyboard_input() {
            return;
        }

        let move_prev =
            ctx.input(|i| i.key_pressed(egui::Key::ArrowUp) || i.key_pressed(egui::Key::ArrowLeft));
        let move_next = ctx
            .input(|i| i.key_pressed(egui::Key::ArrowDown) || i.key_pressed(egui::Key::ArrowRight));

        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::F)) {
            self.focus_filter = true;
        }

        let f3_next = ctx.input(|i| i.key_pressed(egui::Key::F3) && !i.modifiers.shift);
        let f3_prev = ctx.input(|i| i.key_pressed(egui::Key::F3) && i.modifiers.shift);

        if !move_prev && !move_next && !f3_next && !f3_prev {
            return;
        }

        let move_prev = move_prev || f3_prev;
        let _move_next = move_next || f3_next;

        let filtered = match self.view_mode {
            ViewMode::Package => self.filtered_package_indices(),
            ViewMode::Virtual => self.filtered_virtual_indices(),
            ViewMode::MobileAnimCc | ViewMode::MobileAnimEc => self.filtered_mobile_anim_indices(),
            // The effects tables keep their own selection.
            ViewMode::Effects => return,
        };

        if filtered.is_empty() {
            return;
        }

        let current = match self.view_mode {
            ViewMode::Package => self.selected_idx,
            ViewMode::Virtual => self.selected_virtual_idx,
            ViewMode::MobileAnimCc | ViewMode::MobileAnimEc => Some(self.selected_mobile_anim_index),
            ViewMode::Effects => None,
        };

        let current_pos = current
            .and_then(|selected| filtered.iter().position(|&idx| idx == selected))
            .unwrap_or(0);

        let target_pos = if move_prev {
            current_pos.saturating_sub(1)
        } else {
            (current_pos + 1).min(filtered.len().saturating_sub(1))
        };
        let target_idx = filtered[target_pos];

        match self.view_mode {
            ViewMode::Package => self.select_entry(ctx, target_idx),
            ViewMode::Virtual => self.select_virtual_entry(ctx, target_idx),
            ViewMode::MobileAnimCc | ViewMode::MobileAnimEc => {
                self.select_mobile_animation_entry(ctx, target_idx);
            }
            ViewMode::Effects => {}
        }
    }

    pub fn read_file_by_path(&self, reader: &UddpReader, path: &str) -> Option<Vec<u8>> {
        let hash = xxh64_virtual_path(path);
        reader.read_file_by_path_hash(hash).ok()
    }

    pub fn read_entry_payload(&self, reader: &UddpReader, entry: &EntryInfo) -> Option<Vec<u8>> {
        read_entry(reader, entry.key).ok()
    }

    pub fn open_package(&mut self, path: PathBuf) {
        let reader_options = UddpReaderOptions::enable_decoded_entry_cache();
        match UddpReader::load_with_options(&path, reader_options) {
            Ok(reader) => {
                let records = reader.records();
                self.entries = records
                    .into_iter()
                    .map(|r| EntryInfo {
                        key: r.key,
                        raw_size: r.locator.raw_size,
                        stored_size: reconstruct_stored_size(
                            r.locator.raw_size,
                            r.locator.meta32,
                            r.locator.pos64,
                        ),
                        data_type: unpack_type(r.locator.meta32),
                        codec: unpack_codec(r.locator.meta32),
                        offset: unpack_offset40(r.locator.pos64),
                    })
                    .collect();

                self.virtual_entries.clear();
                self.virtual_material_entries.clear();
                self.virtual_entry_mode = VirtualEntryMode::Entry;
                self.atlas_pages.clear();
                self.mobile_anim_cc_package = MobileAnimCcPackage::from_uddp_package_with_options(
                    reader.clone(),
                    AtlasCacheOptions::disabled(),
                )
                .ok()
                .map(Arc::new);
                self.mobile_anim_ec_package = MobileAnimEcPackage::from_uddp_package_with_options(
                    reader.clone(),
                    AtlasCacheOptions::disabled(),
                )
                .ok()
                .map(Arc::new);
                let stride_package: Option<Arc<dyn MobileAnimClips + Send + Sync>> =
                    match (&self.mobile_anim_cc_package, &self.mobile_anim_ec_package) {
                        (Some(package), _) => Some(package.clone()),
                        (None, Some(package)) => Some(package.clone()),
                        (None, None) => None,
                    };
                self.strides_panel = stride_package
                    .map(|package| crate::ui::strides::StridesPanel::new(path.clone(), package));
                self.in_betweens.reset();
                self.gumps_package = GumpsPackage::from_uddp_package(reader.clone())
                    .ok()
                    .filter(|package| !package.available_gump_ids().is_empty())
                    .map(Arc::new);
                self.selected_mobile_anim_index = 0;
                self.selected_mobile_anim_frame_index = 0;
                self.mobile_anim_is_playing = false;
                self.mobile_anim_last_frame_time = 0.0;
                self.mobile_anim_frame_reset_pending = true;
                self.mobile_anim_tree_order = MobileAnimTreeOrder::BodyType;
                self.mobile_anim_tree_collapse_revision = 0;
                self.detect_virtual_entries(&reader, &path);
                self.effects_viewer = crate::ui::effects::EffectsViewer::open(
                    &path,
                    &reader,
                    self.settings.companion_package_dir.as_deref(),
                );

                self.package = Some(reader);
                self.remember_package_dir(&path);
                self.package_path = Some(path);
                self.selected_idx = None;
                self.selected_virtual_idx = None;
                self.clear_preview_state();
                self.view_mode = if self.effects_viewer.is_some() {
                    ViewMode::Effects
                } else if self.mobile_anim_cc_package.is_some() {
                    ViewMode::MobileAnimCc
                } else if self.mobile_anim_ec_package.is_some() {
                    ViewMode::MobileAnimEc
                } else if self
                    .virtual_entries
                    .iter()
                    .any(|entry| {
                        matches!(
                            entry.data,
                            VirtualEntryData::Gump(_)
                                | VirtualEntryData::WorldLight(_)
                                | VirtualEntryData::TexAuxEc(_)
                                | VirtualEntryData::PaperdollFrame(_)
                        )
                    })
                {
                    ViewMode::Virtual
                } else {
                    ViewMode::Package
                };
            }
            Err(e) => {
                log::error!("Error opening package: {}", e);
            }
        }
    }

    fn remember_package_dir(&mut self, path: &Path) {
        self.settings.last_package_dir = package_parent_dir(path);
    }

    pub fn detect_virtual_entries(&mut self, reader: &UddpReader, package_path: &Path) {
        self.virtual_entries.clear();
        self.virtual_material_entries.clear();
        self.atlas_pages.clear();
        self.tilemeta_image_holders = None;
        self.selected_texture_ref = None;

        match load_atlas_package(reader) {
            Some(Ok(package)) => {
                self.atlas_pages = package.page_infos();
                let atlas_entries = package.virtual_entries();
                if !atlas_entries.is_empty() {
                    if let AtlasPackage::EcLand(package) = &package {
                        self.virtual_material_entries = self.detect_tex_land_ec_material_entries(package);
                    }
                    self.virtual_entries = atlas_entries;
                    return;
                }
            }
            Some(Err(e)) => log::error!("Error reading atlas package: {e:#}"),
            None => {}
        }

        if let Some(package) = self.gumps_package.as_ref() {
            let gump_entries = self.detect_gump_virtual_entries(package);
            if !gump_entries.is_empty() {
                self.virtual_entries = gump_entries;
                return;
            }
        }

        if let Ok(package) = udd_assets::WorldLightsPackage::from_uddp_package(reader.clone()) {
            let world_light_entries = self.detect_world_light_virtual_entries(&package);
            if !world_light_entries.is_empty() {
                self.virtual_entries = world_light_entries;
                return;
            }
        }

        if let Ok(package) = udd_assets::tex_aux_ec::TexAuxEcPackage::from_uddp_package(reader.clone()) {
            self.virtual_entries = detect_tex_aux_ec_virtual_entries(&package);
            return;
        }

        if let Ok(package) = udd_assets::PaperdollEcPackage::from_uddp_package(reader.clone()) {
            self.virtual_entries = detect_paperdoll_frame_virtual_entries(&package);
            return;
        }

        let (tilemeta_entries, holders) = self.detect_tilemeta_virtual_entries(reader, package_path);
        if !tilemeta_entries.is_empty() {
            self.virtual_entries = tilemeta_entries;
            self.tilemeta_image_holders = holders;
            return;
        }

        self.virtual_entries = self.detect_block_virtual_entries();
    }

    pub fn detect_tex_land_ec_material_entries(
        &self,
        package: &udd_assets::TexLandEcPackage,
    ) -> Vec<VirtualEntry> {
        let mut material_ids = package
            .terrain_provenance()
            .iter()
            .map(|record| record.material_id)
            .collect::<Vec<_>>();
        material_ids.sort_unstable();
        material_ids.dedup();

        material_ids
            .into_iter()
            .map(|material_id| {
                let records = package
                    .terrain_provenance()
                    .iter()
                    .filter(|record| record.material_id == material_id)
                    .collect::<Vec<_>>();
                let material_name_id = records
                    .first()
                    .map(|record| record.material_name_id)
                    .unwrap_or(0);
                let alias_count = package
                    .terrain_provenance()
                    .iter()
                    .filter(|record| record.material_id == material_id)
                    .filter_map(|record| (record.alias_slot_id != 0).then_some(record.alias_slot_id))
                    .collect::<HashSet<_>>()
                    .len();
                let preview = self.detect_tex_land_ec_material_preview(
                    package,
                    material_id,
                    records.as_slice(),
                );
                let primary_texture_id = records
                    .iter()
                    .find_map(|record| {
                        (record.primary_texture_id != MISSING_TEXTURE_ID)
                            .then_some(record.primary_texture_id)
                    });
                let primary_texture = primary_texture_id
                    .map(|texture_id| texture_id.to_string())
                    .unwrap_or_else(|| "missing".to_string());
                let layer_class = records.first().map(|r| r.layer_class);
                let selected_texture_count = records
                    .iter()
                    .filter_map(|record| {
                        (record.selected_texture_id != MISSING_TEXTURE_ID)
                            .then_some(record.selected_texture_id)
                    })
                    .collect::<HashSet<_>>()
                    .len();
                let selected_textures = self.detect_tex_land_ec_material_textures(records.as_slice());
                let resolved_override_slots = package.resolve_override_texture_slots(material_id);
                let override_textures = package
                    .terrain_override_texture_refs_for(material_id)
                    .iter()
                    .map(|texture_ref| EcLandMaterialOverrideTextureInfo {
                        role: texture_ref.role.clone(),
                        layer_index: texture_ref.layer_index,
                        texture_id: texture_ref.texture_id,
                        runtime_slot_id: resolved_override_slots
                            .iter()
                            .find(|slot| {
                                slot.role == texture_ref.role
                                    && slot.texture_id == texture_ref.texture_id
                            })
                            .and_then(|slot| slot.runtime_slot_id),
                        repetition: texture_ref.texture_repetition,
                    })
                    .collect::<Vec<_>>();
                let path = terrain_definition_path(material_id);
                let path_hash = uocf::uop_container::hash::hash_file_name_single(&path);
                let summary = format!(
                    "primary {} | aliases {} | textures {}",
                    primary_texture,
                    alias_count,
                    selected_texture_count
                );
                VirtualEntry {
                    id: material_id,
                    _data_type: 11,
                    kind: "EC Land Material".to_string(),
                    summary,
                    location: path.clone(),
                    data: VirtualEntryData::EcLandMaterial(EcLandMaterialInfo {
                        material_id,
                        material_name_id,
                        terrain_definition_path: path,
                        terrain_definition_hash64: path_hash,
                        alias_count,
                        selected_texture_count,
                        primary_texture_id,
                        layer_class,
                        selected_textures,
                        override_textures,
                        preview,
                    }),
                }
            })
            .collect()
    }

    fn detect_tex_land_ec_material_textures(
        &self,
        records: &[&udd_assets::tex_land_ec::TexLandEcTerrainProvenanceRecord],
    ) -> Vec<EcLandMaterialTextureInfo> {
        let mut seen = HashSet::new();
        let mut textures = records
            .iter()
            .filter_map(|record| {
                if record.selected_texture_id == MISSING_TEXTURE_ID {
                    return None;
                }
                let key = (
                    record.selected_layer_index,
                    record.selected_texture_id,
                    record.canonical_slot_id,
                );
                if !seen.insert(key) {
                    return None;
                }
                let runtime_slot_id = if record.canonical_slot_id != 0
                    && record.canonical_slot_id != udd_assets::tex_land_ec::MISSING_SLOT_ID
                {
                    Some(record.canonical_slot_id)
                } else if record.alias_slot_id != 0
                    && record.alias_slot_id != udd_assets::tex_land_ec::MISSING_SLOT_ID
                {
                    Some(record.alias_slot_id)
                } else {
                    None
                };
                Some(EcLandMaterialTextureInfo {
                    layer_index: record.selected_layer_index,
                    texture_id: record.selected_texture_id,
                    runtime_slot_id,
                    repetition: record.selected_texture_repetition,
                    is_primary: record.primary_texture_id == record.selected_texture_id
                        || record.primary_layer_index == record.selected_layer_index,
                })
            })
            .collect::<Vec<_>>();
        textures.sort_by_key(|texture| {
            (
                texture.layer_index,
                !texture.is_primary,
                texture.texture_id,
                texture.runtime_slot_id.unwrap_or(u32::MAX),
            )
        });
        textures
    }

    fn detect_tex_land_ec_material_preview(
        &self,
        package: &udd_assets::TexLandEcPackage,
        material_id: u32,
        records: &[&udd_assets::tex_land_ec::TexLandEcTerrainProvenanceRecord],
    ) -> Option<EcLandMaterialPreview> {
        let query_tile_id = records
            .iter()
            .filter_map(|record| {
                (record.alias_slot_id != 0
                    && record.alias_slot_id != udd_assets::tex_land_ec::MISSING_SLOT_ID)
                    .then_some(record.alias_slot_id)
            })
            .min()
            .unwrap_or(material_id);
        let slot_id = package.resolve_effective_runtime_slot_id(query_tile_id)?;
        let slot = package.present_slot(slot_id)?;

        Some(EcLandMaterialPreview {
            slot_id,
            page_index: slot.page_index,
            x: slot.x,
            y: slot.y,
            width: slot.width,
            height: slot.height,
        })
    }

    fn material_preview_page_data(
        &self,
        reader: &UddpReader,
        preview: Option<&EcLandMaterialPreview>,
    ) -> Option<Vec<u8>> {
        let preview = preview?;
        for path in atlas_page_paths(preview.page_index) {
            if let Some(data) = self.read_file_by_path(reader, &path) {
                return Some(data);
            }
        }
        None
    }

    fn decode_virtual_atlas_page(
        &self,
        page_index: u32,
        page_bytes: Vec<u8>,
    ) -> Option<DecodedAtlasPage> {
        if let Some(page_info) = self.atlas_pages.get(&page_index).copied() {
            decode_atlas_page(page_info, page_bytes)
        } else if page_bytes.starts_with(b"UDT1") {
            if let Ok(vram) = udd_conv::bc7::VramTextureData::from_container_bytes(&page_bytes) {
                udd_conv::bc7::decode_from_vram(
                    &vram,
                    udd_conv::bc7::RawImageFormat::Rgba8888,
                )
                .ok()
                .map(|rgba| DecodedAtlasPage {
                    rgba,
                    width: vram.extent().width(),
                    height: vram.extent().height(),
                })
            } else {
                None
            }
        } else if page_bytes.starts_with(&[0xAB, 0x4B, 0x54, 0x58, 0x20, 0x32, 0x30, 0xBB]) {
            if let Ok(k_reader) = ktx2::Reader::new(&page_bytes) {
                let k_header = k_reader.header();
                if k_header.format == Some(ktx2::Format::BC7_UNORM_BLOCK) {
                    let level0 = k_reader.levels().next().unwrap();
                    let mut blocks = level0.data.to_vec();
                    if k_header.supercompression_scheme
                        == Some(ktx2::SupercompressionScheme::Zstandard)
                    {
                        if let Ok(decompressed) = zstd::decode_all(std::io::Cursor::new(&blocks)) {
                            blocks = decompressed;
                        }
                    }
                    udd_conv::bc7::decode_bc7_to_rgba8888(
                        &blocks,
                        udd_conv::bc7::ImageExtent::new(
                            k_header.pixel_width,
                            k_header.pixel_height,
                        )
                        .ok()?,
                    )
                    .ok()
                    .map(|rgba| DecodedAtlasPage {
                        rgba,
                        width: k_header.pixel_width,
                        height: k_header.pixel_height,
                    })
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        }
    }

    /// The land and item entries of a tilemeta, and the image packages its texture refs were looked up in (`None`
    /// when the texture-ref view could not read the package).
    pub fn detect_tilemeta_virtual_entries(
        &self,
        reader: &UddpReader,
        package_path: &Path,
    ) -> (Vec<VirtualEntry>, Option<crate::logic::tilemeta_refs::ImageHolders>) {
        let mut entries = Vec::new();
        // The texture-ref view reads the whole package and its image packages.
        let tilemeta = udd_assets::TileMetaPackage::from_uddp_package(reader.clone()).ok();
        let holders = tilemeta.as_ref().map(|_| {
            crate::logic::tilemeta_refs::ImageHolders::load(
                package_path,
                self.settings.companion_package_dir.as_deref(),
            )
        });

        if let Some(data) = self.read_file_by_path(reader, TILEMETA_LAND_ENTRY_PATH) {
            if let Some(land_tiles) = read_pod_records::<TileMetaLandTile>(&data) {
                entries.extend(land_tiles.into_iter().map(|tile| {
                    let name = tile.name_ascii().to_string();
                    VirtualEntry {
                        id: tile.tile_id,
                        _data_type: 11, // Metadata
                        kind: "TileMeta Land".to_string(),
                        summary: if name.is_empty() {
                            format!("texture {} type {}", tile.texture_id, tile.tile_type)
                        } else {
                            format!("{} | texture {}", name, tile.texture_id)
                        },
                        location: TILEMETA_LAND_ENTRY_PATH.to_string(),
                        data: VirtualEntryData::TileMetaLand(TileMetaLandInfo {
                            texture_id: tile.texture_id,
                            tile_type: tile.tile_type,
                            flags: tile.flags,
                            radar_color: tile.radar_color,
                            name,
                        }),
                    }
                }));
            }
        }

        if let Some(data) = self.read_file_by_path(reader, TILEMETA_ITEM_ENTRY_PATH) {
            if let Some(item_tiles) = read_pod_records::<TileMetaItemTile>(&data) {
                entries.extend(item_tiles.into_iter().map(|tile| {
                    let name = tile.name_ascii().to_string();
                    let (texture_refs, main_texture) = tilemeta
                        .as_ref()
                        .zip(holders.as_ref())
                        .map(|(tilemeta, holders)| {
                            crate::logic::tilemeta_refs::item_texture_refs(tilemeta, tile.tile_id, holders)
                        })
                        .unwrap_or_default();
                    let animations = tilemeta
                        .as_ref()
                        .map(|tilemeta| TileMetaAnimationInfo::of_item(tilemeta, tile.tile_id))
                        .unwrap_or_default();
                    VirtualEntry {
                        id: tile.tile_id,
                        _data_type: 11, // Metadata
                        kind: "TileMeta Item".to_string(),
                        summary: if name.is_empty() {
                            format!("ec {} | cc {}", tile.ec_texture_id, tile.cc_texture_id)
                        } else {
                            format!(
                                "{} | ec {} | cc {}",
                                name, tile.ec_texture_id, tile.cc_texture_id
                            )
                        },
                        location: TILEMETA_ITEM_ENTRY_PATH.to_string(),
                        data: VirtualEntryData::TileMetaItem(TileMetaItemInfo {
                            weight: tile.weight,
                            quality: tile.quality,
                            quantity: tile.quantity,
                            hue_extra: tile.hue_extra,
                            flags: tile.flags,
                            anim_id: tile.anim_id,
                            stacking_offset: tile.stacking_offset,
                            value: tile.value,
                            height: tile.height,
                            radar_color: tile.radar_color,
                            name,
                            ec_texture_id: tile.ec_texture_id,
                            ec_start_x: tile.ec_start_x,
                            ec_start_y: tile.ec_start_y,
                            ec_offset_x: 0,
                            ec_offset_y: 0,
                            cc_texture_id: tile.cc_texture_id,
                            cc_start_x: tile.cc_start_x,
                            cc_start_y: tile.cc_start_y,
                            cc_offset_x: 0,
                            cc_offset_y: 0,
                            texture_refs,
                            main_texture,
                            animations,
                        }),
                    }
                }));
            }
        }

        (entries, holders)
    }

    /// Show the image of texture ref `index` of item `tile_id` in the preview.
    pub fn show_texture_ref_image(&mut self, ctx: &egui::Context, tile_id: u32, index: usize) {
        self.selected_texture_ref = Some((tile_id, index));
        let Some(tex_ref) = self.active_virtual_entries().iter().find_map(|entry| match &entry.data {
            VirtualEntryData::TileMetaItem(info) if entry.id == tile_id => info.texture_refs.get(index).cloned(),
            _ => None,
        }) else {
            return;
        };
        let image = self
            .tilemeta_image_holders
            .as_ref()
            .ok_or_else(|| color_eyre::eyre::eyre!("no image packages loaded"))
            .and_then(|holders| holders.ref_image(tile_id, &tex_ref));
        match image {
            Ok(image) => self.set_preview_image(
                ctx,
                &format!("tilemeta_ref_{tile_id}_{index}"),
                [usize::from(image.width), usize::from(image.height)],
                &image.rgba,
                format!(
                    "Item {tile_id} texture {} ({}, {}x{}, from {})",
                    tex_ref.texture_id, tex_ref.stable_role, image.width, image.height, tex_ref.image_holder
                ),
            ),
            Err(error) => {
                self.preview_texture = None;
                self.preview_text = Some(format!(
                    "Item {tile_id} texture {} ({}): {error:#}",
                    tex_ref.texture_id, tex_ref.image_holder
                ));
            }
        }
    }

    /// Set the companion package folder and reopen the open package, so its views look the companions up again.
    pub fn set_companion_package_dir(&mut self, dir: Option<PathBuf>) {
        self.settings.companion_package_dir = dir;
        if let Some(path) = self.package_path.clone() {
            self.open_package(path);
        }
    }

    pub fn detect_gump_virtual_entries(
        &self,
        package: &GumpsPackage,
    ) -> Vec<VirtualEntry> {
        package
            .available_gump_ids()
            .into_iter()
            .map(|gump_id| {
                if let Some(slot) = package.atlas_slot(gump_id) {
                    let upscale_factor = slot.upscale_factor.max(1);
                    VirtualEntry {
                        id: gump_id,
                        _data_type: udd_container::DataType::Gump as u8,
                        kind: "Gump".to_string(),
                        summary: format!(
                            "atlas {}x{} at {},{}; logical {}x{}, stored from {},{}; upscale {}x",
                            slot.width,
                            slot.height,
                            slot.x,
                            slot.y,
                            slot.canvas_width,
                            slot.canvas_height,
                            slot.offset_x,
                            slot.offset_y,
                            upscale_factor
                        ),
                        location: format!("page {}", slot.page_index),
                        data: VirtualEntryData::Gump(GumpInfo {
                            source: GumpSourceInfo::AtlasSlot {
                                page_index: slot.page_index,
                                page_gump_index: slot.page_gump_index,
                                x: slot.x,
                                y: slot.y,
                                width: slot.width,
                                height: slot.height,
                                upscale_factor,
                                offset_x: slot.offset_x,
                                offset_y: slot.offset_y,
                                canvas_width: slot.canvas_width,
                                canvas_height: slot.canvas_height,
                            },
                        }),
                    }
                } else {
                    let source_entry_idx = self.entries.iter().position(|entry| {
                        entry.key == FileKey::Id(gump_id)
                            && entry.data_type == udd_container::DataType::Gump as u8
                    });
                    let raw_size = source_entry_idx
                        .and_then(|idx| self.entries.get(idx))
                        .map(|entry| entry.raw_size)
                        .unwrap_or(0);
                    VirtualEntry {
                        id: gump_id,
                        _data_type: udd_container::DataType::Gump as u8,
                        kind: "Gump".to_string(),
                        summary: format!("single payload | {} raw", format_size(raw_size as u64)),
                        location: format!("entry {}", gump_id),
                        data: VirtualEntryData::Gump(GumpInfo {
                            source: GumpSourceInfo::SingleFile {
                                source_entry_idx,
                                raw_size,
                            },
                        }),
                    }
                }
            })
            .collect()
    }

    pub fn detect_world_light_virtual_entries(
        &self,
        package: &udd_assets::WorldLightsPackage,
    ) -> Vec<VirtualEntry> {
        package
            .slots()
            .iter()
            .filter(|slot| slot.is_present())
            .map(|slot| {
                let path = udd_assets::world_lights::light_entry_path(slot.light_id);
                VirtualEntry {
                    id: slot.light_id,
                    _data_type: udd_container::DataType::Light as u8,
                    kind: "World Light".to_string(),
                    summary: format!(
                        "{}x{} signed intensities | {} raw",
                        slot.width,
                        slot.height,
                        format_size(slot.width as u64 * slot.height as u64)
                    ),
                    location: path.clone(),
                    data: VirtualEntryData::WorldLight(WorldLightInfo {
                        width: slot.width,
                        height: slot.height,
                        flags: slot.flags,
                        path,
                    }),
                }
            })
            .collect()
    }

    pub fn detect_block_virtual_entries(&self) -> Vec<VirtualEntry> {
        let mut entries = Vec::new();

        for (idx, entry) in self.entries.iter().enumerate() {
            match entry.data_type {
                DATA_TYPE_MAP => {
                    let id = match entry.key {
                        FileKey::Id(id) => id,
                        FileKey::PathHash(_) => continue,
                    };
                    entries.push(VirtualEntry {
                        id,
                        _data_type: DATA_TYPE_MAP,
                        kind: "Map Block".to_string(),
                        summary: format!(
                            "64 terrain cells | {} raw",
                            format_size(entry.raw_size as u64)
                        ),
                        location: format!("entry {}", id),
                        data: VirtualEntryData::MapBlock {
                            source_entry_idx: idx,
                        },
                    });
                }
                DATA_TYPE_STATIC => {
                    let id = match entry.key {
                        FileKey::Id(id) => id,
                        FileKey::PathHash(_) => continue,
                    };
                    entries.push(VirtualEntry {
                        id,
                        _data_type: DATA_TYPE_STATIC,
                        kind: "Static Block".to_string(),
                        summary: format!("{} raw", format_size(entry.raw_size as u64)),
                        location: format!("entry {}", id),
                        data: VirtualEntryData::StaticBlock {
                            source_entry_idx: idx,
                        },
                    });
                }
                _ => {}
            }
        }

        entries
    }

    pub fn load_preview(&mut self, ctx: &egui::Context) {
        let u_reader = match &self.package {
            Some(r) => r,
            None => return,
        };

        if self.view_mode == ViewMode::Package {
            let result = if let Some(idx) = self.selected_idx {
                let entry = self.entries[idx];
                self.read_entry_payload(u_reader, &entry)
                    .map(|data| (entry, data))
            } else {
                None
            };

            if let Some((entry, data)) = result {
                self.decode_package_data(ctx, &entry, data);
            }
        } else {
            // Virtual View
            let result: Option<(VirtualEntry, Option<Vec<u8>>, Option<Vec<u8>>)> =
                if let Some(idx) = self.selected_virtual_idx {
                    let ventry = self.active_virtual_entries()[idx].clone();
                    match ventry.data.clone() {
                        VirtualEntryData::AtlasRect { page_index, .. } => {
                            let page_held = self.atlas_page_bytes.as_ref().is_some_and(|(index, _)| *index == page_index)
                                || (self.decoded_atlas_page_index == Some(page_index)
                                    && self.decoded_atlas_page.is_some());
                            if page_held {
                                Some((ventry, None, None))
                            } else {
                                let mut page_data = None;
                                for path in atlas_page_paths(page_index) {
                                    if let Some(data) = self.read_file_by_path(u_reader, &path) {
                                        page_data = Some(data);
                                        break;
                                    }
                                }
                                page_data.map(|data| (ventry, Some(data), None))
                            }
                        }
                        VirtualEntryData::EcLandMaterial(info) => {
                            Some((
                                ventry,
                                self.material_preview_page_data(u_reader, info.preview.as_ref()),
                                None,
                            ))
                        }
                        VirtualEntryData::WorldLight(info) => {
                            Some((ventry, self.read_file_by_path(u_reader, &info.path), None))
                        }
                        VirtualEntryData::PaperdollFrame(info) => {
                            Some((ventry, self.read_file_by_path(u_reader, &info.path), None))
                        }
                        /*
                        VirtualEntryData::DirectPayload { offset, size } => {
                            let mut data = vec![0u8; *size as usize];
                            if u_reader.read_entry(*offset, &mut data).is_ok() {
                                Some((ventry, None, Some(data)))
                            } else {
                                None
                            }
                        }
                        */
                        _ => Some((ventry, None, None)),
                    }
                } else {
                    None
                };

            if let Some(res) = result {
                let (ventry, page_data_opt, _direct_data_opt): (
                    VirtualEntry,
                    Option<Vec<u8>>,
                    Option<Vec<u8>>,
                ) = res;
                match ventry.data {
                    VirtualEntryData::AtlasRect {
                        page_index,
                        x,
                        y,
                        width,
                        height,
                        ..
                    } => {
                        let rect = [x as usize, y as usize, width as usize, height as usize];
                        let cropped = if let Some(page_info) = self.atlas_pages.get(&page_index).copied() {
                            // A manifest page: decode the rect alone; the whole page waits for the Full Atlas view.
                            if self.atlas_page_bytes.as_ref().map(|(index, _)| *index) != Some(page_index) {
                                self.reset_atlas_page();
                                self.atlas_page_bytes = page_data_opt.map(|bytes| (page_index, bytes));
                            }
                            self.atlas_page_bytes
                                .as_ref()
                                .and_then(|(_, bytes)| decode_atlas_rect(page_info, bytes, rect))
                        } else {
                            if self.decoded_atlas_page_index != Some(page_index) {
                                self.reset_atlas_page();
                                self.decoded_atlas_page = page_data_opt.and_then(|page_bytes| {
                                    self.decode_virtual_atlas_page(page_index, page_bytes)
                                });
                                if self.decoded_atlas_page.is_some() {
                                    self.decoded_atlas_page_index = Some(page_index);
                                }
                            }
                            let cropped = self
                                .decoded_atlas_page
                                .as_ref()
                                .map(|page| crop_rgba(&page.rgba, page.width as usize, rect));
                            if self.atlas_texture.is_none() {
                                self.load_full_atlas_texture(ctx, page_index);
                            }
                            cropped
                        };
                        if let Some(cropped) = cropped {
                            self.set_preview_image(
                                ctx,
                                "virtual_tile",
                                [width as usize, height as usize],
                                &cropped,
                                format!(
                                    "Virtual Tile: {} ({}x{}, format: {})",
                                    ventry.id,
                                    width,
                                    height,
                                    self.atlas_page_format_name(page_index)
                                ),
                            );
                        }
                    }
                    VirtualEntryData::EcLandMaterial(info) => {
                        if let (Some(preview), Some(page_bytes)) = (info.preview.as_ref(), page_data_opt) {
                            let rect = [
                                preview.x as usize,
                                preview.y as usize,
                                preview.width as usize,
                                preview.height as usize,
                            ];
                            let cropped = self
                                .atlas_pages
                                .get(&preview.page_index)
                                .copied()
                                .and_then(|page_info| decode_atlas_rect(page_info, &page_bytes, rect));
                            if let Some(cropped) = cropped {
                                self.set_preview_image(
                                    ctx,
                                    "ec_land_material",
                                    [preview.width as usize, preview.height as usize],
                                    &cropped,
                                    format!(
                                        "Material: {} via slot {} ({}x{}, format: {})",
                                        info.material_id,
                                        preview.slot_id,
                                        preview.width,
                                        preview.height,
                                        self.atlas_pages
                                            .get(&preview.page_index)
                                            .map(|page_info| atlas_pixel_format_to_str(page_info.pixel_format))
                                            .unwrap_or("unknown")
                                    ),
                                );
                            }
                        } else {
                            self.preview_texture = None;
                            self.preview_text = Some(format!(
                                "Material {} has no resolved preview slot.",
                                info.material_id
                            ));
                        }
                    }
                    /*
                    VirtualEntryData::DirectPayload { .. } => {
                        if let Some(payload_bytes) = direct_data_opt {
                            let payload_bytes: Vec<u8> = payload_bytes;
                            let entry = EntryInfo {
                                key: FileKey::Id(ventry.id),
                                offset: 0, // Not used by decoder
                                raw_size: payload_bytes.len() as u32,
                                stored_size: payload_bytes.len() as u32,
                                codec: Codec::None,
                                _data_type: ventry.data_type,
                            };
                            self.decode_package_data(ctx, &entry, payload_bytes);
                        }
                    }
                    */
                    VirtualEntryData::TileMetaLand(info) => {
                        self.preview_texture = None;
                        self.preview_text = Some(render_tilemeta_land_preview(ventry.id, &info));
                    }
                    VirtualEntryData::TileMetaItem(info) => {
                        self.selected_texture_ref = None;
                        self.preview_texture = None;
                        self.preview_text = Some(render_tilemeta_item_preview(ventry.id, &info));
                    }
                    VirtualEntryData::Gump(info) => {
                        let Some(package) = self.gumps_package.clone() else {
                            self.preview_texture = None;
                            self.preview_text = Some(format!(
                                "Gump {} package reader is unavailable.",
                                ventry.id
                            ));
                            return;
                        };

                        // An atlas gump is stored trimmed to its drawn texels: the preview shows its whole canvas.
                        match package.read_gump_image(ventry.id).map(udd_assets::gumps::GumpImage::into_whole) {
                            Ok(image) => {
                                let source = match info.source {
                                    GumpSourceInfo::SingleFile { .. } => "single payload".to_string(),
                                    GumpSourceInfo::AtlasSlot { page_index, .. } => {
                                        format!("atlas page {page_index}")
                                    }
                                };
                                self.set_preview_image(
                                    ctx,
                                    &format!("gump_{}", ventry.id),
                                    [
                                        image.physical_width as usize,
                                        image.physical_height as usize,
                                    ],
                                    &image.stored_rgba,
                                    format!(
                                        "Gump {} ({}x{} physical, {}x{} logical, {}, upscale {}x)",
                                        ventry.id,
                                        image.physical_width,
                                        image.physical_height,
                                        image.logical_width,
                                        image.logical_height,
                                        source,
                                        image.upscale_factor
                                    ),
                                );
                            }
                            Err(error) => {
                                self.preview_texture = None;
                                self.preview_text = Some(format!(
                                    "Failed to decode gump {}: {error}",
                                    ventry.id
                                ));
                            }
                        }
                    }
                    VirtualEntryData::WorldLight(info) => {
                        let Some(light_bytes) = page_data_opt else {
                            self.preview_texture = None;
                            self.preview_text = Some(format!(
                                "World Light {} payload is missing at {}.",
                                ventry.id,
                                info.path
                            ));
                            return;
                        };
                        let expected_len =
                            info.width as usize * info.height as usize;
                        if info.width == 0
                            || info.height == 0
                            || light_bytes.len() != expected_len
                        {
                            self.preview_texture = None;
                            self.preview_text = Some(format!(
                                "World Light {} has invalid intensities: expected {} bytes for {}x{}, got {} bytes.",
                                ventry.id,
                                expected_len,
                                info.width,
                                info.height,
                                light_bytes.len()
                            ));
                            return;
                        }

                        self.set_preview_image(
                            ctx,
                            &format!("world_light_{}", ventry.id),
                            [info.width as usize, info.height as usize],
                            &udd_assets::world_lights::light_preview_rgba(
                                &light_bytes.iter().map(|&byte| byte as i8).collect::<Vec<_>>(),
                            ),
                            format!(
                                "World Light {} ({}x{}, signed intensities: grey lights, blue darkens)",
                                ventry.id,
                                info.width,
                                info.height
                            ),
                        );
                    }
                    VirtualEntryData::TexAuxEc(info) => {
                        let slot = &info.slot;
                        let rgba = udd_assets::tex_aux_ec::TexAuxEcPackage::from_uddp_package(u_reader.clone())
                            .and_then(|package| package.load_rgba(slot.texture_id));
                        let expected_len = usize::from(slot.width) * usize::from(slot.height) * RGBA_BYTES_PER_PIXEL;
                        match rgba {
                            Ok(Some(rgba)) if expected_len > 0 && rgba.len() == expected_len => {
                                self.set_preview_image(
                                    ctx,
                                    &format!("tex_aux_ec_{}", slot.texture_id),
                                    [usize::from(slot.width), usize::from(slot.height)],
                                    &rgba,
                                    format!(
                                        "Aux texture {} ({}x{}, {}, {})",
                                        slot.texture_id,
                                        slot.width,
                                        slot.height,
                                        tex_aux_ec_format_name(slot),
                                        info.content
                                    ),
                                );
                            }
                            Ok(Some(rgba)) => {
                                self.preview_texture = None;
                                self.preview_text = Some(format!(
                                    "Aux texture {} decodes to {} bytes, not the {} of {}x{} RGBA.",
                                    slot.texture_id, rgba.len(), expected_len, slot.width, slot.height
                                ));
                            }
                            Ok(None) => {
                                self.preview_texture = None;
                                self.preview_text =
                                    Some(format!("Aux texture {} has no payload at {}.", slot.texture_id, info.path));
                            }
                            Err(error) => {
                                self.preview_texture = None;
                                self.preview_text =
                                    Some(format!("Failed to read aux texture {}: {error:#}", slot.texture_id));
                            }
                        }
                    }
                    VirtualEntryData::PaperdollFrame(info) => {
                        let record = info.record;
                        let size = [usize::from(record.width), usize::from(record.height)];
                        match page_data_opt {
                            Some(rgba) if record.pixel_count() > 0 && rgba.len() == record.pixel_count() * 4 => {
                                self.set_preview_image(
                                    ctx,
                                    &format!("paperdoll_frame_{}_{}", record.set, record.frame_number),
                                    size,
                                    &rgba,
                                    format!(
                                        "Paperdoll frame {} of set {} ({}x{} at {}, {} from the anchor, unhued)",
                                        record.frame_number, record.set, record.width, record.height, record.x, record.y
                                    ),
                                );
                            }
                            _ => {
                                self.preview_texture = None;
                                self.preview_text = Some(format!(
                                    "Paperdoll frame {} of set {} has no {}x{} rgba8888 payload at {}.",
                                    record.frame_number, record.set, record.width, record.height, info.path
                                ));
                            }
                        }
                    }
                    VirtualEntryData::MapBlock { source_entry_idx } => {
                        self.preview_texture = None;
                        let preview = self
                            .entries
                            .get(source_entry_idx)
                            .and_then(|entry| self.read_entry_payload(u_reader, entry))
                            .map(|data| render_map_block_preview(ventry.id, &data))
                            .unwrap_or_else(|| format!("Failed to read map block {}.", ventry.id));
                        self.preview_text = Some(preview);
                    }
                    VirtualEntryData::StaticBlock { source_entry_idx } => {
                        self.preview_texture = None;
                        let preview = self
                            .entries
                            .get(source_entry_idx)
                            .and_then(|entry| self.read_entry_payload(u_reader, entry))
                            .map(|data| render_static_block_preview(ventry.id, &data))
                            .unwrap_or_else(|| {
                                format!("Failed to read static block {}.", ventry.id)
                            });
                        self.preview_text = Some(preview);
                    }
                }
            }
        }
    }

    pub fn decode_package_data(&mut self, ctx: &egui::Context, entry: &EntryInfo, data: Vec<u8>) {
        self.atlas_texture = None;
        self.atlas_texture_size = None;
        self.atlas_text = None;

        if entry.data_type == udd_container::DataType::Gump as u8 {
            if let (FileKey::Id(gump_id), Some(package)) = (entry.key, self.gumps_package.clone()) {
                if let Ok(image) = package.read_gump_image(gump_id).map(udd_assets::gumps::GumpImage::into_whole) {
                    self.set_preview_image(
                        ctx,
                        &format!("gump_{}", gump_id),
                        [
                            image.physical_width as usize,
                            image.physical_height as usize,
                        ],
                        &image.stored_rgba,
                        format!(
                            "Gump {} ({}x{} physical, {}x{} logical, single payload, upscale {}x)",
                            gump_id,
                            image.physical_width,
                            image.physical_height,
                            image.logical_width,
                            image.logical_height,
                            image.upscale_factor
                        ),
                    );
                    return;
                }
            }
        }

        // 0. Try UO Art/Texture decoders if it's a known UO data type and not KTX2/UDT1
        let is_ktx2 = data.starts_with(&[0xAB, 0x4B, 0x54, 0x58, 0x20, 0x32, 0x30, 0xBB]);
        let is_udt1 = data.starts_with(b"UDT1");

        if (entry.data_type == 1 || entry.data_type == 9) && !is_ktx2 && !is_udt1 {
            if entry.data_type == 9 {
                // Land texture: 64x64 or 128x128 BGRA5551
                let size = if data.len() == 64 * 64 * 2 {
                    [64, 64]
                } else if data.len() == 128 * 128 * 2 {
                    [128, 128]
                } else {
                    [0, 0]
                };
                if size[0] > 0 {
                    let mut rgba = vec![0u8; size[0] * size[1] * 4];
                    let pixels_u16: &[u16] = bytemuck::cast_slice(&data);
                    uocf::utils::color::bulk_convert_bgra5551_to_rgba8888(pixels_u16, &mut rgba);
                    self.set_preview_image(
                        ctx,
                        "uo_land_tex",
                        size,
                        &rgba,
                        format!("UO Land Texture: {}x{} (format: bgra5551)", size[0], size[1]),
                    );
                    return;
                }
            } else if entry.data_type == 1 {
                // UO Art
                if let FileKey::Id(id) = entry.key {
                    if id < 0x4000 {
                        // Land diamond
                        let mut rgba = [0u8; 44 * 44 * 4];
                        if uocf::classic::art::decode_land_tile_from_raw(&data, &mut rgba).is_ok() {
                            self.set_preview_image(
                                ctx,
                                "uo_art_land",
                                [44, 44],
                                &rgba,
                                format!("UO Land Art ID {} (format: classic art)", id),
                            );
                            return;
                        }
                    } else if let Ok((w, h, rgba)) =
                        uocf::classic::art::decode_static_tile_from_raw(&data)
                    {
                        self.set_preview_image(
                            ctx,
                            "uo_art_static",
                            [w as usize, h as usize],
                            &rgba,
                            format!("UO Static Art ID {} (format: classic art rle)", id),
                        );
                        return;
                    }
                }
            }
        }

        // 1. Try KTX2
        if data.starts_with(&[0xAB, 0x4B, 0x54, 0x58, 0x20, 0x32, 0x30, 0xBB]) {
            if let Ok(k_reader) = ktx2::Reader::new(&data) {
                let header = k_reader.header();
                let width = header.pixel_width;
                let height = header.pixel_height;
                if header.format == Some(ktx2::Format::BC7_UNORM_BLOCK) {
                    let level0 = k_reader.levels().next().unwrap();
                    let mut blocks = level0.data.to_vec();
                    if header.supercompression_scheme
                        == Some(ktx2::SupercompressionScheme::Zstandard)
                    {
                        if let Ok(decompressed) = zstd::decode_all(std::io::Cursor::new(&blocks)) {
                            blocks = decompressed;
                        }
                    }
                    if let Ok(rgba) = udd_conv::bc7::decode_bc7_to_rgba8888(
                        &blocks,
                        udd_conv::bc7::ImageExtent::new(width, height).unwrap(),
                    ) {
                        self.set_preview_image(
                            ctx,
                            "ktx2_preview",
                            [width as usize, height as usize],
                            &rgba,
                            format!("KTX2 Texture: {}x{} (format: bc7)", width, height),
                        );
                        return;
                    }
                }
            }
        }

        // 2. Try VRAM Container (UDT1)
        if data.starts_with(b"UDT1") {
            if let Ok(vram) = udd_conv::bc7::VramTextureData::from_container_bytes(&data) {
                let extent = vram.extent();
                if let Ok(rgba) =
                    udd_conv::bc7::decode_from_vram(&vram, udd_conv::bc7::RawImageFormat::Rgba8888)
                {
                    self.set_preview_image(
                        ctx,
                        "vram_preview",
                        [extent.width() as usize, extent.height() as usize],
                        &rgba,
                        format!(
                            "VRAM Texture: {}x{} (format: {})",
                            extent.width(),
                            extent.height(),
                            vram_texture_format_name(vram.format())
                        ),
                    );
                    return;
                }
            }
        }

        // 3. Try standard image formats
        if let Ok(image) = image::load_from_memory(&data) {
            let size = [image.width() as usize, image.height() as usize];
            let pixels = image.to_rgba8().into_raw();
            self.set_preview_image(
                ctx,
                "img_preview",
                size,
                &pixels,
                format!(
                    "Standard Image: {}x{} (format: {})",
                    size[0],
                    size[1],
                    standard_image_format_name(&data).unwrap_or("decoded image")
                ),
            );
            return;
        }

        // 4. Try to guess raw RGBA8888 pages
        let total_pixels = data.len() / 4;
        if data.len() % 4 == 0 && total_pixels > 0 {
            let side = (total_pixels as f32).sqrt() as u32;
            if side * side == total_pixels as u32
                && (side == 2048 || side == 1024 || side == 512 || side == 256 || side == 4096)
            {
                self.set_preview_image(
                    ctx,
                    "guessed_rgba",
                    [side as usize, side as usize],
                    &data,
                    format!("Guessed Raw RGBA: {}x{} (format: rgba8888)", side, side),
                );
                return;
            }
        }

        // 5. Try string
        if let Ok(text) = String::from_utf8(data.clone()) {
            self.preview_text = Some(text);
        } else {
            // 6. Hex view fallback
            let mut hex = String::new();
            for (i, byte) in data.iter().take(1024).enumerate() {
                if i > 0 && i % 16 == 0 {
                    hex.push('\n');
                }
                hex.push_str(&format!("{:02X} ", byte));
            }
            if data.len() > 1024 {
                hex.push_str("\n...");
            }
            self.preview_text = Some(hex);
        }
    }

    pub fn extract_payload(&mut self, idx: usize) {
        self.extract_payload_to(idx, save_file_dialog);
    }

    /// Writes the entry's unpacked payload to the file `choose_path` names, given a default file name, and keeps in
    /// [`Self::extract_outcome`] where it went or why it did not.
    fn extract_payload_to(&mut self, idx: usize, choose_path: impl FnOnce(&str) -> Option<PathBuf>) {
        let Some(reader) = &self.package else { return };
        let key = self.entries[idx].key;
        let data = match read_entry(reader, key) {
            Ok(data) => data,
            Err(error) => {
                let message = format!("Extract failed: the entry cannot be read: {error}");
                log::error!("{message}");
                self.extract_outcome = Some(Err(message));
                return;
            }
        };
        let default_name = match key {
            FileKey::Id(id) => format!("entry_{id}.bin"),
            FileKey::PathHash(hash) => format!("0x{hash:016X}.bin"),
        };
        let Some(path) = choose_path(&default_name) else { return };
        self.extract_outcome = Some(match std::fs::write(&path, data) {
            Ok(()) => {
                log::info!("Extracted to {}.", path.display());
                Ok(path)
            }
            Err(error) => {
                let message = format!("Extract to {} failed: {error}", path.display());
                log::error!("{message}");
                Err(message)
            }
        });
    }

    pub fn select_entry(&mut self, ctx: &egui::Context, idx: usize) {
        if self.selected_idx != Some(idx) {
            self.selected_idx = Some(idx);
            self.scroll_to_selected = true;
            self.clear_preview_state();
            self.load_preview(ctx);
        }
    }

    pub fn select_virtual_entry(&mut self, ctx: &egui::Context, idx: usize) {
        if self.selected_virtual_idx != Some(idx) {
            let previous_page = self.selected_virtual_idx.and_then(|idx| {
                self.virtual_atlas_page_index(idx)
            });
            let next_page = self.virtual_atlas_page_index(idx);
            self.selected_virtual_idx = Some(idx);
            self.scroll_to_selected = true;
            if previous_page.is_some() && previous_page == next_page {
                self.clear_entry_preview_state();
            } else {
                self.clear_preview_state();
            }
            self.load_preview(ctx);
        }
    }
}

fn package_parent_dir(path: &Path) -> Option<PathBuf> {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(Path::to_path_buf)
}

fn vram_texture_format_name(format: udd_conv::bc7::VramTextureFormat) -> &'static str {
    match format {
        udd_conv::bc7::VramTextureFormat::Rgba8UnormSrgb => "rgba8888",
        udd_conv::bc7::VramTextureFormat::Bc7RgbaUnormSrgb => "bc7",
        udd_conv::bc7::VramTextureFormat::Bc1RgbaUnormSrgb => "bc1",
    }
}

fn standard_image_format_name(data: &[u8]) -> Option<&'static str> {
    image::guess_format(data).ok().map(|format| match format {
        image::ImageFormat::Jpeg => "jpeg",
        image::ImageFormat::Png => "png",
        image::ImageFormat::Gif => "gif",
        image::ImageFormat::WebP => "webp",
        image::ImageFormat::Tiff => "tiff",
        image::ImageFormat::Tga => "tga",
        image::ImageFormat::Dds => "dds",
        image::ImageFormat::Bmp => "bmp",
        image::ImageFormat::Ico => "ico",
        image::ImageFormat::Hdr => "hdr",
        image::ImageFormat::OpenExr => "exr",
        image::ImageFormat::Farbfeld => "farbfeld",
        image::ImageFormat::Avif => "avif",
        image::ImageFormat::Qoi => "qoi",
        image::ImageFormat::Pnm => "pnm",
        _ => "decoded image",
    })
}

/// The unpacked payload of the entry `key`, looked up the package's way.
fn read_entry(reader: &UddpReader, key: FileKey) -> Result<Vec<u8>, udd_container::uddp::FormatError> {
    match key {
        FileKey::Id(id) => match reader.lookup_mode() {
            udd_container::LookupMode::DenseId => reader.read_file_by_dense_id(id),
            udd_container::LookupMode::SparseId => reader.read_file_by_sparse_id(id),
            _ => Err(udd_container::uddp::FormatError::WrongLookupMode),
        },
        FileKey::PathHash(hash) => reader.read_file_by_path_hash(hash),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use byteorder::{LittleEndian, WriteBytesExt};
    use udd_container::{
        AddFileRequest,
        CompressionFlag,
        DataType,
        FileKey,
        LookupMode,
        UddpBuilder,
    };

    fn empty_test_app(view_mode: ViewMode) -> InspectorApp {
        InspectorApp {
            settings: AppSettings::default(),
            package: None,
            entries: Vec::new(),
            atlas_pages: HashMap::new(),
            selected_idx: None,
            filter: String::new(),
            hide_empty_entries: true,
            package_path: None,
            mobile_anim_cc_package: None,
            mobile_anim_ec_package: None,
            effects_viewer: None,
            strides_panel: None,
            in_betweens: Default::default(),
            gumps_package: None,
            tilemeta_image_holders: None,
            selected_texture_ref: None,
            selected_mobile_anim_index: 0,
            selected_mobile_anim_frame_index: 0,
            mobile_anim_is_playing: false,
            mobile_anim_last_frame_time: 0.0,
            mobile_anim_playback_speed: 1.0,
            mobile_anim_loop: true,
            mobile_anim_frame_reset_pending: false,
            mobile_anim_tree_order: MobileAnimTreeOrder::BodyType,
            mobile_anim_tree_collapse_revision: 0,
            view_mode,
            virtual_entries: Vec::new(),
            virtual_material_entries: Vec::new(),
            virtual_entry_mode: VirtualEntryMode::Entry,
            selected_virtual_idx: None,
            preview_text: None,
            preview_texture: None,
            preview_texture_size: None,
            preview_rgba: None,
            export_format: Default::default(),
            atlas_texture: None,
            atlas_texture_size: None,
            atlas_text: None,
            decoded_atlas_page_index: None,
            decoded_atlas_page: None,
            atlas_page_bytes: None,
            preview_mode: PreviewModeKind::Entry,
            image_window_open: false,
            image_window_mode: PreviewModeKind::Entry,
            texture_zoom: 1.0,
            focus_filter: false,
            scroll_to_selected: false,
            extract_outcome: None,
        }
    }

    fn add_metadata_file(builder: &mut UddpBuilder, virtual_path: &str, data: &[u8]) {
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
            .expect("add metadata file");
    }

    fn ec_land_page_manifest_bytes() -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"ELPG");
        bytes.write_u32::<LittleEndian>(udd_assets::tex_land_ec::TEX_LAND_EC_METADATA_VERSION).unwrap();
        bytes.write_u32::<LittleEndian>(64).unwrap();
        bytes.write_u32::<LittleEndian>(64).unwrap();
        bytes.write_u32::<LittleEndian>(1).unwrap();
        bytes.write_u8(0).unwrap();
        bytes.write_u8(0).unwrap();
        bytes.write_u32::<LittleEndian>(1).unwrap();
        bytes.write_u32::<LittleEndian>(0).unwrap();
        bytes.write_u32::<LittleEndian>(3).unwrap();
        bytes.write_u32::<LittleEndian>(64).unwrap();
        bytes.write_u32::<LittleEndian>(64).unwrap();
        bytes
    }

    fn ec_land_slot_manifest_bytes() -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"ELSL");
        bytes.write_u32::<LittleEndian>(udd_assets::tex_land_ec::TEX_LAND_EC_METADATA_VERSION).unwrap();
        bytes.write_u32::<LittleEndian>(64).unwrap();
        bytes.write_u32::<LittleEndian>(64).unwrap();
        bytes.write_u32::<LittleEndian>(1).unwrap();
        bytes.write_u8(0).unwrap();
        bytes.write_u32::<LittleEndian>(16_409).unwrap();
        for art_id in 0..=16_408u32 {
            bytes.write_u32::<LittleEndian>(art_id).unwrap();
            if art_id == 77 || art_id == 100 || art_id == 16_408 {
                bytes.write_u32::<LittleEndian>(0).unwrap();
                bytes.write_u16::<LittleEndian>(0).unwrap();
                bytes
                    .write_u16::<LittleEndian>(
                        udd_assets::tex_land_ec::SLOT_FLAG_PRESENT
                            | udd_assets::tex_land_ec::SLOT_FLAG_LAND,
                    )
                    .unwrap();
                bytes.write_u16::<LittleEndian>(0).unwrap();
                bytes.write_u16::<LittleEndian>(0).unwrap();
                bytes.write_u16::<LittleEndian>(44).unwrap();
                bytes.write_u16::<LittleEndian>(44).unwrap();
            } else {
                bytes
                    .write_u32::<LittleEndian>(udd_assets::tex_land_ec::MISSING_PAGE_INDEX)
                    .unwrap();
                bytes
                    .write_u16::<LittleEndian>(udd_assets::tex_land_ec::MISSING_PAGE_TILE_INDEX)
                    .unwrap();
                bytes.write_u16::<LittleEndian>(0).unwrap();
                bytes.write_u16::<LittleEndian>(0).unwrap();
                bytes.write_u16::<LittleEndian>(0).unwrap();
                bytes.write_u16::<LittleEndian>(0).unwrap();
                bytes.write_u16::<LittleEndian>(0).unwrap();
            }
        }
        bytes
    }

    fn ec_land_terrain_provenance_bytes() -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"ELTP");
        bytes
            .write_u32::<LittleEndian>(udd_assets::tex_land_ec::TEX_LAND_EC_TERRAIN_PROVENANCE_VERSION)
            .unwrap();
        bytes.write_u32::<LittleEndian>(3).unwrap();
        for (texture_id, canonical_slot_id, layer_index) in [
            (1_000_003, 16_408, udd_assets::tex_land_ec::MISSING_TERRAIN_LAYER_INDEX),
            (2_000_520, 100, 0),
            (2_000_521, 100, 3),
        ] {
            bytes.write_u32::<LittleEndian>(52).unwrap();
            bytes.write_i32::<LittleEndian>(0).unwrap();
            bytes.write_u32::<LittleEndian>(0).unwrap();
            bytes.write_u32::<LittleEndian>(77).unwrap();
            bytes.write_u64::<LittleEndian>(0).unwrap();
            bytes.write_u32::<LittleEndian>(texture_id).unwrap();
            bytes.write_u32::<LittleEndian>(canonical_slot_id).unwrap();
            bytes.write_u32::<LittleEndian>(layer_index).unwrap();
            bytes.write_f32::<LittleEndian>(5.0).unwrap();
            bytes.write_u32::<LittleEndian>(2_000_520).unwrap();
            bytes.write_u32::<LittleEndian>(0).unwrap();
            bytes.write_u8(uocf::enhanced::terrain_definition::TerrainLayerClass::Default as u8).unwrap();
            bytes.write_u8(udd_assets::tex_land_ec::TERRAIN_LAYER_ROLE_NONE).unwrap();
        }
        bytes
    }

    fn ec_land_terrain_overrides_json() -> Vec<u8> {
        br#"{
  "schema": "tex_land_ec_terrain_overrides",
  "schema_version": 1,
  "entries": [
    {
      "material_id": 52,
      "active_action_count": 1,
      "layers": [{"role": "n", "texture_id": 2000521, "stretch": 2.5}],
      "textures": [{"role": "noise", "texture_id": 2000520}],
      "ignore": null
    }
  ]
}"#
        .to_vec()
    }

    fn world_lights_slot_manifest_bytes() -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"WLSL");
        bytes.write_u32::<LittleEndian>(1).unwrap();
        bytes.write_u32::<LittleEndian>(3).unwrap();

        bytes.write_u32::<LittleEndian>(0).unwrap();
        bytes.write_u16::<LittleEndian>(0).unwrap();
        bytes.write_u16::<LittleEndian>(0).unwrap();
        bytes.write_u16::<LittleEndian>(0).unwrap();

        bytes.write_u32::<LittleEndian>(1).unwrap();
        bytes
            .write_u16::<LittleEndian>(udd_assets::world_lights::SLOT_FLAG_PRESENT)
            .unwrap();
        bytes.write_u16::<LittleEndian>(2).unwrap();
        bytes.write_u16::<LittleEndian>(1).unwrap();

        bytes.write_u32::<LittleEndian>(2).unwrap();
        bytes.write_u16::<LittleEndian>(0).unwrap();
        bytes.write_u16::<LittleEndian>(0).unwrap();
        bytes.write_u16::<LittleEndian>(0).unwrap();

        bytes
    }

    fn gump_single_payload(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
        udd_assets::gumps::encode_single_gump_payload(width, height, rgba, udd_assets::gumps::GumpPixelFormat::Rgba8888)
            .unwrap()
    }

    fn gump_page_manifest_bytes() -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"GAPG");
        bytes.write_u32::<LittleEndian>(udd_assets::gumps::GUMP_ATLAS_METADATA_VERSION).unwrap();
        bytes.write_u32::<LittleEndian>(3).unwrap();
        bytes.write_u32::<LittleEndian>(2).unwrap();
        bytes.write_u32::<LittleEndian>(1).unwrap();
        bytes.write_u32::<LittleEndian>(1).unwrap();
        bytes.write_u32::<LittleEndian>(0).unwrap();
        bytes.write_u32::<LittleEndian>(1).unwrap();
        bytes.write_u32::<LittleEndian>(3).unwrap();
        bytes.write_u32::<LittleEndian>(2).unwrap();
        bytes
    }

    fn gump_slot_manifest_bytes() -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"GASL");
        bytes.write_u32::<LittleEndian>(udd_assets::gumps::GUMP_ATLAS_METADATA_VERSION).unwrap();
        bytes.write_u32::<LittleEndian>(3).unwrap();
        bytes.write_u32::<LittleEndian>(2).unwrap();
        bytes.write_u32::<LittleEndian>(1).unwrap();
        bytes.write_u32::<LittleEndian>(1).unwrap();
        bytes.write_u32::<LittleEndian>(50_001).unwrap();
        bytes.write_u32::<LittleEndian>(0).unwrap();
        bytes.write_u16::<LittleEndian>(0).unwrap();
        // 2x2 physical texels at 1,0 on the page, upscaled 2x: one logical texel at 1,0 of a 2x1 canvas.
        for value in [1, 0, 2, 2, 2, 1, 0, 2, 1] {
            bytes.write_u16::<LittleEndian>(value).unwrap();
        }
        bytes
    }

    fn gumps_test_package() -> (UddpReader, Vec<EntryInfo>) {
        let mut builder = UddpBuilder::new(LookupMode::SparseId);
        let single = gump_single_payload(2, 1, &[1, 2, 3, 4, 5, 6, 7, 8]);
        builder
            .add_file(AddFileRequest {
                data_type: DataType::Gump as u8,
                compression: CompressionFlag::None,
                width: 2,
                height: 1,
                virtual_path: None,
                path_hash64: None,
                id: Some(42),
                data: &single,
            })
            .expect("add single gump");

        let page_manifest = gump_page_manifest_bytes();
        let slot_manifest = gump_slot_manifest_bytes();
        let page_pixels = vec![
            0, 0, 0, 0, 9, 10, 11, 12, 13, 14, 15, 16,
            0, 0, 0, 0, 17, 18, 19, 20, 21, 22, 23, 24,
        ];
        for (id, data_type, data, width, height) in [
            (0xE000_0000, DataType::Metadata as u8, page_manifest.as_slice(), 0, 0),
            (0xE000_0001, DataType::Metadata as u8, slot_manifest.as_slice(), 0, 0),
            (0xF000_0000, DataType::Texture as u8, page_pixels.as_slice(), 3, 2),
        ] {
            builder
                .add_file(AddFileRequest {
                    data_type,
                    compression: CompressionFlag::None,
                    width,
                    height,
                    virtual_path: None,
                    path_hash64: None,
                    id: Some(id),
                    data,
                })
                .expect("add atlas gump file");
        }

        let reader = UddpReader::open(builder.build().expect("build gumps package"))
            .expect("open gumps package");
        let entries = reader
            .records()
            .into_iter()
            .map(|record| EntryInfo {
                key: record.key,
                raw_size: record.locator.raw_size,
                stored_size: reconstruct_stored_size(
                    record.locator.raw_size,
                    record.locator.meta32,
                    record.locator.pos64,
                ),
                data_type: unpack_type(record.locator.meta32),
                codec: unpack_codec(record.locator.meta32),
                offset: unpack_offset40(record.locator.pos64),
            })
            .collect();
        (reader, entries)
    }

    fn world_lights_test_package() -> udd_assets::WorldLightsPackage {
        let mut builder = UddpBuilder::new(LookupMode::VirtualPathHash);
        add_metadata_file(
            &mut builder,
            udd_assets::world_lights::SLOT_MANIFEST_ENTRY_PATH,
            &world_lights_slot_manifest_bytes(),
        );
        builder
            .add_file(AddFileRequest {
                data_type: DataType::Light as u8,
                compression: CompressionFlag::None,
                width: 2,
                height: 1,
                virtual_path: Some("lights/00000001.i8"),
                path_hash64: None,
                id: None,
                data: &[31, 0xF0],
            })
            .expect("add world light payload");
        let bytes = builder.build().expect("build test package");
        udd_assets::WorldLightsPackage::from_uddp_package(
            UddpReader::open(bytes).expect("open test package"),
        )
        .expect("load world lights package")
    }

    fn ec_land_test_package() -> udd_assets::TexLandEcPackage {
        let mut builder = UddpBuilder::new(LookupMode::VirtualPathHash);
        add_metadata_file(
            &mut builder,
            udd_assets::tex_land_ec::UDDP_PAGE_MANIFEST_ENTRY_VPATH,
            &ec_land_page_manifest_bytes(),
        );
        add_metadata_file(
            &mut builder,
            udd_assets::tex_land_ec::UDDP_SLOT_MANIFEST_ENTRY_VPATH,
            &ec_land_slot_manifest_bytes(),
        );
        add_metadata_file(
            &mut builder,
            udd_assets::tex_land_ec::UDDP_TERRAIN_PROVENANCE_ENTRY_VPATH,
            &ec_land_terrain_provenance_bytes(),
        );
        add_metadata_file(
            &mut builder,
            udd_assets::tex_land_ec::UDDP_TERRAIN_OVERRIDES_ENTRY_VPATH,
            &ec_land_terrain_overrides_json(),
        );
        add_metadata_file(&mut builder, udd_assets::tex_land_ec::UDDP_SOURCE_MATERIALS_ENTRY_VPATH, b"[]");
        // A routing table without rows.
        add_metadata_file(&mut builder, udd_assets::tex_land_ec::UDDP_TRANSCODE_ENTRY_VPATH, b"");
        let bytes = builder.build().expect("build test package");
        udd_assets::TexLandEcPackage::from_uddp_package(
            UddpReader::open(bytes).expect("open test package"),
        )
        .expect("load EC land package")
    }

    /// Extract says where the payload went, or why it did not: an entry that cannot be read, a file that cannot be
    /// written.
    #[test]
    fn extract_tells_where_the_payload_went_or_why_not() {
        const PAYLOAD: &[u8] = b"payload";
        const ABSENT_ID: u32 = 7;
        let mut builder = UddpBuilder::new(LookupMode::DenseId);
        builder
            .add_file(AddFileRequest {
                data_type: DataType::Metadata as u8,
                compression: CompressionFlag::None,
                width: 0,
                height: 0,
                virtual_path: None,
                path_hash64: None,
                id: Some(0),
                data: PAYLOAD,
            })
            .expect("add file");
        let mut app = empty_test_app(ViewMode::Package);
        app.package = Some(UddpReader::open(builder.build().expect("build package")).expect("open package"));
        let entry = |id| EntryInfo { key: FileKey::Id(id), raw_size: 0, stored_size: 0, data_type: 0, codec: udd_container::Codec::None, offset: 0 };
        app.entries = vec![entry(0), entry(ABSENT_ID)];
        let dir = std::env::temp_dir().join(format!("uddp-inspector-extract-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        let written = dir.join("entry.bin");
        app.extract_payload_to(0, |name| {
            assert_eq!(name, "entry_0.bin");
            Some(written.clone())
        });
        assert_eq!(app.extract_outcome, Some(Ok(written.clone())));
        assert_eq!(std::fs::read(&written).unwrap(), PAYLOAD);

        app.extract_payload_to(0, |_| Some(dir.join("no such folder").join("entry.bin")));
        assert!(matches!(&app.extract_outcome, Some(Err(message)) if message.starts_with("Extract to ")));

        app.extract_payload_to(1, |_| panic!("no file is asked for when the entry cannot be read"));
        assert!(matches!(&app.extract_outcome, Some(Err(message)) if message.contains("cannot be read")));

        // Cancelling the file dialog leaves the last outcome.
        app.extract_payload_to(0, |_| None);
        assert!(matches!(&app.extract_outcome, Some(Err(_))));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn test_clear_preview_state() {
        let mut app = InspectorApp {
            settings: AppSettings::default(),
            package: None,
            entries: Vec::new(),
            atlas_pages: HashMap::new(),
            selected_idx: None,
            filter: String::new(),
            hide_empty_entries: true,
            package_path: None,
            mobile_anim_cc_package: None,
            mobile_anim_ec_package: None,
            effects_viewer: None,
            strides_panel: None,
            in_betweens: Default::default(),
            gumps_package: None,
            tilemeta_image_holders: None,
            selected_texture_ref: None,
            selected_mobile_anim_index: 0,
            selected_mobile_anim_frame_index: 0,
            mobile_anim_is_playing: false,
            mobile_anim_last_frame_time: 0.0,
            mobile_anim_playback_speed: 1.0,
            mobile_anim_loop: true,
            mobile_anim_frame_reset_pending: false,
            mobile_anim_tree_order: MobileAnimTreeOrder::BodyType,
            mobile_anim_tree_collapse_revision: 0,
            view_mode: ViewMode::Package,
            virtual_entries: Vec::new(),
            virtual_material_entries: Vec::new(),
            virtual_entry_mode: VirtualEntryMode::Entry,
            selected_virtual_idx: None,
            preview_text: Some("hello".to_string()),
            preview_texture: None,
            preview_texture_size: Some([10, 10]),
            preview_rgba: None,
            export_format: Default::default(),
            atlas_texture: None,
            atlas_texture_size: Some([20, 20]),
            atlas_text: Some("world".to_string()),
            decoded_atlas_page_index: Some(7),
            decoded_atlas_page: Some(DecodedAtlasPage {
                rgba: vec![255, 0, 0, 255],
                width: 1,
                height: 1,
            }),
            atlas_page_bytes: None,
            preview_mode: PreviewModeKind::Atlas,
            image_window_open: true,
            image_window_mode: PreviewModeKind::Atlas,
            texture_zoom: 2.5,
            focus_filter: false,
            scroll_to_selected: false,
            extract_outcome: None,
        };

        app.clear_preview_state();

        assert_eq!(app.preview_text, None);
        assert_eq!(app.preview_texture_size, None);
        assert_eq!(app.atlas_texture_size, None);
        assert_eq!(app.atlas_text, None);
        assert_eq!(app.decoded_atlas_page_index, None);
        assert!(app.decoded_atlas_page.is_none());
        assert_eq!(app.preview_mode, PreviewModeKind::Entry);
        assert_eq!(app.image_window_mode, PreviewModeKind::Entry);
        assert_eq!(app.texture_zoom, 1.0);
    }

    /// The export writes the decoded pixels of the texture shown, and none once another texture replaced it
    /// without them; the Full Atlas view exports the decoded page.
    #[test]
    fn the_export_takes_the_decoded_pixels_of_the_image_shown() {
        const PIXELS: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];
        let ctx = egui::Context::default();
        let mut app = empty_test_app(ViewMode::Package);
        app.set_preview_image(&ctx, "entry", [2, 1], &PIXELS, "Entry".to_owned());
        assert_eq!(app.active_preview_rgba(), Some((2, 1, &PIXELS[..])));
        app.preview_texture = Some(ctx.load_texture("other", egui::ColorImage::filled([1, 1], egui::Color32::RED), Default::default()));
        assert_eq!(app.active_preview_rgba(), None);

        app.preview_mode = PreviewModeKind::Atlas;
        app.decoded_atlas_page = Some(DecodedAtlasPage { rgba: PIXELS[..4].to_vec(), width: 1, height: 1 });
        assert_eq!(app.active_preview_rgba(), None, "no page shown yet");
        app.atlas_texture = app.preview_texture.clone();
        assert_eq!(app.active_preview_rgba(), Some((1, 1, &PIXELS[..4])));
    }

    #[test]
    fn test_filtered_package_indices() {
        let mut app = InspectorApp {
            settings: AppSettings::default(),
            package: None,
            entries: vec![
                EntryInfo {
                    key: FileKey::Id(42),
                    raw_size: 100,
                    stored_size: 100,
                    data_type: 1, // Art
                    codec: udd_container::Codec::None,
                    offset: 0,
                },
                EntryInfo {
                    key: FileKey::PathHash(0xABCDEF1234567890),
                    raw_size: 200,
                    stored_size: 200,
                    data_type: 9, // Texture (maps to "Texture")
                    codec: udd_container::Codec::None,
                    offset: 0,
                },
                EntryInfo {
                    key: FileKey::Id(999),
                    raw_size: 300,
                    stored_size: 300,
                    data_type: 3, // Map (maps to "Map")
                    codec: udd_container::Codec::None,
                    offset: 0,
                },
                EntryInfo {
                    key: FileKey::Id(5555),
                    raw_size: 0,
                    stored_size: 0,
                    data_type: 1,
                    codec: udd_container::Codec::None,
                    offset: 0,
                },
            ],
            atlas_pages: HashMap::new(),
            selected_idx: None,
            filter: String::new(),
            hide_empty_entries: true,
            package_path: None,
            mobile_anim_cc_package: None,
            mobile_anim_ec_package: None,
            effects_viewer: None,
            strides_panel: None,
            in_betweens: Default::default(),
            gumps_package: None,
            tilemeta_image_holders: None,
            selected_texture_ref: None,
            selected_mobile_anim_index: 0,
            selected_mobile_anim_frame_index: 0,
            mobile_anim_is_playing: false,
            mobile_anim_last_frame_time: 0.0,
            mobile_anim_playback_speed: 1.0,
            mobile_anim_loop: true,
            mobile_anim_frame_reset_pending: false,
            mobile_anim_tree_order: MobileAnimTreeOrder::BodyType,
            mobile_anim_tree_collapse_revision: 0,
            view_mode: ViewMode::Package,
            virtual_entries: Vec::new(),
            virtual_material_entries: Vec::new(),
            virtual_entry_mode: VirtualEntryMode::Entry,
            selected_virtual_idx: None,
            preview_text: None,
            preview_texture: None,
            preview_texture_size: None,
            preview_rgba: None,
            export_format: Default::default(),
            atlas_texture: None,
            atlas_texture_size: None,
            atlas_text: None,
            decoded_atlas_page_index: None,
            decoded_atlas_page: None,
            atlas_page_bytes: None,
            preview_mode: PreviewModeKind::Entry,
            image_window_open: false,
            image_window_mode: PreviewModeKind::Entry,
            texture_zoom: 1.0,
            focus_filter: false,
            scroll_to_selected: false,
            extract_outcome: None,
        };

        // Empty filter matches all
        assert_eq!(app.filtered_package_indices(), vec![0, 1, 2]);

        app.hide_empty_entries = false;
        assert_eq!(app.filtered_package_indices(), vec![0, 1, 2, 3]);
        app.hide_empty_entries = true;

        // Filter by Decimal ID
        app.filter = "42".to_string();
        assert_eq!(app.filtered_package_indices(), vec![0]);

        // Filter by Hex Hash
        app.filter = "0xABCDEF1234567890".to_string();
        assert_eq!(app.filtered_package_indices(), vec![1]);

        // Filter by Hex Hash without 0x prefix
        app.filter = "ABCDEF1234567890".to_string();
        assert_eq!(app.filtered_package_indices(), vec![1]);

        // Filter by data type name substring
        app.filter = "text".to_string();
        assert_eq!(app.filtered_package_indices(), vec![1]);

        app.filter = "art".to_string();
        assert_eq!(app.filtered_package_indices(), vec![0]);

        app.filter = "5555".to_string();
        assert_eq!(app.filtered_package_indices(), Vec::<usize>::new());
        app.hide_empty_entries = false;
        assert_eq!(app.filtered_package_indices(), vec![3]);
    }

    #[test]
    fn test_filtered_virtual_indices() {
        let mut app = InspectorApp {
            settings: AppSettings::default(),
            package: None,
            entries: Vec::new(),
            atlas_pages: HashMap::new(),
            selected_idx: None,
            filter: String::new(),
            hide_empty_entries: true,
            package_path: None,
            mobile_anim_cc_package: None,
            mobile_anim_ec_package: None,
            effects_viewer: None,
            strides_panel: None,
            in_betweens: Default::default(),
            gumps_package: None,
            tilemeta_image_holders: None,
            selected_texture_ref: None,
            selected_mobile_anim_index: 0,
            selected_mobile_anim_frame_index: 0,
            mobile_anim_is_playing: false,
            mobile_anim_last_frame_time: 0.0,
            mobile_anim_playback_speed: 1.0,
            mobile_anim_loop: true,
            mobile_anim_frame_reset_pending: false,
            mobile_anim_tree_order: MobileAnimTreeOrder::BodyType,
            mobile_anim_tree_collapse_revision: 0,
            view_mode: ViewMode::Virtual,
            virtual_entries: vec![
                VirtualEntry {
                    id: 100,
                    _data_type: 1,
                    kind: "CC Art".to_string(),
                    summary: "16x16 at 0,0".to_string(),
                    location: "page 0".to_string(),
                    data: VirtualEntryData::AtlasRect {
                        page_index: 0,
                        page_tile_idx: 0,
                        x: 0,
                        y: 0,
                        width: 16,
                        height: 16,
                        flags: 1,
                        upscale_factor: 1,
                        upscale_algorithm: 0,
                    },
                },
                VirtualEntry {
                    id: 200,
                    _data_type: 11,
                    kind: "TileMeta Land".to_string(),
                    summary: "Grass Tile".to_string(),
                    location: "metadata/land.bin".to_string(),
                    data: VirtualEntryData::TileMetaLand(TileMetaLandInfo {
                        texture_id: 5,
                        tile_type: 1,
                        flags: 0,
                        radar_color: [0, 255, 0, 255],
                        name: "Grass".to_string(),
                    }),
                },
                VirtualEntry {
                    id: 300,
                    _data_type: 9,
                    kind: "EC Land".to_string(),
                    summary: "empty".to_string(),
                    location: "missing page".to_string(),
                    data: VirtualEntryData::AtlasRect {
                        page_index: u32::MAX,
                        page_tile_idx: u16::MAX,
                        x: 0,
                        y: 0,
                        width: 0,
                        height: 0,
                        flags: 1,
                        upscale_factor: 1,
                        upscale_algorithm: 0,
                    },
                },
            ],
            virtual_material_entries: Vec::new(),
            virtual_entry_mode: VirtualEntryMode::Entry,
            selected_virtual_idx: None,
            preview_text: None,
            preview_texture: None,
            preview_texture_size: None,
            preview_rgba: None,
            export_format: Default::default(),
            atlas_texture: None,
            atlas_texture_size: None,
            atlas_text: None,
            decoded_atlas_page_index: None,
            decoded_atlas_page: None,
            atlas_page_bytes: None,
            preview_mode: PreviewModeKind::Entry,
            image_window_open: false,
            image_window_mode: PreviewModeKind::Entry,
            texture_zoom: 1.0,
            focus_filter: false,
            scroll_to_selected: false,
            extract_outcome: None,
        };

        // Empty filter matches all
        assert_eq!(app.filtered_virtual_indices(), vec![0, 1]);

        app.hide_empty_entries = false;
        assert_eq!(app.filtered_virtual_indices(), vec![0, 1, 2]);
        app.hide_empty_entries = true;

        // Filter by Decimal ID
        app.filter = "100".to_string();
        assert_eq!(app.filtered_virtual_indices(), vec![0]);

        // Filter by kind substring
        app.filter = "meta".to_string();
        assert_eq!(app.filtered_virtual_indices(), vec![1]);

        // Filter by summary substring
        app.filter = "grass".to_string();
        assert_eq!(app.filtered_virtual_indices(), vec![1]);

        app.filter = "300".to_string();
        assert_eq!(app.filtered_virtual_indices(), Vec::<usize>::new());
        app.hide_empty_entries = false;
        assert_eq!(app.filtered_virtual_indices(), vec![2]);
    }

    #[test]
    fn terrain_definition_path_uses_material_id_and_hashes_as_uop_path() {
        let path = terrain_definition_path(20_000_061);

        assert_eq!(path, "build/terraindefinition/20000061.bin");
        assert_eq!(
            uocf::uop_container::hash::hash_file_name_single(&path),
            uocf::uop_container::hash::hash_file_name_single(
                "build/terraindefinition/20000061.bin"
            )
        );
    }

    #[test]
    fn material_virtual_entries_preview_resolved_primary_texture_slot() {
        let app = empty_test_app(ViewMode::Virtual);
        let package = ec_land_test_package();

        let entries = app.detect_tex_land_ec_material_entries(&package);
        let material_entry = entries
            .iter()
            .find(|entry| entry.id == 52)
            .expect("material 52 entry");
        let VirtualEntryData::EcLandMaterial(info) = &material_entry.data else {
            panic!("expected material entry");
        };
        let preview = info.preview.as_ref().expect("material preview");

        assert_eq!(preview.slot_id, 100);
        assert_eq!(info.primary_texture_id, Some(2_000_520));
        assert_eq!(info.selected_textures.len(), 3);
        assert!(info.selected_textures.iter().any(|texture| {
            texture.layer_index == 3
                && texture.texture_id == 2_000_521
                && texture.runtime_slot_id == Some(100)
        }));
        assert_eq!(info.override_textures.len(), 2);
        assert!(info.override_textures.iter().any(|texture| {
            texture.role == "n"
                && texture.layer_index == Some(3)
                && texture.texture_id == 2_000_521
                && texture.runtime_slot_id == Some(100)
                && texture.repetition == Some(2.5)
        }));
        assert!(info.override_textures.iter().any(|texture| {
            texture.role == "noise"
                && texture.layer_index.is_none()
                && texture.texture_id == 2_000_520
                && texture.runtime_slot_id == Some(100)
        }));
    }

    #[test]
    fn gump_virtual_entries_report_single_and_atlas_sources() {
        let (reader, entries) = gumps_test_package();
        let mut app = empty_test_app(ViewMode::Virtual);
        app.entries = entries;
        let package = GumpsPackage::from_uddp_package(reader).expect("load gumps package");

        let entries = app.detect_gump_virtual_entries(&package);

        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].id, 42);
        assert_eq!(entries[0].kind, "Gump");
        assert!(entries[0].summary.contains("single payload"));
        let VirtualEntryData::Gump(single_info) = &entries[0].data else {
            panic!("expected single gump entry");
        };
        let GumpSourceInfo::SingleFile {
            source_entry_idx,
            raw_size,
        } = &single_info.source else {
            panic!("expected single file source");
        };
        assert_eq!(*source_entry_idx, Some(0));
        const SINGLE_GUMP_RGBA_BYTES: usize = 8;
        assert_eq!(*raw_size as usize, udd_assets::gumps::SINGLE_GUMP_HEADER_BYTES + SINGLE_GUMP_RGBA_BYTES);

        assert_eq!(entries[1].id, 50_001);
        assert!(entries[1].summary.contains("logical 2x1, stored from 1,0"), "{}", entries[1].summary);
        assert_eq!(entries[1].location, "page 0");
        let VirtualEntryData::Gump(atlas_info) = &entries[1].data else {
            panic!("expected atlas gump entry");
        };
        let GumpSourceInfo::AtlasSlot {
            page_index,
            page_gump_index,
            x,
            y,
            width,
            height,
            upscale_factor,
            offset_x,
            offset_y,
            canvas_width,
            canvas_height,
        } = &atlas_info.source else {
            panic!("expected atlas source");
        };
        assert_eq!(*page_index, 0);
        assert_eq!(*page_gump_index, 0);
        assert_eq!((*x, *y, *width, *height), (1, 0, 2, 2));
        assert_eq!(*upscale_factor, 2);
        assert_eq!((*offset_x, *offset_y, *canvas_width, *canvas_height), (1, 0, 2, 1));

        // The preview gets the whole canvas back: the stored texels at 2,0, transparent left of them.
        let image = package.read_gump_image(50_001).unwrap().into_whole();
        assert_eq!((image.physical_width, image.physical_height), (4, 2));
        assert_eq!(
            image.stored_rgba,
            [[0; 8].as_slice(), &[9, 10, 11, 12, 13, 14, 15, 16], &[0; 8], &[17, 18, 19, 20, 21, 22, 23, 24]].concat()
        );
    }

    /// eframe storage holding one settings string.
    struct StoredSettings(String);

    impl eframe::Storage for StoredSettings {
        fn get_string(&self, key: &str) -> Option<String> {
            (key == SETTINGS_KEY).then(|| self.0.clone())
        }

        fn set_string(&mut self, _key: &str, value: String) {
            self.0 = value;
        }

        fn remove_string(&mut self, _key: &str) {
            self.0.clear();
        }

        fn flush(&mut self) {}
    }

    /// Settings from before the preview background load with the viewer's own; a picked colour is kept.
    #[test]
    fn the_preview_background_defaults_to_the_viewers_own_and_is_kept() {
        let older = StoredSettings(r#"(last_package_dir:Some("/packages"))"#.to_string());
        let settings: AppSettings = eframe::get_value(&older, SETTINGS_KEY).expect("an older file loads");
        assert_eq!(settings.last_package_dir.as_deref(), Some(std::path::Path::new("/packages")));
        assert_eq!(settings.preview_background, uot_gui::ImageBackground::ViewerDefault);

        let mut storage = StoredSettings(String::new());
        let picked = uot_gui::ImageBackground::Color(uot_gui::image_background::WHITE_BACKGROUND);
        eframe::set_value(&mut storage, SETTINGS_KEY, &AppSettings { preview_background: picked, ..settings });
        let read: AppSettings = eframe::get_value(&storage, SETTINGS_KEY).unwrap();
        assert_eq!(read.preview_background, picked);
    }

    #[test]
    fn world_lights_virtual_entries_report_present_masks() {
        let app = empty_test_app(ViewMode::Virtual);
        let package = world_lights_test_package();

        let entries = app.detect_world_light_virtual_entries(&package);

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, 1);
        assert_eq!(entries[0].kind, "World Light");
        assert_eq!(entries[0].summary, "2x1 signed intensities | 2 B raw");
        assert_eq!(entries[0].location, "lights/00000001.i8");
        let VirtualEntryData::WorldLight(info) = &entries[0].data else {
            panic!("expected world light entry");
        };
        assert_eq!(info.width, 2);
        assert_eq!(info.height, 1);
        assert_eq!(info.flags, udd_assets::world_lights::SLOT_FLAG_PRESENT);
    }

    #[test]
    fn test_detect_block_virtual_entries() {
        let app = InspectorApp {
            settings: AppSettings::default(),
            package: None,
            entries: vec![
                EntryInfo {
                    key: FileKey::Id(5),
                    raw_size: 1024,
                    stored_size: 1024,
                    data_type: DATA_TYPE_MAP,
                    codec: udd_container::Codec::None,
                    offset: 100,
                },
                EntryInfo {
                    key: FileKey::Id(10),
                    raw_size: 512,
                    stored_size: 512,
                    data_type: DATA_TYPE_STATIC,
                    codec: udd_container::Codec::None,
                    offset: 200,
                },
                EntryInfo {
                    key: FileKey::PathHash(1234), // Should be skipped (needs Id)
                    raw_size: 512,
                    stored_size: 512,
                    data_type: DATA_TYPE_STATIC,
                    codec: udd_container::Codec::None,
                    offset: 300,
                },
            ],
            atlas_pages: HashMap::new(),
            selected_idx: None,
            filter: String::new(),
            hide_empty_entries: true,
            package_path: None,
            mobile_anim_cc_package: None,
            mobile_anim_ec_package: None,
            effects_viewer: None,
            strides_panel: None,
            in_betweens: Default::default(),
            gumps_package: None,
            tilemeta_image_holders: None,
            selected_texture_ref: None,
            selected_mobile_anim_index: 0,
            selected_mobile_anim_frame_index: 0,
            mobile_anim_is_playing: false,
            mobile_anim_last_frame_time: 0.0,
            mobile_anim_playback_speed: 1.0,
            mobile_anim_loop: true,
            mobile_anim_frame_reset_pending: false,
            mobile_anim_tree_order: MobileAnimTreeOrder::BodyType,
            mobile_anim_tree_collapse_revision: 0,
            view_mode: ViewMode::Package,
            virtual_entries: Vec::new(),
            virtual_material_entries: Vec::new(),
            virtual_entry_mode: VirtualEntryMode::Entry,
            selected_virtual_idx: None,
            preview_text: None,
            preview_texture: None,
            preview_texture_size: None,
            preview_rgba: None,
            export_format: Default::default(),
            atlas_texture: None,
            atlas_texture_size: None,
            atlas_text: None,
            decoded_atlas_page_index: None,
            decoded_atlas_page: None,
            atlas_page_bytes: None,
            preview_mode: PreviewModeKind::Entry,
            image_window_open: false,
            image_window_mode: PreviewModeKind::Entry,
            texture_zoom: 1.0,
            focus_filter: false,
            scroll_to_selected: false,
            extract_outcome: None,
        };

        let virtuals = app.detect_block_virtual_entries();
        assert_eq!(virtuals.len(), 2);

        assert_eq!(virtuals[0].id, 5);
        assert_eq!(virtuals[0].kind, "Map Block");
        if let VirtualEntryData::MapBlock { source_entry_idx } = virtuals[0].data {
            assert_eq!(source_entry_idx, 0);
        } else {
            panic!("Expected MapBlock data");
        }

        assert_eq!(virtuals[1].id, 10);
        assert_eq!(virtuals[1].kind, "Static Block");
        if let VirtualEntryData::StaticBlock { source_entry_idx } = virtuals[1].data {
            assert_eq!(source_entry_idx, 1);
        } else {
            panic!("Expected StaticBlock data");
        }
    }
}
