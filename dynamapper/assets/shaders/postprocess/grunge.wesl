// ============================================================================
// postprocess::grunge — Procedural world-space weathering for EC/KR surfaces.
// ============================================================================

// The weathering field is a texture baked once at startup (util_lib/image.rs grunge_field_image): four octaves of value
// noise over GRUNGE_FIELD_PERIOD noise-space units, which tiles under its repeating, bilinear sampler. A procedural term
// reads it twice, a coarse and a fine layer; in the KR profile they repeat every ~582 and ~157 tiles, in the other
// every ~914 and ~247. The land, art and ground materials bind it under their own names and pass it in.

// The noise-space units the field's texture spans before it repeats. Matches GRUNGE_FIELD_PERIOD in
// util_lib/image.rs.
const GRUNGE_FIELD_PERIOD: f32 = 32.0;

// The field at noise-space p. A point read from one level, as the noise was: the land reads it in non-uniform branches.
fn grunge_field(p: vec2<f32>, field: texture_2d<f32>, field_sampler: sampler) -> f32 {
  return textureSampleLevel(field, field_sampler, p / GRUNGE_FIELD_PERIOD, 0.0).r;
}

// The profile's weathering field at world_xz: the field's coarse layer and a finer one, mixed.
fn grunge_procedural(world_xz: vec2<f32>, profile: u32, field: texture_2d<f32>, field_sampler: sampler) -> f32 {
  let is_kr = profile == 2u;
  let scale = select(0.035, 0.055, is_kr);
  let p = world_xz * scale + select(vec2<f32>(17.0, -11.0), vec2<f32>(41.0, 23.0), is_kr);
  let coarse = grunge_field(p, field, field_sampler);
  let fine = grunge_field(p * 3.7 + vec2<f32>(9.2, -4.6), field, field_sampler);
  return mix(coarse, fine, select(0.18, 0.35, is_kr));
}

fn visual_grunge_uv(world_xz: vec2<f32>, profile: u32) -> vec2<f32> {
  let is_kr = profile == 2u;
  let scale = select(0.018, 0.025, is_kr);
  let offset = select(vec2<f32>(0.19, 0.73), vec2<f32>(0.61, 0.37), is_kr);
  return fract(world_xz * scale + offset);
}

// The grunge's value at world_xz, whose smoothstep weathers the colour: the visual grunge texture's luma there
// (texture_rgb) mixed with the profile's weathering field.
fn grunge_value(world_xz: vec2<f32>, profile: u32, texture_rgb: vec3<f32>, field: texture_2d<f32>,
    field_sampler: sampler) -> f32 {
  let is_kr = profile == 2u;
  let procedural = grunge_procedural(world_xz, profile, field, field_sampler);
  let texture_luma = dot(texture_rgb, vec3<f32>(0.299, 0.587, 0.114));
  return mix(texture_luma, procedural, select(0.36, 0.22, is_kr));
}

fn apply_texture_visual_grunge(
  rgb: vec3<f32>,
  world_xz: vec2<f32>,
  strength: f32,
  profile: u32,
  texture_rgb: vec3<f32>,
  field: texture_2d<f32>,
  field_sampler: sampler,
) -> vec3<f32> {
  if (clamp(strength, 0.0, 1.0) <= 0.0001) {
    return rgb;
  }
  return apply_visual_grunge_value(rgb, strength, profile, grunge_value(world_xz, profile, texture_rgb, field,
    field_sampler));
}

// apply_texture_visual_grunge over the grunge's value at the point (grunge_value).
fn apply_visual_grunge_value(rgb: vec3<f32>, strength: f32, profile: u32, n: f32) -> vec3<f32> {
  let s = clamp(strength, 0.0, 1.0);
  if (s <= 0.0001) {
    return rgb;
  }

  let is_kr = profile == 2u;
  let dark = select(0.76, 0.48, is_kr);
  let light = select(1.08, 1.16, is_kr);
  let factor = mix(light, dark, smoothstep(0.18, 0.92, n));
  var tint = vec3<f32>(factor);
  if (is_kr) {
    tint = vec3<f32>(factor * 0.94, factor * 0.97, factor * 1.04);
  }

  let profile_gain = select(0.70, 1.35, is_kr);
  return rgb * mix(vec3<f32>(1.0), tint, s * profile_gain);
}

// The KR profile's land grunge, which weathers more in the shade, over the grunge's value at the point (grunge_value,
// the KR profile's). Every pass of a land fragment weathers the same point: the land reads the value once, before its
// passes.
fn apply_kr_shadow_aware_land_grunge(rgb: vec3<f32>, strength: f32, shadow_factor: f32, n: f32) -> vec3<f32> {
  let s = clamp(strength, 0.0, 1.0);
  if (s <= 0.0001) {
    return rgb;
  }

  let shadow = clamp(shadow_factor, 0.0, 1.0);

  let deposit = smoothstep(0.16, 0.82, n) * (0.45 + shadow * 0.85);
  let highlight_protection = 1.0 - shadow * 0.35;
  let grime_dark = vec3<f32>(0.46, 0.50, 0.58);
  let dry_light = vec3<f32>(1.14, 1.10, 1.03);
  let weather_tint = mix(dry_light, grime_dark, deposit);

  return rgb * mix(vec3<f32>(1.0), weather_tint, min(s * 1.25 * highlight_protection, 1.0));
}
