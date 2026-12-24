use super::client_light_sprites::{client_light_sprite_static_light, RenderClientLightSprites};
use super::light_cover::{light_read_cells, static_light_ceiling_z, static_light_is_hidden, LightCoverRule, PlacedCover};
use super::light_scene::{light_clip_tag, LightClipExtension, LightClipMaterial, LightClipMode, LightScene};
use crate::render::statics::statics_collect::static_land_z;
use crate::render::statics::static_source::StaticArtSourceState;
use crate::render::statics::static_batches::StaticChunkBatchKey;
use crate::render::lighting::light_scale::{ItemLightScales, NEUTRAL_LIGHT_SCALE};
use crate::render::uniform_state::UniformState;
use crate::settings::{ClientTextureSource, Settings};
use crate::console_logger::{self, LogAbout, LogSev};
use crate::world::placed::{block_objects, PlacedId, PlacedLight, PlacedObjectsRes, NEUTRAL_LIGHT_INTENSITY};
use crate::render::terrain::mesh_material::{ClientLocalLights, ClientNightLighting};
use crate::render::terrain::CHUNK_STORAGE_BLOCKS_DIM;
use crate::world::block_change_log::map_block_cells;
use crate::world::caves::{CavesRes, MOBILE_TILE_FLAGS, MOBILE_TILE_HEIGHT};
use crate::render::lighting::client_night::{
    client_night_dimming, CLIENT_FULL_DAY_LEVEL, LIGHT_BUFFER_LAYER,
};
use crate::world::z_view::{PackageLand, ZViewCut, ZViewLimit};
use crate::render::scene::SceneStateData;
use crate::world::statics::StaticsStoreRes;
use crate::content::{HuesPackageRes, MapPlanesRes, TileMetaPackageRes, WorldLightsPackageRes};
use crate::world::coords::scale_uo_z_to_bevy_units;
use udd_assets::world_lights::LIGHT_FULL_INTENSITY;
use bevy::camera::visibility::RenderLayers;
use bevy::mesh::MeshTag;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};
use bevy::render::render_resource::{Extent3d, PrimitiveTopology, TextureDimension, TextureFormat};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::ops::Range;

/// Where KR-like, Enhanced and UOD-Painterly take the land light decals and static local lights from
/// (`static_lights`). Classic always takes light.mul's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub enum ClientLocalLightSource {
    /// The client light sprites: a light on the ground under each sprite's glow, sized like the sprite and coloured
    /// by its texture (`client_light_sprites::client_light_sprite_static_light`).
    #[serde(rename = "light_sprites")]
    LightSprites,
    /// light.mul, as Classic: the statics with the LightSource flag, their `quality` as the light.mul id, the light's
    /// size and its colour (the static's hue, the ClassicUO light shader or the light.mul mask's).
    #[serde(rename = "light_mul")]
    LightMul,
}

const TILE_FLAG_LIGHT_SOURCE: u64 = 0x00800000;
/// The graphic a placed light's key and colour are read with (`StaticLightKey::graphic`): item 0, which has no
/// ClassicUO light colour (`classicuo_light_shader_id`), so the light takes its hue's colour or its light.mul shape's,
/// as a light source static of a graphic without one does.
pub(super) const PLACED_LIGHT_GRAPHIC: u16 = 0;
/// The steps of a unit Classic draws a light's intensity in (`StaticLightMaterialKey`): the lights share their
/// materials by key, and a scene uses few intensities.
const LIGHT_INTENSITY_STEPS: f32 = 16.0;
/// The level of a hue's lookup a light's colour is read at (`hue_response_color`): near its brightest.
const LIGHT_HUE_SAMPLE_LUMA: u8 = 248;
pub(super) const LIGHT_PIXELS_PER_WORLD_TILE: f32 = 44.0;
pub(super) const STATIC_LIGHT_Y_BIAS: f32 = 0.012;
const STATIC_LIGHT_ALPHA: f32 = 0.65;
const STATIC_LIGHT_DEPTH_BIAS: f32 = 128.0;
/// The light textures' format: signed, so a darkening pixel subtracts from the light buffer.
const STATIC_LIGHT_TEXTURE_FORMAT: TextureFormat = TextureFormat::Rgba8Snorm;
/// The largest value of an 8-bit signed normalized channel, which reads as 1.
const SNORM8_MAX: f32 = 127.0;
/// The signature's material alpha where no light.mul quad draws (KR-like, Enhanced and UOD-Painterly).
const NO_DECAL_ALPHA: f32 = 0.0;
/// The range of `static_light_decal_visibility` (the Static Light Decals slider's).
const MIN_DECAL_VISIBILITY: f32 = 0.0;
const MAX_DECAL_VISIBILITY: f32 = 2.0;
/// The light quad faces the camera with its right and up the screen's, so that the light.mul image shows unmirrored,
/// its first column on the screen's left and its first row on top, as the client copies it (0x00457f70). The former
/// axes, the screen's left and down, with the first row at the billboard's -up, mirrored it left to right.
const STATIC_LIGHT_BILLBOARD_RIGHT: Vec3 = Vec3::new(0.70710677, 0.0, -0.70710677);
const STATIC_LIGHT_BILLBOARD_UP: Vec3 = Vec3::new(-0.4082483, 0.8164966, -0.4082483);
const STATIC_LIGHT_BILLBOARD_NORMAL: Vec3 = Vec3::new(0.57735026, 0.57735026, 0.57735026);
/// The billboard's world units per tile width (`LIGHT_PIXELS_PER_WORLD_TILE` light pixels) along its right and up
/// axes. The Classic client draws a light.mul image at its pixel size on the screen (0x00457f70), where a tile's
/// diamond is 44 pixels wide and 44 tall: across, its horizontal ground diagonal (1, 0, -1), √2 world units along
/// the billboard's right; up, its vertical ground diagonal (-1, 0, -1), which spans √(2/3) world units of the
/// billboard's up. Unit world sizes drew the lights at 1/√2 of their width and √(3/2) of their height.
const STATIC_LIGHT_BILLBOARD_WORLD_PER_TILE: Vec2 = Vec2::new(
    std::f32::consts::SQRT_2,
    -(STATIC_LIGHT_BILLBOARD_UP.x + STATIC_LIGHT_BILLBOARD_UP.z),
);
const CLASSICUO_LIGHT_CURVES: [[u8; 32]; 6] = [
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31],
    [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 6, 8, 10, 12, 14, 16, 18, 20, 22, 24, 26, 28],
    [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8],
    [0, 1, 2, 4, 6, 8, 11, 14, 17, 20, 23, 26, 29, 30, 31, 31, 31, 31, 31, 31, 31, 31, 31, 31, 31, 31, 31, 31, 31, 31, 31, 31],
    [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 15, 17, 19, 21, 23, 25, 27],
    [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 5, 10, 15, 20, 25, 30, 30, 18, 18, 18, 18, 18, 18, 18],
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum StaticLightHueSourceKind {
    StoredRgb,
    Package,
    ClassicLightShader,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum StaticLightRenderStyle {
    Classic,
    Enhanced,
    Kr,
}

/// Where the lights draw. Classic adds these light.mul quads into the light buffer, where the Classic client's rule
/// takes them off the night's darkness (`client_night::classic_composite`), times the decal visibility; they show
/// only below full day, as in the client. KR-like, Enhanced and UOD-Painterly draw no light.mul quad: they draw the
/// clients' own light sprites into the light buffer (`client_light_sprites`), which lerp over the night map and show
/// through the client night composite, so only below full day, as in the clients; UOD-Painterly also adds the light
/// buffer over the frame at the strength its light.mul decals had (`light_sprite_glow_strength`).
///
/// The instances stay collected for every style: the land and static local lights read them. In KR-like, Enhanced
/// and UOD-Painterly they are, as the style's `local_lights.source` picks (`local_light_source`), the client light
/// sprites' (`client_light_sprites::client_light_sprite_static_light`) or light.mul's, as in Classic. Their intensity
/// (`ClientLocalLights::intensity`) scales them in the shaders, through `LandEffectsUniform::local_light_intensity`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum StaticLightTarget {
    ClassicLightBuffer,
    ClientLightBuffer,
}

impl StaticLightTarget {
    pub(super) fn for_uniform_state(uniform_state: &UniformState) -> Self {
        if uniform_state.draws_light_sprites() {
            Self::ClientLightBuffer
        } else {
            Self::ClassicLightBuffer
        }
    }
}

/// The light sprites' glow where the frame takes none from the client night composite.
pub const NO_LIGHT_SPRITE_GLOW: f32 = 0.0;

/// How strongly UOD-Painterly adds its light sprites over the composited frame (`lighting::client_night`): the alpha
/// its light.mul decals took (`static_light_decal_alpha`), from the decal visibility and the scene multiplier they
/// faded by, which the night composite now stands in for: Painterly's own `global_lighting` times the composite's
/// dimming at its light level (`client_night_dimming`). So it shows only at night and in caves, about as strongly as
/// before the composite (L 10 dims about as the former 0.76, caves 26 reach the cap as the former 0.56 did; the
/// night's L 12, darker, glows a little more).
/// `NO_LIGHT_SPRITE_GLOW` in the other styles: Classic adds its light.mul lights into the light buffer, and KR-like
/// and Enhanced show their sprites through the composite alone.
pub fn light_sprite_glow_strength(uniform_state: &UniformState) -> f32 {
    if StaticLightTarget::for_uniform_state(uniform_state) != StaticLightTarget::ClientLightBuffer
        || !uniform_state.has_scene_multiplier()
    {
        return NO_LIGHT_SPRITE_GLOW;
    }
    light_glow_strength(
        uniform_state.global_lighting,
        uniform_state.client_lighting.as_ref(),
        uniform_state.effects.static_light_decal_visibility,
        StaticLightRenderStyle::from_shading_mode(uniform_state.effects.shading_mode),
    )
}

/// `light_sprite_glow_strength` of a style with a scene multiplier: the decal alpha at the scene's dimming, the
/// multiplier times the night composite's at the light level.
fn light_glow_strength(
    global_lighting: f32,
    client_lighting: Option<&ClientNightLighting>,
    decal_visibility: f32,
    style: StaticLightRenderStyle,
) -> f32 {
    let night_dimming = client_lighting.map_or(CLIENT_FULL_DAY_LEVEL, client_night_dimming);
    static_light_decal_alpha(global_lighting * night_dimming, decal_visibility, style)
}

/// How strongly Classic adds its light.mul lights into the light buffer: the decal visibility, 1 the client's.
fn classic_light_alpha(decal_visibility: f32) -> f32 {
    decal_visibility.clamp(MIN_DECAL_VISIBILITY, MAX_DECAL_VISIBILITY)
}

/// The lights the land light decals and the static local lights take: light.mul's in Classic, which has no
/// `local_lights`, and in KR-like, Enhanced and UOD-Painterly the source their `local_lights` picks.
pub(super) fn local_light_source(local_lights: Option<&ClientLocalLights>) -> ClientLocalLightSource {
    local_lights.map_or(ClientLocalLightSource::LightMul, |local_lights| local_lights.source)
}

