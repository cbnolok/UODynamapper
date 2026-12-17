// The clip of the light glows under LIGHT_CLIP, the "uod" light cover: a glow lights only the pixels whose static the
// light reaches (`light_reaches`), read from the light scene (light_scene.wesl). The clients' light sprites take it too
// (light_sprites.wesl). The fragment shader here is that of Classic's light.mul lights (lighting/light_scene.rs,
// LightClipMaterial): Bevy's unlit StandardMaterial path, clipped.
import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{alpha_discard, main_pass_post_lighting_processing},
    mesh_functions::{get_tag, get_world_from_local},
};
import package::shaders::world::art::depth::cave_outside_desaturated;
import package::shaders::world::art::light_scene::{LIGHT_SCENE_ART, LIGHT_SCENE_CLASS_SHIFT, LIGHT_SCENE_CLASS_MASK,
    LIGHT_SCENE_CLASS_HEIGHT, LIGHT_SCENE_LEFT, LIGHT_SCENE_Z_BIAS};

@group(3) @binding(100) var light_scene: texture_2d<u32>;

// The light's tag: its cell from the cell under the quad's origin, then its z and its ceiling. Keep in sync with
// `light_clip_tag` in lighting/light_scene.rs.
const LIGHT_CLIP_CELL_BITS: u32 = 5u;
const LIGHT_CLIP_DY_SHIFT: u32 = 5u;
const LIGHT_CLIP_Z_SHIFT: u32 = 10u;
const LIGHT_CLIP_CEILING_SHIFT: u32 = 20u;
// The world's 10-bit z (uocf world_z WORLD_Z_BITS), two's complement.
const LIGHT_CLIP_Z_BITS: u32 = 10u;
// The tag's bit of a light outside the player's cave (caves.rs), whose colour fades as the scene's there (art/depth.wesl
// cave_outside_desaturated). Keep in sync with LIGHT_CLIP_CAVE_OUTSIDE in lighting/light_scene.rs.
const LIGHT_CLIP_CAVE_OUTSIDE: u32 = 1u << 30u;
// The ceiling of a light with nothing over it: the lowest z the tag holds.
const LIGHT_CLIP_NO_CEILING: i32 = -512;
// How far above a light a static must start to be over it, in z units. Keep in sync with LIGHT_COVER_MIN_RISE in
// lighting/light_cover.rs.
const LIGHT_COVER_MIN_RISE: i32 = 5;
// How far from a glow's pixel, in pixels, the clip also reads the light scene. A static's filtered edge fades its
// coverage, and the transparent pass blends that fade over what lies behind without writing depth, so the light
// scene holds the static behind it there (the floor under a roof, the land): a seam up to about this wide along the
// edges of the roof tiles. A glow lights a pixel only when its light reaches the statics this far around it too.
const LIGHT_CLIP_EDGE_REACH: i32 = 2;

// Whether a light on `light_cell` at `light_z`, under the floor or roof at `ceiling`, lights the static of the light
// scene texel `texel`:
// - the land and anything else that is not a static: always;
// - a floor, a roof or another static (LIGHT_SCENE_CLASS_HEIGHT): below LIGHT_COVER_MIN_RISE above the light. The
//   top of a wall or a solid static, its cap, is one at the static's top z (light_scene.wesl), so the cap flush with
//   the floor over a light stays dark with the floor;
// - a wall or a solid static: below the ceiling, on the faces turned to the light or on its own row or column. The
//   face stays dark from LIGHT_COVER_MIN_RISE under the ceiling up: the seams between a wall's cap tiles and the
//   rim where the cap meets the face read as the face's top, just under the floor flush with it.
fn light_reaches(texel: vec4<u32>, light_cell: vec2<i32>, light_z: i32, ceiling: i32) -> bool {
    let code = texel.w;
    if ((code & LIGHT_SCENE_ART) == 0u) {
        return true;
    }
    let z = i32(texel.z) - LIGHT_SCENE_Z_BIAS;
    let kind = (code >> LIGHT_SCENE_CLASS_SHIFT) & LIGHT_SCENE_CLASS_MASK;
    if (kind == LIGHT_SCENE_CLASS_HEIGHT) {
        return z < light_z + LIGHT_COVER_MIN_RISE;
    }
    if (ceiling != LIGHT_CLIP_NO_CEILING && z + LIGHT_COVER_MIN_RISE > ceiling) {
        return false;
    }
    let cell = vec2<i32>(texel.xy);
    // The south face (the card's left half) and the east face of a wall or a solid static: lit from beyond them, and
    // from their own row or column. A wall's art stands on its cell's south and east edges, so a sconce on the cell
    // in front of it lights the whole run of the wall along its row or column; taking them for the west and north
    // edges cut the glow at the sconce. A light on the run's own line lies in the wall's thickness, a window or a
    // torch set in the wall, and lights the run's face on both sides as it lights its own cell's.
    let left = (code & LIGHT_SCENE_LEFT) != 0u;
    return select(light_cell.x >= cell.x, light_cell.y >= cell.y, left);
}

