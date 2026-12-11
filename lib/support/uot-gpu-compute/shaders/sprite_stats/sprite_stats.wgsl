// The statistics of sprites of an atlas (sprite_stats.rs), a workgroup a sprite, over the texels whose alpha is at
// least MIN_ALPHA (the opaque ones): their alpha-weighted mean colour, their bounding box, and the share of the box
// they cover. The texels are read as stored, so an sRGB atlas gives a linear mean.

struct Job {
    layer: u32,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    record: u32,
    _pad: vec2<u32>,
}

// The alpha from which a texel counts as opaque.
override MIN_ALPHA: f32;

@group(0) @binding(0) var atlas: texture_2d_array<f32>;
@group(0) @binding(1) var<storage, read> jobs: array<Job>;
// A sprite's record (`SPRITE_STATS_RECORD_BYTES`): the mean's red and green, then its blue and the coverage, as f16
// pairs; the box's top left corner and its bottom right one (exclusive), as unorm16 pairs of the sprite's width and
// height. A sprite without an opaque texel has a record of zeros.
@group(0) @binding(2) var<storage, read_write> records: array<vec4<u32>>;

const WORKGROUP_SIZE: u32 = 256u;
const NO_TEXEL: u32 = 0xffffffffu;

// The lanes' sums of their opaque texels' premultiplied colour and alpha.
var<workgroup> colour_sums: array<vec4<f32>, WORKGROUP_SIZE>;
var<workgroup> opaque_count: atomic<u32>;
var<workgroup> box_min_x: atomic<u32>;
var<workgroup> box_min_y: atomic<u32>;
var<workgroup> box_max_x: atomic<u32>;
var<workgroup> box_max_y: atomic<u32>;

@compute @workgroup_size(WORKGROUP_SIZE)
fn sprite_stats(@builtin(workgroup_id) group: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) lane: u32) {
    let job_index = group.x + group.y * groups.x;
    if (job_index >= arrayLength(&jobs)) {
        return;
    }
    let job = jobs[job_index];
    if (lane == 0u) {
        atomicStore(&opaque_count, 0u);
        atomicStore(&box_min_x, NO_TEXEL);
        atomicStore(&box_min_y, NO_TEXEL);
        atomicStore(&box_max_x, 0u);
        atomicStore(&box_max_y, 0u);
    }
    workgroupBarrier();

    var sum = vec4<f32>(0.0);
    var count = 0u;
    var low = vec2<u32>(NO_TEXEL);
    var high = vec2<u32>(0u);
    let texels = job.width * job.height;
    for (var index = lane; index < texels; index += WORKGROUP_SIZE) {
        let texel_at = vec2<u32>(index % job.width, index / job.width);
        let texel = textureLoad(atlas, vec2<u32>(job.x, job.y) + texel_at, job.layer, 0);
        if (texel.a >= MIN_ALPHA) {
            sum += vec4<f32>(texel.rgb * texel.a, texel.a);
            count += 1u;
            low = min(low, texel_at);
            high = max(high, texel_at);
        }
    }
    colour_sums[lane] = sum;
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
        }
        workgroupBarrier();
    }

    if (lane == 0u) {
        let opaque = atomicLoad(&opaque_count);
        var record = vec4<u32>(0u);
        if (opaque > 0u) {
            let total = colour_sums[0];
            let mean = total.rgb / total.a;
            let box_min = vec2<u32>(atomicLoad(&box_min_x), atomicLoad(&box_min_y));
            let box_max = vec2<u32>(atomicLoad(&box_max_x), atomicLoad(&box_max_y)) + 1u;
            let box_size = vec2<f32>(box_max - box_min);
            let coverage = f32(opaque) / (box_size.x * box_size.y);
            let sprite_size = vec2<f32>(f32(job.width), f32(job.height));
            record = vec4<u32>(pack2x16float(mean.rg), pack2x16float(vec2<f32>(mean.b, coverage)),
                pack2x16unorm(vec2<f32>(box_min) / sprite_size), pack2x16unorm(vec2<f32>(box_max) / sprite_size));
        }
        records[job.record] = record;
    }
}