#[derive(Clone, Copy)]
struct StaticLightStyleProfile {
    max_alpha: f32,
    daylight_alpha: f32,
    darkness_gamma: f32,
    saturation: f32,
    brightness: f32,
    alpha_gamma: f32,
    cool_edge_tint: f32,
    mottle_strength: f32,
}

/// What a light's texture is made from: its light.mul shape, its colour and the style.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct StaticLightMaskKey {
    light_id: u32,
    hue_id: u16,
    hue_source: StaticLightHueSourceKind,
    style: StaticLightRenderStyle,
}

/// A light's material: its texture (`mask`) and its intensity in `LIGHT_INTENSITY_STEPS` per unit, which its alpha
/// is multiplied by. The intensities of one texture share it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct StaticLightMaterialKey {
    mask: StaticLightMaskKey,
    intensity_steps: u16,
}

impl StaticLightMaterialKey {
    fn new(mask: StaticLightMaskKey, intensity: f32) -> Self {
        Self { mask, intensity_steps: (intensity * LIGHT_INTENSITY_STEPS).round() as u16 }
    }

    /// The intensity its alpha is multiplied by: 1 exactly for a light as it comes.
    fn intensity(self) -> f32 {
        f32::from(self.intensity_steps) / LIGHT_INTENSITY_STEPS
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StaticLightInstance {
    pub key: StaticLightKey,
    pub light_id: u32,
    pub hue_id: u16,
    /// Its colour times `intensity`, which the land and static local lights read.
    pub color_rgb: [f32; 3],
    /// How bright it is, a multiple of its light as it comes (`NEUTRAL_LIGHT_INTENSITY`): a placed light's
    /// (`PlacedKind::Light`); Classic's quad is drawn this many times as strongly (`StaticLightMaterialKey`).
    pub intensity: f32,
    pub world_x: f32,
    pub world_z: f32,
    pub world_y: f32,
    /// The light image's size in tile widths of `LIGHT_PIXELS_PER_WORLD_TILE` of its pixels, times its item light
    /// scale; its quad's world size is this by `STATIC_LIGHT_BILLBOARD_WORLD_PER_TILE`.
    pub width_world: f32,
    pub height_world: f32,
    /// Under `LightCover::Uod`, the z of the lowest floor or roof over the light (`static_light_ceiling_z`), which its
    /// glow does not light walls from; `None` under the other covers and with nothing over it.
    pub ceiling: Option<i16>,
    /// Outside the player's cave (caves.rs `CaveSurroundings::Dimmed`): its light's colour fades as the scene's there
    /// (`light_scene::light_clip_tag`).
    pub cave_outside: bool,
    /// A dark light (`light_darkens`): Classic draws its darkening, and it lights nothing around it
    /// (`StaticLightInstance::lights_around`).
    pub dark: bool,
}

impl StaticLightInstance {
    /// Whether it lights the land and the statics around it: not a dark light (`light_darkens`), which takes light
    /// away and has none to give them.
    pub fn lights_around(&self) -> bool {
        !self.dark
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Component)]
#[component(clone_behavior = Ignore)]
pub struct StaticLightKey {
    pub map_id: u32,
    pub tile_x: u32,
    pub tile_y: u32,
    pub z: i16,
    pub graphic: u16,
    pub light_id: u32,
    pub hue_id: u16,
    /// The placed light it is (`PlacedKind::Light`), none for a static's: placed lights alike on one cell stay
    /// apart.
    pub placed: Option<PlacedId>,
}

impl Hash for StaticLightKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        let map_tile_x = (u64::from(self.map_id) << 32) | u64::from(self.tile_x);
        let tile_y_graphic_hue = (u64::from(self.tile_y) << 32)
            | (u64::from(self.graphic) << 16)
            | u64::from(self.hue_id);
        let light_z = (u64::from(self.light_id) << i16::BITS) | u64::from(self.z as u16);

        state.write_u64(map_tile_x);
        state.write_u64(tile_y_graphic_hue);
        state.write_u64(light_z);
        state.write_u64(self.placed.map_or(0, PlacedId::get));
    }
}

/// The visible static lights, changed only when a scan finds others (`sys_collect_visible_static_lights`).
#[derive(Resource, Clone, Default, PartialEq)]
pub struct RenderStaticLightInstances(pub Vec<StaticLightInstance>);

impl RenderStaticLightInstances {
    /// A hash of every light's key, colour, intensity, placement, size, ceiling and cave, in collection order: two runs
    /// that collected the same lights report the same digest (`status.static_lights.digest` on the control socket).
    pub fn digest(&self) -> u64 {
        let mut hasher = std::hash::DefaultHasher::new();
        for light in &self.0 {
            light.key.hash(&mut hasher);
            let values = light.color_rgb.into_iter().chain([light.intensity, light.world_x, light.world_z,
                light.world_y, light.width_world, light.height_world]);
            for value in values {
                value.to_bits().hash(&mut hasher);
            }
            light.ceiling.hash(&mut hasher);
            light.cave_outside.hash(&mut hasher);
        }
        hasher.finish()
    }
}

/// What `sys_collect_visible_static_lights` collected its lights from, besides the resources it watches for changes.
#[derive(Clone, PartialEq)]
pub struct StaticLightScanKey {
    enabled: bool,
    source: ClientLocalLightSource,
    target: StaticLightTarget,
    light_cover: LightCoverRule,
    show_hidden_multi_parts: bool,
    art_source: Option<ClientTextureSource>,
    map_id: u32,
    visible_chunk_keys: Vec<StaticChunkBatchKey>,
    z_cut: ZViewCut,
    // The caves are not here: their change rescans only when a light's cell changed (`StaticLightScan::lit_blocks`).
    /// `LazyStaticsStore::statics_revision`: what the store's blocks give.
    statics_revision: Option<u64>,
    /// Which of the optional packages the scan reads are loaded: one leaving is no change of the others.
    packages_present: [bool; 4],
}

/// The last scan of `sys_collect_visible_static_lights`: what it collected its lights from.
pub struct StaticLightScan {
    key: StaticLightScanKey,
    /// The `CavesRes::revision` of the caves it read.
    caves_revision: u64,
    /// The map blocks with a light source, whose cells' caves it read (`CavesRes::light_view`): a change of the caves
    /// of other cells keeps its lights.
    lit_blocks: HashSet<(u32, u32)>,
    /// The `PlacedObjects::revision` of the placed items it read, those of the visible blocks' cells and their lights'
    /// cover cells (`light_read_cells`). A change there scans again: it can light a block that had no light.
    placed_revision: u64,
}

/// The map blocks of the chunks `keys` along one axis, the chunks' `start` coordinate: from the first chunk's to past
/// the last one's.
fn visible_blocks(keys: &[StaticChunkBatchKey], start: fn(&StaticChunkBatchKey) -> u32) -> Range<u32> {
    let first = keys.iter().map(start).min().unwrap_or(0);
    let end = keys.iter().map(|key| (start(key) + key.scale) * CHUNK_STORAGE_BLOCKS_DIM).max().unwrap_or(0);
    first * CHUNK_STORAGE_BLOCKS_DIM..end
}

#[derive(Resource, Default)]
pub struct StaticLightDrawDebugState {
    last_instance_count: Option<usize>,
}

#[derive(Resource, Default)]
pub struct StaticLightMaterialCache {
    materials_by_key: HashMap<StaticLightMaterialKey, Handle<LightClipMaterial>>,
    /// The light textures, which the materials of their intensities share.
    images_by_mask: HashMap<StaticLightMaskKey, Handle<Image>>,
    /// Each light mask's sampled colour (`sampled_static_light_mask_color`), `None` where it has none: reading a mask
    /// unpacks it, too slow for every visible light on every frame.
    mask_color_by_light: HashMap<u32, Option<[f32; 3]>>,
    /// Whether each light id read darkens (`light_darkens`).
    darkens_by_light: HashMap<u32, bool>,
    hue_texture_bytes: Option<Vec<u8>>,
    hue_texture_failed: bool,
}

impl StaticLightMaterialCache {
    /// Whether the light.mul shape `light_id` darkens (`light_darkens`); a shape that cannot be read does not.
    fn light_darkens(&mut self, light_id: u32, world_lights: &udd_assets::world_lights::WorldLightsPackage) -> bool {
        *self.darkens_by_light.entry(light_id).or_insert_with(|| {
            world_lights.read_light_intensities(light_id).is_ok_and(|intensities| light_darkens(&intensities))
        })
    }
}

#[derive(Component)]
pub struct StaticLightEntity;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StaticLightSyncSignature {
    world_lights_loaded: bool,
    render_style: StaticLightRenderStyle,
    target: StaticLightTarget,
    material_alpha_bits: u32,
    /// When the drawn lights last changed (`RenderStaticLightInstances`); None with none drawn.
    lights_changed: Option<bevy::ecs::change_detection::Tick>,
}

fn static_light_sync_signature(
    lights_changed: Option<bevy::ecs::change_detection::Tick>,
    render_style: StaticLightRenderStyle,
    target: StaticLightTarget,
    material_alpha: f32,
    world_lights_loaded: bool,
) -> StaticLightSyncSignature {
    StaticLightSyncSignature {
        world_lights_loaded,
        render_style,
        target,
        material_alpha_bits: material_alpha.to_bits(),
        lights_changed,
    }
}

pub fn build_static_light_mesh() -> Mesh {
    use bevy::mesh::Indices;

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(
        Mesh::ATTRIBUTE_POSITION,
        vec![
            [-0.5, -0.5, 0.0],
            [0.5, -0.5, 0.0],
            [-0.5, 0.5, 0.0],
            [0.5, 0.5, 0.0],
        ],
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; 4]);
    // The image's first row (v 0) on top, at the billboard's +up.
    mesh.insert_attribute(
        Mesh::ATTRIBUTE_UV_0,
        vec![[0.0, 1.0], [1.0, 1.0], [0.0, 0.0], [1.0, 0.0]],
    );
    mesh.insert_indices(Indices::U32(vec![0, 2, 1, 1, 2, 3]));
    mesh
}

/// The light quad's scale along the billboard's right and up: the light image at its pixel size on the screen.
fn static_light_quad_scale(instance: &StaticLightInstance) -> Vec3 {
    let size = Vec2::new(instance.width_world, instance.height_world) * STATIC_LIGHT_BILLBOARD_WORLD_PER_TILE;
    size.extend(1.0)
}

fn static_light_billboard_rotation() -> Quat {
    Quat::from_mat3(&Mat3::from_cols(
        STATIC_LIGHT_BILLBOARD_RIGHT,
        STATIC_LIGHT_BILLBOARD_UP,
        STATIC_LIGHT_BILLBOARD_NORMAL,
    ))
}

/// A light the scan found: a light source static's, its tile data's `quality` its light.mul id, or a placed light's
/// (`ScannedLight::placed`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct ScannedLight {
    x: u32,
    y: u32,
    z: i16,
    graphic: u16,
    hue: u16,
    light_id: u32,
    /// The tile flags and height the caves read it with (`CavesRes::light_view`).
    flags: u64,
    height: i8,
    /// Its item light scale (`ItemLightScales`), which enlarges its light.mul shape.
    scale: f32,
    intensity: f32,
    placed: Option<PlacedId>,
}

