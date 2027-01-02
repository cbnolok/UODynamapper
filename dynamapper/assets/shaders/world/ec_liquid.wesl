// Original UOWaterShader separates the static fallback (source 1) from the
// bump-environment surface (source 2). Both terrain and item water use this
// sampler so source selection, displacement, and color are owner-independent.

import package::shaders::world::uo_coords::UO_Z_TO_WORLD_SCALE;
import package::shaders::world::client_filter::{client_bilinear_rect, client_tap_texels};

// The land page lookup's rows per role (LAND_PAGE_LOOKUP_TILE_CAPACITY in
// land/land_bindings.wesl and render/assets/land.rs).
const LIQUID_LOOKUP_CAPACITY: u32 = 32768u;
// A lookup slot's page index bits (LAND_PAGE_LOOKUP_PAGE_INDEX_MASK in land/land_bindings.wesl and land.rs); the
// top bit of the low half is a material's flag.
const LIQUID_LOOKUP_PAGE_INDEX_MASK: u32 = 0x7fffu;
// UOWaterTerrainLayer::Draw (0x005988a0) sets item 0's texture translation
// (0x005101c0, NiTextureTransform translate + dirty flag) to t * tweaks[0..2].
// t is UOApplication +0x58, advanced each frame by the frame time in seconds
// (0x00482530: QPC milliseconds / 1000). Bevy's globals.time is also seconds.
const EC_WATER_CLIENT_TIME_PER_SECOND: f32 = 1.0;
// The water's detail (`ec_liquid_detail`): whole while a screen pixel spans at most EC_LIQUID_DETAIL_FULL_TEXELS of the
// bump's texels, gone from EC_LIQUID_DETAIL_NONE_TEXELS. The bump has one level: past a texel a pixel it aliases, and
// the environment it displaces scatters into bright specks, the more the farther the zoom. The water fades with its
// detail to its calm colour: the environment at the bump's mean (`ec_liquid_bump_mean`) and at the reflection's
// centre, the coordinate the far zooms take (ec_liquid_camera.wesl), one colour a material. At zoom 1 a pixel spans
// under a texel of the original water's bump; from about zoom 5.5 the water is calm.
const EC_LIQUID_DETAIL_FULL_TEXELS: f32 = 1.0;
const EC_LIQUID_DETAIL_NONE_TEXELS: f32 = 4.0;
// The role whose row holds the bump's mean (`ec_liquid_bump_mean`) on the EC atlas, the Classic texmaps' edge colours'
// on the Classic atlas (LAND_PAGE_LOOKUP_ROLE_BUMP_MEAN in render/assets/land.rs).
const LIQUID_LOOKUP_ROLE_BUMP_MEAN: u32 = 7u;
// The least rise toward the camera per unit of sight a level gradient divides by (`ec_liquid_level_gradient`), for a
// line of sight near the horizon.
const EC_LIQUID_LEVEL_MIN_SIGHT_RISE: f32 = 0.05;

struct EcLiquidSlot {
    present: bool,
    layer: i32,
    origin: vec2<u32>,
    extent: vec2<u32>,
    stretch: f32,
}

// The record at `index` of a lookup (the EC ones, the Classic land art's), its records laid row by row. Every lookup is
// a power of two wide (LOOKUP_WIDTH in render/assets/ec_item_surface.rs and ec_item_liquid.rs, LAND_PAGE_LOOKUP_WIDTH
// and CLASSIC_LAND_ART_LOOKUP_WIDTH in land.rs, 1 for a placeholder), so a mask and a shift find its texel: an integer
// division costs dozens of instructions on GPUs without a divider.
fn ec_lookup_record(lookup: texture_2d<u32>, index: u32) -> vec4<u32> {
    let width = textureDimensions(lookup).x;
    return textureLoad(lookup, vec2<i32>(i32(index & (width - 1u)), i32(index >> countTrailingZeros(width))), 0);
}

