// The EC terrain stack cache's bake (coverage/cache/bake.rs): a workgroup bakes a chunk's stacks into the pages the
// cache gave it, in the layout the land fragment reads (cache.rs; coverage.wesl `ec_terrain_cache`), from the land
// metadata it reads, with the builder of the stacks it rebuilds where the cache has none (`ec_terrain_corner_stack`).
import package::shaders::world::land::coverage::{EcTerrainStack, ec_terrain_corner_stack, ec_corner_cell,
    ec_cache_texel_at, EC_CACHE_GUARD_AT, EC_CACHE_PAGE_SIDE, EC_CACHE_FIRST_BITS};
import package::shaders::world::land::atlas::atlas_read_meta;

// A chunk's side in cells, and its corners: a header each in its first page.
const EC_BAKE_SIDE: u32 = 32u;
const EC_BAKE_CORNERS: u32 = EC_BAKE_SIDE * EC_BAKE_SIDE;
const EC_BAKE_WORKGROUP_SIZE: u32 = 256u;
const EC_BAKE_CORNERS_PER_THREAD: u32 = EC_BAKE_CORNERS / EC_BAKE_WORKGROUP_SIZE;
const EC_BAKE_PAGE_TEXELS: u32 = EC_CACHE_PAGE_SIDE * EC_CACHE_PAGE_SIDE;
// The pages a chunk's stacks take at most (cache.rs MAX_CHUNK_PAGES).
const EC_BAKE_MAX_PAGES: u32 = 5u;
const EC_BAKE_LIMIT_BITS: u32 = 16u;
const EC_BAKE_PAIR_BITS: u32 = 16u;

// A chunk to bake (bake.rs `BakeJob`): the chunk, its map, its bases' limits (its base's payload, then its last
// pass's, EC_BAKE_LIMIT_BITS each), and the pages the cache gave it, the first the one the bases name.
struct EcBakeJob {
    chunk: vec2<u32>,
    map: u32,
    limits: u32,
    page_count: u32,
    pages: array<u32, EC_BAKE_MAX_PAGES>,
}

@group(3) @binding(120) var<storage, read> ec_bake_jobs: array<EcBakeJob>;
// The pages each job's stacks need, read back by the cache (runtime.rs), which bakes the chunk again with them where
// it gave fewer.
@group(3) @binding(121) var<storage, read_write> ec_bake_needed: array<u32>;
@group(3) @binding(122) var ec_bake_stacks: texture_storage_2d_array<rgba32uint, write>;

// Each corner's layers: their count, then where they go, as the header's location holds it.
var<workgroup> ec_bake_counts: array<u32, EC_BAKE_CORNERS>;
var<workgroup> ec_bake_locations: array<u32, EC_BAKE_CORNERS>;

fn ec_bake_corner(index: u32) -> vec2<i32> {
    return vec2<i32>(i32(index % EC_BAKE_SIDE), i32(index / EC_BAKE_SIDE));
}

fn ec_bake_store(page: u32, index: u32, value: vec4<u32>) {
    let at = ec_cache_texel_at(page, index);
    textureStore(ec_bake_stacks, vec2<i32>(at.xy), i32(at.z), value);
}

// The payloads of two cells of a corner's bilinear 2 x 2 (`ec_corner_cell`), the first and the next, low first: the
// fragment checks its own cell's against its corner's (`ec_terrain_cache`).
fn ec_bake_pair(origin: vec2<i32>, corner: vec2<i32>, first: u32) -> u32 {
    let low = origin + ec_corner_cell(corner, first);
    let high = origin + ec_corner_cell(corner, first + 1u);
    return atlas_read_meta(low.x, low.y).texture_payload
        | (atlas_read_meta(high.x, high.y).texture_payload << EC_BAKE_PAIR_BITS);
}

@compute @workgroup_size(EC_BAKE_WORKGROUP_SIZE)
fn bake(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) thread: u32) {
    let chunk = vec2<i32>(ec_bake_jobs[group.x].chunk);
    let packed_limits = ec_bake_jobs[group.x].limits;
    let limits = vec2<u32>(extractBits(packed_limits, 0u, EC_BAKE_LIMIT_BITS), packed_limits >> EC_BAKE_LIMIT_BITS);
    for (var round = 0u; round < EC_BAKE_CORNERS_PER_THREAD; round++) {
        let index = thread + round * EC_BAKE_WORKGROUP_SIZE;
        var stack: EcTerrainStack;
        ec_terrain_corner_stack(&stack, chunk, ec_bake_corner(index), limits, false);
        ec_bake_counts[index] = stack.count;
    }
    workgroupBarrier();
    // The corners' layers follow the guard in the first page, in corner order, each corner's in one page: those of a
    // corner the page has no room left for begin the next page. A corner beyond the job's pages gets none and a count
    // of 0, so the fragment rebuilds its stack, until the cache bakes the chunk again with the pages it needs.
    if (thread == 0u) {
        let page_count = ec_bake_jobs[group.x].page_count;
        var slot = 0u;
        var first = EC_CACHE_GUARD_AT + 1u;
        for (var index = 0u; index < EC_BAKE_CORNERS; index++) {
            let count = ec_bake_counts[index];
            if (first + count > EC_BAKE_PAGE_TEXELS) {
                slot++;
                first = 0u;
            }
            if (slot < page_count) {
                ec_bake_locations[index] = first | (ec_bake_jobs[group.x].pages[slot] << EC_CACHE_FIRST_BITS);
            } else {
                ec_bake_counts[index] = 0u;
                ec_bake_locations[index] = 0u;
            }
            first += count;
        }
        ec_bake_needed[group.x] = slot + 1u;
    }
    workgroupBarrier();
    let header_page = ec_bake_jobs[group.x].pages[0];
    let origin = chunk * i32(EC_BAKE_SIDE);
    for (var round = 0u; round < EC_BAKE_CORNERS_PER_THREAD; round++) {
        let index = thread + round * EC_BAKE_WORKGROUP_SIZE;
        let corner = ec_bake_corner(index);
        let count = ec_bake_counts[index];
        let location = ec_bake_locations[index];
        if (count > 0u) {
            var stack: EcTerrainStack;
            ec_terrain_corner_stack(&stack, chunk, corner, limits, true);
            let page = location >> EC_CACHE_FIRST_BITS;
            let first = extractBits(location, 0u, EC_CACHE_FIRST_BITS);
            for (var layer = 0u; layer < count; layer++) {
                ec_bake_store(page, first + layer, stack.layers[layer]);
            }
        }
        ec_bake_store(header_page, index,
            vec4<u32>(count, ec_bake_pair(origin, corner, 0u), ec_bake_pair(origin, corner, 2u), location));
    }
    if (thread == 0u) {
        ec_bake_store(header_page, EC_CACHE_GUARD_AT,
            vec4<u32>(ec_bake_jobs[group.x].chunk, ec_bake_jobs[group.x].map, 1u));
    }
}
