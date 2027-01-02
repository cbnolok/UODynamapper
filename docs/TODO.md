# UODynamapper TODO

The single list of what is left to do: open defects, planned work, and the user's decisions that bind it. Landed work is
not here: what was done and why stands in the notes ([index](agent_notes/README.md)) and in git. An item says in a few
lines what, why and where to look; its history goes into the note of its subject. Paths are under `dynamapper/src/`
unless they start at the repository's root. Questions waiting for the user's decision are gathered in
[OPEN_POINTS.md](OPEN_POINTS.md).

- `Now`: active or near-term work, which sets the order.
- `Next`: follow-up that needs `Now` stable first.
- `Later`: planned, not the best use of time today.
- `Validation`: what keeps the renderer from drifting.
- `Deferred`: tracked, off the path on purpose.

## Targets, Constraints And Decisions

Targets:

- 400+ FPS in the military orthographic view.
- 144+ FPS at least with perspective and the advanced features.
- 60+ FPS fullscreen on integrated GPUs, in every preset. Met by day at zoom 1 since 2026-12-17
  ([fps_and_cpu_targets.md](agent_notes/fps_and_cpu_targets.md)); not timed at that size at night or zoomed out.
- Little CPU at the 60 fps cap, and little RAM and VRAM. Baseline GPU: GTX 1060 class.

Hard constraints:

- No mesh shaders and no vendor-only features in the core runtime path.
- Partial texture uploads are batched, at least once per frame, never one upload per object.
- Metadata used for gameplay logic stays lossless from end to end.
- Runtime work stays staged: base correctness, repetition, authored blends, liquids and extra passes are separate
  changes.

Decisions in force:

- Map chunks and static chunks are `32x32`. The UDDP transport and decompression unit for terrain is `64x64` unless
  telemetry proves otherwise. Transport granularity and render granularity stay separate.
- Direct3D 12 compiles with DXC only, and Vulkan comes first; FXC is dropped (the user, 2026-12-23). No FXC workarounds;
  the shaders shaped for it earlier stay as they are.

Principles:

- The CPU submits compact state; shaders reconstruct and composite.
- Geometry is immutable; metadata textures and buffers change.
- Streamed content lives in bounded memory: LRU with hysteresis.
- Streaming first: `mmap`, async tasks and an upload scheduler for the `.uddp` files.
- The codec follows the payload's type and size.
- For the Enhanced Client, original UOP contents are the evidence, then the extracted original shader text; third-party
  reconstructions are only design references.

Milestones still open: EC material parity and runtime cleanup; drawing all that is placed on the map; hardened UDDP
packaging, streaming and validation; clipmap terrain in place of the transitional scales; mobiles, paperdoll and export.

## Now

### Defects

Read in the code on 2026-12-24, not seen happening unless an entry says so. Reproduce one before fixing it.

What the user sees, or loses:

- **Classic land can turn into another texture while in view.** With Enhanced or Kingdom Reborn land selected, land
  drawn from a Classic texmap (a route or the fallback) is kept in memory by its land id (`render/terrain/draw_mesh.rs`,
  `render/assets/land.rs`), but the Classic cache's entries are texmap ids (`render/assets/land/cache.rs`,
  `allocate_layer`, `evict_idle_textures`). After 5 minutes, or when the array is full, its layer goes to another
  texture, and the land shows that one until its chunk is built again.
- **Classic land textures can be uploaded wrong.** `sys_render_upload_texture_array` (`render/assets/land/cache.rs`)
  drops every queued upload while neither array is ready on the GPU, and when only one is missing it skips an upload
  without moving the read offset, so the next textures get the wrong bytes. `upload_generation` is never raised either,
  so an upload that arrives late can land in a layer that was given to another texture.
- **Saved shader presets can be lost.** Any error in reading the user's `land.toml`, not only a missing file, counts as
  "no file" (`settings/shader_presets.rs`), and the next save overwrites it.
- **An unknown preset name in the settings** draws the Classic morning but stays the active name
  (`uniform_state_of_preset`, `settings/shader_presets.rs`): edits in Shading Controls are not saved until a preset is
  picked.
- **A resumed export can mix frames of two states.** `package_revisions` (`export/spool.rs`) leaves out the multis and
  KR packages, the shader preset, the route files and the scene files. An export also writes the user's settings and
  preset files (`settings.rs`, `settings/shader_presets.rs`).
- **The free camera's framing jumps when the projection is switched:** `sys_update_camera_projection_to_view`
  (`render/view/camera.rs`) changes the lens without moving the camera, and the follow system, which would, is off
  there.
- **A land chunk can vanish until the view moves:** a chunk needed again while it waits for its removal counts as
  present and is then removed (`render/scene.rs`). Only when more than 1024 chunks wait, after a fast change of zoom or
  place.
- **The paperdoll can take off too much:** of three items where the third takes off the second and the second the first,
  all but the third go, though the second is not worn (`taken_off`, `content/paperdoll.rs`). Matters for overlapping
  covers in a user's `WearableRules.kdl`.
- **Keys:** Escape does not close Shading Controls (no `ActionCloseActiveDialog` observer in `ui/dialogs/shading.rs`);
  Escape, F11, Alt+Enter, Ctrl+G, Ctrl+U, Ctrl+T and I are fixed in `input.rs` instead of read from the key bindings
  file; the bindings help names `assets/keybindings.toml`, and the file is `assets/settings/keybindings.toml`.
- **Figures that mislead:** the position overlay's "Viewport: N x M tiles" uses the orthographic formula in the
  perspective and free cameras too (`ui/overlays/player_position.rs`). The performance overlay shows an unknown VRAM
  size as 0, calls the land arrays "RGBA8" whatever they hold and counts nothing else (`ui/overlays/performance.rs`);
  its GPU total and the console's are different sums; the console's untracked frame time subtracts single samples from a
  mean, and it logs the best supported present mode as the one in use (`diagnostics.rs`).
- **Damaged packages stay silent:** a statics block that cannot be decoded reads as an empty one, with no message
  (`world/placed.rs`, `render/statics/statics_collect.rs`, `render/lighting/light_cover.rs`).
- **Weak devices get a wgpu error instead of a message:** nothing checks for BC texture compression or for the array
  layers the renderer asks for. Mobile formats will need the same check.
- **Startup and logs:** a cache path that is not UTF-8 panics (`to_str().unwrap()`, `app.rs`); in
  `dynamapper/assets/settings/core.toml` the first log filter matches before the ones meant to silence; no order is set
  between the saved zoom (`sys_apply`, `settings.rs`) and the camera's setup.
- **Wrong texts and names in the programs:** the BLUR tooltip says "On in UOD-Painterly", and every preset has it off
  (`ui/dialogs/shading/tips.rs`); several texts and table headers call the Options window "Preferences". The editor's
  "copy as CLI" writes filter names that `udd-cli` refuses, such as `scalefx2x` for `scale-fx2x`
  (`tools/uocf-editor-gui/src/app.rs`). The dictionary builder opens with table names that TOML reads as nested tables,
  so its own default text is refused (`tools/uop-dict-populator-gui/src/app.rs`). The converter's tooltips call RGBA8
  the default for effects and leave out that animations default to Zstd 17 (`tools/udd-conv-gui/src/ui/assets.rs`). F1
  names the wrong keybindings file and leaves out Ctrl+T, I and the zoom keys (`ui/dialogs/keybindings_help.rs`).
