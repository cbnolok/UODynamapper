use bevy::{
    mesh::MeshVertexBufferLayoutRef,
    pbr::{ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline},
    prelude::*,
    render::render_resource::{
        AsBindGroup, CompareFunction, DepthBiasState, RenderPipelineDescriptor, ShaderType,
        SpecializedMeshPipelineError,
    },
    render::storage::ShaderBuffer,
    shader::{ShaderDefVal, ShaderRef},
};
use serde::{self, Deserialize, Serialize};

use crate::content::land_texture_variation::{LandTextureVariationMaterials, LAND_TEXTURE_VARIATION_MASK_WORDS};
use udd_assets::map_metadata::MapZBounds;
use crate::render::early_depth_test::declare_early_depth_test;
use crate::render::lighting::client_night::{CLIENT_NIGHT_OVERLAY_STRENGTH, NIGHT_MAP_MEAN};
use crate::render::lighting::{light_cover::LightCover, static_lights::ClientLocalLightSource};
use crate::app::system_sets::StartupSystems;
use crate::util_lib::tracked_plugin::log_system_add_startup;
use crate::fname;

// ------------- Land material/shader data -------------
pub type LandCustomMeshMaterial = ExtendedMaterial<StandardMaterial, LandMaterialExtension>;

/// The primary Bevy Material extension for terrain rendering.
/// This struct defines the BindGroup layout for the land shader, mapping Rust fields
/// to WGSL @binding indices.
#[derive(AsBindGroup, Asset, TypePath, Clone)]
#[bind_group_data(LandMaterialKey)]
pub struct LandMaterialExtension {
    /// 2D Array containing all 64x64 Classic Client land textures.
    #[texture(101, dimension = "2d_array", visibility(vertex, fragment))]
    #[sampler(100, visibility(vertex, fragment))]
    pub texarray_small: Handle<Image>,

    /// 2D Array containing all 128x128 Classic Client land textures.
    #[texture(102, dimension = "2d_array", visibility(vertex, fragment))]
    pub texarray_big: Handle<Image>,

    /// 2D Array containing the currently selected land atlas pages.
    #[texture(109, dimension = "2d_array", visibility(vertex, fragment))]
    pub land_page_atlas: Handle<Image>,

    /// The blurred copies of the Enhanced pages' base textures (page_atlas.rs `LandPageAtlas::blur_levels`), which
    /// UOD-Painterly's blur reads.
    #[texture(120, dimension = "2d_array", visibility(fragment))]
    pub land_blur_levels: Handle<Image>,

    /// Lookup texture for mapping land texture ids to physical atlas coordinates.
    #[texture(110, sample_type = "u_int", visibility(vertex, fragment))]
    pub land_page_lookup: Handle<Image>,

    /// The paged metadata atlas. Each texel (4 bytes) represents one world tile.
    /// Format: Rg16Uint (R=GraphicID/Layer, G=Packed Height/Flags).
    #[texture(
        103,
        dimension = "2d_array",
        sample_type = "u_int",
        visibility(vertex, fragment)
    )]
    pub tile_meta_atlas: Handle<Image>,

    /// Configuration for the metadata atlas paging system.
    /// Maps logical 2048x2048 world pages to physical GPU array layers.
    #[uniform(104, visibility(vertex, fragment))]
    pub atlas_params: crate::render::assets::tile_atlas::AtlasParams,

    /// Global camera and lighting direction state.
    #[uniform(105, visibility(vertex, fragment))]
    pub scene_uniform: SceneUniform,

    /// Feature toggles and intensity parameters (blur, filtering, water animation).
    #[uniform(106, visibility(vertex, fragment))]
    pub effects_uniform: LandEffectsUniform,

    /// Shared lighting parameters (fog, grading, tonemap) used across all shaders.
    #[uniform(107, visibility(vertex, fragment))]
    pub global_lighting_uniform: GlobalLightingUniforms,

    /// Terrain-specific lighting (bent normals, rim, specular, fill).
    #[uniform(108, visibility(vertex, fragment))]
    pub land_lighting_uniform: LandLightingUniforms,

    /// Small visible static-light set for KR-style terrain light catch.
    #[uniform(111, visibility(fragment))]
    pub static_light_uniform: LandStaticLightUniform,

    /// Shared generated grunge/noise texture for EC/KR weathering overlays.
    #[texture(112, visibility(fragment))]
    pub visual_grunge_texture: Handle<Image>,

    /// The KR and Enhanced materials the land texture variation breaks up, and which of them turn
    /// (`content::land_texture_variation`).
    #[uniform(113, visibility(fragment))]
    pub texture_variation_uniform: LandTextureVariationUniform,

    /// The land cells under a floor or roof the statics draw (`LandCoverMask`): `LAND_COVER_BUFFER`.
    #[storage(114, read_only, visibility(fragment))]
    pub land_cover: Handle<ShaderBuffer>,

    /// Compact Classic `art.mul` land diamonds used only by flat wet terrain.
    #[texture(115, dimension = "2d_array", visibility(fragment))]
    pub classic_land_art_atlas: Handle<Image>,

    /// Maps a Classic land graphic id to `[layer, width, height, upscale]` in
    /// `classic_land_art_atlas`; layer 0 means absent.
    #[texture(116, sample_type = "u_int", visibility(fragment))]
    pub classic_land_art_lookup: Handle<Image>,

    /// First/last sorted EC material payloads within the original 49-pass limit.
    #[texture(117, sample_type = "u_int", visibility(fragment))]
    pub ec_terrain_bases: Handle<Image>,

    /// Exact sorted ownership layers and normalized masks for resident EC chunks.
    #[texture(118, dimension = "2d_array", sample_type = "u_int", visibility(fragment))]
    pub ec_terrain_stacks: Handle<Image>,

    /// The scene's values of the frame (`SceneFrame`), shared with the art and ground materials:
    /// `SCENE_FRAME_BUFFER`.
    #[storage(119, read_only, visibility(vertex, fragment))]
    pub scene_frame: Handle<ShaderBuffer>,

    /// UOD-Painterly's grunge field (`GRUNGE_FIELD_IMAGE`), shared with the art and ground materials; repeating,
    /// bilinear.
    #[texture(121, visibility(fragment))]
    #[sampler(122, visibility(fragment))]
    pub grunge_field: Handle<Image>,
}

/// The land controls that choose its shader's code rather than its numbers, compiled into the land pipeline as
/// constants (land/land_bindings.wesl, "Pipeline key"): a style's pipeline holds only the code that style runs, and
/// compiles and draws faster for it. Each is the test the shader made of its uniform field, so the image is the same;
/// the uniforms keep every field, for the other shaders. A change to one of them makes the land draw with another
/// pipeline, compiled once (terrain/style_pipelines.rs compiles the other styles' ahead).
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub struct LandMaterialKey {
    shading_mode: u32,
    texture_filter: u32,
    terrain_transition_flags: u32,
    linear_filtering: bool,
    blur: bool,
    normal_maps: bool,
    texture_variation: bool,
    grunge: bool,
    /// Whether the sharpening's strength is above zero; the shader still reads the strength.
    sharpening: bool,
    /// Whether the zoom-adaptive cheap path may be taken (`SceneUniform::adaptive_zoom_simplification` above zero,
    /// only under the debug override); the shader still reads how far.
    cheap_path: bool,
}

