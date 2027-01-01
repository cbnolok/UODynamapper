# UODynamapper Canonical TODO

This file is the single source of truth for remaining work.

It intentionally excludes work that is already landed or already reduced to completed investigation notes.

## Targets And Constraints

Primary targets:
- 400+ FPS in military orthographic gameplay mode.
- 144+ FPS minimum in advanced perspective features.
- 60+ FPS at fullscreen on integrated GPUs, in every preset. Met by day at zoom 1 since 2026-12-17 (`docs/agent_notes/fps_and_cpu_targets.md`); at night and zoomed out not timed at that size.
- Low RAM/VRAM footprint with strict batching and cache discipline.
- Baseline hardware: GTX 1060 class GPU.

Hard constraints:
- No Mesh Shaders or vendor-only rendering features in the core runtime path.
- Partial texture uploads must be batched at least once per frame, never one upload per object.
- Metadata used for gameplay logic must remain lossless end-to-end.
- Runtime work must stay staged; do not merge base correctness, repetition, authored blends, liquid support, and extra passes into one change slice.

Current execution decisions:
- Keep `32x32` map chunks for now.
- Keep `32x32` static chunking for now.
- Keep `64x64` as the preferred UDDP transport and decompression unit for terrain payloads unless telemetry proves otherwise.
- Keep transport granularity separate from render granularity.

## Architecture Principles

- GPU-driven rendering: CPU submits compact state, shader code performs reconstruction and compositing.
- Data indirection: immutable geometry plus mutable metadata textures or buffers.
- Bounded memory: LRU with hysteresis for streamed content.
- Streaming-first I/O: `mmap` plus async tasks plus upload scheduler for `uddp` files streaming.
- Format-aware compression: codec chosen by payload type and payload size.
- EC evidence discipline: original UOP contents are primary, extracted original client shader text is secondary when present, third-party reconstructions are design references only.

## How To Read This File

- `Now`: active or near-term work that should drive implementation order.
- `Next`: important follow-up that depends on `Now` being stable first.
- `Later`: still planned, but not the best immediate use of time.
- `Validation`: tests and regression work needed to keep the pipeline from drifting.
- `Deferred`: still tracked, but intentionally not on the immediate path.

## Canonical Milestones

- [ ] Close remaining EC material parity and runtime cleanup gaps.
- [x] Finish the production static-art pipeline and explicit UO-style static depth follow-up (in by 2026-11-20; the draw order accepted 2026-11-16).
- [ ] Draw what is placed on the map: multis and dynamic items (animated statics are in).
- [ ] Harden UDDP packaging, streaming, and validation.
- [ ] Move from transitional terrain scaling toward clipmap-based terrain.
- [ ] Expand mobiles, paperdoll, and export tooling.

## Now

### Defects And Gaps Found By The 2026-12-20 Audit

The open items of this file, the notes, the reviews, the tests and the tools were checked against the code at fab82cc3
on 2026-12-20. Where no run is named, an entry was read in the code, not seen happening. More open defects of the
renderer stand in the [architecture audit](reviews/2026-11-08-dynamapper-architecture-audit.md) and its
[revalidation](reviews/2026-11-18-dynamapper-audit-revalidation.md); the ids in brackets are theirs.

Builds, releases and platforms:

- Since 84f72f1b (2026-12-21) CI runs the workspace's tests on Linux, Windows and macOS, then has each system's own
  device create the pipelines of every entry shader: lavapipe, WARP (DirectX 12 through DXC since 2026-12-22, through
  FXC too until 2026-12-23) and Metal take them all. The
  [`directx12-shader-check`](../skills/directx12-shader-check/SKILL.md) skill compiles them with DXC's Linux build
  (with FXC under Wine until 2026-12-23). Not seen yet: the app run on a Mac or on Windows with DX12, a GPU driver
  other than RADV, and any package but the Linux x86_64 ones of the first published release (298a8ba4, the prerelease
  `main-latest`).
- FXC is dropped (2026-12-23): the maintainer saw no benefit in keeping it, and the shaders are not restructured for
  it (those shaped for it earlier stay so). Direct3D 12 compiles only with DXC (`dxcompiler.dll`), which every Windows
  package carries beside the app (releases since 2026-12-22, every build since 2026-12-23); CI's Windows tests run
  through DXC only. Without `dxcompiler.dll` DirectX 12 is off and the app uses Vulkan, and when DirectX 12 was asked
  for, it says why in a box, or in the terminal that started it (not yet seen on Windows). Before, Direct3D 12
  compiled with FXC, which comes with Windows, unless DXC lay beside the app or `WGPU_DX12_COMPILER` named a compiler.
  The GUI tools and the tools' own compute device (uot-gpu-compute) follow the same rule since 2026-12-23
  (`lib/support/uot-wgpu-backends`): DirectX 12 only with the `dxcompiler.dll` beside the tool launchers, and of the
  adapters the kind of device wgpu would take, Vulkan first for the same kind. Before, they let wgpu choose: Direct3D 12
  compiled with a DXC that wgpu found on the DLL search path (in the GUI tools, the compiler `WGPU_DX12_COMPILER`
  named came first), and with FXC where none was found.
  Why FXC was dropped, measured: it inlines every function at each of its calls, and some shaders take minutes
  (under Wine, 2026-12-21): art/main's fragment with MOBILE_FRAMES about 9, with STATIC_PICK too about 4, land/main's
  fragment 1.5 to 2, all 273 entry points about 18 on 8 threads. The cost is `sprite_page_client_filtered`
  (art/main.wesl), inlined at every tap.
  In uot-gpu-compute on CI's WARP through FXC (2026-12-23, run 51244042248) the warm-up takes 9.8 s since the zeroing
  was turned off (below; about 5 minutes on 2026-12-21), and the BC7 encoder at UltraFast, the default, 52.8 s more.
  FXC refuses VeryFast and the slower qualities after about 14 minutes (X4505: more temporary registers than it allows;
  modes 1, 3 and 7 call the partition encoder three times, and each inlined call brings its arrays of its own). Through
  DXC (the same run) the warm-up takes 2.0 s, UltraFast 1.8 s, and every quality compiles: VeryFast in 4.2 s, Basic
  4.9 s, Slow 6.1 s. Chosen in the app, the encoder ready goes on encoding since be69fa1a, where Bevy quit the app
  before; udd-conv's page encoder offers VeryFast and Fast too (`bc_encode_device.rs`, which falls back to the CPU when
  the GPU fails; unchecked for a refusal). DXC v1.10.2611 (its Linux build, 2026-12-22) took every entry point of the
  unchecked HLSL, for shader model 6.6, in 20 s on 8 threads and 112 s one at a time, the slowest (art/main's fragment
  with MOBILE_FRAMES) in 7 s; FXC, under Wine the same day, took the same entry points in 584 s on 8 threads (3642 s of
  CPU), that fragment in 557 s. On CI's WARP the pipeline test (124 pipelines) took 709 s through FXC and 56 s through
  DXC. Open: under DXC wgpu lists no DX12 adapter whose driver stops at shader model 5.1 (Vulkan stays); DXIL's speed
  on a real GPU is unmeasured.