- **The tools can write over a file the user meant to keep.** `uocf-cli facet patch-cell` accepts its source as the
  output (`tools/uocf-cli/src/facet.rs`; `patch-def` refuses). When the dictionary builder cannot load the chosen
  dictionary, the path stays selected and the end of the run saves over that file
  (`tools/uop-dict-populator-gui/src/app.rs`).
- **A web map can come from other packages than the plan names.** `webmap-export-cli plan --packages` is read only for
  the map's size and the tallest sprite; the renderer draws from its own `udd_path`, and nothing compares the two.
- **The converter's View shows an empty window for the overview pictures it makes by default:** BC7 and RGBA8 are DDS
  files, which the `image` crate does not decode (`tools/udd-conv-gui/src/ui/preview.rs`).
- Small, in the tools: `pack-art` accepts the `--upscale-*` options and ignores them; `tool replace` and `rebuild`
  compress Zstd entries again at level 7; both dictionary searches skip the hashes the dictionary lists without a name
  (32,390 in `Dictionary.dic`); `facet patch-def --region-rgb` cuts numbers past 255 silently. In the app: a right click
  probably does not close a plain gump window (`ui/dialogs/gump.rs`), and Shift+Up and Shift+Down also pan the free
  camera (`input/camera_input.rs`).
- Small: the forced minimal land shader leaves the fullscreen fog on; past 100 lines a system message can appear half a
  second late (`ui/overlays/sysmessages.rs`); the position overlay takes its padding only when created; one GPU profile
  request (F10, profiling builds) writes trace after trace (`gpu_profiling.rs`), and such a build fails to start on a
  GPU without timestamps instead of warning. An art page still waiting in the render world when the art source changes
  is written into the new atlas, whose format may differ (`RenderArtPageWork`, `render/assets/art.rs`), and the export's
  readiness does not count such pages.

In the packages:

- **Classic bodies 432 (Ethereal Boura) and 433 (Halloween Mask) show a robe in the actions their UOP files lack**
  (found comparing packages, 2026-12-30; read in the code, not seen in the renderer). For a body `mobtypes.txt` flags
  for UOP frames, the reader falls back to any MUL clip with the same number, whatever its file
  (`server_body_animation`, `lib/udd-assets/src/animation/mobile_anim_cc.rs`; the packer's `AnimationsByBody::of`,
  `lib/udd-conv/src/animation/mobile_anim_cc/body_table.rs`), here `anim3.mul`'s robes of 1261 and 1262. The client's
  `GetMobileFrame` has no such fallback. 84 bodies use it: compare them before and after removing it, then drop the
  five `cc 432` and `cc 433` robe rows from `MobileStrides.tsv`.

Costs that need not be (small, or not measured):

- The art page upload cap (`MAX_PAGE_UPLOAD_BYTES_PER_FRAME`, `render/assets/art.rs`) was one Enhanced page, 32 MiB. Pages
  are 1024x1024 since 2026-11-20 (1 MiB as BC7, 4 as RGBA8), so it now lets 32 through in a frame; the comments there
  still give the old sizes.
- `get_texture_size_layer` (`render/assets/land/cache.rs`) decodes a texture on the calling thread.
- With no cave mouth in view, every change of the land material is still copied into the two veil materials
  (`render/terrain/cave_mouth_veil.rs`).
- Shading Controls marks the shader state as changed in every frame while open (`ui/dialogs/shading.rs`).
- With `enable_static_art_local_lights` on, each corner of every static goes over every light, and a change of a light
  rebuilds all static chunks (`render/statics/statics_collect.rs`).
- While a glow is in view the light scene draws the static batches again, with fresh maps and bind groups per frame
  (`render/lighting/light_scene.rs`).
- The tile metadata atlas shrinks by the pages ever mapped, not those in use (`mapped_page_count`), so it keeps the size
  of the widest view.
- The compute thread pool always gets one thread (`custom_threadpool_settings`, `app.rs`); check that this is meant.

Dead code and structure, for a slice of its own:

- Dead: `start_p` (a required setting nobody reads), `ToggleWireframe`, `invalidate_all_cached_textures`,
  `log_system_add_update`, the EC package diagnostic marked temporary (`render/assets/land.rs`), the unused parts hidden
  by `allow(unused)` in `render/terrain/draw_mesh.rs`, `AtlasParams.tiles_per_page`, `DATA_GRID_BORDER`, `fbm_billow`
  and `domain_warp` (`world/land/noise.wesl`), `try_load_cc_land_tile` and the ignored arguments of
  `try_load_tile_from_packages_with_sources` (`render/assets/land/cache.rs`), the camera argument of
  `get_egui_context_ready_mut`, the commented-out code of `render/view/camera.rs`, the map comparisons of
  `world/player_movement.rs`, the single-variant `SourceContainerKind`, and four fonts that ship unread (FiraMono
  Regular and Bold, FiraSans Bold, `CLF-UoClassic.ttf`).
- Misnamed: `GlobalLightingUniforms._pad2_.x` carries the art water's diffuse value. `chunk_edge_blend_factor`
  (land/atlas.wesl) softens normals along 8-tile lines, and chunks are 32: find out what it protects before changing it.
- Written more than once: the chunk key (statics, static lights, light sprites), `id_range` in three route readers, the
  wet flag's bits, sRGB and luminance helpers in WESL, five parallel sync systems in `render/statics/statics_draw.rs`,
  the two paperdolls' take-off loops, the settings file (read twice at startup).
- Light scales and texture variation load once, while the land routes beside them reload when saved.
- Files or functions with several jobs: `render/assets/land.rs` (also the item liquids' atlas and the eviction of map
  blocks), `ui/overlays/cursor.rs` (the pick, its text, its drawing), `sys_update_worldmap_chunks_to_render`,
  `poll_control` (`input/dev_control.rs`), `render/lighting/static_lights.rs`.
- One rule, several owners: the orthographic view's size (camera, export, position overlay), the current map (the
  player's position, the scene's state, the saved position), the readers of a cell's objects (`world/placed.rs`,
  `render/lighting/light_cover.rs`, `world/caves.rs`), and the player marker's mesh, built at startup and again when it
  is shown.
- Profiling builds: `trace_tracy` installs no Tracy layer in the app's own log subscriber, so its spans may go nowhere
  (not tried); the GPU profile's "Total Frame" covers the main pass alone. `build.rs` says it forces location detail on
  nightly, by a flag that was never checked.
- The robe edge measurement (`ui/dialogs/gump/robe_edges.rs`) says "every garment" and takes one item per layer and
  animation.

### Platforms

