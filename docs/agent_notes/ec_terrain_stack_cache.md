# EC terrain ownership cache

`texture_cache/land/coverage/cache` precomputes the existing fragment shader's
sorted material stack and four normalized ownership-mask values at each bilinear
corner of a native 32×32 map chunk. This moves reconstruction out of the fragment loop;
it does not replace the recovered ownership rules or the terrain shading policy.
The uncached implementation remains in `land/coverage.wesl` for missing,
unsettled and uncached neighborhoods. `land/main.wesl` keeps its shading calls.

The fragment reader streams cached layers through the compact `EcTerrainCache`
view and `ec_cache_layer`. The cached view contains no fallback arrays. Chunk,
map and raw-owner guards, record layout and alpha evaluation remain the same.
The original private layer/alpha arrays are constructed only on a miss.

`compose_ec_terrain` receives a literal cached/uncached selector at its two call
sites. The cached call has a zero-value fallback argument that is never read;
the uncached call receives the original reconstruction. This keeps one layer,
bank and shading policy while allowing the compiler to remove the cached call's
unused array state. Avoid putting both views into one fragment-local struct:
an intermediate version caused the AMD driver to emit 340 bytes of scratch
clears before the first branch, even for hits and the flat diagnostic. The
separate views remove those eager clears in the inspected NIR and assembly.
This is a measured compiler result, not a vendor-specific runtime feature.

The geometry normal is reconstructed once per fragment and shared by all
material passes. It depends on the same world position, mesh normal, height
neighborhood and LOD controls for every pass, including a neighboring bank base.
Authored material normal-map overrides remain inside each shading call.

Classic lighting uses the vertex Lambert and does not consume this fragment
normal. `land_surface_normal` skips fragment reconstruction for Classic unless
KR-profile shadow weathering is enabled with nonzero effective strength. Keep
that exception: the lighting mode and post-process profile can be combined
independently. Classic vertex bicubic/bent normals and their Gouraud lighting
remain active according to the preset; this guard only skips unused fragment
work. Material micro-contrast, transition grime, light decals and Classic's
color-wash shadow input do not consume the fragment normal.

Filtered native comparisons require the continuous footprint described in
[ec_terrain_filtering.md](ec_terrain_filtering.md).

## Exact inputs and representation

The builder uses raw map cells, original per-material parameters, effective EC
image availability, resident wet/reviewed-liquid flags, and the existing chunk's first/last retained passes. It
preserves canonical base aliases, first row-major non-base aliases, stable signed
key ordering, the 49-pass key limit, positive-exponent exterior-edge membership,
and the original cardinal/diagonal mask bytes. Point and bilinear filtering stay
in the shader. A layer's alpha at each of its four corners is one of four
values: 0, the material's cardinal byte, its diagonal byte, or 1.0 where the
layer owns the corner. The cache stores a two-bit code per corner, and the
shader (`ec_cache_alpha`) normalizes the byte the code names as the original
shader does, retaining exact zero/one values: 1.0 for 255, otherwise the byte
times the f32 reciprocal of 255 (0x3B808081). The uncached path divides by
255.0, which this GPU's compiler turns into that multiply; a true division
differs in 126 of the 256 bytes. Storing byte masks and renormalizing them
by a division in the cached shader produced repeatable precision differences
in native captures. A unit test pins the shader's constant to the reciprocal's
bits, and the Vulkan test the decode of all 256 bytes under every code.
A 34×34 raw halo supplies native chunk-border ownership.

A chunk's stacks fill pages, 64×64 RGBA32Uint texels (64 KiB) each, of binding
118 (`cache.rs` `build_stack_pages`). In its first page, the one the bases name,
texel `y*32+x` holds corner (x, y)'s header: its layer count, the 2×2 cells' raw
IDs as two pairs, and the location of its layers. Texel 1024 is the guard,
`[chunk x, chunk y, map, 1]`. The layers follow from texel 1025, one texel each,
corner after corner, at most 17 a corner: the canonical material; four eight-bit
transition-grime neighbor masks; the raw alias in the low 16 bits with the four
alpha codes above it; and the weights and flags. Sorting finishes before a layer
is written: its former signed-key word holds the grime masks, selected by the
same owning-cell delta as the raw guard. The corners the first page's 3,071
layer texels have no room for go on into the next pages, from their first texel;
a corner's layers lie in one page. Most chunks take one page. A checkerboard of
16 materials, every 4×4 scan holding all of them, takes the most: 16,400 layer
texels, five pages. A header's location packs its first layer's texel (12 bits)
and its page (16). The bake writes page ordinals there, and the cache rewrites
them to the pages it takes (`place_pages`), any of them, in any layer. The
shader takes the location from the header and adds the owning corner of the
bilinear 2×2 (2 bits) to it, in one u32; a unit test proves the fields fit.

