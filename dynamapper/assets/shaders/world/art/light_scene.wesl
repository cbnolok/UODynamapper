// The light scene of the "uod" light cover (lighting/light_scene.rs): for each screen pixel, the static drawn there, read
// back by the light glows (light_clip.wesl) to clip themselves. The art shaders write it in a pass of their own, under
// LIGHT_SCENE, after the opaque pass: a fragment that draws the pixel's depth writes its texel, the others discard.
// They test the depth as soon as they know it, before any texture work: most fragments of a redraw are hidden.
//
// A texel is (cell x, cell y, z + LIGHT_SCENE_Z_BIAS, code), Rgba16Uint; 0 where no static is drawn (the land, the
// mobiles), which every light lights. The z is the static's, except on a wall or a solid static: there it is the
// height of the point of its face that shows at the pixel, so a floor over a light cuts the wall it meets. The top of
// a wall or a solid static, its cap, is a floor at its top z (`light_scene_cap_texel`).

import bevy_pbr::render::mesh_view_bindings::view;
import package::shaders::world::art::depth::{depth_view_z_distance, PRIORITY_TIE_LEVELS_PER_Z,
    PRIORITY_Z_STEPS_PER_ROW};

// The texel's code: LIGHT_SCENE_ART on every static, its class, and LIGHT_SCENE_LEFT on the left half of an upright
// card. Keep in sync with lighting/light_scene.rs.
const LIGHT_SCENE_ART: u32 = 1u;
const LIGHT_SCENE_CLASS_SHIFT: u32 = 1u;
const LIGHT_SCENE_CLASS_MASK: u32 = 3u;
// A floor, a roof, flat art or any other static: lit below LIGHT_COVER_MIN_RISE above the light.
const LIGHT_SCENE_CLASS_HEIGHT: u32 = 0u;
// A wall: its left half stands on the cell's south edge and shows its south face, its right half on the east edge
// and shows its east face, the faces of a solid static; its art's top, its cap, covers the cell.
const LIGHT_SCENE_CLASS_WALL: u32 = 1u;
// A solid static filling its cell: its left half shows its south face, its right half its east face.
const LIGHT_SCENE_CLASS_BLOCK: u32 = 2u;
const LIGHT_SCENE_LEFT: u32 = 8u;
// The static's z is stored as z + LIGHT_SCENE_Z_BIAS, so the signed UO z fits the unsigned channel.
const LIGHT_SCENE_Z_BIAS: i32 = 512;
// The largest stored z, the world's highest (uocf world_z WORLD_Z_MAX), which the light clip's tag holds
// (light_clip.wesl).
const LIGHT_SCENE_Z_TOP: i32 = 1023;

// SpriteInstance and GroundTileInstance is_wet_flags bits: the static's light scene class. Keep in sync with
// STATIC_FLAG_LIGHT_WALL and STATIC_FLAG_LIGHT_BLOCK in lighting/light_scene.rs.
const STATIC_FLAG_LIGHT_WALL: u32 = 1u << 13u;
const STATIC_FLAG_LIGHT_BLOCK: u32 = 1u << 14u;
// SpriteInstance is_wet_flags bits of a wall or a solid static: its tiledata height. Keep in sync with
// STATIC_LIGHT_HEIGHT_SHIFT and STATIC_LIGHT_HEIGHT_MASK in lighting/light_scene.rs.
const STATIC_LIGHT_HEIGHT_SHIFT: u32 = 16u;
const STATIC_LIGHT_HEIGHT_MASK: u32 = 0xffu;
// The least alpha of the art's texel a static's height under a pixel for the pixel to be on the static's cap.
const LIGHT_SCENE_CAP_MIN_ALPHA: f32 = 0.5;

