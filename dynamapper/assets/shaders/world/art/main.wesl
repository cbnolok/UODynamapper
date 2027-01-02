import package::shaders::world::art::picking::{pick_clip, pick_pass, pick_color};
import package::shaders::world::art::batch_mesh::art_batch_vertex;
import package::shaders::world::art::light_scene::{light_scene_drawn, light_scene_texel, light_scene_class,
    light_scene_height, light_scene_cell_rise, light_scene_cap_probe_v, light_scene_may_be_cap, light_scene_cap_texel,
    LIGHT_SCENE_MIN_ALPHA, LIGHT_SCENE_CAP_MIN_ALPHA, LIGHT_SCENE_CLASS_HEIGHT, LIGHT_SCENE_CLASS_WALL,
    LIGHT_SCENE_ANCHOR_OFFSET};
import bevy_pbr::render::{
    forward_io::Vertex,
    view_transformations,
    mesh_view_bindings::view,
    mesh_view_bindings::globals,
};
import package::shaders::world::effects::surface_effects::{apply_water_animation, water_flat_wrapped_lambert};
import package::shaders::postprocess::color_grading::{grade_color_vibrant};
import package::shaders::postprocess::global_lighting::{apply_global_lighting_rgb};
import package::shaders::postprocess::grunge::{apply_texture_visual_grunge, visual_grunge_uv};
import package::shaders::postprocess::kr_color_wash::apply_kr_color_wash;
import package::shaders::postprocess::tonemapping::{tonemap_with_curve};
import package::shaders::world::land::noise::noise_2d;
import package::shaders::world::pixel_art_filters::{pixel_art_atlas_nearest_uv, pixel_art_atlas_texel,
    pixel_art_box_applies};
import package::shaders::world::client_filter::{TEXTURE_FILTER_CLIENT_BILINEAR, client_sprite_mip_box};
import package::shaders::world::art::atlas_pages::{ArtPage, art_page, art_page_varying, art_page_sample,
    art_page_atlas_size, art_page_client_filtered, art_page_pixel_art_box};
import package::shaders::world::ec_item_quad::{ec_item_quad_world, EC_ITEM_QUAD_MARGIN_UV};
import package::shaders::world::ec_item_surface::{apply_ec_item_surface, ec_item_surface_record};
import package::shaders::world::ec_liquid::{ec_liquid_texture_uv, ec_liquid_world_uv};

import package::shaders::world::art::art_bindings::{
    SpriteInstance, SpriteParams, SceneUniform, LandEffectsUniform, GlobalLightingUniforms,
    art_atlas_sampler, art_atlas, art_atlas_enhanced, mobile_instances, sprite_params, scene, scene_frame,
    effects, global_light,
    hue_sampler, hue_texture, visual_grunge_texture, client_grunge_texture, client_grunge_sampler,
    grunge_field_texture, grunge_field_sampler,
    item_surface_atlas, item_surface_lookup, item_surface_sampler,
    sprite_hue_id, sprite_sort_bias_ordinal, sprite_depth_class, sprite_flat_quad, sprite_hue_flags,
    sprite_client_shadow_flags,
    INV_SQRT_2, BILLBOARD_RIGHT_XZ, FLAT_QUAD_FORWARD_XZ, HEIGHT_SCALE, DEPTH_CLASS_REGULAR,
    DEPTH_CLASS_FOLIAGE, DEPTH_CLASS_ROOF, PASS_MODE_OPAQUE,
    PASS_MODE_TRANSPARENT, PASS_MODE_SHADOW, PASS_MODE_CLIENT_SHADOW
};
import package::shaders::world::art::item_frames::{static_instance, STATIC_FLAG_PLAYS_FRAMES};
import package::shaders::world::art::client_shadow::{client_shadow_casts, client_shadow_world_offset,
    client_shadow_logical_offset, CLIENT_SHADOW_TIE_LEVEL_OFFSET};
import package::shaders::world::art::projected_shadow::{projected_shadow_casts, projected_shadow_step,
    projected_shadow_sun_share,
    wall_shadow_ground_box, wall_shadow_face_point, wall_shadow_card_corner};
import package::shaders::world::art::mobile_frames::{mobile_frames_blend, mobile_frames_tap,
    mobile_frames_client_filtered, mobile_frame_alone_tap, mobile_frame_alone_client_filtered, mobile_frames_cross_alpha,
    mobile_frames_bilinear_alpha, mobile_frames_wide_cross_alpha, mobile_frames_bilinear_wide_cross_alpha};
import package::shaders::world::art::mobile_sharpen::{mobile_sharpening_on, mobile_sharpening_strength, mobile_sharpen,
    mobile_sharpen_tap_offset, MOBILE_SHARPEN_WINDOW_TAPS, MOBILE_SHARPEN_CENTRE_TAP, MOBILE_SHARPEN_NORTH_TAP,
    MOBILE_SHARPEN_WEST_TAP, MOBILE_SHARPEN_EAST_TAP, MOBILE_SHARPEN_SOUTH_TAP};
import package::shaders::world::art::mobile_edges::{mobile_alpha_contrast_on, mobile_alpha_contrast, mobile_contour_on,
    mobile_contour, mobile_outline_on, mobile_outline, mobile_outline_wide, MOBILE_OUTLINE_WIDE_REACH};
import package::shaders::world::art::mobile_inner_edges::{MobileInnerLineSum, mobile_inner_edges_on, mobile_inner_edge,
    mobile_inner_contrast, mobile_inner_line, mobile_inner_line_shade, mobile_inner_line_offset, mobile_inner_line_step,
    mobile_inner_line_start, mobile_inner_line_add, mobile_inner_line_ruled_out, mobile_inner_line_is_near,
    MOBILE_INNER_LINE_TAPS};
import package::shaders::world::art::client_grunge::{client_grunges, client_grunge_fades, client_grunge_uv,
    apply_client_grunge};
import package::shaders::world::art::hue::{apply_static_hue, apply_ec_sprite_hue, HUE_WHOLE, STATIC_HUE_FLAG_APPLY,
    STATIC_HUE_FLAG_EC_SPRITE};
import package::shaders::world::art::grey_filter::{GreySprite, GreyedColor, greyed_client_filtered,
    greyed_pixel_art_box};
import package::shaders::world::art::shading::{apply_art_surface_shading, art_local_light_at_corner, STATIC_FLAG_FLAT_ART,
    static_takes_land_grade, art_sun_share,
    ART_FLAT_SHADING_UV};
import package::shaders::world::art::surface_blend::static_surface_coverage;
import package::shaders::world::ec_item_water::{ec_item_is_water, sample_ec_item_water};
import package::shaders::world::ec_liquid_camera::ec_liquid_camera_reflection_uv;
import package::shaders::world::ec_item_liquid::SHORELINE_FILTER_TAPS_PER_AXIS;
import package::shaders::world::art::depth::{sprite_priority_view_z, cell_priority_view_z, view_z_depth,
    cave_lifted_view_z, cave_outside_rgb, wall_cap_may_move, wall_cap_may_come_nearer, wall_cap_row_shift,
    wall_cap_priority_z, WALL_CAP_TIE_LEVEL, mobile_fragment_view_z, clip_with_depth_bound, NEAREST_DEPTH,
    perspective_view, isometric_view, upright_depth_anchor};
import package::shaders::world::art::mobile_ground::mobile_ground_hit;
import package::shaders::world::projection::camera_relative_world_to_clip;
import package::shaders::world::srgb::decode_srgb;
import package::shaders::world::art::art_stats::{art_stats, art_stats_cutout, art_stats_dot_card, art_level_color,
    art_levels_color, art_grey_mask, art_grey_mask_texel, ArtGreyMask, ART_STATS_NONE, ART_FIRST_LEVEL, ART_LAST_LEVEL};

// What the fragment shader takes from the vertex. The rest of the instance (its colour, page, depth class and wetness)
// it reads from the instance itself, which it loads anyway: handed on, they cost the vertex stage two more attribute
// slots, which far zooms pay in full (docs/agent_notes/gpu_frame_profile.md, item 3).
struct ArtVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    // The depth of the instance's logical point (art/depth.wesl). A projected shadow's fragments, a wall's moved cap and
    // a mobile's pixels take their own (`shade_fragment`). Handed on, it shares the instance index's flat slot;
    // computed again in the fragment, it would cost the pixel shader registers.
    @location(1) @interpolate(flat) depth: f32,
    @location(2) world_pos: vec3<f32>,
    @location(3) @interpolate(flat) instance_index: u32,
    @location(4) reflection_uv: vec2<f32>,
    // The KR client's grunge UV (client_grunge.wesl); used only while Client Grunge is on and the static is grunged.
    @location(5) client_grunge_uv: vec2<f32>,
    // The static local light, interpolated between the quad's corners (`art_local_light_at_corner`).
    @location(6) local_light_rgba: vec4<f32>,
    // A projected shadow's point on the ground: its cell decides its depth (`shade_fragment`).
    @location(7) shadow_ground_xz: vec2<f32>,
}

struct ArtFragmentOutput {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
}

// A projected shadow lies half a priority z under the base it is cast from: in front of the land (z - 2) and the
// Background floors (z - 1) there, behind the statics standing at that base (z and up).
const PROJECTED_SHADOW_PRIORITY_Z_OFFSET: f32 = -0.5;
// A projected shadow lies this far above its caster's base, over the land there.
const PROJECTED_SHADOW_GROUND_LIFT: f32 = 0.012;
// static_batches.rs: an opaque Classic water diamond keeps the sea's sampling.
const STATIC_FLAG_CC_WATER_FILL: u32 = 1u << 26u;
// The ground surface blend (static_batches.rs `is_wet_flags`, bit 1).
const STATIC_FLAG_GROUND_BLEND: u32 = 1u << 1u;
// The alpha from which an instance counts as opaque: one under it draws all its texels in the transparent pass.
const OPAQUE_INSTANCE_MIN_ALPHA: f32 = 0.9999;
// The widest coverage fade of an Enhanced-art surface at its camera quad's boundary, in screen pixels.
const EC_SURFACE_EDGE_FADE_PIXELS: f32 = 1.5;
// The zoom (scene_frame.render_zoom, larger is farther out; in the default view, the art's pixels a screen pixel
// spans) from which an upright art's colour is its levels' (art/art_stats.wesl), at the level log2(render_zoom), whose
// texels span about a screen pixel each.
const ART_LEVELS_START_ZOOM: f32 = 4.0;

