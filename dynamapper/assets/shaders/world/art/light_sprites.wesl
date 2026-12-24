// The clients' light sprites (lighting/light_sprite_draw.rs, LightSpriteMaterial): one mesh draws them all, each of its
// quads placed from a sprite's record, in the records' order. A sprite blends over those drawn before it. A placed
// light's sprite may be tinted by its hue and scaled by its intensity; a dark light's takes light away.
import bevy_pbr::render::view_transformations;
import package::shaders::world::art::art_bindings::BILLBOARD_RIGHT_XZ;
import package::shaders::world::art::batch_mesh::art_batch_vertex;
import package::shaders::world::art::light_clip::{light_clip_reaches, light_clip_rgb};

// A sprite, as lighting/light_sprite_draw.rs LightSpriteRecord. A record of zeros covers no pixel.
struct LightSprite {
    // The quad's centre.
    centre: vec3<f32>,
    // Its light's clip tag (light_clip.wesl).
    tag: u32,
    // The quad's size along the billboard's right and world Y.
    size: vec2<f32>,
    // The light texture's layer, and its width, with its height from RECORD_HEIGHT_SHIFT: it lies in its layer's first
    // corner.
    layer: u32,
    extent: u32,
    // A placed light's hue colour, which the sprite draws at the texel's brightest channel in place of the texel's
    // colour; zero keeps the texture's colour. A dark light's is -1 (DARK_LIGHT_TINT in light_sprite_draw.rs): its
    // shape lerps the light buffer towards -1, which effects/client_night_composite.wesl reads as a deeper night.
    tint: vec3<f32>,
    // Below 1 the sprite fades as at a lower opacity, lifting less of the night and adding less light; above 1 its
    // colour brightens, lifting the same night. 1 for a static's sprite.
    intensity: f32,
}

// Keep in sync with RECORD_HEIGHT_SHIFT in lighting/light_sprite_draw.rs.
const RECORD_HEIGHT_SHIFT: u32 = 16u;
const RECORD_WIDTH_MASK: u32 = (1u << RECORD_HEIGHT_SHIFT) - 1u;

@group(3) @binding(0) var<storage, read> light_sprites: array<LightSprite>;
@group(3) @binding(1) var light_textures: texture_2d_array<f32>;
@group(3) @binding(2) var light_textures_sampler: sampler;

struct LightSpriteVertex {
    @builtin(position) position: vec4<f32>,
    // The place in the light texture, in texels, and the texture's extent and layer.
    @location(0) texel: vec2<f32>,
    @location(1) @interpolate(flat) extent: vec2<f32>,
    @location(2) @interpolate(flat) layer: u32,
    @location(3) @interpolate(flat) tag: u32,
    // The cell under the quad's centre, from which the tag counts the light's.
    @location(4) @interpolate(flat) cell: vec2<i32>,
    // The sprite's tint and intensity.
    @location(5) @interpolate(flat) tint_intensity: vec4<f32>,
}

@vertex
fn vertex(@builtin(instance_index) instance_index: u32, @builtin(vertex_index) vertex_index: u32)
    -> LightSpriteVertex {
    let quad = art_batch_vertex(instance_index, vertex_index);
    let sprite = light_sprites[quad.instance_index];
    let offset = (quad.corner - 0.5) * sprite.size;
    let right = BILLBOARD_RIGHT_XZ * offset.x;
    var out: LightSpriteVertex;
    out.position = view_transformations::position_world_to_clip(sprite.centre + vec3<f32>(right.x, offset.y, right.y));
    out.extent = vec2<f32>(vec2<u32>(sprite.extent & RECORD_WIDTH_MASK, sprite.extent >> RECORD_HEIGHT_SHIFT));
    // The texture's first row is the quad's top.
    out.texel = vec2<f32>(quad.corner.x, 1.0 - quad.corner.y) * out.extent;
    out.layer = sprite.layer;
    out.tag = sprite.tag;
    out.cell = vec2<i32>(floor(sprite.centre.xz));
    out.tint_intensity = vec4<f32>(sprite.tint, sprite.intensity);
    return out;
}

@fragment
fn fragment(in: LightSpriteVertex) -> @location(0) vec4<f32> {
    @if(LIGHT_CLIP) {
        if (!light_clip_reaches(vec2<i32>(in.position.xy), in.tag, in.cell)) {
            discard;
        }
    }
    // Clamped to the texture's own edge texels: a smaller texture than the largest has empty texels beyond them.
    let texel = clamp(in.texel, vec2<f32>(0.5), in.extent - 0.5);
    let color = textureSampleLevel(light_textures, light_textures_sampler,
        texel / vec2<f32>(textureDimensions(light_textures)), in.layer, 0.0);
    let tint = in.tint_intensity.rgb;
    let intensity = in.tint_intensity.a;
    let tinted = select(color.rgb, max(color.r, max(color.g, color.b)) * tint, any(tint != vec3<f32>(0.0)));
    return vec4<f32>(light_clip_rgb(tinted * max(intensity, 1.0), in.tag), color.a * min(intensity, 1.0));
}
