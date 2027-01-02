//! The settings: their model, loading and saving, the shader presets and the runtime spec files.
pub mod runtime_specs;
pub mod shader_presets;

use crate::console_logger::{self, LogAbout, LogSev};
use crate::export::ExportJob;
use crate::ui::dialogs::image_background::ImageBackground;
use crate::ui::dialogs::paperdoll_ec::EnhancedPaperdoll;
use crate::render::view::camera::RenderZoom;
use crate::world::effect_request::{EffectDisplay, EffectFrameArt, EffectStyle};
use crate::world::player::Player;
use crate::prelude::*;
use crate::util_lib::tracked_plugin::set_plugin_log_toggles;
use bevy::{
    app::OnAppExitSystems,
    ecs::system::ScheduleSystem,
    pbr::wireframe::WireframeConfig,
    prelude::*,
    window::WindowResolution,
};
use color_eyre::eyre;
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Clone, Deserialize, Serialize, PartialEq, Resource, TypePath)]
pub struct Settings {
    pub core: SectCore,
    pub graphics: SectGraphics,
    pub runtime_assets: SectRuntimeAssets,
    pub app: SectApp,
    pub session_state: SectSessionState,
    pub logging: SectLogging,
    pub keybindings: SectKeybindings,
    pub world_rendering: SectWorldRendering,
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SectKeybindings {
    pub shader_settings: KeyCode,
    /// Toggles the World Scene window: the time of day, light level, player look and z.
    pub world_scene: KeyCode,
    /// Toggles the Effects window, which plays spells and other effects.
    pub effects: KeyCode,
    pub user_settings: KeyCode,
    pub keybindings_help: KeyCode,
    pub increase_z: KeyCode,
    pub decrease_z: KeyCode,
    /// Held with the movement keys: the player runs.
    pub run: KeyCode,
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SectCore {
    pub world: SectWorld,
}

// User-settings section. The bundled file is hand-written and read strictly; the cache copy the app writes
// is read leniently (see `load_user_settings`), so a cache file written by an older build (missing
// newly-added keys) loads with the bundled values instead of stopping the app.
#[derive(Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SectApp {
    pub input: SectInput,
    pub window: SectWindow,
    pub debug: SectDebug,
    pub performance: SectPerformance,
}

// Session state: relocated to the cache dir, where it is read leniently like the user settings.
#[derive(Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SectSessionState {
    /// The scene folder last loaded (`world::scene_folder`), loaded again at the next start. Optional: a fresh install
    /// has loaded none, and an unload clears it. It comes first, so the file holds it before the tables.
    pub scene_folder: Option<std::path::PathBuf>,
    pub world: SectSessionWorld,
    pub window: SectSessionWindow,
}

#[derive(Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SectSessionWorld {
    pub last_p: UOVec4,
}

#[derive(Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SectSessionWindow {
    pub height: f32,
    pub width: f32,
    pub zoom: f32,
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SectRuntimeAssets {
    pub udd_path: String,
    pub load_gumps: bool,
}

#[derive(Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SectInput {
    pub movement_speed_multiplier: f32,
    pub smooth_movement: bool,
}

#[derive(Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SectWindow {
    pub ui_scale: f32,
    /// Per-overlay scale for the player position overlay.
    pub player_position_scale: f32,
    /// Per-overlay scale for system messages rendered via egui.
    pub sysmessages_scale: f32,
    /// Per-overlay scale for the performance overlay.
    pub performance_overlay_scale: f32,
    /// Per-overlay scale for the cursor position overlay.
    pub cursor_position_scale: f32,
    pub free_camera: bool,
    pub perspective_camera: bool,
    /// What the gump and paperdoll windows draw behind their image; set in the Open Gump dialog.
    pub gump_background: ImageBackground,
    /// What Enhanced gumps and paperdoll (`graphics.gumps_and_paperdoll`) draw for a paperdoll: the client's 3D frames or
    /// the old-style gumps; set in the Open Gump dialog.
    pub enhanced_paperdoll: EnhancedPaperdoll,
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SectWorld {
    pub start_p: UOVec4,
    pub hide_player: bool,
    /// The server body the player is drawn as, animated as it moves; 0 draws the marker cube.
    pub player_body: u16,
    /// The server body of the creature the player rides; 0 rides none.
    pub player_mount_body: u16,
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SectWorldRendering {
    pub enable_statics: bool,
    /// The torches, fountains and other animated items among the statics play their frames, as in the clients
    /// (render/statics/item_frames.rs), and the particle effects move; off, each item shows its own picture, and the
    /// effects stand still.
    pub animate_static_items: bool,
    /// How fires, waterfalls, moongates, spells and the other effects are drawn in Enhanced and Kingdom Reborn art: as
    /// animation frames (`frames`, the default), as the particle effects of the Enhanced Client (`particles`), where an
    /// effect without particles still shows its frames, or as the particles over the frames (`both`). An effect
    /// without an item has particles alone, and shows them with every value. Classic art has the frames alone.
    pub effect_display: EffectDisplay,
    /// Which pictures those frames are in Enhanced and Kingdom Reborn art: the painted ones that `tex_art_ec.uddp`
    /// holds (`enhanced`, the default), or the Classic one where there is none, or always the Classic ones (`classic`).
    pub effect_frames: EffectFrameArt,
    pub enable_static_lights: bool,
    pub enable_static_art_local_lights: bool,
    /// Also draws the multi parts the client never draws (classic parts without the visible
    /// flag, EC `not_drawn` parts).
    pub show_hidden_multi_parts: bool,
    /// Hides what is above the player, as the client does: statics, multis and land at or above the cap the player's
    /// cell sets (a ceiling, a roof one cell south-east, or land over the player in a cave) are not drawn, and roofs are
    /// not drawn while the player is under one. A view setting shared by every render style.
    pub show_only_player_floor: bool,
    /// With `show_only_player_floor`, the floors and roofs over the player are hidden only on the building the player
    /// is in (`z_view::building_area`): the multi's footprint, or the cells covered over the player connected to the
    /// player's. The buildings around keep their roofs. Off: hidden over the whole view, as the client does.
    pub player_floor_building_only: bool,
    /// Under a roof or upper floor drawn over its cell, the parts of a mobile above it, which would show past its edge
    /// as a daemon's wing tips over the ridge, are left out while the statics are drawn (render/mobiles/ceiling.rs).
    /// Off: they show, as in the Classic clients. A view setting shared by every render style.
    pub clip_mobiles_under_roofs: bool,
    /// How the caves buried under the land show: hidden until the player enters one (with `show_only_player_floor`),
    /// as the client does, or drawn over the map, those connected to a cave mouth (caves.rs). A view setting shared by
    /// every render style.
    pub caves: crate::world::caves::CaveView,
    /// What shows around the player's cave, with `show_only_player_floor` and the player in one: what is outside the
    /// cave darkened under ClassicUO's cut, or nothing, as the KR client shows a cave (caves.rs). A view setting shared
    /// by every render style.
    pub cave_surroundings: crate::world::caves::CaveSurroundings,
    /// What the mobiles show between two frames of their animations: each frame until the next, as the clients do,
    /// or the two crossfaded (render/mobiles/in_between.rs), with one or three frames made by RIFE between each two
    /// in the RIFE modes (render/mobiles/rife_in_betweens.rs).
    pub mobile_in_between_frames: crate::render::mobiles::in_between::MobileInBetweenFrames,
    /// Which mobiles' frames, and their RIFE in-betweens, the SPAN network upscales 2x on the GPU while the view
    /// magnifies them 1.5 times or more (render/mobiles/upscales.rs): none (off, the default), the bodies
    /// runtime_specs/mobiles/Upscale.kdl picks (balanced, written `span_x2` before), or all but those it lists as
    /// `never` (always).
    pub mobile_upscale: crate::render::mobiles::upscales::MobileUpscale,
    /// How wide an outlined mobile's line is on an upscaled frame (render/mobiles/sharpening.rs): one texel of the
    /// frame (`one_texel`, half as wide on screen as at 1x) or one art pixel (`follows_upscale`, two texels of a 2x
    /// frame).
    pub mobile_outline_width: crate::render::mobiles::sharpening::MobileOutlineWidth,
    /// The BC7 profile the GPU encodes the in-betweens and upscales of a BC7 frame atlas with
    /// (render/mobiles/bc7_encoding.rs): `ultra_fast`, or `very_fast`, which compiles longer, takes 5 to 6 times the
    /// GPU time a frame and comes closer on large Enhanced bodies.
    pub mobile_bc7_quality: crate::render::mobiles::bc7_encoding::MobileBc7Quality,
    /// When a mobile whose steps end stands: half a step time later, its legs moving on, or as the last step ends
    /// (world/mobile_motion.rs).
    pub mobile_stop: crate::world::mobile_motion::MobileStop,
    /// How a mobile's walk and run cycles are paced: at the clip's own frame time, as the clients play them, or one
    /// cycle in the time the steps take to cover its measured stride (render/mobiles/pace.rs).
    pub mobile_walk_pace: crate::render::mobiles::pace::MobileWalkPace,
    /// The orthographic camera draws the map on whole screen pixels: each frame its view moves by less than a pixel
    /// from where the camera follows the player, so the art's texels keep their pixels as the view moves instead of
    /// shimmering, and the player is drawn with it (render/view/camera/whole_pixels.rs). Picking reads the view
    /// drawn. The perspective camera is drawn as it is.
    pub whole_pixel_camera: bool,
    pub land_streaming: SectLandStreaming,
    pub diagnostics: SectWorldRenderingDiagnostics,
    pub shader_simplification: SectWorldRenderingShaderSimplification,
}

impl SectWorldRendering {
    /// What the look of the effects depends on over the art of `art_source`, `None` for no art.
    pub(crate) fn effect_style(&self, art_source: Option<ClientTextureSource>) -> EffectStyle {
        EffectStyle::new(art_source == Some(ClientTextureSource::Ec), self.effect_display, self.effect_frames)
    }
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SectWorldRenderingShaderSimplification {
    /// Forces a temporary minimal land shader configuration on the shared land material.
    pub force_minimal_shader: bool,
    /// Forces the land fragment shader to return a flat debug color immediately.
    pub force_flat_fragment_shader: bool,
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SectWorldRenderingDiagnostics {
    /// Enables Bevy's low-level render diagnostics plugin.
    ///
    /// This gathers GPU pass timings and pipeline statistics. It is useful when profiling, but
    /// on some drivers it can perturb frame time noticeably. Restart required after changing it.
    pub enable_render_diagnostics: bool,
    /// Enables compact periodic worldmap diagnostics in the console.
    pub dump_to_console: bool,
    /// Period between compact diagnostics dumps.
    pub dump_interval_sec: f32,
    /// Include a compact render-pass GPU breakdown in the dump, and a line with every pass the render diagnostics
    /// time: its GPU time and pipeline statistics per view, averaged over the dump interval.
    pub log_render_breakdown: bool,
    /// Include compact world/chunk state in the dump.
    pub log_world_state: bool,
    /// Include compact CPU-side system timing in the dump, plus auxiliary
    /// upload/extract helpers and a residual frame-gap estimate.
    pub log_system_timers: bool,
    /// Draw a debug outline around the currently hovered static-world object.
    pub highlight_hovered_static_object: bool,
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SectLandStreaming {
    /// Main-world land preparation budget measured in equivalent 8x8 map blocks.
    ///
    /// This limits how many ready chunks we are allowed to expand, precache and enqueue
    /// into the atlas in a single frame. Set to 0 to disable the cap entirely.
    pub prepare_max_blocks_per_frame: usize,
    /// Maximum number of metadata-atlas `write_texture` uploads that may be submitted
    /// during a single render-world queue pass. Set to 0 to disable the cap.
    pub upload_max_ops_per_frame: usize,
    /// Maximum number of metadata-atlas bytes that may be uploaded in a single render
    /// frame. Set to 0 to disable the byte cap.
    pub upload_max_bytes_per_frame: usize,
}

#[derive(Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SectDebug {
    pub map_render_wireframe: bool,
}

// Derived `Default` exists only to satisfy the `Default` of `SectApp`; the effective
// values always come from the settings files.
#[derive(Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SectPerformance {
    /// Master toggle for all on-screen overlays. When off, every overlay is hidden
    /// regardless of the per-overlay flags below.
    pub show_overlay: bool,
    /// Per-overlay toggles, gated behind `show_overlay`.
    pub show_perf_stats_overlay: bool,
    pub show_player_position_overlay: bool,
    pub show_cursor_inspect_overlay: bool,
    pub frame_limit_enabled: bool,
    pub target_fps: u32,
}

impl SectPerformance {
    /// Effective visibility of the FPS / performance-stats overlay: master AND its own toggle.
    pub fn perf_stats_overlay_visible(&self) -> bool {
        self.show_overlay && self.show_perf_stats_overlay
    }
    /// Effective visibility of the player-position overlay: master AND its own toggle.
    pub fn player_position_overlay_visible(&self) -> bool {
        self.show_overlay && self.show_player_position_overlay
    }
    /// Effective visibility of the cursor / tile-inspector overlay: master AND its own toggle.
    pub fn cursor_inspect_overlay_visible(&self) -> bool {
        self.show_overlay && self.show_cursor_inspect_overlay
    }
}

#[derive(Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SectGraphics {
    pub reduce_unfocused_fps: bool,
    pub vsync: bool, // Added vsync control
    pub anti_aliasing: AntiAliasingMode,
    pub art_texture_source: ClientTextureSource,
    pub land_texture_source: LandTextureSource,
    /// The profile of the route file (runtime_specs/land/LandRoutes.kdl) in force, such as a season; empty for none.
    pub route_profile: String,
    /// Which client's gumps and paperdoll the gump windows draw; like the art and land sources, never the preset's.
    pub gumps_and_paperdoll: GumpClient,
    pub cc_terrain_transitions: bool,
    pub ec_terrain_transitions: bool,
    /// The VRAM the Enhanced terrain's stack cache grows to, in MiB (render/terrain/coverage/cache/runtime.rs): whole
    /// layers of `STACK_CACHE_LAYER_MIB`, one at least.
    pub ec_terrain_cache_mib: u32,
}

impl SectGraphics {
    /// Shared GPU word: bit 0 enables CC smoothing, bit 1 disables EC smoothing.
    /// Zero retains the established EC-on / CC-off rendering policy.
    pub fn terrain_transition_flags(&self) -> u32 {
        u32::from(self.cc_terrain_transitions) | (u32::from(!self.ec_terrain_transitions) << 1)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Default)]
pub enum ClientTextureSource {
    #[default]
    #[serde(rename = "cc")]
    Cc,
    #[serde(rename = "ec")]
    Ec,
}

impl ClientTextureSource {
    pub const ALL: [Self; 2] = [Self::Cc, Self::Ec];

    pub const fn art_label(self) -> &'static str {
        match self {
            Self::Cc => "Classic (tex_art_cc.uddp)",
            Self::Ec => "Enhanced (tex_art_ec.uddp)",
        }
    }
}