fn ec_liquid_slot(lookup: texture_2d<u32>, payload: u32, role: u32) -> EcLiquidSlot {
    let value = ec_lookup_record(lookup, role * LIQUID_LOOKUP_CAPACITY + payload);
    let extent = vec2<u32>(value.w & 0xffffu, value.w >> 16u);
    return EcLiquidSlot(all(extent > vec2<u32>(0u)), i32(value.x & LIQUID_LOOKUP_PAGE_INDEX_MASK), value.yz,
        extent, max(f32(value.x >> 16u) / 256.0, 0.01));
}

// `texel` holds whole numbers; it wraps as the client's taps do (`client_tap_texels`).
fn ec_liquid_load(atlas: texture_2d_array<f32>, slot: EcLiquidSlot,
                  texel: vec2<f32>, repeat: bool) -> vec4<f32> {
    let extent = vec2<i32>(slot.extent);
    var local = clamp(vec2<i32>(texel), vec2<i32>(0), extent - vec2<i32>(1));
    if (repeat) {
        local = client_tap_texels(texel, extent, true).first;
    }
    return textureLoad(atlas, vec2<i32>(slot.origin) + local, slot.layer, 0);
}

fn ec_liquid_sample(atlas: texture_2d_array<f32>, linear_sampler: sampler, slot: EcLiquidSlot,
                    uv: vec2<f32>, linear: bool, repeat: bool) -> vec4<f32> {
    let addressed_uv = select(clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0)), fract(uv), repeat);
    let local = addressed_uv * vec2<f32>(slot.extent);
    if (!linear) {
        return ec_liquid_load(atlas, slot, floor(local), repeat);
    }
    // EC page atlases use UNORM, matching the original disabled SRGBTEXTURE.
    // Hardware filters both encoded color and bump data in their authored domain.
    // Wrapped border footprints still need source-bounded explicit taps.
    let interior = all(local >= vec2<f32>(0.5)) && all(local <= vec2<f32>(slot.extent) - vec2<f32>(0.5));
    if (!repeat || interior) {
        let px = vec2<f32>(slot.origin) + clamp(local, vec2<f32>(0.5), vec2<f32>(slot.extent) - vec2<f32>(0.5));
        return textureSampleLevel(atlas, linear_sampler, px / vec2<f32>(textureDimensions(atlas)), slot.layer, 0.0);
    }
    // Here the source repeats, and its four texels wrap.
    return client_bilinear_rect(atlas, slot.layer, vec2<i32>(slot.origin), vec2<i32>(slot.extent), local, true, false);
}

// The world units a screen pixel spans on the level water, from its world xz's screen derivatives `world_dx` and
// `world_dy`, for the water's detail (`ec_liquid_detail`): the wider axis of their fwidth.
fn ec_liquid_footprint(world_dx: vec2<f32>, world_dy: vec2<f32>) -> f32 {
    let width = abs(world_dx) + abs(world_dy);
    return max(width.x, width.y);
}

// The world xz's screen derivative on the level water through a point, from the point's own world derivative
// `world_d` and its line of sight `toward_camera`: the point moved along its line of sight onto the level. A point
// that already moves along it between pixels, as a coarser land mesh's (land/main.wesl `land_full_detail_point`),
// keeps the level's footprint.
fn ec_liquid_level_gradient(world_d: vec3<f32>, toward_camera: vec3<f32>) -> vec2<f32> {
    return world_d.xz - toward_camera.xz * (world_d.y / max(toward_camera.y, EC_LIQUID_LEVEL_MIN_SIGHT_RISE));
}

// The water's detail at a pixel that spans `footprint` world units, of a bump `slot` repeated every `stretch` world units:
// 1 kept whole, 0 none (EC_LIQUID_DETAIL_FULL_TEXELS).
fn ec_liquid_detail(slot: EcLiquidSlot, footprint: f32, stretch: f32) -> f32 {
    let texels = footprint * f32(max(slot.extent.x, slot.extent.y)) / stretch;
    return 1.0 - smoothstep(EC_LIQUID_DETAIL_FULL_TEXELS, EC_LIQUID_DETAIL_NONE_TEXELS, texels);
}