- Not seen yet: the app on a Mac, on Windows with a real DirectX 12 GPU, or on a driver other than RADV; any package but
  the Linux x86_64 ones of the first release (298a8ba4, prerelease `main-latest`); the box that names a missing
  `dxcompiler.dll`. DXIL's speed on a real GPU is unmeasured. Under DXC, wgpu lists no DX12 adapter whose driver stops
  at shader model 5.1 (Vulkan stays).
- **VeryFast mobile encoding may draw wrong blocks on DirectX 12.** On WARP through DXC the BC7 encoder writes a block
  of one colour (0, 0, 0, 0) wrong at VeryFast (`uniform_and_opaque_blocks_are_the_cpu_encoders`; `code_solid_block` in
  bc7.wgsl); UltraFast there, and every quality on RADV, are right. Unknown whether naga, DXC or WARP is at fault: a
  real DX12 GPU would tell WARP apart.
- uot-gpu-compute's shaders are outside CI's pipeline test and the
  [`directx12-shader-check`](../skills/directx12-shader-check/SKILL.md) skill, since Rust fills in most of them; only
  sprite_stats' and tile_levels' GPU tests run in CI. Keep workgroup barriers unconditional there: a shader that returns
  before one crashes WARP.
- The strides, in-betweens and frame upscales give up after 60 s, an error on a slow device. After a timeout on WARP the
  test binary hung until killed.

### Placed Objects: Animated Statics, Multis, Items And Mobiles

Every source places through one store (`world/placed.rs`): the control channel and the [scene files](scene_files.md).
Left:

