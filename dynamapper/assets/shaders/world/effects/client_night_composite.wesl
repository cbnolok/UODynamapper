// ============================================================================
// client_night_composite.wesl — The clients' night lighting: the KR and Enhanced
// clients' composite, and the Classic client's darkening.
//
// Mirrors `client_composite`, `night_overlay`, `light_buffer_over_night` and
// `night_map_uv` in src/render/lighting/client_night.rs, which
// documents the formulas and their sources in the clients. Per channel, on the
// 8-bit (sRGB-encoded) values the clients work on:
//
//     out = clamp(4 * (c * level + B * (1 - level)) * scene, 0, 1)
//     B   = lights.rgb + N' * (1 - lights.a)
//     N'  = clamp(luma(T) * (1 - strength) + T * strength, 0, 1),  T = N * color_ratio
//
// A dark light's sprite (art/light_sprites.wesl, a negative tint) leaves B below
// zero: a deeper night, level' = max(level + min(B, 0), 0) in place of level,
// and max(B, 0) in place of B, which changes nothing while B is 0 or more.
//
// KR-like's static shadows composite first, as the KR client's shadow effect
// runs before its lighting effect: the shadow buffer S is the frame's alpha
// (art/client_shadow.wesl), and scene' = scene * clamp(S + 1 - s, 0, 1),
// mirroring `client_shadow_factor`. The pass then writes alpha 1.
//
// UOD-Painterly runs the same composite (its overlay strength 0 keeps its own
// colour) and then adds its light sprite glow (light_glow above 0,
// `light_sprite_glow`): the light buffer over the composited frame in linear
// light, as its light.mul decals added,
//
//     out = composited + decode_srgb(lights.rgb / lights.a) * lights.a * light_glow
//
// Classic (rule CLASSIC_RULE) dims by the Classic client's rule instead, with
// no night map: the light buffer holds light.mul's lights added (values over
// 31), and level is (32 - L) / 32, mirroring `classic_composite`:
//
//     out = scene * clamp(level + lights.rgb * 31 / 32, 0, 1)
//
// The frame arrives in linear light (the world camera's sRGB main texture);
// it is encoded to 8-bit values, composited, and decoded back.
// ============================================================================

import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;
import package::shaders::world::srgb::{encode_srgb, decode_srgb};

// Must match ClientNightCompositeUniform in client_night.rs.
struct ClientNightCompositeUniform {
    level: f32,
    overlay_strength: f32,
    night_map_present: u32,
    shadow_intensity: f32,
    overlay_color_ratio: vec4<f32>,
    flat_night_color: vec4<f32>,
    // xy: half the view in map repeats, zw: the focus in repeats.
    night_uv: vec4<f32>,
    light_glow: f32,
    rule: u32,
}

@group(0) @binding(0) var scene_texture: texture_2d<f32>;
@group(0) @binding(1) var<uniform> night: ClientNightCompositeUniform;
@group(0) @binding(2) var night_map: texture_2d<f32>;
@group(0) @binding(3) var night_map_sampler: sampler;
@group(0) @binding(4) var light_buffer: texture_2d<f32>;

// CLIENT_AMBIENT_TERM, CLIENT_COMPOSITE_GAIN, CLIENT_FULL_DAY_LEVEL and NIGHT_OVERLAY_LUMA_WEIGHTS in client_night.rs.
const CLIENT_AMBIENT_TERM: f32 = 0.25;
const CLIENT_COMPOSITE_GAIN: f32 = 4.0;
const CLIENT_FULL_DAY_LEVEL: f32 = 1.0;
// CLIENT_SHADOW_BUFFER_CLEAR and NO_CLIENT_SHADOW in client_night.rs.
const CLIENT_SHADOW_BUFFER_CLEAR: f32 = 1.0;
const NO_CLIENT_SHADOW: f32 = 0.0;
const OPAQUE_ALPHA: f32 = 1.0;
// NO_LIGHT_SPRITE_GLOW in static_lights.rs and LIGHT_COVERAGE_EPSILON in client_night.rs.
const NO_LIGHT_SPRITE_GLOW: f32 = 0.0;
const LIGHT_COVERAGE_EPSILON: f32 = 1.0 / 1024.0;
const NIGHT_OVERLAY_LUMA_WEIGHTS: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);
// CLASSIC_RULE, CLASSIC_DARKNESS_STEPS and CLASSIC_LIGHT_MUL_MAX in client_night.rs.
const CLASSIC_RULE: u32 = 1u;
const CLASSIC_DARKNESS_STEPS: f32 = 32.0;
const CLASSIC_LIGHT_MUL_MAX: f32 = 31.0;

