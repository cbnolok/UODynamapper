//! The World Scene window: the state the player or the server changes at run time, apart from the art direction of
//! the Shading Controls window.
//!
//! - Time of day and light level. Each render style has a preset per time of day, so the Time of Day buttons load the
//!   active style's preset of that period, as they did in the Shading window. The light level is the UO global light
//!   level a server sends (packet 0x4F), 0 full day to `MAX_CLIENT_LIGHT_LEVEL`, and drives the same night lighting
//!   as before (`render::lighting::client_night`): Classic multiplies the frame by (32 - L) / 32 before its light.mul
//!   lights take the darkness back, the other styles composite the frame with the night map and the light sprites at
//!   the clients' level 1 - L / 31. It stays a value of the active preset (`client_lighting.light_level`), so each
//!   style and time of day keeps its own, and closing this window saves the presets as closing Shading does.
//! - The player's look: hidden, the marker cube, a human or a human on a horse (`core.world`, saved with the core
//!   settings). The rider plays the mounted actions of `render::mobiles`.
//! - The player's z: set live, it moves the player up or down on its cell, so the z-view cut ("Show Only the Player's
//!   Floor", `world::z_view`) and the player's cave (`world::caves`) follow it. A drawn body stands on the floor of its
//!   cell nearest the z (`walk_z::nearest_floor_z`, as a step it cannot take puts it): set between two storeys, it
//!   stood inside the upper one's floor, which the cut keeps up to `PLAYER_CEILING_MIN_RISE` over the player, and was
//!   covered by it. The marker goes to the z itself, as the altitude keys move it. The next step of a drawn body takes
//!   its z from the ground again. The position, z included, is saved with the session.
//! - The scene folder (`world::scene_folder`, docs/scene_files.md): a folder of map files whose items, multis,
//!   mobiles, lights and effects are placed on the maps, loaded, read again or unloaded here; each map file's objects
//!   and base, or its error. The folder loaded is watched for saves, and loaded again at the next start.

use crate::input::input_actions::{ActionCloseActiveDialog, ActionToggleWorldScene};
use crate::render::lighting::client_night::{
    classic_light_level_multiplier, client_light_level_weight, CLIENT_DAY_LIGHT_LEVEL, MAX_CLIENT_LIGHT_LEVEL,
};
use crate::render::terrain::mesh_material::LandShaderModePresets;
use crate::render::uniform_state::UniformState;
use crate::render::view::camera::UiCameraResource;
use crate::settings::shader_presets::{save_live_presets, SavedShaderPresets};
use crate::ui::dialogs;
use crate::ui::dialogs::shading::{
    active_render_style, store_active_and_apply_render_preset, ShaderPresetPeriod, PRESET_PERIOD_BUTTONS,
};
use crate::world::player::Player;
use crate::world::player_movement::{drawn_body, GroundData};
use crate::world::scene_folder::{map_file_name, SceneFolderRes, SceneMapState, SceneRequest};
use crate::prelude::*;
use bevy::prelude::*;
use bevy_egui::{egui, EguiContexts, EguiPrimaryContextPass};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use udd_assets::map_metadata::MapZBounds;
use uocf::world_z::clamp_world_z;

/// The human body a server sends for a male character.
pub const HUMAN_MALE_BODY: u16 = 400;
/// The human body a server sends for a female character.
pub const HUMAN_FEMALE_BODY: u16 = 401;
/// The brown horse, the standard mount (body 0xC8).
pub const HORSE_BODY: u16 = 200;

/// The light level ServUO and RunUO send at night (the user's choice over 10, 2026-11-18).
pub const SERVER_NIGHT_LIGHT_LEVEL: u32 = 12;
/// The light level ServUO sends in dungeons.
pub const SERVER_DUNGEON_LIGHT_LEVEL: u32 = 26;
/// The light level quick buttons: `(label, level)`.
const LIGHT_LEVEL_BUTTONS: [(&str, u32); 3] = [
    ("Day", CLIENT_DAY_LIGHT_LEVEL),
    ("Night", SERVER_NIGHT_LIGHT_LEVEL),
    ("Dungeon", SERVER_DUNGEON_LIGHT_LEVEL),
];


