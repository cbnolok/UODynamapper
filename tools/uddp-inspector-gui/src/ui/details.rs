use eframe::egui;
use udd_assets::hues::HUES_TEXTURE_ENTRY_PATH;
use udd_container::{FileKey, xxh64_virtual_path};
use crate::app::{InspectorApp, MAX_INLINE_PREVIEW_WIDTH, MAX_INLINE_PREVIEW_HEIGHT};
use crate::logic::discovery::upscale_algorithm_name;
use crate::models::{PreviewModeKind, ViewMode, VirtualEntryData};
use uocf::image_export::{sanitize_file_stem, ExportImage, ImageFileFormat};
use crate::ui::{metadata_grid, metadata_label};
use crate::utils::{
    atlas_page_paths,
    atlas_pixel_format_to_str,
    compression_to_str,
    data_type_to_str,
    format_size,
};

const DETAILS_SECTION_SPACING_SMALL: f32 = 5.0;
const DETAILS_SECTION_SPACING_LARGE: f32 = 10.0;
const DETAILS_TEXT_PREVIEW_BOTTOM_PADDING: f32 = 20.0;
const EXPORT_FALLBACK_STEM: &str = "texture";
const EXPORT_FORMAT_HOVER: &str = "The decoded image, as shown (a BC-coded texture's lossy pixels): BMP is 32-bit with \
    alpha, PNG and WebP are lossless RGBA.";