// From the cell's corner to the statics' anchor (client_grunge_anchor). Keep in sync with
// EC_STATIC_TILE_TRANSLATION_X and EC_STATIC_TILE_TRANSLATION_Z in statics_collect.rs.
const LIGHT_SCENE_ANCHOR_OFFSET: vec2<f32> = vec2<f32>(0.5, 1.5);
// From a cell's corner to its centre.
const LIGHT_SCENE_CELL_CENTRE: vec2<f32> = vec2<f32>(0.5, 0.5);
// The least texel alpha of a fragment the opaque pass may have drawn: the art tests its depth tie with one tap.
// Below this slope of the view direction across a face's plane, the face is seen edge on and keeps the static's z.
const LIGHT_SCENE_MIN_VIEW_SLOPE: f32 = 0.001;
const LIGHT_SCENE_MIN_ALPHA: f32 = 0.0001;
// The depth of a cell, from its south or east edge to the opposite one, in world units.
const LIGHT_SCENE_CELL_DEPTH: f32 = 1.0;
// How far a fragment's depth may lie from the depth drawn at its pixel and still be the static drawn there, in tie
// levels of the draw order (art/depth.wesl): the fragments recompute the opaque pass's depth exactly, and two statics
// of one cell and priority z lie one level apart. Under half a level, so in the orthographic camera, where a level is
// about 2 units in the last place of the depth at most, fewer where view/camera.rs orthographic_depth_range widens the
// range (1.7 at 2880 x 1692, 1.4 at 3840 x 2160, about 1 in a window 2880 px tall at zoom 50), the tolerance stays
// under one unit in the last place for any range of 1000 either way or wider, and nothing past the next value passes.
const LIGHT_SCENE_DEPTH_TOLERANCE_LEVELS: f32 = 0.45;

@if(LIGHT_SCENE && !LIGHT_SCENE_MSAA)
@group(4) @binding(0) var light_scene_depth: texture_depth_2d;
@if(LIGHT_SCENE && LIGHT_SCENE_MSAA)
@group(4) @binding(0) var light_scene_depth: texture_depth_multisampled_2d;

// The light scene class of a static from its is_wet_flags; flat art and flat quads are floors.
fn light_scene_class(is_wet_flags: u32, lies_flat: bool) -> u32 {
    if (lies_flat) {
        return LIGHT_SCENE_CLASS_HEIGHT;
    }
    if ((is_wet_flags & STATIC_FLAG_LIGHT_WALL) != 0u) {
        return LIGHT_SCENE_CLASS_WALL;
    }
    if ((is_wet_flags & STATIC_FLAG_LIGHT_BLOCK) != 0u) {
        return LIGHT_SCENE_CLASS_BLOCK;
    }
    return LIGHT_SCENE_CLASS_HEIGHT;
}

// The tiledata height of a wall or a solid static from its is_wet_flags; 0 for the other statics.
fn light_scene_height(is_wet_flags: u32) -> i32 {
    return i32((is_wet_flags >> STATIC_LIGHT_HEIGHT_SHIFT) & STATIC_LIGHT_HEIGHT_MASK);
}

// Where to look for a wall's or a solid static's cap. Its art draws each upright face `height` z tall, the same in
// every column of the art, and the cap above the face: a pixel is on the cap when the art still covers the point
// `height` z under it. The face's height under the pixel (`light_scene_texel`) cannot tell: the cap lies behind the
// face's plane, up to the cell's far edge, so its view line meets the plane above the top, by up to
// `light_scene_cell_rise` (Britain's walls, whose cap covers the cell). This gives the art's v (0 at its top, 1 at
// its bottom) of the point `height_world` (the height in world units) under the fragment at `v` on a card
// `card_height` tall; past 1 lies under the art.
fn light_scene_cap_probe_v(v: f32, height_world: f32, card_height: f32) -> f32 {
    return v + height_world / card_height;
}

// How far, in z, the view line `view_dir` climbs across a cell's depth: the most a point of the top of a static
// that fills its cell, its cap, reads above the top on the plane of its face (`light_scene_texel`).
fn light_scene_cell_rise(view_dir: vec3<f32>, height_scale: f32) -> i32 {
    let slope = max(min(abs(view_dir.x), abs(view_dir.z)), LIGHT_SCENE_MIN_VIEW_SLOPE);
    return i32(ceil(LIGHT_SCENE_CELL_DEPTH * abs(view_dir.y) / slope / height_scale));
}

