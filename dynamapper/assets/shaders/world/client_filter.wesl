// ============================================================================
// client_filter.wesl — The KR client's texture filter (texture_filter 1 on the land, art_texture_filter 1 on the art).
//
// The client samples its sprite, grunge and terrain maps with plain bilinear from one level: no map is
// created with a mip filter and the DDS files carry a single level (results/uokr_atmosphere.md P2.2). Its
// orthographic view is 26 world units wide at any window size, so the screen footprint of a texel never
// shrinks below what that view gives.
//
// Our camera zooms out past that view; there a single level would alias. A 2 x 2 box of bilinear taps
// stands in for the mip levels the textures lack. Per screen axis the box spans the footprint of one pixel
// in texels, less what the client already leaves to one bilinear tap: the larger of one texel and the
// footprint at the client's view (the footprint divided by client_view_scale). At or inside the client's
// view the box is empty and one bilinear tap remains, the client's filter. Zoomed out, the box grows with
// the footprint as a mip level's texel would; past a box of about four texels its taps stop overlapping
// and the far zoom-out aliases again. The box stays at four taps because every land material sample
// carries it, and more taps per sample made the land shader too slow to compile. A sprite keeps the
// client's one tap until a pixel spans two texels (client_sprite_mip_box): short of that its box spans
// under a texel, and its taps cost far more than they change.
// ============================================================================

// Matches TEXTURE_FILTER_PIXEL_ART and TEXTURE_FILTER_CLIENT_BILINEAR in mesh_material.rs.
const TEXTURE_FILTER_PIXEL_ART: u32 = 0u;
const TEXTURE_FILTER_CLIENT_BILINEAR: u32 = 1u;

// The box's taps sit at the centres of its halves along each screen axis: a quarter of the box from the
// sample point.
const CLIENT_FILTER_BOX_TAP_OFFSET: f32 = 0.25;
// The box's taps, each of which weighs a quarter.
const CLIENT_FILTER_BOX_TAPS: u32 = 4u;
const CLIENT_FILTER_BOX_TAP_WEIGHT: f32 = 0.25;
// Shortest screen footprint, in texels, treated as a direction.
const CLIENT_FILTER_MIN_FOOTPRINT_TEXELS: f32 = 0.000001;
// How far a sampled box tap may lie from its point, in rectangle sizes: more than any view reaches, a cliff's nearly
// edge-on triangles included. The clamp is there for the compiler, which would otherwise fuse the offset's scaling into
// each tap's sum and keep its factors live.
const CLIENT_FILTER_BOX_TAP_REACH: f32 = 1024.0;

// The texels a bilinear tap reads along each axis of a rectangle `extent` texels wide, `first` and the one after it:
// repeated as a sampler's wrap address mode would, or clamped to the rectangle's edge texels.
struct ClientTapTexels {
  first: vec2<i32>,
  next: vec2<i32>,
}

// `first` holds whole numbers.
fn client_tap_texels(first: vec2<f32>, extent: vec2<i32>, wrap: bool) -> ClientTapTexels {
  let size = max(extent, vec2<i32>(1));
  if (wrap) {
    // The remainder is taken in floats: an integer one costs dozens of instructions on GPUs without an integer divider,
    // and the compiler may flatten this branch, computing it for the clamped taps too. Half a texel keeps the quotient
    // off the whole numbers, so its rounding never moves the floor, and the remainder is exact, for any `first` within
    // 2^20 texels. The callers pass a point of the rectangle, and at most an offset of a few rectangles.
    let repetition = floor((first + vec2<f32>(0.5)) / vec2<f32>(size));
    let wrapped = vec2<i32>(first - repetition * vec2<f32>(size));
    let next = wrapped + vec2<i32>(1);
    return ClientTapTexels(wrapped, select(next, vec2<i32>(0), next == size));
  }
  let clamped = vec2<i32>(first);
  return ClientTapTexels(clamp(clamped, vec2<i32>(0), size - vec2<i32>(1)),
    clamp(clamped + vec2<i32>(1), vec2<i32>(0), size - vec2<i32>(1)));
}

