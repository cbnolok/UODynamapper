//! The land pipelines of the render styles not drawn, compiled before a switch needs them.
//!
//! The land's pipeline holds only the code of its style (`LandMaterialKey`, mesh_material.rs), so a switch to another
//! style needs another pipeline, and until it compiles Bevy skips the land's draws: 2 to 4 s with a cold driver cache,
//! about 0.2 s with a warm one. The Shading window publishes the key each other style would load at the active time
//! of day ([`RenderStyleLandKeys`]), and once the land's own pipeline is ready and no pipeline is left compiling, the
//! render world queues those pipelines, one at a time: Bevy compiles the queued pipelines one after another (one
//! thread, `app.rs`), so the first land pipeline waits behind none of them, and a pipeline queued later behind one at
//! most. A switch then finds its pipeline compiled.
//!
//! The pipelines are requested as Bevy's own specialization requests the land's, through the material's
//! `base_specialize`, for the land's mesh key in the view that draws it, which only Bevy's `specialize_material_meshes`
//! computes: [`land_mesh_key`] repeats it, and the precompile runs only while the land's own pipeline is found under
//! it. The blended copies of the land's material (terrain/cave_mouth_veil.rs) and the debug override's keys compile
//! when drawn, and an export, which draws one style, publishes no keys.

use bevy::ecs::system::SystemState;
use bevy::material::key::{ErasedMaterialKey, ErasedMaterialPipelineKey, ErasedMeshPipelineKey};
use bevy::material::MaterialProperties;
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::{
    alpha_mode_pipeline_key, MaterialPipelineSpecializer, MeshPipelineKey, PreparedMaterial,
    RenderMaterialInstances, RenderMeshInstances, SpecializedMaterialPipelineCache, ViewKeyCache,
};
use bevy::prelude::*;
use bevy::render::erased_render_asset::ErasedRenderAssets;
use bevy::render::mesh::RenderMesh;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{AsBindGroup, PipelineCache, SpecializedMeshPipelines};
use bevy::render::sync_world::MainEntity;
use bevy::render::view::{Msaa, RetainedViewEntity};
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderSystems};
use std::sync::Arc;
use super::draw_mesh::SharedLandMaterial;
use super::mesh_material::{LandCustomMeshMaterial, LandMaterialKey};
use crate::prelude::*;

/// The land's pipeline key in each render style but the active one, at the active time of day: what a switch to it
/// would load. The Shading window keeps it (`ui/dialogs/shading.rs`).
#[derive(Resource, Clone, Default, PartialEq)]
pub struct RenderStyleLandKeys(pub Vec<LandMaterialKey>);

/// The material key of the land's whole material: the standard material's and the land extension's.
type LandBindGroupData = <LandCustomMeshMaterial as AsBindGroup>::Data;

pub(crate) fn install(app: &mut App) {
    app.init_resource::<RenderStyleLandKeys>();
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
    render_app.init_resource::<LandStylePrecompile>()
        .add_systems(ExtractSchedule, sys_extract_render_style_land_keys)
        .add_systems(Render, sys_precompile_land_styles.in_set(RenderSystems::Queue)
            .run_if(|precompile: Res<LandStylePrecompile>| precompile.pending));
}

/// The render world's copy of the keys, and whether some may still lack their pipeline.
#[derive(Resource, Default)]
struct LandStylePrecompile {
    material: AssetId<LandCustomMeshMaterial>,
    keys: Vec<LandMaterialKey>,
    pending: bool,
    /// A land entity and the view that draws it, found once and kept while it stays.
    land: Option<(RetainedViewEntity, MainEntity)>,
}

fn sys_extract_render_style_land_keys(
    mut precompile: ResMut<LandStylePrecompile>,
    keys: Extract<Res<RenderStyleLandKeys>>,
    material: Extract<Option<Res<SharedLandMaterial>>>,
) {
    let Some(material) = material.as_ref() else { return };
    if keys.is_changed() || material.is_changed() {
        precompile.material = material.0.id();
        precompile.keys.clone_from(&keys.0);
        precompile.pending = true;
    }
}

