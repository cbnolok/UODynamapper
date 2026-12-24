//! Draws the clients' light sprites (`client_light_sprites`) into the light buffer (`client_night`): one entity, whose
//! mesh holds a quad for each sprite and whose storage buffer holds each sprite's record, from which the vertex shader
//! places its quad (art/light_sprites.wesl), as the statics' batches draw. Zoomed far out there are tens of thousands of
//! sprites, and an entity each cost the CPU several times the rest of the frame.
//!
//! The sprites blend over one another, so their order shows. They draw as Bevy's transparent phase draws separate
//! entities, the farthest from the camera first; those at one depth, many under the tilted camera, draw in the order
//! their scan lists them.

use super::client_light_sprites::{
    light_texture_glow_rgb, ClientLightSpriteCache, ClientLightSpriteInstance, RenderClientLightSprites, RGBA_TEXEL_BYTES,
};
use super::client_night::{LightBufferCamera, LIGHT_BUFFER_LAYER};
use super::light_scene::{light_clip_tag, specialize_light_clip, LightClipMode, LightScene};
use super::light_id_sprites::LightIdSprites;
use super::static_lights::drawn_light_intensities;
use crate::content::{TexAuxEcPackageRes, TileMetaPackageRes};
use crate::render::statics::statics_draw::build_art_batch_mesh;
use crate::render::uniform_state::UniformState;
use crate::render::view::camera::PlayerCamera;
use crate::settings::ClientTextureSource;
use bevy::asset::RenderAssetUsages;
use bevy::camera::primitives::{Frustum, Sphere};
use bevy::camera::visibility::{NoFrustumCulling, RenderLayers, VisibilitySystems};
use bevy::image::ImageSampler;
use bevy::math::FloatOrd;
use bevy::mesh::{MeshTag, MeshVertexBufferLayoutRef};
use bevy::pbr::{MaterialPipeline, MaterialPipelineKey};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::render_phase::ViewRangefinder3d;
use bevy::render::render_resource::{
    AsBindGroup, Extent3d, RenderPipelineDescriptor, SpecializedMeshPipelineError, TextureDimension, TextureFormat,
    TextureViewDescriptor, TextureViewDimension,
};
use bevy::render::storage::ShaderBuffer;
use bevy::shader::ShaderRef;
use bytemuck::{Pod, Zeroable};
use std::collections::BTreeSet;
use udd_assets::tex_aux_ec::TEX_AUX_EC_TERRAIN_TEXTURE_KEY_BASE;
use udd_assets::world_lights::{WorldLightsPackage, LIGHT_FULL_INTENSITY};

const LIGHT_SPRITES_SHADER: &str = "shaders/world/art/light_sprites.wesl";
/// The most light textures loaded: the layers wgpu allows a texture by default. The clients' items name 30, the ones
/// `tex_aux_ec.uddp` holds.
const MAX_LIGHT_TEXTURES: usize = 256;
/// Where a record's texture height starts in its `extent` (art/light_sprites.wesl).
const RECORD_HEIGHT_SHIFT: u32 = 16;
/// The keys of the dark lights' light.mul shapes among the light textures (`dark_light_shape_key`): tex_aux_ec.uddp
/// keys its terrain textures with this bit set and their `TerrainTexture.uop` entry below it, so no entry has it.
const DARK_LIGHT_SHAPE_KEYS: u32 = TEX_AUX_EC_TERRAIN_TEXTURE_KEY_BASE;
/// A dark light's colour (`LightSpriteRecord::tint`): light taken away. Over an empty light buffer its sprite leaves
/// minus its alpha, the shape's darkening over `LIGHT_FULL_INTENSITY`, which the night composite reads as as many
/// light levels more (effects/client_night_composite.wesl).
const DARK_LIGHT_TINT: [f32; 3] = [-1.0; 3];
/// The largest channel value of the light textures' texels.
const TEXEL_CHANNEL_MAX: u8 = u8::MAX;
/// How far the camera's unit direction moves before the sprites are sorted again. The camera that follows the player
/// works its direction out anew each frame, up to 4e-5 off in its rounding, as it walks.
const SORT_DIRECTION_TOLERANCE: f32 = 1e-4;

