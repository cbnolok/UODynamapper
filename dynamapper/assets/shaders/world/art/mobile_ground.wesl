// ============================================================================
// art::mobile_ground — Where the line of sight of a mobile's pixel below its anchor meets the ground it is drawn
// over (art/depth.wesl mobile_fragment_view_z), from the ground around the mobile (render/mobiles/ground.rs
// `MobileGround`): the land as drawn, its corners' rises over the mobile's base, and the Background floors and carpets
// on each cell. Its `MobileGroundHeader` says which cells were read about the mobile, as many as its frames reach, and
// where their codes lie in the mobiles' ground words (art_bindings.wesl `mobile_ground_words`).
//
// The line runs down, away from the camera, from where it is MOBILE_GROUND_REACH_Z over the base to where it is
// MOBILE_GROUND_TIE_Z over it. The cells it crosses are taken in turn, nearest the camera first, and it meets the
// ground on the first one where it leaves the cell no higher over the ground there than a tie: the land between the
// corners of the edge it leaves by, or a floor on the cell. On flat ground at the base it meets it on the cell where
// it is a tie over the base: on an exact tie, the nearer cell. The Enhanced art of a floor drawn on a camera quad
// reaches past its cell (MOBILE_GROUND_FLOOR_OVERHANG): the line meets that floor where its art lies, as far past the
// cell's far edges. A cell outside the ground read, or a mobile whose ground is not read yet, lies flat at the base.
//
// The pixel lies on the cell it meets at the mobile's priority z, or at the lowest priority z of a static standing on
// that cell if that is lower (a Background static with height, a post or a tree, at its own z, or a tower's top
// rising out of a pit in front, however deep it stands): under the static.
//
// With world_rendering.clip_mobiles_under_roofs, a pixel above the ceiling over the mobile is left out where its line
// of sight meets the ceiling's plane on a cell where none of the ceiling is drawn (mobile_ceiling_clips): past the
// eaves of the roof over a daemon, its wing tips would show over the ridge. The ceiling's cells lie in the same words.
// ============================================================================

import package::shaders::world::art::art_bindings::{MobileCeiling, MobileGroundHeader, mobile_ground_words,
    HEIGHT_SCALE};
import package::shaders::world::art::depth::{sight_plane_hit, MOBILE_GROUND_REACH_Z, MOBILE_GROUND_TIE_Z};

// The bits of a cell's code and of its standing code, and how many of each a word holds (ground.rs).
const MOBILE_GROUND_CELL_BITS: u32 = 4u;
const MOBILE_GROUND_CELLS_PER_WORD: u32 = 8u;
const MOBILE_GROUND_STANDING_BITS: u32 = 8u;
const MOBILE_GROUND_STANDING_PER_WORD: u32 = 4u;
// A cell's fields (ground.rs `ground_cell_code`): the land's rise at its top corner in bits 0 and 1, 0 to
// MOBILE_GROUND_REACH_Z, or MOBILE_GROUND_LAND_HIDDEN for a cell whose land is not drawn (over the z-view's limit);
// in bits 2 and 3, 0 for no floor, or the floors' rise + 1.
const MOBILE_GROUND_FIELD_MASK: u32 = 3u;
const MOBILE_GROUND_LAND_HIDDEN: u32 = 3u;
const MOBILE_GROUND_FLOOR_SHIFT: u32 = 2u;
// MobileGroundHeader `flags`: the ground is read; the floors' art reaches past their cells.
const MOBILE_GROUND_PRESENT: u32 = 1u;
const MOBILE_GROUND_FLOORS_OVERHANG: u32 = 2u;
// How far past its cell's edges, in world units, the art of a floor on a camera quad reaches: the quad is the cell's
// diamond grown by 0.7671049 / 0.707105 about its centre (ec_item_quad.wesl, UOSA 0x45a080), so each edge moves out
// by half the growth of the cell's side, about a pixel and a third.
const MOBILE_GROUND_FLOOR_OVERHANG: f32 = (0.7671049 / 0.707105 - 1.0) * 0.5;
// The most cells the line crosses between the two heights before it is taken to meet the ground where it is a tie
// over the base: 3 in the isometric camera, more in a perspective one looking near the horizon.
const MOBILE_GROUND_MAX_CELLS: i32 = 8;
// The bits of a cell of the ceiling over a mobile, 1 where the ceiling is drawn, and how many a word holds
// (ceiling.rs).
const MOBILE_CEILING_CELL_BITS: u32 = 1u;
const MOBILE_CEILING_CELLS_PER_WORD: u32 = 32u;

