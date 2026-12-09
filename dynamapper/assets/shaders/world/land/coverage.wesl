// Original per-material 32x32 ownership masks, evaluated from the paged map.
// A bilinear mask footprint plus its one-cell expansion touches at most 4x4
// ownership cells. Keep every distinct material there and the chunk's base;
// this bound does not truncate the chunk's (up to 49) original material passes.
import package::shaders::world::land::land_bindings::{
    TileUniform, land_page_lookup, land_page_lookup_texel, LAND_PAGE_LOOKUP_TILE_CAPACITY, ec_terrain_bases, ec_terrain_stacks,
    LAND_PAGE_LOOKUP_PAGE_INDEX_MASK, LAND_PAGE_LOOKUP_FLAG_BUMP_ENVIRONMENT, TERRAIN_FLAG_BUMP_ENVIRONMENT,
};
import package::shaders::world::land::atlas::atlas_read_meta;
import package::shaders::world::land::transitions::terrain_never_blends;

const NO_MATERIAL: u32 = 0xffffffffu;

struct EcTerrainStack {
    layers: array<vec4<u32>, 17>,
    alpha: array<f32, 17>,
    count: u32,
}

fn ec_coverage_params(payload: u32) -> vec4<u32> {
    let index = 6u * LAND_PAGE_LOOKUP_TILE_CAPACITY + payload;
    let dims = textureDimensions(land_page_lookup);
    // Classic lookups have no EC coverage records.
    if (payload >= LAND_PAGE_LOOKUP_TILE_CAPACITY || index >= dims.x * dims.y) { return vec4<u32>(0u); }
    return textureLoad(land_page_lookup, land_page_lookup_texel(index), 0);
}

fn ec_material_at(cell: vec2<i32>) -> u32 {
    let tile = atlas_read_meta(cell.x, cell.y);
    // A cell that never blends (tile_atlas.rs TERRAIN_SHADER_FLAG_NEVER_BLENDS) owns no material.
    if (tile.texture_size != 2u || terrain_never_blends(tile)) { return NO_MATERIAL; }
    let params = ec_coverage_params(tile.texture_payload);
    return select(NO_MATERIAL, params.x, params.w != 0u);
}

fn ec_pack_layer(payload: u32, params: vec4<u32>) -> vec4<u32> {
    return vec4<u32>(params.xy, payload, params.z | (params.w << 16u));
}

fn ec_layer_tile(layer: vec4<u32>, height: f32) -> TileUniform {
    let slot = textureLoad(land_page_lookup, land_page_lookup_texel(layer.z), 0);
    let extent = vec2<u32>(slot.w & 65535u, slot.w >> 16u);
    let flags = layer.w >> 16u;
    let wet = u32((flags & 7u) == 2u);
    // The material's bump layer flag rides on its base slot (land_bindings.wesl).
    let bump_environment = select(0u, TERRAIN_FLAG_BUMP_ENVIRONMENT, (slot.x & LAND_PAGE_LOOKUP_FLAG_BUMP_ENVIRONMENT) != 0u);
    return TileUniform(height, select(3u, 2u, all(extent > vec2<u32>(0u))),
        slot.x & LAND_PAGE_LOOKUP_PAGE_INDEX_MASK, 0u, slot.yz, extent, wet, ((flags >> 4u) & 7u) | bump_environment,
        layer.z, f32(slot.x >> 16u) / 256.0);
}

fn ec_mask_byte(owners: array<u32, 16>, material: u32, point: vec2<i32>, corner: vec2<i32>, weights: vec2<f32>) -> f32 {
    let q = point - corner + vec2<i32>(1);
    let index = u32(q.y * 4 + q.x);
    if (owners[index] == material) { return 1.0; }
    let horizontal = point.x > 0 && point.x < 31;
    let vertical = point.y > 0 && point.y < 31;
    if (horizontal && (owners[index - 1u] == material || owners[index + 1u] == material)) {
        return weights.x;
    }
    if (vertical && (owners[index - 4u] == material || owners[index + 4u] == material)) {
        return weights.x;
    }
    if (horizontal && vertical && (owners[index - 5u] == material || owners[index - 3u] == material
            || owners[index + 3u] == material || owners[index + 5u] == material)) {
        return weights.y;
    }
    return 0.0;
}

