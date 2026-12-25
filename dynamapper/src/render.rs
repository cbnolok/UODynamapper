pub(crate) mod assets;
pub mod early_depth_test;
pub(crate) mod effects;
pub mod lighting;
pub mod mobiles;
pub mod terrain;
pub mod uniform_state;
pub mod postprocess;
pub(crate) mod picking;
pub mod pipeline_readiness;
pub mod scene;
pub mod shader_compiles;
pub mod statics;
pub mod view;
pub mod world_draw_hold;
#[cfg(test)]
mod shading_reach_tests;

use crate::prelude::*;
use bevy::prelude::*;

pub struct RenderPlugin {
    pub registered_by: &'static str,
}
impl_tracked_plugin!(RenderPlugin);
impl Plugin for RenderPlugin {
    fn build(&self, app: &mut App) {
        log_plugin_build(self);
        #[cfg(feature = "gpu-profiling")]
        app.add_plugins(crate::diagnostics::gpu_profiling::LandProfilingPlugin {
            registered_by: "RenderPlugin",
        });
        app.add_plugins((
            scene::ScenePlugin {
                registered_by: "RenderPlugin",
            },
            crate::ui::overlays::OverlaysPlugin {
                registered_by: "RenderPlugin",
            },
            crate::ui::dialogs::DialogsPlugin {
                registered_by: "RenderPlugin",
            },
            postprocess::fog_pass::FogPostProcessPlugin {
                registered_by: "RenderPlugin",
            },
            effects::EffectsPlugin {
                registered_by: "RenderPlugin",
            },
            lighting::client_night::ClientNightLightingPlugin {
                registered_by: "RenderPlugin",
            },
            shader_compiles::ShaderCompilesPlugin {
                registered_by: "RenderPlugin",
            },
            early_depth_test::EarlyDepthTestPlugin {
                registered_by: "RenderPlugin",
            },
            world_draw_hold::WorldDrawHoldPlugin {
                registered_by: "RenderPlugin",
            },
        ));
    }
}