/// A light texture of `LightTextures`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct LightTexture {
    layer: u32,
    /// In texels.
    pub size: UVec2,
    /// Its colour where it shows (`light_texture_glow_rgb`).
    pub glow_rgb: [f32; 3],
    /// A dark light's light.mul shape (`dark_light_shape_key`).
    pub dark: bool,
}

/// The key of the light.mul shape of the dark light id `light_id` among the light textures (`LightTextures::get`).
pub(super) fn dark_light_shape_key(light_id: u16) -> u32 {
    DARK_LIGHT_SHAPE_KEYS | u32::from(light_id)
}

/// The light textures of every item light, of the placed lights and of the light id sprites, by their
/// `TerrainTexture.uop` entry, and the light.mul shapes of the dark light ids (`dark_light_shape_key`): each lies in
/// the first corner of its own layer of `image`, whose layers are as large as the largest of them.
pub(super) struct LightTextures {
    image: Handle<Image>,
    by_entry: HashMap<u32, LightTexture>,
}

impl LightTextures {
    /// Reads them from `tex_aux`: those the items' lights name, every light texture it holds, which a placed light may
    /// pick, and those of `light_id_sprites`; and the shapes of its dark lights from `world_lights`
    /// (`dark_light_shape_rgba`). The sprites of a texture that is missing or cannot be read, which a warning names,
    /// or that has no visible texel are not drawn.
    pub(super) fn load(tilemeta: &TileMetaPackageRes, tex_aux: &TexAuxEcPackageRes, light_id_sprites: &LightIdSprites,
        world_lights: Option<&WorldLightsPackage>, images: &mut Assets<Image>) -> Self {
        // An item may have another light drawn with Classic art than with Enhanced art.
        let entries = ClientTextureSource::ALL
            .into_iter()
            .flat_map(|art| tilemeta.for_art(Some(art)).item_lights())
            .map(|light| light.light_texture_entry)
            .chain(tex_aux.0.light_texture_entries())
            .chain(light_id_sprites.iter().filter_map(|(_, sprite)| sprite.texture.map(u32::from)))
            .collect::<BTreeSet<_>>();
        if entries.len() > MAX_LIGHT_TEXTURES {
            log::warn!("The items name {} light textures: the lights of those past {MAX_LIGHT_TEXTURES} are not drawn",
                entries.len());
        }
        let read = entries.into_iter().take(MAX_LIGHT_TEXTURES).filter_map(|entry| {
            let (width, height, rgba) = tex_aux
                .0
                .load_terrain_texture_rgba(entry)
                .inspect_err(|error| {
                    log::warn!("No lights of texture {entry} are drawn, repack tex_aux_ec.uddp: {error:#}");
                })
                .ok()?;
            Some((entry, UVec2::new(u32::from(width), u32::from(height)), rgba, false))
        });
        let dark = light_id_sprites.iter().filter(|(_, sprite)| sprite.texture.is_none()).filter_map(|(light_id, _)| {
            let shape = world_lights.and_then(|world_lights| {
                let slot = world_lights.present_slot(u32::from(light_id))?;
                let intensities = world_lights.read_light_intensities(u32::from(light_id)).ok()?;
                Some((UVec2::new(u32::from(slot.width), u32::from(slot.height)), dark_light_shape_rgba(intensities)))
            });
            if shape.is_none() {
                log::warn!(
                    "Dark light {light_id} draws no sprite: world_lights.uddp has no light.mul shape {light_id}");
            }
            let (size, rgba) = shape?;
            Some((dark_light_shape_key(light_id), size, rgba, true))
        });
        let (image, by_entry) = pack_light_textures(read.chain(dark));
        Self { image: images.add(image), by_entry }
    }

    pub(super) fn get(&self, entry: u32) -> Option<LightTexture> {
        self.by_entry.get(&entry).copied()
    }
}

