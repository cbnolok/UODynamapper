// ============================================================================
// particle_combine.wesl — how the textures of a particle effect make a pixel's colour, and what the pixel puts out for
// the blending.
//
// The rules are the simulator's (lib/ec-effects/particle-sim: render.rs `combine_textures`, raster.rs
// `blend_factor`), the record is effect-player's (lib/ec-effects/effect-player/src/flatten.rs). All colours here are
// 8-bit values over 255, as the client works on them. No bindings: a test runs the functions alone.
// ============================================================================

// The most textures a triangle has. Keep in sync with MAX_EFFECT_STAGES in flatten.rs.
const EFFECT_STAGE_COUNT: u32 = 4u;

// What a triangle is drawn with. Keep in sync with EffectState in flatten.rs.
struct EffectState {
    // The textures, one for each set of texture coordinates (particle_effects.wesl `effect_texel`).
    stages: vec4<u32>,
    // Bits 0-3 what a pixel puts out (EFFECT_OUTPUT_*), 4 whether a pixel of alpha 0 is left out, from 8 on what each
    // stage does (EFFECT_ROLE_*) in 3 bits.
    flags: u32,
}

const EFFECT_OUTPUT_MASK: u32 = 15u;
const EFFECT_ALPHA_TEST_BIT: u32 = 1u << 4u;
const EFFECT_ROLES_SHIFT: u32 = 8u;
const EFFECT_ROLE_BITS: u32 = 3u;
const EFFECT_ROLE_MASK: u32 = 7u;

// StageRole in flatten.rs; 0 is a stage that is not used.
const EFFECT_ROLE_NONE: u32 = 0u;
const EFFECT_ROLE_BASE: u32 = 1u;
const EFFECT_ROLE_DARK: u32 = 2u;
const EFFECT_ROLE_DETAIL: u32 = 3u;
const EFFECT_ROLE_DECAL: u32 = 4u;
const EFFECT_ROLE_GLOW: u32 = 5u;
const EFFECT_ROLE_GLOSS: u32 = 6u;
const EFFECT_ROLE_ENVIRONMENT: u32 = 7u;

// EffectOutput in flatten.rs.
const EFFECT_OUTPUT_COLOR: u32 = 0u;
const EFFECT_OUTPUT_COLOR_BY_ALPHA: u32 = 1u;
const EFFECT_OUTPUT_COLOR_BY_ALPHA_OVER: u32 = 2u;
const EFFECT_OUTPUT_COLOR_BY_INVERSE_ALPHA_OVER: u32 = 3u;
const EFFECT_OUTPUT_COLOR_SQUARED: u32 = 4u;
const EFFECT_OUTPUT_COLOR_SQUARED_OVER: u32 = 5u;
const EFFECT_OUTPUT_OPAQUE: u32 = 6u;
const EFFECT_OUTPUT_FACTOR: u32 = 7u;

// What a detail map is multiplied by: a middle grey leaves the colour as it is.
const EFFECT_DETAIL_SCALE: f32 = 2.0;

// What the stage `stage` of a state with these `flags` does.
fn effect_stage_role(flags: u32, stage: u32) -> u32 {
    return (flags >> (EFFECT_ROLES_SHIFT + stage * EFFECT_ROLE_BITS)) & EFFECT_ROLE_MASK;
}

// The colour of a pixel from the texel of each stage and the vertex colour `color`: the base map times the dark and the
// detail map, under the decals in their order, times the vertex colour; then the environment map, scaled by the gloss
// map, and the glow map are added. The alpha is that of the base map, without one that of the detail map. The colour may
// exceed 1.
fn combine_effect(flags: u32, texels: array<vec4<f32>, EFFECT_STAGE_COUNT>, color: vec4<f32>) -> vec4<f32> {
    var stage_texels = texels;
    var base = vec4<f32>(1.0);
    var has_base = false;
    var detail_alpha = 1.0;
    var scale = vec3<f32>(1.0);
    // The decals over each other, and how much of what lies under them shows.
    var decals = vec3<f32>(0.0);
    var under_decals = 1.0;
    var environment = vec3<f32>(0.0);
    var gloss = vec3<f32>(1.0);
    var glow = vec3<f32>(0.0);
    for (var stage = 0u; stage < EFFECT_STAGE_COUNT; stage++) {
        let texel = stage_texels[stage];
        switch (effect_stage_role(flags, stage)) {
            case EFFECT_ROLE_BASE: {
                base = texel;
                has_base = true;
            }
            case EFFECT_ROLE_DARK: { scale *= texel.rgb; }
            case EFFECT_ROLE_DETAIL: {
                scale *= EFFECT_DETAIL_SCALE * texel.rgb;
                detail_alpha = texel.a;
            }
            case EFFECT_ROLE_DECAL: {
                decals = mix(decals, texel.rgb, texel.a);
                under_decals *= 1.0 - texel.a;
            }
            case EFFECT_ROLE_GLOW: { glow = texel.rgb; }
            case EFFECT_ROLE_GLOSS: { gloss = texel.rgb; }
            case EFFECT_ROLE_ENVIRONMENT: { environment = texel.rgb; }
            default: {}
        }
    }
    let textures = base.rgb * scale * under_decals + decals;
    let alpha = color.a * select(detail_alpha, base.a, has_base);
    return vec4<f32>(color.rgb * textures + environment * gloss + glow, clamp(alpha, 0.0, 1.0));
}

// Whether a pixel of alpha `alpha` is drawn at all.
fn effect_covers(flags: u32, alpha: f32) -> bool {
    return alpha > 0.0 || (flags & EFFECT_ALPHA_TEST_BIT) == 0u;
}

// What a pixel of the colour `color` (`combine_effect`) puts out, so that the blending of its pipeline does what the
// client's does (EffectOutput and EffectBlend in flatten.rs).
fn effect_output(flags: u32, color: vec4<f32>) -> vec4<f32> {
    let rgb = clamp(color.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    switch (flags & EFFECT_OUTPUT_MASK) {
        case EFFECT_OUTPUT_COLOR_BY_ALPHA: { return vec4<f32>(rgb * color.a, 0.0); }
        case EFFECT_OUTPUT_COLOR_BY_ALPHA_OVER: { return vec4<f32>(rgb * color.a, color.a); }
        case EFFECT_OUTPUT_COLOR_BY_INVERSE_ALPHA_OVER: { return vec4<f32>(rgb * (1.0 - color.a), color.a); }
        case EFFECT_OUTPUT_COLOR_SQUARED: { return vec4<f32>(rgb * rgb, 0.0); }
        case EFFECT_OUTPUT_COLOR_SQUARED_OVER: { return vec4<f32>(rgb * rgb, color.a); }
        case EFFECT_OUTPUT_OPAQUE: { return vec4<f32>(rgb, 1.0); }
        // EFFECT_OUTPUT_COLOR and EFFECT_OUTPUT_FACTOR, whose blending reads no alpha.
        default: { return vec4<f32>(rgb, 0.0); }
    }
}
