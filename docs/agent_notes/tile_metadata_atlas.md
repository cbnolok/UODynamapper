# Tile metadata atlas: map edges and the page table

What the land shaders read past a map's edge, and why a reused page must be cleared there. The land's metadata atlas
(`render/assets/tile_atlas.rs`, read through `land/atlas.wesl`) holds a cell's land source, payload, z, wet bit and flags
in one `Rg16Uint` texel. The cells lie in pages of 2048 x 2048 (`TILE_ATLAS_PAGE_TEXELS`), each in a layer of a texture
array. The page table of `AtlasParams` maps page to layer: 256 entries, 16 pages a row. A CPU mirror of each layer follows
its uploads, and the EC terrain stack cache fingerprints the cells it bakes from it
([ec_terrain_stack_cache.md](ec_terrain_stack_cache.md#scheduling-and-coherence)).

## Past the map's edge

**The land draws every chunk that holds land, also one that crosses the edge** (`footprint.rs chunk_holds_land`), and
writes only the map blocks the map has. The mesh of such a chunk ends at the edge: the vertex stage takes the vertices past
`ATLAS.map_cells` back to it, and the cursor's trace does the same (`terrain_cursor.rs`). Drawing whole chunks only would
lose the last 8 cells of Tokuno close up and its last 424 at zoom 36, with strips of Ilshenar, Malas and Ter Mur.

**A fragment on the edge itself is taken 1/256 cell inside** (`LAND_MAP_EDGE_INSET_CELLS`). The cell past the edge is empty
and so black, and its row is nearer than the edge cell's water static, which left a black line over the sea along Tokuno's
south-west edge. Ending the mesh that much earlier also removes the line, but moves the whole last quad: at zoom 50
Trammel's southern strip then showed other cells.

**The shaders still read a few cells past the edge**: a cell's corner heights and normals, the clients' per-vertex grey,
the EC transitions' neighbours, the EC stack builder's 4 x 4 scan, the Classic transitions, and the far zooms' search for
the full-detail surface along a line of sight (`land_full_detail_point`).

**Every such read gives the zero texel**, which `atlas_read_meta` decodes as it does a cell without a page or a negative
coordinate: land source 0 (`LAND_SOURCE_CC_SMALL`), payload 0, z 0, not wet, no flag. So the heights there are 0, the EC
builder finds no material (`ec_material_at`: the source is not 2) and the grime key is 0. The CPU mirror holds
`UNWRITTEN_CELL` where a mapped page crosses the edge, and `read_cell` gives none where the page is not mapped; neither
counts as never-drawn land (`LandCells::land_is_nodraw`).

**The atlas has to clear those cells itself**, because the land never writes them. Two ways to keep another map's or page's
cells there:

- **A reused layer.** A layer taken for another page keeps its old cells. A page that crosses the edge would read, past the
  edge, those of a page within the map, for as long as it holds the layer.
- **Another map.** The mappings are keyed by page alone and outlive a map change, so a smaller map would read the larger
  one's cells.

So `begin_map(map, map_cells)`, before any write of the new map, unmaps the pages wholly past its edge, whose layers are
taken before any page is evicted, and clears the cells past the edge of the pages that cross it. A layer that takes a page
clears them too (`clear_cells_outside_map`): in the mirror, and on the GPU through the same dirty regions as a land write.
The stack cache sees an atlas change, so a bake asked before the clear is dropped and one asked after waits for its upload.
A page wholly within the map clears nothing.

To see the fault again, build with one layer (`TILE_ATLAS_INITIAL_LAYERS` and `TILE_ATLAS_MAX_LAYERS` 1) and without the
clear, and teleport from Malas's west page to its east edge (2556,1000, zoom 6), or from Ilshenar's west to its east edge
(2300,800): the outer corners of the edge cells take the west page's heights, 15 pixels further out. With the clear the
captures match a fresh launch's. The official maps need 8 pages at most of the 32 layers the atlas may grow to, so there a
reused layer is rare; on a map of more than 32 pages it is not.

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

The table covers 32,768 x 32,768 cells. **A cell east of its row has no page.** Without the check, a cell at x of 32,768 or
more took the entry `page_y * 16 + page_x` of the next row's first pages, on the CPU and in the shaders, and a CPU write of
such a page overwrote that page's entry. `TileAtlas::page_index` refuses it, and `atlas_tile_texel` takes a page only for
`u32(x) < world_pages_x << page_shift`: one unsigned compare that also refuses a negative x. The check made the land shaders
smaller and left their GPU time within the launches' spread. Only a map within a few cells of 32,768 wide reads there.

The tests are `upload_tests` in `tile_atlas.rs` (CPU) and `page_walk_gpu_tests` (explicit Vulkan).
