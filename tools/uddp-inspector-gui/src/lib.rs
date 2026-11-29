// Proving the in-between thread's closure `Send` walks through `InBetweenMaker` into wgpu's bind groups, deeper than
// the default limit of 128; newer compilers turn that overflow into a future-incompatibility warning.
#![recursion_limit = "256"]

use color_eyre::eyre;
use eframe::egui;
use uot_gui::{run_native_with_setup, NativeWindow};

mod app;
mod models;
mod utils;
mod logic;
mod ui;

use app::InspectorApp;
use models::{ViewMode, VirtualEntryMode};
use ui::mobile_anim::{ui_mobile_anim_cc, ui_mobile_anim_ec};
use utils::open_package_dialog;

const MAIN_LEFT_PANEL_DEFAULT_WIDTH: f32 = 300.0;
const MAIN_RIGHT_PANEL_DEFAULT_WIDTH: f32 = 450.0;
const LEFT_PANEL_SECTION_SPACING: f32 = 10.0;
const LEFT_PANEL_SUBSECTION_SPACING: f32 = 6.0;
const TEXTURE_VIEWER_FIT_VERTICAL_PADDING: f32 = 10.0;
const APP_VIEWPORT_WIDTH: f32 = 1200.0;
const APP_VIEWPORT_HEIGHT: f32 = 800.0;
const APP_MIN_VIEWPORT_WIDTH: f32 = 800.0;
const APP_MIN_VIEWPORT_HEIGHT: f32 = 600.0;
const TEXTURE_VIEWER_VIEWPORT_WIDTH: f32 = 960.0;
const TEXTURE_VIEWER_VIEWPORT_HEIGHT: f32 = 720.0;

pub fn run() -> eyre::Result<()> {
    color_eyre::install()?;

    run_native_with_setup(
        "uddp_inspector",
        NativeWindow {
            title: "UDDP Package Inspector",
            width: APP_VIEWPORT_WIDTH,
            height: APP_VIEWPORT_HEIGHT,
            min_width: APP_MIN_VIEWPORT_WIDTH,
            min_height: APP_MIN_VIEWPORT_HEIGHT,
        },
        false,
        |cc| {
            let mut app = InspectorApp::new(cc);
            // The package given as the argument, as the README says.
            if let Some(path) = std::env::args_os().nth(1) {
                app.open_package(path.into());
            }
            Ok(Box::new(app))
        },
    )
    .map_err(|e| eyre::eyre!("eframe error: {}", e))?;

    Ok(())
}

impl eframe::App for InspectorApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.handle_keyboard_navigation(&ctx);

        // Top panel: Package selector
        egui::Panel::top("top_panel").show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.button("📁 Open UDDP...").clicked() {
                    if let Some(path) = open_package_dialog(self.settings.last_package_dir.as_deref()) {
                        self.open_package(path);
                    }
                }
                if ui
                    .button("📂 Package folder...")
                    .on_hover_text(
                        "Where companion packages are looked up when they are not beside the opened package: \
                         a tilemeta's tex_art_ec, tex_aux_ec and tex_land_ec, an effects package's hues.uddp",
                    )
                    .clicked()
                {
                    if let Some(dir) = uot_gui::pick_folder() {
                        self.set_companion_package_dir(Some(dir));
                    }
                }
                if let Some(dir) = self.settings.companion_package_dir.clone() {
                    ui.label(dir.to_string_lossy());
                    if ui.small_button("✖").on_hover_text("Clear the package folder").clicked() {
                        self.set_companion_package_dir(None);
                    }
                }
                ui.separator();
                if let Some(path) = &self.package_path {
                    ui.label(egui::RichText::new(path.to_string_lossy()).strong());
                }
            });
        });

        // Left panel: Metadata and filtering
        egui::Panel::left("left_panel")
            .resizable(true)
            .default_size(MAIN_LEFT_PANEL_DEFAULT_WIDTH)
            .show(ui, |ui| {
                self.ui_left_panel(ui);
            });

        self.ensure_full_atlas_texture(&ctx);

        let selected_idx = match self.view_mode {
            ViewMode::Package => self.selected_idx,
            ViewMode::Virtual => self.selected_virtual_idx,
            ViewMode::MobileAnimCc | ViewMode::MobileAnimEc | ViewMode::Effects => None,
        };

        if self.view_mode == ViewMode::Effects {
            if let Some(viewer) = self.effects_viewer.as_mut().filter(|viewer| viewer.has_selection()) {
                egui::Panel::right("effects_details_panel")
                    .resizable(true)
                    .default_size(MAIN_RIGHT_PANEL_DEFAULT_WIDTH)
                    .show(ui, |ui| {
                        viewer.ui_details(&ctx, ui);
                    });
            }
        }

        // Right panel: Entry/Asset details (only shown if something is selected)
        if let Some(idx) = selected_idx {
            egui::Panel::right("right_panel")
                .resizable(true)
                .default_size(MAIN_RIGHT_PANEL_DEFAULT_WIDTH)
                .show(ui, |ui| {
                    self.ui_details(&ctx, ui, idx);
                });
        }

        // Central area: The big table
        egui::CentralPanel::default().show(ui, |ui| {
            if self.package.is_some() {
                match self.view_mode {
                    ViewMode::Package | ViewMode::Virtual => self.render_table(&ctx, ui),
                    ViewMode::MobileAnimCc => ui_mobile_anim_cc(self, &ctx, ui),
                    ViewMode::MobileAnimEc => ui_mobile_anim_ec(self, &ctx, ui),
                    ViewMode::Effects => match self.effects_viewer.as_mut() {
                        Some(viewer) => viewer.ui_tables(&ctx, ui),
                        None => {
                            ui.label("Not an effects package.");
                        }
                    },
                }
            } else {
                ui.centered_and_justified(|ui| {
                    ui.label("Select a .uddp file to begin inspection.");
                });
            }
        });

        // Optional separate window for large images
        if self.image_window_open {
            self.ui_texture_viewer_window(&ctx);
        }
        ui::strides::ui_strides_window(self, &ctx);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, app::SETTINGS_KEY, &self.settings);
    }
}