// A straight-alpha texel premultiplied: its colour weighs by its alpha in a filter's sum, so a transparent texel
// lends none. The Classic art's transparent texels are black, and a straight tap mixed that black into every edge.
fn client_premultiplied(texel: vec4<f32>) -> vec4<f32> {
  return vec4<f32>(texel.rgb * texel.a, texel.a);
}

// A premultiplied filter sum as straight alpha again: the colour of the texels that have alpha, transparent where
// none has.
fn client_straight(sum: vec4<f32>) -> vec4<f32> {
  if (sum.a <= 0.0) {
    return vec4<f32>(0.0);
  }
  return vec4<f32>(sum.rgb / sum.a, sum.a);
}

// The four texels a bilinear tap reads, and how far it lies from the first towards the next along each axis.
struct ClientBilinearTap {
  texels: ClientTapTexels,
  weight: vec2<f32>,
}

// The bilinear tap at `px`, in texels from the origin of a rectangle of `extent`, texel centres at i + 0.5.
fn client_bilinear_tap(px: vec2<f32>, extent: vec2<i32>, wrap: bool) -> ClientBilinearTap {
  let corner = px - vec2<f32>(0.5);
  let first = floor(corner);
  return ClientBilinearTap(client_tap_texels(first, extent, wrap), corner - first);
}

// One of the CLIENT_TAP_TEXELS texels of a bilinear tap, and its weight in the tap.
struct ClientTapTexel {
  texel: vec2<i32>,
  weight: f32,
}

const CLIENT_TAP_TEXELS: u32 = 4u;

// Texel `index` of `tap`: its lowest bit picks the column, the next one the row.
fn client_tap_texel(tap: ClientBilinearTap, index: u32) -> ClientTapTexel {
  let next = vec2<bool>((index & 1u) != 0u, (index & 2u) != 0u);
  let weight = select(vec2<f32>(1.0) - tap.weight, tap.weight, next);
  return ClientTapTexel(select(tap.texels.first, tap.texels.next, next), weight.x * weight.y);
}

// One bilinear tap inside a rectangle of an array texture (client_bilinear_tap). The four texels are loaded and
// blended here, so the taps never reach the atlas neighbours of the rectangle. With `premultiply` the texels blend
// premultiplied (client_premultiplied) and the tap is premultiplied; otherwise they blend as they are.
fn client_bilinear_rect(tex: texture_2d_array<f32>, layer: i32, origin: vec2<i32>, extent: vec2<i32>,
    px: vec2<f32>, wrap: bool, premultiply: bool) -> vec4<f32> {
  let tap = client_bilinear_tap(px, extent, wrap);
  let t0 = tap.texels.first;
  let t1 = tap.texels.next;
  var c00 = textureLoad(tex, origin + t0, layer, 0);
  var c10 = textureLoad(tex, origin + vec2<i32>(t1.x, t0.y), layer, 0);
  var c01 = textureLoad(tex, origin + vec2<i32>(t0.x, t1.y), layer, 0);
  var c11 = textureLoad(tex, origin + t1, layer, 0);
  if (premultiply) {
    c00 = client_premultiplied(c00);
    c10 = client_premultiplied(c10);
    c01 = client_premultiplied(c01);
    c11 = client_premultiplied(c11);
  }
  return mix(mix(c00, c10, tap.weight.x), mix(c01, c11, tap.weight.x), tap.weight.y);
}

// The emulated mip box along one screen axis, in texels, for a footprint of `step_texels` per pixel.
fn client_mip_box_texels(step_texels: f32, client_view_scale: f32) -> f32 {
  let client_footprint = max(1.0, step_texels / max(client_view_scale, 1.0));
  return max(step_texels - client_footprint, 0.0);
}

// The emulated mip box of a sample whose texel position moves by `dx_texels` and `dy_texels` per screen
// pixel: the offsets of its taps along each screen axis, in texels. Both are zero inside the client's view.
struct ClientMipBox {
  enabled: bool,
  offset_x: vec2<f32>,
  offset_y: vec2<f32>,
}

