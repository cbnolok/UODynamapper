# Local renderer test control

On Unix, `DYNAMAPPER_CONTROL_SOCKET` opts a process into a private Unix datagram
control endpoint. Normal launches install no socket or polling system. This is
a development transport; Windows builds omit it. Commands are JSON datagrams,
limited to 4096 bytes and eight requests per frame, handled nonblockingly on the
main ECS thread in `MovementActions`.

Commands include `teleport`, `status`, `frame_times`, `capture` and app-only
keyboard/pointer input (`key`, `text`, `pointer`, `click`, `scroll`, `reset_input`),
and the typed runtime switches `preset`, `sources` and `set`, the `reload_land`
check, the placed objects `place_item`, `place_multi`, `spawn_mobile`, `place_light`,
`place_effect`, `move`, `remove`, `clear_mobiles` and `clear_placed`, the requested effects
`play_effect`, `cast_spell` and `clear_effects` and the free camera's
`free_camera_pose` (see below). There is no shell/code
execution or generic settings setter. The owner-only socket refuses occupied
paths; normal resource cleanup only removes the bound inode. Forced termination
may leave a socket, so isolate each run in its own temporary directory.

The UI dialog and endpoint share `controls::teleport::teleport_player` for loaded
map/bounds validation and player/transform updates. Both request visible-chunk
recomputation after success, including same-map teleports. Invalid destinations
leave state untouched. Every map plane in udd_path opens at startup, so a
teleport may change map ([map_switch.md](map_switch.md)); a map whose package is
missing is rejected.

`status` exposes current and previously rendered player positions, elapsed time,
frames counted over the last 500 ms window as `fps` and `frame_ms`, and the running
`total_frames`. Dividing the change in `total_frames` by wall-clock time checks
the rate from outside the app.

`{"command":"frame_times","after":N}` returns the length in microseconds of each
frame after the N-th by the app's own clock (`frame_us`, at most 2048 a reply), the
number of the first of them (`first_frame`) and `total_frames`. The app keeps the
last 8192 frames, so a client that asks again from the last frame it got every few
seconds reads each frame once; a `first_frame` past N + 1 tells that some were
dropped. It shows every hitch of a walk or a switch, where `status` has only the
longest frame of its last window and the counts over 33, 66 and 100 ms, and it
hashes no digest. In Python: `control.FrameTimes`, `control.sample_frame_times` and
`control.frame_time_summary`.

Rendered position equality does not establish completion of texture streaming. The
`art` snapshot reports the collector's map/chunk/instance counts, atlas misses
and pending sprite/ground pages. Its `digest` hashes every collected static
instance in output order without its art page placement, so two runs that
collected the same statics report the same digest however the land and the art
loaded: compare it between a fresh launch and a live switch, or two teleport
orders, to catch a statics cache that kept a chunk built from stale land.
It is kept until the instances change, as the light digests below are: a `status`
after a change hashes them again on the main thread (25-31 ms over Britain's 1.27
million at zoom 25, 2-3 ms each light set), so a client timing frames should not
poll while statics stream in.
`land_invalidated_chunks` counts the cached statics chunks rebuilt so far
because tile atlas cells they read changed (the cost of land arriving after the
statics; a full flush shows as every cached chunk at once), and
`caves_invalidated_chunks` those rebuilt because the caves of cells they read
changed (a cave found or dropped over the map, the player's cave changing; the
player entering or leaving a cave counts every cached chunk with statics), and
`placed_invalidated_chunks` those rebuilt because the placed objects of cells
they read changed (see Placed objects below). A terrain-only wait captured an empty bridge
while its sprite pages were still loading. `control.py wait-ready` now requires
position agreement, submitted metadata and settled art over three stable
snapshots. It has a bounded timeout, whose error names what the scene still waited
for (`control.py readiness` prints the same from one snapshot); it does not fence GPU
completion or shader compilation. Keep actual-frame inspection in the validation workflow.

