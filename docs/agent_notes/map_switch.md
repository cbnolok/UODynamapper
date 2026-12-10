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
  every 5 s, blocks unread for `IDLE_MAP_BLOCK_TIMEOUT`, 60 s) runs on every plane; it ran on the active map alone,
  so a map left behind kept its blocks for the session. A plane whose blocks all idle out frees its arena
  (`evict_idle_blocks`), which otherwise keeps the most blocks it ever held.
- **Background block loads** (`render/terrain/chunk_loader.rs`): a request and its results name their map, and
  `draw_mesh.rs` inserts each result into that map's plane. They went into the current map's plane: a teleport to
  another map while a load was in flight put the old map's blocks at the same block coordinates of the new map, which
  then drew the old map's land there (from a smaller map) or panicked on an index past the plane (from a larger one).
- **Land chunk writes** (`draw_mesh.rs`): the blocks a frame draws are deduplicated by a bitset sized by the map's
  blocks, which a change of size resized without clearing: the new map's first frame kept the bits the old map's last
  frame set, left those blocks out of `blocks_to_draw`, and the land ids only they held missed the texture lookup,
  so their cells were packed as no-draw (the background showed through, black at night) until the chunk was written
  again by a zoom or a land source change. It showed where the two views overlapped by index: Zento reached from
  Ilshenar, 82 to 109 pixels of holes at zoom 12, and from Malas, not from Felucca. The bitset is now cleared whole.
- **Statics** (`LazyStaticsStore`, one per map): never evicted, as before; a map's store holds the package chunks
  read so far, at most the map's statics (decompressed, about the client's statics MUL size: 20 MB for maps 0 and 1,
  1 to 3 MB for the others). Repeated switches do not grow it past the places visited.
- **Tile metadata atlas** (`TileAtlas::begin_map`): forgets its block writes and clears or unmaps the cells past the
  new map's edge ([tile_metadata_atlas.md](tile_metadata_atlas.md)).
- **EC terrain bases and stack cache** (`EcTerrainBases::begin_map`): drop their entries on a change of map; the
  bases texture is sized for the largest open map (`land.rs`), so every open map fits it.
- **Static chunk cache** (`StaticChunkRenderCache`): keyed by map; the old map's chunks are pruned after
  `STATIC_CHUNK_CACHE_HYSTERESIS_TICKS`.
- **Static lights, client light sprites, light cover**: their scan keys hold the map, so a switch rescans.
- **Caves**: the map's caves are found per map (`CavesRes::found`), the player's cave finder is rebuilt for the new
  map, and a scan in flight for the old map finishes before the new map's starts.
- **Z view, mobiles' ground and ceiling**: their inputs hold the map; `z_view::PackageLand` reopens on another map.
- **Picking and the terrain cursor**: filter the land chunks by the player's map.
- **Multis** (`PlacedMultisRes`): placed per map (`anchored_in(map_id, ..)`), read by the statics collection and the
  light cover with the chunk's map.
- **Export readiness** (`export/readiness.rs`): counts only the land chunks and the static art of the job's facet,
  which is also its startup map (`export/job.rs`).
- **Land ids in use** (`land.rs` `used_land_ids`): read once at startup over every open map, so the secondary
  EC-layout pages and the rerouting summary count every map's land.
- **Session position** (`settings.rs`): `last_p`, its map included, is saved on change, and the next launch starts
  on that map.
- **Test mobiles** (`spawn_mobile`): not tied to a map by design; they show on the map the player is on.

## Measurements

2026-12-10, release builds, 1280 x 800 windows on an idle desktop (RADV gfx1150), isolated settings and caches.

**Startup**, three launches each, Enhanced at the Minoc mine on map 1, zoom 1 (before: the startup map alone):

| | before | every map open |
|---|---|---|
| ready (first settled frame) | 4.08 / 4.13 / 4.21 s | 4.18 / 4.29 / 4.31 s |
| VmRSS once ready | 844-860 MiB | 891-896 MiB |
| of it anonymous / file-backed | 607-622 / 237 MiB | 627-632 / 263-264 MiB |
| land ids in use, read at startup | 1,539 ids in 37-38 ms | 1,841 ids in 100-101 ms |

Opening a plane reads its packages' headers; the cost is the land-id scan, which reads every open map's package
(about 60 ms more, the pages it touches staying file-backed: about 27 MiB), and the other planes' block indexes and
statics stores (about 20 MiB anonymous). Nothing was expensive enough to defer.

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
other map's blocks (10,660 to 16,900 blocks a map). The allocator keeps the freed pages, so RSS stays at 1,481 MiB.

**Session position.** A launch from the run that ended on Trammel's Minoc mine (started on Felucca) starts there:
`last_p` holds `m = 1` and the first status reports `[2557, 499, 0, 1]`.