// The code `bits` wide of the cell `cell` among the `dim` x `dim` cells from `first_cell`, `per_word` to a word, from
// the word `start` of the mobiles' ground words: 0 outside them (of a ground, flat land at the base, no floor and
// nothing standing; of a ceiling, none of it drawn).
fn mobile_window_code(first_cell: vec2<i32>, dim: u32, cell: vec2<i32>, start: u32, bits: u32, per_word: u32) -> u32 {
    let local = cell - first_cell;
    let side = i32(dim);
    if (any(local < vec2<i32>(0)) || any(local >= vec2<i32>(side))) {
        return 0u;
    }
    let index = u32(local.y * side + local.x);
    let packed = mobile_ground_words[start + index / per_word];
    return (packed >> ((index % per_word) * bits)) & ((1u << bits) - 1u);
}

// The code of the cell `cell`: its land and floors.
fn mobile_ground_code(ground: MobileGroundHeader, cell: vec2<i32>) -> u32 {
    return mobile_window_code(ground.first_cell, ground.dim, cell, ground.cells, MOBILE_GROUND_CELL_BITS,
        MOBILE_GROUND_CELLS_PER_WORD);
}

// The priority z a pixel lying on the cell `cell` takes, the mobile's priority z being `priority_z`: the lowest
// priority z of the statics standing on it, how far under the base the standing code says (+ 1, 0 for none), when
// that is lower, so they cover the pixel at their tie levels (1 and up) over its 0.
fn mobile_ground_priority_z(ground: MobileGroundHeader, cell: vec2<i32>, priority_z: f32) -> f32 {
    let standing = mobile_window_code(ground.first_cell, ground.dim, cell, ground.standing, MOBILE_GROUND_STANDING_BITS,
        MOBILE_GROUND_STANDING_PER_WORD);
    if (standing == 0u) {
        return priority_z;
    }
    return min(priority_z, ground.base_z - f32(standing - 1u));
}

// The land's rise at the top corner of the cell `cell`, as a corner of its neighbours too: a corner over the z-view's
// limit rises as high as the ground is read.
fn mobile_ground_corner_rise(ground: MobileGroundHeader, cell: vec2<i32>) -> f32 {
    let land = mobile_ground_code(ground, cell) & MOBILE_GROUND_FIELD_MASK;
    return min(f32(land), MOBILE_GROUND_REACH_Z);
}

// The rise over the base, in z, of the land at `point` (world x and z) on the cell `cell`, between its corners.
fn mobile_ground_land_rise(ground: MobileGroundHeader, cell: vec2<i32>, point: vec2<f32>) -> f32 {
    // The corners: top (x, y), right (x + 1, y), left (x, y + 1), bottom (x + 1, y + 1).
    let top = mobile_ground_corner_rise(ground, cell);
    let right = mobile_ground_corner_rise(ground, cell + vec2<i32>(1, 0));
    let left = mobile_ground_corner_rise(ground, cell + vec2<i32>(0, 1));
    let bottom = mobile_ground_corner_rise(ground, cell + vec2<i32>(1, 1));
    let inside = clamp(point - vec2<f32>(cell), vec2<f32>(0.0), vec2<f32>(1.0));
    return mix(mix(top, right, inside.x), mix(left, bottom, inside.x), inside.y);
}

// How far along the segment from `start` by `span` the line leaves the cell whose corner is `corner`, grown by `grown`
// past its far edges: 1 at the segment's end.
fn mobile_ground_leaves(start: vec2<f32>, span: vec2<f32>, corner: vec2<f32>, grown: f32) -> vec2<f32> {
    let edge = select(corner - vec2<f32>(grown), corner + vec2<f32>(1.0 + grown), span > vec2<f32>(0.0));
    return select(vec2<f32>(1.0), (edge - start) / span, span != vec2<f32>(0.0));
}

