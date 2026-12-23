// Original per-material 32x32 ownership masks, evaluated from the paged map.
// A bilinear mask footprint plus its one-cell expansion touches at most 4x4
// ownership cells. Keep every distinct material there and the chunk's base;
// this bound does not truncate the chunk's (up to 49) original material passes.
import package::shaders::world::land::land_bindings::{
    TileUniform, land_page_lookup, land_page_lookup_texel, LAND_PAGE_LOOKUP_TILE_CAPACITY, ec_terrain_bases, ec_terrain_stacks,
    LAND_PAGE_LOOKUP_PAGE_INDEX_MASK, LAND_PAGE_LOOKUP_FLAG_BUMP_ENVIRONMENT, TERRAIN_FLAG_BUMP_ENVIRONMENT,
};
import package::shaders::world::land::atlas::atlas_read_meta;
import package::shaders::world::land::transitions::{terrain_never_blends, ec_transition_grime_key,
    ec_transition_grime_tile, ec_transition_neighbor_grimes};

const NO_MATERIAL: u32 = 0xffffffffu;

// The most layers a corner's stack has: the chunk's base and one for each of the 4 x 4 cells around the corner.
const EC_STACK_MAX_LAYERS: u32 = 17u;
// A corner's stack's layers (`ec_terrain_corner_stack`), as the cache's layer texels, their alphas still bytes. An
// array of its own, which the stack's builder fills: FXC (Direct3D 12's compiler before DXC) could not write an array
// that is a struct's member at a computed index.
alias EcTerrainLayers = array<vec4<u32>, EC_STACK_MAX_LAYERS>;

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

// The alpha of `material` at the chunk's cell `point`, one of the 2 x 2 cells from `corner`, as the original mask's
// byte (`owners`: the 4 x 4 cells around `corner`, row-major): owned, EC_CACHE_ALPHA_OWNED; else its cardinal weight,
// the low byte of its `weights`, where a neighbour in its row or column owns it; else its diagonal weight, their next
// byte, where a diagonal neighbour does; else none, 0. The chunk's edge cells take none from beyond it.
fn ec_alpha_byte(owners: array<u32, 16>, material: u32, weights: u32, point: vec2<i32>, corner: vec2<i32>) -> u32 {
    let q = point - corner + vec2<i32>(1);
    let index = u32(q.y * 4 + q.x);
    if (owners[index] == material) { return EC_CACHE_ALPHA_OWNED; }
    let horizontal = point.x > 0 && point.x < 31;
    let vertical = point.y > 0 && point.y < 31;
    if (horizontal && (owners[index - 1u] == material || owners[index + 1u] == material)) {
        return extractBits(weights, 0u, EC_CACHE_ALPHA_BITS);
    }
    if (vertical && (owners[index - 4u] == material || owners[index + 4u] == material)) {
        return extractBits(weights, 0u, EC_CACHE_ALPHA_BITS);
    }
    if (horizontal && vertical && (owners[index - 5u] == material || owners[index - 3u] == material
            || owners[index + 3u] == material || owners[index + 5u] == material)) {
        return extractBits(weights, EC_CACHE_ALPHA_BITS, EC_CACHE_ALPHA_BITS);
    }
    return 0u;
}

// The cell of the bilinear 2 x 2 from `corner` at its corner `owner` (x, y; next x, y; x, next y; next x, next y), as
// a layer's alpha bytes and grime masks follow them; the chunk's last row and column are their own next.
fn ec_corner_cell(corner: vec2<i32>, owner: u32) -> vec2<i32> {
    let next = min(corner + vec2<i32>(1), vec2<i32>(31));
    return select(corner, next, vec2<bool>((owner & 1u) != 0u, (owner & 2u) != 0u));
}