// The anchor the active camera orders `inst` at (art/depth.wesl).
fn sprite_depth_anchor(inst: SpriteInstance) -> vec2<f32> {
    return upright_depth_anchor(vec2<f32>(inst.tile_x, inst.tile_y), view.world_from_view[2].xyz);
}

// The view z of an upright sprite's logical point: its anchor at its priority z and tie level (art/depth.wesl).
fn sprite_logical_view_z(inst: SpriteInstance) -> f32 {
    return sprite_priority_view_z(sprite_depth_anchor(inst), inst.priority_z_units,
        f32(sprite_sort_bias_ordinal(inst)));
}

// The client shadow's: its caster's anchor, moved with a wall's shift, one tie level behind the caster
// (client_shadow.wesl).
fn client_shadow_logical_view_z(inst: SpriteInstance) -> f32 {
    let anchor = sprite_depth_anchor(inst) + client_shadow_logical_offset(inst).xz;
    return sprite_priority_view_z(anchor, inst.priority_z_units,
        f32(sprite_sort_bias_ordinal(inst)) - CLIENT_SHADOW_TIE_LEVEL_OFFSET);
}

// Whether `inst` is a radar dot (dot mode's untextured instances, art/art_stats.wesl).
fn radar_dot(inst: SpriteInstance) -> bool {
    return sprite_params.render_mode == 1u && all(inst.uv_max == vec2<f32>(0.0));
}

// The upright card of `inst`, as (min, max): its art's, or for a radar dot of an art the part of it the art's opaque
// texels fill (art/art_stats.wesl). A roof's dot keeps its art's whole opaque box: shrunk, the dots of a roof's tiles
// no longer met and showed what lies under the roof through slits.
fn upright_card(inst: SpriteInstance) -> vec4<f32> {
    if (radar_dot(inst) && inst.art_stats != ART_STATS_NONE) {
        return art_stats_dot_card(art_stats(inst.art_stats), inst.local_min, inst.local_max,
            sprite_depth_class(inst) == DEPTH_CLASS_ROOF);
    }
    return vec4<f32>(inst.local_min, inst.local_max);
}

// Whether the opaque pass draws all there is of `inst`, so that the transparent pass, which draws the same instances
// again for the texels under the cutoff, has none of it to draw: an upright opaque card of a cutout art
// (art/art_stats.wesl) read by its nearest texels. The client's filter makes texels under the cutoff at any edge.
fn opaque_pass_draws_all(inst: SpriteInstance) -> bool {
    return sprite_flat_quad(inst) == 0u && inst.art_stats != ART_STATS_NONE
        && inst.color_rgba.a >= OPAQUE_INSTANCE_MIN_ALPHA
        && (inst.is_wet_flags & STATIC_FLAG_GROUND_BLEND) == 0u
        && effects.art_texture_filter != TEXTURE_FILTER_CLIENT_BILINEAR && art_stats_cutout(inst.art_stats);
}

// Every corner of a card not drawn lands on this one clip point: zero-area triangles draw nothing.
const CULLED_POSITION: vec4<f32> = vec4<f32>(0.0, 0.0, 0.0, 1.0);

// Whether the projected shadow of `inst` is a wall's (art/projected_shadow.wesl): a billboard of the light scene's
// wall class, which stands on its cell's south and east edges.
fn projected_shadow_is_wall(inst: SpriteInstance) -> bool {
    return sprite_flat_quad(inst) == 0u && light_scene_class(inst.is_wet_flags, false) == LIGHT_SCENE_CLASS_WALL;
}

// The corner of the wall's cell, from the statics' anchor (light_scene.wesl).
fn projected_shadow_wall_cell(inst: SpriteInstance) -> vec2<f32> {
    return round(inst.client_grunge_anchor - LIGHT_SCENE_ANCHOR_OFFSET);
}

// The height of the wall's faces in world units: its tiledata height, or its art's top where it has none.
fn projected_shadow_wall_height(inst: SpriteInstance) -> f32 {
    let tiledata_height = light_scene_height(inst.is_wet_flags);
    if (tiledata_height > 0) {
        return f32(tiledata_height) * HEIGHT_SCALE;
    }
    return max(inst.world_y + inst.local_max.y - inst.base_world_y, 0.0);
}

// An EC camera quad (flat_quad 3) takes UOSA 0x45a080's screen quad, with its overlap margin, only in the
// orthographic default isometric view; perspective and rotated views keep the horizontal cell.
fn ec_camera_quad_geometry(flat_quad: u32) -> bool {
    return flat_quad == 3u && !perspective_view() && isometric_view();
}

@vertex
fn vertex(vertex: Vertex, @builtin(vertex_index) vertex_index: u32) -> ArtVertexOutput {
    let batch_vertex = art_batch_vertex(vertex.instance_index, vertex_index);
    let instance_index = batch_vertex.instance_index;
    @if(!MOBILE_FRAMES)
    let inst = static_instance(instance_index);
    @if(MOBILE_FRAMES)
    let inst = mobile_instances[instance_index].sprite;

    let corner = batch_vertex.corner;
    var world_pos: vec3<f32>;
    var local_world_pos: vec3<f32>;
    if (sprite_flat_quad(inst) >= 2u) {
        // Tileart-owned EC material images share the sprite atlas, but cover
        // an axis-aligned world cell just like terrain-owned ground materials.
        let local = mix(inst.local_min, inst.local_max, corner);
        local_world_pos = vec3<f32>(local.x, 0.0, local.y);
        world_pos = vec3<f32>(inst.world_x + local.x, inst.world_y, inst.world_z + local.y);
    } else if (sprite_flat_quad(inst) == 1u) {
        // CC surface-like statics (shoreline water) lie flat in the XZ plane instead of
        // standing up as a camera-facing card. Unlike the EC ground-quad path (plain square
        // texmap on an axis-aligned cell), the CC sprite already has the isometric diamond
        // baked into its pixels, so we lay it out on the diagonal screen-aligned basis
        // (BILLBOARD_RIGHT_XZ = on-screen horizontal, FLAT_QUAD_FORWARD_XZ = on-screen
        // vertical/depth). With the centered, pixel-sized bounds from
        // resolve_cc_surface_like_flat_quad_bounds, the sprite's diamond vertices land on the
        // cell corners so the water seams with the terrain beneath it.
        let local = mix(inst.local_min, inst.local_max, corner);
        local_world_pos = vec3<f32>(local.x * BILLBOARD_RIGHT_XZ.x + local.y * FLAT_QUAD_FORWARD_XZ.x, 0.0,
            local.x * BILLBOARD_RIGHT_XZ.y + local.y * FLAT_QUAD_FORWARD_XZ.y);
        world_pos = vec3<f32>(
            inst.world_x + local.x * BILLBOARD_RIGHT_XZ.x + local.y * FLAT_QUAD_FORWARD_XZ.x,
            inst.world_y,
            inst.world_z + local.x * BILLBOARD_RIGHT_XZ.y + local.y * FLAT_QUAD_FORWARD_XZ.y,
        );
    } else {
        let card = upright_card(inst);
        let local = mix(card.xy, card.zw, vec2<f32>(corner.x, 1.0 - corner.y));
        local_world_pos = vec3<f32>(local.x * BILLBOARD_RIGHT_XZ.x, local.y, local.x * BILLBOARD_RIGHT_XZ.y);
        world_pos = vec3<f32>(
            inst.world_x + local.x * BILLBOARD_RIGHT_XZ.x,
            inst.world_y + local.y,
            inst.world_z + local.x * BILLBOARD_RIGHT_XZ.y,
        );
    }
    var projected_world_pos = world_pos;
    var projected_local_pos = local_world_pos;
    if (ec_camera_quad_geometry(sprite_flat_quad(inst))) {
        let pixel_aspect = (view.clip_from_view[0][0] * view.viewport.z)
            / (view.clip_from_view[1][1] * view.viewport.w);
        projected_local_pos = ec_item_quad_world(vec3<f32>(0.0), corner,
            view.world_from_view[0].xyz, view.world_from_view[1].xyz, pixel_aspect);
        projected_world_pos = ec_item_quad_world(vec3<f32>(inst.world_x, inst.world_y, inst.world_z),
            corner, view.world_from_view[0].xyz, view.world_from_view[1].xyz, pixel_aspect);
    }
    if (sprite_params.pass_mode == PASS_MODE_SHADOW) {
        let shadow_step = projected_shadow_step(scene.light_direction, effects.art_projected_shadow_length);
        if (projected_shadow_is_wall(inst)) {
            // The ground the wall's faces may cast on; the fragment finds the face point over each ground point.
            let ground_box = wall_shadow_ground_box(projected_shadow_wall_cell(inst),
                projected_shadow_wall_height(inst), shadow_step);
            let ground = mix(ground_box.xy, ground_box.zw, corner);
            projected_world_pos = vec3<f32>(ground.x, inst.base_world_y + PROJECTED_SHADOW_GROUND_LIFT, ground.y);
            projected_local_pos = projected_world_pos - vec3<f32>(inst.world_x, inst.world_y, inst.world_z);
        } else {
            // The card laid on the ground, each point leaning by its height above the base.
            let caster_height = max(world_pos.y - inst.base_world_y, 0.0);
            var profile_length = 1.0;
            if (sprite_depth_class(inst) == DEPTH_CLASS_FOLIAGE) {
                profile_length = 1.18;
            }
            let shadow_offset = shadow_step * caster_height * profile_length;
            projected_world_pos = vec3<f32>(
                world_pos.x + shadow_offset.x,
                inst.base_world_y + PROJECTED_SHADOW_GROUND_LIFT,
                world_pos.z + shadow_offset.y,
            );
            projected_local_pos = vec3<f32>(local_world_pos.x + shadow_offset.x,
                projected_world_pos.y - inst.world_y, local_world_pos.z + shadow_offset.y);
        }
    }
    var out: ArtVertexOutput;
    out.local_light_rgba = art_local_light_at_corner(inst.local_light_corners, corner);
    out.client_grunge_uv = vec2<f32>(0.0);
    if (effects.enable_client_grunge == 1u && client_grunges(inst.is_wet_flags)) {
        let grunge_anchor = vec3<f32>(inst.client_grunge_anchor.x, inst.base_world_y, inst.client_grunge_anchor.y);
        out.client_grunge_uv = client_grunge_uv(grunge_anchor,
            (vec3<f32>(inst.world_x, inst.world_y, inst.world_z) - grunge_anchor) + projected_local_pos);
    }
    if (sprite_params.pass_mode == PASS_MODE_CLIENT_SHADOW) {
        projected_local_pos = client_shadow_world_offset(inst, corner);
    }
    out.position = camera_relative_world_to_clip(vec3<f32>(inst.world_x, inst.world_y, inst.world_z), projected_local_pos);
    if ((sprite_params.pass_mode == PASS_MODE_CLIENT_SHADOW && !client_shadow_casts(inst))
        || (sprite_params.pass_mode == PASS_MODE_SHADOW && !projected_shadow_casts(sprite_depth_class(inst),
            sprite_flat_quad(inst), sprite_client_shadow_flags(inst)))) {
        out.position = CULLED_POSITION;
    }
    // Picking (gpu_picking.rs) and the light scene (light_scene.rs) draw the opaque texels too from the transparent
    // pass's batches, with its material.
    @if(!STATIC_PICK && !LIGHT_SCENE) {
        if (sprite_params.pass_mode == PASS_MODE_TRANSPARENT && opaque_pass_draws_all(inst)) {
            out.position = CULLED_POSITION;
        }
    }
    out.uv = mix(inst.uv_min, inst.uv_max, corner);
    if (radar_dot(inst) && inst.art_stats != ART_STATS_NONE) {
        // A radar dot of an art reads its art's levels over the art's opaque box, in the sprite's 0..1 coordinates
        // (`shade_fragment`).
        let stats = art_stats(inst.art_stats);
        out.uv = mix(stats.box_min, stats.box_max, corner);
    }
    out.shadow_ground_xz = vec2<f32>(0.0);
    var logical_view_z = 0.0;
    if (sprite_params.pass_mode == PASS_MODE_SHADOW) {
        // The fragment takes the depth of the cell it falls on (`shade_fragment`).
        out.shadow_ground_xz = projected_world_pos.xz;
    } else if (sprite_params.pass_mode == PASS_MODE_CLIENT_SHADOW) {
        logical_view_z = client_shadow_logical_view_z(inst);
    } else {
        // An upright card at its anchor; a flat quad (CC water and dry ground diamonds, flat_quad 1; EC item surfaces,
        // 2) at its cell's anchor, which the instance carries, at tie level 0, as the land under it.
        logical_view_z = sprite_logical_view_z(inst);
    }
    // A cave drawn over the map shows in front of the land around it, its shadows with it.
    out.depth = view_z_depth(cave_lifted_view_z(logical_view_z, inst.is_wet_flags, scene.cave_lift_z),
        scene_frame.perspective_depth);
    @if(!MOBILE_FRAMES && !STATIC_PICK && !LIGHT_SCENE) {
        let own_depths = sprite_params.pass_mode == PASS_MODE_SHADOW || wall_cap_may_come_nearer(inst.is_wet_flags);
        out.position = clip_with_depth_bound(out.position, select(out.depth, NEAREST_DEPTH, own_depths));
    }
    out.world_pos = world_pos;
    out.instance_index = instance_index;
    out.reflection_uv = vec2<f32>(0.0);
    if (sprite_flat_quad(inst) >= 2u && (inst.is_wet_flags & 1u) != 0u) {
        // Fixed-function reflection is generated at vertices. Ordinary sprites
        // and Classic flat art do not need this additional coordinate work.
        out.reflection_uv = ec_liquid_camera_reflection_uv(projected_world_pos, scene.ec_reflection_camera_distance, scene_frame.render_zoom);
    }
    @if(STATIC_PICK)
    out.position = pick_clip(out.position);
    return out;
}

