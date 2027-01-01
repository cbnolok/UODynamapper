use bevy::asset::{uuid::Uuid, AssetId};
use bevy::shader::{Shader, ShaderCache, ShaderCacheError, ShaderCacheSource};

// Executes the real WESL sampler on the EC UNORM array. Magenta guards catch
// atlas leakage; contrasting texels distinguish encoded interpolation followed
// by color conversion from interpolation of already decoded colors.
#[test]
#[ignore = "requires a Vulkan adapter; run explicitly for liquid sampling changes"]
fn liquid_sampling_gpu_preserves_data_and_source_edges() {
    bevy::tasks::block_on(async {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = instance.request_adapter(&wgpu::RequestAdapterOptions::default()).await.unwrap();
        let (device, queue) = adapter.request_device(&wgpu::DeviceDescriptor::default()).await.unwrap();
        let mut shaders = ShaderCache::<String, ()>::new((), |_, source, _| {
            let ShaderCacheSource::Wgsl(wgsl) = source else {
                return Err(ShaderCacheError::CreateShaderModule("expected WGSL".into()));
            };
            Ok(wgsl)
        });
        let shader_id = |value| AssetId::<Shader>::Uuid { uuid: Uuid::from_u128(value) };
        shaders.set_shader(shader_id(16), Shader::from_wesl(
            include_str!("../../../../assets/shaders/world/projection.wesl"),
            "shaders/world/projection.wesl",
        ));
        // A large camera anchor with identity rotation/projection isolates the
        // lost-offset bug. The real helper must retain sub-ULP local geometry.
        shaders.set_shader(shader_id(17), Shader::from_wesl(r#"
struct ProjectionView {
    world_from_view: mat4x4<f32>,
    view_from_world: mat4x4<f32>,
    clip_from_view: mat4x4<f32>,
    viewport: vec4<f32>,
}
@group(0) @binding(5) var<uniform> view: ProjectionView;
"#, "embedded://bevy_pbr/render/mesh_view_bindings.wesl"));
        shaders.set_shader(shader_id(14), Shader::from_wesl(
            include_str!("../../../../assets/shaders/world/uo_coords.wesl"),
            "shaders/world/uo_coords.wesl",
        ));
        shaders.set_shader(shader_id(1), Shader::from_wesl(
            include_str!("../../../../assets/shaders/world/texture_data.wesl"),
            "shaders/world/texture_data.wesl",
        ));
        shaders.set_shader(shader_id(20), Shader::from_wesl(
            include_str!("../../../../assets/shaders/world/client_filter.wesl"),
            "shaders/world/client_filter.wesl",
        ));
        shaders.set_shader(shader_id(2), Shader::from_wesl(
            include_str!("../../../../assets/shaders/world/ec_liquid.wesl"),
            "shaders/world/ec_liquid.wesl",
        ));
        shaders.set_shader(shader_id(3), Shader::from_wesl(
            include_str!("../../../../assets/shaders/world/ec_item_surface.wesl"),
            "shaders/world/ec_item_surface.wesl",
        ));
        shaders.set_shader(shader_id(4), Shader::from_wesl(
            include_str!("../../../../assets/shaders/world/ec_item_liquid.wesl"),
            "shaders/world/ec_item_liquid.wesl",
        ));
        shaders.set_shader(shader_id(15), Shader::from_wesl(
            include_str!("../../../../assets/shaders/world/ec_item_water.wesl"),
            "shaders/world/ec_item_water.wesl",
        ));
        shaders.set_shader(shader_id(5), Shader::from_wesl(
            include_str!("../../../../assets/shaders/world/ec_item_quad.wesl"),
            "shaders/world/ec_item_quad.wesl",
        ));
        shaders.set_shader(shader_id(6), Shader::from_wesl(
            include_str!("../../../../assets/shaders/world/common_bindings.wesl"),
            "shaders/world/common_bindings.wesl",
        ));
        shaders.set_shader(shader_id(7), Shader::from_wesl(
            include_str!("../../../../assets/shaders/world/land/land_bindings.wesl"),
            "shaders/world/land/land_bindings.wesl",
        ));
        // Synthetic metadata isolates the real bank-selection algorithm from
        // paging. It includes an alias, a higher bank, and lower submerged sand.
        shaders.set_shader(shader_id(8), Shader::from_wesl(r#"
import package::shaders::world::land::land_bindings::TileUniform;
fn bank_fixture_tile(payload: u32, height: f32, flags: u32, size: u32) -> TileUniform {
    return TileUniform(height, size, 0u, 0u, vec2<u32>(0u), vec2<u32>(2u), 0u, flags, payload, 1.0);
}
fn cc_fixture_tile(layer: u32, wet: u32, flags: u32, size: u32) -> TileUniform {
    var tile = bank_fixture_tile(layer, 0.0, flags, size);
    tile.texture_layer = layer;
    tile.is_wet = wet;
    return tile;
}
fn atlas_read_meta(x: i32, y: i32) -> TileUniform {
    // Four distinct dry materials meet at one corner. Other fixtures isolate
    // shoreline exclusion, missing sources and raw-ID/atlas-slot aliases.
    if (x >= 40 && x <= 41 && y >= 40 && y <= 41) {
        return cc_fixture_tile(u32(1 + x - 40 + (y - 40) * 2), 0u, 0u, 4u);
    }
    // A built surface (atlas_read_cc_edge_colors) beside the corner: it does not blend.
    if (x == 39 && y == 40) { var tile = cc_fixture_tile(2u, 0u, 0u, 4u); tile.texture_payload = 7u; return tile; }
    if (y == 50) {
        if (x == 50 || x == 60 || x == 70 || x == 80 || x == 90 || x == 100 || x == 110) { return cc_fixture_tile(1u, 0u, 0u, 4u); }
        if (x == 51) { return cc_fixture_tile(2u, 1u, 0u, 4u); }
        if (x == 61) { return cc_fixture_tile(2u, 0u, 4u, 4u); }
        if (x == 71) { var tile = cc_fixture_tile(2u, 0u, 0u, 4u); tile.texture_extent = vec2<u32>(0u); return tile; }
        if (x == 81) { return cc_fixture_tile(2u, 0u, 0u, 2u); }
        if (x == 91) { var tile = cc_fixture_tile(1u, 0u, 0u, 4u); tile.texture_payload = 99u; return tile; }
        // Another texmap whose facing edge matches the owner's (atlas_read_cc_edge_colors): no seam to blend.
        if (x == 101) { var tile = cc_fixture_tile(2u, 0u, 0u, 4u); tile.texture_payload = 6u; return tile; }
        if (x == 111) { return cc_fixture_tile(5u, 0u, 0u, 4u); }
    }
    if (x == 10 && y == 10) { return bank_fixture_tile(10u, 3.0, 4u, 2u); }
    if (x == 10 && y == 11) { return bank_fixture_tile(11u, 3.0, 4u, 2u); }
    if (x == 11 && y == 10) { return bank_fixture_tile(2u, 4.0, 0u, 2u); }
    if (x == 9 && y == 9) { return bank_fixture_tile(3u, 5.0, 0u, 2u); }
    if ((x == 9 && y == 10) || (x == 19 && y == 20)) { return bank_fixture_tile(4u, 2.0, 0u, 2u); }
    return bank_fixture_tile(0u, 0.0, 0u, 3u);
}
fn land_pass_cell(world_xz: vec2<f32>) -> vec2<i32> { return -vec2<i32>(ceil(-world_xz)); }
// Edges 40 levels of red apart per texmap, beyond the seam threshold; texmap 6's match texmap 1's. Every texmap but
// the built surface 7 may blend (CC_TRANSITION_BLENDS).
fn atlas_read_cc_edge_colors(payload: u32) -> vec4<u32> {
    var colors = vec4<u32>(select(payload, 1u, payload == 6u) * 40u);
    colors.x |= select(0xFF000000u, 0u, payload == 7u);
    return colors;
}
"#, "shaders/world/land/atlas.wesl"));
        // A fixed boundary noise puts every CC boundary on the shared edge, centred between the cells.
        shaders.set_shader(shader_id(19), Shader::from_wesl(r#"
fn noise_2d(p: vec2<f32>) -> f32 { return 0.5; }
"#, "shaders/world/land/noise.wesl"));
        shaders.set_shader(shader_id(9), Shader::from_wesl(r#"
fn ec_coverage_params(payload: u32) -> vec4<u32> {
    if (payload == 10u || payload == 11u) { return vec4<u32>(500u, 0u, 0u, 2u); }
    return vec4<u32>(payload, 0u, 0u, 1u);
}
"#, "shaders/world/land/coverage.wesl"));
        shaders.set_shader(shader_id(10), Shader::from_wesl(
            include_str!("../../../../assets/shaders/world/land/liquid_bank.wesl"),
            "shaders/world/land/liquid_bank.wesl",
        ));
        shaders.set_shader(shader_id(11), Shader::from_wesl(
            include_str!("../../../../assets/shaders/world/art/surface_blend.wesl"),
            "shaders/world/art/surface_blend.wesl",
        ));
        // Constant colors isolate production CC interpolation/eligibility.
        // Native renderer captures separately exercise the real atlas sampler.
        shaders.set_shader(shader_id(12), Shader::from_wesl(r#"
import package::shaders::world::land::land_bindings::TileUniform;
struct LandGradients { dx: vec2<f32>, dy: vec2<f32>, }
fn sample_tile_albedo_grad(uv: vec2<f32>, tile: TileUniform, dx: vec2<f32>, dy: vec2<f32>) -> vec3<f32> {
    if (tile.texture_layer == 1u) { return vec3<f32>(1.0, 0.0, 0.0); }
    if (tile.texture_layer == 2u) { return vec3<f32>(0.0, 1.0, 0.0); }
    if (tile.texture_layer == 3u) { return vec3<f32>(0.0, 0.0, 1.0); }
    if (tile.texture_layer == 5u) { return vec3<f32>(uv, 0.0); }
    return vec3<f32>(1.0, 1.0, 0.0);
}
"#, "shaders/world/land/sampling.wesl"));
        shaders.set_shader(shader_id(13), Shader::from_wesl(
            include_str!("../../../../assets/shaders/world/land/cc_transitions.wesl"),
            "shaders/world/land/cc_transitions.wesl",
        ));
        shaders.set_shader(shader_id(18), Shader::from_wesl(
            include_str!("../../../../assets/shaders/world/land/transitions.wesl"),
            "shaders/world/land/transitions.wesl",
        ));
        shaders.set_shader(shader_id(0), Shader::from_wesl(r#"
import package::shaders::world::ec_liquid::{EcLiquidSlot, ec_liquid_sample, ec_liquid_reflection_uv,
    ec_liquid_original_view, ec_liquid_environment_uv, sample_ec_liquid};
import package::shaders::world::ec_item_surface::apply_ec_item_surface;
import package::shaders::world::ec_item_liquid::apply_ec_item_liquid;
import package::shaders::world::ec_item_water::sample_ec_item_water;
import package::shaders::world::texture_data::texture_color_rgb;
import package::shaders::world::ec_item_quad::{ec_item_quad_screen, ec_item_quad_world};
import package::shaders::world::land::atlas::{bank_fixture_tile, atlas_read_meta};
import package::shaders::world::land::land_bindings::TileUniform;
import package::shaders::world::land::liquid_bank::{ec_liquid_bank, ec_bank_vertex};
import package::shaders::world::art::surface_blend::static_surface_coverage;
import package::shaders::world::land::sampling::{LandGradients, sample_tile_albedo_grad};
import package::shaders::world::land::cc_transitions::blend_cc_terrain_transitions;
import package::shaders::world::projection::camera_relative_world_to_clip;
@group(0) @binding(0) var atlas: texture_2d_array<f32>;
@group(0) @binding(1) var<storage, read_write> samples: array<vec4<f32>>;
@group(0) @binding(2) var linear_sampler: sampler;
@group(0) @binding(3) var surface_lookup: texture_2d<u32>;
@group(0) @binding(4) var item_lookup: texture_2d<u32>;
struct ProjectionInput { origin: vec4<f32>, offset: vec4<f32>, }
@group(0) @binding(6) var<storage, read> projection_inputs: array<ProjectionInput>;
@group(0) @binding(7) var land_lookup: texture_2d<u32>;
fn bank_result(world: vec3<f32>, current: TileUniform, liquid_material: u32, liquid_coverage: f32) -> vec4<f32> {
    let bank = ec_liquid_bank(world, current, liquid_material, liquid_coverage);
    return vec4<f32>(bank.weight, floor(world.xz) + vec2<f32>(bank.offset), 0.0);
}
fn color_sample(value: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(texture_color_rgb(value.rgb), value.a);
}
fn cc_color(cell: vec2<i32>, uv: vec2<f32>) -> vec4<f32> {
    let tile = atlas_read_meta(cell.x, cell.y);
    let gradients = LandGradients(vec2<f32>(0.0), vec2<f32>(0.0));
    let base = sample_tile_albedo_grad(uv, tile, gradients.dx, gradients.dy);
    return vec4<f32>(blend_cc_terrain_transitions(base, tile, cell, uv, gradients), 1.0);
}
@compute @workgroup_size(1)
fn main() {
    let slot = EcLiquidSlot(true, 1, vec2<u32>(1u), vec2<u32>(2u), 1.0);
    samples[0] = ec_liquid_sample(atlas, linear_sampler, slot, vec2<f32>(0.5), true, true);
    samples[1] = color_sample(ec_liquid_sample(atlas, linear_sampler, slot, vec2<f32>(0.5), true, true));
    samples[2] = ec_liquid_sample(atlas, linear_sampler, slot, vec2<f32>(0.0, 0.25), true, true);
    samples[3] = ec_liquid_sample(atlas, linear_sampler, slot, vec2<f32>(0.0, 0.25), true, false);
    samples[4] = ec_liquid_sample(atlas, linear_sampler, slot, vec2<f32>(0.49, 0.25), false, true);
    samples[5] = ec_liquid_sample(atlas, linear_sampler, slot, vec2<f32>(-0.25, 0.25), true, true);
    samples[6] = ec_liquid_sample(atlas, linear_sampler, slot, vec2<f32>(0.75, 0.25), true, true);
    let single = EcLiquidSlot(true, 1, vec2<u32>(1u), vec2<u32>(1u), 1.0);
    samples[7] = ec_liquid_sample(atlas, linear_sampler, single, vec2<f32>(0.0), true, true);
    samples[8] = ec_liquid_sample(atlas, linear_sampler, slot, vec2<f32>(0.0), true, true);
    samples[9] = ec_liquid_sample(atlas, linear_sampler, slot, vec2<f32>(1.0), true, false);
    samples[10] = color_sample(ec_liquid_sample(atlas, linear_sampler, slot, vec2<f32>(0.0, 0.25), true, true));
    samples[11] = color_sample(ec_liquid_sample(atlas, linear_sampler, slot, vec2<f32>(0.0, 0.25), true, false));
    samples[12] = color_sample(ec_liquid_sample(atlas, linear_sampler, slot, vec2<f32>(0.49, 0.25), false, true));
    samples[13] = color_sample(ec_liquid_sample(atlas, linear_sampler, slot, vec2<f32>(0.0), true, true));
    // The original meshes have no normal stream: reflecting about zero leaves
    // the view direction intact. A fabricated horizontal normal changes Y.
    samples[14] = vec4<f32>(ec_liquid_reflection_uv(vec3<f32>(0.0, -3.0, -4.0)), 0.0, 0.0);
    samples[15] = vec4<f32>(ec_liquid_reflection_uv(vec3<f32>(6.0, -6.0, -3.0)), 0.0, 0.0);
    samples[16] = vec4<f32>(ec_liquid_reflection_uv(vec3<f32>(0.0)), 0.0, 0.0);
    // This layer uses the production native-texel padding helper, as in tex_aux_ec.
    let auxiliary = EcLiquidSlot(true, 2, vec2<u32>(0u), vec2<u32>(2u), 1.0);
    samples[17] = ec_liquid_sample(atlas, linear_sampler, auxiliary, vec2<f32>(0.5), true, true);
    samples[18] = ec_liquid_sample(atlas, linear_sampler, auxiliary, vec2<f32>(0.0, 0.25), true, true);
    samples[19] = ec_liquid_sample(atlas, linear_sampler, auxiliary, vec2<f32>(0.0, 0.25), true, false);
    samples[20] = ec_liquid_sample(atlas, linear_sampler, auxiliary, vec2<f32>(0.49, 0.25), false, true);
    samples[21] = ec_liquid_sample(atlas, linear_sampler, auxiliary, vec2<f32>(-0.25, 0.25), true, true);
    samples[22] = ec_liquid_sample(atlas, linear_sampler, auxiliary, vec2<f32>(1.0), true, false);
    samples[23] = ec_liquid_sample(atlas, linear_sampler, auxiliary, vec2<f32>(0.375, 0.25), true, false);
    samples[24] = ec_liquid_sample(atlas, linear_sampler, auxiliary, vec2<f32>(0.0), true, true);
    let base = vec4<f32>(0.2, 0.4, 0.6, 0.25);
    samples[25] = apply_ec_item_surface(base, atlas, surface_lookup, linear_sampler,
        vec4<u32>(1u, 7u, 0u, 0u), vec2<f32>(0.5), vec2<f32>(0.0), true, true);
    samples[26] = apply_ec_item_surface(base, atlas, surface_lookup, linear_sampler,
        vec4<u32>(1u, 1u, 0u, 0u), vec2<f32>(0.5), vec2<f32>(0.0), true, true);
    samples[27] = apply_ec_item_surface(base, atlas, surface_lookup, linear_sampler,
        vec4<u32>(1u, 0u, 0u, 0u), vec2<f32>(0.5), vec2<f32>(0.0), true, true);
    samples[28] = apply_ec_item_surface(base, atlas, surface_lookup, linear_sampler,
        vec4<u32>(0u), vec2<f32>(0.5), vec2<f32>(0.0), true, true);
    samples[29] = vec4<f32>(ec_liquid_reflection_uv(ec_liquid_original_view(vec3<f32>(0.0))), 0.0, 0.0);
    samples[30] = vec4<f32>(ec_liquid_reflection_uv(ec_liquid_original_view(vec3<f32>(1.0, 0.0, 0.0))), 0.0, 0.0);
    samples[31] = vec4<f32>(ec_liquid_reflection_uv(ec_liquid_original_view(vec3<f32>(0.0, 0.0, 1.0))), 0.0, 0.0);
    samples[32] = vec4<f32>(ec_liquid_reflection_uv(ec_liquid_original_view(vec3<f32>(0.0, 1.0, 0.0))), 0.0, 0.0);
    let lit = vec4<f32>(0.4, 0.3, 0.2, 0.8);
    samples[33] = apply_ec_item_liquid(lit, atlas, item_lookup, linear_sampler, 0u,
        vec2<f32>(0.5), vec2<f32>(0.0), 0.0, false, vec2<f32>(0.0));
    samples[34] = apply_ec_item_liquid(lit, atlas, item_lookup, linear_sampler, 1u,
        vec2<f32>(0.5), vec2<f32>(0.0), 0.0, false, vec2<f32>(0.0));
    samples[35] = apply_ec_item_liquid(lit, atlas, item_lookup, linear_sampler, 2u,
        vec2<f32>(0.5), vec2<f32>(0.0), 0.0, false, vec2<f32>(0.0));
    samples[36] = vec4<f32>(ec_item_quad_screen(vec2<f32>(0.0)), 0.0, 1.0);
    samples[37] = vec4<f32>(ec_item_quad_screen(vec2<f32>(1.0, 0.0)), 0.0, 1.0);
    samples[38] = vec4<f32>(ec_item_quad_screen(vec2<f32>(0.0, 1.0)), 0.0, 1.0);
    samples[39] = vec4<f32>(ec_item_quad_screen(vec2<f32>(1.0)), 0.0, 1.0);
    samples[40] = vec4<f32>(ec_item_quad_world(vec3<f32>(10.0, 20.0, 30.0), vec2<f32>(0.0),
        vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), 0.5), 1.0);
    samples[41] = vec4<f32>(ec_item_quad_world(vec3<f32>(10.0, 20.0, 30.0), vec2<f32>(1.0),
        vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), 0.5), 1.0);
    // Coverage can filter independently of nearest albedo in Enhanced styling.
    samples[42] = apply_ec_item_surface(base, atlas, surface_lookup, linear_sampler,
        vec4<u32>(1u, 7u, 0u, 0u), vec2<f32>(0.5), vec2<f32>(0.0), false, true);
    let liquid = bank_fixture_tile(10u, 3.0, 4u, 2u);
    let rock = bank_fixture_tile(2u, 4.0, 0u, 2u);
    samples[43] = bank_result(vec3<f32>(10.9, 3.0, 10.5), liquid, 500u, 1.0);
    samples[44] = bank_result(vec3<f32>(10.9, 3.2, 10.5), liquid, 500u, 0.8);
    samples[45] = bank_result(vec3<f32>(10.999, 2.975, 10.5), liquid, 500u, 0.8);
    samples[46] = bank_result(vec3<f32>(20.9, 3.2, 20.5), liquid, 500u, 0.8);
    samples[47] = bank_result(vec3<f32>(11.1, 4.0, 10.5), rock, 500u, 0.8);
    samples[48] = bank_result(vec3<f32>(11.2, 4.0, 11.1), rock, 500u, 0.8);
    samples[49] = bank_result(vec3<f32>(11.1, 4.0, 10.5), rock, 600u, 0.8);
    samples[50] = bank_result(vec3<f32>(9.1, 2.0, 10.5), bank_fixture_tile(4u, 2.0, 0u, 2u), 500u, 0.8);
    samples[51] = bank_result(vec3<f32>(10.9, 3.2, 10.5), bank_fixture_tile(99u, 3.0, 0u, 3u), 500u, 0.8);
    // Coverage's bilinear footprint reaches two cells in either direction.
    samples[52] = bank_result(vec3<f32>(12.01, 4.0, 10.5), rock, 500u, 0.8);
    samples[53] = bank_result(vec3<f32>(8.99, 4.0, 10.5), rock, 500u, 0.8);
    samples[54] = bank_result(vec3<f32>(12.01, 4.0, 12.01), rock, 500u, 0.8);
    samples[55] = bank_result(vec3<f32>(8.99, 4.0, 8.99), rock, 500u, 0.8);
    samples[56] = bank_result(vec3<f32>(13.01, 4.0, 10.5), rock, 500u, 0.8);
    // Blend through the crust plane, with no lava on a fully raised bank.
    samples[57] = bank_result(vec3<f32>(11.1, 3.0, 10.5), rock, 500u, 0.8);
    samples[58] = bank_result(vec3<f32>(11.1, 2.9, 10.5), rock, 500u, 0.8);
    samples[59] = bank_result(vec3<f32>(10.999, 3.0, 10.5), liquid, 500u, 0.8);
    samples[60] = bank_result(vec3<f32>(10.5, 3.0, 10.5), liquid, 500u, 1.0);
    // Ease only raised EC banks; liquid planes, other terrain and CC stay pinned.
    samples[61] = vec4<f32>(ec_bank_vertex(vec2<i32>(10, 10), liquid), 0.0);
    samples[62] = vec4<f32>(ec_bank_vertex(vec2<i32>(11, 10), rock), 0.0);
    samples[63] = vec4<f32>(ec_bank_vertex(vec2<i32>(20, 20), rock), 0.0);
    samples[64] = vec4<f32>(ec_bank_vertex(vec2<i32>(11, 10), bank_fixture_tile(2u, 4.0, 0u, 4u)), 0.0);
    samples[65] = vec4<f32>(ec_bank_vertex(vec2<i32>(9, 9), bank_fixture_tile(3u, 5.0, 0u, 2u)), 0.0);
    samples[66] = vec4<f32>(ec_bank_vertex(vec2<i32>(10, 11), bank_fixture_tile(11u, 3.0, 4u, 2u)), 0.0);
    samples[67] = bank_result(vec3<f32>(11.1, 2.975, 10.5), rock, 500u, 0.8);
    samples[68] = bank_result(vec3<f32>(10.5, 3.0, 10.5), liquid, 500u, 0.8);
    // Flat marsh/substrate coverage must not turn into a dry bank at equal Z.
    let level_solid = bank_fixture_tile(4u, 3.0, 0u, 2u);
    samples[69] = bank_result(vec3<f32>(11.1, 3.0, 10.5), level_solid, 500u, 0.8);
    samples[70] = bank_result(vec3<f32>(11.1, 3.1, 10.5), level_solid, 500u, 0.8);
    samples[71] = bank_result(vec3<f32>(11.1, 3.0, 10.5), bank_fixture_tile(4u, 2.0, 0u, 2u), 500u, 0.8);
    // Static ground patches expose map terrain only at unoccupied boundaries.
    samples[72] = vec4<f32>(static_surface_coverage(vec2<f32>(0.0), 255u), 0.0, 0.0, 0.0);
    samples[73] = vec4<f32>(static_surface_coverage(vec2<f32>(0.0, 0.5), 247u), 0.0, 0.0, 0.0);
    samples[74] = vec4<f32>(static_surface_coverage(vec2<f32>(0.41, 0.5), 247u), 0.0, 0.0, 0.0);
    samples[75] = vec4<f32>(static_surface_coverage(vec2<f32>(0.0), 254u), 0.0, 0.0, 0.0);
    samples[76] = vec4<f32>(static_surface_coverage(vec2<f32>(0.25), 254u), 0.0, 0.0, 0.0);
    samples[77] = vec4<f32>(static_surface_coverage(vec2<f32>(0.5), 0u), 0.0, 0.0, 0.0);
    // Adjacent edge cells meet opaquely; a missing diagonal cannot fade the center.
    samples[78] = vec4<f32>(static_surface_coverage(vec2<f32>(1.0, 0.5), 247u), 0.0, 0.0, 0.0);
    samples[79] = vec4<f32>(static_surface_coverage(vec2<f32>(0.0, 0.5), 239u), 0.0, 0.0, 0.0);
    samples[80] = vec4<f32>(static_surface_coverage(vec2<f32>(0.5), 254u), 0.0, 0.0, 0.0);
    samples[81] = cc_color(vec2<i32>(40, 40), vec2<f32>(0.5));
    samples[82] = cc_color(vec2<i32>(40, 40), vec2<f32>(1.0, 0.5));
    samples[83] = cc_color(vec2<i32>(41, 40), vec2<f32>(0.0, 0.5));
    samples[84] = cc_color(vec2<i32>(40, 40), vec2<f32>(1.0));
    samples[85] = cc_color(vec2<i32>(41, 41), vec2<f32>(0.0));
    // A quarter of a tile in from the seam the boundary's ramp has not begun: the owner's texture alone.
    samples[86] = cc_color(vec2<i32>(40, 40), vec2<f32>(0.75, 0.5));
    samples[87] = cc_color(vec2<i32>(50, 50), vec2<f32>(1.0, 0.5));
    samples[88] = cc_color(vec2<i32>(60, 50), vec2<f32>(1.0, 0.5));
    samples[89] = cc_color(vec2<i32>(70, 50), vec2<f32>(1.0, 0.5));
    samples[90] = cc_color(vec2<i32>(80, 50), vec2<f32>(1.0, 0.5));
    samples[91] = cc_color(vec2<i32>(90, 50), vec2<f32>(1.0, 0.5));
    samples[92] = cc_color(vec2<i32>(100, 50), vec2<f32>(1.0, 0.5));
    samples[93] = cc_color(vec2<i32>(51, 50), vec2<f32>(0.0, 0.5));
    samples[94] = cc_color(vec2<i32>(81, 50), vec2<f32>(0.0, 0.5));
    // The built surface keeps its edge.
    samples[95] = cc_color(vec2<i32>(40, 40), vec2<f32>(0.0, 0.5));
    samples[96] = cc_color(vec2<i32>(41, 40), vec2<f32>(0.0, 1.0));
    samples[97] = cc_color(vec2<i32>(40, 41), vec2<f32>(1.0, 0.0));
    // Inside the boundary's ramp, 0.06 tile either side of the edge, at weight 0.28175 for the far cell: the UV-coded
    // artwork shows the neighbour's texels mirrored across the edge, its own side's, not clamped nor wrapped.
    samples[98] = cc_color(vec2<i32>(110, 50), vec2<f32>(0.94, 0.5));
    samples[99] = cc_color(vec2<i32>(111, 50), vec2<f32>(0.06, 0.5));
    // Item water uses its own map indices/UV sets, not a terrain payload.
    // Distinct bump/reflection alpha catches using surface alpha as coverage.
    for (var index = 0u; index < 11u; index++) {
        let graph = select(min(index, 8u), 9u, index == 10u);
        samples[100u + index] = sample_ec_item_water(atlas, surface_lookup, linear_sampler,
            vec4<u32>(7u + graph * 8u, 16u, 0u, 0u), vec2<f32>(0.75, 0.25),
            vec2<f32>(0.25, 0.75), vec2<f32>(0.0, 1.0), 0.25, index == 9u, 0.5, 0.0);
    }
    for (var index = 0u; index < 6u; index++) {
        let input = projection_inputs[index];
        samples[111u + index] = camera_relative_world_to_clip(input.origin.xyz, input.offset.xyz) * input.offset.w;
    }
    // The environment's coordinate: the constant 1 times the reflection's part along the sight.
    samples[117] = vec4<f32>(ec_liquid_environment_uv(vec2<f32>(0.0), 1.0),
        ec_liquid_environment_uv(vec2<f32>(0.6, 0.0), 1.0));
    samples[118] = vec4<f32>(ec_liquid_environment_uv(vec2<f32>(0.0, -0.6), 2.5),
        ec_liquid_environment_uv(vec2<f32>(1.0, 0.0), 1.0));
    // The item water of graph 0, then the land's liquids of techniques 0, 1 and 2, off the reflection's centre.
    let off_centre = vec2<f32>(0.8, 0.0);
    samples[119] = sample_ec_item_water(atlas, surface_lookup, linear_sampler, vec4<u32>(7u, 16u, 0u, 0u),
        vec2<f32>(0.75, 0.25), vec2<f32>(0.25, 0.75), off_centre, 0.0, false, 1.0, 0.0);
    // Their bump falls between two texels. Land id 3 has none.
    let between_texels = vec2<f32>(0.375, 0.75);
    for (var land_id = 0u; land_id < 4u; land_id++) {
        samples[120u + land_id] = sample_ec_liquid(atlas, land_lookup, linear_sampler, land_id,
            between_texels, vec2<f32>(0.1, 0.3), off_centre, 0.0, false, 0.0);
    }
    // The calm water of both, whose pixel spans several texels of the bump.
    samples[124] = sample_ec_liquid(atlas, land_lookup, linear_sampler, 0u,
        between_texels, vec2<f32>(0.1, 0.3), off_centre, 0.0, false, 4.0);
    samples[125] = sample_ec_item_water(atlas, surface_lookup, linear_sampler, vec4<u32>(7u, 16u, 0u, 0u),
        vec2<f32>(0.75, 0.25), vec2<f32>(0.25, 0.75), off_centre, 0.0, false, 1.0, 4.0);
    // The centre falls on a transparent texel, but the footprint covers part of its opaque neighbours.
    samples[126] = apply_ec_item_liquid(lit, atlas, item_lookup, linear_sampler, 0u,
        vec2<f32>(0.75), vec2<f32>(0.0), 0.0, false, vec2<f32>(1.0));
}
"#, "shaders/test/liquid_sampling_gpu.wesl"));
        let wgsl = shaders.get(0, shader_id(0), &[]).unwrap();
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("liquid sampling regression"),
            source: wgpu::ShaderSource::Wgsl(wgsl.as_str().into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None, layout: None, module: &module, entry_point: Some("main"),
            compilation_options: Default::default(), cache: None,
        });
        let atlas = device.create_texture(&wgpu::TextureDescriptor {
            label: None, size: wgpu::Extent3d { width: 4, height: 4, depth_or_array_layers: 3 },
            mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let pixels = [[0u8, 32, 64, 255], [64, 96, 128, 128], [128, 160, 192, 64], [255, 224, 32, 0]];
        let mut bytes = [255u8, 0, 255, 255].repeat(48);
        for (i, pixel) in pixels.iter().enumerate() {
            let offset = (16 + (1 + i / 2) * 4 + 1 + i % 2) * 4;
            bytes[offset..offset + 4].copy_from_slice(pixel);
        }
        let padded = super::aux_atlas::pad_aux_rgba(bytemuck::cast_slice(&pixels), 2, 2, 4, 4);
        bytes[32 * 4..].copy_from_slice(&padded);
        queue.write_texture(atlas.as_image_copy(), &bytes, wgpu::TexelCopyBufferLayout {
            offset: 0, bytes_per_row: Some(16), rows_per_image: Some(4),
        }, atlas.size());
        let view = atlas.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default()
        });
        // The lookups are a power of two wide, as the shaders address them (ec_liquid.wesl `ec_lookup_record`).
        const SURFACE_LOOKUP_WIDTH: u32 = 128;
        const ITEM_LOOKUP_WIDTH: u32 = 8;
        const LOOKUP_RECORD_BYTES: u32 = 16;
        let lookup_view = |width: u32, records: &[u8]| {
            let height = records.len() as u32 / (width * LOOKUP_RECORD_BYTES);
            let lookup = device.create_texture(&wgpu::TextureDescriptor {
                label: None, size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba32Uint,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            queue.write_texture(lookup.as_image_copy(), records, wgpu::TexelCopyBufferLayout {
                offset: 0, bytes_per_row: Some(width * LOOKUP_RECORD_BYTES), rows_per_image: Some(height),
            }, lookup.size());
            lookup.create_view(&wgpu::TextureViewDescriptor::default())
        };
        let mut records = vec![[0u32; 4], [2, 2, 2, 0], [1.0f32.to_bits(), 0, 0, 0],
            [2, 2, 2, 0], [1.0f32.to_bits(), 0, 0, 0], [0; 4], [0; 4]];
        for graph in 0..10 {
            records.extend([
                [2, 2, 2, u32::from(graph == 4)],
                [1.0f32.to_bits(), if graph == 8 { (-2.0f32).to_bits() } else { 0 }, 0, 0],
                [2, 2, 2, u32::from(graph == 6 || graph == 7)],
                [1.0f32.to_bits(), 0, 0, if graph == 5 || graph == 7 { 1 } else if graph == 6 { 2 } else { 0 }],
                [if (1..=3).contains(&graph) || graph == 9 { 2 } else { 0 }, 2, 2, u32::from(graph != 9)],
                [1.0f32.to_bits(), 0, 0, if graph == 1 || graph == 9 { 1 } else if graph == 2 { 2 } else { 0 }],
                [0, 0, (if graph == 9 { 0.5f32 } else { 1.0f32 }).to_bits(), (if graph == 9 { 0.5f32 } else { 1.0f32 }).to_bits()],
                // The bump mean, read by the calm water alone.
                [0; 4],
            ]);
        }
        records.resize(SURFACE_LOOKUP_WIDTH as usize, [0; 4]);
        let surface_view = lookup_view(SURFACE_LOOKUP_WIDTH, bytemuck::cast_slice(&records));
        let params = [1.0f32.to_bits(), 0, 0, 0];
        let mut records = vec![[2u32, 2, 2, 1], params, [2, 2, 2, 2], params, [2, 2, 2, 0], params];
        records.resize(ITEM_LOOKUP_WIDTH as usize, [0; 4]);
        let item_view = lookup_view(ITEM_LOOKUP_WIDTH, bytemuck::cast_slice(&records));
        // Land ids 0 to 2: the liquid of that technique, its bump and its surface both the guarded texels of layer 1.
        // Id 3: that of technique 1 without a bump.
        let land_records = super::LAND_PAGE_LOOKUP_TILE_CAPACITY * super::LAND_PAGE_LOOKUP_ROLE_COUNT;
        let mut records = vec![0u8; (land_records * LOOKUP_RECORD_BYTES) as usize];
        // Layer 1, repeated every world unit (8.8 fixed point), at texel (1, 1), 2 by 2.
        let slot = [(256 << 16) | 1, 1, 1, (2 << 16) | 2];
        for (land_id, technique, bump) in [(0, 0, slot), (1, 1, slot), (2, 2, slot), (3, 1, [0; 4])] {
            for (role, values) in [(super::LAND_PAGE_LOOKUP_ROLE_NORMAL, bump),
                (super::LAND_PAGE_LOOKUP_ROLE_ANIMATED, slot),
                (super::LAND_PAGE_LOOKUP_ROLE_LIQUID_PARAMS, [technique, 0, 0, super::LIQUID_PARAMS_FROM_SOURCE])] {
                super::write_land_lookup_entry(&mut records, land_id, role, values);
            }
        }
        let land_view = lookup_view(super::LAND_PAGE_LOOKUP_WIDTH, &records);
        let result_size = 127 * 16;
        let output = device.create_buffer(&wgpu::BufferDescriptor {
            label: None, size: result_size, mapped_at_creation: false,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        });
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: None, size: result_size, mapped_at_creation: false,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        // Match the runtime's uniform view. A constant view lets the driver
        // fold the tiny offset into its large literal camera translation.
        let projection_view = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("projection view"), size: 3 * 64 + 16, mapped_at_creation: false,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let matrices = [
            bevy::math::Mat4::from_translation(bevy::math::Vec3::splat(8192.0)).to_cols_array(),
            bevy::math::Mat4::from_translation(bevy::math::Vec3::splat(-8192.0)).to_cols_array(),
            bevy::math::Mat4::IDENTITY.to_cols_array(),
        ];
        queue.write_buffer(&projection_view, 0, bytemuck::cast_slice(&matrices));
        // A 1024-pixel viewport: the 1/64 px snap grid is 1/32768 in clip units, so the
        // sub-ULP cases above stay exact and only the off-grid case below is rounded.
        let viewport_px = 1024.0f32;
        queue.write_buffer(&projection_view, 3 * 64, bytemuck::cast_slice(&[0.0, 0.0, viewport_px, viewport_px]));
        // Geometry is uploaded independently, as with real mesh/instance data.
        // Shader-literal origin rebasing can be folded before the helper call.
        let projection_vertices = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("projection inputs"), size: 6 * 32, mapped_at_creation: false,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        });
        let tiny = 1.0f32 / 32768.0;
        let inputs = [
            [8192.0, 8192.0, 8192.0, 0.0, tiny, tiny, tiny, 32768.0],
            [8192.0, 8192.0, 8192.0, 0.0, -tiny, -tiny, -tiny, 32768.0],
            [8196.0, 8184.0, 8208.0, 0.0, 0.25, 0.5, 0.75, 1.0],
            [8192.0, 8192.0, 8192.0, 0.0, 0.0, 0.0, 0.0, 1.0],
            [8200.0, 8192.0, 8200.0, 0.0, -8.0 + tiny, tiny, -8.0 + tiny, 32768.0],
            // 0.512 px from the centre snaps to 33/64 px on screen; depth is not snapped.
            [8192.0, 8192.0, 8192.0, 0.0, 0.001, 0.001, 0.001, 32768.0],
        ];
        queue.write_buffer(&projection_vertices, 0, bytemuck::cast_slice(&inputs));
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None, layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: output.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&sampler) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&surface_view) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&item_view) },
                wgpu::BindGroupEntry { binding: 5, resource: projection_view.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 6, resource: projection_vertices.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(&land_view) },
            ],
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bindings, &[]);
            pass.dispatch_workgroups(1, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&output, 0, &readback, 0, result_size);
        queue.submit([encoder.finish()]);
        let (sender, receiver) = std::sync::mpsc::channel();
        readback.slice(..).map_async(wgpu::MapMode::Read, move |result| { sender.send(result).unwrap(); });
        device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(std::time::Duration::from_secs(20)),
        }).unwrap();
        receiver.recv_timeout(std::time::Duration::from_secs(5)).unwrap().unwrap();
        let mapped = readback.slice(..).get_mapped_range().unwrap();
        let actual: &[[f32; 4]] = bytemuck::cast_slice(&mapped);
        // The liquids' samples, whose taps fall between the texels: the hardware weighs those in steps of 1/256.
        const FILTERED_LIQUIDS: [std::ops::Range<usize>; 2] = [100..111, 119..126];
        const HARDWARE_FILTER_TOLERANCE: f32 = 1.0 / 256.0;
        let normalized = pixels.map(|pixel| pixel.map(|channel| f32::from(channel) / 255.0));
        let mean = |values: &[[f32; 4]]| std::array::from_fn::<_, 4, _>(|channel| {
            values.iter().map(|pixel| pixel[channel]).sum::<f32>() / values.len() as f32
        });
        let decode = |pixel: [f32; 4]| std::array::from_fn(|channel| {
            let value = pixel[channel];
            if channel == 3 { value } else if value <= 0.04045 { value / 12.92 }
            else { ((value + 0.055) / 1.055).powf(2.4) }
        });
        let linear = normalized.map(decode);
        let mask = mean(&normalized);
        let encoded_base = [0.2f32, 0.4, 0.6].map(|v| 1.055 * v.powf(1.0 / 2.4) - 0.055);
        // ASM binds source1 to TEMP, source2 to alpha, then source0 to COLOR.
        // Distinct source RGB and alpha make a positional-stage mistake observable.
        let separate_bases = decode([
            mask[0] * (1.0 - mask[3]) + encoded_base[0] * mask[3],
            mask[1] * (1.0 - mask[3]) + encoded_base[1] * mask[3],
            mask[2] * (1.0 - mask[3]) + encoded_base[2] * mask[3], 1.0,
        ]);
        let quarter = std::array::from_fn(|channel| normalized[0][channel] * 0.75 + normalized[1][channel] * 0.25);
        // Independently construct the documented row-major camera matrix.
        let tilt = std::f64::consts::FRAC_PI_4 - 0.001;
        let (sin_tilt, cos_tilt) = tilt.sin_cos();
        let (sin_roll, cos_roll) = 0.05f64.sin_cos();
        let original_uv = |x: f64, height: f64, map_y: f64| {
            let right = sin_tilt * x - cos_tilt * map_y;
            let raw_z = height / f64::from(crate::world::coords::UO_Z_TO_WORLD_SCALE);
            let up = -cos_tilt * cos_roll * x - sin_tilt * cos_roll * map_y + raw_z * 0.12856454;
            let forward = 10.0 - cos_tilt * sin_roll * x - sin_tilt * sin_roll * map_y;
            let length = (right * right + up * up + forward * forward).sqrt();
            [(right / length) as f32, (up / length) as f32, 0.0, 0.0]
        };
        let mut expected = vec![mean(&normalized), decode(mask), mean(&normalized[..2]),
            normalized[0], normalized[0], normalized[1], normalized[1], normalized[0],
            mean(&normalized), normalized[3], decode(mean(&normalized[..2])), linear[0], linear[0], decode(mask),
            [0.0, -0.6, 0.0, 0.0], [2.0 / 3.0, -2.0 / 3.0, 0.0, 0.0], [0.0; 4],
            mask, mean(&normalized[..2]), normalized[0], normalized[0], normalized[1], normalized[3], quarter, mask,
            [0.2, 0.4, 0.6, mask[3]], [0.2, 0.4, 0.6, 1.0], separate_bases, [0.2, 0.4, 0.6, 0.25],
            original_uv(0.0, 0.0, 0.0), original_uv(1.0, 0.0, 0.0),
            original_uv(0.0, 0.0, 1.0), original_uv(0.0, 1.0, 0.0),
            [0.4 * mask[0], 0.3 * mask[1], 0.2 * mask[2], mask[3]],
            [0.4 * (1.0 - mask[3]) + mask[0] * mask[3],
             0.3 * (1.0 - mask[3]) + mask[1] * mask[3],
             0.2 * (1.0 - mask[3]) + mask[2] * mask[3], 0.8],
            [(0.4 + mask[0]).min(1.0), (0.3 + mask[1]).min(1.0), (0.2 + mask[2]).min(1.0), mask[3]],
            [0.707105, 1.4742099, 0.0, 1.0], [1.4742099, 0.707105, 0.0, 1.0],
            [-0.06, 0.707105, 0.0, 1.0], [0.707105, -0.06, 0.0, 1.0],
            [11.207105, 20.737105, 31.5, 1.0], [11.207105, 19.97, 31.5, 1.0], [0.2, 0.4, 0.6, mask[3]],
            [0.0, 10.0, 10.0, 0.0], [1.0, 11.0, 10.0, 0.0], [0.5, 11.0, 10.0, 0.0],
            [0.0, 20.0, 20.0, 0.0], [1.0, 11.0, 10.0, 0.0], [1.0, 11.0, 11.0, 0.0],
            [0.0, 11.0, 10.0, 0.0], [0.0, 9.0, 10.0, 0.0], [0.0, 10.0, 10.0, 0.0],
            [1.0, 12.0, 10.0, 0.0], [1.0, 8.0, 10.0, 0.0], [1.0, 12.0, 12.0, 0.0],
            [1.0, 8.0, 8.0, 0.0], [0.0, 13.0, 10.0, 0.0],
            [1.0, 11.0, 10.0, 0.0], [0.0, 11.0, 10.0, 0.0], [1.0, 11.0, 10.0, 0.0], [0.0, 10.0, 10.0, 0.0],
            [0.0, 3.0, 0.0, 0.0], [0.0, 3.85, 0.0, 0.0], [0.0, 4.0, 0.0, 0.0],
            [0.0, 4.0, 0.0, 0.0], [0.0, 4.85, 0.0, 0.0], [0.25, 3.0, -0.25, 0.0],
            [0.5, 11.0, 10.0, 0.0], [0.0, 11.0, 10.0, 0.0],
            [0.0, 11.0, 10.0, 0.0], [1.0, 11.0, 10.0, 0.0], [0.0, 11.0, 10.0, 0.0],
            [1.0, 0.0, 0.0, 0.0], [0.0; 4], [0.5, 0.0, 0.0, 0.0],
            [0.0; 4], [0.75, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 1.0], [0.5, 0.5, 0.0, 1.0], [0.5, 0.5, 0.0, 1.0],
            [0.5, 0.5, 0.25, 1.0], [0.5, 0.5, 0.25, 1.0], [1.0, 0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0],
            [0.5, 0.5, 0.25, 1.0], [0.5, 0.5, 0.25, 1.0],
            [0.735155, 0.140875, 0.0, 1.0], [0.324845, 0.359125, 0.0, 1.0]];
        // The bilinear tap at `uv` of the 2 by 2 texels, repeated: every liquid's environment is filtered.
        let tap = |uv: [f32; 2]| {
            let at = uv.map(|coordinate| (coordinate * 2.0 - 0.5).rem_euclid(2.0));
            let [column, row] = at.map(|texel| texel as usize % 2);
            let [across, down] = at.map(f32::fract);
            std::array::from_fn::<_, 4, _>(|channel| {
                let of_row = |row: usize| normalized[row * 2 + column][channel] * (1.0 - across)
                    + normalized[row * 2 + 1 - column][channel] * across;
                of_row(row) * (1.0 - down) + of_row(1 - row) * down
            })
        };
        // The environment at `uv`, moved by `bump`'s red and green.
        let environment = |uv: [f32; 2], bump: [f32; 4]| tap([uv[0] + bump[0], uv[1] + bump[1]]);
        // An item water lit by half, with the alpha of its bump. The reflection of length 1, (0, 1), reads (0, 0 - 1).
        let water_base = |uv: [f32; 2], bump: [f32; 4]| {
            let surface = environment(uv, bump);
            [surface[0] * 0.5, surface[1] * 0.5, surface[2] * 0.5, bump[3]]
        };
        let reflected = [0.0, -1.0];
        let base = water_base(reflected, normalized[1]);
        let overlay = normalized[2];
        let multiply = std::array::from_fn(|channel| if channel == 3 { overlay[3] } else { base[channel] * overlay[channel] });
        let blend = std::array::from_fn(|channel| if channel == 3 { base[3] } else { base[channel] * (1.0 - overlay[3]) + overlay[channel] * overlay[3] });
        let add = std::array::from_fn(|channel| if channel == 3 { overlay[3] } else { (base[channel] + overlay[channel]).min(1.0) });
        expected.extend([decode(base), decode(multiply), decode(blend), decode(add),
            decode(water_base(reflected, normalized[2])), decode(water_base([0.75, 0.25], normalized[1])),
            decode(water_base([0.75, 0.25], normalized[1])), decode(water_base([0.25, 0.75], normalized[1])),
            decode(base), decode(water_base(reflected, normalized[0]))]);
        // Graph 9 reads a quarter of the image: its bump and its overlay, which do not repeat, clamp at the edge.
        let windowed = water_base(reflected, quarter);
        expected.push(decode(std::array::from_fn(|channel| if channel == 3 { quarter[3] }
            else { windowed[channel] * quarter[channel] })));
        expected.extend([[1.0, 1.0, 1.0, 32768.0], [-1.0, -1.0, -1.0, 32768.0],
            [4.25, -7.5, 16.75, 1.0], [0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 32768.0],
            [33.0, 33.0, 0.001 * 32768.0, 32768.0]]);
        expected.extend([[0.0, 1.0, 0.6, 0.8], [0.0, 1.04, 1.0, 0.0]]);
        // Off the centre, at (0.8, 0), the reflection's part along the sight is 0.6.
        let off_centre = [0.8, 0.6];
        let item_water = |surface: [f32; 4]| decode([surface[0], surface[1], surface[2], normalized[1][3]]);
        let bump = tap([0.375, 0.75]);
        // The calm water reads its environment at the reflection's centre, (0, 1): the corner of the four texels.
        let calm = mean(&normalized);
        expected.extend([item_water(environment(off_centre, normalized[1])), environment(off_centre, bump),
            environment([0.375, 0.75], bump), environment([0.1, 0.7], bump), bump, calm, item_water(calm)]);
        // Cursor geometry must keep matching the production bank shader. The
        // synthetic atlas above deliberately includes missing and Classic cells.
        use crate::render::picking::terrain_cursor::{bank_vertex, TerrainSample};
        use bevy::math::{IVec2, Vec2, Vec3};
        let tile = |height, ec_present, liquid| TerrainSample { height, ec_present, liquid };
        let fixture = |cell: IVec2| match (cell.x, cell.y) {
            (10, 10) | (10, 11) => tile(3.0, true, true),
            (11, 10) => tile(4.0, true, false), (9, 9) => tile(5.0, true, false),
            (9, 10) | (19, 20) => tile(2.0, true, false), _ => tile(0.0, false, false),
        };
        for (index, cell, current) in [(61, IVec2::new(10, 10), tile(3.0, true, true)),
            (62, IVec2::new(11, 10), tile(4.0, true, false)),
            (63, IVec2::new(20, 20), tile(4.0, true, false)),
            (64, IVec2::new(11, 10), tile(4.0, false, false)),
            (65, IVec2::new(9, 9), tile(5.0, true, false)),
            (66, IVec2::new(10, 11), tile(3.0, true, true))] {
            let read = |candidate| Some(if candidate == cell { current } else { fixture(candidate) });
            let cpu = bank_vertex(cell, Vec2::new(1.0, -1.0), &read).unwrap() - Vec3::new(cell.x as f32, 0.0, cell.y as f32);
            assert!((cpu - Vec3::from_slice(&actual[index][..3])).abs().max_element() < 0.0001, "bank cursor case {index}");
        }
        assert_eq!(actual.len(), expected.len() + 1);
        let wide_mask_alpha = (normalized[0][3] + 3.0 * (normalized[1][3] + normalized[2][3])) / 16.0;
        assert!((actual[expected.len()][3] - wide_mask_alpha).abs() < 0.001, "wide shoreline coverage");
        for (sample, (actual, expected)) in actual.iter().zip(expected).enumerate() {
            let tolerance = if FILTERED_LIQUIDS.iter().any(|samples| samples.contains(&sample)) {
                HARDWARE_FILTER_TOLERANCE
            } else {
                0.001
            };
            for channel in 0..4 {
                assert!((actual[channel] - expected[channel]).abs() < tolerance,
                    "sample {sample} channel {channel}: {} != {}", actual[channel], expected[channel]);
            }
        }
        drop(mapped);
        readback.unmap();
    });
}

// The liquids are filtered whatever Texture Smoothness is (ec_liquid.wesl `sample_ec_liquid`): no shader that draws one
// hands it the setting, and their own shaders do not read it. Nor does the function that draws the snow's glints.
#[test]
fn the_liquids_and_the_snows_glints_take_no_texture_smoothness() {
    const LAND: &str = include_str!("../../../../assets/shaders/world/land/main.wesl");
    const ART: &str = include_str!("../../../../assets/shaders/world/art/main.wesl");
    const GROUND: &str = include_str!("../../../../assets/shaders/world/art/ground.wesl");
    const LAND_SAMPLING: &str = include_str!("../../../../assets/shaders/world/land/sampling.wesl");
    let smoothness = ["enable_linear_filtering", "LAND_LINEAR_FILTERING"];
    let (_, glints) = LAND_SAMPLING.split_once("fn sample_ec_bump_environment(").expect("the snow's glints");
    let (glints, _) = glints.split_once("\n}\n").expect("the end of the function");
    for setting in smoothness {
        assert!(!glints.contains(setting), "{glints}");
    }
    for (source, call) in [(LAND, "sample_ec_liquid("), (ART, "sample_ec_item_water("), (GROUND, "sample_ec_liquid("),
        (GROUND, "apply_ec_item_liquid(")] {
        let start = source.find(call).unwrap_or_else(|| panic!("no call of `{call}`"));
        let (arguments, _) = source[start..].split_once(';').expect("the end of the call");
        for setting in smoothness {
            assert!(!arguments.contains(setting), "{arguments}");
        }
    }
    for source in [include_str!("../../../../assets/shaders/world/ec_liquid.wesl"),
        include_str!("../../../../assets/shaders/world/ec_item_liquid.wesl"),
        include_str!("../../../../assets/shaders/world/ec_item_water.wesl")] {
        for setting in smoothness {
            assert!(!source.contains(setting), "a liquid's shader reads `{setting}`");
        }
    }
}

// The calm water's bump mean, made once a bump when its atlas is packed (liquid_bump_mean.rs), is the mean the shader
// took at each pixel until 2026-12-08 to the bit: its 16 texel loads, on an RGBA8 and a BC7 array as the atlases hold
// them, for slots of even and odd extents. The lookup's record reads back as the same bits (`ec_liquid_bump_mean`).
#[test]
#[ignore = "requires a Vulkan adapter with BC textures; run explicitly for liquid sampling changes"]
fn liquid_bump_mean_matches_the_shader_taps_gpu() {
    use super::liquid_bump_mean::{liquid_bump_mean, noise_bytes, LayerTexels};
    use bevy::math::UVec2;
    use udd_assets::bc7::{encode_for_vram, preferred_bc7_encoder_backend, ImageExtent, RawImageFormat,
        VramTextureEncoding, BC7_BLOCK_BYTES, BC7_BLOCK_EDGE};
    const EDGE: u32 = 64;
    const LAYERS: u32 = 2;
    // (layer, origin, extent, BC7): whole layers, slots off the block grid, odd extents whose taps truncate.
    const SLOTS: [(u32, [u32; 2], [u32; 2], bool); 8] = [
        (0, [0, 0], [EDGE, EDGE], false), (1, [5, 9], [37, 53], false), (1, [12, 3], [6, 10], false),
        (0, [32, 32], [1, 1], false),
        (0, [0, 0], [EDGE, EDGE], true), (1, [5, 9], [37, 53], true), (1, [12, 3], [6, 10], true),
        (0, [33, 30], [31, 3], true),
    ];
    bevy::tasks::block_on(async {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = instance.request_adapter(&wgpu::RequestAdapterOptions::default()).await.unwrap();
        let (device, queue) = adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: wgpu::Features::TEXTURE_COMPRESSION_BC, ..Default::default()
        }).await.unwrap();
        let mut shaders = ShaderCache::<String, ()>::new((), |_, source, _| {
            let ShaderCacheSource::Wgsl(wgsl) = source else {
                return Err(ShaderCacheError::CreateShaderModule("expected WGSL".into()));
            };
            Ok(wgsl)
        });
        let shader_id = |value| AssetId::<Shader>::Uuid { uuid: Uuid::from_u128(value) };
        shaders.set_shader(shader_id(1), Shader::from_wesl(
            include_str!("../../../../assets/shaders/world/uo_coords.wesl"),
            "shaders/world/uo_coords.wesl",
        ));
        shaders.set_shader(shader_id(2), Shader::from_wesl(
            include_str!("../../../../assets/shaders/world/ec_liquid.wesl"),
            "shaders/world/ec_liquid.wesl",
        ));
        shaders.set_shader(shader_id(3), Shader::from_wesl(
            include_str!("../../../../assets/shaders/world/client_filter.wesl"),
            "shaders/world/client_filter.wesl",
        ));
        shaders.set_shader(shader_id(0), Shader::from_wesl(r#"
import package::shaders::world::ec_liquid::{EcLiquidSlot, ec_liquid_load, ec_liquid_bump_mean};
@group(0) @binding(0) var rgba_atlas: texture_2d_array<f32>;
@group(0) @binding(1) var bc7_atlas: texture_2d_array<f32>;
@group(0) @binding(2) var lookup: texture_2d<u32>;
// A slot a record: its layer, its origin and its extent as two halves each, 1 for the BC7 array.
@group(0) @binding(3) var<storage, read> slots: array<vec4<u32>>;
@group(0) @binding(4) var<storage, read_write> means: array<vec4<u32>>;

// The shader's bump mean until 2026-12-08.
fn taps_mean(atlas: texture_2d_array<f32>, slot: EcLiquidSlot) -> vec4<f32> {
    let taps = 4u;
    var sum = vec4<f32>(0.0);
    for (var y = 0u; y < taps; y++) {
        for (var x = 0u; x < taps; x++) {
            let texel = (vec2<f32>(f32(x), f32(y)) + vec2<f32>(0.5)) * vec2<f32>(slot.extent) / f32(taps);
            sum += ec_liquid_load(atlas, slot, floor(texel), true);
        }
    }
    return sum / f32(taps * taps);
}

@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let record = slots[id.x];
    let slot = EcLiquidSlot(true, i32(record.x), vec2<u32>(record.y & 0xffffu, record.y >> 16u),
        vec2<u32>(record.z & 0xffffu, record.z >> 16u), 1.0);
    var mean = taps_mean(rgba_atlas, slot);
    if (record.w == 1u) {
        mean = taps_mean(bc7_atlas, slot);
    }
    means[id.x * 2u] = bitcast<vec4<u32>>(mean);
    means[id.x * 2u + 1u] = bitcast<vec4<u32>>(ec_liquid_bump_mean(lookup, id.x));
}
"#, "shaders/test/liquid_bump_mean_gpu.wesl"));
        let wgsl = shaders.get(0, shader_id(0), &[]).unwrap();
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("liquid bump mean"),
            source: wgpu::ShaderSource::Wgsl(wgsl.as_str().into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None, layout: None, module: &module, entry_point: Some("main"),
            compilation_options: Default::default(), cache: None,
        });

        // Texels of no pattern a tap could hide in; each layer BC7-encoded as the packer does.
        let rgba = noise_bytes((EDGE * EDGE * LAYERS * 4) as usize);
        let extent = ImageExtent::new(EDGE, EDGE).unwrap();
        let layer_bytes = (EDGE * EDGE * 4) as usize;
        let bc7: Vec<u8> = rgba.chunks_exact(layer_bytes).flat_map(|layer| {
            encode_for_vram(layer, extent, RawImageFormat::Rgba8888,
                VramTextureEncoding::Bc7(preferred_bc7_encoder_backend())).unwrap().bytes().to_vec()
        }).collect();
        let size = wgpu::Extent3d { width: EDGE, height: EDGE, depth_or_array_layers: LAYERS };
        let array = |format, bytes: &[u8], bytes_per_row, rows_per_image| {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: None, size, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, view_formats: &[],
            });
            queue.write_texture(texture.as_image_copy(), bytes, wgpu::TexelCopyBufferLayout {
                offset: 0, bytes_per_row: Some(bytes_per_row), rows_per_image: Some(rows_per_image),
            }, size);
            texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default()
            })
        };
        let rgba_view = array(wgpu::TextureFormat::Rgba8Unorm, &rgba, EDGE * 4, EDGE);
        let bc7_view = array(wgpu::TextureFormat::Bc7RgbaUnorm, &bc7, EDGE / BC7_BLOCK_EDGE * BC7_BLOCK_BYTES as u32,
            EDGE / BC7_BLOCK_EDGE);

        let cpu: Vec<[u32; 4]> = SLOTS.iter().map(|&(layer, origin, extent, bc7_slot)| {
            let bytes = if bc7_slot { &bc7 } else { &rgba };
            let texels = LayerTexels::of_array(bytes, EDGE, EDGE, bc7_slot, layer).unwrap();
            liquid_bump_mean(texels, UVec2::from_array(origin), UVec2::from_array(extent)).unwrap().map(f32::to_bits)
        }).collect();
        let lookup = device.create_texture(&wgpu::TextureDescriptor {
            label: None, size: wgpu::Extent3d { width: SLOTS.len() as u32, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Uint,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(lookup.as_image_copy(), bytemuck::cast_slice(&cpu), wgpu::TexelCopyBufferLayout {
            offset: 0, bytes_per_row: Some(SLOTS.len() as u32 * 16), rows_per_image: Some(1),
        }, lookup.size());
        let lookup_view = lookup.create_view(&wgpu::TextureViewDescriptor::default());
        let slot_records: Vec<[u32; 4]> = SLOTS.iter().map(|&(layer, [x, y], [width, height], bc7_slot)| {
            [layer, x | y << 16, width | height << 16, u32::from(bc7_slot)]
        }).collect();
        let slots = device.create_buffer(&wgpu::BufferDescriptor {
            label: None, size: (slot_records.len() * 16) as u64, mapped_at_creation: false,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        });
        queue.write_buffer(&slots, 0, bytemuck::cast_slice(&slot_records));
        let result_size = (SLOTS.len() * 2 * 16) as u64;
        let output = device.create_buffer(&wgpu::BufferDescriptor {
            label: None, size: result_size, mapped_at_creation: false,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        });
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: None, size: result_size, mapped_at_creation: false,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        });
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None, layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&rgba_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&bc7_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&lookup_view) },
                wgpu::BindGroupEntry { binding: 3, resource: slots.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 4, resource: output.as_entire_binding() },
            ],
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bindings, &[]);
            pass.dispatch_workgroups(SLOTS.len() as u32, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&output, 0, &readback, 0, result_size);
        queue.submit([encoder.finish()]);
        let (sender, receiver) = std::sync::mpsc::channel();
        readback.slice(..).map_async(wgpu::MapMode::Read, move |result| { sender.send(result).unwrap(); });
        device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(std::time::Duration::from_secs(20)),
        }).unwrap();
        receiver.recv_timeout(std::time::Duration::from_secs(5)).unwrap().unwrap();
        let mapped = readback.slice(..).get_mapped_range().unwrap();
        let gpu: &[[[u32; 4]; 2]] = bytemuck::cast_slice(&mapped);
        for (index, ([taps, stored], expected)) in gpu.iter().zip(&cpu).enumerate() {
            assert_eq!(taps, expected, "slot {index} {:?}: the shader's taps {:?} != the packed mean {:?}",
                SLOTS[index], taps.map(f32::from_bits), expected.map(f32::from_bits));
            assert_eq!(stored, expected, "slot {index}: the lookup's record");
        }
        drop(mapped);
        readback.unmap();
    });
}
