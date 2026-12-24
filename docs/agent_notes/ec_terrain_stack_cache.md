# EC terrain ownership cache

The Enhanced land blends up to 17 materials at a pixel. This cache holds their sorted list ("stack") with the ownership
weights at each bilinear corner of the native 32x32 chunks in view, so the fragment does not rebuild it. It changes no
rule: a missing or doubtful entry takes the uncached path, with the same picture. The code is
`render/terrain/coverage/cache` (`runtime.rs` pages and publication, `bake.rs` the GPU bake),
`land/coverage.wesl` and `land/coverage_bake.wesl`.

**One WGSL builder, `ec_terrain_corner_stack`, serves both sides**: the fragment on a miss, the compute bake for every
corner of a cached chunk. There is no CPU copy; keep it so.

Rules learned from the compiler and from captures:

- **Do not put the cached and the uncached view into one fragment-local struct.** An earlier version did, and the AMD
  driver cleared 340 bytes of scratch before the first branch, even for hits. The reader streams cached layers through
  the compact `EcTerrainCache`; the uncached arrays exist only on a miss.
- **Do not split hits and misses into separate draws.** A diagnostic shader without the uncached path was much smaller
  (code 780,456 to 462,356 bytes, scratch 44,032 to 0), yet the opaque pass went only from 7.32 to 7.26 ms at the bridge
  and from 9.81 to 9.765 ms at the lava, under one percent.
- **The surface normal is computed once a fragment** and shared by all layers (`land_surface_normal`), and only where a
  lighting mode reads it (`land_reads_surface_normal`). Classic does not, except when KR-profile shadow weathering is
  combined with it: keep that exception.
- Comparing filtered captures needs the footprint rule of [ec_terrain_filtering.md](ec_terrain_filtering.md).

## Exact inputs and representation