/// The package the terrain is drawn from. Kingdom Reborn land (in tex_land_ec.uddp) has the Enhanced land layout and is
/// drawn by the Enhanced terrain path; the art source stays Classic or Enhanced, since the art packages have no
/// Kingdom Reborn counterpart. The shader presets never choose it.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Default)]
pub enum LandTextureSource {
    #[default]
    #[serde(rename = "cc")]
    Cc,
    #[serde(rename = "ec")]
    Ec,
    #[serde(rename = "kr")]
    Kr,
}

impl LandTextureSource {
    pub const ALL: [Self; 3] = [Self::Cc, Self::Ec, Self::Kr];

    pub const fn land_label(self) -> &'static str {
        match self {
            Self::Cc => "Classic (tex_land_cc.uddp)",
            Self::Ec => "Enhanced (tex_land_ec.uddp)",
            Self::Kr => "Kingdom Reborn (in tex_land_ec.uddp)",
        }
    }

    /// Whether the terrain is drawn from a package in the Enhanced land layout (tex_land_ec.uddp or its Kingdom Reborn land).
    pub const fn uses_enhanced_land(self) -> bool {
        matches!(self, Self::Ec | Self::Kr)
    }
}

impl From<ClientTextureSource> for LandTextureSource {
    fn from(source: ClientTextureSource) -> Self {
        match source {
            ClientTextureSource::Cc => Self::Cc,
            ClientTextureSource::Ec => Self::Ec,
        }
    }
}

/// Which client's gumps and paperdoll are drawn: the "Gumps and paperdoll" preference, `graphics.gumps_and_paperdoll`
/// (the user, 2026-11-07). The shader preset never picks it: presets set shader settings only, never which assets are
/// drawn. Classic draws the Classic client's gumps and the gump paperdoll; Enhanced the Enhanced client's gumps and,
/// as `window.enhanced_paperdoll` asks, its 3D paperdoll.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub enum GumpClient {
    #[default]
    #[serde(rename = "classic")]
    Classic,
    #[serde(rename = "enhanced")]
    Enhanced,
}

impl GumpClient {
    pub const ALL: [Self; 2] = [Self::Classic, Self::Enhanced];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Classic => "Classic (gumps_cc.uddp)",
            Self::Enhanced => "Enhanced (gumps_ec.uddp, paperdoll_ec.uddp)",
        }
    }

    /// The hover text of each choice in Preferences.
    pub const fn hover_text(self) -> &'static str {
        match self {
            Self::Classic => {
                "The Classic client's gumps, from gumps_cc.uddp or else the Classic client's gump files, and its \
                 paperdoll of gumps."
            }
            Self::Enhanced => {
                "The Enhanced client's gumps, from gumps_ec.uddp (the Classic ones for ids it lacks), and its 3D \
                 paperdoll from paperdoll_ec.uddp, or the paperdoll of gumps when the Open Gump dialog asks for it."
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Default)]
pub enum AntiAliasingMode {
    #[serde(rename = "off")]
    Off,
    #[serde(rename = "fxaa")]
    Fxaa,
    #[serde(rename = "smaa")]
    Smaa,
    #[serde(rename = "msaa_2x")]
    Msaa2x,
    #[default]
    #[serde(rename = "msaa_4x")]
    Msaa4x,
}

impl AntiAliasingMode {
    pub const ALL: [Self; 5] = [
        Self::Off,
        Self::Fxaa,
        Self::Smaa,
        Self::Msaa2x,
        Self::Msaa4x,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Fxaa => "FXAA",
            Self::Smaa => "SMAA",
            Self::Msaa2x => "MSAA 2x",
            Self::Msaa4x => "MSAA 4x",
        }
    }
}

/// Tracks file modification times for hot-reload detection.
#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SectLogging {
    pub min_severity: LogSev,
    pub emit_flat_plugin_build: bool,
    pub emit_tree_plugin_build: bool,
    pub filters: Vec<LogFilterSetting>,
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct LogFilterSetting {
    pub sev: Option<LogSev>,
    pub about: Option<LogAbout>,
    pub suppress: bool,
}

// ----

#[derive(Message, Clone, Default, PartialEq)]
pub struct ToggleWireframe;

// ----

const CORE_CONFIG_FILE: &str = "settings/core.toml";
const RUNTIME_ASSETS_CONFIG_FILE: &str = "settings/runtime_assets.toml";
const USER_PREFERENCES_CONFIG_FILE: &str = "settings/user_preferences.toml";
const SESSION_STATE_CONFIG_FILE: &str = "settings/session_state.toml";
const KEYBINDINGS_CONFIG_FILE: &str = "settings/keybindings.toml";
const GRAPHICS_CONFIG_FILE: &str = "settings/graphics.toml";
const WORLD_RENDERING_CONFIG_FILE: &str = "settings/world_rendering.toml";

/// Process exit code when a settings file or a bundled spec file cannot be read.
pub const STARTUP_CONFIG_ERROR_EXIT_CODE: u8 = 2;

/// Shows a configuration error that stops the app: logged, printed to stderr, and in a box where nothing shows those.
pub fn report_startup_config_error(error: &eyre::Report) {
    let message = format!("{error:#}");
    console_logger::one(LogSev::Error, LogAbout::Startup, &message);
    eprintln!("dynamapper: {message}");
    uot_error_box::show_error(crate::app::APP_TITLE, &message);
}

/// Reports a configuration error and exits, for loaders that run inside the Bevy app (plugin build, startup
/// systems), where no error can be returned to `main`.
pub fn exit_on_startup_config_error(error: &eyre::Report) -> ! {
    report_startup_config_error(error);
    std::process::exit(i32::from(STARTUP_CONFIG_ERROR_EXIT_CODE));
}

/// Reads and strictly parses a hand-written file under `assets/`: unknown and missing keys are errors.
pub(crate) fn load_bundled_settings<T: serde::de::DeserializeOwned>(rel: &str) -> eyre::Result<T> {
    let path = crate::app::paths::valid_asset_dir().join(rel);
    let contents =
        std::fs::read_to_string(&path).map_err(|error| eyre::eyre!("{}: cannot read: {error}", path.display()))?;
    uocf::utils::config_toml::parse_strict(&path.display().to_string(), &contents)
}

/// Reads a user-side settings file: the bundled default under `assets/` (hand-written, strict), then the cache
/// copy the app writes, if any. The cache copy is lenient: keys it lacks keep the bundled values, unknown keys are
/// dropped and keys with a value this build rejects take the bundled value, each with a warning; the app rewrites it
/// complete on its next save. A cache copy that cannot be read at all is replaced by the bundled values, with a
/// warning.
pub(crate) fn load_user_settings<T>(rel: &str) -> eyre::Result<T>
where
    T: Serialize + serde::de::DeserializeOwned,
{
    load_user_settings_migrated(rel, |_| None)
}

/// [`load_user_settings`], with `migrate` run first on the text of the cache copy: it returns the migrated text, or
/// `None` to read the text as it is.
fn load_user_settings_migrated<T>(rel: &str, migrate: impl FnOnce(&str) -> Option<String>) -> eyre::Result<T>
where
    T: Serialize + serde::de::DeserializeOwned,
{
    let bundled: T = load_bundled_settings(rel)?;
    let cache_path = crate::app::paths::valid_cache_dir().join(rel);
    let Ok(contents) = std::fs::read_to_string(&cache_path) else {
        return Ok(bundled);
    };
    let contents = migrate(&contents).unwrap_or(contents);
    match uocf::utils::config_toml::parse_app_state(&cache_path.display().to_string(), &contents, &bundled) {
        Ok(load) => {
            for warning in &load.warnings {
                console_logger::one(LogSev::Warn, LogAbout::Settings, warning);
            }
            Ok(load.value)
        }
        Err(error) => {
            console_logger::one(
                LogSev::Warn,
                LogAbout::Settings,
                &format!("{error:#}; using the bundled settings, the file is rewritten on the next save"),
            );
            Ok(bundled)
        }
    }
}

/// Core settings file contains top-level core and logging sections.
#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct CoreFile {
    core: SectCore,
    logging: SectLogging,
}

/// Graphics settings live in a `[graphics]` table, as `save_graphics_settings` writes them.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct GraphicsFile {
    graphics: SectGraphics,
}

/// The `[graphics]` table of graphics.toml and its "Gumps and paperdoll" key.
const GRAPHICS_TABLE: &str = "graphics";
const GUMPS_AND_PAPERDOLL_KEY: &str = "gumps_and_paperdoll";