// One tap of the sprite's page, from its atlas (art/atlas_pages.wesl). A mobile's two frames, blended while they
// crossfade (art/mobile_frames.wesl), lie in one of the mobiles' frame atlases: the RGBA8 one bound as the first atlas,
// the BC7 one as the Enhanced (draw.rs). A mobile's frame takes its filter's alpha contrast, and on a card padded for
// an outline reads transparent outside the frame (art/mobile_edges.wesl).
fn sprite_page_tap(page: ArtPage, uv: vec2<f32>, instance_index: u32) -> vec4<f32> {
    @if(MOBILE_FRAMES) {
        let crossfade = mobile_instances[instance_index].crossfade;
        let frame_filter = mobile_instances[instance_index].frame_filter;
        if (mobile_frames_blend(crossfade)) {
            if (page.enhanced) {
                return mobile_frames_tap(art_atlas_enhanced, art_atlas_sampler, page.layer, uv, crossfade, frame_filter);
            }
            return mobile_frames_tap(art_atlas, art_atlas_sampler, page.layer, uv, crossfade, frame_filter);
        }
        if (frame_filter.padding_texels != 0u) {
            if (page.enhanced) {
                return mobile_frame_alone_tap(art_atlas_enhanced, art_atlas_sampler, page.layer, uv, crossfade,
                    frame_filter);
            }
            return mobile_frame_alone_tap(art_atlas, art_atlas_sampler, page.layer, uv, crossfade, frame_filter);
        }
        if (mobile_alpha_contrast_on(frame_filter)) {
            return mobile_alpha_contrast(art_page_sample(art_atlas, art_atlas_enhanced, art_atlas_sampler, page, uv),
                frame_filter);
        }
    }
    return art_page_sample(art_atlas, art_atlas_enhanced, art_atlas_sampler, page, uv);
}

// The client's filter on the sprite's rectangle of its page (art/atlas_pages.wesl). A mobile's two frames on its
// card, as sprite_page_tap.
fn sprite_page_client_filtered(page: ArtPage, uv: vec2<f32>, uv_min: vec2<f32>, uv_max: vec2<f32>, wrap: bool,
    uv_dx: vec2<f32>, uv_dy: vec2<f32>, client_view_scale: f32, instance_index: u32) -> vec4<f32> {
    @if(MOBILE_FRAMES) {
        let crossfade = mobile_instances[instance_index].crossfade;
        let frame_filter = mobile_instances[instance_index].frame_filter;
        if (mobile_frames_blend(crossfade)) {
            if (page.enhanced) {
                return mobile_frames_client_filtered(art_atlas_enhanced, page.layer, uv, uv_min, uv_max, crossfade,
                    uv_dx, uv_dy, client_view_scale, frame_filter);
            }
            return mobile_frames_client_filtered(art_atlas, page.layer, uv, uv_min, uv_max, crossfade, uv_dx, uv_dy,
                client_view_scale, frame_filter);
        }
        if (frame_filter.padding_texels != 0u) {
            if (page.enhanced) {
                return mobile_frame_alone_client_filtered(art_atlas_enhanced, page.layer, uv, uv_min, uv_max,
                    crossfade, uv_dx, uv_dy, client_view_scale, frame_filter);
            }
            return mobile_frame_alone_client_filtered(art_atlas, page.layer, uv, uv_min, uv_max, crossfade, uv_dx,
                uv_dy, client_view_scale, frame_filter);
        }
        if (mobile_alpha_contrast_on(frame_filter)) {
            return mobile_alpha_contrast(art_page_client_filtered(art_atlas, art_atlas_enhanced, page, uv, uv_min,
                uv_max, wrap, uv_dx, uv_dy, client_view_scale), frame_filter);
        }
    }
    return art_page_client_filtered(art_atlas, art_atlas_enhanced, page, uv, uv_min, uv_max, wrap, uv_dx, uv_dy,
        client_view_scale);
}

// The grey mask of the static `inst` where its hue takes the grey of its colour alone (art/hue.wesl apply_static_hue):
// that of a hued sprite with one (art/art_stats.wesl), else none.
fn static_hue_mask(inst: SpriteInstance) -> ArtGreyMask {
    if (sprite_params.hue_enabled == 0u || sprite_hue_id(inst) == 0u || inst.art_stats == ART_STATS_NONE) {
        return ArtGreyMask();
    }
    return art_grey_mask(inst.art_stats);
}

// The sprite's alpha around `uv` for a projected shadow, blurred over `radius` (in atlas uv) within its rectangle.
fn projected_shadow_coverage(page: ArtPage, uv: vec2<f32>, uv_min: vec2<f32>, uv_max: vec2<f32>, radius: vec2<f32>,
    instance_index: u32) -> f32 {
    let alpha_center = clamp(uv, uv_min, uv_max);
    let alpha_x0 = clamp(uv + vec2<f32>(radius.x, 0.0), uv_min, uv_max);
    let alpha_x1 = clamp(uv - vec2<f32>(radius.x, 0.0), uv_min, uv_max);
    let alpha_y0 = clamp(uv + vec2<f32>(0.0, radius.y), uv_min, uv_max);
    let alpha_y1 = clamp(uv - vec2<f32>(0.0, radius.y), uv_min, uv_max);
    let alpha_d0 = clamp(uv + radius, uv_min, uv_max);
    let alpha_d1 = clamp(uv - radius, uv_min, uv_max);
    let alpha_d2 = clamp(uv + vec2<f32>(radius.x, -radius.y), uv_min, uv_max);
    let alpha_d3 = clamp(uv + vec2<f32>(-radius.x, radius.y), uv_min, uv_max);
    return
        sprite_page_tap(page, alpha_center, instance_index).a * 0.28 +
        (
            sprite_page_tap(page, alpha_x0, instance_index).a +
            sprite_page_tap(page, alpha_x1, instance_index).a +
            sprite_page_tap(page, alpha_y0, instance_index).a +
            sprite_page_tap(page, alpha_y1, instance_index).a
        ) * 0.11 +
        (
            sprite_page_tap(page, alpha_d0, instance_index).a +
            sprite_page_tap(page, alpha_d1, instance_index).a +
            sprite_page_tap(page, alpha_d2, instance_index).a +
            sprite_page_tap(page, alpha_d3, instance_index).a
        ) * 0.08;
}