// A grime mask's neighbours of a cell, by bit: west, east, north, south, then north-west, north-east, south-west,
// south-east (transitions.wesl `ec_transition_boundary_weight_from_mask`).
const EC_GRIME_NEIGHBORS = array<vec2<i32>, 8>(vec2<i32>(-1, 0), vec2<i32>(1, 0), vec2<i32>(0, -1), vec2<i32>(0, 1),
    vec2<i32>(-1, -1), vec2<i32>(1, -1), vec2<i32>(-1, 1), vec2<i32>(1, 1));
const EC_GRIME_MASK_BITS: u32 = 8u;

// The stack of the corner `corner` of `chunk`, whose bases hold `limits` (its base's payload and its last pass's), into
// `layers`, and its count: the chunk's base and each distinct material the 4 x 4 cells around the corner own, sorted by
// pass key, as the cache's layer texels (cache.rs): [material, the sort key, payload | its alpha bytes at the first two
// cells of the bilinear 2 x 2 (`ec_corner_cell`), its alpha bytes at the last two | flags] (`ec_cache_with_alphas`).
// With `grime` the sort key gives way to the grime masks of those four cells, a byte each (`EC_GRIME_NEIGHBORS`). The
// uncached fragment and the cache's bake (coverage_bake.wesl) both build their stacks here; the fragment's `grime` is a
// literal false, which drops the cells' reads for it.
fn ec_terrain_corner_stack(layers: ptr<function, EcTerrainLayers>, chunk: vec2<i32>, corner: vec2<i32>,
        limits: vec2<u32>, grime: bool) -> u32 {
    *layers = EcTerrainLayers();
    let payload = limits.x;
    if (payload == 65535u) { return 0u; }
    let params = ec_coverage_params(payload);
    if (params.w == 0u) { return 0u; }
    let last_key = i32(ec_coverage_params(limits.y).y);
    (*layers)[0] = ec_pack_layer(payload, params);
    var count = 1u;
    let origin = chunk * 32;
    var owners: array<u32, 16>;
    // The grime keys of the 4 x 4 cells, for the grime masks: the 2 x 2's and their neighbours, beyond the chunk's edges
    // too.
    var cells: array<u32, 16>;
    for (var index = 0u; index < 16u; index++) {
        owners[index] = NO_MATERIAL;
        let point = corner + vec2<i32>(i32(index % 4u), i32(index / 4u)) - vec2<i32>(1);
        let cell = origin + point;
        if (any(point < vec2<i32>(0)) || any(point > vec2<i32>(31))) {
            if (grime) { cells[index] = ec_transition_grime_key(atlas_read_meta(cell.x, cell.y)); }
            continue;
        }
        let tile = atlas_read_meta(cell.x, cell.y);
        if (grime) { cells[index] = ec_transition_grime_key(tile); }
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
        for (var layer = 0u; layer < count; layer++) {
            found = found || (*layers)[layer].x == record.x;
        }
        if (!found) {
            (*layers)[count] = ec_pack_layer(tile.texture_payload, record);
            count++;
        }
    }
    // Source keys sort water after solids; aliases of one material are one pass.
    for (var index = 1u; index < count; index++) {
        let value = (*layers)[index];
        var previous = index;
        while (previous > 0u && i32((*layers)[previous - 1u].y) > i32(value.y)) {
            (*layers)[previous] = (*layers)[previous - 1u];
            previous--;
        }
        (*layers)[previous] = value;
    }
    for (var index = 0u; index < count; index++) {
        let layer = (*layers)[index];
        // The first layer is owned throughout.
        var alphas = EC_CACHE_ALPHA_ALL_OWNED;
        if (index > 0u) {
            alphas = 0u;
            for (var owner = 0u; owner < 4u; owner++) {
                alphas |= ec_alpha_byte(owners, layer.x, layer.w, ec_corner_cell(corner, owner), corner)
                    << (owner * EC_CACHE_ALPHA_BITS);
            }
        }
        var key_or_grime = layer.y;
        if (grime) {
            // The neighbours whose texture blends into this layer's edge at each of the four cells, as the uncached
            // fragment decides them for its own (transitions.wesl `ec_transition_boundary_weight`).
            let current = ec_layer_tile(layer, 0.0);
            key_or_grime = 0u;
            for (var owner = 0u; owner < 4u; owner++) {
                let cell = ec_corner_cell(corner, owner) - corner + vec2<i32>(1);
                for (var bit = 0u; bit < EC_GRIME_MASK_BITS; bit++) {
                    let neighbor = cell + EC_GRIME_NEIGHBORS[bit];
                    if (ec_transition_neighbor_grimes(current,
                            ec_transition_grime_tile(cells[u32(neighbor.y * 4 + neighbor.x)]))) {
                        key_or_grime |= 1u << (owner * EC_GRIME_MASK_BITS + bit);
                    }
                }
            }
        }
        (*layers)[index] = ec_cache_with_alphas(vec4<u32>(layer.x, key_or_grime, layer.zw), alphas);
    }
    return count;
}