impl InspectorApp {
    fn ui_left_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("Package Info");

        let Some((version_major, version_minor, lookup_mode, file_count, dicts)) = self
            .package
            .as_ref()
            .map(|u_reader| {
                let header = u_reader.header();
                (
                    header.version_major,
                    header.version_minor,
                    u_reader.lookup_mode(),
                    header.file_count,
                    u_reader.dictionary_records(),
                )
            })
        else {
            ui.label("No package loaded.");
            return;
        };

        crate::ui::metadata_grid("header_grid").show(ui, |ui| {
            crate::ui::metadata_label(ui, "Version:");
            ui.label(format!("{}.{}", version_major, version_minor));
            ui.end_row();
            crate::ui::metadata_label(ui, "Lookup Mode:");
            ui.label(format!("{:?}", lookup_mode));
            ui.end_row();
            crate::ui::metadata_label(ui, "Files:");
            ui.label(file_count.to_string());
            ui.end_row();
        });

        ui.add_space(LEFT_PANEL_SECTION_SPACING);
        ui.separator();
        ui.add_space(LEFT_PANEL_SECTION_SPACING);

        // View Mode toggle (only if virtual entries were detected)
        if !self.virtual_entries.is_empty()
            || self.mobile_anim_cc_package.is_some()
            || self.mobile_anim_ec_package.is_some()
            || self.effects_viewer.is_some()
        {
            ui.heading("View Mode");
            ui.selectable_value(&mut self.view_mode, ViewMode::Package, "Package");
            if !self.virtual_entries.is_empty() {
                ui.selectable_value(&mut self.view_mode, ViewMode::Virtual, "Virtual");
            }
            if self.view_mode == ViewMode::Virtual && !self.virtual_material_entries.is_empty() {
                ui.add_space(LEFT_PANEL_SUBSECTION_SPACING);
                ui.label("Virtual Grouping");
                let old_mode = self.virtual_entry_mode;
                ui.selectable_value(&mut self.virtual_entry_mode, VirtualEntryMode::Entry, "Entry");
                ui.selectable_value(&mut self.virtual_entry_mode, VirtualEntryMode::Material, "Material");
                if self.virtual_entry_mode != old_mode {
                    self.selected_virtual_idx = None;
                    self.clear_preview_state();
                }
            }
            if self.mobile_anim_cc_package.is_some() {
                ui.selectable_value(&mut self.view_mode, ViewMode::MobileAnimCc, "CC Mobile Anim");
            }
            if self.mobile_anim_ec_package.is_some() {
                ui.selectable_value(&mut self.view_mode, ViewMode::MobileAnimEc, "EC Mobile Anim");
            }
            if self.effects_viewer.is_some() {
                ui.selectable_value(&mut self.view_mode, ViewMode::Effects, "Effects");
            }
            ui.add_space(LEFT_PANEL_SECTION_SPACING);
        }