// A mobile's tap `tap` of the 3x3 window around `uv` (art/mobile_sharpen.wesl), a texel of the page from the
// fragment's, taken as the fragment took its colour: the client's filter, or the nearest texel of the card, both
// inside the card's span `uv_min`..`uv_max` and, while two frames blend, each frame's own rectangle.
fn mobile_window_tap(tap: u32, page: ArtPage, uv: vec2<f32>, uv_min: vec2<f32>, uv_max: vec2<f32>, uv_dx: vec2<f32>,
    uv_dy: vec2<f32>, atlas_size: vec2<f32>, instance_index: u32) -> vec4<f32> {
    return mobile_offset_tap(mobile_sharpen_tap_offset(tap), page, uv, uv_min, uv_max, uv_dx, uv_dy, atlas_size,
        instance_index);
}

// A mobile's tap `offset` texels of the page from the fragment's at `uv`, as mobile_window_tap takes the window's.
fn mobile_offset_tap(offset: vec2<f32>, page: ArtPage, uv: vec2<f32>, uv_min: vec2<f32>, uv_max: vec2<f32>,
    uv_dx: vec2<f32>, uv_dy: vec2<f32>, atlas_size: vec2<f32>, instance_index: u32) -> vec4<f32> {
    let tap_uv = uv + offset / atlas_size;
    if (effects.art_texture_filter == TEXTURE_FILTER_CLIENT_BILINEAR) {
        return sprite_page_client_filtered(page, tap_uv, uv_min, uv_max, false, uv_dx, uv_dy,
            scene_frame.client_view_scale, instance_index);
    }
    return sprite_page_tap(page, pixel_art_atlas_nearest_uv(tap_uv, uv_min, uv_max, atlas_size), instance_index);
}

// The window around a mobile's colour `centre` at `uv`, its other taps by mobile_window_tap.
fn mobile_window(centre: vec4<f32>, page: ArtPage, uv: vec2<f32>, uv_min: vec2<f32>, uv_max: vec2<f32>,
    uv_dx: vec2<f32>, uv_dy: vec2<f32>, atlas_size: vec2<f32>, instance_index: u32)
    -> array<vec4<f32>, MOBILE_SHARPEN_WINDOW_TAPS> {
    var window: array<vec4<f32>, MOBILE_SHARPEN_WINDOW_TAPS>;
    for (var tap = 0u; tap < MOBILE_SHARPEN_WINDOW_TAPS; tap++) {
        if (tap == MOBILE_SHARPEN_CENTRE_TAP) {
            window[tap] = centre;
        } else {
            window[tap] = mobile_window_tap(tap, page, uv, uv_min, uv_max, uv_dx, uv_dy, atlas_size, instance_index);
        }
    }
    return window;
}

// A mobile's texel `offset` texels of the page from the fragment's at `uv`, by the nearest texel whatever the texture
// filter: the interior line's taps beyond the sharpening window. The client's filter would only soften the edges the
// line looks for, and read in the line's loops it costs every art draw occupancy, lines or not (RADV, 2026-11-28: 168
// VGPRs to 256, six waves a SIMD to four).
fn mobile_inner_line_tap(offset: vec2<f32>, page: ArtPage, uv: vec2<f32>, uv_min: vec2<f32>, uv_max: vec2<f32>,
    atlas_size: vec2<f32>, instance_index: u32) -> vec4<f32> {
    return sprite_page_tap(page, pixel_art_atlas_nearest_uv(uv + offset / atlas_size, uv_min, uv_max, atlas_size),
        instance_index);
}

// The interior edges' window through `uv` (art/mobile_inner_edges.wesl), read tap by tap into its sum: the near taps
// first, from the sharpening window `window` at a step of one texel, and the others only when the near ones leave an
// edge possible, so that a sum ruled out holds the near taps alone.
fn mobile_inner_window(window: array<vec4<f32>, MOBILE_SHARPEN_WINDOW_TAPS>, page: ArtPage, uv: vec2<f32>,
    uv_min: vec2<f32>, uv_max: vec2<f32>, atlas_size: vec2<f32>, instance_index: u32) -> MobileInnerLineSum {
    var near = window;
    let frame_filter = mobile_instances[instance_index].frame_filter;
    let step = mobile_inner_line_step(frame_filter);
    var sum = mobile_inner_line_start();
    for (var tap = 0u; tap < MOBILE_SHARPEN_WINDOW_TAPS; tap++) {
        let offset = mobile_sharpen_tap_offset(tap);
        var texel = near[tap];
        if (step > 1u) {
            texel = mobile_inner_line_tap(offset * f32(step), page, uv, uv_min, uv_max, atlas_size, instance_index);
        }
        sum = mobile_inner_line_add(sum, vec2<i32>(offset), texel);
    }
    if (mobile_inner_line_ruled_out(sum, frame_filter)) {
        return sum;
    }
    for (var tap = 0u; tap < MOBILE_INNER_LINE_TAPS; tap++) {
        let offset = mobile_inner_line_offset(tap);
        if (mobile_inner_line_is_near(offset)) {
            continue;
        }
        sum = mobile_inner_line_add(sum, offset, mobile_inner_line_tap(vec2<f32>(offset * i32(step)), page, uv, uv_min,
            uv_max, atlas_size, instance_index));
        if (sum.rim) {
            return sum;
        }
    }
    return sum;
}

// Alpha `alpha` of the window's tap `tap` around `uv`, or 0 when the tap lies outside the card `uv_min`..`uv_max`
// (where the clamped tap reads the card's own edge): a silhouette cut by the card's edge has an edge there.
fn mobile_card_alpha(alpha: f32, tap: u32, uv: vec2<f32>, uv_min: vec2<f32>, uv_max: vec2<f32>,
    atlas_size: vec2<f32>) -> f32 {
    let tap_uv = uv + mobile_sharpen_tap_offset(tap) / atlas_size;
    return select(0.0, alpha, all(tap_uv >= uv_min) && all(tap_uv < uv_max));
}

// The cross around `uv` (north, west, east, south), in the window's order.
const MOBILE_CROSS_TAPS = array<u32, 4>(MOBILE_SHARPEN_NORTH_TAP, MOBILE_SHARPEN_WEST_TAP, MOBILE_SHARPEN_EAST_TAP,
    MOBILE_SHARPEN_SOUTH_TAP);
// Each side of the cross's component in its alphas.
const MOBILE_CROSS_SIDES = vec4<u32>(0u, 1u, 2u, 3u);

// The alphas of the cross around `uv` out of `window`, by mobile_card_alpha: the contour's.
fn mobile_cross_alpha(window: array<vec4<f32>, MOBILE_SHARPEN_WINDOW_TAPS>, uv: vec2<f32>, uv_min: vec2<f32>,
    uv_max: vec2<f32>, atlas_size: vec2<f32>) -> vec4<f32> {
    var taps = window;
    var alpha = vec4<f32>(0.0);
    for (var side = 0u; side < 4u; side++) {
        let tap = MOBILE_CROSS_TAPS[side];
        alpha[side] = mobile_card_alpha(taps[tap].a, tap, uv, uv_min, uv_max, atlas_size);
    }
    return alpha;
}

// The alphas of the cross around `uv` tapped alone, as mobile_window_tap: the outline's under the client's emulated
// mip box. A wide outline (art/mobile_edges.wesl) takes each arm's highest of its taps one and two texels away.
fn mobile_cross_alpha_taps(page: ArtPage, uv: vec2<f32>, uv_min: vec2<f32>, uv_max: vec2<f32>, uv_dx: vec2<f32>,
    uv_dy: vec2<f32>, atlas_size: vec2<f32>, instance_index: u32) -> vec4<f32> {
    let wide = mobile_outline_wide(mobile_instances[instance_index].frame_filter);
    var alpha = vec4<f32>(0.0);
    for (var side = 0u; side < 4u; side++) {
        let tap = MOBILE_CROSS_TAPS[side];
        var side_alpha = mobile_card_alpha(mobile_window_tap(tap, page, uv, uv_min, uv_max, uv_dx, uv_dy, atlas_size,
            instance_index).a, tap, uv, uv_min, uv_max, atlas_size);
        if (wide) {
            side_alpha = max(side_alpha, mobile_far_cross_alpha(tap, page, uv, uv_min, uv_max, uv_dx, uv_dy,
                atlas_size, instance_index));
        }
        // Selected rather than written at a computed index: FXC (Direct3D 12's compiler before DXC) unrolled a loop
        // that writes a vector's component at a computed index, and could not unroll this one.
        alpha = select(alpha, vec4<f32>(side_alpha), vec4<u32>(side) == MOBILE_CROSS_SIDES);
    }
    return alpha;
}

// The alpha of the cross's tap `tap` taken `MOBILE_OUTLINE_WIDE_REACH` texels from `uv` instead of one, as
// mobile_window_tap and mobile_card_alpha take it: a wide outline's far tap under the client's emulated mip box.
fn mobile_far_cross_alpha(tap: u32, page: ArtPage, uv: vec2<f32>, uv_min: vec2<f32>, uv_max: vec2<f32>,
    uv_dx: vec2<f32>, uv_dy: vec2<f32>, atlas_size: vec2<f32>, instance_index: u32) -> f32 {
    let tap_uv = uv + mobile_sharpen_tap_offset(tap) * f32(MOBILE_OUTLINE_WIDE_REACH) / atlas_size;
    if (any(tap_uv < uv_min) || any(tap_uv >= uv_max)) {
        return 0.0;
    }
    if (effects.art_texture_filter == TEXTURE_FILTER_CLIENT_BILINEAR) {
        return sprite_page_client_filtered(page, tap_uv, uv_min, uv_max, false, uv_dx, uv_dy,
            scene_frame.client_view_scale, instance_index).a;
    }
    return sprite_page_tap(page, pixel_art_atlas_nearest_uv(tap_uv, uv_min, uv_max, atlas_size), instance_index).a;
}