`status.render` reports the actual active preset, global lighting and effects
uniform values (`light_cover_rule` the cover rule the style's `light_cover` gives,
`player_floor_rule` KR-like's and UOD-Painterly's z-view rule, null in Enhanced and Classic,
`mobile_sharpening` the style's multiplier of each mobile's sharpening from
`runtime_specs/mobiles/Sharpening.kdl`, `covered_sun` the style's share of the
sun's direct light on the statics under a floor or roof);
`status.static_lights.instances` reports collected lights,
`status.client_light_sprites.instances` the KR-like and Enhanced light sprites
left after the light cover (`digest` a hash of every sprite's key, texture, quad
and ceiling: two runs that collected the same sprites report the same one), and `status.z_view` the z-view limit (under the KR
rule `max_z` is the bottom of the layer above the player's, and `roof_layer`
the player's layer, against which each roof is counted from its own cell's
land; null otherwise), `status.cave_surroundings` the setting and
`status.player_cave` the player's cave (its floor z and its cell count; null
out of one, or with Show Only the Player's Floor off). These
read-only snapshots help detect a stale cached preset or an empty collector
without temporarily instrumenting shaders. A positive instance count does not
by itself prove visible mask composition or completion of GPU uploads.

`capture` uses Bevy's native screenshot path, so hidden/off-desktop windows do
not need activation. Existing files/symlinks, relative/non-PNG paths and missing
parent directories are rejected. The reply acknowledges queuing; the Python
client waits for the PNG signature and final IEND before declaring completion.

## Ordered app input

Input requests enqueue at most 256 frames. A PreUpdate system drains one frame
before Bevy's `InputSystems`, publishing both typed input messages and the ordered
`WindowEvent` stream. egui 0.43.1 reads pointer movement/button ordering from the
latter; emitting only `MouseButtonInput` does not reproduce a click correctly.
Taps use separate press/release frames, and modifier presses can remain held
across commands. The client waits for `status.input.queued_frames == 0` before
returning. Screenshot requests reject pending input. `reset_input` cancels queued
actions and releases the controller's already emitted keys/buttons.

The controller must not write `Window::set_cursor_position`: bevy_winit compares
that field with its cached window and calls the OS cursor-warp API. Instead,
`InjectedPointer` and `effective_cursor_position` supply an app-only position to
world movement, cursor inspection/highlighting and click teleporting; egui uses
the ordered cursor message. Neither the primary Window cursor nor its focused
flag is modified. Input coordinates are logical window pixels, validated against
the primary window bounds. Status reports size/scale for screenshot conversion.

Hidden-window UI input also needs egui focus. After input is emitted, the
controller overrides only `EguiInput.focused`, after normal input conversion and
before `BeginPass`. This is input preparation, not UI rendering; dialog systems
remain in `EguiPrimaryContextPass`. The override lasts until `reset_input`, when
egui returns to the actual window focus on its next normal input update.

Named physical keys are layout-independent. Logical text is explicit through
`text` or `key --text`; egui's existing physical-key fallback handles named
navigation/function keys. No external keyboard layout or desktop input is used.

Validation: six focused controller tests pass, including the real egui pointer
conversion, separate tap frames, held-input reset, queue limits and unchanged
Window focus/cursor fields. A native Desktop-4 run exercises the documented CLI:
all four transition-checkbox combinations are saved, Ctrl+G opens GoTo, explicit
field focus plus text/Tab fills `(2518,561,0,0)`, and clicking Teleport applies it.
Scroll and logical `+` input change framing. The UI-driven CC-enabled town frame
exactly matches its previously accepted capture. Actual X11 focus and pointer
readings are identical before/after, and KWin placement/cleanup are verified.
Temporary evidence is `control-input-accepted-evidence.json`, the live command
log and `control-auto-final-*` captures under `/tmp/uodynamapper-ec-followup/`.
The first frame of an opened dialog can be almost transparent during fade-in;
input completion alone does not establish a visually settled UI.

Reusable commands and transport documentation live in
`scripts/dev-helpers/renderer/`. They can drive one preview through multiple
locations without changing startup session state or rebuilding capture hooks.


## Pixel-query readiness

`status.picking` exposes the active physical pixel, request serial, render-seen
and encoded serials, and ready/pending state. Readback is asynchronous; encoded
commands alone do not establish a hit. `control.py wait-pick` checks the injected
pointer's physical pixel and allows the inspector's following update to finish.
A successful empty hit is ready, while map/readback failure stays unready.
Animation can keep another frame pending while a recent matching-view reply is
ready. Changed pointer, camera or content cannot reuse the old view's reply.


## Terrain cursor snapshot

`status.terrain_cursor` reports the logical pointer and optional terrain hit:
`logical` is `[map_x, map_y, original_signed_z, facet]`, `graphic` is the source
map cell, and `world_position` is the continuous rendered triangle point. These
heights intentionally differ on slopes and eased banks. A null hit does not
fabricate a plane destination; inspect `status.terrain` for streaming readiness.
See [the terrain query contract](terrain_cursor_surface.md).


## Runtime switches

Three commands change what a fresh launch would otherwise fix in its settings
files, so one preview can visit several styles, times and sources
(`controls/dev_control/settings.rs`):

- `{"command":"preset","style":"kr","time":"night"}`: the Shading window's
  Render Style and the World Scene window's Time of Day buttons
  (`shading::switch_render_preset`, which stores the
  live slot in the in-memory presets and applies the target, as a click does).
- `{"command":"sources","art":"ec","land":"kr"}`: the preferences' art and land
  texture sources (`cc`/`ec`; `cc`/`ec`/`kr`). The land texture images and every
  terrain chunk's bake follow through `sys_apply_land_texture_source_changes`,
  the statics through `sys_sync_static_art_source`, as after a click.
- `{"command":"set","key":K,"value":V}` for an allowlist with typed values:
  `hide_player`, `player_body`, `player_mount_body` (core, the player's drawn
  body and mount; 0 for none); `show_only_player_floor`, `caves`, `cave_surroundings`, `enable_statics`,
  `animate_static_items`, `effect_display` (`frames`/`particles`/`both`), `effect_frames` (`classic`/`enhanced`), `enable_static_lights`, `show_hidden_multi_parts`, `mobile_in_between_frames` (`off`/`crossfade`/`rife_x2`/`rife_x4`), `mobile_upscale` (`off`/`balanced`/`always`, `span_x2` read as `balanced`; switching remakes the mobiles' frame atlases), `mobile_outline_width` (`one_texel`/`follows_upscale`: an outlined body's line on its 2x frames), `mobile_bc7_quality` (`ultra_fast`/`very_fast`: the GPU encode of the BC7 atlas's in-betweens and upscales; the new profile compiles on a thread of its own, frames already made keep theirs), `mobile_stop` (`half_step_later`/`at_once`), `mobile_walk_pace` (`client_timing`/`match_the_ground`)
  (world_rendering);
  `cc_terrain_transitions`, `ec_terrain_transitions` (graphics);
  `light_cover`, `player_floor_rule`, `land_texture_variation`,
  `mobile_sharpening` (0 to 2, the multiplier of Sharpening.kdl's strengths),
  `covered_sun` (0 to 1, the sun's share under a floor or roof, 1 the open sun)
  (the active style's settings, refused where the
  style has none); and `zoom`
  (clamped range, refused with the free perspective camera, which dollies
  instead). An unknown key, a wrong type or an out-of-range value is an error
  naming the allowed keys or the expected type.

- `{"command":"reload_land"}`: drops every cached map block, the state 60
  idle seconds reach (`sys_evict_idle_land_cache`), and every cached statics
  chunk, so the statics are collected again from the land loaded now. It changes
  nothing a correct cache shows: `status.art.digest` after the scene settles
  again must equal the one before (the harness's `--reload-land-check`). Before
  2026-11-16 the KR client shadows read their ground from those blocks, so a
  rebuild after idling lost the land under them (the river-bank wall of the
  Britain house at 1409,1596).

Each reply has `changed` (false when the value was already in force; no switch
is counted then; always true for `reload_land`), `applied` and `switch_serial`. Freezes in the startup land.toml
(water animation, fog drift) stay in force: every preset slot is loaded frozen
and a preset switch keeps the current water-animation flag. The animated items
are frozen by a setting of no style, `animate_static_items`.

Persistence is the UI's. Preset switches stay in memory (the Shading window
writes land.toml only when it closes, and World Scene when it closes after
changing the time of day or light level; closing the app with one of them open
counts as closing it). A `sources` or `set` change of `Settings`
reaches `cache/settings/` of the process's working directory through the app's
debounced save, as a preference picked in the window does. In a harness or
preview run that directory is the run's own isolated copy; never point a
controlled preview at the user's working directory.

`status.control` reports the applied values: `settings` (the allowlisted world
and graphics keys, both sources, the camera mode), `zoom`, `applied_sources`
(the land source the texture cache uses and the art source the statics were
collected with), `waiting_pipelines` (render pipelines still compiling, counted
in the render world), `switch_serial` and `frames_since_switch`.
`status.terrain.pending_bakes` and `unbuilt_chunks` count land chunks still
waiting for a texture bake or a mesh, `stale_mesh_chunks` those drawn with a
mesh other than the view's (another chunk scale's, while a scale handoff runs,
or another LOD's, until the LOD swap of the frame the zoom changes in), and
`chunk_sync_pending` whether the chunk sync still has spawns, despawns or a
scale handoff queued; `status.terrain.cached_chunks` the chunks the EC terrain
stack cache publishes, and `stack_cache` its texture's `layers` (16 MiB each),
the `chunks` in its pages, the `pages` they take and its `overflowed_chunks`,
which its budget had too few pages for
([ec_terrain_stack_cache.md](ec_terrain_stack_cache.md));
`status.terrain.land_pages` the land page atlas bound (`land/page_atlas.rs`): its
`pages`, those `resident`, its `layers` of `layer_bytes` each, and `pending`, its
pages still being read or uploaded, plus at least one while a land source
switch's atlas loads the view's pages before it replaces the bound one;
`status.render.uniforms_dirty` style
values not yet pushed to the materials, and `status.render.fog_clouds` the
fog's cloud settings (its fourth value is the drift, which the harness freezes).

`control.py wait-ready` adds a switch's readiness to the scene's: at least
`MIN_FRAMES_AFTER_SWITCH` frames since the last switch, no waiting pipelines, no
pending bakes, no dirty uniforms and applied sources equal to the requested
ones (art only while statics are drawn). Every view, switched or not, also
waits for its land (`control.py land_settled`): no unbuilt or stale chunk and
no chunk sync pending. Without it, a capture right after a zoom change could
show the chunks of the scale before, which a scale handoff keeps for some
frames, and the LOD of the views before, which the LOD swap replaced only at its
next run, up to a quarter of a second later (2026-12-08; it runs in the frame of
the zoom's change since 2026-12-10). The stable
fingerprint also covers the static-light and light-sprite counts, the z-view
and the switch serial. This is
still not a GPU fence: discard the first capture after a switch and require two
identical frames, as after a launch.

It waits for the particle effects too: `status.effects` (`EffectCounts`,
`render/effects/world.rs`) has `loading` true from the moment they are wanted
(`effect_display` not on `frames`, Enhanced art) until their package is read and the
items' effects are prepared. Its other fields count the last frame: `anchors` the
statics of the chunks in view that play one, `variants` and `simulations` those
of them in the view, `copies`, `draws` and `triangles` what is drawn. `playing`
follows `animate_static_items`. `requests` counts the requested effects (see
below), `placed` the placed ones that play near the view, and
`requests_waiting` those of both that are not loaded yet, which `wait-ready`
waits for as well.

## Test mobiles

The player is the one mobile the app draws, and the regression harness hides it.
For draw-order checks of other bodies at chosen cells (`input/dev_control.rs`,
2026-11-26; through the placed objects' store since 2026-12-23):

- `{"command":"spawn_mobile","x":1409,"y":1596,"z":30,"body":12,"mount":0,"facing":3}`:
  places a standing mobile of `body` on the mount body `mount` (0 for none),
  facing 0 (north, UO y - 1) clockwise to 7 (north-west), drawn with the player's
  art source, sharpening and upscale settings. Optional `hue` (0 for none; kept,
  not drawn yet) and `map` (the player's when left out). The reply is
  `{"ok":true,"id":N}`, the placed id `move` and `remove` take. The mobile is an
  object of the store, as a scene file's `mobiles` row is (see Placed objects
  below): the mobile mirror (`render::mobiles::mirror`) keeps an entity for it
  while its cell lies within a chunk (`MOBILE_MIRROR_MARGIN_CHUNKS`) of the land
  in view on the map shown, and spawns it again when the view comes back after a
  teleport away. A body of 0, a facing past 7, a cell outside the map or a z
  outside its band is refused with the store's message.
  Optional `"clip_secs": 0.35` holds it that many seconds into its standing clip
  (0 when left out; negative or infinite is refused). The store
  keeps the clip time with the mobile (`PlacedKind::Mobile`), so a `move` keeps
  it. A placed mobile is held (`MobileHeldClip`): its clock never runs, so every
  capture shows one frame, and each layer shows its 2x frames as soon as they are
  ready, where a playing body switches only as its sequence starts over. A mobile
  kept across a source or preset switch keeps the cycle and 2x choices it made
  before: clear and spawn again for a capture that must match a fresh launch.
- `{"command":"clear_mobiles"}`: removes every mobile the control channel placed,
  in one change, and nothing else. The reply is `{"ok":true,"removed":N}`.

At most `MAX_MOBILE_INSTANCES` frames (64; a mount and its rider are two, an
upscaled frame wider than a page one per part) are drawn at once. The player's
mobile takes its frames first when it is drawn, then the mobiles on the land
chunks in view, nearest the player first and by placed id on a tie, then those
in the mirror's margin; a mobile is drawn whole or not at all. The mobiles past
the cap are left out, with a warning in the log and the game window as a frame
first leaves out some on the land chunks in view, which reach a little past the
window's edges ("N mobiles near the view are not drawn: at most 64 frames are
drawn at once"), again only after a frame that left out none.

`status.mobiles` (`MobileDrawProgress`, 2026-11-27) reports the last draw:
`mobiles` (those with an appearance, the player's when shown), `instances` (the
frames drawn), `dropped` (the mobiles on the land in view left out past the
cap), `mirrored` (the store's mobiles the mirror keeps as entities) and
`waiting_layers` (layers whose clip still decodes, whose in-between sequence is
still to come, or that want 2x frames not shown yet).
`wait-ready` waits for `waiting_layers` 0 and keeps `mobiles` in its stable
fingerprint. The status can be a frame old: after a spawn, wait for
`total_frames` to move on and for `mobiles` to count the spawned ones, then
discard the first capture, as the regression harness does (`place_mobiles`).

## Placed objects

Items and multis placed over the map (`world::placed`, 2026-12-23) draw as statics do: each chunk that reads their
cells is built again, in the background, a multi's parts before the map's statics of their block and items after them,
and the cursor inspector lists their tiles as `placed #<id> <source> flags 0x<byte>`; a picked part adds a line naming
its multi, `multi 0x<id> placed #<id> <source> at <x>,<y>,<z> hue 0x<hue>`, in `status.cursor_inspect` too. The
commands go through the same store as every other source, so they are checked the same way and refused with the same
messages:

- `{"command":"place_item","graphic":3821,"x":2111,"y":790,"z":0}`: places the item `graphic` at that cell and z.
  Optional `hue` (0 for none), `flags` (the protocol's byte, 0 when left out; 0x80 hidden draws it in the hidden hue
  0x038E) and `map` (the player's when left out). The reply is `{"ok":true,"id":N}`; ids count up from 2^32, past
  the ids a server gives.
- `{"command":"place_multi","id":100,"x":1430,"y":1700,"z":0}`: places the multi `id` of `multis.uddp` (`udd-cli pack
  pack-multis`) anchored at that cell and z, each part at the anchor plus its offsets; the parts the client never draws
  show only with `show_hidden_multi_parts`. Optional `hue` (0 for none), which every part takes, and `map` (the
  player's when left out). The reply is `{"ok":true,"id":N}`, the placed id `move` and `remove` take. Every part,
  drawn or not, must land inside the map and its z band.
- `{"command":"move","id":N,"x":2112,"y":790,"z":0}`: moves the object `id`, of any kind and source; optional `map`
  (its own when left out). It goes on top of its cell's equals, even where it was. The reply is `{"ok":true}`.
- `{"command":"remove","id":N}`: removes the object `id`, of any kind and source. The reply is `{"ok":true}`.
- `spawn_mobile` and `clear_mobiles` place and clear mobiles, objects without tiles (see Test mobiles above).
- `{"command":"place_light","light_id":1,"x":1430,"y":1700,"z":0}`: places the `light.mul` light `light_id` on that
  cell and z, an object without tiles, as a scene file's `lights` row does ([docs/scene_files.md](../scene_files.md)).
  Optional `hue` (0 for none: its own colour), `intensity` (above 0 and at most 4, 1 when left out), `texture` (one
  of the Enhanced light textures `tex_aux_ec.uddp` holds) and `scale` (0.25 to 8), which Enhanced, KR-like and
  UOD-Painterly draw in place of the light id's (`LightIdSprites.kdl`), and `map` (the player's when left out).
  Classic draws `light_id`. The reply is `{"ok":true,"id":N}`, the placed id `move` and `remove` take.
- `{"command":"place_effect","effect":6571,"x":1430,"y":1700,"z":0}`: places an effect on that cell and z, an object
  without tiles, as a scene file's `effects` row does ([docs/scene_files.md](../scene_files.md)): it plays again and
  again while it is near the view. `effect` is the animated item, `parteffect` the particle effect in a packet's
  numbering; one of the two is needed. Optional `hue` (the hue drawn, 0 for none, unlike `play_effect`'s),
  `duration` (ticks of 50 ms, 0 for none given), `render_mode` (0 to 7), `every` (the seconds from one start to the
  next, 0.1 to 3600; without it the effect starts again when it is over) and `map` (the player's when left out). With
  `"flight":{"x":1438,"y":1700,"z":0,"speed":7}` the item flies there, and with `"explode_parteffect":4019` in it an
  explosion follows, 0 for the explosion's own particles; `parteffect` and `duration` change nothing for a flight.
  The reply is `{"ok":true,"id":N}`, the placed id `move` and `remove` take; a move takes the flight's end along.
- `{"command":"clear_placed"}`: removes every object the control channel placed, its mobiles too, in one change. The
  reply is `{"ok":true,"removed":N}`.
- `{"command":"load_scene","path":"/abs/scene"}`: loads a scene folder at once, in place of the one loaded
  ([docs/scene_files.md](../scene_files.md)). The reply lists each map file of it:
  `{"ok":true,"maps":[{"map":0,"objects":42,"base":"world"},{"map":1,"error":"..."}]}`. A folder that is not one, or
  holds none of `map0.kdl` to `map5.kdl`, is refused and leaves the scene loaded as it was; so is every folder in a
  webmap export. The folder becomes the session's, loaded again at the next start, and is watched: a saved file is
  read again within a second, changing only its edited rows.
- `{"command":"unload_scene"}`: removes the scene's objects and shows every map's statics again. The reply is
  `{"ok":true}`.

A change that cannot be drawn changes nothing and replies `{"ok":false,"error":"..."}`: the map data still loading, a
map not open or without statics, a cell outside the map, a z outside the map's band (`z 128 is outside map 0's
-128..=127`), a graphic past tiledata's items, a multi `multis.uddp` lacks (or no `multis.uddp`), a multi's part outside
the map or its band, a light `world_lights.uddp` lacks (or no `world_lights.uddp`), an intensity, texture or scale
outside its range, an effect with nothing to show or a value outside its range, more than 2,097,152 placed tiles on the
map (`MAX_PLACED_TILES_PER_MAP`: an item is one tile, a multi one per part, every source's together, a scene's
included), an unknown id. Of equal tiles on one cell and z, the one placed or moved last draws on top.

`status.placed` gives `objects`, how many are placed, `items`, `multis`, `mobiles`, `lights` and `effects`, how many of
each kind, and `revision`, which each change moves on, a scene file's save included. `status.scene` gives `folder`, the
folder loaded (null for none), `errors`, each map file's, and `maps`, each map file with its `objects` and `base`, or
its `error`, as `load_scene` replies; a refused `load_scene` says why in its reply alone.
A change of an item or a multi shows once the chunks reading its cells are built again:
until then they draw as they were, so a moved object can show in both places, or in neither, for a few frames. After a
change, wait for its revision to show in `status.placed`, then for `control.py wait-ready`, which waits for those
builds as for any other; capture after it, not after the reply. A scene's `land` base, switched by a save, rebuilds
every chunk of its map the same way; it moves no placed revision, so wait for the map's `base` in `status.scene.maps`.
A mobile's change shows from the next frame's mirror; wait for `status.mobiles` as after a `spawn_mobile`. A mobile's
place, move or removal marks no block in the map's change log, so no static chunk, light scan or cache is built again;
only the store's revision moves. A light's change marks its block there, as an item's does: the light scans read the
block again from the next frame, and the static chunks reading it are built again, so wait for `control.py wait-ready`
as after an item's. An effect's change marks no block, as a mobile's: it shows from the next frame, once it is loaded.
Wait for `status.effects.placed`, how many play near the view, then for `wait-ready`. The effects move, so two captures
are equal only with `animate_static_items` off, which holds each at one age.

## Requested effects

Effects played once, as a server asks for them with the packets 0x70, 0xC0 and 0xC7 (`world::effect_request`,
`render::effects::requests`, 2026-12-30). They play on the player's map:

- `{"command":"play_effect","kind":"on","parteffect":5052,"target":"player"}`: plays one effect. `kind` is `on` (on an
  object, which it follows), `at` (at a cell, or at the present cell of an object), `moving` (from `source` to
  `target`; the other kinds take no `source`) or `lightning`. An end is `"player"`, `{"id":N}`, a placed mobile, or
  `{"x","y","z"}`. The other fields are the packet's, all 0 when left out: `effect`, the animated item, which the
  packets call its item; `parteffect`, the particle effect, which they call the effect; `speed`, `duration` (ticks of
  50 ms), `explode` (1 explodes, 2 flies back), `hue`, `render_mode` and `explode_parteffect`; and `fixed_direction`
  (false). The numbers are a packet's too: `parteffect` is one more than the entry of `effects_ec.uddp`, `hue` one
  less than the hue drawn. The reply is `{"ok":true,"id":N}`, with a `note` when it shows nothing. With Classic art,
  or while `effect_display` is `frames`, the frames of its `effect` show, turned to where a `moving` one flies, or the
  lightning's; with Enhanced art and `particles` its particles, of an arrow in flight also the frames, with `both` the
  particles over the frames. A `parteffect` without an `effect` shows its particles with Enhanced art whatever is set
  ([every case](../dev_wiki/rendering/PARTICLE_EFFECTS.md#what-shows-for-a-request)).
- `{"command":"cast_spell","spell":18,"target":{"id":N}}`: plays a spell of `runtime_specs/effects/Spells.kdl`, the
  hands of the caster first. Optional `source`, the caster (the player when left out), and `target` (the caster). The
  reply is `{"ok":true,"name":"Fireball","ids":[N,N]}`, one id for each effect.
- `{"command":"clear_effects","id":N}`: takes the effect `id` away at once, or every requested one without an `id`. The
  placed effects stay. The reply is `{"ok":true,"removed":N}`.

With `hold_secs` (0 to 60) `play_effect` and `cast_spell` show the effect as it is at that age, still, until it is
cleared; equal requests give equal pictures. A flight, what follows it and a spell's delay count in the age: hold a
fireball at several ages to see it on its way and exploding. An effect without it plays by its own clock, also while
`animate_static_items` is off, and goes when its last particle is gone; one that loops goes after its `duration`, or
stays until it is cleared or its object is removed. A flight whose target is removed ends where that last was, and
explodes there. At most 64 play at once (`MAX_ACTIVE_EFFECTS`): the oldest goes for a new one. A teleport on the same
map leaves them, one to another map takes them away. A change of style starts them over.

The first effect that needs particles loads the package, which takes a moment; what it asks for starts when it is
loaded. In Python the harness's fixtures and the scripted capture's plans take a list of `effects`.

## Free camera poses

`{"command":"free_camera_pose","position":[1409.5,6,1596.5],"turn":[30,-10,0]}` puts the free camera exactly where a
check needs it, in either projection. The free camera is a preference (`[window] free_camera`); without it the command
is refused. `position` is in world units: the map's x, the height (4/44 a z unit) and the map's y. The camera looks
along the isometric view turned by `turn`, the yaw, pitch and roll in degrees about its own axes, in that order, as its
keys turn it; or at the point `look_at` instead; or, with neither, along the isometric view itself.

A pose counts as a runtime switch, so `wait-ready` waits for the frames after it. The land and the statics stream in
around the camera, but `position` and `rendered_position` in `status` stay the player's: teleport near the pose first.
A view that looks at the sea or past the map holds no statics, which readiness takes for a scene nobody has collected
yet: wait with `control.wait_for_scene(..., empty_view=True)`.

Turned and low views show what the fixed view cannot: depths that tie, cards the near plane cuts, lights clipped by the
wrong static. The regression harness captures them as fixtures with a `pose`
([renderer-reference-validation](../../skills/renderer-reference-validation/SKILL.md)).
