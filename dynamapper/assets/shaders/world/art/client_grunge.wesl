// ============================================================================
// art::client_grunge — the Kingdom Reborn client's grunge on statics (Client Grunge).
//
// Research P3.6 (docs/client_research/ghidra-kr-atmosphere/results/uokr_atmosphere.md). UOSprite.psh
// multiplies the hued colour's RGB by the grunge texture, alpha untouched, on the 8-bit values:
//
//   colour.rgb *= tex2D(GrungeSampler, uv1).rgb
//
// uv1 is the grunge UV of UOSprite::BuildSpriteBatch 0x004454c0 and BuildSpriteQuad 0x00442430. For a point of the
// sprite at camera-plane offset (r right, u up) from the sprite's base point P, in the client's world (X east, Z
// north, the camera's right R and up U from FUN_0045ae50):
//
//   W   = P + R r + U u,   P = (x + 0.5, -(y + 1.5)) + z Zu U      (PlaceSprite 0x004422b0)
//   uv1 = ((W.x - 0.5, W.z + 0.5) - 0.5) / 16 + 0.5                (texture transform: scale 1/16 about 0.5)
//
// wrapping and bilinear. The client keeps one quad per sprite, so the UV is affine over it: this computes it per
// vertex from the vertex's screen offset to the static's base point and lets the rasteriser interpolate it, as the
// client does. Our screen offsets are the client's (client_shadow.wesl: view x is r, view y / pixel_aspect is u),
// and our base point (tile x + 0.5, z, tile y + 1.5) is where the client's lands on screen, so any art drawn at a
// place gets that place's grunge: CC and EC art alike.
//
// The client draws every static as such a sprite, flat ones too. The statics we draw as horizontal quads in the
// ground pipeline (art/ground.wesl) take the same UV from the same base point at each quad corner: the camera
// is orthographic, so it is affine over the quad as well. W is the screen point carried back to the ground along
// R and U, so a flat static and an upright neighbour meet in one continuous pattern, tied to the screen as the
// client's is. No bindings here: art/main.wesl and art/ground.wesl pass their instance's fields.
//
// The frame is linear light, so the multiply runs on the colour's sRGB encoding; the texture is sampled raw
// (Rgba8Unorm), its 8-bit values as the client sees them. Strength s blends the factor towards 1: mix(1, g, s).
//
// Farther out than the client's view the grunge fades to its texture's mean m: g' = mix(g, m, smoothstep(
// CLIENT_GRUNGE_FADE_START_ZOOM, CLIENT_GRUNGE_FADE_END_ZOOM, render zoom)), then mix(1, g', s). The blotches keep their
// contrast at every zoom while the straw and grain under them shrink on screen: from zoom 2 out they dominated a
// thatched roof, and at zoom 4 they read as dark cloudy smudges. A grunged static keeps its mean brightness, the
// texture's mean darkening it evenly. m is made once on the CPU when the texture is built (client_grunge.rs
// ClientGrungeMean) and reaches the shaders as effects.client_grunge_mean. The fade falls on every grunged static, the
// plants with the architecture; CLIENT_GRUNGE_PLANTS_KEEP_FULL, off, keeps it to the architecture when turned on.
// ============================================================================

import bevy_pbr::render::mesh_view_bindings::view;
import package::shaders::world::art::client_camera::CLIENT_Z_UNIT;
import package::shaders::world::uo_coords::UO_Z_TO_WORLD_SCALE;
import package::shaders::world::srgb::{encode_srgb, decode_srgb};

// SpriteInstance and GroundTileInstance is_wet_flags bit; keep in sync with STATIC_FLAG_CLIENT_GRUNGE in
// client_grunge.rs.
const STATIC_FLAG_CLIENT_GRUNGE: u32 = 1024u;
// SpriteInstance and GroundTileInstance is_wet_flags bit: the grunged static is architecture, by its tile data's Roof,
// Wall, Surface, Bridge or Door flag (client_grunge.rs client_grunge_fades); keep in sync with
// STATIC_FLAG_CLIENT_GRUNGE_FADES in client_grunge.rs.
const STATIC_FLAG_CLIENT_GRUNGE_FADES: u32 = 1u << 27u;
// On, the grunge fades on the architecture alone (STATIC_FLAG_CLIENT_GRUNGE_FADES) and the plants and the other grunged
// statics, such as crates and barrels, keep the client's grunge at every zoom, as the KR client draws them: the trees'
// trunks and leaves, the shrubs and the ferns keep their blotches farther out. Off, every grunged static fades: the
// user chose the fade for the plants too (2026-12-12).
const CLIENT_GRUNGE_PLANTS_KEEP_FULL: bool = false;
// The client camera's right and up axes on the ground (X, Z): the columns of Rz(-π/2) Rx(0.001 - π/4) Rz(-0.05),
// FUN_0045ae50 with 0x00b86f10 (0.001) and 0x00b87004 (-0.05). The camera looks almost straight down, 45 degrees
// round, rolled by -0.05.
const CLIENT_GRUNGE_RIGHT_XZ: vec2<f32> = vec2<f32>(0.70639932, 0.70781353);
const CLIENT_GRUNGE_UP_XZ: vec2<f32> = vec2<f32>(-0.70692895, 0.70551651);
// The quad corners' grunge offsets in BuildSpriteQuad: X - 0.5, Z + 0.5.
const CLIENT_GRUNGE_CORNER_OFFSET: vec2<f32> = vec2<f32>(-0.5, 0.5);
// The tileart grunge ref's texture_stretch, 16 tiles per repeat on every grunged item, as the transform's 1 / scale
// about the centre 0.5.
const CLIENT_GRUNGE_REPEAT: f32 = 16.0;
const CLIENT_GRUNGE_TRANSFORM_CENTER: vec2<f32> = vec2<f32>(0.5, 0.5);
const NO_GRUNGE: vec3<f32> = vec3<f32>(1.0);
// The zooms (scene_frame.render_zoom, larger is farther out) over which the grunge fades to its texture's mean: none
// at the first, the KR client's view, which its screenshots match; all of it from the last.
const CLIENT_GRUNGE_FADE_START_ZOOM: f32 = 1.0;
const CLIENT_GRUNGE_FADE_END_ZOOM: f32 = 4.0;

