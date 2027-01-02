use crate::ui::dialogs;
use crate::input::input_actions::{ActionCloseActiveDialog, ActionTogglePreferences};
use crate::{
    settings::{AntiAliasingMode, ClientTextureSource, GumpClient, LandTextureSource},
    app::present_mode_for_vsync,
    render::{mobiles::{bc7_encoding::MobileBc7Quality, in_between::MobileInBetweenFrames,
        sharpening::MobileOutlineWidth, upscales::MobileUpscale}, view::camera::UiCameraResource,
        terrain::coverage::STACK_CACHE_LAYER_MIB},
    world::mobile_motion::MobileStop,
    world::player_movement::MOVEMENT_SPEED_MULTIPLIER_RANGE,
    render::mobiles::pace::MobileWalkPace,
    prelude::*,
    world::caves::{CaveSurroundings, CaveView},
    world::effect_request::{EffectDisplay, EffectFrameArt},
};
use bevy::prelude::*;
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
/// Hover text of "Show Hidden Multi Parts" while no multi is placed (`PlacedObjects::counts`): it then changes nothing.
const HIDDEN_MULTI_PARTS_UNAVAILABLE_HOVER: &str = "No multis are placed: the map statics are plain items, never \
    multis. Multis appear only once a scene file, the control socket or a server places them, and this option then \
    applies.";
/// Hover text of "Move the Map in Whole Pixels" (`world_rendering.whole_pixel_camera`).
const WHOLE_PIXEL_CAMERA_HOVER: &str = "On: the map moves over the screen in whole-pixel steps as the camera follows \
    the player, so the art's textures keep their pixels and do not shimmer while walking. Off: it moves smoothly by \
    fractions of a pixel, and the art's textures shimmer as their texels fall on other pixels.";
/// Hover text of "Move the Map in Whole Pixels" with the perspective camera, which it does not apply to.
const WHOLE_PIXEL_CAMERA_PERSPECTIVE_HOVER: &str = "The perspective camera always moves smoothly: this applies to the \
    flat (orthographic) camera.";
/// The range of the UI scale and the overlay scale sliders.
const SCALE_RANGE: std::ops::RangeInclusive<f32> = 0.5..=3.0;

/// The dialog's own state. Its widgets edit the settings themselves (`sys_render_preferences_dialog`).
#[derive(Resource)]
pub struct PreferencesDialogState {
    pub open: bool,
    /// Currently selected tab (`GRAPHICS_TAB` or `UI_TAB`).
    pub selected_tab: usize,
}