// The shader defs of `LandMaterialKey`, the names land/land_bindings.wesl reads from Bevy's `constants` module.
const LAND_KEY_SHADING_MODE_DEF: &str = "LAND_KEY_SHADING_MODE";
const LAND_KEY_TEXTURE_FILTER_DEF: &str = "LAND_KEY_TEXTURE_FILTER";
const LAND_KEY_TERRAIN_TRANSITION_FLAGS_DEF: &str = "LAND_KEY_TERRAIN_TRANSITION_FLAGS";
const LAND_KEY_LINEAR_FILTERING_DEF: &str = "LAND_KEY_LINEAR_FILTERING";
const LAND_KEY_BLUR_DEF: &str = "LAND_KEY_BLUR";
const LAND_KEY_NORMAL_MAPS_DEF: &str = "LAND_KEY_NORMAL_MAPS";
const LAND_KEY_TEXTURE_VARIATION_DEF: &str = "LAND_KEY_TEXTURE_VARIATION";
const LAND_KEY_GRUNGE_DEF: &str = "LAND_KEY_GRUNGE";
const LAND_KEY_SHARPENING_DEF: &str = "LAND_KEY_SHARPENING";
const LAND_KEY_CHEAP_PATH_DEF: &str = "LAND_KEY_CHEAP_PATH";
/// How many shader defs `LandMaterialKey` makes.
const LAND_KEY_SHADER_DEF_COUNT: usize = 10;
/// A `LandEffectsUniform` toggle's on value, as the land shader tested it.
const LAND_EFFECT_ON: u32 = 1;

impl LandMaterialKey {
    /// The key of the land drawn with `effects`, the zoom-adaptive cheap path off: the key of a render style.
    pub fn from_effects(effects: &LandEffectsUniform) -> Self {
        Self {
            shading_mode: effects.shading_mode,
            texture_filter: effects.texture_filter,
            terrain_transition_flags: effects.terrain_transition_flags,
            linear_filtering: effects.enable_linear_filtering == LAND_EFFECT_ON,
            blur: effects.enable_blur == LAND_EFFECT_ON,
            normal_maps: effects.enable_normal_maps == LAND_EFFECT_ON,
            texture_variation: effects.land_texture_variation != 0,
            grunge: effects.enable_grunge == LAND_EFFECT_ON,
            sharpening: effects.sharpening_amount > 0.0,
            cheap_path: false,
        }
    }

    /// Whether the land drawn with this key blurs, so that its textures' blurred copies are made.
    pub fn blurs(self) -> bool {
        self.blur
    }

    /// The key as the shader defs that compile it in.
    pub fn shader_defs(self) -> [ShaderDefVal; LAND_KEY_SHADER_DEF_COUNT] {
        let def = |name: &'static str, value: u32| ShaderDefVal::UInt(name.into(), value);
        [
            def(LAND_KEY_SHADING_MODE_DEF, self.shading_mode),
            def(LAND_KEY_TEXTURE_FILTER_DEF, self.texture_filter),
            def(LAND_KEY_TERRAIN_TRANSITION_FLAGS_DEF, self.terrain_transition_flags),
            def(LAND_KEY_LINEAR_FILTERING_DEF, self.linear_filtering.into()),
            def(LAND_KEY_BLUR_DEF, self.blur.into()),
            def(LAND_KEY_NORMAL_MAPS_DEF, self.normal_maps.into()),
            def(LAND_KEY_TEXTURE_VARIATION_DEF, self.texture_variation.into()),
            def(LAND_KEY_GRUNGE_DEF, self.grunge.into()),
            def(LAND_KEY_SHARPENING_DEF, self.sharpening.into()),
            def(LAND_KEY_CHEAP_PATH_DEF, self.cheap_path.into()),
        ]
    }
}

impl From<&LandMaterialExtension> for LandMaterialKey {
    fn from(material: &LandMaterialExtension) -> Self {
        Self {
            cheap_path: material.scene_uniform.adaptive_zoom_simplification > 0.0,
            ..Self::from_effects(&material.effects_uniform)
        }
    }
}

impl MaterialExtension for LandMaterialExtension {
    fn vertex_shader() -> ShaderRef {
        "shaders/world/land/main.wesl".into()
    }
    fn fragment_shader() -> ShaderRef {
        "shaders/world/land/main.wesl".into()
    }

    fn enable_prepass() -> bool {
        false
    }
    fn enable_shadows() -> bool {
        false
    }

    /// The land writes its own depth, the draw order's (land/main.wesl `shade_fragment`): no depth bias. The cave mouth
    /// veil's `depth_bias` only sorts it last (terrain/cave_mouth_veil.rs `VEIL_SORT_BIAS`).
    ///
    /// The land draws after the opaque statics (render/assets/land.rs), and its own pipeline, the one that writes
    /// depth, passes only strictly nearer: a land fragment at exactly a static's depth leaves the static, as it did
    /// when the land drew first. The veil and its backdrop, blended copies of the land's material, keep the default
    /// test: the veil draws at the land's own depth.
    ///
    /// Both stages compile in the material's `LandMaterialKey`.
    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if let Some(depth_stencil) = descriptor.depth_stencil.as_mut() {
            depth_stencil.bias = DepthBiasState::default();
            if depth_stencil.depth_write_enabled == Some(true) {
                depth_stencil.depth_compare = Some(CompareFunction::Greater);
            }
        }
        let defs = key.bind_group_data.shader_defs();
        descriptor.vertex.shader_defs.extend(defs.iter().cloned());
        if let Some(fragment) = descriptor.fragment.as_mut() {
            fragment.shader_defs.extend(defs);
        }
        declare_early_depth_test(descriptor);
        Ok(())
    }
}

// Uniform buffer -> just a fancy name for a struct that is passed to the shader, has
//  global scope and is passed per draw call (so for each chunk mesh).
// Uniform Buffer Size Limitations:
//    Most GPUs limit uniform buffers to 64KB (sometimes less!).
//    u32[2048] is 8192 bytes, twice is 16KB—OK, but you need to watch out if you want to add lots of fields.

// Uniform buffer layouts:
//  Most APIs demand 16-byte (not bit!) alignment per field.
//  For a field to be valid in a uniform buffer, each element of an array must be treated as a “vec4” (i.e., 16 bytes each), not simply a u32 (or f32)!
//  It’s a GPU shader hardware limitation—and applies to both WGSL and to Bevy encase/Buffer.

// In order to have 16-bytes (not bit!) alignment, we can use some packing helpers.
// UVec4 (from glam crate, used by Bevy) is a struct holding four unsigned 32-bit integers (u32 values), used as a “vector of four elements”:

/// `SceneUniform::land_max_z` while nothing caps the land.
pub const LAND_NO_Z_LIMIT: f32 = f32::MAX;

