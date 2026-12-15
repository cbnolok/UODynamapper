pub mod cave_mouth_veil;
pub mod chunk_loader;
pub mod coverage;
pub mod draw_mesh;
pub mod mesh_material;
pub mod setup_base_mesh;
pub mod static_light_selection;
pub mod style_pipelines;

use crate::app::system_sets::*;
use crate::prelude::*;
use bevy::prelude::*;
use mesh_material::{LandCustomMeshMaterial, LandStaticLightUniform};
use static_light_selection::LandStaticLightIndex;
use crate::render::assets::tile_atlas::{self, LandUploadBudget, LandUploadTelemetry};

/// Native map storage block size in tiles.
pub const MAP_STORAGE_BLOCK_TILE_DIM: u32 = 8;
/// How many tiles are stored in one native map block.
pub const MAP_STORAGE_BLOCK_TILE_TOTAL: usize =
    (MAP_STORAGE_BLOCK_TILE_DIM * MAP_STORAGE_BLOCK_TILE_DIM) as usize;
/// How many tiles per logical terrain chunk row/column? (chunks are squared)
pub const TILE_NUM_PER_CHUNK_DIM: u32 = 32;
/// How many native 8x8 map blocks fit in one logical chunk row/column?
pub const CHUNK_STORAGE_BLOCKS_DIM: u32 = TILE_NUM_PER_CHUNK_DIM / MAP_STORAGE_BLOCK_TILE_DIM;

/// Tag component: Marks entities which are Land Chunk Meshes, allows queries for those entities.
#[derive(Component)]
pub struct LCMesh {
    #[allow(unused)]
    pub parent_map_id: u32,
    pub gx: u32, // chunk grid coordinates (in base 32×32 grid)
    pub gy: u32,
    /// Determines which mesh and AABB are used.
    pub scale: u32,
    /// Last blocks_loaded_version checked from MapPlane. Used to skip is_block_cached polling.
    /// Recorded only while the chunk misses blocks: those come only with a load, which bumps the version. An eviction
    /// does not bump it, and need not: it only takes more blocks away, which the recheck after that load finds
    /// missing and dispatches too.
    pub last_blocks_loaded_version: Option<u64>,
}

/// Synchronize the extracted upload budget resource with the current settings.
///
/// The resource is cheap to copy and is used by both main-world terrain preparation and
/// render-world atlas uploads, so we update it whenever settings change instead of making
/// those systems reach into the full Settings resource directly.
fn sys_sync_land_upload_budget(
    settings: Res<crate::settings::Settings>,
    mut upload_budget: ResMut<LandUploadBudget>,
) {
    if !settings.is_changed() && !upload_budget.is_added() {
        return;
    }

    log_system_add_update::<DrawLandChunkMeshPlugin>(fname!());

    *upload_budget = LandUploadBudget::from_settings(&settings);
}