impl InspectorApp {
    /// The export of the image shown, decoded (a BC-coded texture as its lossy pixels), in the chosen format.
    fn ui_export_menu(&mut self, ui: &mut egui::Ui, label: &str) {
        let config = egui::containers::menu::MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
        let (_, inner) = egui::containers::menu::MenuButton::new("Export ⏷").config(config).ui(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Format:");
                for format in ImageFileFormat::ALL {
                    if ui.add(egui::Button::selectable(self.export_format == format, format.label())).on_hover_text(EXPORT_FORMAT_HOVER).clicked() {
                        self.export_format = format;
                    }
                }
            });
            let clicked = ui.button(format!("Save image as {}...", self.export_format.label())).clicked();
            if clicked {
                ui.close();
            }
            clicked
        });
        if !inner.is_some_and(|inner| inner.inner) {
            return;
        }
        let Some((width, height, rgba)) = self.active_preview_rgba() else {
            log::warn!("The image shown has no decoded pixels to export.");
            return;
        };
        let image = ExportImage::Rgba { width, height, rgba: rgba.to_vec() };
        let format = self.export_format;
        let first_line = label.lines().next().unwrap_or_default();
        let name = format!("{}.{}", sanitize_file_stem(first_line, EXPORT_FALLBACK_STEM), format.extension());
        let Some(path) = uot_gui::file_dialog().add_filter(format!("{} image", format.label()), &[format.extension()]).set_file_name(name).save_file() else {
            return;
        };
        match image.write(&path, format) {
            Ok(()) => log::info!("Exported {}.", path.display()),
            Err(error) => log::error!("Export to {} failed: {error:#}", path.display()),
        }
    }

    pub fn ui_details(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, idx: usize) {
        ui.horizontal(|ui| {
            ui.heading("Entry Details");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.view_mode == ViewMode::Package {
                    if ui.button("💾 Extract").clicked() {
                        self.extract_payload(idx);
                    }
                }
                if ui.button("✖").clicked() {
                    self.selected_idx = None;
                    self.selected_virtual_idx = None;
                }
            });
        });
        match &self.extract_outcome {
            Some(Ok(path)) => {
                ui.label(format!("Extracted to {}", path.display()));
            }
            Some(Err(message)) => {
                ui.colored_label(ui.visuals().error_fg_color, message);
            }
            None => {}
        }
        ui.add_space(DETAILS_SECTION_SPACING_SMALL);

        // Render mode-specific metadata
        match self.view_mode {
            ViewMode::Package => self.ui_details_package(ctx, ui, idx),
            ViewMode::Virtual => self.ui_details_virtual(ctx, ui, idx),
            ViewMode::MobileAnimCc | ViewMode::MobileAnimEc | ViewMode::Effects => {}
        }

        ui.add_space(DETAILS_SECTION_SPACING_LARGE);
        ui.separator();
        ui.add_space(DETAILS_SECTION_SPACING_LARGE);
        ui.heading("Content Preview");

        // Image/Text preview section
        if let Some((texture, size, label)) = self.active_preview_image() {
            let (texture, label) = (texture.clone(), label.to_owned());
            ui.horizontal(|ui| {
                ui.label(&label);
                self.ui_export_menu(ui, &label);
            });
            ui.horizontal(|ui| {
                let panel_fill = ui.visuals().panel_fill;
                uot_gui::image_background_control(ui, &mut self.settings.preview_background, panel_fill);
            });
            if size[0] > MAX_INLINE_PREVIEW_WIDTH || size[1] > MAX_INLINE_PREVIEW_HEIGHT {
                ui.label(format!(
                    "Image is {}x{}, which is too large for the side panel. Open it in the separate window.",
                    size[0], size[1]
                ));
                if ui.button("Open Image Window").clicked() {
                    self.image_window_mode = self.preview_mode;
                    self.image_window_open = true;
                }
            } else {
                let background = self.settings.preview_background;
                egui::ScrollArea::both().show(ui, |ui| {
                    ui.add(background.under(
                        egui::Image::new(&texture)
                            .texture_options(uot_gui::PIXEL_ART_TEXTURE_OPTIONS),
                    ));
                });
            }
        } else if let Some(text) = &self.preview_text {
            egui::ScrollArea::vertical()
                .max_height(ui.available_height() - DETAILS_TEXT_PREVIEW_BOTTOM_PADDING)
                .show(ui, |ui| {
                    let mut t = text.as_str();
                    ui.add(
                        egui::TextEdit::multiline(&mut t)
                            .font(egui::TextStyle::Monospace)
                            .desired_width(f32::INFINITY)
                            .interactive(false),
                    );
                });
        } else {
            ui.label("Loading preview...");
        }
    }

    fn ui_details_package(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, idx: usize) {
        let (data_type, key, codec, raw_size, stored_size, format_label) = {
            let entry = &self.entries[idx];
            (
                entry.data_type,
                entry.key,
                entry.codec,
                entry.raw_size,
                entry.stored_size,
                self.package_entry_format_label(entry.key),
            )
        };
        let is_texture_type = data_type == 1 || data_type == 9;

        // Header buttons for image-enabled entries
        if self.preview_texture.is_some() || self.atlas_texture.is_some() || is_texture_type {
            let linked_v_idx = self.find_linked_virtual_entry(idx);

            ui.horizontal(|ui| {
                if self.atlas_texture.is_some() {
                    ui.selectable_value(
                        &mut self.preview_mode,
                        PreviewModeKind::Entry,
                        "Entry View",
                    );
                    ui.selectable_value(
                        &mut self.preview_mode,
                        PreviewModeKind::Atlas,
                        "Full Atlas",
                    );
                }

                if ui
                    .button(egui::RichText::new("🖼 Open Image Window").strong())
                    .clicked()
                {
                    self.image_window_mode = self.preview_mode;
                    self.image_window_open = true;
                }

                if let Some(v_idx) = linked_v_idx {
                    if ui
                        .button(egui::RichText::new("🔍 Show Atlas").color(egui::Color32::LIGHT_BLUE))
                        .on_hover_text(
                            "This entry is linked to virtual assets. Click to view them in the atlas.",
                        )
                        .clicked()
                    {
                        self.view_mode = ViewMode::Virtual;
                        self.select_virtual_entry(ctx, v_idx);
                        self.preview_mode = PreviewModeKind::Atlas;
                    }
                }
            });
            ui.add_space(DETAILS_SECTION_SPACING_SMALL);
        }

        // Package Entry ID / Hash
        ui.label(egui::RichText::new(format!("{:?}", key)).strong());
        ui.separator();
        metadata_grid("detail_grid").show(ui, |ui| {
            metadata_label(ui, "Data Type:");
            ui.label(format!(
                "{:?} ({})",
                data_type_to_str(data_type),
                data_type
            ));
            ui.end_row();
            metadata_label(ui, "Compression:");
            ui.label(compression_to_str(codec));
            ui.end_row();
            if let Some(format_label) = format_label {
                metadata_label(ui, "Format:");
                ui.label(format_label);
                ui.end_row();
            }
            metadata_label(ui, "Raw Size:");
            ui.label(format_size(raw_size as u64));
            ui.end_row();
            metadata_label(ui, "Stored Size:");
            ui.label(format_size(stored_size as u64));
            ui.end_row();
        });
    }

    fn package_entry_format_label(&self, key: FileKey) -> Option<&'static str> {
        let FileKey::PathHash(hash) = key else {
            return None;
        };

        if hash == xxh64_virtual_path(HUES_TEXTURE_ENTRY_PATH) {
            return Some("rgba8888");
        }

        self.atlas_pages
            .iter()
            .find_map(|(&page_idx, page_info)| {
                atlas_page_paths(page_idx)
                    .iter()
                    .any(|path| xxh64_virtual_path(path) == hash)
                    .then_some(atlas_pixel_format_to_str(page_info.pixel_format))
            })
    }

    /// Finds if a physical package entry is referenced by a virtual entry (e.g. CC Art -> Atlas Page)
    fn find_linked_virtual_entry(&self, entry_idx: usize) -> Option<usize> {
        match self.entries[entry_idx].key {
            FileKey::Id(id) => self.virtual_entries.iter().position(|v| v.id == id),
            FileKey::PathHash(h) => {
                for &page_idx in self.atlas_pages.keys() {
                    let has_match = atlas_page_paths(page_idx)
                        .iter()
                        .any(|path| xxh64_virtual_path(path) == h);

                    if has_match {
                        return self.virtual_entries.iter().position(|v| {
                            if let VirtualEntryData::AtlasRect { page_index, .. } = v.data {
                                page_index == page_idx
                            } else {
                                false
                            }
                        });
                    }
                }
                None
            }
        }
    }

    fn ui_details_virtual(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, _idx: usize) {
        let Some(v_idx) = self.selected_virtual_idx else {
            return;
        };
        let ventry = self.active_virtual_entries()[v_idx].clone();

        ui.horizontal(|ui| {
            if let VirtualEntryData::AtlasRect { .. } = ventry.data {
                ui.selectable_value(&mut self.preview_mode, PreviewModeKind::Entry, "Tile View");
                ui.selectable_value(&mut self.preview_mode, PreviewModeKind::Atlas, "Full Atlas");

                if ui
                    .button(egui::RichText::new("🖼 Open Atlas in Window").strong())
                    .clicked()
                {
                    self.image_window_mode = PreviewModeKind::Atlas;
                    self.image_window_open = true;
                }
            } else if self.preview_texture.is_some() {
                if ui
                    .button(egui::RichText::new("🖼 Open Image Window").strong())
                    .clicked()
                {
                    self.image_window_mode = PreviewModeKind::Entry;
                    self.image_window_open = true;
                }
            }
        });
        ui.add_space(DETAILS_SECTION_SPACING_SMALL);

        // Virtual Asset ID and Kind
        ui.label(egui::RichText::new(format!("{} ID: {}", ventry.kind, ventry.id)).strong());
        ui.separator();
        metadata_grid("detail_grid_v").show(ui, |ui| {
            metadata_label(ui, "Kind:");
            ui.label(&ventry.kind);
            ui.end_row();
            metadata_label(ui, "Summary:");
            ui.label(&ventry.summary);
            ui.end_row();
            metadata_label(ui, "Location:");
            ui.label(&ventry.location);
            ui.end_row();
            match &ventry.data {
                VirtualEntryData::AtlasRect {
                    page_index,
                    page_tile_idx,
                    x,
                    y,
                    width,
                    height,
                    flags,
                    upscale_factor,
                    upscale_algorithm,
                } => {
                    metadata_label(ui, "Page Index:");
                    ui.label(page_index.to_string());
                    ui.end_row();
                    metadata_label(ui, "Page Tile:");
                    ui.label(page_tile_idx.to_string());
                    ui.end_row();
                    metadata_label(ui, "Rect:");
                    ui.label(format!("{},{} - {}x{}", x, y, width, height));
                    ui.end_row();
                    metadata_label(ui, "Logical Size:");
                    ui.label(format!(
                        "{:.1}x{:.1}",
                        *width as f32 / f32::from((*upscale_factor).max(1)),
                        *height as f32 / f32::from((*upscale_factor).max(1))
                    ));
                    ui.end_row();
                    metadata_label(ui, "Upscale:");
                    ui.label(format!(
                        "{} {}x (code {})",
                        upscale_algorithm_name(*upscale_algorithm),
                        upscale_factor,
                        upscale_algorithm
                    ));
                    ui.end_row();
                    metadata_label(ui, "Flags:");
                    ui.label(format!("0x{:04X}", flags));
                    ui.end_row();
                }
                VirtualEntryData::EcLandMaterial(info) => {
                    metadata_label(ui, "Material ID:");
                    ui.label(info.material_id.to_string());
                    ui.end_row();
                    metadata_label(ui, "Material Name ID:");
                    ui.label(info.material_name_id.to_string());
                    ui.end_row();
                    metadata_label(ui, "TerrainDefinition Path:");
                    ui.label(&info.terrain_definition_path);
                    ui.end_row();
                    metadata_label(ui, "TerrainDefinition Hash:");
                    ui.label(format!("0x{:016X}", info.terrain_definition_hash64));
                    ui.end_row();
                    metadata_label(ui, "Primary Texture:");
                    ui.label(
                        info.primary_texture_id
                            .map(|texture_id| texture_id.to_string())
                            .unwrap_or_else(|| "<missing>".to_string()),
                    );
                    ui.end_row();
                    metadata_label(ui, "Layer Class:");
                    ui.label(info.layer_class.map_or("<missing>", |class| class.as_str()));
                    ui.end_row();
                    metadata_label(ui, "Aliases:");
                    ui.label(info.alias_count.to_string());
                    ui.end_row();
                    metadata_label(ui, "Selected Textures:");
                    ui.label(info.selected_texture_count.to_string());
                    ui.end_row();
                    if !info.selected_textures.is_empty() {
                        metadata_label(ui, "Material Layers:");
                        ui.label(format_material_layers(&info.selected_textures));
                        ui.end_row();
                    }
                    if !info.override_textures.is_empty() {
                        metadata_label(ui, "Linked Textures:");
                        ui.label(format_override_textures(&info.override_textures));
                        ui.end_row();
                    }
                    if let Some(preview) = info.preview.as_ref() {
                        metadata_label(ui, "Preview Slot:");
                        ui.label(preview.slot_id.to_string());
                        ui.end_row();
                        metadata_label(ui, "Preview Rect:");
                        ui.label(format!(
                            "page {} {},{} - {}x{}",
                            preview.page_index,
                            preview.x,
                            preview.y,
                            preview.width,
                            preview.height
                        ));
                        ui.end_row();
                    }
                }
                VirtualEntryData::TileMetaLand(info) => {
                    metadata_label(ui, "Texture:");
                    ui.label(info.texture_id.to_string());
                    ui.end_row();
                    metadata_label(ui, "Tile Type:");
                    ui.label(info.tile_type.to_string());
                    ui.end_row();
                    metadata_label(ui, "Name:");
                    ui.label(if info.name.is_empty() {
                        "<unnamed>"
                    } else {
                        &info.name
                    });
                    ui.end_row();
                }
                VirtualEntryData::TileMetaItem(info) => {
                    metadata_label(ui, "EC Texture:");
                    ui.label(info.ec_texture_id.to_string());
                    ui.end_row();
                    metadata_label(ui, "Main Texture:");
                    ui.label(match &info.main_texture {
                        Some(main) => format!(
                            "{} ({}; {}, {} confidence)",
                            main.texture_id,
                            main.stable_role,
                            main.reason,
                            if main.low_confidence { "low" } else { "high" }
                        ),
                        None => "none".to_string(),
                    });
                    ui.end_row();
                    metadata_label(ui, "CC Texture:");
                    ui.label(info.cc_texture_id.to_string());
                    ui.end_row();
                    for (client, animation) in &info.animations {
                        metadata_label(ui, &format!("{client} Animation:"));
                        ui.label(format!("{} frames, interval {}", animation.frames.len(), animation.interval))
                            .on_hover_text(format!("Items drawn in turn: {:?}", animation.frames));
                        ui.end_row();
                    }
                    metadata_label(ui, "Name:");
                    ui.label(if info.name.is_empty() {
                        "<unnamed>"
                    } else {
                        &info.name
                    });
                    ui.end_row();
                }
                VirtualEntryData::Gump(info) => {
                    metadata_label(ui, "Gump ID:");
                    ui.label(ventry.id.to_string());
                    ui.end_row();
                    match &info.source {
                        crate::models::GumpSourceInfo::SingleFile {
                            source_entry_idx,
                            raw_size,
                        } => {
                            metadata_label(ui, "Source:");
                            ui.label("single payload");
                            ui.end_row();
                            metadata_label(ui, "Raw Size:");
                            ui.label(format_size(*raw_size as u64));
                            ui.end_row();
                            if let Some(source_entry_idx) = source_entry_idx {
                                metadata_label(ui, "Entry Index:");
                                ui.label(source_entry_idx.to_string());
                                ui.end_row();
                            }
                        }
                        crate::models::GumpSourceInfo::AtlasSlot {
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
                        } => {
                            metadata_label(ui, "Source:");
                            ui.label("atlas slot");
                            ui.end_row();
                            metadata_label(ui, "Page Index:");
                            ui.label(page_index.to_string());
                            ui.end_row();
                            metadata_label(ui, "Page Gump:");
                            ui.label(page_gump_index.to_string());
                            ui.end_row();
                            metadata_label(ui, "Rect:");
                            ui.label(format!("{},{} - {}x{}", x, y, width, height));
                            ui.end_row();
                            metadata_label(ui, "Logical Size:");
                            ui.label(format!("{}x{}", canvas_width, canvas_height));
                            ui.end_row();
                            metadata_label(ui, "Stored At:");
                            ui.label(format!(
                                "{},{} - {}x{} logical",
                                offset_x,
                                offset_y,
                                u32::from(*width) / u32::from((*upscale_factor).max(1)),
                                u32::from(*height) / u32::from((*upscale_factor).max(1))
                            ));
                            ui.end_row();
                            metadata_label(ui, "Upscale:");
                            ui.label(format!("{}x", upscale_factor));
                            ui.end_row();
                        }
                    }
                }
                VirtualEntryData::WorldLight(info) => {
                    metadata_label(ui, "Light ID:");
                    ui.label(ventry.id.to_string());
                    ui.end_row();
                    metadata_label(ui, "Size:");
                    ui.label(format!("{}x{}", info.width, info.height));
                    ui.end_row();
                    metadata_label(ui, "Format:");
                    ui.label("rgba8888");
                    ui.end_row();
                    metadata_label(ui, "Flags:");
                    ui.label(format!("0x{:04X}", info.flags));
                    ui.end_row();
                    metadata_label(ui, "Path:");
                    ui.label(&info.path);
                    ui.end_row();
                }
                VirtualEntryData::TexAuxEc(info) => {
                    let slot = &info.slot;
                    metadata_label(ui, "Texture ID:");
                    ui.label(format!("{} (0x{:08X})", slot.texture_id, slot.texture_id));
                    ui.end_row();
                    metadata_label(ui, "Holds:");
                    ui.label(&info.content);
                    ui.end_row();
                    metadata_label(ui, "Size:");
                    ui.label(format!("{}x{}", slot.width, slot.height));
                    ui.end_row();
                    metadata_label(ui, "Format:");
                    ui.label(crate::logic::discovery::tex_aux_ec_format_name(slot));
                    ui.end_row();
                    metadata_label(ui, "Family / Role:");
                    ui.label(format!("{} / {}", slot.logical_family, slot.stable_role));
                    ui.end_row();
                    metadata_label(ui, "Payload:");
                    ui.label(if slot.is_missing_source() {
                        format!("{} (source missing from the client: the missing-texture image)", info.path)
                    } else {
                        info.path.clone()
                    });
                    ui.end_row();
                }
                VirtualEntryData::PaperdollFrame(info) => {
                    let record = &info.record;
                    metadata_label(ui, "Frame:");
                    ui.label(format!("{} of set {}", record.frame_number, record.set));
                    ui.end_row();
                    metadata_label(ui, "Size:");
                    ui.label(format!("{}x{}", record.width, record.height));
                    ui.end_row();
                    metadata_label(ui, "Origin:");
                    ui.label(format!("{}, {} from the anchor", record.x, record.y));
                    ui.end_row();
                    metadata_label(ui, "Hue Mode:");
                    ui.label(crate::logic::discovery::paperdoll_hue_mode_name(record.hue_mode));
                    ui.end_row();
                    metadata_label(ui, "Path:");
                    ui.label(&info.path);
                    ui.end_row();
                }
                VirtualEntryData::MapBlock { .. } | VirtualEntryData::StaticBlock { .. } => {
                    metadata_label(ui, "Block ID:");
                    ui.label(ventry.id.to_string());
                    ui.end_row();
                }
                /*
                VirtualEntryData::DirectPayload { offset, size } => {
                    ui.label("Raw Offset:");
                    ui.label(format!("0x{:08X}", offset));
                    ui.end_row();
                    ui.label("Size:");
                    ui.label(format_size(*size as u64));
                    ui.end_row();
                }
                */
            }
        });
        if let VirtualEntryData::TileMetaItem(info) = &ventry.data {
            let image_packages =
                self.tilemeta_image_holders.as_ref().map_or(&[][..], |holders| holders.loaded_paths.as_slice());
            let selected = self.selected_texture_ref.filter(|(tile_id, _)| *tile_id == ventry.id).map(|(_, index)| index);
            if let Some(index) = ui_tilemeta_texture_refs(ui, ventry.id, info, image_packages, selected) {
                self.show_texture_ref_image(ctx, ventry.id, index);
            }
        }
    }
}