// Where a world position reads its chunk's stacks: the chunk, the corner of the bilinear 2 x 2 of cells around it
// (clamped to the chunk), the fraction across it, and the cell that owns the position, as the 2 x 2's corner index
// (`ec_corner_cell`).
struct EcStackSample {
    chunk: vec2<i32>,
    corner: vec2<i32>,
    owner: u32,
    fraction: vec2<f32>,
}

fn ec_stack_sample(world: vec2<f32>) -> EcStackSample {
    let chunk = vec2<i32>(floor(world / 32.0));
    let local = world - vec2<f32>(chunk * 32);
    let sample_position = clamp(local - vec2<f32>(0.5), vec2<f32>(0.0), vec2<f32>(31.0));
    let corner = vec2<i32>(floor(sample_position));
    let nearest = clamp(vec2<i32>(floor(local)), vec2<i32>(0), vec2<i32>(31));
    let delta = min(nearest - corner, vec2<i32>(1));
    return EcStackSample(chunk, corner, u32(delta.y * 2 + delta.x), fract(sample_position));
}

// The fragment's stack where the cache has none, rebuilt (`ec_terrain_corner_stack`), and where the fragment reads it:
// its count, its owning cell's corner and its fraction, as a cache hit's (`ec_stack_layer` decodes the alphas).
fn ec_terrain_stack_uncached(layers: ptr<function, EcTerrainLayers>, world: vec2<f32>) -> EcTerrainCache {
    let sample = ec_stack_sample(world);
    let base_dims = vec2<i32>(textureDimensions(ec_terrain_bases));
    var limits = vec2<u32>(65535u);
    if (all(sample.chunk >= vec2<i32>(0)) && all(sample.chunk < base_dims)) {
        limits = textureLoad(ec_terrain_bases, sample.chunk, 0).xy;
    }
    let count = ec_terrain_corner_stack(layers, sample.chunk, sample.corner, limits, false);
    return EcTerrainCache(count, sample.owner << EC_CACHE_CORNER_SHIFT, sample.fraction);
}

// A stack of one layer, the material of `payload` owned throughout: a fragment's own beyond EC_STACK_MAX_ZOOM. Its
// location is the payload, which `ec_single_layer` makes the layer of again: no array holds it, whose zeros every land
// fragment there wrote to scratch.
fn ec_terrain_single_cache(payload: u32) -> EcTerrainCache {
    return EcTerrainCache(1u, payload, vec2<f32>(0.0));
}