const WINDOW_DEFAULT_POS: [f32; 2] = [400.0, 120.0];
const WINDOW_DEFAULT_WIDTH: f32 = 440.0;
const SECTION_SPACING: f32 = 8.0;

const TIME_OF_DAY_TIP: &str =
    "Loads the render style's preset for the time of day, with its light level. Your edits to the current preset are kept until you save or undo in Shading Controls.";
const LIGHT_LEVEL_TIP: &str =
    "The server's global light level: 0 is full day (no change), 12 a night (ServUO's), 26 a dungeon; the client applies up to 30. Every style dims by it as its client does: Classic multiplies the frame by (32 - level) / 32, with the light.mul lights taking that darkness back; the others composite the frame with the KR and Enhanced clients' night map at 1 - level / 31, with their light sprites. Kept per style and time of day.";
const SCENE_LIGHT_TIP: &str =
    "The share of the day's light the level leaves where no light source shines: (32 - level) / 32 in Classic, 1 - level / 31 in the other styles, before their night map tint.";
const PLAYER_Z_TIP: &str =
    "The player's z, from -128 to 127. A body stands on the floor of its cell nearest it, the land or a floor; the marker goes to the z itself. With Show Only the Player's Floor, what is above it is hidden, and under the land it shows the cave the player stands in. Walking takes the z from the ground again.";
const SCENE_FOLDER_TIP: &str =
    "A folder of map files, map0.kdl to map5.kdl, whose items, multis, mobiles, lights and effects are placed on the maps (docs/scene_files.md). The folder loaded is watched: a saved file is read again at once, and it is loaded again at the next start.";
const SCENE_LOAD_TIP: &str = "Loads the folder in place of the one loaded.";
const SCENE_RELOAD_TIP: &str = "Reads every map file of the folder again, saved or not.";
const SCENE_UNLOAD_TIP: &str = "Removes the scene's objects and shows every map's statics again.";
const SCENE_PATH_HINT: &str = "The scene folder's path";
const SHOW_ONLY_PLAYER_FLOOR_TIP: &str =
    "Hides the roofs and upper floors over the player, and the land over a cave the player is in, as the clients do. The same setting as in Options.";

/// Whether the World Scene window is shown, whether it changed the shader presets since it opened, and the scene
/// folder's path being written.
#[derive(Resource, Default)]
pub struct WorldSceneUiState {
    pub open: bool,
    pub presets_edited: bool,
    /// Filled in, when the window first shows, from the folder loaded or the session's (`scene_path_field`), and again
    /// when another folder is loaded (`WorldSceneUiState::scene_path`).
    pub scene_path: Option<String>,
    /// The folder loaded when the path was last filled in.
    scene_path_folder: Option<PathBuf>,
}

impl WorldSceneUiState {
    /// The scene folder's path being written: filled in when the window first shows, from the folder `loaded`, else the
    /// session's `remembered`, and again whenever another folder is loaded, by the window or not. An unload keeps it.
    fn scene_path(&mut self, loaded: Option<&Path>, remembered: Option<&Path>) -> &mut String {
        if self.scene_path_folder.as_deref() != loaded {
            self.scene_path_folder = loaded.map(Path::to_path_buf);
            if loaded.is_some() {
                self.scene_path = None;
            }
        }
        self.scene_path.get_or_insert_with(|| scene_path_field(loaded, remembered))
    }
}

/// The scene folder's path the window shows first: the folder `loaded`, else the session's `remembered`.
fn scene_path_field(loaded: Option<&Path>, remembered: Option<&Path>) -> String {
    loaded.or(remembered).map(|folder| folder.display().to_string()).unwrap_or_default()
}

