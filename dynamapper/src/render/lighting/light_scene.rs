//! The "uod" light cover (`LightCover::Uod`): no light is hidden for being covered; each glow is clipped pixel by
//! pixel, to the statics its light reaches.
//!
//! - **The light scene.** After the opaque pass, the art redraws its batches into an image the size of the view
//!   (`render_light_scene`, art/light_scene.wesl): for each pixel, the cell, the z and the class of the static drawn
//!   there, from the fragment whose depth is the one drawn. On a wall or a solid static the z is the height of the
//!   point of its face under the pixel, so a floor over a light cuts the wall it meets, and its top, its cap, is a
//!   floor at its top z (the static's tiledata height rides in its flags, `static_light_class_flags`). The land, the
//!   mobiles and whatever else is not a static leave 0, and so does a picture that stands in for an effect
//!   (`StaticVisualKind::EffectStandIn`), which is lit all over. The class comes from the tile flags
//!   (`static_light_class_flags`): a wall, a solid static, or any other (a floor, a roof, flat art).
//! - **The clip.** The glows, the clients' light sprites (`light_sprite_draw`) and Classic's light.mul lights
//!   (`LightClipMaterial`), read the light scene under each fragment and drop it where the light does not reach
//!   (art/light_clip.wesl): a floor, a roof or another static from `LIGHT_COVER_MIN_RISE` above the light up; a wall or
//!   a solid static from the light's ceiling up (the lowest floor or roof over it,
//!   `light_cover::static_light_ceiling_z`), or on a face turned away from it. It reads the texels a few pixels around
//!   too (`LIGHT_CLIP_EDGE_REACH`): a filtered static's blended edge leaves the static behind it in the light scene.
//!   The light's cell, z and ceiling ride in the glow's tag (`light_clip_tag`).
//! - **When they draw.** The glows draw after the light scene with no depth test: the clip stands in for it, and lets
//!   a room's glow reach the street in front of its wall. The light sprites of KR-like, Enhanced and UOD-Painterly,
//!   and Classic's light.mul lights, belong to the light buffer camera, which renders before the world view: it draws
//!   nothing itself then (no output, `client_night::sys_sync_light_buffer_camera`; `LightClipMode::Deferred`), and
//!   the world view clears the light buffer and draws them into it once the light scene is done
//!   (`render_deferred_light_sprites`), before the client night composite reads it.

use crate::console_logger::{self, LogAbout, LogSev};
use crate::render::picking::gpu_picking::{DrawPixelQuery, PICK_QUERY_GROUP};
use crate::render::statics::transparent_order::{drawn_batches, StaticTransparentBatchOrder};
use crate::render::view::camera::PlayerCamera;
use crate::render::lighting::client_night::{target_image_size, LightBufferCamera};
use crate::render::lighting::light_cover::LightCoverRule;
use crate::render::lighting::light_sprite_draw::LightSpriteMaterial;
use crate::render::uniform_state::UniformState;
use bevy::asset::AssetEventSystems;
use bevy::camera::{CameraOutputMode, CameraUpdateSystems, NormalizedRenderTarget};
use bevy::core_pipeline::core_3d::{main_opaque_pass_3d, main_transparent_pass_3d, Transparent3d};
use bevy::core_pipeline::Core3d;
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::{ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline, MaterialPlugin};
use bevy::prelude::*;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::erased_render_asset::prepare_erased_assets;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_asset::{prepare_assets, RenderAssets};
use bevy::render::render_phase::{DrawFunctions, ViewSortedRenderPhases};
use bevy::render::render_resource::*;
use bevy::render::sync_world::MainEntity;
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::texture::GpuImage;
use bevy::render::camera::ExtractedCamera;
use bevy::render::view::{ExtractedView, NoIndirectDrawing, ViewDepthStencilTexture};
use bevy::render::{Render, RenderApp, RenderSystems};
use bevy::shader::ShaderDefVal;
use bevy_egui::EguiPostUpdateSet;
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use uocf::enhanced::tileart::TaeFlag;

