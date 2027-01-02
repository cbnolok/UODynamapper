import bevy_pbr::render::mesh_view_bindings::view;

// ============================================================================
// The draw order: ClassicUO's (decision of 2026-11-16, pending the user's review), one rule for every style and both
// cameras. Every fragment that writes depth (land, flat quads, upright sprites, the KR client shadows, the projected
// shadows, the light scene and the pick pass) takes the depth of one logical point:
//
//   L = row + (priority z + tie level / PRIORITY_TIE_LEVELS_PER_Z) / PRIORITY_Z_STEPS_PER_ROW
//
// row is the diagonal x + y of the point: a sprite's anchor (its cell + 2: CC art anchors at (1, 1), EC art at
// (0.5, 1.5), but see upright_depth_anchor for a turned view); for the land, a flat quad or a ground art, its cell's
// anchor (CELL_DEPTH_ANCHOR), the same for every fragment of the cell, as ClassicUO draws a cell's land and statics as
// whole objects in its row. The priority z is ClassicUO's (statics_collect.rs resolve_priority_z_units; the land's
// average z - 2). The client files' whole priority z range fits in one row, so the nearer row always wins, whatever the
// heights; within a row the priority z decides, then the tie level. The world's 10-bit z spans about four rows: a z
// crossing a row orders two objects whose art lies too far apart on screen to overlap
// (docs/agent_notes/wide_z_range_cost.md, Option A). The point is the cell at a logical height of the priority term in
// world units: the isometric view runs along (1, 1, 1), so its view z is L / sqrt 3 from the camera, and the active
// camera's projection maps it to the depth, orthographic or perspective alike.
// statics_collect.rs `logical_draw_distance` is the same function on the CPU (depth_tests.rs checks the two agree).
// ============================================================================

// Priority z steps in one diagonal row: more than the client files' priority z range (UO z -128..127, ClassicUO's -2
// for land and up to +2 for statics), so no height of theirs crosses a row. The KR client weighs a row as 35.4 z instead; this is the one
// parameter to change for that.
const PRIORITY_Z_STEPS_PER_ROW: f32 = 264.0;
// Tie levels in one priority z: level 0 for land, flat quads and the ground art, the KR client shadow one level
// behind its caster, and 1..8 for upright sprites (statics_collect.rs assign_sprite_tie_levels). One level is about
// 2 units in the last place of the orthographic depth, the least that survives its rounding. From zoom 50 in a window
// about 1,415 px tall the orthographic range widens to hold the view (view/camera.rs orthographic_depth_range), and a
// level is less: 1.7 units at 2880 x 1692, 1.4 at 3840 x 2160.
const PRIORITY_TIE_LEVELS_PER_Z: f32 = 9.0;
// ClassicUO's land priority: z - 1, and - 1 again when the land is added to the cell's list (Map.cs AddGameObject).
const LAND_PRIORITY_Z_OFFSET: f32 = -2.0;
// A cell's anchor from its corner: row + 2, the CC art's anchor (statics_collect.rs CELL_DEPTH_ANCHOR_OFFSET). The land
// and the projected shadows take it here (cell_priority_view_z); the flat quads and the ground art carry it as their
// instance's tile_x, tile_y.
const CELL_DEPTH_ANCHOR: vec2<f32> = vec2<f32>(1.0, 1.0);

// The logical height of a priority z and a tie level, in priority z steps: PRIORITY_Z_STEPS_PER_ROW of them make a world
// unit.
fn priority_height_steps(priority_z: f32, tie_level: f32) -> f32 {
    return fma(tie_level, 1.0 / PRIORITY_TIE_LEVELS_PER_Z, priority_z);
}

// The view z of the logical point at world `world_xz` and logical height `height_steps` (priority_height_steps) from a
// camera at `camera_position` whose view z axis is `view_z_axis` in the world. Camera-relative, so a far map position
// keeps the tie levels: one is about 4e-4 world units, a unit in the last place at x 4096.
//
// The sums of the height, here and in the depth's maps below fuse their products by name (fma). Written as products and
// sums they are the compiler's to fuse, and it did so in one shader and not in another: the same art's depth then came
// out a unit in the last place apart in two passes or stages, and what must tie did not (a light's glow lost a patch at
// night, and statics changed places at far zooms).
fn logical_view_z_from(world_xz: vec2<f32>, height_steps: f32, camera_position: vec3<f32>,
    view_z_axis: vec3<f32>) -> f32 {
    let relative = vec3<f32>(world_xz.x - camera_position.x,
        fma(height_steps, 1.0 / PRIORITY_Z_STEPS_PER_ROW, -camera_position.y), world_xz.y - camera_position.z);
    return fma(view_z_axis.x, relative.x, fma(view_z_axis.y, relative.y, view_z_axis.z * relative.z));
}