/// `SceneUniform::cave_lift_z` on a map of the z band `band` (`MapPlane::z_band`): the band's whole span, the most
/// the land and statics in front of a cave rise over it (art/depth.wesl `cave_lift`).
pub const fn cave_lift_z(band: MapZBounds) -> f32 {
    (band.max as i32 - band.min as i32 + 1) as f32
}

/// `SceneUniform::cave_lift_z` on a map within the client files' z, and until the map is known: 256.
pub const CAVE_LIFT_CLIENT_FILES_Z: f32 = cave_lift_z(MapZBounds::CLIENT_FILES);

#[repr(C, align(16))]
#[derive(Clone, Copy, ShaderType, bytemuck::Pod, bytemuck::Zeroable)]
#[allow(dead_code)] // ShaderType derive generates internal `check` functions that appear unused
pub struct SceneUniform {
    pub camera_position: Vec3,
    /// Land above this z is not drawn (the z-view limit, `z_view.rs`); `LAND_NO_Z_LIMIT` draws all. Only the land
    /// shader reads it. Takes the former `_pad_cam` slot.
    pub land_max_z: f32,
    pub light_direction: Vec3,
    pub global_lighting: f32,
    pub adaptive_zoom_simplification: f32,
    pub ec_reflection_camera_distance: f32,
    /// 1 in the cave mouth veil's material (terrain/cave_mouth_veil.rs), which draws only the black opening of the
    /// player's cave's mouth, see-through; 2 in its backdrop's, which draws the opening black at the far plane; 0 in
    /// the land's own, which draws all but it. Only the land shader reads it. Takes a former `_reserved` slot.
    pub cave_mouth_veil: f32,
    /// How far, in z, a cave drawn over the map is lifted toward the camera (`cave_lift_z`, art/depth.wesl
    /// `cave_lift`): the map's z span.
    pub cave_lift_z: f32,
    /// How far the land takes the tone of what is outside the player's cave (art/depth.wesl `cave_outside_tone`), 0
    /// not at all, 1 fully (caves.rs `CavesRes::land_outside_dimming`). Only the land shader reads it.
    pub land_outside_dimming: f32,
    /// Spare, to the struct's 16-byte end: the shaders' layout (encase's) and this one's, with no padding for
    /// `bytemuck::Pod`, keep the same offsets.
    pub _reserved: f32,
    pub _reserved_pair: Vec2,
}

impl Default for SceneUniform {
    /// All zero but the cave lift, the client files' until the map's is set.
    fn default() -> Self {
        Self { cave_lift_z: CAVE_LIFT_CLIENT_FILES_Z, ..bytemuck::Zeroable::zeroed() }
    }
}

/// The scene's values that change as the camera moves, which the land, art and ground shaders (the mobiles' and the
/// cave veil's copies among them) read from one storage buffer, `SCENE_FRAME_BUFFER` (world/common_bindings.wesl
/// `SceneFrame`). Written in place when one changes (`write_scene_frame`), they modify no material: a modification
/// re-prepares the material's bind group and re-specializes everything it draws, 0.33-1.00 ms of frame for the land's
/// (dev build, 2026-12-10), which every frame of a zoom paid while they were in `SceneUniform`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct SceneFrame {
    /// The camera's zoom (`RenderZoom`), larger farther out.
    pub render_zoom: f32,
    /// How many times wider than the KR client's view the camera shows (`client_view_scale`); above 1 the client
    /// texture filter emulates mip levels.
    pub client_view_scale: f32,
    /// The perspective camera's depth of a logical view z (art/depth.wesl `view_z_depth`): x view z + y, the view z
    /// from its depth origin, mapped over the range it can show (view/camera/perspective/depth.rs
    /// `sys_fit_perspective_depth`). The orthographic camera leaves it unread.
    pub perspective_depth: Vec2,
}

impl Default for SceneFrame {
    /// The default zoom's, at the client's view width, until the first frame writes the camera's.
    fn default() -> Self {
        Self {
            render_zoom: crate::render::view::camera::RenderZoom::default().0,
            client_view_scale: CLIENT_VIEW_SCALE_NEUTRAL,
            perspective_depth: Vec2::ZERO,
        }
    }
}

/// UOD-Painterly's grunge field (`util_lib::image::grunge_field_image`, postprocess/grunge.wesl), which every land, art
/// and ground material binds; `sys_bake_grunge_field` makes it.
pub const GRUNGE_FIELD_IMAGE: Handle<Image> = bevy::asset::uuid_handle!("5b8e2c71-0d94-4a3f-8e61-c27f93ab05d8");

/// Bakes the grunge field once, at startup, into `GRUNGE_FIELD_IMAGE`.
pub fn sys_bake_grunge_field(mut images: ResMut<Assets<Image>>) {
    log_system_add_startup::<super::DrawLandChunkMeshPlugin>(StartupSystems::SetupSceneStage1, fname!());
    images.insert(&GRUNGE_FIELD_IMAGE, crate::util_lib::image::grunge_field_image())
        .expect("a uuid asset id is always valid");
}

/// The buffer of the scene's `SceneFrame`, which every land, art and ground material binds.
pub const SCENE_FRAME_BUFFER: Handle<ShaderBuffer> = bevy::asset::uuid_handle!("3c7e9b14-5a2d-4f86-b0e1-92d4c6a8f357");
const SCENE_FRAME_BUFFER_LABEL: &str = "scene_frame";

/// Applies `write` to the scene's `SceneFrame` and writes the buffer when that changed it (the first time, creates
/// it). The buffer keeps its size, so Bevy writes the GPU's in place (bevy_render storage.rs `prepare_asset`) and
/// prepares no material that binds it again.
pub fn write_scene_frame(buffers: &mut Assets<ShaderBuffer>, write: impl FnOnce(&mut SceneFrame)) {
    let current = buffers.get(&SCENE_FRAME_BUFFER)
        .and_then(|buffer| buffer.cast_slice::<SceneFrame>()?.first().copied());
    let mut frame = current.unwrap_or_default();
    write(&mut frame);
    if current != Some(frame) {
        let buffer = ShaderBuffer { label: SCENE_FRAME_BUFFER_LABEL.into(), ..ShaderBuffer::from(vec![frame]) };
        buffers.insert(&SCENE_FRAME_BUFFER, buffer).expect("a uuid asset id is always valid");
    }
}

/// Keeps the zoom and the client view scale of the frame's camera in the scene's `SceneFrame`. Runs after the camera
/// sizes its projection (`CameraUpdateSystems`), whose orthographic width follows the zoom, so the shaders read the
/// view scale of the frame they draw, and before the assets' events (`AssetEventSystems`), so the frame extracts the
/// buffer it wrote. The shaders take every change of the zoom, however small: their thresholds (zooms 8, 10 and 20 in
/// land/main.wesl and land/sampling.wesl, the art's and the ground's) then switch at the camera's zoom, not 0.1 past
/// it.
pub fn sys_write_scene_frame(
    render_zoom: Res<crate::render::view::camera::RenderZoom>,
    camera_q: Query<&Projection, With<crate::render::view::camera::PlayerCamera>>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
) {
    let view_scale = camera_q.iter().next().map_or(CLIENT_VIEW_SCALE_NEUTRAL, client_view_scale);
    write_scene_frame(&mut buffers, |frame| {
        frame.render_zoom = render_zoom.0;
        frame.client_view_scale = view_scale;
    });
}

