import package::shaders::world::art::picking::{pick_clip, pick_pass, pick_color};
import package::shaders::world::art::batch_mesh::art_batch_vertex;
import package::shaders::world::art::light_scene::{light_scene_drawn, light_scene_texel, LIGHT_SCENE_CLASS_HEIGHT};
import package::shaders::world::art::depth::{sprite_priority_view_z, view_z_depth, cave_lifted_view_z, cave_outside_rgb, clip_with_depth_bound};
import bevy_pbr::render::{
    forward_io::Vertex,
    view_transformations,
    mesh_view_bindings::globals,
};
import package::shaders::world::effects::surface_effects::{apply_water_animation, water_flat_wrapped_lambert};
import package::shaders::world::ec_liquid::{sample_ec_liquid, ec_liquid_footprint};
import package::shaders::world::ec_liquid_camera::ec_liquid_camera_reflection_uv;
import package::shaders::world::ec_item_liquid::{apply_ec_item_liquid, SHORELINE_FILTER_ZOOM};
import package::shaders::world::texture_data::texture_color_rgb;
import package::shaders::postprocess::color_grading::{grade_color_vibrant};
import package::shaders::postprocess::global_lighting::{apply_global_lighting_rgb};
import package::shaders::postprocess::grunge::{apply_texture_visual_grunge, visual_grunge_uv};
import package::shaders::postprocess::kr_color_wash::apply_kr_color_wash;
import package::shaders::postprocess::tonemapping::{tonemap_with_curve};
import package::shaders::world::pixel_art_filters::{pixel_art_atlas_nearest_uv};
import package::shaders::world::client_filter::TEXTURE_FILTER_CLIENT_BILINEAR;
import package::shaders::world::art::atlas_pages::{art_page, art_page_varying, art_page_sample, art_page_atlas_size,
    art_page_client_filtered};

import package::shaders::world::art::art_ground_bindings::{
    GroundTileInstance, SpriteParams, SceneUniform, LandEffectsUniform, GlobalLightingUniforms,
    art_atlas_sampler, art_atlas, art_atlas_enhanced, instances, sprite_params, scene, scene_frame, effects,
    global_light,
    hue_sampler, hue_texture, land_page_atlas, land_page_lookup, visual_grunge_texture,
    item_liquid_atlas, item_liquid_lookup, liquid_sampler, client_grunge_texture, client_grunge_sampler,
    grunge_field_texture, grunge_field_sampler,
    HEIGHT_SCALE, DEPTH_CLASS_FOLIAGE, DEPTH_CLASS_ROOF, PASS_MODE_OPAQUE,
    GROUND_FLAG_EC_WATER_MATERIAL
};
import package::shaders::world::art::client_grunge::{client_grunges, client_grunge_fades, client_grunge_uv,
    apply_client_grunge};
import package::shaders::world::art::hue::{apply_static_hue, HUE_WHOLE};
import package::shaders::world::art::shading::{apply_art_surface_shading, art_local_light_at_corner, ART_FLAT_SHADING_UV,
    static_takes_land_grade, art_sun_share};
import package::shaders::world::projection::camera_relative_world_to_clip;

struct GroundVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) uv_b: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) @interpolate(flat) depth: f32,
    @location(4) @interpolate(flat) is_wet: u32,
    @location(5) world_pos: vec3<f32>,
    @location(6) @interpolate(flat) instance_index: u32,
    @location(7) reflection_uv: vec2<f32>,
    // The KR client's grunge UV (client_grunge.wesl); used only while Client Grunge is on and the static is grunged.
    @location(8) client_grunge_uv: vec2<f32>,
    // The static local light, interpolated between the quad's corners (`art_local_light_at_corner`).
    @location(9) local_light_rgba: vec4<f32>,
}

struct GroundFragmentOutput {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
}