impl ScannedLight {
    /// The placed light `light`, as a light source static of its light.mul id on its cell and z, of a graphic without
    /// a ClassicUO light colour (`PLACED_LIGHT_GRAPHIC`): its light.mul shape at its own size, whatever the style, as
    /// no item's light scale is its; read by the caves as a mobile, with no floor and no height; its hue tinting it as
    /// a static's, and its intensity multiplying it.
    fn placed(light: PlacedLight) -> Self {
        Self { x: light.x, y: light.y, z: light.z, graphic: PLACED_LIGHT_GRAPHIC, hue: light.hue,
            light_id: u32::from(light.light_id), flags: MOBILE_TILE_FLAGS, height: MOBILE_TILE_HEIGHT,
            scale: NEUTRAL_LIGHT_SCALE, intensity: light.intensity.get(), placed: Some(light.id) }
    }

    fn key(&self, map_id: u32) -> StaticLightKey {
        StaticLightKey { map_id, tile_x: self.x, tile_y: self.y, z: self.z, graphic: self.graphic,
            light_id: self.light_id, hue_id: self.hue, placed: self.placed }
    }

    /// Its light, keyed `key`, of the light.mul shape of `size` pixels coloured `color_rgb`, at the middle of its cell
    /// a little above its z.
    fn instance(&self, key: StaticLightKey, (width, height): (u16, u16), color_rgb: [f32; 3], ceiling: Option<i16>,
        cave_outside: bool, dark: bool) -> StaticLightInstance {
        StaticLightInstance {
            key,
            light_id: self.light_id,
            hue_id: self.hue,
            color_rgb: color_rgb.map(|channel| channel * self.intensity),
            intensity: self.intensity,
            world_x: self.x as f32 + 0.5,
            world_z: self.y as f32 + 0.5,
            world_y: scale_uo_z_to_bevy_units(self.z as f32) + STATIC_LIGHT_Y_BIAS,
            width_world: f32::from(width) / LIGHT_PIXELS_PER_WORLD_TILE * self.scale,
            height_world: f32::from(height) / LIGHT_PIXELS_PER_WORLD_TILE * self.scale,
            ceiling,
            cave_outside,
            dark,
        }
    }
}

pub fn sys_collect_visible_static_lights(
    statics_res: Res<StaticsStoreRes>,
    tilemeta_res: Option<Res<TileMetaPackageRes>>,
    world_lights_res: Option<Res<WorldLightsPackageRes>>,
    hues_package_res: Option<Res<HuesPackageRes>>,
    map_planes: Option<Res<MapPlanesRes>>,
    placed: Res<PlacedObjectsRes>,
    settings: Res<Settings>,
    uniform_state: Res<UniformState>,
    client_light_sprites: Res<RenderClientLightSprites>,
    light_scales: Res<ItemLightScales>,
    (scene_state, art_source): (Res<SceneStateData>, Res<StaticArtSourceState>),
    view_cuts: (Res<ZViewLimit>, Res<CavesRes>),
    chunks_q: Query<&crate::render::terrain::LCMesh>,
    mut material_cache: ResMut<StaticLightMaterialCache>,
    mut output: ResMut<RenderStaticLightInstances>,
    (mut debug_state, mut last_scan): (ResMut<StaticLightDrawDebugState>, Local<Option<StaticLightScan>>),
) {
    let (z_view, caves) = view_cuts;
    let map_id = scene_state.map_id;
    let mut visible_chunk_keys = chunks_q
        .iter()
        .filter(|chunk| chunk.parent_map_id == map_id)
        .map(|chunk| StaticChunkBatchKey {
            map_id,
            gx: chunk.gx,
            gy: chunk.gy,
            scale: chunk.scale,
        })
        .collect::<Vec<_>>();
    visible_chunk_keys.sort_by_key(|key| (key.gy, key.gx, key.scale));
    let (blocks_x, blocks_y) =
        (visible_blocks(&visible_chunk_keys, |key| key.gx), visible_blocks(&visible_chunk_keys, |key| key.gy));

    // The lights are scanned again only when what they are collected from changes: the scan reads every visible
    // block's statics and placed tiles, multis' parts among them.
    let scan_key = StaticLightScanKey {
        enabled: settings.world_rendering.enable_static_lights,
        source: local_light_source(uniform_state.local_lights.as_ref()),
        target: StaticLightTarget::for_uniform_state(&uniform_state),
        light_cover: uniform_state.light_cover_rule(),
        show_hidden_multi_parts: settings.world_rendering.show_hidden_multi_parts,
        art_source: art_source.active_source,
        map_id,
        visible_chunk_keys,
        z_cut: z_view.0,
        statics_revision: statics_res
            .0
            .get(map_id as usize)
            .and_then(|store| store.as_ref())
            .map(|store| store.lock().statics_revision()),
        packages_present: [
            tilemeta_res.is_some(),
            world_lights_res.is_some(),
            hues_package_res.is_some(),
            map_planes.is_some(),
        ],
    };
    // Not the map planes' change: land drawing changes their loaded blocks, while the lights read the land z from the
    // map package (`PackageLand`), whatever blocks are loaded.
    let changed = |resource: Option<bool>| resource.unwrap_or(false);
    let resources_changed = statics_res.is_changed()
        || changed(tilemeta_res.as_ref().map(|res| res.is_changed()))
        || changed(world_lights_res.as_ref().map(|res| res.is_changed()))
        || changed(hues_package_res.as_ref().map(|res| res.is_changed()))
        || light_scales.is_changed()
        || client_light_sprites.is_changed();
    let caves_revision = caves.revision();
    let placed = &placed.0;
    if let Some(scan) = last_scan.as_mut().filter(|scan| !resources_changed && scan.key == scan_key) {
        let caves_changed = scan.caves_revision != caves_revision && scan.lit_blocks.iter()
            .any(|&(gx, gy)| caves.changed_after(scan.caves_revision, map_block_cells(gx, gy)));
        // The revisions of one map's log alone compare: a change of map changes the scan key.
        let placed_changed = light_read_cells(blocks_x.clone(), blocks_y.clone())
            .is_some_and(|cells| placed.changed_after(map_id, scan.placed_revision, cells));
        (scan.caves_revision, scan.placed_revision) = (caves_revision, placed.revision());
        if !caves_changed && !placed_changed {
            return;
        }
    }
    let scan = last_scan.insert(StaticLightScan { key: scan_key, caves_revision, lit_blocks: HashSet::new(),
        placed_revision: placed.revision() });
    let StaticLightScanKey { enabled, source, target, light_cover, visible_chunk_keys, .. } = scan.key.clone();

    if enabled && source == ClientLocalLightSource::LightSprites {
        // A dark light's sprite takes light away: it has none to give the ground.
        let lights = client_light_sprites.instances.iter().filter(|sprite| !sprite.dark)
            .map(client_light_sprite_static_light).collect();
        output.set_if_neq(RenderStaticLightInstances(lights));
        log_static_light_instance_count(&output, &mut debug_state);
        return;
    }

    let statics_store = statics_res.0.get(map_id as usize).and_then(|x| x.as_ref());
    let (true, Some(tilemeta_res), Some(world_lights), Some(statics_store)) =
        (enabled, tilemeta_res, world_lights_res, statics_store)
    else {
        output.set_if_neq(RenderStaticLightInstances::default());
        return;
    };
    // The tile data of the art the statics are drawn with: an item drawn with Classic art keeps the clients' LightSource.
    let tilemeta = tilemeta_res.for_art(art_source.active_source).as_ref();
    let mut statics_store = statics_store.lock();
    // The light sprite styles enlarge the items LightScale.kdl lists; Classic draws light.mul as it is.
    let scaled = target == StaticLightTarget::ClientLightBuffer;

    let placed_cover = PlacedCover::read(
        tilemeta,
        placed,
        settings.world_rendering.show_hidden_multi_parts,
        map_id,
        blocks_x,
        blocks_y,
    );

    let mut lights = Vec::new();
    let mut seen = HashSet::new();
    // The land z the covers count from, read from the map package: the same whatever map blocks are loaded.
    let land = RefCell::new(PackageLand::default());
    for chunk_key in visible_chunk_keys {
        let start_gx = chunk_key.gx * CHUNK_STORAGE_BLOCKS_DIM;
        let start_gy = chunk_key.gy * CHUNK_STORAGE_BLOCKS_DIM;
        let end_gx = start_gx + chunk_key.scale * CHUNK_STORAGE_BLOCKS_DIM;
        let end_gy = start_gy + chunk_key.scale * CHUNK_STORAGE_BLOCKS_DIM;

        for gy in start_gy..end_gy {
            for gx in start_gx..end_gx {
                // The light source statics and the placed lights of the block, copied out of the store, which
                // `static_light_is_hidden` reads again for the cover cells.
                let block_lights = block_objects(&mut statics_store, placed, map_id, (gx, gy),
                        settings.world_rendering.show_hidden_multi_parts)
                    .filter_map(|tile| {
                        let meta = tilemeta.item_tile(tile.graphic as u32)
                            .filter(|meta| meta.flags & TILE_FLAG_LIGHT_SOURCE != 0)?;
                        let scale = if scaled { light_scales.scale(tile.graphic) } else { NEUTRAL_LIGHT_SCALE };
                        Some(ScannedLight { x: tile.x, y: tile.y, z: tile.z, graphic: tile.graphic, hue: tile.hue,
                            light_id: meta.quality as u32, flags: meta.flags, height: meta.height, scale,
                            intensity: NEUTRAL_LIGHT_INTENSITY, placed: None })
                    })
                    .chain(placed.lights_in(map_id, map_block_cells(gx, gy)).into_iter().map(ScannedLight::placed))
                    .collect::<Vec<_>>();
                if !block_lights.is_empty() {
                    scan.lit_blocks.insert((gx, gy));
                }

                for light in block_lights {
                    let Some(slot) = world_lights.0.present_slot(light.light_id) else {
                        continue;
                    };
                    if slot.width == 0 || slot.height == 0 {
                        continue;
                    }
                    // In the light sprite styles these lights light the ground alone: a dark light has none to give.
                    if scaled && material_cache.light_darkens(light.light_id, &world_lights.0) {
                        continue;
                    }

                    let (tile_x, tile_y) = (light.x, light.y);
                    let key = light.key(map_id);
                    let land_z =
                        |x: u32, y: u32| static_land_z(&land, map_planes.as_deref(), map_id, (x as i32, y as i32));
                    // The player's cave hides it, or draws it whatever the view's limit (caves.rs). Outside it the
                    // light is not darkened itself, the light buffer multiplying the scene, darkened already, but its
                    // colour fades as the scene's (`cave_outside`).
                    let Some(cave_light) = caves.light_view(tile_x, tile_y, light.z, light.flags, light.height,
                        || land_z(tile_x, tile_y).map(i32::from), z_view.0.max_z_at(tile_x as i32, tile_y as i32))
                    else {
                        continue;
                    };
                    let max_z = cave_light.max_z;
                    if !seen.insert(key)
                        || static_light_is_hidden(
                            &mut statics_store,
                            tilemeta,
                            &placed_cover,
                            light_cover,
                            &land_z,
                            tile_x,
                            tile_y,
                            light.z,
                            max_z,
                            z_view.0.roof_layer_at(tile_x as i32, tile_y as i32),
                        )
                    {
                        continue;
                    }
                    let ceiling = (light_cover == LightCoverRule::Uod)
                        .then(|| {
                            static_light_ceiling_z(
                                &mut statics_store,
                                tilemeta,
                                &placed_cover,
                                &land_z,
                                tile_x,
                                tile_y,
                                light.z,
                                max_z,
                                z_view.0.roof_layer_at(tile_x as i32, tile_y as i32),
                            )
                        })
                        .flatten();

                    let color_rgb = static_light_response_color_from_sources(
                        light.graphic,
                        light.hue,
                        light.light_id,
                        &world_lights.0,
                        hues_package_res.as_deref(),
                        &mut material_cache,
                    );
                    // Only Classic gets here with a dark light (the sprite styles leave it out above).
                    let dark = material_cache.light_darkens(light.light_id, &world_lights.0);
                    lights.push(light.instance(key, (slot.width, slot.height), color_rgb, ceiling, cave_light.outside,
                        dark));
                }
            }
        }
    }

    output.set_if_neq(RenderStaticLightInstances(lights));
    log_static_light_instance_count(&output, &mut debug_state);
}