/// A map file's line: "map0.kdl: 42 objects, base world".
fn scene_map_line(map: usize, state: &SceneMapState) -> String {
    format!("{}: {} objects, base {}", map_file_name(map), state.objects(), state.base().name())
}

pub struct WorldScenePlugin {
    pub registered_by: &'static str,
}
impl_tracked_plugin!(WorldScenePlugin);

impl Plugin for WorldScenePlugin {
    fn build(&self, app: &mut App) {
        log_plugin_build(self);
        app.init_resource::<WorldSceneUiState>()
            .add_observer(sys_world_scene_toggle)
            .add_observer(sys_world_scene_close)
            .add_systems(EguiPrimaryContextPass, sys_render_world_scene.run_if(in_state(AppState::InGame)));
    }
}

fn sys_world_scene_toggle(_trigger: On<ActionToggleWorldScene>, mut state: ResMut<WorldSceneUiState>) {
    log_system_add_one_shot::<WorldScenePlugin>("Observer", "ActionToggleWorldScene", fname!());
    state.open = !state.open;
}

fn sys_world_scene_close(_trigger: On<ActionCloseActiveDialog>, mut state: ResMut<WorldSceneUiState>) {
    log_system_add_one_shot::<WorldScenePlugin>("Observer", "ActionCloseActiveDialog", fname!());
    state.open = false;
}

/// The player's looks the window offers, each a set of `core.world` values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PlayerLook {
    Hidden,
    Marker,
    Human,
    HumanFemale,
    HumanOnHorse,
}

/// The look buttons: `(label, look, tooltip)`.
const PLAYER_LOOKS: [(&str, PlayerLook, &str); 5] = [
    ("Hidden", PlayerLook::Hidden, "No player is drawn."),
    ("Marker", PlayerLook::Marker, "The marker cube."),
    ("Human", PlayerLook::Human, "A man (body 400) on foot."),
    ("Human (female)", PlayerLook::HumanFemale, "A woman (body 401) on foot."),
    ("Human on Horse", PlayerLook::HumanOnHorse, "A man (body 400) riding a horse (body 200), with the mounted actions."),
];

impl PlayerLook {
    /// The look the settings hold, or `None` for another body or mount (set through the control channel).
    fn of(world: &SectWorld) -> Option<Self> {
        if world.hide_player {
            return Some(Self::Hidden);
        }
        match (world.player_body, world.player_mount_body) {
            (0, _) => Some(Self::Marker),
            (HUMAN_MALE_BODY, 0) => Some(Self::Human),
            (HUMAN_FEMALE_BODY, 0) => Some(Self::HumanFemale),
            (HUMAN_MALE_BODY, HORSE_BODY) => Some(Self::HumanOnHorse),
            _ => None,
        }
    }

    /// Sets the settings to this look. Hiding the player keeps the body it had.
    fn apply(self, world: &mut SectWorld) {
        let (body, mount) = match self {
            Self::Hidden => {
                world.hide_player = true;
                return;
            }
            Self::Marker => (0, 0),
            Self::Human => (HUMAN_MALE_BODY, 0),
            Self::HumanFemale => (HUMAN_FEMALE_BODY, 0),
            Self::HumanOnHorse => (HUMAN_MALE_BODY, HORSE_BODY),
        };
        world.hide_player = false;
        world.player_body = body;
        world.player_mount_body = mount;
    }
}

/// A light level from the slider, within what the client applies.
fn clamp_light_level(level: u32) -> u32 {
    level.min(MAX_CLIENT_LIGHT_LEVEL)
}

/// The share of the day's light a light level leaves without light sources: the Classic client's frame multiplier,
/// or the KR and Enhanced clients' composite level (`render::lighting::client_night`).
fn scene_light_factor(level: u32, classic_rule: bool) -> f32 {
    if classic_rule {
        classic_light_level_multiplier(level)
    } else {
        client_light_level_weight(level)
    }
}

/// The slider's z range on a map of the z band `band` (`MapPlane::z_band`).
fn player_z_range(band: MapZBounds) -> RangeInclusive<i32> {
    i32::from(band.min)..=i32::from(band.max)
}

