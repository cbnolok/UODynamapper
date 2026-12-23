// The statistics of sprites of an atlas (sprite_stats.rs), a workgroup a sprite, over the texels whose alpha is at
// least MIN_ALPHA (the opaque ones): their alpha-weighted mean colour, their bounding box, and the share of the box
// they cover; whether the sprite is a cutout; and the sprite's levels, its shrunk copies, each texel the mean of a
// square block of the sprite's own texels by the same rule; and for a sprite with a mask of its grey texels, the grey
// in each of those means. The texels are read as stored, so an sRGB atlas gives a linear mean; a grey one counts as its
// red in every channel, since a block-compressed atlas gives the greys beside a coloured texel a cast of its colour.

struct Job {
    layer: u32,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    record: u32,
    // Where the sprite's levels start in `levels`, in texels.
    levels: u32,
    // The word of `levels` where the mask of its grey texels starts, or 0 for none.
    mask: u32,
    flags: u32,
}

// `Job::flags`: the job writes the sprite's levels. A sprite whose rectangle another job measures too only points its
// record at them.
const JOB_WRITES_LEVELS: u32 = 1u;
// `Job::mask` of a sprite without one.
const NO_MASK: u32 = 0u;

// The alpha from which a texel counts as opaque.
override MIN_ALPHA: f32;

@group(0) @binding(0) var atlas: texture_2d_array<f32>;
@group(0) @binding(1) var<storage, read> jobs: array<Job>;
// A sprite's record (`SPRITE_STATS_RECORD_BYTES`), two vectors. The first: the mean's red and green, then its blue
// and the coverage, as f16 pairs; the box's top left corner and its bottom right one (exclusive), as unorm16 pairs of
// the sprite's width and height. The second: where its levels start in `levels`, its width and height as a u16 pair,
// 1 for a cutout (a sprite whose every texel is opaque or of alpha 0) or 0, and where its mask starts, or 0. A sprite
// without an opaque texel has a record of zeros.
@group(0) @binding(2) var<storage, read_write> records: array<vec4<u32>>;
// The sprites' levels (`sprite_level_texels`): levels FIRST_LEVEL to LAST_LEVEL in turn, each row by row; level k is
// ceil(width / 2^k) by ceil(height / 2^k) texels, texel (x, y) the block of the sprite's texels from (x, y) * 2^k,
// cut at the sprite's edges. A texel is its block's opaque texels' mean, sRGB-encoded, in the low three bytes and
// the share of the block they cover, rounded up to 1/255, in the high one; a block without an opaque texel is zero.
// After the levels of a sprite with a mask, the grey in each of their texels in the same order, then in the sprite's
// mean, a word each: its opaque grey texels' red (a grey's every channel) by their weight in the mean, linear, then
// that weight, as unorm16. The masks lie in this buffer too, written before the pass: a bit a texel, set for a grey
// one, in rows of whole words from each word's lowest bit.
@group(0) @binding(3) var<storage, read_write> levels: array<u32>;

const WORKGROUP_SIZE: u32 = 256u;
const NO_TEXEL: u32 = 0xffffffffu;
const RECORD_VECTORS: u32 = 2u;
// The first and last levels (`SPRITE_FIRST_LEVEL`, `SPRITE_LAST_LEVEL`).
const FIRST_LEVEL: u32 = 2u;
const LAST_LEVEL: u32 = 5u;
// A lane reads a block of the first level; the sprite is read in tiles of a last level's block, a pass of tiles at a
// time, and each level of a tile is reduced from the one before in workgroup memory.
const BLOCK_SIDE: u32 = 1u << FIRST_LEVEL;
const TILE_SIDE: u32 = 1u << LAST_LEVEL;
const TILE_BLOCK_SIDE: u32 = TILE_SIDE / BLOCK_SIDE;
const TILE_BLOCKS: u32 = TILE_BLOCK_SIDE * TILE_BLOCK_SIDE;
const PASS_TILES: u32 = WORKGROUP_SIZE / TILE_BLOCKS;
// A level texel's coverage byte.
const COVERAGE_STEPS: u32 = 255u;
const COVERAGE_SHIFT: u32 = 24u;
const COLOUR_BYTES_MASK: u32 = 0x00ffffffu;
// A mask's word holds 2^MASK_WORD_SHIFT texels.
const MASK_WORD_SHIFT: u32 = 5u;