/// `SpriteInstance` and `GroundTileInstance::is_wet_flags` bit: the static is a wall to the light scene. Kept in
/// sync with art/light_scene.wesl.
pub(crate) const STATIC_FLAG_LIGHT_WALL: u32 = 1 << 13;
/// `SpriteInstance` and `GroundTileInstance::is_wet_flags` bit: the static is a solid block to the light scene. Kept
/// in sync with art/light_scene.wesl.
pub(crate) const STATIC_FLAG_LIGHT_BLOCK: u32 = 1 << 14;
/// `SpriteInstance::is_wet_flags` bits of a wall or a solid block: its tiledata height, `STATIC_LIGHT_HEIGHT_MASK`
/// from `STATIC_LIGHT_HEIGHT_SHIFT`, which tells its top (its cap) from its faces in the light scene. Kept in sync
/// with art/light_scene.wesl.
pub(crate) const STATIC_LIGHT_HEIGHT_SHIFT: u32 = 16;
pub(crate) const STATIC_LIGHT_HEIGHT_MASK: u32 = 0xff;
/// The statics that lie flat over the light's floor, or that a light shows through: never walls or blocks.
const LIGHT_SCENE_NEVER_SOLID_FLAGS: u64 = TaeFlag::Surface.bits() | TaeFlag::Roof.bits() | TaeFlag::Foliage.bits()
    | TaeFlag::Transparent.bits() | TaeFlag::Translucent.bits();

/// The light scene's texel: cell x, cell y, z and code (art/light_scene.wesl).
const LIGHT_SCENE_FORMAT: TextureFormat = TextureFormat::Rgba16Uint;
/// The light scene's side until the world camera's target size is known.
const INITIAL_LIGHT_SCENE_SIDE: u32 = 1;
/// The fragment entry point of the art shaders' light scene pipelines.
const LIGHT_SCENE_ENTRY: &str = "light_scene_fragment";

/// The clip, and the fragment shader of Classic's light.mul lights.
const LIGHT_CLIP_SHADER: &str = "shaders/world/art/light_clip.wesl";
/// The light clip tag's fields (art/light_clip.wesl): the light's cell from the cell under the quad's origin, x then
/// y, each in `LIGHT_CLIP_CELL_BITS` signed bits; then its z and its ceiling, each in `LIGHT_CLIP_Z_BITS` signed bits
/// holding `LIGHT_CLIP_Z_MIN` to `LIGHT_CLIP_Z_MAX`.
const LIGHT_CLIP_CELL_BITS: u32 = 5;
const LIGHT_CLIP_DY_SHIFT: u32 = LIGHT_CLIP_CELL_BITS;
const LIGHT_CLIP_Z_BITS: u32 = uocf::world_z::WORLD_Z_BITS;
const LIGHT_CLIP_Z_SHIFT: u32 = 2 * LIGHT_CLIP_CELL_BITS;
const LIGHT_CLIP_CEILING_SHIFT: u32 = LIGHT_CLIP_Z_SHIFT + LIGHT_CLIP_Z_BITS;
const LIGHT_CLIP_CELL_MASK: u32 = (1 << LIGHT_CLIP_CELL_BITS) - 1;
const LIGHT_CLIP_Z_MASK: u32 = (1 << LIGHT_CLIP_Z_BITS) - 1;
/// The light clip tag's bit of a light outside the player's cave, whose colour fades as the scene's there (art/depth.wesl
/// `cave_outside_desaturated`). It is not darkened: the light buffer it draws into multiplies the scene, darkened to
/// `CAVE_OUTSIDE_SHADE` already.
const LIGHT_CLIP_CAVE_OUTSIDE: u32 = 1 << (LIGHT_CLIP_CEILING_SHIFT + LIGHT_CLIP_Z_BITS);
const _: () = assert!(LIGHT_CLIP_CEILING_SHIFT + LIGHT_CLIP_Z_BITS < u32::BITS, "the cave bit fits the tag");
/// The farthest a light's cell may lie from the cell under its quad's origin, along each axis: the sprites the
/// tileart's offsets throw farthest land about 5 cells away.
const LIGHT_CLIP_CELL_REACH: i32 = (1 << (LIGHT_CLIP_CELL_BITS - 1)) - 1;
/// The z range the tag's z and ceiling hold: `light_clip_tag` clamps to it.
const LIGHT_CLIP_Z_MIN: i16 = uocf::world_z::WORLD_Z_MIN;
const LIGHT_CLIP_Z_MAX: i16 = uocf::world_z::WORLD_Z_MAX;
/// The ceiling of a light with nothing over it.
const LIGHT_CLIP_NO_CEILING: i16 = LIGHT_CLIP_Z_MIN;