impl Default for PreferencesDialogState {
    fn default() -> Self {
        Self {
            open: false,
            selected_tab: GRAPHICS_TAB,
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
                crate::diagnostics::frame_limiter::sys_apply_performance_settings.run_if(in_state(AppState::InGame)),
            )
            .add_systems(EguiPrimaryContextPass, sys_render_preferences_dialog);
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

/// What the dialog shows besides the settings, each absent until loaded: the land sources' packages, the route file's
/// profiles and the placed objects.
#[derive(Clone, Copy, Default)]
struct PreferencesEnv<'a> {
    land_textures: Option<&'a crate::render::assets::land::cache::LandTextureCache>,
    route_file: Option<&'a crate::render::assets::land::route_file::RouteFileRes>,
    placed: Option<&'a crate::world::placed::PlacedObjects>,
}

/// Renders the preferences dialog window with two tabs: Graphics and UI.
///
/// Each frame its widgets edit a copy of the settings, written back only when an edit changed it: what World Scene or
/// the control socket change meanwhile shows on the next frame, and is kept.
pub fn sys_render_preferences_dialog(
    mut egui_contexts: EguiContexts,
    egui_ui_camera: Res<UiCameraResource>,
    mut state: ResMut<PreferencesDialogState>,
    mut settings: ResMut<Settings>,
    mut windows_q: Query<&mut Window>,
    land_textures: Option<Res<crate::render::assets::land::cache::LandTextureCache>>,
    mut route_file: Option<ResMut<crate::render::assets::land::route_file::RouteFileRes>>,
    placed: Option<Res<crate::world::placed::PlacedObjectsRes>>,
) {
    if !state.open {
        return;
    }

    let Some(ctx) = dialogs::get_egui_context_ready_mut(&mut egui_contexts, &egui_ui_camera) else {
        return;
    };

    let mut window_open = state.open;
    let mut selected_tab = state.selected_tab;
    let mut draft = settings.as_ref().clone();
    let env = PreferencesEnv {
        land_textures: land_textures.as_deref(),
        route_file: route_file.as_deref(),
        placed: placed.as_deref().map(|placed| &placed.0),
    };
    let reload_route_file = preferences_window(ctx, &mut window_open, &mut selected_tab, &mut draft, env);

    if reload_route_file && let Some(route_file) = route_file.as_mut() {
        route_file.reload_requested = true;
    }
    // Apply a VSync change at once to the window's present mode.
    if draft.graphics.vsync != settings.graphics.vsync && let Ok(mut window) = windows_q.single_mut() {
        window.present_mode = present_mode_for_vsync(draft.graphics.vsync);
    }
    // Other systems watch the settings for changes: a frame without an edit must not flag them.
    settings.set_if_neq(draft);

    // PERFORMANCE: Only update the state if it actually changed to avoid triggering
    // Bevy's change detection on every frame, which can be expensive.
    if state.selected_tab != selected_tab {
        state.selected_tab = selected_tab;
    }
    if state.open != window_open {
        state.open = window_open;
    }
}

/// Draws the dialog's window, its widgets bound to `draft`. Returns whether the route file's "Reload" was clicked.
fn preferences_window(
    ctx: &egui::Context,
    open: &mut bool,
    selected_tab: &mut usize,
    draft: &mut Settings,
    env: PreferencesEnv,
) -> bool {
    let title = format!("Options [{:?}]", draft.keybindings.user_settings);

    let max_scroll_height = (ctx.content_rect().height() - PREFERENCES_POS[1] - PREFERENCES_CHROME_HEIGHT)
        .max(PREFERENCES_MIN_SCROLL_HEIGHT);
    let max_width = match *selected_tab {
        GRAPHICS_TAB => 2.0 * PREFERENCES_COLUMN_WIDTH + PREFERENCES_COLUMN_GAP,
        _ => PREFERENCES_COLUMN_WIDTH,
    };

    let mut reload_route_file = false;
    egui::Window::new(title)
        .default_pos(PREFERENCES_POS)
        .collapsible(false)
        // Sized by its contents, not egui's default window size: the scrolled contents stop at the screen's bottom.
        .auto_sized()
        // The separators take the width available: no wider than the tab's columns.
        .max_width(max_width)
        .open(open)
        .show(ctx, |ui| {
            // ---- Tab bar ----
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(*selected_tab == GRAPHICS_TAB, "⚙ Graphics")
                    .clicked()
                {
                    *selected_tab = GRAPHICS_TAB;
                }
                if ui
                    .selectable_label(*selected_tab == UI_TAB, "🖥 UI")
                    .clicked()
                {
                    *selected_tab = UI_TAB;
                }
            });
            ui.separator();

            egui::ScrollArea::vertical().max_height(max_scroll_height).show(ui, |ui| {
                match *selected_tab {
                    GRAPHICS_TAB => reload_route_file = graphics_tab(ui, draft, env),
                    UI_TAB => ui_tab(ui, draft),
                    _ => {}
                }
            });
        });
    reload_route_file
}

