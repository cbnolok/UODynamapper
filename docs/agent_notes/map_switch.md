# Map switch

Since 2026-12-10 every map plane in `udd_path` opens at startup (`content.rs` `sys_setup_uo_data`): the map and
statics packages of maps 0 to 5 that are present, so the Teleport dialog's M field and the control channel's
`teleport` can go to any of them (`world/teleport.rs` refuses a map whose package is missing, and the startup map
alone is required: a missing one is an error, another an info line). Opening reads the packages' headers; the map
blocks and the statics load as the view needs them, as on the startup map, and only the land ids in use are read over
every map at startup (below).

## What a map holds and what a switch does with it

The per-map state, audited on 2026-12-10, and how it follows a change of map
(`render/scene.rs` `sys_update_worldmap_chunks_to_render` detects it from `Player::prev_rendered_pos.m`, despawns
every land chunk at once and spawns the new map's, then sets `SceneStateData::map_id`):

- **Map blocks** (`MapPlane`, one per map): each map keeps its own. The idle eviction (`sys_evict_idle_land_cache`,
  every `IDLE_WORLD_DATA_CHECK_INTERVAL`, 5 s, blocks unread for `IDLE_WORLD_DATA_TIMEOUT`, 60 s, both in `world.rs`)
  runs on every plane; it ran on the active map alone, so a map left behind kept its blocks for the session. A plane
  whose blocks all idle out frees its arena and its block tables (`evict_idle_blocks`); the tables are allocated by
  the first block loaded, so a map not visited holds none. Since 2026-12-17 a block also keeps the distinct land lookup
  rows its cells draw, found as it is decoded on the loader's lane, which the idle check (`sys_pin_active_textures`)
  merges instead of reading the cells (`MapPlane::block_land_rows`): they go with the block, and each map's are found
  under that map's route areas.
- **Background block loads** (`render/terrain/chunk_loader.rs`): a request and its results name their map, and
  `draw_mesh.rs` inserts each result into that map's plane; a request carries its map's land row map, under which
  each block's lookup rows are found. They went into the current map's plane: a teleport to
  another map while a load was in flight put the old map's blocks at the same block coordinates of the new map, which
  then drew the old map's land there (from a smaller map) or panicked on an index past the plane (from a larger one).
- **Land chunk writes** (`draw_mesh.rs`): the blocks a frame draws are deduplicated by a bitset sized by the map's
  blocks, which a change of size resized without clearing: the new map's first frame kept the bits the old map's last
  frame set, left those blocks out of `blocks_to_draw`, and the land ids only they held missed the texture lookup,
  so their cells were packed as no-draw (the background showed through, black at night) until the chunk was written
  again by a zoom or a land source change. It showed where the two views overlapped by index: Zento reached from
  Ilshenar, 82 to 109 pixels of holes at zoom 12, and from Malas, not from Felucca. The bitset is now cleared whole.
- **Statics** (`LazyStaticsStore`, one per map, and the forks the static chunk builds keep per map): a store holds
  the package chunks read (4 x 4 blocks each, the statics decompressed), by a pointer per package chunk; it held a
  16-byte slot per block before, 7 MB for map 0 and about 25 MB over maps 0 to 5 and the builds' fork of map 1, held
  even on maps never visited. Since 2026-12-10 the package chunks unread for `IDLE_WORLD_DATA_TIMEOUT` are dropped,
  on every map and in the forks (`sys_evict_idle_statics`, every `IDLE_WORLD_DATA_CHECK_INTERVAL`), but those of the
  blocks in view, which it marks read first (`LazyStaticsStore::touch_blocks`); a chunk dropped is read again from
  the package when wanted. The eviction takes the stores' resource without marking it changed, as the lights, the
  caves and the mobiles' ground rescan on a change.
- **Tile metadata atlas** (`TileAtlas::begin_map`): forgets its block writes and clears or unmaps the cells past the
  new map's edge ([tile_metadata_atlas.md](tile_metadata_atlas.md)).
- **EC terrain bases and stack cache** (`EcTerrainBases::begin_map`): drop their entries on a change of map; the
  bases texture is sized for the largest open map (`land.rs`), so every open map fits it.
- **Static chunk cache** (`StaticChunkRenderCache`): keyed by map; the chunks out of view are pruned after
  `STATIC_CHUNK_CACHE_HYSTERESIS_TICKS` by the collections that rebuild the batches. A view that stays still rebuilds
  none and kept the chunks it left last (after a teleport, the whole view left) until the next move; the idle
  eviction now prunes them by the same rule (`prune_idle`).
- **Static lights, client light sprites, light cover**: their scan keys hold the map, so a switch rescans.
- **Caves**: the caves are found per map (`CavesRes::maps`), the player's cave finder is rebuilt for the new map,
  and a job in flight for the old map finishes before the new map's starts.
- **Z view, mobiles' ground and ceiling**: their inputs hold the map; `z_view::PackageLand` reopens on another map.
- **Picking and the terrain cursor**: filter the land chunks by the player's map.
- **Multis**: objects of the placed store (`world::placed`) as the items are, by map; their parts are placed tiles of
  their map's blocks, which every reader asks for with its map. The definitions are by multi id, not by place.
- **Export readiness** (`export/readiness.rs`): counts only the land chunks and the static art of the job's facet,
  which is also its startup map (`export/job.rs`).
- **Land ids in use**: none are read. Until 2026-12-11 a scan of every open map at startup (`used_land_ids`, about
  100 ms) chose the secondary EC-layout pages and the ids the rerouting summary counts; both now follow the routes
  alone (every id drawn from the other package), and a secondary page the atlas package holds as well, a base page of
  the Kingdom Reborn land, takes the atlas package's layer (`land.rs` `shared_atlas_page`).
- **Land page atlas** (`render/assets/land/page_atlas.rs`, since 2026-12-11): not per map, but bounded by the view.
  Its layers hold only the pages the land in view and the liquids draw: a land chunk build asks for the pages of the
  lookup rows its cells draw (`LandTextureCache::request_land_pages`, `draw_mesh.rs`) and waits, unbuilt, until they
  are resident, so no chunk draws a page not yet uploaded. A page is read and decoded off the frame (the art atlases'
  `ArtPageAtlas`, keyed `ArtPageKey::LandAtlas`), uploaded into a free layer and named in the lookup the land and
  liquid shaders read: the page fields of the lookup on the GPU hold layers, rewritten as a page maps, so the shaders
  did not change. The values read from a page's texels (the Classic edge colours, the calm water's bump means) are
  computed as it is decoded. The pages of the water rows stay resident, for the liquid statics wherever they lie.
  The atlas grows, at least doubling, when the pages wanted outnumber its free layers (a new image, the resident
  layers copied, the land material rebound) and never shrinks; `sys_evict_idle_land_cache` gives back the layers of
  the pages no land in view drew for `IDLE_WORLD_DATA_TIMEOUT`, for other pages to take. A land source switch builds
  the new source's atlas beside the bound one and binds it once it holds the view's pages; meanwhile the land keeps
  the old atlas and its chunks, and new chunks wait. A page that cannot be read logs a warning and leaves its layer as
  it was (zeroed when new): that land draws transparent or stale.

  Measured on 2026-12-11 (release builds with the default features, so glibc malloc and Bevy's development options,
  not the shipped mimalloc build; one launch per style and build, against a93e1011) over a tour: the Minoc mine
  at zoom 1 (the startup), Britain at zoom 1 and 12, a 54-cell run on Trammel's open ground at zoom 12, Luna (map
  3) at zoom 12, the Minoc mine at zoom 1, then 75 s still:
  - Classic (27 pages of 4 MiB, none for the liquids): 8 pages in 8 layers at the startup (32 MiB instead of 108),
    16 layers (64 MiB) from Britain on, 13 pages at most; the process's VRAM (fdinfo) 465 MiB instead of 509 at the
    startup, 44 lower after each teleport. After the still minute, 8 pages resident.
  - Enhanced, UOD-Painterly and Classic with the Enhanced land (35 pages of 1 MiB, 10 of them the water's): 18 pages
    in 20 layers at the startup (20 MiB instead of 35), every page from Britain's zoom 12 on (23 wanted), 18
    resident again after the still minute. KR-like (38 pages, 3 of them the Kingdom Reborn land's): 21 in 21 layers
    at the startup, all 38 from Britain's zoom 1 on (24 wanted). The process's VRAM moves in steps of about 64 MiB
    there, larger than the atlas's 15 MiB: equal to dev's at the startup but for UOD-Painterly's (606 against 542)
    and KR-like's (478 against 542), equal from Britain's zoom 12 on.
  - The startup ready in 3.82-4.11 s against dev's 4.26-4.31 (dev still scanned the land ids), VmRSS 750-823 MiB
    against 769-913 (Classic 823 against 913; dev read and uploaded its 108 MiB of pages at the startup).
  - The run: no poll (every 50 ms) with a chunk unbuilt or a page loading, the worst frame 32-34 ms as dev's.
  - After a teleport or zoom that needs pages (the same moves polled every 4 ms, two launches each of Classic and
    Enhanced), the pages load over 2-3 frames and the land settles 2-3 frames later than dev's: Britain at zoom 1 in
    3-4 frames (50-67 ms) against 1 (17-18 ms), its zoom 12 in 4-5 (91-154 ms, Enhanced's growth to every page
    included) against 2 (64-109 ms), Luna in 3-4 (50-113 ms) against 1-2 (27-61 ms); meanwhile its new chunks are
    not drawn. Back at the Minoc mine, its pages resident, in 1 frame as dev's.
  - The frame (`frame_benchmark.py`, Classic and Enhanced, still and walking, 3 launches each): within -0.7 % and
    +1.5 % of dev's, the launches' ranges overlapping, GPU busy the same, no frame over 33 ms. No shader changed, so
    the land shaders' instruction counts are dev's.
  - Captures identical to dev's at every stop under Classic and Classic with the Enhanced land; under the other
    styles, at zoom 12, up to 58 pixels differ by 1-2 levels (the noise of zoom 12 captures). The run's capture
    differs where the two runs stopped a cell apart.
- **Session position** (`settings.rs`): `last_p`, its map included, is saved on change, and the next launch starts
  on that map.
- **Mobiles**: the player's has no map and goes where the player goes. The others are objects of the placed objects'
  store (`world::placed`; `spawn_mobile` or a scene file's `mobiles` section), on a map of their own. Since
  2026-12-23 the mobile mirror (`render::mobiles::mirror`) keeps an entity for each one of the map shown whose cell
  lies within `MOBILE_MIRROR_MARGIN_CHUNKS` of a land chunk in view, carrying its map (`MobileOnMap`: drawn there
  only, its ground and ceiling read there only); a teleport or a map switch despawns those the view left at once and
  spawns them again on return. The 60 s idle despawn of mobiles is gone. Placed items and multis share the store.
- **Lights**: the static lights are collected from the static chunks in view and the client light sprites keep only
  the view's blocks, so both are bounded by the view; the light materials are keyed by light, not by place.
- **Caves** (`CavesRes::maps`, `CaveFinder`): since 2026-12-11 a map's caves are found from the view outward, not
  by a scan of the whole map: the components met in view are kept, hidden ones too, and those none of whose package
  chunks has been in view for `IDLE_WORLD_DATA_TIMEOUT` are dropped (the look runs when the view changes and every
  `IDLE_WORLD_DATA_CHECK_INTERVAL`), found again on return; a map not drawn with its caves for as long drops its
  finder whole. A component found or dropped rebuilds only what reads its 8x8 blocks (`CavesRes::changed_after`).

## Measurements

2026-12-10, release builds, 1280 x 800 windows on an idle desktop (RADV gfx1150), isolated settings and caches.

**Startup**, three launches each, Enhanced at the Minoc mine on map 1, zoom 1 (before: the startup map alone):

| | before | every map open | and lean tables |
|---|---|---|---|
| ready (first settled frame) | 4.08 / 4.13 / 4.21 s | 4.18 / 4.29 / 4.31 s | 4.30 / 4.30 / 4.30 s |
| VmRSS once ready | 844-860 MiB | 891-896 MiB | 822-840 MiB |
| of it anonymous / file-backed | 607-622 / 237 MiB | 627-632 / 263-264 MiB | 595-613 / 226 MiB |
| map packages resident | 15.1 MiB | 39.5 MiB | 0.6 MiB |
| land ids in use, read at startup | 1,539 ids in 37-38 ms | 1,841 ids in 100-101 ms | 1,841 ids in 102-103 ms |

Opening a plane reads its packages' headers; the cost was the land-id scan, which reads every open map's package
(about 60 ms more, the pages it touched staying file-backed: 25 MiB more), and the other planes' block tables and
statics stores (about 14 MiB anonymous: a statics slot of 16 bytes and a land index of 4 bytes per block, 9 MiB for
each of maps 0 and 1). Since 2026-12-10 (the third column, measured again with the first two on the same day: 846-859
and 887-899 MiB) the scan gives back the pages it read, a plane allocates its block tables with its first block, and a
statics store holds a pointer per package chunk (8 bytes per 16 blocks, `world/statics.rs`): the startup takes less
than with the startup map alone. The scan still takes 100 ms.

Since 2026-12-11 there is no scan (three interleaved launches each, the same view, dev a93e1011 against the build
without it): ready in 4.20 / 4.24 / 4.26 s instead of 4.31 / 4.31 / 4.44 s, VmRSS 832-836 MiB instead of 826-833
(file-backed 227 instead of 220-221 MiB, anonymous unchanged at 604-611). The land page atlas holds the Kingdom
Reborn pages of the 22 lookup rows the route file draws from it under Enhanced: 11 pages, 8 of them base pages the
atlas holds already, so 3 are appended (3.0 MiB); under KR-like, the 2 rows drawn from the Enhanced land read 2 pages
the atlas holds, none appended (one launch, ready in 4.24 s instead of 4.31). Dev appended none under Enhanced: no
row drawn from the Kingdom Reborn land is on a map. Yet the process's VRAM (fdinfo `drm-total-vram`, two launches
each, identical) is 513.2 MiB instead of 478.2, 35 MiB more for an atlas of 35 layers instead of 32; GTT is 79.2 MiB
in both. Nothing else in the logs differs; the allocator's placement of the larger array is the likely rest, not
confirmed.

**Switches**, one launch per style and zoom over Felucca's Minoc mine, Malas's Luna, Ilshenar, Zento, Ter Mur's Royal
City, Felucca again and Trammel's Minoc mine, at night with the player's floor only (caves and roofs). The time is
from the teleport to the first frame drawn at the new place with nothing pending; the worst frame is the longest from
the teleport until then:

| zoom | Classic | Enhanced | KR-like | UOD-Painterly |
|---|---|---|---|---|
| 1 | 0.25-0.36 s, 32 ms | 0.25-0.27 s, 32 ms | 0.25-0.27 s, 29 ms | 0.25-0.27 s, 32 ms |
| 12 | 0.26-1.41 s, 115 ms | 0.38-1.59 s, 203 ms | 0.29-1.56 s, 198 ms | 0.29-1.58 s, 199 ms |

At zoom 12 the slowest switches are the two to the Minoc mine (0.71-0.88 s, 49-146 ms to Felucca; 1.41-1.59 s,
115-203 ms to Trammel), whose view holds the most land and statics of the route; the others take 0.26-0.70 s with
frames up to 70 ms. A switch costs what a first visit costs: the land chunk system's first pass over the Minoc view
(its cells packed and compared with the atlas's) takes 94-119 ms after a switch there and 126-131 ms in a launch
there, against 57 ms on a return within the same map, whose atlas pages are still written. Teleports within map 1
(Minoc to Britain and back, zoom 12) take as long as before the change: 0.54-1.15 s and 77 ms at worst in Classic
(0.63-1.18 s, 82 ms after), 0.69-0.83 s and 139 ms in Enhanced (0.70-0.98 s, 138 ms after).

Each stop matches a fresh launch at the same place and zoom (the harness's tolerance, 4 levels on 0.01 % of the
pixels): 25 of 56 captures identical, 31 within, at most 22 pixels changed, as two fresh launches differ (8-19);
on 22cb1a24 (after the LOD swap's move to zoom changes) 23 identical and 33 within, at most 19 pixels, the switch
times within 0.1 s and the worst frames within 7 ms of those above. The harness's quick tier against
`gpubake-final-q`: 119 identical, 24 within, 0 changed.
Before the land chunk writes' fix 7 captures changed: Ilshenar from Malas and Zento from Ilshenar at zoom 12, in every
style, 82 to 207 pixels.

**A load in flight.** From Britain, a teleport to the Minoc mine on map 0 followed at once by one to Zento on map 4
(Classic, zoom 20): before the fix the app panicked (`index out of bounds: the len is 32761 but the index is 52469`,
`world/maps.rs`, inserting map 0's blocks into map 4's plane); now Zento settles in 0.33 s. The reverse, Tokuno's
land drawn in Felucca, did not show: its loads had finished before the second teleport.

**Memory**, Classic at zoom 12, the route three times over (21 switches): VmRSS 1,229 MiB at the start, 1,501 at most
in the first round, 1,436-1,483 in the second and third; 75 s after the last switch the idle eviction had freed every
other map's blocks (10,660 to 16,900 blocks a map). The allocator kept the freed pages, so RSS stayed at 1,481 MiB
(glibc's allocator, see the idle eviction below).

**Idle eviction** (2026-12-10, release, 1280 x 800): Classic at night at the Minoc mine on map 1 with three test
mobiles, two in view and one at Britain; still for 68 s, then 72 s at Malas's Luna, then back, at zooms 1 and 12. (The
mobiles' idle despawn measured here is gone since 2026-12-23: the mobile mirror drops them as the view leaves them.)

- Still, nothing in view goes: the captures before and after are identical, the two mobiles in view stay, and the one
  at Britain is despawned 60-65 s after it was spawned.
- 60-65 s after the teleport the Minoc view's data goes: at zoom 12 16,770 map blocks, 905 package chunks of statics
  from the world's store and 935 from the builds' (zoom 1: 780, 41 and 54). The render cache drops the static chunks
  the view left (64 at zoom 12, 42 at zoom 1) within 5 s of the teleport; it kept them before until the next move.
- Back at Minoc the test mobiles are gone, and every style matches a fresh launch there: identical at zoom 1, within
  the tolerance at zoom 12 (2-9 pixels; two fresh launches differ by 8-19).
- An eviction takes 32-339 µs on the main thread (the statics stores 32-271, the render cache's prune 139-339) and
  33-428 µs on the builds' lane, at `Priority::Idle`; no frame of the runs is longer than the still view's (17-22 ms),
  the eviction's included.
- RSS did not fall: the freed blocks and chunks went back to the allocator, which kept their pages. `smaps_rollup`'s
  Anonymous stayed at 934.9 MiB from 5 s after the teleport to the return at zoom 12, with no LazyFree, and stayed as
  flat with `MIMALLOC_PURGE_DELAY=0`: these runs, and the map switches' above, were of builds with the default
  features, whose `bevy_development_opts` then left out mimalloc (`main.rs`), so the allocator was glibc's. At zoom 12
  the anonymous memory is 15 MiB less than on 0540b28b at Minoc and 25 MiB less at Luna (one launch each; two launches
  of 0540b28b differ by 68 MiB). Since 2026-12-11 the allocator gives the pages back (below).

A walk on Trammel's open ground (2111, 790, zoom 1; `walk_check.py` east, north, west and south) stalls nowhere and has
no static chunk build pending at any 1 s poll, its worst frame 20 ms. Meanwhile the eviction drops the blocks the walk
left (104-224 at a time) and 7-8 package chunks of the builds' store, and 68 s still after the walk the view is
identical. The harness's quick tier against `gpubake-final-q`: 116 identical, 27 within, 0 changed.

**Giving the freed memory back** (2026-12-11; release builds with the shipped features, `--no-default-features
--features linux_wayland,linux_x11`, so mimalloc 3.1.5 of libmimalloc-sys 0.1.44; the idle eviction's route above).

- Why it stayed: mimalloc returns a page whose blocks are all free to its arena and purges it (`madvise`) once the
  purge delay (1 s) has passed, checked when another page is freed. The schedule holds one expiry for the process,
  set only when an arena had none pending; a check that finds the arenas not yet due clears it while the arena's own
  stays set, and from then on no free schedules a purge: the pages stay resident until a forced collect
  (`mi_collect(true)`; `arena.c` `mi_arena_schedule_purge`, `mi_arenas_try_purge`). A scratch program that frees
  200 MiB in rounds while another thread allocates and frees every 5 ms kept all of it for 12 s; the forced collect
  gave it back at once. mimalloc 3.7.0 notes "fix lost arena purges"; crates.io has no crate with it yet
  (libmimalloc-sys 0.1.49).
- The world data an eviction frees is small next to it: at zoom 12 the live memory falls 14 MiB for 16,770 blocks and
  1,840 package chunks. Most of what comes back is what the startup and the switch freed and the allocator kept.
- Now an eviction that freed something notes it (`app/allocator.rs`), and the check after it, 5 s later and after
  the static chunk builds' own eviction job, spawns one job at `Priority::Idle` that calls `mi_collect(true)` (until
  2026-12-12 glibc's `malloc_trim(0)` in builds with `bevy_development_opts`); the main thread swaps a flag. The
  forced collect purges every arena from any thread: after it, collects on the main thread, the four pool threads and
  Bevy's three task pools gave back 0-1.7 MiB each.

RssAnon (MiB), one launch each:

| | zoom 1 before | zoom 1 after | zoom 12 before | zoom 12 after |
|---|---|---|---|---|
| Minoc, still 67 s | 751 | 755, then 719 | 984 | 957, then 902 |
| Luna, from 5 s after the teleport to the return | 801 | 746-738 | 961 | 913, then 824-814 |
| back at Minoc, the four styles drawn | 967 | 940 | 1,155 | 1,146 |

The collects take 6.0-6.5 ms after the first eviction (the startup's leftovers: 36 MiB at zoom 1, 55 at zoom 12),
7.7 ms 5 s after the teleport at zoom 12 (89 MiB) and 0.1-1.9 ms otherwise (the Minoc view's data: 2-8 MiB). No frame
near one is longer than the still view's: at Luna 21.6-22.7 ms (still 21-28), at zoom 1 19.4-20.0 ms (still 19-32;
one collect fell among the return's style switches); at Minoc, zoom 12, a 49.6 ms frame within 2 s of the first,
where the still view has 47-51 ms frames without collects (other agents ran meanwhile). The return re-faults nothing
measurable: ready in 0.72 s, 71 ms at worst (before 0.64 s, 85 ms; six other launches 0.66-0.81 s, 58-74 ms), at
zoom 1 0.25 s and 21 ms (0.26 s, 20 ms). Every
style back at Minoc matches a fresh launch: identical at zoom 1, within at zoom 12 (0-19 pixels; before, 5-17). The
walk above: the worst frame 20 ms, no build pending, collects of
0.06-4.6 ms, the view identical 68 s after. A build with `bevy_development_opts` (glibc) at zoom 12 keeps 787-795 MiB
at Luna instead of 917, its trims taking 1.8-8.4 ms, no frame near one longer than the still view's. The harness's
quick tier against `gpubake-final-q`: 119 identical, 24 within, 0 changed.

**After a map switch, and in every build** (2026-12-12). mimalloc is the allocator of every build now, the default
features' too (`main.rs`), so the forced collect is the only way back. A map switch asks for it as an eviction does:
at each idle world data check, `sys_note_settled_map_switch` waits for the view of the map switched to to settle (the
land chunk sync has nothing queued and every land chunk has its mesh; the statics' last collection, on that map, has
no chunk to build and every art page resident), then notes it and the same check collects. The first map counts as a
switch too, for what the startup freed, which before came back only with the first idle eviction, never in a still
view; a switch's freed pages came back only with the eviction of the static chunks out of view, a check later.

Release builds with the shipped features against e0c74742, interleaved launches: Classic, Britain (map 0, 1472, 1714)
still 70 s, Luna (map 3, 992, 528) 75 s, back to Britain. RssAnon (MiB), two launches at zoom 12 and three at zoom 1:

| | zoom 12 before | zoom 12 after | zoom 1 before | zoom 1 after |
|---|---|---|---|---|
| Britain, still | 853-858 | 863-883, then 762 from the first check, 5 s in | 626-636 | 626-627, then 572-576 |
| Luna, 5 s after the teleport | 849-850 | 703 | 649-651 | 577-580 |
| Luna, 10-60 s | 705-709 | 703 | 577-585 | 576-580 |
| back at Britain, 10 s | 772-776 | 775 | 582-583 | 577-580 |

The collects take 7.8-11.3 ms at zoom 12 and 5.6-7.4 at zoom 1 at the first check, 5 s in (100-121 MiB and 50-54 MiB
given back), 2.7-5.4 ms 1.7 s after the teleport (zoom 1: 2.3-2.7 ms at 2.3-2.4 s), where before the first came
6.7-7.2 s after it and took 18.6-18.8 ms (zoom 1: 8.7-9.4 ms), and 0.1-10.3 ms 0.9-1.9 s after the return (before
0.1-10.7 ms at 5.9-6.9 s). They run on the pool at idle priority. The longest frames 1-5 s after the teleport to Luna
are 21.9-24.3 ms at zoom 12 (before 22.9-24.1; the still view up to 23.7) and 20.1-21.6 at zoom 1 (20.1-22.3); in the
5 s after the return at zoom 12, where the collect falls 0.9 s in, right after the load, 65.9-71.2 ms against 64.7 (on
2026-12-11 six launches had 58-74 ms), at zoom 1 20.7-23.0 against 20.5-21.6. The return re-faults nothing
measurable: ready in 0.65-0.70 s at zoom 12 (before 0.65-0.66), and at zoom 1, polled every 0.03 s, in 0.262 s against
0.273; polled every 0.1 s, as the other runs, two launches each read 0.36-0.37 s against 0.25, one poll apart.

The default features' dev profile build, one launch at zoom 12: 890 MiB at Britain, 769 after the startup's collect
(15.5 ms), 709-710 at Luna from 3 s after the teleport, 778 back, the return ready in 0.85 s; it follows the shipped
build's 762, 703 and 775 (no glibc build ran this route). The harness's quick tier on it: against `gpubake-final-q`
101 identical, 22 within, 20 changed (the zoom-20 fixtures, as on dev); against `far-zoom-r3` 121 identical, 22
within, 0 changed.

**Session position.** A launch from the run that ended on Trammel's Minoc mine (started on Felucca) starts there:
`last_p` holds `m = 1` and the first status reports `[2557, 499, 0, 1]`.