/// The light scene class bits of a static with tile flags `flags` and tiledata height `height`:
/// `STATIC_FLAG_LIGHT_WALL` for a wall, `STATIC_FLAG_LIGHT_BLOCK` for another impassable static, each with its
/// height (`STATIC_LIGHT_HEIGHT_SHIFT`), and none for a floor, a roof, foliage, a see-through static or anything a
/// light shows on from above.
pub(crate) fn static_light_class_flags(flags: u64, height: i8) -> u32 {
    let class = if flags & LIGHT_SCENE_NEVER_SOLID_FLAGS != 0 {
        0
    } else if flags & TaeFlag::Wall.bits() != 0 {
        STATIC_FLAG_LIGHT_WALL
    } else if flags & TaeFlag::Impassable.bits() != 0 {
        STATIC_FLAG_LIGHT_BLOCK
    } else {
        0
    };
    if class == 0 {
        return 0;
    }
    class | (height.max(0) as u32 & STATIC_LIGHT_HEIGHT_MASK) << STATIC_LIGHT_HEIGHT_SHIFT
}

/// The tag of a clipped glow whose quad sits at `origin`: its light's cell (`tile_x`, `tile_y`), from the cell
/// under the origin, its z and its ceiling (`light_cover::static_light_ceiling_z`), and whether it is outside the
/// player's cave (`LIGHT_CLIP_CAVE_OUTSIDE`). A cell beyond `LIGHT_CLIP_CELL_REACH` is clamped to it.
pub(crate) fn light_clip_tag(tile_x: u32, tile_y: u32, z: i16, ceiling: Option<i16>, cave_outside: bool, origin: Vec3)
    -> u32 {
    // Two's complement in the field's bits.
    let z_field = |z: i16| z.clamp(LIGHT_CLIP_Z_MIN, LIGHT_CLIP_Z_MAX) as u32 & LIGHT_CLIP_Z_MASK;
    let offset = |tile: u32, origin: f32| {
        let offset = i64::from(tile) - origin.floor() as i64;
        let clamped = offset.clamp(-i64::from(LIGHT_CLIP_CELL_REACH) - 1, i64::from(LIGHT_CLIP_CELL_REACH));
        clamped as u32 & LIGHT_CLIP_CELL_MASK
    };
    offset(tile_x, origin.x)
        | offset(tile_y, origin.z) << LIGHT_CLIP_DY_SHIFT
        | z_field(z) << LIGHT_CLIP_Z_SHIFT
        | z_field(ceiling.unwrap_or(LIGHT_CLIP_NO_CEILING)) << LIGHT_CLIP_CEILING_SHIFT
        | if cave_outside { LIGHT_CLIP_CAVE_OUTSIDE } else { 0 }
}

/// The light scene image, and whether the glows read it: the light buffer is drawn and the light cover is "uod".
/// `render_light_scene` draws it only with a glow on screen.
#[derive(Resource, Clone, ExtractResource)]
#[extract_app(RenderApp)]
pub struct LightScene {
    pub image: Handle<Image>,
    pub active: bool,
    /// Whether one of the clients' light sprites is on screen (`light_sprite_draw`), `None` with none loaded: the glows
    /// are then Classic's lights, which the light buffer camera's view tells.
    pub sprites_in_view: Option<bool>,
}

/// How a glow's material draws, and the pipeline variant that takes (`specialize_light_clip`).
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LightClipMode {
    /// Whole, by the light buffer camera's own pass: the "classicuo" and "clients" light covers.
    #[default]
    Unclipped,
    /// Clipped, by `render_deferred_light_sprites` and nothing in its own pass: the "uod" light cover.
    Deferred,
}

impl LightClipMode {
    pub fn of(rule: LightCoverRule) -> Self {
        if rule == LightCoverRule::Uod { Self::Deferred } else { Self::Unclipped }
    }
}

/// The material of Classic's light.mul lights.
pub type LightClipMaterial = ExtendedMaterial<StandardMaterial, LightClipExtension>;

/// Makes `descriptor`, a glow's pipeline, draw as `mode` gives.
pub(super) fn specialize_light_clip(descriptor: &mut RenderPipelineDescriptor, mode: LightClipMode) {
    let depth_compare = match mode {
        LightClipMode::Unclipped => return,
        LightClipMode::Deferred => CompareFunction::Never,
    };
    if let Some(fragment) = descriptor.fragment.as_mut() {
        fragment.shader_defs.push(ShaderDefVal::Bool("LIGHT_CLIP".into(), true));
    }
    if let Some(depth_stencil) = descriptor.depth_stencil.as_mut() {
        depth_stencil.depth_compare = Some(depth_compare);
        depth_stencil.depth_write_enabled = Some(false);
    }
}

