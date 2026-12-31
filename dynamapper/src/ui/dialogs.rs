pub mod effects;
pub mod keybindings_help;
pub mod gump;
pub mod image_background;
pub mod paperdoll_ec;
pub mod paperdoll_menu;
pub mod preferences;
pub mod teleport;
pub mod shading;
pub mod world_scene;

use crate::render::terrain::mesh_material::LandShaderModePresets;
use crate::render::uniform_state::UniformState;
use crate::render::view::camera::UiCameraResource;
use crate::settings::add_exit_save;
use crate::settings::shader_presets::{save_live_presets, SavedShaderPresets};
use crate::impl_tracked_plugin;
use crate::prelude::*;
use crate::util_lib::tracked_plugin::*;
use bevy::prelude::*;
use bevy_egui::EguiContexts;
use effects::EffectsDialogPlugin;
use gump::GumpDialogPlugin;
use keybindings_help::KeybindingsHelpPlugin;
use shading::{ShadingUiPlugin, ShadingUiState};
use preferences::PreferencesDialogPlugin;
use teleport::TeleportPlugin;
use world_scene::{WorldScenePlugin, WorldSceneUiState};

const HEX_RADIX: u32 = 16;

pub struct DialogsPlugin {
    pub registered_by: &'static str,
}
impl_tracked_plugin!(DialogsPlugin);

impl Plugin for DialogsPlugin {
    fn build(&self, app: &mut App) {
        log_plugin_build(self);
        app.add_plugins((
            PreferencesDialogPlugin {
                registered_by: "DialogsPlugin",
            },
            ShadingUiPlugin {
                registered_by: "DialogsPlugin",
            },
            KeybindingsHelpPlugin {
                registered_by: "DialogsPlugin",
            },
            GumpDialogPlugin {
                registered_by: "DialogsPlugin",
            },
            TeleportPlugin {
                registered_by: "DialogsPlugin",
            },
            WorldScenePlugin {
                registered_by: "DialogsPlugin",
            },
            EffectsDialogPlugin {
                registered_by: "DialogsPlugin",
            },
        ))
        .add_systems(Update, sys_sync_egui_context_scale_factor);
        add_exit_save(app, sys_save_shader_presets_on_exit);
    }
}

/// Closing the app closes the windows that edit the shader presets, and saves the edits as closing them does.
fn sys_save_shader_presets_on_exit(
    u: Res<UniformState>,
    shader_presets: Res<LandShaderModePresets>,
    mut saved_shader_presets: ResMut<SavedShaderPresets>,
    shading: Res<ShadingUiState>,
    world_scene: Res<WorldSceneUiState>,
) {
    if shading.open || world_scene.presets_edited {
        save_live_presets(&u, &shader_presets, &mut saved_shader_presets);
    }
}

fn sys_sync_egui_context_scale_factor(
    settings: Res<crate::settings::Settings>,
    egui_ui_camera: Res<UiCameraResource>,
    mut egui_contexts: EguiContexts,
) {
    // `EguiContextSettings::scale_factor` was removed: UI scale is now egui's own
    // zoom factor, which bevy_egui only mirrors into `EguiZoomFactor`.
    let Some(ctx) = get_egui_context_ready_mut(&mut egui_contexts, &egui_ui_camera) else {
        return;
    };

    let target_scale = if settings.app.window.ui_scale.is_finite() {
        settings.app.window.ui_scale.clamp(0.5, 3.0)
    } else {
        1.0
    };

    if (ctx.zoom_factor() - target_scale).abs() > 0.001 {
        log_system_add_update::<DialogsPlugin>(fname!());
        ctx.set_zoom_factor(target_scale);
    }
}

/// The digits of a hexadecimal number written with its prefix, as in 0x36D4; `None` without one.
fn hex_digits(text: &str) -> Option<&str> {
    text.strip_prefix("0x").or_else(|| text.strip_prefix("0X"))
}

/// Standard helper to get the egui context for the primary UI camera.
pub fn get_egui_context_ready_mut<'a>(
    egui_contexts: &'a mut EguiContexts,
    _egui_ui_camera: &Res<UiCameraResource>,
) -> Option<&'a mut bevy_egui::egui::Context> {
    // Reverted to standard egui: use the primary window context.
    egui_contexts.ctx_mut().ok()
}