fn ec_single_layer(cache: EcTerrainCache) -> EcTerrainLayer {
    return ec_stack_layer(ec_cache_with_alphas(ec_pack_layer(cache.location, ec_coverage_params(cache.location)),
        EC_CACHE_ALPHA_ALL_OWNED), cache);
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
// masks, payload | two alpha bytes, two alpha bytes | flags], and those it has no room for in its next pages, a
// corner's in one.
const EC_CACHE_PAGE_SIDE: u32 = 64u;
const EC_CACHE_PAGES_PER_ROW: u32 = 16u;
const EC_CACHE_PAGES_PER_LAYER: u32 = EC_CACHE_PAGES_PER_ROW * EC_CACHE_PAGES_PER_ROW;
const EC_CACHE_GUARD_AT: u32 = 1024u;
const EC_CACHE_MAX_LAYERS: u32 = 17u;
const EC_CACHE_PAYLOAD_BITS: u32 = 16u;
// A layer's alpha at each of its four corners, a byte of EC_CACHE_ALPHA_BITS as the original shader's mask has it
// (`ec_alpha_byte`), from corner 0's up: the first two above its payload, the last two in place of its weights, the
// EC_CACHE_WEIGHTS_BITS below its flags (`ec_cache_with_alphas`). As the original mask normalized them: an owned byte,
// 255, is 1.0 exactly, any other is the byte times the f32 reciprocal of 255 (0x3B808081, EC_CACHE_ALPHA_SCALE), which
// a division by 255.0 differs from for 126 bytes.
const EC_CACHE_ALPHA_BITS: u32 = 8u;
const EC_CACHE_ALPHA_OWNED: u32 = 255u;
// A layer's alphas owned at all four cells.
const EC_CACHE_ALPHA_ALL_OWNED: u32 = 0xffffffffu;
const EC_CACHE_WEIGHTS_BITS: u32 = 16u;
const EC_CACHE_WORD_BITS: u32 = 32u;
const EC_CACHE_ALPHA_SCALE: f32 = 0.003921569;
// A layer's alpha is taken to 0 within this margin of 0 and to 1 within it of 1, and stretched linearly between
// (`ec_layer_alpha`): a layer that faded under it costs no pass of its own (compose_land skips an alpha of 0), and one
// within it of opaque hides the layers under it, which then cost none either. A bilinear alpha's long tails, under
// 1/32 of a layer's contrast, cost UOD-Painterly's and KR-like's frame 0.7-0.9 ms at 1900 x 1000 and 2.5 ms
// fullscreen (docs/agent_notes/gpu_frame_profile.md, "Faint layer tails").
const EC_LAYER_ALPHA_MARGIN: f32 = 1.0 / 32.0;

// Beyond this zoom (scene_frame.render_zoom, larger is farther out), where a tile spans two pixels or less, every EC land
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

// Where the texel `index` of a page lies, row-major from its first: its x and y in the cache texture's array layer, and
// that layer. The fragment reads it (`ec_cache_texel`) where the bake wrote it (coverage_bake.wesl).
fn ec_cache_texel_at(page: u32, index: u32) -> vec3<u32> {
    let within = page % EC_CACHE_PAGES_PER_LAYER;
    let at = vec2<u32>(within % EC_CACHE_PAGES_PER_ROW, within / EC_CACHE_PAGES_PER_ROW) * EC_CACHE_PAGE_SIDE
        + vec2<u32>(index % EC_CACHE_PAGE_SIDE, index / EC_CACHE_PAGE_SIDE);
    return vec3<u32>(at, page / EC_CACHE_PAGES_PER_LAYER);
}

// The texel `index` of a page.
fn ec_cache_texel(page: u32, index: u32) -> vec4<u32> {
    let at = ec_cache_texel_at(page, index);
    return textureLoad(ec_terrain_stacks, vec2<i32>(at.xy), i32(at.z), 0);
}

// A layer texel with its four corners' alpha bytes `alphas`, corner 0's lowest, in place: above its payload and of its
// weights, which it has no more use for.
fn ec_cache_with_alphas(layer: vec4<u32>, alphas: u32) -> vec4<u32> {
    return vec4<u32>(layer.xy, layer.z | (alphas << EC_CACHE_PAYLOAD_BITS),
        insertBits(layer.w, alphas >> (EC_CACHE_WORD_BITS - EC_CACHE_PAYLOAD_BITS), 0u, EC_CACHE_WEIGHTS_BITS));
}

// A cached layer's alpha at one of its four corners (x, y; next x, y; x, next y; next x, next y), decoded from its byte.
fn ec_cache_alpha(layer: vec4<u32>, corner: u32) -> f32 {
    let at = EC_CACHE_PAYLOAD_BITS + corner * EC_CACHE_ALPHA_BITS;
    let word = select(layer.z, layer.w, at >= EC_CACHE_WORD_BITS);
    let byte = extractBits(word, at % EC_CACHE_WORD_BITS, EC_CACHE_ALPHA_BITS);
    return select(f32(byte) * EC_CACHE_ALPHA_SCALE, 1.0, byte == EC_CACHE_ALPHA_OWNED);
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
                let sample = ec_stack_sample(world);
                let header = ec_cache_texel(limits.z, u32(sample.corner.y) * 32u + u32(sample.corner.x));
                let pair = select(header.y, header.z, sample.owner >= 2u);
                let expected = (pair >> ((sample.owner & 1u) * 16u)) & 65535u;
                let cell = vec2<i32>(floor(world));
                let current = atlas_read_meta(cell.x, cell.y);
                if (header.x > 0u && header.x <= EC_CACHE_MAX_LAYERS && current.texture_size == 2u
                        && current.texture_payload == expected) {
                    cache.count = header.x;
                    cache.location = header.w | (sample.owner << EC_CACHE_CORNER_SHIFT);
                    cache.fraction = sample.fraction;
                    return cache;
                }
            }
        }
    }
    return cache;
}