        ui.label("Filter ID / Hash / Name:");
        let resp = ui.text_edit_singleline(&mut self.filter);
        if self.focus_filter {
            resp.request_focus();
            self.focus_filter = false;
        }
        if ui.checkbox(&mut self.hide_empty_entries, "Hide empty entries").changed() {
            self.selected_idx = None;
            self.selected_virtual_idx = None;
            self.clear_preview_state();
        }

        ui.add_space(LEFT_PANEL_SECTION_SPACING);
        ui.separator();
        ui.add_space(LEFT_PANEL_SECTION_SPACING);

        ui.heading("Dictionaries");
        if dicts.is_empty() {
            ui.label("No zstd dictionaries.");
            return;
        }

        egui::ScrollArea::vertical().show(ui, |ui| {
            crate::ui::metadata_grid("dict_grid").show(ui, |ui| {
                for (dtype, codec, size) in dicts {
                    crate::ui::metadata_label(ui, format!("T{}:", dtype));
                    ui.label(format!("{:?} ({})", codec, crate::utils::format_size(size as u64)));
                    ui.end_row();
                }
            });
        });
    }

    fn ui_texture_viewer_window(&mut self, ctx: &egui::Context) {
        let viewer_data = if let Some((texture, size, label)) = self.image_for_window() {
            Some((texture.clone(), size, label.to_string()))
        } else {
            None
        };

        let mut close_requested = false;
        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("texture_viewer"),
            egui::ViewportBuilder::default()
                .with_title("Texture Viewer")
                .with_inner_size([TEXTURE_VIEWER_VIEWPORT_WIDTH, TEXTURE_VIEWER_VIEWPORT_HEIGHT]),
            |ui, _class| {
                if ui.input(|i| i.viewport().close_requested()) {
                    close_requested = true;
                }

                egui::CentralPanel::default().show(ui, |ui| {
                    let Some((texture, size, label)) = &viewer_data else {
                        ui.label("No image available for the current selection.");
                        return;
                    };

                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(label.as_str()).strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Reset").clicked() {
                                self.texture_zoom = 1.0;
                            }
                            if ui.button("Fit").clicked() {
                                let available = ui.available_size();
                                let zoom_x = available.x / size[0] as f32;
                                let zoom_y = (available.y - TEXTURE_VIEWER_FIT_VERTICAL_PADDING) / size[1] as f32;
                                self.texture_zoom = zoom_x.min(zoom_y).clamp(0.1, 1.0);
                            }
                            ui.add(
                                egui::Slider::new(&mut self.texture_zoom, 0.1..=50.0)
                                    .logarithmic(true)
                                    .text("Zoom"),
                            );
                            if ui.button("➕").clicked() {
                                self.texture_zoom = (self.texture_zoom * 1.2).min(50.0);
                            }
                            if ui.button("➖").clicked() {
                                self.texture_zoom = (self.texture_zoom / 1.2).max(0.1);
                            }
                            ui.label(format!("{:.1}x", self.texture_zoom));
                        });
                    });
                    ui.separator();

                    // Handle mouse wheel zoom if hovering over the central panel and holding Command/Ctrl
                    // (or Shift, or a pinch: uot_gui's input options); the plain wheel scrolls.
                    self.texture_zoom =
                        (self.texture_zoom * ui.input(|i| i.zoom_delta())).clamp(0.1, 50.0);
                    if ui.input(|i| i.key_pressed(egui::Key::Plus)) {
                         self.texture_zoom = (self.texture_zoom * 1.2).min(50.0);
                    }
                    if ui.input(|i| i.key_pressed(egui::Key::Minus)) {
                         self.texture_zoom = (self.texture_zoom / 1.2).max(0.1);
                    }

                    egui::ScrollArea::both()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let zoom = self.texture_zoom;
                            let new_size = egui::vec2(size[0] as f32 * zoom, size[1] as f32 * zoom);
                            ui.add(self.settings.preview_background.under(
                                egui::Image::new(texture)
                                    .maintain_aspect_ratio(true)
                                    .texture_options(uot_gui::PIXEL_ART_TEXTURE_OPTIONS)
                                    .fit_to_exact_size(new_size),
                            ));
                        });
                });
            },
        );

        if close_requested {
            self.image_window_open = false;
        }
    }
}