fn log_static_light_instance_count(output: &RenderStaticLightInstances, debug_state: &mut StaticLightDrawDebugState) {
    if debug_state.last_instance_count != Some(output.0.len()) {
        console_logger::one(
            LogSev::Debug,
            LogAbout::RenderWorldArt,
            &format!("static light masks: instances={}", output.0.len()),
        );
        debug_state.last_instance_count = Some(output.0.len());
    }
}

pub fn sys_sync_static_light_entities(
    mut commands: Commands,
    instances: Res<RenderStaticLightInstances>,
    world_lights_res: Option<Res<WorldLightsPackageRes>>,
    hues_package_res: Option<Res<HuesPackageRes>>,
    uniform_state: Res<UniformState>,
    mut material_cache: ResMut<StaticLightMaterialCache>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<LightClipMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    light_scene: Option<Res<LightScene>>,
    mut mesh_handle: Local<Option<Handle<Mesh>>>,
    mut last_alpha: Local<Option<f32>>,
    mut last_clip_mode: Local<Option<LightClipMode>>,
    mut last_sync_signature: Local<Option<StaticLightSyncSignature>>,
    existing_q: Query<(Entity, &StaticLightKey), With<StaticLightEntity>>,
) {
    let Some(light_scene) = light_scene else {
        return;
    };
    let render_style = StaticLightRenderStyle::from_shading_mode(uniform_state.effects.shading_mode);
    let target = StaticLightTarget::for_uniform_state(&uniform_state);
    let clip_mode = LightClipMode::of(uniform_state.light_cover_rule());
    if *last_clip_mode != Some(clip_mode) {
        for (_, material) in materials.iter_mut() {
            material.extension.mode = clip_mode;
        }
        *last_clip_mode = Some(clip_mode);
    }
    let no_decals = RenderStaticLightInstances::default();
    let lights_changed = (target == StaticLightTarget::ClassicLightBuffer).then(|| instances.last_changed());
    let (instances, material_alpha) = match target {
        StaticLightTarget::ClassicLightBuffer => {
            (&*instances, classic_light_alpha(uniform_state.effects.static_light_decal_visibility))
        }
        // KR-like, Enhanced and UOD-Painterly draw the clients' light sprites instead (`client_light_sprites`).
        StaticLightTarget::ClientLightBuffer => (&no_decals, NO_DECAL_ALPHA),
    };
    let Some(world_lights) = world_lights_res else {
        let signature = static_light_sync_signature(
            lights_changed,
            render_style,
            target,
            material_alpha,
            false,
        );
        if *last_sync_signature == Some(signature) {
            return;
        }

        for (entity, _) in existing_q.iter() {
            commands.entity(entity).despawn();
        }
        *last_alpha = None;
        *last_sync_signature = Some(signature);
        return;
    };

    let signature = static_light_sync_signature(
        lights_changed,
        render_style,
        target,
        material_alpha,
        true,
    );
    if *last_sync_signature == Some(signature) {
        return;
    }

    let desired_keys = instances
        .0
        .iter()
        .map(|instance| instance.key)
        .collect::<HashSet<_>>();
    let existing_by_key = existing_q
        .iter()
        .map(|(entity, key)| (*key, entity))
        .collect::<HashMap<_, _>>();

    let mesh_handle = mesh_handle
        .get_or_insert_with(|| meshes.add(build_static_light_mesh()))
        .clone();
    let mut sync_complete = true;
    for instance in &instances.0 {
        let Some(material_handle) = static_light_material(
            instance.key.graphic,
            instance.light_id,
            instance.hue_id,
            instance.intensity,
            render_style,
            material_alpha,
            &world_lights.0,
            hues_package_res.as_deref(),
            &mut material_cache,
            &mut images,
            &mut materials,
            (&light_scene, clip_mode),
        ) else {
            sync_complete = false;
            continue;
        };

        let transform = Transform::from_xyz(instance.world_x, instance.world_y, instance.world_z)
            .with_rotation(static_light_billboard_rotation())
            .with_scale(static_light_quad_scale(instance));
        let key = instance.key;
        let tag = MeshTag::new(light_clip_tag(key.tile_x, key.tile_y, key.z, instance.ceiling, instance.cave_outside,
            transform.translation));

        if let Some(entity) = existing_by_key.get(&instance.key) {
            let _ = commands
                .entity(*entity)
                .insert((transform, tag, MeshMaterial3d(material_handle), RenderLayers::layer(LIGHT_BUFFER_LAYER)));
        } else {
            commands.spawn((
                Mesh3d(mesh_handle.clone()),
                MeshMaterial3d(material_handle),
                transform,
                tag,
                RenderLayers::layer(LIGHT_BUFFER_LAYER),
                instance.key,
                StaticLightEntity,
            ));
        }
    }

    if target == StaticLightTarget::ClassicLightBuffer && *last_alpha != Some(material_alpha) {
        for (key, handle) in &material_cache.materials_by_key {
            if let Some(mut material) = materials.get_mut(handle) {
                material.base.base_color = static_light_base_color(material_alpha * key.intensity());
            }
        }
        *last_alpha = Some(material_alpha);
    }

    for (entity, key) in existing_q.iter() {
        if !desired_keys.contains(key) {
            commands.entity(entity).despawn();
        }
    }

    if sync_complete {
        *last_sync_signature = Some(signature);
    } else {
        *last_sync_signature = None;
    }
}

/// The material of a light of `light_id`'s shape coloured by `graphic` and `hue_id`, `intensity` times as strong
/// (`StaticLightMaterialKey`); none while its shape cannot be read.
fn static_light_material(
    graphic: u16,
    light_id: u32,
    hue_id: u16,
    intensity: f32,
    render_style: StaticLightRenderStyle,
    material_alpha: f32,
    world_lights: &udd_assets::world_lights::WorldLightsPackage,
    hues_package: Option<&HuesPackageRes>,
    material_cache: &mut StaticLightMaterialCache,
    images: &mut Assets<Image>,
    materials: &mut Assets<LightClipMaterial>,
    (light_scene, clip_mode): (&LightScene, LightClipMode),
) -> Option<Handle<LightClipMaterial>> {
    let hue_source_kind = resolve_static_light_hue_source_kind(
        graphic,
        hue_id,
        hues_package,
        material_cache,
    );
    let mask_key = StaticLightMaskKey {
        light_id,
        hue_id: static_light_material_color_key(graphic, hue_id, hue_source_kind),
        hue_source: hue_source_kind,
        style: render_style,
    };
    let material_key = StaticLightMaterialKey::new(mask_key, intensity);
    if let Some(handle) = material_cache.materials_by_key.get(&material_key) {
        return Some(handle.clone());
    }
    let image_handle = match material_cache.images_by_mask.get(&mask_key) {
        Some(image) => image.clone(),
        None => {
            let image = static_light_image(graphic, light_id, hue_id, render_style, world_lights, hues_package,
                material_cache)?;
            let image = images.add(image);
            material_cache.images_by_mask.insert(mask_key, image.clone());
            image
        }
    };

    // The lights add into the light buffer with their values unchanged (not sRGB): light.mul's value over 31, which
    // the Classic rule takes off the darkness (`client_night::classic_composite`). Signed: the darkening pixels add a
    // negative value and deepen the darkness, as the client's do.
    let (base_color, alpha_mode) = (static_light_base_color(material_alpha * material_key.intensity()), AlphaMode::Add);
    let base = StandardMaterial {
        base_color,
        base_color_texture: Some(image_handle),
        alpha_mode,
        cull_mode: None,
        unlit: true,
        fog_enabled: false,
        depth_bias: STATIC_LIGHT_DEPTH_BIAS,
        ..default()
    };
    let extension = LightClipExtension { scene: light_scene.image.clone(), mode: clip_mode };
    let material_handle = materials.add(LightClipMaterial { base, extension });
    material_cache
        .materials_by_key
        .insert(material_key, material_handle.clone());
    Some(material_handle)
}