fn client_mip_box(dx_texels: vec2<f32>, dy_texels: vec2<f32>, client_view_scale: f32) -> ClientMipBox {
  let step_x = length(dx_texels);
  let step_y = length(dy_texels);
  let box_x = client_mip_box_texels(step_x, client_view_scale);
  let box_y = client_mip_box_texels(step_y, client_view_scale);
  return ClientMipBox(
    box_x > 0.0 || box_y > 0.0,
    dx_texels * (box_x * CLIENT_FILTER_BOX_TAP_OFFSET / max(step_x, CLIENT_FILTER_MIN_FOOTPRINT_TEXELS)),
    dy_texels * (box_y * CLIENT_FILTER_BOX_TAP_OFFSET / max(step_y, CLIENT_FILTER_MIN_FOOTPRINT_TEXELS)),
  );
}

// Under this footprint, in texels a screen pixel along both screen axes, a sprite takes the client's one bilinear tap
// instead of the emulated mip box. The KR-like art spans 1.25-1.75 texels a pixel at zoom 1, where the box is a
// quarter to three quarters of a texel: one tap changes few pixels by a few levels and takes about half the box's
// cost off that view (docs/agent_notes/gpu_frame_profile.md, item 4).
const CLIENT_FILTER_MIN_SPRITE_BOX_FOOTPRINT_TEXELS: f32 = 2.0;

// The emulated mip box of a sprite (client_mip_box): none under CLIENT_FILTER_MIN_SPRITE_BOX_FOOTPRINT_TEXELS. The
// land keeps client_mip_box: its box taps go through a bilinear sampler (client_filtered_rect_sampled).
fn client_sprite_mip_box(dx_texels: vec2<f32>, dy_texels: vec2<f32>, client_view_scale: f32) -> ClientMipBox {
  var box = client_mip_box(dx_texels, dy_texels, client_view_scale);
  box.enabled = box.enabled
    && max(length(dx_texels), length(dy_texels)) >= CLIENT_FILTER_MIN_SPRITE_BOX_FOOTPRINT_TEXELS;
  return box;
}

// Where the tap `tap` of the box's CLIENT_FILTER_BOX_TAPS lies for a sample at `px`, in texels: before or after it
// along the box's first axis, then along the second.
fn client_mip_box_tap(px: vec2<f32>, box: ClientMipBox, tap: u32) -> vec2<f32> {
  let along_x = select(px - box.offset_x, px + box.offset_x, (tap & 1u) != 0u);
  return select(along_x - box.offset_y, along_x + box.offset_y, (tap & 2u) != 0u);
}

// The client's filter on a sprite's rectangle: one bilinear tap, or the emulated mip box of four. `dx_texels` and
// `dy_texels` are the screen derivatives of `px`, taken before any wrap. Every tap loads its own texels, for
// textures bound without a bilinear sampler (the sprite atlas's samples nearest). The texels are straight alpha
// and blend premultiplied, so an edge keeps its own colour instead of darkening towards the transparent texels'
// black; the result is straight alpha, its alpha the plain filter's.
fn client_filtered_rect(tex: texture_2d_array<f32>, layer: i32, origin: vec2<i32>, extent: vec2<i32>,
    px: vec2<f32>, wrap: bool, dx_texels: vec2<f32>, dy_texels: vec2<f32>, client_view_scale: f32) -> vec4<f32> {
  let box = client_sprite_mip_box(dx_texels, dy_texels, client_view_scale);
  if (!box.enabled) {
    return client_straight(client_bilinear_rect(tex, layer, origin, extent, px, wrap, true));
  }
  return client_straight((client_bilinear_rect(tex, layer, origin, extent, client_mip_box_tap(px, box, 0u), wrap, true)
    + client_bilinear_rect(tex, layer, origin, extent, client_mip_box_tap(px, box, 1u), wrap, true)
    + client_bilinear_rect(tex, layer, origin, extent, client_mip_box_tap(px, box, 2u), wrap, true)
    + client_bilinear_rect(tex, layer, origin, extent, client_mip_box_tap(px, box, 3u), wrap, true))
    * CLIENT_FILTER_BOX_TAP_WEIGHT);
}

// A rectangle of an array texture as the sampler's taps take it (client_sampled_rect_tap). Every value is live through
// the four taps of the emulated mip box, the KR-like land shader's peak of registers, so the taps are placed from the
// rectangle's centre, in rectangle sizes: that takes three pairs of values instead of five
// (docs/agent_notes/shader_compile_progress.md, "The land pipeline's registers, again").
struct ClientSampledRect {
  // The rectangle's centre and size in the texture, normalized.
  centre: vec2<f32>,
  size: vec2<f32>,
  // How far from the centre a tap may lie, in rectangle sizes: half a texel short of the edge.
  reach: vec2<f32>,
}