// The line's rise over the base, in z, at `t` along the segment.
fn mobile_ground_line_rise(t: f32) -> f32 {
    return mix(MOBILE_GROUND_REACH_Z, MOBILE_GROUND_TIE_Z, clamp(t, 0.0, 1.0));
}

// Where the line of sight through `card_point`, of a mobile whose base is at world height `base_world_y` and whose
// priority z is `priority_z`, meets the ground `ground` around it: in x and z a point on the cell it meets it on (its
// centre, so the cell is never in doubt), in y the priority z the pixel takes there (mobile_ground_priority_z), w 0
// when the line runs too level to meet it near (sight_plane_hit).
fn mobile_ground_hit(card_point: vec3<f32>, base_world_y: f32, priority_z: f32, ground: MobileGroundHeader)
    -> vec4<f32> {
    let read = (ground.flags & MOBILE_GROUND_PRESENT) != 0u;
    let base_y = select(base_world_y, ground.base_z * HEIGHT_SCALE, read);
    let far = sight_plane_hit(card_point, base_y + MOBILE_GROUND_TIE_Z * HEIGHT_SCALE);
    if (far.w == 0.0 || !read) {
        return vec4<f32>(far.x, priority_z, far.z, far.w);
    }
    let near = sight_plane_hit(card_point, base_y + MOBILE_GROUND_REACH_Z * HEIGHT_SCALE);
    let start = near.xz;
    let span = far.xz - start;
    let overhang = select(0.0, MOBILE_GROUND_FLOOR_OVERHANG, (ground.flags & MOBILE_GROUND_FLOORS_OVERHANG) != 0u);
    var cell = vec2<i32>(floor(start));
    for (var crossed = 0; crossed < MOBILE_GROUND_MAX_CELLS; crossed += 1) {
        let corner = vec2<f32>(cell);
        let code = mobile_ground_code(ground, cell);
        let leaves = mobile_ground_leaves(start, span, corner, 0.0);
        let t = clamp(min(leaves.x, leaves.y), 0.0, 1.0);
        let land = code & MOBILE_GROUND_FIELD_MASK;
        let floors = (code >> MOBILE_GROUND_FLOOR_SHIFT) & MOBILE_GROUND_FIELD_MASK;
        var meets = land != MOBILE_GROUND_LAND_HIDDEN && mobile_ground_line_rise(t)
            <= mobile_ground_land_rise(ground, cell, start + span * t) + MOBILE_GROUND_TIE_Z;
        if (floors != 0u) {
            let past = mobile_ground_leaves(start, span, corner, overhang);
            meets = meets || mobile_ground_line_rise(min(past.x, past.y))
                <= f32(floors - 1u) + MOBILE_GROUND_TIE_Z;
        }
        if (meets) {
            return vec4<f32>(corner.x + 0.5, mobile_ground_priority_z(ground, cell, priority_z), corner.y + 0.5, 1.0);
        }
        if (t >= 1.0) {
            break;
        }
        let step = vec2<i32>(sign(span));
        cell += select(vec2<i32>(0), step, leaves <= vec2<f32>(t));
    }
    return vec4<f32>(far.x, mobile_ground_priority_z(ground, vec2<i32>(floor(far.xz)), priority_z), far.z, 1.0);
}

// Whether the pixel at `card_point` of a mobile under the ceiling `ceiling` is left out: above the ceiling's plane, its
// line of sight meets the plane on a cell where none of the ceiling is drawn, or past the cells read. None is without
// the clip (`dim` 0) or a ceiling, below the plane (the legs under a porch's roof), or when the line runs too level to
// meet the plane near (sight_plane_hit).
fn mobile_ceiling_clips(card_point: vec3<f32>, ceiling: MobileCeiling) -> bool {
    let plane_y = ceiling.z * HEIGHT_SCALE;
    if (ceiling.present == 0u || ceiling.dim == 0u || card_point.y <= plane_y) {
        return false;
    }
    let hit = sight_plane_hit(card_point, plane_y);
    if (hit.w == 0.0) {
        return false;
    }
    return mobile_window_code(ceiling.first_cell, ceiling.dim, vec2<i32>(floor(hit.xz)), ceiling.cells,
        MOBILE_CEILING_CELL_BITS, MOBILE_CEILING_CELLS_PER_WORD) == 0u;
}
