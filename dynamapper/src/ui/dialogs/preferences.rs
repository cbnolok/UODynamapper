use crate::ui::dialogs;
use crate::input::input_actions::{ActionCloseActiveDialog, ActionTogglePreferences};
use crate::{
    settings::{AntiAliasingMode, ClientTextureSource, GumpClient, LandTextureSource},
    diagnostics::frame_limiter::{frame_limiter_for_options, FrameLimiterSettings},
    app::present_mode_for_vsync,
    render::{mobiles::{bc7_encoding::MobileBc7Quality, in_between::MobileInBetweenFrames,
        sharpening::MobileOutlineWidth, upscales::MobileUpscale}, view::camera::UiCameraResource,
        terrain::coverage::{DEFAULT_STACK_CACHE_MIB, STACK_CACHE_LAYER_MIB}},
    world::mobile_motion::MobileStop,
    world::player_movement::MOVEMENT_SPEED_MULTIPLIER_RANGE,
    render::mobiles::pace::MobileWalkPace,
    prelude::*,
    world::caves::{CaveSurroundings, CaveView},
};
use bevy::{pbr::wireframe::WireframeConfig, prelude::*};
use bevy_egui::{egui, EguiContexts, EguiPrimaryContextPass};

const FPS_PRESETS: &[u32] = &[15, 30, 60, 75, 120, 144, 165, 240];

/// The Target FPS choices: the presets, with `current` in its place among them when the settings file holds another
/// rate, so that it shows and stays until another is chosen.
fn fps_choices(current: u32) -> Vec<u32> {
    let mut choices = FPS_PRESETS.to_vec();
    if !choices.contains(&current) {
        choices.push(current);
        choices.sort_unstable();
    }
    choices
}
const DEFAULT_FPS_LIMIT: u32 = 60;
/// Where the dialog opens, and the width of each of its columns.
const PREFERENCES_POS: [f32; 2] = [200.0, 80.0];
const PREFERENCES_COLUMN_WIDTH: f32 = 320.0;
const PREFERENCES_COLUMN_GAP: f32 = 16.0;
/// The dialog's tabs (`PreferencesState::selected_tab`).
const GRAPHICS_TAB: usize = 0;
const UI_TAB: usize = 1;
/// The title bar, the tab bar and the window's margins, above and below the scrolled contents.
const PREFERENCES_CHROME_HEIGHT: f32 = 90.0;
/// The scrolled contents keep this height however small the screen.
const PREFERENCES_MIN_SCROLL_HEIGHT: f32 = 160.0;
/// Hover text of the "Season / profile" choice.
const ROUTE_PROFILE_HOVER: &str = "The profile of the land and item routes (LandRoutes.kdl) in force, on top of its \
    routes block: the Classic client's seasons, or your copy's profiles. A profile's `apply-in` and `skip-in` areas \
    limit it to the land and statics inside them: desolation applies west of x 0x1800, where the Classic client \
    applies it while the player stands there.";
/// Hover text of the route file's "Reload" button.
const ROUTE_FILE_RELOAD_HOVER: &str = "Read LandRoutes.kdl again. Saving your copy reloads it too.";
/// The Enhanced terrain cache's budget the slider offers, in MiB: from one layer of the cache texture to
/// EC_TERRAIN_CACHE_SLIDER_LAYERS.
const EC_TERRAIN_CACHE_MIB_RANGE: std::ops::RangeInclusive<u32> =
    STACK_CACHE_LAYER_MIB..=STACK_CACHE_LAYER_MIB * EC_TERRAIN_CACHE_SLIDER_LAYERS;
/// The slider's most layers (1024 MiB); a hand-edited graphics.toml may give more, up to the cache's own limit.
const EC_TERRAIN_CACHE_SLIDER_LAYERS: u32 = 64;
/// Hover text of the "Enhanced terrain cache" slider.
const EC_TERRAIN_CACHE_HOVER: &str = "The video memory the Enhanced terrain's blend cache grows to. Each 16 MiB holds \
    up to 256 chunks of 32 x 32 tiles, fewer where many materials meet, the nearest the view's centre first; a far \
    view blends the others per pixel, which costs GPU time. It takes no more than the view needs, and gives it back a \
    few seconds after the view needs less.";
/// Hover text of the "Gumps and paperdoll" choice.
const GUMPS_AND_PAPERDOLL_HOVER: &str = "Which client's gumps and paperdoll the gump windows draw. Like the art and \
    land sources, the shader preset doesn't change it.";
/// Hover text of "Show Hidden Multi Parts" while multis are placed.
const HIDDEN_MULTI_PARTS_HOVER: &str = "Also draw the multi parts the client never draws.";
/// Hover text of "Show Hidden Multi Parts" while no multi is placed (`PlacedMultisRes`): it then changes nothing.
const HIDDEN_MULTI_PARTS_UNAVAILABLE_HOVER: &str = "No multis are placed: the map statics are plain items, never \
    multis. Multis appear only once a server feed or a placement file provides them, and this option then applies.";

#[derive(Resource)]
pub struct PreferencesDialogState {
    pub open: bool,
    /// Currently selected tab (`GRAPHICS_TAB` or `UI_TAB`).
    pub selected_tab: usize,
    pub frame_limit_enabled: bool,
    pub target_fps: u32,
    pub movement_speed_multiplier: f32,
    pub smooth_movement: bool,
    pub hide_player: bool,
    pub show_overlay: bool,
    pub show_perf_stats_overlay: bool,
    pub show_player_position_overlay: bool,
    pub show_cursor_inspect_overlay: bool,
    pub free_camera: bool,
    pub ui_scale: f32,
    pub player_position_scale: f32,
    pub sysmessages_scale: f32,
    pub performance_overlay_scale: f32,
    pub cursor_position_scale: f32,
    /// VSync toggle (synced from SectGraphics).
    pub vsync: bool,
    pub anti_aliasing: AntiAliasingMode,
    pub art_texture_source: ClientTextureSource,
    pub land_texture_source: LandTextureSource,
    /// The route file's profile (`SectGraphics::route_profile`); empty for none.
    pub route_profile: String,
    pub gumps_and_paperdoll: GumpClient,
    pub cc_terrain_transitions: bool,
    pub ec_terrain_transitions: bool,
    pub ec_terrain_cache_mib: u32,
    pub perspective_camera: bool,
    pub enable_statics: bool,
    pub enable_static_lights: bool,
    pub show_hidden_multi_parts: bool,
    pub show_only_player_floor: bool,
    pub player_floor_building_only: bool,
    pub caves: CaveView,
    pub cave_surroundings: CaveSurroundings,
    pub mobile_in_between_frames: MobileInBetweenFrames,
    pub mobile_upscale: MobileUpscale,
    pub mobile_outline_width: MobileOutlineWidth,
    pub mobile_bc7_quality: MobileBc7Quality,
    pub mobile_stop: MobileStop,
    pub mobile_walk_pace: MobileWalkPace,
    /// Timer used to debounce applying settings that cause UI layout shifts (like UI scale).
    pub apply_timer: Timer,
}