impl From<&LightClipExtension> for LightClipMode {
    fn from(material: &LightClipExtension) -> Self {
        material.mode
    }
}

/// What Classic's lights add to Bevy's unlit StandardMaterial: the light scene they read, and how they draw.
#[derive(Asset, AsBindGroup, TypePath, Clone)]
#[bind_group_data(LightClipMode)]
pub struct LightClipExtension {
    #[texture(100, sample_type = "u_int")]
    pub scene: Handle<Image>,
    pub mode: LightClipMode,
}

impl MaterialExtension for LightClipExtension {
    fn fragment_shader() -> bevy::shader::ShaderRef {
        LIGHT_CLIP_SHADER.into()
    }

    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        specialize_light_clip(descriptor, key.bind_group_data);
        Ok(())
    }
}

pub(crate) fn install(app: &mut App) {
    app.add_plugins((
        MaterialPlugin::<LightClipMaterial>::default(),
        ExtractResourcePlugin::<LightScene>::default(),
    ))
    .add_systems(Startup, sys_setup_light_scene)
    // The same frame's light cover as the light buffer camera's (`client_night::ClientNightLightingPlugin`). A resized
    // image and the materials that bind it reach the render world in one frame.
    .add_systems(
        PostUpdate,
        sys_sync_light_scene_image
            .after(CameraUpdateSystems)
            .before(AssetEventSystems)
            .before(EguiPostUpdateSet::EndPass),
    );
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
    render_app
        .init_resource::<LightScenePipelines>()
        // There the materials are prepared after the image: prepared before it, one would keep the old size's texture.
        // Bevy gives the two no order, so a system that does nothing holds it.
        .add_systems(
            Render,
            (|| {})
                .in_set(RenderSystems::PrepareAssets)
                .after(prepare_assets::<GpuImage>)
                .before(prepare_erased_assets::<MeshMaterial3d<LightClipMaterial>>)
                .before(prepare_erased_assets::<MeshMaterial3d<LightSpriteMaterial>>),
        )
        .add_systems(
            Core3d,
            (render_light_scene, render_deferred_light_sprites)
                .chain()
                .after(main_opaque_pass_3d)
                .before(main_transparent_pass_3d),
        );
}

fn sys_setup_light_scene(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    let image =
        Image::new_target_texture(INITIAL_LIGHT_SCENE_SIDE, INITIAL_LIGHT_SCENE_SIDE, LIGHT_SCENE_FORMAT, None);
    commands.insert_resource(LightScene { image: images.add(image), active: false, sprites_in_view: None });
}

/// Keeps the light scene active while the light buffer is drawn under the "uod" light cover, at the world camera's
/// target size. A resized image is a new texture, which the glow materials bind anew.
fn sys_sync_light_scene_image(
    scene: Option<ResMut<LightScene>>,
    uniform_state: Res<UniformState>,
    mut images: ResMut<Assets<Image>>,
    mut light_materials: ResMut<Assets<LightClipMaterial>>,
    mut sprite_materials: ResMut<Assets<LightSpriteMaterial>>,
    world_cameras: Query<&Camera, (With<PlayerCamera>, Without<LightBufferCamera>)>,
    light_cameras: Query<&Camera, With<LightBufferCamera>>,
) {
    let (Some(mut scene), Ok(world_camera)) = (scene, world_cameras.single()) else {
        return;
    };
    let light_buffer_drawn = light_cameras.iter().any(|camera| camera.is_active);
    let active = light_buffer_drawn && LightClipMode::of(uniform_state.light_cover_rule()) == LightClipMode::Deferred;
    if scene.active != active {
        scene.active = active;
    }
    let Some(extent) = target_image_size(world_camera).filter(|_| active) else {
        return;
    };
    if images.get(&scene.image).is_some_and(|image| image.texture_descriptor.size != extent)
        && let Some(mut image) = images.get_mut(&scene.image)
    {
        image.resize(extent);
        for (_, material) in light_materials.iter_mut() {
            material.extension.scene = scene.image.clone();
        }
        for (_, material) in sprite_materials.iter_mut() {
            material.scene = scene.image.clone();
        }
    }
}

/// A pipeline derived from the art's or the light sprites'.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum DerivedPipeline {
    /// `light_scene_pipeline`, over a multisampled depth or not.
    LightScene { multisampled: bool },
    /// `deferred_sprite_pipeline`.
    DeferredSprite,
}