/// The Graphics tab. Returns whether the route file's "Reload" was clicked.
fn graphics_tab(ui: &mut egui::Ui, draft: &mut Settings, env: PreferencesEnv) -> bool {
    let mut reload_route_file = false;
    // Two columns: in one, the tab ran past the bottom of an 800-pixel-high window.
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(PREFERENCES_COLUMN_WIDTH);
            ui.heading("Performance");
            ui.separator();

            ui.add_enabled_ui(!draft.graphics.vsync, |ui| {
                // ---- Frame limiter toggle ----
                ui.checkbox(&mut draft.app.performance.frame_limit_enabled, "Enable frame limiter");

                // ---- FPS combobox ----
                ui.add_enabled_ui(draft.app.performance.frame_limit_enabled, |ui| {
                    let target_fps = &mut draft.app.performance.target_fps;
                    egui::ComboBox::from_label("Target FPS")
                        .selected_text(format!("{} fps", target_fps))
                        .show_ui(ui, |ui| {
                            for fps in fps_choices(*target_fps) {
                                ui.selectable_value(&mut *target_fps, fps, format!("{} fps", fps));
                            }
                        });
                });
            });

            ui.label(
                egui::RichText::new("Frame limiting is disabled while VSync is enabled.")
                    .small()
                    .weak(),
            );

            ui.add_space(8.0);

            // ---- VSync ----
            ui.checkbox(&mut draft.graphics.vsync, "VSync");

            egui::ComboBox::from_label("Anti-Aliasing")
                .selected_text(draft.graphics.anti_aliasing.label())
                .show_ui(ui, |ui| {
                    for mode in AntiAliasingMode::ALL {
                        ui.selectable_value(&mut draft.graphics.anti_aliasing, mode, mode.label());
                    }
                });

            egui::ComboBox::from_label("Art Texture Source")
                .selected_text(draft.graphics.art_texture_source.art_label())
                .show_ui(ui, |ui| {
                    for source in ClientTextureSource::ALL {
                        ui.selectable_value(
                            &mut draft.graphics.art_texture_source,
                            source,
                            source.art_label(),
                        );
                    }
                });

            // A source whose package is missing stays selectable, marked, with where it was looked for and
            // what is drawn instead (routing.rs).
            let land_source_entry = |source: LandTextureSource| match env.land_textures {
                Some(land) => crate::render::assets::land::routing::land_source_entry(
                    source, land.land_source_loaded(source), &land.udd_folder),
                None => (source.land_label().to_string(), None),
            };
            let (selected_label, selected_hover) = land_source_entry(draft.graphics.land_texture_source);
            let combo = egui::ComboBox::from_label("Land Texture Source")
                .selected_text(selected_label)
                .show_ui(ui, |ui| {
                    for source in LandTextureSource::ALL {
                        let (label, hover) = land_source_entry(source);
                        let entry = ui.selectable_value(&mut draft.graphics.land_texture_source, source, label);
                        if let Some(hover) = hover {
                            entry.on_hover_text(hover);
                        }
                    }
                });
            if let Some(hover) = selected_hover {
                combo.response.on_hover_text(hover);
            }

            // The route file's profiles, such as the seasons (route_file.rs); switching one rebuilds the land
            // and statics it routes.
            if let Some(route_file) = env.route_file {
                use crate::render::assets::land::route_file::route_profile_entries;
                let entries = route_profile_entries(route_file.profile_names(), &draft.graphics.route_profile);
                let selected_label = entries.iter().find(|(value, _)| *value == draft.graphics.route_profile)
                    .map(|(_, label)| label.clone()).unwrap_or_default();
                ui.horizontal(|ui| {
                    egui::ComboBox::from_label("Season / profile")
                        .selected_text(selected_label)
                        .show_ui(ui, |ui| {
                            for (value, label) in entries {
                                ui.selectable_value(&mut draft.graphics.route_profile, value, label);
                            }
                        })
                        .response
                        .on_hover_text(ROUTE_PROFILE_HOVER);
                    if ui.button("Reload").on_hover_text(format!("{ROUTE_FILE_RELOAD_HOVER} Your copy: {}",
                        route_file.user_path().display())).clicked() {
                        reload_route_file = true;
                    }
                });
            }

            // Open gump and paperdoll windows are redrawn in place from the new choice.
            egui::ComboBox::from_label("Gumps and paperdoll")
                .selected_text(draft.graphics.gumps_and_paperdoll.label())
                .show_ui(ui, |ui| {
                    for client in GumpClient::ALL {
                        ui.selectable_value(&mut draft.graphics.gumps_and_paperdoll, client, client.label())
                            .on_hover_text(client.hover_text());
                    }
                })
                .response
                .on_hover_text(GUMPS_AND_PAPERDOLL_HOVER);

            ui.add_space(4.0);
            ui.heading("Texture");
            ui.separator();
            ui.label("Smooth terrain transitions");
            ui.checkbox(&mut draft.graphics.cc_terrain_transitions, "Classic (CC)")
                .on_hover_text("Blend a Classic terrain texture into its neighbour where their edges meet in a visible seam, through a soft, \
                    irregular boundary. Matching edges (hand-drawn transitions, a texture's variants), floors and paving, \
                    water, caves and land without a texture keep their authored edges.");
            ui.checkbox(&mut draft.graphics.ec_terrain_transitions, "Enhanced (EC / KR)")
                .on_hover_text("Blend Enhanced terrain and ground patches. Item artwork masks and liquid-bank placement stay active.");
            // Each change resizes the cache: it takes the value a drag ends on.
            deferred_slider(ui, "Enhanced terrain cache:", &mut draft.graphics.ec_terrain_cache_mib, |cache_mib| {
                egui::Slider::new(cache_mib, EC_TERRAIN_CACHE_MIB_RANGE)
                    .step_by(f64::from(STACK_CACHE_LAYER_MIB)).suffix(" MiB")
            })
            .on_hover_text(EC_TERRAIN_CACHE_HOVER);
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
                ui.add(egui::Slider::new(
                    &mut draft.app.input.movement_speed_multiplier,
                    MOVEMENT_SPEED_MULTIPLIER_RANGE,
                ).logarithmic(true).clamping(egui::SliderClamping::Edits));
            });

            ui.checkbox(&mut draft.app.input.smooth_movement, "Smooth movement");
            ui.label(
                egui::RichText::new("Interpolates the player between integer tile steps.")
                    .small()
                    .weak(),
            );

            // ---- Visibility ----
            ui.checkbox(&mut draft.core.world.hide_player, "Hide Player Object");
            ui.horizontal(|ui| {
                ui.label("Mobile In-Between Frames:");
                egui::ComboBox::from_id_salt("preferences_mobile_in_between_frames")
                    .selected_text(draft.world_rendering.mobile_in_between_frames.label())
                    .show_ui(ui, |ui| {
                        for mode in MobileInBetweenFrames::ALL {
                            ui.selectable_value(&mut draft.world_rendering.mobile_in_between_frames, mode, mode.label());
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
            });
            ui.horizontal(|ui| {
                ui.label("Mobile Upscale:");
                egui::ComboBox::from_id_salt("preferences_mobile_upscale")
                    .selected_text(draft.world_rendering.mobile_upscale.label())
                    .show_ui(ui, |ui| {
                        for mode in MobileUpscale::ALL {
                            ui.selectable_value(&mut draft.world_rendering.mobile_upscale, mode, mode.label());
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
            });
            ui.horizontal(|ui| {
                ui.label("Upscaled Outline:");
                egui::ComboBox::from_id_salt("preferences_mobile_outline_width")
                    .selected_text(draft.world_rendering.mobile_outline_width.label())
                    .show_ui(ui, |ui| {
                        for width in MobileOutlineWidth::ALL {
                            ui.selectable_value(&mut draft.world_rendering.mobile_outline_width, width,
                                width.label());
                        }
                    })
                    .response
                    .on_hover_text(
                        "How wide the outline of an outlined body (runtime_specs/mobiles/\
                         Sharpening.kdl) is on its upscaled frames. One Texel: one texel of the 2x \
                         frame, half as wide on screen as on the frames as stored. Follows Upscale: \
                         two texels of the 2x frame, as wide on screen as at 1x.",
                    );
            });
            ui.horizontal(|ui| {
                ui.label("Frame Encoding:");
                egui::ComboBox::from_id_salt("preferences_mobile_bc7_quality")
                    .selected_text(draft.world_rendering.mobile_bc7_quality.label())
                    .show_ui(ui, |ui| {
                        for quality in MobileBc7Quality::ALL {
                            ui.selectable_value(&mut draft.world_rendering.mobile_bc7_quality, quality,
                                quality.label());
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
            });
            ui.horizontal(|ui| {
                ui.label("Mobile Stop:");
                egui::ComboBox::from_id_salt("preferences_mobile_stop")
                    .selected_text(draft.world_rendering.mobile_stop.label())
                    .show_ui(ui, |ui| {
                        for stop in MobileStop::ALL {
                            ui.selectable_value(&mut draft.world_rendering.mobile_stop, stop, stop.label());
                        }
                    })
                    .response
                    .on_hover_text(
                        "When a mobile whose steps end stands. Half a step later: its legs move on \
                         for half a step time first. At once: it stands as its last step ends, unless \
                         a further step is held.",
                    );
            });
            ui.horizontal(|ui| {
                ui.label("Mobile Walk Pace:");
                egui::ComboBox::from_id_salt("preferences_mobile_walk_pace")
                    .selected_text(draft.world_rendering.mobile_walk_pace.label())
                    .show_ui(ui, |ui| {
                        for pace in MobileWalkPace::ALL {
                            ui.selectable_value(&mut draft.world_rendering.mobile_walk_pace, pace, pace.label());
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
            });
            ui.checkbox(&mut draft.app.performance.show_overlay, "Show Performance Overlay");
            // Per-overlay toggles, gated behind the master above: greyed out and
            // ineffective while the master is off (each overlay's visibility is
            // `show_overlay && <this flag>`, see SectPerformance).
            let performance = &mut draft.app.performance;
            let master_on = performance.show_overlay;
            ui.indent("overlay_toggles", |ui| {
                ui.add_enabled(
                    master_on,
                    egui::Checkbox::new(
                        &mut performance.show_perf_stats_overlay,
                        "Performance stats",
                    ),
                );
                ui.add_enabled(
                    master_on,
                    egui::Checkbox::new(
                        &mut performance.show_player_position_overlay,
                        "Player position",
                    ),
                );
                ui.add_enabled(
                    master_on,
                    egui::Checkbox::new(
                        &mut performance.show_cursor_inspect_overlay,
                        "Tile inspector",
                    ),
                );
            });

            ui.add_space(4.0);
            ui.checkbox(&mut draft.app.window.free_camera, "Free Camera Mode");
            ui.label(
                egui::RichText::new("Arrows to pan, Shift+Arrows to elevation.")
                    .small()
                    .weak(),
            );

            ui.add_space(4.0);
            ui.checkbox(&mut draft.app.window.perspective_camera, "Perspective Camera Mode");
            ui.add_enabled(!draft.app.window.perspective_camera,
                egui::Checkbox::new(&mut draft.world_rendering.whole_pixel_camera, "Move the Map in Whole Pixels"))
                .on_hover_text(WHOLE_PIXEL_CAMERA_HOVER)
                .on_disabled_hover_text(WHOLE_PIXEL_CAMERA_PERSPECTIVE_HOVER);
            ui.checkbox(&mut draft.world_rendering.enable_statics, "Render Static Items");
            ui.indent("preferences_static_items", |ui| {
                ui.add_enabled(draft.world_rendering.enable_statics,
                    egui::Checkbox::new(&mut draft.world_rendering.animate_static_items, "Animate Them"))
                    .on_hover_text(
                        "Torches, fountains and the other animated items play their frames, and the particle effects \
                         move, as in the clients. Off, each item shows its own still picture, and the effects stand \
                         still.",
                    );
            });
            ui.checkbox(&mut draft.world_rendering.enable_static_lights, "Render Static Light Decals");
            ui.horizontal(|ui| {
                ui.label("Show Effects As:");
                egui::ComboBox::from_id_salt("preferences_effect_display")
                    .selected_text(draft.world_rendering.effect_display.label())
                    .show_ui(ui, |ui| {
                        for display in EffectDisplay::ALL {
                            ui.selectable_value(&mut draft.world_rendering.effect_display, display, display.label());
                        }
                    })
                    .response
                    .on_hover_text(
                        "How fires, waterfalls, moongates, spells and the other effects are drawn. Animation Frames: \
                         pictures that follow each other, as in the Classic client. Particle Effects: the particles \
                         of the Enhanced Client; what has none shows its frames. Both: the particles over the \
                         frames. An effect without an item has only particles, and shows them whatever is chosen. \
                         Classic art always shows frames.",
                    );
            });
            ui.horizontal(|ui| {
                ui.label("Effect Frames:");
                egui::ComboBox::from_id_salt("preferences_effect_frames")
                    .selected_text(draft.world_rendering.effect_frames.label())
                    .show_ui(ui, |ui| {
                        for art in EffectFrameArt::ALL {
                            ui.selectable_value(&mut draft.world_rendering.effect_frames, art, art.label());
                        }
                    })
                    .response
                    .on_hover_text(
                        "The pictures of those frames. Enhanced: the painted ones of the Enhanced Client, where it \
                         has them (waterfalls, lava falls, torches, braziers, arrows), else the Classic ones, which \
                         are all that fire fields, moongates and spells have. Classic: always the Classic ones.",
                    );
            });
            // Greyed out while nothing places a multi; enabled again as soon as a source places one.
            let multis_placed = env.placed.is_some_and(|placed| placed.counts().multis > 0);
            ui.add_enabled(multis_placed,
                egui::Checkbox::new(&mut draft.world_rendering.show_hidden_multi_parts, "Show Hidden Multi Parts"))
                .on_hover_text(HIDDEN_MULTI_PARTS_HOVER)
                .on_disabled_hover_text(HIDDEN_MULTI_PARTS_UNAVAILABLE_HOVER);
            ui.checkbox(&mut draft.world_rendering.show_only_player_floor, "Show Only the Player's Floor")
                .on_hover_text(
                    "Hide what is above the player as the client does: the floors and roof over the player \
                     inside a building, and the land over the player inside a cave.",
                );
            let world_rendering = &mut draft.world_rendering;
            ui.indent("preferences_player_floor_building_only", |ui| {
                ui.add_enabled(world_rendering.show_only_player_floor,
                    egui::Checkbox::new(&mut world_rendering.player_floor_building_only, "Only the Player's Building"))
                    .on_hover_text(
                        "Hide the floors and roof over the player only on the building the player is in: \
                         the buildings around keep their roofs.",
                    );
            });
            ui.checkbox(&mut world_rendering.clip_mobiles_under_roofs, "Clip Mobiles Under Roofs").on_hover_text(
                "Under a roof or upper floor that is drawn, hide the parts of a creature that would show above it, \
                 past its edge. The Classic clients do not clip.",
            );
            ui.horizontal(|ui| {
                ui.label("Caves:");
                egui::ComboBox::from_id_salt("preferences_caves")
                    .selected_text(world_rendering.caves.label())
                    .show_ui(ui, |ui| {
                        for view in CaveView::ALL {
                            ui.selectable_value(&mut world_rendering.caves, view, view.label());
                        }
                    })
                    .response
                    .on_hover_text(
                        "Hidden Until Entered: caves stay under the land, as in the client; with \"Show Only the \
                         Player's Floor\" a cave shows with the player inside. Drawn Over the Map: the caves \
                         connected to a cave mouth open through the land above them.",
                    );
            });
            ui.horizontal(|ui| {
                ui.label("Around the Player's Cave:");
                egui::ComboBox::from_id_salt("preferences_cave_surroundings")
                    .selected_text(world_rendering.cave_surroundings.label())
                    .show_ui(ui, |ui| {
                        for surroundings in CaveSurroundings::ALL {
                            ui.selectable_value(&mut world_rendering.cave_surroundings, surroundings, surroundings.label());
                        }
                    })
                    .response
                    .on_hover_text(
                        "With \"Show Only the Player's Floor\" and the player in a cave, the cave shows whole: \
                         its floor, what stands on it and its rock walls, not the hill over it or the tunnels \
                         above and below. Dimmed: the land and objects outside the cave show darkened, cut over \
                         the player as in ClassicUO. Black: nothing outside the cave shows, as in the KR client.",
                    );
            });
        });
    });
    reload_route_file
}

/// The UI tab. A scale moves the dialog itself: it takes the value a drag ends on.
fn ui_tab(ui: &mut egui::Ui, draft: &mut Settings) {
    let window = &mut draft.app.window;
    ui.set_width(PREFERENCES_COLUMN_WIDTH);
    ui.heading("UI Scale");
    ui.separator();

    deferred_slider(ui, "UI Scale:", &mut window.ui_scale, scale_slider);

    ui.add_space(8.0);
    ui.heading("Overlay Scales");
    ui.separator();

    deferred_slider(ui, "Player Position:", &mut window.player_position_scale, scale_slider);
    deferred_slider(ui, "System Messages:", &mut window.sysmessages_scale, scale_slider);
    deferred_slider(ui, "Performance Overlay:", &mut window.performance_overlay_scale, scale_slider);
    deferred_slider(ui, "Cursor Position:", &mut window.cursor_position_scale, scale_slider);
}

/// A slider of the UI tab's scales.
fn scale_slider(scale: &mut f32) -> egui::Slider<'_> {
    egui::Slider::new(scale, SCALE_RANGE)
}

/// The slider `slider` makes, after `label`, for a setting whose change starts costly work or moves the dialog: its
/// value reaches `value` when a drag ends, while the value dragged waits in egui's memory. A click or a key reaches it
/// at once, a value typed in once its edit ends. A drag the window closed on, which the slider never saw end, is
/// dropped when the window opens again. A value outside the slider's range, from a hand-edited file, stays until
/// edited.
fn deferred_slider<T>(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut T,
    slider: impl FnOnce(&mut T) -> egui::Slider<'_>,
) -> egui::Response
where
    T: egui::emath::Numeric + Send + Sync,
{
    ui.horizontal(|ui| {
        ui.label(label);
        let dragged_id = ui.make_persistent_id(label);
        let dragged = ui.data(|data| data.get_temp::<T>(dragged_id));
        let mut shown = dragged.unwrap_or(*value);
        let response = ui.add(slider(&mut shown).clamping(egui::SliderClamping::Edits).update_while_editing(false));
        if response.dragged() {
            ui.data_mut(|data| data.insert_temp(dragged_id, shown));
        } else {
            ui.data_mut(|data| data.remove::<T>(dragged_id));
            if dragged.is_none() || response.drag_stopped() || response.changed() {
                *value = shown;
            }
        }
        response
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_egui::{egui::accesskit, EguiContext, PrimaryEguiContext};

    /// The frames a check draws the dialog for: a new window's first is a sizing pass.
    const DRAWN_FRAMES: usize = 2;

    /// Draws the window on `tab`, its widgets bound to `draft`, for `DRAWN_FRAMES` frames without input.
    fn draw_without_input(ctx: &egui::Context, tab: usize, draft: &mut Settings) {
        for _ in 0..DRAWN_FRAMES {
            let (mut open, mut selected_tab) = (true, tab);
            ctx.begin_pass(egui::RawInput::default());
            preferences_window(ctx, &mut open, &mut selected_tab, draft, PreferencesEnv::default());
            let _ = ctx.end_pass();
        }
    }

    /// An app that runs the dialog, open on the Graphics tab, over `settings`; and its egui context, which reports
    /// the widgets to the accessibility tree.
    fn dialog_app(settings: Settings) -> (App, egui::Context) {
        let mut app = App::new();
        app.insert_resource(settings)
            .insert_resource(PreferencesDialogState { open: true, ..default() })
            .init_resource::<UiCameraResource>()
            .init_resource::<bevy_egui::EguiUserTextures>()
            .add_systems(Update, sys_render_preferences_dialog);
        let mut context = EguiContext::default();
        let ctx = context.get_mut().clone();
        ctx.enable_accesskit();
        app.world_mut().spawn((PrimaryEguiContext, context));
        (app, ctx)
    }

    /// One frame of `app`, egui's pass given `events`; the pass's accessibility tree.
    fn frame(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> accesskit::TreeUpdate {
        ctx.begin_pass(egui::RawInput { events, ..default() });
        app.update();
        ctx.end_pass().platform_output.accesskit_update.expect("the context reports to the accessibility tree")
    }

    /// The node of the slider showing `value` in `tree`.
    fn slider_showing(tree: &accesskit::TreeUpdate, value: f64) -> (accesskit::NodeId, &accesskit::Node) {
        tree.nodes.iter()
            .find(|(_, node)| node.role() == accesskit::Role::Slider && node.numeric_value() == Some(value))
            .map(|(id, node)| (*id, node))
            .unwrap_or_else(|| panic!("no slider shows {value}"))
    }

    /// An assistive technology's request of `action` on the widget `target`.
    fn request(target: accesskit::NodeId, action: accesskit::Action, data: Option<accesskit::ActionData>) -> egui::Event {
        egui::Event::AccessKitActionRequest(accesskit::ActionRequest {
            action,
            target_tree: accesskit::TreeId::ROOT,
            target_node: target,
            data,
        })
    }

    /// The primary button pressed or released at `pos`.
    fn primary_button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }
    }

    /// Drawing a tab changes no setting, not even one outside its slider's range, as a hand-edited file may hold.
    #[test]
    fn drawing_every_tab_changes_no_setting() {
        let mut settings = crate::settings::bundled_settings();
        settings.app.input.movement_speed_multiplier = 2.0 * MOVEMENT_SPEED_MULTIPLIER_RANGE.end();
        settings.graphics.ec_terrain_cache_mib = EC_TERRAIN_CACHE_MIB_RANGE.end() + STACK_CACHE_LAYER_MIB;
        settings.app.window.player_position_scale = 2.0 * SCALE_RANGE.end();
        let ctx = egui::Context::default();
        for tab in [GRAPHICS_TAB, UI_TAB] {
            let mut draft = settings.clone();
            draw_without_input(&ctx, tab, &mut draft);
            assert!(draft == settings, "drawing the tab {tab} changed a setting");
        }
    }

    /// What World Scene and the control socket change while the dialog is open stays through an edit in the dialog.
    #[test]
    fn an_edit_keeps_what_other_writers_changed() {
        const SPEED: f32 = 2.0;
        const EDITED_SPEED: f32 = 4.0;
        let mut settings = crate::settings::bundled_settings();
        settings.app.input.movement_speed_multiplier = SPEED;
        settings.core.world.hide_player = false;
        settings.world_rendering.caves = CaveView::HiddenUntilEntered;
        let (mut app, ctx) = dialog_app(settings);
        let mut tree = None;
        for _ in 0..DRAWN_FRAMES {
            tree = Some(frame(&mut app, &ctx, Vec::new()));
        }
        let (move_speed, _) = slider_showing(tree.as_ref().unwrap(), f64::from(SPEED));

        // World Scene's "Hidden" look, and the socket's `set caves drawn_over_map`.
        let mut settings = app.world_mut().resource_mut::<Settings>();
        settings.core.world.hide_player = true;
        settings.world_rendering.caves = CaveView::DrawnOverMap;
        let set_speed = request(move_speed, accesskit::Action::SetValue,
            Some(accesskit::ActionData::NumericValue(f64::from(EDITED_SPEED))));
        frame(&mut app, &ctx, vec![set_speed]);
        for _ in 0..DRAWN_FRAMES {
            frame(&mut app, &ctx, Vec::new());
        }

        let settings = app.world().resource::<Settings>();
        assert_eq!(settings.app.input.movement_speed_multiplier, EDITED_SPEED);
        assert!(settings.core.world.hide_player, "the dialog showed the player again");
        assert_eq!(settings.world_rendering.caves, CaveView::DrawnOverMap, "the dialog put the caves back");
    }

    /// A frame without an edit writes no setting: the systems watching the settings for changes don't run, and the
    /// sources the control socket sets stay with the Graphics tab open.
    #[test]
    fn a_frame_without_an_edit_writes_no_setting() {
        let mut settings = crate::settings::bundled_settings();
        settings.graphics.art_texture_source = ClientTextureSource::Cc;
        settings.graphics.land_texture_source = LandTextureSource::Cc;
        let (mut app, ctx) = dialog_app(settings);
        for _ in 0..DRAWN_FRAMES {
            frame(&mut app, &ctx, Vec::new());
        }
        let last_changed = |app: &App| app.world().resource_ref::<Settings>().last_changed();
        let unchanged = last_changed(&app);
        frame(&mut app, &ctx, Vec::new());
        assert_eq!(last_changed(&app), unchanged, "a frame without an edit flagged the settings changed");

        // The socket's `sources ec ec`.
        let mut settings = app.world_mut().resource_mut::<Settings>();
        settings.graphics.art_texture_source = ClientTextureSource::Ec;
        settings.graphics.land_texture_source = LandTextureSource::Ec;
        let unchanged = last_changed(&app);
        frame(&mut app, &ctx, Vec::new());
        assert_eq!(last_changed(&app), unchanged, "a frame without an edit flagged the settings changed");
        let graphics = &app.world().resource::<Settings>().graphics;
        assert_eq!(graphics.art_texture_source, ClientTextureSource::Ec);
        assert_eq!(graphics.land_texture_source, LandTextureSource::Ec);
    }

    /// An app that runs the dialog over the bundled settings, drawn for `DRAWN_FRAMES` frames; its egui context; the
    /// Enhanced terrain cache's size, its slider, and the points inside the slider's ends, where it takes its range's
    /// ends.
    fn dialog_app_at_cache_slider() -> (App, egui::Context, u32, accesskit::NodeId, egui::Pos2, egui::Pos2) {
        /// How far inside the slider's ends the pointer presses and lets go.
        const INSIDE_EDGE: f32 = 1.0;
        let settings = crate::settings::bundled_settings();
        let cache_mib = settings.graphics.ec_terrain_cache_mib;
        let (mut app, ctx) = dialog_app(settings);
        let mut tree = None;
        for _ in 0..DRAWN_FRAMES {
            tree = Some(frame(&mut app, &ctx, Vec::new()));
        }
        let tree = tree.unwrap();
        let (slider, node) = slider_showing(&tree, f64::from(cache_mib));
        let bounds = node.bounds().expect("the slider has bounds");
        let start = egui::pos2(bounds.x0 as f32 + INSIDE_EDGE, bounds.y0.midpoint(bounds.y1) as f32);
        let end = egui::pos2(bounds.x1 as f32 - INSIDE_EDGE, start.y);
        (app, ctx, cache_mib, slider, start, end)
    }

    /// The Enhanced terrain cache's size in `app`'s settings.
    fn cache_mib_now(app: &App) -> u32 {
        app.world().resource::<Settings>().graphics.ec_terrain_cache_mib
    }

    /// The Enhanced terrain cache takes the size a drag of its slider ends on, not every size the drag passes; a key
    /// changes it at once.
    #[test]
    fn the_terrain_cache_takes_the_size_a_drag_ends_on() {
        let (mut app, ctx, cache_mib, slider, start, end) = dialog_app_at_cache_slider();

        frame(&mut app, &ctx, vec![egui::Event::PointerMoved(start), primary_button(start, true)]);
        frame(&mut app, &ctx, vec![egui::Event::PointerMoved(end)]);
        assert_eq!(cache_mib_now(&app), cache_mib, "the cache was resized during the drag");
        frame(&mut app, &ctx, vec![primary_button(end, false)]);
        assert_eq!(cache_mib_now(&app), *EC_TERRAIN_CACHE_MIB_RANGE.end(), "the drag's end did not resize the cache");

        frame(&mut app, &ctx, vec![request(slider, accesskit::Action::Decrement, None)]);
        assert_eq!(cache_mib_now(&app), EC_TERRAIN_CACHE_MIB_RANGE.end() - STACK_CACHE_LAYER_MIB,
            "a key did not resize the cache");
    }

    /// A drag of the Enhanced terrain cache's slider that the window closed on, by Escape or the Options key, leaves
    /// the cache as it was, then and when the window opens again.
    #[test]
    fn a_drag_the_window_closed_on_changes_no_setting() {
        let (mut app, ctx, cache_mib, _, start, end) = dialog_app_at_cache_slider();
        let set_open = |app: &mut App, open: bool| app.world_mut().resource_mut::<PreferencesDialogState>().open = open;

        frame(&mut app, &ctx, vec![egui::Event::PointerMoved(start), primary_button(start, true)]);
        frame(&mut app, &ctx, vec![egui::Event::PointerMoved(end)]);
        set_open(&mut app, false);
        frame(&mut app, &ctx, vec![primary_button(end, false)]);
        assert_eq!(cache_mib_now(&app), cache_mib, "the drag the window closed on resized the cache");

        set_open(&mut app, true);
        for _ in 0..DRAWN_FRAMES {
            frame(&mut app, &ctx, Vec::new());
        }
        assert_eq!(cache_mib_now(&app), cache_mib, "opening the window again resized the cache");
    }

    /// A target FPS from the settings file that is none of the presets stays through the dialog drawn, and is listed
    /// in its place among them.
    #[test]
    fn a_target_fps_outside_the_presets_is_kept() {
        const CUSTOM_FPS: u32 = 100;
        assert!(!FPS_PRESETS.contains(&CUSTOM_FPS));
        let mut settings = crate::settings::bundled_settings();
        settings.app.performance.target_fps = CUSTOM_FPS;
        let mut draft = settings.clone();
        draw_without_input(&egui::Context::default(), GRAPHICS_TAB, &mut draft);
        assert_eq!(draft.app.performance.target_fps, CUSTOM_FPS);

        let choices = fps_choices(CUSTOM_FPS);
        assert_eq!(choices.len(), FPS_PRESETS.len() + 1);
        assert!(choices.is_sorted() && choices.contains(&CUSTOM_FPS));
        assert_eq!(fps_choices(FPS_PRESETS[0]), FPS_PRESETS);
    }
}