fn sys_apply_land_shader_simplification_override(
    settings: Res<crate::settings::Settings>,
    uniform_state: Res<crate::render::uniform_state::UniformState>,
    shared_mat: Option<Res<draw_mesh::SharedLandMaterial>>,
    mut materials: ResMut<Assets<LandCustomMeshMaterial>>,
    mut last_override: Local<Option<crate::settings::SectWorldRenderingShaderSimplification>>,
) {
    let override_config = settings.world_rendering.shader_simplification.clone();
    let force_changed = *last_override != Some(override_config.clone());
    let force_minimal = override_config.force_minimal_shader;
    let force_flat_fragment = override_config.force_flat_fragment_shader;
    let any_override = force_minimal || force_flat_fragment;

    if !force_changed && !(any_override && uniform_state.is_changed()) {
        return;
    }

    log_system_add_update::<DrawLandChunkMeshPlugin>(fname!());

    let Some(shared_mat) = shared_mat else {
        return;
    };
    let Some(mut mat) = materials.get_mut(&shared_mat.0) else {
        return;
    };

    if force_flat_fragment || force_minimal {
        mat.extension.effects_uniform.shading_mode = if force_flat_fragment { 3 } else { 0 };
        mat.extension.effects_uniform.normal_mode = 0;
        mat.extension.effects_uniform.enable_blur = 0;
        mat.extension.effects_uniform.enable_linear_filtering = 0;
        mat.extension.effects_uniform.sharpening_amount = 0.0;
        mat.extension.effects_uniform.blur_strength = 0.0;
        mat.extension.effects_uniform.blur_radius = 0.0;

        mat.extension.global_lighting_uniform.enable_fog = 0;
        mat.extension.global_lighting_uniform.enable_grading = 0;
        mat.extension.global_lighting_uniform.enable_gloom = 0;

        mat.extension.land_lighting_uniform.enable_bent = 0;
        mat.extension.land_lighting_uniform.specular_strength = 0.0;
        mat.extension.land_lighting_uniform.rim_strength = 0.0;
        mat.extension.land_lighting_uniform.fill_strength = 0.0;
        mat.extension.land_lighting_uniform.sharpness_mix = 0.0;

        // Make the fragment path take the intentionally cheap branch even when zoom would
        // normally keep full-res sampling.
        mat.extension.scene_uniform.adaptive_zoom_simplification = 1.0;

        if force_changed {
            console_logger::one(
                LogSev::Info,
                LogAbout::RenderWorldLand,
                if force_flat_fragment {
                    "Forced flat land fragment shader override enabled."
                } else {
                    "Forced minimal land shader override enabled."
                },
            );
        }
    } else {
        mat.extension.effects_uniform = uniform_state.effects;
        mat.extension.global_lighting_uniform = uniform_state.lighting;
        mat.extension.land_lighting_uniform = uniform_state.land_lighting;
        mat.extension.scene_uniform.global_lighting = uniform_state.global_lighting;
        mat.extension.scene_uniform.light_direction = uniform_state.sun.light_direction();
        mat.extension.scene_uniform.adaptive_zoom_simplification = 0.0;

        if force_changed {
            console_logger::one(
                LogSev::Info,
                LogAbout::RenderWorldLand,
                "Forced land shader override disabled.",
            );
        }
    }

    *last_override = Some(override_config);
}

/// Establishes material, buffer pool, diagnostics, and the draw system.
pub struct DrawLandChunkMeshPlugin {
    pub registered_by: &'static str,
}
impl_tracked_plugin!(DrawLandChunkMeshPlugin);

/// Writes the shader controls' uniforms (`UniformState`) into every land material when they changed, so a material
/// not drawn this frame does not keep stale lighting. It first brings in line the values edited apart from the
/// effects: the transition flags from the settings, the local light intensity, the land texture variation flag and
/// the mobiles' sharpening.
/// The Shading window registers it.
pub fn sys_push_land_uniforms_if_dirty(
    mut mats: ResMut<Assets<LandCustomMeshMaterial>>,
    mut u: ResMut<crate::render::uniform_state::UniformState>,
    settings: Res<crate::settings::Settings>,
) {
    let transitions = settings.graphics.terrain_transition_flags();
    if u.effects.terrain_transition_flags != transitions {
        u.effects.terrain_transition_flags = transitions;
        u.dirty = true;
    }
    // The local lights are edited apart from the effects: bring the intensity the shaders read in line.
    if u.effects.local_light_intensity != mesh_material::local_light_intensity(u.local_lights.as_ref()) {
        u.sync_local_light_intensity();
        u.dirty = true;
    }
    // So is the land texture variation: bring the flag the shaders read in line.
    if u.effects.land_texture_variation != u.land_texture_variation_flag() {
        u.sync_land_texture_variation();
        u.dirty = true;
    }
    // And the mobiles' sharpening: bring the strength the shaders read in line.
    if u.effects.mobile_sharpening != u.mobile_sharpening {
        u.sync_mobile_sharpening();
        u.dirty = true;
    }
    // And the sun under a cover.
    if u.effects.covered_sun_cut != mesh_material::covered_sun_cut(u.covered_sun) {
        u.sync_covered_sun();
        u.dirty = true;
    }
    if !u.dirty {
        return;
    }

    for (_handle, mat) in mats.iter_mut() {
        // Overwrite the embedded uniforms used by the material extension.
        mat.extension.effects_uniform = u.effects;
        mat.extension.global_lighting_uniform = u.lighting;
        mat.extension.land_lighting_uniform = u.land_lighting;
        mat.extension.scene_uniform.light_direction = u.sun.light_direction();

        // The land shaders read the global lighting from the scene uniform.
        mat.extension.scene_uniform.global_lighting = u.global_lighting;
    }

    u.dirty = false;
}