/// A cached graphics.toml written before the "Gumps and paperdoll" preference, when the shader preset picked the gumps
/// and paperdoll: the Classic preset the Classic client's, every other preset the Enhanced client's. Sets the
/// preference to what `saved_preset`, the preset saved as selected, drew, so the gumps stay as they were.
///
/// Returns the migrated text and the choice, or `None` when the file has the key, has no `[graphics]` table or is not
/// valid TOML (the lenient load reports that).
fn migrate_cached_gumps_and_paperdoll(contents: &str, saved_preset: &str) -> Option<(String, GumpClient)> {
    let mut table: toml::Table = toml::from_str(contents).ok()?;
    let graphics = table.get_mut(GRAPHICS_TABLE)?.as_table_mut()?;
    if graphics.contains_key(GUMPS_AND_PAPERDOLL_KEY) {
        return None;
    }
    let client = gumps_and_paperdoll_of_preset(saved_preset);
    graphics.insert(GUMPS_AND_PAPERDOLL_KEY.to_string(), toml::Value::try_from(client).ok()?);
    Some((toml::to_string(&table).ok()?, client))
}

/// Without a cached graphics.toml, the gumps and paperdoll `saved_preset` drew before the "Gumps and paperdoll"
/// preference, when they differ from the bundled Classic ones: the Enhanced client's for a saved preset other than
/// Classic's. `None` for a Classic preset, or when no preset was saved (a fresh install).
fn gumps_and_paperdoll_without_a_cache_copy(saved_preset: Option<&str>) -> Option<GumpClient> {
    let client = gumps_and_paperdoll_of_preset(saved_preset?);
    (client != GumpClient::Classic).then_some(client)
}

/// The gumps and paperdoll a shader preset drew when the preset picked them: the Classic client's for the Classic
/// presets, the Enhanced client's for every other.
fn gumps_and_paperdoll_of_preset(preset: &str) -> GumpClient {
    if preset.split('.').next() == Some(crate::settings::shader_presets::CLASSIC_PRESET_GROUP) {
        GumpClient::Classic
    } else {
        GumpClient::Enhanced
    }
}

/// The keys of world_rendering.toml that choose how the effects are drawn, now and in older files.
const EFFECT_DISPLAY_KEY: &str = "effect_display";
const EFFECT_ITEMS_AS_SPRITES_KEY: &str = "effect_items_as_sprites";

/// A cached world_rendering.toml written when one checkbox chose between sprites and particle effects: `effect_display`
/// takes its place, with frames for the sprites.
///
/// Returns the migrated text, or `None` when the file has the new key, lacks the old one, has no bool in it or is not
/// valid TOML (the lenient load reports the last two).
fn migrate_cached_effect_display(contents: &str) -> Option<String> {
    let mut table: toml::Table = toml::from_str(contents).ok()?;
    if table.contains_key(EFFECT_DISPLAY_KEY) {
        return None;
    }
    let as_sprites = table.get(EFFECT_ITEMS_AS_SPRITES_KEY)?.as_bool()?;
    table.remove(EFFECT_ITEMS_AS_SPRITES_KEY);
    let display = if as_sprites { EffectDisplay::Frames } else { EffectDisplay::Particles };
    table.insert(EFFECT_DISPLAY_KEY.to_string(), toml::Value::try_from(display).ok()?);
    toml::to_string(&table).ok()
}

/// The bundled settings alone, without any cache copy: a complete `Settings` for tests.
#[cfg(test)]
pub(crate) fn bundled_settings() -> Settings {
    fn bundled<T: serde::de::DeserializeOwned>(rel: &str) -> T {
        load_bundled_settings(rel).unwrap_or_else(|error| panic!("{error:#}"))
    }
    let core_data: CoreFile = bundled(CORE_CONFIG_FILE);
    Settings {
        core: core_data.core,
        graphics: bundled::<GraphicsFile>(GRAPHICS_CONFIG_FILE).graphics,
        runtime_assets: bundled(RUNTIME_ASSETS_CONFIG_FILE),
        app: bundled(USER_PREFERENCES_CONFIG_FILE),
        session_state: bundled(SESSION_STATE_CONFIG_FILE),
        logging: core_data.logging,
        keybindings: bundled(KEYBINDINGS_CONFIG_FILE),
        world_rendering: bundled(WORLD_RENDERING_CONFIG_FILE),
    }
}

pub fn load_from_files() -> eyre::Result<Settings> {
    // Every file: the bundled default under assets/, then the cache copy the app saved, if any.
    let core_data: CoreFile = load_user_settings(CORE_CONFIG_FILE)?;
    let runtime_assets: SectRuntimeAssets = load_user_settings(RUNTIME_ASSETS_CONFIG_FILE)?;
    // User preferences file contains SectApp fields directly at top level.
    let user_app: SectApp = load_user_settings(USER_PREFERENCES_CONFIG_FILE)?;
    let session_state: SectSessionState = load_user_settings(SESSION_STATE_CONFIG_FILE)?;
    // Gumps and paperdoll the saved shader preset drew before they were a preference of their own.
    let saved_preset = crate::settings::shader_presets::saved_preset_key();
    let graphics_cached = crate::app::paths::valid_cache_dir().join(GRAPHICS_CONFIG_FILE).is_file();
    let mut kept_gumps = None;
    let mut graphics = load_user_settings_migrated::<GraphicsFile>(GRAPHICS_CONFIG_FILE, |contents| {
        let (migrated, client) = migrate_cached_gumps_and_paperdoll(contents, saved_preset.as_deref()?)?;
        kept_gumps = Some(client);
        Some(migrated)
    })?
    .graphics;
    if !graphics_cached && let Some(client) = gumps_and_paperdoll_without_a_cache_copy(saved_preset.as_deref()) {
        graphics.gumps_and_paperdoll = client;
        kept_gumps = Some(client);
    }
    if let (Some(client), Some(saved_preset)) = (kept_gumps, &saved_preset) {
        console_logger::one(
            LogSev::Warn,
            LogAbout::Settings,
            &format!(
                "{GRAPHICS_CONFIG_FILE}: the saved shader preset `{saved_preset}` drew the gumps and paperdoll; they are \
                 the \"Gumps and paperdoll\" preference now, set to {} to keep them",
                client.label()
            ),
        );
    }
    let keybindings: SectKeybindings = load_user_settings(KEYBINDINGS_CONFIG_FILE)?;
    let world_rendering: SectWorldRendering =
        load_user_settings_migrated(WORLD_RENDERING_CONFIG_FILE, migrate_cached_effect_display)?;

    let settings = Settings {
        core: core_data.core,
        graphics,
        runtime_assets,
        app: user_app,
        session_state,
        logging: core_data.logging,
        keybindings,
        world_rendering,
    };
    // Written at once, so the migration runs and is logged a single time.
    if kept_gumps.is_some() {
        save_graphics_settings(&settings);
    }
    Ok(settings)
}

pub fn apply_logging_settings(logging: &SectLogging) {
    let mut filters = Vec::new();
    for f in &logging.filters {
        filters.push(console_logger::LogFilter {
            sev: f.sev.clone(),
            about: f.about.clone(),
            suppress: f.suppress,
        });
    }

    console_logger::set_log_settings(console_logger::LogSettings {
        min_severity: Some(logging.min_severity.clone()),
        filters,
    });
}

/// Writes `contents` to `path` of the cache dir whole or not at all (`write_atomically`), with the folders it needs.
fn write_cache_file(path: &std::path::Path, contents: &str) -> eyre::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    crate::app::paths::write_atomically(path, contents.as_bytes())
}

/// Writes `value` to the settings file `rel` of the cache dir, never the read-only asset tree. Returns whether it was
/// written; a failure is logged.
fn save_settings_file<T: Serialize>(rel: &str, value: &T) -> bool {
    let path = crate::app::paths::valid_cache_dir().join(rel);
    let saved = toml::to_string_pretty(value)
        .map_err(eyre::Report::from)
        .and_then(|contents| write_cache_file(&path, &contents));
    match &saved {
        Ok(()) => console_logger::one(LogSev::Info, LogAbout::Settings, &format!("Saved {rel}")),
        Err(error) => console_logger::one(LogSev::Error, LogAbout::Settings, &format!("Failed to save {rel}: {error:#}")),
    }
    saved.is_ok()
}

pub fn save_app_settings(settings: &Settings) -> bool {
    save_settings_file(USER_PREFERENCES_CONFIG_FILE, &settings.app)
}

pub fn save_session_state_settings(settings: &Settings) -> bool {
    save_settings_file(SESSION_STATE_CONFIG_FILE, &settings.session_state)
}

/// What the cache copy of the settings file `rel` should hold. There is none while the settings equal the bundled
/// file, so later edits of that file keep taking effect until the app has something of its own to keep.
fn cache_copy_contents<T>(rel: &str, value: &T) -> eyre::Result<Option<String>>
where
    T: Serialize + serde::de::DeserializeOwned + PartialEq,
{
    if *value == load_bundled_settings::<T>(rel)? {
        return Ok(None);
    }
    Ok(Some(toml::to_string_pretty(value)?))
}

/// Writes or removes the cache copy of the settings file `rel`. The bundled file under `assets/` is never written.
/// Returns whether the cache holds what it should; a failure is logged.
fn save_cache_copy<T>(rel: &str, value: &T) -> bool
where
    T: Serialize + serde::de::DeserializeOwned + PartialEq,
{
    let path = crate::app::paths::valid_cache_dir().join(rel);
    let saved = cache_copy_contents(rel, value).and_then(|contents| {
        let Some(contents) = contents else {
            return match std::fs::remove_file(&path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
                _ => Ok(false),
            };
        };
        write_cache_file(&path, &contents)?;
        Ok(true)
    });
    match &saved {
        Ok(true) => console_logger::one(LogSev::Info, LogAbout::Settings, &format!("Saved {rel}")),
        Ok(false) => {}
        Err(error) => {
            console_logger::one(LogSev::Error, LogAbout::Settings, &format!("Failed to save {rel}: {error:#}"));
        }
    }
    saved.is_ok()
}

pub fn save_keybindings(settings: &Settings) -> bool {
    save_cache_copy(KEYBINDINGS_CONFIG_FILE, &settings.keybindings)
}

pub fn save_graphics_settings(settings: &Settings) -> bool {
    save_settings_file(GRAPHICS_CONFIG_FILE, &GraphicsFile { graphics: settings.graphics.clone() })
}

pub fn save_core_settings(settings: &Settings) -> bool {
    let core = CoreFile { core: settings.core.clone(), logging: settings.logging.clone() };
    save_cache_copy(CORE_CONFIG_FILE, &core)
}

pub fn save_world_rendering_settings(settings: &Settings) -> bool {
    save_cache_copy(WORLD_RENDERING_CONFIG_FILE, &settings.world_rendering)
}

pub fn save_runtime_assets_settings(settings: &Settings) -> bool {
    save_cache_copy(RUNTIME_ASSETS_CONFIG_FILE, &settings.runtime_assets)
}

/// How long a settings file's settings have to stay unchanged before it is saved.
const SETTINGS_SAVE_DEBOUNCE: Duration = Duration::from_secs(1);
/// The longest a changed settings file waits while its settings keep changing, as the session state does at every step
/// of a walk.
const SETTINGS_SAVE_MAX_WAIT: Duration = Duration::from_secs(10);
/// How long after a failed write the file is written again.
const SETTINGS_SAVE_RETRY: Duration = Duration::from_secs(30);

/// The settings, as the files hold them.
#[derive(Clone, PartialEq)]
struct SettingsSaveSnapshot {
    app: SectApp,
    session_state: SectSessionState,
    graphics: SectGraphics,
    keybindings: SectKeybindings,
    core: SectCore,
    logging: SectLogging,
    runtime_assets: SectRuntimeAssets,
    world_rendering: SectWorldRendering,
}

/// The settings files, each saved on its own (`sys_debounced_save`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingsFile {
    App,
    SessionState,
    Graphics,
    Keybindings,
    /// The core settings and the logging, in one file.
    Core,
    RuntimeAssets,
    WorldRendering,
}

impl SettingsFile {
    const ALL: [Self; 7] = [
        Self::App,
        Self::SessionState,
        Self::Graphics,
        Self::Keybindings,
        Self::Core,
        Self::RuntimeAssets,
        Self::WorldRendering,
    ];