/// The texture of a light of `light_id`'s shape coloured by `graphic` and `hue_id` in `render_style`
/// (`StaticLightMaskKey`); none while its shape cannot be read.
fn static_light_image(
    graphic: u16,
    light_id: u32,
    hue_id: u16,
    render_style: StaticLightRenderStyle,
    world_lights: &udd_assets::world_lights::WorldLightsPackage,
    hues_package: Option<&HuesPackageRes>,
    material_cache: &mut StaticLightMaterialCache,
) -> Option<Image> {
    let slot = world_lights.present_slot(light_id)?;
    let intensities = match world_lights.read_light_intensities(light_id) {
        Ok(intensities) => drawn_light_intensities(intensities),
        Err(error) => {
            log::warn!("Failed to read static light mask {light_id}: {error:#}");
            return None;
        }
    };
    let mut rgba = static_light_mask_rgba(&intensities);

    {
        let hue_source = resolve_static_light_hue_source(
            graphic,
            hue_id,
            hues_package,
            material_cache,
        );
        apply_static_light_hue(&mut rgba, hue_source);
        apply_static_light_style(&mut rgba, slot.width as u32, slot.height as u32, render_style);
    }

    let mut image = Image::new(
        Extent3d {
            width: slot.width as u32,
            height: slot.height as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        static_light_texels(&intensities, &rgba),
        STATIC_LIGHT_TEXTURE_FORMAT,
        bevy::asset::RenderAssetUsages::default(),
    );
    image.sampler = bevy::image::ImageSampler::linear();
    Some(image)
}

impl StaticLightRenderStyle {
    /// A shader style, so the preset may pick it: every style that draws decals draws the same light masks of
    /// world_lights.uddp, and the style only changes their colour and alpha treatment (`static_light_style_profile`),
    /// never which asset is drawn. Which lights draw at all is `StaticLightTarget`'s.
    const fn from_shading_mode(shading_mode: u32) -> Self {
        match shading_mode {
            1 => Self::Enhanced,
            2 => Self::Kr,
            _ => Self::Classic,
        }
    }
}

fn static_light_style_profile(style: StaticLightRenderStyle) -> StaticLightStyleProfile {
    match style {
        StaticLightRenderStyle::Classic => StaticLightStyleProfile {
            max_alpha: STATIC_LIGHT_ALPHA,
            daylight_alpha: 0.0,
            darkness_gamma: 1.0,
            saturation: 1.05,
            brightness: 1.0,
            alpha_gamma: 1.0,
            cool_edge_tint: 0.0,
            mottle_strength: 0.0,
        },
        StaticLightRenderStyle::Enhanced => StaticLightStyleProfile {
            max_alpha: 0.50,
            daylight_alpha: 0.03,
            darkness_gamma: 1.12,
            saturation: 0.82,
            brightness: 0.92,
            alpha_gamma: 0.82,
            cool_edge_tint: 0.0,
            mottle_strength: 0.0,
        },
        StaticLightRenderStyle::Kr => StaticLightStyleProfile {
            max_alpha: 0.20,
            daylight_alpha: 0.0,
            darkness_gamma: 1.50,
            saturation: 0.62,
            brightness: 0.66,
            alpha_gamma: 1.70,
            cool_edge_tint: 0.18,
            mottle_strength: 0.22,
        },
    }
}

fn static_light_alpha_for_global_lighting(
    global_lighting: f32,
    style: StaticLightRenderStyle,
) -> f32 {
    let profile = static_light_style_profile(style);
    let darkness = (1.0 - global_lighting).clamp(0.0, 1.0);
    (profile.daylight_alpha + darkness.powf(profile.darkness_gamma))
        .clamp(0.0, profile.daylight_alpha + profile.max_alpha)
}

fn static_light_decal_alpha(
    global_lighting: f32,
    decal_visibility: f32,
    style: StaticLightRenderStyle,
) -> f32 {
    let profile = static_light_style_profile(style);
    let interaction = decal_visibility.clamp(MIN_DECAL_VISIBILITY, MAX_DECAL_VISIBILITY);
    let alpha = static_light_alpha_for_global_lighting(global_lighting, style) * interaction;
    alpha.clamp(0.0, (profile.daylight_alpha + profile.max_alpha) * 2.0)
}

fn static_light_base_color(alpha: f32) -> Color {
    Color::srgba(1.0, 1.0, 1.0, alpha)
}

pub fn static_light_response_color(graphic: u16) -> [f32; 3] {
    let Some(shader_id) = classicuo_light_shader_id(graphic) else {
        return [1.0, 0.72, 0.42];
    };
    if shader_id == 0 {
        return [1.0, 0.72, 0.42];
    }

    let color = sample_classicuo_light_shader(shader_id, 248);
    [
        f32::from(color[0]) / 255.0,
        f32::from(color[1]) / 255.0,
        f32::from(color[2]) / 255.0,
    ]
}

fn static_light_response_color_from_sources(
    graphic: u16,
    hue_id: u16,
    light_id: u32,
    world_lights: &udd_assets::world_lights::WorldLightsPackage,
    hues_package: Option<&HuesPackageRes>,
    material_cache: &mut StaticLightMaterialCache,
) -> [f32; 3] {
    if classicuo_light_shader_id(graphic).is_some_and(|shader_id| shader_id != 0) {
        return static_light_response_color(graphic);
    }

    if let Some(color) = package_hue_response_color(hue_id, hues_package, material_cache) {
        return color;
    }

    material_cache
        .mask_color_by_light
        .entry(light_id)
        .or_insert_with(|| {
            world_lights
                .read_light_intensities(light_id)
                .ok()
                .map(drawn_light_intensities)
                .and_then(|intensities| sampled_static_light_mask_color(&static_light_mask_rgba(&intensities)))
        })
        .unwrap_or([1.0, 0.72, 0.42])
}

fn package_hue_response_color(
    hue_id: u16,
    hues_package: Option<&HuesPackageRes>,
    material_cache: &mut StaticLightMaterialCache,
) -> Option<[f32; 3]> {
    let StaticLightHueSource::Package {
        hue_id,
        texture_bytes,
    } = package_hue_source(hue_id, hues_package, material_cache)?
    else {
        return None;
    };

    hue_response_color(texture_bytes, hue_id)
}

/// The colour `hue_id` gives a light: its colour in `hues.uddp` near its brightest, its largest channel 1. `None` for
/// no hue, a hue the package does not hold, or a black one. The light sprites of placed lights take it.
pub(super) fn light_hue_rgb(hue_id: u16, hues_package: &HuesPackageRes) -> Option<[f32; 3]> {
    if hue_id == 0 {
        return None;
    }
    hues_package.0.texture_coord_for_hue(hue_id)?;
    hue_response_color(hues_package.0.texture_bytes(), hue_id)
}

/// The colour of `hue_id` in the hue lookup `texture_bytes`, at `LIGHT_HUE_SAMPLE_LUMA`, its largest channel 1.
fn hue_response_color(texture_bytes: &[u8], hue_id: u16) -> Option<[f32; 3]> {
    normalized_response_color_from_rgba(sample_hue_lookup(texture_bytes, hue_id, LIGHT_HUE_SAMPLE_LUMA)?)
}

fn normalized_response_color_from_rgba(color: [u8; 4]) -> Option<[f32; 3]> {
    let mut rgb = [
        f32::from(color[0]) / 255.0,
        f32::from(color[1]) / 255.0,
        f32::from(color[2]) / 255.0,
    ];
    let max_channel = rgb[0].max(rgb[1]).max(rgb[2]);
    if max_channel <= 0.001 {
        return None;
    }

    rgb[0] /= max_channel;
    rgb[1] /= max_channel;
    rgb[2] /= max_channel;
    Some(rgb)
}

/// Whether a light.mul shape darkens: its darkening pixels outweigh its lighting ones. In the shipped light.mul these
/// are lights 31 to 36, ServUO's `LightType` `DarkSouthEast` to `DarkCircle300` ("negative light"); the 25 other
/// shapes with darkening pixels hold a few at their edges among thousands of lighting ones.
pub(super) fn light_darkens(intensities: &[i8]) -> bool {
    intensities.iter().map(|&value| i64::from(value)).sum::<i64>() < 0
}

/// A light.mul shape's intensities as the light is drawn: a dark light's (`light_darkens`) without its lighting pixels.
/// Lights 31 to 36 fill the rest of their rectangle with 1 (36 also has a few 3s in its shape), which the Classic
/// client takes a step off the darkness for: a lighter rectangle around the darkness at night, a defect not reproduced.
pub(super) fn drawn_light_intensities(mut intensities: Vec<i8>) -> Vec<i8> {
    if light_darkens(&intensities) {
        intensities.iter_mut().for_each(|value| *value = (*value).min(0));
    }
    intensities
}

/// A light's lighting pixels as RGBA8888, the hue and the style apply to: a positive intensity as grey, its 5 bits
/// widened to 8, opaque; the darkening and empty pixels transparent (`static_light_texels` adds the darkening back).
fn static_light_mask_rgba(intensities: &[i8]) -> Vec<u8> {
    intensities
        .iter()
        .flat_map(|&value| {
            let value = value.max(0) as u8;
            if value == 0 {
                return [0; 4];
            }
            let level = (value << 3) | (value >> 2);
            [level, level, level, u8::MAX]
        })
        .collect()
}

/// The light texture's `STATIC_LIGHT_TEXTURE_FORMAT` texels: the hued lighting pixels `rgba`
/// (`static_light_mask_rgba`), and each darkening pixel its negative intensity over `LIGHT_FULL_INTENSITY`, white
/// and opaque. The client takes a negative value off the darkness of every channel alike, whatever the light's colour
/// (0x00448c80); its coloured lights read their colour tables at a negative index (0x00449240 and its siblings), past
/// the table's start into the one before it, which brightens those pixels instead: a client bug, not reproduced.
fn static_light_texels(intensities: &[i8], rgba: &[u8]) -> Vec<u8> {
    let snorm = |value: f32| (value.clamp(-1.0, 1.0) * SNORM8_MAX).round() as i8 as u8;
    intensities
        .iter()
        .zip(rgba.as_chunks::<4>().0)
        .flat_map(|(&value, pixel)| {
            if value < 0 {
                let darkness = snorm(f32::from(value) / f32::from(LIGHT_FULL_INTENSITY));
                return [darkness, darkness, darkness, snorm(1.0)];
            }
            pixel.map(|channel| snorm(f32::from(channel) / f32::from(u8::MAX)))
        })
        .collect()
}

fn sampled_static_light_mask_color(rgba: &[u8]) -> Option<[f32; 3]> {
    let mut weighted_rgb = [0.0; 3];
    let mut alpha_sum = 0.0;
    for pixel in rgba.chunks_exact(4) {
        let alpha = f32::from(pixel[3]) / 255.0;
        if alpha <= 0.0 {
            continue;
        }
        weighted_rgb[0] += f32::from(pixel[0]) / 255.0 * alpha;
        weighted_rgb[1] += f32::from(pixel[1]) / 255.0 * alpha;
        weighted_rgb[2] += f32::from(pixel[2]) / 255.0 * alpha;
        alpha_sum += alpha;
    }
    if alpha_sum <= 0.001 {
        return None;
    }

    let mut color = [
        weighted_rgb[0] / alpha_sum,
        weighted_rgb[1] / alpha_sum,
        weighted_rgb[2] / alpha_sum,
    ];
    let max_channel = color[0].max(color[1]).max(color[2]);
    let min_channel = color[0].min(color[1]).min(color[2]);
    if max_channel <= 0.001 || max_channel - min_channel < 0.08 {
        return None;
    }

    color[0] /= max_channel;
    color[1] /= max_channel;
    color[2] /= max_channel;
    Some(color)
}

fn resolve_static_light_hue_source_kind(
    graphic: u16,
    hue_id: u16,
    hues_package: Option<&HuesPackageRes>,
    material_cache: &mut StaticLightMaterialCache,
) -> StaticLightHueSourceKind {
    resolve_static_light_hue_source(
        graphic,
        hue_id,
        hues_package,
        material_cache,
    )
    .kind()
}

#[derive(Clone, Copy)]
enum StaticLightHueSource<'a> {
    StoredRgb,
    ClassicLightShader(u16),
    Package {
        hue_id: u16,
        texture_bytes: &'a [u8],
    },
}

impl StaticLightHueSource<'_> {
    const fn kind(self) -> StaticLightHueSourceKind {
        match self {
            Self::StoredRgb => StaticLightHueSourceKind::StoredRgb,
            Self::ClassicLightShader(_) => StaticLightHueSourceKind::ClassicLightShader,
            Self::Package { .. } => StaticLightHueSourceKind::Package,
        }
    }
}