/// The land's mesh pipeline key in a view, as `specialize_material_meshes` (bevy_pbr material.rs) makes it for an
/// entity without lightmap, visibility range dither or motion vectors, which the land has none of.
fn land_mesh_key(view_key: MeshPipelineKey, mesh: &RenderMesh, material: &MaterialProperties) -> MeshPipelineKey {
    let mut material_bits: MeshPipelineKey = material.mesh_pipeline_key_bits.downcast();
    material_bits.insert(alpha_mode_pipeline_key(material.alpha_mode, &Msaa::from_samples(view_key.msaa_samples())));
    view_key | MeshPipelineKey::from_bits_retain(mesh.key_bits.bits()) | material_bits
}

/// Queues the next style's land pipeline not compiled yet, once the land's own pipeline is ready and no pipeline is
/// left compiling; none once each key has its pipeline.
fn sys_precompile_land_styles(
    world: &mut World,
    state: &mut SystemState<(
        ResMut<LandStylePrecompile>,
        Res<PipelineCache>,
        Res<SpecializedMaterialPipelineCache>,
        Res<RenderMaterialInstances>,
        Res<RenderMeshInstances>,
        Res<RenderAssets<RenderMesh>>,
        Res<ErasedRenderAssets<PreparedMaterial>>,
        Res<ViewKeyCache>,
        Res<SpecializedMeshPipelines<MaterialPipelineSpecializer>>,
    )>,
) {
    let request = {
        let Ok((mut precompile, pipeline_cache, view_pipelines, material_instances, mesh_instances, meshes, materials,
            view_keys, mesh_pipelines)) = state.get_mut(world)
        else {
            return;
        };
        if pipeline_cache.waiting_pipelines().next().is_some() {
            return;
        }
        let material_id = precompile.material.untyped();
        let is_land = |entity: &MainEntity| {
            material_instances.instances.get(entity).is_some_and(|instance| instance.asset_id == material_id)
        };
        let land_pipeline = |(view, entity): (RetainedViewEntity, MainEntity)| {
            view_pipelines.get(&view)?.get(&entity).copied().filter(|_| is_land(&entity))
        };
        // The land kept from an earlier frame, else any drawn.
        let land = precompile.land.filter(|&land| land_pipeline(land).is_some()).or_else(|| {
            view_pipelines.iter().find_map(|(view, entities)| {
                entities.keys().find(|entity| is_land(entity)).map(|entity| (*view, *entity))
            })
        });
        precompile.land = land;
        let Some((view, entity)) = land else { return };
        let Some(pipeline) = land_pipeline((view, entity)) else { return };
        if pipeline_cache.get_render_pipeline(pipeline).is_none() {
            return;
        }
        let (Some(view_key), Some(mesh), Some(material)) = (
            view_keys.get(&view),
            mesh_instances.render_mesh_queue_data(entity).and_then(|instance| meshes.get(instance.mesh_asset_id())),
            materials.get(material_id),
        ) else {
            return;
        };
        let mesh_key = ErasedMeshPipelineKey::new(land_mesh_key(*view_key, mesh, &material.properties));
        let pipeline_key = |material_key| ErasedMaterialPipelineKey {
            mesh_key: mesh_key.clone(),
            material_key,
            type_id: material_id.type_id(),
        };
        if mesh_pipelines.get_pipeline(&pipeline_key(material.properties.material_key.clone()), &mesh.layout)
            != Some(pipeline)
        {
            precompile.pending = false;
            console_logger::one(LogSev::Warn, LogAbout::RenderWorldLand,
                "The land's pipeline is not under the mesh key the style precompile makes (bevy_pbr changed?): the \
                 other render styles' land pipelines compile when a switch needs them.");
            return;
        }
        let drawn: LandBindGroupData = material.properties.material_key.to_key();
        let missing = precompile.keys.iter().map(|&key| {
            let mut data = drawn;
            data.extension = key;
            pipeline_key(ErasedMaterialKey::new(data))
        }).find(|key| mesh_pipelines.get_pipeline(key, &mesh.layout).is_none());
        let Some(key) = missing else {
            precompile.pending = false;
            return;
        };
        (key, mesh.layout.clone(), material.properties.clone())
    };
    let (key, layout, properties): (_, MeshVertexBufferLayoutRef, Arc<MaterialProperties>) = request;
    let Some(base_specialize) = properties.base_specialize else { return };
    if let Err(error) = base_specialize(world, key, &layout, &properties) {
        world.resource_mut::<LandStylePrecompile>().pending = false;
        console_logger::one(LogSev::Warn, LogAbout::RenderWorldLand,
            &format!("Another render style's land pipeline was refused: {error}"));
    }
}