impl PreferencesDialogState {
    /// Whether choices made in the dialog still wait for `apply_timer` to reach the settings.
    fn apply_pending(&self) -> bool {
        !self.apply_timer.is_paused() && !self.apply_timer.is_finished()
    }
}

impl Default for PreferencesDialogState {
    fn default() -> Self {
        Self {
            open: false,
            selected_tab: GRAPHICS_TAB,
            frame_limit_enabled: true,
            target_fps: DEFAULT_FPS_LIMIT,
            movement_speed_multiplier: 1.0,
            smooth_movement: false,
            hide_player: false,
            show_overlay: true,
            show_perf_stats_overlay: true,
            show_player_position_overlay: true,
            show_cursor_inspect_overlay: true,
            free_camera: false,
            ui_scale: 1.0,
            player_position_scale: 1.0,
            sysmessages_scale: 1.0,
            performance_overlay_scale: 1.0,
            cursor_position_scale: 1.0,
            vsync: false,
            anti_aliasing: AntiAliasingMode::default(),
            art_texture_source: ClientTextureSource::default(),
            land_texture_source: LandTextureSource::default(),
            route_profile: String::new(),
            gumps_and_paperdoll: GumpClient::default(),
            cc_terrain_transitions: false,
            ec_terrain_transitions: false,
            ec_terrain_cache_mib: DEFAULT_STACK_CACHE_MIB,
            perspective_camera: false,
            enable_statics: true,
            enable_static_lights: false,
            show_hidden_multi_parts: false,
            show_only_player_floor: false,
            player_floor_building_only: false,
            caves: CaveView::HiddenUntilEntered,
            cave_surroundings: CaveSurroundings::Dimmed,
            mobile_in_between_frames: MobileInBetweenFrames::Crossfade,
            mobile_upscale: MobileUpscale::Off,
            mobile_outline_width: MobileOutlineWidth::OneTexel,
            mobile_bc7_quality: MobileBc7Quality::UltraFast,
            mobile_stop: MobileStop::HalfStepLater,
            mobile_walk_pace: MobileWalkPace::MatchTheGround,
            apply_timer: {
                let mut t = Timer::from_seconds(0.3, TimerMode::Once);
                t.pause();
                t
            },
        }
    }
}

pub struct PreferencesDialogPlugin {
    pub registered_by: &'static str,
}
impl_tracked_plugin!(PreferencesDialogPlugin);

impl Plugin for PreferencesDialogPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PreferencesDialogState>()
            .add_observer(sys_preferences_toggle)
            .add_observer(sys_preferences_close)
            .add_systems(
                Update,
                (
                    sys_sync_settings_to_state.run_if(in_state(AppState::InGame)),
                    crate::diagnostics::frame_limiter::sys_apply_performance_settings.run_if(in_state(AppState::InGame)),
                ),
            )
            .add_systems(EguiPrimaryContextPass, sys_render_preferences_dialog);
    }
}

fn sys_sync_settings_to_state(
    settings: Res<Settings>,
    mut state: ResMut<PreferencesDialogState>,
    mut initialized: Local<bool>,
    mut wireframe_config: ResMut<WireframeConfig>,
) {
    // Choices still waiting to be applied are kept: the settings change on every step of the player (its position
    // is saved), and the dialog closed before they apply would show and apply the old values again.
    let should_sync = !*initialized || (!state.open && !state.apply_pending() && settings.is_changed());

    if should_sync {
        state.movement_speed_multiplier = settings.app.input.movement_speed_multiplier;
        state.smooth_movement = settings.app.input.smooth_movement;
        state.hide_player = settings.core.world.hide_player;
        state.show_overlay = settings.app.performance.show_overlay;
        state.show_perf_stats_overlay = settings.app.performance.show_perf_stats_overlay;
        state.show_player_position_overlay =
            settings.app.performance.show_player_position_overlay;
        state.show_cursor_inspect_overlay =
            settings.app.performance.show_cursor_inspect_overlay;
        state.frame_limit_enabled = settings.app.performance.frame_limit_enabled;
        state.target_fps = settings.app.performance.target_fps;
        state.free_camera = settings.app.window.free_camera;
        state.ui_scale = settings.app.window.ui_scale;
        state.player_position_scale = settings.app.window.player_position_scale;
        state.sysmessages_scale = settings.app.window.sysmessages_scale;
        state.performance_overlay_scale = settings.app.window.performance_overlay_scale;
        state.cursor_position_scale = settings.app.window.cursor_position_scale;
        state.vsync = settings.graphics.vsync;
        state.anti_aliasing = settings.graphics.anti_aliasing;
        state.art_texture_source = settings.graphics.art_texture_source;
        state.land_texture_source = settings.graphics.land_texture_source;
        state.route_profile.clone_from(&settings.graphics.route_profile);
        state.gumps_and_paperdoll = settings.graphics.gumps_and_paperdoll;
        state.cc_terrain_transitions = settings.graphics.cc_terrain_transitions;
        state.ec_terrain_transitions = settings.graphics.ec_terrain_transitions;
        state.ec_terrain_cache_mib = settings.graphics.ec_terrain_cache_mib;
        state.perspective_camera = settings.app.window.perspective_camera;
        state.enable_statics = settings.world_rendering.enable_statics;
        state.enable_static_lights = settings.world_rendering.enable_static_lights;
        state.show_hidden_multi_parts = settings.world_rendering.show_hidden_multi_parts;
        state.show_only_player_floor = settings.world_rendering.show_only_player_floor;
        state.player_floor_building_only = settings.world_rendering.player_floor_building_only;
        state.caves = settings.world_rendering.caves;
        state.cave_surroundings = settings.world_rendering.cave_surroundings;
        state.mobile_in_between_frames = settings.world_rendering.mobile_in_between_frames;
        state.mobile_upscale = settings.world_rendering.mobile_upscale;
        state.mobile_outline_width = settings.world_rendering.mobile_outline_width;
        state.mobile_bc7_quality = settings.world_rendering.mobile_bc7_quality;
        state.mobile_stop = settings.world_rendering.mobile_stop;
        state.mobile_walk_pace = settings.world_rendering.mobile_walk_pace;

        if wireframe_config.global != settings.app.debug.map_render_wireframe {
            wireframe_config.global = settings.app.debug.map_render_wireframe;
        }

        *initialized = true;
    }
}

