pub(crate) mod camera_input;
pub mod cursor_controls;
pub mod window_controls;
pub mod input_actions;
#[cfg(unix)]
mod dev_control;

use crate::prelude::*;
use bevy::prelude::*;
use bevy::ecs::message::MessageReader;

/// App-only pointer for the opt-in controller. Never write it to Window: winit
/// interprets a changed Window cursor position as a request to warp the OS cursor.
#[derive(Resource, Default)]
pub struct InjectedPointer(pub Option<Vec2>);

pub(crate) fn effective_cursor_position(window: &Window, injected: Option<&InjectedPointer>) -> Option<Vec2> {
    injected.and_then(|pointer| pointer.0).or_else(|| window.cursor_position())
}

pub struct ControlsPlugin {
    pub registered_by: &'static str,
}
impl_tracked_plugin!(ControlsPlugin);
impl Plugin for ControlsPlugin {
    fn build(&self, app: &mut App) {
        log_plugin_build(self);
        app.add_plugins((
            crate::world::player_movement::PlayerMovementPlugin {
                registered_by: "ControlsPlugin",
            },
            window_controls::WindowControlsPlugin {
                registered_by: "ControlsPlugin",
            },
            cursor_controls::CursorControlsPlugin {
                registered_by: "ControlsPlugin",
            },
        ));
        #[cfg(unix)]
        app.add_plugins(dev_control::DevControlPlugin { registered_by: "ControlsPlugin" });

        // CENTRAL INPUT DISPATCHER (Event-driven)
        app.add_systems(Update, sys_dispatch_keyboard_input);
    }
}

fn sys_dispatch_keyboard_input(
    mut evr_kbd: MessageReader<bevy::input::keyboard::KeyboardInput>,
    mut commands: Commands,
    settings: Res<Settings>,
    kbd_input: Res<ButtonInput<KeyCode>>,
    mut egui_contexts: bevy_egui::EguiContexts,
) {
    // Check if egui is currently using the keyboard to block global actions.
    if let Ok(ctx) = egui_contexts.ctx_mut() {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
    }

    for event in evr_kbd.read() {
        if !event.state.is_pressed() {
            continue;
        }

        use input_actions::*;
        let key = event.key_code;

        // Helper for modifiers
        let ctrl = kbd_input.pressed(KeyCode::ControlLeft) || kbd_input.pressed(KeyCode::ControlRight);
        let alt = kbd_input.pressed(KeyCode::AltLeft) || kbd_input.pressed(KeyCode::AltRight);

        // Core UI Toggles
        if key == settings.keybindings.keybindings_help {
            commands.trigger(ActionToggleKeybindingsHelp);
        } else if key == settings.keybindings.user_settings {
            commands.trigger(ActionTogglePreferences);
        } else if key == settings.keybindings.shader_settings {
            commands.trigger(ActionToggleShaderSettings);
        } else if key == settings.keybindings.world_scene {
            commands.trigger(ActionToggleWorldScene);
        } else if key == settings.keybindings.effects {
            commands.trigger(ActionToggleEffectsDialog);
        } else if key == KeyCode::Escape {
            commands.trigger(ActionCloseActiveDialog);
        }
        // Combined actions
        else if key == KeyCode::F11 || (key == KeyCode::Enter && alt) {
            commands.trigger(ActionToggleFullscreen);
        } else if key == KeyCode::KeyG && ctrl {
            commands.trigger(ActionToggleTeleportDialog);
        } else if key == KeyCode::KeyU && ctrl {
            commands.trigger(ActionToggleGumpDialog);
        } else if key == KeyCode::KeyT && ctrl {
            commands.trigger(ActionToggleCursorTeleportMode);
        } else if key == KeyCode::KeyI && !ctrl && !alt {
            commands.trigger(ActionToggleCursorInspectPanel);
        }
    }
}