@vertex
fn vertex(vertex: Vertex, @builtin(vertex_index) vertex_index: u32) -> GroundVertexOutput {
    let batch_vertex = art_batch_vertex(vertex.instance_index, vertex_index);
    let instance_index = batch_vertex.instance_index;
    let inst = instances[instance_index];

    let corner = batch_vertex.corner;
    let local = mix(inst.local_min, inst.local_max, corner);
    let world_pos = vec3<f32>(
        inst.world_x + local.x,
        inst.world_y,
        inst.world_z + local.y,
    );
    var out: GroundVertexOutput;
    out.position = camera_relative_world_to_clip(vec3<f32>(inst.world_x, inst.world_y, inst.world_z),
        vec3<f32>(local.x, 0.0, local.y));
    out.depth = view_z_depth(cave_lifted_view_z(sprite_priority_view_z(vec2<f32>(inst.tile_x, inst.tile_y),
        inst.priority_z_units, 0.0), inst.is_wet_flags, scene.cave_lift_z), scene_frame.perspective_depth);
    @if(!STATIC_PICK && !LIGHT_SCENE)
    out.position = clip_with_depth_bound(out.position, out.depth);
    out.uv = mix(inst.uv_min, inst.uv_max, corner);
    out.uv_b = art_page_varying(inst.layer);
    out.color = inst.color_rgba;
    out.is_wet = inst.is_wet_flags & 1u;
    out.world_pos = world_pos;
    out.instance_index = instance_index;
    out.reflection_uv = ec_liquid_camera_reflection_uv(world_pos, scene.ec_reflection_camera_distance, scene_frame.render_zoom);
    out.local_light_rgba = art_local_light_at_corner(inst.local_light_corners, corner);
    out.client_grunge_uv = vec2<f32>(0.0);
    if (effects.enable_client_grunge == 1u && client_grunges(inst.is_wet_flags)) {
        let grunge_anchor = vec3<f32>(inst.client_grunge_anchor.x, inst.base_world_y, inst.client_grunge_anchor.y);
        out.client_grunge_uv = client_grunge_uv(grunge_anchor,
            (vec3<f32>(inst.world_x, inst.world_y, inst.world_z) - grunge_anchor) + vec3<f32>(local.x, 0.0, local.y));
    }
    @if(STATIC_PICK)
    out.position = pick_clip(out.position);
    return out;
}