/// A z from the slider, within its range `range` (`player_z_range`).
fn clamp_player_z(z: i32, range: &RangeInclusive<i32>) -> i16 {
    clamp_world_z(z.clamp(*range.start(), *range.end()))
}

/// The z the slider's `z` puts the player at: a drawn body (`drawn_body`) on the floor nearest it, `nearest_floor`,
/// or at it where the cell has none; the marker at it.
fn standing_z(z: i16, drawn_body: bool, nearest_floor: impl FnOnce(i16) -> Option<i16>) -> i16 {
    if drawn_body { nearest_floor(z).unwrap_or(z) } else { z }
}

/// Moves the player to `z` on its cell, as the altitude keys do: the position, and the transform's height at once.
fn set_player_z(player: &mut Player, transform: &mut Transform, z: i16) {
    let Some(pos) = player.current_pos.as_mut() else {
        return;
    };
    pos.z = z;
    transform.translation.y = scale_uo_z_to_bevy_units(f32::from(z));
}

#[allow(clippy::too_many_arguments)]
fn sys_render_world_scene(
    mut egui_contexts: EguiContexts,
    egui_ui_camera: Res<UiCameraResource>,
    mut state: ResMut<WorldSceneUiState>,
    mut u: ResMut<UniformState>,
    mut shader_presets: ResMut<LandShaderModePresets>,
    mut saved_shader_presets: ResMut<SavedShaderPresets>,
    mut settings: ResMut<Settings>,
    mut player_q: Query<(&mut Player, &mut Transform)>,
    ground: GroundData,
    mut scene: ResMut<SceneFolderRes>,
    mut was_open: Local<bool>,
) {
    // One more pass after closing, to save the presets.
    if !state.open && !*was_open {
        return;
    }
    let Some(ctx) = dialogs::get_egui_context_ready_mut(&mut egui_contexts, &egui_ui_camera) else {
        return;
    };

    let mut window_open = state.open;
    let mut presets_edited = false;
    let mut look_choice = None;
    let mut z_choice = None;
    let mut scene_choice = None;
    let mut show_only_player_floor = settings.world_rendering.show_only_player_floor;
    let player_pos = player_q.single().ok().and_then(|(player, _)| player.current_pos);

    egui::Window::new(format!("World Scene [{:?}]", settings.keybindings.world_scene))
        .default_pos(WINDOW_DEFAULT_POS)
        .default_width(WINDOW_DEFAULT_WIDTH)
        .open(&mut window_open)
        .resizable(true)
        .show(ctx, |ui| {
            ui.strong("Time and light");
            ui.horizontal_wrapped(|ui| {
                ui.label("Time of Day:");
                let style = active_render_style(&u);
                let cur_period = ShaderPresetPeriod::from_active_key(&u.active_preset);
                for (label, period) in PRESET_PERIOD_BUTTONS {
                    if ui.selectable_label(cur_period == period, label).on_hover_text(TIME_OF_DAY_TIP).clicked() {
                        store_active_and_apply_render_preset(&mut u, &mut shader_presets, style, period);
                        presets_edited = true;
                    }
                }
            });
            let classic_rule = u.dims_by_classic_rule();
            match u.client_lighting.map(|lighting| lighting.light_level) {
                Some(current) => {
                    let mut level = current;
                    ui.horizontal_wrapped(|ui| {
                        ui.add(egui::Slider::new(&mut level, 0..=MAX_CLIENT_LIGHT_LEVEL).text("Light Level"))
                            .on_hover_text(LIGHT_LEVEL_TIP);
                        for (label, preset_level) in LIGHT_LEVEL_BUTTONS {
                            if ui.selectable_label(level == preset_level, format!("{label} {preset_level}"))
                                .on_hover_text(LIGHT_LEVEL_TIP).clicked()
                            {
                                level = preset_level;
                            }
                        }
                    });
                    ui.label(format!("Scene light: {:.0} % of the day's", scene_light_factor(level, classic_rule) * 100.0))
                        .on_hover_text(SCENE_LIGHT_TIP);
                    let level = clamp_light_level(level);
                    if level != current {
                        if let Some(lighting) = u.client_lighting.as_mut() {
                            lighting.light_level = level;
                        }
                        u.dirty = true;
                        presets_edited = true;
                    }
                }
                None => {
                    ui.weak("This preset has no light level.");
                }
            }
            ui.small(format!("Kept in the preset {}: each style and time of day has its own.", u.active_preset));

            ui.add_space(SECTION_SPACING);
            ui.separator();
            ui.strong("Player");
            let current_look = PlayerLook::of(&settings.core.world);
            ui.horizontal_wrapped(|ui| {
                for (label, look, tip) in PLAYER_LOOKS {
                    if ui.selectable_label(current_look == Some(look), label).on_hover_text(tip).clicked()
                        && current_look != Some(look)
                    {
                        look_choice = Some(look);
                    }
                }
            });
            if current_look.is_none() {
                let world = &settings.core.world;
                ui.weak(match world.player_mount_body {
                    0 => format!("Now body {}.", world.player_body),
                    mount => format!("Now body {} on body {mount}.", world.player_body),
                });
            }

            ui.add_space(SECTION_SPACING);
            ui.separator();
            ui.strong("Height");
            match player_pos {
                Some(pos) => {
                    let current = pos.z;
                    let range = player_z_range(ground.z_band(pos.m));
                    let mut z = i32::from(current);
                    ui.add(egui::Slider::new(&mut z, range.clone()).text("Player Z")).on_hover_text(PLAYER_Z_TIP);
                    let z = clamp_player_z(z, &range);
                    if z != current {
                        z_choice = Some(z);
                    }
                }
                None => {
                    ui.weak("No player position yet.");
                }
            }
            ui.checkbox(&mut show_only_player_floor, "Show Only the Player's Floor")
                .on_hover_text(SHOW_ONLY_PLAYER_FLOOR_TIP);

            ui.add_space(SECTION_SPACING);
            ui.separator();
            ui.strong("Scene folder");
            let path = state.scene_path(scene.folder(), settings.session_state.scene_folder.as_deref());
            ui.add(egui::TextEdit::singleline(path).hint_text(SCENE_PATH_HINT).desired_width(f32::INFINITY))
                .on_hover_text(SCENE_FOLDER_TIP);
            let loaded = scene.folder().is_some();
            ui.horizontal_wrapped(|ui| {
                let folder = path.trim();
                let load = ui.add_enabled(!folder.is_empty(), egui::Button::new("Load")).on_hover_text(SCENE_LOAD_TIP);
                if load.clicked() {
                    scene_choice = Some(SceneRequest::Load(PathBuf::from(folder)));
                }
                if ui.add_enabled(loaded, egui::Button::new("Reload")).on_hover_text(SCENE_RELOAD_TIP).clicked() {
                    scene_choice = Some(SceneRequest::Reload);
                }
                if ui.add_enabled(loaded, egui::Button::new("Unload")).on_hover_text(SCENE_UNLOAD_TIP).clicked() {
                    scene_choice = Some(SceneRequest::Unload);
                }
            });
            match scene.folder() {
                Some(folder) => ui.small(format!("Watching {}", folder.display())),
                None => ui.weak("No scene folder is loaded."),
            };
            for (map, map_state) in scene.maps().iter().enumerate().filter(|(_, map_state)| map_state.present()) {
                match map_state.error() {
                    Some(error) => ui.colored_label(ui.visuals().warn_fg_color, error),
                    None => ui.label(scene_map_line(map, map_state)),
                };
            }
        });

    if let Some(request) = scene_choice {
        scene.request(request);
    }

    if let Some(look) = look_choice {
        look.apply(&mut settings.core.world);
    }
    if show_only_player_floor != settings.world_rendering.show_only_player_floor {
        settings.world_rendering.show_only_player_floor = show_only_player_floor;
    }
    if let (Some(z), Ok((mut player, mut transform))) = (z_choice, player_q.single_mut()) {
        let z = match player.current_pos {
            Some(pos) => standing_z(z, drawn_body(&settings).is_some(), |z| ground.nearest_floor(UOVec4 { z, ..pos })),
            None => z,
        };
        set_player_z(&mut player, &mut transform, z);
    }
    state.presets_edited |= presets_edited;
    if state.open != window_open {
        state.open = window_open;
    }

    // Closing the window saves the presets it changed, as closing Shading Controls does.
    if *was_open && !state.open && state.presets_edited {
        save_live_presets(&u, &shader_presets, &mut saved_shader_presets);
        state.presets_edited = false;
    }
    *was_open = state.open;
}

