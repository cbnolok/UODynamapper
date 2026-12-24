# Map switch

Every map package in `udd_path` opens at startup, so a teleport can go to any map without a restart. This note says what
each part of the world state does when the map changes, which rules keep one map's data out of another, and how the
memory of the map left behind comes back.

- Opening a map reads only its packages' headers. Blocks and statics load as the view needs them.
- The startup map must be there; a missing one is an error. Any other missing map is an info line, and a teleport to it
  is refused.
- `sys_update_worldmap_chunks_to_render` (`render/scene.rs`) sees the change from the player's position, despawns every
  land chunk and spawns the new map's.
- The last position is saved with its map, and the next launch starts there.

## Rules that keep the maps apart

Each of these was a bug once.

- **A background result names its map and goes into that map's data,** never into the current map's. Two quick teleports
  put the old map's blocks into the new map: the old land was drawn there, or the program panicked on an index past the
  plane (`render/terrain/chunk_loader.rs`, `draw_mesh.rs`).
- **A bitset sized by the map is cleared whole on a change.** Resizing alone kept the last frame's bits, so blocks of
  the new map were skipped and their cells drew as holes, black at night. It showed only between maps whose views
  overlap by index (Zento from Ilshenar or Malas, not from Felucca).
- **An eviction must not mark its resource changed.** The lights, the caves and the mobiles' ground scan again when the
  statics stores change.

## What each part does

| State | On a switch and after |
|---|---|
| Map blocks (`MapPlane`, one per map) | Each map keeps its own. Blocks unread for 60 s go, on every map, and the block tables with the last of them. |
| Statics (`LazyStaticsStore`, one per map, and the chunk builds' copies) | Package chunks unread for 60 s go, except those of the blocks in view. |
| Static chunk cache | Keyed by map. The chunks the view left are dropped by the next collection, or by the idle check when the view stands still. |
| Tile metadata atlas, EC terrain bases and stack cache | `begin_map` drops their entries. The atlas also clears the cells past the new map's edge ([tile_metadata_atlas.md](tile_metadata_atlas.md#past-the-maps-edge)). The bases texture is sized for the largest open map. |
| Static lights, light sprites, light cover, z view, the mobiles' ground and ceiling | Their keys hold the map, so they scan again. |
| Caves | Found per map, from the view outward. Those out of view for 60 s are dropped and found again on return. A job in flight for the old map finishes first. |
| Placed items, multis, mobiles and lights (`world::placed`) | Objects with a map of their own. Mobiles near the view are mirrored as entities; a switch despawns the ones left behind, and they return with the view. |
| Picking and the terrain cursor | Read only the land chunks of the player's map. |
| Export | Counts only the land and art of the job's map, which is its startup map. |

The idle check runs every 5 s (`IDLE_WORLD_DATA_CHECK_INTERVAL` and `IDLE_WORLD_DATA_TIMEOUT`, `world.rs`).

## The land page atlas

It belongs to no map; the view bounds it (`render/assets/land/page_atlas.rs`).

- A land chunk asks for the pages its cells draw and is not built until they are resident, so no chunk draws a page that
  is not there. After a teleport the land therefore settles 2 to 3 frames later than with every page loaded at startup.
- The atlas grows, at least doubling, when the view wants more pages than there are free layers, and never shrinks. A
  page no land in view drew for 60 s gives its layer to other pages.
- The pages of the water rows always stay, because liquid statics can lie anywhere.
- A change of land source builds the new atlas beside the old one and binds it once it holds the view's pages.
- Classic has 27 pages of 4 MiB, 8 of them resident at the Minoc mine at startup, 13 at most on a tour of five places.
  Enhanced has 35 of 1 MiB, 10 of them the water's, and a view of Britain at zoom 12 grows the atlas to all of them.
- A page that cannot be read logs a warning, and its land draws transparent or stale.

## Getting the freed memory back

**mimalloc 3.1.5 keeps freed pages in a busy process.** It should give a page back a second after it is freed, but its
schedule loses an arena's pending purge after the first one. mimalloc 3.7.0 notes "fix lost arena purges". Until the
crate carries that version, only a forced collect returns the memory.

So `app/allocator.rs` runs `mi_collect(true)` on the background pool at idle priority, at the idle check after:

- an eviction that freed something,
- a map switch, once the new view has settled: land chunks built, statics built, art pages resident. The first map
  counts as a switch, for what the startup freed.

A collect takes 0.1 to 11 ms off the main thread, and no frame near one was longer than the others. It gave back 100 to
121 MiB after the startup at zoom 12, and 50 to 54 at zoom 1. Most of that is what startup and switches free, not the
world data: at zoom 12, 16,770 blocks and 1,840 package chunks are only 14 MiB.

## What a switch costs

As much as a first visit. Release build, 1280 x 800, Radeon 880M, 2026-12-10, from the teleport to the first settled
frame, over seven switches between maps 0 to 5:

| Zoom | Time | Longest frame |
|---|---|---|
| 1 | 0.25 to 0.36 s | 32 ms |
| 12 | 0.26 to 1.59 s | 203 ms |

To check a change to any of this, run the [renderer-state-stress skill](../../skills/renderer-state-stress/SKILL.md): it
tours the maps, overtakes the loading with a second teleport, and compares pictures and memory with a fresh launch.