// Whether the light reaches the light scene texel at `pixel`, clamped into the light scene of size `size`.
fn light_reaches_at(pixel: vec2<i32>, size: vec2<i32>, light_cell: vec2<i32>, light_z: i32, ceiling: i32) -> bool {
    let texel = textureLoad(light_scene, clamp(pixel, vec2<i32>(0), size - vec2<i32>(1)), 0);
    return light_reaches(texel, light_cell, light_z, ceiling);
}

// Whether the light of `tag`, whose quad's origin lies over the cell `origin`, lights the glow's pixel `pixel`. Until
// the light scene takes the view's size, it does.
fn light_clip_reaches(pixel: vec2<i32>, tag: u32, origin: vec2<i32>) -> bool {
    let fields = i32(tag);
    let light_cell = origin + vec2<i32>(extractBits(fields, 0u, LIGHT_CLIP_CELL_BITS),
        extractBits(fields, LIGHT_CLIP_DY_SHIFT, LIGHT_CLIP_CELL_BITS));
    let light_z = extractBits(fields, LIGHT_CLIP_Z_SHIFT, LIGHT_CLIP_Z_BITS);
    let ceiling = extractBits(fields, LIGHT_CLIP_CEILING_SHIFT, LIGHT_CLIP_Z_BITS);
    let size = vec2<i32>(textureDimensions(light_scene));
    let reach_x = vec2<i32>(LIGHT_CLIP_EDGE_REACH, 0);
    let reach_y = vec2<i32>(0, LIGHT_CLIP_EDGE_REACH);
    return any(pixel >= size) || (light_reaches_at(pixel, size, light_cell, light_z, ceiling)
        && light_reaches_at(pixel + reach_x, size, light_cell, light_z, ceiling)
        && light_reaches_at(pixel - reach_x, size, light_cell, light_z, ceiling)
        && light_reaches_at(pixel + reach_y, size, light_cell, light_z, ceiling)
        && light_reaches_at(pixel - reach_y, size, light_cell, light_z, ceiling));
}

// The colour `rgb` of the light of `tag`. Outside the player's cave it fades as the scene's there, so a coloured light
// does not bring colour back into the greyed scene. It is not darkened: the light buffer it draws into multiplies the
// scene, darkened already (art/depth.wesl cave_outside_tone), and darkened once more its pool would be darkened twice.
fn light_clip_rgb(rgb: vec3<f32>, tag: u32) -> vec3<f32> {
    if ((tag & LIGHT_CLIP_CAVE_OUTSIDE) == 0u) {
        return rgb;
    }
    return cave_outside_desaturated(rgb);
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    let tag = get_tag(in.instance_index);
    @if(LIGHT_CLIP) {
        let origin = vec2<i32>(floor(get_world_from_local(in.instance_index)[3].xz));
        if (!light_clip_reaches(vec2<i32>(in.position.xy), tag, origin)) {
            discard;
        }
    }

    // Bevy's forward fragment (bevy_pbr pbr.wesl) for its unlit materials.
    var pbr_input = pbr_input_from_standard_material(in, is_front);
    pbr_input.material.base_color = alpha_discard(pbr_input.material.flags, pbr_input.material.alpha_cutoff,
        pbr_input.material.base_color);
    pbr_input.material.base_color = vec4<f32>(light_clip_rgb(pbr_input.material.base_color.rgb, tag),
        pbr_input.material.base_color.a);
    var out: FragmentOutput;
    out.color = main_pass_post_lighting_processing(pbr_input, pbr_input.material.base_color);
    return out;
}