fn client_wrapped_uv(uv: vec2<f32>, wrap: bool) -> vec2<f32> {
  return select(uv, fract(uv), wrap);
}

// One hardware bilinear tap of a rectangle at `uv`, in rectangle sizes from its origin: the point wrapped into the
// rectangle when it repeats, then kept half a texel inside it so the sampler never reaches the rectangle's atlas
// neighbours.
fn client_sampled_rect_tap(tex: texture_2d_array<f32>, smp: sampler, layer: i32, rect: ClientSampledRect,
    uv: vec2<f32>, wrap: bool) -> vec4<f32> {
  let from_centre = clamp(client_wrapped_uv(uv, wrap) - vec2<f32>(0.5), -rect.reach, rect.reach);
  return textureSampleLevel(tex, smp, rect.centre + from_centre * rect.size, layer, 0.0);
}

// As client_filtered_rect, for a texture with a bilinear sampler `smp`: the single tap still loads its four
// texels, so a repeating texture wraps exactly as the client's sampler does, while the emulated mip box takes
// the sampler's taps, which keep the many land samples small enough to compile. At a repetition seam the box
// taps clamp; the client never draws that zoom-out.
fn client_filtered_rect_sampled(tex: texture_2d_array<f32>, smp: sampler, layer: i32, origin: vec2<i32>,
    extent: vec2<i32>, px: vec2<f32>, wrap: bool, dx_texels: vec2<f32>, dy_texels: vec2<f32>,
    client_view_scale: f32) -> vec4<f32> {
  let box = client_mip_box(dx_texels, dy_texels, client_view_scale);
  if (!box.enabled) {
    return client_bilinear_rect(tex, layer, origin, extent, px, wrap, false);
  }
  let texels = vec2<f32>(max(extent, vec2<i32>(1)));
  let atlas_texels = vec2<f32>(textureDimensions(tex).xy);
  let rect = ClientSampledRect((vec2<f32>(origin) + 0.5 * texels) / atlas_texels, texels / atlas_texels,
    vec2<f32>(0.5) - vec2<f32>(0.5) / texels);
  // The box's corners as two diagonals through the point. Where a pixel's centre lies on a repetition seam, the sum's
  // last bit decides which side a tap reads: so the offsets are not wrapped, and client_mip_box makes offset_x before
  // offset_y, which has the compiler round the first and fuse the second into the sum.
  let reach = vec2<f32>(CLIENT_FILTER_BOX_TAP_REACH);
  let point = client_wrapped_uv(px / texels, wrap);
  let along = clamp((box.offset_x + box.offset_y) / texels, -reach, reach);
  let across = clamp((box.offset_x - box.offset_y) / texels, -reach, reach);
  return (client_sampled_rect_tap(tex, smp, layer, rect, point - along, wrap)
    + client_sampled_rect_tap(tex, smp, layer, rect, point + along, wrap)
    + client_sampled_rect_tap(tex, smp, layer, rect, point + across, wrap)
    + client_sampled_rect_tap(tex, smp, layer, rect, point - across, wrap)) * CLIENT_FILTER_BOX_TAP_WEIGHT;
}

// The client's filter on a sprite's atlas rectangle. `uv`, `uv_min`, `uv_max` and the derivatives are
// atlas-normalized.
fn client_filtered_atlas_rect(tex: texture_2d_array<f32>, layer: i32, uv: vec2<f32>, uv_min: vec2<f32>,
    uv_max: vec2<f32>, wrap: bool, uv_dx: vec2<f32>, uv_dy: vec2<f32>, client_view_scale: f32) -> vec4<f32> {
  let atlas_size = vec2<f32>(textureDimensions(tex).xy);
  let origin = vec2<i32>(round(uv_min * atlas_size));
  let extent = max(vec2<i32>(round((uv_max - uv_min) * atlas_size)), vec2<i32>(1));
  return client_filtered_rect(tex, layer, origin, extent, (uv - uv_min) * atlas_size, wrap,
    uv_dx * atlas_size, uv_dy * atlas_size, client_view_scale);
}