fn static_light_material_color_key(
    graphic: u16,
    hue_id: u16,
    hue_source_kind: StaticLightHueSourceKind,
) -> u16 {
    match hue_source_kind {
        StaticLightHueSourceKind::StoredRgb => 0,
        StaticLightHueSourceKind::ClassicLightShader => {
            classicuo_light_shader_id(graphic).unwrap_or(0)
        }
        _ => hue_id,
    }
}

fn resolve_static_light_hue_source<'a>(
    graphic: u16,
    hue_id: u16,
    hues_package: Option<&'a HuesPackageRes>,
    material_cache: &'a mut StaticLightMaterialCache,
) -> StaticLightHueSource<'a> {
    if let Some(shader_id) = classicuo_light_shader_id(graphic) {
        if shader_id != 0 {
            return StaticLightHueSource::ClassicLightShader(shader_id);
        }
        return StaticLightHueSource::StoredRgb;
    }

    if hue_id == 0 {
        return StaticLightHueSource::StoredRgb;
    }

    package_hue_source(hue_id, hues_package, material_cache)
        .unwrap_or(StaticLightHueSource::StoredRgb)
}

fn package_hue_source<'a>(
    hue_id: u16,
    hues_package: Option<&'a HuesPackageRes>,
    material_cache: &'a mut StaticLightMaterialCache,
) -> Option<StaticLightHueSource<'a>> {
    let package = hues_package?;
    package.0.texture_coord_for_hue(hue_id)?;
    if material_cache.hue_texture_bytes.is_none()
        && !material_cache.hue_texture_failed
    {
        material_cache.hue_texture_bytes = Some(package.0.texture_bytes().to_vec());
    }

    material_cache
        .hue_texture_bytes
        .as_deref()
        .map(|texture_bytes| StaticLightHueSource::Package {
            hue_id,
            texture_bytes,
        })
}

fn apply_static_light_hue(rgba: &mut [u8], source: StaticLightHueSource<'_>) {
    match source {
        StaticLightHueSource::StoredRgb => {}
        StaticLightHueSource::ClassicLightShader(shader_id) => {
            apply_static_light_hue_with_sampler(rgba, |luma| {
                sample_classicuo_light_shader(shader_id, luma)
            });
        }
        StaticLightHueSource::Package {
            hue_id,
            texture_bytes,
        } => {
            apply_static_light_hue_with_sampler(rgba, |luma| {
                sample_hue_lookup(texture_bytes, hue_id, luma).unwrap_or([luma, luma, luma, 255])
            });
        }
    }
}

fn apply_static_light_style(
    rgba: &mut [u8],
    width: u32,
    height: u32,
    style: StaticLightRenderStyle,
) {
    if style == StaticLightRenderStyle::Classic {
        return;
    }

    let profile = static_light_style_profile(style);
    for (index, pixel) in rgba.chunks_exact_mut(4).enumerate() {
        if pixel[3] == 0 {
            continue;
        }

        let alpha = f32::from(pixel[3]) / 255.0;
        let luma = f32::from(linear_luma_u8(pixel[0], pixel[1], pixel[2])) / 255.0;
        let mut rgb = [
            f32::from(pixel[0]) / 255.0,
            f32::from(pixel[1]) / 255.0,
            f32::from(pixel[2]) / 255.0,
        ];
        for channel in &mut rgb {
            *channel = (luma + (*channel - luma) * profile.saturation) * profile.brightness;
        }

        if profile.cool_edge_tint > 0.0 {
            let edge = (1.0 - alpha).clamp(0.0, 1.0);
            let cool = profile.cool_edge_tint * edge;
            rgb[0] *= 1.0 - cool * 0.55;
            rgb[1] *= 1.0 - cool * 0.20;
            rgb[2] *= 1.0 + cool * 0.18;
        }

        let mut alpha_out = alpha.powf(profile.alpha_gamma);
        if profile.mottle_strength > 0.0 && width > 0 && height > 0 {
            let x = (index as u32) % width;
            let y = ((index as u32) / width).min(height - 1);
            let edge = (1.0 - alpha).clamp(0.0, 1.0);
            let mottle = static_light_mottle(x, y);
            alpha_out *= 1.0 - profile.mottle_strength * edge * mottle;
            let shade = 1.0 - profile.mottle_strength * 0.35 * edge * mottle;
            for channel in &mut rgb {
                *channel *= shade;
            }
        }

        pixel[0] = (rgb[0].clamp(0.0, 1.0) * 255.0) as u8;
        pixel[1] = (rgb[1].clamp(0.0, 1.0) * 255.0) as u8;
        pixel[2] = (rgb[2].clamp(0.0, 1.0) * 255.0) as u8;
        pixel[3] = (alpha_out.clamp(0.0, 1.0) * 255.0) as u8;
    }
}

fn static_light_mottle(x: u32, y: u32) -> f32 {
    let hash = x
        .wrapping_mul(0x8DA6_B343)
        .wrapping_add(y.wrapping_mul(0xD816_3841))
        .rotate_left(13)
        ^ 0xA3C5_9AC3;
    f32::from(((hash ^ (hash >> 16)) & 0xFF) as u8) / 255.0
}

fn apply_static_light_hue_with_sampler(
    rgba: &mut [u8],
    mut sample_color: impl FnMut(u8) -> [u8; 4],
) {
    for pixel in rgba.chunks_exact_mut(4) {
        if pixel[3] == 0 {
            continue;
        }

        let luma = linear_luma_u8(pixel[0], pixel[1], pixel[2]);
        let color = sample_color(luma);
        pixel[0] = color[0];
        pixel[1] = color[1];
        pixel[2] = color[2];
        pixel[3] = ((u16::from(pixel[3]) * u16::from(color[3])) / 255) as u8;
    }
}

fn sample_hue_lookup(texture_bytes: &[u8], hue_id: u16, luma: u8) -> Option<[u8; 4]> {
    let coord = uocf::enhanced::hues::atlas_coord_for_hue(hue_id)?;
    let x = coord.x + u32::from(luma).min(udd_assets::hues::HUE_STRIP_WIDTH - 1);
    let y = coord.y;
    if x >= udd_assets::hues::HUES_TEXTURE_WIDTH || y >= udd_assets::hues::HUES_TEXTURE_HEIGHT {
        return None;
    }

    let offset = ((y * udd_assets::hues::HUES_TEXTURE_WIDTH + x) * 4) as usize;
    let end = offset.checked_add(4)?;
    let color = texture_bytes.get(offset..end)?;
    Some([color[0], color[1], color[2], color[3]])
}

fn linear_luma_u8(r: u8, g: u8, b: u8) -> u8 {
    ((u32::from(r) * 54 + u32::from(g) * 183 + u32::from(b) * 19) / 256) as u8
}

fn classicuo_light_shader_id(graphic: u16) -> Option<u16> {
    let mut color = match graphic {
        0x088C => Some(31),
        0x0FAC => Some(30),
        0x0FB1 => Some(60),
        0x1647 => Some(61),
        0x19BB | 0x1F2B => Some(40),
        0x9F66 => Some(0),
        _ => None,
    };

    if (0x09FB..=0x0A14).contains(&graphic) {
        color = Some(30);
    } else if (0x0A15..=0x0A29).contains(&graphic)
        || (0x0B1A..=0x0B1F).contains(&graphic)
        || (0x0B20..=0x0B25).contains(&graphic)
        || (0x0B26..=0x0B28).contains(&graphic)
    {
        color = Some(0);
    } else if (0x0DE1..=0x0DEA).contains(&graphic) {
        color = Some(31);
    } else if (0x1849..=0x1850).contains(&graphic)
        || (0x1853..=0x185A).contains(&graphic)
    {
        color = Some(61);
    } else if (0x197A..=0x19A9).contains(&graphic)
        || (0x19AB..=0x19B6).contains(&graphic)
    {
        color = Some(60);
    } else if (0x1ECD..=0x1ECF).contains(&graphic)
        || (0x1ED0..=0x1ED2).contains(&graphic)
    {
        color = Some(1);
    }

    if graphic == 0x1FD4 || graphic == 0x0F6C {
        color = Some(2);
    }

    if (0x0E2D..=0x0E30).contains(&graphic) {
        color = Some(62);
    } else if (0x0E31..=0x0E33).contains(&graphic) {
        color = Some(40);
    } else if (0x0E5C..=0x0E6A).contains(&graphic) {
        color = Some(6);
    } else if (0x12EE..=0x134D).contains(&graphic)
        || (0x306A..=0x329B).contains(&graphic)
        || (0x343B..=0x346C).contains(&graphic)
        || (0x3547..=0x354C).contains(&graphic)
    {
        color = Some(31);
    } else if (0x3914..=0x3929).contains(&graphic) {
        color = Some(1);
    } else if (0x3946..=0x3964).contains(&graphic)
        || (0x3967..=0x397A).contains(&graphic)
    {
        color = Some(6);
    } else if (0x398C..=0x399F).contains(&graphic) {
        color = Some(31);
    } else if (0x3E02..=0x3E0B).contains(&graphic) {
        color = Some(1);
    } else if (0x3E27..=0x3E3A).contains(&graphic) {
        color = Some(31);
    } else {
        match graphic {
            0x40FE => color = Some(40),
            0x40FF => color = Some(10),
            0x4100 => color = Some(20),
            0x4101 => color = Some(32),
            _ => {
                if (0x983B..=0x983D).contains(&graphic)
                    || (0x983F..=0x9841).contains(&graphic)
                {
                    color = Some(30);
                }
            }
        }
    }

    color
}

fn classicuo_light_shader_data(shader_id: u16) -> ([u8; 3], [usize; 3]) {
    match shader_id {
        1 => ([0x00, 0xFF, 0x00], [0, 1, 0]),
        2 => ([0x7F, 0x7F, 0xFF], [0, 0, 0]),
        6 => ([0xFF, 0x00, 0xFF], [2, 0, 1]),
        10 => ([0x3F, 0x3F, 0xFF], [0, 0, 0]),
        20 => ([0x00, 0xFF, 0x00], [0, 0, 0]),
        30 => ([0xFF, 0x7F, 0x00], [3, 3, 0]),
        31 => ([0xFF, 0x7F, 0x00], [1, 1, 0]),
        32 => ([0xFF, 0x00, 0xFF], [0, 0, 0]),
        40 => ([0xFF, 0x00, 0x00], [0, 0, 0]),
        50 => ([0xFF, 0xFF, 0x00], [0, 0, 0]),
        60 => ([0xFF, 0xFF, 0x00], [1, 1, 0]),
        61 => ([0xFF, 0xFF, 0x00], [4, 4, 0]),
        62 => ([0xFF, 0xFF, 0xFF], [4, 4, 4]),
        63 => ([0xFF, 0xFF, 0xFF], [5, 5, 5]),
        _ => ([0xFF, 0xFF, 0xFF], [0, 0, 0]),
    }
}