// The perspective camera's depth. Its view z from the camera rounds by a tie level from zoom 17 (the camera is 2,557
// world units away at zoom 20), and its infinite projection, near / -z, keeps only the depth's relative precision, under
// a level from zoom 25: adjacent levels took one depth in 19 % of the pairs at zoom 20 and 66 % at zoom 50. So the
// perspective camera takes the logical point's view z from an origin near what it shows (perspective_depth_origin) and
// maps it linearly over the range it can show (SceneFrame::perspective_depth, view/camera/perspective/depth.rs
// sys_fit_perspective_depth): in a 1900 x 1000 window a level is then 27 units in the last place of the depth at zoom
// 0.25, 5 at zoom 20 and 2.3 at zoom 50 (docs/agent_notes/wide_z_range_cost/perspective_depth.py). The orthographic
// camera keeps its projection.

// How far the perspective depth's origin lies in front of the camera, in heights of the camera over the world's zero
// height: sqrt 3, where the isometric view axis meets it.
const PERSPECTIVE_DEPTH_ORIGIN_RISE: f32 = 1.7320508;

// Whether the active camera is the perspective one.
fn perspective_view() -> bool {
    return view.clip_from_view[3][3] != 1.0;
}

// The isometric view looks along -(1, 1, 1) / sqrt 3: the camera's backward axis against this direction.
const ISOMETRIC_VIEW_BACKWARD_COMPONENT: f32 = 0.577350269;
const ISOMETRIC_VIEW_MIN_ALIGNMENT: f32 = 0.999999;

// Whether the active camera looks along the isometric view's axis, as it does unless a free camera is turned.
fn isometric_view() -> bool {
    return isometric_axis(view.world_from_view[2].xyz);
}

// Whether a camera whose backward axis is `view_z_axis` looks along the isometric view's axis.
fn isometric_axis(view_z_axis: vec3<f32>) -> bool {
    return dot(view_z_axis, vec3<f32>(ISOMETRIC_VIEW_BACKWARD_COMPONENT)) >= ISOMETRIC_VIEW_MIN_ALIGNMENT;
}

// The anchor an upright sprite standing at `tile_xy` is ordered at by a camera whose backward axis is `view_z_axis`:
// its own, or its cell's (CELL_DEPTH_ANCHOR) where a turned camera has that one nearer. The Enhanced art's own anchor,
// (0.5, 1.5) from its cell's corner, shares the cell's row in the isometric view alone. Turned toward the x axis it
// lies farther, and the land of its own cell covered the art: the crests and feet of falls, steps, rocks and
// cobblestones were gone (2026-12-25). Turned toward the y axis it lies nearer, and stays. Classic art and mobiles
// stand at their cell's anchor, whole numbers, which this keeps.
fn upright_depth_anchor(tile_xy: vec2<f32>, view_z_axis: vec3<f32>) -> vec2<f32> {
    let cell_is_nearer = view_z_axis.x > view_z_axis.z && !isometric_axis(view_z_axis);
    return select(tile_xy, vec2<f32>(ceil(tile_xy.x), floor(tile_xy.y)), cell_is_nearer);
}

// The origin of the perspective camera's logical view z: the camera at `camera_position`, moved along its view axis
// `view_z_axis` by PERSPECTIVE_DEPTH_ORIGIN_RISE times its height, rounded to whole world units in each axis. Every
// pipeline rounds it alike, as no product is left to fuse into the subtraction; view/camera/perspective/depth.rs
// depth_origin takes the same point for the range.
fn perspective_depth_origin(camera_position: vec3<f32>, view_z_axis: vec3<f32>) -> vec3<f32> {
    return camera_position - round(view_z_axis * (camera_position.y * PERSPECTIVE_DEPTH_ORIGIN_RISE));
}