/// The item's texture refs, one row each, with the image packages they were looked up in; returns the index of the
/// ref whose texture id was clicked to show its image.
fn ui_tilemeta_texture_refs(
    ui: &mut egui::Ui,
    tile_id: u32,
    info: &crate::models::TileMetaItemInfo,
    image_packages: &[std::path::PathBuf],
    selected: Option<usize>,
) -> Option<usize> {
    ui.add_space(DETAILS_SECTION_SPACING_LARGE);
    ui.label(egui::RichText::new(format!("Texture Refs ({})", info.texture_refs.len())).strong());
    if image_packages.is_empty() {
        ui.label("Image packages: none found beside the tilemeta or in the package folder");
    } else {
        ui.label("Image packages:");
        for path in image_packages {
            ui.add(egui::Label::new(path.display().to_string()).wrap());
        }
    }
    if info.texture_refs.is_empty() {
        ui.label("No tileart texture refs.");
        return None;
    }
    ui.label("Click a texture id to show its image.");
    let mut clicked = None;
    egui::ScrollArea::horizontal().id_salt(("tilemeta_refs_scroll", tile_id)).show(ui, |ui| {
        egui::Grid::new(("tilemeta_refs", tile_id)).striped(true).show(ui, |ui| {
            for header in TEXTURE_REF_COLUMNS {
                ui.label(egui::RichText::new(header).strong());
            }
            ui.end_row();
            for (index, tex_ref) in info.texture_refs.iter().enumerate() {
                ui.label(tex_ref.block_index.to_string());
                ui.label(tex_ref.item_index.to_string());
                if tex_ref.image_holder.has_image() {
                    if ui.selectable_label(selected == Some(index), tex_ref.texture_id.to_string()).clicked() {
                        clicked = Some(index);
                    }
                } else {
                    ui.label(tex_ref.texture_id.to_string());
                }
                ui.label(tex_ref.stable_role);
                ui.label(&tex_ref.physical_package);
                ui.label(&tex_ref.logical_family);
                ui.label(yes_no(tex_ref.primary_selected));
                ui.label(yes_no(tex_ref.auxiliary));
                ui.label(format!("{:.3}", tex_ref.stretch));
                ui.label(yes_no(tex_ref.is_main));
                ui.label(tex_ref.image_holder.to_string());
                ui.end_row();
            }
        });
    });
    clicked
}