// The sRGB encoding (IEC 61966-2-1), as the GPU's sRGB formats apply it.
const SRGB_LINEAR_LIMIT: f32 = 0.0031308;
const SRGB_LINEAR_SLOPE: f32 = 12.92;
const SRGB_SCALE: f32 = 1.055;
const SRGB_OFFSET: f32 = 0.055;
const SRGB_GAMMA: f32 = 2.4;

// The pass is compiled without zeroing the workgroup memory below (sprite_stats.rs): FXC (Direct3D 12's compiler
// before DXC) took about 40 s to compile the zeroing, on the render thread. So every element must be written before it
// is read.

// The lanes' sums of their opaque texels' premultiplied colour and alpha, and of the grey ones' premultiplied red and
// alpha.
var<workgroup> colour_sums: array<vec4<f32>, WORKGROUP_SIZE>;
var<workgroup> grey_sums: array<vec2<f32>, WORKGROUP_SIZE>;
// A pass's blocks of one level, a tile's after another's: the same sums of their opaque texels, and their count.
var<workgroup> block_colours: array<vec4<f32>, WORKGROUP_SIZE>;
var<workgroup> block_greys: array<vec2<f32>, WORKGROUP_SIZE>;
var<workgroup> block_counts: array<u32, WORKGROUP_SIZE>;
var<workgroup> opaque_count: atomic<u32>;
// The texels with some alpha that are not opaque.
var<workgroup> partial_count: atomic<u32>;
var<workgroup> box_min_x: atomic<u32>;
var<workgroup> box_min_y: atomic<u32>;
var<workgroup> box_max_x: atomic<u32>;
var<workgroup> box_max_y: atomic<u32>;

fn encode_srgb(linear: vec3<f32>) -> vec3<f32> {
    let c = clamp(linear, vec3<f32>(0.0), vec3<f32>(1.0));
    let high = SRGB_SCALE * pow(c, vec3<f32>(1.0 / SRGB_GAMMA)) - SRGB_OFFSET;
    return select(high, c * SRGB_LINEAR_SLOPE, c <= vec3<f32>(SRGB_LINEAR_LIMIT));
}

// The size of level `level` of a sprite of `size`.
fn level_size(size: vec2<u32>, level: u32) -> vec2<u32> {
    return (size + (1u << level) - 1u) >> vec2<u32>(level);
}

// Where level `level` of a sprite of `size` starts among its levels.
fn level_start(size: vec2<u32>, level: u32) -> u32 {
    var start = 0u;
    for (var before = FIRST_LEVEL; before < level; before++) {
        let before_size = level_size(size, before);
        start += before_size.x * before_size.y;
    }
    return start;
}

// 1 for a grey texel `at` of the sprite of `job`, a sprite with a mask, 0 for another.
fn mask_texel(job: Job, at: vec2<u32>) -> f32 {
    let row_words = level_size(vec2<u32>(job.width, job.height), MASK_WORD_SHIFT).x;
    let word = levels[job.mask + at.y * row_words + (at.x >> MASK_WORD_SHIFT)];
    return f32(extractBits(word, at.x % (1u << MASK_WORD_SHIFT), 1u));
}

// The word of the grey `grey` in the opaque texels that sum to `colour`.
fn grey_word(grey: vec2<f32>, colour: vec4<f32>) -> u32 {
    return pack2x16unorm(grey / colour.a);
}

// Writes texel `at` of level `level` of the sprite of `job`, the block whose opaque texels sum to `colour`, the grey
// ones to `grey`, and number `count`; a block wholly past the sprite's edge has none. `start` is where the level starts
// among the sprite's levels (`level_start`), `greys` where the grey of them all does in `levels`.
fn write_level_texel(job: Job, level: u32, start: u32, greys: u32, at: vec2<u32>, colour: vec4<f32>, grey: vec2<f32>,
    count: u32) {
    let size = vec2<u32>(job.width, job.height);
    let level_texels = level_size(size, level);
    if (any(at >= level_texels)) {
        return;
    }
    var texel = 0u;
    var texel_grey = 0u;
    if (count > 0u) {
        let origin = at << vec2<u32>(level);
        let extent = min(origin + (1u << level), size) - origin;
        let area = extent.x * extent.y;
        let coverage = (count * COVERAGE_STEPS + area - 1u) / area;
        texel = (pack4x8unorm(vec4<f32>(encode_srgb(colour.rgb / colour.a), 0.0)) & COLOUR_BYTES_MASK)
            | (coverage << COVERAGE_SHIFT);
        texel_grey = grey_word(grey, colour);
    }
    let index = start + at.y * level_texels.x + at.x;
    levels[job.levels + index] = texel;
    if (job.mask != NO_MASK) {
        levels[greys + index] = texel_grey;
    }
}