// Whether an instance's is_wet_flags say the KR client grunges the static.
fn client_grunges(is_wet_flags: u32) -> bool {
    return (is_wet_flags & STATIC_FLAG_CLIENT_GRUNGE) != 0u;
}

// Whether an instance's is_wet_flags say it is architecture, whose grunge fades out past the client's view whatever
// CLIENT_GRUNGE_PLANTS_KEEP_FULL.
fn client_grunge_fades(is_wet_flags: u32) -> bool {
    return (is_wet_flags & STATIC_FLAG_CLIENT_GRUNGE_FADES) != 0u;
}

// The grunge UV of a vertex `from_anchor` world units from the static's base point `anchor`: the instance's
// client_grunge_anchor as world x and z, its base_world_y as y.
fn client_grunge_uv(anchor: vec3<f32>, from_anchor: vec3<f32>) -> vec2<f32> {
    // View y units per screen-square unit (as in client_shadow.wesl).
    let pixel_aspect = (view.clip_from_view[0][0] * view.viewport.z) / (view.clip_from_view[1][1] * view.viewport.w);
    let view_from_world = mat3x3<f32>(view.view_from_world[0].xyz, view.view_from_world[1].xyz,
        view.view_from_world[2].xyz);
    let view_offset = view_from_world * from_anchor;
    let r = view_offset.x;
    let u = view_offset.y / pixel_aspect;
    let z = anchor.y / UO_Z_TO_WORLD_SCALE;
    // The client's world has Z = -our z (north up).
    let base = vec2<f32>(anchor.x, -anchor.z) + z * CLIENT_Z_UNIT * CLIENT_GRUNGE_UP_XZ;
    // Whole repeats of the base point drop out per instance, keeping the interpolated UV small and precise.
    let base_repeats = base / CLIENT_GRUNGE_REPEAT;
    let local = CLIENT_GRUNGE_RIGHT_XZ * r + CLIENT_GRUNGE_UP_XZ * u + CLIENT_GRUNGE_CORNER_OFFSET
        - CLIENT_GRUNGE_TRANSFORM_CENTER;
    return fract(base_repeats) + local / CLIENT_GRUNGE_REPEAT + CLIENT_GRUNGE_TRANSFORM_CENTER;
}

// The colour times the grunge at `uv`, on its 8-bit encoding; strength 0 leaves it as it is. At `render_zoom` past
// CLIENT_GRUNGE_FADE_START_ZOOM the grunge fades to `mean`, its texture's mean, all of it from
// CLIENT_GRUNGE_FADE_END_ZOOM; with CLIENT_GRUNGE_PLANTS_KEEP_FULL, only when it `fades` (client_grunge_fades), the
// others keeping the client's at every zoom.
fn apply_client_grunge(rgb: vec3<f32>, uv: vec2<f32>, strength: f32, mean: f32, render_zoom: f32, fades: bool,
    grunge_texture: texture_2d<f32>, grunge_sampler: sampler) -> vec3<f32> {
    let keeps_full = CLIENT_GRUNGE_PLANTS_KEEP_FULL && !fades;
    let fade = select(smoothstep(CLIENT_GRUNGE_FADE_START_ZOOM, CLIENT_GRUNGE_FADE_END_ZOOM, render_zoom), 0.0,
        keeps_full);
    var grunge = vec3<f32>(mean);
    if (fade < 1.0) {
        // From the texel toward the mean, so the client's view (fade 0) keeps the texel to the bit.
        grunge = mix(textureSampleLevel(grunge_texture, grunge_sampler, uv, 0.0).rgb, grunge, fade);
    }
    let factor = mix(NO_GRUNGE, grunge, clamp(strength, 0.0, 1.0));
    return decode_srgb(encode_srgb(rgb) * factor);
}
