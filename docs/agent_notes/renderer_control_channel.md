# The renderer control channel

What the control socket's commands and replies mean, and where they mislead. The
[helpers' README](../../scripts/dev-helpers/renderer/README.md) lists every command, its fields and its `control.py`
form; the protocol is `ControlCommand` in `dynamapper/src/input/dev_control.rs`.

On Unix, `DYNAMAPPER_CONTROL_SOCKET` makes a launch open a private datagram socket, readable by its owner only. Without
the variable there is no socket and no polling system; Windows builds leave the transport out. Commands are read on the
main thread in `MovementActions`, eight a frame at most, 4096 bytes each. Nothing executes code, and there is no
generic settings setter. The socket refuses an occupied path and removes only the file it bound; a killed process leaves
its socket, so each run gets its own directory.

A teleport takes the path of the UI's dialog (`crate::world::teleport::teleport_player`): bounds and map are checked, an
invalid destination changes nothing, and a valid one recomputes the visible chunks even on the same map. It may change
map, since every plane in `udd_path` is open from the start ([map_switch.md](map_switch.md)).

## What status proves

- **Position.** `rendered_position` equal to `position` does not mean that anything has streamed in.
- **Rate.** `fps` and `frame_ms` count the frames of the last 500 ms window. The change of `total_frames` over
  wall-clock time checks the rate from outside.
- **`frame_times`** gives each frame's length in microseconds (`frame_us`, 2048 a reply at most) and the number of the
  first (`first_frame`). The app keeps the last 8192 frames: ask again from the last one received, and a `first_frame`
  past `after` + 1 tells that some were dropped. It hashes no digest, so it is the command to time with.
- **`art.digest`** hashes every collected static in output order without its place in the art pages, so equal statics
  give equal digests whatever order they loaded in. Compare it between a fresh launch and a live switch, or two teleport
  orders, to catch a chunk built from stale land. It is hashed again on the main thread by the first `status` after a
  change: 25-31 ms over Britain's 1.27 million statics at zoom 25, and 2-3 ms for each light set. **Do not poll
  `status` while timing frames as statics stream in.**
- **Rebuilds.** `land_invalidated_chunks` counts the statics chunks rebuilt because tile atlas cells they read changed,
  `caves_invalidated_chunks` because the caves over them did, `placed_invalidated_chunks` because placed objects did.
  A full flush shows as every cached chunk at once; so does the player entering or leaving a cave.
- **`render`** holds the values in force, not those of the preset file. `light_cover_rule` is the rule the style's
  `light_cover` gives, and `player_floor_rule` is null in Enhanced and Classic.
- **`static_lights`, `client_light_sprites`** count what was collected, and what the light cover left. A positive count
  proves neither a visible light nor a finished upload.
- **`z_view`** under the KR rule: `max_z` is the bottom of the layer above the player's, and `roof_layer` the player's
  layer, against which each roof is counted from its own cell's land.
- **`effects`** (`EffectCounts`, `render/effects/world.rs`): `loading` is true from the moment particle effects are
  wanted (`effect_display` not on `frames`, Enhanced art) until their package is read and the items' effects are
  prepared. `playing` follows `animate_static_items`. `requests` counts the [requested](#requested-effects) effects,
  `placed` the placed ones that play near the view, `requests_waiting` those of both that are not loaded yet. The rest
  counts the last frame: `anchors` the statics of the chunks in view that play one, `variants` and `simulations` those
  of them in the view, `copies`, `draws` and `triangles` what is drawn.
- **`player_cave`** is null out of a cave, and also with Show Only the Player's Floor off.
- **`terrain_cursor`** gives both heights of a hit, which differ on slopes and eased banks: `logical` is the map cell
  and its original z, `world_position` the point on the triangle drawn. A null hit means no terrain only once the scene is
  ready ([terrain_cursor_surface.md](terrain_cursor_surface.md)).

### Land fields

| `status.terrain` | Counts |
|---|---|
| `metadata_revision`, `submitted_metadata_revision`, `metadata_pending` | tile metadata; equal revisions with nothing pending mean it was submitted |
| `pending_bakes`, `unbuilt_chunks` | chunks that wait for a texture bake or a mesh |
| `stale_mesh_chunks` | chunks drawn with the mesh of another chunk scale or LOD than the view's |
| `chunk_sync_pending` | whether spawns, despawns or a scale handoff are queued |
| `cached_chunks`, `stack_cache` | the EC terrain stack cache: chunks published, `layers` of 16 MiB, `pages`, `overflowed_chunks` ([ec_terrain_stack_cache.md](ec_terrain_stack_cache.md)) |
| `land_pages` | the land page atlas; `pending` stays at least 1 while a source switch loads its new atlas |

### What wait-ready waits for

`control.py wait-ready` wants three equal snapshots in a row in which:

- both positions agree, and the tile metadata is submitted;
- the land draws the view's chunks alone, each with the view's mesh, and no land page loads;
- the statics have no missing or pending page and no build in the background;
- no mobile layer waits (`mobiles.waiting_layers`);
- the particle effects wanted are loaded, and so are the requested and placed ones (`effects.loading`,
  `effects.requests_waiting`);
- after a switch: 5 frames have passed (`MIN_FRAMES_AFTER_SWITCH`), no pipeline compiles (`control.waiting_pipelines`),
  no uniform is unsent (`render.uniforms_dirty`), and the sources in use are the ones asked for.

**It is not a GPU fence.** After a launch or a switch, discard the first capture and require two identical frames. A
view with no statics in it, such as open sea, never counts as ready: wait with
`control.wait_for_scene(..., empty_view=True)`.

### Picking

`status.picking` follows an asynchronous readback: the pixel asked for, its request serial, and the serials the render
world has seen and encoded. An encoded query is not a hit yet. `wait-pick` checks the injected pointer's physical pixel
and allows the inspector one more update. An empty hit is ready; a failed readback stays unready. In an animated scene a
newer query can be pending beside a ready reply. A changed pointer, camera or content never reuses the old reply.

## Captures

`capture` uses Bevy's own screenshot, so a window on another desktop needs no activation. The reply says only that the
capture is queued; `control.py` waits for the PNG's final chunk. One capture is pending at a time, and none is taken while
input is queued.

## App input

Input goes to Bevy's messages and never to the desktop.

- **egui reads the ordered `WindowEvent` stream** (bevy_egui 0.43.1). Sending only `MouseButtonInput` does not make a
  click, so the injector writes both, one queued frame per update, in `PreUpdate` before `InputSystems`.
- **The pointer must not go through `Window::set_cursor_position`**: bevy_winit compares that field with its cached
  window and moves the desktop's real cursor. World code reads `InjectedPointer` through `effective_cursor_position`.
- **An unfocused window's egui ignores keys.** After the first input the controller sets `EguiInput.focused`, after egui's
  input conversion and before `BeginPass`, until `reset_input`. `Window.focused` stays as it is.
- **An empty queue is not a settled UI.** The first frame of an opened dialog is almost transparent, and settings are
  saved after a delay.

## Runtime switches

`preset`, `sources` and `set` change what a launch fixes in its settings files, through the code of the matching UI
control (`dynamapper/src/input/dev_control/settings.rs`), so one preview can visit several styles, times and sources.
The reply's `switch_serial` counts the changes; a value already in force counts none.

- What a launch froze in `land.toml` (the water's animation, the fog's drift) stays frozen through a preset switch. The
  animated items belong to no style: freeze them with `animate_static_items`.
- Presets stay in memory; the UI writes them only when its window closes. A change of a preference is saved, after a
  delay, into `cache/settings/` of the process's working directory. **Never point a controlled preview at the user's own
  directory.**
- `status.control` shows the values asked for (`settings`) and the sources in use (`applied_sources`).
- `mobile_upscale` rebuilds the mobiles' frame atlases. With `mobile_bc7_quality` the new encoder compiles on its own
  thread, and frames already made keep theirs.
- `reload_land` drops the cached map blocks, as 60 idle seconds do, and the cached statics. A correct cache shows the same
  `status.art.digest` once the scene is ready again; the regression harness checks that with `--reload-land-check`.
- `whole_pixel_camera` (`[world_rendering]`, on by default, the Options' "Move the Map in Whole Pixels") moves the
  orthographic view by under a pixel each frame so the map's origin falls on a pixel corner; the camera's transform stays
  as the follow or a `free_camera_pose` sets it. The follow camera's player is drawn with the view, and picking reads the
  view drawn. Set it to `false` to compare against the smooth view, for example in recordings of the walking shimmer
  (`skills/renderer-scripted-capture`). Views already on whole pixels, as zoom 1 at a cell's centre, draw the same.

## Test mobiles

`spawn_mobile` puts a standing mobile at a cell, for checks of the draw order: the regression harness hides the player
and places these. It is an object of the placed store, as a scene file's `mobiles` row is.

- **It is held.** Its clock never runs, so every capture shows one frame, `clip_secs` into its standing clip (0 when left
  out). Its layers show their 2x frames as soon as those are ready; a playing body waits for its sequence to start over.
- **It keeps old choices.** A mobile kept across a preset or source switch keeps the cycle and 2x frames it had. Clear and
  spawn again when the capture must match a fresh launch.
- **It exists near the view only.** The mirror (`render::mobiles::mirror`) keeps an entity while the cell lies within one
  chunk (`MOBILE_MIRROR_MARGIN_CHUNKS`) of the land in view, and spawns it again when the view returns.
- **At most 64 frames are drawn at once** (`MAX_MOBILE_INSTANCES`). A mount and its rider are two, an upscaled frame wider
  than a page is one per part. The player's mobile takes its frames first, then the mobiles on the land chunks in view,
  nearest the player first, then those of the mirror's margin; each is drawn whole or not at all. The mobiles past the cap
  are left out, with one warning per crowding.

`status.mobiles` reports the last draw: `mobiles` with
an appearance, `instances` drawn, `dropped` (on the land in view, past the cap), `mirrored` entities, and
`waiting_layers`, whose clip, in-betweens or 2x frames are still to come. **It can be one frame old.** After a spawn,
wait until `total_frames` has moved on and `mobiles` counts the new ones, then discard the first capture.

## Placed objects

Items, multis, mobiles, lights and effects go through the one store every source shares (`world::placed`), so the
commands are checked and refused as a scene file's rows are.

- **Ids** of this channel count up from 2^32, past those a server gives. `move` and `remove` take an object of any source.
- **Order.** Of equal tiles on one cell and z, the one placed or moved last draws on top, even when moved to where it was.
  A multi's parts come before the map's statics of their block, items after them.
- **A placed effect** has no tiles. It plays again and again while it is near the view, as a scene file's
  [`effects` row](../scene_files.md#effects) does. `parteffect` is a packet's number, but `hue` is the one drawn, unlike
  `play_effect`'s. `parteffect` and `duration` change nothing for a flight, and a `move` takes the flight's end along.
- **Parts the client never draws** show only with `show_hidden_multi_parts`. Every part, drawn or not, must land inside the
  map and its z band.
- **Refusals** change nothing: map data still loading, a map not open or without statics, a cell or z outside the map
  (`z 128 is outside map 0's -128..=127`), an unknown graphic, multi or id, a body of 0, a facing past 7, a negative
  `clip_secs`, a light that `world_lights.uddp` lacks, an intensity, texture or scale outside its
  range, an effect with nothing to show or a value outside its range, or more than 2,097,152 placed tiles on a map
  (`MAX_PLACED_TILES_PER_MAP`: one an item, one a multi's part, all sources together).
- **The inspector** lists the tiles as `placed #<id> <source> flags 0x<byte>`, and names a picked part's multi, in
  `status.cursor_inspect` too.

`load_scene` makes the folder the session's: it is watched, a saved file is read again within a second, and the next
start loads it again ([scene_files.md](../scene_files.md)). A folder without `map0.kdl` to `map5.kdl` is refused and leaves
the loaded scene as it was; a webmap export refuses every folder. `status.scene` lists the files as `load_scene` does, but
a refused load shows only in its reply.

**A reply does not mean the change is drawn.** The chunks over an item or multi are rebuilt in the background, and until
then a moved one can show in both places or in neither. Wait for the new `status.placed.revision`, then for `wait-ready`.
A scene's `base`, switched by a save, moves no revision: wait for the map's `base` in `status.scene.maps`. A mobile shows
from the next frame's mirror: wait as after a spawn. Its changes move the store's revision and rebuild nothing else. A light's
change marks its block as an item's does: wait as for an item. An effect's marks none: it shows from the next frame, once
it is loaded. Wait for `status.effects.placed`, then for `wait-ready`. The effects move, so two captures are equal only
with `animate_static_items` off, which holds each at one age.

## Requested effects

`play_effect` and `cast_spell` play effects once, as a server asks for them with the packets 0x70, 0xC0 and 0xC7
(`world::effect_request`, `render::effects::requests`), on the player's map.

- **The numbers are a packet's**: `parteffect` is one more than the entry of `effects_ec.uddp`, `hue` one less than the
  hue drawn. `effect` is the animated item, which the packets call the item.
- **What shows** depends on the art and on `effect_display`
  ([every case](../dev_wiki/rendering/PARTICLE_EFFECTS.md#what-shows-for-a-request)). The reply has a `note` when the
  effect shows nothing.
- **Held still.** With `hold_secs` (0 to 60) the effect stands at that age until it is cleared, and equal requests give
  equal pictures. A flight, what follows it and a spell's delay count in the age: hold a fireball at several ages to see
  it on its way and exploding.
- **Playing.** Without `hold_secs` an effect has its own clock, which runs also with `animate_static_items` off, and it
  goes when its last particle is gone. One that loops goes after its `duration`, or stays until it is cleared or its
  object is removed. A flight whose target is removed ends where that last was, and explodes there.
- **At most 64 play at once** (`MAX_ACTIVE_EFFECTS`); the oldest goes for a new one.
- **A teleport** on the same map leaves them, one to another map takes them away. A change of style starts them over.
- **The first effect that needs particles loads the package.** What it asks for starts when that is done.

The harness's fixtures and the scripted capture's plans take a list of `effects`, played through these commands.

## Free camera poses

`free_camera_pose` puts the free camera exactly where a check needs it, in either projection. It needs the preference
`[window] free_camera`. `position` is in world units: the map's x, the height (4/44 a z unit) and the map's y. The camera
looks along the isometric view turned by `turn` (yaw, pitch and roll in degrees about its own axes, in that order), or at
the point `look_at`; not both.

A pose counts as a switch for `wait-ready`. Land and statics stream in around the camera, but both positions in `status`
stay the player's: teleport near the pose first.

Turned and low views show what the fixed view cannot: depths that tie, cards the near plane cuts, lights clipped by the
wrong static. The regression harness captures them as fixtures with a `pose`
([renderer-reference-validation](../../skills/renderer-reference-validation/SKILL.md)).