- uot-gpu-compute's shaders are outside the pipeline test and the skill: most are templates its Rust fills in. In CI
  only sprite_stats' and tile_levels' GPU tests run (the others are ignored without a GPU). All of them ran on WARP in a temporary job
  (2026-12-21), which found, fixed since: sprite_stats and the BC7 RDO walk returned before a workgroup barrier, which
  crashes WARP's shader translation; FXC refused the BC7 RDO walk, the BC7 encoder and the upscale pixel steps (a vector
  lane written at a computed index makes it unroll every loop around). Since f3301d69 every GPU test passes on WARP but
  VeryFast's two and `tiles_stitch_into_the_whole_canvas`, whose wait outlasted its 60 s poll timeout on the software
  device. The twelve take about 40 minutes there. A test that failed with a buffer's map pending aborted the whole test
  binary (0xc0000409, all its output lost), as sprite_stats' did in CI run 51131974240, where WARP compiled the shader
  during the poll for over 60 s: the buffer dropped as the test unwound called the map callback with an error, and the
  callback panicked. Fixed 2026-12-22: the GPU tests read back through `test_readback` (lib.rs), whose callback only
  passes the result on and whose wait allows 600 s, as the page encoder's does, so a timeout is an ordinary failure:
  on WARP since, the panic is reported, but the test binary then hung until killed (3600 s).
  The strides, in-betweens and frame upscales still wait 60 s (an error there, no abort).
  Through DXC on WARP (2026-12-23, runs 51244042248 and 51255405690: the seventeen GPU tests that need no reference data
  and time no GPU, one at a time in a release build) every test passes in 0 to 23 s,
  `tiles_stitch_into_the_whole_canvas` in 211 s, but one: `uniform_and_opaque_blocks_are_the_cpu_encoders` at VeryFast
  (UltraFast 14.1 s for its 320 blocks, VeryFast 134.9 s) encodes its block 0, of one colour (0, 0, 0, 0), as the word
  0xFEFF7FFF four times, where the CPU's solid block is 32, 0, 0, 0, 0, 0, 0, 0, 172, 170, 170, 170, 86, 85, 85, 85
  (bytes). That block takes `code_solid_block` in bc7.wgsl, the same code in every quality: only the modes compiled in
  differ. On RADV through Vulkan the test passes at every quality in 0.27 s. Unknown which of naga's HLSL, DXC and WARP
  is at fault (a DirectX 12 GPU would tell WARP apart); until then the app's VeryFast mobile encoding may draw wrong
  blocks on DirectX 12. In the first run its wait outlasted the 600 s instead, at the same quality or a slower one (no
  timing then). Through FXC only the first four ran (the warm-up above, sprite_stats 10 s), a fault of the temporary
  job, not rerun.
  Since 2026-12-22 sprite_stats is compiled without zeroing its workgroup memory (FXC under Wine: 40.6 s with it,
  0.63 s without): the app compiles it on the render thread as the first art page arrives, so with FXC every launch
  froze there (Not Responding); about 0.6 s remain. The same day the zeroing was turned off in the SPAN and RIFE
  convolutions and RIFE's pixel corner sums, which write every element before they read it, as a GPU test of each checks
  (under Wine, one SPAN convolution 27.6 s with it, 0.48 s without; one of RIFE's 22.4 and 0.46 s; the corner sums 22.0
  and 0.23 s). The warm-up's 5 minutes on WARP (above) were with the zeroing; without it, 9.8 s. The BC7 RDO walk keeps
  it, its arrays being small (about 4 s either way), and so do the cooperative-matrix convolutions, which Direct3D 12
  never compiles.

### Placed Objects: Animated Statics, Multis And Dynamic Items

- Animated statics play their frames (`render/statics/item_frames.rs`). Left in Enhanced art:
  - The items their client shows by an effect alone, such as most waterfalls, lava falls and fires, are drawn as
    animation frames while `world_rendering.effect_display` is `frames`, the default ("Effects, Sound"): the waterfalls,
    lava falls, swamp ripples and bubbles from painted pictures of the EC art, repaired as `tex_art_ec.uddp` is
    packed, the others from their Classic art. The later frames of these others placed as statics of their own, such as
    26 of the fire 0x19AC, have neither a picture nor an effect in the Enhanced Client, and show nothing.
  - Some items hop by one to three pixels, as their frames differ in size: the skull candle 0x1858 and 0x34B0, 0x34B1
    and 0x34B4 (54 statics), the rocks 0x3486-0x3489 and 0x34AC-0x34AF (48), the floor spikes and saw 0x119B, 0x11A1
    and 0x11AD (5). Unread: where the client's quad holds a smaller picture.

  Unchecked: `uocf`'s `verdata.mul` patches of `animdata.mul` replace one record each, where the client may patch whole
  chunks of eight (no client here has a `verdata.mul`).
- Dynamic items, multis and mobiles: placed through one store that every source shares (`world::placed`, 2026-12-23):
  the control channel (`place_item`, `place_multi`, `spawn_mobile`, `place_light`, `move`, `remove`) and scene folders
  of hand-written map files read again on save, with a `land` base that hides a map's statics
  ([scene_files.md](scene_files.md); `--scene`, the World Scene window, `load_scene`). A multi expands into its parts
  from `multis.uddp` (`udd-cli pack pack-multis`), the hidden ones shown with Show Hidden Multi Parts. They draw as
  statics, in the static chunks, and walking, the z-view (its building-only cut takes a multi's footprint), the light
  cover, the lights (a part that is a lamp lights) and the mobiles' ground see them; a pick on a part names its multi.
  Mobiles are objects without tiles, indexed by block, from a scene file's `mobiles` section or `spawn_mobile`; the
  mobile mirror keeps entities for those near the view on the map shown (`render::mobiles::mirror`), standing at their
  clip time. Their hue is kept but not drawn yet. Lights (2026-12-24) are objects without tiles too, sharing that index,
  from a scene file's `lights` section or `place_light`: a light.mul id, a hue that tints it and an intensity, in every
  style. Classic draws the light.mul light as a lamp's; Enhanced, KR-like and UOD-Painterly draw a light sprite of the
  row's texture and scale, or the light id's (`assets/runtime_specs/lights/LightIdSprites.kdl`). Effects (2026-12-31)
  share that index too, from a scene file's `effects` section or `place_effect`: those near the view play as requested
  effects do, again and again (`render::effects::mirror`).

  Left for lights: the server's light byte of an item (`Item.light`), which takes the place of tiledata's quality as
  ClassicUO's `Item.LightID` does, for the items the server phase places. With `enable_static_art_local_lights` on, a
  light placed, moved or removed builds every visible static chunk again (`static_light_signature` hashes the lights'
  places, which the baked glow needs; 42 chunks within 0.28 s in Britain, the longest frame 23.5 ms). On or off, a
  light's change marks its block in the map's change log (`PlacedKind::read_by_block_readers`), which the light
  readers need, so every reader of that log builds the block again, the static chunk, the z-view and the mobiles' ground
  included, though a light has no tiles; lights a server moves or the user drags may want a change channel of their own
  for the objects without tiles, which only the light readers and the local-light signature follow. Lights 31 to 36
  darken in Classic but light in the sprite styles, which have no darkening light texture.

  Left for mobiles: the hue (`MobileAppearance` has none). Nothing bounds the mobiles of a map, as
  `MAX_PLACED_TILES_PER_MAP` bounds the tiles. A mobile's place, move or removal moves the store's revision but marks
  no block in the map's change log (`PlacedKind::read_by_block_readers`), so the static chunks, the static lights and
  light sprites, the z-view and the mobiles' ground and ceiling caches build nothing again for it; the mirror looks
  over the mobiles near the view again at every revision of the store, which server mobiles that walk may want
  cheaper. Of the 64 drawn frames the player's mobile takes its own first, then the mobiles on the land chunks in view,
  nearest the player first, then those of the mirror's margin; the land chunks in view reach a little past the window
  (their edge pad), and with no frustum cull the mobiles there can still take some of the frames and count in the
  crowding warning.

  Left for items: a change assembles every visible static chunk again and uploads the whole list, which frequent changes
  (server packets, drag-and-drop) may need an instance list of their own for; stacked and corpse art; caves that a
  placed roof makes. The Enhanced boundary coverage of ground patches (`apply_boundary_coverage`) reads the map's
  statics alone, so a placed patch's side fades as an open edge even where another placed patch continues it. The draw
  order: a cell has 4 tie ranks per priority z, the tiles past the fourth share the last, the mobiles take the two
  levels above, and more levels do not fit the depth's precision. The 26 animated graphics flagged to play once
  (0x9F42-0xB075, none on the maps) loop.

### Current Renderer Focus: Visual Fidelity

The KR-only artwork fallback and current package handoff are integrated; see
[the source/native acceptance](reviews/2026-11-01-renderer-art-handoff.md).
Static inspection now follows composed material coverage and rendered depth;
see [the visibility-query acceptance](reviews/2026-11-01-visible-static-picking.md).
Terrain cursor/click teleport now intersects admitted displaced terrain and keeps
original signed Z; see [the terrain-query acceptance](reviews/2026-11-01-terrain-cursor.md).
Continue individual geometry, animation and material-parity work.
Older captures apply to their recorded package revisions.

- Validate remaining individual static anchors/new-art scales and effect visibility against matched fixtures. Common legacy pixel/height calibration, the perspective bridge stair/deck tie-bias defect and stale hover quad construction are repaired.
- Validate remaining individual/degenerate sprite windows and anchors against [the descriptor contracts](agent_notes/ec_sprite_descriptor_geometry.md). Required per-owner source scales, positive ordinary world-window edges and matching art/tilemeta rebuilding are implemented; retain the visible legacy-crane and scaled-plant controls.
- Effect reachability is now checked for grunge, KR boundary grime/color wash and projected shadows. Keep remaining source/strength parity distinct from inactive controls; [the effect audit](agent_notes/effect_visibility_validation.md) records normal-layer eligibility and the morning lighting cap's suppressed snow response.
- Validate broader camera/facet/large-art/multi coverage of terrain and static queries. Terrain cursor/teleport follows displaced triangles and original signed Z; static inspection uses shared GPU material coverage and rendered depth, with a stated exact-coincident-opaque tie limit. Use original logical surfaces and movement flags for future walking. See [terrain query contracts](agent_notes/terrain_cursor_surface.md) and [hover geometry contracts](agent_notes/static_hover_geometry.md).
- Settle the translucent triangular artifacts over water with animated MSAA4x (map 0 near 2834,987), not seen again nor cleared since; see [the picking review](reviews/2026-11-01-visible-static-picking.md). One capture with MSAA proven on would do.
- Keep the repaired town and bridge histories as regression controls for equal-priority overlaps: each upright static of a cell and priority z takes a tie level of its own, up to four (`assign_sprite_tie_levels`); the 246 statics of map 1 past the fourth share the last. See [the depth notes](agent_notes/static_depth_ordering.md).
- Legacy Translucent source weights and blended-pass admission are repaired from original executable evidence; the isolated coast mark is verified original artwork. Keep [the matching-pair controls](agent_notes/classic_static_translucency.md); exact 5-bit/gamma composition remains parity work.
- Mandatory-trim art/tilemeta integration and the earlier 20-mask recovery have recorded validation. The subsequent source audit traced package differences to the fp/plain client split; plain Enhanced is canonical. Missing-source aliases now carry the client's `missing.tga`; KR-only art uses the actual Classic/missing-image fallback. The complete Classic atlas and matching current EC set are installed. Keep remaining material/reflection parity separate from this accepted source integration; see [the corrected coverage note](agent_notes/tex_aux_ec_coverage.md).
- Use the focused contracts and acceptance reports linked above. Historical repaired items must reproduce before being reopened.

### Baseline And Instrumentation

- Add cache diagnostics for LRU hit rate, eviction reason, hysteresis counters, and queue backlog depth. The frame-time breakdown, the upload figures, the benchmark scenes and the traces are in (`dynamapper/src/diagnostics.rs`, the performance overlay, [`renderer-profiling`](../skills/renderer-profiling/SKILL.md)).
- The ignored tests that read the installed packages take their folder from two variables. Those of the effects and the
  spells use `UDD_PACKAGE_DIR`, as the other crates and the scripts do; the older ones of dynamapper
  (`rg DYNAMAPPER_TEST_PACKAGES dynamapper/src`) should as well.

### EC Runtime: Open Correctness Gaps

- Surface-like routing is closed: the census of 2026-11-01 found an image for each of the 9222 Enhanced surface-like items, and `ec_land` decides only the 261 water-shader liquid payloads; see [item-water acceptance](reviews/2026-11-01-item-water-materials.md).
- Keep the safe static runtime precedence:
  - a present tileart-owned EC image wins over an `ec_land` match
  - otherwise try Classic art before the terrain-liquid fallback
  - never route normal art through unsafe `selected_texture_id -> canonical_slot_id` shortcuts
- Unread: how the Enhanced Client draws the swamp tiles 0x3241 and 0x3236 on the swamp's land, as at map 4 269,1125 and
  270,1126. There we leave them out since 2026-12-24, as they showed as diamonds
  ([STYLE_RULES](dev_wiki/rendering/STYLE_RULES.md) §1).
- A line one pixel wide, the colour of the sand, shows where an item drawn as water meets water land and the land under
  the item slopes from z -15 to -5: map 0 1445,1791 (item 0x179C) beside 1445,1792 (land 0x00AB), at zoom 1.1247 and in
  all four styles. The free camera from above shows wide strips there. Found 2027-01-01, cause unread.
- The swamp's blend with its bank ends in a step at the cell's border, seen where the bright reflection lies on it
  (fixture `open-swamp-tile-left-out`). Older than the liquids' correction of 2027-01-01, cause unread.
- Preserve the safe `ec_land` runtime rule:
  - direct populated slot wins
  - only then fall back through provenance or canonical mapping
- The bump terrain layer (`UOBumpMapTerrainLayer`, material 8, snow) is drawn whole (2026-11-27): items 0..2 as before, and item 4, the environment map, added over the lit colour at the camera-space reflection coordinates moved by item 3's du/dv, its colour scaled by item 3's luminance (`sample_ec_bump_environment`, `land/sampling.wesl`; stage setup in `docs/client_research/ghidra-terrain-layers/results/uosa_terrain_layers.md`). Both maps are always filtered, as the client filters them (2027-01-01). Item 3 is no longer read as a normal map, and the snow takes the derived bump. Fixture `dagger-isle-snow-environment-map`. Only the materials with both items read them: the CPU sets a flag on their base lookup slot, which the land shader moves into the tile's `terrain_flags` (`TERRAIN_FLAG_BUMP_ENVIRONMENT`, land/land_bindings.wesl), so every other EC land pixel skips the two lookup reads.
  - Open: the reflection coordinates are the water's (`ec_liquid_camera_reflection_uv`, which fades out at high zoom, and `ec_liquid_environment_uv`, the client's since 2027-01-01); where the glints fall on screen is unchecked against an Enhanced capture of known framing; the Kingdom Reborn client's bump layer is untraced; the add sits after the static light decals and before the KR colour wash, steps the client does not have.
  - Open: what the add costs the land pixel shader on land with no snow. The 0.7 to 1.6 % measured 2026-11-28 was taken at 256 VGPRs with spills; since de7539db (2026-12-15) the shader needs 72 VGPRs in Enhanced and 96 in KR-like and UOD-Painterly ([shader_compile_progress.md](agent_notes/shader_compile_progress.md)), so measure it again first. The lever then left is a second land pipeline with the add behind a shader def, drawn only by chunks that a bump-environment material can reach.