// The alphas of the client filter's cross around `uv` on page `atlas`, one bilinear tap each, as mobile_window_tap
// and mobile_card_alpha take them on a card padded for an outline (where a tap outside the card reads its transparent
// edge texels); for a wide outline (art/mobile_edges.wesl) each arm's highest of its taps one and two texels away.
fn mobile_cross_alpha_bilinear(atlas: texture_2d_array<f32>, layer: i32, uv: vec2<f32>, uv_min: vec2<f32>,
    atlas_size: vec2<f32>, instance_index: u32) -> vec4<f32> {
    let crossfade = mobile_instances[instance_index].crossfade;
    let frame_filter = mobile_instances[instance_index].frame_filter;
    if (mobile_outline_wide(frame_filter)) {
        return mobile_frames_bilinear_wide_cross_alpha(atlas, art_atlas_sampler, layer, uv, uv_min, crossfade,
            frame_filter);
    }
    var alpha = vec4<f32>(0.0);
    for (var side = 0u; side < 4u; side++) {
        let tap_uv = uv + mobile_sharpen_tap_offset(MOBILE_CROSS_TAPS[side]) / atlas_size;
        alpha[side] = mobile_frames_bilinear_alpha(atlas, art_atlas_sampler, layer, tap_uv, uv_min, crossfade,
            frame_filter);
    }
    return alpha;
}

// The alphas of the cross around `uv` (north, west, east, south) for the outline, before the alpha test, as
// mobile_window_tap and mobile_card_alpha take them on the outlined card, padded by a texel beyond its frames so that
// every tap outside them reads transparent: gathers of the frames' alpha (art/mobile_frames.wesl), two for the nearest
// texels and one for each tap of the client's filter, instead of four taps through the whole of the frames' sampling;
// under the client's emulated mip box (zoomed out past the client's view) the taps of mobile_cross_alpha_taps. A wide
// outline (two texels, on an upscaled frame by the outline width setting) takes each arm's highest of its taps one
// and two texels away, on a card padded by two: four gathers for the nearest texels, five for the client's filter.
fn mobile_outline_cross_alpha(page: ArtPage, uv: vec2<f32>, uv_min: vec2<f32>, uv_max: vec2<f32>, uv_dx: vec2<f32>,
    uv_dy: vec2<f32>, atlas_size: vec2<f32>, instance_index: u32) -> vec4<f32> {
    if (effects.art_texture_filter == TEXTURE_FILTER_CLIENT_BILINEAR) {
        if (client_sprite_mip_box(uv_dx * atlas_size, uv_dy * atlas_size, scene_frame.client_view_scale).enabled) {
            return mobile_cross_alpha_taps(page, uv, uv_min, uv_max, uv_dx, uv_dy, atlas_size, instance_index);
        }
        if (page.enhanced) {
            return mobile_cross_alpha_bilinear(art_atlas_enhanced, page.layer, uv, uv_min, atlas_size, instance_index);
        }
        return mobile_cross_alpha_bilinear(art_atlas, page.layer, uv, uv_min, atlas_size, instance_index);
    }
    let crossfade = mobile_instances[instance_index].crossfade;
    let frame_filter = mobile_instances[instance_index].frame_filter;
    let texel = vec2<i32>(pixel_art_atlas_texel(uv, atlas_size));
    if (mobile_outline_wide(frame_filter)) {
        if (page.enhanced) {
            return mobile_frames_wide_cross_alpha(art_atlas_enhanced, art_atlas_sampler, page.layer, texel, crossfade,
                frame_filter);
        }
        return mobile_frames_wide_cross_alpha(art_atlas, art_atlas_sampler, page.layer, texel, crossfade,
            frame_filter);
    }
    if (page.enhanced) {
        return mobile_frames_cross_alpha(art_atlas_enhanced, art_atlas_sampler, page.layer, texel, crossfade,
            frame_filter);
    }
    return mobile_frames_cross_alpha(art_atlas, art_atlas_sampler, page.layer, texel, crossfade, frame_filter);
}

