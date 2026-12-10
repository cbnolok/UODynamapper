//! Compare the stacks the GPU bakes (land/coverage_bake.wesl) with the reconstruction the land fragment makes without
//! them: shading records, exact alpha and grime, bit for bit, with as many pages as the chunks need and with one each.
use super::*;
use super::bake::BakeJob;
use super::tests::{ALPHA_BITS, PAYLOAD_BITS, WEIGHTS_BITS};
use crate::render::terrain::coverage::EcTerrainParams;
use bevy::{asset::{uuid::Uuid, AssetId}, shader::{Shader, ShaderCache, ShaderCacheError, ShaderCacheSource}};
use wgpu::util::DeviceExt;

/// The land page lookup's rows per role and its texels per row (`LAND_PAGE_LOOKUP_TILE_CAPACITY`, land.rs).
const LOOKUP_CAPACITY: usize = crate::render::assets::land::routing::LAND_ROUTE_ROW_COUNT;
const LOOKUP_WIDTH: usize = 256;
const LOOKUP_ROLES: usize = 7;
const COVERAGE_ROLE: usize = 6;
/// The stub atlas (its `atlas_read_meta` below): three chunks a side, a cell a texel of its payload, its source above
/// it, its wet bit and its terrain flags; beyond it, the default tile, as the atlas gives beyond the map.
const ATLAS_SIDE: usize = 3 * SIDE;
const CELL_SOURCE_SHIFT: u32 = 16;
const CELL_SOURCE_MASK: u32 = 15;
const CELL_WET_SHIFT: u32 = 20;
const CELL_FLAGS_SHIFT: u32 = 21;
const EC_SOURCE: u32 = crate::render::assets::tile_atlas::LAND_SOURCE_EC_ATLAS;
const MISSING_SOURCE: u32 = 3;
const NEVER_BLENDS: u32 = crate::render::assets::tile_atlas::TERRAIN_SHADER_FLAG_NEVER_BLENDS as u32;
const REVIEWED_LIQUID: u32 = crate::render::assets::tile_atlas::TERRAIN_SHADER_FLAG_REVIEWED_LIQUID as u32;
/// The chunks baked, and the pages each is given: its first in the second layer, off its first row and column, so a
/// header's layer and its page's origin both count; the next ones elsewhere, in both layers.
/// (1, 1) holds the fixture's cases, and from DENSE_FROM a checkerboard its first page has no room for; (0, 0), at the
/// map's west and north edges, the fixture's payloads and flags scattered; (2, 2), whose halo crosses the atlas's east
/// and south edges, a checkerboard of 16 materials owning its edges too, whose every unclipped corner has
/// MAX_STACK_LAYERS: the most pages.
const CHUNKS: [UVec2; 3] = [UVec2::ONE, UVec2::ZERO, UVec2::splat(2)];
const PAGES: [[u32; MAX_CHUNK_PAGES]; 3] = [
    [PAGES_PER_LAYER + 2 * PAGES_PER_ROW + 5, 3 * PAGES_PER_ROW + 9, PAGES_PER_LAYER + 1, 7, PAGES_PER_LAYER + 100],
    [PAGES_PER_LAYER + PAGES_PER_ROW + 11, PAGES_PER_LAYER + 12, 13, PAGES_PER_LAYER + 14, 15],
    [PAGES_PER_LAYER + 3 * PAGES_PER_ROW + 50, 60, PAGES_PER_LAYER + 61, 62, 2 * PAGES_PER_LAYER - 1],
];
const STACK_LAYERS: u32 = 2;
const MAP: u32 = 0;
const LIMITS: [u16; 2] = [1, 60];
/// The chunk's rows from this one on hold a checkerboard of 16 materials, whose layers its first page has no room for.
const DENSE_FROM: usize = 26;
/// A corner there, read from a next page.
const DENSE_CORNER: usize = 28 * SIDE + 16;
/// A corner of the fixture whose stack has MAX_STACK_LAYERS.
const PROBE_CORNER: usize = 15 * SIDE + 15;
/// The payloads scattered over chunk (0, 0), and the seed of their scatter.
const SCATTERED: [u16; 15] = [1, 2, 3, 5, 6, 7, 8, 10, 13, 16, 19, 22, 25, 60, 61];
const SCATTER_SEED: u64 = 0x9E37_79B9_7F4A_7C15;
/// The first payload of chunk (2, 2)'s checkerboard, and its materials.
const CHECKER_FIRST: usize = 30;
const CHECKER_MATERIALS: usize = 16;
/// The flag (coverage.rs, the positive exponent) that leaves a chunk's edge cell unowned when the cell outside differs.
const OWNED_WHEN_OUTSIDE_MATCHES: u32 = 8;
/// The samples per chunk: three by three a cell.
const SAMPLES: usize = 9 * SIDE * SIDE;
/// The alpha bytes the decode is checked for, all, and the step between a texel's corners' bytes.
const ALPHA_BYTES: u32 = 256;
const CORNER_BYTE_STEP: u32 = 64;
/// The flags and weights of the texel the decode is checked with: the bytes take the weights' place, the flags stay.
const FLAGS_AND_WEIGHTS: u32 = 0xa5c3_1e2d;
const WORKGROUP_SIZE: u32 = 64;
/// How long the test waits for the GPU.
const GPU_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// The stub atlas's cell of `payload`: an EC one with the wet bit and `flags` where the EC layout draws it, else a
/// missing one.
fn atlas_cell(available: &[bool], payload: u16, wet: bool, flags: u32) -> u32 {
    if !available[usize::from(payload)] { return MISSING_SOURCE << CELL_SOURCE_SHIFT; }
    u32::from(payload) | EC_SOURCE << CELL_SOURCE_SHIFT | u32::from(wet) << CELL_WET_SHIFT | flags << CELL_FLAGS_SHIFT
}