// The mean of a bump's texels, the same for every pixel: the record at `index` of `lookup`, beside the bump's slot, as
// f32 bits. It is made once a bump when its atlas is packed, from the 16 texels this shader once loaded at each pixel
// (render/assets/land/liquid_bump_mean.rs).
fn ec_liquid_bump_mean(lookup: texture_2d<u32>, index: u32) -> vec4<f32> {
    return bitcast<vec4<f32>>(ec_lookup_record(lookup, index));
}

// How far a bump's texel displaces the coordinate of the surface it bumps, in textures. The original source
// (`authored`) is an unsigned DXT1 image. BUMPENVMAP consumes its sampled RG directly; expanding it as a signed normal
// doubles the displacement range instead of preserving the authored offsets. The original bump-environment matrix is
// identity. Keep the existing smaller perturbation only when no original animated surface is packed (`animated`).
fn ec_liquid_bump_offset(texel: vec2<f32>, authored: bool, animated: bool) -> vec2<f32> {
    return select(texel * 2.0 - vec2<f32>(1.0), texel, authored) * select(0.30, 1.0, animated);
}

fn ec_liquid_reflection_uv(view_position: vec3<f32>) -> vec2<f32> {
    // Both original liquid geometry owners omit the normal stream. Fixed-function
    // reflection with that zero normal reduces to the normalized view position.
    // Generate this at vertices and interpolate XY, before the source affine.
    return view_position.xy * inverseSqrt(max(dot(view_position, view_position), 1e-20));
}

// The environment coordinate of a camera reflection `reflection` (`ec_liquid_reflection_uv`). The client's texture
// matrix holds the constant 1 of `ec_liquid_texture_uv` in its third row, so it multiplies the coordinate's third
// component, which a generated reflection vector has (UOSA 4.0.102.3, 0x58e120-0x58e173). The vector has unit length,
// so that part, along the sight, follows from the other two: 1 at the reflection's centre, less away from it.
fn ec_liquid_environment_uv(reflection: vec2<f32>, stretch: f32) -> vec2<f32> {
    let along_sight = sqrt(max(1.0 - dot(reflection, reflection), 0.0));
    return vec2<f32>(reflection.x / stretch, along_sight - reflection.y / stretch);
}

fn ec_liquid_original_view(delta_world: vec3<f32>) -> vec3<f32> {
    // UOSA 0x471580: Rz(pi/2) * Rx(pi/4-.001) * Rz(.05), with
    // columns direction/up/right. Original world Z is negative map Y.
    // Height moves along camera up (0x4598d0/0x460650), not world Y.
    let right = vec2<f32>(0.706399321, -0.707813534);
    let up = vec2<f32>(-0.706928952, -0.705516506);
    let direction = vec2<f32>(-0.0353759324, -0.0353052512);
    return vec3<f32>(dot(right, delta_world.xz),
        dot(up, delta_world.xz) + (delta_world.y / UO_Z_TO_WORLD_SCALE) * 0.12856454,
        10.0 + dot(direction, delta_world.xz));
}

fn ec_liquid_world_uv(world_xz: vec2<f32>) -> vec2<f32> {
    // Original terrain stream 0 and item world-plane UVs follow (map X, -map Y).
    // Bevy world Z follows positive map Y; convert before the authored transform.
    return vec2<f32>(world_xz.x, -world_xz.y);
}

fn ec_liquid_texture_uv(uv: vec2<f32>, stretch: f32, scroll: vec2<f32>) -> vec2<f32> {
    // The source loader installs NiTextureTransform mode 2, scale 1/repetition.
    // With zero rotation its matrix maps (u,v) to (u/stretch+tx,1-v/stretch-ty). For a set of two coordinates: a
    // reflection takes `ec_liquid_environment_uv`.
    let transformed = uv / stretch + scroll;
    return vec2<f32>(transformed.x, 1.0 - transformed.y);
}