fn shade_fragment(in: ArtVertexOutput, sample_index: u32) -> ArtFragmentOutput {
    var out: ArtFragmentOutput;
    out.depth = in.depth;

    @if(!MOBILE_FRAMES)
    let inst = static_instance(in.instance_index);
    @if(MOBILE_FRAMES)
    let inst = mobile_instances[in.instance_index].sprite;
    let page = art_page(art_page_varying(inst.layer));
    let is_wet = (inst.is_wet_flags & 1u) != 0u;
    // Only the untextured instances are radar dots. Liquid statics keep their atlas rectangles.
    let as_dot = radar_dot(inst);
    if (as_dot) {
        @if(LIGHT_SCENE) {
            discard;
        }
        // A cell's dot, and any dot picked, is its radar colour: the packed radar palette contains display-space
        // bytes; the render target expects linear RGB. An art's dot is its art's coarsest level, shaded as the art.
        var radar_colour = inst.art_stats == ART_STATS_NONE;
        @if(STATIC_PICK) {
            radar_colour = true;
        }
        if (radar_colour) {
            out.color = vec4<f32>(decode_srgb(inst.color_rgba.rgb), inst.color_rgba.a);
            return out;
        }
        if (sprite_params.pass_mode == PASS_MODE_SHADOW || sprite_params.pass_mode == PASS_MODE_CLIENT_SHADOW) {
            discard;
        }
    }

    let cap_height_z = light_scene_height(inst.is_wet_flags);
    if (cap_height_z > 0 && wall_cap_may_move(inst.is_wet_flags) && sprite_flat_quad(inst) == 0u && !as_dot
        && sprite_params.pass_mode != PASS_MODE_SHADOW && sprite_params.pass_mode != PASS_MODE_CLIENT_SHADOW) {
        // A wall's cap in the row it shows in (art/depth.wesl).
        let row_shift = wall_cap_row_shift(in.world_pos,
            inst.base_world_y + f32(cap_height_z) * HEIGHT_SCALE, round(inst.tile_x + inst.tile_y));
        if (row_shift != 0.0) {
            let top_z = round(inst.base_world_y / HEIGHT_SCALE) + f32(cap_height_z);
            out.depth = view_z_depth(cave_lifted_view_z(sprite_priority_view_z(
                sprite_depth_anchor(inst) + vec2<f32>(row_shift, 0.0),
                wall_cap_priority_z(inst.priority_z_units, top_z), WALL_CAP_TIE_LEVEL), inst.is_wet_flags,
                scene.cave_lift_z), scene_frame.perspective_depth);
        }
    }
    @if(MOBILE_FRAMES)
    var clipped_under_ceiling = false;
    @if(MOBILE_FRAMES) {
        // A mobile's pixels below its anchor lie on the ground they cover, those above the ceiling over it under that
        // ceiling (art/depth.wesl). With the clip, a mobile standing under its ceiling leaves out those above its plane
        // (render/mobiles/ceiling.rs `MobileCeilingCache::place`): the ceiling covers what of them lies under it, and
        // none shows past its outline. They go once the derivatives below are taken.
        if (sprite_params.pass_mode != PASS_MODE_SHADOW && sprite_params.pass_mode != PASS_MODE_CLIENT_SHADOW) {
            let ceiling = mobile_instances[in.instance_index].ceiling;
            clipped_under_ceiling = ceiling.clip != 0u && in.world_pos.y > ceiling.z * HEIGHT_SCALE;
            let ground = mobile_ground_hit(in.world_pos, inst.base_world_y, inst.priority_z_units,
                mobile_instances[in.instance_index].ground);
            out.depth = view_z_depth(cave_lifted_view_z(mobile_fragment_view_z(in.world_pos,
                sprite_logical_view_z(inst), ground, ceiling.present != 0u, ceiling.z * HEIGHT_SCALE, ceiling.z),
                inst.is_wet_flags, scene.cave_lift_z), scene_frame.perspective_depth);
        }
    }
    var uv = in.uv;
    let atlas_extent = max(inst.uv_max - inst.uv_min, vec2<f32>(0.000001));
    // A dot's uv is already in its art's 0..1 coordinates.
    let uv_in_tile_for_shading = select(clamp((uv - inst.uv_min) / atlas_extent, vec2<f32>(0.0), vec2<f32>(1.0)),
        in.uv, as_dot);
    let surface_footprint = max(fwidth(uv_in_tile_for_shading), vec2<f32>(0.00001));
    // The client filter's footprint: the sprite's atlas uv per screen pixel, taken before any branch.
    let sprite_uv_dx = dpdx(in.uv);
    let sprite_uv_dy = dpdy(in.uv);
    @if(MOBILE_FRAMES) {
        if (clipped_under_ceiling) {
            discard;
        }
    }

    if (sprite_params.pass_mode == PASS_MODE_CLIENT_SHADOW) {
        // UOSpriteShaderShadow: black, with the caster texel's alpha. The pipeline writes only the target's alpha,
        // S = S (1 - a), and the client night composite darkens by clamp(S + 1 - s). The client filters the shadow
        // bilinear whatever the caster's filter (client_shadow.wesl), so its leaning edges stay smooth.
        let shadow_alpha = sprite_page_client_filtered(page, uv, inst.uv_min, inst.uv_max, false,
            sprite_uv_dx, sprite_uv_dy, scene_frame.client_view_scale, in.instance_index).a;
        if (shadow_alpha <= 0.0) {
            discard;
        }
        out.color = vec4<f32>(0.0, 0.0, 0.0, shadow_alpha);
        return out;
    }

    if (sprite_params.pass_mode == PASS_MODE_SHADOW) {
        // Lying on the land of the cell it falls on, half a priority z over its base.
        out.depth = view_z_depth(cave_lifted_view_z(cell_priority_view_z(in.shadow_ground_xz,
            inst.base_world_y / HEIGHT_SCALE + PROJECTED_SHADOW_PRIORITY_Z_OFFSET), inst.is_wet_flags,
            scene.cave_lift_z), scene_frame.perspective_depth);
        if (effects.enable_art_projected_shadows == 0u || effects.art_projected_shadow_strength <= 0.0001 || sprite_params.render_mode == 1u) {
            discard;
        }
        // Foliage and the other standing statics; the rest cast none (projected_shadow_casts, culled in the vertex).
        var depth_profile = 0.85;
        if (sprite_depth_class(inst) == DEPTH_CLASS_FOLIAGE) {
            depth_profile = 1.0;
        }
        // Onset tuned for classic sprite world-heights (a 44px tile is only ~1
        // world unit tall); the old 0.45..3.2 window left short/typical statics
        // casting a near-zero shadow, so the strength knob looked inert.
        let caster_height = max(inst.local_max.y - inst.local_min.y, 0.0);
        let height_profile = smoothstep(0.2, 1.5, caster_height);
        let softness = clamp(effects.art_projected_shadow_softness, 0.05, 1.0);
        let alpha_blur_radius = atlas_extent * (0.008 + 0.018 * softness);
        var mask = 1.0;
        var coverage = 0.0;
        if (projected_shadow_is_wall(inst)) {
            // The wall's two faces, each read through the card where the face point casting here shows on it.
            let cell = projected_shadow_wall_cell(inst);
            let wall_height = projected_shadow_wall_height(inst);
            let shadow_step = projected_shadow_step(scene.light_direction, effects.art_projected_shadow_length);
            let anchor = vec3<f32>(inst.world_x, inst.world_y, inst.world_z);
            for (var face = 0u; face < 2u; face = face + 1u) {
                let point = wall_shadow_face_point(in.shadow_ground_xz, cell, wall_height, shadow_step, face == 1u);
                if (point.w > 0.0) {
                    let card_corner = wall_shadow_card_corner(vec3<f32>(point.x, inst.base_world_y + point.z, point.y),
                        anchor, view.world_from_view[2].xyz, inst.local_min, inst.local_max);
                    if (all(card_corner >= vec2<f32>(0.0)) && all(card_corner <= vec2<f32>(1.0))) {
                        coverage = max(coverage, projected_shadow_coverage(page,
                            mix(inst.uv_min, inst.uv_max, card_corner), inst.uv_min, inst.uv_max, alpha_blur_radius,
                            in.instance_index));
                    }
                }
            }
        } else {
            var shadow_center = vec2<f32>(0.5, 0.56);
            var shadow_radius = vec2<f32>(0.54, 0.42);
            if (sprite_depth_class(inst) == DEPTH_CLASS_FOLIAGE) {
                shadow_center = vec2<f32>(0.5, 0.58);
                shadow_radius = vec2<f32>(0.62, 0.48);
            }
            let centered = (uv_in_tile_for_shading - shadow_center) / shadow_radius;
            let ellipse = dot(centered, centered);
            mask = 1.0 - smoothstep(1.0 - softness * 0.48, 1.0, ellipse);
            coverage = projected_shadow_coverage(page, uv, inst.uv_min, inst.uv_max, alpha_blur_radius,
                in.instance_index);
        }
        let silhouette = smoothstep(0.03, 0.44, coverage);
        var family_breakup = 1.0;
        if (sprite_depth_class(inst) == DEPTH_CLASS_FOLIAGE) {
            let leaf_noise = noise_2d(in.world_pos.xz * 1.35 + uv_in_tile_for_shading * 15.0);
            family_breakup = mix(0.58, 1.10, smoothstep(0.22, 0.92, leaf_noise));
        }
        // The sun's share of the ground's light: Sun Strength and the sun's height darken the shadows, as a real sun.
        let sun_share = projected_shadow_sun_share(scene.light_direction, global_light.ambient_strength,
            global_light.land_diffuse_strength);
        let alpha = mask * silhouette * height_profile * depth_profile * family_breakup * clamp(effects.art_projected_shadow_strength, 0.0, 1.0) * sun_share * inst.color_rgba.a;
        if (alpha <= 0.001) {
            discard;
        }
        out.color = vec4<f32>(0.025, 0.030, 0.036, alpha);
        return out;
        return out;
    }

    // The light scene keeps the fragment the opaque pass drew at its pixel (light_scene.wesl). One unfiltered tap
    // breaks a depth tie with an empty texel; an item surface's coverage is its surface's, so its depth decides.
    @if(LIGHT_SCENE) {
        if (!light_scene_drawn(in.position, out.depth, scene_frame.perspective_depth)) {
            discard;
        }
        // An upright picture that blends stands in for an effect: no static to the lights, which light all of it.
        if (sprite_flat_quad(inst) < 2u && ((inst.is_wet_flags & STATIC_FLAG_GROUND_BLEND) != 0u
            || sprite_page_tap(page, clamp(uv, inst.uv_min, inst.uv_max), in.instance_index).a
                < LIGHT_SCENE_MIN_ALPHA)) {
            discard;
        }
        let lies_flat = sprite_flat_quad(inst) != 0u || (inst.is_wet_flags & STATIC_FLAG_FLAT_ART) != 0u;
        let z = i32(round(inst.base_world_y / HEIGHT_SCALE));
        let kind = light_scene_class(inst.is_wet_flags, lies_flat);
        var texel = light_scene_texel(in.world_pos, inst.client_grunge_anchor, z, kind, BILLBOARD_RIGHT_XZ,
            view.world_from_view[2].xyz, HEIGHT_SCALE);
        // A wall's or a solid static's cap is a floor at its top (light_scene_cap_probe_v): one more tap, the art
        // its height under the pixel.
        let height = light_scene_height(inst.is_wet_flags);
        if (kind != LIGHT_SCENE_CLASS_HEIGHT && height > 0 && light_scene_may_be_cap(texel, z + height,
            light_scene_cell_rise(view.world_from_view[2].xyz, HEIGHT_SCALE))) {
            let v = light_scene_cap_probe_v((uv.y - inst.uv_min.y) / (inst.uv_max.y - inst.uv_min.y),
                f32(height) * HEIGHT_SCALE, inst.local_max.y - inst.local_min.y);
            if (v <= 1.0 && sprite_page_tap(page,
                vec2<f32>(clamp(uv.x, inst.uv_min.x, inst.uv_max.x), mix(inst.uv_min.y, inst.uv_max.y, v)),
                in.instance_index).a >= LIGHT_SCENE_CAP_MIN_ALPHA) {
                texel = light_scene_cap_texel(texel, z + height);
            }
        }
        out.color = vec4<f32>(texel);
        return out;
    }

    var surface_header = vec4<u32>(0u);
    // A repeated surface wraps the client filter's taps, as the client's wrap address mode does.
    var surface_repeats = false;
    if (sprite_flat_quad(inst) >= 2u) {
        surface_header = ec_item_surface_record(item_surface_lookup, inst.material_item_id);
        if (surface_header.x != 0u) {
            let repetition = bitcast<f32>(surface_header.w);
            let coordinates = select(vec2<f32>(uv_in_tile_for_shading.x, 1.0 - uv_in_tile_for_shading.y),
                ec_liquid_world_uv(in.world_pos.xz), surface_header.z == 1u);
            let transformed = ec_liquid_texture_uv(coordinates, repetition, vec2<f32>(0.0));
            uv = inst.uv_min + select(clamp(transformed, vec2<f32>(0.0), vec2<f32>(1.0)),
                fract(transformed), repetition != 1.0) * atlas_extent;
            surface_repeats = repetition != 1.0;
        } else if (inst.texture_stretch > 0.0) {
            uv = inst.uv_min + fract(in.world_pos.xz / inst.texture_stretch) * atlas_extent;
            surface_repeats = true;
        }
    }
    let use_ec_item_water = ec_item_is_water(surface_header);
    let wide_flat_water = sprite_params.render_mode == 1u && sprite_flat_quad(inst) == 1u && is_wet;
    let filter_wide_water = wide_flat_water && (inst.is_wet_flags & STATIC_FLAG_CC_WATER_FILL) == 0u;
    let plays_frames = (inst.is_wet_flags & STATIC_FLAG_PLAYS_FRAMES) != 0u;
    if (effects.enable_water_animation == 1u && is_wet && !plays_frames && !use_ec_item_water && !wide_flat_water) {
        let uv_in_tile = (uv - inst.uv_min) / atlas_extent;
        uv = inst.uv_min + apply_water_animation(uv_in_tile, vec2<f32>(0.5, 0.5)) * atlas_extent;
    }
    let atlas_size = art_page_atlas_size(art_atlas, art_atlas_enhanced, page);
    let sample_uv = pixel_art_atlas_nearest_uv(uv, inst.uv_min, inst.uv_max, atlas_size);
    // The alpha test's cutoff (below), taken before the sampling so that the pixel-art box can skip the texels the
    // test discards.
    // Without the Enhanced transitions the patches of ground keep hard edges, not the upright stand-ins for an effect.
    let blend_surface = (inst.is_wet_flags & STATIC_FLAG_GROUND_BLEND) != 0u
        && (sprite_flat_quad(inst) < 2u || (effects.terrain_transition_flags & 2u) == 0u);
    let alpha_cutoff = select(sprite_params.alpha_cutoff, 0.9999,
        surface_header.x != 0u || blend_surface || filter_wide_water
            || inst.color_rgba.a < OPAQUE_INSTANCE_MIN_ALPHA);
    // What the hue takes of the colour (art/hue.wesl apply_static_hue): all of it, or for a hued sprite with a grey
    // mask the grey in it, which comes with the colour from whatever gives that: a filter of the texels
    // (art/grey_filter.wesl) or the art's levels. A flat Wet one from zoom 20 (filter_wide_water) is hued whole.
    var hue_grey = HUE_WHOLE;
    var hue_mask = ArtGreyMask();
    @if(!MOBILE_FRAMES && !STATIC_PICK) {
        hue_mask = static_hue_mask(inst);
    }
    let hue_takes_grey = hue_mask.start != 0u;
    var color: vec4<f32>;
    if (as_dot) {
        let stats = art_stats(inst.art_stats);
        // A dot has no hue (statics_collect::emit_art_radar_dot), so no grey to take.
        let level = art_level_color(stats, ART_LAST_LEVEL, in.uv * vec2<f32>(stats.size), false);
        color = vec4<f32>(level.color, 1.0);
    } else if (use_ec_item_water) {
        let energy = global_light.ambient_strength
            + global_light.land_diffuse_strength * water_flat_wrapped_lambert(scene.light_direction);
        color = sample_ec_item_water(item_surface_atlas, item_surface_lookup,
            item_surface_sampler, surface_header, uv_in_tile_for_shading, in.world_pos.xz,
            in.reflection_uv, globals.time, effects.enable_water_animation == 1u, energy,
            max(surface_footprint.x, surface_footprint.y));
    } else if (filter_wide_water) {
        // The Classic atlas has no mip levels. Average the authored diamond and
        // foam in premultiplied space over the screen pixel, bounded to this art.
        let taps = f32(SHORELINE_FILTER_TAPS_PER_AXIS);
        var sum = vec4<f32>(0.0);
        for (var y = 0u; y < SHORELINE_FILTER_TAPS_PER_AXIS; y++) {
            for (var x = 0u; x < SHORELINE_FILTER_TAPS_PER_AXIS; x++) {
                let offset = (vec2<f32>(f32(x), f32(y)) + 0.5) / taps - 0.5;
                let tap_uv = uv + offset.x * sprite_uv_dx + offset.y * sprite_uv_dy;
                if (all(tap_uv >= inst.uv_min) && all(tap_uv < inst.uv_max)) {
                    let tap = sprite_page_tap(page, tap_uv, in.instance_index);
                    sum += vec4<f32>(tap.rgb * tap.a, tap.a);
                }
            }
        }
        color = vec4<f32>(sum.rgb / max(sum.a, 0.0001), sum.a / (taps * taps));
    } else {
        // Grey masks are the Classic sprites', whose pages the first atlas holds.
        let grey_sprite = GreySprite(page.layer, vec2<i32>(round(inst.uv_min * atlas_size)), hue_mask);
        if (effects.art_texture_filter == TEXTURE_FILTER_CLIENT_BILINEAR) {
            if (hue_takes_grey) {
                let filtered = greyed_client_filtered(art_atlas, grey_sprite, (uv - inst.uv_min) * atlas_size,
                    sprite_uv_dx * atlas_size, sprite_uv_dy * atlas_size, scene_frame.client_view_scale);
                color = filtered.color;
                hue_grey = filtered.grey;
            } else {
                color = sprite_page_client_filtered(page, uv, inst.uv_min, inst.uv_max,
                    surface_repeats, sprite_uv_dx, sprite_uv_dy, scene_frame.client_view_scale, in.instance_index);
            }
        } else {
            color = sprite_page_tap(page, sample_uv, in.instance_index);
            if (hue_takes_grey) {
                hue_grey = art_grey_mask_texel(hue_mask, vec2<i32>((sample_uv - inst.uv_min) * atlas_size))
                    * vec2<f32>(color.r, 1.0);
            }
            // Short of ART_LEVELS_START_ZOOM, where an upright art takes its levels' colour (below), once a screen pixel
            // spans two of its texels or more its colour is the box of nearest texels over the pixel
            // (art_page_pixel_art_box, pixel_art_filters.wesl): its alpha stays its texel's. The client's filter has a
            // box of its own (client_filter.wesl). The box is taken here, before the alpha test, where few values are
            // live: taken after it, the box raised the registers of the art's pixel shader in every style (KR-like's,
            // which never draws it, included) and of the KR client shadow's. The transparent pass draws the opaque
            // pass's instances again and keeps only the texels under the cutoff, so there the box skips the texels the
            // alpha test discards (their alpha is the texel's and only blend_surface lowers it after the sampling),
            // which otherwise took the box in both passes.
            @if(!MOBILE_FRAMES && !STATIC_PICK) {
                if (color.a > 0.0 && scene_frame.render_zoom < ART_LEVELS_START_ZOOM && sprite_flat_quad(inst) == 0u
                    && !is_wet && (sprite_params.pass_mode == PASS_MODE_OPAQUE || blend_surface
                        || color.a * inst.color_rgba.a < alpha_cutoff)
                    && pixel_art_box_applies(sprite_uv_dx * atlas_size, sprite_uv_dy * atlas_size)) {
                    var box = GreyedColor(vec4<f32>(0.0), hue_grey);
                    if (hue_takes_grey) {
                        box = greyed_pixel_art_box(art_atlas, grey_sprite, uv, inst.uv_min, inst.uv_max, sprite_uv_dx,
                            sprite_uv_dy, atlas_size);
                    } else {
                        box.color = art_page_pixel_art_box(art_atlas, art_atlas_enhanced, art_atlas_sampler, page, uv,
                            inst.uv_min, inst.uv_max, sprite_uv_dx, sprite_uv_dy, atlas_size);
                    }
                    // Where no tap of the box has alpha (a lone texel), the texel's own colour.
                    if (box.color.a > 0.0) {
                        color = vec4<f32>(box.color.rgb, color.a);
                        hue_grey = box.grey;
                    }
                }
            }
        }
        // Item surfaces (flat_quad 2 and 3) and their boundary coverage below come only from the Enhanced art
        // package, so they follow the art source, never the preset: every preset draws the authored coverage masks
        // filtered and fades the surface into the map, as the Enhanced client does.
        if (sprite_flat_quad(inst) >= 2u) {
            color = apply_ec_item_surface(color, item_surface_atlas, item_surface_lookup,
                item_surface_sampler, surface_header, uv_in_tile_for_shading, in.world_pos.xz,
                effects.enable_linear_filtering == 1u, true);
        }
    }
    if (surface_header.x != 0u && !use_ec_item_water && ec_camera_quad_geometry(sprite_flat_quad(inst))) {
        // The authored overlap margin allows a coverage fade at the
        // quad boundary without drawing a hard cutout over the liquid below.
        // Only the camera quad has that margin: a surface on its horizontal cell (every other EC surface, and the
        // camera quads in perspective and rotated views) meets its neighbours edge to edge, and a fade there
        // showed what lies under the surface along every cell edge (EC floors in perspective).
        // The fade stays in the margin, past the cell's edges: the surface covers its whole cell. The margin is a
        // pixel and a third wide at zoom 1 and narrows as the view zooms out, where 1.5 pixels reached into the cell
        // and the fades of two neighbours left a band at every cell edge that showed what lies under the floor:
        // stripes over the walls under a flat roof at zoom 4 and beyond (Britain's walkway tops, 1493,1639).
        let fade = min(EC_SURFACE_EDGE_FADE_PIXELS * surface_footprint, vec2<f32>(EC_ITEM_QUAD_MARGIN_UV));
        let edge = min(uv_in_tile_for_shading, vec2<f32>(1.0) - uv_in_tile_for_shading);
        color.a *= smoothstep(0.0, 1.0, min(edge.x / fade.x, edge.y / fade.y));
    }
    if (blend_surface) {
        color.a *= static_surface_coverage(uv_in_tile_for_shading, (inst.is_wet_flags >> 2u) & 255u);
    }
    // A mobile's outline lies under the texels beside its silhouette, before the alpha test so that the transparent
    // texels it covers are drawn (art/mobile_edges.wesl).
    @if(MOBILE_FRAMES) {
        let outline_filter = mobile_instances[in.instance_index].frame_filter;
        if (mobile_outline_on(outline_filter) && color.a < 1.0) {
            color = mobile_outline(color, mobile_outline_cross_alpha(page, uv, inst.uv_min, inst.uv_max, sprite_uv_dx,
                sprite_uv_dy, atlas_size, in.instance_index), outline_filter);
        }
    }
    // Preserve fractional coverage and explicit material opacity in the blended
    // pass. Testing image alpha alone would make translucent legacy art opaque.
    let visible_alpha = color.a * inst.color_rgba.a;
    var pass_mode = sprite_params.pass_mode;
    @if(STATIC_PICK)
    pass_mode = pick_pass();
    if (pass_mode == PASS_MODE_OPAQUE) {
        if visible_alpha < 0.0001 || visible_alpha < alpha_cutoff {
            discard;
        }
    } else {
        if visible_alpha < 0.0001 || visible_alpha >= alpha_cutoff {
            discard;
        }
    }

    @if(STATIC_PICK) {
        out.color = pick_color(in.instance_index, false, out.depth, sample_index);
        return out;
    }

    // A mobile's colour sharpened by its body's strength times its style's, then its interior lines and contrast
    // (their edges found on the frame's own texels, the window's, and drawn on the sharpened colour), then its
    // contour, its alpha kept, after the alpha test so that only the fragments drawn pay for them; with all off the
    // fragment skips the taps.
    @if(MOBILE_FRAMES) {
        let frame_filter = mobile_instances[in.instance_index].frame_filter;
        let strength = mobile_sharpening_strength(effects.mobile_sharpening, frame_filter.sharpening);
        if (mobile_sharpening_on(strength) || mobile_contour_on(frame_filter) || mobile_inner_edges_on(frame_filter)) {
            let window = mobile_window(color, page, uv, inst.uv_min, inst.uv_max, sprite_uv_dx, sprite_uv_dy,
                atlas_size, in.instance_index);
            if (mobile_sharpening_on(strength)) {
                color = mobile_sharpen(window, strength, frame_filter.fringe_sharpening);
            }
            if (mobile_inner_edges_on(frame_filter)) {
                let sum = mobile_inner_window(window, page, uv, inst.uv_min, inst.uv_max, atlas_size,
                    in.instance_index);
                let edge = mobile_inner_edge(sum, frame_filter);
                if (frame_filter.inner_lines > 0.0) {
                    color = mobile_inner_line_shade(color, mobile_inner_line(sum, edge), frame_filter);
                }
                if (frame_filter.inner_contrast > 0.0) {
                    color = mobile_inner_contrast(color, sum, edge, frame_filter);
                }
            }
            if (mobile_contour_on(frame_filter)) {
                color = mobile_contour(color, mobile_cross_alpha(window, uv, inst.uv_min, inst.uv_max, atlas_size),
                    frame_filter);
            }
        }
    }

    // Farther out, more of an art's texels fall in a pixel and the one drawn would speckle (a thatched roof's straw):
    // an upright art's colour is its levels' (art/art_stats.wesl), each texel the mean of the opaque texels of its
    // block, at the level whose texels span about a pixel, between the nearest texels of the two levels about it. Its
    // coverage keeps its texel's. The item surfaces, flat diamonds and liquids keep their texels. A level's colour is
    // hued by its red, or by the red of the grey in it for a sprite with a grey mask; under the Enhanced art's hue mask
    // it is hued as the texel the pixel lies on.
    // Nearer in, under the pixel-art filter, an upright art's colour is a box of its nearest texels (above).
    @if(!MOBILE_FRAMES) {
        if (scene_frame.render_zoom >= ART_LEVELS_START_ZOOM && sprite_flat_quad(inst) == 0u && !is_wet && !as_dot
            && inst.art_stats != ART_STATS_NONE) {
            let stats = art_stats(inst.art_stats);
            if (stats.coverage > 0.0) {
                let lod = clamp(log2(scene_frame.render_zoom), f32(ART_FIRST_LEVEL), f32(ART_LAST_LEVEL + 1u));
                let level = art_levels_color(stats, uv_in_tile_for_shading * vec2<f32>(stats.size), lod,
                    hue_takes_grey);
                color = vec4<f32>(level.color, color.a);
                if (hue_takes_grey) {
                    hue_grey = level.grey;
                }
            }
        }
    }

    // A dot's colour is its art's, not tinted by its radar colour. The tint of every other hued static is white, so the
    // grey its hue takes is still that of its colour.
    var shaded = color * select(inst.color_rgba, vec4<f32>(1.0), as_dot);
    var sprite_hue = vec4<u32>(0u);
    let ec_hue_flags = STATIC_HUE_FLAG_APPLY | STATIC_HUE_FLAG_EC_SPRITE;
    if (sprite_params.hue_enabled != 0u && sprite_hue_id(inst) != 0u
        && (sprite_hue_flags(inst) & ec_hue_flags) == ec_hue_flags) {
        sprite_hue = ec_item_surface_record(item_surface_lookup, inst.material_item_id);
    }
    if ((sprite_hue.y & 256u) != 0u) {
        shaded = apply_ec_sprite_hue(shaded, sprite_hue_id(inst), sprite_hue,
            (sample_uv - inst.uv_min) / atlas_extent, hue_texture, hue_sampler,
            item_surface_atlas, item_surface_lookup, effects.enable_linear_filtering == 1u);
    } else {
        shaded = apply_static_hue(
            shaded,
            sprite_hue_id(inst),
            sprite_hue_flags(inst),
            sprite_params.hue_enabled,
            hue_grey,
            hue_texture,
            hue_sampler,
        );
    }
    // The KR client grunges a static's hued colour (client_grunge.wesl).
    if (effects.enable_client_grunge == 1u && client_grunges(inst.is_wet_flags)) {
        shaded = vec4<f32>(apply_client_grunge(shaded.rgb, in.client_grunge_uv, effects.client_grunge_strength,
            effects.client_grunge_mean, scene_frame.render_zoom, client_grunge_fades(inst.is_wet_flags),
            client_grunge_texture, client_grunge_sampler), shaded.a);
    }
    // The transparent pass blends straight RGB (src * a + dst * (1 - a)), fractional edges and explicitly translucent
    // art alike, as the Enhanced and KR clients blend their sprites (SRCALPHA / INVSRCALPHA). Until 2026-11-22 the
    // edges' RGB was scaled by 2a, which darkened every fringe below alpha one half by up to an eighth of its colour.
    // CC surface-like water statics lie flat and must read as a continuous water
    // surface that seams with the terrain water beneath them. apply_art_surface_shading
    // models an upright object's self-occlusion (lower_occlusion / side_contact darkening,
    // top highlight) which is applied unconditionally regardless of the is_ground_art flag;
    // painted onto a flat water diamond it produces a bright-top/dark-edge shaded outline —
    // the "boxed shadow" artifact. Skip it for flat water, mirroring the EC ground path which
    // likewise bypasses this shading for its water material (ground.wesl `if (!use_ec_water_material)`).
    // Non-water flat statics and all billboards are unaffected.
    let is_cc_flat_water = sprite_flat_quad(inst) == 1u && is_wet;
    if (is_cc_flat_water) {
        // Flat CC water is a level liquid surface that must read as the SAME even tone as
        // the terrain water it seams with (the terrain water shows through this quad's
        // transparent diamond corners, so any brightness mismatch appears as dark ticks
        // along the shoreline). Reproduce the terrain water's Classic response exactly:
        // albedo * (ambient + diffuse * wrapped_lambert), using the identical shared
        // wrapped-Lambert term and the same ambient / diffuse (diffuse arrives via the
        // shared uniform's land_diffuse_strength slot — see art_bindings / statics_draw).
        // No rim/spec/fill: a flat surface has no meaningful view/normal variation.
        let flat_water_lam = water_flat_wrapped_lambert(scene.light_direction);
        let flat_water_energy = global_light.ambient_strength + global_light.land_diffuse_strength * flat_water_lam;
        shaded = vec4<f32>(shaded.rgb * flat_water_energy, shaded.a);
    } else if (!use_ec_item_water) {
        shaded = vec4<f32>(apply_art_surface_shading(
            shaded.rgb,
            uv_in_tile_for_shading,
            in.world_pos,
            sprite_depth_class(inst),
            scene.light_direction,
            global_light.light_color,
            art_sun_share(inst.is_wet_flags, effects.covered_sun_cut),
            global_light.atmosphere_tint,
            effects.enable_art_fake_normals,
            effects.art_shadow_strength,
            effects.art_highlight_strength,
            effects.art_depth_tint_strength,
            effects.art_contact_shadow_strength,
            effects.art_mottle_strength,
            effects.light_decal_intensity,
            effects.local_light_intensity,
            effects.kr_art_temperature_strength,
            in.local_light_rgba,
            sprite_flat_quad(inst) != 0u,
            sprite_flat_quad(inst) != 0u || (inst.is_wet_flags & STATIC_FLAG_FLAT_ART) != 0u,
        ), shaded.a);
    }
    // UOD-Painterly's grunge: the visual grunge texture mixed with two reads of the baked, periodic grunge field
    // (postprocess/grunge.wesl).
    if (effects.enable_grunge == 1u) {
        let visual_grunge = textureSample(visual_grunge_texture, art_atlas_sampler, visual_grunge_uv(in.world_pos.xz, effects.post_process_profile)).rgb;
        shaded = vec4<f32>(apply_texture_visual_grunge(shaded.rgb, in.world_pos.xz, effects.grunge_strength, effects.post_process_profile, visual_grunge,
            grunge_field_texture, grunge_field_sampler), shaded.a);
    }

    // Flat art has no foot to shade more: the wash reads its centre, as apply_art_surface_shading does.
    let flat_art = sprite_flat_quad(inst) != 0u || (inst.is_wet_flags & STATIC_FLAG_FLAT_ART) != 0u;
    let color_wash_uv = select(uv_in_tile_for_shading, ART_FLAT_SHADING_UV, flat_art);
    let object_color_wash_shadow = clamp(
        smoothstep(0.42, 1.0, color_wash_uv.y) * 0.40
        + select(0.0, 0.14, sprite_depth_class(inst) == DEPTH_CLASS_FOLIAGE)
        + select(0.0, 0.10, sprite_depth_class(inst) == DEPTH_CLASS_ROOF),
        0.0,
        1.0,
    );
    // A flat liquid has no per-sprite vertical shadow gradient or local-light
    // ownership. Feeding either into the KR wash paints the authored diamond
    // outline into the water and diverges from the terrain-owned surface.
    let color_wash_shadow = select(object_color_wash_shadow, 0.0, is_cc_flat_water || use_ec_item_water);
    let color_wash_local_light = select(in.local_light_rgba.a, 0.0, is_cc_flat_water || use_ec_item_water);
    shaded = vec4<f32>(apply_kr_color_wash(
        shaded.rgb,
        in.world_pos.xz,
        color_wash_shadow,
        color_wash_local_light,
        effects.enable_kr_color_wash,
        effects.kr_color_wash_strength,
        effects.kr_color_wash_scale,
        effects.post_process_profile,
    ), shaded.a);

    shaded = vec4<f32>(apply_global_lighting_rgb(shaded.rgb, scene.global_lighting), shaded.a);
    // Fog is applied once to the fully composed frame by effects/fog_pass.wesl.

    var final_rgb = shaded.rgb;
    if (global_light.enable_grading == 1u) {
        final_rgb = grade_color_vibrant(final_rgb, global_light, static_takes_land_grade(inst.is_wet_flags));
    }
    if (global_light.enable_tonemap == 1u) {
        final_rgb = tonemap_with_curve(max(final_rgb, vec3<f32>(0.0)), global_light.exposure, effects.post_process_profile, global_light.tone_curve);
    }

    // Outside the player's cave, darkened.
    out.color = vec4<f32>(cave_outside_rgb(max(final_rgb, vec3<f32>(0.0)), inst.is_wet_flags), shaded.a);
    return out;
}

@if(EARLY_DEPTH_TEST && !MOBILE_FRAMES)
@fragment @early_depth_test(less_equal)
fn fragment(in: ArtVertexOutput) -> ArtFragmentOutput { return shade_fragment(in, 0u); }

@if(!EARLY_DEPTH_TEST || MOBILE_FRAMES)
@fragment
fn fragment(in: ArtVertexOutput) -> ArtFragmentOutput { return shade_fragment(in, 0u); }

@if(STATIC_PICK)
@fragment
fn pick_fragment(in: ArtVertexOutput, @builtin(sample_index) sample_index: u32) -> ArtFragmentOutput {
    return shade_fragment(in, sample_index);
}

// The light scene's texel (light_scene.wesl), without a depth output: the pass has no depth attachment.
@if(LIGHT_SCENE)
@fragment
fn light_scene_fragment(in: ArtVertexOutput) -> @location(0) vec4<u32> {
    return vec4<u32>(shade_fragment(in, 0u).color);
}