pub fn sys_update_shared_land_material(
    mut materials: ResMut<Assets<LandCustomMeshMaterial>>,
    shared_mat: Option<Res<draw_mesh::SharedLandMaterial>>,
    tile_atlas: Res<tile_atlas::TileAtlas>,
    uniform_state: Res<crate::render::uniform_state::UniformState>,
    static_lights: Option<Res<crate::render::lighting::static_lights::RenderStaticLightInstances>>,
    player_q: Query<&Transform, With<crate::world::player::Player>>,
    view_cuts: (
        Res<crate::world::z_view::ZViewLimit>,
        Res<crate::world::caves::CavesRes>,
        Res<crate::render::scene::SceneStateData>,
        Option<Res<crate::content::MapPlanesRes>>,
    ),
    mut last_atlas_params: Local<Option<tile_atlas::AtlasParams>>,
    mut last_global_lighting: Local<f32>,
    mut static_light_state: Local<LandStaticLightState>,
    mut last_land_max_z: Local<Option<f32>>,
    mut last_land_outside_dimming: Local<f32>,
) {
    let Some(shared_mat) = shared_mat else {
        return;
    };
    let (z_view, caves, scene_state, map_planes) = view_cuts;

    // Time is now handled by Bevy's built-in `globals.time` uniform in the shader,
    // which is updated automatically every frame WITHOUT triggering material change
    // detection. This eliminates the catastrophic feedback loop where get_mut()
    // marked the material as changed every frame, causing Bevy to re-extract
    // all of the thousands of chunk bind groups.

    // The zoom and the client view scale are the scene frame buffer's (`mesh_material::sys_write_scene_frame`),
    // written in place as the camera moves: a zoom modifies no material.
    let current_global_lighting = uniform_state.global_lighting;

    let atlas_changed = *last_atlas_params != Some(tile_atlas.params);
    let lighting_meaningfully_changed =
        (current_global_lighting - *last_global_lighting).abs() > 0.01;
    let static_light_focus_xz = player_q
        .iter()
        .next()
        .map(|t| Vec2::new(t.translation.x, t.translation.z));
    // The selection is made again only when what it reads changed, and pushed only when it came out otherwise: the
    // uniform holds the chosen lights in tile order, so its bytes change only when they do.
    let static_light_inputs = LandStaticLightInputs {
        lights_changed: static_lights.as_ref().map(|lights| lights.last_changed()),
        focus_xz: static_light_focus_xz,
    };
    let static_light_update = (static_light_state.inputs != Some(static_light_inputs))
        .then(|| {
            let lights = static_lights.as_deref().map_or(&[][..], |lights| &lights.0);
            static_light_state.uniform(lights, static_light_inputs)
        })
        .filter(|uniform| {
            materials.get(&shared_mat.0).is_none_or(|mat| {
                bytemuck::bytes_of(&mat.extension.static_light_uniform) != bytemuck::bytes_of(uniform)
            })
        });
    if static_light_update.is_none() {
        static_light_state.inputs = Some(static_light_inputs);
    }
    let static_lights_changed = static_light_update.is_some();
    let current_land_max_z = z_view.0.land_max_z();
    let land_max_z_changed = *last_land_max_z != Some(current_land_max_z);
    let current_land_outside_dimming = caves.land_outside_dimming();
    let land_outside_dimming_changed = current_land_outside_dimming != *last_land_outside_dimming;
    let current_cave_lift_z = mesh_material::cave_lift_z(crate::world::maps::map_z_band(map_planes.as_deref(),
        scene_state.map_id));
    let cave_lift_z_changed = materials.get(&shared_mat.0)
        .is_some_and(|mat| mat.extension.scene_uniform.cave_lift_z != current_cave_lift_z);

    // ONLY call get_mut() when something actually changed.
    // This avoids triggering Bevy's asset change detection, which would force
    // re-extraction of the material bind group for all chunk entities.
    if atlas_changed
        || lighting_meaningfully_changed
        || static_lights_changed
        || land_max_z_changed
        || land_outside_dimming_changed
        || cave_lift_z_changed
    {
        if let Some(mut mat) = materials.get_mut(&shared_mat.0) {
            if lighting_meaningfully_changed {
                mat.extension.scene_uniform.global_lighting = current_global_lighting;
                *last_global_lighting = current_global_lighting;
            }
            if atlas_changed {
                mat.extension.atlas_params = tile_atlas.params;
                *last_atlas_params = Some(tile_atlas.params);
            }
            if let Some(uniform) = static_light_update {
                mat.extension.static_light_uniform = uniform;
                static_light_state.inputs = Some(static_light_inputs);
            }
            if land_max_z_changed {
                mat.extension.scene_uniform.land_max_z = current_land_max_z;
                *last_land_max_z = Some(current_land_max_z);
            }
            if land_outside_dimming_changed {
                mat.extension.scene_uniform.land_outside_dimming = current_land_outside_dimming;
                *last_land_outside_dimming = current_land_outside_dimming;
            }
            if cave_lift_z_changed {
                mat.extension.scene_uniform.cave_lift_z = current_cave_lift_z;
            }
        }
    }
}

