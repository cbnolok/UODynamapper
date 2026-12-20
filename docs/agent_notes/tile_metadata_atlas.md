# Tile metadata atlas: map edges and the page table

2026-12-10, from 12b9d969. The land's metadata atlas (`render/assets/tile_atlas.rs`, read by the land shaders through
`land/atlas.wesl`) holds a cell's land source, payload, z, wet bit and flags in one `Rg16Uint` texel. The cells lie in
pages of 2048 x 2048 (`TILE_ATLAS_PAGE_TEXELS`), page (x / 2048, y / 2048) of the map, each in a layer of a texture
array that the atlas maps to it: a CPU list sorted by page, an LRU tick a layer, and the page table of `AtlasParams`,
256 entries, 16 pages a row (`TILE_ATLAS_WORLD_PAGES_X`), which the shaders walk. A CPU mirror of each layer follows
its uploads; the EC terrain stack cache fingerprints the cells it bakes from it
([ec_terrain_stack_cache.md](ec_terrain_stack_cache.md#scheduling-and-coherence)).

## Past the map's edge

The land writes no cell past the map's edge. It draws every chunk that holds land (`footprint.rs chunk_holds_land`),
also one that crosses the edge, and writes those of its map blocks that the map has. The mesh of such a chunk ends at
the edge: the vertex stage takes the vertices past `ATLAS.map_cells` back to it (`land/main.wesl vertex`), and the
cursor's trace does the same (`terrain_cursor.rs`). A fragment whose pixel's centre lies on the edge itself is taken
1/256 cell inside (`LAND_MAP_EDGE_INSET_CELLS`): the cell past it is empty and so black, and a row nearer than the edge
cell's water static, which left a black line over the sea along Tokuno's south-west edge. Ending the mesh that much
earlier also removes the line, but moves the whole last quad: at zoom 50 Trammel's southern strip then showed other
cells. Until 2026-12-20 only the chunks wholly within the map were drawn, so a map whose side is no whole number of
chunks lost the rest: the last 8 cells of Tokuno close up, its last 424 at zoom 36, with strips of Ilshenar, Malas and
Ter Mur at the far zooms.

The shaders still read past the edge, a few cells out: a cell's corner heights and normals, the clients' per-vertex
grey, the EC transitions' neighbours, the EC stack builder's 4 x 4 scan (`land/coverage.wesl`, the fragment's and the
stack cache's bake), the Classic transitions and the far zooms' search for the full-detail surface along a line of
sight (`land_full_detail_point`).

Every such read gives one value: the zero texel, which `atlas_read_meta` decodes to the same `TileUniform` as a cell
whose page has no layer, or a negative coordinate: land source 0 (`LAND_SOURCE_CC_SMALL`), payload 0, z 0, not wet,
no flag. The shaders then take a z of 0 for the heights there, no material for the EC builder (`ec_material_at`, the
source not being 2) and a grime key of 0. The CPU mirror holds the zero cell (`UNWRITTEN_CELL`) where a mapped page
crosses the edge, and `read_cell` gives none where the page is not mapped; neither counts as never-drawn land, the one
thing the CPU readers ask of such a cell (`LandCells::land_is_nodraw`).

This is what a fresh launch gives everywhere past the edge, since a new layer is zeroed and an unmapped page reads the
zero tile, so the edges look as they always did on a first visit. Until 2026-12-10 that held only on a first visit:

- **A layer's last page.** A layer taken for another page kept its cells until the land wrote them, and past the edge
  it writes none. A page that crosses the edge, given the layer of a page within the map, read that page's cells past
  the edge for as long as it kept the layer. The atlas takes a layer from its least recently used page when all are
  taken, and asks to grow, 4 layers at the start, 32 at most (`TILE_ATLAS_INITIAL_LAYERS`, `TILE_ATLAS_MAX_LAYERS`);
  growing replaces the texture with a zeroed one and clears the mappings. On the official maps, 8 pages at most, a
  reused layer therefore lasted until the next frame's growth; on a map of more than 32 pages it lasted. A bake of an
  edge chunk asked in that window would read those cells, and the stack cache fingerprints only the cells within the
  map: the growth, which writes the same cells within it, would have left the bake published. A test build of one
  layer (`TILE_ATLAS_INITIAL_LAYERS` and `TILE_ATLAS_MAX_LAYERS` 1) shows it: after a teleport from Malas's west
  page to its east edge (2556,1000, zoom 6), or from Ilshenar's west to its east edge (2300,800), the edge cells'
  outer corners took the west page's heights, the edge's outline 15 pixels further out in Classic and Enhanced. With
  the clear the captures match a fresh launch's.
- **Another map.** The mappings are keyed by page alone and outlive a change of map (`TileAtlas::begin_map`), so the
  pages of a smaller map read the larger one's cells past its edge. Every map plane in udd_path opens at startup
  (content.rs, 2026-12-10), so a teleport changes map ([map_switch.md](map_switch.md)); before, only the startup map
  loaded and a teleport to another answered `Map {m} is not loaded` (world/teleport.rs).

Now the atlas clears them. `begin_map(map, map_cells)` (draw_mesh.rs, before any write of the map) unmaps the pages
that lie wholly past the map's edge, freeing their layers, which the next pages take before any page is evicted
(`free_layer`), and clears the cells past the edge of the pages that cross it. A layer that takes a page clears them
too (`clear_cells_outside_map`): in the mirror, and on the GPU through the same dirty regions as a land write,
recorded as changed cells (`changed_cells_after`), so the stack cache sees an atlas change. The cells are whole map
blocks, never taken as written: an edge chunk's fingerprint is that of its cells within the map, as before. A bake
asked before the clear is dropped at extraction (the atlas changed); one asked after waits for the clear's upload
(the readiness gate). A page wholly within the map clears nothing, so the cost falls on the pages that cross an edge,
when a layer takes them.

The pages that cross an edge on the official maps:

| Map | Cells | Pages | Crossing the edge |
|---|---|---|---|
| Felucca, Trammel (0, 1) | 7168 x 4096 | 4 x 2 | (3, 0), (3, 1): along x |
| Ilshenar (2) | 2304 x 1600 | 2 x 1 | both, along x and y |
| Malas (3) | 2560 x 2048 | 2 x 1 | (1, 0): along x |
| Tokuno (4) | 1448 x 1448 | 1 x 1 | (0, 0) |
| Ter Mur (5) | 1280 x 4096 | 1 x 2 | both, along x |

Their edges are void (black on Trammel's east and Ilshenar, the starfield on Malas) or, on Tokuno, sea.

## The page table's row

The page table's 256 entries are 16 rows of 16 pages, 32,768 x 32,768 cells. A cell east of the row, x of 32,768 or
more, took the entry `page_y * 16 + page_x` of the next row's first pages, on the CPU and in the shaders: its reads
aliased the cells 32,768 to the west and a row of pages down, and a CPU write of such a page overwrote that page's
entry. Now it has no page: `TileAtlas::page_index` refuses a page past the row (`layer_of`, `set_page_table`), and
`atlas_tile_texel` takes a cell's page only for `u32(x) < world_pages_x << page_shift`, one unsigned compare that also
refuses a negative x, in place of the sign's. A cell south of the last row, y of 32,768 or more, had none already (the
entry past the 256th). Only a map within a few cells of 32,768 wide, the most the page table covers, reads there.

The guard left the land shaders smaller (RADV gfx1150, base and guard asset trees of one binary): the vertex shader
5,618 to 5,128 instructions, the pixel shaders 734 to 948 fewer of 24,364 to 38,806, VGPRs, waves and scratch the
same, 18 to 20 more spilled SGPRs. Its GPU time is within the launches' spread: the frame's GPU time differs by
-0.13 to +0.08 ms at zooms 1, 4.9 and 12 in the four styles (Britain, 1900 x 1000, two interleaved launches each, the
opaque pass alike), where one tree's two launches differ by up to 0.21 ms.

## Regression coverage

CPU (`tile_atlas.rs upload_tests`): a smaller map reads past its edge as a fresh atlas does, mirror and uploads; a
page that crosses the edge holds nothing past it in a layer taken from a page within the map; the layers a smaller
map frees are taken before any page is evicted; the page table has no entry for a page past its row or its end. GPU
(`page_walk_gpu_tests`, explicit Vulkan): the shaders' page walk finds the layers the CPU maps, for cells within the
row, east of it (whose next row's page is mapped) and outside the table.