/// The derived pipelines by original, `None` where the original has none.
#[derive(Resource, Default)]
struct LightScenePipelines(Mutex<HashMap<(CachedRenderPipelineId, DerivedPipeline), Option<CachedRenderPipelineId>>>);

fn light_scene_layout(multisampled: bool) -> BindGroupLayoutDescriptor {
    BindGroupLayoutDescriptor::new("light scene depth", &[BindGroupLayoutEntry {
        binding: 0,
        visibility: ShaderStages::FRAGMENT,
        ty: BindingType::Texture {
            sample_type: TextureSampleType::Depth,
            view_dimension: TextureViewDimension::D2,
            multisampled,
        },
        count: None,
    }])
}

/// An art pipeline as the light scene draws it: its light scene entry into `LIGHT_SCENE_FORMAT`, single-sampled, the
/// view's depth bound in the picking query's group (`PICK_QUERY_GROUP`) in place of a depth attachment.
fn light_scene_pipeline(
    cache: &PipelineCache,
    original: CachedRenderPipelineId,
    multisampled: bool,
) -> Option<CachedRenderPipelineId> {
    let mut descriptor = cache.get_render_pipeline_descriptor(original).clone();
    descriptor.label = Some("light scene".into());
    assert_eq!(descriptor.layout.len(), PICK_QUERY_GROUP as usize, "the art pipelines end at the material group");
    descriptor.layout.push(light_scene_layout(multisampled));
    let defs = [
        ShaderDefVal::Bool("LIGHT_SCENE".into(), true),
        ShaderDefVal::Bool("LIGHT_SCENE_MSAA".into(), multisampled),
    ];
    descriptor.vertex.shader_defs.extend(defs.clone());
    let fragment = descriptor.fragment.as_mut()?;
    fragment.entry_point = Some(LIGHT_SCENE_ENTRY.into());
    fragment.shader_defs.extend(defs);
    fragment.targets = vec![Some(ColorTargetState { format: LIGHT_SCENE_FORMAT, blend: None, write_mask: ColorWrites::ALL })];
    descriptor.depth_stencil = None;
    descriptor.multisample = MultisampleState::default();
    Some(cache.queue_render_pipeline(descriptor))
}

/// A light sprite's pipeline as the world view draws it into the light buffer, `None` for a pipeline that is not a
/// deferred glow's (`LightClipMode::Deferred`): without the depth test that kept it out of its own pass, into
/// `format`.
fn deferred_sprite_pipeline(
    cache: &PipelineCache,
    original: CachedRenderPipelineId,
    format: TextureFormat,
) -> Option<CachedRenderPipelineId> {
    let mut descriptor = cache.get_render_pipeline_descriptor(original).clone();
    let deferred = descriptor.depth_stencil.as_ref().and_then(|depth| depth.depth_compare) == Some(CompareFunction::Never);
    if !deferred {
        return None;
    }
    descriptor.label = Some("deferred light sprite".into());
    descriptor.depth_stencil = None;
    for target in descriptor.fragment.as_mut()?.targets.iter_mut().flatten() {
        target.format = format;
    }
    Some(cache.queue_render_pipeline(descriptor))
}