/// What the land's static light selection was made from (`sys_update_shared_land_material`): when the lights last
/// changed (`RenderStaticLightInstances`, written only when they are scanned again) and the focus the scores are
/// taken from. All the selection reads: while both stay, it would come out the same, and is not made again.
#[derive(Clone, Copy, PartialEq)]
struct LandStaticLightInputs {
    lights_changed: Option<bevy::ecs::change_detection::Tick>,
    focus_xz: Option<Vec2>,
}

/// The land material's static lights: the inputs of the selection it holds, and the index of the lights the
/// selections are made from.
#[derive(Default)]
pub struct LandStaticLightState {
    inputs: Option<LandStaticLightInputs>,
    /// The index of the lights as they were when they last changed (`index_lights_changed`), made again only then.
    index: LandStaticLightIndex,
    index_lights_changed: Option<bevy::ecs::change_detection::Tick>,
}

impl LandStaticLightState {
    /// The land's static light uniform of `lights` around the focus of `inputs`, the lights' index made again first
    /// if they changed.
    fn uniform(
        &mut self,
        lights: &[crate::render::lighting::static_lights::StaticLightInstance],
        inputs: LandStaticLightInputs,
    ) -> LandStaticLightUniform {
        if self.index_lights_changed != inputs.lights_changed {
            self.index = LandStaticLightIndex::new(lights);
            self.index_lights_changed = inputs.lights_changed;
        }
        static_light_selection::build_land_static_light_uniform(lights, &self.index, inputs.focus_xz)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::lighting::static_lights::{RenderStaticLightInstances, StaticLightInstance};
    use static_light_selection::tests::{reference_land_static_light_uniform, test_light, uniform_bytes};

    /// The land material takes a new selection when the lights are scanned again or the player moves, and only the
    /// selection of what the frame has; it is not modified while the chosen lights stay, whatever their order.
    #[test]
    fn the_land_static_lights_follow_the_lights_and_the_player() {
        let mut world = World::new();
        let mut materials = Assets::<LandCustomMeshMaterial>::default();
        let material = materials.add(test_land_material());
        world.insert_resource(materials);
        world.insert_resource(draw_mesh::SharedLandMaterial(material.clone()));
        world.insert_resource(tile_atlas::TileAtlas::new(Default::default(), 0));
        world.insert_resource(crate::render::uniform_state::UniformState::for_tests());
        world.insert_resource(crate::world::z_view::ZViewLimit::default());
        world.insert_resource(crate::world::caves::CavesRes::default());
        world.insert_resource(crate::render::scene::SceneStateData { map_id: 0 });
        // Two rows of lights, more than the uniform holds, far apart: the player near one row catches that row's.
        const ROW_GAP: u32 = 1000;
        const LIGHTS_IN_ROW: u32 = 2 * mesh_material::LAND_STATIC_LIGHT_MAX as u32;
        // Either side of the middle of the row's first `LAND_STATIC_LIGHT_MAX` lights: the player catches those there
        // as at the row's start, nearest first in other orders.
        const MIDDLE: f32 = (mesh_material::LAND_STATIC_LIGHT_MAX - 1) as f32 / 2.0;
        const OFF_MIDDLE: f32 = 0.1;
        let near = |row: u32| (0..LIGHTS_IN_ROW).map(move |i| test_light(i, row * ROW_GAP, 1.0));
        let lights = near(0).chain(near(1)).collect::<Vec<_>>();
        world.insert_resource(RenderStaticLightInstances(lights.clone()));
        let player = world.spawn((crate::world::player::Player { current_pos: None, prev_rendered_pos: None },
            Transform::default())).id();
        let mut schedule = Schedule::default();
        schedule.add_systems(sys_update_shared_land_material);
        let mut check = |world: &mut World, focus: Vec2, lights: &[StaticLightInstance], case: &str| {
            schedule.run(world);
            let pushed = world.resource::<Assets<LandCustomMeshMaterial>>().get(&material).unwrap()
                .extension.static_light_uniform;
            assert_eq!(uniform_bytes(&pushed), uniform_bytes(&reference_land_static_light_uniform(lights,
                Some(focus))), "{case}");
        };
        let modified = |world: &World| world.resource_ref::<Assets<LandCustomMeshMaterial>>().last_changed();
        check(&mut world, Vec2::ZERO, &lights, "first frame");
        check(&mut world, Vec2::ZERO, &lights, "nothing changed");
        let settled = modified(&world);
        for offset in [-OFF_MIDDLE, OFF_MIDDLE] {
            let focus = Vec2::new(MIDDLE + offset, 0.0);
            world.entity_mut(player).insert(Transform::from_xyz(focus.x, 0.0, focus.y));
            check(&mut world, focus, &lights, "the player moved, the chosen lights in another order");
            assert_eq!(modified(&world), settled, "the chosen lights stayed at {focus}, and the material was modified");
        }
        let far = Vec2::new(0.0, ROW_GAP as f32);
        world.entity_mut(player).insert(Transform::from_xyz(far.x, 0.0, far.y));
        check(&mut world, far, &lights, "the player moved");
        let rescanned = near(0).collect::<Vec<_>>();
        world.insert_resource(RenderStaticLightInstances(rescanned.clone()));
        check(&mut world, far, &rescanned, "the lights were scanned again");
        world.resource_mut::<RenderStaticLightInstances>().0 = lights.clone();
        check(&mut world, far, &lights, "the lights changed in place");
    }

    /// A land material of default uniforms and no images, for the systems that write its uniforms.
    fn test_land_material() -> LandCustomMeshMaterial {
        LandCustomMeshMaterial {
            base: StandardMaterial::default(),
            extension: mesh_material::LandMaterialExtension {
                texarray_small: Handle::default(),
                texarray_big: Handle::default(),
                land_page_atlas: Handle::default(),
                land_blur_levels: Handle::default(),
                land_page_lookup: Handle::default(),
                tile_meta_atlas: Handle::default(),
                atlas_params: Default::default(),
                scene_uniform: Default::default(),
                effects_uniform: Default::default(),
                global_lighting_uniform: Default::default(),
                land_lighting_uniform: Default::default(),
                static_light_uniform: Default::default(),
                visual_grunge_texture: Handle::default(),
                texture_variation_uniform: mesh_material::LandTextureVariationUniform::from_materials(
                    &Default::default(),
                ),
                classic_land_art_atlas: Handle::default(),
                classic_land_art_lookup: Handle::default(),
                ec_terrain_bases: Handle::default(),
                ec_terrain_stacks: Handle::default(),
                scene_frame: mesh_material::SCENE_FRAME_BUFFER,
                land_cover: mesh_material::LAND_COVER_BUFFER,
                grunge_field: Handle::default(),
            },
        }
    }

    /// The scene frame takes every change of the zoom in the run that sees it, however small, and the land material
    /// none: from 9.98 to 10.03 the zoom crosses the land shader's zoom-10 thresholds (land/main.wesl), and a material
    /// that took only changes past 0.1 drew 10.03 with 9.98's blur, sharpening and water animation until the zoom moved
    /// on (2026-12-10); a material that took every one was prepared again and its chunks re-specialized in every frame
    /// of a zoom.
    #[test]
    fn the_scene_frame_takes_every_zoom_change_and_the_land_material_none() {
        use crate::render::view::camera::RenderZoom;
        use bevy::render::storage::ShaderBuffer;
        const ZOOMS: [f32; 4] = [1.0, 9.98, 10.03, 10.031];
        let mut world = World::new();
        let mut materials = Assets::<LandCustomMeshMaterial>::default();
        let material = materials.add(test_land_material());
        world.insert_resource(materials);
        world.insert_resource(Assets::<ShaderBuffer>::default());
        world.insert_resource(draw_mesh::SharedLandMaterial(material.clone()));
        world.insert_resource(tile_atlas::TileAtlas::new(Default::default(), 0));
        world.insert_resource(crate::render::uniform_state::UniformState::for_tests());
        world.insert_resource(crate::world::z_view::ZViewLimit::default());
        world.insert_resource(crate::world::caves::CavesRes::default());
        world.insert_resource(crate::render::scene::SceneStateData { map_id: 0 });
        // The systems across the runs, as in the app: they keep their state from run to run.
        let mut schedule = Schedule::default();
        schedule.add_systems((sys_update_shared_land_material, mesh_material::sys_write_scene_frame));
        // The first run sets the material's uniforms; from then on only the zoom changes.
        world.insert_resource(RenderZoom(ZOOMS[0]));
        schedule.run(&mut world);
        let settled = world.resource_ref::<Assets<LandCustomMeshMaterial>>().last_changed();
        for zoom in ZOOMS {
            world.insert_resource(RenderZoom(zoom));
            schedule.run(&mut world);
            let frame = world.resource::<Assets<ShaderBuffer>>().get(&mesh_material::SCENE_FRAME_BUFFER)
                .and_then(|buffer| buffer.cast_slice::<mesh_material::SceneFrame>()?.first().copied());
            assert_eq!(frame.map(|frame| frame.render_zoom), Some(zoom), "zoom {zoom}");
            assert_eq!(world.resource_ref::<Assets<LandCustomMeshMaterial>>().last_changed(), settled,
                "zoom {zoom} modified the land material");
        }
    }

    /// The land cover mask marks its cells and no other, and its buffer only grows: a smaller mask is written into it
    /// at its size, and an unchanged mask is not written again.
    #[test]
    fn the_land_cover_mask_marks_its_cells_and_its_buffer_only_grows() {
        use bevy::render::storage::ShaderBuffer;
        use mesh_material::{LandCoverMask, LAND_COVER_BUFFER, LAND_COVER_HEADER_WORDS, LAND_COVER_MIN_BUFFER_WORDS};
        // Two cells under eaves and one under a balcony, one of them twice.
        let cells = [(1504, 1576), (1508, 1576), (1540, 1600), (1504, 1576)];
        let mask = LandCoverMask::from_cells(&cells);
        for (x, y) in [(1504, 1576), (1508, 1576), (1540, 1600)] {
            assert!(mask.covers(x, y), "{x},{y}");
        }
        for (x, y) in [(1505, 1576), (1503, 1576), (1540, 1601), (1541, 1600), (1504, 1575), (1567, 1576)] {
            assert!(!mask.covers(x, y), "{x},{y}");
        }
        assert!(!LandCoverMask::default().covers(0, 0));

        let mut world = World::new();
        world.insert_resource(Assets::<ShaderBuffer>::default());
        world.insert_resource(LandCoverMask::default());
        let mut schedule = Schedule::default();
        schedule.add_systems(mesh_material::sys_write_land_cover);
        let words = |world: &World| world.resource::<Assets<ShaderBuffer>>().get(&LAND_COVER_BUFFER)
            .and_then(|buffer| buffer.cast_slice::<u32>().map(<[u32]>::to_vec)).expect("the land cover buffer");
        schedule.run(&mut world);
        assert_eq!(words(&world).len(), LAND_COVER_MIN_BUFFER_WORDS);
        assert_eq!(words(&world)[..LAND_COVER_HEADER_WORDS], [0; LAND_COVER_HEADER_WORDS]);
        // One row of more cells than the least buffer holds: it grows to a power of two of words.
        const WIDE_ROW_WORDS: usize = LAND_COVER_MIN_BUFFER_WORDS;
        let wide: Vec<(i32, i32)> = (0..(WIDE_ROW_WORDS * u32::BITS as usize) as i32).map(|x| (100 + x, 7)).collect();
        world.insert_resource(LandCoverMask::from_cells(&wide));
        schedule.run(&mut world);
        let grown = words(&world);
        assert_eq!(grown.len(), (LAND_COVER_HEADER_WORDS + WIDE_ROW_WORDS).next_power_of_two());
        assert_eq!(grown[..LAND_COVER_HEADER_WORDS], [100, 7, WIDE_ROW_WORDS as u32, 1]);
        // The three cells, 37 wide and 25 high: two words a row, at the grown size.
        world.insert_resource(mask);
        schedule.run(&mut world);
        let kept = words(&world);
        assert_eq!(kept.len(), grown.len());
        assert_eq!(kept[..LAND_COVER_HEADER_WORDS], [1504, 1576, 2, 25]);
        let written = world.resource_ref::<Assets<ShaderBuffer>>().last_changed();
        schedule.run(&mut world);
        assert_eq!(world.resource_ref::<Assets<ShaderBuffer>>().last_changed(), written, "an unchanged mask was written");
    }
}

impl Plugin for DrawLandChunkMeshPlugin {
    fn build(&self, app: &mut App) {
        crate::render::picking::terrain_cursor::install(app);
        style_pipelines::install(app);
        app.init_resource::<draw_mesh::LandMeshScratch>()
            .init_resource::<LandUploadBudget>()
            .init_resource::<LandUploadTelemetry>()
            .init_resource::<mesh_material::LandCoverMask>()
            .add_plugins(MaterialPlugin::<LandCustomMeshMaterial>::default())
            // Copies the TileAtlasImageHandle resource from the main world into the
            // render world every frame, so that the GPU pipeline can access the atlas texture.
            .add_plugins(bevy::render::extract_resource::ExtractResourcePlugin::<
                tile_atlas::TileAtlasImageHandle,
            >::default())
            .add_plugins(bevy::render::extract_resource::ExtractResourcePlugin::<
                LandUploadBudget,
            >::default())
            .add_plugins(bevy::render::extract_resource::ExtractResourcePlugin::<
                LandUploadTelemetry,
            >::default())
            .add_systems(
                Update,
                (
                    sys_sync_land_upload_budget.before(SceneRenderLandSystems::RenderLandChunks),
                    // Before the chunk builds: a chunk built earlier in the frame gets its mesh only at the
                    // commands' sync point, after this run. The builds read the frame's zoom as this run does, so a
                    // chunk built in the frame of a change takes the new LOD and one built before it is re-meshed
                    // here. It runs in the frame the zoom changes: the zoom's writers (the wheel and keys in
                    // UpdateCamera, the control socket's `set zoom` in MovementActions) run before the chunk sync
                    // (app.rs).
                    draw_mesh::sys_update_existing_chunk_mesh_lod
                        .in_set(SceneRenderLandSystems::RenderLandChunks)
                        .after(SceneRenderLandSystems::SyncLandChunks)
                        .before(draw_mesh::sys_draw_spawned_land_chunks)
                        .run_if(draw_mesh::lod_swap_due()),
                    draw_mesh::sys_draw_spawned_land_chunks
                        .in_set(SceneRenderLandSystems::RenderLandChunks)
                        .after(SceneRenderLandSystems::SyncLandChunks)
                        .run_if(in_state(AppState::InGame)),
                    // After the movement (UpdateCamera, and MovementActions before it): the static lights are
                    // picked around the frame's player. The zoom goes to the shaders through the scene frame buffer
                    // (`mesh_material::sys_write_scene_frame`, below).
                    sys_update_shared_land_material
                        .after(MovementSystems::UpdateCamera)
                        .run_if(in_state(AppState::InGame)),
                    sys_apply_land_shader_simplification_override
                        .run_if(in_state(AppState::InGame))
                        .after(sys_update_shared_land_material),
                    cave_mouth_veil::sys_sync_cave_mouth_veil_material
                        .run_if(in_state(AppState::InGame))
                        .after(sys_apply_land_shader_simplification_override),
                    cave_mouth_veil::sys_sync_cave_mouth_veils
                        .after(SceneRenderLandSystems::RenderLandChunks)
                        .after(cave_mouth_veil::sys_sync_cave_mouth_veil_material)
                        .run_if(in_state(AppState::InGame)),
                ),
            )
            // After the camera sizes its projection (the client view scale of the frame it draws) and before the
            // assets' events (the frame extracts the buffer it wrote).
            .add_systems(
                PostUpdate,
                mesh_material::sys_write_scene_frame
                    .after(bevy::camera::CameraUpdateSystems)
                    .before(bevy::asset::AssetEventSystems),
            )
            // The land cover the statics assembled in Update, before the assets' events (the frame extracts the
            // buffer it wrote).
            .add_systems(PostUpdate, mesh_material::sys_write_land_cover.before(bevy::asset::AssetEventSystems))
            .add_systems(First, tile_atlas::sys_clear_atlas_uploads)
            .add_systems(Startup, (setup_base_mesh::setup_land_mesh, mesh_material::sys_bake_grunge_field));

        let Some(render_app) = app.get_sub_app_mut(bevy::render::RenderApp) else {
            return;
        };
        // Render-world counterpart that receives tile atlas upload commands extracted
        // from the main world. Consumed by sys_render_upload_tile_atlas during the Queue phase.
        render_app.init_resource::<tile_atlas::RenderAtlasUploads>();
        render_app.add_systems(
            bevy::render::ExtractSchedule,
            tile_atlas::sys_extract_atlas_uploads,
        );
        render_app.add_systems(
            bevy::render::Render,
            tile_atlas::sys_render_upload_tile_atlas.in_set(bevy::render::RenderSystems::Queue),
        );
    }
}