- **Lights:** the server's light byte of an item (`Item.light`), which replaces tiledata's quality as ClassicUO's
  `Item.LightID` does, for the items a server places. A light's change marks its block in the map's change log
  (`PlacedKind::read_by_block_readers`), so the static chunk, the z-view and the mobiles' ground build it again though a
  light has no tiles, and with `enable_static_art_local_lights` on every visible static chunk
  ([measured](dev_wiki/rendering/CLIENT_NIGHT_LIGHTING_AND_SHADOWS.md#placed-lights)): lights that a server moves or the
  user drags may want a change channel of their own.
- **Mobiles:** the hue (`MobileAppearance` has none). Nothing bounds a map's mobiles, as `MAX_PLACED_TILES_PER_MAP`
  bounds its tiles. The mirror looks over the mobiles near the view again at every revision of the store: make that
  cheaper before server mobiles walk. With no frustum cull, mobiles just outside the window take some of the 64 drawn
  frames and count in the crowding warning.
- **Items:** a change assembles every visible static chunk again and uploads the whole list, too much for frequent
  changes (server packets, drag and drop); stacked and corpse art; caves that a placed roof makes; the Enhanced edge
  fade of ground patches reads the map's statics alone (`apply_boundary_coverage`), so it fades a placed patch where
  another continues it.
- Past four statics of one cell and priority z the draw order is shared (246 statics of map 1); more levels do not fit
  the depth's precision.
- **Animated statics:** statics that are later frames of effect items drawn from Classic art, such as 26 of the fire
  0x19AC, show nothing in Enhanced art, as in the client. The 26 graphics flagged to play once (0x9F42-0xB075, none on
  the maps) loop.
- Some animated items hop by one to three pixels, as their frames differ in size: 0x1858, 0x34B0, 0x34B1 and 0x34B4 (54
  statics), 0x3486-0x3489 and 0x34AC-0x34AF (48), 0x119B, 0x11A1 and 0x11AD (5). Unread: where the client's quad holds a
  smaller picture.
- `verdata.mul` patches of `animdata.mul` replace one record each in `uocf`; the client may patch whole chunks of eight.
  No client here has the file.

### Visual Fidelity

- The harness view `mobiles-ter-mur-dragon-behind-tall-building` (Enhanced art, in every style but Classic) draws a 1 to
  2 px column at a wall's east edge (x 594 to 595, y 463 to 529 of the capture) in one of two ways, depending on the
  captures before it in the same launch. Alone it always differs from the full-tier baseline (at most 83 levels), with or
  without its mobile, and so does a build from before the placed mobiles (2026-12-24). Find what carries over (the order
  the chunks are built in, the Enhanced art pages) before trusting that view.
- Check the remaining static anchors, new-art scales, degenerate sprite windows and effect visibility against matched
  fixtures, by [the descriptor rules](agent_notes/ec_sprite_descriptor_geometry.md); keep the legacy crane and scaled
  plant as controls.
- Source and strength parity of the effects: [the terrain image roles](agent_notes/effect_visibility_validation.md) say
  which authored images may be read as bump inputs, and the tooltips in `ui/dialogs/shading/tips.rs` what each control
  needs. The morning lighting cap can hide the snow's response: try lower energy before changing a strength.
- Terrain and static picking: cover more cameras, facets, large art and multis ([terrain
  cursor](agent_notes/terrain_cursor_surface.md), [hover geometry](agent_notes/static_hover_geometry.md)). Future
  walking uses the original logical surfaces and movement flags, not these.
- Translucent triangles and thin gold lines over the water with animated MSAA 4x (map 0 near 2834,987), captured
  2026-11-01, neither seen again nor cleared. The binary from before the GPU picking drew them too, so picking is not
  the cause. One capture with MSAA proven on would settle it.
- Translucent Classic art: the exact 5-bit and gamma composition
  ([controls](agent_notes/classic_static_translucency.md)).
- Remaining material and reflection parity, apart from the packages' sources, which are settled
  ([tex_aux_ec_coverage.md](agent_notes/tex_aux_ec_coverage.md)).
- Unread: how the Enhanced Client draws the swamp tiles 0x3241 and 0x3236 on the swamp's land, as at map 4 269,1125 and
  270,1126. We leave them out there, as they showed as lighter diamonds
  ([places](agent_notes/effect_item_pictures.md#swamp-tiles-with-a-picture-of-their-own)).
- A line one pixel wide, the colour of the sand, shows where an item drawn as water meets water land and the land under
  the item slopes from z -15 to -5: map 0 1445,1791 (item 0x179C) beside 1445,1792 (land 0x00AB), at zoom 1.1247, in all
  four styles. The free camera from above shows wide strips there. Found 2027-01-01, cause unread.
- The swamp's blend with its bank ends in a step at the cell's border, seen where the bright reflection lies on it
  (fixture `open-swamp-tile-left-out`). Older than the liquids' correction of 2027-01-01, cause unread.
- Snow's environment map (`sample_ec_bump_environment`, land/sampling.wesl): its coordinates are the client's since
  2027-01-01, but where the glints fall is unchecked against an Enhanced capture of known framing; the KR client's bump
  layer is untraced; the add sits after the light decals and before the KR colour wash, which the client does not have.
  Measure what it costs on land without snow, now that the shader needs 64 VGPRs in Enhanced and 72 in KR-like and
  UOD-Painterly ([registers](agent_notes/shader_compile_progress.md#the-land-pipelines-registers-again)); the lever left
  is a second land pipeline for the chunks that can reach such a material.
- Waiting for the user: a KR water texture that is darker than the reference shots ([KR-like
  tuning](agent_notes/krlike_reference_tuning.md#open-questions)), and the draw order's small gaps ([open
  items](dev_wiki/rendering/DEPTH_SCALE_AND_KR_CLIENT.md#open-items)).
- A repaired item must be reproduced before it is reopened; captures hold only for the packages they were made with.

Rules to keep while working on this:

- A present Enhanced image owned by tileart wins over an `ec_land` match; otherwise Classic art comes before the terrain
  liquid fallback. Normal art never goes through `selected_texture_id -> canonical_slot_id`.
- In `ec_land` a populated direct slot wins; only then provenance or the canonical mapping.
- The town and bridge fixtures are the regression controls for overlaps at one priority z (`assign_sprite_tie_levels`;
  [ties](dev_wiki/rendering/DEPTH_SCALE_AND_KR_CLIENT.md#ties-between-batches)).

### Depth, Transparency And Building Occlusion

- Fade statics in and out over time instead of switching them, the z-view's cut (`world/z_view.rs`) included.
- Caves (`world/caves.rs`): one whose only mouth is an item (a ladder, a teleporter) stays hidden; shadows of lifted
  statics are lifted with them, light sprites are not; the web map export always hides caves, and showing them needs a
  CLI option and a wait for the caves found in each view (`CaveFinder`).
- Validate dense towns: walls at one z, foliage near walls, land against statics that continue it.

### Instrumentation

- Cache diagnostics: LRU hit rate, eviction reason, hysteresis counters, depth of the upload backlog (`diagnostics.rs`).

## Next

### Renderer Performance

What was done for the GPU, and what was tried and turned down, is in
[gpu_frame_profile.md](agent_notes/gpu_frame_profile.md); the targets and the CPU's share are in
[fps_and_cpu_targets.md](agent_notes/fps_and_cpu_targets.md). Zoom 50 is GPU-bound in every style. All targets are met
on AC but one: UOD-Painterly at night takes 4.5 ms of CPU a frame at the cap, against 4.2.

CPU:

- The check that keeps the land in view from idling out still makes a frame of 26-33 ms every 5 s at zoom 50
  (`sys_pin_active_textures`, `render/assets/land.rs`), and so does the first one after a whole view loads. Find out
  what is left with `perf_bursts.py`. Not a share of the blocks per frame: that would pin another set from check to
  check.
- Classic's `light.mul` lights are one entity each: over Trammel at zoom 50 a night frame costs 9.6 ms of CPU at the cap
  against 4.4 by day. One storage buffer, as the light sprites have, could hold them; they add up instead of blending,
  and each pair of light and hue is a texture of its own size.
- Material modifications ([what still causes them](agent_notes/gpu_frame_profile.md#what-still-modifies-a-material)):
  the tile atlas's page table and the static light uniform in storage buffers written in place; each cell's lights
  sorted by strength, so that scoring stops early. `SceneUniform.camera_position` is read by no shader.
- The EC land's stack cache: a pass over only the chunks a written block completes, instead of the whole view's (103-206
  µs a frame while a view fills at zooms 12 and 19). At 3840 x 2160 and zoom 20 the densest views want about 4,120 pages
  of 4,096 (estimated; [budget](agent_notes/ec_terrain_stack_cache.md#budget-growth-and-shrink)).

GPU:

- KR-like: the client filter's mip box costs about 1.1 ms at zoom 4.9. No exact form was cheaper.
- Parked by the user (2026-12-06): rejecting KR-like's transparent pass by strict depth (branch
  `parked/hp-art-depth-from-vertex`; [the art's early depth
  test](agent_notes/gpu_frame_profile.md#the-arts-early-depth-test)). It is the lever left for zooms 4.9 to 19.
- Parked, exact, about 1 % slower in Enhanced: packing the land tile's fields (branch `parked/land-tile-packing`).
- Coarse land meshes, all of them from zoom 10, find each pixel's point on the full-detail triangles
  (`land_full_detail_point`, land/main.wesl, the shore seam's fix): 0.4-0.8 ms in Classic, about 0.45 in Enhanced.
  Reusing its reads saved 0.03-0.09 ms (branch `parked/land-seam-read-reuse`), skipping level quads nothing
  (`parked/land-level-quad-skip`), and the full-detail mesh at more zooms costs more and changes pixels. Left if zoom 50
  must get faster: a flag texture of level cells, mipped, read once a vertex.
- Page walks not measured: the EC transitions' eight neighbours (`ec_transition_boundary_weight`,
  `blend_ec_terrain_transitions`), the uncached stack's 16 cells (coverage.wesl), `land_cell_is_flat`. One walk a block,
  as `atlas_block_texel` does, is the pattern.
- Land pipelines: the cave mouth veil's and the debug override's still compile when first drawn; only the first view
  gets the other styles' ahead; one queued behind a compile waits for it. `land_mesh_key` repeats Bevy's mesh key and
  stops with a warning if an update changes it
  ([notes](agent_notes/shader_compile_progress.md#per-style-land-pipelines-cost-and-gain)).

Pictures:

- The ground statics' sea shows the seabed's sand in a line one pixel wide where its edge lies on the land's (1670,2047
  at zoom 4.5): `GROUND_ART_Y_BIAS` lifts it (art/ground.wesl). Projected at `base_world_y` other lines come (1572,1867
  at zoom 3.9); the two pipelines' rounded corners seem to differ by a subpixel.
- The land blur does nothing over the Classic land source: only Enhanced and Kingdom Reborn land have the blurred
  copies.

### Packages, Streaming And Uploads

- UDDF stays the single-object wrapper for standalone resources and tools.
- The planned `u16` compression header (bits 0-3 the base compression, 4-6 the custom one, 7-15 the content type) is not
  what the code stores, which is the compression id alone (`lib/udd-container/src/codec.rs`): build it or drop the plan.
- Fallback decode paths per content type; dictionaries for small payload classes where measurements justify them (map
  chunks use plain Zstd after comparison); prefetch rings only if telemetry shows a gain in real movement.
- Saving live edits and merging deltas wait until it is settled whether the editor or the game owns them.
- The land page atlas never shrinks ([map_switch.md](agent_notes/map_switch.md#the-land-page-atlas)); growing it to the
  wanted pages plus a margin, instead of doubling, would save memory for more rebuilds. Its water pages always stay,
  since no statics build asks for its pages (at most 10 MiB).
- **A decision for the user: `tex_art_cc` at the Fast BC7 profile** instead of UltraFast, about 49 instead of 44 MB, with
  a third as many greys that miss their shade
  ([figures](agent_notes/atlas_page_compression.md#lossless-or-blocks-collection-by-collection)). It needs a quality
  setting in the art packer.
- `GumpMap::max_id` (`lib/uocf/src/classic/ui/gump.rs`) stops at 0xFFFF for clients without `gumpidx.mul`, so eight
  Classic equipment gumps (odd ids 69971 to 69985) never reach `gumps_cc`; `gumps_ec` keeps its own copies.
- The BC1 encoder gives a block of one colour the nearest RGB565 colour, which tints flat greys purple
  (`lib/support/uot-gpu-compute/shaders/block_encode/bc1.wgsl`). Two end points mixed one to two would come within one
  level.
- New pictures of the converter's window for `tools/README.md`: the old ones showed buttons that are gone.
- An atlas page that cannot be read is logged and draws transparent; a visible placeholder would show it.
- Client files without a reader or a writer yet: `Macros.txt`, `desktop.nwb`, writing `mobtypes.txt`
  ([list](agent_notes/cc_file_coverage.md#still-open)).
- Mobile formats: ASTC and ETC2 pages, later ([needs](agent_notes/uddp_anim_format_requirements.md)).
- The regression harness's live mode launches once per map; one launch could teleport across maps, at the cost of
  comparing with labels recorded otherwise.
- Extra EC passes stay behind feature gates and diagnostics.
- The BC7 encoder's two- and three-subset modes write wrong blocks; no packer sets their flags ([bugs
  B](agent_notes/bc7_alpha_plane_search.md#open-the-subset-modes-write-wrong-blocks-bugs-b)). Fix them before use.
- A BC7 encode that spends more search on the blocks at risk was measured and set aside
  ([figures](agent_notes/mobile_animation_motion.md#a-risk-guided-refinement-on-a-fast-base-2026-11-28)): reopen it only
  with a measure that separates the variants from the run-time encode's noise. If adopted, the converter GUI's Quick
  Convert defaults to it (the user, 2026-11-28).

### One Table For The Enhanced Creature Adjustments

The user asked on 2027-01-02 for one KDL file that sets, per body id, the model to use and the values of its
transformations, with defaults for every body that needs nothing else. This is the plan; none of it is built. We read
"model" as what makes the light of a body: today the packer's calculation or nothing, later perhaps the ready-made maps
of a neural network. Only the calculation is approved.

Today two tables switch things on or off per body, `MobileCreatureLight.kdl` and the `package="ec"` rows of
`MobileFrameFilters.kdl`, and every strength is a constant in `lib/udd-conv/src/animation/creature_light/`. The new
file, `dynamapper/assets/cc_ec_convtables/EcMobileAdjustments.kdl`, replaces the first table and those rows.
`MobileFrameFilters.kdl` stays for the Classic frames. Only the packer reads the new file, so a change needs a repack of
`mobile_anim_ec.uddp`.

Words used here: a *texel* is a pixel of a frame. *Burnt* is a texel that the client stored at full white in one or more
channels, so that its true colour is lost; the *repair* guesses it. The *evening* takes out the light painted into the
frame. *Specks* are single texels that stand out in burnt parts.

#### Its structure

```kdl
// Every node and every value, exactly once. What a body does not name comes from here.
default {
    specks "highlight"                         // none, highlight or median
    light "calculated"                         // the model; "none" keeps the client's light
    repair fill=true brightest=2.2
    evening strength=0.9 shade_left=0.4
    white from=0.35 full=0.60 brightness=0.90
    darkening amount=0.28 from=0.35 full=0.50
    blend amount=1.0
}

// The frames of people and of all they wear or hold, found by their animation sequence (400 and 666).
people { light "none"; }

body 15 { light "none"; } // Fire Elemental
body 76 { blend amount=0.5; } // Titan (metal plates)
body 163 { darkening amount=0; } // Snow Elemental
body 220 { white from=0.25 full=0.43; blend amount=0.75; } // Llama
body 231 { repair fill=false; } // Cow (white patches)
```

This is an extract of the file after step 6. Step 4 ships only what the two old tables hold.

- **`light` names the model.** `"calculated"` is the packer's calculation with the values of the nodes below it. With
  `"none"` those nodes do nothing and the body costs no time. `specks` acts in both cases, as today.
- **Layers, value by value:** the default, then `people` for their frames, then the body's own entry. Frames count as
  people's when any body drawn with them plays sequence 400 or 666. There are no named groups of values: every set that
  bodies share today is a single node.
- **The order of the work is fixed,** whatever the order in an entry: specks, repair, averaging with the neighbouring
  frames (only with `fill=true`, as today), evening (`white` moves the goal of pale paint before `strength` is applied),
  darkening, blend.
- **`body` takes one in-game id,** at most once, with the creature's name in a comment. The packer follows it to the
  frames the client draws, and the entry speaks for every body drawn with them. Two entries that reach the same frames
  with different results are an error.
- **Warnings:** a body without frames, and values for a body whose light is `"none"`.
- **Errors, naming the line:** an unknown node, property or model, a value outside its range, a wrong number of
  arguments, a node twice in a block, a missing or second `default` or `people`, a second entry of a body, a node or
  value missing in the default, an entry or a node that names nothing. The order of `from`, `full` and `brightness` is
  checked on the values a body ends up with, and the error names the line of its entry.
- **For the file's header:** in a block on one line every node ends with `;`, the last one too. A property written twice
  in a node cannot be noticed: the KDL reader keeps the last one.

| Value | Default | Allowed | Useful | What it does | Constant it replaces |
|---|---|---|---|---|---|
| `repair fill` | true | | | white burnt in all channels takes the skin's colour; false for real white markings | `CreatureLightChoice::fill` |
| `repair brightest` | 2.2 | 1 to 6 | 1.5 to 2.2 | how many times brighter than white a repaired channel may be | `MAX_LN_ABOVE_WHITE` |
| `evening strength` | 0.9 | 0 to 1 | 0.45 to 1 | how much of the painted light goes; near 0 white bodies turn grey | `EVENING_STRENGTH` |
| `evening shade_left` | 0.4 | 0 to 1 | 0.2 to 0.7 | the shade that gives form: 0 is a flat cut-out, 1 leaves dirty rims on white bodies | `SHADE_LEFT` |
| `white from`, `full` | 0.35, 0.60 | 0 < from < full ≤ brightness | from 0.20 to 0.35, full 1.7 times that | from which share of light on pale paint is drawn towards white, and where it is so fully | `WHITE_PAINT` |
| `white brightness` | 0.90 | up to 1 | 0.9 | the share of light that white paint is evened towards | `WHITE_BRIGHTNESS` |
| `darkening amount` | 0.28 | 0 to 1 | 0 to 0.3 | how much bright bodies are darkened; 0 is today's `darken=false` | `DARKENING` |
| `darkening from`, `full` | 0.35, 0.50 | 0 < from < full ≤ 1 | as they are | from which mean lightness on a body is darkened, and where fully | `DARKENING_FROM`, `DARKENING_FULL` |
| `blend amount` | 1.0 | 0 to 1 | 0.4 to 1 | 1 is the evened light; lower brings back the client's | new in step 5 |

What each value changes, in figures, is in [the note](agent_notes/ec_creature_light.md#what-each-value-does). All other
numbers (patch sizes and edges, motion search, solvers, table bins) stay constants: no creature was found that needs
another, and `blend` does more cleanly what some of them could do.

#### Steps

Each is a commit of its own, in this order. The names are those of 2027-01-02.

1. **Pack a few bodies only.** Today every pack holds all creatures (a shortened `EcMobileAnimations.kdl` does not
   change that: it only names items). Give `udd-cli pack pack-ec-mobile-anims` an option `--bodies 76,1,50` with the ids
   of `AnimationFrame` bodies, and drop the others right after `plan_animationframe_packages` (`mobile_anim_ec.rs`). It
   serves to try values, and for the proof that steps 3 to 5 need:
   - Pack with `udd-cli pack pack-ec-mobile-anims --raw --bodies 76,1,50,62,59,213,231,163,15,286,220,400,469 --ecdir
     <Enhanced client> --output <scratch>/mobile_anim_ec.uddp`. Use the same client folder each time and a path where no
     package lies, for the packer takes over the strides of the one it replaces. 15, 76, 400 and 469 are not evened
     today, and 400 is a person. Dragon 12 has no frames of its own: it is drawn with 59's.
   - Equal input gives an equal file, so `sha256sum` is the proof. Build the packers to be compared in the same way. A
     trial with twelve bodies took 2 to 6 minutes and 0.9 GB. Keep the hash and delete the package.
2. **Exact shares of light.** The file will hold shares of light, the code compares logarithms made by `ln_light`
   (`colour.rs`), which adds `LOG_FLOOR`. Replace the rounded constants -1.05, -0.51 and -0.105 (`evening.rs`) and 0.8
   (`repair.rs`) by `ln_light` of 0.35, 0.60, 0.90 and 2.2, worked out once per body. The picture moves a little, mostly
   because 0.8 was 2.22 and not 2.2: on the dragon by up to 2 codes of 255, on the cow by up to 8, there with 0.06 % of
   the texels by more than one. Then make the proof of step 1 again.
3. **Constants become values of a body.** A struct `CreatureLightValues` (`Copy`, `PartialEq`) with the table's values
   takes the place of `CreatureLightChoice` (`creature_light/table.rs`) and goes the same way:
   `ResolvedCreatureLight::choice_for`, `CreatureLightPlan::new` and `BodyPlan` (`mobile_anim_ec/evened_frames.rs`),
   `even_creature`, `body_light` and `even_clip` (`creature_light/mod.rs`), `Repair` and `at_white` (`repair.rs`),
   `Evening`, `white_kept` and `darkening_of` (`evening.rs`). Convert shares to logarithms once per body, outside the
   texel loops. Until step 4 the old file fills the struct: `fill` as it is, `darken=false` as a `darkening amount` of
   0, all else from the constants. The hash must be that of step 2.
4. **The file and its reader,** with today's behaviour. Write `animation/ec_adjustments_table.rs` after the pattern of
   `creature_light/table.rs`. `uot_kdl::strict::check_document` finds unknown nodes and properties, nested ones too; the
   other errors of the list above need code. Move `value_bool` (`creature_light/table.rs`) and `line_of`
   (`frame_filter_table.rs`, with a copy in `prescale_table.rs`) into `uot_kdl::strict`. The hash must be that of step
   2.
   - **Entries:** the 18 bodies of the two old tables that differ from the default. Keep the list of bodies that were
     looked at and stay with `highlight` as a comment. A `blend amount` other than 1 is an error until step 5.
   - **What goes:** `MobileCreatureLight.kdl`, its reader and, in `frame_filter_table.rs`, the Enhanced rows and their
     default. `FramePackage::Ec` stays, for the 2x tables use it (`prescale_table.rs`, `mobile_prescale.rs`).
   - **Old files:** no compatibility. For the Enhanced pack, an old `MobileCreatureLight.kdl` in the folder of
     `--tables` (or beside the file it names), or in the converter window's folder, is an error that names the new file.
     So is a row with `package="ec"` in that folder's `MobileFrameFilters.kdl`, which the Enhanced pack opens for this
     check only; the Classic pack gives the same error. A folder without the new file takes the shipped one.
   - **Command line** (`tools/udd-conv-cli/src/pack_cli.rs`, `README.md`): `--ec-mobile-adjustments-kdl` replaces
     `--creature-light-kdl`, and for the Enhanced pack also `--frame-filters-kdl`. `--no-creature-light` stays and may
     now stand beside the new option: drop its `conflicts_with` and change the test of it. It sets `light "none"` for
     every body. The file is still read, for `specks`, without the warning about values that do nothing.
   - **Converter window** (`tools/udd-conv-gui/src/`: `models.rs`, `ui/assets.rs`, `ui/sources.rs`, `logic/tasks.rs`,
     `logic/tasks/quick_convert.rs`; `README.md`). The box "Even painted light" stays.
   - **Library and packaging:** `conversion_tables.rs`, `MobileAnimEcAtlasOptions` and `resolve_frame_filters`
     (`mobile_anim_ec.rs`), `tests/integration/mobile_anim_custom_mul.rs`, which writes a default for `ec`, and
     `app_assets_unread` in the `justfile`, or the app's package ships the file.
   - **Texts:** the headers of `MobileFrameFilters.kdl` and `MobilePrescale.kdl`,
     [ASSET_PIPELINE](dev_wiki/ASSET_PIPELINE.md#the-light-of-enhanced-creatures),
     [UDDP_FORMATS](dev_wiki/UDDP_FORMATS.md), `ec_creature_light.md`, `ec_frame_quantization.md` and
     `mobile_animation_motion.md` (`rg "MobileCreatureLight|MobileFrameFilters|creature_light"`).
   - **Tests:** the 18 bodies, written out with what they get; each layer value by value; each error with its line; each
     range and order; two entries on the same frames; people; the same result on any number of threads when bodies have
     different values; a changed value that changes only its body; the error about old files.
5. **Two improvements of the calculation.**
   - **`blend`** (b), in `even_clip`, where the finished colour is set: `goal = light_of_ln((1 - b) * ln_light(client) +
     b * ln_light(evened))`, then `at_luminance(light, goal)`. `client` is the texel's luminance before it is
     overwritten, `evened` the result of `darkened_luminance`. If the brightest channel is then above 1, divide all
     three by it, or it is cut off and the hue changes: at 0.5 this meets 5 % of the dragon's texels and 17 % of the
     snow elemental's. At b = 1 skip all of it. Prove that before the next point: with `MIN_BURNT_CHANNELS` still 2, the
     hash must be that of step 2. At b = 0 the picture is not the client's, for the repaired colours stay.
   - **`MIN_BURNT_CHANNELS`** (`neighbours.rs`) from 2 to 1, which changes the picture and the hash. It ends the
     sand-coloured frame of the dragon that walks away and changes 15 other bodies by 0.4 codes or less on average.
     Correct the file's two comments that say why it is 2.
6. **Values for the difficult creatures.** Start from these, found on standing and walking frames, without the limit on
   the brightest channel:

   ```kdl
   body 1 { blend amount=0.5; } // Ogre
   body 2 { blend amount=0.5; } // Ettin
   body 12 { specks "median"; blend amount=0.75; } // Dragon (frames of body 59)
   body 50 { blend amount=0.4; } // Skeleton
   body 59 { specks "median"; blend amount=0.75; } // Dragon
   body 62 { blend amount=0.5; } // Wyvern
   body 76 { blend amount=0.5; } // Titan, instead of light "none"
   body 213 { evening shade_left=0.6; blend amount=0.5; } // Polar Bear (its back stays flat)
   body 220 { white from=0.25 full=0.43; blend amount=0.75; } // Llama
   body 226 { blend amount=0.5; } // Horse (grey)
   ```

   Look at attack and death too, by day and by night, in all four styles. Show the user the client's picture, the old
   and the new one as lossless flips, and ask about the default ([Open
   Points](OPEN_POINTS.md#how-much-of-the-clients-light-enhanced-creatures-keep)). Then pack all creatures, compare the
   counts with the package before (`udd-cli tool info`) and replace it.

#### Afterwards

- **The package does not say which table made it,** so one made from an old table cannot be told from a new one.
  `tilemeta.uddp` shows the way: a digest of its table in the metadata, which `udd-cli tool validate` compares
  (`check_tilemeta_overrides`, `tools/udd-conv-cli/src/package_validate.rs`).
- **Neural models, only once the user has approved one.** The packer never runs a network. It would read maps made ahead
  of time, named in the file, as in `body 9 { light "stable-normal" share=0.5; }`. The design and the candidates are in
  [the note](agent_notes/ec_creature_light.md#if-a-neural-model-is-approved).

### EC Effects: Manual Checks

These need a person at the GUI or in a running client:

- Open an `effects_ec.uddp` in `uddp-inspector-gui` (Effects view): overview, tables, textures and preview were never
  looked at outside headless tests.
- Use its "Export glTF..." buttons (NIF editor and preview panel) and open the results in Blender.
- Check "Known differences from the client" in `lib/ec-effects/particle-sim/README.md` against the client: first the
  pale halo on dark edges of hued effects, then the effects whose unlit parts draw black (E_A_D materials), then the
  order of overlapping blended effects.

### Cameras And Water

- Projection belongs to the camera's setup, not to content data.
- The water pass order is fixed: opaque terrain without its water, submerged art and mobiles, then the transparent
  water.
- Classic water is the baseline; enhanced procedural water is benchmark-first, its depth tint bounded.
- The free orthographic camera keeps the follow view's depth range, so it can cut off land when it turns or climbs
  (`orthographic_depth_range`;
  [why](agent_notes/wide_z_range_cost.md#the-orthographic-range-at-zoom-50-in-tall-windows)).

### Equipment And Mount Sources

Both before the renderer draws equipment, in one change of the animation format:

- The custom body and wear table, with the item-to-wearer rows (tileart filters, `Equipconv.def`, the table) in both
  animation packages ([design](agent_notes/uddp_anim_format_requirements.md#custom-body-and-wear-table-to-build)).
- The tile-to-appearance data and `IsMountBody`'s list in the Classic package, and a reader call that takes the object
  drawn as well as the requested id ([trace](client_research/ghidra-classic-frames/results/uop_reachability.md)).

### Static Lights

- Item metadata stays the source of truth: flag 0x00800000 marks a light source, `quality` names the light, the placed
  hue may tint it.
- Take the light's colour from its picture and hue instead of a fixed warm response.
- Land: light lists per tile or chunk instead of one list of the 16 best around the player. It shows in Classic and
  UOD-Painterly, whose land takes the lights' colour; the glow itself covers every light.
- Art: weigh a light by how its mask covers the sprite, not by one intensity per instance.
- Validate torches, windows, braziers and spell lights by day, at night and in caves.

### KR-Style Enhancements

Each effect is modular, tunable and can be turned off for comparison. No heavy bloom, screen-space outlines, modern PBR
or uniform procedural noise. To add:

- Contact darkening by height at the foot of statics, trees, cliffs and walls, and soft contact shadows under statics
  and mobiles.
- Stronger directional slope shading on land, with a broad painterly roll-off.
- Restrained atmosphere by height or distance in wide views; micro-contrast per material class.

In part, left to validate with screenshots and tune per material family:

- Transition grime (grass to road, snow to rock, cliff to ground, plaza edges).
- Wet and highlight response of water, lava, swamp, ice and snow, never a shine over ordinary ground.
- The colour wash, and additive dynamic light decals.
- The derived bump's direction and filtering; no land material ships a normal map.
- Relief shadow on cliffs and banks; side falloff on roofs, trees and tall statics.
- Projected art shadows: their look, draw order and depth.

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
- Sound and music: the clients' formats and playback rules are documented
  ([ec_audio_formats.md](agent_notes/ec_audio_formats.md)); the app has no audio at all.

### Terrain Beyond The Current Scales

- The zoom-dependent mesh scales are transitional. The aim is a clipmap: nested GPU land rings around the camera with
  world-snapped sampling in the vertex stage and continuous detail, so that no zoom step swaps meshes. To design: ring
  size, update cadence, metadata residency, invalidation for live edits, and exports that stay deterministic.

### Terrain Blending

- Validate placed transition art against the Classic Client; both clients share the map's tiles.
  `cc_terrain_transitions` and `ec_terrain_transitions` can make less of it necessary
  ([controls](agent_notes/terrain_transition_controls.md)).
- Built floors (cobblestones, pavers, marble, flagstones, bricks, tiles, cave floor) keep their own art source over land
  of the same texture: the user asked not to apply the land's style blindly to them. 151 of 44,310 cobblestones lie at
  their land's z on the same texture, and 7,618 open ones (17 %) do not match the land under them. To evaluate: a rule
  per placement (open sky, at land z, same texture), validated with captures ([the rule
  today](agent_notes/water_terrain_static_resolution.md#statics-that-continue-the-land-take-its-style)).
- Source tile ids never change in either mode. Noise that breaks up seams is optional.

### Mobiles, Animation, Hues And Paperdoll

- People have no clothes, hair, weapons or hue, and creatures no hue (`hue_id` is always 0). Hue stays a shader
  parameter with a mask of the tintable pixels, never an atlas per hue. `mobile_anim_cc` stores [that
  mask](agent_notes/atlas_page_compression.md#the-mask-in-mobile_anim_cc) and nothing reads it yet; SPAN 2x and RIFE
  frames need it carried along. The order of mount, body, equipment, hair and overlays must be deterministic; choose
  between one quad per layer and one composed quad by measurement.
- An Enhanced sprite's hue mask is read at one point while its colour may be a mean over several texels
  (`apply_ec_sprite_hue`, art/hue.wesl), so an edge between hued and unhued art is dyed as one colour. Read, not looked
  for in a picture.
- All mobiles share 64 instances (`MAX_MOBILE_INSTANCES`, `render/mobiles/draw.rs`): 32 riders today, fewer with
  equipment. The rest is left out with a warning.
- Mobiles cannot be picked.
- Player behaviour the clients have (proposals of 2026-11-23, not urgent, in this order; the days are estimates):
  - War mode, 2-3 days: a setting, a key and a socket command. Classic MUL people stand with 7 and walk with 15, UOP and
    Enhanced bodies take their war group, riders do not change. Armed walk and run (1, 3) wait for equipment, Enhanced's
    stance change (group 1, 28) for confirmation. Check the Classic war stride, 0.68 tiles, with
    `strides inspect --strip`.
  - Idle fidgets, 3.5-4.5 days: played once by a standing, unridden player in peace; a step cancels them. ClassicUO's
    30-60 s for MUL bodies, `CMobile_TryIdleFidget` (after 15 s, a roll per 75 ms) for the others; trace the Enhanced
    Client's trigger first. Needs the type-5 action lists in the packages (a format bump and a repack, shared with the
    seats) and a clip that plays once.
  - Enhanced seats, 4-5.5 days: sit on a chair or bench with sitting data (group 6), the facing snapped to the chair,
    its back drawn over the sitter. Trace first what sets the seated state and where the chair's back splits.
- Mobile sharpening: confirm `Sharpening.kdl`'s values on more bodies and in play. The user's pick is open for
  `mobile_outline_width` under SPAN 2x: `one_texel`, the default, or `follows_upscale`
  ([note](agent_notes/mobile_animation_motion.md#the-outline-on-upscaled-frames-2026-11-27)). Baking the outline into
  the package needs a format flag, the user's call
  ([figures](agent_notes/mobile_animation_motion.md#the-outlines-cost-and-a-baked-outline-2026-11-26)).
- Light-source items glow on the Classic and the old-style gump paperdoll (the user liked the idea, 2026-11-06): draw
  the item's light (flag 0x00800000, id in `quality`) from `world_lights.uddp` over the worn item, as a translucent
  layer with one strength setting and no numbers per item. Open: where on the item it sits. The coloured lanterns
  0x40FE-0x4101 use the unlit gump 50503 and would glow too. The Enhanced Client's own paperdoll has its halos painted
  in.
- Classic gump paperdoll: `0x00515df0` in `DrawPaperdollGumpLayers` is unread; a `gump.def` row with several targets
  gives the first, where the client picks one at random
  ([study](client_research/ghidra-cc-tileart/results/cc_tileart.md#6-consequences-for-the-converter)).
- Enhanced gump paperdoll: its differences from the client are deliberate, since the client draws worse paperdolls than
  the data allows (the user, 2026-11-28; [each
  difference](client_research/ghidra-ec-paperdoll-gump/results/uosa_paperdoll_gump.md#6-against-dynamappers-enhanced-gump-paperdoll)).
  Dropping the profile offsets that nothing needs from `PaperdollProfiles.kdl` is a schema change.

### Export

- Broader acceptance by eye of the Classic Britannia export
  ([limits](agent_notes/proposals/2026-11-01-web-map-export.md#limits)).
- Enhanced and KR exports (the user, 2026-11-02): the job selects the preset, with reflections at a fixed point or off.
  Today it has two looks, Classic and UOD-Painterly in the afternoon, and reflections follow the camera, so overlapping
  frames differ.
- The approved format stands (2026-11-01): WebP method 4, q85, sharp YUV; 512 px tiles; Leaflet 1.9.4 in the package;
  the position read out at z = 0; downsampling by an sRGB box.

### Shader Folders

- Group `dynamapper/assets/shaders/` by role: `common/` (bindings, coordinates, projection, texture data, noise,
  filters), `terrain/`, `statics/`, `materials/ec/`, `effects/` (surface effects, colour, grunge, KR wash) and `passes/`
  (fog and other fullscreen passes). Likely merges: the two item liquid files, `ec_liquid` with its camera part, colour
  grading with tonemapping and global lighting, the two pixel filters. One move changes the WESL imports, the Rust entry
  references, the `include_str!` paths, the composition and GPU test paths, the packaging and the docs together.

## Validation

- Fill gaps in the tests of metadata packing, isometric draw order, subtile precision and hue lookup.
- The ignored tests that read the installed packages take their folder from two variables: the older ones of
  `dynamapper` from `DYNAMAPPER_TEST_PACKAGES`, those of the effects and spells, the other crates and the scripts from
  `UDD_PACKAGE_DIR`. Move the older ones over.
- Validate fixture families, not single ids, with structural tests and screenshots both: marble floors, cave floors,
  marsh water, lava, blood stains, waterfalls and snow, roads and plazas, grass to sand.

Acceptance gates:

- Static art in the military view uses one shared material path and shows no sorting artifacts on masked sprites.
- Walls at one z, roof edges and land against statics that continue it stay stable.
- No stalls of the main thread in normal camera motion; upload bursts stay bounded in camera sweeps.
- No hitch at a zoom threshold once the clipmap replaces the mesh swaps.
- A smaller terrain metadata format loses no height and no tile id.
- The military view holds its target on the benchmark scene.
- Perspective and the advanced modes stay deterministic when switched at run time.
- Hue variants share one atlas allocation.

## Rules For Enhanced Data

- `tileart.uop` owns art's wet and liquid entries, even when their inputs come from `TerrainTexture.uop` or
  `EffectTexture.uop`; `TerrainDefinition.uop` owns the land materials.
- `Texture.uop` is a mixed pool: the package an image comes from does not classify it.
- `ec_land` and `ec_art` may hold the same source image where its meaning differs.
- `tex_art_ec` keeps admitting `TileType::Solid`.
- Surface-like statics need their own runtime handling, not the ordinary sprite path.
- Specialized shaders are benchmark-first. The water pass order comes before cosmetic water work.

Risks to watch: atlas fragmentation in long sessions (defragment, or plan copies with a migration map); too many small
`queue.write_texture` calls (one coalesced queue per frame with hard caps); a compression policy that sprawls (one table
by content id).

## Deferred

- **Terrain metadata in half the VRAM** (the user, 2026-11-01: with the renderer performance work): the smallest
  lossless layout is 2 B a tile instead of 4, -64 MiB for Britannia, for an indirection at the land shader's 63 reads. An
  8-bit index per page does not fit, because a page holds 318 to 859 land ids. A palette per 32 x 32 chunk (at most 117
  ids) keeps height reads direct, and the converter needs no change: the palettes can be built while the pages fill.
  Measured on map0 when z was 8 bits; z now takes 10.
- Full parity with the original clients' time-of-day lighting.
- The network protocol.
- **Wide z protocol extension** for SphereServer ([spec](protocol/wide_z_extension.md)): keep the design with its open
  questions and unverified points; implement nothing yet, on either side (the user, 2026-11-28).
- The editor's UX for sculpting land and painting tiles, and Classic map editing in Dynamapper (option C of the [map
  writers note](agent_notes/proposals/2026-11-01-classic-map-writers.md)): from `.uddp` to a Classic export, or by dirty
  blocks in `MapPlane`, is still to decide.
- **A sidecar for what KR to Classic loses** (materials and subtypes; 9,608 squares on facet 0, 10,013 on 1, 7 on 2,
  2,665 on 3, 1,065 on 4), so that KR to Classic to KR is exact. Until then `uocf-cli facet convert` needs
  `--allow-lossy` (the user, 2026-11-01).

## Suggested Order

1. Run the packages of the first release on a Mac and on Windows with DirectX 12.
2. The defects above, in small validated slices.
3. Placed lights, then the mobiles' hue and equipment.
4. Visual fidelity and EC material checks, regression coverage, export acceptance.
5. Later and deferred work as it becomes due.