// `logical_view_z_from` for the active camera: from the camera in the orthographic camera, from
// `perspective_depth_origin` in the perspective one. Only differences of view z are read, so the origin is free.
fn logical_view_z(world_xz: vec2<f32>, height_steps: f32) -> f32 {
    let view_z_axis = vec3<f32>(view.view_from_world[0].z, view.view_from_world[1].z, view.view_from_world[2].z);
    var origin = view.world_from_view[3].xyz;
    if (perspective_view()) {
        origin = perspective_depth_origin(origin, view_z_axis);
    }
    return logical_view_z_from(world_xz, height_steps, origin, view_z_axis);
}

// The depth of view z `view_z` (logical_view_z) in the active camera.
fn view_z_depth(view_z: f32, perspective_depth: vec2<f32>) -> f32 {
    return linear_view_z_depth(view_z, active_depth_mapping(perspective_depth));
}

// The active camera's linear map of view z to depth, depth = x view_z + y: the scene's `perspective_depth`
// (SceneFrame) in the perspective camera, the projection's own in the orthographic one, whose clip w is 1.
fn active_depth_mapping(perspective_depth: vec2<f32>) -> vec2<f32> {
    if (perspective_view()) {
        return perspective_depth;
    }
    return vec2<f32>(view.clip_from_view[2].z, view.clip_from_view[3].z);
}

// The near plane's depth (reversed z), as the bound of the art whose fragments take depths of their own
// (`clip_with_depth_bound`).
const NEAREST_DEPTH: f32 = 1.0;
// How much nearer than the art's depth the perspective camera's bound lies: its rasteriser divides the clip z by w at
// each vertex and interpolates the quotient, a few units in the last place of the depth off; this is 16 of a depth
// near the near plane (2^-24 each).
const PERSPECTIVE_DEPTH_BOUND_MARGIN: f32 = 1.0 / 1048576.0;
// The view depth, in world units, under which the perspective camera's near plane may cut an art on screen: the plane
// lies at most half the way to the nearest point shown (view/camera/perspective/depth.rs NEAR_PLANE_SHARE), so an art
// that shows and reaches over the plane spans at least the plane's own distance. The widest art, 512 pixels, and the
// tallest, 647 (both the Enhanced client's), would span 22 units together; no corner of an art cut on screen lies
// farther than twice that.
const NEAR_PLANE_CUT_REACH: f32 = 48.0;
// How far under NEAREST_DEPTH that bound lies at a vertex, as a share of the vertex's own distance from the near plane:
// enough to keep the plane's line through the art to a fraction of a pixel, and little enough that the bound lies over
// every depth the art takes (the nearest the perspective camera maps lies 3 units of view z short of the end of its
// range, view/camera/perspective/depth.rs LOGICAL_POINT_MARGIN, a thousandth of which is less up to 3,072 units).
const NEAREST_DEPTH_BOUND_SLOPE: f32 = 1.0 / 1024.0;

// The clip position `position` of an art instance whose fragments write the depth `depth`, or a farther one, with that
// bound in its z: the fragment entries declare it (@early_depth_test(less_equal)), so the GPU rejects the art behind
// what was drawn before it unshaded. Art whose fragments take depths of their own passes NEAREST_DEPTH.
fn clip_with_depth_bound(position: vec4<f32>, depth: f32) -> vec4<f32> {
    return vec4<f32>(position.xy, depth_bound_clip_z(position, depth, perspective_view()), position.w);
}

// The clip z of `clip_with_depth_bound`, in the perspective camera or not. The near and the far plane cut the art where
// its own z has them: a vertex past one of them keeps that z, and where the near plane may cut an art on screen, or the
// bound is the plane itself, z moves toward the plane by a share of its distance at every vertex, which leaves it on the
// side of the plane it was on and the plane's line through the art in its place.
fn depth_bound_clip_z(position: vec4<f32>, depth: f32, perspective: bool) -> f32 {
    if (depth >= NEAREST_DEPTH || (perspective && position.w < NEAR_PLANE_CUT_REACH)) {
        let near_z = position.w - (position.w - position.z) * NEAREST_DEPTH_BOUND_SLOPE;
        return select(near_z, position.z, position.z < 0.0);
    }
    let bound = min(depth + select(0.0, PERSPECTIVE_DEPTH_BOUND_MARGIN, perspective), NEAREST_DEPTH);
    return select(bound * position.w, position.z, position.z < 0.0 || position.z > position.w);
}