#[test]
#[ignore = "requires a Vulkan adapter; run explicitly for terrain stack changes"]
fn baked_layers_and_alpha_match_original_gpu_reconstruction() {
    bevy::tasks::block_on(async {
        let mut params = vec![None; LOOKUP_CAPACITY];
        for id in 1..=61 {
            params[id] = Some(EcTerrainParams([id as u32, id as u32, 242 | (153 << 8), 137]));
        }
        params[1].as_mut().unwrap().0[1] = 0x80000000; // Keys compare as signed integers.
        params[3] = params[2]; // The first raw alias must survive.
        params[5] = Some(EcTerrainParams([5, 5000, 197 | (19 << 8), 138]));
        params[6] = Some(EcTerrainParams([6, 6, 0, 1])); // Point coverage.
        params[8] = None; // Present image, unsupported material class.
        params[60].as_mut().unwrap().0[1] = 10000;
        params[61].as_mut().unwrap().0[1] = 20000; // Excluded by the last pass key.
        for id in CHECKER_FIRST..CHECKER_FIRST + CHECKER_MATERIALS {
            params[id] = Some(EcTerrainParams([id as u32, id as u32, 242 | (153 << 8), 137 & !OWNED_WHEN_OUTSIDE_MATCHES]));
        }
        let mut available = vec![true; LOOKUP_CAPACITY];
        available[7] = false; // Its EC textures are missing.

        let mut cell_data = vec![MISSING_SOURCE << CELL_SOURCE_SHIFT; ATLAS_SIDE * ATLAS_SIDE];
        // Chunk (0, 0) and its halo's cells on the atlas.
        let mut state = SCATTER_SEED;
        let mut random = || { state ^= state << 13; state ^= state >> 7; state ^= state << 17; state };
        for y in 0..=SIDE {
            for x in 0..=SIDE {
                let payload = SCATTERED[random() as usize % SCATTERED.len()];
                let liquid = payload == 5 || random() % 8 == 0;
                let (wet, liquid_flag) = if liquid && random() % 2 == 0 { (true, 0) } else { (false, REVIEWED_LIQUID * u32::from(liquid)) };
                let never_blends = if random() % 16 == 0 { NEVER_BLENDS } else { 0 };
                cell_data[y * ATLAS_SIDE + x] = atlas_cell(&available, payload, wet, liquid_flag | never_blends);
            }
        }
        // Chunk (1, 1) and its halo.
        let mut raw = [2u16; HALO * HALO];
        raw[HALO + 1] = 1;
        raw[6 * HALO + 6] = 3;
        for x in 0..HALO { raw[x] = 1; }
        for y in 0..SIDE {
            for x in 0..SIDE {
                let value = if (14..18).contains(&x) && (14..18).contains(&y) {
                    Some((10 + (y - 14) * 4 + x - 14) as u16)
                } else if x >= 20 && (8..25).contains(&y) { Some(5) }
                else if (1..4).contains(&x) && (14..20).contains(&y) { Some(6) }
                else if x == 10 && y == 10 { Some(7) }
                else if x == 11 && y == 10 { Some(8) }
                else if x == 12 && y == 10 { Some(61) }
                else if y >= DENSE_FROM { Some((10 + (y % 4) * 4 + x % 4) as u16) }
                else { None };
                if let Some(value) = value { raw[(y + 1) * HALO + x + 1] = value; }
            }
        }
        // A cell that never blends (a black cave exit frame on the player's cave's mouth) in the point coverage.
        let never_blends = 17 * HALO + 3;
        let origin = SIDE - 1;
        for y in 0..HALO {
            for x in 0..HALO {
                let index = y * HALO + x;
                let liquid = raw[index] == 5 || (index < HALO && index % 2 != 0);
                let (wet, liquid_flag) = if !liquid { (false, 0) } else if (x + y) % 2 == 0 { (true, 0) } else { (false, REVIEWED_LIQUID) };
                let flags = liquid_flag | if index == never_blends { NEVER_BLENDS } else { 0 };
                cell_data[(origin + y) * ATLAS_SIDE + origin + x] = atlas_cell(&available, raw[index], wet, flags);
            }
        }
        // Chunk (2, 2)'s checkerboard, its halo up to the atlas's edges.
        for y in 2 * SIDE - 1..ATLAS_SIDE {
            for x in 2 * SIDE - 1..ATLAS_SIDE {
                let payload = (CHECKER_FIRST + (y % 4) * 4 + x % 4) as u16;
                cell_data[y * ATLAS_SIDE + x] = atlas_cell(&available, payload, false, 0);
            }
        }

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = instance.request_adapter(&wgpu::RequestAdapterOptions::default()).await.unwrap();
        let (device, queue) = adapter.request_device(&wgpu::DeviceDescriptor::default()).await.unwrap();
        let mut shaders = ShaderCache::<String, ()>::new((), |_, source, _| {
            let ShaderCacheSource::Wgsl(wgsl) = source else {
                return Err(ShaderCacheError::CreateShaderModule("expected WGSL".into()));
            }; Ok(wgsl)
        });
        let id = |value| AssetId::<Shader>::Uuid { uuid: Uuid::from_u128(value) };
        shaders.set_shader(id(1), Shader::from_wesl(
            include_str!("../../../../../assets/shaders/world/common_bindings.wesl"), "shaders/world/common_bindings.wesl"));
        shaders.set_shader(id(2), Shader::from_wesl(
            include_str!("../../../../../assets/shaders/world/land/land_bindings.wesl")
                .replace("@group(3)", "@group(0)").replace("@binding(110)", "@binding(1)")
                .replace("@binding(117)", "@binding(2)").replace("@binding(118)", "@binding(3)"),
            "shaders/world/land/land_bindings.wesl"));
        shaders.set_shader(id(3), Shader::from_wesl(
            include_str!("../../../../../assets/shaders/world/land/coverage.wesl"), "shaders/world/land/coverage.wesl"));
        shaders.set_shader(id(4), Shader::from_wesl(r#"
import package::shaders::world::land::land_bindings::TileUniform;
@group(0) @binding(0) var cells: texture_2d<u32>;
fn atlas_read_meta(x: i32, y: i32) -> TileUniform {
    let side = vec2<i32>(textureDimensions(cells));
    if (x < 0 || y < 0 || x >= side.x || y >= side.y) {
        return TileUniform(0.0, 0u, 0u, 0u, vec2<u32>(0u), vec2<u32>(0u), 0u, 0u, 0u, 0.0);
    }
    let packed = textureLoad(cells, vec2<i32>(x, y), 0).x;
    return TileUniform(0.0, (packed >> 16u) & 15u, 0u, 0u, vec2<u32>(0u), vec2<u32>(1u),
        (packed >> 20u) & 1u, (packed >> 21u) & 7u, packed & 65535u, 1.0);
}
"#, "shaders/world/land/atlas.wesl"));
        shaders.set_shader(id(5), Shader::from_wesl(
            include_str!("../../../../../assets/shaders/world/land/transitions.wesl"), "shaders/world/land/transitions.wesl"));
        shaders.set_shader(id(6), Shader::from_wesl(
            include_str!("../../../../../assets/shaders/world/land/coverage_bake.wesl").replace("@group(3)", "@group(0)"),
            "shaders/world/land/coverage_bake.wesl"));
        shaders.set_shader(id(0), Shader::from_wesl(r#"
import package::shaders::world::land::coverage::{EcTerrainStack, ec_terrain_cache, ec_cache_layer, ec_cache_alpha, ec_cache_with_alphas, ec_cache_grime_mask, ec_cache_texel, ec_cache_page, ec_cache_first, ec_layer_tile, ec_terrain_stack_uncached, ec_stack_layer};
import package::shaders::world::land::transitions::{ec_transition_boundary_weight, ec_transition_boundary_weight_from_mask};
@group(0) @binding(4) var<storage, read_write> result: array<vec4<u32>>;
@group(0) @binding(5) var<uniform> test_mode: vec4<u32>;
@group(0) @binding(6) var<storage, read> chunks: array<vec2<u32>>;
// A fragment's stack as texels and decoded layers, so every shading field, alpha byte and alpha bit can be compared
// independently of shading.
struct Layers {
    texels: array<vec4<u32>, 17>,
    decoded: array<vec4<u32>, 17>,
    alpha: array<f32, 17>,
    count: u32,
}
fn original_stack(world: vec2<f32>) -> Layers {
    var stack: EcTerrainStack;
    let cache = ec_terrain_stack_uncached(&stack, world);
    var layers: Layers;
    layers.count = cache.count;
    for (var index = 0u; index < cache.count; index++) {
        let layer = ec_stack_layer(stack.layers[index], cache);
        layers.texels[index] = stack.layers[index];
        layers.decoded[index] = layer.material;
        layers.alpha[index] = layer.alpha;
    }
    return layers;
}
fn cached_stack(world: vec2<f32>) -> Layers {
    let cache = ec_terrain_cache(world);
    if (cache.count == 0u) { return original_stack(world); }
    var layers: Layers;
    layers.count = cache.count;
    for (var index = 0u; index < cache.count; index++) {
        let layer = ec_cache_layer(cache, index);
        layers.texels[index] = ec_cache_texel(ec_cache_page(cache), ec_cache_first(cache) + index);
        layers.decoded[index] = layer.material;
        layers.alpha[index] = layer.alpha;
    }
    return layers;
}
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    // The four corners' alphas of a layer texel, the invocation's its payload, test_mode.y its flags and weights, and
    // the invocation's plus test_mode.z for each corner after the first its alpha bytes; then the texel.
    if (test_mode.x == 2u) {
        if (gid.x < 256u) {
            let bytes = (vec4<u32>(gid.x) + vec4<u32>(0u, 1u, 2u, 3u) * test_mode.z) % 256u;
            let layer = ec_cache_with_alphas(vec4<u32>(0u, 0u, gid.x, test_mode.y),
                bytes.x | (bytes.y << 8u) | (bytes.z << 16u) | (bytes.w << 24u));
            result[gid.x] = vec4<u32>(bitcast<u32>(ec_cache_alpha(layer, 0u)), bitcast<u32>(ec_cache_alpha(layer, 1u)),
                bitcast<u32>(ec_cache_alpha(layer, 2u)), bitcast<u32>(ec_cache_alpha(layer, 3u)));
            result[256u + gid.x] = layer;
        }
        return;
    }
    // The texels of the page test_mode.y.
    if (test_mode.x == 3u) {
        if (gid.x < 4096u) { result[gid.x] = ec_cache_texel(test_mode.y, gid.x); }
        return;
    }
    if (test_mode.x != 0u) {
        if (gid.x == 0u) {
            let cached = cached_stack(vec2<f32>(47.5));
            let original = original_stack(vec2<f32>(47.5));
            result[0] = vec4<u32>(cached.count, original.count, cached.texels[0].x, original.texels[0].x);
        }
        return;
    }
    let block = gid.x / 9216u;
    if (block >= arrayLength(&chunks)) { return; }
    let index = gid.x % 9216u;
    let subpixel = index / 1024u;
    let offsets = array<f32, 3>(0.05, 0.5, 0.95);
    let world = vec2<f32>(chunks[block] * 32u) + vec2<f32>(f32(index % 32u) + offsets[subpixel % 3u],
        f32((index / 32u) % 32u) + offsets[subpixel / 3u]);
    let cached = cached_stack(world);
    let cache = ec_terrain_cache(world);
    let original = original_stack(world);
    var difference = u32(cached.count != original.count);
    for (var layer = 0u; layer < min(cached.count, original.count); layer++) {
        // The completed sort key word now stores four neighbor masks. Layer
        // order/aliases and alpha bytes still must match the original signed-key reconstruction.
        if (any(cached.texels[layer].xzw != original.texels[layer].xzw)) { difference |= 2u; }
        if (bitcast<u32>(cached.alpha[layer]) != bitcast<u32>(original.alpha[layer])) { difference |= 4u; }
        if (cache.count > 0u) {
            let tile = ec_layer_tile(original.decoded[layer], 0.0);
            let before = ec_transition_boundary_weight(tile, vec2<i32>(floor(world)), fract(world));
            let mask = ec_cache_grime_mask(cache, cached.decoded[layer]);
            let after = ec_transition_boundary_weight_from_mask(tile, fract(world), mask);
            if (bitcast<u32>(before) != bitcast<u32>(after)) { difference |= 8u; }
        }
    }
    result[gid.x] = vec4<u32>(difference, cached.count, original.count, cache.count);
}
"#, "shaders/test/cached_terrain.wesl"));
        let mut pipeline = |key, shader, entry_point| {
            let wgsl = shaders.get(key, id(shader), &[]).unwrap();
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(entry_point), source: wgpu::ShaderSource::Wgsl(wgsl.as_str().into()),
            });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: None, layout: None, module: &module, entry_point: Some(entry_point),
                compilation_options: Default::default(), cache: None,
            })
        };
        let compare = pipeline(0, 0, "main");
        let baker = pipeline(1, 6, "bake");
        let texture = |width, height, layers, format, usage| device.create_texture(&wgpu::TextureDescriptor {
            label: None, size: wgpu::Extent3d { width, height, depth_or_array_layers: layers },
            mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
            format, usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | usage, view_formats: &[],
        });
        let side = ATLAS_SIDE as u32;
        let cells = texture(side, side, 1, wgpu::TextureFormat::R32Uint, wgpu::TextureUsages::empty());
        queue.write_texture(cells.as_image_copy(), bytemuck::cast_slice(&cell_data),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(side * 4), rows_per_image: Some(side) }, cells.size());
        let lookup_height = (LOOKUP_ROLES * LOOKUP_CAPACITY / LOOKUP_WIDTH) as u32;
        let lookup = texture(LOOKUP_WIDTH as u32, lookup_height, 1, wgpu::TextureFormat::Rgba32Uint, wgpu::TextureUsages::empty());
        let mut lookup_data = vec![[0u32; 4]; LOOKUP_ROLES * LOOKUP_CAPACITY];
        for (payload, value) in params.iter().enumerate() {
            if available[payload] { lookup_data[payload][3] = 1 | (1 << 16); }
            if let Some(value) = value { lookup_data[COVERAGE_ROLE * LOOKUP_CAPACITY + payload] = value.0; }
        }
        queue.write_texture(lookup.as_image_copy(), bytemuck::cast_slice(&lookup_data),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(LOOKUP_WIDTH as u32 * 16),
                rows_per_image: Some(lookup_height) }, lookup.size());
        let bases_side = (ATLAS_SIDE / SIDE) as u32;
        let bases = texture(bases_side, bases_side, 1, wgpu::TextureFormat::Rgba16Uint, wgpu::TextureUsages::empty());
        let mut base_data = vec![[u16::MAX; 4]; (bases_side * bases_side) as usize];
        for (chunk, pages) in CHUNKS.iter().zip(PAGES) {
            base_data[(chunk.y * bases_side + chunk.x) as usize] = [LIMITS[0], LIMITS[1], pages[0] as u16, MAP as u16];
        }
        queue.write_texture(bases.as_image_copy(), bytemuck::cast_slice(&base_data),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bases_side * 8), rows_per_image: Some(bases_side) },
            bases.size());
        let stacks = texture(LAYER_SIDE, LAYER_SIDE, STACK_LAYERS, wgpu::TextureFormat::Rgba32Uint,
            wgpu::TextureUsages::STORAGE_BINDING);
        let views = [cells.create_view(&Default::default()), lookup.create_view(&Default::default()),
            bases.create_view(&Default::default()), stacks.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default()
            })];
        let bytes = (CHUNKS.len() * SAMPLES * 16) as u64;
        let output = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: bytes,
            mapped_at_creation: false, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC });
        let readback = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: bytes,
            mapped_at_creation: false, usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST });
        let mode = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 16,
            mapped_at_creation: false, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST });
        let chunk_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None,
            contents: bytemuck::cast_slice(&CHUNKS.map(|chunk| chunk.to_array())), usage: wgpu::BufferUsages::STORAGE });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None, layout: &compare.get_bind_group_layout(0), entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&views[0]) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&views[1]) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&views[2]) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&views[3]) },
                wgpu::BindGroupEntry { binding: 4, resource: output.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 5, resource: mode.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 6, resource: chunk_buffer.as_entire_binding() },
            ],
        });
        // Maps `buffer` once the GPU ran `encoder`, and reads it.
        let read = |encoder: wgpu::CommandEncoder, buffer: &wgpu::Buffer| {
            queue.submit([encoder.finish()]);
            let (sender, receiver) = std::sync::mpsc::channel();
            buffer.slice(..).map_async(wgpu::MapMode::Read, move |value| sender.send(value).unwrap());
            device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(GPU_TIMEOUT) }).unwrap();
            receiver.recv().unwrap().unwrap();
            let bytes = buffer.slice(..).get_mapped_range().unwrap().to_vec();
            buffer.unmap();
            bytes
        };
        let dispatch = |groups| {
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(&compare); pass.set_bind_group(0, &group, &[]); pass.dispatch_workgroups(groups, 1, 1);
            }
            encoder.copy_buffer_to_buffer(&output, 0, &readback, 0, bytes);
            bytemuck::cast_slice::<u8, [u32; 4]>(&read(encoder, &readback)).to_vec()
        };
        // Bakes `jobs`, and returns the pages each one's stacks need.
        let bake = |jobs: &[BakeJob]| {
            let job_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None,
                contents: bytemuck::cast_slice(jobs), usage: wgpu::BufferUsages::STORAGE });
            let needed_bytes = (jobs.len() * size_of::<u32>()) as u64;
            let needed = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: needed_bytes,
                mapped_at_creation: false, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC });
            let needed_readback = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: needed_bytes,
                mapped_at_creation: false, usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST });
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None, layout: &baker.get_bind_group_layout(0), entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&views[0]) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&views[1]) },
                    wgpu::BindGroupEntry { binding: 120, resource: job_buffer.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 121, resource: needed.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 122, resource: wgpu::BindingResource::TextureView(&views[3]) },
                ],
            });
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(&baker); pass.set_bind_group(0, &group, &[]);
                pass.dispatch_workgroups(jobs.len() as u32, 1, 1);
            }
            encoder.copy_buffer_to_buffer(&needed, 0, &needed_readback, 0, needed_bytes);
            bytemuck::cast_slice::<u8, u32>(&read(encoder, &needed_readback)).iter().map(|&pages| pages as usize).collect::<Vec<_>>()
        };
        let set_mode = |value: [u32; 4]| queue.write_buffer(&mode, 0, bytemuck::cast_slice(&value));
        // The texels of a page.
        let page = |page: u32| {
            set_mode([3, page, 0, 0]);
            dispatch(PAGE_TEXELS as u32 / WORKGROUP_SIZE)[..PAGE_TEXELS].to_vec()
        };
        let samples = (CHUNKS.len() * SAMPLES) as u32 / WORKGROUP_SIZE;
        let hits = |result: &[[u32; 4]], chunk: usize| result[chunk * SAMPLES..][..SAMPLES].iter().filter(|sample| sample[3] > 0).count();

        // One page each: the corners beyond it get no layers, and the fragment rebuilds their stacks.
        let jobs: Vec<_> = CHUNKS.iter().zip(PAGES).map(|(&chunk, pages)| BakeJob::new(chunk, MAP, LIMITS, &pages[..1])).collect();
        let needed = bake(&jobs);
        assert!(needed[0] > 1, "chunk (1, 1)'s layers fit its first page");
        assert_eq!(needed[2], MAX_CHUNK_PAGES);
        let one_page = page(PAGES[0][0]);
        set_mode([0; 4]);
        let result = dispatch(samples);
        for (index, sample) in result.iter().enumerate() { assert_eq!(sample[0], 0, "one page, sample {index}: {sample:?}"); }
        for chunk in [0, 2] {
            assert!((1..SAMPLES).contains(&hits(&result, chunk)), "chunk {chunk}: {} hits", hits(&result, chunk));
        }

        // The pages they need: every corner's stack is cached, and the first page's corners keep their layers as the
        // bake into one laid them out.
        let jobs: Vec<_> = CHUNKS.iter().zip(PAGES).zip(&needed)
            .map(|((&chunk, pages), &needed)| BakeJob::new(chunk, MAP, LIMITS, &pages[..needed])).collect();
        assert_eq!(bake(&jobs), needed);
        let all_pages = page(PAGES[0][0]);
        assert_eq!(all_pages[GUARD_AT], [CHUNKS[0].x, CHUNKS[0].y, MAP, 1]);
        for (corner, header) in one_page[..GUARD_AT].iter().enumerate().filter(|(_, header)| header[0] > 0) {
            assert_eq!(all_pages[corner], *header, "corner {corner}");
            let (_, first) = tests::location(header[3]);
            let layers = first..first + header[0] as usize;
            assert_eq!(all_pages[layers.clone()], one_page[layers], "corner {corner}");
        }
        set_mode([0; 4]);
        let result = dispatch(samples);
        for (index, sample) in result.iter().enumerate() { assert_eq!(sample[0], 0, "all pages, sample {index}: {sample:?}"); }
        // A fragment reads the cache over an EC cell only: not over one whose EC textures are missing.
        for (index, chunk) in CHUNKS.iter().enumerate() {
            let origin = [chunk.x as usize * SIDE, chunk.y as usize * SIDE];
            let ec_cells = (0..SIDE * SIDE).filter(|cell| {
                cell_data[(origin[1] + cell / SIDE) * ATLAS_SIDE + origin[0] + cell % SIDE] >> CELL_SOURCE_SHIFT & CELL_SOURCE_MASK == EC_SOURCE
            }).count();
            assert_eq!(hits(&result, index), SAMPLES / (SIDE * SIDE) * ec_cells, "chunk {index}");
        }
        let probe = all_pages[PROBE_CORNER];
        assert_eq!(probe[0] as usize, MAX_STACK_LAYERS);
        assert_eq!(result[4 * SIDE * SIDE + PROBE_CORNER][1] as usize, MAX_STACK_LAYERS);
        // The centre sample of the dense corner hits the cache, whose layers lie in a next page.
        let dense = all_pages[DENSE_CORNER];
        assert_ne!(tests::location(dense[3]).0 as u32, PAGES[0][0]);
        assert_eq!(result[4 * SIDE * SIDE + DENSE_CORNER][3], dense[0]);

        set_mode([1, 0, 0, 0]);
        let role_rows = (LOOKUP_CAPACITY / LOOKUP_WIDTH) as u32;
        let role_region = wgpu::TexelCopyTextureInfo {
            origin: wgpu::Origin3d { x: 0, y: COVERAGE_ROLE as u32 * role_rows, z: 0 }, ..lookup.as_image_copy()
        };
        let role_extent = wgpu::Extent3d { width: LOOKUP_WIDTH as u32, height: role_rows, depth_or_array_layers: 1 };
        let role_layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(LOOKUP_WIDTH as u32 * 16),
            rows_per_image: Some(role_rows) };
        // Prove this is a cache hit, not a test that silently exercises fallback.
        queue.write_texture(role_region, &vec![0; LOOKUP_CAPACITY * 16], role_layout, role_extent);
        assert_eq!(dispatch(1)[0], [17, 0, 1, 0]);
        queue.write_texture(role_region, bytemuck::cast_slice(&lookup_data[COVERAGE_ROLE * LOOKUP_CAPACITY..]),
            role_layout, role_extent);
        let pixel_layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(16), rows_per_image: Some(1) };
        let pixel_extent = wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 };
        // A texel of a page, by its index there.
        let write_stack = |page: u32, index: usize, value: [u32; 4]| {
            let (layer, origin) = page_origin(page);
            queue.write_texture(wgpu::TexelCopyTextureInfo {
                origin: wgpu::Origin3d { x: origin.x + index as u32 % PAGE_SIDE, y: origin.y + index as u32 / PAGE_SIDE,
                    z: layer }, ..stacks.as_image_copy()
            }, bytemuck::cast_slice(&value), pixel_layout, pixel_extent)
        };
        let (probe_page, probe_first) = tests::location(probe[3]);
        write_stack(probe_page as u32, probe_first, [0xdead, 1, 1, 0]);
        let first_page = PAGES[0][0];
        write_stack(first_page, GUARD_AT, [1, 1, 1, 1]); // Wrong map: poisoned cache must be ignored.
        assert_eq!(dispatch(1)[0], [17, 17, 1, 1]);
        write_stack(first_page, GUARD_AT, [2, 1, 0, 1]); // Wrong native chunk.
        assert_eq!(dispatch(1)[0], [17, 17, 1, 1]);
        write_stack(first_page, GUARD_AT, [1, 1, 0, 1]);
        write_stack(first_page, PROBE_CORNER, [17, u32::MAX, u32::MAX, probe[3]]);
        assert_eq!(dispatch(1)[0], [17, 17, 1, 1]); // Wrong raw owner.

        // Each corner decodes its own alpha byte, every byte, to the original normalization's bits (land/coverage.wesl
        // `ec_cache_with_alphas`, `ec_cache_alpha`); the payload below them and the flags above them stay, and the bytes
        // take the weights' place.
        set_mode([2, FLAGS_AND_WEIGHTS, CORNER_BYTE_STEP, 0]);
        let result = dispatch(ALPHA_BYTES / WORKGROUP_SIZE);
        let low = |value: u32, bits: u32| value & ((1 << bits) - 1);
        for byte in 0..ALPHA_BYTES {
            let corners: [u32; 4] = std::array::from_fn(|corner| (byte + corner as u32 * CORNER_BYTE_STEP) % ALPHA_BYTES);
            let expected = corners.map(|byte| tests::original_alpha(byte as u8).to_bits());
            assert_eq!(result[byte as usize], expected, "byte {byte}");
            let layer = result[(ALPHA_BYTES + byte) as usize];
            assert_eq!(low(layer[2], PAYLOAD_BITS), byte, "byte {byte}");
            assert_eq!(layer[3] >> WEIGHTS_BITS, FLAGS_AND_WEIGHTS >> WEIGHTS_BITS, "byte {byte}");
            let bytes = (u64::from(layer[2]) | u64::from(layer[3]) << u32::BITS) >> PAYLOAD_BITS;
            let stored: [u32; 4] =
                std::array::from_fn(|corner| low((bytes >> (corner as u32 * ALPHA_BITS)) as u32, ALPHA_BITS));
            assert_eq!(stored, corners, "byte {byte}");
        }
    });
}
