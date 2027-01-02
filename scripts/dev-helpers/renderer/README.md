# Driving a running preview

Scripts that steer a running Dynamapper over a local socket, compare its captures and time it. `control.py` moves
the player, switches styles and settings, places items, multis, mobiles, lights and effects, plays spells, sends keys
and clicks and captures PNGs, all without activating the window. This file lists every command; the
[control channel note](../../../docs/agent_notes/renderer_control_channel.md) explains what the replies prove and
where they mislead.

| Script | What it does |
|---|---|
| `control.py` | sends one command, or waits until the scene is ready |
| `compare_frames.py` | checks two frames for equality, whole or where they overlap |
| `seam_stats.py` | measures discontinuities at the borders of exported tiles |
| `benchmark.py`, `pass_timings.py` | sample the frame rate at several places, and the GPU passes with it |
| `shader_settings_audit.py` | measures what each preset setting changes on screen ([note](../../../docs/agent_notes/shader_settings_audit.md)) |
| `krlike_reference_tuning.py` | measures KR-like against the KR client's screenshots ([note](../../../docs/agent_notes/krlike_reference_tuning.md)) |

For timings with launches of their own, GPU time per pass, CPU per thread and before/after reports, use the
[renderer-profiling skill](../../../skills/renderer-profiling/SKILL.md) instead of `benchmark.py`. For a scripted
tour with recordings, use the [renderer-scripted-capture skill](../../../skills/renderer-scripted-capture/SKILL.md).
Checks of packages, GPU features and codecs are in [udd-devtools-cli](../../../tools/udd-devtools-cli/README.md).

## Start a preview that listens

The socket exists on Unix only, and only when `DYNAMAPPER_CONTROL_SOCKET` names a fresh absolute path at launch. Give
each run its own directory with its own copy of the settings: switched preferences are saved there. The
[kde-x11-preview skill](../../../skills/kde-x11-preview/SKILL.md) keeps the window off the desktop in use:

```sh
DYNAMAPPER_CONTROL_SOCKET=/tmp/my-preview/control.sock \
  python3 skills/kde-x11-preview/scripts/preview.py \
  --desktop 'Desktop 4' --display :1 --cwd /tmp/my-preview --seconds 120 \
  -- /path/to/dynamapper
```

Then, from another terminal:

```sh
ctl() { python3 scripts/dev-helpers/renderer/control.py --socket /tmp/my-preview/control.sock "$@"; }
ctl teleport 2518 561
ctl wait-ready
ctl capture /tmp/my-preview/transition.png
ctl preset kr night
ctl wait-ready
```

`--timeout SECONDS` (30 by default) bounds every wait and goes before the command.

## Commands

A command is one JSON object in one datagram, at most 4096 bytes: `{"command":"teleport","x":2518,"y":561,"z":0,"map":0}`.
The reply is `{"ok":true,...}`, or `{"ok":false,"error":"..."}` when nothing was done. Unknown commands and fields are
refused. A `?` marks a field that may be left out.

The commands with a `control.py` form are sent with it. The others (marked "JSON only") go through its Python function:

```sh
PYTHONPATH=scripts/dev-helpers/renderer python3 -c "
import control
print(control.request('/tmp/my-preview/control.sock',
                      {'command': 'place_item', 'graphic': 3821, 'x': 2111, 'y': 790, 'z': 0}, 30))"
```

### Look and capture