Binding 118 is a 2D array of 1024×1024-texel layers (16 MiB, 256 pages each),
as many as the view needs within the budget (below). CC-only sessions retain a
one-texel sentinel. Binding 117's chunk LUT contains `[first, last, page, map]`
in RGBA16Uint; 65535 means no published page, so the cache holds at most 255
layers (4,080 MiB). The shader checks chunk/map identity and the current raw
payload before using a cache entry, and bounds the page by the texture's layers.

Grime bits are west/east/north/south, then NW/NE/SW/SE. A neighbor qualifies only
with a present, nonzero EC image extent, a different raw payload and matching
liquid classification. The shaded stack layer derives its liquid status from
its packed class/reviewed flag; neighbors use the resident metadata's wet or
reviewed-liquid flag, exactly as the original shader does. Canonical aliases
must not replace this raw-payload comparison. `land/transitions.wesl` retains
the original cardinal/diagonal expressions and maximum accumulation order.
Only the neighbor decisions move to the cache, with no extra texture or binding.
Uncached/raw shading and an extra neighboring bank material retain the original
metadata reads; a mask value of 256 identifies that fallback.

## Scheduling and coherence

The bounded cache follows the view, including perspective and free-camera
movement: `desired_chunks` projects each native chunk's ground into it and takes
the chunks it shows, nearest the viewport-center ray's ground intersection first,
then the ring around them, which it shows next when it moves, at most as many as
the budget holds. They are listed again only when the camera, the viewport or the
map changes. At most two bakes complete per frame (`BAKES_PER_FRAME`). The builder
reads already cached native map blocks; it performs no file I/O. A missing
in-world halo block defers baking. Existing entries need no rebake after CPU
block eviction because loaded map contents and source parameters are immutable.

An entry is published only after its entire raw halo agrees with the resident
metadata atlas and all writes for that metadata revision have been submitted.
Mapping changes invalidate residency just as pixel changes do. Map changes clear
entries; changed chunk pass limits invalidate the corresponding LUT entry.
No image or material mutation occurs while the cache is idle.

Baking also waits for submitted metadata and a matching full halo, then snapshots
its liquid flags. A later revision that changes these flags requires a rebake
before publication. Height flags do not affect grime
decisions. Evicted or mismatched sources unpublish the entry while retaining its
immutable data for reuse after residency returns. A deferred bake cannot publish
an old entry with different pass limits.

The first bake grows the one-texel sentinel to the layers the view needs, and
later growths and shrinks resize it again. Each resize changes the GPU
texture/view, so it must also invalidate the shared land material.
Bevy 0.20's `GpuImage::prepare_asset` reuses the texture/view for subsequent
same-descriptor uploads, but replaces them on a resize (copying the layers that
stay, `copy_on_resize`). Changing image data alone
does not refresh an already prepared material's binding. Without the
rebind, CPU telemetry can report sixteen published chunks while the first scene
still samples the sentinel and reconstructs some terrain uncached. Teleporting
can conceal this by refreshing other shared uniforms. A shader that marks actual
cache misses magenta detects the problem; chunk-count telemetry alone cannot.

## Budget, growth and shrink