/// The land cells under a floor or roof the statics draw over them (`statics::static_cover`), whose land keeps the
/// style's `covered_sun` of the sun's direct light (land/main.wesl `land_sun_share`): a bitset over the box of those
/// cells from `origin`, `rows` rows of `row_words` words, the cell `origin + (x, y)` bit `x % 32` of its row's word
/// `x / 32`. The statics' assembly makes it from the visible chunks; `sys_write_land_cover` copies it into
/// `LAND_COVER_BUFFER`.
#[derive(Resource, Clone, Debug, Default, PartialEq, Eq)]
pub struct LandCoverMask {
    origin: IVec2,
    row_words: u32,
    rows: u32,
    words: Vec<u32>,
}

/// The cells of a `LandCoverMask` word.
const LAND_COVER_WORD_BITS: i32 = u32::BITS as i32;

impl LandCoverMask {
    /// The mask of the cells `cells`, each given once or more; empty without any.
    pub fn from_cells(cells: &[(i32, i32)]) -> Self {
        let Some(&(x, y)) = cells.first() else {
            return Self::default();
        };
        let (min, max) = cells.iter().fold((IVec2::new(x, y), IVec2::new(x, y)), |(min, max), &(x, y)|
            (min.min(IVec2::new(x, y)), max.max(IVec2::new(x, y))));
        let size = max - min + IVec2::ONE;
        let row_words = (size.x + LAND_COVER_WORD_BITS - 1) / LAND_COVER_WORD_BITS;
        let mut words = vec![0; (row_words * size.y) as usize];
        for &(x, y) in cells {
            let cell = IVec2::new(x, y) - min;
            words[(cell.y * row_words + cell.x / LAND_COVER_WORD_BITS) as usize] |= 1 << (cell.x % LAND_COVER_WORD_BITS);
        }
        Self { origin: min, row_words: row_words as u32, rows: size.y as u32, words }
    }

    /// Whether the mask covers the cell (`x`, `y`), as land/land_bindings.wesl `land_cell_covered` reads it.
    pub fn covers(&self, x: i32, y: i32) -> bool {
        let cell = IVec2::new(x, y) - self.origin;
        let row_words = self.row_words as i32;
        cell.x >= 0 && cell.y >= 0 && cell.x < row_words * LAND_COVER_WORD_BITS && cell.y < self.rows as i32
            && (self.words[(cell.y * row_words + cell.x / LAND_COVER_WORD_BITS) as usize]
                >> (cell.x % LAND_COVER_WORD_BITS)) & 1 != 0
    }
}

/// The words of `LAND_COVER_BUFFER` before the mask's: the origin's x and y, `row_words` and `rows`
/// (land/land_bindings.wesl `LandCover`).
pub const LAND_COVER_HEADER_WORDS: usize = 4;
/// The fewest words `LAND_COVER_BUFFER` holds, header and mask, a power of two: the buffer is bound while no cell is
/// covered, and grows from there.
pub const LAND_COVER_MIN_BUFFER_WORDS: usize = 64;

/// The buffer of the `LandCoverMask`, which every land material binds.
pub const LAND_COVER_BUFFER: Handle<ShaderBuffer> = bevy::asset::uuid_handle!("08d17d0e-7ef8-430e-8c96-13909894c284");
const LAND_COVER_BUFFER_LABEL: &str = "land_cover";

/// Copies the `LandCoverMask` into `LAND_COVER_BUFFER` when it changed (the first time, creates the buffer). The buffer
/// only grows, to a power of two of words, the rest of it zero: one of the same size is written in place, as the scene
/// frame's (`write_scene_frame`), and prepares no material that binds it again; a larger one does, once.
pub fn sys_write_land_cover(mask: Res<LandCoverMask>, mut buffers: ResMut<Assets<ShaderBuffer>>) {
    let held_words = buffers.get(&LAND_COVER_BUFFER)
        .map(|buffer| buffer.buffer_size() as usize / std::mem::size_of::<u32>());
    if held_words.is_some() && !mask.is_changed() {
        return;
    }
    let words = (LAND_COVER_HEADER_WORDS + mask.words.len()).next_power_of_two()
        .max(held_words.unwrap_or(0))
        .max(LAND_COVER_MIN_BUFFER_WORDS);
    let mut data = Vec::with_capacity(words);
    data.extend([mask.origin.x as u32, mask.origin.y as u32, mask.row_words, mask.rows]);
    data.extend_from_slice(&mask.words);
    data.resize(words, 0);
    let buffer = ShaderBuffer { label: LAND_COVER_BUFFER_LABEL.into(), ..ShaderBuffer::from(data) };
    buffers.insert(&LAND_COVER_BUFFER, buffer).expect("a uuid asset id is always valid");
}

#[repr(C, align(16))]
#[derive(Clone, Copy, PartialEq, ShaderType, Deserialize, Serialize, Default)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)] // ShaderType derive generates internal `check` functions that appear unused
pub struct LandEffectsUniform {
    // Non-lighting rendering controls only.  Lighting toggles and intensities
    // live in GlobalLightingUniforms / LandLightingUniforms so they can be
    // shared with future art-tile shaders (2D sprites that don't have a 3D
    // mesh but still need global lighting, grading, fog, etc.).

    // --- Modes & texture blur toggle (vec4 slot 0) ---
    pub shading_mode: u32,
    pub normal_mode: u32,
    /// Optional pre-shade blur of base albedo at fragment level.
    pub enable_blur: u32,
    pub enable_linear_filtering: u32,

    // --- Graphics controls (vec4 slot 1) ---
    /// Fake per-art vertical/occlusion shading strength.
    pub art_shadow_strength: f32,
    pub sharpening_amount: f32,
    /// Mix factor (0..1) with blurred albedo.
    pub blur_strength: f32,
    /// Blur radius in screen pixels, `BLUR_RADIUS_MIN_PIXELS..=BLUR_RADIUS_MAX_PIXELS`.
    pub blur_radius: f32,

    // --- Animated water (vec4 slot 2) ---
    /// 1 = apply sin/cos UV distortion to IsWet tiles; 0 = disable.
    /// Automatically suppressed at high zoom (> 10) in the shader.
    pub enable_water_animation: u32,
    /// 0 = neutral/current, 1 = Enhanced Client, 2 = Kingdom Reborn.
    pub post_process_profile: u32,
    /// Procedural world-space grunge/weathering multiplier.
    pub enable_grunge: u32,
    /// Source-wide controls from Graphics settings, not a style/time preset.
    /// Bit 0 enables CC transitions; bit 1 disables EC transitions.
    #[serde(skip)]
    pub terrain_transition_flags: u32,

    // --- Atmosphere controls (vec4 slot 3) ---
    /// Strength of procedural grunge/weathering on terrain and art.
    pub grunge_strength: f32,
    /// Reserved for future additive light decals.
    pub light_decal_intensity: f32,
    /// Fake per-art light catch strength.
    pub art_highlight_strength: f32,
    /// Fake atmosphere/depth tint on art sprites and ground statics.
    pub art_depth_tint_strength: f32,