fn sys_preferences_toggle(
    _trigger: On<ActionTogglePreferences>,
    mut state: ResMut<PreferencesDialogState>,
) {
    log_system_add_one_shot::<PreferencesDialogPlugin>(
        "Observer",
        "ActionTogglePreferences",
        fname!(),
    );
    state.open = !state.open;
}

fn sys_preferences_close(
    _trigger: On<ActionCloseActiveDialog>,
    mut state: ResMut<PreferencesDialogState>,
) {
    log_system_add_one_shot::<PreferencesDialogPlugin>(
        "Observer",
        "ActionCloseActiveDialog",
        fname!(),
    );
    state.open = false;
}

/// Renders the preferences dialog window with two tabs: Graphics and UI.
pub fn sys_render_preferences_dialog(
    mut egui_contexts: EguiContexts,
    egui_ui_camera: Res<UiCameraResource>,
    mut state: ResMut<PreferencesDialogState>,
    mut frame_limiter: ResMut<FrameLimiterSettings>,
    mut settings: ResMut<Settings>,
    mut windows_q: Query<&mut Window>,
    time: Res<Time>,
    land_textures: Option<Res<crate::render::assets::land::cache::LandTextureCache>>,
    mut route_file: Option<ResMut<crate::render::assets::land::route_file::RouteFileRes>>,
    placed_multis: Option<Res<crate::world::multis::PlacedMultisRes>>,
) {
    state.apply_timer.tick(time.delta());

    if state.apply_timer.just_finished() {
        // ---- Sync UI state to Settings resource ----
        // This is debounced via state.apply_timer to avoid "scattering" during slider manipulation.

        if (settings.as_ref().app.input.movement_speed_multiplier - state.movement_speed_multiplier)
            .abs()
            > 0.001
        {
            settings.app.input.movement_speed_multiplier = state.movement_speed_multiplier;
        }
        if settings.as_ref().app.input.smooth_movement != state.smooth_movement {
            settings.app.input.smooth_movement = state.smooth_movement;
        }
        if settings.as_ref().core.world.hide_player != state.hide_player {
            settings.core.world.hide_player = state.hide_player;
        }
        if settings.as_ref().app.performance.show_overlay != state.show_overlay {
            settings.app.performance.show_overlay = state.show_overlay;
        }
        if settings.as_ref().app.performance.show_perf_stats_overlay
            != state.show_perf_stats_overlay
        {
            settings.app.performance.show_perf_stats_overlay = state.show_perf_stats_overlay;
        }
        if settings.as_ref().app.performance.show_player_position_overlay
            != state.show_player_position_overlay
        {
            settings.app.performance.show_player_position_overlay =
                state.show_player_position_overlay;
        }
        if settings.as_ref().app.performance.show_cursor_inspect_overlay
            != state.show_cursor_inspect_overlay
        {
            settings.app.performance.show_cursor_inspect_overlay =
                state.show_cursor_inspect_overlay;
        }
        if settings.as_ref().app.performance.frame_limit_enabled != state.frame_limit_enabled {
            settings.app.performance.frame_limit_enabled = state.frame_limit_enabled;
        }
        if settings.as_ref().app.performance.target_fps != state.target_fps {
            settings.app.performance.target_fps = state.target_fps;
        }
        if settings.as_ref().app.window.free_camera != state.free_camera {
            settings.app.window.free_camera = state.free_camera;
        }
        if settings.as_ref().app.window.perspective_camera != state.perspective_camera {
            settings.app.window.perspective_camera = state.perspective_camera;
        }
        if settings.as_ref().world_rendering.enable_statics != state.enable_statics {
            settings.world_rendering.enable_statics = state.enable_statics;
        }
        if settings.as_ref().world_rendering.enable_static_lights != state.enable_static_lights {
            settings.world_rendering.enable_static_lights = state.enable_static_lights;
        }
        if settings.as_ref().world_rendering.show_hidden_multi_parts
            != state.show_hidden_multi_parts
        {
            settings.world_rendering.show_hidden_multi_parts = state.show_hidden_multi_parts;
        }
        if settings.as_ref().world_rendering.show_only_player_floor != state.show_only_player_floor {
            settings.world_rendering.show_only_player_floor = state.show_only_player_floor;
        }
        if settings.as_ref().world_rendering.player_floor_building_only != state.player_floor_building_only {
            settings.world_rendering.player_floor_building_only = state.player_floor_building_only;
        }
        if settings.as_ref().world_rendering.caves != state.caves {
            settings.world_rendering.caves = state.caves;
        }
        if settings.as_ref().world_rendering.cave_surroundings != state.cave_surroundings {
            settings.world_rendering.cave_surroundings = state.cave_surroundings;
        }
        if settings.as_ref().world_rendering.mobile_in_between_frames != state.mobile_in_between_frames {
            settings.world_rendering.mobile_in_between_frames = state.mobile_in_between_frames;
        }
        if settings.as_ref().world_rendering.mobile_upscale != state.mobile_upscale {
            settings.world_rendering.mobile_upscale = state.mobile_upscale;
        }
        if settings.as_ref().world_rendering.mobile_outline_width != state.mobile_outline_width {
            settings.world_rendering.mobile_outline_width = state.mobile_outline_width;
        }
        if settings.as_ref().world_rendering.mobile_bc7_quality != state.mobile_bc7_quality {
            settings.world_rendering.mobile_bc7_quality = state.mobile_bc7_quality;
        }
        if settings.as_ref().world_rendering.mobile_stop != state.mobile_stop {
            settings.world_rendering.mobile_stop = state.mobile_stop;
        }
        if settings.as_ref().world_rendering.mobile_walk_pace != state.mobile_walk_pace {
            settings.world_rendering.mobile_walk_pace = state.mobile_walk_pace;
        }
        if (settings.as_ref().app.window.ui_scale - state.ui_scale).abs() > 0.001 {
            settings.app.window.ui_scale = state.ui_scale;
        }
        if (settings.as_ref().app.window.player_position_scale - state.player_position_scale).abs()
            > 0.001
        {
            settings.app.window.player_position_scale = state.player_position_scale;
        }
        if (settings.as_ref().app.window.performance_overlay_scale
            - state.performance_overlay_scale)
            .abs()
            > 0.001
        {
            settings.app.window.performance_overlay_scale = state.performance_overlay_scale;
        }
        if (settings.as_ref().app.window.cursor_position_scale - state.cursor_position_scale).abs()
            > 0.001
        {
            settings.app.window.cursor_position_scale = state.cursor_position_scale;
        }
        if (settings.as_ref().app.window.sysmessages_scale - state.sysmessages_scale).abs() > 0.001
        {
            settings.app.window.sysmessages_scale = state.sysmessages_scale;
        }
    }

    if !state.open {
        return;
    }

    let Some(ctx) = dialogs::get_egui_context_ready_mut(&mut egui_contexts, &egui_ui_camera) else {
        return;
    };

    let mut window_open = state.open;

    let title = format!(
        "Options [{:?}]",
        settings.as_ref().keybindings.user_settings
    );

    let max_scroll_height = (ctx.content_rect().height() - PREFERENCES_POS[1] - PREFERENCES_CHROME_HEIGHT)
        .max(PREFERENCES_MIN_SCROLL_HEIGHT);
    let max_width = match state.selected_tab {
        GRAPHICS_TAB => 2.0 * PREFERENCES_COLUMN_WIDTH + PREFERENCES_COLUMN_GAP,
        _ => PREFERENCES_COLUMN_WIDTH,
    };

    let _response = egui::Window::new(title)
        .default_pos(PREFERENCES_POS)
        .collapsible(false)
        // Sized by its contents, not egui's default window size: the scrolled contents stop at the screen's bottom.
        .auto_sized()
        // The separators take the width available: no wider than the tab's columns.
        .max_width(max_width)
        .open(&mut window_open)
        .show(ctx, |ui| {
            // ---- Tab bar ----
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(state.selected_tab == GRAPHICS_TAB, "⚙ Graphics")
                    .clicked()
                {
                    state.selected_tab = GRAPHICS_TAB;
                }
                if ui
                    .selectable_label(state.selected_tab == UI_TAB, "🖥 UI")
                    .clicked()
                {
                    state.selected_tab = UI_TAB;
                }
            });
            ui.separator();

            egui::ScrollArea::vertical().max_height(max_scroll_height).show(ui, |ui| {
                match state.selected_tab {
                    // ==================== GRAPHICS TAB ====================
                    GRAPHICS_TAB => {
                        // Two columns: in one, the tab ran past the bottom of an 800-pixel-high window.
                        ui.horizontal_top(|ui| {
                            ui.vertical(|ui| {
                                ui.set_width(PREFERENCES_COLUMN_WIDTH);
                                ui.heading("Performance");
                                ui.separator();

                                ui.add_enabled_ui(!state.vsync, |ui| {
                                    // ---- Frame limiter toggle ----
                                    if ui
                                        .checkbox(&mut state.frame_limit_enabled, "Enable frame limiter")
                                        .changed()
                                    {
                                        state.apply_timer.reset();
                                        state.apply_timer.unpause();
                                    }

                                    // ---- FPS combobox ----
                                    ui.add_enabled_ui(state.frame_limit_enabled, |ui| {
                                        let previous_fps = state.target_fps;
                                        egui::ComboBox::from_label("Target FPS")
                                            .selected_text(format!("{} fps", previous_fps))
                                            .show_ui(ui, |ui| {
                                                for fps in fps_choices(previous_fps) {
                                                    ui.selectable_value(&mut state.target_fps, fps, format!("{} fps", fps));
                                                }
                                            });
                                        // The combo box's own response never reports a selection as changed: compare the value.
                                        if state.target_fps != previous_fps {
                                            state.apply_timer.reset();
                                            state.apply_timer.unpause();
                                        }
                                    });
                                });

                                // Apply frame limiter changes immediately to frame limiter resource
                                let desired_limiter = frame_limiter_for_options(
                                    state.frame_limit_enabled,
                                    state.target_fps,
                                    state.vsync,
                                );
                                if frame_limiter.limiter != desired_limiter {
                                    frame_limiter.limiter = desired_limiter;
                                }

                                ui.label(
                                    egui::RichText::new("Frame limiting is disabled while VSync is enabled.")
                                        .small()
                                        .weak(),
                                );

                                ui.add_space(8.0);

                                // ---- VSync ----
                                if ui.checkbox(&mut state.vsync, "VSync").changed() {
                                    settings.graphics.vsync = state.vsync;
                                    // Apply immediately to the window's present mode
                                    if let Ok(mut window) = windows_q.single_mut() {
                                        window.present_mode = present_mode_for_vsync(state.vsync);
                                    }
                                    let desired_limiter = frame_limiter_for_options(
                                        state.frame_limit_enabled,
                                        state.target_fps,
                                        state.vsync,
                                    );
                                    if frame_limiter.limiter != desired_limiter {
                                        frame_limiter.limiter = desired_limiter;
                                    }
                                }

                                egui::ComboBox::from_label("Anti-Aliasing")
                                    .selected_text(state.anti_aliasing.label())
                                    .show_ui(ui, |ui| {
                                        for mode in AntiAliasingMode::ALL {
                                            ui.selectable_value(&mut state.anti_aliasing, mode, mode.label());
                                        }
                                    });
                                if settings.graphics.anti_aliasing != state.anti_aliasing {
                                    settings.graphics.anti_aliasing = state.anti_aliasing;
                                }

                                egui::ComboBox::from_label("Art Texture Source")
                                    .selected_text(state.art_texture_source.art_label())
                                    .show_ui(ui, |ui| {
                                        for source in ClientTextureSource::ALL {
                                            ui.selectable_value(
                                                &mut state.art_texture_source,
                                                source,
                                                source.art_label(),
                                            );
                                        }
                                    });
                                if settings.graphics.art_texture_source != state.art_texture_source {
                                    settings.graphics.art_texture_source = state.art_texture_source;
                                }

                                // A source whose package is missing stays selectable, marked, with where it was looked for and
                                // what is drawn instead (routing.rs).
                                let land_source_entry = |source: LandTextureSource| match land_textures.as_deref() {
                                    Some(land) => crate::render::assets::land::routing::land_source_entry(
                                        source, land.land_source_loaded(source), &land.udd_folder),
                                    None => (source.land_label().to_string(), None),
                                };
                                let (selected_label, selected_hover) = land_source_entry(state.land_texture_source);
                                let combo = egui::ComboBox::from_label("Land Texture Source")
                                    .selected_text(selected_label)
                                    .show_ui(ui, |ui| {
                                        for source in LandTextureSource::ALL {
                                            let (label, hover) = land_source_entry(source);
                                            let entry = ui.selectable_value(&mut state.land_texture_source, source, label);
                                            if let Some(hover) = hover {
                                                entry.on_hover_text(hover);
                                            }
                                        }
                                    });
                                if let Some(hover) = selected_hover {
                                    combo.response.on_hover_text(hover);
                                }
                                if settings.graphics.land_texture_source != state.land_texture_source {
                                    settings.graphics.land_texture_source = state.land_texture_source;
                                }

                                // The route file's profiles, such as the seasons (route_file.rs); switching one rebuilds the land
                                // and statics it routes.
                                if let Some(route_file) = route_file.as_deref_mut() {
                                    use crate::render::assets::land::route_file::route_profile_entries;
                                    let entries = route_profile_entries(route_file.profile_names(), &state.route_profile);
                                    let selected_label = entries.iter().find(|(value, _)| *value == state.route_profile)
                                        .map(|(_, label)| label.clone()).unwrap_or_default();
                                    ui.horizontal(|ui| {
                                        egui::ComboBox::from_label("Season / profile")
                                            .selected_text(selected_label)
                                            .show_ui(ui, |ui| {
                                                for (value, label) in entries {
                                                    ui.selectable_value(&mut state.route_profile, value, label);
                                                }
                                            })
                                            .response
                                            .on_hover_text(ROUTE_PROFILE_HOVER);
                                        if ui.button("Reload").on_hover_text(format!("{ROUTE_FILE_RELOAD_HOVER} Your copy: {}",
                                            route_file.user_path().display())).clicked() {
                                            route_file.reload_requested = true;
                                        }
                                    });
                                }
                                if settings.graphics.route_profile != state.route_profile {
                                    settings.graphics.route_profile.clone_from(&state.route_profile);
                                }

                                // Open gump and paperdoll windows are redrawn in place from the new choice.
                                egui::ComboBox::from_label("Gumps and paperdoll")
                                    .selected_text(state.gumps_and_paperdoll.label())
                                    .show_ui(ui, |ui| {
                                        for client in GumpClient::ALL {
                                            ui.selectable_value(&mut state.gumps_and_paperdoll, client, client.label())
                                                .on_hover_text(client.hover_text());
                                        }
                                    })
                                    .response
                                    .on_hover_text(GUMPS_AND_PAPERDOLL_HOVER);
                                if settings.graphics.gumps_and_paperdoll != state.gumps_and_paperdoll {
                                    settings.graphics.gumps_and_paperdoll = state.gumps_and_paperdoll;
                                }

                                ui.add_space(4.0);
                                ui.heading("Texture");
                                ui.separator();
                                ui.label("Smooth terrain transitions");
                                if ui.checkbox(&mut state.cc_terrain_transitions, "Classic (CC)")
                                    .on_hover_text("Blend a Classic terrain texture into its neighbour where their edges meet in a visible seam, through a soft, \
                                        irregular boundary. Matching edges (hand-drawn transitions, a texture's variants), floors and paving, \
                                        water, caves and land without a texture keep their authored edges.")
                                    .changed() {
                                    settings.graphics.cc_terrain_transitions = state.cc_terrain_transitions;
                                }
                                if ui.checkbox(&mut state.ec_terrain_transitions, "Enhanced (EC / KR)")
                                    .on_hover_text("Blend Enhanced terrain and ground patches. Item artwork masks and liquid-bank placement stay active.")
                                    .changed() {
                                    settings.graphics.ec_terrain_transitions = state.ec_terrain_transitions;
                                }
                                ui.horizontal(|ui| {
                                    ui.label("Enhanced terrain cache:");
                                    if ui.add(egui::Slider::new(&mut state.ec_terrain_cache_mib, EC_TERRAIN_CACHE_MIB_RANGE)
                                        .step_by(f64::from(STACK_CACHE_LAYER_MIB)).suffix(" MiB"))
                                        .on_hover_text(EC_TERRAIN_CACHE_HOVER)
                                        .changed() {
                                        settings.graphics.ec_terrain_cache_mib = state.ec_terrain_cache_mib;
                                    }
                                });
                            });
                            // A gap, not a separator: a separator takes the height available, the screen's.
                            ui.add_space(PREFERENCES_COLUMN_GAP);
                            ui.vertical(|ui| {
                                ui.set_width(PREFERENCES_COLUMN_WIDTH);
                                ui.heading("World & Input");
                                ui.separator();

                                // ---- Movement Speed ----
                                ui.horizontal(|ui| {
                                    ui.label("Move Speed:");
                                    if ui
                                        .add(egui::Slider::new(
                                            &mut state.movement_speed_multiplier,
                                            MOVEMENT_SPEED_MULTIPLIER_RANGE,
                                        ).logarithmic(true))
                                        .changed()
                                    {
                                        state.apply_timer.reset();
                                        state.apply_timer.unpause();
                                    }
                                });

                                if ui
                                    .checkbox(&mut state.smooth_movement, "Smooth movement")
                                    .changed()
                                {
                                    state.apply_timer.reset();
                                    state.apply_timer.unpause();
                                }
                                ui.label(
                                    egui::RichText::new("Interpolates the player between integer tile steps.")
                                        .small()
                                        .weak(),
                                );

                                // ---- Visibility ----
                                if ui
                                    .checkbox(&mut state.hide_player, "Hide Player Object")
                                    .changed()
                                {
                                    state.apply_timer.reset();
                                    state.apply_timer.unpause();
                                }
                                ui.horizontal(|ui| {
                                    ui.label("Mobile In-Between Frames:");
                                    let mut changed = false;
                                    egui::ComboBox::from_id_salt("preferences_mobile_in_between_frames")
                                        .selected_text(state.mobile_in_between_frames.label())
                                        .show_ui(ui, |ui| {
                                            for mode in MobileInBetweenFrames::ALL {
                                                changed |= ui
                                                    .selectable_value(&mut state.mobile_in_between_frames, mode, mode.label())
                                                    .changed();
                                            }
                                        })
                                        .response
                                        .on_hover_text(
                                            "What the mobiles show between two frames of their animations. Off: each frame \
                                             until the next, as the clients show them. Crossfade: the two frames blended by \
                                             the time between them, smoother on a fast display, with a faint double image \
                                             of what moves. RIFE x2 and x4: one or three frames made by the RIFE network \
                                             between each two, on the GPU when an animation first shows, crossfaded as \
                                             well; until they are made, the animation crossfades.",
                                        );
                                    if changed {
                                        state.apply_timer.reset();
                                        state.apply_timer.unpause();
                                    }
                                });
                                ui.horizontal(|ui| {
                                    ui.label("Mobile Upscale:");
                                    let mut changed = false;
                                    egui::ComboBox::from_id_salt("preferences_mobile_upscale")
                                        .selected_text(state.mobile_upscale.label())
                                        .show_ui(ui, |ui| {
                                            for mode in MobileUpscale::ALL {
                                                changed |= ui
                                                    .selectable_value(&mut state.mobile_upscale, mode, mode.label())
                                                    .changed();
                                            }
                                        })
                                        .response
                                        .on_hover_text(
                                            "Which mobiles' frames are upscaled while zoomed in: once the view magnifies \
                                             the art 1.5 times or more, each animation shown, with its RIFE in-betweens, is \
                                             upscaled 2x by the SPAN network on the GPU, and shows at 2x from the start of a \
                                             cycle once all its frames are made. Off: the frames as stored. Balanced: the \
                                             bodies runtime_specs/mobiles/Upscale.kdl picks, by default all but the largest \
                                             (dragons, wyrms, daemons, great bodies). Always: every body but those \
                                             Upscale.kdl lists as never, the largest in tiles, which take seconds each. \
                                             Switching remakes the frame atlases.",
                                        );
                                    if changed {
                                        state.apply_timer.reset();
                                        state.apply_timer.unpause();
                                    }
                                });
                                ui.horizontal(|ui| {
                                    ui.label("Upscaled Outline:");
                                    let mut changed = false;
                                    egui::ComboBox::from_id_salt("preferences_mobile_outline_width")
                                        .selected_text(state.mobile_outline_width.label())
                                        .show_ui(ui, |ui| {
                                            for width in MobileOutlineWidth::ALL {
                                                changed |= ui
                                                    .selectable_value(&mut state.mobile_outline_width, width,
                                                        width.label())
                                                    .changed();
                                            }
                                        })
                                        .response
                                        .on_hover_text(
                                            "How wide the outline of an outlined body (runtime_specs/mobiles/\
                                             Sharpening.kdl) is on its upscaled frames. One Texel: one texel of the 2x \
                                             frame, half as wide on screen as on the frames as stored. Follows Upscale: \
                                             two texels of the 2x frame, as wide on screen as at 1x.",
                                        );
                                    if changed {
                                        state.apply_timer.reset();
                                        state.apply_timer.unpause();
                                    }
                                });
                                ui.horizontal(|ui| {
                                    ui.label("Frame Encoding:");
                                    let mut changed = false;
                                    egui::ComboBox::from_id_salt("preferences_mobile_bc7_quality")
                                        .selected_text(state.mobile_bc7_quality.label())
                                        .show_ui(ui, |ui| {
                                            for quality in MobileBc7Quality::ALL {
                                                changed |= ui
                                                    .selectable_value(&mut state.mobile_bc7_quality, quality,
                                                        quality.label())
                                                    .changed();
                                            }
                                        })
                                        .response
                                        .on_hover_text(
                                            "The BC7 profile the GPU encodes the RIFE in-betweens and SPAN upscales \
                                             of BC7 animation packages with. UltraFast: the default. VeryFast: a \
                                             longer first compile (about 15 s instead of 6 on a cold driver cache, on \
                                             a thread of its own while UltraFast goes on encoding), 5 to 6 times the \
                                             GPU time per frame encoded, so a crowd's frames take longer to make, for \
                                             a small gain in quality, mostly on large Enhanced bodies. Frames already \
                                             made keep their encoding until they leave the atlas.",
                                        );
                                    if changed {
                                        state.apply_timer.reset();
                                        state.apply_timer.unpause();
                                    }
                                });
                                ui.horizontal(|ui| {
                                    ui.label("Mobile Stop:");
                                    let mut changed = false;
                                    egui::ComboBox::from_id_salt("preferences_mobile_stop")
                                        .selected_text(state.mobile_stop.label())
                                        .show_ui(ui, |ui| {
                                            for stop in MobileStop::ALL {
                                                changed |= ui
                                                    .selectable_value(&mut state.mobile_stop, stop, stop.label())
                                                    .changed();
                                            }
                                        })
                                        .response
                                        .on_hover_text(
                                            "When a mobile whose steps end stands. Half a step later: its legs move on \
                                             for half a step time first. At once: it stands as its last step ends, unless \
                                             a further step is held.",
                                        );
                                    if changed {
                                        state.apply_timer.reset();
                                        state.apply_timer.unpause();
                                    }
                                });
                                ui.horizontal(|ui| {
                                    ui.label("Mobile Walk Pace:");
                                    let mut changed = false;
                                    egui::ComboBox::from_id_salt("preferences_mobile_walk_pace")
                                        .selected_text(state.mobile_walk_pace.label())
                                        .show_ui(ui, |ui| {
                                            for pace in MobileWalkPace::ALL {
                                                changed |= ui
                                                    .selectable_value(&mut state.mobile_walk_pace, pace, pace.label())
                                                    .changed();
                                            }
                                        })
                                        .response
                                        .on_hover_text(
                                            "How fast a mobile's walk and run animations play. Client timing: at the \
                                             animation's own speed, as the clients play it, so big creatures can slide \
                                             over the ground. Match the ground: one cycle in the time the steps take to \
                                             cover the stride measured on its frames, between half and twice its own \
                                             speed.",
                                        );
                                    if changed {
                                        state.apply_timer.reset();
                                        state.apply_timer.unpause();
                                    }
                                });
                                if ui
                                    .checkbox(&mut state.show_overlay, "Show Performance Overlay")
                                    .changed()
                                {
                                    state.apply_timer.reset();
                                    state.apply_timer.unpause();
                                }
                                // Per-overlay toggles, gated behind the master above: greyed out and
                                // ineffective while the master is off (each overlay's visibility is
                                // `show_overlay && <this flag>`, see SectPerformance).
                                let master_on = state.show_overlay;
                                ui.indent("overlay_toggles", |ui| {
                                    let mut any_changed = false;
                                    any_changed |= ui
                                        .add_enabled(
                                            master_on,
                                            egui::Checkbox::new(
                                                &mut state.show_perf_stats_overlay,
                                                "Performance stats",
                                            ),
                                        )
                                        .changed();
                                    any_changed |= ui
                                        .add_enabled(
                                            master_on,
                                            egui::Checkbox::new(
                                                &mut state.show_player_position_overlay,
                                                "Player position",
                                            ),
                                        )
                                        .changed();
                                    any_changed |= ui
                                        .add_enabled(
                                            master_on,
                                            egui::Checkbox::new(
                                                &mut state.show_cursor_inspect_overlay,
                                                "Tile inspector",
                                            ),
                                        )
                                        .changed();
                                    if any_changed {
                                        state.apply_timer.reset();
                                        state.apply_timer.unpause();
                                    }
                                });

                                ui.add_space(4.0);
                                if ui
                                    .checkbox(&mut state.free_camera, "Free Camera Mode")
                                    .changed()
                                {
                                    state.apply_timer.reset();
                                    state.apply_timer.unpause();
                                }
                                ui.label(
                                    egui::RichText::new("Arrows to pan, Shift+Arrows to elevation.")
                                        .small()
                                        .weak(),
                                );

                                ui.add_space(4.0);
                                if ui
                                    .checkbox(&mut state.perspective_camera, "Perspective Camera Mode")
                                    .changed()
                                {
                                    state.apply_timer.reset();
                                    state.apply_timer.unpause();
                                }
                                if ui
                                    .checkbox(&mut state.enable_statics, "Render Static Items")
                                    .changed()
                                {
                                    state.apply_timer.reset();
                                    state.apply_timer.unpause();
                                }
                                if ui
                                    .checkbox(&mut state.enable_static_lights, "Render Static Light Decals")
                                    .changed()
                                {
                                    state.apply_timer.reset();
                                    state.apply_timer.unpause();
                                }
                                // Greyed out while nothing places a multi; enabled again as soon as a source places one.
                                let multis_placed = placed_multis.as_ref().is_some_and(|placed| !placed.is_empty());
                                if ui
                                    .add_enabled(multis_placed,
                                        egui::Checkbox::new(&mut state.show_hidden_multi_parts, "Show Hidden Multi Parts"))
                                    .on_hover_text(HIDDEN_MULTI_PARTS_HOVER)
                                    .on_disabled_hover_text(HIDDEN_MULTI_PARTS_UNAVAILABLE_HOVER)
                                    .changed()
                                {
                                    state.apply_timer.reset();
                                    state.apply_timer.unpause();
                                }
                                if ui
                                    .checkbox(&mut state.show_only_player_floor, "Show Only the Player's Floor")
                                    .on_hover_text(
                                        "Hide what is above the player as the client does: the floors and roof over the player \
                                         inside a building, and the land over the player inside a cave.",
                                    )
                                    .changed()
                                {
                                    state.apply_timer.reset();
                                    state.apply_timer.unpause();
                                }
                                ui.indent("preferences_player_floor_building_only", |ui| {
                                    if ui
                                        .add_enabled(state.show_only_player_floor,
                                            egui::Checkbox::new(&mut state.player_floor_building_only, "Only the Player's Building"))
                                        .on_hover_text(
                                            "Hide the floors and roof over the player only on the building the player is in: \
                                             the buildings around keep their roofs.",
                                        )
                                        .changed()
                                    {
                                        state.apply_timer.reset();
                                        state.apply_timer.unpause();
                                    }
                                });
                                ui.horizontal(|ui| {
                                    ui.label("Caves:");
                                    let mut changed = false;
                                    egui::ComboBox::from_id_salt("preferences_caves")
                                        .selected_text(state.caves.label())
                                        .show_ui(ui, |ui| {
                                            for view in CaveView::ALL {
                                                changed |= ui.selectable_value(&mut state.caves, view, view.label()).changed();
                                            }
                                        })
                                        .response
                                        .on_hover_text(
                                            "Hidden Until Entered: caves stay under the land, as in the client; with \"Show Only the \
                                             Player's Floor\" a cave shows with the player inside. Drawn Over the Map: the caves \
                                             connected to a cave mouth open through the land above them.",
                                        );
                                    if changed {
                                        state.apply_timer.reset();
                                        state.apply_timer.unpause();
                                    }
                                });
                                ui.horizontal(|ui| {
                                    ui.label("Around the Player's Cave:");
                                    let mut changed = false;
                                    egui::ComboBox::from_id_salt("preferences_cave_surroundings")
                                        .selected_text(state.cave_surroundings.label())
                                        .show_ui(ui, |ui| {
                                            for surroundings in CaveSurroundings::ALL {
                                                changed |= ui
                                                    .selectable_value(&mut state.cave_surroundings, surroundings, surroundings.label())
                                                    .changed();
                                            }
                                        })
                                        .response
                                        .on_hover_text(
                                            "With \"Show Only the Player's Floor\" and the player in a cave, the cave shows whole: \
                                             its floor, what stands on it and its rock walls, not the hill over it or the tunnels \
                                             above and below. Dimmed: the land and objects outside the cave show darkened, cut over \
                                             the player as in ClassicUO. Black: nothing outside the cave shows, as in the KR client.",
                                        );
                                    if changed {
                                        state.apply_timer.reset();
                                        state.apply_timer.unpause();
                                    }
                                });
                            });
                        });
                    }

                    // ====================== UI TAB ========================
                    UI_TAB => {
                        ui.set_width(PREFERENCES_COLUMN_WIDTH);
                        ui.heading("UI Scale");
                        ui.separator();

                        ui.horizontal(|ui| {
                            ui.label("UI Scale:");
                            let res = ui.add(egui::Slider::new(&mut state.ui_scale, 0.5..=3.0));
                            if res.drag_stopped() || (res.changed() && !res.dragged()) {
                                state.apply_timer.reset();
                                state.apply_timer.unpause();
                            }
                        });

                        ui.add_space(8.0);
                        ui.heading("Overlay Scales");
                        ui.separator();

                        ui.horizontal(|ui| {
                            ui.label("Player Position:");
                            let res = ui.add(egui::Slider::new(
                                &mut state.player_position_scale,
                                0.5..=3.0,
                            ));
                            if res.drag_stopped() || (res.changed() && !res.dragged()) {
                                state.apply_timer.reset();
                                state.apply_timer.unpause();
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label("System Messages:");
                            let res =
                                ui.add(egui::Slider::new(&mut state.sysmessages_scale, 0.5..=3.0));
                            if res.drag_stopped() || (res.changed() && !res.dragged()) {
                                state.apply_timer.reset();
                                state.apply_timer.unpause();
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label("Performance Overlay:");
                            let res = ui.add(egui::Slider::new(
                                &mut state.performance_overlay_scale,
                                0.5..=3.0,
                            ));
                            if res.drag_stopped() || (res.changed() && !res.dragged()) {
                                state.apply_timer.reset();
                                state.apply_timer.unpause();
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label("Cursor Position:");
                            let res = ui.add(egui::Slider::new(
                                &mut state.cursor_position_scale,
                                0.5..=3.0,
                            ));
                            if res.drag_stopped() || (res.changed() && !res.dragged()) {
                                state.apply_timer.reset();
                                state.apply_timer.unpause();
                            }
                        });
                    }
                    _ => {}
                }
            });

            // (Removed immediate sync block, now handled by debounced timer at the top of the system)
        });

    // PERFORMANCE: Only update state.open if it actually changed to avoid triggering
    // Bevy's change detection on every frame, which can be expensive.
    if state.open != window_open {
        state.open = window_open;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A choice made just before the dialog closes reaches the settings although they change meanwhile, as they do
    /// on every step of the player; once applied, the dialog follows the settings again.
    #[test]
    fn a_pending_choice_survives_settings_changes_after_the_dialog_closes() {
        let mut app = App::new();
        app.insert_resource(crate::settings::bundled_settings())
            .init_resource::<PreferencesDialogState>()
            .init_resource::<WireframeConfig>()
            .add_systems(Update, sys_sync_settings_to_state);
        app.update();
        assert!(app.world().resource::<PreferencesDialogState>().show_overlay);

        // The overlay unchecked, then the dialog closed before the choice applies, while the player walks.
        let mut state = app.world_mut().resource_mut::<PreferencesDialogState>();
        state.show_overlay = false;
        state.apply_timer.reset();
        state.apply_timer.unpause();
        state.open = false;
        app.world_mut().resource_mut::<Settings>().session_state.world.last_p.x += 1;
        app.update();
        assert!(!app.world().resource::<PreferencesDialogState>().show_overlay, "the pending choice was reverted");

        // Applied: a later change of the settings shows in the dialog again.
        let mut state = app.world_mut().resource_mut::<PreferencesDialogState>();
        let apply_after = state.apply_timer.duration();
        state.apply_timer.tick(apply_after);
        app.world_mut().resource_mut::<Settings>().app.performance.show_overlay = true;
        app.update();
        assert!(app.world().resource::<PreferencesDialogState>().show_overlay);
    }

    /// A target FPS from the settings file that is none of the presets is what the dialog holds, and so what it
    /// applies with any other choice, and it is listed in its place among them.
    #[test]
    fn a_target_fps_outside_the_presets_is_kept() {
        const CUSTOM_FPS: u32 = 100;
        assert!(!FPS_PRESETS.contains(&CUSTOM_FPS));
        let mut settings = crate::settings::bundled_settings();
        settings.app.performance.target_fps = CUSTOM_FPS;
        let mut app = App::new();
        app.insert_resource(settings)
            .init_resource::<PreferencesDialogState>()
            .init_resource::<WireframeConfig>()
            .add_systems(Update, sys_sync_settings_to_state);
        app.update();
        assert_eq!(app.world().resource::<PreferencesDialogState>().target_fps, CUSTOM_FPS);

        let choices = fps_choices(CUSTOM_FPS);
        assert_eq!(choices.len(), FPS_PRESETS.len() + 1);
        assert!(choices.is_sorted() && choices.contains(&CUSTOM_FPS));
        assert_eq!(fps_choices(FPS_PRESETS[0]), FPS_PRESETS);
    }
}