@compute @workgroup_size(WORKGROUP_SIZE)
fn sprite_stats(@builtin(workgroup_id) group: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) lane: u32) {
    let job_index = group.x + group.y * groups.x;
    // A workgroup past the last job measures an empty sprite and writes nothing. It does not return: WARP, Direct3D 12's
    // software device, crashes translating a compute shader that returns before a workgroup barrier.
    let has_job = job_index < arrayLength(&jobs);
    var job = Job();
    if (has_job) {
        job = jobs[job_index];
    }
    if (lane == 0u) {
        atomicStore(&opaque_count, 0u);
        atomicStore(&partial_count, 0u);
        atomicStore(&box_min_x, NO_TEXEL);
        atomicStore(&box_min_y, NO_TEXEL);
        atomicStore(&box_max_x, 0u);
        atomicStore(&box_max_y, 0u);
    }
    workgroupBarrier();

    let size = vec2<u32>(job.width, job.height);
    let tiles = (size + TILE_SIDE - 1u) / TILE_SIDE;
    let tile_count = tiles.x * tiles.y;
    let writes_levels = (job.flags & JOB_WRITES_LEVELS) != 0u;
    let first_level_start = level_start(size, FIRST_LEVEL);
    let level_texels = level_start(size, LAST_LEVEL + 1u);
    let greys = job.levels + level_texels;
    // The lane's tile of a pass and its block of the first level there.
    let tile_slot = lane / TILE_BLOCKS;
    let block = lane % TILE_BLOCKS;
    let block_at = vec2<u32>(block % TILE_BLOCK_SIDE, block / TILE_BLOCK_SIDE);

    var sum = vec4<f32>(0.0);
    var grey_sum = vec2<f32>(0.0);
    var count = 0u;
    var partial = 0u;
    var low = vec2<u32>(NO_TEXEL);
    var high = vec2<u32>(0u);
    for (var first_tile = 0u; first_tile < tile_count; first_tile += PASS_TILES) {
        let tile = first_tile + tile_slot;
        let tile_at = vec2<u32>(tile % tiles.x, tile / tiles.x);
        var block_colour = vec4<f32>(0.0);
        var block_grey = vec2<f32>(0.0);
        var block_count = 0u;
        if (tile < tile_count) {
            let origin = tile_at * TILE_SIDE + block_at * BLOCK_SIDE;
            for (var y = 0u; y < BLOCK_SIDE; y++) {
                for (var x = 0u; x < BLOCK_SIDE; x++) {
                    let texel_at = origin + vec2<u32>(x, y);
                    if (all(texel_at < size)) {
                        let texel = textureLoad(atlas, vec2<u32>(job.x, job.y) + texel_at, job.layer, 0);
                        if (texel.a >= MIN_ALPHA) {
                            var colour = texel.rgb;
                            if (job.mask != NO_MASK) {
                                let grey = mask_texel(job, texel_at);
                                colour = mix(colour, vec3<f32>(texel.r), grey);
                                block_grey += grey * vec2<f32>(texel.r * texel.a, texel.a);
                            }
                            block_colour += vec4<f32>(colour * texel.a, texel.a);
                            block_count += 1u;
                            low = min(low, texel_at);
                            high = max(high, texel_at);
                        } else if (texel.a > 0.0) {
                            partial += 1u;
                        }
                    }
                }
            }
            if (writes_levels) {
                write_level_texel(job, FIRST_LEVEL, first_level_start, greys, tile_at * TILE_BLOCK_SIDE + block_at,
                    block_colour, block_grey, block_count);
            }
        }
        sum += block_colour;
        grey_sum += block_grey;
        count += block_count;
        block_colours[lane] = block_colour;
        block_greys[lane] = block_grey;
        block_counts[lane] = block_count;
        workgroupBarrier();

        // Each coarser level from the one before: a lane a block, the sum of its four of the level before, which the
        // blocks of the pass's tiles hold side by side (a tile's `side` x `side` blocks, row by row).
        var side = TILE_BLOCK_SIDE;
        for (var level = FIRST_LEVEL + 1u; level <= LAST_LEVEL; level++) {
            let parent_side = side / 2u;
            let tile_parents = parent_side * parent_side;
            let parent_slot = lane / tile_parents;
            let parent = lane % tile_parents;
            let parent_at = vec2<u32>(parent % parent_side, parent / parent_side);
            let is_parent = lane < PASS_TILES * tile_parents;
            // Worked out where every lane runs: when level_start's loop over the level runs in a branch only some
            // lanes take, FXC (Direct3D 12's compiler before DXC) took the level for a lane's own value and refused
            // the barriers of this loop.
            let start = level_start(size, level);
            var parent_colour = vec4<f32>(0.0);
            var parent_grey = vec2<f32>(0.0);
            var parent_count = 0u;
            if (is_parent) {
                for (var dy = 0u; dy < 2u; dy++) {
                    for (var dx = 0u; dx < 2u; dx++) {
                        let child = parent_slot * side * side + (parent_at.y * 2u + dy) * side + parent_at.x * 2u + dx;
                        parent_colour += block_colours[child];
                        parent_grey += block_greys[child];
                        parent_count += block_counts[child];
                    }
                }
            }
            workgroupBarrier();
            if (is_parent) {
                // The lane is the block's place: its tile's blocks, then the block's.
                block_colours[lane] = parent_colour;
                block_greys[lane] = parent_grey;
                block_counts[lane] = parent_count;
                let parent_tile = first_tile + parent_slot;
                if (writes_levels && parent_tile < tile_count) {
                    let parent_tile_at = vec2<u32>(parent_tile % tiles.x, parent_tile / tiles.x);
                    write_level_texel(job, level, start, greys, parent_tile_at * parent_side + parent_at,
                        parent_colour, parent_grey, parent_count);
                }
            }
            workgroupBarrier();
            side = parent_side;
        }
    }

    colour_sums[lane] = sum;
    grey_sums[lane] = grey_sum;
    if (partial > 0u) {
        atomicAdd(&partial_count, partial);
    }
    if (count > 0u) {
        atomicAdd(&opaque_count, count);
        atomicMin(&box_min_x, low.x);
        atomicMin(&box_min_y, low.y);
        atomicMax(&box_max_x, high.x);
        atomicMax(&box_max_y, high.y);
    }
    workgroupBarrier();
    for (var stride = WORKGROUP_SIZE / 2u; stride > 0u; stride /= 2u) {
        if (lane < stride) {
            colour_sums[lane] += colour_sums[lane + stride];
            grey_sums[lane] += grey_sums[lane + stride];
        }
        workgroupBarrier();
    }

    if (lane == 0u && has_job) {
        let opaque = atomicLoad(&opaque_count);
        var stats = vec4<u32>(0u);
        var placement = vec4<u32>(0u);
        if (opaque > 0u) {
            let total = colour_sums[0];
            let mean = total.rgb / total.a;
            let box_min = vec2<u32>(atomicLoad(&box_min_x), atomicLoad(&box_min_y));
            let box_max = vec2<u32>(atomicLoad(&box_max_x), atomicLoad(&box_max_y)) + 1u;
            let box_size = vec2<f32>(box_max - box_min);
            let coverage = f32(opaque) / (box_size.x * box_size.y);
            let sprite_size = vec2<f32>(size);
            stats = vec4<u32>(pack2x16float(mean.rg), pack2x16float(vec2<f32>(mean.b, coverage)),
                pack2x16unorm(vec2<f32>(box_min) / sprite_size), pack2x16unorm(vec2<f32>(box_max) / sprite_size));
            placement = vec4<u32>(job.levels, job.width | (job.height << 16u),
                select(0u, 1u, atomicLoad(&partial_count) == 0u), job.mask);
            if (writes_levels && job.mask != NO_MASK) {
                levels[greys + level_texels] = grey_word(grey_sums[0], total);
            }
        }
        records[job.record * RECORD_VECTORS] = stats;
        records[job.record * RECORD_VECTORS + 1u] = placement;
    }
}