fn shade_fragment(in: GroundVertexOutput, sample_index: u32) -> GroundFragmentOutput {
    var out: GroundFragmentOutput;
    // It lies over its cell as the land: its cell's anchor, which the instance carries, at its priority z and tie
    // level 0, one depth for the whole cell (art/depth.wesl).
    let page = art_page(in.uv_b);
    let inst = instances[in.instance_index];
    // A cave drawn over the map shows in front of the land around it.
    out.depth = in.depth;
    // The light scene keeps the fragment the opaque pass drew at its pixel (light_scene.wesl): a ground static lies
    // flat, a floor with no halves, and fills its diamond, so its depth decides.
    @if(LIGHT_SCENE) {
        if (!light_scene_drawn(in.position, out.depth, scene_frame.perspective_depth)) {
            discard;
        }
        out.color = vec4<f32>(light_scene_texel(in.world_pos, inst.client_grunge_anchor,
            i32(round(inst.base_world_y / HEIGHT_SCALE)), LIGHT_SCENE_CLASS_HEIGHT, vec2<f32>(0.0), vec3<f32>(0.0),
            HEIGHT_SCALE));
        return out;
    }
    let atlas_extent = max(inst.uv_max - inst.uv_min, vec2<f32>(0.000001));
    var uv_in_tile = (in.uv - inst.uv_min) / atlas_extent;
    // The client filter's footprint: the quad's atlas uv per screen pixel, taken before any branch.
    let ground_uv_dx = dpdx(in.uv);
    let ground_uv_dy = dpdy(in.uv);
    let world_dx = dpdx(in.world_pos.xz);
    let world_dy = dpdy(in.world_pos.xz);
    let wide_view = scene_frame.render_zoom >= SHORELINE_FILTER_ZOOM;
    let liquid_footprint = select(vec2<f32>(0.0), abs(world_dx) + abs(world_dy), wide_view);
    let animate_liquid = effects.enable_water_animation == 1u && !wide_view;
    let use_ec_water_material = (inst.material_flags & GROUND_FLAG_EC_WATER_MATERIAL) != 0u;
    var color: vec4<f32>;
    if (use_ec_water_material) {
        color = sample_ec_liquid(land_page_atlas, land_page_lookup, liquid_sampler,
            inst.material_payload, in.world_pos.xz, vec2<f32>(uv_in_tile.x, 1.0 - uv_in_tile.y), in.reflection_uv, globals.time,
            animate_liquid, effects.enable_linear_filtering == 1u, ec_liquid_footprint(world_dx, world_dy));
        let energy = global_light.ambient_strength
            + global_light.land_diffuse_strength * water_flat_wrapped_lambert(scene.light_direction);
        color = apply_ec_item_liquid(vec4<f32>(clamp(color.rgb * energy, vec3<f32>(0.0), vec3<f32>(1.0)), color.a),
            item_liquid_atlas, item_liquid_lookup, liquid_sampler, inst.material_item_id,
            uv_in_tile, in.world_pos.xz, globals.time,
            animate_liquid, effects.enable_linear_filtering == 1u, liquid_footprint);
        color = vec4<f32>(texture_color_rgb(color.rgb), color.a);
    } else {
        if (inst.texture_stretch > 0.0) {
            uv_in_tile = fract(in.world_pos.xz / inst.texture_stretch);
        }
        if (effects.enable_water_animation == 1u && in.is_wet == 1u) {
            uv_in_tile = apply_water_animation(uv_in_tile, vec2<f32>(0.5, 0.5));
        }
        let uv = inst.uv_min + uv_in_tile * atlas_extent;
        let atlas_size = art_page_atlas_size(art_atlas, art_atlas_enhanced, page);
        if (effects.art_texture_filter == TEXTURE_FILTER_CLIENT_BILINEAR) {
            // A world-stretched texture repeats, so the client's taps wrap.
            color = art_page_client_filtered(art_atlas, art_atlas_enhanced, page, uv, inst.uv_min, inst.uv_max,
                inst.texture_stretch > 0.0, ground_uv_dx, ground_uv_dy, scene_frame.client_view_scale);
        } else {
            let sample_uv = pixel_art_atlas_nearest_uv(uv, inst.uv_min, inst.uv_max, atlas_size);
            color = art_page_sample(art_atlas, art_atlas_enhanced, art_atlas_sampler, page, sample_uv);
        }
    }
    // Blend authored partial-alpha coverage instead of making half-opaque masks
    // solid. Other art keeps its existing sprite split.
    let alpha_cutoff = select(sprite_params.alpha_cutoff, 0.9999, use_ec_water_material);
    var pass_mode = sprite_params.pass_mode;
    @if(STATIC_PICK)
    pass_mode = pick_pass();
    if (pass_mode == PASS_MODE_OPAQUE) {
        if color.a < 0.0001 || color.a < alpha_cutoff {
            discard;
        }
    } else {
        if color.a < 0.0001 || color.a >= alpha_cutoff {
            discard;
        }
    }

    @if(STATIC_PICK) {
        out.color = pick_color(in.instance_index, true, out.depth, sample_index);
        return out;
    }

    var shaded = color * in.color;
    shaded = apply_static_hue(
        shaded,
        inst.hue_id,
        inst.hue_flags,
        sprite_params.hue_enabled,
        HUE_WHOLE,
        hue_texture,
        hue_sampler,
    );
    // The KR client grunges a static's hued colour (client_grunge.wesl), as in art/main.wesl.
    if (effects.enable_client_grunge == 1u && client_grunges(inst.is_wet_flags)) {
        shaded = vec4<f32>(apply_client_grunge(shaded.rgb, in.client_grunge_uv, effects.client_grunge_strength,
            effects.client_grunge_mean, scene_frame.render_zoom, client_grunge_fades(inst.is_wet_flags),
            client_grunge_texture, client_grunge_sampler), shaded.a);
    }
    // The transparent pass blends straight RGB, as art/main.wesl does.
    if (!use_ec_water_material) {
        shaded = vec4<f32>(apply_art_surface_shading(
            shaded.rgb,
            uv_in_tile,
            in.world_pos,
            inst.depth_class,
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
            true,
            true,
        ), shaded.a);
    }
    // UOD-Painterly's grunge: the visual grunge texture mixed with two reads of the baked, periodic grunge field
    // (postprocess/grunge.wesl).
    if (effects.enable_grunge == 1u) {
        let visual_grunge = textureSample(visual_grunge_texture, art_atlas_sampler, visual_grunge_uv(in.world_pos.xz, effects.post_process_profile)).rgb;
        shaded = vec4<f32>(apply_texture_visual_grunge(shaded.rgb, in.world_pos.xz, effects.grunge_strength, effects.post_process_profile, visual_grunge,
            grunge_field_texture, grunge_field_sampler), shaded.a);
    }
    // The ground art lies flat: the wash reads its centre, as apply_art_surface_shading does, not a foot per tile.
    let color_wash_shadow = select(clamp(
        smoothstep(0.48, 1.0, ART_FLAT_SHADING_UV.y) * 0.28
        + select(0.0, 0.10, inst.depth_class == DEPTH_CLASS_FOLIAGE)
        + select(0.0, 0.08, inst.depth_class == DEPTH_CLASS_ROOF),
        0.0,
        1.0,
    ), 0.0, use_ec_water_material);
    shaded = vec4<f32>(apply_kr_color_wash(
        shaded.rgb,
        in.world_pos.xz,
        color_wash_shadow,
        select(in.local_light_rgba.a, 0.0, use_ec_water_material),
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

@if(EARLY_DEPTH_TEST)
@fragment @early_depth_test(less_equal)
fn fragment(in: GroundVertexOutput) -> GroundFragmentOutput { return shade_fragment(in, 0u); }

@if(!EARLY_DEPTH_TEST)
@fragment
fn fragment(in: GroundVertexOutput) -> GroundFragmentOutput { return shade_fragment(in, 0u); }

@if(STATIC_PICK)
@fragment
fn pick_fragment(in: GroundVertexOutput, @builtin(sample_index) sample_index: u32) -> GroundFragmentOutput {
    return shade_fragment(in, sample_index);
}

// The light scene's texel (light_scene.wesl), without a depth output: the pass has no depth attachment.
@if(LIGHT_SCENE)
@fragment
fn light_scene_fragment(in: GroundVertexOutput) -> @location(0) vec4<u32> {
    return vec4<u32>(shade_fragment(in, 0u).color);
}