fn ec_terrain_stack_uncached(stack: ptr<function, EcTerrainStack>, world: vec2<f32>) {
    *stack = EcTerrainStack();
    let chunk = vec2<i32>(floor(world / 32.0));
    let base_dims = vec2<i32>(textureDimensions(ec_terrain_bases));
    if (any(chunk < vec2<i32>(0)) || any(chunk >= base_dims)) { return; }
    let limits = textureLoad(ec_terrain_bases, chunk, 0).xy;
    let payload = limits.x;
    if (payload == 65535u) { return; }
    let params = ec_coverage_params(payload);
    if (params.w == 0u) { return; }
    let last_key = i32(ec_coverage_params(limits.y).y);
    (*stack).layers[0] = ec_pack_layer(payload, params);
    (*stack).count = 1u;
    let origin = chunk * 32;
    let local = world - vec2<f32>(origin);
    let sample_position = clamp(local - vec2<f32>(0.5), vec2<f32>(0.0), vec2<f32>(31.0));
    let corner = vec2<i32>(floor(sample_position));
    var owners: array<u32, 16>;
    for (var index = 0u; index < 16u; index++) {
        owners[index] = NO_MATERIAL;
        let point = corner + vec2<i32>(i32(index % 4u), i32(index / 4u)) - vec2<i32>(1);
        if (any(point < vec2<i32>(0)) || any(point > vec2<i32>(31))) { continue; }
        let cell = origin + point;
        let tile = atlas_read_meta(cell.x, cell.y);
        if (tile.texture_size != 2u || terrain_never_blends(tile)) { continue; }
        let record = ec_coverage_params(tile.texture_payload);
        if (record.w == 0u || i32(record.y) > last_key) { continue; }
        var owned = true;
        if ((record.w & 8u) != 0u) {
            // Positive-exponent membership at an edge also requires the
            // adjoining exterior cell, or all three exterior corner cells.
            let edge = vec2<i32>(select(0, -1, point.x == 0) + select(0, 1, point.x == 31),
                select(0, -1, point.y == 0) + select(0, 1, point.y == 31));
            if (edge.x != 0) { owned = owned && ec_material_at(cell + vec2<i32>(edge.x, 0)) == record.x; }
            if (edge.y != 0) { owned = owned && ec_material_at(cell + vec2<i32>(0, edge.y)) == record.x; }
            if (all(edge != vec2<i32>(0))) { owned = owned && ec_material_at(cell + edge) == record.x; }
        }
        if (!owned) { continue; }
        owners[index] = record.x;
        var found = false;
        for (var layer = 0u; layer < (*stack).count; layer++) {
            found = found || (*stack).layers[layer].x == record.x;
        }
        if (!found) {
            (*stack).layers[(*stack).count] = ec_pack_layer(tile.texture_payload, record);
            (*stack).count++;
        }
    }
    // Source keys sort water after solids; aliases of one material are one pass.
    for (var index = 1u; index < (*stack).count; index++) {
        let value = (*stack).layers[index];
        var previous = index;
        while (previous > 0u && i32((*stack).layers[previous - 1u].y) > i32(value.y)) {
            (*stack).layers[previous] = (*stack).layers[previous - 1u];
            previous--;
        }
        (*stack).layers[previous] = value;
    }
    (*stack).alpha[0] = 1.0;
    let fraction = fract(sample_position);
    for (var index = 1u; index < (*stack).count; index++) {
        let layer = (*stack).layers[index];
        let flags = layer.w >> 16u;
        let weights = vec2<f32>(f32(layer.w & 255u), f32((layer.w >> 8u) & 255u)) / 255.0;
        if ((flags & 128u) == 0u) {
            // The zero-exponent mask has point min/mag filtering.
            let nearest = clamp(vec2<i32>(floor(local)), vec2<i32>(0), vec2<i32>(31));
            (*stack).alpha[index] = ec_mask_byte(owners, layer.x, nearest, corner, weights);
        } else {
            let next = min(corner + vec2<i32>(1), vec2<i32>(31));
            let north = mix(ec_mask_byte(owners, layer.x, corner, corner, weights),
                ec_mask_byte(owners, layer.x, vec2<i32>(next.x, corner.y), corner, weights), fraction.x);
            let south = mix(ec_mask_byte(owners, layer.x, vec2<i32>(corner.x, next.y), corner, weights),
                ec_mask_byte(owners, layer.x, next, corner, weights), fraction.x);
            (*stack).alpha[index] = mix(north, south, fraction.y);
        }
    }
}