const TEXTURE_REF_COLUMNS: [&str; 11] = [
    "Block", "Item", "Texture", "Role", "Package", "Family", "Primary", "Aux", "Stretch", "Main", "Image In",
];

fn yes_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

fn format_material_layers(textures: &[crate::models::EcLandMaterialTextureInfo]) -> String {
    textures
        .iter()
        .map(|texture| {
            let slot = texture
                .runtime_slot_id
                .map(|slot_id| slot_id.to_string())
                .unwrap_or_else(|| "missing".to_string());
            let primary = if texture.is_primary { " primary" } else { "" };
            format!(
                "{}: texture {} -> slot {} rep {:.3}{}",
                material_layer_name(texture.layer_index),
                texture.texture_id,
                slot,
                texture.repetition,
                primary
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn format_override_textures(textures: &[crate::models::EcLandMaterialOverrideTextureInfo]) -> String {
    textures
        .iter()
        .map(|texture| {
            let slot = texture
                .runtime_slot_id
                .map(|slot_id| slot_id.to_string())
                .unwrap_or_else(|| "missing".to_string());
            let layer = texture
                .layer_index
                .map(|layer_index| format!(" {}", material_layer_name(layer_index)))
                .unwrap_or_default();
            let repetition = texture
                .repetition
                .map(|value| format!(" rep {value:.3}"))
                .unwrap_or_default();
            format!(
                "{}{}: texture {} -> slot {}{}",
                texture.role,
                layer,
                texture.texture_id,
                slot,
                repetition
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn material_layer_name(layer_index: u32) -> String {
    match layer_index {
        0 => "layer 0 base/diffuse".to_string(),
        1 => "layer 1 detail".to_string(),
        2 => "layer 2 mask/alpha".to_string(),
        3 => "layer 3 normal".to_string(),
        u32::MAX => "unassigned layer".to_string(),
        _ => format!("layer {layer_index}"),
    }
}