// Whether the light scene texel `texel` of a wall or a solid static at its art's pixel may lie on the static's cap,
// at `top_z`: its face's point under the pixel is no higher than the top by more than `cell_rise`
// (`light_scene_cell_rise`), as a point of its top reads. Art drawn taller than its static's height (a bookcase)
// keeps its faces higher above the top.
fn light_scene_may_be_cap(texel: vec4<u32>, top_z: i32, cell_rise: i32) -> bool {
    return i32(texel.z) <= top_z + cell_rise + LIGHT_SCENE_Z_BIAS;
}

// The texel of a pixel on the cap of the static of `texel`, at `top_z`: a floor there, a height static, which the
// light clip lights only from a light less than LIGHT_COVER_MIN_RISE under it (light_clip.wesl).
fn light_scene_cap_texel(texel: vec4<u32>, top_z: i32) -> vec4<u32> {
    return vec4<u32>(texel.xy, u32(clamp(top_z + LIGHT_SCENE_Z_BIAS, 0, LIGHT_SCENE_Z_TOP)),
        LIGHT_SCENE_ART | (LIGHT_SCENE_CLASS_HEIGHT << LIGHT_SCENE_CLASS_SHIFT));
}

// Whether a fragment at `position` with the depth `depth` may be the one the opaque pass drew at its pixel: its
// depth is the one there. `perspective_depth` is the scene's (SceneFrame).
@if(LIGHT_SCENE)
fn light_scene_drawn(position: vec4<f32>, depth: f32, perspective_depth: vec2<f32>) -> bool {
    let drawn = textureLoad(light_scene_depth, vec2<i32>(position.xy), 0);
    let level_view_z = abs(view.view_from_world[1].z) / (PRIORITY_TIE_LEVELS_PER_Z * PRIORITY_Z_STEPS_PER_ROW);
    return depth_view_z_distance(depth, drawn, perspective_depth) <= LIGHT_SCENE_DEPTH_TOLERANCE_LEVELS * level_view_z;
}

// The light scene texel of a fragment of the static anchored at `anchor` (client_grunge_anchor), at the UO z `z`, of
// class `kind`, at the world point `world_pos` on its card. `view_dir` is the camera's direction and `height_scale`
// the world height of one z, which a wall's or a solid static's face height needs.
fn light_scene_texel(world_pos: vec3<f32>, anchor: vec2<f32>, z: i32, kind: u32, right_xz: vec2<f32>,
    view_dir: vec3<f32>, height_scale: f32) -> vec4<u32> {
    let cell = round(anchor - LIGHT_SCENE_ANCHOR_OFFSET);
    // The card's halves meet over the cell's centre, as its art does over the land.
    let left = dot(world_pos.xz - (cell + LIGHT_SCENE_CELL_CENTRE), right_xz) < 0.0;
    let code = LIGHT_SCENE_ART | (kind << LIGHT_SCENE_CLASS_SHIFT) | select(0u, LIGHT_SCENE_LEFT, left);
    var face_z = z;
    if (kind != LIGHT_SCENE_CLASS_HEIGHT) {
        // The face's point under the pixel lies on the view line through the card's point, where the line crosses
        // the face's plane: the south face (world z = cell y + 1) on the left half and the east face
        // (x = cell x + 1) on the right, of a wall as of a solid static: UO's wall art stands on the cell's south
        // and east edges, and a light hangs on it from the cell in front. The card's own height overstates it by up
        // to the cell's depth. No point of a face lies below its static's z. The top, its cap, behind the plane,
        // reads above the top and goes as a floor (light_scene_cap_texel).
        let across_x = !left;
        let planes = cell + vec2<f32>(LIGHT_SCENE_CELL_DEPTH);
        let slope = select(view_dir.z, view_dir.x, across_x);
        if (abs(slope) > LIGHT_SCENE_MIN_VIEW_SLOPE) {
            let run = select(planes.y, planes.x, across_x) - select(world_pos.z, world_pos.x, across_x);
            face_z = max(z, i32(floor((world_pos.y + run / slope * view_dir.y) / height_scale)));
        }
    }
    return vec4<u32>(vec2<u32>(max(cell, vec2<f32>(0.0))), u32(clamp(face_z + LIGHT_SCENE_Z_BIAS, 0, LIGHT_SCENE_Z_TOP)),
        code);
}