/// A dark light's light.mul shape as a light texture: white, its alpha each pixel's darkening over
/// `LIGHT_FULL_INTENSITY` (`drawn_light_intensities`), so the sprite drawn in `DARK_LIGHT_TINT` takes as many light
/// levels off as Classic's does. A shape without a darkening pixel shows nothing.
fn dark_light_shape_rgba(intensities: Vec<i8>) -> Vec<u8> {
    let darkest = f32::from(LIGHT_FULL_INTENSITY);
    drawn_light_intensities(intensities)
        .into_iter()
        .flat_map(|value| {
            let darkening = (-f32::from(value)).clamp(0.0, darkest) / darkest;
            let alpha = (darkening * f32::from(TEXEL_CHANNEL_MAX)).round() as u8;
            [TEXEL_CHANNEL_MAX, TEXEL_CHANNEL_MAX, TEXEL_CHANNEL_MAX, alpha]
        })
        .collect()
}

/// The RGBA8888 `textures` (key, size, texels, a dark light's shape) as the layers of one image, without those that
/// show nothing.
///
/// The light buffer takes their 8-bit values unchanged (not sRGB), so it blends them as the client blends its sprites
/// (SRCALPHA, INVSRCALPHA) and the composite reads them back. Linear filtering and clamped addressing, no mips, as the
/// client's light map.
fn pack_light_textures(
    textures: impl IntoIterator<Item = (u32, UVec2, Vec<u8>, bool)>,
) -> (Image, HashMap<u32, LightTexture>) {
    let textures = textures
        .into_iter()
        .filter_map(|(entry, size, rgba, dark)| Some((entry, size, light_texture_glow_rgb(&rgba)?, rgba, dark)))
        .collect::<Vec<_>>();
    let layer_size = textures.iter().fold(UVec2::ONE, |largest, (_, size, ..)| largest.max(*size));
    let row_bytes = |size: UVec2| size.x as usize * RGBA_TEXEL_BYTES;
    let layer_bytes = row_bytes(layer_size) * layer_size.y as usize;
    // An image has a layer, also with no texture.
    let mut texels = vec![0; layer_bytes * textures.len().max(1)];
    let mut by_entry = HashMap::default();
    for ((index, layer), (entry, size, glow_rgb, rgba, dark)) in
        texels.chunks_exact_mut(layer_bytes).enumerate().zip(&textures) {
        for (target, row) in layer.chunks_exact_mut(row_bytes(layer_size)).zip(rgba.chunks_exact(row_bytes(*size))) {
            target[..row.len()].copy_from_slice(row);
        }
        by_entry.insert(*entry, LightTexture { layer: index as u32, size: *size, glow_rgb: *glow_rgb, dark: *dark });
    }
    let layers = (texels.len() / layer_bytes) as u32;
    let mut image = Image::new(
        Extent3d { width: layer_size.x, height: layer_size.y, depth_or_array_layers: layers },
        TextureDimension::D2,
        texels,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::linear();
    image.texture_view_descriptor =
        Some(TextureViewDescriptor { dimension: Some(TextureViewDimension::D2Array), ..default() });
    (image, by_entry)
}

/// A sprite as art/light_sprites.wesl reads it (`LightSprite`). A record of zeros covers no pixel.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
struct LightSpriteRecord {
    centre: [f32; 3],
    /// `light_clip_tag`.
    tag: u32,
    size: [f32; 2],
    layer: u32,
    /// The light texture's width, and its height from `RECORD_HEIGHT_SHIFT`.
    extent: u32,
    /// `ClientLightSpriteInstance::tint`, zero for none; `DARK_LIGHT_TINT` for a dark light.
    tint: [f32; 3],
    /// `ClientLightSpriteInstance::intensity`.
    intensity: f32,
}

impl LightSpriteRecord {
    fn new(sprite: &ClientLightSpriteInstance, texture: LightTexture) -> Self {
        let key = sprite.key;
        Self {
            centre: sprite.center.to_array(),
            tag: light_clip_tag(key.tile_x, key.tile_y, key.z, sprite.ceiling, sprite.cave_outside, sprite.center),
            size: sprite.size.to_array(),
            layer: texture.layer,
            extent: texture.size.x | texture.size.y << RECORD_HEIGHT_SHIFT,
            tint: if sprite.dark { DARK_LIGHT_TINT } else { sprite.tint.unwrap_or_default() },
            intensity: sprite.intensity,
        }
    }
}

/// The records of `sprites` in their draw order seen from `camera` (see the module), up to a power of two with records
/// that draw nothing: the buffer and the mesh change size only when that does.
fn light_sprite_records(
    sprites: &[ClientLightSpriteInstance],
    textures: &LightTextures,
    camera: &Transform,
) -> Vec<LightSpriteRecord> {
    let rangefinder = ViewRangefinder3d::from_world_from_view(&camera.compute_affine());
    let mut order = sprites
        .iter()
        .map(|sprite| (FloatOrd(rangefinder.distance(&sprite.center)), sprite))
        .collect::<Vec<_>>();
    order.sort_by_key(|(distance, _)| *distance);
    let mut records = order
        .into_iter()
        .filter_map(|(_, sprite)| Some(LightSpriteRecord::new(sprite, textures.get(sprite.texture_entry)?)))
        .collect::<Vec<_>>();
    records.resize(records.len().next_power_of_two(), LightSpriteRecord::zeroed());
    records
}

/// The light sprites' material: the textures' own colour, or a placed light's tint, and alpha, scaled by the sprite's
/// intensity, unlit, clipped as `mode` gives.
#[derive(Asset, AsBindGroup, TypePath, Clone, PartialEq)]
#[bind_group_data(LightClipMode)]
pub(crate) struct LightSpriteMaterial {
    #[storage(0, read_only, visibility(vertex))]
    records: Handle<ShaderBuffer>,
    #[texture(1, dimension = "2d_array")]
    #[sampler(2)]
    textures: Handle<Image>,
    /// `LightScene::image`.
    #[texture(100, sample_type = "u_int")]
    pub(super) scene: Handle<Image>,
    mode: LightClipMode,
}

impl From<&LightSpriteMaterial> for LightClipMode {
    fn from(material: &LightSpriteMaterial) -> Self {
        material.mode
    }
}

impl Material for LightSpriteMaterial {
    fn vertex_shader() -> ShaderRef {
        LIGHT_SPRITES_SHADER.into()
    }

    fn fragment_shader() -> ShaderRef {
        LIGHT_SPRITES_SHADER.into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Blend
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // The free camera sees the cards from behind too.
        descriptor.primitive.cull_mode = None;
        specialize_light_clip(descriptor, key.bind_group_data);
        Ok(())
    }
}

pub(crate) fn install(app: &mut App) {
    app.add_plugins(MaterialPlugin::<LightSpriteMaterial>::default())
        .add_systems(PostUpdate, sys_find_light_sprites_in_view.after(VisibilitySystems::UpdateFrusta));
}

/// The entity that draws the sprites, while there are any, and what it draws.
pub(crate) struct LightSpriteDraw {
    entity: Option<Entity>,
    /// Its mesh's quads, as many as the records.
    quads: u32,
    records: Handle<ShaderBuffer>,
    material: Handle<LightSpriteMaterial>,
    /// The camera's direction the records were sorted for.
    forward: Vec3,
}

/// Writes the sprites' records when the sprites, their textures or the camera's direction change. It runs after the
/// camera has moved and the sprites were scanned.
pub(crate) fn sys_sync_light_sprites(
    mut commands: Commands,
    sprites: Res<RenderClientLightSprites>,
    cache: Res<ClientLightSpriteCache>,
    uniform_state: Res<UniformState>,
    light_scene: Option<Res<LightScene>>,
    cameras: Query<&Transform, With<PlayerCamera>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
    mut materials: ResMut<Assets<LightSpriteMaterial>>,
    mut draw: Local<Option<LightSpriteDraw>>,
) {
    let draw = draw.get_or_insert_with(|| LightSpriteDraw {
        entity: None,
        quads: 0,
        records: buffers.reserve_handle(),
        material: materials.reserve_handle(),
        forward: Vec3::ZERO,
    });
    if sprites.instances.is_empty() {
        if let Some(entity) = draw.entity.take() {
            commands.entity(entity).despawn();
        }
        return;
    }
    let (Some(light_scene), Some(textures), Ok(camera)) = (light_scene, &cache.textures, cameras.single()) else {
        return;
    };

    let material = LightSpriteMaterial {
        records: draw.records.clone(),
        textures: textures.image.clone(),
        scene: light_scene.image.clone(),
        mode: LightClipMode::of(uniform_state.light_cover_rule()),
    };
    let old_material = materials.get(&draw.material);
    let textures_changed = old_material.is_none_or(|old| old.textures != material.textures);
    if old_material != Some(&material) {
        let _ = materials.insert(&draw.material, material);
    }

    let forward = *camera.forward();
    let turned = draw.forward.distance(forward) > SORT_DIRECTION_TOLERANCE;
    if draw.entity.is_some() && !sprites.is_changed() && !textures_changed && !turned {
        return;
    }
    draw.forward = forward;
    let records = light_sprite_records(&sprites.instances, textures, camera);
    let quads = records.len() as u32;
    let _ = buffers.insert(&draw.records, ShaderBuffer::new(records, RenderAssetUsages::RENDER_WORLD));
    if draw.entity.is_some() && draw.quads == quads {
        return;
    }
    draw.quads = quads;
    if let Some(entity) = draw.entity.take() {
        commands.entity(entity).despawn();
    }
    let drawn = commands.spawn((
        Mesh3d(meshes.add(build_art_batch_mesh(quads))),
        MeshMaterial3d(draw.material.clone()),
        // The first quad's record.
        MeshTag::new(0),
        Transform::IDENTITY,
        // The shader places the quads, not the mesh, whose box would hide them all.
        NoFrustumCulling,
        RenderLayers::layer(LIGHT_BUFFER_LAYER),
    ));
    draw.entity = Some(drawn.id());
}

/// Tells the light scene whether a sprite is in the light buffer camera's view (`LightScene::sprites_in_view`): the one
/// entity that draws them all is always in it.
fn sys_find_light_sprites_in_view(
    sprites: Res<RenderClientLightSprites>,
    frusta: Query<Ref<Frustum>, With<LightBufferCamera>>,
    scene: Option<ResMut<LightScene>>,
) {
    let (Ok(frustum), Some(mut scene)) = (frusta.single(), scene) else {
        return;
    };
    if !sprites.is_changed() && !frustum.is_changed() {
        return;
    }
    let in_view = |sprite: &ClientLightSpriteInstance| {
        let sphere = Sphere { center: sprite.center.into(), radius: sprite.size.length() * 0.5 };
        frustum.intersects_sphere(&sphere, false)
    };
    let sprites_in_view = (!sprites.instances.is_empty()).then(|| sprites.instances.iter().any(in_view));
    if scene.sprites_in_view != sprites_in_view {
        scene.sprites_in_view = sprites_in_view;
    }
}

#[cfg(test)]
mod tests {
    use super::super::client_light_sprites::ClientLightSpriteKey;
    use super::super::light_cover::LightCover;
    use super::*;
    use crate::world::placed::NEUTRAL_LIGHT_INTENSITY;
    use crate::util_lib::wesl_source::wesl_const;
    use bevy::camera::CameraProjection;

    const LIGHT_SPRITES_WESL: &str = include_str!("../../../assets/shaders/world/art/light_sprites.wesl");

    /// The light texture of the tests' sprites.
    const ENTRY: u32 = 7;

    fn textures() -> LightTextures {
        let texture = LightTexture { layer: 0, size: UVec2::splat(256), glow_rgb: [1.0; 3], dark: false };
        LightTextures { image: Handle::default(), by_entry: [(ENTRY, texture)].into_iter().collect() }
    }

    /// A sprite one world unit wide and high.
    fn sprite(center: Vec3) -> ClientLightSpriteInstance {
        ClientLightSpriteInstance {
            key: ClientLightSpriteKey { map_id: 1, tile_x: 0, tile_y: 0, z: 0, graphic: 1, placed: None },
            texture_entry: ENTRY,
            center,
            size: Vec2::ONE,
            glow_rgb: [1.0; 3],
            tint: None,
            intensity: NEUTRAL_LIGHT_INTENSITY,
            ceiling: None,
            cave_outside: false,
            dark: false,
        }
    }

    /// The scan lists a near sprite and a far one in turn, enough of them that a sort that is not stable mixes the ties.
    #[test]
    fn the_farthest_sprites_come_first_and_ties_in_scan_order() {
        const PAIRS: usize = 64;
        const DEPTHS: [f32; 2] = [1.0, 5.0];
        let place = |index: usize| index as f32;
        let sprites = (0..PAIRS * 2)
            .map(|index| sprite(Vec3::new(place(index), 0.0, -DEPTHS[index % 2])))
            .collect::<Vec<_>>();
        let drawn = |camera: Transform| {
            light_sprite_records(&sprites, &textures(), &camera).iter().map(|record| record.centre[0]).collect::<Vec<_>>()
        };
        let [near, far] = [0, 1].map(|first| (0..PAIRS).map(|pair| place(first + pair * 2)).collect::<Vec<_>>());
        assert_eq!(drawn(Transform::IDENTITY), [far.clone(), near.clone()].concat());
        // From behind.
        assert_eq!(drawn(Transform::IDENTITY.looking_to(Vec3::Z, Vec3::Y)), [near, far].concat());
    }

    /// As art/light_sprites.wesl lays a record out and reads it.
    #[test]
    fn a_record_carries_its_light_and_its_texture() {
        // A vec3, the tag in its padding, a vec2 and two words, then a vec3 and the intensity in its padding.
        const WGSL_LIGHT_SPRITE_SIZE: usize = 48;
        const TINT: [f32; 3] = [0.25, 1.0, 0.5];
        const INTENSITY: f32 = 2.5;
        assert_eq!(size_of::<LightSpriteRecord>(), WGSL_LIGHT_SPRITE_SIZE);
        assert_eq!(wesl_const(LIGHT_SPRITES_WESL, "RECORD_HEIGHT_SHIFT"), format!("{RECORD_HEIGHT_SHIFT}u"));

        let center = Vec3::new(8.5, 2.0, 12.5);
        let light = ClientLightSpriteInstance {
            key: ClientLightSpriteKey { map_id: 1, tile_x: 7, tile_y: 11, z: -3, graphic: 1, placed: None },
            tint: Some(TINT),
            intensity: INTENSITY,
            ceiling: Some(20),
            cave_outside: true,
            ..sprite(center)
        };
        let (width, height) = (200, 120);
        let texture = LightTexture { layer: 3, size: UVec2::new(width, height), glow_rgb: [1.0; 3], dark: false };
        assert_eq!(LightSpriteRecord::new(&light, texture), LightSpriteRecord {
            centre: center.to_array(),
            tag: light_clip_tag(7, 11, -3, Some(20), true, center),
            size: [1.0; 2],
            layer: 3,
            extent: width + height * (1 << RECORD_HEIGHT_SHIFT),
            tint: TINT,
            intensity: INTENSITY,
        });
        // A sprite without a tint keeps its texture's colour; a dark light's takes light away, whatever its hue.
        assert_eq!(LightSpriteRecord::new(&sprite(center), texture).tint, [0.0; 3]);
        let dark = ClientLightSpriteInstance { tint: Some(TINT), dark: true, ..sprite(center) };
        assert_eq!(LightSpriteRecord::new(&dark, texture).tint, DARK_LIGHT_TINT);
    }

    /// A dark light's shape is white, as opaque as each pixel darkens out of `LIGHT_FULL_INTENSITY`; its lighting
    /// pixels show nothing. Its key is no light texture's entry.
    #[test]
    fn a_dark_lights_shape_is_as_opaque_as_it_darkens() {
        let opaque = |alpha: u8| [TEXEL_CHANNEL_MAX, TEXEL_CHANNEL_MAX, TEXEL_CHANNEL_MAX, alpha];
        assert_eq!(dark_light_shape_rgba(vec![-LIGHT_FULL_INTENSITY, -17, 1, -1, 3]),
            [opaque(255), opaque(140), opaque(0), opaque(8), opaque(0)].concat());
        let key = dark_light_shape_key(32);
        assert!(key & DARK_LIGHT_SHAPE_KEYS != 0 && key & !DARK_LIGHT_SHAPE_KEYS == 32);
    }

    /// As many as the buffer holds: an array in a storage buffer ends with the buffer.
    #[test]
    fn empty_records_follow_the_sprites_up_to_a_power_of_two() {
        let records = light_sprite_records(&[sprite(Vec3::ZERO); 5], &textures(), &Transform::IDENTITY);
        assert_eq!(records.len(), 8);
        assert!(records[..5].iter().all(|record| record.size == [1.0; 2]));
        assert!(records[5..].iter().all(|record| *record == LightSpriteRecord::zeroed()));
    }

    /// A texture smaller than the largest leaves the rest of its layer empty; one that shows nothing takes no layer.
    #[test]
    fn each_light_texture_lies_in_the_first_corner_of_its_layer() {
        const SMALL: [u8; 4] = [10, 20, 30, 40];
        const LARGE: [u8; 4] = [50, 60, 70, 80];
        const EMPTY: [u8; 4] = [0; 4];
        let (image, by_entry) = pack_light_textures([
            (1, UVec2::new(2, 1), SMALL.repeat(2), false),
            (2, UVec2::new(1, 1), vec![255, 255, 255, 0], true),
            (3, UVec2::new(3, 2), LARGE.repeat(6), true),
        ]);
        assert_eq!(image.texture_descriptor.size, Extent3d { width: 3, height: 2, depth_or_array_layers: 2 });
        assert_eq!(image.data, Some([SMALL.repeat(2), EMPTY.repeat(4), LARGE.repeat(6)].concat()));
        let place = |entry: u32| by_entry.get(&entry).map(|texture| (texture.layer, texture.size, texture.dark));
        assert_eq!(place(1), Some((0, UVec2::new(2, 1), false)));
        assert_eq!(place(2), None);
        assert_eq!(place(3), Some((1, UVec2::new(3, 2), true)));
    }

    /// One entity draws the sprites while there are any, as the light cover gives. It is made anew only when the power of
    /// two that holds them changes. Their records are written again when the camera turns, beyond its rounding, or their
    /// textures change, not when it moves.
    #[test]
    fn one_entity_draws_the_sprites() {
        let mut world = World::new();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<ShaderBuffer>>();
        world.init_resource::<Assets<LightSpriteMaterial>>();
        world.init_resource::<Assets<Image>>();
        world.init_resource::<RenderClientLightSprites>();
        world.insert_resource(UniformState::for_tests());
        world.init_resource::<ClientLightSpriteCache>();
        world.resource_mut::<ClientLightSpriteCache>().textures = Some(textures());
        world.insert_resource(LightScene { image: Handle::default(), active: false, sprites_in_view: None });
        let camera = world.spawn((PlayerCamera, Transform::IDENTITY)).id();
        let sync = world.register_system(sys_sync_light_sprites);
        // The entity, its material's bytes of records and the quads of its mesh.
        let draw = |world: &mut World, change: &dyn Fn(&mut World)| {
            change(world);
            world.run_system(sync).expect("the sync runs");
            let mut drawn = world.query::<(Entity, &MeshMaterial3d<LightSpriteMaterial>, &Mesh3d)>();
            assert!(drawn.iter(world).count() <= 1);
            let (entity, material, mesh) = drawn.single(world).ok()?;
            let material = world.resource::<Assets<LightSpriteMaterial>>().get(material)?;
            let records = world.resource::<Assets<ShaderBuffer>>().get(&material.records)?.buffer_size();
            let vertices = world.resource::<Assets<Mesh>>().get(mesh)?.count_vertices();
            Some((entity, records / size_of::<LightSpriteRecord>() as u64, vertices as u64 / 4))
        };
        let sprites = |count: usize| {
            move |world: &mut World| {
                world.resource_mut::<RenderClientLightSprites>().instances = vec![sprite(Vec3::ZERO); count];
            }
        };
        assert_eq!(draw(&mut world, &|_| {}), None);
        let (first, records, quads) = draw(&mut world, &sprites(3)).expect("drawn");
        assert_eq!((records, quads), (4, 4));
        assert_eq!(draw(&mut world, &sprites(4)), Some((first, 4, 4)));
        let (second, records, quads) = draw(&mut world, &sprites(5)).expect("drawn");
        assert_ne!(second, first);
        assert_eq!((records, quads), (8, 8));
        assert_eq!(draw(&mut world, &sprites(0)), None);
        assert!(draw(&mut world, &sprites(5)).is_some_and(|(_, records, quads)| (records, quads) == (8, 8)));

        let written = |world: &mut World, change: &dyn Fn(&mut World)| {
            change(world);
            let before = world.resource_ref::<Assets<ShaderBuffer>>().last_changed();
            world.increment_change_tick();
            world.run_system(sync).expect("the sync runs");
            world.resource_ref::<Assets<ShaderBuffer>>().last_changed() != before
        };
        let camera_at = |at: Transform| {
            move |world: &mut World| *world.get_mut::<Transform>(camera).expect("the camera") = at
        };
        let away = Transform::from_xyz(5.0, 5.0, 5.0);
        let rounding = Quat::from_rotation_y(0.4 * SORT_DIRECTION_TOLERANCE);
        assert!(!written(&mut world, &camera_at(away)));
        assert!(!written(&mut world, &camera_at(away.with_rotation(rounding))));
        assert!(written(&mut world, &camera_at(away.looking_at(Vec3::ZERO, Vec3::Y))));
        assert!(written(&mut world, &|world: &mut World| {
            let image = world.resource_mut::<Assets<Image>>().add(Image::default());
            world.resource_mut::<ClientLightSpriteCache>().textures = Some(LightTextures { image, ..textures() });
        }));

        let mode = |world: &mut World, cover: LightCover| {
            world.resource_mut::<UniformState>().light_cover = cover;
            world.run_system(sync).expect("the sync runs");
            let materials = world.resource::<Assets<LightSpriteMaterial>>();
            materials.iter().map(|(_, material)| material.mode).collect::<Vec<_>>()
        };
        assert_eq!(mode(&mut world, LightCover::ClassicUo), [LightClipMode::Unclipped]);
        assert_eq!(mode(&mut world, LightCover::Uod), [LightClipMode::Deferred]);
        assert_eq!(mode(&mut world, LightCover::Clients), [LightClipMode::Unclipped]);
    }

    /// The light scene is drawn for the sprites that show, not for those the map around the view holds.
    #[test]
    fn the_light_scene_knows_whether_a_sprite_shows() {
        let mut world = World::new();
        world.init_resource::<RenderClientLightSprites>();
        world.insert_resource(LightScene { image: Handle::default(), active: true, sprites_in_view: None });
        let mut projection = OrthographicProjection::default_3d();
        projection.update(10.0, 10.0);
        let frustum_at = |x: f32| projection.compute_frustum(&GlobalTransform::from_xyz(x, 0.0, 0.0));
        let camera = world.spawn((LightBufferCamera, frustum_at(0.0))).id();
        let find = world.register_system(sys_find_light_sprites_in_view);
        let found = |world: &mut World, change: &dyn Fn(&mut World)| {
            change(world);
            world.run_system(find).expect("the search runs");
            world.resource::<LightScene>().sprites_in_view
        };
        let sprites = |centers: &'static [Vec3]| {
            move |world: &mut World| {
                let instances = centers.iter().copied().map(sprite).collect();
                world.resource_mut::<RenderClientLightSprites>().instances = instances;
            }
        };
        const BESIDE_X: f32 = 50.0;
        const SHOWN: Vec3 = Vec3::new(5.2, 0.0, -1.0);
        const BESIDE: Vec3 = Vec3::new(BESIDE_X, 0.0, -1.0);
        assert_eq!(found(&mut world, &sprites(&[])), None);
        assert_eq!(found(&mut world, &sprites(&[BESIDE])), Some(false));
        assert_eq!(found(&mut world, &sprites(&[BESIDE, SHOWN])), Some(true));
        assert_eq!(found(&mut world, &sprites(&[BESIDE])), Some(false));
        // The view moves over it.
        let view_at = |x: f32| {
            let frustum = frustum_at(x);
            move |world: &mut World| *world.get_mut::<Frustum>(camera).expect("the light camera") = frustum
        };
        assert_eq!(found(&mut world, &view_at(BESIDE_X)), Some(true));
        assert_eq!(found(&mut world, &view_at(0.0)), Some(false));
        assert_eq!(found(&mut world, &sprites(&[])), None);
    }
}
