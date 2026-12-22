pub mod allocator;
pub mod app_states;
pub mod background;
mod bevy_log_filter;
mod span_trace;
pub mod paths;
mod serial_schedules;
pub mod system_sets;

use crate::{
    settings::{self, ExternalDataPlugin},
    diagnostics::{add_diagnostics_plugins, frame_limiter, frame_rate, LogGpuPreprocessingModePlugin},
    console_logger::{self, LogAbout, LogSev},
    app::{
        app_states::*,
        bevy_log_filter::init_bevy_logging,
    },
    render::view::camera::UO_TILE_PIXEL_SIZE,
    util_lib::tracked_plugin::{set_plugin_log_toggles, sys_log_plugin_registry_tree},
};
use bevy::{
    pbr::wireframe::{WireframeConfig, WireframePlugin},
    prelude::*,
    render::error_handler::{RenderError, RenderErrorHandler, RenderErrorPolicy},
    render::settings::{Dx12Compiler, RenderCreation, WgpuFeatures, WgpuSettings},
    window::{PresentMode, WindowResolution},
    winit::{UpdateMode, WinitSettings},
};
use std::{path::Path, process::ExitCode, sync::OnceLock, time::Duration};
use system_sets::*;

/// The window's title, and the title of the box that shows an error which stops the app.
pub const APP_TITLE: &str = "UODynamapper";

/// The first GPU error that stopped the renderer, shown once the window has closed.
static FATAL_RENDER_ERROR: OnceLock<String> = OnceLock::new();

/// Bevy's default answer to a GPU error, which quits, keeping the error to show it after the window has closed
/// (`uot_error_box`). Bevy calls it again each frame until the app has quit.
fn quit_on_render_error(error: &RenderError, main_world: &mut World, _render_world: &mut World) -> RenderErrorPolicy {
    error!("Quitting the application due to {:?} RenderError", error.ty);
    FATAL_RENDER_ERROR.get_or_init(|| match error.description.as_str() {
        // Bevy gives an out-of-memory error no description.
        "" => format!("The GPU reported an error ({:?}), so the app quit.", error.ty),
        description => format!("The GPU reported an error ({:?}), so the app quit:\n\n{description}", error.ty),
    });
    main_world.write_message(AppExit::error());
    RenderErrorPolicy::StopRendering
}

fn custom_winit_settings(reduce_unfocused_fps: bool) -> WinitSettings {
    // Use Continuous mode: render every frame unconditionally.
    // Reactive mode only schedules frames when OS events arrive (mouse/keyboard),
    // which caps FPS at the event rate and causes visual stutter during scrolling.
    let mut settings = WinitSettings::game();
    if reduce_unfocused_fps {
        settings.unfocused_mode = UpdateMode::Reactive {
            wait: Duration::from_secs_f32(1.0 / 10.0), // 10 FPS when unfocused
            react_to_device_events: true,
            react_to_user_events: true,
            react_to_window_events: true,
        };
    }
    settings
}

pub fn present_mode_for_vsync(vsync: bool) -> PresentMode {
    if vsync {
        PresentMode::AutoVsync
    } else {
        PresentMode::AutoNoVsync
    }
}

fn custom_threadpool_settings() -> TaskPoolPlugin {
    TaskPoolPlugin {
        task_pool_options: TaskPoolOptions {
            // Minimum threads for system computation (already limited by the feature)
            compute: bevy::app::TaskPoolThreadAssignmentPolicy {
                min_threads: 1,
                max_threads: 3,
                percent: 0.0,
                on_thread_spawn: None,
                on_thread_destroy: None,
            },
            // Limit the pool for asset loading (I/O)
            io: bevy::app::TaskPoolThreadAssignmentPolicy {
                min_threads: 1,
                max_threads: 1,
                percent: 0.0,
                on_thread_spawn: None,
                on_thread_destroy: None,
            },
            // Limit the pool for asynchronous computation
            async_compute: bevy::app::TaskPoolThreadAssignmentPolicy {
                min_threads: 1,
                max_threads: 1,
                percent: 0.0,
                on_thread_spawn: None,
                on_thread_destroy: None,
            },
            ..default()
        },
    }
}