// The depth of view z `view_z` by the linear map `mapping`: depth = x view_z + y.
fn linear_view_z_depth(view_z: f32, mapping: vec2<f32>) -> f32 {
    return clamp(fma(mapping.x, view_z, mapping.y), 0.0, 1.0);
}

// How far apart in view z the depths `a` and `b` lie. The map is linear: their difference is exact when they are near,
// as the light scene's are (light_scene.wesl light_scene_drawn).
fn depth_view_z_distance(a: f32, b: f32, perspective_depth: vec2<f32>) -> f32 {
    return abs(a - b) / active_depth_mapping(perspective_depth).x;
}

// An upright sprite's depth: its anchor `tile_xy` at its priority z and tie level, constant over the card. A flat quad's
// or a ground art's too, at its cell's anchor and tie level 0, constant over its cell.
fn sprite_priority_view_z(tile_xy: vec2<f32>, priority_z: f32, tie_level: f32) -> f32 {
    return logical_view_z(tile_xy, priority_height_steps(priority_z, tie_level));
}

// The view z of a fragment at world `world_xz` of a surface lying over its cell at `priority_z`, as the land and the
// projected shadows: its cell's anchor at tie level 0, one depth for the whole cell.
fn cell_priority_view_z(world_xz: vec2<f32>, priority_z: f32) -> f32 {
    return logical_view_z(floor(world_xz) + CELL_DEPTH_ANCHOR, priority_height_steps(priority_z, 0.0));
}

// How level a line of sight may run, in world y per world unit along it, and still order a mobile's pixel by where it
// meets a plane (mobile_fragment_view_z): a camera nearer the horizon keeps the card's depth.
const MOBILE_SIGHT_MIN_FALL: f32 = 0.01;
// How far under the z of the ceiling over a mobile its pixels above that ceiling are ordered (mobile_fragment_view_z,
// render/mobiles/ceiling.rs): under every roof tile at or above that z, under a Background floor at it or one below
// it (ClassicUO's priority z - 1; the ceiling is the cap raised to the mobile's z + 16, over a floor at its z + 15),
// and over the mobile's own floor in the rows behind it, at least 13 z lower.
const MOBILE_CEILING_PRIORITY_Z_OFFSET: f32 = -2.5;

// How high over a mobile's base, in z, the ground its pixels below the anchor lie on is read (mobile_fragment_view_z,
// render/mobiles/ground.rs): land and Background floors rising up to 2 z over the base stay under the mobile there,
// the most that does (at 3 z the land's priority z - 2, a Background's at 2 z its z - 1, ties the mobile's z + 1).
// Higher ground in front covers the pixels whatever the cell they lie on. Keep in sync with MOBILE_GROUND_REACH_Z in
// ground.rs.
const MOBILE_GROUND_REACH_Z: f32 = 2.0;
// How far over the ground, in z, a pixel's line of sight is taken to meet it: an exact tie, a pixel centre on the edge
// between two cells (the cells' edges run through the pixels' corners and centres), goes to the cell nearer the
// camera. The land, the floors and the flat items take either cell there, both under the mobile in the nearer one;
// a sliver of them along the edge would cover the legs otherwise. A sixteenth of a z is a quarter of a pixel.
const MOBILE_GROUND_TIE_Z: f32 = 0.0625;