// The cache's stack location, packed in one value (`location`): kept apart, its parts were live through the land's
// pass loop, beside the pixel shader's peak of registers (docs/agent_notes/shader_compile_progress.md, "The land
// pipeline at 8 waves"). From the low bits: the corner's first layer texel in its page (below a page's 64 x 64
// texels) and the page (below cache/runtime.rs MAX_LAYERS layers of 256 pages, under the bases' unpublished 65535), as
// its header holds them, and the owning cell's corner of the bilinear 2 x 2 (delta.y * 2 + delta.x).
const EC_CACHE_FIRST_BITS: u32 = 12u;
const EC_CACHE_PAGE_BITS: u32 = 16u;
const EC_CACHE_PAGE_SHIFT: u32 = EC_CACHE_FIRST_BITS;
const EC_CACHE_CORNER_SHIFT: u32 = EC_CACHE_PAGE_SHIFT + EC_CACHE_PAGE_BITS;

// A chunk's pages (cache.rs): squares of EC_CACHE_PAGE_SIDE texels, page the (page % EC_CACHE_PAGES_PER_LAYER)th,
// row-major, of the array layer page / EC_CACHE_PAGES_PER_LAYER. The texels of its first, which the bases name, row-major
// from its first: the 32 x 32 corners' headers, [layer count, the 2 x 2 cells' raw ids, the location of the corner's
// layers]; the guard at EC_CACHE_GUARD_AT, [chunk, map, 1]; then the corners' layers, one texel each, [material, grime
// masks, payload | alpha codes, weights | flags], and those it has no room for in its next pages, a corner's in one.
const EC_CACHE_PAGE_SIDE: u32 = 64u;
const EC_CACHE_PAGES_PER_ROW: u32 = 16u;
const EC_CACHE_PAGES_PER_LAYER: u32 = EC_CACHE_PAGES_PER_ROW * EC_CACHE_PAGES_PER_ROW;
const EC_CACHE_GUARD_AT: u32 = 1024u;
const EC_CACHE_MAX_LAYERS: u32 = 17u;
const EC_CACHE_PAYLOAD_BITS: u32 = 16u;
// A layer's alpha at a corner, a code of EC_CACHE_ALPHA_BITS above its payload: none; the cardinal weight, the low byte
// of its weights, or the diagonal one, the next byte (EC_CACHE_WEIGHT_BITS each); or owned. As the original shader's
// mask normalized them: an owned or 255 byte is 1.0 exactly, any other is the byte times the f32 reciprocal of 255
// (0x3B808081, EC_CACHE_ALPHA_SCALE), which a division by 255.0 differs from for 126 bytes.
const EC_CACHE_ALPHA_BITS: u32 = 2u;
const EC_CACHE_ALPHA_NONE: u32 = 0u;
const EC_CACHE_ALPHA_CARDINAL: u32 = 1u;
const EC_CACHE_ALPHA_OWNED: u32 = 3u;
const EC_CACHE_WEIGHT_BITS: u32 = 8u;
const EC_CACHE_WEIGHT_MAX: u32 = 255u;
const EC_CACHE_ALPHA_SCALE: f32 = 0.003921569;

// Beyond this zoom (scene.render_zoom, larger is farther out), where a tile spans two pixels or less, every EC land
// fragment draws its own material alone, a stack of one layer: a level of detail that drops the blends between
// materials. No fragment reads the cache there, and cache/runtime.rs bakes and publishes no page (EC_STACK_MAX_ZOOM).
const EC_STACK_MAX_ZOOM: f32 = 20.0;

struct EcTerrainCache {
    count: u32,
    location: u32,
    fraction: vec2<f32>,
}

fn ec_cache_first(cache: EcTerrainCache) -> u32 {
    return extractBits(cache.location, 0u, EC_CACHE_FIRST_BITS);
}

fn ec_cache_page(cache: EcTerrainCache) -> u32 {
    return extractBits(cache.location, EC_CACHE_PAGE_SHIFT, EC_CACHE_PAGE_BITS);
}

fn ec_cache_corner(cache: EcTerrainCache) -> u32 {
    return cache.location >> EC_CACHE_CORNER_SHIFT;
}

// The texel `index` of a page, row-major from its first.
fn ec_cache_texel(page: u32, index: u32) -> vec4<u32> {
    let within = page % EC_CACHE_PAGES_PER_LAYER;
    let at = vec2<u32>(within % EC_CACHE_PAGES_PER_ROW, within / EC_CACHE_PAGES_PER_ROW) * EC_CACHE_PAGE_SIDE
        + vec2<u32>(index % EC_CACHE_PAGE_SIDE, index / EC_CACHE_PAGE_SIDE);
    return textureLoad(ec_terrain_stacks, vec2<i32>(at), i32(page / EC_CACHE_PAGES_PER_LAYER), 0);
}

