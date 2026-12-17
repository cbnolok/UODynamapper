# EC terrain ownership cache

`render/terrain/coverage/cache` precomputes the existing fragment shader's
sorted material stack and four normalized ownership-mask values at each bilinear
corner of a native 32×32 map chunk. This moves reconstruction out of the fragment loop;
it does not replace the recovered ownership rules or the terrain shading policy.
One WGSL builder makes a corner's stack, `ec_terrain_corner_stack` in
`land/coverage.wesl`: the fragment runs it for missing, unchecked and uncached
neighborhoods, and the GPU bake (`land/coverage_bake.wesl`, `cache/bake.rs`)
runs it for every corner of a chunk the cache holds. There is no CPU copy of
it. `land/main.wesl` keeps its shading calls.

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

The builder reads the resident metadata atlas (`atlas_read_meta`: each cell's
raw payload, wet and reviewed-liquid flags), original per-material parameters
and effective EC image extents (the land page lookup's role 6 and slots), and
the chunk's first/last retained passes (the bases' limits). It
preserves canonical base aliases, first row-major non-base aliases, stable signed
key ordering, the 49-pass key limit, positive-exponent exterior-edge membership,
and the original cardinal/diagonal mask bytes. Point and bilinear filtering stay
in the shader. A layer's alpha at each of its four corners is the original
mask's byte: 0, the material's cardinal byte, its diagonal byte, or 255 where
the layer owns the corner (`ec_alpha_byte`). The layer texel stores the four
bytes, and the shader (`ec_cache_alpha`) normalizes the corner's as the original
shader does, retaining exact zero/one values: 1.0 for 255, otherwise the byte
times the f32 reciprocal of 255 (0x3B808081). The uncached path divides by
255.0, which this GPU's compiler turns into that multiply; a true division
differs in 126 of the 256 bytes. Renormalizing the bytes by a division in the
cached shader produced repeatable precision differences in native captures. A
unit test pins the shader's constant to the reciprocal's bits, and the Vulkan
test the decode of all 256 bytes at each corner. Two-bit codes per corner
(none, cardinal, diagonal, owned), decoded to the byte they name with the
weights the texel kept, cost a hit 0.12-0.41 ms more GPU at 1900×1000
([gpu_frame_profile.md](gpu_frame_profile.md#alpha-bytes)).
A 34×34 raw halo supplies native chunk-border ownership.

A chunk's stacks fill pages, 64×64 RGBA32Uint texels (64 KiB) each, of binding
118, which the bake writes through a storage view. In its first page, the one the bases name,
texel `y*32+x` holds corner (x, y)'s header: its layer count, the 2×2 cells' raw
IDs as two pairs, and the location of its layers. Texel 1024 is the guard,
`[chunk x, chunk y, map, 1]`. The layers follow from texel 1025, one texel each,
corner after corner, at most 17 a corner: the canonical material; four eight-bit
transition-grime neighbor masks; the raw alias in the low 16 bits with the first
two corners' alpha bytes above it; and the last two corners' alpha bytes, in
place of the cardinal and diagonal weights they come from, below the flags
(`ec_cache_with_alphas`). Sorting finishes before a layer
is written: its former signed-key word holds the grime masks, selected by the
same owning-cell delta as the raw guard. The corners the first page's 3,071
layer texels have no room for go on into the next pages, from their first texel;
a corner's layers lie in one page. Most chunks take one page. A checkerboard of
16 materials, every 4×4 scan holding all of them, takes the most: 16,400 layer
texels, five pages. A header's location packs its first layer's texel (12 bits)
and its page (16): one of the pages the cache gave the bake, any, in any layer.
The shader takes the location from the header and adds the owning corner of the
bilinear 2×2 (2 bits) to it, in one u32; a unit test proves the fields fit.

The bake is one compute pipeline, a workgroup of 256 threads a chunk, four
corners a thread. It counts each corner's layers, lays them out as above (one
thread), then builds each corner's stack again with its grime masks and
writes its layers, its header and the guard. A corner the pages it was given
have no room for gets a count of 0, which the fragment reads as a miss, and the
bake writes back how many pages all its corners need. The layout of a corner is
the same whatever the number of pages: a bake into more pages leaves the corners
of the first ones as they were, and names the new pages only in the headers of
the corners it adds. 128 and 64 threads took 1.5-1.7 and 2.2-3.0 times as long
a chunk (Enhanced, 16 chunks a dispatch); 256 is also wgpu's default limit.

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
map changes, but not while the viewport's center looks past the ground, as a free
camera's can: the last list stays. The cache asks for at most 16 bakes a frame
(`BAKES_PER_FRAME`).
It reads no map block and no cell on the CPU, and performs no file I/O.

A chunk is baked only once the metadata atlas holds its whole halo, the 34×34
cells the bake reads, within the map, as the land writes it now, and the render
world has submitted every write of that metadata revision; the bake then reads
the atlas on the GPU, as the land draws it. The atlas keeps a 64-bit hash of
each 8×8 block of each layer, from its CPU mirror: taken when the land writes
the block whole (it writes a map block at a time, draw_mesh.rs), even with what
the block held, and again when a write changes it; none, not written, once the
layer takes another page, the mappings are cleared (a resize), or the land
begins another map or another land source (`begin_map`, `forget_writes`), whose
cells it writes again: until then a layer holds a former page's, map's or
route's cells, or zeros. A halo's fingerprint (`TileAtlas::fingerprint`) hashes
its at most 36 blocks' hashes, a lookup each, and is none while one is not
written; cells past the map's edge are left out, since the land writes none
there and the bake reads them as the land draws them: the zero cell, as a fresh
atlas holds them, whatever page or map their layer held before; clearing them is
a change of cells, as a write is
([tile_metadata_atlas.md](tile_metadata_atlas.md#past-the-maps-edge)). A chunk whose halo has
none is passed over until the atlas writes another block (`written_revision`)
or changes cells, which scan the view's chunks again: no frame polls for it.
The entry keeps its halo's fingerprint, no cell. When the atlas changes cells of
the halo (`changed_cells_after`; mapping changes as pixel changes do), the
chunk is unpublished at once and checked once the metadata settles: it is
published again if the fingerprint is the same (cells written again as they
were, as after a resize), and baked again if not, or if the view doesn't want
it, unread (a teleport leaves all of them so). The other chunks stay published
while the metadata streams in, so a walk rebuilds the stacks of the land that
arrives and of its neighbors, not of the land it already showed; until 2026-12-17
the cache withheld every page while any metadata streamed
([below](#measured)). Every bit of a cell counts, heights and the player's cave
flag among them, though few of them change the stacks. Map changes clear entries; changed chunk pass limits unpublish the
chunk and bake it again. No image or material mutation occurs while the cache
is idle.

Why a published bake never read missing or stale cells: the CPU mirror the
hashes come from is what the GPU atlas holds once that revision's writes are
submitted (the readiness gate), a write that changes nothing leaving both as
they were; a block's hash says the land wrote it for the current map and route
since its layer took the page, and follows its cells; past the map's edge the
atlas holds the zero cell from the moment a layer takes the page or the land
begins the map, and the bake waits for its upload as for a write's; a batch is dropped at
extraction if the atlas changed since the cache asked for it, and a later
change of the halo's cells unpublishes the chunk until it is checked. The GPU
sees it unpublished no later than it sees the changed cells: the uploader
stages them in the next frame's `First` at the earliest, and the render world
writes a frame's bases (`PrepareAssets`) before its metadata (`Queue`). The
fingerprints are 64-bit hashes, as the halo key before them was: two halos
hashing the same is the one way a check could pass a changed one.

### A bake's round trip

- **Asked.** `sys_prepare` gives the chunk its pages and queues a job (chunk,
  map, limits, pages) under a new sequence number in a channel it shares with
  the render world, with the atlas revision, parameters and textures it checked.
  A frame's batch replaces one the render world has not taken, whose bakes are
  reported dropped and asked again.
- **Extracted**, unless the atlas changed since; then it is dropped.
- **Run** in the render graph's `Begin` set: after the frame's metadata uploads
  (`RenderSystems::Queue`) and asset preparation (the bases written, the cache
  texture grown with its layers copied), before any pass. One dispatch, a
  workgroup a chunk. A job with a page in a layer the texture does not hold yet
  is dropped. A bake is reported run when recorded; the pages it needs are
  copied out, mapped once the frame's commands are submitted, and reported when
  the GPU has run it.
- **Pages.** A chunk is given as many pages as its last bake needed, one if
  new. When a bake needs more, the cache adds them (within the budget) and bakes
  the chunk again; it stays published meanwhile with the bake it has, whose
  headers name none of the new pages. When it needs fewer, the cache frees the
  others: that bake has run, and its headers name none of them. A chunk the
  budget cannot grow keeps its bake, its last corners missing, until the view's
  chunks change. Reserving the worst case, five pages a chunk, would take five
  times the texture for the 1-29 % more pages than chunks Britain's views need;
  the round trip costs a frame or two of misses in the chunks that take more
  (the 9-10 dense ones near Britain's centre, at every zoom).
- **Published** (the bases name its first page) once a bake of its current
  limits and halo has run, and unpublished in the same `sys_prepare` that gives
  any of its pages to another chunk.

Why a page the bases name always holds its chunk's current bake: the bases and
the bakes reach the GPU in frame order. The render world writes the bases in
`PrepareAssets` of the frame that extracts them, before that frame's bakes and
its land draw, and after the previous frames' commands were submitted. A chunk
unpublished in a frame is therefore unpublished on the GPU before any bake that
frame asks into its pages, and the draws that read it published came before. A
chunk is published in a frame after its bake was recorded, so the bases that
name its page reach the GPU after that bake. A bake still in flight into pages
its chunk lost runs before the new owner's bake, which overwrites them before
the owner is published. Each report names the sequence number of its bake, and
an entry its last one, so reports on earlier bakes change nothing. The bake
reads the atlas revision the cache checked: a batch is dropped at extraction
if the atlas changed, and asked for only once that revision's writes are
submitted. The land page lookup and its parameters change only with the land
source, which clears the cache and unpublishes every chunk.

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
The default's 16 layers hold 4,096 pages. A chunk takes 1.000 to 1.037 pages
(a 1900×1000 view at zoom 19, Enhanced, 16 places on the six maps, Trinsic the
most), so the default holds what a 3840×2160 view wants at zoom 19: 3,597
chunks (`desired_chunks` at Britain, 3,255 shown and the ring next to them), at
most about 3,730 pages. At zoom 20 it wants 3,968 chunks, about 4,010 to 4,120
pages: in the densest places the last chunks of the ring, off screen, overflow,
and the 3,608 shown fit. A 1900×1000 view wants 969 at zoom 19 (795 shown) and
1,080 at zoom 20 (896). Estimated, not run at 3840×2160: windows here are at
most 1900 wide.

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
  that stay: a pass over the view's chunks when the hold begins, and again if
  the layers that stay drop, not every frame of it. A budget lowered below the
  layers drops them at once. Beyond zoom 20
  the view needs no page, so the cache shrinks to one layer after the hold.
  Each resize logs `EC terrain stack cache: A to B layers (N MiB)`.
- **Overflow.** A chunk the budget has too few pages for takes one, and the
  corners it has no room for miss; with none left, it takes none and is
  remembered as baked without them, its fragments rebuilding their stacks as a
  miss does. It is grown or baked again when the view's chunks change, or its
  pass limits or its halo; not every frame.
- **Bookkeeping.** The entries by chunk, each page's chunk, the free and the
  evictable pages (ordered sets), the entries to check against the atlas and
  those whose publication may have changed. An idle frame touches none of them:
  its cost does not grow with the budget. An atlas change marks the entries
  whose halo it touched, which unpublishes them, each checked by its halo's
  fingerprint once the metadata settles. A view change, an atlas change or a newly written block
  costs a pass over the view's chunks: a lookup for each one kept, a
  fingerprint for each other. A land write that changes a block, or holds it
  for the first time, hashes its 64 cells.
- **Bakes.** A bake whose pages lie in layers the texture does not hold yet
  (its growth prepared a frame later) is dropped and asked for again. A bake
  with a page in a layer a shrink drops goes with it.

The cache allocates and the GPU lays out: a bake writes the pages it is given,
and reads back how many it needs.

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
- From zoom 19 to zoom 4 the texture keeps its 4 layers until about 5 s later,
  then drops to one, with the 247 chunks whose pages lie in it.
- One page a chunk, with the rest uncached, left 9-11 dense chunks near
  Britain's centre uncached at every zoom, and cost 4.0-4.6 ms of GPU at zoom 4.9.

2026-12-10, the GPU bake against the CPU's (f3112c60, two chunks a frame), in
the three EC styles, from zoom 1 in Britain to zoom 12, then 19, then a teleport
to the mountains (2542, 488) at zoom 12 and to the snow at zoom 19; timed with a
temporary probe on `sys_prepare` (median of each, ranges over the styles):

| Fill | Settled, s | Baking frames | `sys_prepare` a baking frame, µs | Its sum, ms | Its slowest, ms |
|---|---:|---:|---:|---:|---:|
| Britain, zoom 12 | 4.4-6.3 → 1.5-1.7 | 217 → 28 | 805-830 → 470-495 | 178-185 → 14 | 1.5-1.7 → 0.8 |
| Britain, zoom 19 | 7.1-9.2 → 3.1-3.4 | 251 → 32 | 757-825 → 520-530 | 197-215 → 22 | 5.4-6.2 → 4.9-5.5 |
| Mountains, zoom 12 | 4.1-5.9 → 1.3-1.4 | 234 → 30 | 856-867 → 480-491 | 213-220 → 15-16 | 12.3-16.0 → 0.8 |
| Snow, zoom 19 | 5.9-7.3 → 1.4-1.5 | 489 → 62 | 637-671 → 548-565 | 325-345 → 36-38 | 1.1-1.2 → 0.8-0.9 |

- Settled: from the view's change to the last frame that asked for a bake. In
  Britain at zoom 19 the view's loading takes a frame every 80-95 ms (median)
  for its first 3 s in both builds, so its 32 baking frames take 3 s. Over the
  same span from each change, the frames came as often as before or more.
- A baking frame asks for 16 bakes (two before), about 30 µs each on the main
  thread: reading the chunk's halo from the map and checking it against the
  atlas. The bake pass takes 0.37-0.55 ms of GPU a frame, 0.023-0.034 ms a
  chunk.
- The slowest frame is the first after the view's change, which checks the
  entries the atlas changed cells of: at zoom 19 in Britain every entry the view
  still wants.
- An idle frame's `sys_prepare` takes 4.6-7.1 µs (4.0-6.0 before). The shrink
  hold no longer scans the view's chunks every frame; it cost 91-97 µs a frame
  for the rest of the 5 s once the mountains' fill ended within it.
- The status command's longest frame in the fill: 37-103 ms (41-163 before),
  the view's change itself.
- Bakes a frame (Enhanced): two took 0.12-0.18 ms of GPU a chunk, 8
  0.036-0.058, 16 0.023-0.034 and 32 0.017-0.023; 32 settled 0.03-0.06 s sooner
  than 16, for twice the main thread's frame.

2026-12-10, the halo's fingerprints against reading it from the map and the
atlas (5a5925ec), the same fills in the three EC styles, two launches before
and one after (ranges over the styles and launches):

| Fill | Settled, s | Baking frames | `sys_prepare` a baking frame, µs | Its sum, ms | Its slowest, ms |
|---|---:|---:|---:|---:|---:|
| Britain, zoom 12 | 1.53-1.72 → 1.52-1.79 | 28 → 28 | 452-477 → 103-114 | 12.8-14.3 → 2.9-3.3 | 0.75-0.92 → 0.28-0.30 |
| Britain, zoom 19 | 3.43-3.61 → 3.45-3.55 | 32 → 32 | 516-530 → 173-179 | 20.7-24.1 → 5.8-5.9 | 4.77-4.96 → 0.44-0.47 |
| Mountains, zoom 12 | 1.39-1.50 → 1.33-1.40 | 30 → 30 | 452-473 → 117-127 | 13.9-14.2 → 3.9-4.1 | 0.76-0.78 → 0.76-0.78 |
| Snow, zoom 19 | 1.38-1.49 → 1.36-1.43 | 62 → 62 | 538-564 → 179-206 | 33.2-36.5 → 11.1-13.4 | 0.75-0.97 → 0.68-0.71 |

- A baking frame's main thread reads no map block and no cell: a chunk's halo is
  a fingerprint of at most 36 block hashes. What is left is the pass over the
  view's chunks that a written block or an atlas change starts, a fingerprint
  for each chunk not baked yet.
- At zoom 19 in Britain the tile metadata atlas grows from 4 to 8 layers, which
  drops and writes again every cell: the first frame after it checks every
  entry the view still wants, and the fill's slowest frame takes 0.44-0.47 ms
  instead of 4.8-5.0. The teleports' slowest frames take as long as before.
- A first version took every change of a halo's cells as stale, unchecked: that
  resize baked every chunk again, 61 baking frames and 4.6-4.7 s to settle in
  Britain at zoom 19. The fingerprints keep a chunk whose cells come back as
  they were.
- An idle frame's `sys_prepare` takes 4.7-7.1 µs (4.6-7.5 before).
- The land's writes hash each block they hold for the first time or change, on
  the main thread too (`TileAtlas::mark_written`): not timed apart.

2026-12-17, the pages published while the metadata streams in against withheld
(25f2dd82), walking north from 1496,1628 in Britain at zoom 4.9, 1900×1000,
uncapped, four launches of each in turn (means of the launches):

| Style | Mean frame, ms | 95th percentile | 99th percentile | Longest |
|---|---:|---:|---:|---:|
| Enhanced | 7.73 → 7.63 | 8.3 → 8.3 | 19.6 → 14.3 | 27.0 → 27.5 |
| KR-like | 12.23 → 11.93 | 14.7 → 14.4 | 27.3 → 17.3 | 35.6 → 32.0 |
| UOD-Painterly | 15.02 → 14.67 | 17.5 → 17.2 | 31.1 → 21.8 | 36.6 → 33.7 |

- The frames that gain are those in which metadata streams in, fewer than one in
  twenty: every pixel of the land rebuilt its stack in them, and now only those
  of the chunks that arrive or whose halo changes do. The longest frame changes
  less: its cause is another.
- The captures of a still view are the same. They could not show a page
  published too early, which lasts a frame or two: the unit test of the withheld
  chunks guards that.

## Regression coverage

The explicit Vulkan test runs the production bake on three chunks and compares
what a fragment reads from its pages, ordered shading records and bit-identical
alpha, with the production uncached shader at 9,216 positions a chunk. It
independently compares the mask-based grime weight with the original eight
metadata lookups, bit for bit, for every layer. Chunk (1, 1) holds native edges,
aliases, signed keys, point masks, liquid masks, a never-blending cell, missing
images, unsupported materials, excluded passes, the maximum 17-layer footprint
and rows of a 16-material checkerboard; chunk (0, 0) lies on the map's west and
north edges, its payloads, wet bits and flags scattered; chunk (2, 2) is a
checkerboard of 16 materials whose halo crosses the atlas's east and south
edges, the five pages' worst case. The first run gives each chunk one page: the
corners beyond it miss, and the bake reads back the pages each needs. The second
gives them those: every sample over an EC cell hits, and the first page's
headers and layers are those of the first run. The first pages lie in the
texture's second layer, off its first row and column, the others in both layers.
Removing the uncached lookup records proves that it actually exercises cache
hits. Poisoned cache entries with wrong chunk, map or raw-owner guards prove
fallback behavior. A last pass stores every alpha byte at each corner of a
layer texel and decodes it against the original normalization, the texel's
payload and flags kept. A bake without grime masks fails it.

CPU regressions cover the atlas's fingerprints (a whole block's write, not a
part's, holds it, changed or not; a changed cell changes it and one written
back restores it; the same cells hash the same in another page and after the
mappings are cleared; a page that takes the layer, cleared mappings, another map
or land source hold none until written again), the cells past the map's edge
(zero in a page that crosses it whatever its layer held, a smaller map's pages
past it unmapped and their layers taken first) and the page table's row (no
entry for a page east of it, on the CPU and in the shaders' page walk, an
explicit Vulkan test); a chunk whose halo misses a block
not asked for until the land writes it, which bumps the written revision, then
baked, and an edge chunk's halo held within the map; a change to a chunk's cells
withholding the chunks that read them and no other until they are checked, and
baking those again; the page's cells written again as they were after its mappings were cleared baking
none; source-mode changes, atlas eviction, staged-versus-current revisions and
atlas replacement with a pending backlog; the pages' layout, the most pages a chunk takes and the bake's and the
fragment's constants against the cache's; the budget's layers, the allocator's
order, a chunk's pages taken and evicted together, the budget's overflow, the
shrink after the hold, the chunks an atlas change marks; and a bake's reports:
published once it ran, grown to the pages it needs while it stays published,
the pages it doesn't need freed, a dropped bake asked again, reports on earlier
bakes ignored.
For native images and measured gains, see `renderer_release_performance.md`.
