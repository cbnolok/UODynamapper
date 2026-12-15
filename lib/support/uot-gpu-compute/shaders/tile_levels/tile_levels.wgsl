// One level of a repeating texture's blurred copies (tile_levels.rs), from the level before it (the texture itself for
// level 1): each texel the 4x4 texels around it under the tent 1 3 3 1 along each axis, read around the texture's
// edges, since it repeats. The colours are averaged in linear light and stored sRGB-encoded, as the atlas holds them.

struct Job {
  // The texture's corner and size in the level read.
  source_origin: vec2<u32>,
  source_size: vec2<u32>,
  // Its corner in the level written, where it is half the size.
  target_origin: vec2<u32>,
  layer: u32,
  // Uniform buffers hold whole vec4s.
  padding: u32,
}

@group(0) @binding(0) var source: texture_2d_array<f32>;
@group(0) @binding(1) var destination: texture_storage_2d_array<rgba8unorm, write>;
@group(0) @binding(2) var<uniform> job: Job;

// The tent's texels along an axis, and the first one's place before the pair a texel covers.
const TENT_TEXELS: u32 = 4u;
const TENT_LEAD: u32 = 1u;
const TENT_WEIGHTS: vec4<f32> = vec4<f32>(0.125, 0.375, 0.375, 0.125);

fn srgb_to_linear(encoded: vec3<f32>) -> vec3<f32> {
  return select(encoded / 12.92, pow((encoded + 0.055) / 1.055, vec3<f32>(2.4)), encoded > vec3<f32>(0.04045));
}

fn linear_to_srgb(linear: vec3<f32>) -> vec3<f32> {
  return select(linear * 12.92, 1.055 * pow(linear, vec3<f32>(1.0 / 2.4)) - 0.055, linear > vec3<f32>(0.0031308));
}

@compute @workgroup_size(8, 8)
fn tile_level(@builtin(global_invocation_id) id: vec3<u32>) {
  if (any(id.xy >= job.source_size / 2u)) {
    return;
  }
  let weights = TENT_WEIGHTS;
  var sum = vec4<f32>(0.0);
  for (var y = 0u; y < TENT_TEXELS; y++) {
    for (var x = 0u; x < TENT_TEXELS; x++) {
      let texel = (id.xy * 2u + vec2<u32>(x, y) + job.source_size - TENT_LEAD) % job.source_size;
      let color = textureLoad(source, job.source_origin + texel, job.layer, 0);
      sum += vec4<f32>(srgb_to_linear(color.rgb), color.a) * (weights[x] * weights[y]);
    }
  }
  textureStore(destination, job.target_origin + id.xy, job.layer, vec4<f32>(linear_to_srgb(sum.rgb), sum.a));
}