/// The light scene: the world view's static batches redrawn after its opaque pass, each fragment that drew its
/// pixel writing its static's texel. The light buffer camera's view holds no statics.
fn render_light_scene(
    world: &World,
    view: ViewQuery<(&ExtractedView, &ViewDepthStencilTexture), Without<LightBufferCamera>>,
    scene: Option<Res<LightScene>>,
    images: Res<RenderAssets<GpuImage>>,
    pipelines: Res<LightScenePipelines>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    phases: Res<ViewSortedRenderPhases<Transparent3d>>,
    batches: Query<&MainEntity, With<StaticTransparentBatchOrder>>,
    light_views: Query<&ExtractedView, With<LightBufferCamera>>,
    mut context: RenderContext,
) {
    let Some(scene) = scene.filter(|scene| scene.active) else { return };
    let Some(target) = images.get(&scene.image) else { return };
    let view_entity = view.entity();
    let (extracted, depth) = view.into_inner();
    let Some(phase) = phases.get(&extracted.retained_view_entity) else { return };
    let size = depth.texture().size();
    // Until the image takes the view's size the glows go unclipped (light_clip.wesl).
    if target.size_2d() != UVec2::new(size.width, size.height) {
        return;
    }
    let multisampled = depth.texture().sample_count() > 1;
    // The phase items name their batch by its main world entity, as `gpu_picking` reads them.
    let batches = batches.iter().copied().collect::<HashSet<_>>();
    let items = {
        let mut derived = pipelines.0.lock().unwrap();
        drawn_batches(phase.items.values())
            .filter(|item| batches.contains(&item.entity.1))
            .filter_map(|item| {
                let pipeline = (*derived
                    .entry((item.pipeline, DerivedPipeline::LightScene { multisampled }))
                    .or_insert_with(|| light_scene_pipeline(&cache, item.pipeline, multisampled)))?;
                cache.get_render_pipeline(pipeline).is_some().then_some((item, pipeline))
            })
            .collect::<Vec<_>>()
    };
    // Only the glows read it: with none on screen it is not drawn. Its pipelines are requested above all the same, so
    // that the first light on screen does not wait for them.
    let glow_in_view = || light_views.iter().any(|light_view| {
        phases.get(&light_view.retained_view_entity).is_some_and(|phase| !phase.items.is_empty())
    });
    if !scene.sprites_in_view.unwrap_or_else(glow_in_view) {
        return;
    }
    let layout = cache.get_bind_group_layout(&light_scene_layout(multisampled));
    let depth_group = device.create_bind_group("light scene depth", &layout, &[BindGroupEntry {
        binding: 0,
        resource: BindingResource::TextureView(&depth.attachment.texture.default_view),
    }]);
    let draw_functions = world.resource::<DrawFunctions<Transparent3d>>();
    let mut functions = draw_functions.write();
    functions.prepare(world);
    let draw_id = functions.id::<DrawPixelQuery>();
    let diagnostics = context.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let mut pass = context.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("light_scene"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: &target.texture_view,
            depth_slice: None,
            resolve_target: None,
            ops: Operations { load: LoadOp::Clear(wgpu::Color::TRANSPARENT), store: StoreOp::Store },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    let pass_span = diagnostics.pass_span(&mut pass, "light_scene");
    pass.set_bind_group(PICK_QUERY_GROUP as usize, &depth_group, &[]);
    for (original, pipeline) in items {
        let item = Transparent3d {
            pipeline,
            sorting_info: original.sorting_info,
            distance: original.distance,
            entity: original.entity,
            draw_function: draw_id,
            batch_range: original.batch_range.clone(),
            extra_index: original.extra_index.clone(),
            indexed: original.indexed,
        };
        if let Some(draw) = functions.get_mut(draw_id)
            && let Err(error) = draw.draw(world, &mut pass, view_entity, &item)
        {
            error!("Light scene draw failed: {error:?}");
            break;
        }
    }
    pass_span.end(&mut pass);
}

/// The glows of the light buffer camera's view, clipped by the light scene: drawn into the light buffer after it, from
/// the world view's graph, as the light buffer camera renders first. Only the first item of each batch draws
/// (`drawn_batches`): Classic's lights batch, and the items a batch covers keep the batch range and the indirect
/// parameters index of an earlier frame, which pointed past the end of this frame's buffer in the first frames of a
/// start, an indirect draw wgpu refuses and Bevy quits on.
///
/// It clears the light buffer first, also with no light to draw: the camera, with no output, does not.
///
/// The replay needs indirect drawing on the light buffer camera: it draws the batches as Bevy prepared them for that
/// camera's transparent pass, by their batch ranges and indirect parameters indices. With `NoIndirectDrawing` on its
/// view, from the camera or from a GPU that cannot cull (`extract_cameras` adds it then), the glows draw nothing and
/// the night's light pools vanish without an error, so the replay warns once.
fn render_deferred_light_sprites(
    world: &World,
    _world_view: ViewQuery<&ExtractedView, Without<LightBufferCamera>>,
    scene: Option<Res<LightScene>>,
    light_views: Query<(Entity, &ExtractedView, &ExtractedCamera, Has<NoIndirectDrawing>), With<LightBufferCamera>>,
    images: Res<RenderAssets<GpuImage>>,
    pipelines: Res<LightScenePipelines>,
    cache: Res<PipelineCache>,
    phases: Res<ViewSortedRenderPhases<Transparent3d>>,
    mut warned_no_indirect: Local<bool>,
    mut context: RenderContext,
) {
    let Ok((light_view, extracted, camera, no_indirect)) = light_views.single() else { return };
    // Under the other light covers the camera's own pass draws them, and its blit writes the image.
    if !matches!(camera.output_mode, CameraOutputMode::Skip) {
        return;
    }
    if no_indirect && !*warned_no_indirect {
        *warned_no_indirect = true;
        console_logger::one(
            LogSev::Warn,
            LogAbout::Renderer,
            "The light buffer camera draws without indirect drawing (NoIndirectDrawing, or a GPU without GPU culling): \
             the client light sprites draw nothing, and the night's light pools are missing.",
        );
    }
    let Some(NormalizedRenderTarget::Image(target)) = &camera.target else { return };
    let Some(output) = images.get(&target.handle) else { return };
    let format = output.view_format();
    let scene_active = scene.is_some_and(|scene| scene.active);
    let items = if let Some(phase) = phases.get(&extracted.retained_view_entity).filter(|_| scene_active) {
        let mut derived = pipelines.0.lock().unwrap();
        drawn_batches(phase.items.values())
            .filter_map(|item| {
                let pipeline = (*derived
                    .entry((item.pipeline, DerivedPipeline::DeferredSprite))
                    .or_insert_with(|| deferred_sprite_pipeline(&cache, item.pipeline, format)))?;
                cache.get_render_pipeline(pipeline).is_some().then_some((item, pipeline))
            })
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let draw_functions = world.resource::<DrawFunctions<Transparent3d>>();
    let mut functions = draw_functions.write();
    functions.prepare(world);
    let diagnostics = context.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let mut pass = context.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("deferred_light_sprites"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: &output.texture_view,
            depth_slice: None,
            resolve_target: None,
            // Cleared here, with no sprite on screen too: nothing else writes the image.
            ops: Operations { load: LoadOp::Clear(wgpu::Color::TRANSPARENT), store: StoreOp::Store },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    let pass_span = diagnostics.pass_span(&mut pass, "deferred_light_sprites");
    for (original, pipeline) in items {
        let item = Transparent3d {
            pipeline,
            sorting_info: original.sorting_info,
            distance: original.distance,
            entity: original.entity,
            draw_function: original.draw_function,
            batch_range: original.batch_range.clone(),
            extra_index: original.extra_index.clone(),
            indexed: original.indexed,
        };
        if let Some(draw) = functions.get_mut(item.draw_function)
            && let Err(error) = draw.draw(world, &mut pass, light_view, &item)
        {
            error!("Deferred light sprite draw failed: {error:?}");
            break;
        }
    }
    pass_span.end(&mut pass);
}

#[cfg(test)]
mod tests {
    use super::*;

    const WALL: u64 = TaeFlag::Wall.bits() | TaeFlag::Impassable.bits();
    const ROOF: u64 = TaeFlag::Roof.bits() | TaeFlag::Impassable.bits();
    const FLOOR: u64 = TaeFlag::Surface.bits() | TaeFlag::Impassable.bits();
    const TREE: u64 = TaeFlag::Background.bits() | TaeFlag::Impassable.bits();
    const LEAVES: u64 = TaeFlag::Foliage.bits() | TaeFlag::Impassable.bits();
    const WINDOW: u64 = WALL | TaeFlag::Window.bits();

    /// Walls (with their windows and doors) are walls; other solid statics, such as a tree's trunk, blocks; floors,
    /// roofs, foliage and passable statics neither.
    #[test]
    fn statics_take_their_light_scene_class_from_their_flags() {
        let class = |flags| static_light_class_flags(flags, 0);
        assert_eq!(class(WALL), STATIC_FLAG_LIGHT_WALL);
        assert_eq!(class(WINDOW), STATIC_FLAG_LIGHT_WALL);
        assert_eq!(class(TREE), STATIC_FLAG_LIGHT_BLOCK);
        for flags in [ROOF, FLOOR, LEAVES, 0, TaeFlag::Transparent.bits() | TaeFlag::Impassable.bits()] {
            assert_eq!(class(flags), 0, "{flags:#x}");
        }
    }

    /// The height of a wall or a block, which art/light_scene.wesl reads to tell its cap from its faces, rides in its
    /// own bits; the other statics carry none, and a negative height reads as none.
    #[test]
    fn walls_and_blocks_carry_their_tiledata_height() {
        let height = |bits: u32| bits >> STATIC_LIGHT_HEIGHT_SHIFT & STATIC_LIGHT_HEIGHT_MASK;
        // The lower wall of Britain's torch walkway (map 1, 1391,1567: 0x0084 at z 30, height 22).
        let wall = static_light_class_flags(WALL, 22);
        assert_eq!(wall & !(STATIC_LIGHT_HEIGHT_MASK << STATIC_LIGHT_HEIGHT_SHIFT), STATIC_FLAG_LIGHT_WALL);
        assert_eq!(height(wall), 22);
        assert_eq!(height(static_light_class_flags(TREE, i8::MAX)), i8::MAX as u32);
        assert_eq!(height(static_light_class_flags(WALL, -3)), 0);
        assert_eq!(static_light_class_flags(FLOOR, 22), 0);
        // Above the other is_wet_flags bits, the class bits the highest of them.
        assert!(STATIC_FLAG_LIGHT_BLOCK < 1 << STATIC_LIGHT_HEIGHT_SHIFT);
    }

    /// The fields light_clip.wesl unpacks: signed cell offsets from the cell under the origin, the z and the ceiling.
    fn unpack(tag: u32) -> (i32, i32, i16, i16) {
        let signed = |shift: u32, bits: u32| (((tag >> shift) & ((1 << bits) - 1)) as i32) << (32 - bits) >> (32 - bits);
        let z = |shift: u32| signed(shift, LIGHT_CLIP_Z_BITS) as i16;
        (signed(0, LIGHT_CLIP_CELL_BITS), signed(LIGHT_CLIP_DY_SHIFT, LIGHT_CLIP_CELL_BITS), z(LIGHT_CLIP_Z_SHIFT),
            z(LIGHT_CLIP_CEILING_SHIFT))
    }

    #[test]
    fn the_light_clip_tag_carries_the_cell_z_and_ceiling() {
        // A sprite thrown by the tileart's default offsets, (-5, -4), up and to the left of its item.
        let tag = light_clip_tag(1407, 1596, -12, Some(70), false, Vec3::new(1402.3, 9.0, 1592.9));
        assert_eq!(unpack(tag), (5, 4, -12, 70));
        let tag = light_clip_tag(1407, 1596, 50, None, false, Vec3::new(1407.5, 4.6, 1596.5));
        assert_eq!(unpack(tag), (0, 0, 50, LIGHT_CLIP_NO_CEILING));
        let tag = light_clip_tag(10, 10, 0, None, false, Vec3::new(12.5, 0.0, 11.0));
        assert_eq!(unpack(tag), (-2, -1, 0, LIGHT_CLIP_NO_CEILING));
        assert_eq!(tag & LIGHT_CLIP_CAVE_OUTSIDE, 0);
        // Outside the player's cave: the other fields stay.
        let tag = light_clip_tag(1407, 1596, -12, Some(-1), true, Vec3::new(1402.3, 9.0, 1592.9));
        assert_eq!(unpack(tag), (5, 4, -12, -1));
        assert_ne!(tag & LIGHT_CLIP_CAVE_OUTSIDE, 0);
    }

    /// The tag holds the world's whole z range, a ceiling over the highest light too, and clamps beyond it.
    #[test]
    fn the_light_clip_tag_holds_the_world_z() {
        use uocf::world_z::{WORLD_Z_MAX, WORLD_Z_MIN};
        let origin = Vec3::new(1407.5, 0.0, 1596.5);
        for (z, ceiling) in [(WORLD_Z_MIN, Some(WORLD_Z_MIN + 1)), (-129, Some(128)), (128, Some(WORLD_Z_MAX)),
            (WORLD_Z_MAX, None)]
        {
            let tag = light_clip_tag(1407, 1596, z, ceiling, true, origin);
            assert_eq!(unpack(tag), (0, 0, z, ceiling.unwrap_or(LIGHT_CLIP_NO_CEILING)));
            assert_ne!(tag & LIGHT_CLIP_CAVE_OUTSIDE, 0);
        }
        let tag = light_clip_tag(1407, 1596, WORLD_Z_MAX + 1, Some(WORLD_Z_MIN - 1), false, origin);
        assert_eq!(unpack(tag), (0, 0, WORLD_Z_MAX, WORLD_Z_MIN));
    }

    #[test]
    fn a_light_cell_beyond_the_tag_reach_is_clamped() {
        let tag = light_clip_tag(100, 0, 0, None, false, Vec3::new(0.0, 0.0, 200.0));
        assert_eq!(unpack(tag), (LIGHT_CLIP_CELL_REACH, -LIGHT_CLIP_CELL_REACH - 1, 0, LIGHT_CLIP_NO_CEILING));
    }
}