The bake reads the resident metadata atlas (each cell's raw payload, wet and reviewed-liquid flags) over a 34x34 halo, the
material parameters, the EC image extents and the chunk's first and last retained passes. It keeps the client's rules:
canonical base aliases, the first row-major alias of the others, the stable signed key order, the 49-pass key limit, the
exterior-edge membership of positive exponents, and the cardinal and diagonal mask bytes. Point and bilinear filtering
stay in the shader.

**Alpha.** Each layer stores its alpha at the four corners as the original mask's bytes. The shader decodes 255 as 1.0 and
any other byte as the byte times the f32 reciprocal of 255 (`0x3B808081`). Do not divide by 255.0 instead: a true division
differs in 126 of the 256 bytes and showed in captures; the uncached path's division is compiled to that same multiply.
Two-bit codes instead of bytes cost a hit 0.12-0.41 ms more GPU at 1900x1000
([profile](gpu_frame_profile.md#alpha-bytes)).

**Pages.** A page is 64x64 RGBA32Uint texels (64 KiB) of binding 118, a 2D array with 1024x1024-texel layers (16 MiB,
256 pages each).

| Texel of a chunk's first page | Holds |
|---|---|
| `y*32+x` | corner (x, y)'s header: layer count, the 2x2 cells' raw ids, the location of its layers (texel 12 bits, page 16) |
| 1024 | the guard: `[chunk x, chunk y, map, 1]` |
| from 1025 | the layers, corner after corner, at most 17 a corner |

A layer texel holds the canonical material, the four grime masks (one per owning corner), the raw alias with two alpha
bytes, and the other two alpha bytes with the flags. The 3,071 layer texels of the first page suffice for most chunks; the
rest goes on in further pages, a corner's layers never split. The worst case, a checkerboard of 16 materials, takes
16,400 layer texels, five pages.

Binding 117, the chunk table, holds `[first, last, page, map]` in RGBA16Uint; 65535 means unpublished, which limits the
cache to 255 layers (4,080 MiB). The shader checks chunk, map and the cell's raw payload before it uses an entry.

**Grime masks** hold which of the eight neighbours take transition grime (bits west, east, north, south, NW, NE, SW, SE): a
present image, a **raw** payload different from the cell's, and the same liquid class. Canonical aliases must not replace
that raw comparison. A mask of 256 means "read the metadata".

**The bake** is one compute pipeline with a workgroup of 256 threads a chunk, four corners a thread. 128 and 64 threads
took 1.5-1.7 and 2.2-3.0 times as long a chunk; 256 is also wgpu's default limit. A corner without room in the given pages
gets count 0, a miss, and the bake reports how many pages it needs.

## Scheduling and coherence

`desired_chunks` lists the chunks in view, nearest the viewport centre first, then the ring around them, up to the budget.
The list changes only with the camera, viewport or map, and stays as it is while a free camera's centre looks past the
ground. At most 16 bakes are asked for in a frame (`BAKES_PER_FRAME`). The CPU reads no map block and no cell for them.

**Why a published bake is never stale:**

- The atlas keeps a 64-bit hash of each 8x8 block that the land wrote for the current map and route; a halo's
  **fingerprint** (`TileAtlas::fingerprint`) hashes its at most 36 blocks and is none while one is unwritten. A chunk is
  baked only with a fingerprint, and only once the render world has submitted that metadata revision.
- Cells past the map's edge are the zero cell and left out ([tile_metadata_atlas.md](tile_metadata_atlas.md#past-the-maps-edge)).
- When cells of the halo change, the chunk is unpublished at once and checked when the metadata settles: the same
  fingerprint publishes it again, another one bakes it again. Other chunks stay published while metadata streams in, so a
  walk rebuilds only the land that arrives and its neighbours.
- A batch is dropped at extraction if the atlas changed since it was asked for. The staged metadata carries its own
  revision; it must not be labelled with the CPU's current one.
- The land lookup and parameters change only with the land source, which clears the cache.
- What remains is a hash collision: two different halos with the same 64 bits.

**Why a named page always holds its chunk's current bake.** The chunk table (`PrepareAssets`) and the bakes (graph set
`Begin`, after `RenderSystems::Queue`) reach the GPU in frame order. A chunk is unpublished in the same `sys_prepare` that
gives its pages away, and published only in a frame after its bake was recorded. Every report carries its bake's sequence
number, so late reports change nothing.

**Pages follow need.** A new chunk gets one page. When its bake reports more, the cache adds them and bakes again; it stays
published meanwhile, with misses at the corners that had no room. Reserving five pages for each would take five times the
texture for the 1-29 % more pages than chunks that Britain's views need.

**Rebind after a resize.** Growing or shrinking the texture makes a new GPU view, and Bevy does not refresh a prepared
material's binding when only its image changes: invalidate the shared land material (`sync_texture`). Without that, telemetry
reports published chunks while the scene still samples the one-texel sentinel, and a teleport hides the fault. A shader
that paints cache misses magenta shows it; the published count does not.

Replacing an atlas image drops the writes queued for the old one, and a missing GPU image defers uploads. The `status`
command reports revisions, pending writes and published chunks, and the cache's layers, pages and overflow
(`terrain.stack_cache`). They say that the metadata is ready, not that textures are resident or shaders compiled.

## Budget, growth and shrink

The graphics setting `ec_terrain_cache_mib` (default 256; a slider in Preferences) bounds the texture in whole 16 MiB
layers. The default's 16 layers hold 4,096 pages; a chunk takes 1.000 to 1.037 pages on average (16 places on the six
maps, zoom 19).

| View | Zoom | Chunks wanted (shown) | Pages |
|---|---:|---:|---:|
| 1900x1000 | 19 | 969 (795) | 979 in Britain |
| 1900x1000 | 20 | 1,080 (896) | |
| 3840x2160, estimated | 19 | 3,597 (3,255) | at most about 3,730 |
| 3840x2160, estimated | 20 | 3,968 (3,608) | about 4,010 to 4,120 |

So at 4K and zoom 20 the last chunks of the ring, off screen, may overflow. 4K was not run: windows on the test machine
are at most 1900 wide.

- **Growth** follows the view's need, a layer at a time, never past the budget. With a short budget the chunks nearest the
  centre win.
- **Allocation** takes the lowest free page, then the lowest page of a chunk the view no longer wants, then grows. The top
  layers therefore empty first.
- **Shrink** drops the top layers once the view has needed fewer for `SHRINK_HOLD` (5 s); wanted chunks in them are baked
  again below meanwhile. A lowered budget drops them at once. Beyond zoom 20 no fragment reads the cache, so it shrinks to
  one layer.
- **Overflow.** A chunk without room for all its corners keeps what it has and misses for the rest, until the view, its
  limits or its halo change; it is not retried every frame.
- An idle frame costs the same whatever the budget. A view or atlas change, or a newly written block, costs one pass over
  the view's chunks.

## Measured

Radeon 880M, 1900x1000; the GPU gains are in [gpu_frame_profile.md](gpu_frame_profile.md#packed-pages). Figures of
2026-12-10 unless dated.

- **A fill.** Britain at zoom 12 settles in 1.52-1.79 s (28 baking frames), at zoom 19 in 3.45-3.55 s (32 frames, held back
  by the view's own loading). `sys_prepare` takes 103-114 µs in a baking frame at zoom 12 and 173-206 µs at zoom 19. What
  is left is the pass over the view's chunks that a written block starts.
- **An idle frame's** `sys_prepare` takes 4.7-7.1 µs.
- **The bake pass** takes 0.37-0.55 ms of GPU a frame, 0.023-0.034 ms a chunk. Bakes a frame: 2 cost 0.12-0.18 ms a chunk,
  8 0.036-0.058, 16 0.023-0.034, 32 0.017-0.023; 32 settle only 0.03-0.06 s sooner than 16, for twice the main thread's
  frame.
- **Check a changed halo, do not discard it.** Taking every change as stale made an atlas resize (zoom 19 in Britain) bake
  every chunk again: 61 baking frames and 4.6-4.7 s.
- **Do not withhold every page while metadata streams.** Publishing them during a walk (2026-12-17, zoom 4.9, north from
  1496,1628) lowered the 99th percentile frame from 19.6 to 14.3 ms in Enhanced, 27.3 to 17.3 in KR-like and 31.1 to 21.8
  in UOD-Painterly; the longest frame has another cause.
- Not timed apart: the hashing of the blocks the land writes (`TileAtlas::mark_written`).
