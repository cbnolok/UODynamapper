//! What a left click on the world does: nothing yet in select mode, and in teleport mode it moves the player to the
//! terrain cell under the cursor. Ctrl+T switches; the cursor overlay shows the mode. While the Effects window waits
//! for a click, the click is the window's alone (`ui::dialogs::effects`).
use crate::input::input_actions::ActionToggleCursorTeleportMode;
use crate::input::{InjectedPointer, effective_cursor_position};
use crate::render::picking::cursor_map_id;
use crate::render::picking::terrain_cursor::{TerrainCursor, TerrainCursorSystems};
use crate::render::scene::RecomputeVisibleChunksEvent;
use crate::ui::dialogs::effects::waits_for_click;
use crate::world::{maps::WorldGeoData, player::Player};
use crate::ingame_sysmessage_logger;
use crate::prelude::*;
use bevy::ecs::message::MessageWriter;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_egui::{EguiContexts, egui};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorMode {
    #[default]
    Select,
    Teleport,
}

#[derive(Resource, Default)]
pub struct CursorBehavior {
    pub mode: CursorMode,
}

impl CursorMode {
    pub fn label(self) -> &'static str {
        match self {
            CursorMode::Select => "Select",
            CursorMode::Teleport => "Teleport",
        }
    }
}

pub struct CursorControlsPlugin {
    pub registered_by: &'static str,
}
impl_tracked_plugin!(CursorControlsPlugin);

impl Plugin for CursorControlsPlugin {
    fn build(&self, app: &mut App) {
        log_plugin_build(self);
        app.init_resource::<CursorBehavior>()
            .add_observer(sys_toggle_cursor_mode)
            .add_systems(Update, sys_teleport_on_click.after(TerrainCursorSystems)
                .run_if(in_state(AppState::InGame).and_then(not(waits_for_click))));
    }
}

/// The pointer over the world.
#[derive(SystemParam)]
pub(crate) struct WorldPointer<'w, 's> {
    mouse: Res<'w, ButtonInput<MouseButton>>,
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    injected: Option<Res<'w, InjectedPointer>>,
    egui_contexts: EguiContexts<'w, 's>,
    terrain: Res<'w, TerrainCursor>,
}

impl WorldPointer<'_, '_> {
    /// Where in the window the world is clicked in this frame; `None` over a dialog, or while the pointer drags
    /// something of one.
    pub(crate) fn clicked(&mut self) -> Option<Vec2> {
        let position = effective_cursor_position(self.windows.single().ok()?, self.injected.as_deref())
            .filter(|_| self.mouse.just_pressed(MouseButton::Left))?;
        // `egui_wants_pointer_input` tells of the pointer of the last frame, which can have been elsewhere.
        let is_taken = self.egui_contexts.ctx_mut().is_ok_and(|ctx| {
            // egui counts in points, which the UI scale makes larger than the pixels of the window.
            let layer = ctx.layer_id_at(egui::pos2(position.x, position.y) / ctx.zoom_factor());
            ctx.egui_is_using_pointer() || layer.is_some_and(|layer| layer.order != egui::Order::Background)
        });
        (!is_taken).then_some(position)
    }

    /// The cell of the land that is clicked in this frame.
    pub(crate) fn clicked_cell(&mut self) -> Option<UOVec4> {
        let position = self.clicked()?;
        Some(self.terrain.hit.filter(|_| self.terrain.pointer == Some(position))?.logical)
    }
}

fn sys_toggle_cursor_mode(
    _trigger: On<ActionToggleCursorTeleportMode>,
    mut cursor: ResMut<CursorBehavior>,
) {
    cursor.mode = match cursor.mode {
        CursorMode::Select => CursorMode::Teleport,
        CursorMode::Teleport => CursorMode::Select,
    };
    ingame_sysmessage_logger::normal(format!("Cursor mode: {}", cursor.mode.label()));
}

pub(crate) fn sys_teleport_on_click(
    mut pointer: WorldPointer,
    mut player_q: Query<(&mut Player, &mut Transform)>,
    cursor: Res<CursorBehavior>,
    settings: Res<Settings>,
    mut chunk_recompute_writer: MessageWriter<RecomputeVisibleChunksEvent>,
    world_geo_data: Res<WorldGeoData>,
) {
    if cursor.mode != CursorMode::Teleport {
        return;
    }

    let Some(cell) = pointer.clicked_cell() else { return; };
    if let Ok((mut player, mut transform)) = player_q.single_mut() {
        let Some(map) = cursor_map_id(Some(&player), &settings) else { return; };
        if cell.m != map { return; }
        if crate::world::teleport::teleport_player(&mut player, &mut transform, cell, &world_geo_data).is_err() {
            return;
        }
        // Always force a full recompute so the new visible area loads immediately.
        chunk_recompute_writer.write(RecomputeVisibleChunksEvent {});
        ingame_sysmessage_logger::normal(format!(
            "Teleported to [{}, {}, {}, {}] via cursor",
            cell.x, cell.y, cell.z, cell.m
        ));
    }
}