#[cfg(test)]
mod tests {
    use super::*;
    use uocf::world_z::WORLD_Z_MAX;

    fn world(hide_player: bool, player_body: u16, player_mount_body: u16) -> SectWorld {
        SectWorld { start_p: UOVec4::new(0, 0, 0, 0), hide_player, player_body, player_mount_body }
    }

    #[test]
    fn the_scene_section_shows_the_folder_loaded_or_the_sessions() {
        let (loaded, remembered) = (Path::new("/scenes/bank"), Path::new("/scenes/old"));
        assert_eq!(scene_path_field(Some(loaded), Some(remembered)), "/scenes/bank");
        assert_eq!(scene_path_field(None, Some(remembered)), "/scenes/old");
        assert_eq!(scene_path_field(None, None), "");
        assert_eq!(scene_map_line(3, &SceneMapState::default()), "map3.kdl: 0 objects, base world");
    }

    /// The path follows each folder loaded, by the window or not; what is written stays until then, and an unload
    /// keeps the path.
    #[test]
    fn the_scene_path_follows_the_folder_loaded() {
        let (bank, old, other) = (Path::new("/scenes/bank"), Path::new("/scenes/old"), Path::new("/scenes/other"));
        let mut state = WorldSceneUiState::default();
        assert_eq!(state.scene_path(None, Some(old)), "/scenes/old");
        *state.scene_path(None, Some(old)) = "/scenes/typed".to_string();
        assert_eq!(state.scene_path(None, Some(old)), "/scenes/typed");
        assert_eq!(state.scene_path(Some(bank), Some(old)), "/scenes/bank");
        *state.scene_path(Some(bank), Some(old)) = "/scenes/typed".to_string();
        assert_eq!(state.scene_path(Some(bank), Some(bank)), "/scenes/typed");
        assert_eq!(state.scene_path(Some(other), Some(bank)), "/scenes/other");
        assert_eq!(state.scene_path(None, Some(other)), "/scenes/other");
    }

