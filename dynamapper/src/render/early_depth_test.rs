//! The early depth test of the land, the item art and the ground art. Their fragments write a depth of their own, never
//! nearer than the clip z their vertex stage leaves (art/depth.wesl `clip_with_depth_bound`, land/main.wesl `vertex`),
//! and their fragment entries declare it (`@early_depth_test(less_equal)`), so the GPU rejects what is hidden before it
//! is shaded. wgpu takes the declaration on Vulkan and OpenGL alone, and refuses a shader that makes it on Metal and
//! DirectX 12: there the shaders leave it out, and draw the same pixels after shading the hidden ones too.

use std::sync::atomic::{AtomicBool, Ordering};
use bevy::prelude::*;
use bevy::render::{RenderApp, RenderStartup};
use bevy::render::render_resource::{RenderPipelineDescriptor, WgpuFeatures};
use bevy::render::renderer::RenderDevice;
use bevy::shader::ShaderDefVal;
use crate::prelude::*;

#[cfg(test)]
pub(crate) mod tests;

/// The shader def under which the fragment entries declare the early depth test. A pipeline without it draws the same.
const EARLY_DEPTH_TEST_SHADER_DEF: &str = "EARLY_DEPTH_TEST";

/// Whether the render device takes the declaration (`sys_read_device`). A static, as a material's `specialize` sees
/// neither the device nor the world.
static DEVICE_TAKES_EARLY_DEPTH_TEST: AtomicBool = AtomicBool::new(false);

pub struct EarlyDepthTestPlugin {
    pub registered_by: &'static str,
}
impl_tracked_plugin!(EarlyDepthTestPlugin);

impl Plugin for EarlyDepthTestPlugin {
    fn build(&self, app: &mut App) {
        log_plugin_build(self);
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
        render_app.add_systems(RenderStartup, sys_read_device);
    }
}

/// Runs whenever Bevy gets a render device, before any pipeline is specialized for it.
fn sys_read_device(render_device: Res<RenderDevice>) {
    let takes = render_device.features().contains(WgpuFeatures::SHADER_EARLY_DEPTH_TEST);
    DEVICE_TAKES_EARLY_DEPTH_TEST.store(takes, Ordering::Relaxed);
}

/// Has the pipeline's fragment entry declare the early depth test where the device takes it. The vertex stage gets the
/// def too, so that both stages share one shader module.
pub fn declare_early_depth_test(descriptor: &mut RenderPipelineDescriptor) {
    if !DEVICE_TAKES_EARLY_DEPTH_TEST.load(Ordering::Relaxed) {
        return;
    }
    let def = ShaderDefVal::Bool(EARLY_DEPTH_TEST_SHADER_DEF.into(), true);
    descriptor.vertex.shader_defs.push(def.clone());
    if let Some(fragment) = descriptor.fragment.as_mut() {
        fragment.shader_defs.push(def);
    }
}