    /// Writes the file of `settings`; returns whether it was written.
    fn save(self, settings: &Settings) -> bool {
        match self {
            Self::App => save_app_settings(settings),
            Self::SessionState => save_session_state_settings(settings),
            Self::Graphics => save_graphics_settings(settings),
            Self::Keybindings => save_keybindings(settings),
            Self::Core => save_core_settings(settings),
            Self::RuntimeAssets => save_runtime_assets_settings(settings),
            Self::WorldRendering => save_world_rendering_settings(settings),
        }
    }
}

impl SettingsSaveSnapshot {
    fn from_settings(settings: &Settings) -> Self {
        Self {
            app: settings.app.clone(),
            session_state: settings.session_state.clone(),
            graphics: settings.graphics.clone(),
            keybindings: settings.keybindings.clone(),
            core: settings.core.clone(),
            logging: settings.logging.clone(),
            runtime_assets: settings.runtime_assets.clone(),
            world_rendering: settings.world_rendering.clone(),
        }
    }

    /// Whether the two differ in what `file` holds.
    fn differs(&self, other: &Self, file: SettingsFile) -> bool {
        match file {
            SettingsFile::App => self.app != other.app,
            SettingsFile::SessionState => self.session_state != other.session_state,
            SettingsFile::Graphics => self.graphics != other.graphics,
            SettingsFile::Keybindings => self.keybindings != other.keybindings,
            SettingsFile::Core => self.core != other.core || self.logging != other.logging,
            SettingsFile::RuntimeAssets => self.runtime_assets != other.runtime_assets,
            SettingsFile::WorldRendering => self.world_rendering != other.world_rendering,
        }
    }

    /// Takes what `file` holds from `other`.
    fn take(&mut self, other: &Self, file: SettingsFile) {
        match file {
            SettingsFile::App => self.app = other.app.clone(),
            SettingsFile::SessionState => self.session_state = other.session_state.clone(),
            SettingsFile::Graphics => self.graphics = other.graphics.clone(),
            SettingsFile::Keybindings => self.keybindings = other.keybindings.clone(),
            SettingsFile::Core => {
                self.core = other.core.clone();
                self.logging = other.logging.clone();
            }
            SettingsFile::RuntimeAssets => self.runtime_assets = other.runtime_assets.clone(),
            SettingsFile::WorldRendering => self.world_rendering = other.world_rendering.clone(),
        }
    }
}

/// A settings file whose settings differ from those saved: when they first and last changed, and when a write that
/// failed is tried again.
#[derive(Clone, Copy)]
struct PendingSave {
    first_change: Duration,
    last_change: Duration,
    retry_at: Option<Duration>,
}

impl PendingSave {
    fn due(&self, now: Duration) -> bool {
        match self.retry_at {
            Some(retry_at) => now >= retry_at,
            None => now >= self.last_change + SETTINGS_SAVE_DEBOUNCE || now >= self.first_change + SETTINGS_SAVE_MAX_WAIT,
        }
    }
}

/// What `sys_debounced_save` keeps from run to run.
#[derive(Default)]
struct SettingsSaveState {
    /// The settings as the files hold them.
    saved: Option<SettingsSaveSnapshot>,
    /// The settings at the previous run, which tell a change.
    previous: Option<SettingsSaveSnapshot>,
    /// The files whose settings differ from `saved`, in the order of `SettingsFile::ALL`.
    pending: [Option<PendingSave>; SettingsFile::ALL.len()],
}

impl SettingsSaveState {
    /// Takes the settings `current` at `now` and writes the files due through `save`, which returns whether it wrote
    /// the file: one not written is tried again after `SETTINGS_SAVE_RETRY`.
    fn update(&mut self, current: SettingsSaveSnapshot, now: Duration, mut save: impl FnMut(SettingsFile) -> bool) {
        let Self { saved, previous, pending } = self;
        let saved = saved.get_or_insert_with(|| current.clone());
        for (file, pending) in SettingsFile::ALL.into_iter().zip(pending.iter_mut()) {
            if !current.differs(saved, file) {
                *pending = None;
                continue;
            }
            let changed = previous.as_ref().is_none_or(|previous| current.differs(previous, file));
            let waiting = pending.get_or_insert_with(|| {
                let severity = if file == SettingsFile::SessionState { LogSev::DebugVerbose } else { LogSev::Debug };
                console_logger::one(severity, LogAbout::Settings, &format!("{file:?} settings changed"));
                PendingSave { first_change: now, last_change: now, retry_at: None }
            });
            if changed {
                waiting.last_change = now;
            }
            if !waiting.due(now) {
                continue;
            }
            if save(file) {
                saved.take(&current, file);
                *pending = None;
            } else {
                waiting.retry_at = Some(now + SETTINGS_SAVE_RETRY);
            }
        }
        *previous = Some(current);
    }
}

pub struct SettingsPlugin {
    pub registered_by: &'static str,
}
impl_tracked_plugin!(SettingsPlugin);
impl Plugin for SettingsPlugin {
    fn build(&self, app: &mut App) {
        log_plugin_build(self);
        app.add_message::<ToggleWireframe>()
            .add_systems(PreStartup, sys_startup_load_file)
            .add_systems(Startup, sys_apply)
            .add_systems(FixedUpdate, sys_evlisten_switch_wireframe)
            // Export mode overrides the settings in memory and must never save them.
            .add_systems(
                FixedUpdate,
                sys_sync_resources_to_settings
                    .before(sys_debounced_save)
                    .run_if(not(resource_exists::<ExportJob>)),
            )
            .add_systems(FixedUpdate, sys_debounced_save.run_if(not(resource_exists::<ExportJob>)));
        add_exit_save(app, sys_flush_settings_on_exit);
    }
}

/// Runs `save` as the app closes, but not in export mode, which never saves its settings.
///
/// Closing the window raises `AppExit` in `Last`, and no update follows it: `OnAppExitSystems` comes after that, where
/// a system without an order could run before it and never save.
pub fn add_exit_save<M>(app: &mut App, save: impl IntoScheduleConfigs<ScheduleSystem, M>) {
    app.add_systems(
        Last,
        save.in_set(OnAppExitSystems)
            .run_if(on_message::<AppExit>)
            .run_if(not(resource_exists::<ExportJob>)),
    );
}

/// Syncs runtime resources back to Settings so they can be persisted by sys_debounced_save.
/// Writes through `bypass_change_detection` and flags `Settings` changed only when a value differs: a mutable
/// dereference alone would flag it every tick and run every `resource_changed::<Settings>` system each frame.
fn sys_sync_resources_to_settings(
    zoom: Res<RenderZoom>,
    mut settings: ResMut<Settings>,
    windows: Query<&Window>,
    player_q: Query<&Player>,
) {
    let changed = sync_runtime_resources_to_settings(
        settings.bypass_change_detection(),
        Some(zoom.0),
        first_window_size(&windows),
        first_player_position(&player_q),
    );
    if changed {
        settings.set_changed();
    }
}

fn sys_flush_settings_on_exit(
    zoom: Option<Res<RenderZoom>>,
    mut settings: ResMut<Settings>,
    windows: Query<&Window>,
    player_q: Query<&Player>,
) {
    sync_runtime_resources_to_settings(
        &mut settings,
        zoom.as_ref().map(|zoom| zoom.0),
        first_window_size(&windows),
        first_player_position(&player_q),
    );

    for file in SettingsFile::ALL {
        file.save(&settings);
    }
}

fn first_window_size(windows: &Query<&Window>) -> Option<(f32, f32)> {
    windows
        .iter()
        .next()
        .map(|window| (window.resolution.width(), window.resolution.height()))
}

fn first_player_position(player_q: &Query<&Player>) -> Option<UOVec4> {
    player_q.iter().next().and_then(|player| player.current_pos)
}

/// Returns whether any value changed, so the caller can flag `Settings` changed only then.
fn sync_runtime_resources_to_settings(
    settings: &mut Settings,
    zoom: Option<f32>,
    window_size: Option<(f32, f32)>,
    player_pos: Option<UOVec4>,
) -> bool {
    let mut changed = false;
    if let Some(zoom) = zoom {
        if (settings.session_state.window.zoom - zoom).abs() > 0.001 {
            settings.session_state.window.zoom = zoom;
            changed = true;
        }
    }

    if let Some((width, height)) = window_size {
        if (settings.session_state.window.width - width).abs() > 1.0 {
            settings.session_state.window.width = width;
            changed = true;
        }
        if (settings.session_state.window.height - height).abs() > 1.0 {
            settings.session_state.window.height = height;
            changed = true;
        }
    }

    if let Some(pos) = player_pos {
        if settings.session_state.world.last_p != pos {
            settings.session_state.world.last_p = pos;
            changed = true;
        }
    }
    changed
}

fn sys_startup_load_file(mut commands: Commands, export_job: Option<Res<ExportJob>>) {
    let mut data = load_from_files().unwrap_or_else(|error| exit_on_startup_config_error(&error));
    if let Some(job) = export_job {
        crate::export::apply_settings_overrides(&mut data, &job);
    }

    // Initialize logger settings
    apply_logging_settings(&data.logging);
    // Ensure plugin log toggles follow configured settings
    set_plugin_log_toggles(
        data.logging.emit_flat_plugin_build,
        data.logging.emit_tree_plugin_build,
    );

    commands.insert_resource(data);
    console_logger::one(
        LogSev::Info,
        LogAbout::Startup,
        "Loaded settings file for global access.",
    );
}

fn sys_apply(
    settings_res: Res<Settings>,
    mut windows_q: Query<&mut Window>,
    mut zoom_res: ResMut<RenderZoom>,
    mut wireframe_config: ResMut<WireframeConfig>,
) {
    let mut w = windows_q.single_mut().unwrap();
    w.resolution = WindowResolution::new(
        settings_res.session_state.window.width as u32,
        settings_res.session_state.window.height as u32,
    );

    zoom_res.write_val(settings_res.session_state.window.zoom);

    if wireframe_config.global != settings_res.app.debug.map_render_wireframe {
        wireframe_config.global = settings_res.app.debug.map_render_wireframe;
    }
}

// ----

fn sys_evlisten_switch_wireframe(
    mut events: MessageReader<ToggleWireframe>,
    mut config: ResMut<WireframeConfig>,
    mut settings: ResMut<Settings>,
) {
    log_system_add_update::<SettingsPlugin>(fname!());
    for _ in events.read() {
        // This disables global wireframe for all meshes immediately
        config.global = !config.global;
        settings.app.debug.map_render_wireframe = config.global;
    }
}