fn sample_classicuo_light_shader(shader_id: u16, luma: u8) -> [u8; 4] {
    let index = (luma >> 3).min(31) as usize;
    let (rgb, curves) = classicuo_light_shader_data(shader_id);
    [
        ((u16::from(CLASSICUO_LIGHT_CURVES[curves[0]][index]) * u16::from(rgb[0])) / 31) as u8,
        ((u16::from(CLASSICUO_LIGHT_CURVES[curves[1]][index]) * u16::from(rgb[1])) / 31) as u8,
        ((u16::from(CLASSICUO_LIGHT_CURVES[curves[2]][index]) * u16::from(rgb[2])) / 31) as u8,
        255,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::hash_map::DefaultHasher;

    fn static_light_key_hash(key: StaticLightKey) -> u64 {
        let mut hasher = DefaultHasher::new();
        key.hash(&mut hasher);
        hasher.finish()
    }

    /// The collection scans the statics again only when what it collects from changes, not on every frame, and a scan
    /// that finds the same lights leaves them unchanged for the systems that follow them.
    #[test]
    fn static_lights_are_collected_again_only_when_an_input_changes() {
        let mut settings = crate::settings::bundled_settings();
        settings.world_rendering.enable_static_lights = true;
        let uniform_state = UniformState {
            local_lights: Some(ClientLocalLights {
                source: ClientLocalLightSource::LightSprites,
                light_sprites_intensity: 1.0,
                light_mul_intensity: 1.0,
                centre_on_items: true,
            }),
            ..UniformState::for_tests()
        };
        let mut app = App::new();
        app.insert_resource(settings)
            .insert_resource(uniform_state)
            .insert_resource(StaticsStoreRes(Vec::new()))
            .insert_resource(SceneStateData { map_id: 0 })
            .init_resource::<RenderClientLightSprites>()
            .init_resource::<ItemLightScales>()
            .init_resource::<StaticArtSourceState>()
            .init_resource::<ZViewLimit>()
            .init_resource::<CavesRes>()
            .init_resource::<PlacedObjectsRes>()
            .init_resource::<StaticLightMaterialCache>()
            .init_resource::<RenderStaticLightInstances>()
            .init_resource::<StaticLightDrawDebugState>()
            .add_systems(Update, sys_collect_visible_static_lights);
        // A scan finds no light, and takes away one that was there.
        let rescanned = |app: &mut App| {
            app.world_mut().resource_mut::<RenderStaticLightInstances>().0 = vec![test_static_light_instance()];
            app.update();
            app.world().resource::<RenderStaticLightInstances>().0.is_empty()
        };
        assert!(rescanned(&mut app), "the first frame collects the lights");
        assert!(!rescanned(&mut app), "an unchanged frame collected the lights again");

        app.world_mut().resource_mut::<Settings>().world_rendering.show_hidden_multi_parts ^= true;
        assert!(rescanned(&mut app), "a changed setting did not collect the lights again");
        assert!(!rescanned(&mut app));

        app.world_mut().resource_mut::<RenderClientLightSprites>().set_changed();
        assert!(rescanned(&mut app), "changed light sprites were not taken again");
        let changed = |app: &App| app.world().resource_ref::<RenderStaticLightInstances>().last_changed();
        let found = changed(&app);
        app.world_mut().resource_mut::<RenderClientLightSprites>().set_changed();
        app.update();
        assert_eq!(changed(&app), found, "a scan that found the same lights changed them");
        assert!(!rescanned(&mut app));
    }

    /// Classic (no local lights setting) always takes light.mul; the light sprite styles what they pick.
    #[test]
    fn the_local_lights_take_the_source_their_style_picks() {
        assert_eq!(local_light_source(None), ClientLocalLightSource::LightMul);
        for source in [ClientLocalLightSource::LightSprites, ClientLocalLightSource::LightMul] {
            let local_lights = ClientLocalLights {
                source,
                light_sprites_intensity: 1.0,
                light_mul_intensity: 1.0,
                centre_on_items: true,
            };
            assert_eq!(local_light_source(Some(&local_lights)), source);
        }
    }

    #[test]
    fn static_light_key_hash_uses_all_fields() {
        let base = StaticLightKey {
            map_id: 1,
            tile_x: 100,
            tile_y: 200,
            z: -4,
            graphic: 0x0e31,
            light_id: 40,
            hue_id: 12,
            placed: None,
        };
        let base_hash = static_light_key_hash(base);

        for changed in [
            StaticLightKey { map_id: 2, ..base },
            StaticLightKey { tile_x: 101, ..base },
            StaticLightKey { tile_y: 201, ..base },
            StaticLightKey { z: -3, ..base },
            StaticLightKey { graphic: 0x0e32, ..base },
            StaticLightKey { light_id: 41, ..base },
            StaticLightKey { hue_id: 13, ..base },
            StaticLightKey { placed: PlacedId::new(crate::world::placed::LOCAL_ID_BASE), ..base },
        ] {
            assert_ne!(base_hash, static_light_key_hash(changed));
        }
    }

    fn test_static_light_instance() -> StaticLightInstance {
        StaticLightInstance {
            key: StaticLightKey {
                map_id: 1,
                tile_x: 10,
                tile_y: 20,
                z: 3,
                graphic: 0x0e31,
                light_id: 40,
                hue_id: 4,
                placed: None,
            },
            light_id: 40,
            hue_id: 4,
            color_rgb: [1.0, 0.5, 0.25],
            intensity: NEUTRAL_LIGHT_INTENSITY,
            world_x: 10.5,
            world_z: 20.5,
            world_y: 0.3,
            width_world: 2.0,
            height_world: 3.0,
            ceiling: None,
            cave_outside: false,
            dark: false,
        }
    }

    /// A placed light unhued at intensity 1 is the light of a light source static of its light.mul id on its cell and
    /// z, of a graphic without a ClassicUO light colour: the same place, size and colour, its key its own, and read by
    /// the caves as a mobile. Its intensity multiplies the colour the local lights read.
    #[test]
    fn a_placed_light_is_the_light_of_a_static_of_its_light_id() {
        use crate::world::placed::{LightIntensity, LOCAL_ID_BASE};
        const MAP_ID: u32 = 0;
        const UNCOLOURED_LAMP: u16 = 0x1234;
        const LAMP_HEIGHT: i8 = 10;
        const SHAPE: (u16, u16) = (150, 150);
        const COLOUR: [f32; 3] = [1.0, 0.72, 0.42];
        const BRIGHTER: f32 = 2.0;
        let placed = PlacedLight { id: PlacedId::new(LOCAL_ID_BASE).unwrap(), x: 100, y: 200, z: 5, hue: 0,
            light_id: 2, intensity: LightIntensity::default(), texture: None, scale: None };
        let light = ScannedLight::placed(placed);
        let lamp = ScannedLight { graphic: UNCOLOURED_LAMP, flags: TILE_FLAG_LIGHT_SOURCE, height: LAMP_HEIGHT,
            placed: None, ..light };
        let [of_light, of_lamp] = [light, lamp].map(|scanned| scanned.instance(scanned.key(MAP_ID), SHAPE, COLOUR,
            None, false, false));
        assert_eq!(StaticLightInstance { key: of_lamp.key, ..of_light }, of_lamp);
        assert_eq!(of_light.key, StaticLightKey { graphic: PLACED_LIGHT_GRAPHIC, placed: Some(placed.id),
            ..of_lamp.key });
        assert_eq!((light.flags, light.height, light.scale),
            (MOBILE_TILE_FLAGS, MOBILE_TILE_HEIGHT, NEUTRAL_LIGHT_SCALE));
        // Neither graphic has a ClassicUO light colour, so an unhued light keeps its shape's colour.
        let mut cache = StaticLightMaterialCache::default();
        for graphic in [PLACED_LIGHT_GRAPHIC, UNCOLOURED_LAMP] {
            assert_eq!(classicuo_light_shader_id(graphic), None);
            assert_eq!(resolve_static_light_hue_source_kind(graphic, 0, None, &mut cache),
                StaticLightHueSourceKind::StoredRgb);
        }

        let bright = ScannedLight::placed(PlacedLight { intensity: LightIntensity::new(BRIGHTER), ..placed });
        let of_bright = bright.instance(bright.key(MAP_ID), SHAPE, COLOUR, None, false, false);
        assert_eq!((of_bright.color_rgb, of_bright.intensity), (COLOUR.map(|channel| channel * BRIGHTER), BRIGHTER));
    }

    /// Classic draws a light's intensity in `LIGHT_INTENSITY_STEPS` per unit, one material per step and texture: a
    /// light as it comes has its alpha unchanged.
    #[test]
    fn classic_draws_a_lights_intensity_in_steps() {
        use crate::world::placed::MAX_LIGHT_INTENSITY;
        let mask = StaticLightMaskKey { light_id: 2, hue_id: 0, hue_source: StaticLightHueSourceKind::StoredRgb,
            style: StaticLightRenderStyle::Classic };
        let key = |intensity| StaticLightMaterialKey::new(mask, intensity);
        for (intensity, drawn) in [(NEUTRAL_LIGHT_INTENSITY, 1.0), (1.5, 1.5), (0.3, 0.3125),
            (MAX_LIGHT_INTENSITY, MAX_LIGHT_INTENSITY)] {
            assert_eq!(key(intensity).intensity(), drawn, "{intensity}");
        }
        assert_eq!(key(1.01), key(NEUTRAL_LIGHT_INTENSITY), "one step");
        assert_ne!(key(1.1), key(NEUTRAL_LIGHT_INTENSITY));
        assert_eq!(key(1.1).mask, mask);
    }

    /// A light image one tile width square covers a tile's diamond on the screen, as the Classic client draws it at
    /// its pixel size: the quad faces the camera, so the screen's axes are the billboard's right and up, along which
    /// the ground's diagonals measure a tile's 44 pixels across and down.
    #[test]
    fn a_tile_sized_light_covers_a_tile_diamond_on_screen() {
        const EPSILON: f32 = 1e-5;
        let across = Vec3::new(1.0, 0.0, -1.0);
        let down = Vec3::new(1.0, 0.0, 1.0);
        let camera = crate::render::view::camera::PlayerCamera::BASE_OFFSET_FROM_PLAYER.normalize();
        assert!(STATIC_LIGHT_BILLBOARD_NORMAL.abs_diff_eq(camera, EPSILON));
        assert!(across.dot(STATIC_LIGHT_BILLBOARD_UP).abs() < EPSILON && down.dot(STATIC_LIGHT_BILLBOARD_RIGHT).abs() < EPSILON);
        let tile = StaticLightInstance { width_world: 1.0, height_world: 1.0, ..test_static_light_instance() };
        let scale = static_light_quad_scale(&tile);
        assert!((scale.x - across.dot(STATIC_LIGHT_BILLBOARD_RIGHT).abs()).abs() < EPSILON, "{scale}");
        assert!((scale.y - down.dot(STATIC_LIGHT_BILLBOARD_UP).abs()).abs() < EPSILON, "{scale}");
        assert_eq!(scale.z, 1.0);
    }

    /// The light.mul image shows as the client copies it, unmirrored: its first column (u 0) on the screen's left and
    /// its first row (v 0) on top, the screen's axes taken from the player camera's own placement.
    #[test]
    fn the_light_image_is_not_mirrored_on_screen() {
        use bevy::mesh::VertexAttributeValues;
        let camera = Transform::from_translation(crate::render::view::camera::PlayerCamera::BASE_OFFSET_FROM_PLAYER)
            .looking_at(Vec3::ZERO, Vec3::Y);
        let mesh = build_static_light_mesh();
        let Some(VertexAttributeValues::Float32x3(positions)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else {
            panic!("positions");
        };
        let Some(VertexAttributeValues::Float32x2(uvs)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0) else {
            panic!("uvs");
        };
        for (position, [u, v]) in positions.iter().zip(uvs) {
            let world = static_light_billboard_rotation() * Vec3::from_array(*position);
            let (screen_x, screen_y) = (world.dot(*camera.right()), world.dot(*camera.up()));
            assert_eq!(screen_x < 0.0, *u == 0.0, "{position:?} uv ({u}, {v})");
            assert_eq!(screen_y > 0.0, *v == 0.0, "{position:?} uv ({u}, {v})");
        }
    }

    #[test]
    fn static_light_sync_signature_tracks_sync_inputs() {
        let changed = Some(bevy::ecs::change_detection::Tick::new(1));
        let base = static_light_sync_signature(
            changed,
            StaticLightRenderStyle::Classic,
            StaticLightTarget::ClassicLightBuffer,
            0.5,
            true,
        );
        assert_eq!(
            base,
            static_light_sync_signature(
                changed,
                StaticLightRenderStyle::Classic,
                StaticLightTarget::ClassicLightBuffer,
                0.5,
                true,
            )
        );

        let changed_again = Some(bevy::ecs::change_detection::Tick::new(2));
        assert_ne!(
            base,
            static_light_sync_signature(
                changed_again,
                StaticLightRenderStyle::Classic,
                StaticLightTarget::ClassicLightBuffer,
                0.5,
                true,
            )
        );
        assert_ne!(
            base,
            static_light_sync_signature(
                changed,
                StaticLightRenderStyle::Enhanced,
                StaticLightTarget::ClassicLightBuffer,
                0.5,
                true,
            )
        );
        assert_ne!(
            base,
            static_light_sync_signature(
                changed,
                StaticLightRenderStyle::Classic,
                StaticLightTarget::ClassicLightBuffer,
                0.25,
                true,
            )
        );
        assert_ne!(
            base,
            static_light_sync_signature(
                changed,
                StaticLightRenderStyle::Classic,
                StaticLightTarget::ClassicLightBuffer,
                0.5,
                false,
            )
        );
        assert_ne!(
            base,
            static_light_sync_signature(
                changed,
                StaticLightRenderStyle::Classic,
                StaticLightTarget::ClientLightBuffer,
                0.5,
                true,
            )
        );
    }

    #[test]
    fn package_hue_source_samples_packed_hue_row() {
        let mut texture = vec![
            0u8;
            udd_assets::hues::HUES_TEXTURE_WIDTH as usize
                * udd_assets::hues::HUES_TEXTURE_HEIGHT as usize
                * 4
        ];
        let coord = uocf::enhanced::hues::atlas_coord_for_hue(1).expect("hue 1 coord");
        let sample_x = coord.x + 128;
        let offset =
            ((coord.y * udd_assets::hues::HUES_TEXTURE_WIDTH + sample_x) * 4) as usize;
        texture[offset..offset + 4].copy_from_slice(&[10, 20, 30, 128]);
        let mut rgba = vec![128, 128, 128, 200];

        apply_static_light_hue(
            &mut rgba,
            StaticLightHueSource::Package {
                hue_id: 1,
                texture_bytes: &texture,
            },
        );

        assert_eq!(&rgba, &[10, 20, 30, 100]);
    }

    #[test]
    fn stored_rgb_source_keeps_colored_payload() {
        let mut rgba = vec![1, 2, 3, 4];

        apply_static_light_hue(&mut rgba, StaticLightHueSource::StoredRgb);

        assert_eq!(&rgba, &[1, 2, 3, 4]);
    }

    #[test]
    fn classicuo_graphic_light_shader_recolors_mask() {
        let mut rgba = vec![248, 248, 248, 255];

        apply_static_light_hue(&mut rgba, StaticLightHueSource::ClassicLightShader(40));

        assert_eq!(&rgba, &[255, 0, 0, 255]);
        assert_eq!(classicuo_light_shader_id(0x0E31), Some(40));
    }

    #[test]
    fn static_light_alpha_follows_global_lighting_gap() {
        assert_eq!(
            static_light_alpha_for_global_lighting(1.0, StaticLightRenderStyle::Classic),
            0.0
        );
        assert_eq!(
            static_light_alpha_for_global_lighting(0.75, StaticLightRenderStyle::Classic),
            0.25
        );
        assert_eq!(
            static_light_alpha_for_global_lighting(0.0, StaticLightRenderStyle::Classic),
            STATIC_LIGHT_ALPHA
        );
    }

    #[test]
    fn static_light_alpha_differs_by_render_style() {
        let classic = static_light_alpha_for_global_lighting(1.0, StaticLightRenderStyle::Classic);
        let enhanced = static_light_alpha_for_global_lighting(1.0, StaticLightRenderStyle::Enhanced);
        let kr_mid = static_light_alpha_for_global_lighting(0.75, StaticLightRenderStyle::Kr);

        assert_eq!(classic, 0.0);
        assert!(enhanced > classic);
        assert!(
            kr_mid
                < static_light_alpha_for_global_lighting(0.75, StaticLightRenderStyle::Classic)
        );
    }

    #[test]
    fn decal_visibility_gates_visible_static_light_alpha() {
        assert_eq!(
            static_light_decal_alpha(0.0, 0.0, StaticLightRenderStyle::Kr),
            0.0
        );
        assert!(
            static_light_decal_alpha(0.0, 0.5, StaticLightRenderStyle::Kr)
                < static_light_decal_alpha(0.0, 1.0, StaticLightRenderStyle::Kr)
        );
    }

    /// UOD-Painterly's glow at its presets (global_lighting 1.08, the light level dimming) is the glow its former
    /// scene multipliers gave (0.76 at night, 0.56 in caves), within 0.002; none by day.
    #[test]
    fn painterly_glow_keeps_its_strength_under_the_light_level() {
        use crate::render::lighting::client_night::NIGHT_MAP_MEAN;
        const PRESET_GLOBAL_LIGHTING: f32 = 1.08;
        const NIGHT_VISIBILITY: f32 = 0.2;
        const TOLERANCE: f32 = 0.002;
        const PAINTERLY_STRENGTH: f32 = 0.0;
        let lighting = |light_level| ClientNightLighting {
            light_level,
            overlay_strength: Some(PAINTERLY_STRENGTH),
            overlay_color: Some(NIGHT_MAP_MEAN),
        };
        let style = StaticLightRenderStyle::Kr;
        for (light_level, former_global_lighting) in [(10, 0.76), (26, 0.56)] {
            let now = light_glow_strength(PRESET_GLOBAL_LIGHTING, Some(&lighting(light_level)), NIGHT_VISIBILITY, style);
            let before = static_light_decal_alpha(former_global_lighting, NIGHT_VISIBILITY, style);
            assert!(now > NO_LIGHT_SPRITE_GLOW && (now - before).abs() < TOLERANCE, "L{light_level}: {now} vs {before}");
        }
        assert_eq!(light_glow_strength(PRESET_GLOBAL_LIGHTING, Some(&lighting(0)), 1.0, style), NO_LIGHT_SPRITE_GLOW);
    }

    #[test]
    fn response_color_uses_classicuo_light_shader_when_known() {
        assert_eq!(static_light_response_color(0x0E31), [1.0, 0.0, 0.0]);
        assert_eq!(static_light_response_color(0x1234), [1.0, 0.72, 0.42]);
    }

    #[test]
    fn sampled_mask_response_color_uses_colored_alpha_weighted_pixels() {
        let rgba = vec![
            255, 64, 0, 255,
            0, 255, 0, 0,
            192, 32, 0, 128,
        ];

        let color = sampled_static_light_mask_color(&rgba).expect("colored mask response");

        assert_eq!(color[0], 1.0);
        assert!(color[1] > 0.17 && color[1] < 0.24);
        assert_eq!(color[2], 0.0);
    }

    #[test]
    fn sampled_mask_response_color_rejects_grayscale_masks() {
        let rgba = vec![
            220, 220, 220, 255,
            64, 64, 64, 128,
        ];

        assert_eq!(sampled_static_light_mask_color(&rgba), None);
    }

    #[test]
    fn a_light_mask_widens_its_lighting_intensities_and_leaves_the_darkening_out() {
        assert_eq!(static_light_mask_rgba(&[31, 16, 0, -12]), vec![
            255, 255, 255, 255,
            132, 132, 132, 255,
            0, 0, 0, 0,
            0, 0, 0, 0,
        ]);
    }

    #[test]
    fn a_light_texture_signs_its_darkening_pixels_whatever_the_hue() {
        let intensities = [31, -31, -16, 0];
        let hued = [255, 128, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let texels = static_light_texels(&intensities, &hued).into_iter().map(|byte| byte as i8).collect::<Vec<_>>();

        assert_eq!(texels, vec![
            127, 64, 0, 127,
            -127, -127, -127, 127,
            -66, -66, -66, 127,
            0, 0, 0, 0,
        ]);
    }

    /// A dark light (light.mul 31 to 36: a darkening shape in a rectangle of 1s) loses its 1s, so its rectangle adds no
    /// light around the darkness; a light with a few darkening pixels at its edge keeps them.
    #[test]
    fn a_dark_light_draws_its_darkness_alone() {
        const DARK: [i8; 6] = [1, 1, -17, -3, 3, 1];
        const LIT: [i8; 5] = [29, 10, -3, -5, 0];
        assert!(light_darkens(&DARK) && !light_darkens(&LIT));
        assert_eq!(drawn_light_intensities(DARK.to_vec()), [0, 0, -17, -3, 0, 0]);
        assert_eq!(drawn_light_intensities(LIT.to_vec()), LIT);
        assert!(static_light_mask_rgba(&drawn_light_intensities(DARK.to_vec())).iter().all(|&byte| byte == 0));
    }

    #[test]
    fn package_hue_response_color_normalizes_sampled_hue() {
        let color = normalized_response_color_from_rgba([64, 128, 32, 255])
            .expect("normalized hue response");

        assert_eq!(color[0], 0.5);
        assert_eq!(color[1], 1.0);
        assert_eq!(color[2], 0.25);
    }

    #[test]
    fn package_hue_response_color_rejects_black_sample() {
        assert_eq!(normalized_response_color_from_rgba([0, 0, 0, 255]), None);
    }

    #[test]
    fn kr_style_desaturates_and_tightens_light_mask() {
        let mut rgba = vec![255, 96, 0, 128];

        apply_static_light_style(&mut rgba, 1, 1, StaticLightRenderStyle::Kr);

        assert!(rgba[0] < 255);
        assert!(rgba[0] - rgba[1] < 255 - 96);
        assert!(rgba[3] < 128);
    }
}