// A liquid's textures are always filtered, whatever Texture Smoothness is, as the client filters the land's (linear
// taps, no mip level: map flags 0x3100, UOSA 4.0.102.3, 0x461590). The client takes single texels for the item water's
// environment and its foam (0x45e231); here they are filtered too, or a pool of land and item water shows a border.
// `footprint`: the world units a screen pixel spans, for the water's detail (`ec_liquid_detail`).
fn sample_ec_liquid(atlas: texture_2d_array<f32>, lookup: texture_2d<u32>, linear_sampler: sampler,
                    payload: u32, world_xz: vec2<f32>, uv_zero: vec2<f32>, reflection_uv: vec2<f32>,
                    time: f32, animate: bool, footprint: f32) -> vec4<f32> {
    let fallback = ec_liquid_slot(lookup, payload, 0u);
    let normal = ec_liquid_slot(lookup, payload, 3u);
    let animated = ec_liquid_slot(lookup, payload, 4u);
    let params = ec_lookup_record(lookup, 5u * LIQUID_LOOKUP_CAPACITY + payload);
    var surface = fallback;
    var uv: vec2<f32>;
    var reflects = false;
    if (animated.present) {
        surface = animated;
        // Technique 1 retains the source's world UV set. Technique 2 forces
        // set 0: world UVs on terrain, local art UVs on items. The caller
        // supplies that stream in the original coordinate convention.
        // Original water's Technique 0 generates a camera reflection vector.
        reflects = params.x != 1u && params.x != 2u;
        if (reflects) {
            uv = ec_liquid_environment_uv(reflection_uv, animated.stretch);
        } else {
            let coordinates = select(uv_zero, ec_liquid_world_uv(world_xz), params.x == 1u);
            uv = ec_liquid_texture_uv(coordinates, animated.stretch, vec2<f32>(0.0));
        }
    } else {
        uv = world_xz / fallback.stretch;
    }
    if (!surface.present) { return vec4<f32>(0.0, 0.0, 0.0, 1.0); }
    if (!normal.present) {
        return ec_liquid_sample(atlas, linear_sampler, surface, uv, true, true);
    }
    // The calm coordinate and the bumps' strength are found where they are used: kept over the taps, they cost the
    // Classic land a step of registers, 16 waves in place of 18.
    let detail = ec_liquid_detail(normal, footprint, normal.stretch);
    var color = vec4<f32>(0.0);
    if (detail > 0.0) {
        var velocity = vec2<f32>(0.0, -1.0 / normal.stretch);
        if (params.w != 0u) {
            velocity = bitcast<vec2<f32>>(params.yz);
        }
        let scroll = velocity * select(0.0, time * EC_WATER_CLIENT_TIME_PER_SECOND, animate);
        var bump_uv = world_xz / normal.stretch + scroll;
        if (params.w != 0u) {
            bump_uv = ec_liquid_texture_uv(ec_liquid_world_uv(world_xz), normal.stretch, scroll);
        }
        let bump = ec_liquid_sample(atlas, linear_sampler, normal, bump_uv, true, true).rg;
        color = ec_liquid_sample(atlas, linear_sampler, surface,
            uv + ec_liquid_bump_offset(bump, params.w != 0u, animated.present), true, true);
    }
    if (detail < 1.0) {
        let bump = ec_liquid_bump_mean(lookup, LIQUID_LOOKUP_ROLE_BUMP_MEAN * LIQUID_LOOKUP_CAPACITY + payload).rg;
        // The calm water has the camera's reflection at its centre (EC_LIQUID_DETAIL_FULL_TEXELS).
        let calm_uv = select(uv, ec_liquid_environment_uv(vec2<f32>(0.0), surface.stretch), reflects);
        let calm = ec_liquid_sample(atlas, linear_sampler, surface,
            calm_uv + ec_liquid_bump_offset(bump, params.w != 0u, animated.present), true, true);
        color = mix(calm, color, detail);
    }
    return color;
}