The graphics setting `ec_terrain_cache_mib` (default 256, `DEFAULT_BUDGET_MIB`;
the Preferences' Texture section has a slider) bounds the texture: whole 16 MiB
layers, at least one, at most 255 and the device's `max_texture_array_layers`.
The default's 16 layers hold 4,096 pages; a 3840×2160 view shows 3,255 chunks
at zoom 19, and a 1900×1000 one 795.

- **Growth.** The view needs the layers that hold a page for each of its chunks
  and the further pages of those baked; a bake that finds too few pages grows
  the texture to them at once, then a layer at a time, never past the budget.
  When the budget is short, the chunks nearest the view's centre win: the list
  is cut at as many chunks as it has pages, and they are baked nearest first.
- **Allocation.** A bake takes its pages together, each the lowest free page,
  else the lowest page of a chunk the view no longer wants (evicting that
  chunk's pages together), else grows the texture. The chunks fill the low
  layers, so the top ones empty out.
- **Shrink.** Once the view has needed fewer layers than the texture holds for
  `SHRINK_HOLD` (5 s), the top layers go, with the chunks still in them. During
  the hold, the chunks the view wants in them are baked again into the layers
  that stay. A budget lowered below the layers drops them at once. Beyond zoom 20
  the view needs no page, so the cache shrinks to one layer after the hold.
  Each resize logs `EC terrain stack cache: A to B layers (N MiB)`.
- **Overflow.** A chunk the budget has too few pages for takes none and is
  remembered as baked without them, its fragments rebuilding their stacks as a
  miss does. It is baked again when the view's chunks change, or its pass limits
  or its cells' flags; not every frame.
- **Bookkeeping.** The entries by chunk, each page's chunk, the free and the
  evictable pages (ordered sets), the entries to check against the atlas and
  those whose publication may have changed. An idle frame touches none of them:
  its cost does not grow with the budget. A view change costs a pass over its
  chunks, an atlas change one over the chunks whose halo it touched.
- **Uploads.** The render world writes a bake's pages together
  (`sys_render_upload`), and the bakes in order. A bake waits for the texture
  grown to its pages' layers, and the later ones wait with it. A bake with a
  page in a layer a shrink drops goes with it.

The cache's bookkeeping does not depend on how a chunk is baked: a bake hands it
its pages' texels, whose count it allocates, with page ordinals in the headers'
locations, which `place_pages` rewrites.

The metadata uploader stages in `First`, before `Update` writes newer data.
Therefore a staged batch carries its own revision and image identity: extraction
must not label it with the current CPU revision. Budget backlogs retain their
order. Missing GPU images defer uploads instead of discarding them. Replacing an
atlas image drops its predecessor's queued and staged writes; they must never
target the replacement's layers. The shared submitted revision advances only
after the full batch backlog is issued. This is queue submission ordering, not
a GPU completion fence or an arbitrary settling delay.

The opt-in local `status` command exposes CPU/submitted metadata revisions,
pending writes and published chunk count, and the cache's layers, pages taken
and overflowed chunks (`terrain.stack_cache`). Those fields establish metadata
readiness, not color-texture residency or shader compilation completion.

## Measured

2026-12-09, Britain at 1900×1000 in Enhanced, the default budget (Radeon 880M; the
GPU times are in [gpu_frame_profile.md](gpu_frame_profile.md#packed-pages)):

| Zoom | Chunks | Pages | Layers | Overflowed |
|---|---:|---:|---:|---:|
| 1 | 34 | 43 | 1 | 0 |
| 4.9 | 131 | 140 | 1 | 0 |
| 12 | 468 | 477 | 2 | 0 |
| 19 | 969 | 979 | 4 | 0 |

- The 128 slots before held 16, 80, 128 and 128 of these chunks in 9.5, 47, 76
  and 76 MB; the pages take 16, 16, 32 and 64 MiB.
- An idle frame's `sys_prepare` takes 4.6 µs (median; 6.3 at the 95th
  percentile) at zoom 12 and 4.9 µs (5.8) at zoom 19, once the cache has filled.
- Filling follows the frame rate, two bakes a frame: the chunks stop changing
  1.8 s after the view arrives at zoom 12 and 3.0 s at zoom 19.
- From zoom 19 to zoom 4 the texture keeps its 4 layers until about 5 s later,
  then drops to one, with the 247 chunks whose pages lie in it.
- One page a chunk, with the rest uncached, left 9-11 dense chunks near
  Britain's centre uncached at every zoom, and cost 4.0-4.6 ms of GPU at zoom 4.9.

## Regression coverage

The explicit Vulkan test compares ordered shading records and bit-identical alpha
against the production uncached shader at 9,216 positions. It independently compares
the mask-based grime weight with the original eight metadata lookups, bit for bit,
for every layer. Its fixture includes native edges, aliases,
signed keys, point masks, liquid masks, missing images, unsupported materials,
excluded passes and the maximum 17-layer footprint. Its first page lies in the
texture's second layer, off its first row and column, and the rows of a
16-material checkerboard spill into two more pages, in both layers, read back
from there. Removing the uncached lookup
records proves that it actually exercises cache hits. Poisoned cache entries
with wrong chunk, map or raw-owner guards prove fallback behavior. A last pass
decodes every alpha byte under each code against the original normalization.

CPU regressions cover raw-alias/liquid/missing-source grime decisions, wet and
reviewed-liquid invalidation, full-halo residency, source-mode changes, atlas eviction,
staged-versus-current revisions and atlas replacement with a pending backlog; the
pages' layout and order, the most pages a chunk takes, and the shader's
constants; the budget's layers, the allocator's order, a chunk's pages taken and
evicted together, the budget's overflow, the shrink after the hold, and the
chunks an atlas change marks.
For native images and measured gains, see `renderer_release_performance.md`.
