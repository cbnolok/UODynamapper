// Source-authored UOWaterShader stages on an item-owned quad. No terrain graph
// is needed: map 1 owns the art window, map 0 bumps map 2, map 3 composes last.
import package::shaders::world::ec_item_surface::{ec_item_surface_record, ITEM_SURFACE_WATER};
import package::shaders::world::ec_item_liquid::compose_ec_item_liquid;
import package::shaders::world::ec_liquid::{EcLiquidSlot, ec_liquid_sample, ec_liquid_texture_uv, ec_liquid_world_uv,
    ec_liquid_detail, ec_liquid_bump_mean};
import package::shaders::world::texture_data::texture_color_rgb;

// The record of an item water's bump mean (ec_liquid.wesl `ec_liquid_bump_mean`), after its window's
// (BUMP_MEAN_RECORD in render/assets/ec_item_surface/water.rs).
const ITEM_WATER_BUMP_MEAN_RECORD: u32 = 7u;

fn ec_item_is_water(header: vec4<u32>) -> bool {
    return header.x != 0u && (header.y & ITEM_SURFACE_WATER) != 0u;
}

fn ec_item_water_coordinates(local_uv: vec2<f32>, world_xz: vec2<f32>, uv_set: u32) -> vec2<f32> {
    return select(vec2<f32>(local_uv.x, 1.0 - local_uv.y), ec_liquid_world_uv(world_xz), uv_set == 1u);
}

// The texture of the item water's map at `index`, repeated every its repetition.
fn ec_item_water_slot(lookup: texture_2d<u32>, index: u32) -> EcLiquidSlot {
    let source = ec_item_surface_record(lookup, index);
    let params = ec_item_surface_record(lookup, index + 1u);
    return EcLiquidSlot(true, i32(source.x), vec2<u32>(0u), source.yz, bitcast<f32>(params.x));
}

fn ec_item_water_sample(atlas: texture_2d_array<f32>, lookup: texture_2d<u32>,
                        linear_sampler: sampler, index: u32, coordinates: vec2<f32>,
                        scroll: vec2<f32>, linear: bool, force_wrap: bool) -> vec4<f32> {
    let slot = ec_item_water_slot(lookup, index);
    let uv = ec_liquid_texture_uv(coordinates, slot.stretch, scroll);
    return ec_liquid_sample(atlas, linear_sampler, slot, uv, linear, force_wrap || slot.stretch != 1.0);
}

// `footprint`: the quad's local uv a screen pixel spans, a cell's a world unit, for the water's detail
// (ec_liquid.wesl `ec_liquid_detail`), as the terrain's water fades it.
fn sample_ec_item_water(atlas: texture_2d_array<f32>, lookup: texture_2d<u32>,
                        linear_sampler: sampler, header: vec4<u32>, local_uv: vec2<f32>,
                        world_xz: vec2<f32>, reflection_uv: vec2<f32>, time: f32,
                        animate: bool, linear: bool, diffuse_energy: f32, footprint: f32) -> vec4<f32> {
    let index = header.x;
    let window = bitcast<vec4<f32>>(ec_item_surface_record(lookup, index + 6u));
    let authored_uv = window.xy + local_uv * window.zw;
    let clock = select(0.0, time, animate);
    let bump_source = ec_item_surface_record(lookup, index);
    let bump_params = ec_item_surface_record(lookup, index + 1u);
    let bump = ec_item_water_sample(atlas, lookup, linear_sampler, index,
        ec_item_water_coordinates(authored_uv, world_xz, bump_source.w),
        bitcast<vec2<f32>>(bump_params.yz) * clock, linear, false);
    // The bump's local coordinates span the authored window across the quad; its world coordinates a world unit a cell.
    let bump_slot = ec_item_water_slot(lookup, index);
    let bump_span = select(max(window.z, window.w), 1.0, bump_source.w == 1u);
    let detail = ec_liquid_detail(bump_slot, footprint * bump_span, bump_slot.stretch);
    let surface_source = ec_item_surface_record(lookup, index + 2u);
    let surface_params = ec_item_surface_record(lookup, index + 3u);
    let slot = ec_item_water_slot(lookup, index + 2u);
    var coordinates = reflection_uv;
    // The calm water's, as the terrain's (ec_liquid.wesl EC_LIQUID_DETAIL_FULL_TEXELS): the reflection's centre.
    var calm_coordinates = vec2<f32>(0.0);
    if (surface_params.w == 1u) {
        coordinates = ec_item_water_coordinates(authored_uv, world_xz, surface_source.w);
        calm_coordinates = coordinates;
    } else if (surface_params.w == 2u) {
        coordinates = vec2<f32>(authored_uv.x, 1.0 - authored_uv.y);
        calm_coordinates = coordinates;
    }
    var surface = vec4<f32>(0.0);
    if (detail > 0.0) {
        surface = ec_liquid_sample(atlas, linear_sampler, slot,
            ec_liquid_texture_uv(coordinates, slot.stretch, vec2<f32>(0.0)) + bump.rg, linear, true);
    }
    if (detail < 1.0) {
        let calm = ec_liquid_sample(atlas, linear_sampler, slot, ec_liquid_texture_uv(calm_coordinates, slot.stretch,
            vec2<f32>(0.0)) + ec_liquid_bump_mean(lookup, index + ITEM_WATER_BUMP_MEAN_RECORD).rg, linear, true);
        surface = mix(calm, surface, detail);
    }
    // 0x59c1e3..0x59c283 selects bump TEXTURE alpha. The reflection stage at
    // 0x59c418..0x59c437 preserves CURRENT alpha, not reflection-map alpha.
    var color = vec4<f32>(clamp(surface.rgb * diffuse_energy, vec3<f32>(0.0), vec3<f32>(1.0)), bump.a);
    let fourth_source = ec_item_surface_record(lookup, index + 4u);
    if (fourth_source.x != 0u) {
        let fourth_params = ec_item_surface_record(lookup, index + 5u);
        let overlay = ec_item_water_sample(atlas, lookup, linear_sampler, index + 4u,
            ec_item_water_coordinates(authored_uv, world_xz, fourth_source.w),
            bitcast<vec2<f32>>(fourth_params.yz) * clock, linear, false);
        color = compose_ec_item_liquid(color, overlay, fourth_params.w);
    }
    return vec4<f32>(texture_color_rgb(color.rgb), color.a);
}