### Static Art Pipeline And Residency

- Evaluate ASTC and ETC2 art pages for mobile devices later; see [the format research](agent_notes/uddp_anim_format_requirements.md). RGBA8 and BC7 pages, the O(1) metadata per art id, the alpha and depth passes and the batching by atlas page are in, each package with an atlas of its own page size and format.

### Static Depth, Transparency, And Building Occlusion Follow-Up

- The explicit depth key is in (accepted 2026-11-16): ClassicUO's order from `tile_x`, `tile_y` and `priority_z_units`, written out in `art/depth.wesl` and `static_placement.rs`, the same on the CPU and the GPU. Its small gaps left for the user's review are the Open items of [DEPTH_SCALE_AND_KR_CLIENT.md](dev_wiki/rendering/DEPTH_SCALE_AND_KR_CLIENT.md#open-items).
- Implement timer-based alpha lerp for fade-in and fade-out behavior rather than abrupt opacity changes.
- Player-local building ceiling scan state (`_maxZ`, `_maxGroundZ`): done as the z-view limit below.
- Z-view limit (done as a hard cut; `world/z_view.rs`, view setting `world_rendering.show_only_player_floor`, off by default). It follows ClassicUO's `UpdateMaxDrawZ` (GameSceneDrawingSorting.cs lines 57 to 212) in every style: statics and multi parts at or above `max_z` and roofs while hidden are not emitted (so not picked either), land above `max_ground_z` (set only under land, in a cave) is discarded in the land shader, and the light cover and light sprite scan take `max_z`. KR (UOKR.exe `0x0043c350`) tests the same two cells, then hides whole 20-z layers (`0x0043c950`, `0x0043c5b0`, `0x0043c7d0`): with a ceiling found, every layer above the player's own (`0x0043c9f0`; the ceiling's z is not used; traced 2026-11-14, see the lighting doc). KR-like and UOD-Painterly follow KR's cut with `player_floor_rule = "kr"` (their default; `compute_kr_z_view_cut`): statics and multi parts in a layer above the player's are not emitted, every layer counted from the averaged land z of the player's cell (KR counts each from its own cell's, which drops whole walls where a building stands on uneven land, such as the Britain house at 1409,1596 on map 1 on the river bank; Dynamapper diverges there), so the cut is one `max_z` (`kr_layer_cut_z`); land is never cut by height and is hidden whole while the player is below the land of the player's cell, and the light cover takes the same `max_z`. In a cave every style draws the player's cave whole (0e0839cd, a7de9a29). The Enhanced client's light cull (0x00449f60) reads its own limit at 0x00dba01c, set by 0x0044f090 the ClassicUO way: 0x80 (none); land over the player's cell above player z + 16 sets it to player z + 16; a static there above player z + 14, with none of 0x2020004 and not a Roof unless a Surface, sets it to its z; a Roof above player z + 14 in the next cell, with none of 0x2000204, sets it (through 0x0044eab0); it is then raised to at least player z + 16 (`CLIENT_NIGHT_LIGHTING_AND_SHADOWS.md`, Lights under a roof or a floor). Follow-ups: fade instead of the hard cut (the alpha lerp above); the webmap export always hides the caves; giving it the cave view needs a CLI option and a wait for the caves found in each view (`CaveFinder`).
- Caves drawn over the map (done; `world/caves.rs`, view setting `world_rendering.caves`, "Hidden Until Entered" by default, "Drawn Over the Map" as ReMapRenderer's `RENDER_UNDERGROUND`). A cell is a candidate when its highest floor static (Surface, neither Roof nor Impassable, a Bridge at half height) lies 16 z or more below its own land; the candidates flood through 8-neighbours whose floors are within a walking step (2 z), and a component shows only when one of its cells is a step from the walkable ground of an open neighbour, so basements reached by stairs and sealed floors stay hidden. Map 0 shows 12930 cells: the Minoc mine 470, north of Britain 899, the Britain basements 0, Buccaneer's Den 0 (its tunnels reach the open only by basement stairs, 5 to 7 z apart). Since 2026-12-11 the caves are found from the view outward, not by a scan of the whole map: the candidates in the package chunks under the view are flooded, each component until it closes, every component kept (hidden ones too) until out of view for the idle timeout; the caves in view are the whole-map scan's (an ignored test, `caves_from_the_view_are_the_whole_map_scans`, compares them on the packages). A shown cell's land is drawn at the cave floor, its statics at or above floor + 16 are not drawn, and its statics below, with the buried statics of the cells around (the walls), are lifted toward the camera in depth; lights there take the z-view's cover for a player standing in the cave. Since 2026-12-12 a change of the caves (a component found or dropped, the player's cave found again as the player walks) rebuilds only the static chunks, light blocks, mobiles' ground and land chunks that read the 8x8 blocks it changed (`CavesRes::changed_after`); the player entering or leaving a cave rebuilds them all, as the statics outside it are then drawn as such. Follow-ups: a cave whose only mouth is an item (a ladder, a teleporter) stays hidden; shadows of lifted statics are lifted with them; light sprites are not.
- Validate the result in dense town and building scenes with equal-Z walls, foliage near walls, and terrain-versus-land-static overlap.
- The harness view `mobiles-ter-mur-dragon-behind-tall-building` (EC art in Enhanced, KR-like and UOD-Painterly) draws a 1 to 2 px column at a wall's east edge (x 594 to 595, y 463 to 529 of the capture) one way or the other depending on the captures before it in the same launch. Run alone it always differs from the full-tier baseline (at most 83, 65 and 56 levels), with or without its mobile, and a build from before the placed mobiles (7e2ac01d or older) does the same (2026-12-24). Classic art is not affected. Find what carries over between captures (the order chunks are built in, the EC atlas pages) before trusting that view.

## Next

### Renderer Performance Follow-Up

The GPU profile and the 2026-12-06 night's work are in [gpu_frame_profile.md](agent_notes/gpu_frame_profile.md); its
release before/after table says where each view is CPU- or GPU-bound. Since the CPU pass of 2026-12-15
([fps_and_cpu_targets.md](agent_notes/fps_and_cpu_targets.md#the-cpu-at-the-cap)) zoom 50 is GPU-bound in every
style, so the GPU items below now pay there.

- The frame rate and CPU targets ([fps_and_cpu_targets.md](agent_notes/fps_and_cpu_targets.md), 2026-12-14): time them
  on AC with that note's changes in (orthographic, perspective, fullscreen, the CPU at the 60 fps cap). The CPU at the
  cap is met on AC since 2026-12-15 (2.7-4.2 ms a frame against 4.2, UOD-Painterly in Britain the closest), and so
  are KR-like's Britain in perspective and fullscreen (4.66 and 11.86 ms since 2026-12-16) and, the last,
  UOD-Painterly's (6.29 and 15.85 ms since 2026-12-17). The land's blur,
  off in every shipped preset since 2026-12-16, does nothing over the Classic land source when turned on: only the
  Enhanced and Kingdom Reborn land has the pre-blurred copies.
- CPU, a zoom's material modifications: since the scene frame buffer (2026-12-10,
  [gpu_frame_profile.md](agent_notes/gpu_frame_profile.md#the-scenes-frame-values)), a zoom from 1 to 12 and back
  still modifies the land or the art materials in 6-15 of its 999 frames, all on the first way out. Traced
  ([what still modifies a material](agent_notes/gpu_frame_profile.md#what-still-modifies-a-material)): the art atlases
  and the EC stack cache growing into new images, and the tile atlas's page table as it maps another page, each land
  one copied a frame later into the cave mouth veil's two materials; none is needless. Open, small: the page table in
  a storage buffer written in place would spare the land's. `SceneUniform.camera_position`
  (world/common_bindings.wesl) is read by no shader; the art writes it with its other uniforms.
- CPU, a frame of 60-70 ms every 5 s at zoom 50 (written 2026-12-17, timed 2026-12-20; 26-33 ms remain): the check that keeps
  the land textures in view from idling out (`sys_pin_active_textures`, `render/assets/land.rs`, every
  `IDLE_WORLD_DATA_CHECK_INTERVAL`) read every cell of every map block in view, 48-49 ms on the main thread over
  Trammel (perf, 2026-12-17; in every style, by day and at night). Each loaded block now keeps the distinct lookup rows
  its cells draw (`MapPlane::block_land_rows`), found off the main thread as the block is decoded
  (`chunk_loader::load_sub_batch`, under the row map the load request carries), and the check merges those, a few a
  block instead of its 64 cells; the page switch of a land source change reads them too. The rows carry the generation
  of the row maps (`LandTextureCache::land_rows_generation`), counted up when the route file's land routes change
  (`set_land_routes`: a hot reload, a profile switch): the check reads a block's cells again only for rows of another
  generation, after such a change or from a load answered after it. A block evicted and loaded again comes with its
  new cells' rows, and a loaded block's cells never change (the map packages open once, at startup). A source or
  style switch and the packages change only each row's route, which the check still reads afresh. A block that several
  chunks read is read once: the ring of a chunk is its neighbours' blocks, 3 % more blocks at zoom 50 (scale 32) and
  125 % more at scale 1, and both scales' chunks stand during a zoom's change. The pins, the page rows touched, the
  blocks touched and `visible_hint_count` are those of before (unit test
  `the_view_rows_are_its_cells_rows_kept_with_their_blocks`). Over Trammel at zoom 50 at 1900 x 1000, uncapped, two
  rounds on battery (2026-12-20; a first night's on battery agreed), the longest frame in 16 s, the check's, takes
  26-33 ms instead of 65-71 in the four styles, by day and at night, and the mean frame 0.06-0.19 ms less; a walk at
  zoom 1 takes the same time, its longest frame no longer. The pictures are dev's (152 captures, the quick tier).
  Open: what the check still spends 26-33 ms on (`perf_bursts.py`), and the first check after a whole view loads (a
  teleport, a zoom out to 50). Not taken: a share of the blocks each frame, which would pin a different set from check
  to check.
- CPU, the land's static lights while the player moves
  ([measured 2026-12-10](agent_notes/gpu_frame_profile.md#while-the-player-moves); the index and the tile order done
  2026-12-11, [results](agent_notes/gpu_frame_profile.md#the-light-index-and-the-tile-order)): the body slides
  between cells, so the selection runs every frame of a step. It now scores only the lights of the map cells that can
  beat the 16th, the full sort's choice bit for bit: 14-23 µs a frame in Classic instead of 16-53, and 18-155 µs in
  Enhanced instead of 21-665 (750-27,025 lights at zooms 1-25). The chosen lights are pushed in tile order and written
  only when the uniform's bytes change, so the land's material is modified once every 3-4 steps instead of 2-4 times
  a step. Enhanced at zoom 25 takes 0.45-0.6 ms less a frame (median); the other views are within the launches'
  spread. Open, small, exact, not measured: the static light uniform in a storage buffer written in place (no
  modification at all); each cell's lights sorted by strength, so that a cell's scoring stops at its first light that
  cannot beat the 16th. Not taken: selecting from the player's cell once a step (the nearest cell's lights, not the
  sliding body's).
- CPU, Classic's `light.mul` lights: one entity each, as the client light sprites of the other styles were until
  2026-12-17, when one storage buffer took them over (item 6 of the profile). Over Trammel at zoom 50 a night frame
  still costs 9.6 ms of CPU at the 60 fps cap against 4.4 by day (31.7 and 8.4 million instructions) and takes 11.3 ms
  uncapped against 7.5; in Britain at zoom 1 it runs 3.8 million instructions against 2.9. The same buffer could hold
  them: they add up instead of blending, and each pair of light and hue is a texture of its own size, which one array
  would have to hold.
- GPU, KR-like: the client filter's mip box still costs about 1.1 ms of GPU at zoom 4.9 (item 4 of the profile),
  where the art spans 2.5 texels a pixel and more. No exact form was cheaper, and the separable 3 x 3 window changed
  28 % of that view and was slower.
- GPU, parked by the user (2026-12-06): KR-like's transparent pass rejected by depth (hidden-pixel option 4, branch
  `parked/hp-art-depth-from-vertex`), held on its exact ties. Its first half, the art's depth from the vertex under an
  early depth test, is in since 2026-12-17
  ([gpu_frame_profile.md](agent_notes/gpu_frame_profile.md#the-arts-early-depth-test)); what stays parked is the strict
  test, which would reject a card's own opaque texels too.
  - Broken down 2026-12-10 ([gpu_frame_profile.md](agent_notes/gpu_frame_profile.md), item 4, "The pass at zooms
    4.9 to 19"): at zoom 12 the pass's 4.9 ms are the art's fragments (3.0, 2.2 of them before the alpha test) and the
    KR client shadows (1.3); the client filter's loads are 1.9 ms of it. Exact early tests per fragment (the art's
    alpha from hardware taps, the item surfaces' and item water's alpha before the art's filter) measured 0.1-0.8 ms
    slower: a wave holds fragments of many cards. The depth from the vertex, above, was the lever left for both; these
    zooms are not timed again since.
  - Not taken: the KR client shadow's alpha through the hardware's bilinear taps, 0.16-0.19 ms less at zooms 12 and
    19 (one launch), within a level; it needs a linear sampler for the art atlases.
- GPU, UOD-Painterly's land ([gpu_frame_profile.md](agent_notes/gpu_frame_profile.md#uod-painterlys-land)): the
  colour wash's, mottle's and light decals' per-fragment work made once before the passes was tried 2026-12-15:
  UOD-Painterly 2.5 % faster, KR-like 7-10 % and Enhanced 5 % slower (a wave less each); not taken. The light decals' is
  since 2026-12-16, with the registers lowered; the wash's two noises are more values than KR-like has registers left
  ([one](agent_notes/shader_compile_progress.md#the-land-pipelines-registers-again)). Parked: the land tile's fields packed (branch `parked/land-tile-packing`), exact but Enhanced about 1 % slower, for
  1 register after the blur groups.
- Land pipelines per render style ([shader_compile_progress.md](agent_notes/shader_compile_progress.md#implemented)),
  left out: the cave mouth veil's blended land pipelines and the debug override's keys still compile when first drawn;
  only the first view found drawing the land gets the other styles' pipelines ahead; and a pipeline queued while one
  of them compiles waits for it. Bevy has no call to compile a material key, so the precompile repeats
  `specialize_material_meshes`'s mesh key (`land_mesh_key`) and stops with a warning if a Bevy update changes it.
- GPU, the coarse land meshes' full-detail point (land/main.wesl `land_full_detail_point`, 2e02fd30, the shore seam's
  fix): every fragment of a mesh coarser than one cell a quad, all of them from zoom 10, finds its point on its line of
  sight, then the full-detail triangle its pixel lies on (`land_full_detail_pixel_point`). Since the atlas page walk
  shifts (atlas.wesl atlas_tile_texel, 2026-12-09) the two cost 0.41, 0.73 and 0.36 ms of GPU in Classic at zooms
  4.9, 12 and 25 and 0.8 at zoom 50, 9-13 % of its GPU, and 0.46 and 0.45 ms in Enhanced at zooms 4.9 and 25 (the
  `noseam` probe, inexact, 1 run; `gp_measure.py`; Enhanced's zoom 12 varies by 0.4 ms, KR-like's and
  UOD-Painterly's by 0.3-0.7). Measured 2026-12-08/09:
  - The pixel's triangle takes no registers (the land pipelines' VGPRs and waves are the same without it) and 1,170
    instructions. It costs the work it runs: its band test passes in 40 % of the waves at zoom 4.9 and in nearly all
    at 12 and 25, where pixel centres lie exactly on the triangles' edges, ties no narrower band leaves out; every
    such wave then projects the triangle's corners, and reads the plane across in 3, 89 and 33 % of the waves at
    zooms 4.9, 12 and 25. It costs 0.13, 0.33 and 0.08 ms in Classic at those zooms (`nopixel`, inexact).
  - The search's reaches and walk past its plane steps run in 8-19 % of the waves; without them it costs 0.04-0.11
    ms less in Classic at zooms 4.9-25 and 0.11-0.25 in Enhanced (`nowalk`, inexact).
  - Parked (branch `parked/land-seam-read-reuse`), pixel-identical within the runs' noise (the regression harness,
    4 styles): the pixel's triangle takes its corners' z from the search where the search read that triangle last,
    and both read the cells near the fragment's from one page walk (atlas.wesl `AtlasAnchor`). 0.03-0.09 ms off
    Classic at zooms 4.9-25 (3 runs), within Enhanced's and UOD-Painterly's variation, KR-like's zoom 12 0.6 ms
    slower in both runs; 60 more lines.
  - Not built, option B, a min/max z per block beside the atlas read once a vertex: a bound on the search can save at
    most the reaches' and walk's cost above, and level ground cannot skip the pixel's triangle. Skipping it on level
    triangles (the `levelskip` probe) changed 0.01-5 % of the pixels in every style at zooms 4-25: the cell a pixel
    on a level edge takes shows, most in Classic's sea at zoom 4.
  - Parked (branch `parked/land-level-quad-skip`): the coarse quads up to 4 cells a side whose heights are all one
    skip the search, their vertices reading the (side + 1)² heights and passing the level on flat. Exact, but it saved
    nothing measurable at zoom 4.9 or 12, cost 0.03 ms at zoom 4.9 and 0.7 ms in KR-like at zoom 12, and with the
    8-cell quads (zoom 20-35, 81 reads a vertex) another 0.18 ms in Classic at zoom 25: level ground's search returns
    at its first read. Should zoom 50 become GPU-bound and a level quad come to skip more than that read, its 16- and
    32-cell quads could take their level from a flag texture: an R8Uint per atlas page, a texel per 2 x 2 cells, the
    AND of each cell's "four corners at one height" bit, mipped for 4- to 32-cell blocks and made on the CPU from the
    atlas's mirror when a page is written (`enqueue_rg16u_block`); one read a vertex at any quad size.
  - Not changed, the full-detail mesh at more zooms: with every land mesh below zoom 20 one cell a quad (a local hack
    of the meshes' steps; moving the first coarse zoom to 6, 8 or 12 would cost what it cost at that zoom), the GPU
    took 0.22, 0.89, 1.74 and 6.1 ms more in Classic at zooms 4.9, 6, 8 and 12 (2 runs, 0.07 apart at most), 0.5,
    1.8, 4.3 and 16 in Enhanced, 0.7, 1.9, 4.7 and 18 in KR-like and 1.9, 4, 9.3 and 26 in UOD-Painterly (1 run
    each), for 1.5 to 2.5 times the land's vertices: the coarse meshes cost less, their point and pixel's triangle
    included. It also changes 0.5-29 % of the pixels at zooms 4-18 in every style, by up to 198 levels, most in the
    texel pattern of the sea and the grass (the regression harness).
- GPU, the land shaders' other page walks: a land fragment walks the atlas page table for every tile it reads (about 80
  call sites in the land shaders, the normals' and transitions' neighbours most), each a page table load before the
  texel's. The walk's divisions alone cost 0.2-2.9 ms (now shifts). Since 2026-12-09 the normals', the clients'
  per-vertex grey's, the KR relief's and the vertex's corner flags' and depth bound's neighbours share one walk a
  block when it lies in one page (atlas.wesl `atlas_block_texel`). Left, not measured: the EC transitions' eight
  neighbours (`ec_transition_boundary_weight`, `blend_ec_terrain_transitions`) and the uncached stack's 16 cells
  (coverage.wesl), all through `atlas_read_meta`, which would take the texel in a split like `atlas_texel_z`;
  `land_cell_is_flat`'s three; and the seam search's (`parked/land-seam-read-reuse`).
- GPU, the EC land's stack cache after its packed pages (2026-12-09,
  [gpu_frame_profile.md](agent_notes/gpu_frame_profile.md#packed-pages)): it holds every chunk a 1900 x 1000 view
  shows out to zoom 20 (969 chunks, 64 MiB at zoom 19), and zooms 12 and 19 take 7.9-13.6 ms less GPU in the EC
  styles. Left:
  - The main thread's frame while a view fills takes 103-206 µs of `sys_prepare` at zooms 12 and 19
    ([ec_terrain_stack_cache.md](agent_notes/ec_terrain_stack_cache.md#measured)): a written block or an atlas change
    starts a pass over the view's chunks, a fingerprint of up to 36 block hashes for each one not baked. A pass over
    only the chunks whose halo a written block completes would follow the changes instead. The land's writes hash each
    block they hold for the first time or change (`TileAtlas::mark_written`), not timed apart.
  - At 3840 x 2160 and zoom 20 the view wants 3,968 chunks, up to about 4,120 pages in the densest places, against
    the default budget's 4,096: the last chunks of the ring, off screen, overflow; zoom 19 fits (3,597 chunks, at most
    about 3,730 pages). Estimated from `desired_chunks` and the pages a chunk takes at 1900 x 1000
    ([ec_terrain_stack_cache.md](agent_notes/ec_terrain_stack_cache.md#budget-growth-and-shrink)), not run at 4K.
- The ground statics' sea (art/ground.wesl) projects GROUND_ART_Y_BIAS above its height (static_placement.rs, a
  comment from rasterized depth; its depth is now its cell's): where its edge lies on the land's, over a seabed, the
  seabed's sand shows in a line a pixel wide along it, in the open sea at every zoom (1670,2047 at
  zoom 4.5; the zoom-4 bay fixture's line at about (827,160), the zoom-18 one's speck at about (540,740)). Projected at `base_world_y` the line goes, but other
  lines come at zoom 3.9 (1572,1867): the two pipelines' rounded corners seem to differ there by a subpixel.

### UDDP, UDDF, Streaming, And Upload Scheduling

- Keep UDDF as the single-object wrapper for standalone resources and tooling.
- Preserve the planned `u16` compression header layout:
  - bits `0..3`: base compression type
  - bits `4..6`: custom compression type
  - bits `7..15`: content type id
- Evaluate per-content dictionaries for small payload classes where measurements justify them; map chunks use plain Zstd after comparison.
- Implement fallback decode paths per content type.
- Keep predictive prefetch rings optional until telemetry proves they improve real movement behavior.
- Keep live editing persistence and delta-merging deferred until editor and gameplay ownership is explicit.
- The land page atlas (`render/assets/land/page_atlas.rs`, 2026-12-11) never shrinks: it grows, at least doubling,
  and the idle eviction gives its layers back for other pages but keeps them, so it stays the size of the widest view
  since launch. Under Enhanced the first zoom 12 view (Britain, 23 of 35 pages) grows it to every page, 35 MiB as
  before; Classic stopped at 16 of 27 layers, 64 MiB instead of 108 ([map_switch.md](agent_notes/map_switch.md)). A
  shrink would rebuild the image with the resident pages, the copy and material rebind a growth costs; a growth to the
  pages wanted plus a margin, rather than doubling, would keep Enhanced below its whole package at more rebuilds.
- The land atlas pages of the water rows stay resident (10 of Enhanced's 35, none of Classic's): the liquid statics
  read them wherever they lie, and no statics build asks for its pages. Asking from those builds, as the land chunks
  do, would free those the view does not draw (at most 10 MiB): 10 of the 23 pages resident at Britain's zoom 12
  under Enhanced are water pages, and 23 outgrow the 20 layers of the startup view.
- An atlas page that cannot be read, of the art or of the land page atlas, is logged once and its layer gets a blank
  page: what it holds draws transparent. A visible placeholder would show it.
- The regression harness's live mode still groups its captures per map, one launch each; a launch could now teleport
  across maps, at the cost of comparing switched captures with labels recorded from launches on each map.
- Keep any EC extra-pass exploration behind explicit feature gates and diagnostics.
- A risk-guided BC7 pack encode (the user, 2026-11-28): spend more search on the blocks most likely to lose quality,
  as the 4x4 blocks across the Enhanced hooves' change from orange to grey that SPAN 2x shows washed
  ([mobile_animation_motion.md](agent_notes/mobile_animation_motion.md), "Pale patches on the hooves at SPAN 2x").
  Measured on 2026-11-28 and set aside: the mobile animation packers now encode at Fast (`--bc7-quality`), which
  takes most of the washed blocks. Two refinements were tried:
  - UltraFast, then Fast on the worst blocks, only matched VeryFast.
  - Fast, then Slow on the blocks flagged before or after the base encode (colours off one line, or the base's
    error above a threshold), takes at most 0.04 (4 %) off Fast's error under SPAN alone. The run-time encode's
    noise hides that gain, and it costs 2.4-6 times Fast's GPU time per page (mobile_animation_motion.md, "A
    risk-guided refinement on a Fast base").

  Reopen it only with a measure that separates the variants from that noise. If it is ever adopted, the converter
  GUI's Quick Convert defaults to it (the user, 2026-11-28).

### EC Effects: Manual Checks

The packer, the reader, the simulator and the inspector's preview are done, and Dynamapper draws the effects of items
and requested ones (see "Later"). These need a person at the GUI or in a running client:

- Open an `effects_ec.uddp` in `uddp-inspector-gui` (Effects view) and check the overview, tables, texture
  view and preview on screen; nothing has been looked at outside headless tests.
- Try the inspector Effects tab "Export glTF..." buttons (NIF editor and preview panel) and open the
  results in Blender.
- Check the "Known differences from the client" in `lib/ec-effects/particle-sim/README.md` against the real client
  (in-game look or a frame capture, e.g. RenderDoc under Wine). Most valuable first:
  - the pale halo on low-luminance edges of hued effects;
  - the effects whose unlit parts draw black (E_A_D materials without emissive or glow);
  - draw order where blended effects overlap (back-to-front by bound centre, unstable in the client).

### Camera Modes, Water, And Terrain Switching

- Keep camera projection concerns in camera setup rather than content data.
- The switches between the orthographic, perspective and free cameras and for the terrain transitions are in; water has
  only an animation toggle, its look follows the style.
- Preserve the mandatory water pass ordering:
  - opaque terrain with water fragments excluded
  - submerged art and mobiles
  - transparent water final pass
- Keep classic water as the baseline mode and treat enhanced procedural water as benchmark-first.
- The free orthographic camera, which can turn and climb, keeps the follow view's depth range, so it can cut off land. The
  follow view's range fits the view since 2026-12-17 (`orthographic_depth_range`, `render/view/camera.rs`;
  [wide_z_range_cost.md](agent_notes/wide_z_range_cost.md#the-orthographic-range-at-zoom-50-in-tall-windows)).

### Classic Equipment And Mount Animation Sources

- Build the custom body and wear table with the animation format, and carry item-to-wearer rows (tileart filters, `Equipconv.def`, the table) in both
  animation packages. The design is in `docs/agent_notes/uddp_anim_format_requirements.md`, section 8.
- Carry the tile-to-appearance data and `IsMountBody`'s list in the Classic animation package, and add a reader call that
  takes the object drawn as well as the requested id. Traced in
  `docs/client_research/ghidra-classic-frames/results/uop_reachability.md`. Do it with the animation format
  change, before the renderer draws Classic equipment.

### Static Light Source Follow-Up

- Keep using item metadata as the source of truth:
  - `flags & 0x00800000` marks light-source statics
  - `quality` selects the world light id
  - placed static hue can tint the light mask through the configured hue source
- Replace fixed warm local-light response with sampled or projected light color where practical.
- Improve land response beyond the one list of 16 lights, the ones that score best around the player: lists per tile or
  chunk. It shows in Classic and UOD-Painterly, whose land takes the lights' colour; the glow itself covers every light.
- Improve art response beyond per-instance accumulated intensity by considering projected mask coverage or screen-space/local UV coverage.
- Validate against torch, window, brazier, and spell-light scenes in day, night, and cave presets.

### KR-Style Visual Enhancement Effects

- Add height-aware contact darkening for terrain, statics, tree bases, cliffs, walls, and art feet.
- Strengthen directional slope shading for land while keeping broad painterly roll-off instead of sharp modern normal-map lighting.
- Add material-specific wet and highlight response for water, lava, swamp, ice, and snow; avoid global shine on ordinary terrain.
- Continue transition dirt/grime accumulation near material boundaries: first KR pass darkens texture-payload boundaries through `enable_kr_transition_grime` and `kr_transition_grime_strength`; remaining work is metadata-backed material-family tuning for grass-to-road, snow-to-rock, cliff-to-ground, and plaza edges.
- Improve sprite grounding with soft contact shadows under statics and mobiles plus subtle side darkening for tall art.
- Continue soft local color and broad KR color-wash influence on nearby art and land: first shader pass adds bounded low-frequency warm/cool wash through `enable_kr_color_wash`, `kr_color_wash_strength`, and `kr_color_wash_scale`; remaining work is screenshot tuning and real additive dynamic light decals.
- Add restrained elevation or distance atmosphere for large terrain views without obscuring tile readability.
- Add material-class micro-contrast controls so grass, rock, snow, roads, and liquid surfaces can separate without one global sharpening curve.
- Extend the derived bump's orientation/filtering validation across materials. No land material ships a normal map: the snow's item 3 is the bump layer's du/dv (2026-11-27), common dry grass/rock/road materials supply none, and original liquid bump composition has a separate path. Seventeen false fourth-artwork normal bindings are repaired. Morning lighting caps can suppress real snow response; retain the lower-energy control in the effect audit before changing strengths.
- Continue material-family wet response beyond generic specular: first shader pass separates water, lava-like liquid, swamp-like liquid, and ice/snow-like grazing highlights; remaining work is visual validation and metadata-backed material-family classification.
- Continue light-color provenance for static lights: first pass feeds ClassicUO light-shader colors into land/art local response, with warm fallback; remaining work is package-hue and sampled-mask color provenance.
- Continue terrain shadow/compression for vertical cliffs and high banks: first KR pass darkens steep neighbor-height transitions through `kr_land_relief_shadow_strength`; remaining work is screenshot validation and metadata-aware cliff family tuning.
- Continue roof/tree/large-static side falloff: first KR shader pass adds subtle one-sided depth tint for foliage, roofs, and tall non-ground statics; remaining work is screenshot validation and family-specific tuning.
- Continue projected art shadows: first pass renders opt-in projected shadows for tall sprite statics; second pass samples softened sprite atlas alpha so trees, walls, and large statics cast silhouette-like shadows. Remaining work is screenshot validation, draw ordering review, and material/depth-family tuning.
- Texture-backed grunge: the generated repeatable texture is a fallback; the KR client's own grunge on statics (its `01000045` texture, mapped as the client does) is the separate Client Grunge setting.
- Keep these effects modular and independently tunable in shader settings; each effect must be disableable for regression comparison.
- Preserve original UO/KR stylistic intent: no heavy bloom, screen-space outlines, modern PBR material treatment, or procedural noise pasted uniformly over every surface.

## Later

### Effects, Sound

- Particle effects: with "Show Effects As" on "Particle Effects" or "Both" (the default is "Animation Frames") the map
  statics and placed items play the Enhanced Client's, and so do requested effects and spells
  ([Particle effects](dev_wiki/rendering/PARTICLE_EFFECTS.md)). Open:
  - the effects of mobiles and their equipment are not drawn;
  - the CPU takes more than its target: 0.5 to 0.8 ms a frame at zoom 1 against 0.3, and 1.6 ms at zoom 5 against 1.0,
    on the laptop at 2.0 GHz. Sprites that the GPU expands from one record each, or 4 simulations for each effect in
    place of 8, would take off a part; both have a price, which the page names. The GPU meets its targets.
- Spells that play the effect named after them although it sits badly (`runtime_specs/effects/Spells.kdl`): Evil Omen
  (105) ends in a hard white disc, which is what the client's file makes; the cloud of Dispel (41), which Dispel Field
  (34) plays too, begins below the feet; Summon Fiend (608) and Dryad Allure (612) play around them.
- Pack `effects_ec.uddp` again (`udd-cli pack pack-ec-effects`) where the installed one is older than 2026-12-31. In the
  older one, 173 of the 239 textures have texels that should be clear and are not, so swamp ripples (item 12819), lava
  bubbles (item 6773) and the flying pieces of some requested effects show squares around them. The edges of fires and
  spells change by a few levels with it, so record the `effects-*` baselines of the visual harness again.
- Sound and music: the clients' formats and playback rules are documented
  ([ec_audio_formats.md](agent_notes/ec_audio_formats.md)); the app has no audio at all.

### Terrain Architecture Beyond Current EC Work

- Keep the current threshold-based terrain scale and mesh path explicitly documented as transitional.
- Design the clipmap land path as nested GPU land rings around the camera, with clear rules for ring size, update cadence, and metadata residency.
- Replace discrete zoom mesh swapping with GPU clipmap rings.
- Implement snapped world-space sampling in the vertex stage.
- Use continuous LOD so zoom no longer depends on hard render-threshold swaps.
- Add live-edit compatible terrain invalidation and update rules for the chosen clipmap path.
- Preserve deterministic export compatibility while advanced rendering modes evolve.

### Terrain Blending And Water Modes

- Validate and complete Classic fidelity for manually placed terrain-like static transition art. Classic and Enhanced share the same map tiles, even though their storage differs.
- Built floors drawn over the land keep their own art source. Cobblestones, pavers, marble, flagstones, bricks, tiles and cave floor (NoShoot items whose texture is also a land terrain texture) do not take the land's style the way the statics that continue the land do (f6b7b590, `static_continues_land` in `art/statics_collect.rs`). Held back because:
  - they are mostly building, castle and dungeon floors: only 0 to 4% of their placements sit at their cell's land z on land of the same texture (cobblestones 151 of 44,310);
  - of the open cobblestones at land z, about 17% (7,618 placements) do not match the land under them, so a per-placement rule could switch tiles meant as built floors;
  - the user asked not to apply the land-style rule blindly to tiles used both as floors and as land continuation.

  To evaluate later: a per-placement rule (open sky, at land z, on land of the same texture), validated with captures.
- Dynamic terrain texture blending at transitions has its switches (`cc_terrain_transitions`, `ec_terrain_transitions`). It can reduce reliance on manually placed transition art.
- Keep source logical tile ids immutable in both modes.
- Treat stochastic or noise seam refinement as optional after the base auto-blend path works.
- Keep depth-aware tinting for enhanced water bounded and benchmark-first.

### Mobiles, Animation, Hues, And Paperdoll

- Bodies are in (`mobile_anim_cc.uddp`, `mobile_anim_ec.uddp`, streamed with eviction); people have no clothes, hair,
  weapons or hue, and creatures no hue (`hue_id` is always 0). The data is under "Classic Equipment And Mount Animation
  Sources".
- Keep hue as a runtime parameter applied in the fragment shader rather than duplicating atlases per hue, with a mask for
  the tintable pixels.
- An Enhanced sprite's hue mask is read at the pixel alone, one texel or a bilinear tap (`apply_ec_sprite_hue`,
  art/hue.wesl), while the colour it dyes may be the mean of a box or of an art level's texel: there a border of hued
  and unhued art is dyed as one colour, where Classic art averages its texels as hued
  ([STYLE_RULES](dev_wiki/rendering/STYLE_RULES.md), "Geometry"). Read in the code on 2026-12-23, not looked for in a
  picture.
- Choose between multi-quad layered composition and single-quad fragment compositing by measurement.
- All mobiles share 64 instances (`MAX_MOBILE_INSTANCES`, mobiles/draw.rs), the player's first, then the nearest on the
  land in view, and what is past them is left out with a warning: 32 riders today, fewer with equipment.
- Only map statics can be picked: mobiles cannot.
- Preserve deterministic layering for mount, body, equipment, hair, and overlays.
- Player creature behaviour the clients have and we lack (not urgent; proposals of 2026-11-23, suggested order as
  listed, multis independent):
  - War mode (about 2 to 3 days): a setting, a key and a socket command switch the player to the combat stance.
    Classic MUL people stand with 7 and walk with 15 (run unchanged); UOP and Enhanced bodies take their war group;
    mounted bodies are unchanged. Armed walk and run (1, 3) wait for equipment layers; Enhanced's stance-change
    action (group 1, 28) waits for confirmation. Adds the Classic war walk stride (counted at 0.68 tiles, check
    with `strides inspect --strip`).
  - Idle fidgets (about 3.5 to 4.5 days): a standing, unridden player in peace plays a fidget action once, then
    stands again; a step cancels it. Timing per ClassicUO (30 to 60 s) for MUL bodies, the official Classic rule
    (`CMobile_TryIdleFidget`: after 15 s, a roll per 75 ms tick) for UOP and Enhanced bodies; trace the Enhanced
    client's own trigger first. Needs the typed type-5 action lists in the animation packages (a format bump and a
    repack, shared with the seats) and a play-once clip mode that RIFE in-betweens respect.
  - Enhanced seats (about 4 to 5.5 days): a player standing still on a chair or bench with tileart sitting data
    sits: seated group 6, the facing snapped to the chair's mask, the layers moved by the seat offsets, no ground
    strips; then the chair back drawn over the sitter for north and west chairs. Trace in UOSA what sets the seated
    state and where the chair back splits first.
- Mobile sharpening defaults: the strength now comes per body from `runtime_specs/mobiles/Sharpening.kdl` (by
  package, size class and body, 2026-11-26), and each style's `mobile_sharpening` (Shading Controls' Mobile Sharpening
  Scale) multiplies it, shipping at 1; [motion note](agent_notes/mobile_animation_motion.md#per-body-strength-and-edge-options-sharpeningkdl-2026-11-26).
  Open: confirm the file's starting values on more bodies and in play (the comparison clips kept them). The Enhanced
  package ships `outline=1.0` (the user's pick, 2026-11-26), about +0.1 to +0.2 ms for a daemon since its taps are
  gathers. Baking the outline into the package at pack time was measured and not shipped
  ([note](agent_notes/mobile_animation_motion.md#the-outlines-cost-and-a-baked-outline-2026-11-26)): it would need a
  package flag so the renderer skips its own outline (a format change, the user's call). Under SPAN 2x the run-time
  line is one texel of the 2x frame, half as wide as at 1x; `mobile_outline_width = "follows_upscale"` draws it two
  texels wide, as at 1x ([note](agent_notes/mobile_animation_motion.md#the-outline-on-upscaled-frames-2026-11-27)).
  Open: the user's pick from the clips; the default (`one_texel`) is one line of settings/world_rendering.toml.
- Light-source items glow on the Classic paperdoll and the old-style gump paperdoll (the user liked the idea,
  2026-11-06). The Enhanced client's own paperdoll (`Paperdoll.uop`) already has the halo painted into lit items'
  frames (lit lantern 0xA15: a 375x306 frame, mostly partly transparent), so it needs nothing. An item
  with tiledata's light-source flag (0x00800000) stores its light id in the quality byte; draw that light's texture from
  `world_lights.uddp` over the worn item, as a translucent layer that shows on any window background, with one strength
  setting in the app and no per-item numbers. Open: where on the item the light sits (the centre of its drawn area, or
  its brightest part). The lit lanterns use gump 50500 and the unlit ones 50503; the coloured lanterns 0x40FE..0x4101
  are light sources but use the unlit gump 50503, so the light would make them glow too. The only paperdoll gumps with a glow painted in, 50322
  and 60322, are used by no human item, and the client draws that glow as an opaque dark disc; on gargoyles the
  Classic rule gives them to the lanterns 2584 and 2594 (their tileart appearance 322, [cc_tileart
  study](client_research/ghidra-cc-tileart/results/cc_tileart.md#31-paperdoll-and-equipment-gumps)).
- Classic gump paperdoll, after the Classic client's rule (2026-11-27,
  [cc_tileart study](client_research/ghidra-cc-tileart/results/cc_tileart.md#6-consequences-for-the-converter)).
  Open: `0x00515df0` in `DrawPaperdollGumpLayers` is unread; a `gump.def` row of several targets gives the first,
  where the client picks one at random.
- Enhanced gump paperdoll, numbered after the Enhanced client's rule (2026-11-28: props2 Paperdoll, else props2
  Appearance, else the item's own id; [ec paperdoll gump
  study](client_research/ghidra-ec-paperdoll-gump/results/uosa_paperdoll_gump.md#6-against-dynamappers-enhanced-gump-paperdoll)).
  The gumps are the same on the shipped data. Kept different from the client by choice (the user, 2026-11-28), where
  the client draws worse paperdolls than the data allows; the study's section 6 records each difference:
  - It leaves out 45 items (EC fp 57) whose appearance record is missing.
  - It hues every worn item fully: no appearance record carries the flags2 partial-hue bit.
  - It crops the gargish two-handers to the 260x237 body gump.
  - It draws its own hard-coded order (torso under legs, boots over legs, rings over arms) and takes nothing off,
    where we draw `WearableRules.kdl` with the dress take-off decisions.
  - It takes the body gump from a body table, not the dialog.
  - It never reads the profile offsets (fixed 50,000 / 60,000, the same values). Dropping them from
    `PaperdollProfiles.kdl` is a schema change.

### Export And Tooling

- Finish remaining export acceptance and portability work (approved 2026-11-01: WebP method 4 q85 sharp YUV only; offscreen export mode after a control-channel pilot; Britannia first; 512 px tiles; Leaflet 1.9.4 vendored; z = 0 readout; sRGB box downsampling). [Web map export proposal](agent_notes/proposals/2026-11-01-web-map-export.md#decisions-2026-11-01).
  - Broader visual acceptance of the Classic Britannia export. See [export acceptance and remaining limits](reviews/2026-11-01-webmap-export-renderer.md).
  - Enhanced and KR exports (user decision 2026-11-02, renderer phase, after the format work): the export job can select the preset, with a choice between water reflections at a fixed reflection point and reflections off. Today a job has two fixed looks, the Classic preset for Classic art and UOD-Painterly's for Enhanced art, both in the afternoon; neither Enhanced nor KR-like can be chosen, and reflections differ between overlapping frames because they follow the camera.

## Validation

- Check remaining coverage for metadata packing, isometric depth ordering, subtile precision, and hue lookup; add behavioral regression tests where gaps remain.

### Screenshot-Family Regression Buckets

- Build fixture families instead of validating only isolated ids.
- Keep at least these families covered:
  - marble floors
  - cave floors
  - marsh water
  - lava
  - blood stains
  - waterfall or snow scenes
  - roads and plazas
  - grass-to-sand transitions
- Combine structural tests and screenshot-family checks; do not rely on only one of them.

### Acceptance Gates

- Static art in military mode uses one shared material path and shows no visible sorting artifacts on masked sprites in the baseline map.
- Equal-Z walls, roof edges, and terrain-versus-land-backed statics remain stable after the explicit depth-key migration.
- No main-thread stalls during normal camera motion.
- Upload bursts remain bounded under stress camera sweeps.
- No zoom-threshold redraw hitches once the clipmap path replaces the transitional mesh swap path.
- Terrain metadata VRAM optimization must not lose height precision or tile-id precision.
- Military mode maintains the target performance profile on the benchmark scene.
- Perspective and advanced modes remain deterministic under runtime switching.
- Multiple hue variants share the same base atlas allocation.

## Known Open Constraints And Rules

- `tileart.uop` ownership remains authoritative for art-owned wet and liquid entries even when support inputs come from `TerrainTexture.uop` or `EffectTexture.uop`.
- `TerrainDefinition.uop` ownership remains authoritative for land materials.
- `Texture.uop` is a mixed pool; package origin alone is not sufficient classification.
- `ec_land` and `ec_art` may legitimately duplicate the same source image when semantics differ.
- `tex_art_ec` must keep `TileType::Solid` admission; only the old liquid blanket exclusion was wrong.
- Surface-like statics need dedicated runtime handling and must not be forced through ordinary billboard-art assumptions.
- Shader specialization is benchmark-first, not architecture-first.
- Water pass ordering correctness has priority over cosmetic enhanced-water work.

## Risks And Mitigations

- Risk: over-fragmented atlas allocation under long sessions.
  - Mitigation: periodic defrag or copy planning plus migration-map updates.
- Risk: too many small `queue.write_texture` calls.
  - Mitigation: per-frame upload queue coalescing and hard caps.
- Risk: over-specialized compression policy complexity.
  - Mitigation: keep the policy table centralized by content id.

## Deferred

- Terrain metadata VRAM optimization (indexed metadata atlases, per-page palettes in a GPU-readable buffer, shader indirection, converter-generated palettes), deferred to the renderer performance work (the user, 2026-11-01). The `Rg16Uint` atlas is 4 B per tile, 16 MiB per 2048² page, 128 MiB for Britannia (8 pages). On `map0` a page holds 318..859 tile ids and 1,817..21,143 (id, Z) pairs (the whole map 1,496 ids, 38,770 pairs); a 32x32 chunk at most 117 ids, an 8x8 block at most 41. So an 8-bit per-page id index does not fit, Z needs its own 8 bits, and the smallest lossless layout is 2 B per tile: -64 MiB for Britannia, for an indirection on the land shader's 63 metadata reads. The converter side is about a day and not needed until the runtime part is chosen. Keep it lossless (see Validation). [Proposal (c)](agent_notes/proposals/2026-11-01-data-track-open-items.md).
- Full lighting-model parity with original client time-of-day rules.
- Networking protocol integration.
- The wide z protocol extension for SphereServer ([spec](protocol/wide_z_extension.md)): keep the design and its open questions (subcommand number, sphere.ini and per-map flag names, vanilla clients on wide maps, probing versus a per-shard setting, bounds in the ACCEPT, widening 0xF4 and 0x38, the custom map source Sphere reads, patching ClassicUO) and the unverified points (RunUO-family servers disconnecting on an early 0xBF, OSI clients' handling); implement nothing yet, on either side (the user, 2026-11-28).
- Editor UX for live map sculpting and tile painting.
- A sidecar for the Kingdom Reborn materials and subtypes that `uocf-cli facet convert` loses going KR → Classic (squares whose pair is not the shipped land map's for their Classic id; facet0 9,608, facet1 10,013, facet2 7, facet3 2,665, facet4 1,065), so a KR → Classic → KR round trip is exact; until then the conversion needs `--allow-lossy` (the user, 2026-11-01).
- Classic map editing in dynamapper (option C of the [map writers proposal](agent_notes/proposals/2026-11-01-classic-map-writers.md)): the writers, dif baking and `uocf-cli facet convert` are done (option B); the editor path (`.uddp` → Classic export or `MapPlane` dirty blocks) is still to decide.

## Suggested Execution Order

1. Run the packages of the first release (2026-12-20) on a Mac and on Windows with DX12.
2. Multis, then dynamic items, which build on each other.
3. The startup panics and the settings and tool defects of the audit, in small validated slices alongside.
4. Visual fidelity checks and the EC material cleanup above; regression coverage and export acceptance.
5. Deferred and longer-term work as priorities and dependencies allow.
