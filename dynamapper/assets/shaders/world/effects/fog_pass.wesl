// ============================================================================
// fog_pass.wesl — the drifting fog: soft cloud banks over the whole frame.
//
// Two fullscreen passes after tonemapping (render/postprocess/fog_pass.rs):
//
// - `density` writes the fog's density into a texture of half the frame's resolution. Each texel reads a
//   domain-warped gradient noise on the camera plane, at its offset from the camera focus plus the layer's offsets,
//   which hold the focus and the wind's travel: the banks are anchored to the map and drift over it. The density is
//   very smooth (the noise's finest octave spans tens of pixels), so a texel for every two by two pixels keeps the
//   banks as they were, for a quarter of the noise's cost.
// - `composite` mixes each pixel toward the fog colour by the density, upsampled bilinearly, up to the fog's amount;
//   alpha (the client shadow buffer) is kept.
//
// Density texel i covers the frame's pixels 2i and 2i + 1 along each axis, so its centre is the frame position
// 2i + 1 (in pixels) and a frame position p is the density position p / 2. With an odd frame size the last texel
// covers one pixel and its centre lies on the frame's edge; the mapping stays exact.
//
// The noise is in effects/fog_noise.wesl.
// ============================================================================

import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;
import package::shaders::world::effects::fog_noise::fog_density;

// The screen texture (rendered world, land + art): the composite reads it texel by texel, the density pass only its
// size.
@group(0) @binding(0)
var screen_texture: texture_2d<f32>;
@group(0) @binding(1)
var<uniform> fog: FogPostProcessUniform;
// The composite's density texture and its bilinear sampler.
@group(0) @binding(2)
var density_texture: texture_2d<f32>;
@group(0) @binding(3)
var density_sampler: sampler;

// Matches FogPostProcessUniform in fog_pass.rs.
struct FogPostProcessUniform {
    // rgb: the fog colour, the night tint mixed in; a: the opacity where the cloud is thickest.
    color: vec4<f32>,
    // xy: half the view in cloud cells (x across, y down); z, w: the noise value where the fog starts and is full.
    view: vec4<f32>,
    // xy: the cloud layer's position on the camera plane, zw: the warp layer's, in cells modulo the noise period.
    offsets: vec4<f32>,
};

// The frame's pixels a density texel covers along each axis. Matches FOG_DENSITY_TEXEL_PIXELS in fog_pass.rs.
const FOG_DENSITY_TEXEL_PIXELS: f32 = 2.0;

// The density at the texel's centre, from the full-frame uv of that centre.
@fragment
fn density(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let uv = in.position.xy * FOG_DENSITY_TEXEL_PIXELS / vec2<f32>(textureDimensions(screen_texture));
    let s = (uv * 2.0 - vec2<f32>(1.0)) * fog.view.xy;
    return vec4<f32>(fog_density(s, fog.offsets, fog.view.z, fog.view.w), 0.0, 0.0, 0.0);
}

@fragment
fn composite(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let scene_color = textureLoad(screen_texture, vec2<i32>(in.position.xy), 0);
    let density_size = vec2<f32>(textureDimensions(density_texture));
    let density_uv = in.position.xy / FOG_DENSITY_TEXEL_PIXELS / density_size;
    let fog_mix = textureSample(density_texture, density_sampler, density_uv).r * fog.color.a;
    return vec4<f32>(mix(scene_color.rgb, fog.color.rgb, fog_mix), scene_color.a);
}