fn night_overlay(texel: vec3<f32>) -> vec3<f32> {
    let tinted = texel * night.overlay_color_ratio.rgb;
    let luma = vec3<f32>(dot(tinted, NIGHT_OVERLAY_LUMA_WEIGHTS));
    let strength = night.overlay_strength;
    return clamp(luma * (1.0 - strength) + tinted * strength, vec3<f32>(0.0), vec3<f32>(1.0));
}

// The light buffer texel under the pixel. The buffer matches the frame's size; clamp for the frame after a resize.
fn light_buffer_texel(pixel: vec2<i32>) -> vec4<f32> {
    let light_size = vec2<i32>(textureDimensions(light_buffer)) - vec2<i32>(1);
    return textureLoad(light_buffer, clamp(pixel, vec2<i32>(0), light_size), 0);
}

// UOD-Painterly's glow: mirrors `light_sprite_glow`.
fn light_sprite_glow(lights: vec4<f32>) -> vec3<f32> {
    if lights.a <= LIGHT_COVERAGE_EPSILON {
        return vec3<f32>(0.0);
    }
    let colour = clamp(lights.rgb / lights.a, vec3<f32>(0.0), vec3<f32>(1.0));
    return decode_srgb(colour) * lights.a * night.light_glow;
}

// The frame's 8-bit values after the night composite of the uniform's rule; `lights` the light buffer texel.
fn night_composite(in: FullscreenVertexOutput, encoded: vec3<f32>, lights: vec4<f32>) -> vec3<f32> {
    let level = night.level;
    if night.rule == CLASSIC_RULE {
        let lit = vec3<f32>(level) + lights.rgb * (CLASSIC_LIGHT_MUL_MAX / CLASSIC_DARKNESS_STEPS);
        return encoded * clamp(lit, vec3<f32>(0.0), vec3<f32>(1.0));
    }

    var night_texel = night.flat_night_color.rgb;
    if night.night_map_present != 0u {
        let uv = (in.uv * 2.0 - vec2<f32>(1.0)) * night.night_uv.xy + night.night_uv.zw;
        night_texel = textureSampleLevel(night_map, night_map_sampler, uv, 0.0).rgb;
    }
    let light_buffer_rgb = lights.rgb + night_overlay(night_texel) * (1.0 - lights.a);
    let local_level = max(vec3<f32>(level) + min(light_buffer_rgb, vec3<f32>(0.0)), vec3<f32>(0.0));
    let lit = max(light_buffer_rgb, vec3<f32>(0.0));
    let multiplier = CLIENT_COMPOSITE_GAIN * (CLIENT_AMBIENT_TERM * local_level + lit * (1.0 - local_level));
    return clamp(multiplier * encoded, vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn fragment(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(in.position.xy);
    let scene = textureLoad(scene_texture, pixel, 0);
    let shadows = night.shadow_intensity > NO_CLIENT_SHADOW;
    let glows = night.light_glow > NO_LIGHT_SPRITE_GLOW;
    if night.level >= CLIENT_FULL_DAY_LEVEL && !shadows && !glows {
        return scene;
    }

    let lights = light_buffer_texel(pixel);
    var rgb = scene.rgb;
    var alpha = scene.a;
    if night.level < CLIENT_FULL_DAY_LEVEL || shadows {
        var encoded = encode_srgb(scene.rgb);
        if shadows {
            encoded = encoded * clamp(scene.a + CLIENT_SHADOW_BUFFER_CLEAR - night.shadow_intensity, 0.0, 1.0);
            alpha = OPAQUE_ALPHA;
        }
        if night.level < CLIENT_FULL_DAY_LEVEL {
            encoded = night_composite(in, encoded, lights);
        }
        rgb = decode_srgb(encoded);
    }
    if glows {
        rgb = rgb + light_sprite_glow(lights);
    }
    return vec4<f32>(rgb, alpha);
}