    /// Every look sets the settings that read back as that look, through a save and a load of the core settings.
    #[test]
    fn every_player_look_reads_back_from_the_saved_settings() {
        for (_, look, _) in PLAYER_LOOKS {
            let mut settings = world(false, HUMAN_MALE_BODY, 0);
            look.apply(&mut settings);
            let saved = toml::to_string(&settings).unwrap();
            let loaded: SectWorld = toml::from_str(&saved).unwrap();
            assert_eq!(PlayerLook::of(&loaded), Some(look), "{look:?}");
        }
    }

    #[test]
    fn hiding_keeps_the_body_and_showing_again_sets_it() {
        let mut settings = world(false, HUMAN_MALE_BODY, HORSE_BODY);
        PlayerLook::Hidden.apply(&mut settings);
        assert!(settings.hide_player);
        assert_eq!((settings.player_body, settings.player_mount_body), (HUMAN_MALE_BODY, HORSE_BODY));
        PlayerLook::HumanFemale.apply(&mut settings);
        assert!(!settings.hide_player);
        assert_eq!((settings.player_body, settings.player_mount_body), (HUMAN_FEMALE_BODY, 0));
        assert_eq!(PlayerLook::of(&world(false, 9, 0)), None);
        assert_eq!(PlayerLook::of(&world(false, HUMAN_FEMALE_BODY, HORSE_BODY)), None);
        assert_eq!(PlayerLook::of(&world(false, 0, HORSE_BODY)), Some(PlayerLook::Marker));
    }