    // --- Reserved future controls (vec4 slot 4) ---
    /// 1 = land bump: a material's bump map where it has one (Enhanced and KR snow), else the bump derived from the
    /// texture's luminance, in every shading mode (land/bump.wesl). Liquids stay flat.
    pub enable_normal_maps: u32,
    /// 1 = use KR-style fake normal lighting on 2D art sprites/ground art.
    pub enable_art_fake_normals: u32,
    /// KR-style contact darkening for static art bases, walls, foliage, and ground art.
    pub art_contact_shadow_strength: f32,
    /// Strength of procedural variation applied to art shading and roof repetition.
    pub art_mottle_strength: f32,

    // --- KR style controls (vec4 slot 5) ---
    /// 0 disables KR land warm/cool split; 1 preserves the preset strength.
    pub kr_land_temperature_strength: f32,
    /// 0 disables KR land relief/crease darkening; 1 preserves the preset strength.
    pub kr_land_relief_shadow_strength: f32,
    /// 0 disables KR land shadow mottling; 1 preserves the preset strength.
    pub kr_land_shadow_mottle_strength: f32,
    /// 0 disables KR art warm/cool split; 1 preserves the preset strength.
    pub kr_art_temperature_strength: f32,

    // --- Texture normal / art projected shadow controls (vec4 slot 6) ---
    /// Land bump strength, 0..1: the blend towards a bump map's normal, or the derived bump's depth.
    pub land_normal_map_strength: f32,
    /// 1 = render KR-style projected bounds shadows for tall art sprites.
    pub enable_art_projected_shadows: u32,
    /// Opacity multiplier for projected art shadows.
    pub art_projected_shadow_strength: f32,
    /// Directional projection length in world tiles per sprite height unit.
    pub art_projected_shadow_length: f32,

    // --- Art projected shadow softness (vec4 slot 7) ---
    /// Edge softness for bounds-projected art shadows.
    pub art_projected_shadow_softness: f32,
    /// 0 disables KR material-family micro contrast; 1 preserves preset strength.
    pub kr_land_material_contrast_strength: f32,
    /// Visible static-light mask opacity independent from local light response.
    pub static_light_decal_visibility: f32,
    /// 1 = add KR-style edge grime where textured land materials meet.
    pub enable_kr_transition_grime: u32,

    // --- KR transition grime controls (vec4 slot 8) ---
    /// Strength of KR material-boundary grime/dirt accumulation.
    pub kr_transition_grime_strength: f32,
    /// 1 = add low-frequency KR-style uneven color wash over land and art.
    pub enable_kr_color_wash: u32,
    /// Strength of KR low-frequency painted tint/illumination variation.
    pub kr_color_wash_strength: f32,
    /// World-tile wavelength for the broad KR color wash.
    pub kr_color_wash_scale: f32,

    // --- Texture filter, land texture variation and client grunge (vec4 slot 9); the grunge's mean, local lights,
    // mobile sharpening and the covered sun's cut (slot 10) ---
    /// `TEXTURE_FILTER_PIXEL_ART` or `TEXTURE_FILTER_CLIENT_BILINEAR`, for the land's textures: its pipeline key
    /// (`LandMaterialKey`). The art takes `art_texture_filter`.
    pub texture_filter: u32,
    /// 1 = break up the repetition of the listed KR and Enhanced terrain materials (land/sampling.wesl), 0 = their
    /// plain tiling. A per-style setting, not a slot value: `UniformState` keeps it in line with its
    /// `land_texture_variation`.
    #[serde(skip)]
    pub land_texture_variation: u32,
    /// 1 = the KR client's grunge on the statics it grunges (art/client_grunge.wesl), in any style.
    pub enable_client_grunge: u32,
    /// The client grunge's strength, 0..1: 1 is the client's full multiply, 0 leaves the colour as it is.
    pub client_grunge_strength: f32,
    /// The mean of the bound grunge texture, which the grunge fades to as the view zooms out (art/client_grunge.wesl).
    /// It comes with the texture, not a slot value: the art materials take it from
    /// [`ClientGrungeMean`](crate::render::statics::client_grunge::ClientGrungeMean) as they take these uniforms
    /// (`update_art_material_uniforms`), and the presets and `UniformState` leave it 0.
    #[serde(skip)]
    pub client_grunge_mean: f32,
    /// What multiplies the land light decals and static local lights besides `light_decal_intensity`: the
    /// intensity of the source the local lights of KR-like, Enhanced and UOD-Painterly take
    /// (`ClientLocalLights::intensity`), the neutral 1 in Classic. A per-style setting, not a slot value: `UniformState` keeps it in
    /// line with its `local_lights`.
    #[serde(skip)]
    pub local_light_intensity: f32,
    /// The style's multiplier of each mobile's contrast-adaptive sharpening (art/mobile_sharpen.wesl;
    /// runtime_specs/mobiles/Sharpening.kdl), in `MOBILE_SHARPENING_RANGE`, 0 off. A per-style setting, not a slot
    /// value: `UniformState` keeps it in line with its `mobile_sharpening`.
    #[serde(skip)]
    pub mobile_sharpening: f32,
    /// The share of the sun's direct light the statics and the land under a floor or roof lose
    /// (`statics::static_cover`), the complement of the style's `covered_sun` (`covered_sun_cut`), so that 0, the
    /// default, leaves them the open sun. A per-style setting, not a slot value: `UniformState` keeps it in line with
    /// its `covered_sun`.
    #[serde(skip)]
    pub covered_sun_cut: f32,

    // --- The art's texture filter (vec4 slot 11) ---
    /// `TEXTURE_FILTER_PIXEL_ART` or `TEXTURE_FILTER_CLIENT_BILINEAR`, for the art: statics, ground-drawn art and
    /// mobiles (art/main.wesl, art/ground.wesl). The land takes `texture_filter`.
    pub art_texture_filter: u32,
}

