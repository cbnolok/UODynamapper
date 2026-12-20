use crate::ui::dialogs;
use crate::input::input_actions::{ActionCloseActiveDialog, ActionToggleTeleportDialog};
use crate::world::teleport::teleport_player;
use crate::world::player::Player;
use crate::world::maps::WorldGeoData;
use crate::render::scene::RecomputeVisibleChunksEvent;
use crate::ingame_sysmessage_logger;
use crate::{
    render::view::camera::UiCameraResource,
    prelude::*,
};
use bevy::prelude::*;
use bevy_egui::{egui, EguiContexts, EguiPrimaryContextPass};

#[derive(Resource, Default)]
pub struct TeleportDialogState {
    pub open: bool,
    pub x: String,
    pub y: String,
    pub z: String,
    pub m: String,
}

pub struct TeleportPlugin {
    pub registered_by: &'static str,
}
impl_tracked_plugin!(TeleportPlugin);

impl Plugin for TeleportPlugin {
    fn build(&self, app: &mut App) {
        log_plugin_build(self);
        app.init_resource::<TeleportDialogState>()
            .add_observer(sys_teleport_toggle)
            .add_observer(sys_teleport_close)
            .add_systems(
                EguiPrimaryContextPass,
                sys_render_teleport_dialog.run_if(in_state(AppState::InGame)),
            );
    }
}

fn sys_teleport_toggle(
    _trigger: On<ActionToggleTeleportDialog>,
    mut state: ResMut<TeleportDialogState>,
) {
    log_system_add_one_shot::<TeleportPlugin>("Observer", "ActionToggleTeleportDialog", fname!());
    state.open = !state.open;
}

fn sys_teleport_close(
    _trigger: On<ActionCloseActiveDialog>,
    mut state: ResMut<TeleportDialogState>,
) {
    log_system_add_one_shot::<TeleportPlugin>("Observer", "ActionCloseActiveDialog", fname!());
    state.open = false;
}

pub fn sys_render_teleport_dialog(
    mut egui_contexts: EguiContexts,
    egui_ui_camera: Res<UiCameraResource>,
    mut state: ResMut<TeleportDialogState>,
    mut player_q: Query<(&mut Player, &mut Transform)>,
    mut chunk_recompute_writer: MessageWriter<RecomputeVisibleChunksEvent>,
    world_geo_data: Res<WorldGeoData>,
) {
    if !state.open {
        return;
    }

    // Try to get the egui context - if it fails, skip rendering this frame
    let Some(ctx) = dialogs::get_egui_context_ready_mut(&mut egui_contexts, &egui_ui_camera) else {
        return;
    };

    egui::Window::new("Teleport (GoTo)")
        .default_pos([400.0, 400.0])
        .fixed_size([100.0, 160.0])
        .collapsible(false)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("X:");
                ui.text_edit_singleline(&mut state.x);
            });
            ui.horizontal(|ui| {
                ui.label("Y:");
                ui.text_edit_singleline(&mut state.y);
            });
            ui.horizontal(|ui| {
                ui.label("Z:");
                ui.text_edit_singleline(&mut state.z);
            });
            ui.horizontal(|ui| {
                ui.label("M:");
                ui.text_edit_singleline(&mut state.m);
            });
            if ui.button("Teleport").clicked() {
                let uo_pos = match parse_teleport_target(&state) {
                    Ok(uo_pos) => uo_pos,
                    Err(error) => {
                        ingame_sysmessage_logger::error(error);
                        return;
                    }
                };
                if let Ok((mut player, mut transform)) = player_q.single_mut() {
                    if let Err(error) = teleport_player(&mut player, &mut transform, uo_pos, &world_geo_data) {
                        ingame_sysmessage_logger::error(error);
                        return;
                    }
                    // Always force a full recompute — same-map teleports must also
                    // despawn the old chunks and spawn the new visible set.
                    chunk_recompute_writer.write(RecomputeVisibleChunksEvent {});

                    ingame_sysmessage_logger::normal(format!(
                        "Teleported to [{}, {}, {}, {}]",
                        uo_pos.x, uo_pos.y, uo_pos.z, uo_pos.m
                    ));
                    state.open = false;
                }
            }
        });
}

/// The place the fields name, or a message naming the first field that holds none.
fn parse_teleport_target(state: &TeleportDialogState) -> Result<UOVec4, String> {
    fn field<T: TryFrom<i64>>(name: &str, text: &str, range: std::ops::RangeInclusive<i64>) -> Result<T, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err(format!("Teleport: {name} is empty"));
        }
        text.parse::<i64>()
            .ok()
            .filter(|value| range.contains(value))
            .and_then(|value| T::try_from(value).ok())
            .ok_or_else(|| {
                format!("Teleport: {name} must be a whole number from {} to {}, not {text}", range.start(), range.end())
            })
    }
    Ok(UOVec4::new(
        field("X", &state.x, u16::MIN.into()..=u16::MAX.into())?,
        field("Y", &state.y, u16::MIN.into()..=u16::MAX.into())?,
        field("Z", &state.z, i16::MIN.into()..=i16::MAX.into())?,
        field("M", &state.m, u8::MIN.into()..=u8::MAX.into())?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(x: &str, y: &str, z: &str, m: &str) -> TeleportDialogState {
        TeleportDialogState { open: true, x: x.into(), y: y.into(), z: z.into(), m: m.into() }
    }

    /// A place is read from fields with spaces around the numbers; an empty or wrong field is named in the message.
    #[test]
    fn teleport_fields_name_a_place_or_what_is_wrong() {
        assert!(parse_teleport_target(&fields(" 1496", "1628 ", "-5", "0")) == Ok(UOVec4::new(1496, 1628, -5, 0)));
        let error = |state| parse_teleport_target(&state).err();
        assert_eq!(error(fields("", "1628", "0", "0")).as_deref(), Some("Teleport: X is empty"));
        assert_eq!(error(fields("1496", "abc", "0", "0")).as_deref(),
            Some("Teleport: Y must be a whole number from 0 to 65535, not abc"));
        assert_eq!(error(fields("1496", "1628", "0", "256")).as_deref(),
            Some("Teleport: M must be a whole number from 0 to 255, not 256"));
    }
}