// A cached layer's alpha at one of its four corners (x, y; next x, y; x, next y; next x, next y), decoded from its code.
fn ec_cache_alpha(layer: vec4<u32>, corner: u32) -> f32 {
    let code = extractBits(layer.z, EC_CACHE_PAYLOAD_BITS + corner * EC_CACHE_ALPHA_BITS, EC_CACHE_ALPHA_BITS);
    let byte = extractBits(layer.w, select(EC_CACHE_WEIGHT_BITS, 0u, code == EC_CACHE_ALPHA_CARDINAL), EC_CACHE_WEIGHT_BITS);
    let value = select(f32(byte) * EC_CACHE_ALPHA_SCALE, 1.0, byte == EC_CACHE_WEIGHT_MAX || code == EC_CACHE_ALPHA_OWNED);
    return select(value, 0.0, code == EC_CACHE_ALPHA_NONE);
}

struct EcTerrainLayer {
    material: vec4<u32>,
    alpha: f32,
}

// This view contains no fallback arrays to initialize in the fragment entry.
fn ec_terrain_cache(world: vec2<f32>) -> EcTerrainCache {
    var cache: EcTerrainCache;
    let chunk = vec2<i32>(floor(world / 32.0));
    let dims = vec2<i32>(textureDimensions(ec_terrain_bases));
    if (all(chunk >= vec2<i32>(0)) && all(chunk < dims)) {
        let limits = textureLoad(ec_terrain_bases, chunk, 0);
        // The cache's pages fill its texture's layers, as many layers as the view needs within the budget
        // (cache/runtime.rs); an unpublished chunk's page, 65535, lies beyond them.
        if (limits.z < textureNumLayers(ec_terrain_stacks) * EC_CACHE_PAGES_PER_LAYER) {
            let guard = ec_cache_texel(limits.z, EC_CACHE_GUARD_AT);
            if (all(guard.xy == vec2<u32>(chunk)) && guard.z == limits.w && guard.w == 1u) {
                let local = world - vec2<f32>(chunk * 32);
                let sample_position = clamp(local - vec2<f32>(0.5), vec2<f32>(0.0), vec2<f32>(31.0));
                let corner = vec2<i32>(floor(sample_position));
                let header = ec_cache_texel(limits.z, u32(corner.y) * 32u + u32(corner.x));
                let nearest = clamp(vec2<i32>(floor(local)), vec2<i32>(0), vec2<i32>(31));
                let delta = min(nearest - corner, vec2<i32>(1));
                let pair = select(header.y, header.z, delta.y != 0);
                let expected = (pair >> (u32(delta.x) * 16u)) & 65535u;
                let cell = vec2<i32>(floor(world));
                let current = atlas_read_meta(cell.x, cell.y);
                if (header.x > 0u && header.x <= EC_CACHE_MAX_LAYERS && current.texture_size == 2u
                        && current.texture_payload == expected) {
                    cache.count = header.x;
                    cache.location = header.w | (u32(delta.y * 2 + delta.x) << EC_CACHE_CORNER_SHIFT);
                    cache.fraction = fract(sample_position);
                    return cache;
                }
            }
        }
    }
    return cache;
}

fn ec_cache_layer(cache: EcTerrainCache, index: u32) -> EcTerrainLayer {
    let layer = ec_cache_texel(ec_cache_page(cache), ec_cache_first(cache) + index);
    var alpha: f32;
    if (((layer.w >> 16u) & 128u) == 0u) {
        alpha = ec_cache_alpha(layer, ec_cache_corner(cache));
    } else {
        let fraction = cache.fraction;
        alpha = mix(mix(ec_cache_alpha(layer, 0u), ec_cache_alpha(layer, 1u), fraction.x),
            mix(ec_cache_alpha(layer, 2u), ec_cache_alpha(layer, 3u), fraction.x), fraction.y);
    }
    // The payload alone, without the alpha codes above it, as the shading reads it (`ec_layer_tile`).
    return EcTerrainLayer(vec4<u32>(layer.xy, extractBits(layer.z, 0u, EC_CACHE_PAYLOAD_BITS), layer.w), alpha);
}

// Cached layers are already sorted. Their former key word stores four exact
// grime-neighbor masks, selected with the same owning-cell delta as raw guards.
fn ec_cache_grime_mask(cache: EcTerrainCache, material: vec4<u32>) -> u32 {
    let shift = ec_cache_corner(cache) * 8u;
    return (material.y >> shift) & 255u;
}