/// Global lighting parameters shared across all shader types (land, art tiles, etc.).
/// Art tiles are 2D sprites with a predefined bounding box — no 3D mesh — so they
/// don't need view/normal–dependent lighting, but they share grading, fog, gloom,
/// tonemapping, and base light/ambient colors with the land shader.
#[repr(C, align(16))]
#[derive(Clone, Copy, PartialEq, ShaderType, Deserialize, Serialize, Default)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub struct GlobalLightingUniforms {
    // --- Toggles (vec4 slot 0) ---
    pub enable_fog: u32,
    pub enable_tonemap: u32,
    pub enable_grading: u32,
    pub enable_gloom: u32,

    // --- Colors ---
    pub light_color: Vec3,
    /// The tone stage `enable_tonemap` switches on: `TONE_CURVE_PROFILE` or `TONE_CURVE_IDENTITY`.
    /// Takes the former `_pad0_` slot after `light_color`.
    pub tone_curve: u32,
    pub atmosphere_tint: Vec3,
    #[serde(skip)]
    pub _pad1_: f32,

    // --- Exposure / ambient ---
    pub exposure: f32,
    pub ambient_strength: f32,
    #[serde(skip)]
    pub _pad2_: Vec2,

    // --- Grading ---
    //   The split-tone colours: highlights tint toward warm, shadows toward cool. RGB only.
    pub grade_warm_color: Vec3,
    #[serde(skip)]
    pub _pad3_: f32,
    pub grade_cool_color: Vec3,
    #[serde(skip)]
    pub _pad4_: f32,
    //   grade_params  = [strength, headroom_reserve, chroma_tint, headroom_on]
    pub grade_params: Vec4,
    //   grade_extra   = [vibrance, saturation, contrast, split_tone_strength]
    pub grade_extra: Vec4,
    //   The chroma knee, after saturation (postprocess/color_grading.wesl): relative chroma (max − min) / max above
    //   `grade_chroma_knee` becomes knee + (c − knee) · `grade_chroma_slope`. `CHROMA_KNEE_OFF` is off.
    pub grade_chroma_knee: f32,
    pub grade_chroma_slope: f32,
    #[serde(skip)]
    pub _pad6_: Vec2,

    // --- Gloom ---
    //   gloom_params  = [amount, falloff_height, shadow_bias]
    pub gloom_params: Vec3,
    #[serde(skip)]
    pub _pad5_: f32,

    // --- Fog (postprocess/fog_pass.rs; the materials do not read it) ---
    //   fog_tint      = [r, g, b, amount]: the fog's colour and its opacity where the cloud is thickest
    pub fog_tint: Vec4,
    //   fog_clouds    = [scale_tiles, coverage, wind_bearing_degrees, drift_tiles_per_second]
    pub fog_clouds: Vec4,

    // --- KR-style enhancements ---
    //   gloom_color   = [r, g, b, desaturation_amount]
    //   RGB: dedicated gloom tint (replaces auto-derive from ambient when non-zero).
    //   A: how much to desaturate in gloomy areas (0.0 = none, 1.0 = full grayscale).
    pub gloom_color: Vec4,
    //   fog_night_color = [r, g, b, blend_factor]
    //   Blends the fog_tint colour toward this darker tint. At blend=0: fog_tint as-is.
    //   At blend=1: fully replaces it with this (e.g. deep blue-black night fog).
    pub fog_night_color: Vec4,
    // The KR profile curve's former separate pre-scale, `kr_tonemap_params.x`, was the same multiplier as
    // `exposure`; it is folded into the presets' exposure (see `migrate_cached_retired_lighting` in
    // settings/shader_presets.rs for cached files). Its trailing vec4 slot is gone.
}

/// The smallest texture blur radius in screen pixels: the shader blurs a smaller one exactly as this one
/// (`BLUR_RADIUS_MIN_PIXELS` in land/sampling.wesl).
pub const BLUR_RADIUS_MIN_PIXELS: f32 = 0.5;
/// The largest texture blur radius the Blur Radius slider offers, in screen pixels.
pub const BLUR_RADIUS_MAX_PIXELS: f32 = 8.0;

/// `grade_chroma_knee` at or above which the chroma knee leaves every colour as it is. Matches `CHROMA_KNEE_OFF` in
/// `postprocess/color_grading.wesl`.
pub const CHROMA_KNEE_OFF: f32 = 1.0;

/// `tone_curve`: the visual profile's curve (Reinhard, EC filmic or KR filmic), with `exposure` inside it.
pub const TONE_CURVE_PROFILE: u32 = 0;
/// `tone_curve`: no curve. `exposure` scales the color as plain brightness, clamped to [0, 1] like the clients'
/// 8-bit target. Matches `TONE_CURVE_IDENTITY` in `postprocess/tonemapping.wesl`.
pub const TONE_CURVE_IDENTITY: u32 = 1;

/// `terrain_shading_model`: the fragment shading paths (`shading_mode` 1 and 2) with a per-pixel normal.
pub const TERRAIN_SHADING_SMOOTH_PER_PIXEL: u32 = 0;
/// `terrain_shading_model`: the KR and Enhanced clients' terrain shade. One half-Lambert grey per cell corner from
/// the client's vertex normal, interpolated over the client's two triangles per cell, times the material colour.
/// Matches `TERRAIN_SHADING_CLIENT_PER_VERTEX` in `world/land/land_bindings.wesl`.
pub const TERRAIN_SHADING_CLIENT_PER_VERTEX: u32 = 1;

/// `texture_filter` and `art_texture_filter`: pixel-art sampling, nearest, or on the land with
/// `enable_linear_filtering` a bilinear that only softens the texel seams.
pub const TEXTURE_FILTER_PIXEL_ART: u32 = 0;
/// `texture_filter` and `art_texture_filter`: the KR client's plain bilinear from a single level. Zoomed out past the
/// client's view, a box of bilinear taps stands in for the mip levels its textures do not have.
/// Matches `TEXTURE_FILTER_CLIENT_BILINEAR` in `world/client_filter.wesl`.
pub const TEXTURE_FILTER_CLIENT_BILINEAR: u32 = 1;

/// The KR client's default view width in world units, where a cell edge is 1: `UOWorldViewer` +0x6c, the
/// orthographic half-width, is 13, so the view is about 18.4 tiles across at any window size
/// (results/uokr_atmosphere.md).
pub const CLIENT_VIEW_WIDTH_WORLD_UNITS: f32 = 26.0;
/// The client view scale of a view as wide as the client's: the texture filter samples a single level.
const CLIENT_VIEW_SCALE_NEUTRAL: f32 = 1.0;

/// How many times wider than the KR client's view a camera shows: `SceneFrame::client_view_scale`.
pub fn client_view_scale(projection: &Projection) -> f32 {
    match projection {
        Projection::Orthographic(ortho) => ortho.area.width() / CLIENT_VIEW_WIDTH_WORLD_UNITS,
        // The perspective camera has no single view width; it samples one level everywhere.
        _ => CLIENT_VIEW_SCALE_NEUTRAL,
    }
}

/// Land-specific lighting: parameters that require a 3D mesh with surface normals
/// and a view vector, so they only apply to the terrain (not to flat art tiles).
#[repr(C, align(16))]
#[derive(Clone, Copy, PartialEq, ShaderType, Deserialize, Serialize, Default)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub struct LandLightingUniforms {
    // --- Toggle ---
    pub enable_bent: u32,
    /// How the fragment paths shade land: `TERRAIN_SHADING_SMOOTH_PER_PIXEL` or
    /// `TERRAIN_SHADING_CLIENT_PER_VERTEX`. Classic (`shading_mode` 0) ignores it. Takes the former `_pad0_` slot.
    pub terrain_shading_model: u32,
    #[serde(skip)]
    pub _pad1_: u32,
    #[serde(skip)]
    pub _pad2_: u32,

    // --- Intensities ---
    pub diffuse_strength: f32,
    pub specular_strength: f32,
    pub rim_strength: f32,
    pub fill_strength: f32,

    pub sharpness_factor: f32,
    pub sharpness_mix: f32,
    /// Half-Lambert wrap factor: 0.0 = standard Lambert, 0.3–0.5 = KR-style soft shadow terminator.
    pub diffuse_wrap: f32,
    #[serde(skip)]
    pub _pad4_: f32,

    // --- Hemisphere fill & rim colors (need N / V) ---
    pub fill_sky_color: Vec4,
    pub fill_ground_color: Vec4,
    pub rim_color: Vec4,
}