/// Saves each settings file once its settings have stayed unchanged for `SETTINGS_SAVE_DEBOUNCE`, or kept changing for
/// `SETTINGS_SAVE_MAX_WAIT`, apart from the others: the session state changing at every step of a walk delays no other
/// file. A write that failed is tried again after `SETTINGS_SAVE_RETRY`.
fn sys_debounced_save(time: Res<Time>, settings: Res<Settings>, mut state: Local<SettingsSaveState>) {
    if settings.is_added() {
        *state = SettingsSaveState::default();
    }
    state.update(SettingsSaveSnapshot::from_settings(&settings), time.elapsed(), |file| file.save(&settings));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the debounced save of `SettingsSaveState::update` writes over `runs` runs `STEP` apart, the settings
    /// changed before each run by `change`, the writes failing while `fails` says so: each file with the time of each
    /// write tried.
    fn saves_over(runs: u32, mut change: impl FnMut(u32, &mut Settings), fails: impl Fn(SettingsFile, Duration) -> bool)
        -> Vec<(SettingsFile, Duration)> {
        let mut settings = bundled_settings();
        let mut state = SettingsSaveState::default();
        let mut tried = Vec::new();
        for run in 0..runs {
            change(run, &mut settings);
            let now = STEP * run;
            state.update(SettingsSaveSnapshot::from_settings(&settings), now, |file| {
                tried.push((file, now));
                !fails(file, now)
            });
        }
        tried
    }

    /// The runs of the settings save in the tests: FixedUpdate's default rate.
    const STEP: Duration = Duration::from_micros(15_625);

    /// A walk changing the session state at every run delays no other file: an option changed once is saved a
    /// debounce later, the session state at the longest wait, while it still changes.
    #[test]
    fn walking_does_not_delay_saving_another_settings_file() {
        const OPTION_RUN: u32 = 10;
        let runs = (SETTINGS_SAVE_MAX_WAIT.as_micros() / STEP.as_micros()) as u32 + OPTION_RUN;
        let tried = saves_over(runs, |run, settings| {
            settings.session_state.world.last_p.x = run as u16;
            if run == OPTION_RUN {
                settings.graphics.vsync = !settings.graphics.vsync;
            }
        }, |_, _| false);
        let first = |file| tried.iter().find(|(tried, _)| *tried == file).map(|(_, at)| *at);
        let graphics = first(SettingsFile::Graphics).expect("the option saved");
        assert!(graphics >= STEP * OPTION_RUN + SETTINGS_SAVE_DEBOUNCE && graphics < STEP * OPTION_RUN
            + SETTINGS_SAVE_DEBOUNCE + STEP, "{graphics:?}");
        let session = first(SettingsFile::SessionState).expect("the session state saved while it changes");
        assert!(session >= STEP + SETTINGS_SAVE_MAX_WAIT && session < STEP * 2 + SETTINGS_SAVE_MAX_WAIT, "{session:?}");
        assert_eq!(tried.len(), 2, "{tried:?}");
    }

    /// A write that fails is tried again after `SETTINGS_SAVE_RETRY`, with no other change, until it is written; a
    /// file written is not written again.
    #[test]
    fn a_failed_settings_write_is_tried_again() {
        const FAILED_WRITES: u32 = 2;
        let runs = ((STEP + SETTINGS_SAVE_DEBOUNCE + SETTINGS_SAVE_RETRY * (FAILED_WRITES + 1)).as_micros()
            / STEP.as_micros()) as u32;
        // The first run takes the settings as saved: the change comes after it.
        let recovered = STEP + SETTINGS_SAVE_DEBOUNCE + SETTINGS_SAVE_RETRY * FAILED_WRITES;
        let tried = saves_over(runs, |run, settings| if run == 1 { settings.graphics.vsync = !settings.graphics.vsync },
            |_, at| at < recovered);
        assert_eq!(tried.len(), FAILED_WRITES as usize + 1, "{tried:?}");
        assert!(tried.iter().all(|(file, _)| *file == SettingsFile::Graphics));
        for pair in tried.windows(2) {
            let gap = pair[1].1 - pair[0].1;
            assert!(gap >= SETTINGS_SAVE_RETRY && gap < SETTINGS_SAVE_RETRY + STEP, "{tried:?}");
        }
    }

    /// A file is written whole or left as it was, by way of a temporary file that does not remain.
    #[test]
    fn settings_files_are_replaced_whole() {
        let directory = std::env::temp_dir().join(format!("dynamapper-settings-write-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("graphics.toml");
        std::fs::write(&path, "old").unwrap();
        crate::app::paths::write_atomically(&path, b"new").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        // A write into a folder that is not there fails and leaves nothing.
        let missing = directory.join("missing").join("graphics.toml");
        assert!(crate::app::paths::write_atomically(&missing, b"new").is_err());
        let names: Vec<_> = std::fs::read_dir(&directory).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        assert_eq!(names, ["graphics.toml"]);
        std::fs::remove_dir_all(&directory).unwrap();
    }
    use uocf::utils::config_toml::{parse_app_state, parse_strict};
    use crate::world::caves::{CaveSurroundings, CaveView};
    use crate::render::mobiles::in_between::MobileInBetweenFrames;
    use crate::world::mobile_motion::MobileStop;
    use crate::render::mobiles::pace::MobileWalkPace;

    const BUNDLED_GRAPHICS: &str = include_str!("../assets/settings/graphics.toml");
    const BUNDLED_USER_PREFERENCES: &str = include_str!("../assets/settings/user_preferences.toml");
    const BUNDLED_WORLD_RENDERING: &str = include_str!("../assets/settings/world_rendering.toml");
    const BUNDLED_CORE: &str = include_str!("../assets/settings/core.toml");

    fn parse_graphics_settings(contents: &str) -> SectGraphics {
        parse_strict::<GraphicsFile>(GRAPHICS_CONFIG_FILE, contents).unwrap_or_else(|error| panic!("{error}")).graphics
    }

    #[test]
    fn settings_files_load() {
        let settings = load_from_files().unwrap_or_else(|error| panic!("{error:#}"));

        assert!(!settings.logging.filters.is_empty());
        assert!(settings.app.window.ui_scale > 0.0);
    }

    /// The update that closes the last window is the app's last one, so the saves must run in it.
    #[test]
    fn exit_saves_run_in_the_update_that_closes_the_app() {
        #[derive(Resource, Default)]
        struct Saves(u32);

        let mut app = App::new();
        app.add_plugins(bevy::window::WindowPlugin::default()).init_resource::<Saves>();
        add_exit_save(&mut app, |mut saves: ResMut<Saves>| saves.0 += 1);
        app.update();
        assert_eq!(app.world().resource::<Saves>().0, 0);

        let window = app.world_mut().query_filtered::<Entity, With<Window>>().single(app.world()).unwrap();
        app.world_mut().despawn(window);
        app.update();
        assert!(app.should_exit().is_some());
        assert_eq!(app.world().resource::<Saves>().0, 1);
    }

    /// A teleport to another map is saved with the session's position, its map included, which the next launch
    /// starts on (`sys_setup_uo_data`, the player's spawn).
    #[test]
    fn a_position_on_another_map_is_saved_with_its_map() {
        let mut settings = load_from_files().unwrap_or_else(|error| panic!("{error:#}"));
        let start = settings.session_state.world.last_p;
        let elsewhere = UOVec4::new(start.x, start.y, start.z, if start.m == 0 { 3 } else { 0 });
        assert!(sync_runtime_resources_to_settings(&mut settings, None, None, Some(elsewhere)));
        assert!(!sync_runtime_resources_to_settings(&mut settings, None, None, Some(elsewhere)));
        let saved = toml::to_string_pretty(&settings.session_state).unwrap();
        let read: SectSessionState = parse_strict(SESSION_STATE_CONFIG_FILE, &saved).unwrap_or_else(|error| panic!("{error}"));
        let saved_p = read.world.last_p;
        assert_eq!((saved_p.x, saved_p.y, saved_p.z, saved_p.m), (elsewhere.x, elsewhere.y, elsewhere.z, elsewhere.m));
    }

    /// The scene folder last loaded is saved with the session and reads back from the cache copy; a session without
    /// one writes no key.
    #[test]
    fn the_scene_folder_is_saved_with_the_session() {
        let bundled: SectSessionState = load_bundled_settings(SESSION_STATE_CONFIG_FILE).unwrap();
        assert_eq!(bundled.scene_folder, None);
        assert!(!toml::to_string_pretty(&bundled).unwrap().contains("scene_folder"));
        let folder = std::path::PathBuf::from("/scenes/bank");
        let session = SectSessionState { scene_folder: Some(folder.clone()), ..bundled.clone() };
        let saved = toml::to_string_pretty(&session).unwrap();
        let load = parse_app_state(SESSION_STATE_CONFIG_FILE, &saved, &bundled).expect("lenient load");
        assert_eq!(load.value.scene_folder, Some(folder));
        assert!(load.warnings.is_empty(), "{:?}", load.warnings);
    }

    #[test]
    fn only_settings_that_differ_from_the_bundled_file_get_a_cache_copy() {
        fn unchanged<T>(rel: &str)
        where
            T: Serialize + serde::de::DeserializeOwned + PartialEq,
        {
            let bundled = load_bundled_settings::<T>(rel).unwrap_or_else(|error| panic!("{error:#}"));
            assert!(cache_copy_contents(rel, &bundled).unwrap().is_none(), "{rel}");
        }
        unchanged::<CoreFile>(CORE_CONFIG_FILE);
        unchanged::<SectRuntimeAssets>(RUNTIME_ASSETS_CONFIG_FILE);
        unchanged::<SectKeybindings>(KEYBINDINGS_CONFIG_FILE);
        unchanged::<SectWorldRendering>(WORLD_RENDERING_CONFIG_FILE);

        const CHANGED_PATH: &str = "elsewhere/";
        let mut runtime: SectRuntimeAssets = load_bundled_settings(RUNTIME_ASSETS_CONFIG_FILE).unwrap();
        runtime.udd_path = CHANGED_PATH.to_string();
        let contents = cache_copy_contents(RUNTIME_ASSETS_CONFIG_FILE, &runtime).unwrap().expect("a cache copy");
        let saved: SectRuntimeAssets = toml::from_str(&contents).unwrap();
        assert_eq!(saved.udd_path, CHANGED_PATH);
    }

    #[test]
    fn bundled_settings_files_parse_strictly() {
        fn check<T: serde::de::DeserializeOwned>(rel: &str) {
            load_bundled_settings::<T>(rel).unwrap_or_else(|error| panic!("{error:#}"));
        }
        check::<CoreFile>(CORE_CONFIG_FILE);
        check::<SectRuntimeAssets>(RUNTIME_ASSETS_CONFIG_FILE);
        check::<SectApp>(USER_PREFERENCES_CONFIG_FILE);
        check::<SectSessionState>(SESSION_STATE_CONFIG_FILE);
        check::<GraphicsFile>(GRAPHICS_CONFIG_FILE);
        check::<SectKeybindings>(KEYBINDINGS_CONFIG_FILE);
        check::<SectWorldRendering>(WORLD_RENDERING_CONFIG_FILE);
    }

    #[test]
    fn bundled_graphics_settings_parse() {
        let settings = parse_graphics_settings(BUNDLED_GRAPHICS);

        assert!(!settings.cc_terrain_transitions);
        assert!(settings.ec_terrain_transitions);
        assert_eq!(settings.land_texture_source, LandTextureSource::Ec);
    }

    /// A saved Kingdom Reborn land source reads back. A land source this build does not know (as `kr` is to builds
    /// before it) takes the bundled value alone, with one warning naming the key and the value; the other saved
    /// graphics settings keep their values.
    #[test]
    fn a_saved_kingdom_reborn_land_source_reads_back_and_an_unknown_one_falls_back_alone() {
        let bundled = parse_strict::<GraphicsFile>(GRAPHICS_CONFIG_FILE, BUNDLED_GRAPHICS).expect("bundled graphics");
        let saved = BUNDLED_GRAPHICS.replace("land_texture_source = \"ec\"", "land_texture_source = \"kr\"");
        let load = parse_app_state(GRAPHICS_CONFIG_FILE, &saved, &bundled).expect("lenient load");
        assert_eq!(load.value.graphics.land_texture_source, LandTextureSource::Kr);
        assert!(load.warnings.is_empty(), "{:?}", load.warnings);

        let newer = BUNDLED_GRAPHICS
            .replace("land_texture_source = \"ec\"", "land_texture_source = \"newer\"")
            .replace("art_texture_source = \"ec\"", "art_texture_source = \"cc\"")
            .replace("gumps_and_paperdoll = \"classic\"", "gumps_and_paperdoll = \"enhanced\"")
            .replace("vsync = false", "vsync = true");
        let load = parse_app_state(GRAPHICS_CONFIG_FILE, &newer, &bundled).expect("lenient load");
        let graphics = &load.value.graphics;
        assert_eq!(graphics.land_texture_source, bundled.graphics.land_texture_source);
        assert_eq!(graphics.art_texture_source, ClientTextureSource::Cc);
        assert_eq!(graphics.gumps_and_paperdoll, GumpClient::Enhanced);
        assert!(graphics.vsync);
        assert_eq!(load.warnings.len(), 1, "{:?}", load.warnings);
        let warning = &load.warnings[0];
        assert!(warning.contains("invalid value \"newer\" of key `graphics.land_texture_source`"), "{warning}");
    }

    /// The bundled settings draw the Classic gumps and paperdoll, as the default Classic preset drew them before the
    /// preference; a cache file from before the preference takes them, and Enhanced, once picked, is written and read
    /// back.
    #[test]
    fn gumps_and_paperdoll_are_filled_from_the_bundled_file_and_a_pick_round_trips() {
        let bundled = parse_graphics_settings(BUNDLED_GRAPHICS);
        assert_eq!(bundled.gumps_and_paperdoll, GumpClient::Classic);
        let bundled_file = GraphicsFile { graphics: bundled.clone() };
        let older = BUNDLED_GRAPHICS
            .lines()
            .filter(|line| !line.starts_with("gumps_and_paperdoll"))
            .collect::<Vec<_>>()
            .join("\n");
        let load = parse_app_state("graphics.toml", &older, &bundled_file).expect("lenient load");
        assert_eq!(load.value.graphics.gumps_and_paperdoll, GumpClient::Classic);
        assert_eq!(load.warnings, ["graphics.toml: missing key `graphics.gumps_and_paperdoll` filled from the default"]);

        let mut picked = bundled;
        picked.gumps_and_paperdoll = GumpClient::Enhanced;
        let written = toml::to_string_pretty(&GraphicsFile { graphics: picked }).expect("serialize");
        let load = parse_app_state("graphics.toml", &written, &bundled_file).expect("lenient load");
        assert!(load.warnings.is_empty(), "{:?}", load.warnings);
        assert_eq!(load.value.graphics.gumps_and_paperdoll, GumpClient::Enhanced);
    }

    /// A graphics.toml from before the "Gumps and paperdoll" preference keeps the gumps its saved preset drew: Enhanced
    /// under every preset but Classic's, with or without a cached graphics.toml. A file with the key, migrated or
    /// picked, is left as it is.
    #[test]
    fn a_graphics_file_from_before_the_gumps_preference_keeps_the_saved_presets_gumps() {
        let bundled = parse_strict::<GraphicsFile>(GRAPHICS_CONFIG_FILE, BUNDLED_GRAPHICS).expect("bundled graphics");
        let older = BUNDLED_GRAPHICS
            .lines()
            .filter(|line| !line.starts_with(GUMPS_AND_PAPERDOLL_KEY))
            .collect::<Vec<_>>()
            .join("\n");
        let cases = [
            ("classic.morning", GumpClient::Classic),
            ("enhanced.afternoon", GumpClient::Enhanced),
            ("kr.night", GumpClient::Enhanced),
            ("painterly.cave", GumpClient::Enhanced),
        ];
        for (saved_preset, expected) in cases {
            let (migrated, client) = migrate_cached_gumps_and_paperdoll(&older, saved_preset).expect("migrated");
            assert_eq!(client, expected, "{saved_preset}");
            let load = parse_app_state(GRAPHICS_CONFIG_FILE, &migrated, &bundled).expect("lenient load");
            assert!(load.warnings.is_empty(), "{saved_preset}: {:?}", load.warnings);
            assert_eq!(load.value.graphics.gumps_and_paperdoll, expected, "{saved_preset}");
            // The other saved values stay.
            assert_eq!(load.value.graphics.art_texture_source, bundled.graphics.art_texture_source);
            // Once the key is written, the migration does not run again.
            assert!(migrate_cached_gumps_and_paperdoll(&migrated, "classic.morning").is_none(), "{saved_preset}");
        }
        assert!(migrate_cached_gumps_and_paperdoll(BUNDLED_GRAPHICS, "kr.night").is_none());
        assert!(migrate_cached_gumps_and_paperdoll("not toml = ", "kr.night").is_none());

        // Without a graphics.toml, a saved preset other than Classic's keeps the Enhanced gumps; a Classic one and a
        // fresh install (no saved preset) keep the bundled Classic ones.
        assert_eq!(bundled.graphics.gumps_and_paperdoll, GumpClient::Classic);
        for (saved_preset, expected) in cases {
            let kept = gumps_and_paperdoll_without_a_cache_copy(Some(saved_preset));
            assert_eq!(kept, (expected != GumpClient::Classic).then_some(expected), "{saved_preset}");
        }
        assert!(gumps_and_paperdoll_without_a_cache_copy(None).is_none());
    }

    #[test]
    fn bundled_settings_reject_unknown_keys_with_their_position() {
        let graphics = BUNDLED_GRAPHICS.replace("vsync", "v_sync");
        let error = parse_strict::<GraphicsFile>(GRAPHICS_CONFIG_FILE, &graphics).err().expect("unknown key").to_string();
        assert!(error.starts_with("settings/graphics.toml: TOML parse error at line"), "{error}");
        assert!(error.contains("unknown field `v_sync`, expected one of `reduce_unfocused_fps`, `vsync`"), "{error}");

        let preferences = format!("{BUNDLED_USER_PREFERENCES}\n[debug2]\nmap_render_wireframe = false\n");
        let error = parse_strict::<SectApp>(USER_PREFERENCES_CONFIG_FILE, &preferences)
            .err().expect("unknown table")
            .to_string();
        assert!(error.contains("unknown field `debug2`, expected one of `input`, `window`, `debug`, `performance`"), "{error}");

        let core = BUNDLED_CORE.replace("hide_player", "hide_players");
        let error = parse_strict::<CoreFile>(CORE_CONFIG_FILE, &core).err().expect("unknown key").to_string();
        assert!(error.contains("unknown field `hide_players`, expected one of `start_p`, `hide_player`, `player_body`, `player_mount_body`"), "{error}");
    }

    #[test]
    fn bundled_settings_reject_missing_keys() {
        let error = parse_strict::<SectWorldRendering>(
            WORLD_RENDERING_CONFIG_FILE,
            "enable_statics = true\nanimate_static_items = true\neffect_display = \"frames\"\n\
             effect_frames = \"enhanced\"\nenable_static_lights = true\n",
        )
        .err().expect("missing keys")
        .to_string();
        assert!(error.contains("missing field `enable_static_art_local_lights`"), "{error}");

        let graphics = BUNDLED_GRAPHICS.lines().filter(|line| !line.starts_with("vsync")).collect::<Vec<_>>().join("\n");
        let error = parse_strict::<GraphicsFile>(GRAPHICS_CONFIG_FILE, &graphics).err().expect("missing key").to_string();
        assert!(error.contains("missing field `vsync`"), "{error}");
    }

    #[test]
    fn cached_user_settings_are_filled_from_the_bundled_file_and_rewritten_complete() {
        let bundled: SectApp = parse_strict(USER_PREFERENCES_CONFIG_FILE, BUNDLED_USER_PREFERENCES).expect("bundled");
        // A cache file from another build: one key missing, one key this build does not know.
        let cache = BUNDLED_USER_PREFERENCES
            .lines()
            .filter(|line| !line.starts_with("target_fps"))
            .chain(["retired_key = true"])
            .collect::<Vec<_>>()
            .join("\n")
            .replace("ui_scale = 1.15", "ui_scale = 1.5");
        let load = parse_app_state("user_preferences.toml", &cache, &bundled).expect("lenient load");

        assert_eq!(load.value.window.ui_scale, 1.5);
        assert_eq!(load.value.performance.target_fps, bundled.performance.target_fps);
        assert_eq!(
            load.warnings,
            [
                "user_preferences.toml: missing key `performance.target_fps` filled from the default",
                "user_preferences.toml: unknown key `performance.retired_key` dropped",
            ]
        );

        let rewritten = toml::to_string_pretty(&load.value).expect("serialize");
        let reread: SectApp = parse_strict(USER_PREFERENCES_CONFIG_FILE, &rewritten).expect("rewritten file is complete");
        assert!(reread == load.value);
    }

    /// A NaN never equals itself, so the Options dialog's write-back would flag the settings changed every frame: a
    /// hand-edited cache copy whose `ui_scale` is `nan` loads with the bundled scale.
    #[test]
    fn a_cached_ui_scale_that_is_not_a_number_takes_the_bundled_value() {
        let bundled: SectApp = parse_strict(USER_PREFERENCES_CONFIG_FILE, BUNDLED_USER_PREFERENCES).expect("bundled");
        let cache = BUNDLED_USER_PREFERENCES.replace("ui_scale = 1.15", "ui_scale = nan");
        assert_ne!(cache, BUNDLED_USER_PREFERENCES);
        let load = parse_app_state("user_preferences.toml", &cache, &bundled).expect("lenient load");

        assert!(load.value == bundled);
        assert_eq!(
            load.warnings,
            ["user_preferences.toml: invalid value nan of key `window.ui_scale` reset to the default (a finite number is \
              needed)"]
        );
    }

    /// A cache file from before the gump background takes the bundled one, the window's own; a picked colour is
    /// written and read back.
    #[test]
    fn the_gump_background_is_filled_from_the_bundled_file_and_a_picked_colour_round_trips() {
        let bundled: SectApp = parse_strict(USER_PREFERENCES_CONFIG_FILE, BUNDLED_USER_PREFERENCES).expect("bundled");
        assert_eq!(bundled.window.gump_background, ImageBackground::ViewerDefault);
        let older = BUNDLED_USER_PREFERENCES
            .lines()
            .filter(|line| !line.starts_with("gump_background"))
            .collect::<Vec<_>>()
            .join("\n");
        let load = parse_app_state("user_preferences.toml", &older, &bundled).expect("lenient load");
        assert_eq!(load.value.window.gump_background, ImageBackground::ViewerDefault);
        assert_eq!(load.warnings, ["user_preferences.toml: missing key `window.gump_background` filled from the default"]);

        let mut picked = bundled.clone();
        picked.window.gump_background =
            ImageBackground::Color(crate::ui::dialogs::image_background::MAGENTA_BACKGROUND);
        let written = toml::to_string_pretty(&picked).expect("serialize");
        let load = parse_app_state("user_preferences.toml", &written, &bundled).expect("lenient load");
        assert!(load.warnings.is_empty(), "{:?}", load.warnings);
        assert_eq!(load.value.window.gump_background, picked.window.gump_background);
    }

    /// The bundled settings draw the 3D paperdoll with Enhanced gumps and paperdoll; a cache file from before the
    /// setting takes it, and the gump paperdoll, once picked, is written and read back.
    #[test]
    fn the_enhanced_paperdoll_is_filled_from_the_bundled_file_and_a_pick_round_trips() {
        let bundled: SectApp = parse_strict(USER_PREFERENCES_CONFIG_FILE, BUNDLED_USER_PREFERENCES).expect("bundled");
        assert_eq!(bundled.window.enhanced_paperdoll, EnhancedPaperdoll::Frames);
        let older = BUNDLED_USER_PREFERENCES
            .lines()
            .filter(|line| !line.starts_with("enhanced_paperdoll"))
            .collect::<Vec<_>>()
            .join("\n");
        let load = parse_app_state("user_preferences.toml", &older, &bundled).expect("lenient load");
        assert_eq!(load.value.window.enhanced_paperdoll, EnhancedPaperdoll::Frames);
        assert_eq!(
            load.warnings,
            ["user_preferences.toml: missing key `window.enhanced_paperdoll` filled from the default"]
        );

        let mut picked = bundled.clone();
        picked.window.enhanced_paperdoll = EnhancedPaperdoll::Gumps;
        let written = toml::to_string_pretty(&picked).expect("serialize");
        let load = parse_app_state("user_preferences.toml", &written, &bundled).expect("lenient load");
        assert!(load.warnings.is_empty(), "{:?}", load.warnings);
        assert_eq!(load.value.window.enhanced_paperdoll, EnhancedPaperdoll::Gumps);
    }

    #[test]
    fn terrain_transition_controls_round_trip_independently_of_source_and_presets() {
        for (cc, ec, flags) in [(false, true, 0), (true, true, 1), (false, false, 2), (true, false, 3)] {
            let mut settings = parse_graphics_settings(BUNDLED_GRAPHICS);
            settings.cc_terrain_transitions = cc;
            settings.ec_terrain_transitions = ec;
            let serialized = format!("[graphics]\n{}", toml::to_string(&settings).unwrap());
            let loaded = parse_graphics_settings(&serialized);
            assert_eq!((loaded.cc_terrain_transitions, loaded.ec_terrain_transitions), (cc, ec));
            assert_eq!(loaded.terrain_transition_flags(), flags);
        }
    }

    /// The bundled stack cache budget is the renderer's default, and a graphics.toml from before it takes it.
    #[test]
    fn the_bundled_ec_terrain_cache_budget_is_the_default() {
        use crate::render::terrain::coverage::DEFAULT_STACK_CACHE_MIB;
        let bundled = parse_strict::<GraphicsFile>(GRAPHICS_CONFIG_FILE, BUNDLED_GRAPHICS).expect("bundled graphics");
        assert_eq!(bundled.graphics.ec_terrain_cache_mib, DEFAULT_STACK_CACHE_MIB);
        let older = BUNDLED_GRAPHICS.lines().filter(|line| !line.starts_with("ec_terrain_cache_mib"))
            .collect::<Vec<_>>().join("\n");
        let load = parse_app_state(GRAPHICS_CONFIG_FILE, &older, &bundled).expect("lenient load");
        assert_eq!(load.value.graphics.ec_terrain_cache_mib, DEFAULT_STACK_CACHE_MIB);
    }

    /// The bundled transitions (STYLE_RULES §5): EC blending on, CC transitions off, the shader word's zero.
    #[test]
    fn bundled_terrain_transitions_blend_ec_land_and_leave_cc_land_hard() {
        let settings = parse_graphics_settings(BUNDLED_GRAPHICS);
        assert!(settings.ec_terrain_transitions && !settings.cc_terrain_transitions);
        assert_eq!(settings.terrain_transition_flags(), 0);
    }

    #[test]
    fn runtime_assets_settings_require_explicit_gump_loading_opt_in() {
        let settings: SectRuntimeAssets =
            toml::from_str("udd_path = \"/tmp/uddp\"\nload_gumps = false\n")
                .expect("parse runtime asset settings");

        assert_eq!(settings.udd_path, "/tmp/uddp");
        assert!(!settings.load_gumps);

        let error = toml::from_str::<SectRuntimeAssets>("udd_path = \"/tmp/uddp\"\n").err().expect("missing key");
        assert!(error.to_string().contains("missing field `load_gumps`"), "{error}");
    }

    #[test]
    fn world_rendering_settings_default_static_art_local_lights_off() {
        let settings: SectWorldRendering =
            parse_strict(WORLD_RENDERING_CONFIG_FILE, BUNDLED_WORLD_RENDERING).expect("parse world rendering settings");

        assert!(settings.enable_statics);
        assert!(settings.animate_static_items);
        assert_eq!(settings.effect_display, EffectDisplay::Frames);
        assert_eq!(settings.effect_frames, EffectFrameArt::Enhanced);
        assert!(settings.enable_static_lights);
        assert!(!settings.enable_static_art_local_lights);
        assert!(!settings.show_hidden_multi_parts);
        assert!(!settings.show_only_player_floor);
        assert!(!settings.player_floor_building_only);
        assert!(settings.clip_mobiles_under_roofs);
        assert_eq!(settings.caves, CaveView::HiddenUntilEntered);
        assert_eq!(settings.cave_surroundings, CaveSurroundings::Dimmed);
        assert_eq!(settings.mobile_in_between_frames, MobileInBetweenFrames::Crossfade);
        assert_eq!(settings.mobile_stop, MobileStop::HalfStepLater);
        assert_eq!(settings.mobile_walk_pace, MobileWalkPace::MatchTheGround);
    }

    /// A cache copy written before the player-floor view existed loads with it off, and a saved opt-in round-trips.
    #[test]
    fn world_rendering_cache_without_player_floor_view_loads_it_off() {
        let bundled: SectWorldRendering =
            parse_strict(WORLD_RENDERING_CONFIG_FILE, BUNDLED_WORLD_RENDERING).expect("bundled");
        let older = BUNDLED_WORLD_RENDERING
            .lines()
            .filter(|line| !line.starts_with("show_only_player_floor"))
            .collect::<Vec<_>>()
            .join("\n");
        let load = parse_app_state(WORLD_RENDERING_CONFIG_FILE, &older, &bundled).expect("lenient load");
        assert!(!load.value.show_only_player_floor);

        let mut picked = bundled.clone();
        picked.show_only_player_floor = true;
        let written = toml::to_string_pretty(&picked).expect("serialize");
        let load = parse_app_state(WORLD_RENDERING_CONFIG_FILE, &written, &bundled).expect("lenient load");
        assert!(load.warnings.is_empty(), "{:?}", load.warnings);
        assert!(load.value.show_only_player_floor);
    }

    /// A cache copy written before mobiles were clipped under roofs loads with the clip on, and turning it off
    /// round-trips.
    #[test]
    fn world_rendering_cache_without_the_roof_clip_loads_it_on() {
        let bundled: SectWorldRendering =
            parse_strict(WORLD_RENDERING_CONFIG_FILE, BUNDLED_WORLD_RENDERING).expect("bundled");
        let older = BUNDLED_WORLD_RENDERING
            .lines()
            .filter(|line| !line.starts_with("clip_mobiles_under_roofs"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_ne!(older, BUNDLED_WORLD_RENDERING.trim_end());
        let load = parse_app_state(WORLD_RENDERING_CONFIG_FILE, &older, &bundled).expect("lenient load");
        assert!(load.value.clip_mobiles_under_roofs);

        let mut picked = bundled.clone();
        picked.clip_mobiles_under_roofs = false;
        let written = toml::to_string_pretty(&picked).expect("serialize");
        let load = parse_app_state(WORLD_RENDERING_CONFIG_FILE, &written, &bundled).expect("lenient load");
        assert!(load.warnings.is_empty(), "{:?}", load.warnings);
        assert!(!load.value.clip_mobiles_under_roofs);
    }

    /// A cache copy written before the items animated loads with it on, one from before the effects with their Enhanced
    /// frames, and another choice round-trips.
    #[test]
    fn world_rendering_cache_without_item_animation_or_effects_loads_the_defaults() {
        let bundled: SectWorldRendering =
            parse_strict(WORLD_RENDERING_CONFIG_FILE, BUNDLED_WORLD_RENDERING).expect("bundled");
        let older = BUNDLED_WORLD_RENDERING
            .lines()
            .filter(|line| !line.starts_with("animate_static_items") && !line.starts_with("effect_"))
            .collect::<Vec<_>>()
            .join("\n");
        let load = parse_app_state(WORLD_RENDERING_CONFIG_FILE, &older, &bundled).expect("lenient load");
        assert!(load.value.animate_static_items);
        assert_eq!(load.value.effect_display, EffectDisplay::Frames);
        assert_eq!(load.value.effect_frames, EffectFrameArt::Enhanced);

        let mut picked = bundled.clone();
        picked.animate_static_items = false;
        picked.effect_display = EffectDisplay::Both;
        picked.effect_frames = EffectFrameArt::Classic;
        let written = toml::to_string_pretty(&picked).expect("serialize");
        assert!(written.contains("effect_display = \"both\"\neffect_frames = \"classic\"\n"), "{written}");
        let load = parse_app_state(WORLD_RENDERING_CONFIG_FILE, &written, &bundled).expect("lenient load");
        assert!(load.warnings.is_empty(), "{:?}", load.warnings);
        assert!(!load.value.animate_static_items);
        assert_eq!(load.value.effect_display, EffectDisplay::Both);
        assert_eq!(load.value.effect_frames, EffectFrameArt::Classic);
    }

    /// A cache copy with the checkbox that chose between sprites and particle effects keeps that choice.
    #[test]
    fn world_rendering_cache_with_the_effect_checkbox_keeps_its_choice() {
        let bundled: SectWorldRendering =
            parse_strict(WORLD_RENDERING_CONFIG_FILE, BUNDLED_WORLD_RENDERING).expect("bundled");
        let without_keys = BUNDLED_WORLD_RENDERING.lines().filter(|line| !line.starts_with("effect_"));
        let without_keys = without_keys.collect::<Vec<_>>().join("\n");
        let older = |value: &str| format!("effect_items_as_sprites = {value}\n{without_keys}");
        let load = |contents: &str| parse_app_state(WORLD_RENDERING_CONFIG_FILE, contents, &bundled).expect("lenient");
        for (as_sprites, display) in [("true", EffectDisplay::Frames), ("false", EffectDisplay::Particles)] {
            let contents = older(as_sprites);
            let migrated = migrate_cached_effect_display(&contents).expect("migrated");
            // The file stays as it is until the next save, and gives the same at each start.
            assert_eq!(migrate_cached_effect_display(&contents), Some(migrated.clone()));
            assert_eq!(migrate_cached_effect_display(&migrated), None);
            assert!(!migrated.contains("effect_items_as_sprites") && migrated.contains("[land_streaming]"));
            let settings = load(&migrated).value;
            assert_eq!((settings.effect_display, settings.effect_frames), (display, EffectFrameArt::Enhanced));
        }

        // The new key wins, and the reader drops the old one with a warning.
        let both_keys = format!("effect_display = \"both\"\n{}", older("true"));
        assert_eq!(migrate_cached_effect_display(&both_keys), None);
        let both_keys = load(&both_keys);
        assert_eq!(both_keys.value.effect_display, EffectDisplay::Both);
        assert!(both_keys.warnings.iter().any(|warning| warning.contains("effect_items_as_sprites")),
            "{:?}", both_keys.warnings);

        for unmigrated in [BUNDLED_WORLD_RENDERING, &without_keys, &older("\"yes\""), "not toml = "] {
            assert_eq!(migrate_cached_effect_display(unmigrated), None);
        }
    }

    /// A cache copy written before the cave view existed loads with the caves hidden, and drawing them round-trips.
    #[test]
    fn world_rendering_cache_without_cave_view_loads_caves_hidden() {
        let bundled: SectWorldRendering =
            parse_strict(WORLD_RENDERING_CONFIG_FILE, BUNDLED_WORLD_RENDERING).expect("bundled");
        let older = BUNDLED_WORLD_RENDERING
            .lines()
            .filter(|line| !line.starts_with("caves"))
            .collect::<Vec<_>>()
            .join("\n");
        let load = parse_app_state(WORLD_RENDERING_CONFIG_FILE, &older, &bundled).expect("lenient load");
        assert_eq!(load.value.caves, CaveView::HiddenUntilEntered);

        let mut picked = bundled.clone();
        picked.caves = CaveView::DrawnOverMap;
        let written = toml::to_string_pretty(&picked).expect("serialize");
        assert!(written.contains("caves = \"drawn_over_map\""), "{written}");
        let load = parse_app_state(WORLD_RENDERING_CONFIG_FILE, &written, &bundled).expect("lenient load");
        assert!(load.warnings.is_empty(), "{:?}", load.warnings);
        assert_eq!(load.value.caves, CaveView::DrawnOverMap);
    }

    /// A cache copy written before the cave surroundings existed loads them dimmed, and a black pick round-trips.
    #[test]
    fn world_rendering_cache_without_cave_surroundings_loads_them_dimmed() {
        let bundled: SectWorldRendering =
            parse_strict(WORLD_RENDERING_CONFIG_FILE, BUNDLED_WORLD_RENDERING).expect("bundled");
        let older = BUNDLED_WORLD_RENDERING
            .lines()
            .filter(|line| !line.starts_with("cave_surroundings"))
            .collect::<Vec<_>>()
            .join("\n");
        let load = parse_app_state(WORLD_RENDERING_CONFIG_FILE, &older, &bundled).expect("lenient load");
        assert_eq!(load.value.cave_surroundings, CaveSurroundings::Dimmed);

        let mut picked = bundled.clone();
        picked.cave_surroundings = CaveSurroundings::Black;
        let written = toml::to_string_pretty(&picked).expect("serialize");
        assert!(written.contains("cave_surroundings = \"black\""), "{written}");
        let load = parse_app_state(WORLD_RENDERING_CONFIG_FILE, &written, &bundled).expect("lenient load");
        assert!(load.warnings.is_empty(), "{:?}", load.warnings);
        assert_eq!(load.value.cave_surroundings, CaveSurroundings::Black);
    }

    /// A cache copy written before the mobiles' in-between frames existed loads them crossfaded, and off round-trips.
    #[test]
    fn world_rendering_cache_without_mobile_in_between_frames_loads_them_crossfaded() {
        let bundled: SectWorldRendering =
            parse_strict(WORLD_RENDERING_CONFIG_FILE, BUNDLED_WORLD_RENDERING).expect("bundled");
        let older = BUNDLED_WORLD_RENDERING
            .lines()
            .filter(|line| !line.starts_with("mobile_in_between_frames"))
            .collect::<Vec<_>>()
            .join("\n");
        let load = parse_app_state(WORLD_RENDERING_CONFIG_FILE, &older, &bundled).expect("lenient load");
        assert_eq!(load.value.mobile_in_between_frames, MobileInBetweenFrames::Crossfade);

        let mut picked = bundled.clone();
        picked.mobile_in_between_frames = MobileInBetweenFrames::Off;
        let written = toml::to_string_pretty(&picked).expect("serialize");
        assert!(written.contains("mobile_in_between_frames = \"off\""), "{written}");
        let load = parse_app_state(WORLD_RENDERING_CONFIG_FILE, &written, &bundled).expect("lenient load");
        assert!(load.warnings.is_empty(), "{:?}", load.warnings);
        assert_eq!(load.value.mobile_in_between_frames, MobileInBetweenFrames::Off);
    }

    /// A cache copy written before the mobiles' upscale existed loads it off, one written before its three modes loads
    /// SPAN 2x as Balanced, and Always round-trips.
    #[test]
    fn world_rendering_cache_without_mobile_upscale_loads_it_off() {
        use crate::render::mobiles::upscales::MobileUpscale;
        let bundled: SectWorldRendering =
            parse_strict(WORLD_RENDERING_CONFIG_FILE, BUNDLED_WORLD_RENDERING).expect("bundled");
        assert_eq!(bundled.mobile_upscale, MobileUpscale::Off);
        let older = BUNDLED_WORLD_RENDERING
            .lines()
            .filter(|line| !line.starts_with("mobile_upscale"))
            .collect::<Vec<_>>()
            .join("\n");
        let load = parse_app_state(WORLD_RENDERING_CONFIG_FILE, &older, &bundled).expect("lenient load");
        assert_eq!(load.value.mobile_upscale, MobileUpscale::Off);

        let span_x2 = BUNDLED_WORLD_RENDERING.replace("mobile_upscale = \"off\"", "mobile_upscale = \"span_x2\"");
        assert_ne!(span_x2, BUNDLED_WORLD_RENDERING);
        let load = parse_app_state(WORLD_RENDERING_CONFIG_FILE, &span_x2, &bundled).expect("lenient load");
        assert!(load.warnings.is_empty(), "{:?}", load.warnings);
        assert_eq!(load.value.mobile_upscale, MobileUpscale::Balanced);

        let mut picked = bundled.clone();
        picked.mobile_upscale = MobileUpscale::Always;
        let written = toml::to_string_pretty(&picked).expect("serialize");
        assert!(written.contains("mobile_upscale = \"always\""), "{written}");
        let load = parse_app_state(WORLD_RENDERING_CONFIG_FILE, &written, &bundled).expect("lenient load");
        assert!(load.warnings.is_empty(), "{:?}", load.warnings);
        assert_eq!(load.value.mobile_upscale, MobileUpscale::Always);
    }

    /// A cache copy written before the outline width existed loads the bundled one-texel line, and the other width
    /// round-trips.
    #[test]
    fn world_rendering_cache_without_mobile_outline_width_loads_one_texel() {
        use crate::render::mobiles::sharpening::MobileOutlineWidth;
        let bundled: SectWorldRendering =
            parse_strict(WORLD_RENDERING_CONFIG_FILE, BUNDLED_WORLD_RENDERING).expect("bundled");
        assert_eq!(bundled.mobile_outline_width, MobileOutlineWidth::OneTexel);
        let older = BUNDLED_WORLD_RENDERING
            .lines()
            .filter(|line| !line.starts_with("mobile_outline_width"))
            .collect::<Vec<_>>()
            .join("\n");
        let load = parse_app_state(WORLD_RENDERING_CONFIG_FILE, &older, &bundled).expect("lenient load");
        assert_eq!(load.value.mobile_outline_width, MobileOutlineWidth::OneTexel);

        let mut picked = bundled.clone();
        picked.mobile_outline_width = MobileOutlineWidth::FollowsUpscale;
        let written = toml::to_string_pretty(&picked).expect("serialize");
        assert!(written.contains("mobile_outline_width = \"follows_upscale\""), "{written}");
        let load = parse_app_state(WORLD_RENDERING_CONFIG_FILE, &written, &bundled).expect("lenient load");
        assert!(load.warnings.is_empty(), "{:?}", load.warnings);
        assert_eq!(load.value.mobile_outline_width, MobileOutlineWidth::FollowsUpscale);
    }

    /// A cache copy written before the BC7 profile existed loads the bundled UltraFast, VeryFast round-trips, and a
    /// profile this build does not know falls back to the bundled one with a warning.
    #[test]
    fn world_rendering_cache_without_mobile_bc7_quality_loads_ultra_fast() {
        use crate::render::mobiles::bc7_encoding::MobileBc7Quality;
        let bundled: SectWorldRendering =
            parse_strict(WORLD_RENDERING_CONFIG_FILE, BUNDLED_WORLD_RENDERING).expect("bundled");
        assert_eq!(bundled.mobile_bc7_quality, MobileBc7Quality::UltraFast);
        let older = BUNDLED_WORLD_RENDERING
            .lines()
            .filter(|line| !line.starts_with("mobile_bc7_quality"))
            .collect::<Vec<_>>()
            .join("\n");
        let load = parse_app_state(WORLD_RENDERING_CONFIG_FILE, &older, &bundled).expect("lenient load");
        assert_eq!(load.value.mobile_bc7_quality, MobileBc7Quality::UltraFast);

        let mut picked = bundled.clone();
        picked.mobile_bc7_quality = MobileBc7Quality::VeryFast;
        let written = toml::to_string_pretty(&picked).expect("serialize");
        assert!(written.contains("mobile_bc7_quality = \"very_fast\""), "{written}");
        let load = parse_app_state(WORLD_RENDERING_CONFIG_FILE, &written, &bundled).expect("lenient load");
        assert!(load.warnings.is_empty(), "{:?}", load.warnings);
        assert_eq!(load.value.mobile_bc7_quality, MobileBc7Quality::VeryFast);

        let unknown = written.replace("mobile_bc7_quality = \"very_fast\"", "mobile_bc7_quality = \"slow\"");
        let load = parse_app_state(WORLD_RENDERING_CONFIG_FILE, &unknown, &bundled).expect("lenient load");
        assert!(!load.warnings.is_empty());
        assert_eq!(load.value.mobile_bc7_quality, MobileBc7Quality::UltraFast);
    }

    /// A cache copy written before the mobiles' stop existed loads it half a step later, and at once round-trips.
    #[test]
    fn world_rendering_cache_without_mobile_stop_loads_it_half_a_step_later() {
        let bundled: SectWorldRendering =
            parse_strict(WORLD_RENDERING_CONFIG_FILE, BUNDLED_WORLD_RENDERING).expect("bundled");
        let older = BUNDLED_WORLD_RENDERING
            .lines()
            .filter(|line| !line.starts_with("mobile_stop"))
            .collect::<Vec<_>>()
            .join("\n");
        let load = parse_app_state(WORLD_RENDERING_CONFIG_FILE, &older, &bundled).expect("lenient load");
        assert_eq!(load.value.mobile_stop, MobileStop::HalfStepLater);

        let mut picked = bundled.clone();
        picked.mobile_stop = MobileStop::AtOnce;
        let written = toml::to_string_pretty(&picked).expect("serialize");
        assert!(written.contains("mobile_stop = \"at_once\""), "{written}");
        let load = parse_app_state(WORLD_RENDERING_CONFIG_FILE, &written, &bundled).expect("lenient load");
        assert!(load.warnings.is_empty(), "{:?}", load.warnings);
        assert_eq!(load.value.mobile_stop, MobileStop::AtOnce);
    }

    /// A cache copy written before the walk pace existed loads it matched to the ground, and client timing round-trips.
    #[test]
    fn world_rendering_cache_without_mobile_walk_pace_loads_it_matched_to_the_ground() {
        let bundled: SectWorldRendering =
            parse_strict(WORLD_RENDERING_CONFIG_FILE, BUNDLED_WORLD_RENDERING).expect("bundled");
        let older = BUNDLED_WORLD_RENDERING
            .lines()
            .filter(|line| !line.starts_with("mobile_walk_pace"))
            .collect::<Vec<_>>()
            .join("\n");
        let load = parse_app_state(WORLD_RENDERING_CONFIG_FILE, &older, &bundled).expect("lenient load");
        assert_eq!(load.value.mobile_walk_pace, MobileWalkPace::MatchTheGround);

        let mut picked = bundled.clone();
        picked.mobile_walk_pace = MobileWalkPace::ClientTiming;
        let written = toml::to_string_pretty(&picked).expect("serialize");
        assert!(written.contains("mobile_walk_pace = \"client_timing\""), "{written}");
        let load = parse_app_state(WORLD_RENDERING_CONFIG_FILE, &written, &bundled).expect("lenient load");
        assert!(load.warnings.is_empty(), "{:?}", load.warnings);
        assert_eq!(load.value.mobile_walk_pace, MobileWalkPace::ClientTiming);
    }

    #[test]
    fn world_rendering_settings_accept_static_art_local_lights_opt_in() {
        let text = BUNDLED_WORLD_RENDERING
            .replace("enable_static_art_local_lights = false", "enable_static_art_local_lights = true");
        let settings: SectWorldRendering =
            parse_strict(WORLD_RENDERING_CONFIG_FILE, &text).expect("parse world rendering settings");

        assert!(settings.enable_static_art_local_lights);
    }

    #[derive(Resource, Default)]
    struct SettingsSeenChanged(bool);

    fn record_settings_changed(settings: Res<Settings>, mut seen: ResMut<SettingsSeenChanged>) {
        seen.0 = settings.is_changed();
    }

    /// The runtime sync runs every fixed tick: it must flag `Settings` changed only when a synced value differs, or
    /// every `resource_changed::<Settings>` system runs on every frame.
    #[test]
    fn runtime_sync_flags_settings_changed_only_when_a_value_differs() {
        let settings = bundled_settings();
        let zoom = settings.session_state.window.zoom;
        let mut app = App::new();
        app.insert_resource(settings)
            .insert_resource(RenderZoom(zoom))
            .init_resource::<SettingsSeenChanged>()
            .add_systems(Update, (sys_sync_resources_to_settings, record_settings_changed).chain());
        let seen_changed = |app: &mut App| {
            app.update();
            app.world().resource::<SettingsSeenChanged>().0
        };
        // The first run sees the resource as added.
        seen_changed(&mut app);
        assert!(!seen_changed(&mut app), "an unchanged zoom flagged Settings changed");

        let new_zoom = zoom + 1.0;
        app.world_mut().resource_mut::<RenderZoom>().0 = new_zoom;
        assert!(seen_changed(&mut app), "a changed zoom did not flag Settings changed");
        assert_eq!(app.world().resource::<Settings>().session_state.window.zoom, new_zoom);
        assert!(!seen_changed(&mut app), "the synced zoom kept flagging Settings changed");
    }
}

/// Loads the settings and the shader presets.
pub struct ExternalDataPlugin {
    pub registered_by: &'static str,
}

crate::impl_tracked_plugin!(ExternalDataPlugin);

impl Plugin for ExternalDataPlugin {
    fn build(&self, app: &mut App) {
        crate::util_lib::tracked_plugin::log_plugin_build(self);
        app.add_plugins((
            SettingsPlugin {
                registered_by: "ExternalDataPlugin",
            },
            shader_presets::ShaderPresetsPlugin {
                registered_by: "ExternalDataPlugin",
            },
        ));
    }
}