fn custom_window_plugin_settings(size: (f32, f32), vsync: bool, visible: bool) -> WindowPlugin {
    let present_mode = present_mode_for_vsync(vsync);
    WindowPlugin {
        primary_window: Some(Window {
            present_mode,
            visible,
            composite_alpha_mode: bevy::window::CompositeAlphaMode::Opaque,
            desired_maximum_frame_latency: Some(std::num::NonZeroU32::new(1).unwrap()),
            title: APP_TITLE.to_string(),
            resizable: true,
            // Force 1:1 aspect for virtual rendering (game world)
            // UO requires 'virtual' 44×44 diamonds, so...
            resolution: WindowResolution::new(size.0 as u32, size.1 as u32), //(1320.0, 924.0), // (44*30)x(44*21), etc
            resize_constraints: WindowResizeConstraints {
                min_width: UO_TILE_PIXEL_SIZE * 10.0,
                min_height: UO_TILE_PIXEL_SIZE * 10.0,
                ..Default::default()
            },

            // Let window freely resize, but camera+scene SYSTEMS keep virtual grid and diamonds fixed.
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn custom_wireframe_config(enabled: bool) -> WireframeConfig {
    // Wireframes can be configured with this resource. This can be changed at runtime.
    WireframeConfig {
        // The global wireframe config enables drawing of wireframes on every mesh,
        // except those with `NoWireframe`. Meshes with `Wireframe` will always have a wireframe,
        // regardless of the global configuration.
        global: enabled,
        // Controls the default color of all wireframes. Used as the default color for global wireframes.
        // Can be changed per mesh using the `WireframeColor` component.
        default_color: Color::srgb_from_array(
            bevy::color::palettes::css::BLACK.to_f32_array_no_alpha(),
        ), //.with_alpha(0.2), // alpha is unsupported, even if we change it
        ..Default::default()
    }
}

/// The library of Microsoft's DirectX shader compiler (DXC), which the Windows packages of releases put beside the app.
const DXC_LIBRARY: &str = "dxcompiler.dll";

/// The DirectX 12 shader compiler: the one `WGPU_DX12_COMPILER` names, else DXC where its library lies beside the app,
/// else FXC, which comes with Windows. DXC compiles the larger shaders in seconds where FXC takes minutes. Bevy's own
/// choice looks in the working directory instead, which a shortcut or a terminal can set anywhere.
fn dx12_shader_compiler() -> Dx12Compiler {
    Dx12Compiler::from_env().unwrap_or_else(|| {
        let app_dir = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf));
        dx12_shader_compiler_in(app_dir.as_deref())
    })
}

/// DXC from `dir` when it holds DXC's library, else FXC.
fn dx12_shader_compiler_in(dir: Option<&Path>) -> Dx12Compiler {
    dir.map(|dir| dir.join(DXC_LIBRARY))
        .filter(|library| library.is_file())
        .and_then(|library| library.into_os_string().into_string().ok())
        .map_or(Dx12Compiler::Fxc, |dxc_path| Dx12Compiler::DynamicDxc { dxc_path })
}

fn custom_render_plugin_settings(enable_wireframe: bool) -> bevy::render::RenderPlugin {
    // Features field is a must-enable set, not a “disable everything else” set.
    #[allow(unused_mut)]
    let mut features = WgpuFeatures::empty();
    if enable_wireframe {
        features |= WgpuFeatures::POLYGON_MODE_LINE;
    }
    #[cfg(feature = "gpu-profiling")]
    {
        features |= WgpuFeatures::TIMESTAMP_QUERY;
        features |= WgpuFeatures::TIMESTAMP_QUERY_INSIDE_PASSES;
    }

    bevy::render::RenderPlugin {
        render_creation: RenderCreation::Automatic(Box::new(WgpuSettings {
            //backends: Some(Backends::VULKAN),
            features,
            memory_hints: bevy::render::settings::MemoryHints::MemoryUsage,
            dx12_shader_compiler: dx12_shader_compiler(),
            ..Default::default()
        })),
        ..Default::default()
    }
}

/// What Bevy's UI takes from the disabled sprite plugins: the texture atlas layouts an image node may name, and the
/// image events its render extracts each frame (`SpriteAssetEvents`), by which a changed image gets a new bind group.
fn add_ui_sprite_dependencies(app: &mut App) {
    // Added as well by winit's custom cursors, with Bevy's `custom_cursor` feature.
    if !app.is_plugin_added::<bevy::image::TextureAtlasPlugin>() {
        app.add_plugins(bevy::image::TextureAtlasPlugin);
    }
    if let Some(render_app) = app.get_sub_app_mut(bevy::render::RenderApp) {
        render_app
            .init_resource::<bevy::sprite_render::SpriteAssetEvents>()
            .add_systems(bevy::render::ExtractSchedule, bevy::sprite_render::extract_sprite_events);
    }
}

/// Nothing renders deferred and no camera has a prepass. Bevy 0.20 reads `prepass_enabled` nowhere (each material
/// decides its own prepass), so this drops only the deferred lighting plugin and its per-frame systems; the prepass
/// plugins stay, as `MaterialPlugin` adds them itself.
fn custom_pbr_plugin_settings() -> bevy::pbr::PbrPlugin {
    bevy::pbr::PbrPlugin {
        prepass_enabled: false,
        add_default_deferred_lighting_plugin: false,
        ..default()
    }
}

fn file_watcher_fix_suggestion() -> &'static str {
    #[cfg(target_os = "linux")]
    {
        "Linux fix: increase the inotify max_user_instances limit with: su -c \"echo 256 > /proc/sys/fs/inotify/max_user_instances\""
    }

    #[cfg(target_os = "macos")]
    {
        return "macOS fix: close applications using many file watchers or raise the open-file limit with ulimit -n before starting UODynamapper.";
    }

    #[cfg(target_os = "windows")]
    {
        return "Windows fix: close applications using many file watchers, then restart UODynamapper. If sync or antivirus software is watching the assets directory, exclude it.";
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        return "Fix: close applications using many file watchers or raise the host OS file watcher/open-file limit before starting UODynamapper.";
    }
}

fn resilient_asset_source_builder(file_path: &Path) -> bevy::asset::io::AssetSourceBuilder {
    let file_path = file_path.to_string_lossy().to_string();
    let watched_file_path = file_path.clone();

    bevy::asset::io::AssetSourceBuilder::platform_default(&file_path, None).with_watcher(
        move |sender| {
            let path = bevy::asset::io::file::FileAssetReader::get_base_path()
                .join(watched_file_path.clone());

            if !path.exists() {
                bevy::log::warn!(
                    "Skipping asset file watcher because path {:?} does not exist.",
                    path
                );
                return None;
            }

            match bevy::asset::io::file::FileWatcher::new(
                path.clone(),
                sender,
                Duration::from_millis(300),
            ) {
                Ok(watcher) => {
                    Some(Box::new(watcher) as Box<dyn bevy::asset::io::AssetWatcher>)
                }
                Err(err) => {
                    bevy::log::error!(
                        "Failed to create asset file watcher for path {:?}: {:?}. Asset hot-reloading is disabled for this run. {}",
                        path,
                        err,
                        file_watcher_fix_suggestion()
                    );
                    None
                }
            }
        },
    )
}

pub fn run_bevy_app() -> ExitCode {
    let cwd = std::env::current_dir().unwrap();
    let assets_folder = paths::valid_asset_dir();

    // Current working directory.
    console_logger::system(&format!("CWD: {cwd:?}"));
    // Other debug info.
    console_logger::system(&format!(
        "Default Assets folder: {:?}",
        bevy::asset::AssetPlugin::default().file_path
    ));
    console_logger::system(&format!(
        "Setting custom Assets folder: {}",
        assets_folder.as_os_str().to_str().unwrap_or("N/A")
    ));

    let export_job = match crate::export::load_requested_job() {
        Ok(job) => job,
        Err(error) => {
            console_logger::one(
                LogSev::Error,
                LogAbout::Startup,
                &format!("{} is not a usable export job: {error:?}", crate::export::EXPORT_JOB_ENV),
            );
            return ExitCode::from(settings::STARTUP_CONFIG_ERROR_EXIT_CODE);
        }
    };
    let mut settings_data = match settings::load_from_files() {
        Ok(settings_data) => settings_data,
        Err(error) => {
            settings::report_startup_config_error(&error);
            return ExitCode::from(settings::STARTUP_CONFIG_ERROR_EXIT_CODE);
        }
    };
    if let Some(job) = &export_job {
        crate::export::apply_settings_overrides(&mut settings_data, job);
    }
    settings::apply_logging_settings(&settings_data.logging);
    // Configure plugin log toggles (controls flat per-plugin lines and tree dump)
    set_plugin_log_toggles(
        settings_data.logging.emit_flat_plugin_build,
        settings_data.logging.emit_tree_plugin_build,
    );
    console_logger::one(
        LogSev::Info,
        LogAbout::Startup,
        "Loaded settings file to retrieve app building data.",
    );

    let window_size: (f32, f32) = (
        settings_data.session_state.window.width,
        settings_data.session_state.window.height,
    );
    let wireframe_enabled: bool = settings_data.app.debug.map_render_wireframe;

    let vsync_enabled = settings_data.graphics.vsync;

    init_bevy_logging();

    let mut app = App::new();
    let mut asset_source_builders = bevy::asset::io::AssetSourceBuilders::default();
    asset_source_builders.insert(
        bevy::asset::io::AssetSourceId::Default,
        resilient_asset_source_builder(&assets_folder),
    );
    app.insert_resource(asset_source_builders);

    app.insert_resource(custom_winit_settings(
        settings_data.graphics.reduce_unfocused_fps,
    ))
    .add_plugins(
        DefaultPlugins
            .build()
            .disable::<bevy::log::LogPlugin>()
            //.disable::<bevy::render::pipelined_rendering::PipelinedRenderingPlugin>()
            //.disable::<bevy::core_pipeline::experimental::mip_generation::MipGenerationPlugin>()
            //.disable::<bevy::core_pipeline::oit::OrderIndependentTransparencyPlugin>()
            //.disable::<bevy::core_pipeline::upscaling::UpscalingPlugin>()
            .set(custom_window_plugin_settings(
                window_size,
                vsync_enabled,
                // The export renders offscreen; its window is never shown.
                export_job.is_none(),
            ))
            .set(custom_threadpool_settings())
            .set(custom_render_plugin_settings(wireframe_enabled))
            .set(custom_pbr_plugin_settings())
            // Bloom, depth of field, motion blur and the effect stack (chromatic aberration, lens distortion,
            // vignette): none is used. MSAA's writeback, which this plugin also adds, is added back below.
            .disable::<bevy::post_process::PostProcessPlugin>()
            // Nothing draws Bevy's sprites, 2D meshes, tilemaps or 2D text, nor spawns its scenes: their systems ran
            // every frame for nothing. What Bevy's UI takes from the sprites is added back below.
            .disable::<bevy::sprite::SpritePlugin>()
            .disable::<bevy::sprite_render::SpriteRenderPlugin>()
            .disable::<bevy::scene::ScenePlugin>()
            // Of the anti-aliasing plugins, FXAA and SMAA alone are settings (graphics.anti_aliasing): TAA and CAS stay out.
            .disable::<bevy::anti_alias::AntiAliasPlugin>()
            .add(bevy::anti_alias::fxaa::FxaaPlugin)
            .add(bevy::anti_alias::smaa::SmaaPlugin)
            .set(ImagePlugin::default_nearest())
            .set(AssetPlugin {
                watch_for_changes_override: Some(true),
                file_path: assets_folder.to_str().unwrap().to_string(),
                ..default()
            }),
    );

    {
        let mut registry = crate::util_lib::tracked_plugin::plugin_registry()
            .lock()
            .expect("plugin registry poisoned");
        registry.record("DefaultPlugins", "Core");
        if wireframe_enabled {
            registry.record("WireframePlugin", "Core");
        }
        registry.record("EguiPlugin", "Core");
        registry.record("MsaaWritebackPlugin", "Core");
    }

    // From the disabled PostProcessPlugin: with MSAA on, the UI camera draws into the window after the world
    // camera, with the same sample count and without clearing, so its multisampled texture must first receive the
    // world camera's output, the night composite and the fog included, or the UI pass would overwrite them.
    app.add_plugins(bevy::post_process::msaa_writeback::MsaaWritebackPlugin);
    add_ui_sprite_dependencies(&mut app);

    app.insert_resource(custom_wireframe_config(wireframe_enabled));
    if wireframe_enabled {
        app.add_plugins(WireframePlugin::default()); // Needed to enable wireframe rendering
    }

    app.add_plugins(frame_rate::FrameRatePlugin {
        registered_by: "Core",
    });
    app.add_plugins(frame_limiter::FrameLimiterPlugin {
        registered_by: "Core",
    })
    .insert_resource(frame_limiter::FrameLimiterSettings {
        limiter: frame_limiter::frame_limiter_for_settings(&settings_data),
    })
    // Bevy looks for unchanged trees of transforms in three tasks each frame; the world has next to none.
    .insert_resource(bevy::transform::StaticTransformOptimizations::Disabled)
    .insert_resource(bevy_egui::EguiGlobalSettings {
        auto_create_primary_context: false, // We manually spawn PrimaryEguiContext on the UI camera
        ..default()
    })
    .add_plugins(bevy_egui::EguiPlugin::default()) // egui UI layer (used for teleport dialog, etc.)
    .add_plugins((
        ExternalDataPlugin {
            registered_by: "Core",
        },
        crate::input::ControlsPlugin {
            registered_by: "Core",
        },
        crate::render::RenderPlugin {
            registered_by: "Core",
        },
        crate::render::assets::TextureCachePlugin {
            registered_by: "Core",
        },
        crate::content::UOFilesPlugin {
            registered_by: "Core",
        },
    ))
    .add_plugins(crate::export::ExportJobPlugin {
        registered_by: "Core",
        job: export_job,
    })
    .init_state::<AppState>()
    .insert_state(AppState::StartupSetup)
    .configure_sets(
        Startup,
        (
            StartupSystems::LoadStartupUOFiles.after(StartupSystems::First),
            StartupSystems::SetupSceneStage1.after(StartupSystems::LoadStartupUOFiles),
            StartupSystems::SetupSceneStage2.after(StartupSystems::SetupSceneStage1),
            StartupSystems::Done.after(StartupSystems::SetupSceneStage2),
        ),
    )
    .configure_sets(
        Update,
        (MovementSystems::UpdateCamera
            .after(MovementSystems::MovementActions)
            .before(crate::app::system_sets::SceneRenderLandSystems::ListenSyncRequests),),
    )
    .add_systems(
        PreStartup,
        sys_advance_state_after_init_core.in_set(StartupSystems::First),
    )
    .add_systems(
        Startup,
        sys_advance_state_after_scene_setup_stage_2.after(StartupSystems::SetupSceneStage2),
    );

    app.add_systems(
        Startup,
        sys_log_plugin_registry_tree.in_set(StartupSystems::Done),
    );

    // Before the idle evictions of world data (Update), so that it gives back what the check before freed, and what a
    // map switch that has settled by this check freed.
    app.add_systems(
        PreUpdate,
        (allocator::sys_note_settled_map_switch, allocator::sys_return_freed_world_data)
            .chain()
            .run_if(bevy::time::common_conditions::on_timer(crate::world::IDLE_WORLD_DATA_CHECK_INTERVAL)),
    );

    // One-shot startup log: report whether Bevy uses GPU preprocessing / indirect draw.
    app.add_plugins(LogGpuPreprocessingModePlugin);

    // Manually add complex plugins or plugin tuples.
    add_diagnostics_plugins(&mut app, &settings_data.world_rendering.diagnostics);

    app.add_plugins(serial_schedules::SerialSchedulesPlugin);
    app.insert_resource(RenderErrorHandler(quit_on_render_error));
    let result = app.run();
    if let Some(message) = FATAL_RENDER_ERROR.get() {
        uot_error_box::show_error(APP_TITLE, message);
    }

    match result {
        AppExit::Success => ExitCode::SUCCESS,
        AppExit::Error(value) => ExitCode::from(value.get()),
    }
}

fn sys_advance_state_after_init_core() {
    log_appstate_change("StartupSetup");
}

fn sys_advance_state_after_scene_setup_stage_2(mut next_state: ResMut<NextState<AppState>>) {
    log_appstate_change("InGame");
    next_state.set(AppState::InGame);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dxc_is_chosen_only_where_its_library_lies() {
        let dir = std::env::temp_dir().join(format!("dynamapper-dxc-choice-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(matches!(dx12_shader_compiler_in(None), Dx12Compiler::Fxc));
        assert!(matches!(dx12_shader_compiler_in(Some(&dir)), Dx12Compiler::Fxc));

        let library = dir.join(DXC_LIBRARY);
        std::fs::write(&library, b"").unwrap();
        let chosen = dx12_shader_compiler_in(Some(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
        match chosen {
            Dx12Compiler::DynamicDxc { dxc_path } => assert_eq!(Path::new(&dxc_path), library),
            other => panic!("expected DXC from {}, got {other:?}", library.display()),
        }
    }
}