pub const LAND_STATIC_LIGHT_MAX: usize = 16;

#[repr(C, align(16))]
#[derive(Clone, Copy, PartialEq, ShaderType, bytemuck::Pod, bytemuck::Zeroable)]
#[allow(dead_code)]
pub struct LandStaticLightUniform {
    /// xyz = world position, w = radius in world tiles.
    pub lights: [Vec4; LAND_STATIC_LIGHT_MAX],
    /// rgb = light response color, a reserved.
    pub colors: [Vec4; LAND_STATIC_LIGHT_MAX],
    /// x = active light count, remaining lanes reserved.
    pub params: UVec4,
}

impl Default for LandStaticLightUniform {
    fn default() -> Self {
        Self {
            lights: [Vec4::ZERO; LAND_STATIC_LIGHT_MAX],
            colors: [Vec4::ZERO; LAND_STATIC_LIGHT_MAX],
            params: UVec4::ZERO,
        }
    }
}

/// The 32-bit words of the land texture variation bitmask in one `UVec4` of the uniform array.
const LAND_TEXTURE_VARIATION_WORDS_PER_VEC4: usize = 4;

/// The materials the land texture variation breaks up (land/sampling.wesl `land_texture_variation_bits`): the bits of
/// `LandTextureVariationMaterials::bitmask`, four words to a `UVec4`, as uniform arrays need 16-byte elements.
#[repr(C, align(16))]
#[derive(Clone, Copy, PartialEq, ShaderType)]
#[allow(dead_code)]
pub struct LandTextureVariationUniform {
    pub materials: [UVec4; LAND_TEXTURE_VARIATION_MASK_WORDS / LAND_TEXTURE_VARIATION_WORDS_PER_VEC4],
}

impl LandTextureVariationUniform {
    pub fn from_materials(materials: &LandTextureVariationMaterials) -> Self {
        let words = materials.bitmask();
        Self {
            materials: std::array::from_fn(|index| {
                UVec4::from_slice(&words[index * LAND_TEXTURE_VARIATION_WORDS_PER_VEC4..][..LAND_TEXTURE_VARIATION_WORDS_PER_VEC4])
            }),
        }
    }
}

#[derive(Resource, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LandShaderModePresets {
    pub classic: LandRenderStylePresetsPerMode,
    pub enhanced: LandRenderStylePresetsPerMode,
    /// The faithful KR client look (KR content, shading_mode 2, post_process_profile 2).
    pub kr: LandRenderStylePresetsPerMode,
    /// Dynamapper's painterly look on the same KR content and shader paths as `kr`; only the values differ.
    pub painterly: LandRenderStylePresetsPerMode,
    pub default_preset: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LandRenderStylePresetsPerMode {
    /// Break up the texture repetition of the KR and Enhanced terrain materials `LandTextureVariation.kdl` lists, in
    /// KR-like, Enhanced and UOD-Painterly, one setting for the style rather than per time of day; Classic has no such
    /// materials. Placed before the tables so that it serializes as a plain key of the style's table.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub land_texture_variation: Option<bool>,
    /// Which rule hides the lights a roof or an upper floor covers, one setting for the style in all four styles
    /// (`lighting::light_cover`).
    pub light_cover: LightCover,
    /// Which rule "Show Only the Player's Floor" follows, in KR-like and UOD-Painterly only, one setting for the style
    /// (`world::z_view`); the other styles follow ClassicUO's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub player_floor_rule: Option<PlayerFloorRule>,
    /// The multiplier of each mobile's contrast-adaptive sharpening from runtime_specs/mobiles/Sharpening.kdl, in
    /// `MOBILE_SHARPENING_RANGE`, 0 off: one setting for the style in all four styles
    /// (`LandEffectsUniform::mobile_sharpening`).
    pub mobile_sharpening: f32,
    /// The share of the sun's direct light the statics under a floor or roof keep, in `COVERED_SUN_RANGE`, 1 all of
    /// it: one setting for the style in all four styles (`LandEffectsUniform::covered_sun_cut`).
    pub covered_sun: f32,
    /// The local lights of KR-like, Enhanced and UOD-Painterly, one setting for the style rather than per time of
    /// day: which lights the land light decals and static local lights take, and how strongly.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_lights: Option<ClientLocalLights>,
    pub morning: LandMaterialUniformsPresets,
    pub afternoon: LandMaterialUniformsPresets,
    pub night: LandMaterialUniformsPresets,
    pub cave: LandMaterialUniformsPresets,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LandMaterialUniformsPresets {
    /// Scene brightness multiplier, the style's own look, in Classic and UOD-Painterly only: KR-like and Enhanced have
    /// none, as their clients. Every style dims at night and in caves through `client_lighting`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub global_lighting: Option<f32>,
    /// The KR client's static shadows (its showShadows option), in KR-like only: `world::art::client_shadow`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_shadows: Option<bool>,
    /// The server light level and the night composite that dims by it, in every style
    /// (`lighting::client_night`). Optional so that a file without it is reported: a hand-written file must
    /// give it, a cached one takes the default's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_lighting: Option<ClientNightLighting>,
    pub effects: LandEffectsUniform,
    pub lighting: GlobalLightingUniforms,
    pub land_lighting: LandLightingUniforms,
    pub sun: SunAngles,
}

/// A style's night lighting: the server light level and, where the style dims through the KR and Enhanced clients'
/// night map, Dynamapper's night overlay controls.
///
/// Classic dims by the Classic client's rule, which has no night map, so it has no overlay controls; the other
/// styles have both. The composites and their formulas are in `lighting::client_night`.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ClientNightLighting {
    /// The light level a server sends, 0 (full day: the composite is the identity) to
    /// `client_night::MAX_CLIENT_LIGHT_LEVEL` (darkest).
    pub light_level: u32,
    /// How strongly the night map tints the scene: 1 is the client, 0 dims by the same amount without the tint
    /// (the map is replaced by its luminance), above 1 tints more. `None` in Classic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlay_strength: Option<f32>,
    /// The night map's colour, in 8-bit (sRGB-encoded) values. The default, the map's mean
    /// (`client_night::NIGHT_MAP_MEAN`), is the client; another colour keeps the map's cloud pattern. `None` in
    /// Classic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlay_color: Option<Vec3>,
}

impl ClientNightLighting {
    /// The night overlay strength the composite takes: the client's where the style has none (Classic, whose
    /// composite reads no night map).
    pub fn overlay_strength_or_client(&self) -> f32 {
        self.overlay_strength.unwrap_or(CLIENT_NIGHT_OVERLAY_STRENGTH)
    }

