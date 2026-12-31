//! The pass of the particle effects: after tonemapping, before the fog.
//!
//! The client blends on 8-bit values, but the frame's texture is an sRGB one, which the GPU blends in linear light. So
//! the part of the frame that the effects touch is copied into a layer of the same bytes that is not sRGB, the effects
//! are blended there, and the part is copied back. The frame's alpha stays as it is: the KR-like style keeps its
//! shadows there.

use std::array;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use bevy::core_pipeline::{Core3d, Core3dSystems, tonemapping::tonemapping};
use bevy::ecs::error::BevyError;
use bevy::mesh::VertexBufferLayout;
use bevy::prelude::*;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::extract_resource::ExtractResourcePlugin;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{
    binding_types::{
        sampler, storage_buffer_read_only_sized, texture_2d_array, texture_depth_2d,
        texture_depth_2d_multisampled, uniform_buffer,
    },
    AddressMode, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BlendComponent, BlendFactor,
    BlendOperation, BlendState, BufferUsages, CachedRenderPipelineId, Canonical, ColorTargetState, ColorWrites,
    DrawIndexedIndirectArgs, Extent3d, FilterMode, FragmentState, IndexFormat, LoadOp, MipmapFilterMode, Operations,
    Origin3d, PipelineCache, RawBufferVec, RenderPassColorAttachment, RenderPassDescriptor, RenderPipeline,
    RenderPipelineDescriptor, Sampler, SamplerBindingType, SamplerDescriptor, ShaderStages, Specializer, SpecializerKey,
    StoreOp, TexelCopyTextureInfo, TextureAspect, TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType,
    TextureUsages, Variants, VertexFormat, VertexState, VertexStepMode,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::settings::WgpuFeatures;
use bevy::render::storage::GpuShaderBuffer;
use bevy::render::texture::{FallbackImage, TextureCache};
use bevy::render::view::{ViewDepthStencilTexture, ViewTarget, ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{ExtractSchedule, Render, RenderApp, RenderStartup, RenderSystems};
use bytemuck::NoUninit;
use effect_player::flatten::{EffectBlend, EffectState, EffectVertex};

use super::frame::{EffectCopy, EffectDraw, EffectFrame, extract_effect_frame};
use super::textures::EffectTextures;
use crate::prelude::*;
use crate::render::lighting::client_night::LightBufferCamera;
use crate::render::postprocess::fog_pass::FogPassSystems;
use crate::render::terrain::mesh_material::SCENE_FRAME_BUFFER;
use crate::render::world_draw_hold::ExtractedWorldDrawHold;

pub(super) const EFFECTS_SHADER: &str = "shaders/world/effects/particle_effects.wesl";
/// Shader def: the frame's depth is multisampled.
const DEPTH_MSAA_SHADER_DEF: &str = "EFFECT_DEPTH_MSAA";
/// Shader def: the pipeline blends by `EffectBlend::Multiply`.
const MULTIPLY_SHADER_DEF: &str = "EFFECT_MULTIPLY";

/// The frame's texture, and the layer's: the same bytes, blended as they are.
pub(super) const FRAME_FORMAT: TextureFormat = TextureFormat::Rgba8UnormSrgb;
const LAYER_FORMAT: TextureFormat = TextureFormat::Rgba8Unorm;

/// The formats of `EffectVertex`'s fields, its position with the rows and its four pairs of texture coordinates two by
/// two, and of `EffectCopy`'s.
const VERTEX_FORMATS: [VertexFormat; 5] = [
    VertexFormat::Float32x3,
    VertexFormat::Uint32,
    VertexFormat::Float32x4,
    VertexFormat::Float32x4,
    VertexFormat::Float32x4,
];
const COPY_FORMATS: [VertexFormat; 5] = [
    VertexFormat::Float32x3,
    VertexFormat::Uint32,
    VertexFormat::Float32x4,
    VertexFormat::Float32x2,
    VertexFormat::Float32,
];

/// Every blending of the effects, in the order of the enum.
const EFFECT_BLENDS: [EffectBlend; 5] = [
    EffectBlend::Over,
    EffectBlend::Multiply,
    EffectBlend::Screen,
    EffectBlend::Subtract,
    EffectBlend::ReverseSubtract,
];

/// Draws the `EffectFrame` of the main world.
pub(super) struct EffectsPassPlugin {
    pub registered_by: &'static str,
}
impl_tracked_plugin!(EffectsPassPlugin);

impl Plugin for EffectsPassPlugin {
    fn build(&self, app: &mut App) {
        log_plugin_build(self);
        let ready = EffectsDrawReady::default();
        app.init_resource::<EffectFrame>()
            .insert_resource(ready.clone())
            .add_plugins(ExtractResourcePlugin::<EffectTextures>::default());
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
        render_app
            .init_resource::<EffectFrame>()
            .init_resource::<EffectBuffers>()
            .insert_resource(ready)
            .add_systems(RenderStartup, init_effect_pipelines)
            .add_systems(ExtractSchedule, extract_effect_frame)
            .add_systems(
                Render,
                (prepare_effect_buffers, prepare_effect_pipelines).in_set(RenderSystems::PrepareResources),
            )
            .add_systems(
                Core3d,
                draw_effects.in_set(Core3dSystems::PostProcess).after(tonemapping).before(FogPassSystems),
            );
    }
}

/// Whether the pass draws the effects it is given: its pipelines are compiled. The textures of particles are on the GPU
/// once `load::EffectAssetsState` is ready. The render world sets it for the main world.
#[derive(Resource, Clone, Default)]
pub(crate) struct EffectsDrawReady(Arc<AtomicBool>);

impl EffectsDrawReady {
    pub(crate) fn get(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

// ---- Pipelines -------------------------------------------------------------

#[derive(Resource)]
struct EffectPipelines {
    layouts: EffectLayouts,
    sampler: Sampler,
    variants: Variants<RenderPipeline, EffectLayouts>,
    /// The world view's, once effects are wanted.
    of_view: Option<ViewPipelines>,
}

#[derive(Clone, Copy)]
struct ViewPipelines {
    multisampled_depth: bool,
    /// In the order of `EFFECT_BLENDS`.
    ids: [CachedRenderPipelineId; EFFECT_BLENDS.len()],
}

/// The layouts of the two bind groups: the view, and what the effects read.
#[derive(Clone)]
struct EffectLayouts {
    view: BindGroupLayoutDescriptor,
    effects: BindGroupLayoutDescriptor,
    /// `effects` with a multisampled depth.
    effects_multisampled: BindGroupLayoutDescriptor,
}

impl EffectLayouts {
    fn new() -> Self {
        let effects = |name: &'static str, depth| {
            let array = || texture_2d_array(TextureSampleType::Float { filterable: true });
            BindGroupLayoutDescriptor::new(
                name,
                &BindGroupLayoutEntries::sequential(
                    ShaderStages::FRAGMENT,
                    (
                        depth,
                        // The scene's values of the frame, and the states.
                        storage_buffer_read_only_sized(false, None),
                        storage_buffer_read_only_sized(false, None),
                        sampler(SamplerBindingType::Filtering),
                        array(),
                        array(),
                        array(),
                        array(),
                        array(),
                        array(),
                        // `EffectFrame::pictures`.
                        storage_buffer_read_only_sized(false, None),
                    ),
                ),
            )
        };
        Self {
            view: BindGroupLayoutDescriptor::new(
                "effect_view_bind_group_layout",
                &BindGroupLayoutEntries::single(ShaderStages::VERTEX_FRAGMENT, uniform_buffer::<ViewUniform>(true)),
            ),
            effects: effects("effect_bind_group_layout", texture_depth_2d()),
            effects_multisampled: effects("effect_msaa_bind_group_layout", texture_depth_2d_multisampled()),
        }
    }

    fn effects(&self, multisampled_depth: bool) -> &BindGroupLayoutDescriptor {
        if multisampled_depth { &self.effects_multisampled } else { &self.effects }
    }
}

#[derive(PartialEq, Eq, Hash, Clone, Copy, SpecializerKey)]
struct EffectPipelineKey {
    blend: EffectBlend,
    multisampled_depth: bool,
}

impl Specializer<RenderPipeline> for EffectLayouts {
    type Key = EffectPipelineKey;

    fn specialize(
        &self,
        key: Self::Key,
        descriptor: &mut RenderPipelineDescriptor,
    ) -> Result<Canonical<Self::Key>, BevyError> {
        descriptor.layout = vec![self.view.clone(), self.effects(key.multisampled_depth).clone()];
        let fragment = descriptor.fragment_mut()?;
        if key.multisampled_depth {
            fragment.shader_defs.push(DEPTH_MSAA_SHADER_DEF.into());
        }
        if key.blend == EffectBlend::Multiply {
            fragment.shader_defs.push(MULTIPLY_SHADER_DEF.into());
        }
        // The frame's alpha is not the effects' to change.
        fragment.set_target(0, ColorTargetState {
            format: LAYER_FORMAT,
            blend: Some(blend_state(key.blend)),
            write_mask: ColorWrites::COLOR,
        });
        Ok(key)
    }
}

/// The formulas of `EffectBlend`.
fn blend_state(blend: EffectBlend) -> BlendState {
    use BlendFactor::*;
    let (src_factor, dst_factor, operation) = match blend {
        EffectBlend::Over => (One, OneMinusSrcAlpha, BlendOperation::Add),
        EffectBlend::Multiply => (Zero, Src, BlendOperation::Add),
        EffectBlend::Screen => (One, OneMinusSrc, BlendOperation::Add),
        EffectBlend::Subtract => (One, One, BlendOperation::Subtract),
        EffectBlend::ReverseSubtract => (One, One, BlendOperation::ReverseSubtract),
    };
    let component = BlendComponent { src_factor, dst_factor, operation };
    BlendState { color: component, alpha: component }
}

/// The buffers of `EffectFrame`'s vertices and copies.
pub(super) fn vertex_buffer_layouts() -> Vec<VertexBufferLayout> {
    vec![
        VertexBufferLayout::from_vertex_formats(VertexStepMode::Vertex, VERTEX_FORMATS),
        VertexBufferLayout::from_vertex_formats(VertexStepMode::Instance, COPY_FORMATS)
            .offset_locations_by(VERTEX_FORMATS.len() as u32),
    ]
}

/// Describes the pipelines. None is compiled before effects are wanted.
fn init_effect_pipelines(mut commands: Commands, asset_server: Res<AssetServer>, render_device: Res<RenderDevice>) {
    let shader = asset_server.load(EFFECTS_SHADER);
    let descriptor = RenderPipelineDescriptor {
        label: Some("particle_effects_pipeline".into()),
        vertex: VertexState {
            shader: shader.clone(),
            entry_point: Some("vertex".into()),
            buffers: vertex_buffer_layouts(),
            ..default()
        },
        fragment: Some(FragmentState { shader, entry_point: Some("fragment".into()), ..default() }),
        ..default()
    };
    let sampler = render_device.create_sampler(&SamplerDescriptor {
        label: Some("effect_sampler"),
        address_mode_u: AddressMode::Repeat,
        address_mode_v: AddressMode::Repeat,
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        mipmap_filter: MipmapFilterMode::Linear,
        ..default()
    });
    let layouts = EffectLayouts::new();
    let variants = Variants::new(layouts.clone(), descriptor);
    commands.insert_resource(EffectPipelines { layouts, sampler, variants, of_view: None });
}

/// Compiles the pipelines once the textures are there or a request plays, behind those the window waits for
/// (`world_draw_hold`).
fn prepare_effect_pipelines(
    mut pipelines: ResMut<EffectPipelines>,
    ready: Res<EffectsDrawReady>,
    pipeline_cache: Res<PipelineCache>,
    textures: Option<Res<EffectTextures>>,
    frame: Res<EffectFrame>,
    hold: Res<ExtractedWorldDrawHold>,
    world_views: Query<&Msaa, (With<Camera3d>, Without<LightBufferCamera>)>,
) -> Result<(), BevyError> {
    // Once compiled they are kept up with the camera.
    let wanted = (textures.is_some() || frame.wanted || pipelines.of_view.is_some()) && !hold.held();
    let Some(msaa) = world_views.iter().next().filter(|_| wanted) else {
        return Ok(());
    };
    let multisampled_depth = msaa.samples() > 1;
    let mut ids = [CachedRenderPipelineId::INVALID; EFFECT_BLENDS.len()];
    for (id, blend) in ids.iter_mut().zip(EFFECT_BLENDS) {
        *id = pipelines.variants.specialize(&pipeline_cache, EffectPipelineKey { blend, multisampled_depth })?;
    }
    let compiled = ids.iter().all(|&id| pipeline_cache.get_render_pipeline(id).is_some());
    ready.0.store(compiled, Ordering::Relaxed);
    pipelines.of_view = Some(ViewPipelines { multisampled_depth, ids });
    Ok(())
}

// ---- Buffers ---------------------------------------------------------------

/// The vectors of `EffectFrame` on the GPU.
#[derive(Resource)]
struct EffectBuffers {
    vertices: RawBufferVec<EffectVertex>,
    indices: RawBufferVec<u32>,
    states: RawBufferVec<EffectState>,
    copies: RawBufferVec<EffectCopy>,
    pictures: RawBufferVec<u32>,
    /// Those of the draws (`EffectDraw::arguments`). It has no buffer where the GPU takes no first copy from one: each
    /// draw is a command of its own there.
    draws: RawBufferVec<DrawIndexedIndirectArgs>,
}

impl Default for EffectBuffers {
    fn default() -> Self {
        Self {
            vertices: RawBufferVec::new(BufferUsages::VERTEX),
            indices: RawBufferVec::new(BufferUsages::INDEX),
            states: RawBufferVec::new(BufferUsages::STORAGE),
            copies: RawBufferVec::new(BufferUsages::VERTEX),
            pictures: RawBufferVec::new(BufferUsages::STORAGE),
            draws: RawBufferVec::new(BufferUsages::INDIRECT),
        }
    }
}

fn prepare_effect_buffers(
    mut frame: ResMut<EffectFrame>,
    mut buffers: ResMut<EffectBuffers>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
) {
    if frame.area.is_none() {
        return;
    }
    let (frame, buffers) = (&mut *frame, &mut *buffers);
    upload(&mut buffers.vertices, &mut frame.flat.vertices, &device, &queue);
    upload(&mut buffers.indices, &mut frame.flat.indices, &device, &queue);
    upload(&mut buffers.states, &mut frame.flat.states, &device, &queue);
    upload(&mut buffers.copies, &mut frame.copies, &device, &queue);
    // The pass binds this one also when it is empty.
    upload(&mut buffers.pictures, &mut frame.pictures, &device, &queue);
    if device.features().contains(WgpuFeatures::INDIRECT_FIRST_INSTANCE) {
        buffers.draws.clear();
        buffers.draws.extend(frame.draws.iter().map(EffectDraw::arguments));
        write(&mut buffers.draws, &device, &queue);
    }
}

/// Swaps `values` with those of the buffer, without a copy, and writes them.
fn upload<T: NoUninit>(buffer: &mut RawBufferVec<T>, values: &mut Vec<T>, device: &RenderDevice, queue: &RenderQueue) {
    std::mem::swap(buffer.values_mut(), values);
    write(buffer, device, queue);
}

/// Writes the values of the buffer. It grows by powers of two: effects that fill up slowly do not make a new one every
/// frame. Neither it nor the vectors shrink: they stay as large as the fullest frame needed, which has each Classic
/// picture once.
fn write<T: NoUninit>(buffer: &mut RawBufferVec<T>, device: &RenderDevice, queue: &RenderQueue) {
    buffer.reserve(buffer.len().next_power_of_two(), device);
    buffer.write_buffer(device, queue);
}

// ---- The pass --------------------------------------------------------------

/// Draws the effects over the part of the frame they touch. The light buffer camera shows none.
fn draw_effects(
    view: ViewQuery<(&ViewTarget, &ViewDepthStencilTexture, &ViewUniformOffset), Without<LightBufferCamera>>,
    frame: Res<EffectFrame>,
    buffers: Res<EffectBuffers>,
    pipelines: Res<EffectPipelines>,
    textures: Option<Res<EffectTextures>>,
    fallback_image: Res<FallbackImage>,
    view_uniforms: Res<ViewUniforms>,
    storage_buffers: Res<RenderAssets<GpuShaderBuffer>>,
    pipeline_cache: Res<PipelineCache>,
    render_device: Res<RenderDevice>,
    mut texture_cache: ResMut<TextureCache>,
    mut ctx: RenderContext,
) {
    let (view_target, depth, view_offset) = view.into_inner();
    let main_texture = view_target.main_texture();
    let whole_frame = URect::new(0, 0, main_texture.width(), main_texture.height());
    let Some(area) = frame.area.map(|area| area.intersect(whole_frame)).filter(|area| !area.is_empty()) else {
        return;
    };
    let Some(of_view) = pipelines.of_view else {
        return;
    };
    let multisampled_depth = depth.texture().sample_count() > 1;
    if of_view.multisampled_depth != multisampled_depth {
        return;
    }
    let blend_pipelines = of_view.ids.map(|id| pipeline_cache.get_render_pipeline(id));
    let [Some(over), Some(multiply), Some(screen), Some(subtract), Some(reverse_subtract)] = blend_pipelines else {
        return;
    };
    let (
        Some(vertices),
        Some(indices),
        Some(states),
        Some(copies),
        Some(pictures),
        Some(view_binding),
        Some(scene_frame),
    ) = (
        buffers.vertices.buffer(),
        buffers.indices.buffer(),
        buffers.states.binding(),
        buffers.copies.buffer(),
        buffers.pictures.binding(),
        view_uniforms.uniforms.binding(),
        storage_buffers.get(&SCENE_FRAME_BUFFER),
    ) else {
        return;
    };
    if view_target.main_texture_format() != FRAME_FORMAT {
        // An HDR camera, or one of another compositing space: the world camera is neither.
        error_once!("Particle effects are drawn on {FRAME_FORMAT:?} only, not {:?}", view_target.main_texture_format());
        return;
    }

    let view_group = render_device.create_bind_group(
        "effect_view_bind_group",
        &pipeline_cache.get_bind_group_layout(&pipelines.layouts.view),
        &BindGroupEntries::single(view_binding),
    );
    // Without the package only Classic pictures are drawn, which read no array.
    let no_arrays = array::from_fn(|_| fallback_image.d2_array.texture_view.clone());
    let [bc7_128, bc7_256, bc7_512, bc3_256, bc1_128, rgba8_128] =
        textures.as_ref().map_or(&no_arrays, |textures| &textures.0);
    let effect_group = render_device.create_bind_group(
        "effect_bind_group",
        &pipeline_cache.get_bind_group_layout(pipelines.layouts.effects(multisampled_depth)),
        &BindGroupEntries::sequential((
            &depth.attachment.texture.default_view,
            scene_frame.buffer.as_entire_binding(),
            states,
            &pipelines.sampler,
            bc7_128,
            bc7_256,
            bc7_512,
            bc3_256,
            bc1_128,
            rgba8_128,
            pictures,
        )),
    );
    let layer = texture_cache.get(
        &render_device,
        TextureDescriptor {
            label: Some("effect_layer"),
            size: main_texture.size(),
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: LAYER_FORMAT,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC | TextureUsages::COPY_DST,
            view_formats: &[],
        },
    );

    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let in_area = |texture| TexelCopyTextureInfo {
        texture,
        mip_level: 0,
        origin: Origin3d { x: area.min.x, y: area.min.y, z: 0 },
        aspect: TextureAspect::All,
    };
    let area_size = Extent3d { width: area.width(), height: area.height(), depth_or_array_layers: 1 };
    let encoder = ctx.command_encoder();
    encoder.copy_texture_to_texture(in_area(main_texture), in_area(&layer.texture), area_size);
    {
        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("particle_effects"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &layer.default_view,
                depth_slice: None,
                resolve_target: None,
                ops: Operations { load: LoadOp::Load, store: StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        let pass_span = diagnostics.pass_span(&mut pass, "particle_effects");
        pass.set_scissor_rect(area.min.x, area.min.y, area.width(), area.height());
        pass.set_bind_group(0, &view_group, &[view_offset.offset]);
        pass.set_bind_group(1, &effect_group, &[]);
        pass.set_vertex_buffer(0, *vertices.slice(..));
        pass.set_vertex_buffer(1, *copies.slice(..));
        pass.set_index_buffer(*indices.slice(..), IndexFormat::Uint32);
        // Neighbours in the order with the same blending take one command, whatever triangles and copies they draw.
        let mut arguments_offset = 0;
        for draws in frame.draws.chunk_by(|a, b| a.blend == b.blend) {
            pass.set_pipeline(match draws[0].blend {
                EffectBlend::Over => over,
                EffectBlend::Multiply => multiply,
                EffectBlend::Screen => screen,
                EffectBlend::Subtract => subtract,
                EffectBlend::ReverseSubtract => reverse_subtract,
            });
            if let Some(arguments) = buffers.draws.buffer() {
                pass.multi_draw_indexed_indirect(arguments, arguments_offset, draws.len() as u32);
                arguments_offset += (draws.len() * size_of::<DrawIndexedIndirectArgs>()) as u64;
            } else {
                draws.iter().for_each(|draw| pass.draw_indexed(draw.indices.clone(), 0, draw.copies.clone()));
            }
        }
        pass_span.end(&mut pass);
    }
    encoder.copy_texture_to_texture(in_area(&layer.texture), in_area(main_texture), area_size);
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// What the pipeline of `blend` makes of a grey `ground` where the fragment shader puts out `out`, not clamped.
    pub fn blended(blend: EffectBlend, out: [f32; 4], ground: f32) -> [f32; 3] {
        let BlendComponent { src_factor, dst_factor, operation } = blend_state(blend).color;
        array::from_fn(|channel| {
            let scaled = |value: f32, factor: BlendFactor| value * match factor {
                BlendFactor::Zero => 0.0,
                BlendFactor::One => 1.0,
                BlendFactor::Src => out[channel],
                BlendFactor::OneMinusSrc => 1.0 - out[channel],
                BlendFactor::OneMinusSrcAlpha => 1.0 - out[3],
                other => panic!("{other:?} is not known here"),
            };
            let (source, destination) = (scaled(out[channel], src_factor), scaled(ground, dst_factor));
            match operation {
                BlendOperation::Add => source + destination,
                BlendOperation::Subtract => source - destination,
                BlendOperation::ReverseSubtract => destination - source,
                other => panic!("{other:?} is not known here"),
            }
        })
    }
}