    /// The slider's levels are the server's, dimming as the clients do: none by day, darker every level, the
    /// Classic client by steps of 1/32 and the others by 1/31, and nothing past the darkest level the client applies.
    #[test]
    fn light_levels_map_onto_the_clients_dimming() {
        for classic_rule in [true, false] {
            assert_eq!(scene_light_factor(CLIENT_DAY_LIGHT_LEVEL, classic_rule), 1.0);
            for level in 1..=MAX_CLIENT_LIGHT_LEVEL {
                let factor = scene_light_factor(level, classic_rule);
                assert!(factor > 0.0 && factor < scene_light_factor(level - 1, classic_rule), "{level}");
            }
        }
        assert_eq!(scene_light_factor(SERVER_NIGHT_LIGHT_LEVEL, true), 20.0 / 32.0);
        assert_eq!(scene_light_factor(SERVER_NIGHT_LIGHT_LEVEL, false), 1.0 - 12.0 / 31.0);
        assert_eq!(clamp_light_level(MAX_CLIENT_LIGHT_LEVEL + 1), MAX_CLIENT_LIGHT_LEVEL);
        assert_eq!(clamp_light_level(SERVER_DUNGEON_LIGHT_LEVEL), SERVER_DUNGEON_LIGHT_LEVEL);
    }

    #[test]
    fn player_z_stays_in_a_uo_position_and_moves_the_transform() {
        let range = player_z_range(MapZBounds::CLIENT_FILES);
        assert_eq!(range, i32::from(i8::MIN)..=i32::from(i8::MAX), "a map within the client files' z");
        assert_eq!(clamp_player_z(-200, &range), i16::from(i8::MIN));
        assert_eq!(clamp_player_z(300, &range), i16::from(i8::MAX));
        assert_eq!(clamp_player_z(-20, &range), -20);
        let wide = player_z_range(MapZBounds { min: -400, max: WORLD_Z_MAX });
        assert_eq!((clamp_player_z(-450, &wide), clamp_player_z(300, &wide)), (-400, 300));

        const Z: i16 = 40;
        let start = UOVec4::new(2700, 2100, 0, 0);
        let mut player = Player { current_pos: Some(start), prev_rendered_pos: Some(start) };
        let mut transform = Transform::from_translation(start.to_bevy_vec3_ignore_map());
        set_player_z(&mut player, &mut transform, Z);
        assert!(player.current_pos == Some(UOVec4 { z: Z, ..start }));
        assert_eq!(transform.translation, UOVec4 { z: Z, ..start }.to_bevy_vec3_ignore_map());
    }

    /// Set between two storeys, a body stands on the nearer floor, not inside the upper one, whose floor the z-view
    /// cut keeps over it; the marker stays at the z, and a body over a cell without floors too.
    #[test]
    fn a_body_stands_on_the_floor_nearest_the_slider() {
        // A house's storeys at 30 and 50 over land at 7 (Britain, map 1, 1409,1596).
        const FLOORS: [i16; 3] = [7, 30, 50];
        let nearest = |z: i16| FLOORS.into_iter().min_by_key(|floor| (i32::from(z) - i32::from(*floor)).abs());
        assert_eq!(standing_z(44, true, nearest), 50);
        assert_eq!(standing_z(36, true, nearest), 30);
        assert_eq!(standing_z(20, true, nearest), 30);
        assert_eq!(standing_z(127, true, nearest), 50);
        assert_eq!(standing_z(44, false, nearest), 44);
        assert_eq!(standing_z(44, true, |_| None), 44);
    }
}