    /// The night overlay colour the composite takes: the night map's mean (the client's) where the style has none.
    pub fn overlay_color_or_client(&self) -> Vec3 {
        self.overlay_color.unwrap_or(NIGHT_MAP_MEAN)
    }
}

/// The intensities of `ClientLocalLights`: 1 is the lights as they come, 0 turns them off.
pub const LOCAL_LIGHT_INTENSITY_RANGE: std::ops::RangeInclusive<f32> = 0.0..=4.0;
/// The intensity that leaves the local lights as they come, and the one of the styles without `ClientLocalLights`.
pub const NEUTRAL_LOCAL_LIGHT_INTENSITY: f32 = 1.0;

/// The optional land light decals and static local lights (Light/Static Interaction) of KR-like, Enhanced and
/// UOD-Painterly, and where the client light sprites in the light buffer sit: one setting per style,
/// `[<group>.local_lights]`. The source and intensities leave the light sprites as they are.
///
/// Each source keeps its own intensity, so switching sources keeps each one's calibration: at one, light.mul lights
/// as brightly as the light sprites at a light's centre but fewer statics and smaller pools (none at some lanterns the
/// sprites light), so it lights less overall.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ClientLocalLights {
    /// The lights they take.
    pub source: ClientLocalLightSource,
    /// The multiplier of their contribution while they take the light sprites, in `LOCAL_LIGHT_INTENSITY_RANGE`.
    pub light_sprites_intensity: f32,
    /// The multiplier of their contribution while they take light.mul, in `LOCAL_LIGHT_INTENSITY_RANGE`.
    pub light_mul_intensity: f32,
    /// Put each light sprite's light where its item is drawn, and the local lights taken from them with them
    /// (`client_light_sprites::client_light_sprite_centred`). False is the clients' placement.
    /// The light.mul lights sit on their item's cell either way.
    pub centre_on_items: bool,
}

impl ClientLocalLights {
    /// The intensity of the source they take.
    pub fn intensity(&self) -> f32 {
        match self.source {
            ClientLocalLightSource::LightSprites => self.light_sprites_intensity,
            ClientLocalLightSource::LightMul => self.light_mul_intensity,
        }
    }

    /// The intensity of the source they take, to edit.
    pub fn intensity_mut(&mut self) -> &mut f32 {
        match self.source {
            ClientLocalLightSource::LightSprites => &mut self.light_sprites_intensity,
            ClientLocalLightSource::LightMul => &mut self.light_mul_intensity,
        }
    }
}

/// The multipliers a style takes of each body's contrast-adaptive sharpening from runtime_specs/mobiles/Sharpening.kdl
/// (`LandEffectsUniform::mobile_sharpening`): 0 is off, 1 the file's strengths, 2 twice them; the product stops at AMD
/// CAS's strongest lobe (art/mobile_sharpen.wesl).
pub const MOBILE_SHARPENING_RANGE: std::ops::RangeInclusive<f32> = 0.0..=2.0;
/// The mobiles' sharpening off: the uniform of the draws that are no mobile's.
pub const MOBILE_SHARPENING_OFF: f32 = 0.0;
/// The file's strengths as they are, the multiplier every bundled preset ships with.
pub const MOBILE_SHARPENING_AS_LISTED: f32 = 1.0;

/// The shares of the sun's direct light a style keeps on the statics under a floor or roof
/// (`LandEffectsUniform::covered_sun_cut`): 0 none, 1 all of it.
pub const COVERED_SUN_RANGE: std::ops::RangeInclusive<f32> = 0.0..=1.0;
/// All of the sun under a cover, as in the open: what Classic, Enhanced and KR-like ship with.
pub const COVERED_SUN_FULL: f32 = 1.0;

/// The share of the sun's direct light the statics under a cover lose with a style's `covered_sun`
/// (`LandEffectsUniform::covered_sun_cut`).
pub fn covered_sun_cut(covered_sun: f32) -> f32 {
    COVERED_SUN_FULL - covered_sun
}

/// The multiplier of the local lights a style draws with (`LandEffectsUniform::local_light_intensity`): its source's
/// intensity, or the neutral one in the styles without `ClientLocalLights`.
pub fn local_light_intensity(local_lights: Option<&ClientLocalLights>) -> f32 {
    local_lights.map_or(NEUTRAL_LOCAL_LIGHT_INTENSITY, ClientLocalLights::intensity)
}

/// The rule "Show Only the Player's Floor" (`world_rendering.show_only_player_floor`) hides what is above the player
/// by (`world::z_view`), chosen in KR-like; the other styles follow ClassicUO's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub enum PlayerFloorRule {
    /// ClassicUO's: a ceiling over the player caps the statics at its z and hides the roofs; land over the player
    /// caps the land and the statics a little above the player.
    #[serde(rename = "classicuo")]
    ClassicUo,
    /// The KR client's: a ceiling over the player hides the statics in the 20-z layers above the player's, every
    /// layer counted from the land under the player's cell (KR counts each from its own cell's); the land goes whole
    /// while the player is below the land.
    #[serde(rename = "kr")]
    Kr,
}

/// The light direction every preset had before the sun was a setting; the default sun reproduces it.
#[cfg(test)]
pub const BAKED_GLOBAL_LIGHT: Vec3 = Vec3::new(-1.0, 2.5, -1.0);
/// `BAKED_GLOBAL_LIGHT` as the compass bearing of a preset's sun: north-west.
pub const BAKED_SUN_AZIMUTH_DEGREES: f32 = 315.0;
/// `BAKED_GLOBAL_LIGHT` as the height of a preset's sun: atan2(2.5, sqrt(2)) = 60.5038 degrees.
pub const BAKED_SUN_ELEVATION_DEGREES: f32 = 60.50379;

/// A preset's sun: one static light direction for land, art and the sprite shadows, as compass angles.
///
/// The world axes are x = UO x (east), z = UO y (south) and y up, so azimuth 0 is north (-z) and 90 east (+x).
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SunAngles {
    /// Compass bearing of the sun in degrees, clockwise from north: 90 east, 180 south, 270 west.
    pub azimuth_degrees: f32,
    /// Height of the sun above the horizon in degrees: 0 on the horizon, 90 overhead.
    pub elevation_degrees: f32,
}

impl SunAngles {
    /// The unit vector towards the sun: the shaders' `scene.light_direction`.
    ///
    /// The trigonometry runs in f64, so the default sun gives `BAKED_GLOBAL_LIGHT.normalize()` bit for bit.
    pub fn light_direction(self) -> Vec3 {
        let azimuth = f64::from(self.azimuth_degrees).to_radians();
        let elevation = f64::from(self.elevation_degrees).to_radians();
        let horizontal = elevation.cos();
        bevy::math::DVec3::new(horizontal * azimuth.sin(), elevation.sin(), -horizontal * azimuth.cos()).as_vec3()
    }
}

impl Default for SunAngles {
    /// `BAKED_GLOBAL_LIGHT`, the light of every preset before the sun was a setting.
    fn default() -> Self {
        Self {
            azimuth_degrees: BAKED_SUN_AZIMUTH_DEGREES,
            elevation_degrees: BAKED_SUN_ELEVATION_DEGREES,
        }
    }
}