// A stack's layer texel as the fragment that `cache` locates reads it: its alpha, the byte at its owning cell where the
// zero-exponent mask has point filtering, else the four bytes mixed bilinear, past its margins (`ec_layer_alpha`),
// and its payload alone. A cache hit's layers, an uncached stack's (`ec_terrain_stack_uncached`) and the far zooms' one
// layer (`ec_single_layer`) all decode here.
fn ec_stack_layer(layer: vec4<u32>, cache: EcTerrainCache) -> EcTerrainLayer {
    var alpha: f32;
    if (((layer.w >> 16u) & 128u) == 0u) {
        alpha = ec_cache_alpha(layer, ec_cache_corner(cache));
    } else {
        let fraction = cache.fraction;
        alpha = mix(mix(ec_cache_alpha(layer, 0u), ec_cache_alpha(layer, 1u), fraction.x),
            mix(ec_cache_alpha(layer, 2u), ec_cache_alpha(layer, 3u), fraction.x), fraction.y);
    }
    // The payload alone, without the alpha bytes above it, as the shading reads it (`ec_layer_tile`).
    return EcTerrainLayer(vec4<u32>(layer.xy, extractBits(layer.z, 0u, EC_CACHE_PAYLOAD_BITS), layer.w),
        ec_layer_alpha(alpha));
}

// A layer's alpha as the land blends it: 0 and 1 within EC_LAYER_ALPHA_MARGIN of them, stretched linearly between.
fn ec_layer_alpha(alpha: f32) -> f32 {
    return clamp((alpha - EC_LAYER_ALPHA_MARGIN) / (1.0 - 2.0 * EC_LAYER_ALPHA_MARGIN), 0.0, 1.0);
}

fn ec_cache_layer(cache: EcTerrainCache, index: u32) -> EcTerrainLayer {
    return ec_stack_layer(ec_cache_texel(ec_cache_page(cache), ec_cache_first(cache) + index), cache);
}

// Cached layers are already sorted. Their former key word stores four exact
// grime-neighbor masks, selected with the same owning-cell delta as raw guards.
fn ec_cache_grime_mask(cache: EcTerrainCache, material: vec4<u32>) -> u32 {
    let shift = ec_cache_corner(cache) * 8u;
    return (material.y >> shift) & 255u;
}