// Where the line of sight through `point` meets the horizontal plane at world height `plane_y`: along the view axis
// in the orthographic camera, along the ray from the camera in the perspective one. Its w is 0 when the line runs too
// level to meet it near.
fn sight_plane_hit(point: vec3<f32>, plane_y: f32) -> vec4<f32> {
    var sight = view.world_from_view[2].xyz;
    if (view.clip_from_view[3][3] != 1.0) {
        sight = view.world_from_view[3].xyz - point;
    }
    if (abs(sight.y) < MOBILE_SIGHT_MIN_FALL * length(sight)) {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(point + sight * ((plane_y - point.y) / sight.y), 1.0);
}

// The view z of a mobile's fragment at `card_point` on its card, the card's own view z `card_view_z` (its anchor at its
// priority z and tie level), `ground` the point where its line of sight meets the ground in x and z and the priority
// z it takes there in y (w 0 for none; art/mobile_ground.wesl mobile_ground_hit); with `has_ceiling`, a roof or upper
// floor drawn over it at z `ceiling_z`, world height `ceiling_world_y`.
//
// The card stands at its cell's near vertex, and its pixel's line of sight passes through the mobile where the
// mobile's body is. A pixel below the anchor shows the body below its base: its line of sight meets the ground in
// front of the mobile's cell, on the ground it covers: the land, the Background floors and carpets as drawn, up to
// MOBILE_GROUND_REACH_Z over the base. It is ordered there, as a surface lying on that cell at the mobile's priority
// z, tie level 0, like a projected shadow on its cell: over the land and the flat items of that cell (land z - 2,
// Background z - 1, flat items z), under what stands on it at the mobile's z (z + 1, tie levels 1 to 8) and under
// land rising there more than 2 z over the mobile. Without it the land of the rows in front, behind those pixels,
// would cover the legs and the tail it lies on; ClassicUO and the Enhanced client slice the frame below the anchor
// and order the slices rows nearer for that (MobileView.DrawInternal, MobAnimTriShape::RenderImmediate). The line
// meets the ground where it is drawn, no nearer: a static standing in front covers the pixels whose line meets the
// ground on its cell or behind it, the foot of a post or a trunk in front of a hoof. A Background static with height
// (a post, a tree) stands at its own z, a priority z under the mobile's: on its cell the pixel lies at that priority
// z instead, under it. A pixel is never ordered farther than its card: above the anchor the line meets the ground
// behind the mobile.
//
// A pixel above the ceiling shows the body poking through it: its line of sight meets the ceiling's plane behind the
// mobile. It is ordered there, under the ceiling's z (MOBILE_CEILING_PRIORITY_Z_OFFSET), so the roof tiles drawn
// there cover it, and where none is drawn (past the eaves) the head shows, unless the clip leaves it out
// (art/main.wesl). A pixel is never ordered nearer than it was.
//
// Both in view z, so they hold in the orthographic and the perspective camera; the pick pass and the light scene take
// the same depth, the projected and client shadows their own.
fn mobile_fragment_view_z(card_point: vec3<f32>, card_view_z: f32, ground: vec4<f32>, has_ceiling: bool,
    ceiling_world_y: f32, ceiling_z: f32) -> f32 {
    var view_z = card_view_z;
    if (ground.w != 0.0) {
        view_z = max(view_z, cell_priority_view_z(ground.xz, ground.y));
    }
    if (has_ceiling && card_point.y > ceiling_world_y) {
        let ceiling = sight_plane_hit(card_point, ceiling_world_y);
        if (ceiling.w != 0.0) {
            view_z = min(view_z, cell_priority_view_z(ceiling.xz, ceiling_z + MOBILE_CEILING_PRIORITY_Z_OFFSET));
        }
    }
    return view_z;
}

// How far past its cell's row, in cells along x and z, the isometric line of a wall's pixel above its top may meet the
// top's plane and still be the wall's cap (wall_cap_row_shift): the Enhanced art's wall tops overhang their cell's far
// edges along the posts and beams of Britain's half-timbered upper floors, past an eighth of a cell (which left 90 of
// their 1218 pixels over the roofs at zoom 1) and within a quarter (none left), 2026-12-07.
const WALL_CAP_OVERHANG_CELLS: f32 = 0.25;

// The rows by which a cap fragment of a wall moves back. The fragment is at `card_point` on its upright card, whose
// anchor lies in row `anchor_row`, and the wall's top is at `top_world_y`.
//
// The card is drawn for the isometric view. A cap pixel's line of sight there meets the top's plane inside the
// wall's own cell, so the floor laid on that top, in the farther row behind it, never reaches the pixel. A
// perspective ray diverges from the isometric one. Off the screen's centre it can meet the plane up to a pixel or
// two past the cell's far edge, in the farther row. The cap is then ordered in that row, where its pixel shows, just
// under its top (wall_cap_priority_z): the floor laid on the top covers it as in the isometric view, and what
// stands below the top in that row, the wall's own neighbours among them, stays under it as before; a static rising
// over the top there, as over a floor, covers it. Without this, a hairline of the wall's top shows along the edge of
// the floor laid on it. Only walls move their caps: their art is a slab whose top fills the cell, where a solid
// static's (a tree's trunk, a boulder) is no flat top.
//
// The Enhanced art's wall tops are no flush slab: their posts and beams overhang the cell's far edges by a few pixels
// (WALL_CAP_OVERHANG_CELLS), so in the isometric view too their isometric line meets the top's plane past the cell, in
// the farther row, where the nearer row's wall won over the floor or the flat roof laid there: dashes of the walls'
// timber along the edges of Britain's slate roofs, in every camera and zoom (2026-12-07). Those pixels are the cap's
// and move back to the row their isometric line meets, the perspective's divergence added on top.
//
// Of those, only the walls with a floor on their top in the farther row move their caps (STATIC_FLAG_CAP_MEETS_FLOOR,
// set on the CPU). A wall standing on the top there, or a roof over it, rises over the moved cap's z and would cover
// it, as would the lower half of a wall stacked on its own, whose art reaches over the upper half's cap: dashes along
// the eaves and the palisades' tops.
//
// The isometric line is the camera's own view axis, so an orthographic camera moves only the overhang. The shift
// applies only to fragments above the top whose isometric line meets the plane in the cell's row or within the
// overhang past it: art drawn higher above its height (a bookcase's crest) keeps its anchor. A cap the perspective
// pulls nearer keeps its row too: the nearer row's surfaces cover it as in the isometric view.
fn wall_cap_row_shift(card_point: vec3<f32>, top_world_y: f32, anchor_row: f32) -> f32 {
    let view_axis = -view.world_from_view[2].xyz;
    let rise = card_point.y - top_world_y;
    if (rise <= 0.0 || view_axis.y >= 0.0) {
        return 0.0;
    }
    let cell_row = anchor_row - (CELL_DEPTH_ANCHOR.x + CELL_DEPTH_ANCHOR.y);
    let isometric_hit = card_point - view_axis * (rise / view_axis.y);
    if (floor(isometric_hit.x + WALL_CAP_OVERHANG_CELLS) + floor(isometric_hit.z + WALL_CAP_OVERHANG_CELLS) < cell_row) {
        return 0.0;
    }
    let isometric_row = floor(isometric_hit.x) + floor(isometric_hit.z);
    var shift = min(isometric_row - cell_row, 0.0);
    let sight = card_point - view.world_from_view[3].xyz;
    if (view.clip_from_view[3][3] != 1.0 && sight.y < 0.0) {
        let perspective_hit = card_point - sight * (rise / sight.y);
        shift += min(floor(perspective_hit.x) + floor(perspective_hit.z) - isometric_row, 0.0);
    }
    return shift;
}

// SpriteInstance is_wet_flags bit: the static is a wall with a floor laid on its top in the farther row, whose cap
// is ordered in that row where it shows there (wall_cap_row_shift). Keep in sync with STATIC_FLAG_CAP_MEETS_FLOOR
// in statics_collect.rs.
const STATIC_FLAG_CAP_MEETS_FLOOR: u32 = 1u << 24u;

// Whether a static's cap may move back a row (wall_cap_row_shift), by its is_wet_flags.
fn wall_cap_may_move(is_wet_flags: u32) -> bool {
    return (is_wet_flags & STATIC_FLAG_CAP_MEETS_FLOOR) != 0u;
}

// Whether that may bring the cap nearer than its card: in a turned view alone. The isometric view has the row behind
// farther than any height of the cap's brings it nearer (depth_tests.rs
// `a_cap_moved_back_a_row_lies_farther_than_its_card`); as the free camera turns right that row nears, until it lies in
// front: from 37 degrees for a wall 20 z high, from fewer for a higher one.
fn wall_cap_may_come_nearer(is_wet_flags: u32) -> bool {
    return wall_cap_may_move(is_wet_flags) && !isometric_view();
}

// How far under its top's z a cap moved back a row (wall_cap_row_shift) is ordered: a floor laid on the top
// takes its z, or its z - 1 as a Background (ClassicUO's priority z), and covers the cap; the statics standing below
// the top in that row, the wall's neighbours at their z + 1 among them, stay under it.
const WALL_CAP_PRIORITY_Z_BELOW_TOP: f32 = 2.0;
// A moved cap's tie level: the highest, over the other statics of its priority z in that row.
const WALL_CAP_TIE_LEVEL: f32 = PRIORITY_TIE_LEVELS_PER_Z - 1.0;

// The priority z of a cap moved back a row, of a static of priority z `priority_z` whose top is at z `top_z`.
fn wall_cap_priority_z(priority_z: f32, top_z: f32) -> f32 {
    return max(priority_z, top_z - WALL_CAP_PRIORITY_Z_BELOW_TOP);
}

// SpriteInstance and GroundTileInstance is_wet_flags bit: the static is part of a cave drawn over the map (caves.rs).
// Keep in sync with STATIC_FLAG_CAVE in statics_collect.rs.
const STATIC_FLAG_CAVE: u32 = 1u << 12u;
// How high the land and statics in front of a cave may rise over it: the map's whole z range, SceneUniform::cave_lift_z
// z units (mesh_material.rs cave_lift_z; 256 within the client files' z), CAVE_LIFT_WORLD_HEIGHT_PER_Z world units
// each (UO_Z_TO_WORLD_SCALE = 4 / 44). The logical points sit lower than the real ones (the whole z range spans one
// row), so the lift covers more than they need.
const CAVE_LIFT_WORLD_HEIGHT_PER_Z: f32 = 4.0 / 44.0;
// The least rise of the view direction the lift is solved for, so a camera near the horizon keeps a finite lift.
const CAVE_LIFT_MIN_VIEW_RISE: f32 = 0.1;

// The view z `view_z` of a cave static's fragment moved toward the camera along the view ray past anything in front
// of the cave: the land and statics in front rise at most `lift_z` (SceneUniform::cave_lift_z) over it, which is that
// height divided by the view direction's rise along the ray. A cave drawn over the map then shows through the land
// around it, while its own statics keep their order. Other fragments keep `view_z`. In view z, so it holds for the
// orthographic and the perspective camera.
fn cave_lifted_view_z(view_z: f32, is_wet_flags: u32, lift_z: f32) -> f32 {
    if ((is_wet_flags & STATIC_FLAG_CAVE) == 0u) {
        return view_z;
    }
    return view_z + cave_lift(lift_z);
}

// How far toward the camera a cave's fragments move, in view-space z (cave_lifted_view_z), over land and statics
// rising at most `lift_z` over it.
fn cave_lift(lift_z: f32) -> f32 {
    return lift_z * CAVE_LIFT_WORLD_HEIGHT_PER_Z / max(abs(view.world_from_view[2].y), CAVE_LIFT_MIN_VIEW_RISE);
}

// SpriteInstance and GroundTileInstance is_wet_flags bit: the static is outside the player's cave, drawn darkened
// (caves.rs CaveSurroundings::Dimmed). Keep in sync with STATIC_FLAG_CAVE_OUTSIDE in statics_collect.rs.
const STATIC_FLAG_CAVE_OUTSIDE: u32 = 1u << 15u;
// How bright what is outside the player's cave draws, and how much of its colour it keeps, the rest going to its
// luminance: it reads as outside, not as dusk. The one place they are set: land (land/main.wesl), statics and water all
// take this tone, and the lights (art/light_clip.wesl) its colour, the light buffer multiplying the darkened scene
// (caves.rs CaveSurroundings::Dimmed).
const CAVE_OUTSIDE_SHADE: f32 = 0.3;
const CAVE_OUTSIDE_SATURATION: f32 = 0.6;
// The luminance weights of linear sRGB (Rec. 709).
const CAVE_OUTSIDE_LUMA_WEIGHTS: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);

// The colour `rgb` with only CAVE_OUTSIDE_SATURATION of its colour left, as what is outside the player's cave keeps.
fn cave_outside_desaturated(rgb: vec3<f32>) -> vec3<f32> {
    return mix(vec3<f32>(dot(rgb, CAVE_OUTSIDE_LUMA_WEIGHTS)), rgb, CAVE_OUTSIDE_SATURATION);
}

// The colour `rgb` as it draws outside the player's cave: darkened and partly desaturated, statics and land alike.
fn cave_outside_tone(rgb: vec3<f32>) -> vec3<f32> {
    return cave_outside_desaturated(rgb) * CAVE_OUTSIDE_SHADE;
}

// The final colour `rgb` of a static, darkened and partly desaturated when it is outside the player's cave.
fn cave_outside_rgb(rgb: vec3<f32>, is_wet_flags: u32) -> vec3<f32> {
    return select(rgb, cave_outside_tone(rgb), (is_wet_flags & STATIC_FLAG_CAVE_OUTSIDE) != 0u);
}