| Command | `control.py` | What it does |
|---|---|---|
| `status` | `status` | the state of the app: see [What status reports](#what-status-reports) |
| `frame_times` `after` | `frame-times SECONDS` | the length of every frame after the `after`-th |
| `capture` `path` | `capture PATH` | saves the window as a PNG at an absolute path; the folder must exist, the file must not |
| `teleport` `x y z map` | `teleport X Y [--z Z] [--map M]` | moves the player; refused outside an open map |
| `free_camera_pose` `position turn? look_at?` | `free-camera-pose X HEIGHT Y [--turn YAW PITCH ROLL \| --look-at X HEIGHT Y]` | puts the free camera (`[window] free_camera`) at world units and degrees ([details](../../../docs/agent_notes/renderer_control_channel.md#free-camera-poses)) |

`control.py` adds commands of its own, made of `status` requests:

- `wait-ready`: waits until the scene is ready to capture. Run it after every teleport, switch or placement. When it
  runs out of time, its error names what the scene still waited for.
- `readiness`: the same list from one snapshot, such as `{"ready": false, "waits_for": ["pending_pages 3"]}`.
- `wait-pick`: after a `pointer` command, waits until the object under the pointer is known. Turn the inspection or
  highlighting on first; without it nothing is looked up.
- `frame-times SECONDS`: prints the mean, the 50th, 95th and 99th percentile and the longest frame, how many took over
  33, 66 and 100 ms, and the twelve longest of those at least twice the median, each with the second it came at. Python
  scripts read the single lengths with `control.FrameTimes`.

`capture` returns once the PNG is complete. Discard the first capture after a launch or a switch.

### Switch styles and settings

| Command | `control.py` | What it does |
|---|---|---|
| `preset` `style time` | `preset kr night` | the render style (`classic`, `enhanced`, `kr`, `painterly`) and the time of day (`morning`, `afternoon`, `night`, `cave`) |
| `sources` `art land` | `sources ec kr` | the texture sources: art `cc` or `ec`, land `cc`, `ec` or `kr` |
| `set` `key value` | `set zoom 1.5` | one setting of the list below; on the command line a bare word is a string |
| `reload_land` | `reload-land` | drops the cached map blocks and statics, to check that they are built again the same |

Preset switches stay in memory. The preferences among the others are saved into `cache/settings/` of the preview's
working directory. The reply's `changed` is false when the value was already in force.

| `set` key | Values |
|---|---|
| `zoom` | 0.25 to 50; refused with the free perspective camera |
| `hide_player` | true, false |
| `player_body`, `player_mount_body` | a body number, 0 for none |
| `enable_statics`, `animate_static_items`, `enable_static_lights`, `show_hidden_multi_parts` | true, false |
| `effect_display` | `frames`, `particles`, `both`: how effects are drawn with Enhanced art |
| `effect_frames` | `classic`, `enhanced`: whose pictures those frames are |
| `show_only_player_floor`, `player_floor_building_only`, `clip_mobiles_under_roofs` | true, false |
| `caves` | `hidden_until_entered`, `drawn_over_map` |
| `cave_surroundings` | `dimmed`, `black` |
| `cc_terrain_transitions`, `ec_terrain_transitions` | true, false |
| `mobile_in_between_frames` | `off`, `crossfade`, `rife_x2`, `rife_x4` |
| `mobile_upscale` | `off`, `balanced`, `always` |
| `mobile_outline_width` | `one_texel`, `follows_upscale` |
| `mobile_bc7_quality` | `ultra_fast`, `very_fast` |
| `mobile_stop` | `half_step_later`, `at_once` |
| `mobile_walk_pace` | `client_timing`, `match_the_ground` |
| `whole_pixel_camera` | true, false: the orthographic camera draws the map on whole screen pixels |
| `light_cover` (active style) | `uod`, `classicuo`, `clients` |
| `player_floor_rule` (KR-like and UOD-Painterly) | `classicuo`, `kr` |
| `land_texture_variation` (all styles but Classic) | true, false |
| `mobile_sharpening` (active style) | 0 to 2, multiplies the strengths of `runtime_specs/mobiles/Sharpening.kdl` |
| `covered_sun` (active style) | 0 to 1, the sun's share on statics under a floor or roof; 1 is the open sun |

A wrong key, type or range is refused, and the error names what is allowed.

### Place items, multis, mobiles, lights and effects

Placed objects draw over the map until they are removed. `map` is the player's when left out, `hue` 0 for none.

| Command | `control.py` | What it does |
|---|---|---|
| `place_item` `graphic x y z hue? flags? map?` | JSON only | places an item; `flags` is the protocol's byte (0x80: hidden) |
| `place_multi` `id x y z hue? map?` | JSON only | places a multi of `multis.uddp`, anchored at the cell |
| `spawn_mobile` `x y z body mount facing clip_secs? hue? map?` | `spawn-mobile X Y BODY [--z Z] [--mount BODY] [--facing 0..7] [--clip-secs S]` | places a standing mobile; `mount` 0 for none, `facing` 0 north, clockwise to 7 north-west; `hue` is kept but not drawn yet |
| `place_light` `light_id x y z hue? intensity? texture? scale? map?` | JSON only | places a `light.mul` light; the fields are those of a [scene file's `lights` row](../../../docs/scene_files.md#lights) |
| `place_effect` `x y z effect? parteffect? hue? duration? render_mode? every? flight? map?` | JSON only | places an effect that plays again and again: the animated item `effect`, the particle effect `parteffect`, or both. The fields are those of a [scene file's `effects` row](../../../docs/scene_files.md#effects), where `render_mode` is called `mode`; `flight` is `{"x","y","z","speed","explode_parteffect"?}` |
| `move` `id x y z map?` | JSON only | moves an object of any kind; `map` is its own when left out |
| `remove` `id` | JSON only | removes an object of any kind |
| `clear_mobiles` | `clear-mobiles` | removes the mobiles this channel placed |
| `clear_placed` | JSON only | removes everything this channel placed, mobiles too |
| `load_scene` `path` | JSON only | loads a [scene folder](../../../docs/scene_files.md) in place of the one loaded |
| `unload_scene` | JSON only | removes the scene's objects and shows every map's statics again |

The place commands and `spawn_mobile` reply with the `id` that `move` and `remove` take; the clears reply with how many
they `removed`; `load_scene` replies with each map file's objects, or its error. See
[Placed objects](../../../docs/agent_notes/renderer_control_channel.md#placed-objects) and
[Test mobiles](../../../docs/agent_notes/renderer_control_channel.md#test-mobiles) for the limits, the draw order and
when a change shows.

### Play effects and spells

These play once, as a server's effects do. Placed effects stay when they are cleared.

| Command | `control.py` | What it does |
|---|---|---|
| `play_effect` `kind target source? effect? parteffect? speed? duration? explode? hue? render_mode? explode_parteffect? fixed_direction? hold_secs?` | JSON only | plays one effect; `kind` is `on` (an object, which it follows), `at` (a cell, or where an object stands now), `moving` (from `source` to `target`; the other kinds take no `source`) or `lightning` |
| `cast_spell` `spell source? target? hold_secs?` | JSON only | plays a spell of `runtime_specs/effects/Spells.kdl`, the caster's hands first; the caster is the player, and the target the caster, when left out |
| `clear_effects` `id?` | JSON only | takes away that effect at once, or all of them |

- `source` and `target` are `"player"`, `{"id":N}` for a placed mobile, or `{"x","y","z"}`.
- `play_effect` takes a packet's numbers: `duration` in ticks of 50 ms, `explode` 1 to explode and 2 to fly back. What is
  left out is 0.
- `hold_secs`, 0 to 60, shows the effect as it is at that age, still, until it is cleared: for captures.

`play_effect` replies with the `id` that `clear_effects` takes, and a `note` when it shows nothing; `cast_spell` with the
spell's `name` and the `ids` of its effects; `clear_effects` with how many it `removed`. See
[Requested effects](../../../docs/agent_notes/renderer_control_channel.md#requested-effects).

### Keys and pointer

Input reaches the preview alone. The desktop's pointer and focus stay where they are.

| Command | `control.py` | What it does |
|---|---|---|
| `key` `key state text?` | `key F2 [--state tap\|press\|release] [--text T]` | a key by its Bevy `KeyCode` name: `Escape`, `Enter`, `ArrowDown`, `KeyG`, `ControlLeft` |
| `text` `text` | `text 2518` | types into the focused field; Enter and Tab are keys, not text |
| `pointer` `x y` | `pointer X Y` | moves the app's pointer, in logical window pixels |
| `click` `x y button state` | `click X Y [--button left] [--state tap]` | `left`, `right`, `middle`, `back` or `forward`; press, move and release to drag |
| `scroll` `x y` | `scroll X Y` | scrolls that many lines at the pointer |
| `reset_input` | `reset-input` | drops queued input, releases held keys and buttons, gives focus and pointer back |

For a shortcut, press the modifier, tap the key, release the modifier:

```sh
ctl key ControlLeft --state press
ctl key KeyG
ctl key ControlLeft --state release
```

`control.py` returns once the app has taken the input. A dialog can still be fading in, so wait a moment before a
capture. At most 256 input frames wait in the queue, one is taken per app update, and a tap uses two. Run `reset-input`
before using the window by hand.

## What status reports

| Field | Content |
|---|---|
| `position`, `rendered_position` | the player's cell `[x, y, z, map]` now and as last drawn |
| `fps`, `frame_ms`, `longest_frame_ms`, `long_frames` | the frame rate, counted over 500 ms windows |
| `total_frames`, `elapsed_seconds` | counters since the launch |
| `terrain` | land chunks, uploads and pages still on their way |
| `art` | statics in view, builds and pages still on their way, and a `digest` that is equal for equal statics |
| `placed`, `scene`, `mobiles` | placed objects of each kind with the store's `revision`, the scene folder loaded, mobiles drawn and left out |
| `effects` | the particle effects: whether their package still loads, those requested and placed, and what the last frame drew |
| `render` | the active preset and the values its effects have now |
| `static_lights`, `client_light_sprites`, `z_view` | lights collected, light sprites left after the light cover, the height limits of the player's floor |
| `cave_surroundings`, `player_cave` | the setting, and the cave the player is in |
| `picking`, `terrain_cursor`, `cursor_inspect` | the object and the land under the pointer, and the inspector's label |
| `control` | the settings and sources in force, pipelines still compiling, frames since the last switch |
| `input`, `window` | queued input and the pointer; the window's logical size and scale factor |

To read the label of the inspector, turn the cursor overlay on in the preview's settings, tap `KeyI`, move the
`pointer` and allow an update. A label can be stale while its panel is hidden.

## Compare captures

`compare_frames.py` takes PNGs, or raw RGBA with `--size WIDTH HEIGHT`, and fails on any difference or on frames that
are nearly black. Frames must have the same size unless an offset or `--overlap` asks for the common part; `--guard`
leaves out that many pixels at the edges:

```sh
python3 scripts/dev-helpers/renderer/compare_frames.py a.rgba b.rgba \
  --size 4160 4160 --offset-x 3584 --guard 32
```

`seam_stats.py TILE_LEVEL --frame-tiles 8` compares the steps at the borders of exported frames with those at ordinary
tile borders. It prints statistics, not a verdict: the scene's own edges make outliers too.

Both need Pillow and NumPy.

## Sample the frame rate

`benchmark.py` visits places in one running preview and writes a JSON report with the median, lowest and highest
sampled frame rate of each:

```sh
python3 scripts/dev-helpers/renderer/benchmark.py \
  --socket /tmp/my-preview/control.sock --output /tmp/renderer-benchmark.json \
  --label 'release; KR morning; EC art/map; 1280x800 zoom0.8; orthographic' \
  --fixture transition:2518:561 --fixture bridge:2834:987 --fixture lava:5744:2928
```

By default it waits 8 seconds at a place, then samples for 20 at four requests a second. Turn VSync, the frame limiter
and the throttling of unfocused windows off in the preview's settings, and let the shaders finish compiling first. A
sample is a 500 ms window, so its extremes are not frame percentiles: use `frame-times` for those.

For GPU time per pass, set `enable_render_diagnostics`, `dump_to_console` and `log_render_breakdown` in the preview's
`world_rendering.toml` before the launch, with `dump_interval_sec = 1.0`, and keep the preview's `app.log`:

```sh
python3 scripts/dev-helpers/renderer/pass_timings.py \
  --benchmark /tmp/renderer-benchmark.json --app-log /tmp/my-preview/app.log \
  --output /tmp/renderer-pass-timings.json
```

It matches log lines to places by the clock, drops the first and last second of each window and refuses a window with
too few samples. `reported_gpu_ms` adds up spans that can overlap, so compare a named pass such as the opaque one.
`main_opaque_fragments` tells whether two runs drew the same: a shader still compiling leaves land undrawn, and such a
window is no result.

To find what a single slow frame spent its time on, use the
[span trace](../../../skills/renderer-profiling/scripts/span_trace/README.md) of the renderer-profiling skill.

## Clean up

A process that was killed leaves its socket behind, and a new launch refuses an occupied path: use a new directory for
each run. Remove a run's captures and logs when the task is done, and only those of runs you started.
